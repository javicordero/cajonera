//! Fast Linux-native filesystem operations (100% safe Rust via `rustix` + Rayon).
//!
//! Mirrors the contract of `win_fast` on Windows:
//! - `copy_file_fast`: tries `FICLONE` (instant O(1) CoW reflink on btrfs/xfs), then
//!   zero-copy kernel `copy_file_range` in cancel-checked 16 MiB chunks, falling back
//!   to buffered read/write on filesystems that reject `copy_file_range`.
//! - `copy_dir_new_fast`: copies a brand-new directory tree in parallel on the shared
//!   bounded `crate::batch::pool()`, avoiding per-file `fsync` storms while preserving
//!   cancellation, error aggregation and metadata. On a disk that can be unplugged the
//!   files are written under temporary names, flushed together and then renamed.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;

use crate::ids::CancelToken;

use super::Publish;

/// Chunk size for cancel-checked `copy_file_range` loops (16 MiB).
const CFR_CHUNK: usize = 16 * 1024 * 1024;
/// Fallback userspace copy buffer size (256 KiB).
const FALLBACK_BUF: usize = 256 * 1024;

/// How much is written to a disk that can be unplugged before it is flushed and renamed.
const BATCH_BYTES: u64 = 256 * 1024 * 1024;
const BATCH_FILES: usize = 2000;

/// Outcome of a fast parallel directory copy.
#[derive(Default)]
pub(crate) struct FastCopyResult {
    pub files_done: u64,
    pub bytes_done: u64,
    pub errors: Vec<(PathBuf, io::Error)>,
    /// The error that stopped the copy because a device may have gone away. Nothing after
    /// it was tried; the same call with `resume` goes on.
    pub interrupted: Option<(PathBuf, io::Error)>,
    /// Temporary files that could not be deleted.
    pub leftovers: Vec<PathBuf>,
    /// While resuming: entries whose target is neither missing nor surely the same file, as
    /// `(source, target)`. They were left alone.
    pub differing: Vec<(PathBuf, PathBuf)>,
}

/// How to copy a directory tree in parallel.
pub(crate) struct DirCopy<'a> {
    pub preserve_metadata: bool,
    pub publish: Publish,
    /// Start of the temporary names, unique to this call.
    pub temp_prefix: &'a str,
    /// The target is a copy that was interrupted: complete what is missing in it.
    pub resume: bool,
    pub cancel: &'a CancelToken,
    pub interval: Duration,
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
    /// Where it is written until it is complete; the target itself for a direct copy.
    written: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// Whether `target` is already the complete copy of a file. `None` when nothing is there.
fn already_copied(file: &FileRecord) -> Option<bool> {
    let meta = fs::symlink_metadata(&file.dst).ok()?;
    Some(
        meta.is_file()
            && meta.len() == file.size
            && file
                .modified
                .zip(meta.modified().ok())
                .is_some_and(|(a, b)| {
                    let apart = a.duration_since(b).or_else(|_| b.duration_since(a));
                    apart.unwrap_or_default() <= Duration::from_secs(2)
                }),
    )
}

/// Errors that a lost device answers, also the ones a damaged one does: they stop the
/// parallel copy, so its caller can tell one from the other.
fn may_be_gone(error: &io::Error) -> bool {
    // EIO, EROFS: a filesystem that lost its disk turns read-only.
    super::wait::device_gone(error) || matches!(error.raw_os_error(), Some(5 | 30))
}

