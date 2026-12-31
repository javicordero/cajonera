//! Fast Linux-native filesystem operations (100% safe Rust via `rustix` + Rayon).
//!
//! Mirrors the contract of `win_fast` on Windows:
//! - `copy_file_fast`: tries `FICLONE` (instant O(1) CoW reflink on btrfs/xfs), then
//!   zero-copy kernel `copy_file_range` in cancel-checked 16 MiB chunks, falling back
//!   to buffered read/write on filesystems that reject `copy_file_range`.
//! - `copy_dir_new_fast`: copies a brand-new directory tree in parallel on the shared
//!   bounded `crate::batch::pool()`, avoiding per-file `fsync` storms while preserving
//!   cancellation, error aggregation and metadata.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;

use crate::ids::CancelToken;

/// Chunk size for cancel-checked `copy_file_range` loops (16 MiB).
const CFR_CHUNK: usize = 16 * 1024 * 1024;
/// Fallback userspace copy buffer size (256 KiB).
const FALLBACK_BUF: usize = 256 * 1024;

/// Outcome of a fast parallel directory copy.
pub(crate) struct FastCopyResult {
    pub files_done: u64,
    pub bytes_done: u64,
    pub cancelled: bool,
    pub errors: Vec<(PathBuf, io::Error)>,
}

/// Copy one regular file directly to `target` (which must not exist yet) using
/// `FICLONE` reflink -> `copy_file_range` -> buffered read/write fallback.
///
/// `on_bytes` gets the bytes copied so far after each chunk.
/// Removes the partial destination file if cancelled or if an error occurs mid-copy.
pub(crate) fn copy_file_fast(
    source: &Path,
    target: &Path,
    expected_size: u64,
    preserve_metadata: bool,
    cancel: &CancelToken,
    on_bytes: impl FnMut(u64),
) -> io::Result<u64> {
    if cancel.is_cancelled() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let mut src = File::open(source)?;
    let meta = src.metadata()?;
    let mut dst = File::options().write(true).create_new(true).open(target)?;

    let copied = match copy_fd_contents(&mut src, &mut dst, expected_size, cancel, on_bytes) {
        Ok(n) => n,
        Err(err) => {
            drop(dst);
            let _ = fs::remove_file(target);
            return Err(err);
        }
    };

    if preserve_metadata {
        // Strip setuid/setgid bits just like `copied_permissions` in `copy.rs`.
        let mode = meta.permissions().mode() & !0o6000;
        let _ = dst.set_permissions(fs::Permissions::from_mode(mode));
        if let Ok(modified) = meta.modified() {
            let _ = dst.set_times(fs::FileTimes::new().set_modified(modified));
        }
    }
    Ok(copied)
}

fn copy_fd_contents(
    src: &mut File,
    dst: &mut File,
    expected_size: u64,
    cancel: &CancelToken,
    mut on_bytes: impl FnMut(u64),
) -> io::Result<u64> {
    if expected_size == 0 {
        return Ok(0);
    }

    // 1. Try O(1) CoW reflink (btrfs, xfs, bcachefs, etc.).
    if rustix::fs::ioctl_ficlone(&*dst, &*src).is_ok() {
        return Ok(expected_size);
    }

    // 2. Try zero-copy kernel-space `copy_file_range` in cancel-checked 16 MiB chunks.
    let mut total: u64 = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        match rustix::fs::copy_file_range(&*src, None, &*dst, None, CFR_CHUNK) {
            Ok(0) => return Ok(total),
            Ok(n) => {
                total = total.saturating_add(n as u64);
                on_bytes(total);
            }
            Err(
                rustix::io::Errno::XDEV
                | rustix::io::Errno::NOSYS
                | rustix::io::Errno::OPNOTSUPP
                | rustix::io::Errno::INVAL,
            ) => break,
            Err(rustix::io::Errno::INTR) => continue,
            Err(err) => return Err(io::Error::from(err)),
        }
    }

    // 3. Portable buffered read/write fallback.
    let mut buf = vec![0u8; FALLBACK_BUF];
    loop {
        if cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            return Ok(total);
        }
        dst.write_all(&buf[..n])?;
        total = total.saturating_add(n as u64);
        on_bytes(total);
    }
}

struct DirRecord {
    dst: PathBuf,
    mode: u32,
    modified: Option<SystemTime>,
}

struct FileRecord {
    src: PathBuf,
    dst: PathBuf,
    size: u64,
}

