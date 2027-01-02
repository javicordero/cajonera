//! Multi-format archive compression (`ZIP`, `tar.gz`, `tar.xz`, `tar.zst`, `7z`, `RAR`) with
//! progress, cancellation, level presets, and atomic temp-file staging.
//!
//! One thread writes the archive and several more read and compress what it writes. The one
//! that runs the operation only reports progress, taken from counters they share.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use crc32fast::Hasher;
use lzma_rust2::{LzmaOptions, XzOptions, XzWriterMt};
use parking_lot::Mutex;
use sevenz_rust2::encoder_options::{EncoderOptions, Lzma2Options};

use crate::events::{
    ConflictDecision, ConflictMetadata, ConflictPolicy, FsError, OpConflict, OpError, OpOutcome,
    OpPhase, OpStatus,
};
use crate::fsops::{OpContext, ProgressReporter};
use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::chunks::{Chunk, ChunkWriter, DEFLATE_CHUNK, Deflater};
use super::pool::{Pool, cpu_threads, disk_threads};
use super::zip_write::{ZipEntry, ZipFile};
use super::{
    ArchiveError, CompressFormat, CompressRequest, CompressionLevel, corrupt, io_error, new_temp,
    rar, time,
};

/// Smaller files are read in advance, whole, by other threads.
const SMALL_FILE: u64 = 1 << 20;
/// Files read in advance take up to this much memory.
const READ_AHEAD: u64 = 64 << 20;
/// Memory for the LZMA encoders, which need a lot each.
const LZMA_MEMORY: u64 = 2 << 30;
/// Files are compressed together in 7z up to this size. Reading one of them means decoding
/// those before it.
const SOLID_BLOCK: u64 = 1 << 30;

pub(super) enum SourceKind {
    Dir,
    File,
    Link(PathBuf),
}

pub(super) struct SourceItem {
    pub disk_path: PathBuf,
    pub archive_name: String,
    pub kind: SourceKind,
    pub meta: fs::Metadata,
}

/// What the writing thread tells the one that reports progress.
pub(super) struct Shared {
    pub cancel: CancelToken,
    /// Bytes already compressed. May include some of the archive's own headers.
    pub bytes: Arc<AtomicU64>,
    pub files: AtomicU64,
    current: Mutex<PathBuf>,
}

struct Compressor<'a, 'ctx> {
    ctx: &'a mut OpContext<'ctx>,
    progress: ProgressReporter,
    errors: Vec<OpError>,
}

/// Compress `request.sources` into `request.destination`.
pub fn compress(request: CompressRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
    let started = Instant::now();
    let progress = ProgressReporter::new(ctx.progress_interval).measuring(false);
    let mut job = Compressor {
        ctx,
        progress,
        errors: Vec::new(),
    };
    job.progress.current.clone_from(&request.destination);
    job.emit(true);

    let parent = request.destination.parent().unwrap_or(Path::new("."));
    let result = match crate::secret::check_destination(parent) {
        Ok(()) => job.run(&request),
        Err(path) => Err(ArchiveError::SecretFolder(path)),
    };
    let failed = result.is_err();
    let cancelled = matches!(result, Err(ArchiveError::Cancelled));
    if let Err(error) = result
        && !cancelled
    {
        let path = match &error {
            ArchiveError::Io { path, .. } => path.clone(),
            _ => request.destination.clone(),
        };
        job.errors.push(OpError {
            path,
            error: error.into_fs_error(),
            step: None,
        });
    }
    job.progress.phase = OpPhase::Done;
    job.emit(true);
    OpOutcome {
        id: job.ctx.id,
        status: if cancelled {
            OpStatus::Cancelled
        } else if failed {
            OpStatus::Failed
        } else {
            OpStatus::Completed
        },
        files_done: job.progress.files_done,
        bytes_done: job.progress.bytes_done,
        errors: job.errors,
        elapsed: started.elapsed(),
    }
}

