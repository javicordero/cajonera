//! Fast Windows-native filesystem operations (safe Rust delegating FFI to `cajonera-winshare`).

use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use cajonera_winshare::fast_fs;
use parking_lot::Mutex;

use crate::ids::CancelToken;

use super::TreeCounts;

/// Size threshold separating "big" files scheduled first from small files.
const BIG_FILE_MIN: u64 = 4 * 1024 * 1024;

/// Maximum worker threads for local parallel file operations.
pub(crate) fn worker_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    cores.clamp(2, 12)
}

/// Fast single-pass recursive tree counter on Windows (uses `FindFirstFileExW` large fetch,
/// zero per-file `stat` calls).
pub(crate) fn count_tree_fast(path: &Path, cancel: &CancelToken) -> TreeCounts {
    let mut counts = TreeCounts::default();
    if cancel.is_cancelled() {
        return counts;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return counts;
    };
    counts.entries = 1;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        counts.bytes = meta.len();
        return counts;
    }

    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.is_cancelled() {
            break;
        }
        let Ok(entries) = fast_fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            counts.entries += 1;
            if entry.is_dir() && !entry.is_reparse() {
                stack.push(dir.join(&entry.name));
            } else if !entry.is_dir() {
                counts.bytes += entry.size;
            }
        }
    }
    counts
}

/// Outcome of a fast parallel directory copy.
pub(crate) struct FastCopyResult {
    pub files_done: u64,
    pub bytes_done: u64,
    pub cancelled: bool,
    pub errors: Vec<(PathBuf, io::Error)>,
}

struct DirRecord {
    target: PathBuf,
    mtime_100ns: u64,
}

struct FileJob {
    source: PathBuf,
    target: PathBuf,
    size: u64,
}

