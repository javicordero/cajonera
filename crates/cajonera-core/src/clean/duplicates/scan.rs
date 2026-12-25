//! The search: walk one folder, then compare only files that share their size.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rayon::prelude::*;

use super::read::{self, ReadError, Reading};
use super::{
    Digest, DuplicateCopy, DuplicateOptions, DuplicateOutcome, DuplicateProgress, DuplicateSet,
    DuplicateSummary, on_reader_pool,
};

/// First block compared before reading whole files.
pub(super) const HEAD_BYTES: u64 = 64 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// Size groups compared at the same time.
const BATCH: usize = 32;

/// Search `root`, reporting each set as it is found. Size groups with the most to free are
/// compared first. `stop` is asked between entries and between read chunks.
pub fn scan_duplicates(
    root: &Path,
    options: &DuplicateOptions,
    stop: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(DuplicateProgress) + Sync),
    found: &(dyn Fn(DuplicateSet) + Sync),
) -> DuplicateSummary {
    let mut summary = DuplicateSummary::default();
    let listing = Throttle::new(progress);
    let Some(sizes) = list(root, options, stop, &listing, &mut summary) else {
        return summary;
    };

    let mut groups: Vec<(u64, Vec<PathBuf>)> = sizes
        .into_iter()
        .filter(|(_, paths)| paths.len() > 1)
        .collect();
    groups.sort_by_key(|(size, paths)| Reverse((potential(*size, paths.len()), *size)));

    let compare = Compare {
        stop,
        found,
        // Its own interval, so that a new phase shows at once.
        progress: &Throttle::new(progress),
        total: groups.iter().map(|(_, paths)| paths.len() as u64).sum(),
        max_sets: options.max_sets,
        done: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        unreadable: AtomicU64::new(0),
        cloud_only: AtomicU64::new(0),
        best: Mutex::new(Best::default()),
    };
    on_reader_pool(|| {
        for batch in groups.chunks(BATCH) {
            if stop() {
                break;
            }
            // Nothing from here on can beat the sets already kept.
            if let Some((size, paths)) = batch.first()
                && compare.is_settled(potential(*size, paths.len()))
            {
                compare.best.lock().dropped = true;
                break;
            }
            batch
                .par_iter()
                .for_each(|(size, paths)| compare.group(*size, paths));
        }
    });

    summary.unreadable += compare.unreadable.into_inner();
    summary.cloud_only += compare.cloud_only.into_inner();
    summary.more_sets = compare.best.into_inner().dropped;
    if stop() {
        summary.outcome = DuplicateOutcome::Cancelled;
    }
    summary
}

/// The most a size group can free.
fn potential(size: u64, files: usize) -> u64 {
    size.saturating_mul(files.saturating_sub(1) as u64)
}

/// Files under `root` by size; `None` when there is nothing to compare.
fn list(
    root: &Path,
    options: &DuplicateOptions,
    stop: &(dyn Fn() -> bool + Sync),
    progress: &Throttle<'_>,
    summary: &mut DuplicateSummary,
) -> Option<HashMap<u64, Vec<PathBuf>>> {
    // The folder the user picked may itself be a link; nothing below it is followed.
    let device = match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => device(&metadata),
        _ => {
            summary.outcome = DuplicateOutcome::FolderUnreadable;
            return None;
        }
    };
    let mut sizes: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut folders = vec![root.to_path_buf()];
    'folders: while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(_) if folder == root => {
                summary.outcome = DuplicateOutcome::FolderUnreadable;
                return None;
            }
            Err(_) => {
                summary.unreadable += 1;
                continue;
            }
        };
        for entry in entries {
            if stop() {
                summary.outcome = DuplicateOutcome::Cancelled;
                return None;
            }
            // Entry metadata never follows links, and on Windows it opens nothing.
            let Ok((entry, metadata)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                summary.unreadable += 1;
                continue;
            };
            // On Windows this also covers junctions and drives mounted in a folder.
            if metadata.is_symlink() || read::hidden(&entry.file_name(), &metadata) {
                continue;
            }
            let is_dir = metadata.is_dir();
            if !is_dir && (!metadata.is_file() || metadata.len() == 0) {
                continue;
            }
            if self::device(&metadata) != device {
                continue;
            }
            let path = entry.path();
            if is_dir && is_system_folder(&path) {
                continue;
            }
            if read::cloud_only(&metadata) {
                summary.cloud_only += 1;
                continue;
            }
            if is_dir {
                folders.push(path);
                continue;
            }
            if summary.files >= options.max_files as u64 {
                summary.more_files = true;
                break 'folders;
            }
            summary.files += 1;
            sizes.entry(metadata.len()).or_default().push(path);
            progress.send(|| DuplicateProgress::Listing {
                files: summary.files,
            });
        }
    }
    Some(sizes)
}

