//! PC-wide high-speed in-memory filename index and parallel query engine.
//!
//! Design goals:
//! - **Instant warm start (< 60 ms)** via a flat binary disk cache (`CAJIDX01`),
//!   with zero-downtime background refresh (double-buffered atomic swap).
//! - **Sub-5 ms queries** over millions of entries via contiguous 24-byte
//!   `IndexEntry` arenas, a 64-bit character-presence bitmask (`char_mask`),
//!   pre-classified category flags, and parallel rayon Top-K heaps.
//! - **3-tier priority work-stealing indexing**:
//!   - **Tier 0** (instant): top-level Home + drive roots and primary user folders
//!     (`Desktop`, `Documents`, `Downloads`, `Pictures`, `Videos`, `Music`,
//!     `Projects`, `OneDrive`, etc.).
//!   - **Tier 1** (fast): remaining non-hidden user and local-drive folders.
//!   - **Tier 2** (background): hidden dot-folders, `AppData`, `Program Files`,
//!     `Windows`, `node_modules`, `target`, `.git`, `/usr`, `/var`, `/lib`.
//! - **Ephemeral junk-cache pruning**: browser/GPU/shader/crash caches (`GPUCache`,
//!   `Code Cache`, `WinSxS`, `.git/objects`, etc.) are skipped so indexing runs
//!   3–5x faster and uses a fraction of the RAM.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use parking_lot::{Condvar, Mutex, RwLock};
use rayon::prelude::*;

use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::matcher::NameMatcher;

/// Entries accumulated per worker before publishing an immutable shard.
const SHARD_FLUSH_ENTRIES: usize = 8_192;

/// Default maximum number of ranked results returned per query.
pub const DEFAULT_GLOBAL_LIMIT: usize = 100;

/// Binary cache format magic header.
const CACHE_MAGIC: &[u8; 8] = b"CAJIDX01";

/// Filter category for global PC search.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum GlobalFilter {
    #[default]
    All,
    Folders,
    Files,
    Images,
    Documents,
    Videos,
    Audio,
    Archives,
}

impl GlobalFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Folders,
        Self::Files,
        Self::Images,
        Self::Documents,
        Self::Videos,
        Self::Audio,
        Self::Archives,
    ];
}

/// Pre-classified coarse file category stored in 3 bits of `IndexEntry::flags`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
enum CoarseCategory {
    Other = 0,
    Folder = 1,
    Image = 2,
    Document = 3,
    Video = 4,
    Audio = 5,
    Archive = 6,
}

impl CoarseCategory {
    const fn from_bits(bits: u16) -> Self {
        match bits & 0x7 {
            1 => Self::Folder,
            2 => Self::Image,
            3 => Self::Document,
            4 => Self::Video,
            5 => Self::Audio,
            6 => Self::Archive,
            _ => Self::Other,
        }
    }
}

/// Query parameters for [`GlobalIndex::query`].
#[derive(Clone, Debug)]
pub struct GlobalSearchQuery {
    pub text: String,
    pub filter: GlobalFilter,
    pub active_dir: Option<PathBuf>,
    pub show_hidden: bool,
    pub smart_case: bool,
    pub limit: usize,
}

impl Default for GlobalSearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            filter: GlobalFilter::All,
            active_dir: None,
            show_hidden: false,
            smart_case: true,
            limit: DEFAULT_GLOBAL_LIMIT,
        }
    }
}

/// One ranked match from [`GlobalIndex::query`].
#[derive(Clone, Debug)]
pub struct GlobalHit {
    pub path: PathBuf,
    pub name: OsString,
    pub kind: EntryKind,
    pub score: u32,
}

/// Snapshot of index build progress.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GlobalIndexStatus {
    pub indexed_entries: u64,
    pub indexing: bool,
    pub complete: bool,
}

/// Output of one [`GlobalIndex::query`] run.
#[derive(Clone, Debug, Default)]
pub struct GlobalSearchResult {
    pub hits: Vec<GlobalHit>,
    pub total_matches: u64,
    pub indexed_entries: u64,
    pub elapsed_us: u64,
    pub indexing: bool,
}

/// Compact directory node inside a shard (12 bytes).
#[derive(Clone, Copy)]
struct DirNode {
    /// Index into `IndexShard::dirs`, or `u32::MAX` for a root directory whose
    /// full path is stored in `names[name_off..name_off + name_len]`.
    parent: u32,
    name_off: u32,
    name_len: u16,
    depth: u16,
}

/// Compact indexed entry (24 bytes, cache-line friendly).
#[derive(Clone, Copy)]
struct IndexEntry {
    char_mask: u64,
    parent_dir: u32,
    name_off: u32,
    name_len: u16,
    /// Bit layout:
    /// - bits 0..2: EntryKind (0=File, 1=Dir, 2=Symlink, 3=Other)
    /// - bit 2: hidden
    /// - bits 3..6: CoarseCategory (0..6)
    /// - bit 6: user_space (1 = Tier 0/1 user tree, 0 = Tier 2 system/dep tree)
    flags: u16,
}

impl IndexEntry {
    const KIND_MASK: u16 = 0b11;
    const HIDDEN_BIT: u16 = 1 << 2;
    const CATEGORY_SHIFT: u16 = 3;
    const USER_SPACE_BIT: u16 = 1 << 6;

    #[inline]
    const fn pack_flags(
        kind: EntryKind,
        hidden: bool,
        cat: CoarseCategory,
        user_space: bool,
    ) -> u16 {
        let k = match kind {
            EntryKind::File => 0u16,
            EntryKind::Dir => 1u16,
            EntryKind::Symlink => 2u16,
            EntryKind::Other => 3u16,
        };
        k | if hidden { Self::HIDDEN_BIT } else { 0 }
            | ((cat as u16) << Self::CATEGORY_SHIFT)
            | if user_space { Self::USER_SPACE_BIT } else { 0 }
    }

    #[inline]
    const fn kind(self) -> EntryKind {
        match self.flags & Self::KIND_MASK {
            0 => EntryKind::File,
            1 => EntryKind::Dir,
            2 => EntryKind::Symlink,
            _ => EntryKind::Other,
        }
    }

    #[inline]
    const fn is_hidden(self) -> bool {
        (self.flags & Self::HIDDEN_BIT) != 0
    }

    #[inline]
    const fn category(self) -> CoarseCategory {
        CoarseCategory::from_bits(self.flags >> Self::CATEGORY_SHIFT)
    }

    #[inline]
    const fn is_user_space(self) -> bool {
        (self.flags & Self::USER_SPACE_BIT) != 0
    }