/// Attempt to copy a brand-new directory tree `source` into `target` (which must not exist yet)
/// in parallel using `FICLONE` / `copy_file_range` on `crate::batch::pool()`.
///
/// Returns `None` if the tree contains any symlinks or special files so the caller falls back
/// to the standard sequential copier with full symlink/loop handling.
pub(crate) fn copy_dir_new_fast(
    source: &Path,
    target: &Path,
    preserve_metadata: bool,
    cancel: &CancelToken,
    interval: Duration,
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

    let root_meta = fs::symlink_metadata(source).ok()?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return None;
    }

    let mut dirs: Vec<DirRecord> = Vec::new();
    let mut files: Vec<FileRecord> = Vec::new();
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(source.to_path_buf(), target.to_path_buf())];

    dirs.push(DirRecord {
        dst: target.to_path_buf(),
        mode: root_meta.permissions().mode() & !0o6000,
        modified: root_meta.modified().ok(),
    });

    while let Some((cur_src, cur_dst)) = stack.pop() {
        if cancel.is_cancelled() {
            return Some(FastCopyResult {
                files_done: 0,
                bytes_done: 0,
                cancelled: true,
                errors: Vec::new(),
            });
        }
        let entries = fs::read_dir(&cur_src).ok()?;
        for entry in entries {
            let entry = entry.ok()?;
            let ft = entry.file_type().ok()?;
            if ft.is_symlink() {
                return None;
            }
            let child_src = entry.path();
            let child_dst = cur_dst.join(entry.file_name());
            if ft.is_dir() {
                let meta = entry.metadata().ok()?;
                dirs.push(DirRecord {
                    dst: child_dst.clone(),
                    mode: meta.permissions().mode() & !0o6000,
                    modified: meta.modified().ok(),
                });
                stack.push((child_src, child_dst));
            } else if ft.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files.push(FileRecord {
                    src: child_src,
                    dst: child_dst,
                    size,
                });
            } else {
                // FIFO, socket, block/char device -> let standard path report special_file_error.
                return None;
            }
        }
    }

    // Create all directories in parent-first order.
    let mut created_dirs: u64 = 0;
    for dir in &dirs {
        if cancel.is_cancelled() {
            return Some(FastCopyResult {
                files_done: created_dirs,
                bytes_done: 0,
                cancelled: true,
                errors: Vec::new(),
            });
        }
        if fs::create_dir(&dir.dst).is_err() {
            if created_dirs == 0 {
                // Root target already existed or parent invalid -> let standard path handle it.
                return None;
            }
            // Subdirectory failure is unexpected on a brand-new tree; keep going or record later.
            return None;
        }
        created_dirs += 1;
    }

    let files_done = AtomicU64::new(created_dirs);
    let bytes_done = AtomicU64::new(0);
    let errors: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(Vec::new());

    let copy_one = |file: &FileRecord| {
        if cancel.is_cancelled() {
            return;
        }
        let mut counted = 0;
        let copied = copy_file_fast(
            &file.src,
            &file.dst,
            file.size,
            preserve_metadata,
            cancel,
            |copied| {
                bytes_done.fetch_add(copied - counted, Ordering::Relaxed);
                counted = copied;
            },
        );
        match copied {
            Ok(n) => {
                files_done.fetch_add(1, Ordering::Relaxed);
                // A reflink copies everything without a single chunk.
                bytes_done.fetch_add(n - counted, Ordering::Relaxed);
            }
            Err(_) if cancel.is_cancelled() => {
                bytes_done.fetch_sub(counted, Ordering::Relaxed);
            }
            Err(err) => {
                bytes_done.fetch_sub(counted, Ordering::Relaxed);
                if let Ok(mut errs) = errors.lock() {
                    errs.push((file.src.clone(), err));
                }
            }
        }
    };
    super::ticks::with_ticks(
        interval,
        || {
            if let Some(pool) = crate::batch::pool() {
                pool.install(|| files.par_iter().for_each(copy_one));
            } else {
                files.iter().for_each(copy_one);
            }
        },
        || {
            on_progress(
                files_done.load(Ordering::Relaxed),
                bytes_done.load(Ordering::Relaxed),
            );
        },
    );

    // Apply directory metadata bottom-up so child writes don't clobber parent mtime or fail on 0o555 dirs.
    if preserve_metadata && !cancel.is_cancelled() {
        for dir in dirs.iter().rev() {
            if let Some(modified) = dir.modified {
                let _ = fs::set_times(&dir.dst, fs::FileTimes::new().set_modified(modified));
            }
            let _ = fs::set_permissions(&dir.dst, fs::Permissions::from_mode(dir.mode));
        }
    }

    let done_files = files_done.load(Ordering::Relaxed);
    let done_bytes = bytes_done.load(Ordering::Relaxed);
    on_progress(done_files, done_bytes);

    Some(FastCopyResult {
        files_done: done_files,
        bytes_done: done_bytes,
        cancelled: cancel.is_cancelled(),
        errors: errors.into_inner().unwrap_or_default(),
    })
}