/// `name (2).tar.gz`, or the next free number. Keeps compound extensions whole.
fn numbered(destination: &Path, format: CompressFormat) -> PathBuf {
    let name = destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix = format!(".{}", format.extension());
    let stem = name.strip_suffix(&suffix).unwrap_or(&name);
    (2u32..)
        .map(|n| destination.with_file_name(format!("{stem} ({n}){suffix}")))
        .find(|path| fs::symlink_metadata(path).is_err())
        .unwrap_or_else(|| destination.to_path_buf())
}

impl Compressor<'_, '_> {
    fn emit(&mut self, force: bool) {
        self.progress.errors = self.errors.len() as u32;
        self.progress
            .maybe_emit(self.ctx.id, &mut *self.ctx.progress, force);
    }

    fn check_cancel(&self) -> Result<(), ArchiveError> {
        if self.ctx.cancel.is_cancelled() {
            Err(ArchiveError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn run(&mut self, request: &CompressRequest) -> Result<(), ArchiveError> {
        let destination = &request.destination;
        if request.sources.is_empty() {
            return Err(io_error(
                destination,
                io::Error::new(io::ErrorKind::InvalidInput, "nothing to compress"),
            ));
        }
        let Some((mut target, replace)) = self.resolve(request)? else {
            return Err(ArchiveError::Cancelled);
        };
        let mut items = Vec::new();
        for source in &request.sources {
            let name = source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .ok_or_else(|| {
                    io_error(
                        source,
                        io::Error::new(io::ErrorKind::InvalidInput, "a drive cannot be compressed"),
                    )
                })?;
            self.collect(source.clone(), name, &mut items)?;
        }
        let files = || {
            items
                .iter()
                .filter(|item| matches!(item.kind, SourceKind::File))
        };
        self.progress.files_total = Some(files().count() as u64);
        self.progress.bytes_total = Some(files().map(|item| item.meta.len()).sum());
        self.progress.phase = OpPhase::Running;
        self.emit(true);

        // Written next to the result: a cancelled or failed run leaves nothing behind.
        let parent = target.parent().unwrap_or(Path::new("."));
        let temp = new_temp(parent).map_err(|error| io_error(destination, error))?;
        let out = temp
            .reopen()
            .map_err(|error| io_error(destination, error))?;
        self.write(out, destination, parent, &items, request)
            // A cancelled read reaches here as whatever error the encoder made of it.
            .map_err(|error| match self.check_cancel() {
                Err(cancelled) => cancelled,
                Ok(()) => error,
            })?;
        self.check_cancel()?;

        self.progress.phase = OpPhase::Finalizing;
        self.emit(true);
        if replace {
            return temp
                .persist(&target)
                .map(drop)
                .map_err(|error| io_error(&target, error.error));
        }
        let mut temp = temp;
        loop {
            match temp.persist_noclobber(&target) {
                Ok(_) => return Ok(()),
                // Something took the name while compressing.
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    temp = error.file;
                    target = numbered(&target, request.format);
                }
                Err(error) => return Err(io_error(&target, error.error)),
            }
        }
    }

    /// Write the archive in another thread while this one reports how it goes.
    fn write(
        &mut self,
        out: File,
        destination: &Path,
        scratch: &Path,
        items: &[SourceItem],
        request: &CompressRequest,
    ) -> Result<(), ArchiveError> {
        let shared = Shared {
            cancel: self.ctx.cancel.clone(),
            bytes: Arc::new(AtomicU64::new(0)),
            files: AtomicU64::new(0),
            current: Mutex::new(destination.to_path_buf()),
        };
        let total = self.progress.bytes_total.unwrap_or(0);
        let mut archiver = Archiver {
            shared: &shared,
            destination,
            scratch,
            items,
            level: request.level,
            total,
            skipped: Vec::new(),
        };
        let tick = self
            .ctx
            .progress_interval
            .clamp(Duration::from_millis(1), Duration::from_millis(100));
        let result = std::thread::scope(|scope| {
            // Closed when the thread ends, however it does.
            let (running, finished) = sync_channel::<()>(0);
            let archiver = &mut archiver;
            let writer = scope.spawn(move || {
                let _running = running;
                archiver.write(out, request.format)
            });
            while finished.recv_timeout(tick) == Err(RecvTimeoutError::Timeout) {
                self.progress.bytes_done = shared.bytes.load(Ordering::Relaxed).min(total);
                self.progress.files_done = shared.files.load(Ordering::Relaxed);
                self.progress.current.clone_from(&shared.current.lock());
                self.emit(false);
            }
            writer
                .join()
                .unwrap_or_else(|_| Err(corrupt(destination, "compression stopped unexpectedly")))
        });
        for (path, reason) in archiver.skipped {
            self.skipped(&path, reason);
        }
        self.progress.files_done = shared.files.load(Ordering::Relaxed);
        self.progress.bytes_done = if result.is_ok() {
            total
        } else {
            shared.bytes.load(Ordering::Relaxed).min(total)
        };
        result
    }

    /// Where to write and whether that replaces a file; `None` when the answer was not to.
    fn resolve(
        &mut self,
        request: &CompressRequest,
    ) -> Result<Option<(PathBuf, bool)>, ArchiveError> {
        let target = request.destination.clone();
        let Ok(existing) = fs::symlink_metadata(&target) else {
            return Ok(Some((target, false)));
        };
        let decision = match request.conflict {
            ConflictPolicy::Overwrite | ConflictPolicy::Merge => ConflictDecision::Overwrite,
            ConflictPolicy::Skip => ConflictDecision::Skip,
            ConflictPolicy::Rename | ConflictPolicy::KeepBoth => ConflictDecision::Rename,
            ConflictPolicy::NewerOnly => ConflictDecision::NewerOnly,
            ConflictPolicy::RenameExisting => ConflictDecision::RenameExisting,
            ConflictPolicy::Ask => {
                let destination_kind = if existing.is_dir() {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                let conflict = OpConflict {
                    id: self.ctx.id,
                    source: request.sources[0].clone(),
                    destination: target.clone(),
                    kind: EntryKind::File,
                    metadata: ConflictMetadata {
                        source_kind: Some(EntryKind::File),
                        destination_kind: Some(destination_kind),
                        destination_size: existing.is_file().then_some(existing.len()),
                        destination_modified: existing.modified().ok(),
                        ..ConflictMetadata::default()
                    },
                };
                self.progress
                    .begin_wait(self.ctx.id, &mut *self.ctx.progress);
                let answer = self.ctx.resolver.decide(&conflict, &self.ctx.cancel);
                self.progress.end_wait();
                answer.decision
            }
        };
        match decision {
            ConflictDecision::Skip | ConflictDecision::Cancel => Ok(None),
            ConflictDecision::Rename | ConflictDecision::KeepBoth => {
                Ok(Some((numbered(&target, request.format), false)))
            }
            ConflictDecision::RenameExisting if request.sources.contains(&target) => {
                Err(io_error(&target, io::ErrorKind::AlreadyExists.into()))
            }
            ConflictDecision::RenameExisting => {
                let backup = numbered(&target, request.format);
                fs::rename(&target, &backup).map_err(|source| io_error(&target, source))?;
                Ok(Some((target, false)))
            }
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly
                if existing.is_dir() =>
            {
                Err(io_error(&target, io::ErrorKind::IsADirectory.into()))
            }
            // Replacing one of the files being compressed would lose it.
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly
                if request.sources.contains(&target) =>
            {
                Err(io_error(&target, io::ErrorKind::AlreadyExists.into()))
            }
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly => {
                Ok(Some((target, true)))
            }
        }
    }

    /// Add `path` and everything below it. Links are stored as links, never followed.
    fn collect(
        &mut self,
        path: PathBuf,
        archive_name: String,
        items: &mut Vec<SourceItem>,
    ) -> Result<(), ArchiveError> {
        let mut pending = vec![(path, archive_name)];
        while let Some((path, archive_name)) = pending.pop() {
            self.check_cancel()?;
            let meta = fs::symlink_metadata(&path).map_err(|error| io_error(&path, error))?;
            let kind = if meta.file_type().is_symlink() {
                SourceKind::Link(fs::read_link(&path).map_err(|error| io_error(&path, error))?)
            } else if meta.is_dir() {
                let mut children = fs::read_dir(&path)
                    .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
                    .map_err(|error| io_error(&path, error))?;
                children.sort_by_key(fs::DirEntry::file_name);
                pending.extend(children.into_iter().rev().map(|child| {
                    let name = child.file_name();
                    let name = format!("{archive_name}/{}", name.to_string_lossy());
                    (child.path(), name)
                }));
                SourceKind::Dir
            } else if meta.is_file() {
                SourceKind::File
            } else {
                // Sockets, pipes and devices have no contents to store.
                self.skipped(&path, "not a regular file");
                continue;
            };
            items.push(SourceItem {
                disk_path: path,
                archive_name,
                kind,
                meta,
            });
        }
        Ok(())
    }

    fn skipped(&mut self, path: &Path, reason: &str) {
        self.errors.push(OpError {
            path: path.to_path_buf(),
            error: FsError::Io {
                path: path.to_path_buf(),
                source: io::Error::new(io::ErrorKind::Unsupported, reason.to_owned()),
            },
            step: None,
        });
    }
}

/// Writes the archive.
struct Archiver<'a> {
    shared: &'a Shared,
    destination: &'a Path,
    scratch: &'a Path,
    items: &'a [SourceItem],
    level: CompressionLevel,
    total: u64,
    skipped: Vec<(PathBuf, &'static str)>,
}

impl Archiver<'_> {
    fn write(&mut self, out: File, format: CompressFormat) -> Result<(), ArchiveError> {
        let destination = self.destination;
        let failed = |error| io_error(destination, error);
        let mut out = BufWriter::with_capacity(256 * 1024, out);
        let done = Arc::clone(&self.shared.bytes);
        match format {
            CompressFormat::Zip => return self.zip(out),
            CompressFormat::SevenZ => return self.seven_z(out),
            CompressFormat::Rar => rar::write(
                &mut out,
                destination,
                self.scratch,
                self.items,
                self.level,
                self.shared,
            )?,
            CompressFormat::TarGz => {
                let encoder = ChunkWriter::gzip(&mut out, self.level, done);
                self.tar(encoder)?.finish().map_err(failed)?;
            }
            CompressFormat::TarZst => {
                let encoder = ChunkWriter::zstd(&mut out, self.level, done);
                self.tar(encoder)?.finish().map_err(failed)?;
            }
            CompressFormat::TarXz => {
                let (threads, block) = lzma_plan(self.level, self.total);
                let mut options = XzOptions::with_preset(lzma_preset(self.level));
                options.set_block_size(NonZeroU64::new(block));
                let mut encoder = XzWriterMt::new(&mut out, options, threads).map_err(failed)?;
                encoder.set_progress(done).map_err(failed)?;
                encoder
                    .set_cancellation(self.shared.cancel.flag())
                    .map_err(failed)?;
                self.tar(encoder)?.finish().map_err(failed)?;
            }
        }
        out.flush().map_err(failed)
    }

    fn check_cancel(&self) -> Result<(), ArchiveError> {
        if self.shared.cancel.is_cancelled() {
            Err(ArchiveError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn zip(&mut self, out: BufWriter<File>) -> Result<(), ArchiveError> {
        let failed = |error| io_error(self.destination, error);
        let (level, shared) = (self.level, self.shared);
        let (cancel, done) = (shared.cancel.clone(), Arc::clone(&shared.bytes));
        let threads = cpu_threads();
        let pool = Pool::new(threads, (threads * 4 * DEFLATE_CHUNK) as u64, move || {
            let mut deflater = Deflater::new(level);
            let (cancel, done) = (cancel.clone(), Arc::clone(&done));
            Box::new(move |job| zip_job(job, &mut deflater, &cancel, &done))
        });
        let mut zip = ZipParts {
            pool,
            parts: VecDeque::new(),
            out: ZipFile::new(out),
            shared,
            destination: self.destination,
        };
        for (index, item) in self.items.iter().enumerate() {
            self.check_cancel()?;
            let part = |first, last| Part {
                item: index,
                first,
                last,
            };
            let size = item.meta.len();
            match &item.kind {
                SourceKind::Dir => {
                    zip.send(self.items, part(true, true), ZipJob::Ready(Vec::new()))?
                }
                SourceKind::Link(target) => {
                    let target = target.to_string_lossy().into_owned().into_bytes();
                    zip.send(self.items, part(true, true), ZipJob::Ready(target))?;
                }
                SourceKind::File if size <= DEFLATE_CHUNK as u64 => {
                    let job = ZipJob::File(item.disk_path.clone(), size);
                    zip.send(self.items, part(true, true), job)?;
                }
                SourceKind::File => {
                    let read_error = |error| io_error(&item.disk_path, error);
                    let mut file = File::open(&item.disk_path).map_err(read_error)?;
                    let (mut left, mut before) = (size, Vec::new());
                    while left > 0 {
                        self.check_cancel()?;
                        let len = left.min(DEFLATE_CHUNK as u64);
                        let data = read_exactly(&mut file, len).map_err(read_error)?;
                        let part = part(left == size, left == len);
                        left -= len;
                        let tail = Chunk::window(&data);
                        let chunk = Chunk {
                            before: std::mem::replace(&mut before, tail),
                            data,
                            last: left == 0,
                        };
                        zip.send(self.items, part, ZipJob::Chunk(chunk))?;
                    }
                }
            }
        }
        while !zip.parts.is_empty() {
            zip.receive(self.items)?;
        }
        zip.out
            .finish()
            .and_then(|mut out| out.flush())
            .map_err(failed)
    }

    fn tar<W: Write>(&self, writer: W) -> Result<W, ArchiveError> {
        let mut sources = Sources::new(self.items, self.shared);
        let mut builder = tar::Builder::new(writer);
        for item in self.items {
            self.check_cancel()?;
            let mut header = tar::Header::new_gnu();
            header.set_metadata(&item.meta);
            match &item.kind {
                SourceKind::Dir => {
                    header.set_size(0);
                    builder.append_data(&mut header, format!("{}/", item.archive_name), io::empty())
                }
                SourceKind::Link(target) => {
                    header.set_entry_type(tar::EntryType::Symlink);
                    header.set_size(0);
                    builder.append_link(&mut header, &item.archive_name, target)
                }
                SourceKind::File => {
                    let reader = sources.open(item)?;
                    let added = builder.append_data(&mut header, &item.archive_name, reader);
                    if added.is_ok() {
                        self.shared.files.fetch_add(1, Ordering::Relaxed);
                    }
                    added
                }
            }
            .map_err(|error| io_error(&item.disk_path, error))?;
        }
        builder
            .into_inner()
            .map_err(|error| io_error(self.destination, error))
    }

    fn seven_z(&mut self, out: BufWriter<File>) -> Result<(), ArchiveError> {
        let destination = self.destination;
        let failed = |error| corrupt(destination, error);
        let mut writer = sevenz_rust2::ArchiveWriter::new(out).map_err(failed)?;
        let (threads, block) = lzma_plan(self.level, self.total.min(SOLID_BLOCK));
        let mut options = Lzma2Options::from_level_mt(lzma_preset(self.level), threads, block);
        options.set_progress(Arc::clone(&self.shared.bytes));
        options.set_cancellation(self.shared.cancel.flag());
        writer.set_content_methods(vec![
            sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::LZMA2)
                .with_options(EncoderOptions::Lzma2(options)),
        ]);
        let mut files = Vec::new();
        for item in self.items {
            match &item.kind {
                SourceKind::File if item.meta.len() > 0 => files.push(item),
                SourceKind::Dir | SourceKind::File => {
                    writer
                        .push_archive_entry::<&[u8]>(seven_z_entry(item), None)
                        .map_err(failed)?;
                    if matches!(item.kind, SourceKind::File) {
                        self.shared.files.fetch_add(1, Ordering::Relaxed);
                    }
                }
                SourceKind::Link(_) => self.skipped.push((
                    item.disk_path.clone(),
                    "links are not stored in 7z archives",
                )),
            }
        }
        let sources = RefCell::new(Sources::new(self.items, self.shared));
        let problem = RefCell::new(None);
        let mut rest = &files[..];
        while !rest.is_empty() {
            self.check_cancel()?;
            let mut size = 0u64;
            let count = rest
                .iter()
                .take_while(|item| {
                    size = size.saturating_add(item.meta.len());
                    size <= SOLID_BLOCK
                })
                .count()
                .max(1);
            let (block, next) = rest.split_at(count);
            rest = next;
            let entries = block.iter().map(|item| seven_z_entry(item)).collect();
            let readers = block
                .iter()
                .map(|&item| {
                    sevenz_rust2::SourceReader::new(LazySource {
                        item,
                        sources: &sources,
                        problem: &problem,
                        reader: None,
                    })
                })
                .collect();
            writer
                .push_archive_entries(entries, readers)
                .map_err(|error| problem.take().unwrap_or_else(|| failed(error)))?;
        }
        writer
            .finish()
            .and_then(|mut out| out.flush())
            .map_err(|error| io_error(destination, error))
    }
}

fn seven_z_entry(item: &SourceItem) -> sevenz_rust2::ArchiveEntry {
    let name = &item.archive_name;
    let mut entry = if item.meta.is_dir() {
        sevenz_rust2::ArchiveEntry::new_directory(name)
    } else {
        sevenz_rust2::ArchiveEntry::new_file(name)
    };
    entry.has_stream = item.meta.is_file() && item.meta.len() > 0;
    let date = |time: io::Result<std::time::SystemTime>| {
        time.ok()
            .and_then(|time| sevenz_rust2::NtTime::try_from(time).ok())
    };
    if let Some(modified) = date(item.meta.modified()) {
        entry.last_modified_date = modified;
        entry.has_last_modified_date = true;
    }
    if let Some(created) = date(item.meta.created()) {
        entry.creation_date = created;
        entry.has_creation_date = true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The mode goes in the high half, flagged by 0x8000, next to the DOS attributes.
        let mode = item.meta.permissions().mode();
        let dos = if item.meta.is_dir() { 0x10 } else { 0x20 };
        entry.has_windows_attributes = true;
        entry.windows_attributes = dos | 0x8000 | (mode & 0xFFFF) << 16;
    }
    entry
}

/// Level 8 needs about 370 MB to compress; 9 would double it for a very small gain.
fn lzma_preset(level: CompressionLevel) -> u32 {
    match level {
        CompressionLevel::Fast => 1,
        CompressionLevel::Normal => 6,
        CompressionLevel::Maximum => 8,
    }
}

/// How many threads compress `total` bytes with LZMA, and how much each takes at once.
///
/// Every block starts without knowing the previous ones: they are as large as possible while
/// all the threads have one, up to a few times what the encoder looks back.
fn lzma_plan(level: CompressionLevel, total: u64) -> (u32, u64) {
    let options = LzmaOptions::with_preset(lzma_preset(level));
    let dictionary = u64::from(options.dict_size);
    let largest = (dictionary * 3).clamp(8 << 20, 64 << 20);
    let each = u64::from(options.get_memory_usage()) * 1024 + 2 * largest;
    let threads = (LZMA_MEMORY / each).clamp(1, cpu_threads() as u64);
    let block = total
        .div_ceil(threads)
        .clamp(dictionary.max(4 << 20), largest);
    (u32::try_from(threads).unwrap_or(1), block)
}

/// Exactly `len` bytes, which is what the archive says about the file.
fn read_exactly(file: &mut File, len: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    file.take(len).read_to_end(&mut data)?;
    if data.len() as u64 == len {
        Ok(data)
    } else {
        Err(changed())
    }
}

fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "the file changed while it was being compressed",
    )
}

/// Not `Interrupted`: whoever copies would retry it forever.
fn cancelled() -> io::Error {
    io::Error::other("cancelled")
}

enum ZipJob {
    /// Stored as it is.
    Ready(Vec<u8>),
    File(PathBuf, u64),
    Chunk(Chunk),
}

struct ZipPart {
    bytes: Vec<u8>,
    deflated: bool,
    crc: Hasher,
}

fn zip_job(
    job: ZipJob,
    deflater: &mut Deflater,
    cancel: &CancelToken,
    done: &AtomicU64,
) -> io::Result<ZipPart> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let sum = |data: &[u8]| {
        let mut crc = Hasher::new();
        crc.update(data);
        crc
    };
    let (chunk, whole) = match job {
        ZipJob::Ready(bytes) => {
            return Ok(ZipPart {
                crc: sum(&bytes),
                bytes,
                deflated: false,
            });
        }
        ZipJob::File(path, size) => {
            let chunk = Chunk {
                data: read_exactly(&mut File::open(path)?, size)?,
                before: Vec::new(),
                last: true,
            };
            (chunk, true)
        }
        ZipJob::Chunk(chunk) => (chunk, false),
    };
    let crc = sum(&chunk.data);
    let bytes = deflater.chunk(&chunk)?;
    done.fetch_add(chunk.data.len() as u64, Ordering::Relaxed);
    // What does not get smaller is quicker to read as it was.
    let deflated = !whole || bytes.len() < chunk.data.len();
    Ok(ZipPart {
        bytes: if deflated { bytes } else { chunk.data },
        deflated,
        crc,
    })
}

/// Which piece of which item a result is.
#[derive(Clone, Copy)]
struct Part {
    item: usize,
    first: bool,
    last: bool,
}

struct ZipParts<'a> {
    pool: Pool<ZipJob, io::Result<ZipPart>>,
    parts: VecDeque<Part>,
    out: ZipFile<BufWriter<File>>,
    shared: &'a Shared,
    destination: &'a Path,
}