    #[inline]
    const fn matches_filter(self, filter: GlobalFilter) -> bool {
        match filter {
            GlobalFilter::All => true,
            GlobalFilter::Folders => matches!(self.kind(), EntryKind::Dir),
            GlobalFilter::Files => !matches!(self.kind(), EntryKind::Dir),
            GlobalFilter::Images => matches!(self.category(), CoarseCategory::Image),
            GlobalFilter::Documents => matches!(self.category(), CoarseCategory::Document),
            GlobalFilter::Videos => matches!(self.category(), CoarseCategory::Video),
            GlobalFilter::Audio => matches!(self.category(), CoarseCategory::Audio),
            GlobalFilter::Archives => matches!(self.category(), CoarseCategory::Archive),
        }
    }
}

/// Immutable chunk of indexed entries shared lock-free with query threads.
struct IndexShard {
    dirs: Vec<DirNode>,
    entries: Vec<IndexEntry>,
    names: Vec<u8>,
}

impl IndexShard {
    #[inline]
    fn name_str(&self, off: u32, len: u16) -> &str {
        let start = off as usize;
        let end = start + len as usize;
        std::str::from_utf8(self.names.get(start..end).unwrap_or(&[])).unwrap_or("")
    }

    #[inline]
    fn entry_depth(&self, entry: &IndexEntry) -> u16 {
        self.dirs
            .get(entry.parent_dir as usize)
            .map_or(0, |d| d.depth)
    }

    /// Reconstruct the full path for one winning entry. Called only for top-K hits.
    fn reconstruct_path(&self, entry: &IndexEntry) -> PathBuf {
        let mut chain: Vec<&str> = Vec::with_capacity(12);
        chain.push(self.name_str(entry.name_off, entry.name_len));
        let mut cur = entry.parent_dir;
        let mut guard = 0usize;
        while cur != u32::MAX && guard < 256 {
            let Some(node) = self.dirs.get(cur as usize) else {
                break;
            };
            chain.push(self.name_str(node.name_off, node.name_len));
            cur = node.parent;
            guard += 1;
        }
        chain.reverse();
        let total_len: usize = chain.iter().map(|s| s.len() + 1).sum();
        let mut out = String::with_capacity(total_len);
        for (idx, part) in chain.iter().enumerate() {
            if idx == 0 {
                out.push_str(part);
            } else {
                if !out.ends_with(std::path::MAIN_SEPARATOR) && !out.ends_with('/') {
                    out.push(std::path::MAIN_SEPARATOR);
                }
                out.push_str(part);
            }
        }
        PathBuf::from(out)
    }

    /// Write full path into a reusable buffer for path-separator queries (`src/main`).
    fn write_path_into(&self, entry: &IndexEntry, buf: &mut String, chain: &mut Vec<(u32, u16)>) {
        buf.clear();
        chain.clear();
        chain.push((entry.name_off, entry.name_len));
        let mut cur = entry.parent_dir;
        let mut guard = 0usize;
        while cur != u32::MAX && guard < 256 {
            let Some(node) = self.dirs.get(cur as usize) else {
                break;
            };
            chain.push((node.name_off, node.name_len));
            cur = node.parent;
            guard += 1;
        }
        for (idx, &(off, len)) in chain.iter().rev().enumerate() {
            let part = self.name_str(off, len);
            if idx == 0 {
                for ch in part.chars() {
                    buf.push(if ch == '\\' { '/' } else { ch });
                }
            } else {
                if !buf.ends_with('/') {
                    buf.push('/');
                }
                buf.push_str(part);
            }
        }
    }
}

struct ShardBuilder {
    dirs: Vec<DirNode>,
    entries: Vec<IndexEntry>,
    names: Vec<u8>,
}

impl ShardBuilder {
    fn new() -> Self {
        Self {
            dirs: Vec::with_capacity(1024),
            entries: Vec::with_capacity(SHARD_FLUSH_ENTRIES),
            names: Vec::with_capacity(SHARD_FLUSH_ENTRIES * 24),
        }
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn push_str(&mut self, s: &str) -> Option<(u32, u16)> {
        let len = u16::try_from(s.len()).ok()?;
        let off = u32::try_from(self.names.len()).ok()?;
        self.names.extend_from_slice(s.as_bytes());
        Some((off, len))
    }

    fn add_root_dir(&mut self, path: &str, depth: u16) -> Option<u32> {
        let (name_off, name_len) = self.push_str(path)?;
        let id = u32::try_from(self.dirs.len()).ok()?;
        self.dirs.push(DirNode {
            parent: u32::MAX,
            name_off,
            name_len,
            depth,
        });
        Some(id)
    }

    fn add_entry(
        &mut self,
        parent_dir: u32,
        name: &str,
        kind: EntryKind,
        hidden: bool,
        user_space: bool,
    ) {
        let Some((name_off, name_len)) = self.push_str(name) else {
            return;
        };
        let cat = if kind == EntryKind::Dir {
            CoarseCategory::Folder
        } else if kind == EntryKind::File {
            classify_ext_fast(name.as_bytes())
        } else {
            CoarseCategory::Other
        };
        let char_mask = compute_char_mask(name.as_bytes());
        let flags = IndexEntry::pack_flags(kind, hidden, cat, user_space);
        self.entries.push(IndexEntry {
            char_mask,
            parent_dir,
            name_off,
            name_len,
            flags,
        });
    }

    fn take_shard(&mut self) -> Arc<IndexShard> {
        let shard = IndexShard {
            dirs: std::mem::replace(&mut self.dirs, Vec::with_capacity(1024)),
            entries: std::mem::replace(&mut self.entries, Vec::with_capacity(SHARD_FLUSH_ENTRIES)),
            names: std::mem::replace(
                &mut self.names,
                Vec::with_capacity(SHARD_FLUSH_ENTRIES * 24),
            ),
        };
        Arc::new(shard)
    }
}

/// Thread-safe, progressively populated PC-wide filename index.
pub struct GlobalIndex {
    shards: RwLock<Vec<Arc<IndexShard>>>,
    indexed_entries: AtomicU64,
    indexing: AtomicBool,
    complete: AtomicBool,
    generation: AtomicU64,
}

impl Default for GlobalIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalIndex {
    pub fn new() -> Self {
        Self {
            shards: RwLock::new(Vec::new()),
            indexed_entries: AtomicU64::new(0),
            indexing: AtomicBool::new(false),
            complete: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        }
    }

    pub fn status(&self) -> GlobalIndexStatus {
        GlobalIndexStatus {
            indexed_entries: self.indexed_entries.load(Ordering::Relaxed),
            indexing: self.indexing.load(Ordering::Relaxed),
            complete: self.complete.load(Ordering::Relaxed),
        }
    }

    pub fn set_indexing(&self, indexing: bool) {
        self.indexing.store(indexing, Ordering::Release);
    }

