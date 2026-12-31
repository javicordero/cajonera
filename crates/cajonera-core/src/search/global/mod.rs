//! PC-wide filename index and parallel query engine.
//!
//! The index is a set of immutable [segments](segment): each holds the listings of some
//! directories, is written once to its own file and is queried in place through a memory
//! map. Opening a saved index therefore reads only its directory tables, and the names
//! stay in the page cache, which the system reclaims when it needs memory.
//!
//! - **Scan** ([`scan`]): work-stealing workers read directories in three tiers. Personal
//!   folders come first, then the rest of the home folder and other local drives, then
//!   system, hidden and dependency folders. Finished segments are searchable at once.
//! - **Query**: a 64-bit character mask per entry rejects most names without reading them.
//!   Paths are rebuilt only for path queries and for the best matches.
//! - **Ranking** ([`ranking`]): what is opened most is looked up in the index once, matched
//!   apart from the scan and merged with its best matches.
//! - **Refresh** ([`refresh`]): directories whose times did not change keep their listing;
//!   only the segments of the others are replaced.
//! - **Storage** ([`store`]): one file per segment plus a manifest replaced atomically.
//!
//! Browser, GPU, shader and crash caches are never scanned.

mod ranking;
mod refresh;
mod scan;
mod segment;
mod store;

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};

use crate::ids::CancelToken;
use crate::model::EntryKind;
use crate::usage::{UsageLog, unix_now};

use super::matcher::NameMatcher;

use ranking::{UsedEntries, place_score};
use refresh::Refresh;
use scan::{Rules, normalize_compare_key};
use segment::{Entry, Segment, push_name};
use store::IndexTimes;

pub use refresh::IndexChanges;
pub use scan::{IndexRoots, Tier};
pub use store::{IndexStore, IndexUpdate};

/// Default maximum number of ranked results returned per query.
pub const DEFAULT_GLOBAL_LIMIT: usize = 100;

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