impl ZipParts<'_> {
    fn send(&mut self, items: &[SourceItem], part: Part, job: ZipJob) -> Result<(), ArchiveError> {
        while self.pool.is_full() {
            self.receive(items)?;
        }
        let weight = match &job {
            ZipJob::Ready(bytes) => bytes.len() as u64,
            ZipJob::File(_, size) => *size,
            ZipJob::Chunk(chunk) => chunk.data.len() as u64,
        };
        self.parts.push_back(part);
        self.pool
            .submit(weight, job)
            .map_err(|error| io_error(self.destination, error))
    }

    /// Write the next result.
    fn receive(&mut self, items: &[SourceItem]) -> Result<(), ArchiveError> {
        let (Some(part), Some(result)) = (self.parts.pop_front(), self.pool.wait(|| {})) else {
            return Ok(());
        };
        let item = &items[part.item];
        let packed = result
            .and_then(|result| result)
            .map_err(|error| io_error(&item.disk_path, error))?;
        let written = if part.first && part.last {
            let entry = zip_entry(item, &packed);
            self.out
                .add(entry, packed.deflated, &packed.crc, &packed.bytes)
        } else {
            let started = if part.first {
                self.out.start(zip_entry(item, &packed))
            } else {
                Ok(())
            };
            started
                .and_then(|()| self.out.chunk(&packed.crc, &packed.bytes))
                .and_then(|()| if part.last { self.out.end() } else { Ok(()) })
        };
        written.map_err(|error| io_error(self.destination, error))?;
        if part.last && matches!(item.kind, SourceKind::File) {
            self.shared.files.fetch_add(1, Ordering::Relaxed);
            self.shared.current.lock().clone_from(&item.disk_path);
        }
        Ok(())
    }
}