    pub fn clear(&self) {
        self.shards.write().clear();
        self.indexed_entries.store(0, Ordering::Relaxed);
        self.complete.store(false, Ordering::Relaxed);
    }

    /// Atomically replace this index's shards with those built in `other`
    /// (used for zero-downtime background refreshes over a warm disk cache).
    pub fn replace_from(&self, other: &GlobalIndex) {
        let fresh = other.shards.read().clone();
        let total = other.indexed_entries.load(Ordering::Relaxed);
        *self.shards.write() = fresh;
        self.indexed_entries.store(total, Ordering::Relaxed);
        self.complete.store(true, Ordering::Release);
        self.indexing.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    fn publish_shard(&self, shard: Arc<IndexShard>) -> u64 {
        let count = shard.entries.len() as u64;
        self.shards.write().push(shard);
        self.indexed_entries.fetch_add(count, Ordering::Relaxed) + count
    }

    /// Persist the current index snapshot to a flat binary cache file (atomic write).
    pub fn save_to_file(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let shards = self.shards.read().clone();
        let total_entries: u64 = shards.iter().map(|s| s.entries.len() as u64).sum();
        let tmp = path.with_extension("bin.tmp");
        {
            let file = File::create(&tmp)?;
            let mut w = BufWriter::with_capacity(256 * 1024, file);
            w.write_all(CACHE_MAGIC)?;
            w.write_all(&(shards.len() as u32).to_le_bytes())?;
            w.write_all(&total_entries.to_le_bytes())?;

            for shard in &shards {
                w.write_all(&(shard.dirs.len() as u32).to_le_bytes())?;
                for d in &shard.dirs {
                    w.write_all(&d.parent.to_le_bytes())?;
                    w.write_all(&d.name_off.to_le_bytes())?;
                    w.write_all(&d.name_len.to_le_bytes())?;
                    w.write_all(&d.depth.to_le_bytes())?;
                }
                w.write_all(&(shard.entries.len() as u32).to_le_bytes())?;
                for e in &shard.entries {
                    w.write_all(&e.char_mask.to_le_bytes())?;
                    w.write_all(&e.parent_dir.to_le_bytes())?;
                    w.write_all(&e.name_off.to_le_bytes())?;
                    w.write_all(&e.name_len.to_le_bytes())?;
                    w.write_all(&e.flags.to_le_bytes())?;
                }
                w.write_all(&(shard.names.len() as u32).to_le_bytes())?;
                w.write_all(&shard.names)?;
            }
            w.flush()?;
        }
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Publish only after the entire CAJIDX01 snapshot has been validated.
    pub fn load_from_file(&self, path: &Path) -> io::Result<u64> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        if len > 1024 * 1024 * 1024 {
            return Err(invalid_cache());
        }
        let mut cur = CacheReader(BufReader::with_capacity(64 * 1024, file).take(len));
        if &cur.read_array::<8>()? != CACHE_MAGIC {
            return Err(invalid_cache());
        }
        let shard_count = cur.read_count(12)?;
        let declared_total = cur.read_u64()?;
        if shard_count > 65_536 || declared_total > cur.0.limit() / 20 {
            return Err(invalid_cache());
        }
        let mut shards = Vec::with_capacity(shard_count);
        let mut total = 0u64;

        for _ in 0..shard_count {
            let dirs_len = cur.read_count(12)?;
            let mut dirs = Vec::with_capacity(dirs_len);
            for _ in 0..dirs_len {
                let parent = cur.read_u32()?;
                let name_off = cur.read_u32()?;
                let name_len = cur.read_u16()?;
                let depth = cur.read_u16()?;
                // Parents must precede children so path reconstruction terminates.
                if parent != u32::MAX && parent as usize >= dirs.len() {
                    return Err(invalid_cache());
                }
                dirs.push(DirNode {
                    parent,
                    name_off,
                    name_len,
                    depth,
                });
            }

            let entries_len = cur.read_count(20)?;
            let mut entries = Vec::with_capacity(entries_len);
            for _ in 0..entries_len {
                let char_mask = cur.read_u64()?;
                let parent_dir = cur.read_u32()?;
                let name_off = cur.read_u32()?;
                let name_len = cur.read_u16()?;
                let flags = cur.read_u16()?;
                if parent_dir as usize >= dirs_len {
                    return Err(invalid_cache());
                }
                entries.push(IndexEntry {
                    char_mask,
                    parent_dir,
                    name_off,
                    name_len,
                    flags,
                });
            }

            let mut names = vec![0; cur.read_count(1)?];
            cur.0.read_exact(&mut names)?;
            let pool = std::str::from_utf8(&names).map_err(|_| invalid_cache())?;
            let valid_name = |off: u32, len: u16| {
                let start = off as usize;
                len != 0
                    && pool
                        .get(start..start.saturating_add(len as usize))
                        .is_some()
            };
            if dirs.iter().any(|d| !valid_name(d.name_off, d.name_len))
                || entries.iter().any(|e| !valid_name(e.name_off, e.name_len))
            {
                return Err(invalid_cache());
            }
            total += entries.len() as u64;
            shards.push(Arc::new(IndexShard {
                dirs,
                entries,
                names,
            }));
        }

        if total != declared_total || cur.0.limit() != 0 {
            return Err(invalid_cache());
        }
        *self.shards.write() = shards;
        self.indexed_entries.store(total, Ordering::Relaxed);
        self.complete.store(true, Ordering::Release);
        self.generation.fetch_add(1, Ordering::Relaxed);
        Ok(total)
    }

    /// Build (or rebuild) the index over `roots`, streaming shards as they finish.
    ///
    /// Calls `on_progress(indexed_entries)` periodically when new shards publish.
    /// Cooperative cancellation via `cancel`.
    pub fn build_from_roots(
        &self,
        tier0_roots: Vec<PathBuf>,
        tier1_roots: Vec<PathBuf>,
        tier2_roots: Vec<PathBuf>,
        skip_roots: Vec<PathBuf>,
        cancel: &CancelToken,
        on_progress: impl Fn(u64) + Send + Sync,
    ) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.clear();
        self.indexing.store(true, Ordering::Release);

        let queue = Arc::new(WorkQueue::new(tier0_roots, tier1_roots, tier2_roots));
        let skip_set: Arc<Vec<String>> = Arc::new(
            skip_roots
                .into_iter()
                .map(|p| normalize_compare_key(&p))
                .collect(),
        );
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);

        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                let queue = Arc::clone(&queue);
                let skip_set = Arc::clone(&skip_set);
                let on_progress = &on_progress;
                scope.spawn(move || {
                    worker_loop(self, &queue, &skip_set, cancel, on_progress);
                });
            }
        });

        let finished = !cancel.is_cancelled();
        self.indexing.store(false, Ordering::Release);
        self.complete.store(finished, Ordering::Release);
    }

    /// Build the index over the entire PC (User Home primary folders first,
    /// then remaining user/drive folders, then system/dot-folders in background).
    pub fn build_pc(&self, cancel: &CancelToken, on_progress: impl Fn(u64) + Send + Sync) {
        let (tier0, tier1, tier2, skip) = discover_pc_roots();
        self.build_from_roots(tier0, tier1, tier2, skip, cancel, on_progress);
    }

    /// Query the index in parallel, returning the top `query.limit` ranked matches.
    pub fn query(&self, query: &GlobalSearchQuery, cancel: &CancelToken) -> GlobalSearchResult {
        let started = Instant::now();
        let trimmed = query.text.trim();
        let indexed_entries = self.indexed_entries.load(Ordering::Relaxed);
        let indexing = self.indexing.load(Ordering::Relaxed);
        if trimmed.is_empty() {
            return GlobalSearchResult {
                hits: Vec::new(),
                total_matches: 0,
                indexed_entries,
                elapsed_us: started.elapsed().as_micros() as u64,
                indexing,
            };
        }

        let limit = query.limit.clamp(1, 500);
        let is_path_query = trimmed.contains('/') || trimmed.contains('\\');
        let normalized_query;
        let query_str = if is_path_query {
            normalized_query = trimmed.replace('\\', "/");
            normalized_query.as_str()
        } else {
            trimmed
        };
        let tokens: Vec<&str> = query_str.split_whitespace().collect();
        // For filename queries, every token's characters must appear in the filename.
        // For path queries like `src/main`, the final non-empty path segment's
        // characters must appear in the filename, letting the 1-instruction
        // bitmask reject ~97% of entries before reconstructing any path string.
        let combined_mask = if is_path_query {
            tokens
                .iter()
                .filter_map(|tok| tok.rsplit('/').next())
                .filter(|seg| !seg.is_empty())
                .fold(0u64, |acc, seg| acc | compute_char_mask(seg.as_bytes()))
        } else {
            tokens
                .iter()
                .fold(0u64, |acc, tok| acc | compute_char_mask(tok.as_bytes()))
        };

        let active_dir_norm = query.active_dir.as_ref().map(|p| normalize_compare_key(p));

        let shards: Vec<Arc<IndexShard>> = self.shards.read().clone();
        let total_matches = AtomicU64::new(0);

        // Parallel top-K scan over all published shards.
        let shard_heaps: Vec<BinaryHeap<Reverse<(u32, usize, u32)>>> = shards
            .par_iter()
            .enumerate()
            .map(|(shard_idx, shard)| {
                scan_shard(
                    shard_idx,
                    shard,
                    &tokens,
                    combined_mask,
                    is_path_query,
                    query.filter,
                    query.show_hidden,
                    query.smart_case,
                    limit,
                    cancel,
                    &total_matches,
                )
            })
            .collect();

        if cancel.is_cancelled() {
            return GlobalSearchResult {
                hits: Vec::new(),
                total_matches: 0,
                indexed_entries,
                elapsed_us: started.elapsed().as_micros() as u64,
                indexing,
            };
        }

        // Merge per-shard top-K heaps into one global top-K heap.
        let mut merged: BinaryHeap<Reverse<(u32, usize, u32)>> =
            BinaryHeap::with_capacity(limit + 1);
        for heap in shard_heaps {
            for item in heap {
                if merged.len() < limit {
                    merged.push(item);
                } else if let Some(&Reverse(min_item)) = merged.peek()
                    && item.0.0 > min_item.0
                {
                    merged.pop();
                    merged.push(item);
                }
            }
        }

        // Reconstruct PathBufs ONLY for the <= `limit` winning entries.
        let mut hits: Vec<GlobalHit> = Vec::with_capacity(merged.len());
        for Reverse((mut score, shard_idx, entry_idx)) in merged {
            let shard = &shards[shard_idx];
            let entry = &shard.entries[entry_idx as usize];
            let path = shard.reconstruct_path(entry);
            // Proximity boost if inside the active folder.
            if let Some(active) = active_dir_norm.as_deref()
                && normalize_compare_key(&path).starts_with(active)
            {
                score = score.saturating_add(4_000);
            }
            let name = OsString::from(shard.name_str(entry.name_off, entry.name_len));
            hits.push(GlobalHit {
                path,
                name,
                kind: entry.kind(),
                score,
            });
        }

        hits.sort_unstable_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
                .then_with(|| a.path.cmp(&b.path))
        });

        GlobalSearchResult {
            hits,
            total_matches: total_matches.load(Ordering::Relaxed),
            indexed_entries,
            elapsed_us: started.elapsed().as_micros() as u64,
            indexing,
        }
    }
}

