//! Parallel directory scan: a work-stealing queue in three priority tiers, the platform
//! directory readers and the rules for what is never indexed.
//!
//! Each directory is stamped just before it is read. File systems update the times of a
//! directory whenever a name in it appears, disappears or changes, so an equal stamp later
//! means the same names without reading them. A directory that changed in the last
//! [`RACY_NS`] gets no stamp: another change could still land on the same clock tick.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};

use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::segment::{SEGMENT_ENTRIES, SegmentBuilder, UNKNOWN};

/// Entries in the first segment of each worker. Later ones double up to
/// [`SEGMENT_ENTRIES`], so results appear at once without leaving many small segments.
const FIRST_SEGMENT_ENTRIES: usize = 4_096;

/// Directories below this depth are not scanned.
const MAX_SCAN_DEPTH: u16 = 48;

/// Changes this recent leave a directory without a stamp. FAT and some network file
/// systems only keep even seconds.
pub(super) const RACY_NS: u64 = 2_000_000_000;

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
    pub(super) fn items(&self) -> impl Iterator<Item = WorkItem> {
        [
            (&self.hot, Tier::Hot),
            (&self.normal, Tier::Normal),
            (&self.cold, Tier::Cold),
        ]
        .into_iter()
        .flat_map(|(roots, tier)| {
            roots.iter().map(move |path| WorkItem {
                path: path.clone(),
                depth: 0,
                tier,
            })
        })
    }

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

/// What a scan leaves out, and which directories can be stamped.
pub(super) struct Rules {
    skip: Vec<String>,
    /// Drives whose file system does not keep directory times up to date, such as exFAT.
    #[cfg(windows)]
    untimed: Vec<PathBuf>,
}

/// What became of a directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DirState {
    /// Deleted, or something else has its name now.
    Gone,
    /// Its stamp, which is [`UNKNOWN`] if it cannot be compared.
    Present(u64),
}

impl Rules {
    pub fn new(roots: &IndexRoots) -> Self {
        Self {
            skip: roots
                .skip
                .iter()
                .map(|path| normalize_compare_key(path))
                .collect(),
            #[cfg(windows)]
            untimed: [&roots.hot, &roots.normal, &roots.cold]
                .into_iter()
                .flatten()
                .filter(|root| {
                    !cajonera_winshare::volumes::local_volume_details(root)
                        .is_some_and(|(fs, _)| matches!(fs.as_str(), "NTFS" | "ReFS"))
                })
                .cloned()
                .collect(),
        }
    }

    /// The scan of one child directory, unless it is left out.
    pub fn child(&self, parent: &WorkItem, name: &str, hidden: bool) -> Option<WorkItem> {
        let depth = parent.depth + 1;
        if depth >= MAX_SCAN_DEPTH || is_always_skipped_dir_name(name) {
            return None;
        }
        if matches!(name, "objects" | "logs" | "refs")
            && parent
                .path
                .file_name()
                .is_some_and(|parent| parent.eq_ignore_ascii_case(".git"))
        {
            return None;
        }
        let path = parent.path.join(name);
        if is_always_skipped_path(&path) {
            return None;
        }
        if !self.skip.is_empty() && self.skip.contains(&normalize_compare_key(&path)) {
            return None;
        }
        Some(WorkItem {
            path,
            depth,
            tier: classify_child_tier(parent.tier, parent.depth, name, hidden),
        })
    }

    /// Read the directory of `item`. Returns the stamp it had just before.
    fn read(
        &self,
        item: &WorkItem,
        reader: &mut DirReader,
        on_child: &mut impl FnMut(&str, EntryKind, bool) -> bool,
    ) -> io::Result<u64> {
        #[cfg(windows)]
        {
            // The enumeration brings the times along, except for a drive root.
            let times = reader.read(&item.path, on_child)?;
            Ok(times.map_or(UNKNOWN, |times| self.stamp(&item.path, times)))
        }
        #[cfg(not(windows))]
        {
            let state = self.state(item, reader);
            reader.read(&item.path, on_child)?;
            match state {
                DirState::Present(stamp) => Ok(stamp),
                DirState::Gone => Err(io::ErrorKind::NotFound.into()),
            }
        }
    }