fn zip_entry(item: &SourceItem, packed: &ZipPart) -> ZipEntry {
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        Some(item.meta.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let permissions: Option<u32> = None;
    let (name, mode, size) = match &item.kind {
        SourceKind::Dir => (
            format!("{}/", item.archive_name),
            permissions.map(|mode| 0o040_000 | mode),
            0,
        ),
        SourceKind::File => (
            item.archive_name.clone(),
            permissions.map(|mode| 0o100_000 | mode),
            item.meta.len(),
        ),
        // Only the Unix type says that this is a link.
        SourceKind::Link(_) => (
            item.archive_name.clone(),
            Some(permissions.map_or(0o120_777, |mode| 0o120_000 | mode)),
            packed.bytes.len() as u64,
        ),
    };
    ZipEntry {
        name,
        mode,
        size,
        modified: item
            .meta
            .modified()
            .ok()
            .and_then(time::to_dos)
            .map_or((0x21, 0), |date| (date.datepart(), date.timepart())),
    }
}

/// Gives the files in order. The small ones are read in advance.
struct Sources<'a> {
    items: std::slice::Iter<'a, SourceItem>,
    pool: Pool<(PathBuf, u64), io::Result<Vec<u8>>>,
    shared: &'a Shared,
}

impl<'a> Sources<'a> {
    fn new(items: &'a [SourceItem], shared: &'a Shared) -> Self {
        Self {
            items: items.iter(),
            pool: Pool::new(disk_threads(), READ_AHEAD, || {
                Box::new(|(path, len)| read_exactly(&mut File::open(path)?, len))
            }),
            shared,
        }
    }