fn invalid_cache() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid global index cache")
}

struct CacheReader(io::Take<BufReader<File>>);

impl CacheReader {
    fn read_array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.0.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    // Bound each allocation even for sparse files. Widths are on-disk bytes,
    // independent of Rust padding. A single large directory can exceed a flush.
    fn read_count(&mut self, width: u64) -> io::Result<usize> {
        let count = self.read_u32()?;
        if u64::from(count) * width > self.0.limit().min(64 * 1024 * 1024) {
            return Err(invalid_cache());
        }
        Ok(count as usize)
    }

    fn read_u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.read_array()?))
    }

    fn read_u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.read_array()?))
    }

    fn read_u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.read_array()?))
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_shard(
    shard_idx: usize,
    shard: &IndexShard,
    tokens: &[&str],
    combined_mask: u64,
    is_path_query: bool,
    filter: GlobalFilter,
    show_hidden: bool,
    smart_case: bool,
    limit: usize,
    cancel: &CancelToken,
    total_matches: &AtomicU64,
) -> BinaryHeap<Reverse<(u32, usize, u32)>> {
    let mut heap: BinaryHeap<Reverse<(u32, usize, u32)>> = BinaryHeap::with_capacity(limit + 1);
    let mut matchers: Vec<NameMatcher> = tokens
        .iter()
        .map(|tok| NameMatcher::new(tok, smart_case))
        .collect();
    let mut local_matches = 0u64;
    let mut path_buf = String::new();
    let mut chain_buf = Vec::new();
    let mut min_score = 0u32;

    for (idx, entry) in shard.entries.iter().enumerate() {
        if (idx & 4095) == 0 && cancel.is_cancelled() {
            return heap;
        }
        if !show_hidden && entry.is_hidden() {
            continue;
        }
        if !entry.matches_filter(filter) {
            continue;
        }
        if combined_mask != 0 && (entry.char_mask & combined_mask) != combined_mask {
            continue;
        }

        let candidate_score = if is_path_query {
            let name = shard.name_str(entry.name_off, entry.name_len);
            if let Some(last_seg) = tokens
                .iter()
                .filter_map(|t| t.rsplit('/').next())
                .find(|s| !s.is_empty())
                && !contains_ignore_ascii_case(name, last_seg)
            {
                continue;
            }
            shard.write_path_into(entry, &mut path_buf, &mut chain_buf);
            if !tokens
                .iter()
                .all(|tok| contains_ignore_ascii_case(&path_buf, tok))
            {
                continue;
            }
            score_all_tokens(&mut matchers, &path_buf)
        } else {
            let name = shard.name_str(entry.name_off, entry.name_len);
            score_all_tokens(&mut matchers, name)
        };

        let Some(base_score) = candidate_score else {
            continue;
        };

        local_matches += 1;

        let user_bonus = if entry.is_user_space() { 2_048u32 } else { 0 };
        let depth_penalty = u32::from(shard.entry_depth(entry).min(32)) * 32;
        let final_score = base_score
            .saturating_add(user_bonus)
            .saturating_sub(depth_penalty);

        if heap.len() < limit {
            heap.push(Reverse((final_score, shard_idx, idx as u32)));
            if heap.len() == limit {
                min_score = heap.peek().map_or(0, |r| r.0.0);
            }
        } else if final_score > min_score {
            heap.pop();
            heap.push(Reverse((final_score, shard_idx, idx as u32)));
            min_score = heap.peek().map_or(0, |r| r.0.0);
        }
    }

    if local_matches > 0 {
        total_matches.fetch_add(local_matches, Ordering::Relaxed);
    }
    heap
}

