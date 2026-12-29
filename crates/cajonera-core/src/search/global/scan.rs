//! Parallel directory scan: a work-stealing queue in three priority tiers, the platform
//! directory readers and the rules for what is never indexed.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::{Condvar, Mutex};

use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::segment::{SEGMENT_ENTRIES, SegmentBuilder};

/// Entries in the first segment of each worker. Later ones double up to
/// [`SEGMENT_ENTRIES`], so results appear at once without leaving many small segments.
const FIRST_SEGMENT_ENTRIES: usize = 4_096;

/// Directories below this depth are not scanned.
const MAX_SCAN_DEPTH: u16 = 48;

/// Where a scan starts, by priority.
#[derive(Clone, Debug, Default)]
pub struct IndexRoots {
    pub hot: Vec<PathBuf>,
    pub normal: Vec<PathBuf>,
    pub cold: Vec<PathBuf>,
    /// Directories that are roots themselves, so a scan from above does not repeat them.
    pub skip: Vec<PathBuf>,
}

impl IndexRoots {
    /// The whole PC: the home folder first, then other local drives, then the system.
    pub fn discover() -> Self {
        let mut roots = Self::default();
        if let Some(home) = crate::platform::home_dir()
            && home.is_dir()
        {
            roots.skip.push(home.clone());
            roots.hot.push(home);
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
                        roots.cold.push(drive.root);
                    } else {
                        // Secondary local drives usually hold user data, games or projects.
                        roots.normal.push(drive.root);
                    }
                }
            }
        }

        #[cfg(not(windows))]
        roots.cold.push(PathBuf::from("/"));

        roots
    }
}

/// Scan everything under `roots`. Workers pass each finished segment to `publish`.
pub(super) fn scan(
    mut roots: IndexRoots,
    cancel: &CancelToken,
    publish: &(impl Fn(Vec<u8>) + Sync),
) {
    let skip: Vec<String> = std::mem::take(&mut roots.skip)
        .iter()
        .map(|path| normalize_compare_key(path))
        .collect();
    let queue = WorkQueue::new(roots);
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, 8);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| worker_loop(&queue, &skip, cancel, publish));
        }
    });
}

/// How soon a directory is scanned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Tier {
    /// Immediate: Home top-level + Desktop, Documents, Downloads, Pictures, Projects...
    Hot,
    /// Normal: other non-hidden user directories and non-system drive folders.
    Normal,
    /// Background: dot-dirs, AppData, Windows, Program Files, node_modules, target, /usr...
    Cold,
}

impl Tier {
    pub(super) const fn from_bits(bits: u32) -> Option<Self> {
        match bits {
            0 => Some(Self::Hot),
            1 => Some(Self::Normal),
            2 => Some(Self::Cold),
            _ => None,
        }
    }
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
    fn new(roots: IndexRoots) -> Self {
        let queue = |roots: Vec<PathBuf>, tier| -> VecDeque<WorkItem> {
            roots
                .into_iter()
                .map(|path| WorkItem {
                    path,
                    depth: 0,
                    tier,
                })
                .collect()
        };
        let tiers = [
            queue(roots.hot, Tier::Hot),
            queue(roots.normal, Tier::Normal),
            queue(roots.cold, Tier::Cold),
        ];
        let total = tiers.iter().map(VecDeque::len).sum();
        Self {
            state: Mutex::new(WorkQueueState {
                tiers,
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
    queue: &WorkQueue,
    skip_set: &[String],
    cancel: &CancelToken,
    publish: &(impl Fn(Vec<u8>) + Sync),
) {
    let mut builder = SegmentBuilder::default();
    let mut segment_entries = FIRST_SEGMENT_ENTRIES;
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

            if builder.begin(&item.path, item.depth, item.tier).is_none() {
                continue;
            }

            let child_depth = item.depth.saturating_add(1);
            let parent_is_git = item
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(".git"));

            let mut on_child = |name: &str, kind: EntryKind, hidden: bool| -> bool {
                if cancel.is_cancelled() {
                    return false;
                }
                builder.add(name, kind, hidden);

                if kind == EntryKind::Dir && child_depth < MAX_SCAN_DEPTH {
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

            if builder.entry_count() >= segment_entries {
                publish(builder.finish());
                segment_entries = (segment_entries * 2).min(SEGMENT_ENTRIES);
            }
        }

        queue.push_and_maybe_release(&mut new_hot, &mut new_normal, &mut new_cold, true);
    }

    if !builder.is_empty() {
        publish(builder.finish());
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

#[inline]
pub(super) fn normalize_compare_key(path: &Path) -> String {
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