/// Pre-classified coarse file category stored in 3 bits of the entry flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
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
    const fn from_bits(bits: u8) -> Self {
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
    /// What goes first. Without text, its entries are the results.
    pub usage: Arc<UsageLog>,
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
            usage: Arc::default(),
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

/// Thread-safe, progressively populated PC-wide filename index.
#[derive(Default)]
pub struct GlobalIndex {
    segments: RwLock<Vec<Arc<Segment>>>,
    indexed_entries: AtomicU64,
    indexing: AtomicBool,
    complete: AtomicBool,
    origin: Mutex<Origin>,
    /// The last [`UsageLog`] of a query, looked up in the segments.
    used: Mutex<Option<Arc<UsedEntries>>>,
}

/// Where the segments of an index come from.
#[derive(Clone, Copy, Default)]
struct Origin {
    /// The saved generation, or `None` if this index was never saved.
    id: Option<u64>,
    /// An incremental update may fail to save even when the base generation exists.
    dirty: bool,
    times: IndexTimes,
}

impl GlobalIndex {
    pub fn new() -> Self {
        Self::default()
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
        self.set_segments(Vec::new(), false);
    }

    /// Drop file mappings and heap-backed copies that can be reopened from disk.
    pub(crate) fn release_saved(&self) {
        let origin = *self.origin.lock();
        if origin.id.is_some() && !origin.dirty {
            self.clear();
        }
        *self.used.lock() = None;
    }

    fn set_segments(&self, segments: Vec<Arc<Segment>>, complete: bool) {
        let total = segments.iter().map(|s| u64::from(s.entry_count())).sum();
        *self.segments.write() = segments;
        self.indexed_entries.store(total, Ordering::Relaxed);
        self.complete.store(complete, Ordering::Release);
    }

    /// Atomically replace this index's segments with those built in `other`, so a
    /// refresh keeps serving the previous ones until it is done.
    pub fn replace_from(&self, other: &GlobalIndex) {
        let fresh = other.segments.read().clone();
        *self.origin.lock() = *other.origin.lock();
        self.set_segments(fresh, true);
        self.set_indexing(false);
    }

    fn publish(&self, segment: Segment) -> u64 {
        let count = u64::from(segment.entry_count());
        self.segments.write().push(Arc::new(segment));
        self.indexed_entries.fetch_add(count, Ordering::Relaxed) + count
    }

    /// Serve the index saved in `store`. On error the current contents stay.
    pub fn load(&self, store: &IndexStore) -> io::Result<u64> {
        let saved = store.load()?;
        *self.origin.lock() = Origin {
            id: Some(saved.id),
            dirty: false,
            times: saved.times,
        };
        self.set_segments(saved.segments, true);
        Ok(self.indexed_entries.load(Ordering::Relaxed))
    }

    /// Make the current contents the saved index.
    pub fn save(&self, update: &IndexUpdate) -> io::Result<()> {
        let times = self.origin.lock().times;
        let id = update.commit(&self.segments.read().clone(), times)?;
        let mut origin = self.origin.lock();
        origin.id = Some(id);
        origin.dirty = false;
        Ok(())
    }

    /// Whether `store` still holds the generation served here, and not one that another
    /// process saved later. An index that was never saved has nothing to compare.
    pub fn is_current(&self, store: &IndexStore) -> bool {
        let id = self.origin.lock().id;
        id.is_none() || id == store.current_id()
    }

    /// Time since the directories of `tier` were last compared with the disk.
    pub fn age(&self, tier: Tier) -> Duration {
        since(self.origin.lock().times.checked[tier as usize])
    }

    /// Time since the last full scan.
    pub fn build_age(&self) -> Duration {
        since(self.origin.lock().times.built)
    }

    /// Compare every directory of `tier` with the disk and replace only the segments that
    /// changed. Returns whether any did. An error, which includes a cancellation, leaves
    /// the index as it was.
    pub fn refresh_tier(
        &self,
        tier: Tier,
        roots: &IndexRoots,
        update: Option<&IndexUpdate>,
        cancel: &CancelToken,
    ) -> io::Result<bool> {
        let started = unix_now();
        let starts = roots.items().filter(|root| root.tier == tier).collect();
        let changed = self.refresh(roots, update, cancel, |refresh| refresh.tier(tier, starts))?;
        self.origin.lock().times.checked[tier as usize] = started;
        Ok(changed)
    }

    /// Bring the places in `changes` up to date, like [`Self::refresh_tier`].
    pub fn apply_changes(
        &self,
        changes: &IndexChanges,
        roots: &IndexRoots,
        update: Option<&IndexUpdate>,
        cancel: &CancelToken,
    ) -> io::Result<bool> {
        self.refresh(roots, update, cancel, |refresh| refresh.changes(changes))
    }

    fn refresh(
        &self,
        roots: &IndexRoots,
        update: Option<&IndexUpdate>,
        cancel: &CancelToken,
        run: impl FnOnce(&mut Refresh) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let mut refresh = Refresh {
            segments: self.segments.read().clone(),
            rules: Rules::new(roots),
            update,
            cancel,
        };
        let changed = run(&mut refresh)?;
        if changed {
            self.origin.lock().dirty = true;
            self.set_segments(refresh.segments, true);
        }
        Ok(changed)
    }

    /// Read every saved segment once and compare its checksum. Damaged names never panic,
    /// but the index should then be rebuilt.
    pub fn verify(&self, store: &IndexStore, cancel: &CancelToken) -> bool {
        store.verify(&self.segments.read().clone(), cancel)
    }

    /// Build (or rebuild) the index over `roots`, streaming segments as they finish. They
    /// go to files of `update`, or stay in memory without one.
    ///
    /// Calls `on_progress(indexed_entries)` when new segments publish.
    /// Cooperative cancellation via `cancel`.
    pub fn build(
        &self,
        roots: &IndexRoots,
        update: Option<&IndexUpdate>,
        cancel: &CancelToken,
        on_progress: impl Fn(u64) + Send + Sync,
    ) {
        self.clear();
        self.set_indexing(true);
        let now = unix_now();
        *self.origin.lock() = Origin {
            id: None,
            dirty: false,
            times: IndexTimes {
                built: now,
                checked: [now; 3],
            },
        };
        let rules = Rules::new(roots);
        scan::scan(roots.items().collect(), &rules, cancel, &|bytes| {
            let segment = match update {
                Some(update) => update.write(bytes),
                None => Segment::from_memory(bytes),
            };
            match segment {
                Ok(segment) => on_progress(self.publish(segment)),
                Err(error) => tracing::warn!(%error, "dropped a global index segment"),
            }
        });
        self.set_indexing(false);
        self.complete
            .store(!cancel.is_cancelled(), Ordering::Release);
    }

    /// The segments to query. One whose file was shortened by someone else can no longer
    /// be read, so it is dropped and the index counts as incomplete until it is rebuilt.
    fn readable_segments(&self) -> Vec<Arc<Segment>> {
        let mut segments = self.segments.read().clone();
        let before = segments.len();
        segments.retain(|segment| segment.is_intact());
        if segments.len() < before {
            tracing::warn!("a global index file was shortened; the index will be rebuilt");
            self.set_segments(segments.clone(), false);
        }
        segments
    }

    /// The entries of `usage` that the index has. They are looked up again only when
    /// either of them changed. `None` if there are none to look up.
    fn used_entries(
        &self,
        segments: &[Arc<Segment>],
        usage: &Arc<UsageLog>,
    ) -> Option<Arc<UsedEntries>> {
        if usage.is_empty() {
            return None;
        }
        let mut known = self.used.lock();
        if let Some(used) = known.as_ref().filter(|used| used.is_for(segments, usage)) {
            return Some(Arc::clone(used));
        }
        let used = Arc::new(UsedEntries::find(segments, usage));
        *known = Some(Arc::clone(&used));
        Some(used)
    }

    /// The paths of `usage` that the index has.
    pub(crate) fn used_paths(&self, usage: &Arc<UsageLog>) -> Vec<PathBuf> {
        let used = self.used_entries(&self.readable_segments(), usage);
        used.map_or_else(Vec::new, |used| used.paths().cloned().collect())
    }

    /// Query the index in parallel, returning the top `query.limit` ranked matches. Without
    /// text, they are the entries of `query.usage`, by weight.
    pub fn query(&self, query: &GlobalSearchQuery, cancel: &CancelToken) -> GlobalSearchResult {
        let started = Instant::now();
        let trimmed = query.text.trim();
        let result = |hits, total_matches| GlobalSearchResult {
            hits,
            total_matches,
            indexed_entries: self.indexed_entries.load(Ordering::Relaxed),
            elapsed_us: started.elapsed().as_micros() as u64,
            indexing: self.indexing.load(Ordering::Relaxed),
        };

        let limit = query.limit.clamp(1, 500);
        let is_path_query = trimmed.contains(['/', '\\']);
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
        let combined_mask = tokens
            .iter()
            .filter_map(|token| {
                if is_path_query {
                    token.rsplit('/').next()
                } else {
                    Some(*token)
                }
            })
            .fold(0u64, |mask, part| mask | compute_char_mask(part.as_bytes()));
        let last_part = tokens
            .iter()
            .filter_map(|token| token.rsplit('/').next())
            .find(|part| !part.is_empty());
        let scan = SegmentQuery {
            tokens: &tokens,
            last_part,
            combined_mask,
            is_path_query,
            filter: query.filter,
            show_hidden: query.show_hidden,
            smart_case: query.smart_case,
            limit,
            cancel,
        };

        let segments = self.readable_segments();
        let used = self.used_entries(&segments, &query.usage);
        let active = query
            .active_dir
            .as_ref()
            .map(|path| normalize_compare_key(path));
        let active = active.as_deref();
        if trimmed.is_empty() {
            let (hits, total) = used
                .map(|used| scan.most_used(&used, active))
                .unwrap_or_default();
            return result(hits, total);
        }
        let found = crate::batch::filter_map(&segments, |_, segment| Some(scan.run(segment)));
        if cancel.is_cancelled() {
            return result(Vec::new(), 0);
        }

        // Merge the per-segment top-K heaps into one global top-K heap.
        let mut total_matches = 0;
        let mut merged: BinaryHeap<Reverse<(u32, usize, u32)>> =
            BinaryHeap::with_capacity(limit + 1);
        for (index, (heap, matches)) in found.into_iter().enumerate() {
            total_matches += matches;
            for Reverse((score, entry)) in heap {
                if merged.len() < limit {
                    merged.push(Reverse((score, index, entry)));
                } else if merged.peek().is_some_and(|lowest| score > lowest.0.0) {
                    merged.pop();
                    merged.push(Reverse((score, index, entry)));
                }
            }
        }

        // Rebuild paths only for the winning entries.
        let best = merged
            .into_iter()
            .map(|Reverse((_, index, at))| (index, at));
        let hits = scan.rank(query_str, active, &segments, best, used.as_deref());
        result(hits, total_matches)
    }
}

/// Time since `seconds` after the Unix epoch, or forever if the clock went back.
fn since(seconds: u64) -> Duration {
    unix_now()
        .checked_sub(seconds)
        .map_or(Duration::MAX, Duration::from_secs)
}

/// One query as every segment runs it.
struct SegmentQuery<'a> {
    tokens: &'a [&'a str],
    /// The last name of a path query, which has to be in the name of the entry.
    last_part: Option<&'a str>,
    combined_mask: u64,
    is_path_query: bool,
    filter: GlobalFilter,
    show_hidden: bool,
    smart_case: bool,
    limit: usize,
    cancel: &'a CancelToken,
}