    /// The contents of the next file, which must be `item`. Empty ones may be left out.
    fn open(&mut self, item: &SourceItem) -> Result<SourceReader<'a>, ArchiveError> {
        self.shared.current.lock().clone_from(&item.disk_path);
        let failed = |error| io_error(&item.disk_path, error);
        let len = item.meta.len();
        let data = if len == 0 {
            SourceData::Memory(io::Cursor::default())
        } else if len > SMALL_FILE {
            SourceData::File(File::open(&item.disk_path).map_err(failed)?, len)
        } else {
            while !self.pool.is_full()
                && let Some(next) = self.items.find(|next| {
                    matches!(next.kind, SourceKind::File)
                        && (1..=SMALL_FILE).contains(&next.meta.len())
                })
            {
                let len = next.meta.len();
                self.pool
                    .submit(len, (next.disk_path.clone(), len))
                    .map_err(failed)?;
            }
            let data = self.pool.wait(|| {}).unwrap_or_else(|| Err(changed()));
            SourceData::Memory(io::Cursor::new(data.and_then(|data| data).map_err(failed)?))
        };
        Ok(SourceReader {
            data,
            shared: self.shared,
        })
    }
}

enum SourceData {
    Memory(io::Cursor<Vec<u8>>),
    /// With the bytes left to read.
    File(File, u64),
}