/// Attempt to copy a brand-new directory tree `source` into `target` (which must not exist yet)
/// in parallel using `CopyFile2`.
///
/// Returns `None` if the tree contains any reparse points/symlinks or cannot be walked cleanly,
/// signaling the caller to fall back to the sequential copier.
pub(crate) fn copy_dir_new_fast(
    source: &Path,
    target: &Path,
    preserve_metadata: bool,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Option<FastCopyResult> {
    if cancel.is_cancelled() {
        return Some(FastCopyResult {
            files_done: 0,
            bytes_done: 0,
            cancelled: true,
            errors: Vec::new(),
        });
    }

    let root_meta = std::fs::symlink_metadata(source).ok()?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return None;
    }

    // Walk the source tree level-by-level (BFS) so parent directories always precede children.
    let mut dir_levels: Vec<Vec<DirRecord>> = Vec::new();
    let mut files_by_dir: Vec<Vec<FileJob>> = Vec::new();
    let mut current_level: Vec<(PathBuf, PathBuf)> =
        vec![(source.to_path_buf(), target.to_path_buf())];

    dir_levels.push(vec![DirRecord {
        target: target.to_path_buf(),
        mtime_100ns: root_meta.last_write_time(),
    }]);

    while !current_level.is_empty() {
        if cancel.is_cancelled() {
            return Some(FastCopyResult {
                files_done: 0,
                bytes_done: 0,
                cancelled: true,
                errors: Vec::new(),
            });
        }
        let mut next_level = Vec::new();
        let mut next_dir_records = Vec::new();
        for (src_dir, dst_dir) in current_level {
            let entries = fast_fs::read_dir(&src_dir).ok()?;
            let mut dir_files = Vec::new();
            for entry in entries {
                if entry.is_reparse() {
                    // Symlink, junction, or cloud placeholder: let the sequential copier handle it.
                    return None;
                }
                let child_src = src_dir.join(&entry.name);
                let child_dst = dst_dir.join(&entry.name);
                if entry.is_dir() {
                    next_dir_records.push(DirRecord {
                        target: child_dst.clone(),
                        mtime_100ns: entry.mtime_100ns,
                    });
                    next_level.push((child_src, child_dst));
                } else {
                    dir_files.push(FileJob {
                        source: child_src,
                        target: child_dst,
                        size: entry.size,
                    });
                }
            }
            if !dir_files.is_empty() {
                files_by_dir.push(dir_files);
            }
        }
        if !next_dir_records.is_empty() {
            dir_levels.push(next_dir_records);
        }
        current_level = next_level;
    }

    // Create directories level-by-level.
    let threads = worker_threads();
    let mut dirs_created: u64 = 0;
    for level in &dir_levels {
        if cancel.is_cancelled() {
            return Some(FastCopyResult {
                files_done: dirs_created,
                bytes_done: 0,
                cancelled: true,
                errors: Vec::new(),
            });
        }
        if level.len() <= 16 || threads <= 1 {
            for d in level {
                fast_fs::create_dir(&d.target).ok()?;
                dirs_created += 1;
            }
        } else {
            let failed = AtomicBool::new(false);
            let idx = AtomicUsize::new(0);
            std::thread::scope(|s| {
                let n = threads.min(level.len());
                for _ in 0..n {
                    s.spawn(|| {
                        loop {
                            if failed.load(Ordering::Relaxed) || cancel.is_cancelled() {
                                break;
                            }
                            let i = idx.fetch_add(1, Ordering::Relaxed);
                            if i >= level.len() {
                                break;
                            }
                            if fast_fs::create_dir(&level[i].target).is_err() {
                                failed.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    });
                }
            });
            if failed.load(Ordering::Relaxed) {
                return None;
            }
            dirs_created += level.len() as u64;
        }
    }

    // Schedule files: big files first, then round-robin across directories so worker threads
    // avoid contending on the same NTFS folder MFT lock.
    let mut big_files = Vec::new();
    let mut small_buckets: Vec<Vec<FileJob>> = Vec::with_capacity(files_by_dir.len());
    for bucket in files_by_dir {
        let mut small = Vec::new();
        for job in bucket {
            if job.size >= BIG_FILE_MIN {
                big_files.push(job);
            } else {
                small.push(job);
            }
        }
        if !small.is_empty() {
            small_buckets.push(small);
        }
    }
    let total_files = big_files.len() + small_buckets.iter().map(Vec::len).sum::<usize>();
    let mut queue: Vec<FileJob> = Vec::with_capacity(total_files);
    queue.extend(big_files);
    let mut remaining = small_buckets.len();
    while remaining > 0 {
        for bucket in &mut small_buckets {
            if let Some(job) = bucket.pop() {
                queue.push(job);
                if bucket.is_empty() {
                    remaining -= 1;
                }
            }
        }
    }

    let dst_is_network = is_unc_path(target);
    let next_idx = AtomicUsize::new(0);
    let files_done = AtomicU64::new(dirs_created);
    let bytes_done = AtomicU64::new(0);
    let errors: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(Vec::new());
    let cancel_flag = AtomicBool::new(false);

    let worker_count = if dst_is_network {
        threads.min(8)
    } else {
        threads
    }
    .min(queue.len().max(1));

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| {
                while !cancel.is_cancelled() {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= queue.len() {
                        break;
                    }
                    let job = &queue[i];
                    match fast_fs::copy_file2(
                        &job.source,
                        &job.target,
                        job.size,
                        dst_is_network,
                        &cancel_flag,
                    ) {
                        Ok(()) => {
                            files_done.fetch_add(1, Ordering::Relaxed);
                            bytes_done.fetch_add(job.size, Ordering::Relaxed);
                        }
                        Err(err) => {
                            if cancel.is_cancelled() {
                                break;
                            }
                            errors.lock().push((job.source.clone(), err));
                        }
                    }
                }
            });
        }

        // Poll progress & mirror CancelToken into cancel_flag lightly while workers run.
        let total = queue.len();
        while next_idx.load(Ordering::Relaxed) < total {
            if cancel.is_cancelled() {
                cancel_flag.store(true, Ordering::Relaxed);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            on_progress(
                files_done.load(Ordering::Relaxed),
                bytes_done.load(Ordering::Relaxed),
            );
        }
    });

    // Restore directory modified times bottom-up (adding children updated them).
    if preserve_metadata && !cancel.is_cancelled() {
        for level in dir_levels.iter().rev() {
            for d in level {
                fast_fs::set_dir_mtime(&d.target, d.mtime_100ns);
            }
        }
    }

    let final_files = files_done.load(Ordering::Relaxed);
    let final_bytes = bytes_done.load(Ordering::Relaxed);
    on_progress(final_files, final_bytes);

    Some(FastCopyResult {
        files_done: final_files,
        bytes_done: final_bytes,
        cancelled: cancel.is_cancelled(),
        errors: errors.into_inner(),
    })
}