impl SegmentQuery<'_> {
    fn matchers(&self) -> Vec<NameMatcher> {
        self.tokens
            .iter()
            .map(|token| NameMatcher::new(token, self.smart_case))
            .collect()
    }

    /// Whether the characters, the filter and the hidden flag let `entry` match.
    #[inline]
    fn admits(&self, entry: Entry) -> bool {
        (self.show_hidden || !entry.is_hidden())
            && (entry.char_mask & self.combined_mask) == self.combined_mask
            && entry.matches_filter(self.filter)
    }

    /// How well `name` matches. A path query matches `path` instead, which has `/`
    /// between names and is only asked for when the name lets it match.
    #[inline]
    fn score<'p>(
        &self,
        matchers: &mut [NameMatcher],
        name: &str,
        path: impl FnOnce() -> &'p str,
    ) -> Option<u32> {
        if !self.is_path_query {
            return score_all_tokens(matchers, name);
        }
        let last_part = self.last_part;
        if last_part.is_some_and(|part| !contains_ignore_ascii_case(name, part)) {
            return None;
        }
        let path = path();
        self.tokens
            .iter()
            .all(|token| contains_ignore_ascii_case(path, token))
            .then(|| score_all_tokens(matchers, path))?
    }

    /// The best entries of `segment` with their scores, and how many matched.
    fn run(&self, segment: &Segment) -> (BinaryHeap<Reverse<(u32, u32)>>, u64) {
        let mut heap = BinaryHeap::with_capacity(self.limit + 1);
        let mut matches = 0u64;
        let mut matchers = self.matchers();
        let mut path = String::new();
        let mut since_check = 0usize;
        for listing in segment.listings() {
            since_check += 1;
            if since_check >= 256 {
                since_check = 0;
                if self.cancel.is_cancelled() {
                    break;
                }
            }
            // Length of the directory path in `path`, once an entry needs it.
            let mut dir_len = None;
            for (index, entry) in (listing.first_entry..).zip(segment.entries(listing)) {
                if (index & 4095) == 4095 && self.cancel.is_cancelled() {
                    return (heap, matches);
                }
                if !self.admits(entry) {
                    continue;
                }
                let name = entry.name();
                let (path, dir_len) = (&mut path, &mut dir_len);
                let score = self.score(&mut matchers, name, move || {
                    let len = *dir_len.get_or_insert_with(|| {
                        path.clear();
                        segment.push_dir_path(listing.dir, '/', path);
                        path.len()
                    });
                    path.truncate(len);
                    push_name(name, '/', path);
                    path.as_str()
                });
                let Some(score) = score else {
                    continue;
                };
                matches += 1;
                let score = place_score(score, listing);
                if heap.len() < self.limit {
                    heap.push(Reverse((score, index)));
                } else if heap.peek().is_some_and(|lowest| score > lowest.0.0) {
                    heap.pop();
                    heap.push(Reverse((score, index)));
                }
            }
        }
        (heap, matches)
    }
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
    use std::path::Path;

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

    fn search(index: &GlobalIndex, text: &str) -> Vec<String> {
        let query = GlobalSearchQuery {
            text: text.into(),
            show_hidden: true,
            ..Default::default()
        };
        let result = index.query(&query, &CancelToken::default());
        assert_eq!(result.hits.len() as u64, result.total_matches);
        let names = |hit: &GlobalHit| hit.name.to_string_lossy().into_owned();
        result.hits.iter().map(names).collect()
    }

    fn roots(root: &Path) -> IndexRoots {
        IndexRoots {
            hot: vec![root.to_path_buf()],
            ..Default::default()
        }
    }

    /// Index `root` into `store`, as a finished refresh leaves it.
    fn save_index(root: &Path, store: &IndexStore) -> GlobalIndex {
        let index = GlobalIndex::new();
        let update = store.begin_update().unwrap();
        index.build(&roots(root), Some(&update), &CancelToken::default(), |_| {});
        index.save(&update).unwrap();
        index
    }

    fn segment_files(dir: &Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(dir).unwrap().flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "bin"))
            .collect()
    }

    /// Replace a segment file as damage would, whatever its permissions.
    fn overwrite(path: &Path, bytes: &[u8]) {
        let _ = std::fs::remove_file(path);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn idle_release_keeps_unsaved_builds_and_incremental_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("files");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("first.txt"), b"").unwrap();
        let cancel = CancelToken::default();
        let memory = GlobalIndex::new();
        memory.build(&roots(&root), None, &cancel, |_| {});
        memory.release_saved();
        assert_eq!(search(&memory, "first"), ["first.txt"]);

        let store = IndexStore::new(dir.path().join("cache"));
        let index = save_index(&root, &store);
        let second = root.join("second.txt");
        std::fs::write(&second, b"").unwrap();
        let mut changes = IndexChanges::default();
        changes.entry(&second);
        assert!(
            index
                .apply_changes(&changes, &roots(&root), None, &cancel)
                .unwrap()
        );
        index.release_saved();
        assert_eq!(search(&index, "second"), ["second.txt"]);
    }

    #[test]
    fn damaged_or_missing_files_are_rejected_and_the_live_index_stays() {
        let root = make_tree("damaged");
        let dir = root.join(".index");
        let store = IndexStore::new(&dir);
        let index = GlobalIndex::new();
        assert!(index.load(&store).is_err());
        drop(save_index(&root, &store));

        index.load(&store).unwrap();
        assert!(index.verify(&store, &CancelToken::default()));
        let live = index.status();
        // Keep the contents in memory: Windows cannot replace a mapped file.
        let file = segment_files(&dir).remove(0);
        let valid = std::fs::read(&file).unwrap();
        *index.segments.write() = vec![Arc::new(Segment::from_memory(valid.clone()).unwrap())];

        for end in [0, 7, 47, 48, valid.len() / 2, valid.len() - 1] {
            overwrite(&file, &valid[..end]);
            assert!(index.load(&store).is_err(), "{end}");
        }
        // Damaged names open, because opening does not read them, and `verify` finds them.
        let mut bad = valid.clone();
        *bad.last_mut().unwrap() ^= 0x55;
        overwrite(&file, &bad);
        let damaged = GlobalIndex::new();
        damaged.load(&store).unwrap();
        assert!(!damaged.verify(&store, &CancelToken::default()));
        search(&damaged, "budget");
        drop(damaged);

        // A valid segment of another generation does not belong to this manifest.
        let mut other = segment::SegmentBuilder::default();
        other.begin(&root, 0, Tier::Hot, segment::UNKNOWN).unwrap();
        overwrite(&file, &other.finish());
        assert!(index.load(&store).is_err());
        std::fs::remove_file(&file).unwrap();
        assert!(index.load(&store).is_err());

        let manifest = dir.join("manifest.json");
        overwrite(&file, &valid);
        assert!(index.load(&store).is_ok());
        let text = std::fs::read_to_string(&manifest).unwrap();
        for bad in [
            text[..text.len() / 2].to_owned(),
            text.replace("\"version\":2", "\"version\":999"),
            text.replace("seg-", "../seg-"),
        ] {
            std::fs::write(&manifest, bad).unwrap();
            assert!(index.load(&store).is_err());
        }
        assert_eq!(index.status(), live);
        assert_eq!(search(&index, "budget-2026"), ["budget-2026.pdf"]);
        drop(index);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_generation_replaces_the_mapped_one_and_deletes_its_files() {
        let root = make_tree("generations");
        let dir = root.join("cache/global-index.v2");
        let store = IndexStore::new(&dir);
        let old_cache = root.join("cache/global-index.v1.bin");
        std::fs::create_dir_all(root.join("cache")).unwrap();
        std::fs::write(&old_cache, b"CAJIDX01").unwrap();

        let index = save_index(&root, &store);
        assert!(!old_cache.exists(), "the old format is not read again");
        #[cfg(any(windows, target_os = "linux"))]
        assert!(index.segments.read().iter().all(|s| s.is_mapped()));
        let first = segment_files(&dir);

        // Another process can read the index, but not write it, during an update.
        std::fs::write(root.join("Documents/budget-2027.pdf"), b"pdf").unwrap();
        let update = store.begin_update().unwrap();
        assert!(store.begin_update().is_none());
        let reader = GlobalIndex::new();
        reader.load(&store).unwrap();
        let staging = GlobalIndex::new();
        let cancel = CancelToken::default();
        staging.build(&roots(&root), Some(&update), &cancel, |_| {});
        assert_eq!(search(&index, "budget-202"), ["budget-2026.pdf"]);
        staging.save(&update).unwrap();
        index.replace_from(&staging);
        drop((staging, update));
        assert_eq!(search(&index, "budget-202").len(), 2);
        assert_eq!(search(&reader, "budget-202"), ["budget-2026.pdf"]);
        drop(reader);

        // Without the reader, the next update can delete whatever Windows kept.
        drop(store.begin_update().unwrap());
        let second = segment_files(&dir);
        assert!(!second.is_empty() && second.iter().all(|file| !first.contains(file)));

        // An update that never finishes leaves the saved index as it was.
        let update = store.begin_update().unwrap();
        let abandoned = GlobalIndex::new();
        abandoned.build(&roots(&root), Some(&update), &cancel, |_| {});
        assert!(segment_files(&dir).len() > second.len());
        drop((abandoned, update));
        assert_eq!(segment_files(&dir), second);
        let loaded = GlobalIndex::new();
        loaded.load(&store).unwrap();
        assert_eq!(search(&loaded, "budget-202").len(), 2);
        drop((index, loaded));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_shortened_file_leaves_the_index_instead_of_crashing_the_query() {
        use std::os::unix::fs::PermissionsExt;
        let root = make_tree("shortened");
        let store = IndexStore::new(root.join(".index"));
        let index = save_index(&root, &store);
        for file in segment_files(&root.join(".index")) {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            let file = std::fs::File::options().write(true).open(&file).unwrap();
            file.set_len(10).unwrap();
        }
        assert!(search(&index, "budget").is_empty());
        assert!(!index.status().complete);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn indexes_and_queries_with_filters_ranking_and_disk_cache_roundtrip() {
        let root = make_tree("basic");
        let store = IndexStore::new(root.join(".index"));
        let index = save_index(&root, &store);
        let cancel = CancelToken::default();
        assert!(index.status().complete);
        assert!(index.status().indexed_entries >= 8);

        // GPUCache junk must be pruned; Documents/Reports/budget-2026.pdf outranks node_modules.
        let query = |index: &GlobalIndex, text: &str, filter| {
            let query = GlobalSearchQuery {
                text: text.into(),
                filter,
                ..Default::default()
            };
            index.query(&query, &cancel).hits
        };
        let hits = query(&index, "budget", GlobalFilter::All);
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].path,
            root.join("Documents")
                .join("Reports")
                .join("budget-2026.pdf")
        );

        let loaded = GlobalIndex::new();
        let count = loaded.load(&store).unwrap();
        assert_eq!(count, index.status().indexed_entries);
        let hits = query(&loaded, "Reports/budget", GlobalFilter::All);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "budget-2026.pdf");
        let hits = query(&loaded, "sun", GlobalFilter::Images);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "sunset.png");
        let hits = query(&loaded, "rep", GlobalFilter::Folders);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, EntryKind::Dir);

        // Hidden files only appear on request.
        assert!(query(&loaded, "secret", GlobalFilter::All).is_empty());
        assert_eq!(search(&loaded, "secret"), [".secret-budget.txt"]);
        drop((index, loaded));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An indexed folder and the use of what is in it.
    struct Ranked {
        dir: tempfile::TempDir,
        index: GlobalIndex,
        usage: UsageLog,
    }

    impl Ranked {
        fn new(files: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for file in files {
                let path = dir.path().join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"").unwrap();
            }
            let index = GlobalIndex::new();
            let cancel = CancelToken::default();
            index.build(&roots(dir.path()), None, &cancel, |_| {});
            Self {
                dir,
                index,
                usage: UsageLog::default(),
            }
        }

        /// `uses` openings of `file`, `days` ago.
        fn open(&mut self, file: &str, uses: usize, days: u64) {
            let path = self.dir.path().join(file);
            for _ in 0..uses {
                let time = unix_now() - days * 86_400;
                assert!(self.usage.record(&path, path.is_dir(), time));
            }
        }

        fn find(&self, query: GlobalSearchQuery) -> Vec<String> {
            let query = GlobalSearchQuery {
                usage: Arc::new(self.usage.clone()),
                ..query
            };
            let result = self.index.query(&query, &CancelToken::default());
            let relative = |hit: &GlobalHit| {
                let path = hit.path.strip_prefix(self.dir.path()).unwrap();
                path.to_string_lossy().replace('\\', "/")
            };
            result.hits.iter().map(relative).collect()
        }

        fn names(&self, text: &str) -> Vec<String> {
            self.find(GlobalSearchQuery {
                text: text.into(),
                ..Default::default()
            })
        }
    }

    #[test]
    fn what_is_opened_most_goes_first_among_similar_names() {
        let mut lab = Ranked::new(&["inform.md", "info.txt", "informe-anual.docx", "infra.log"]);
        let before = lab.names("inf");
        assert_eq!(before[0], "info.txt");
        assert_eq!(before.last().unwrap(), "informe-anual.docx");

        // One use is enough here. More of them, or more recent ones, go higher.
        lab.open("informe-anual.docx", 1, 0);
        assert_eq!(lab.names("inf")[0], "informe-anual.docx");
        lab.open("infra.log", 3, 0);
        assert_eq!(lab.names("inf")[..2], ["infra.log", "informe-anual.docx"]);
        lab.usage.clear();
        lab.open("infra.log", 3, 60);
        lab.open("informe-anual.docx", 1, 0);
        assert_eq!(lab.names("inf")[..2], ["informe-anual.docx", "infra.log"]);
        // Nothing is lost or repeated.
        let mut all = lab.names("inf");
        all.sort();
        let mut sorted = before;
        sorted.sort();
        assert_eq!(all, sorted);
    }

    #[test]
    fn a_habit_passes_one_kind_of_match_but_never_an_exact_name() {
        let files = [
            "plan",
            "plans.txt",
            "my-plan.txt",
            "explanation.txt",
            "p-l-a-n.txt",
        ];
        let mut lab = Ranked::new(&files);
        assert_eq!(lab.names("plan"), files);
        // A couple of uses do not pass a better match.
        lab.open("my-plan.txt", 2, 0);
        assert_eq!(lab.names("plan"), files);
        lab.open("my-plan.txt", 3, 0);
        assert_eq!(lab.names("plan")[..2], ["plan", "my-plan.txt"]);

        // Text inside a word passes the start of a word, but not the start of the name.
        lab.usage.clear();
        lab.open("explanation.txt", 500, 0);
        assert_eq!(
            lab.names("plan")[..4],
            ["plan", "plans.txt", "explanation.txt", "my-plan.txt"]
        );
        // Scattered letters pass nothing.
        lab.usage.clear();
        lab.open("p-l-a-n.txt", 500, 0);
        assert_eq!(lab.names("plan"), files);
    }

    #[test]
    fn exact_names_with_spaces_and_exact_paths_win_too() {
        let mut lab = Ranked::new(&["annual report.pdf", "annual report.pdf.bak"]);
        lab.open("annual report.pdf.bak", 500, 0);
        assert_eq!(lab.names("annual report.pdf")[0], "annual report.pdf");

        let mut lab = Ranked::new(&["app/src/main.rs", "lib/src/main.rs", "lib/src/main.rs.bak"]);
        lab.open("lib/src/main.rs.bak", 500, 0);
        assert_eq!(lab.names("src/main.rs")[2], "lib/src/main.rs.bak");
        // Among several exact ones, the used one.
        lab.open("lib/src/main.rs", 1, 0);
        assert_eq!(lab.names("src/main.rs")[0], "lib/src/main.rs");
    }

    #[test]
    fn a_habit_shows_even_when_the_best_matches_fill_the_limit() {
        let files: Vec<String> = (0..DEFAULT_GLOBAL_LIMIT + 50)
            .map(|i| format!("a{i}.txt"))
            .chain(["archive of the whole year.txt".to_owned()])
            .collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut lab = Ranked::new(&files);
        let habit = files.last().unwrap();
        assert!(!lab.names("a").contains(&(*habit).to_owned()));
        lab.open(habit, 1, 0);
        let names = lab.names("a");
        assert_eq!(names[0], *habit);
        assert_eq!(names.len(), DEFAULT_GLOBAL_LIMIT);
    }

    #[test]
    fn with_nothing_typed_the_most_used_that_still_exist_are_proposed() {
        let mut lab = Ranked::new(&["Work/plan.md", "photo.png", ".secret.txt", "other.txt"]);
        assert!(lab.names("").is_empty());
        lab.open("photo.png", 1, 0);
        lab.open("Work", 2, 0);
        lab.open("Work/plan.md", 3, 0);
        lab.open(".secret.txt", 9, 0);
        lab.open("deleted.txt", 9, 0);
        assert_eq!(lab.names("  "), ["Work/plan.md", "Work", "photo.png"]);
        let find = |filter, show_hidden, limit| {
            lab.find(GlobalSearchQuery {
                filter,
                show_hidden,
                limit,
                ..Default::default()
            })
        };
        assert_eq!(find(GlobalFilter::Folders, false, 9), ["Work"]);
        assert_eq!(find(GlobalFilter::Images, false, 9), ["photo.png"]);
        assert_eq!(find(GlobalFilter::All, true, 1), [".secret.txt"]);
        // Going to the folder on screen is no proposal.
        let in_work = GlobalSearchQuery {
            active_dir: Some(lab.dir.path().join("Work")),
            ..Default::default()
        };
        assert_eq!(lab.find(in_work), ["Work/plan.md", "photo.png"]);
        // A used file obeys the filter and the hidden flag in a search too.
        assert!(lab.names("secret").is_empty());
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