    /// The state of the directory of `item`. Errors that do not prove it is gone, such as a
    /// denied permission, leave it present but unknown.
    pub fn state(&self, item: &WorkItem, reader: &mut DirReader) -> DirState {
        // A root may be a link itself; links below are never followed.
        let is_root = item.depth == 0;
        #[cfg(windows)]
        let found = cajonera_winshare::fast_scan::dir_times(&item.path, &mut reader.scratch)
            .map(|times| (times.is_dir && (is_root || !times.is_symlink), times));
        #[cfg(not(windows))]
        let found = {
            let _ = reader;
            let meta = if is_root {
                std::fs::metadata(&item.path)
            } else {
                std::fs::symlink_metadata(&item.path)
            };
            meta.map(|meta| (meta.is_dir(), meta))
        };
        match found {
            Ok((true, times)) => DirState::Present(self.stamp(&item.path, times)),
            Ok((false, _)) => DirState::Gone,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                DirState::Gone
            }
            Err(_) => DirState::Present(UNKNOWN),
        }
    }

    #[cfg(windows)]
    fn stamp(&self, path: &Path, times: cajonera_winshare::fast_scan::DirTimes) -> u64 {
        // From 1601 to 1970 in the units of Windows file times.
        const EPOCH: u64 = 116_444_736_000_000_000;
        if self.untimed.iter().any(|root| path.starts_with(root)) {
            return UNKNOWN;
        }
        let changed = times.written.saturating_sub(EPOCH).saturating_mul(100);
        // The creation time tells a replaced directory from the one before.
        make_stamp(changed, [times.written, times.created, 0])
    }

    #[cfg(not(windows))]
    fn stamp(&self, _: &Path, meta: std::fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        let ns = |secs: i64, nanos: i64| {
            (secs.max(0) as u64)
                .saturating_mul(1_000_000_000)
                .saturating_add(nanos as u64)
        };
        let modified = ns(meta.mtime(), meta.mtime_nsec());
        // Unlike the modification time, no program can set this one back.
        let changed = ns(meta.ctime(), meta.ctime_nsec());
        make_stamp(modified.max(changed), [modified, changed, meta.ino()])
    }
}

/// Combine what identifies one state of a directory that last changed at `changed`, in
/// nanoseconds since the Unix epoch.
fn make_stamp(changed: u64, parts: [u64; 3]) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_nanos() as u64);
    // Some file systems have no times at all and report zero.
    if changed == 0 || changed.saturating_add(RACY_NS) > now {
        return UNKNOWN;
    }
    let stamp = parts
        .into_iter()
        .fold(0x2545_f491_4f6c_dd1d, |sum: u64, part| {
            (sum.rotate_left(29) ^ part).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        });
    stamp.max(UNKNOWN + 1)
}

/// Reads directories with buffers that are reused between them.
pub(super) struct DirReader {
    #[cfg(windows)]
    scratch: cajonera_winshare::fast_scan::ScanScratch,
    #[cfg(target_os = "linux")]
    buffer: Vec<u8>,
}

/// The times of a directory, where reading it returns them.
#[cfg(windows)]
type OwnTimes = Option<cajonera_winshare::fast_scan::DirTimes>;
#[cfg(not(windows))]
type OwnTimes = ();

impl DirReader {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            scratch: cajonera_winshare::fast_scan::ScanScratch::new(),
            #[cfg(target_os = "linux")]
            buffer: Vec::with_capacity(32_768),
        }
    }

    /// Call `on_child(name, kind, hidden)` for everything in `dir`, until it returns `false`.
    pub fn read(
        &mut self,
        dir: &Path,
        on_child: &mut impl FnMut(&str, EntryKind, bool) -> bool,
    ) -> io::Result<OwnTimes> {
        #[cfg(windows)]
        {
            cajonera_winshare::fast_scan::read_dir_fast(dir, &mut self.scratch, |name, entry| {
                let kind = if entry.is_symlink {
                    EntryKind::Symlink
                } else if entry.is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                on_child(name, kind, entry.is_hidden || name.starts_with('.'))
            })
        }
        #[cfg(target_os = "linux")]
        {
            read_dir_linux(dir, self.buffer.spare_capacity_mut(), on_child)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            read_dir_portable(dir, on_child)
        }
    }
}