#[cfg(unix)]
fn device(metadata: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(metadata)
}

/// Windows drives mounted in a folder are reparse points, already skipped as links.
#[cfg(not(unix))]
fn device(_: &Metadata) -> u64 {
    0
}

/// Folders owned by the system, met when a whole drive is searched: identical files there
/// are needed where they are.
pub(super) fn is_system_folder(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent.parent().is_some() {
        return false;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if cfg!(windows) {
        [
            "Windows",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
            "Recovery",
            "$Recycle.Bin",
            "System Volume Information",
        ]
        .iter()
        .any(|system| name.eq_ignore_ascii_case(system))
    } else {
        matches!(
            &*name,
            "bin"
                | "boot"
                | "dev"
                | "etc"
                | "lib"
                | "lib32"
                | "lib64"
                | "nix"
                | "opt"
                | "proc"
                | "run"
                | "sbin"
                | "sys"
                | "usr"
                | "var"
        )
    }
}

/// Reclaimable bytes of the best sets so far.
#[derive(Default)]
struct Best {
    kept: BinaryHeap<Reverse<u64>>,
    dropped: bool,
}

struct Compare<'a> {
    stop: &'a (dyn Fn() -> bool + Sync),
    found: &'a (dyn Fn(DuplicateSet) + Sync),
    progress: &'a Throttle<'a>,
    total: u64,
    max_sets: usize,
    done: AtomicU64,
    bytes: AtomicU64,
    unreadable: AtomicU64,
    cloud_only: AtomicU64,
    best: Mutex<Best>,
}