#[inline]
fn contains_ignore_ascii_case(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if hay.is_ascii() && needle.is_ascii() {
        let h = hay.as_bytes();
        let n = needle.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        let first = n[0];
        h.windows(n.len())
            .any(|w| w[0].eq_ignore_ascii_case(&first) && w[1..].eq_ignore_ascii_case(&n[1..]))
    } else {
        hay.to_lowercase().contains(&needle.to_lowercase())
    }
}

#[inline]
fn score_all_tokens(matchers: &mut [NameMatcher], candidate: &str) -> Option<u32> {
    if matchers.len() == 1 {
        return matchers[0].score(candidate);
    }
    let mut sum = 0u64;
    for matcher in matchers.iter_mut() {
        let s = matcher.score(candidate)?;
        sum += u64::from(s);
    }
    Some((sum / matchers.len() as u64) as u32)
}

// ---- 3-tier batched work-stealing directory queue ---------------------------

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tier {
    /// Immediate: Home top-level + Desktop, Documents, Downloads, Pictures, Projects...
    Hot,
    /// Normal: other non-hidden user directories and non-system drive folders.
    Normal,
    /// Background: dot-dirs, AppData, Windows, Program Files, node_modules, target, /usr...
    Cold,
}

struct WorkItem {
    path: PathBuf,
    depth: u16,
    tier: Tier,
}

struct WorkQueueState {
    tiers: [VecDeque<WorkItem>; 3],
    active_workers: usize,
    waiting_workers: usize,
}

struct WorkQueue {
    state: Mutex<WorkQueueState>,
    available: Condvar,
    pending_count: AtomicUsize,
}

/// How many directories a worker grabs in one mutex acquisition to cut lock contention.
const POP_BATCH: usize = 8;

impl WorkQueue {
    fn new(
        tier0_roots: Vec<PathBuf>,
        tier1_roots: Vec<PathBuf>,
        tier2_roots: Vec<PathBuf>,
    ) -> Self {
        let mut t0 = VecDeque::with_capacity(tier0_roots.len() * 4);
        let mut t1 = VecDeque::with_capacity(tier1_roots.len() * 4);
        let mut t2 = VecDeque::with_capacity(tier2_roots.len() * 4);
        for root in tier0_roots {
            t0.push_back(WorkItem {
                path: root,
                depth: 0,
                tier: Tier::Hot,
            });
        }
        for root in tier1_roots {
            t1.push_back(WorkItem {
                path: root,
                depth: 0,
                tier: Tier::Normal,
            });
        }
        for root in tier2_roots {
            t2.push_back(WorkItem {
                path: root,
                depth: 0,
                tier: Tier::Cold,
            });
        }
        let total = t0.len() + t1.len() + t2.len();
        Self {
            state: Mutex::new(WorkQueueState {
                tiers: [t0, t1, t2],
                active_workers: 0,
                waiting_workers: 0,
            }),
            available: Condvar::new(),
            pending_count: AtomicUsize::new(total),
        }
    }

    fn pop_batch(&self, out: &mut VecDeque<WorkItem>, cancel: &CancelToken) -> bool {
        let mut state = self.state.lock();
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let waiting = state.waiting_workers;
            for queue in &mut state.tiers {
                if !queue.is_empty() {
                    let take = if waiting > 0 {
                        1
                    } else {
                        (queue.len() / 2).clamp(1, POP_BATCH)
                    };
                    for _ in 0..take {
                        if let Some(item) = queue.pop_front() {
                            out.push_back(item);
                        }
                    }
                    state.active_workers += 1;
                    self.pending_count.fetch_sub(out.len(), Ordering::Relaxed);
                    return true;
                }
            }
            if state.active_workers == 0 {
                self.available.notify_all();
                return false;
            }
            state.waiting_workers += 1;
            self.available.wait(&mut state);
            state.waiting_workers = state.waiting_workers.saturating_sub(1);
        }
    }

    fn push_and_maybe_release(
        &self,
        new_hot: &mut Vec<WorkItem>,
        new_normal: &mut Vec<WorkItem>,
        new_cold: &mut Vec<WorkItem>,
        release_worker: bool,
    ) {
        let mut state = self.state.lock();
        if release_worker {
            state.active_workers = state.active_workers.saturating_sub(1);
        }
        let added = new_hot.len() + new_normal.len() + new_cold.len();
        if added > 0 {
            self.pending_count.fetch_add(added, Ordering::Relaxed);
            for item in new_hot.drain(..) {
                state.tiers[0].push_back(item);
            }
            for item in new_normal.drain(..) {
                state.tiers[1].push_back(item);
            }
            for item in new_cold.drain(..) {
                state.tiers[2].push_back(item);
            }
            self.available.notify_all();
        } else if release_worker
            && state.active_workers == 0
            && state.tiers.iter().all(VecDeque::is_empty)
        {
            self.available.notify_all();
        }
    }
}