/// Scans, state checks and rewrites share the disk with the rest of the application.
pub(super) fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, 8)
}

/// Scan everything under `items`. Workers pass each finished segment to `publish`.
pub(super) fn scan(
    items: Vec<WorkItem>,
    rules: &Rules,
    cancel: &CancelToken,
    publish: &(impl Fn(Vec<u8>) + Sync),
) {
    let queue = WorkQueue::new(items);
    std::thread::scope(|scope| {
        for _ in 0..worker_count() {
            scope.spawn(|| worker_loop(&queue, rules, cancel, publish));
        }
    });
}

/// How soon a directory is scanned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tier {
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

/// A directory to scan, `depth` levels below its root.
pub(super) struct WorkItem {
    pub path: PathBuf,
    pub depth: u16,
    pub tier: Tier,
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
    fn new(items: Vec<WorkItem>) -> Self {
        let total = items.len();
        let mut tiers: [VecDeque<WorkItem>; 3] = Default::default();
        for item in items {
            tiers[item.tier as usize].push_back(item);
        }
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
    rules: &Rules,
    cancel: &CancelToken,
    publish: &(impl Fn(Vec<u8>) + Sync),
) {
    let mut builder = SegmentBuilder::default();
    let mut segment_entries = FIRST_SEGMENT_ENTRIES;
    let mut local: VecDeque<WorkItem> = VecDeque::with_capacity(64);
    let mut new_hot: Vec<WorkItem> = Vec::with_capacity(64);
    let mut new_normal: Vec<WorkItem> = Vec::with_capacity(64);
    let mut new_cold: Vec<WorkItem> = Vec::with_capacity(64);
    let mut reader = DirReader::new();
    while queue.pop_batch(&mut local, cancel) {
        while let Some(item) = local.pop_front() {
            if cancel.is_cancelled() {
                local.clear();
                break;
            }

            if builder
                .begin(&item.path, item.depth, item.tier, UNKNOWN)
                .is_none()
            {
                continue;
            }
            let read = rules.read(&item, &mut reader, &mut |name, kind, hidden| {
                if cancel.is_cancelled() {
                    return false;
                }
                builder.add(name, kind, hidden);
                if kind == EntryKind::Dir
                    && let Some(child) = rules.child(&item, name, hidden)
                {
                    match child.tier {
                        Tier::Hot => new_hot.push(child),
                        Tier::Normal => new_normal.push(child),
                        Tier::Cold => new_cold.push(child),
                    }
                }
                true
            });
            // An unreadable directory stays empty and without a stamp: its times may not tell
            // when it becomes readable.
            if let Ok(stamp) = read {
                builder.set_stamp(stamp);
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
) -> io::Result<()> {
    use rustix::fs::{FileType, Mode, OFlags, RawDir, open};

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW);

    let fd = open(dir, FLAGS, Mode::empty())?;
    let mut raw_dir = RawDir::new(&fd, buf);
    while let Some(entry) = raw_dir.next() {
        let entry = entry?;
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
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read_dir_portable(
    dir: &Path,
    on_child: &mut impl FnMut(&str, EntryKind, bool) -> bool,
) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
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
    Ok(())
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
    // Cajonera's Secret Folder plaintext cache: decrypted files must
    // never enter the global index (their hashed cache names would
    // still leak vault structure next to the user's other files).
    {
        let names: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        if names
            .windows(2)
            .any(|pair| (pair[0] == "cajonera" || pair[0] == "cajonera-dev") && pair[1] == "secret")
        {
            return true;
        }
    }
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