fn is_unc_path(path: &Path) -> bool {
    let s = path.as_os_str().to_string_lossy();
    s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\")
        || s.starts_with(r"\\?\UNC\")
}

/// Convert a Windows FILETIME (100-ns ticks since 1601-01-01 UTC) to `SystemTime`.
pub(crate) fn filetime_to_system_time(ft: u64) -> Option<std::time::SystemTime> {
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    if ft < UNIX_EPOCH_TICKS {
        return None;
    }
    let since_epoch = ft - UNIX_EPOCH_TICKS;
    let secs = since_epoch / 10_000_000;
    let nanos = ((since_epoch % 10_000_000) * 100) as u32;
    Some(std::time::UNIX_EPOCH + std::time::Duration::new(secs, nanos))
}

/// Outcome of a fast parallel directory deletion.
pub(crate) struct FastDeleteResult {
    pub files_done: u64,
    pub bytes_done: u64,
    pub cancelled: bool,
    pub errors: Vec<(PathBuf, io::Error)>,
}

/// Delete a directory tree in parallel on Windows using `FindFirstFileExW` + `DeleteFileW` +
/// `RemoveDirectoryW`. Never follows symlinks or junctions.
pub(crate) fn delete_dir_fast(
    root: &Path,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Option<FastDeleteResult> {
    if cancel.is_cancelled() {
        return Some(FastDeleteResult {
            files_done: 0,
            bytes_done: 0,
            cancelled: true,
            errors: Vec::new(),
        });
    }
    let root_meta = std::fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return None;
    }

    let mut dir_levels: Vec<Vec<(PathBuf, bool)>> = vec![vec![(
        root.to_path_buf(),
        root_meta.permissions().readonly(),
    )]];
    let mut files: Vec<(PathBuf, u64, bool)> = Vec::new();
    let mut reparse_dirs: Vec<(PathBuf, bool)> = Vec::new();
    let mut errors: Vec<(PathBuf, io::Error)> = Vec::new();

    let mut current_level: Vec<PathBuf> = vec![root.to_path_buf()];
    while !current_level.is_empty() {
        if cancel.is_cancelled() {
            return Some(FastDeleteResult {
                files_done: 0,
                bytes_done: 0,
                cancelled: true,
                errors,
            });
        }
        let mut next_level = Vec::new();
        let mut next_dirs = Vec::new();
        for dir in current_level {
            let entries = match fast_fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(err) => {
                    errors.push((dir, err));
                    continue;
                }
            };
            for entry in entries {
                let child = dir.join(&entry.name);
                let ro = entry.is_readonly();
                if entry.is_dir() {
                    if entry.is_reparse() {
                        // Junction or directory symlink: remove the link itself, never descend.
                        reparse_dirs.push((child, ro));
                    } else {
                        next_dirs.push((child.clone(), ro));
                        next_level.push(child);
                    }
                } else {
                    files.push((child, entry.size, ro));
                }
            }
        }
        if !next_dirs.is_empty() {
            dir_levels.push(next_dirs);
        }
        current_level = next_level;
    }

    let threads = worker_threads();
    let files_done = AtomicU64::new(0);
    let bytes_done = AtomicU64::new(0);
    let err_lock: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(errors);

    // 1. Delete all files in parallel.
    if !files.is_empty() && !cancel.is_cancelled() {
        let next_idx = AtomicUsize::new(0);
        let n = threads.min(files.len());
        std::thread::scope(|s| {
            for _ in 0..n {
                s.spawn(|| {
                    while !cancel.is_cancelled() {
                        let i = next_idx.fetch_add(1, Ordering::Relaxed);
                        if i >= files.len() {
                            break;
                        }
                        let (ref path, size, ro) = files[i];
                        match fast_fs::delete_file(path, ro) {
                            Ok(()) => {
                                files_done.fetch_add(1, Ordering::Relaxed);
                                bytes_done.fetch_add(size, Ordering::Relaxed);
                            }
                            Err(err) => {
                                err_lock.lock().push((path.clone(), err));
                            }
                        }
                    }
                });
            }
            while !cancel.is_cancelled() && next_idx.load(Ordering::Relaxed) < files.len() {
                std::thread::sleep(std::time::Duration::from_millis(50));
                on_progress(
                    files_done.load(Ordering::Relaxed),
                    bytes_done.load(Ordering::Relaxed),
                );
            }
        });
    }

    // 2. Remove directory reparse points (junctions/symlinks).
    for (path, ro) in &reparse_dirs {
        if cancel.is_cancelled() {
            break;
        }
        match fast_fs::remove_dir(path, *ro) {
            Ok(()) => {
                files_done.fetch_add(1, Ordering::Relaxed);
            }
            Err(err) => {
                err_lock.lock().push((path.clone(), err));
            }
        }
    }

    // 3. Remove directories bottom-up, parallelizing large levels.
    for level in dir_levels.iter().rev() {
        if cancel.is_cancelled() {
            break;
        }
        if level.len() <= 16 || threads <= 1 {
            for (path, ro) in level {
                if cancel.is_cancelled() {
                    break;
                }
                match fast_fs::remove_dir(path, *ro) {
                    Ok(()) => {
                        files_done.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(err) => {
                        err_lock.lock().push((path.clone(), err));
                    }
                }
            }
        } else {
            let next_idx = AtomicUsize::new(0);
            let n = threads.min(level.len());
            std::thread::scope(|s| {
                for _ in 0..n {
                    s.spawn(|| {
                        while !cancel.is_cancelled() {
                            let i = next_idx.fetch_add(1, Ordering::Relaxed);
                            if i >= level.len() {
                                break;
                            }
                            let (ref path, ro) = level[i];
                            match fast_fs::remove_dir(path, ro) {
                                Ok(()) => {
                                    files_done.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(err) => {
                                    err_lock.lock().push((path.clone(), err));
                                }
                            }
                        }
                    });
                }
            });
        }
    }

    let final_files = files_done.load(Ordering::Relaxed);
    let final_bytes = bytes_done.load(Ordering::Relaxed);
    on_progress(final_files, final_bytes);

    Some(FastDeleteResult {
        files_done: final_files,
        bytes_done: final_bytes,
        cancelled: cancel.is_cancelled(),
        errors: err_lock.into_inner(),
    })
}

/// Outcome of a fast same-volume parallel move batch.
pub(crate) struct FastMoveResult {
    pub moved: Vec<(PathBuf, PathBuf, Option<crate::undo::Stamp>)>,
    pub fallback_indices: Vec<usize>,
    pub files_done: u64,
    pub bytes_done: u64,
    pub cancelled: bool,
}

/// Attempt to move a batch of same-parent, same-volume entries into a single destination
/// folder in parallel using `MoveFileExW` (no replace).
///
/// Any conflicting, reparse-point, or failed entries are returned in `fallback_indices` for
/// the standard sequential mover.
pub(crate) fn move_same_volume_fast(
    pairs: &[super::PlanPair],
    cancel: &CancelToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Option<FastMoveResult> {
    if pairs.len() <= 16 {
        return None;
    }
    let src_parent = pairs[0].source.parent()?;
    let dst_parent = pairs[0].target.parent()?;
    if src_parent == dst_parent {
        return None;
    }
    for pair in &pairs[1..] {
        if pair.source.parent() != Some(src_parent) || pair.target.parent() != Some(dst_parent) {
            return None;
        }
    }
    if super::same_device(src_parent, dst_parent) != Some(true) {
        return None;
    }

    // Read destination directory names once to detect any conflicts up front.
    let dst_entries = fast_fs::read_dir(dst_parent).ok()?;
    let mut existing: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(dst_entries.len());
    for entry in dst_entries {
        existing.insert(entry.name.to_string_lossy().to_lowercase());
    }

    // Read source directory entries once so we have size/mtime/kind for undo Stamps without stat.
    let src_entries = fast_fs::read_dir(src_parent).ok()?;
    let mut src_meta: std::collections::HashMap<std::ffi::OsString, (bool, bool, u64, u64)> =
        std::collections::HashMap::with_capacity(src_entries.len());
    for entry in src_entries {
        let info = (
            entry.is_dir(),
            entry.is_reparse(),
            entry.size,
            entry.mtime_100ns,
        );
        src_meta.insert(entry.name, info);
    }

    let mut seen_targets: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(pairs.len());
    let mut fast_indices: Vec<usize> = Vec::with_capacity(pairs.len());
    let mut fallback_indices: Vec<usize> = Vec::new();

    for (i, pair) in pairs.iter().enumerate() {
        let Some(name) = pair.target.file_name() else {
            fallback_indices.push(i);
            continue;
        };
        let lower = name.to_string_lossy().to_lowercase();
        let is_reparse = pair
            .source
            .file_name()
            .and_then(|n| src_meta.get(n))
            .is_none_or(|&(_, rep, _, _)| rep);
        if is_reparse || existing.contains(&lower) || !seen_targets.insert(lower) {
            fallback_indices.push(i);
        } else {
            fast_indices.push(i);
        }
    }

    if fast_indices.is_empty() {
        return None;
    }

    // Same-folder renames contend on the exact same NTFS $I30 B-tree exclusive lock on both
    // the source and destination directories; a single tight Win32 MoveFileExW loop avoids
    // kernel lock thrashing and maximizes throughput.
    let mut files_done: u64 = 0;
    let mut bytes_done: u64 = 0;
    let mut moved: Vec<(PathBuf, PathBuf, Option<crate::undo::Stamp>)> =
        Vec::with_capacity(fast_indices.len());
    let mut last_emit = std::time::Instant::now();

    for pair_idx in fast_indices {
        if cancel.is_cancelled() {
            break;
        }
        let pair = &pairs[pair_idx];
        match fast_fs::move_file_no_replace(&pair.source, &pair.target) {
            Ok(()) => {
                files_done += pair.entries;
                bytes_done += pair.bytes;
                let stamp = pair.source.file_name().and_then(|n| src_meta.get(n)).map(
                    |&(is_dir, _, size, mtime)| {
                        crate::undo::Stamp::from_listing(
                            if is_dir {
                                crate::model::EntryKind::Dir
                            } else {
                                crate::model::EntryKind::File
                            },
                            size,
                            filetime_to_system_time(mtime),
                        )
                    },
                );
                moved.push((pair.source.clone(), pair.target.clone(), stamp));
            }
            Err(_) => {
                fallback_indices.push(pair_idx);
            }
        }
        if last_emit.elapsed() >= std::time::Duration::from_millis(50) {
            on_progress(files_done, bytes_done);
            last_emit = std::time::Instant::now();
        }
    }

    on_progress(files_done, bytes_done);

    Some(FastMoveResult {
        moved,
        fallback_indices,
        files_done,
        bytes_done,
        cancelled: cancel.is_cancelled(),
    })
}