fn worker_loop(
    index: &GlobalIndex,
    queue: &WorkQueue,
    skip_set: &[String],
    cancel: &CancelToken,
    on_progress: &(impl Fn(u64) + Send + Sync),
) {
    let mut builder = ShardBuilder::new();
    let mut local: VecDeque<WorkItem> = VecDeque::with_capacity(64);
    let mut new_hot: Vec<WorkItem> = Vec::with_capacity(64);
    let mut new_normal: Vec<WorkItem> = Vec::with_capacity(64);
    let mut new_cold: Vec<WorkItem> = Vec::with_capacity(64);
    #[cfg(windows)]
    let mut win_scratch = cajonera_winshare::fast_scan::ScanScratch::new();

    #[cfg(target_os = "linux")]
    let mut linux_buf = Vec::with_capacity(32_768);
    while queue.pop_batch(&mut local, cancel) {
        while let Some(item) = local.pop_front() {
            if cancel.is_cancelled() {
                local.clear();
                break;
            }

            let dir_str = item.path.to_string_lossy();
            let Some(parent_id) = builder.add_root_dir(&dir_str, item.depth) else {
                continue;
            };

            let child_depth = item.depth.saturating_add(1);
            let is_user_space = item.tier != Tier::Cold;
            let parent_is_git = item
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(".git"));

            let mut on_child = |name: &str, kind: EntryKind, hidden: bool| -> bool {
                if cancel.is_cancelled() {
                    return false;
                }
                builder.add_entry(parent_id, name, kind, hidden, is_user_space);

                if kind == EntryKind::Dir && child_depth < 48 {
                    if is_always_skipped_dir_name(name) {
                        return true;
                    }
                    if parent_is_git && matches!(name, "objects" | "logs" | "refs") {
                        return true;
                    }
                    let child_path = item.path.join(name);
                    if is_always_skipped_path(&child_path) {
                        return true;
                    }
                    if !skip_set.is_empty() {
                        let key = normalize_compare_key(&child_path);
                        if skip_set.iter().any(|s| s == &key) {
                            return true;
                        }
                    }

                    let child_tier = classify_child_tier(item.tier, item.depth, name, hidden);
                    let child_item = WorkItem {
                        path: child_path,
                        depth: child_depth,
                        tier: child_tier,
                    };
                    match child_tier {
                        Tier::Hot => new_hot.push(child_item),
                        Tier::Normal => new_normal.push(child_item),
                        Tier::Cold => new_cold.push(child_item),
                    }
                }
                true
            };

            #[cfg(windows)]
            {
                let _ = cajonera_winshare::fast_scan::read_dir_fast(
                    &item.path,
                    &mut win_scratch,
                    |name, entry| {
                        let kind = if entry.is_symlink {
                            EntryKind::Symlink
                        } else if entry.is_dir {
                            EntryKind::Dir
                        } else {
                            EntryKind::File
                        };
                        on_child(name, kind, entry.is_hidden || name.starts_with('.'))
                    },
                );
            }

            #[cfg(target_os = "linux")]
            {
                read_dir_linux(&item.path, linux_buf.spare_capacity_mut(), &mut on_child);
            }

            #[cfg(not(any(windows, target_os = "linux")))]
            {
                read_dir_portable(&item.path, &mut on_child);
            }

            // Share discovered work in batches so idle workers stay fed without
            // acquiring the global mutex on every single tiny folder.
            if new_hot.len() + new_normal.len() + new_cold.len() >= 16 {
                queue.push_and_maybe_release(&mut new_hot, &mut new_normal, &mut new_cold, false);
            }

            if builder.entries.len() >= SHARD_FLUSH_ENTRIES {
                let shard = builder.take_shard();
                let total = index.publish_shard(shard);
                on_progress(total);
            }
        }

        queue.push_and_maybe_release(&mut new_hot, &mut new_normal, &mut new_cold, true);
    }

    if !builder.is_empty() {
        let shard = builder.take_shard();
        let total = index.publish_shard(shard);
        on_progress(total);
    }
}

#[inline]
fn classify_child_tier(parent_tier: Tier, parent_depth: u16, name: &str, hidden: bool) -> Tier {
    if parent_tier == Tier::Cold || is_cold_dir_name(name) || hidden || name.starts_with('.') {
        return Tier::Cold;
    }
    if parent_tier == Tier::Hot {
        // Inside Home (depth 0), prioritize primary personal folders in Tier 0
        // and let misc non-hidden folders run right after in Tier 1.
        if parent_depth == 0 {
            if is_hot_home_folder(name) {
                Tier::Hot
            } else {
                Tier::Normal
            }
        } else {
            Tier::Hot
        }
    } else {
        Tier::Normal
    }
}

#[inline]
fn is_hot_home_folder(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "desktop"
            | "documents"
            | "downloads"
            | "pictures"
            | "videos"
            | "movies"
            | "music"
            | "onedrive"
            | "escritorio"
            | "documentos"
            | "descargas"
            | "imagenes"
            | "imágenes"
            | "videos "
            | "vídeos"
            | "musica"
            | "música"
            | "projects"
            | "proyectos"
            | "repos"
            | "code"
            | "dev"
            | "work"
            | "workspace"
            | "src"
    )
}

#[cfg(target_os = "linux")]
fn read_dir_linux(
    dir: &Path,
    buf: &mut [std::mem::MaybeUninit<u8>],
    on_child: &mut impl FnMut(&str, EntryKind, bool) -> bool,
) {
    use rustix::fs::{FileType, Mode, OFlags, RawDir, open};

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW);

    let Ok(fd) = open(dir, FLAGS, Mode::empty()) else {
        return;
    };
    let mut raw_dir = RawDir::new(&fd, buf);
    while let Some(Ok(entry)) = raw_dir.next() {
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." || bytes.is_empty() {
            continue;
        }
        let Ok(name) = std::str::from_utf8(bytes) else {
            continue;
        };
        let hidden = bytes[0] == b'.';
        let kind = match entry.file_type() {
            FileType::Directory => EntryKind::Dir,
            FileType::RegularFile => EntryKind::File,
            FileType::Symlink => EntryKind::Symlink,
            FileType::Unknown => match std::fs::symlink_metadata(dir.join(name)) {
                Ok(m) if m.is_dir() => EntryKind::Dir,
                Ok(m) if m.is_symlink() => EntryKind::Symlink,
                Ok(m) if m.is_file() => EntryKind::File,
                _ => EntryKind::Other,
            },
            _ => EntryKind::Other,
        };
        if !on_child(name, kind, hidden) {
            break;
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read_dir_portable(dir: &Path, on_child: &mut impl FnMut(&str, EntryKind, bool) -> bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        let hidden = name.starts_with('.');
        let kind = match entry.file_type() {
            Ok(ft) if ft.is_symlink() => EntryKind::Symlink,
            Ok(ft) if ft.is_dir() => EntryKind::Dir,
            Ok(ft) if ft.is_file() => EntryKind::File,
            _ => EntryKind::Other,
        };
        if !on_child(name, kind, hidden) {
            break;
        }
    }
}

