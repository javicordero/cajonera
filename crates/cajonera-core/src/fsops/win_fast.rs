//! Fast Windows-native filesystem operations (safe Rust delegating FFI to `cajonera-winshare`).

use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use cajonera_winshare::fast_fs;

use crate::ids::CancelToken;

use super::TreeCounts;

/// Fast parallel recursive tree counter on Windows (zero-allocation `NtQueryDirectoryFile`).
pub(crate) fn count_tree_fast(path: &Path, cancel: &CancelToken) -> TreeCounts {
    let mut counts = TreeCounts::default();
    if cancel.is_cancelled() {
        return counts;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return counts;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        counts.entries = 1;
        counts.bytes = meta.len();
        return counts;
    }
    let cancel_flag = cancel.flag();
    let (entries, bytes) = fast_fs::count_tree_parallel(path, &cancel_flag);
    counts.entries = entries;
    counts.bytes = bytes;
    counts
}

/// Outcome of a fast parallel directory copy.
pub(crate) use fast_fs::FastTreeCopy as FastCopyResult;

/// How to copy a directory tree in parallel.
pub(crate) struct DirCopy<'a> {
    pub preserve_metadata: bool,
    pub publish: super::Publish,
    /// Start of the temporary names, unique to this call.
    pub temp_prefix: &'a str,
    /// The target is a copy that was interrupted: complete what is missing in it.
    pub resume: bool,
    pub cancel: &'a CancelToken,
    pub interval: Duration,
}

/// Attempt to copy a brand-new directory tree `source` into `target` (which must not exist
/// yet, unless resuming) in parallel using `CopyFile2` and reusable UTF-16 path buffers.
///
/// Returns `None` if the tree contains any reparse points/symlinks or cannot be walked cleanly,
/// signaling the caller to fall back to the sequential copier.
pub(crate) fn copy_dir_new_fast(
    source: &Path,
    target: &Path,
    options: &DirCopy<'_>,
    mut on_progress: impl FnMut(u64, u64),
) -> Option<FastCopyResult> {
    if options.cancel.is_cancelled() {
        return Some(FastCopyResult::default());
    }

    let root_meta = std::fs::symlink_metadata(source).ok()?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return None;
    }

    let cancel_flag = options.cancel.flag();
    let copied = fast_fs::Copied::default();
    let res = super::ticks::with_ticks(
        options.interval,
        || {
            fast_fs::copy_tree_parallel(
                source,
                target,
                &fast_fs::TreeCopy {
                    root_mtime_100ns: root_meta.last_write_time(),
                    preserve_metadata: options.preserve_metadata,
                    dst_is_network: is_unc_path(target),
                    publish: options.publish,
                    temp_prefix: options.temp_prefix,
                    resume: options.resume,
                    still_here: &|| {
                        std::fs::metadata(source).is_ok() && std::fs::metadata(target).is_ok()
                    },
                    cancel: &cancel_flag,
                },
                &copied,
            )
        },
        || {
            on_progress(
                copied.files.load(Ordering::Relaxed),
                copied.bytes.load(Ordering::Relaxed),
            );
        },
    )?;
    on_progress(res.files_done, res.bytes_done);
    Some(res)
}

pub(crate) fn is_unc_path(path: &Path) -> bool {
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

/// Delete a directory tree in parallel on Windows using single-pass per-subtree
/// `NtQueryDirectoryFile` + `DeleteFileW` + `RemoveDirectoryW`. Never follows symlinks or junctions.
pub(crate) fn delete_dir_fast(
    root: &Path,
    cancel: &CancelToken,
    interval: Option<Duration>,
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

    let cancel_flag = cancel.flag();
    let files = std::sync::atomic::AtomicU64::new(0);
    let bytes = std::sync::atomic::AtomicU64::new(0);
    let remove = || {
        fast_fs::delete_tree_parallel(
            root,
            root_meta.permissions().readonly(),
            &cancel_flag,
            &files,
            &bytes,
        )
    };
    let (files_done, bytes_done, errors) = if let Some(interval) = interval {
        super::ticks::with_ticks(interval, remove, || {
            on_progress(files.load(Ordering::Relaxed), bytes.load(Ordering::Relaxed));
        })
    } else {
        remove()
    };

    Some(FastDeleteResult {
        files_done,
        bytes_done,
        cancelled: cancel.is_cancelled(),
        errors,
    })
}

/// Outcome of a fast same-volume parallel move batch.
pub(crate) struct FastMoveResult {
    pub moved: Vec<(PathBuf, PathBuf, Option<crate::undo::Stamp>)>,
    pub fallback_indices: Vec<usize>,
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
        cancelled: cancel.is_cancelled(),
    })
}