/// Reads one source file, failing on cancellation. Gives exactly the length announced in the
/// entry's header, or an error if the file shrank meanwhile.
struct SourceReader<'a> {
    data: SourceData,
    shared: &'a Shared,
}

impl Read for SourceReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.shared.cancel.is_cancelled() {
            return Err(cancelled());
        }
        match &mut self.data {
            SourceData::Memory(data) => data.read(buf),
            SourceData::File(file, left) => {
                let limit = usize::try_from(*left).map_or(buf.len(), |left| left.min(buf.len()));
                if limit == 0 {
                    return Ok(0);
                }
                let n = file.read(&mut buf[..limit])?;
                if n == 0 {
                    return Err(changed());
                }
                *left -= n as u64;
                Ok(n)
            }
        }
    }
}

/// A file of a 7z block, opened when its turn comes.
struct LazySource<'s, 'a> {
    item: &'a SourceItem,
    sources: &'s RefCell<Sources<'a>>,
    /// The 7z writer only keeps the text of an error.
    problem: &'s RefCell<Option<ArchiveError>>,
    reader: Option<io::BufReader<SourceReader<'a>>>,
}

impl Read for LazySource<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let failed = |error| {
            *self.problem.borrow_mut() = Some(error);
            io::Error::other("the file could not be read")
        };
        let reader = match &mut self.reader {
            Some(reader) => reader,
            none => {
                let reader = self.sources.borrow_mut().open(self.item).map_err(failed)?;
                none.insert(io::BufReader::with_capacity(64 * 1024, reader))
            }
        };
        let n = reader
            .read(buf)
            .map_err(|error| failed(io_error(&self.item.disk_path, error)))?;
        if n == 0 {
            // Its contents are not needed while the others are read.
            reader.get_mut().data = SourceData::Memory(io::Cursor::default());
            self.sources
                .borrow()
                .shared
                .files
                .fetch_add(1, Ordering::Relaxed);
        }
        Ok(n)
    }
}