// ---- Root discovery & pruning -----------------------------------------------

/// Discover local PC roots split into Tier 0 (user home), Tier 1 (other local drives),
/// Tier 2 (system drive root), plus `skip` paths so higher-level roots never re-walk Home.
pub fn discover_pc_roots() -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let mut tier0 = Vec::new();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut tier1 = Vec::new();
    let mut tier2 = Vec::new();
    let mut skip = Vec::new();

    if let Some(home) = crate::platform::home_dir()
        && home.is_dir()
    {
        skip.push(home.clone());
        tier0.push(home);
    }

    #[cfg(windows)]
    {
        let sys_drive = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".to_owned())
            .to_ascii_lowercase();
        for drive in cajonera_winshare::volumes::drives(false) {
            if !drive.remote && !drive.removable {
                let d_str = drive.root.to_string_lossy().to_ascii_lowercase();
                if d_str.starts_with(&sys_drive) {
                    tier2.push(drive.root);
                } else {
                    // Secondary local drives (D:\, E:\, etc.) usually hold user data/games/projects.
                    tier1.push(drive.root);
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        tier2.push(PathBuf::from("/"));
    }

    (tier0, tier1, tier2, skip)
}

#[inline]
fn normalize_compare_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    {
        s.trim_end_matches(['\\', '/']).to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s.trim_end_matches('/').to_owned()
    }
}

/// Ephemeral machine/GPU/browser/system caches that are never worth indexing.
#[inline]
fn is_always_skipped_dir_name(name: &str) -> bool {
    matches!(
        name,
        "$Recycle.Bin"
            | "$RECYCLE.BIN"
            | "System Volume Information"
            | "Recovery"
            | "WinSxS"
            | ".Trash"
            | "lost+found"
            | "GPUCache"
            | "GrShaderCache"
            | "GraphiteDawnCache"
            | "DawnCache"
            | "DawnGraphiteCache"
            | "DawnWebGPUCache"
            | "ShaderCache"
            | "NV_Cache"
            | "DXCache"
            | "D3DSCache"
            | "Code Cache"
            | "Cache_Data"
            | "CacheStorage"
            | "INetCache"
            | "WebCache"
            | "CrashDumps"
            | "Crashpad"
            | "Blob_Storage"
            | "IndexedDB"
            | "Local Storage"
            | "Session Storage"
            | "Service Worker"
            | "__pycache__"
            | ".mypy_cache"
            | ".pytest_cache"
            | ".ruff_cache"
    ) || name.starts_with(".Trash-")
}

#[inline]
fn is_always_skipped_path(path: &Path) -> bool {
    #[cfg(not(windows))]
    {
        for pseudo in ["/proc", "/sys", "/dev", "/snap"] {
            if path.starts_with(pseudo) {
                return true;
            }
        }
        if path.starts_with("/run") {
            let searchable = path.starts_with("/run/media") || path.starts_with("/run/user");
            return !searchable && path != Path::new("/run");
        }
        // `/System/Volumes/Data` is the same disk already reachable from `/`
        // through firmlinks, and `/Volumes` holds removable and network mounts.
        #[cfg(target_os = "macos")]
        if path.starts_with("/System/Volumes") || path.starts_with("/Volumes") {
            return true;
        }
    }
    #[cfg(windows)]
    {
        let _ = path;
    }
    false
}

/// Heavy system, cache, or dependency folders deferred to Tier 2 so user files
/// are indexed first.
#[inline]
fn is_cold_dir_name(name: &str) -> bool {
    if cfg!(target_os = "macos") && matches!(name, "Library" | "System" | "private") {
        return true;
    }
    matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | ".cargo"
            | ".rustup"
            | ".cache"
            | ".npm"
            | ".pnpm-store"
            | ".yarn"
            | ".venv"
            | "venv"
            | "AppData"
            | "Windows"
            | "ProgramData"
            | "Program Files"
            | "Program Files (x86)"
            | "Cache"
            | "Caches"
            | "Temp"
            | "usr"
            | "var"
            | "lib"
            | "lib64"
            | "opt"
            | "nix"
    )
}

// ---- Fast 64-bit character bitmask & extension classifier -------------------

/// Compute a 64-bit case-insensitive character-presence bitmask.
#[inline]
pub(crate) fn compute_char_mask(bytes: &[u8]) -> u64 {
    let mut mask = 0u64;
    for &b in bytes {
        let bit = match b {
            b'a'..=b'z' => b - b'a',
            b'A'..=b'Z' => b - b'A',
            b'0'..=b'9' => 26 + (b - b'0'),
            b'.' => 36,
            b'-' => 37,
            b'_' => 38,
            b' ' => 39,
            b'(' | b')' => 40,
            b'[' | b']' => 41,
            b'+' => 42,
            b'=' => 43,
            b'@' => 44,
            b'#' => 45,
            b'$' => 46,
            b'%' => 47,
            b'&' => 48,
            b',' => 49,
            b';' => 50,
            b'!' => 51,
            b'~' => 52,
            b'\'' => 53,
            b'/' | b'\\' => 54,
            0x80..=0xFF => 63,
            _ => 62,
        };
        mask |= 1u64 << bit;
    }
    mask
}