impl Compare<'_> {
    /// Compare files that share one size.
    fn group(&self, size: u64, paths: &[PathBuf]) {
        let heads = self.split(
            size,
            paths.par_iter().map(PathBuf::as_path),
            Some(HEAD_BYTES),
        );
        for (_, same_head) in heads {
            let Some(copies) = self.separate_files(same_head) else {
                continue;
            };
            let same_content = if size <= HEAD_BYTES {
                let digest = copies[0].1.digest;
                vec![(digest, copies.into_iter().map(|(copy, _)| copy).collect())]
            } else {
                let by_path: HashMap<&Path, &DuplicateCopy> = copies
                    .iter()
                    .map(|(copy, _)| (copy.path.as_path(), copy))
                    .collect();
                self.split(size, copies.par_iter().map(|(c, _)| c.path.as_path()), None)
                    .into_iter()
                    .map(|(digest, files)| {
                        let copies = files
                            .iter()
                            .map(|(path, reading)| DuplicateCopy {
                                modified: reading.stamp.modified,
                                ..by_path[path].clone()
                            })
                            .collect();
                        (digest, copies)
                    })
                    .collect()
            };
            for (digest, copies) in same_content {
                self.offer(DuplicateSet::new(size, digest, copies));
            }
        }
    }

    /// Group files by the hash of their first `limit` bytes, or of all of them, dropping
    /// those without a match.
    fn split<'p>(
        &self,
        size: u64,
        paths: impl ParallelIterator<Item = &'p Path>,
        limit: Option<u64>,
    ) -> Vec<(Digest, Vec<(&'p Path, Reading)>)> {
        let readings: Vec<(&Path, Reading)> = paths
            .filter_map(|path| {
                let reading = self.read(size, path, limit);
                if limit.is_some() {
                    self.done.fetch_add(1, Ordering::Relaxed);
                }
                self.report();
                Some((path, reading?))
            })
            .collect();
        let mut groups: HashMap<Digest, Vec<(&Path, Reading)>> = HashMap::new();
        for (path, reading) in readings {
            groups
                .entry(reading.digest)
                .or_default()
                .push((path, reading));
        }
        groups.into_iter().filter(|(_, g)| g.len() > 1).collect()
    }

    fn read(&self, size: u64, path: &Path, limit: Option<u64>) -> Option<Reading> {
        let on_bytes = |bytes| {
            self.bytes.fetch_add(bytes, Ordering::Relaxed);
            self.report();
        };
        match read::digest(path, limit, self.stop, &on_bytes) {
            Ok(reading) if reading.stamp.size == size => return Some(reading),
            Err(ReadError::Cancelled) => {}
            Err(ReadError::CloudOnly) => {
                self.cloud_only.fetch_add(1, Ordering::Relaxed);
            }
            Ok(_) | Err(ReadError::Unusable) => {
                self.unreadable.fetch_add(1, Ordering::Relaxed);
            }
        }
        None
    }

    fn report(&self) {
        self.progress.send(|| DuplicateProgress::Comparing {
            done: self.done.load(Ordering::Relaxed),
            total: self.total,
            bytes: self.bytes.load(Ordering::Relaxed),
        });
    }

    /// Join the names of one file into one copy; `None` when a single file is left.
    fn separate_files(
        &self,
        mut files: Vec<(&Path, Reading)>,
    ) -> Option<Vec<(DuplicateCopy, Reading)>> {
        files.sort_by_key(|(path, _)| *path);
        let mut seen = HashMap::new();
        let mut copies: Vec<(DuplicateCopy, Reading)> = Vec::with_capacity(files.len());
        for (path, reading) in files {
            let Ok(id) = file_id::get_file_id(path) else {
                self.unreadable.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            if let Some(&index) = seen.get(&id) {
                let (first, _): &mut (DuplicateCopy, Reading) = &mut copies[index];
                first.other_names += 1;
                continue;
            }
            seen.insert(id, copies.len());
            copies.push((
                DuplicateCopy {
                    path: path.to_path_buf(),
                    modified: reading.stamp.modified,
                    other_names: 0,
                },
                reading,
            ));
        }
        for (copy, _) in &mut copies {
            copy.other_names = copy.other_names.max(other_links(&copy.path));
        }
        (copies.len() > 1).then_some(copies)
    }

    /// Whether the sets kept so far already beat anything that frees `bytes` or less.
    fn is_settled(&self, bytes: u64) -> bool {
        let best = self.best.lock();
        best.kept.len() >= self.max_sets && best.kept.peek().is_none_or(|least| least.0 >= bytes)
    }

    fn offer(&self, set: DuplicateSet) {
        let bytes = set.reclaimable();
        if bytes == 0 || (self.stop)() {
            return;
        }
        {
            let mut best = self.best.lock();
            if best.kept.len() >= self.max_sets {
                best.dropped = true;
                if best.kept.peek().is_none_or(|least| least.0 >= bytes) {
                    return;
                }
                best.kept.pop();
            }
            best.kept.push(Reverse(bytes));
        }
        (self.found)(set);
    }
}

/// Names of the file besides this one, also outside the searched folder.
#[cfg(unix)]
fn other_links(path: &Path) -> u64 {
    fs::symlink_metadata(path).map_or(0, |metadata| {
        std::os::unix::fs::MetadataExt::nlink(&metadata).saturating_sub(1)
    })
}

/// Windows has no stable way to count names in std; the ones inside the searched folder
/// are still recognised.
#[cfg(not(unix))]
fn other_links(_: &Path) -> u64 {
    0
}

/// At most one progress report per interval, from any thread.
pub(super) struct Throttle<'a> {
    started: Instant,
    /// Milliseconds since `started` of the last report, plus one.
    last: AtomicU64,
    sink: &'a (dyn Fn(DuplicateProgress) + Sync),
}

impl<'a> Throttle<'a> {
    pub(super) fn new(sink: &'a (dyn Fn(DuplicateProgress) + Sync)) -> Self {
        Self {
            started: Instant::now(),
            last: AtomicU64::new(0),
            sink,
        }
    }

    pub(super) fn send(&self, progress: impl FnOnce() -> DuplicateProgress) {
        let now = self.started.elapsed().as_millis() as u64 + 1;
        let last = self.last.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < PROGRESS_EVERY.as_millis() as u64 {
            return;
        }
        if self
            .last
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            (self.sink)(progress());
        }
    }
}