/// Attempt to copy a brand-new directory tree `source` into `target` (which must not exist
/// yet, unless resuming) in parallel using `FICLONE` / `copy_file_range` on `crate::batch::pool()`.
///
/// Returns `None` if the tree contains any symlinks or special files so the caller falls back
/// to the standard sequential copier with full symlink/loop handling.
pub(crate) fn copy_dir_new_fast(
    source: &Path,
    target: &Path,
    options: &DirCopy<'_>,
    mut on_progress: impl FnMut(u64, u64),
) -> Option<FastCopyResult> {
    let &DirCopy {
        preserve_metadata,
        publish,
        resume,
        cancel,
        interval,
        ..
    } = options;
    if cancel.is_cancelled() {
        return Some(FastCopyResult::default());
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
            return Some(FastCopyResult::default());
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
                let meta = entry.metadata().ok()?;
                let written = match publish {
                    Publish::Direct => child_dst.clone(),
                    _ => cur_dst.join(format!("{}{}.tmp", options.temp_prefix, files.len())),
                };
                files.push(FileRecord {
                    src: child_src,
                    dst: child_dst,
                    written,
                    size: meta.len(),
                    modified: meta.modified().ok(),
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
                ..Default::default()
            });
        }
        if fs::create_dir(&dir.dst).is_err()
            && !(resume && fs::symlink_metadata(&dir.dst).is_ok_and(|meta| meta.is_dir()))
        {
            // The target exists, its parent is not valid or the device left: the caller
            // goes on entry by entry, which tells what is wrong.
            return None;
        }
        created_dirs += 1;
    }

    let files_done = AtomicU64::new(created_dirs);
    let bytes_done = AtomicU64::new(0);
    let errors: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(Vec::new());
    let interrupted: Mutex<Option<(PathBuf, io::Error)>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    let leftovers: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let differing: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

    let done = |file: &FileRecord| {
        files_done.fetch_add(1, Ordering::Relaxed);
        bytes_done.fetch_add(file.size, Ordering::Relaxed);
    };
    let failed = |path: &Path, error: io::Error| {
        let gone =
            may_be_gone(&error) || fs::metadata(source).is_err() || fs::metadata(target).is_err();
        if gone {
            stop.store(true, Ordering::Relaxed);
            if let Ok(mut first) = interrupted.lock() {
                first.get_or_insert((path.to_path_buf(), error));
            }
        } else if let Ok(mut errors) = errors.lock() {
            errors.push((path.to_path_buf(), error));
        }
    };
    let discard = |file: &FileRecord| {
        if publish != Publish::Direct
            && fs::remove_file(&file.written).is_err_and(|error| {
                error.kind() != io::ErrorKind::NotFound || fs::metadata(target).is_err()
            })
            && let Ok(mut leftovers) = leftovers.lock()
        {
            leftovers.push(file.written.clone());
        }
    };
    let publish_one = |file: &FileRecord| match fs::rename(&file.written, &file.dst) {
        Ok(()) => done(file),
        Err(error) => {
            discard(file);
            failed(&file.dst, error);
        }
    };
    // Returns whether the file waits under its temporary name.
    let copy_one = |file: &FileRecord| -> bool {
        if cancel.is_cancelled() || stop.load(Ordering::Relaxed) {
            return false;
        }
        if resume {
            match already_copied(file) {
                Some(true) => {
                    done(file);
                    return false;
                }
                Some(false) => {
                    if let Ok(mut differing) = differing.lock() {
                        differing.push((file.src.clone(), file.dst.clone()));
                    }
                    return false;
                }
                None => {}
            }
        }
        let mut counted = 0u64;
        let copied = copy_file_fast(
            &file.src,
            &file.written,
            file.size,
            preserve_metadata,
            cancel,
            |progress| {
                bytes_done.fetch_add(progress.saturating_sub(counted), Ordering::Relaxed);
                counted = progress;
            },
        );
        match copied {
            Ok(_) => {
                // Undo the live byte count when we haven't published yet; `done` adds `file.size`.
                bytes_done.fetch_sub(counted, Ordering::Relaxed);
                match publish {
                    Publish::Direct => done(file),
                    Publish::Rename => publish_one(file),
                    Publish::Durable => return true,
                }
            }
            Err(error) => {
                bytes_done.fetch_sub(counted, Ordering::Relaxed);
                discard(file);
                if !cancel.is_cancelled() {
                    failed(&file.src, error);
                }
            }
        }
        false
    };
    super::ticks::with_ticks(
        interval,
        || {
            let mut rest = files.as_slice();
            while !rest.is_empty() && !cancel.is_cancelled() && !stop.load(Ordering::Relaxed) {
                let (batch, later) = rest.split_at(match publish {
                    Publish::Durable => batch_len(rest),
                    _ => rest.len(),
                });
                rest = later;
                let mut written: Vec<&FileRecord> = run_all(batch, &copy_one);
                if written.is_empty() {
                    continue;
                }
                // A cancelled copy keeps what is complete, as it does everywhere else.
                match File::open(target).and_then(|dir| Ok(rustix::fs::syncfs(&dir)?)) {
                    Ok(()) => {
                        run_all(&written, &|file: &&FileRecord| {
                            publish_one(file);
                            false
                        });
                    }
                    Err(error) => {
                        written.drain(..).for_each(&discard);
                        failed(target, error);
                    }
                }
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
    let interrupted = interrupted.into_inner().unwrap_or_default();
    if preserve_metadata && interrupted.is_none() && !cancel.is_cancelled() {
        for dir in dirs.iter().rev() {
            if let Some(modified) = dir.modified {
                let _ = fs::set_times(&dir.dst, fs::FileTimes::new().set_modified(modified));
            }
            let _ = fs::set_permissions(&dir.dst, fs::Permissions::from_mode(dir.mode));
        }
    }

    let result = FastCopyResult {
        files_done: files_done.into_inner(),
        bytes_done: bytes_done.into_inner(),
        errors: errors.into_inner().unwrap_or_default(),
        interrupted,
        leftovers: leftovers.into_inner().unwrap_or_default(),
        differing: differing.into_inner().unwrap_or_default(),
    };
    on_progress(result.files_done, result.bytes_done);
    Some(result)
}

/// How many of the first files are flushed together.
fn batch_len(files: &[FileRecord]) -> usize {
    let mut bytes = 0u64;
    let fits = files.iter().take(BATCH_FILES).take_while(|file| {
        let room = bytes < BATCH_BYTES;
        bytes = bytes.saturating_add(file.size);
        room
    });
    fits.count().max(1)
}

/// Run `step` on every item in parallel and return the ones it asked to keep.
fn run_all<'a, T: Sync>(items: &'a [T], step: &(dyn Fn(&T) -> bool + Sync)) -> Vec<&'a T> {
    match crate::batch::pool() {
        Some(pool) => pool.install(|| items.par_iter().filter(|item| step(item)).collect()),
        None => items.iter().filter(|item| step(item)).collect(),
    }
}