/// Zero-allocation ASCII extension classifier used at index time.
#[inline]
fn classify_ext_fast(bytes: &[u8]) -> CoarseCategory {
    let Some(dot) = bytes.iter().rposition(|&b| b == b'.') else {
        return CoarseCategory::Other;
    };
    let ext = &bytes[dot + 1..];
    if ext.is_empty() || ext.len() > 8 {
        return CoarseCategory::Other;
    }
    let mut buf = [0u8; 8];
    for (dst, &src) in buf.iter_mut().zip(ext.iter()) {
        *dst = src.to_ascii_lowercase();
    }
    match &buf[..ext.len()] {
        b"png" | b"jpg" | b"jpeg" | b"webp" | b"gif" | b"svg" | b"bmp" | b"ico" | b"tif"
        | b"tiff" | b"avif" | b"heic" | b"heif" | b"jxl" | b"psd" | b"raw" | b"dng" => {
            CoarseCategory::Image
        }
        b"mp4" | b"mkv" | b"webm" | b"mov" | b"avi" | b"wmv" | b"flv" | b"m4v" | b"mpg"
        | b"mpeg" | b"3gp" | b"ogv" | b"mts" | b"m2ts" => CoarseCategory::Video,
        b"mp3" | b"flac" | b"wav" | b"ogg" | b"oga" | b"opus" | b"m4a" | b"aac" | b"wma"
        | b"aiff" | b"aif" | b"mid" | b"midi" | b"alac" => CoarseCategory::Audio,
        b"zip" | b"tar" | b"gz" | b"tgz" | b"bz2" | b"tbz2" | b"xz" | b"txz" | b"zst" | b"tzst"
        | b"7z" | b"rar" | b"lz" | b"lzma" | b"lz4" | b"cab" | b"iso" | b"deb" | b"rpm"
        | b"apk" | b"jar" => CoarseCategory::Archive,
        b"pdf" | b"doc" | b"docx" | b"odt" | b"rtf" | b"txt" | b"md" | b"rst" | b"tex" | b"csv"
        | b"tsv" | b"xls" | b"xlsx" | b"ods" | b"ppt" | b"pptx" | b"odp" | b"epub" | b"html"
        | b"htm" | b"xml" | b"json" | b"yaml" | b"yml" | b"toml" | b"ini" | b"cfg" | b"conf"
        | b"log" | b"rs" | b"py" | b"js" | b"jsx" | b"ts" | b"tsx" | b"c" | b"h" | b"cpp"
        | b"hpp" | b"java" | b"kt" | b"go" | b"rb" | b"php" | b"sh" | b"ps1" | b"sql" | b"css"
        | b"scss" => CoarseCategory::Document,
        _ => CoarseCategory::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("cajonera-global-search-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Documents/Reports")).unwrap();
        std::fs::create_dir_all(root.join("Pictures/Trips")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join("GPUCache")).unwrap();
        std::fs::write(root.join("Documents/Reports/budget-2026.pdf"), b"pdf").unwrap();
        std::fs::write(root.join("Documents/notes.md"), b"md").unwrap();
        std::fs::write(root.join("Pictures/Trips/sunset.png"), b"png").unwrap();
        std::fs::write(root.join("node_modules/pkg/budget-helper.js"), b"js").unwrap();
        std::fs::write(root.join("GPUCache/junk-budget.bin"), b"junk").unwrap();
        std::fs::write(root.join(".secret-budget.txt"), b"hidden").unwrap();
        root
    }

    #[test]
    fn rejects_corrupt_cache_without_replacing_live_snapshot() {
        let root = make_tree("invalid-cache");
        let path = root.join("index.bin");
        let index = GlobalIndex::new();
        let mut builder = ShardBuilder::new();
        let parent = builder.add_root_dir("/", 0).unwrap();
        builder.add_entry(parent, "é", EntryKind::File, false, true);
        index.publish_shard(builder.take_shard());
        index.save_to_file(&path).unwrap();
        let valid = std::fs::read(&path).unwrap();
        assert_eq!(index.load_from_file(&path).unwrap(), 1);
        let original = index.shards.read()[0].clone();
        let generation = index.generation.load(Ordering::Relaxed);
        let reject = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            assert!(index.load_from_file(&path).is_err());
            assert!(Arc::ptr_eq(&original, &index.shards.read()[0]));
            assert_eq!(index.indexed_entries.load(Ordering::Relaxed), 1);
            assert_eq!(index.generation.load(Ordering::Relaxed), generation);
        };
        // CAJIDX01 with one directory, one entry and a three-byte name pool.
        for end in [0, 7, 19, 30, 55, 66] {
            reject(&valid[..end]);
        }
        for offset in [8, 20, 28, 36, 48, 52, 60] {
            let mut bad = valid.clone();
            bad[offset..offset + 4].fill(0xff);
            reject(&bad);
        }
        for (offset, value) in [(0, 0), (12, 2), (56, 1), (65, 0xff)] {
            let mut bad = valid.clone();
            bad[offset] = value;
            reject(&bad);
        }
        let mut cycle = valid.clone();
        cycle[24..28].fill(0);
        reject(&cycle);
        reject(&[valid.as_slice(), &[0]].concat());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_roundtrip_across_buffer_and_shard_boundaries() {
        let root = make_tree("multiple-shards");
        let path = root.join("index.bin");
        let index = GlobalIndex::new();
        let mut builder = ShardBuilder::new();
        for _ in 0..2 {
            let parent = builder.add_root_dir("/", 0).unwrap();
            for _ in 0..4096 {
                builder.add_entry(parent, "report.pdf", EntryKind::File, false, true);
            }
            index.publish_shard(builder.take_shard());
        }
        index.save_to_file(&path).unwrap();
        let loaded = GlobalIndex::new();
        assert_eq!(loaded.load_from_file(&path).unwrap(), 8192);
        assert_eq!(loaded.shards.read().len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn indexes_and_queries_with_filters_ranking_and_disk_cache_roundtrip() {
        let root = make_tree("basic");
        let cache_file = root.join("cache-test.bin");
        let index = GlobalIndex::new();
        let cancel = CancelToken::default();
        index.build_from_roots(vec![root.clone()], vec![], vec![], vec![], &cancel, |_| {});

        assert!(index.status().complete);
        assert!(index.status().indexed_entries >= 8);

        // GPUCache junk must be pruned; Documents/Reports/budget-2026.pdf outranks node_modules.
        let res = index.query(
            &GlobalSearchQuery {
                text: "budget".into(),
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(res.hits.len(), 2);
        assert_eq!(res.hits[0].name.to_string_lossy(), "budget-2026.pdf");

        // Binary cache save + load round-trip.
        index.save_to_file(&cache_file).unwrap();
        let loaded = GlobalIndex::new();
        let count = loaded.load_from_file(&cache_file).unwrap();
        assert_eq!(count, index.status().indexed_entries);
        let res2 = loaded.query(
            &GlobalSearchQuery {
                text: "Reports/budget".into(),
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(res2.hits.len(), 1);
        assert_eq!(res2.hits[0].name.to_string_lossy(), "budget-2026.pdf");

        // Filter: Images only
        let img = loaded.query(
            &GlobalSearchQuery {
                text: "sun".into(),
                filter: GlobalFilter::Images,
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(img.hits.len(), 1);
        assert_eq!(img.hits[0].name.to_string_lossy(), "sunset.png");

        // Filter: Folders only
        let dirs = loaded.query(
            &GlobalSearchQuery {
                text: "rep".into(),
                filter: GlobalFilter::Folders,
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(dirs.hits.len(), 1);
        assert_eq!(dirs.hits[0].kind, EntryKind::Dir);

        // Hidden files excluded by default, included when show_hidden = true
        let hidden = loaded.query(
            &GlobalSearchQuery {
                text: "secret".into(),
                show_hidden: true,
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(hidden.hits.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn char_mask_is_case_insensitive_subset() {
        let name_mask = compute_char_mask(b"Invoice_2026-Final.PDF");
        let query_mask = compute_char_mask(b"inv26");
        assert_eq!(name_mask & query_mask, query_mask);

        let non_match = compute_char_mask(b"xyz");
        assert_ne!(name_mask & non_match, non_match);
    }
}
