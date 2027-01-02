//! Safe archive extraction with zip-slip protection, Cajonera conflict resolution,
//! progress reporting, cancellation, and managed cache extraction for opening single files.
//!
//! No file is written until its contents are known to be good, or else it is written to a
//! temporary sibling and renamed when complete: a cancelled or damaged entry never truncates
//! what was there.
//!
//! One thread goes through the archive in order and decides where everything goes. Others
//! create the files, which is what takes longest when they are small, and decode the entries
//! of the formats that keep them apart (ZIP).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::events::{
    ConflictDecision, ConflictMetadata, ConflictPolicy, OpConflict, OpError, OpOutcome, OpPhase,
    OpStatus,
};
use crate::fsops::{NameStyle, OpContext, ProgressReporter, unique_name};
use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::decode::{self, FileView};
use super::password::{self, ArchivePassword, PasswordAnswer, Refused, Watched};
#[cfg(not(windows))]
use super::pool::cpu_threads;
use super::pool::{Pool, disk_threads};
use super::safety::{
    is_root_entry, is_storable_name, sanitize_archive_path, validate_destination_path,
    validate_symlink_target,
};
use super::{
    ArchiveError, ArchiveFormat, ExtractRequest, bsdtar, corrupt, io_error, list, new_temp, rar,
    time,
};

const COPY_BUF_SIZE: usize = 256 * 1024;
/// Files up to this size are read whole and handed over to be written.
const SMALL_FILE: usize = 1 << 20;
/// Files waiting to be written take up to this much memory.
const WRITE_BEHIND: u64 = 64 << 20;
/// Safety cap on single-file cache extraction (512 MiB).
const MAX_CACHE_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Files opened from archives are dropped from the cache after this long unused.
const CACHE_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Records when a cache bucket was last used; the entries live in `files` next to it.
const CACHE_USED_MARK: &str = "used";

/// What the archive says about an entry.
#[derive(Clone, Copy, Default)]
struct Meta {
    size: Option<u64>,
    modified: Option<SystemTime>,
    mode: Option<u32>,
}

impl Meta {
    /// Give a new file its date and permissions, as far as possible.
    fn apply(&self, file: &File) {
        if let Some(modified) = self.modified {
            let _ = file.set_modified(modified);
        }
        #[cfg(unix)]
        if let Some(mode) = self.mode {
            use std::os::unix::fs::PermissionsExt;
            // Never setuid or setgid from an archive, and always readable by its owner.
            let mode = (mode & 0o777) | 0o600;
            let _ = file.set_permissions(fs::Permissions::from_mode(mode));
        }
        #[cfg(not(unix))]
        let _ = self.mode;
    }

    /// The first [`SMALL_FILE`] bytes: everything, if there are fewer.
    fn read_start(&self, reader: &mut dyn Read) -> io::Result<Vec<u8>> {
        // The size may be wrong.
        let expected = self
            .size
            .and_then(|size| usize::try_from(size).ok())
            .unwrap_or(0)
            .min(SMALL_FILE);
        let mut start = Vec::with_capacity(expected);
        reader.take(SMALL_FILE as u64).read_to_end(&mut start)?;
        Ok(start)
    }
}

/// A link met while reading. Links are created last, so no entry can be written through one.
enum PendingLink {
    Hard {
        rel: PathBuf,
        source: PathBuf,
        meta: Meta,
    },
    Symbolic {
        rel: PathBuf,
        target: String,
    },
}

type Zip = ZipArchive<FileView>;

/// Where to write a file.
#[derive(Clone)]
struct Place {
    path: PathBuf,
    /// Whether to replace what is there. If not, there should be nothing.
    replaces: bool,
}

/// A file for another thread to write.
struct WriteJob {
    place: Place,
    meta: Meta,
    contents: Contents,
}

enum Contents {
    Memory(Vec<u8>),
    /// The entry of the ZIP archive with this index.
    Zip(usize),
}

/// What the threads that write need to know.
#[derive(Clone)]
struct Writing {
    archive: PathBuf,
    cancel: CancelToken,
    /// Set when what is left must not be written.
    halted: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
}

/// A file handed over whose result is not known yet.
struct InFlight {
    path: PathBuf,
    rel: PathBuf,
    target: PathBuf,
}

/// Paths that the file system may take for the same one.
fn same_place(path: &Path) -> String {
    path.to_string_lossy().to_uppercase()
}

struct ZipFileTask {
    index: usize,
    rel: PathBuf,
    place: Place,
    meta: Meta,
    raw_slice: Option<(usize, usize, u32, zip::CompressionMethod)>,
    encrypted: bool,
}

struct Extractor<'a, 'ctx> {
    archive: &'a Path,
    dest_root: &'a Path,
    filter: Option<Vec<PathBuf>>,
    ctx: &'a mut OpContext<'ctx>,
    progress: ProgressReporter,
    errors: Vec<OpError>,
    policy: ConflictPolicy,
    apply_all: Option<ConflictDecision>,
    links: Vec<PendingLink>,
    /// Where each archived file ended up, kept only while hard links may need it.
    written: HashMap<PathBuf, PathBuf>,
    writing: Writing,
    writers: Option<Pool<WriteJob, Result<(), ArchiveError>>>,
    /// In the order of the results of `writers`.
    in_flight: VecDeque<InFlight>,
    /// Every place where something was written or is about to be, from [`same_place`].
    taken: HashSet<String>,
    /// Folders under the destination already checked, and whether they are new. A new one only
    /// holds what is in `taken`.
    folders: HashMap<PathBuf, bool>,
    /// Password given for this archive, kept until a later entry rejects it.
    password: Option<ArchivePassword>,
    /// `password` opened something, or was given twice: what cannot be read is damaged.
    trusted: bool,
    /// Entries of a 7z or RAR that are done. Those formats start again with another password.
    settled: HashSet<usize>,
    /// Where the entries that wait for another password go, so that nobody is asked twice.
    places: HashMap<usize, Place>,
}

/// Errors that make the rest of the archive pointless. Anything else is noted against its
/// entry and the extraction goes on.
fn stops_everything(error: &ArchiveError) -> bool {
    match error {
        ArchiveError::Cancelled => true,
        ArchiveError::Io { source, .. } => matches!(
            source.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::ReadOnlyFilesystem
        ),
        _ => false,
    }
}

/// Safely extract an archive into `request.destination`.
pub fn extract(request: ExtractRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
    let started = Instant::now();
    // Selected entries land directly in the destination, without the folders above them.
    let filter = request.entries.as_ref().map(|items| {
        items
            .iter()
            .filter_map(|path| sanitize_archive_path(&path.to_string_lossy()).ok())
            .collect()
    });
    let progress = ProgressReporter::new(ctx.progress_interval).measuring(false);
    let writing = Writing {
        archive: request.archive.clone(),
        cancel: ctx.cancel.clone(),
        halted: Arc::default(),
        bytes: Arc::default(),
    };
    let mut job = Extractor {
        archive: &request.archive,
        dest_root: &request.destination,
        filter,
        ctx,
        progress,
        errors: Vec::new(),
        policy: request.conflict,
        apply_all: None,
        links: Vec::new(),
        written: HashMap::new(),
        writing,
        writers: None,
        in_flight: VecDeque::new(),
        taken: HashSet::new(),
        folders: HashMap::new(),
        password: None,
        trusted: false,
        settled: HashSet::new(),
        places: HashMap::new(),
    };
    job.progress.current.clone_from(&request.archive);
    job.emit(true);

    let result = match crate::secret::check_destination(&request.destination) {
        Ok(()) => job.run(),
        Err(path) => Err(ArchiveError::SecretFolder(path)),
    };
    let cancelled = matches!(result, Err(ArchiveError::Cancelled)) || job.ctx.cancel.is_cancelled();
    let failed = result.is_err();
    if let Err(error) = result
        && !matches!(error, ArchiveError::Cancelled)
    {
        job.errors.push(OpError {
            path: request.archive.clone(),
            error: error.into_fs_error(),
            step: None,
        });
    }
    job.progress.phase = OpPhase::Done;
    job.emit(true);

    let status = if cancelled {
        OpStatus::Cancelled
    } else if failed || (!job.errors.is_empty() && job.progress.files_done == 0) {
        OpStatus::Failed
    } else {
        OpStatus::Completed
    };
    OpOutcome {
        id: job.ctx.id,
        status,
        files_done: job.progress.files_done,
        bytes_done: job.progress.bytes_done,
        errors: job.errors,
        elapsed: started.elapsed(),
    }
}

fn detect(archive: &Path) -> Result<ArchiveFormat, ArchiveError> {
    ArchiveFormat::detect(archive).ok_or_else(|| ArchiveError::UnsupportedFormat {
        path: archive.to_path_buf(),
    })
}

/// Whether each entry is encrypted, in the order they are read: those with data, block by
/// block, and then the empty ones.
fn seven_z_encrypted(archive: &sevenz_rust2::Archive) -> Vec<bool> {
    let aes = sevenz_rust2::EncoderMethod::ID_AES256_SHA256;
    let blocks = &archive.stream_map.file_block_index;
    let mut entries: Vec<bool> = blocks
        .iter()
        .flatten()
        .map(|&block| {
            let mut coders = archive.blocks[block].coders.iter();
            coders.any(|coder| coder.encoder_method_id() == aes)
        })
        .collect();
    entries.resize(blocks.len(), false);
    entries
}

fn sevenz_password(password: Option<&ArchivePassword>) -> sevenz_rust2::Password {
    match password {
        Some(password) if !password.is_empty() => sevenz_rust2::Password::new(password.as_str()),
        _ => sevenz_rust2::Password::empty(),
    }
}

fn open_7z(
    archive: &Path,
    password: Option<&ArchivePassword>,
) -> Result<sevenz_rust2::ArchiveReader<File>, ArchiveError> {
    let file = decode::open_file(archive)?;
    let table = decode::open_file(archive)?;
    let mut reader =
        sevenz_rust2::ArchiveReader::new(file, sevenz_password(password)).map_err(|error| {
            if password::sevenz_needs_password(&error) {
                if password.is_some() {
                    password::wrong(archive)
                } else {
                    password::required(archive)
                }
            } else {
                corrupt(archive, error)
            }
        })?;
    let threads = decode::seven_z_threads(reader.archive(), &table);
    reader.set_thread_count(threads);
    Ok(reader)
}

fn open_zip(archive: &Path) -> Result<Zip, ArchiveError> {
    let file = FileView::open(archive).map_err(|e| io_error(archive, e))?;
    ZipArchive::new(file).map_err(|error| corrupt(archive, error))
}

impl Writing {
    fn check(&self) -> Result<(), ArchiveError> {
        if self.cancel.is_cancelled() || self.halted.load(Ordering::Relaxed) {
            Err(ArchiveError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn run(&self, job: WriteJob, zip: Option<&mut Zip>) -> Result<(), ArchiveError> {
        let WriteJob {
            place,
            meta,
            contents,
        } = job;
        match (contents, zip) {
            (Contents::Memory(data), _) => self.write_small(&place, meta, &data),
            (Contents::Zip(index), Some(zip)) => {
                self.check()?;
                let mut entry = zip
                    .by_index(index)
                    .map_err(|error| corrupt(&self.archive, error))?;
                let start = meta
                    .read_start(&mut entry)
                    .map_err(|error| io_error(&place.path, error))?;
                if start.len() < SMALL_FILE {
                    self.write_small(&place, meta, &start)
                } else {
                    self.write(&place, meta, &mut (&start[..]).chain(entry), || {})
                }
            }
            (Contents::Zip(_), None) => Err(corrupt(&self.archive, "the archive is not open")),
        }
    }

    /// Write a file whose contents are complete. Without a temporary sibling, which takes
    /// twice as long, unless there is something to replace.
    fn write_small(&self, place: &Place, meta: Meta, data: &[u8]) -> Result<(), ArchiveError> {
        self.check()?;
        if place.replaces {
            return self.write(place, meta, &mut &data[..], || {});
        }
        let target = &place.path;
        let mut file = File::create_new(target).map_err(|error| io_error(target, error))?;
        if let Err(error) = file.write_all(data) {
            drop(file);
            let _ = fs::remove_file(target);
            return Err(io_error(target, error));
        }
        meta.apply(&file);
        self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    /// Write a file to a temporary sibling of `target` and put it in its place.
    fn write(
        &self,
        place: &Place,
        meta: Meta,
        reader: &mut dyn Read,
        mut tick: impl FnMut(),
    ) -> Result<(), ArchiveError> {
        self.check()?;
        let target = &place.path;
        let failed = |source| io_error(target, source);
        let mut temp = new_temp(target.parent().unwrap_or(target)).map_err(failed)?;
        let mut buf = vec![0u8; COPY_BUF_SIZE];
        loop {
            self.check()?;
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(source) => {
                    self.check()?;
                    return Err(failed(source));
                }
            };
            temp.write_all(&buf[..n]).map_err(failed)?;
            self.bytes.fetch_add(n as u64, Ordering::Relaxed);
            tick();
        }
        meta.apply(temp.as_file());
        // Two names that only this file system takes for the same one.
        if !place.replaces && fs::symlink_metadata(target).is_ok() {
            return Err(failed(io::ErrorKind::AlreadyExists.into()));
        }
        temp.persist(target)
            .map(drop)
            .map_err(|error| failed(error.error))
    }
}

impl Extractor<'_, '_> {
    fn emit(&mut self, force: bool) {
        self.progress.errors = self.errors.len() as u32;
        self.progress.bytes_done = self.writing.bytes.load(Ordering::Relaxed);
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

    /// Ask for a password, or fail when nobody can be asked.
    fn ask_password(&mut self, wrong: bool) -> Result<(), ArchiveError> {
        let archive = self.archive.to_path_buf();
        let Some(asker) = self.ctx.passwords.as_mut() else {
            return Err(if wrong {
                password::wrong(&archive)
            } else {
                password::required(&archive)
            });
        };
        self.progress.bytes_done = self.writing.bytes.load(Ordering::Relaxed);
        self.progress
            .begin_wait(self.ctx.id, &mut *self.ctx.progress);
        let answer = asker.ask(&archive, wrong, &self.ctx.cancel);
        self.progress.bytes_done = self.writing.bytes.load(Ordering::Relaxed);
        self.progress.end_wait();
        match answer {
            PasswordAnswer::Password(password) if !password.is_empty() => {
                self.password = Some(password);
                Ok(())
            }
            PasswordAnswer::Password(_) | PasswordAnswer::Cancel => Err(ArchiveError::Cancelled),
        }
    }

    fn ensure_password(&mut self) -> Result<(), ArchiveError> {
        if self
            .password
            .as_ref()
            .is_some_and(|password| !password.is_empty())
        {
            Ok(())
        } else {
            self.ask_password(false)
        }
    }

    /// Ask again after `error`. The same password given twice is taken for right, and what it
    /// does not open for damaged.
    fn next_password(&mut self, error: &ArchiveError) -> Result<(), ArchiveError> {
        let before = self.password.clone();
        self.ask_password(before.is_some() || matches!(error, ArchiveError::WrongPassword { .. }))?;
        self.trusted = before.is_some() && before == self.password;
        Ok(())
    }

    fn password_bytes(&self) -> Option<&[u8]> {
        self.password.as_ref().map(ArchivePassword::as_bytes)
    }

    /// Note `error` against its entry, or hand it back when nothing more can be done.
    fn note(&mut self, path: PathBuf, error: ArchiveError) -> Result<(), ArchiveError> {
        if stops_everything(&error) {
            return Err(error);
        }
        self.errors.push(OpError {
            path,
            error: error.into_fs_error(),
            step: None,
        });
        Ok(())
    }

    fn run(&mut self) -> Result<(), ArchiveError> {
        let format = detect(self.archive)?;
        fs::create_dir_all(self.dest_root).map_err(|source| ArchiveError::Io {
            path: self.dest_root.to_path_buf(),
            source,
        })?;
        // Known when the archive was browsed first; a tar has no index to ask otherwise.
        if let Some(known) = list::known_entries(self.archive, self.password.as_ref()) {
            self.set_totals(
                known
                    .iter()
                    .filter(|entry| entry.kind == EntryKind::File)
                    .map(|entry| (entry.path.as_path(), entry.size)),
            );
        }
        let table = if format.requires_bsdtar() {
            Some(bsdtar::Table::read(self.archive)?)
        } else {
            None
        };
        if let Some(table) = &table {
            // The sizes are right even when the names are not.
            self.set_totals(
                table
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == EntryKind::File)
                    .map(|entry| (entry.path.as_path(), entry.size)),
            );
        }
        self.progress.phase = OpPhase::Running;
        self.emit(true);
        let result = match (format, table) {
            (ArchiveFormat::Zip, _) => self.zip(),
            (ArchiveFormat::SevenZ, _) => self.seven_z(),
            (ArchiveFormat::Rar, _) => self.rar(),
            (_, Some(table)) if table.missing.is_some() => self.one_by_one(table),
            _ => self.tar(format),
        };
        // What came out of a damaged archive before the damage is good.
        if result.as_ref().is_err_and(stops_everything) {
            self.writing.halted.store(true, Ordering::Relaxed);
        }
        let written = self.finish_writing();
        result.and(written)?;
        self.create_links()?;
        self.finish_writing()
    }

    fn set_totals<'e>(&mut self, files: impl Iterator<Item = (&'e Path, u64)>) {
        let (mut count, mut bytes) = (0u64, 0u64);
        for (path, size) in files {
            if self.output_path(path).is_some() {
                count += 1;
                bytes = bytes.saturating_add(size);
            }
        }
        self.progress.files_total = Some(count);
        self.progress.bytes_total = Some(bytes);
    }

    /// Where an entry goes under the destination; `None` when it was not asked for.
    fn output_path(&self, path: &Path) -> Option<PathBuf> {
        let Some(wanted) = &self.filter else {
            return Some(path.to_path_buf());
        };
        let item = wanted.iter().find(|item| path.starts_with(item))?;
        let above = item.parent().unwrap_or(Path::new(""));
        path.strip_prefix(above).ok().map(Path::to_path_buf)
    }

    /// Check an entry's stored name. `None` skips it, with an error noted if it was unsafe.
    fn accept(&mut self, raw_name: &str) -> Result<Option<(PathBuf, PathBuf)>, ArchiveError> {
        if is_root_entry(raw_name) {
            return Ok(None);
        }
        match sanitize_archive_path(raw_name) {
            Ok(path) => Ok(self.output_path(&path).map(|rel| (path, rel))),
            Err(error) => {
                self.note(PathBuf::from(raw_name), error)?;
                Ok(None)
            }
        }
    }

    fn directory(&mut self, rel: &Path) -> Result<(), ArchiveError> {
        match self.folder(rel) {
            Ok(_) => Ok(()),
            Err(error) => self.note(rel.to_path_buf(), error),
        }
    }

    /// Create a folder under the destination, never through a link. Returns whether it is new.
    fn folder(&mut self, rel: &Path) -> Result<bool, ArchiveError> {
        let missing: Vec<&Path> = rel
            .ancestors()
            .take_while(|part| !part.as_os_str().is_empty() && !self.folders.contains_key(*part))
            .collect();
        for part in missing.into_iter().rev() {
            let parent = self.dest_root.join(part.parent().unwrap_or(Path::new("")));
            let name = part.file_name().unwrap_or_default();
            if self.taken.contains(&same_place(&parent.join(name))) {
                self.finish_writing()?;
            }
            let path = validate_destination_path(&parent, Path::new(name))?;
            let new = match fs::create_dir(&path) {
                Ok(()) => true,
                Err(_) if path.is_dir() => {
                    crate::secret::check_destination(&path).map_err(ArchiveError::SecretFolder)?;
                    false
                }
                Err(error) => return Err(io_error(&path, error)),
            };
            self.taken.insert(same_place(&path));
            self.folders.insert(part.to_path_buf(), new);
        }
        Ok(self.folders.get(rel).copied().unwrap_or(false))
    }

    /// Write one file. `path` is its name in the archive and `rel` its place on disk.
    fn file(
        &mut self,
        path: &Path,
        rel: &Path,
        meta: Meta,
        reader: &mut dyn Read,
    ) -> Result<(), ArchiveError> {
        let written = match self.resolve(rel, EntryKind::File, meta) {
            Ok(Some(place)) => self.contents(path, rel, place, meta, reader),
            Ok(None) => return Ok(()),
            Err(error) => Err(error),
        };
        match written {
            Ok(()) => Ok(()),
            Err(error) => self.note(rel.to_path_buf(), error),
        }
    }

    /// Write one file that may be encrypted. Fails with `WrongPassword` when it has to be tried
    /// again with another one; any other failure is noted.
    fn protected(
        &mut self,
        path: &Path,
        rel: &Path,
        place: Place,
        meta: Meta,
        reader: &mut dyn Read,
        encrypted: bool,
    ) -> Result<(), ArchiveError> {
        let mut reader = Watched::new(reader);
        match self.contents(path, rel, place, meta, &mut reader) {
            Ok(()) => {
                self.trusted |= encrypted && meta.size != Some(0);
                Ok(())
            }
            Err(ArchiveError::Cancelled) => Err(ArchiveError::Cancelled),
            Err(_) if encrypted && reader.failed && (!self.trusted || reader.only_here) => {
                Err(password::wrong(self.archive))
            }
            Err(error) => self.note(rel.to_path_buf(), error),
        }
    }

    /// The same as [`Self::protected`] for the entry number `at`, asking where it goes only
    /// the first time.
    fn protected_entry(
        &mut self,
        at: usize,
        path: &Path,
        rel: &Path,
        meta: Meta,
        reader: &mut dyn Read,
        encrypted: bool,
    ) -> Result<(), ArchiveError> {
        let place = match self.places.remove(&at) {
            Some(place) => place,
            None => match self.resolve(rel, EntryKind::File, meta) {
                Ok(Some(place)) => place,
                Ok(None) => return Ok(()),
                Err(error) => return self.note(rel.to_path_buf(), error),
            },
        };
        let result = self.protected(path, rel, place.clone(), meta, reader, encrypted);
        if result.as_ref().is_err_and(password::needs_password) {
            self.places.insert(at, place);
        }
        result
    }

    /// Read where a symbolic link goes. Fails like [`Self::protected`].
    fn link_target(
        &mut self,
        rel: PathBuf,
        reader: &mut dyn Read,
        encrypted: bool,
    ) -> Result<(), ArchiveError> {
        let mut target = String::new();
        let mut reader = Watched::new(reader);
        match (&mut reader).take(4096).read_to_string(&mut target) {
            Ok(_) => {
                self.links.push(PendingLink::Symbolic { rel, target });
                Ok(())
            }
            // A wrong password may also give something that is not text.
            Err(_) if encrypted && (!self.trusted || reader.only_here) => {
                self.check_cancel()?;
                Err(password::wrong(self.archive))
            }
            Err(error) => self.note(rel, corrupt(self.archive, error)),
        }
    }

    fn contents(
        &mut self,
        path: &Path,
        rel: &Path,
        place: Place,
        meta: Meta,
        reader: &mut dyn Read,
    ) -> Result<(), ArchiveError> {
        self.check_cancel()?;
        self.progress.current.clone_from(&place.path);
        let start = match meta.read_start(reader) {
            Ok(start) => start,
            Err(error) => {
                self.check_cancel()?;
                return Err(io_error(&place.path, error));
            }
        };
        if start.len() < SMALL_FILE {
            let weight = start.len() as u64;
            return self.hand_over(path, rel, place, meta, Contents::Memory(start), weight);
        }
        let writing = self.writing.clone();
        writing.write(&place, meta, &mut (&start[..]).chain(reader), || {
            self.emit(false);
        })?;
        self.written(path.to_path_buf(), place.path);
        Ok(())
    }

    fn written(&mut self, path: PathBuf, target: PathBuf) {
        self.written.insert(path, target);
        self.progress.files_done += 1;
        self.emit(false);
    }

    /// Leave a file for another thread to write.
    fn hand_over(
        &mut self,
        path: &Path,
        rel: &Path,
        place: Place,
        meta: Meta,
        contents: Contents,
        weight: u64,
    ) -> Result<(), ArchiveError> {
        while self.writers.as_ref().is_some_and(Pool::is_full) {
            self.take_written()?;
        }
        let writing_owned = self.writing.clone();
        let writing = &writing_owned;
        let writers = self.writers.get_or_insert_with(|| {
            let writing = writing.clone();
            Pool::new(disk_threads(), WRITE_BEHIND, move || {
                let writing = writing.clone();
                Box::new(move |job| writing.run(job, None))
            })
        });
        let target = place.path.clone();
        let job = WriteJob {
            place,
            meta,
            contents,
        };
        writers
            .submit(weight, job)
            .map_err(|error| io_error(&target, error))?;
        self.progress.current.clone_from(&target);
        self.in_flight.push_back(InFlight {
            path: path.to_path_buf(),
            rel: rel.to_path_buf(),
            target,
        });
        while let Some(result) = self.writers.as_mut().and_then(Pool::ready) {
            self.after_writing(result)?;
        }
        Ok(())
    }

    /// Wait for the first file handed over.
    fn take_written(&mut self) -> Result<(), ArchiveError> {
        let Some(mut writers) = self.writers.take() else {
            return Ok(());
        };
        let result = writers.wait(|| self.emit(false));
        self.writers = Some(writers);
        result.map_or(Ok(()), |result| self.after_writing(result))
    }

    fn after_writing(
        &mut self,
        result: io::Result<Result<(), ArchiveError>>,
    ) -> Result<(), ArchiveError> {
        let Some(file) = self.in_flight.pop_front() else {
            return Ok(());
        };
        match result.unwrap_or_else(|error| Err(io_error(&file.target, error))) {
            Ok(()) => {
                self.written(file.path, file.target);
                Ok(())
            }
            Err(error) => {
                if stops_everything(&error) {
                    self.writing.halted.store(true, Ordering::Relaxed);
                }
                self.note(file.rel, error)
            }
        }
    }

    /// Wait until nothing is left to write, and return the first error that stops everything.
    fn finish_writing(&mut self) -> Result<(), ArchiveError> {
        let mut result = Ok(());
        while !self.in_flight.is_empty() {
            let taken = self.take_written();
            if result.is_ok() {
                result = taken;
            }
        }
        result
    }

    /// An entry that keeps what is already there is no longer to be waited for.
    fn leave_out(&mut self, kind: EntryKind, meta: Meta) {
        if kind == EntryKind::File {
            self.progress.leave_out(1, meta.size.unwrap_or(0));
        }
    }

    /// The path to write, after asking about anything already there. `None` skips the entry.
    fn resolve(
        &mut self,
        rel: &Path,
        kind: EntryKind,
        meta: Meta,
    ) -> Result<Option<Place>, ArchiveError> {
        let (parent, name) = (
            rel.parent().unwrap_or(Path::new("")),
            rel.file_name().unwrap_or_default(),
        );
        let new_folder = self.folder(parent)?;
        let parent = self.dest_root.join(parent);
        let free = |path| {
            Ok(Some(Place {
                path,
                replaces: false,
            }))
        };
        let place = same_place(&parent.join(name));
        let repeated = !self.taken.insert(place);
        if new_folder && !repeated && is_storable_name(name) {
            return free(parent.join(name));
        }
        if repeated {
            // The same name twice in the archive: the first one has to be there to ask.
            self.finish_writing()?;
        }
        let target = validate_destination_path(&parent, Path::new(name))?;
        let Ok(existing) = fs::symlink_metadata(&target) else {
            return free(target);
        };
        let decision = match (self.apply_all, self.policy) {
            (Some(saved), _) => saved,
            (None, ConflictPolicy::Overwrite) => ConflictDecision::Overwrite,
            (None, ConflictPolicy::Skip) => ConflictDecision::Skip,
            (None, ConflictPolicy::Rename) => ConflictDecision::Rename,
            (None, ConflictPolicy::KeepBoth) => ConflictDecision::KeepBoth,
            (None, ConflictPolicy::Merge) => ConflictDecision::Merge,
            (None, ConflictPolicy::NewerOnly) => ConflictDecision::NewerOnly,
            (None, ConflictPolicy::RenameExisting) => ConflictDecision::RenameExisting,
            (None, ConflictPolicy::Ask) => {
                let destination_kind = if existing.is_dir() {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                self.progress.bytes_done = self.writing.bytes.load(Ordering::Relaxed);
                self.progress
                    .begin_wait(self.ctx.id, &mut *self.ctx.progress);
                let answer = self.ctx.resolver.decide(
                    &OpConflict {
                        id: self.ctx.id,
                        source: self.archive.join(rel),
                        destination: target.clone(),
                        kind,
                        metadata: ConflictMetadata {
                            source_kind: Some(kind),
                            source_size: meta.size,
                            source_modified: meta.modified,
                            destination_kind: Some(destination_kind),
                            destination_size: existing.is_file().then_some(existing.len()),
                            destination_modified: existing.modified().ok(),
                        },
                    },
                    &self.ctx.cancel,
                );
                // Files handed over earlier were written meanwhile.
                self.progress.bytes_done = self.writing.bytes.load(Ordering::Relaxed);
                self.progress.end_wait();
                if answer.apply_to_all {
                    self.apply_all = Some(answer.decision);
                }
                answer.decision
            }
        };
        let mut renamed = |style| {
            let mut path = unique_name(&parent, name, style, false);
            if !self.taken.insert(same_place(&path)) {
                self.finish_writing()?;
                path = unique_name(&parent, name, style, false);
                self.taken.insert(same_place(&path));
            }
            free(path)
        };
        match decision {
            ConflictDecision::Cancel => Err(ArchiveError::Cancelled),
            ConflictDecision::Skip => {
                self.leave_out(kind, meta);
                Ok(None)
            }
            ConflictDecision::Rename => renamed(NameStyle::Numbered),
            ConflictDecision::KeepBoth => renamed(NameStyle::Copy),
            ConflictDecision::RenameExisting => {
                let mut backup = unique_name(&parent, name, NameStyle::Numbered, false);
                if !self.taken.insert(same_place(&backup)) {
                    self.finish_writing()?;
                    backup = unique_name(&parent, name, NameStyle::Numbered, false);
                    self.taken.insert(same_place(&backup));
                }
                fs::rename(&target, &backup).map_err(|source| ArchiveError::Io {
                    path: target.clone(),
                    source,
                })?;
                free(target)
            }
            ConflictDecision::NewerOnly
                if meta
                    .modified
                    .zip(existing.modified().ok())
                    .is_some_and(|(src, dst)| src <= dst) =>
            {
                self.leave_out(kind, meta);
                Ok(None)
            }
            // A whole folder is never deleted to make room for one file.
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly
                if existing.is_dir() =>
            {
                Err(ArchiveError::Io {
                    path: target,
                    source: io::ErrorKind::IsADirectory.into(),
                })
            }
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly => {
                Ok(Some(Place {
                    path: target,
                    replaces: true,
                }))
            }
        }
    }

    fn zip(&mut self) -> Result<(), ArchiveError> {
        let view = FileView::open(self.archive).map_err(|e| io_error(self.archive, e))?;
        let mapped_bytes: Option<Arc<cajonera_mmap::FileMap>> = view.mapped_arc();
        let mut zip = ZipArchive::new(view).map_err(|error| corrupt(self.archive, error))?;
        let count = zip.len();

        enum ZipEntryInfo {
            File {
                index: usize,
                rel: PathBuf,
                meta: Meta,
                raw_slice: Option<(usize, usize, u32, zip::CompressionMethod)>,
                encrypted: bool,
            },
            Dir {
                rel: PathBuf,
            },
            Symlink {
                index: usize,
                rel: PathBuf,
                encrypted: bool,
            },
        }

        let mut planned = Vec::with_capacity(count);
        let mut totals: Vec<(PathBuf, u64)> = Vec::with_capacity(count);

        for index in 0..count {
            self.check_cancel()?;
            let raw = match zip.by_index_raw(index) {
                Ok(entry) => {
                    let name = match entry.name() {
                        Ok(n) => n.into_owned(),
                        Err(error) => {
                            self.note(self.archive.to_path_buf(), corrupt(self.archive, error))?;
                            continue;
                        }
                    };
                    let size = entry.size();
                    let modified = time::zip_modified(&entry);
                    let mode = entry.unix_mode();
                    let is_symlink = entry.is_symlink();
                    let is_dir = entry.is_dir();
                    let encrypted = entry.encrypted();
                    let raw_slice = if !is_dir
                        && !is_symlink
                        && !encrypted
                        && size < SMALL_FILE as u64
                        && matches!(
                            entry.compression(),
                            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
                        )
                        && mapped_bytes.is_some()
                    {
                        entry.data_start().and_then(|start| {
                            let start = usize::try_from(start).ok()?;
                            let csize = usize::try_from(entry.compressed_size()).ok()?;
                            let end = start.checked_add(csize)?;
                            let map_len = mapped_bytes.as_ref()?.len();
                            (end <= map_len).then_some((
                                start,
                                csize,
                                entry.crc32(),
                                entry.compression(),
                            ))
                        })
                    } else {
                        None
                    };
                    (
                        name, size, modified, mode, is_symlink, is_dir, raw_slice, encrypted,
                    )
                }
                Err(error) => {
                    self.note(self.archive.to_path_buf(), corrupt(self.archive, error))?;
                    continue;
                }
            };
            let (name, size, modified, mode, is_symlink, is_dir, raw_slice, encrypted) = raw;
            let Some((path, rel)) = self.accept(&name)? else {
                continue;
            };
            if is_symlink {
                planned.push(ZipEntryInfo::Symlink {
                    index,
                    rel,
                    encrypted,
                });
            } else if is_dir {
                planned.push(ZipEntryInfo::Dir { rel });
            } else {
                totals.push((path, size));
                planned.push(ZipEntryInfo::File {
                    index,
                    rel,
                    meta: Meta {
                        size: Some(size),
                        modified,
                        mode,
                    },
                    raw_slice,
                    encrypted,
                });
            }
        }
        self.set_totals(totals.iter().map(|(path, size)| (path.as_path(), *size)));
        drop(totals);

        // Nothing is created or moved until the password opens something. The smallest file is
        // read whole: opening it is not enough to know that the password is right.
        let locked = planned.iter().filter_map(|entry| match entry {
            ZipEntryInfo::File {
                index,
                encrypted: true,
                meta,
                ..
            } => Some((*index, meta.size.unwrap_or(0))),
            ZipEntryInfo::Symlink {
                index,
                encrypted: true,
                ..
            } => Some((*index, 0)),
            _ => None,
        });
        if let Some((index, size)) = locked.min_by_key(|&(_, size)| (size == 0, size)) {
            let noted = self.errors.len();
            self.zip_entry(&mut zip, index, Path::new(""), true, |job, entry| {
                if size > SMALL_FILE as u64 || job.trusted {
                    return Ok(());
                }
                job.check_cancel()?;
                match io::copy(&mut entry.take(SMALL_FILE as u64 + 1), &mut io::sink()) {
                    Ok(read) => job.trusted = read > 0,
                    Err(_) => return Err(password::wrong(job.archive)),
                }
                Ok(())
            })?;
            // An entry that cannot be opened is told when its turn comes.
            self.errors.truncate(noted);
        }

        let mut tasks: Vec<ZipFileTask> = Vec::with_capacity(planned.len());
        for entry in planned {
            self.check_cancel()?;
            match entry {
                ZipEntryInfo::Symlink {
                    index,
                    rel,
                    encrypted,
                } => self.zip_entry(&mut zip, index, &rel, encrypted, |job, entry| {
                    job.link_target(rel.clone(), entry, encrypted)
                })?,
                ZipEntryInfo::Dir { rel } => self.directory(&rel)?,
                ZipEntryInfo::File {
                    index,
                    rel,
                    meta,
                    raw_slice,
                    encrypted,
                } => match self.resolve(&rel, EntryKind::File, meta) {
                    Ok(Some(place)) => tasks.push(ZipFileTask {
                        index,
                        rel,
                        place,
                        meta,
                        raw_slice,
                        encrypted,
                    }),
                    Ok(None) => {}
                    Err(error) => self.note(rel, error)?,
                },
            }
        }

        if tasks.is_empty() {
            return Ok(());
        }

        if tasks.iter().any(|task| task.encrypted) {
            return self.zip_encrypted(&mut zip, tasks);
        }

        // Group tasks by parent directory (LPT: largest folders first) so each worker owns one
        // directory at a time, eliminating cross-thread NTFS `$I30` directory-lock contention.
        // Large files (`>= SMALL_FILE`) run as individual units first so none trails at the end.
        let mut units: Vec<Vec<usize>> = Vec::new();
        let mut by_parent: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for (ti, task) in tasks.iter().enumerate() {
            if task.meta.size.unwrap_or(0) >= SMALL_FILE as u64 {
                units.push(vec![ti]);
            } else {
                let parent = task
                    .place
                    .path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                by_parent.entry(parent).or_default().push(ti);
            }
        }
        let mut dir_groups: Vec<Vec<usize>> = by_parent.into_values().collect();
        dir_groups.sort_unstable_by_key(|g| std::cmp::Reverse(g.len()));
        units.extend(dir_groups);

        // On Windows, 8 concurrent folder-owning workers saturate NVMe without thrashing
        // NTFS `$LogFile` / antivirus minifilters (measured 3× faster than 16 threads on 10k files).
        #[cfg(windows)]
        let worker_count = std::thread::available_parallelism()
            .map_or(4, std::num::NonZero::get)
            .clamp(2, 8)
            .min(units.len());
        #[cfg(not(windows))]
        let worker_count = cpu_threads().min(units.len()).max(1);

        let next = std::sync::atomic::AtomicUsize::new(0);
        let done_files = AtomicU64::new(0);
        let finished_workers = std::sync::atomic::AtomicUsize::new(0);
        let results: parking_lot::Mutex<Vec<(usize, Result<(), ArchiveError>)>> =
            parking_lot::Mutex::new(Vec::with_capacity(tasks.len()));
        let next_ref = &next;
        let done_ref = &done_files;
        let finished_ref = &finished_workers;
        let results_ref = &results;
        let writing_owned = self.writing.clone();
        let writing = &writing_owned;
        let tasks_ref = &tasks;
        let units_ref = &units;
        let mapped_ref = mapped_bytes.as_deref();
        let base_files_done = self.progress.files_done;

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let mut local_zip = zip.clone();
                handles.push(scope.spawn(move || {
                    let mut decomp = flate2::Decompress::new(false);
                    let mut out_buf = Vec::with_capacity(64 * 1024);
                    let mut local_results = Vec::new();
                    loop {
                        if writing.cancel.is_cancelled() || writing.halted.load(Ordering::Relaxed) {
                            break;
                        }
                        let ui = next_ref.fetch_add(1, Ordering::Relaxed);
                        let Some(group) = units_ref.get(ui) else {
                            break;
                        };
                        for &ti in group {
                            if writing.cancel.is_cancelled()
                                || writing.halted.load(Ordering::Relaxed)
                            {
                                break;
                            }
                            let task = &tasks_ref[ti];
                            let res = if let (Some(map), Some((start, csize, crc, method))) =
                                (mapped_ref, task.raw_slice)
                            {
                                let comp = &map[start..start + csize];
                                let decoded: Result<&[u8], ArchiveError> = match method {
                                    zip::CompressionMethod::Stored => {
                                        if crc32fast::hash(comp) == crc {
                                            Ok(comp)
                                        } else {
                                            Err(corrupt(&writing.archive, "CRC mismatch"))
                                        }
                                    }
                                    zip::CompressionMethod::Deflated => {
                                        let expected = task.meta.size.unwrap_or(0) as usize;
                                        out_buf.clear();
                                        out_buf.reserve(expected);
                                        decomp.reset(false);
                                        match decomp.decompress_vec(
                                            comp,
                                            &mut out_buf,
                                            flate2::FlushDecompress::Finish,
                                        ) {
                                            Ok(_)
                                                if out_buf.len() == expected
                                                    && crc32fast::hash(&out_buf) == crc =>
                                            {
                                                Ok(&out_buf[..])
                                            }
                                            Ok(_) => Err(corrupt(
                                                &writing.archive,
                                                "CRC or size mismatch",
                                            )),
                                            Err(e) => Err(corrupt(&writing.archive, e)),
                                        }
                                    }
                                    _ => unreachable!(),
                                };
                                match decoded {
                                    Ok(bytes) => writing.write_small(&task.place, task.meta, bytes),
                                    Err(e) => Err(e),
                                }
                            } else {
                                let job = WriteJob {
                                    place: task.place.clone(),
                                    meta: task.meta,
                                    contents: Contents::Zip(task.index),
                                };
                                writing.run(job, Some(&mut local_zip))
                            };
                            if res.is_ok() {
                                done_ref.fetch_add(1, Ordering::Relaxed);
                            } else if let Err(ref err) = res
                                && stops_everything(err)
                            {
                                writing.halted.store(true, Ordering::Relaxed);
                            }
                            local_results.push((ti, res));
                        }
                    }
                    if !local_results.is_empty() {
                        results_ref.lock().extend(local_results);
                    }
                    finished_ref.fetch_add(1, Ordering::Release);
                }));
            }
            // Relay live progress and cancellation while workers run.
            while finished_ref.load(Ordering::Acquire) < worker_count {
                self.progress.files_done = base_files_done + done_ref.load(Ordering::Relaxed);
                self.emit(false);
                std::thread::sleep(Duration::from_millis(10));
            }
            for h in handles {
                let _ = h.join();
            }
        });

        self.progress.files_done = base_files_done;

        let mut fatal = None;
        for (ti, res) in results.into_inner() {
            let task = &tasks[ti];
            match res {
                Ok(()) => {
                    self.progress.files_done += 1;
                }
                Err(error) => {
                    if let Err(stop) = self.note(task.rel.clone(), error)
                        && fatal.is_none()
                    {
                        fatal = Some(stop);
                    }
                }
            }
        }
        self.emit(false);
        if let Some(err) = fatal {
            return Err(err);
        }
        Ok(())
    }

    /// Extract the files of a ZIP one at a time, asking for the password when one needs it.
    fn zip_encrypted(
        &mut self,
        zip: &mut Zip,
        tasks: Vec<ZipFileTask>,
    ) -> Result<(), ArchiveError> {
        for task in tasks {
            self.zip_entry(zip, task.index, &task.rel, task.encrypted, |job, entry| {
                let place = task.place.clone();
                job.protected(
                    &task.rel,
                    &task.rel,
                    place,
                    task.meta,
                    entry,
                    task.encrypted,
                )
            })?;
        }
        Ok(())
    }

    /// Open an entry of a ZIP and `read` it, as many times as passwords it takes.
    fn zip_entry(
        &mut self,
        zip: &mut Zip,
        index: usize,
        rel: &Path,
        encrypted: bool,
        mut read: impl FnMut(&mut Self, &mut dyn Read) -> Result<(), ArchiveError>,
    ) -> Result<(), ArchiveError> {
        loop {
            self.check_cancel()?;
            let opened = if encrypted {
                self.ensure_password()?;
                zip.by_index_decrypt(index, self.password_bytes().unwrap_or_default())
            } else {
                zip.by_index(index)
            };
            let result = match opened {
                Ok(mut entry) => read(self, &mut entry),
                Err(error) if encrypted && password::zip_needs_password(&error) => {
                    Err(password::wrong(self.archive))
                }
                Err(error) => self.note(rel.to_path_buf(), corrupt(self.archive, error)),
            };
            match result {
                // One byte tells most wrong passwords of old archives; the checksum, the rest.
                Err(error) if password::needs_password(&error) => self.next_password(&error)?,
                result => return result,
            }
        }
    }

    fn tar(&mut self, format: ArchiveFormat) -> Result<(), ArchiveError> {
        let read_error = |source| ArchiveError::Io {
            path: self.archive.to_path_buf(),
            source,
        };
        let mut tar = tar::Archive::new(decode::open_tar(self.archive, format)?);
        for entry in tar.entries().map_err(read_error)? {
            self.check_cancel()?;
            // Past a damaged header there is no way to find the next entry.
            let mut entry = entry.map_err(|source| ArchiveError::Io {
                path: self.archive.to_path_buf(),
                source,
            })?;
            let raw_name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let header = entry.header();
            let kind = header.entry_type();
            let meta = Meta {
                size: Some(entry.size()),
                modified: header
                    .mtime()
                    .ok()
                    .and_then(|secs| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(secs))),
                mode: header.mode().ok(),
            };
            let is_link = kind.is_symlink() || kind.is_hard_link();
            if !(is_link || kind.is_dir() || kind.is_file()) {
                continue;
            }
            let Some((path, rel)) = self.accept(&raw_name)? else {
                continue;
            };
            if is_link {
                let target = entry
                    .link_name_bytes()
                    .map(|name| String::from_utf8_lossy(&name).into_owned())
                    .unwrap_or_default();
                if kind.is_symlink() {
                    self.links.push(PendingLink::Symbolic { rel, target });
                } else {
                    match sanitize_archive_path(&target) {
                        Ok(source) => self.links.push(PendingLink::Hard { rel, source, meta }),
                        Err(error) => self.note(rel, error)?,
                    }
                }
            } else if kind.is_dir() {
                self.directory(&rel)?;
            } else {
                self.file(&path, &rel, meta, &mut entry)?;
            }
        }
        if format.requires_bsdtar() {
            // The converter only reports what it could not read when it ends.
            let cancel = self.ctx.cancel.clone();
            copy_capped(
                &mut tar.into_inner(),
                &mut std::io::sink(),
                self.archive,
                &|| cancel.is_cancelled(),
            )?;
        }
        Ok(())
    }

    fn seven_z(&mut self) -> Result<(), ArchiveError> {
        loop {
            match self.seven_z_once() {
                Err(error) if password::needs_password(&error) => self.next_password(&error)?,
                result => return result,
            }
        }
    }

    fn seven_z_once(&mut self) -> Result<(), ArchiveError> {
        let mut reader = open_7z(self.archive, self.password.as_ref())?;
        let encrypted = seven_z_encrypted(reader.archive());
        if encrypted.contains(&true) && self.password.is_none() {
            return Err(password::required(self.archive));
        }
        let files: Vec<(PathBuf, u64)> = reader
            .archive()
            .files
            .iter()
            .filter(|entry| !entry.is_directory())
            .filter_map(|entry| Some((sanitize_archive_path(entry.name()).ok()?, entry.size())))
            .collect();
        self.set_totals(files.iter().map(|(path, size)| (path.as_path(), *size)));

        let mut stopped = None;
        let mut next = 0;
        let result = reader.for_each_entries_with_decision(|entry, data| {
            let at = next;
            next += 1;
            if self.settled.contains(&at) {
                return Ok(sevenz_rust2::EntryDecision::Continue);
            }
            let result = self.seven_z_entry(at, entry, data, encrypted.get(at) == Some(&true));
            if !result.as_ref().is_err_and(password::needs_password) {
                self.settled.insert(at);
            }
            match result {
                // Unread data is skipped by the reader itself.
                Ok(()) => Ok(sevenz_rust2::EntryDecision::Continue),
                Err(error) => {
                    stopped = Some(error);
                    Ok(sevenz_rust2::EntryDecision::Stop)
                }
            }
        });
        if let Some(error) = stopped {
            return Err(error);
        }
        result.map_err(|error| {
            if password::sevenz_needs_password(&error) && !self.trusted {
                if self.password.is_some() {
                    password::wrong(self.archive)
                } else {
                    password::required(self.archive)
                }
            } else {
                corrupt(self.archive, error)
            }
        })
    }

    fn seven_z_entry(
        &mut self,
        at: usize,
        entry: &sevenz_rust2::ArchiveEntry,
        data: &mut dyn Read,
        encrypted: bool,
    ) -> Result<(), ArchiveError> {
        self.check_cancel()?;
        let Some((path, rel)) = self.accept(entry.name())? else {
            return Ok(());
        };
        if entry.is_directory() {
            return self.directory(&rel);
        }
        let meta = Meta {
            size: Some(entry.size()),
            modified: list::seven_z_modified(entry),
            mode: list::seven_z_mode(entry),
        };
        if meta.mode.is_some_and(list::is_symlink_mode) {
            return self.link_target(rel, data, encrypted);
        }
        self.protected_entry(at, &path, &rel, meta, data, encrypted)
    }

    fn rar(&mut self) -> Result<(), ArchiveError> {
        let mut first = true;
        loop {
            match self.rar_once(&mut first) {
                Err(error) if password::needs_password(&error) => self.next_password(&error)?,
                result => return result,
            }
        }
    }

    /// Extract what is not settled yet. `first` is whether nothing was read before.
    fn rar_once(&mut self, first: &mut bool) -> Result<(), ArchiveError> {
        let rar = rar::Rar::open_with(self.archive, self.password.as_ref())?;
        let files: Vec<(PathBuf, u64)> = rar
            .members
            .iter()
            .filter(|member| matches!(member.kind, rar::Kind::File | rar::Kind::Copy))
            .filter_map(|member| Some((sanitize_archive_path(&member.name).ok()?, member.size)))
            .collect();
        self.set_totals(files.iter().map(|(path, size)| (path.as_path(), *size)));
        if std::mem::take(first) && rar.is_cut() {
            let error = corrupt(self.archive, "the archive ends too early");
            self.note(self.archive.to_path_buf(), error)?;
        }

        // Before creating any folder.
        let locked = |member: &rar::Member| {
            member.encrypted
                && member.has_contents()
                && sanitize_archive_path(&member.name)
                    .is_ok_and(|path| self.output_path(&path).is_some())
        };
        if self.password.is_none() && rar.members.iter().any(locked) {
            return Err(password::required(self.archive));
        }

        let mut wanted = Vec::with_capacity(rar.members.len());
        for (index, member) in rar.members.iter().enumerate() {
            self.check_cancel()?;
            if self.settled.contains(&index) {
                wanted.push(None);
                continue;
            }
            let mut place = None;
            if let Some((path, rel)) = self.accept(&member.name)? {
                let meta = Meta {
                    size: Some(member.size),
                    modified: member.modified,
                    mode: member.mode,
                };
                match (member.kind, &member.target) {
                    (rar::Kind::Dir, _) => self.directory(&rel)?,
                    (rar::Kind::Link, Some(target)) => self.links.push(PendingLink::Symbolic {
                        rel,
                        target: target.clone(),
                    }),
                    (rar::Kind::Copy, target) => {
                        match sanitize_archive_path(target.as_deref().unwrap_or_default()) {
                            Ok(source) => self.links.push(PendingLink::Hard { rel, source, meta }),
                            Err(error) => self.note(rel, error)?,
                        }
                    }
                    (kind, _) if member.has_contents() => {
                        place = Some((path, rel, meta, kind == rar::Kind::Link, member.encrypted));
                    }
                    _ => self.file(&path, &rel, meta, &mut io::empty())?,
                }
            }
            if place.is_none() {
                self.settled.insert(index);
            }
            wanted.push(place);
        }
        if wanted.iter().all(Option::is_none) {
            return Ok(());
        }
        let mut contents = rar
            .read(
                wanted.iter().map(Option::is_some).collect(),
                self.ctx.cancel.clone(),
            )
            .map_err(|error| io_error(self.archive, error))?;
        loop {
            let next = contents.next();
            self.check_cancel()?;
            let Some(index) = next.map_err(|error| {
                if Refused::of(&error).is_some() && !self.trusted {
                    password::wrong(self.archive)
                } else {
                    corrupt(self.archive, error)
                }
            })?
            else {
                return Ok(());
            };
            let Some((path, rel, meta, is_link, encrypted)) =
                wanted.get_mut(index).and_then(Option::take)
            else {
                continue;
            };
            if is_link {
                self.link_target(rel, &mut contents, encrypted)?;
            } else {
                self.protected_entry(index, &path, &rel, meta, &mut contents, encrypted)?;
            }
            self.settled.insert(index);
        }
    }

    /// Take out the entries that `bsdtar` can name, each with its own process, and report that
    /// there are more.
    fn one_by_one(&mut self, table: bsdtar::Table) -> Result<(), ArchiveError> {
        for entry in table.entries {
            self.check_cancel()?;
            let Some(rel) = self.output_path(&entry.path) else {
                continue;
            };
            match entry.kind {
                EntryKind::Dir => self.directory(&rel)?,
                EntryKind::Symlink => self.links.push(PendingLink::Symbolic {
                    rel,
                    target: entry.link_target.unwrap_or_default(),
                }),
                EntryKind::File => {
                    let meta = Meta {
                        size: Some(entry.size),
                        modified: entry.modified,
                        mode: None,
                    };
                    let mut data =
                        bsdtar::open_entry(self.archive, &entry, table.missing.as_deref())?;
                    self.file(&entry.path, &rel, meta, &mut data)?;
                }
                _ => {}
            }
        }
        match table.missing {
            Some(message) => self.note(self.archive.to_path_buf(), corrupt(self.archive, message)),
            None => Ok(()),
        }
    }

    fn create_links(&mut self) -> Result<(), ArchiveError> {
        let (hard, symbolic): (Vec<_>, Vec<_>) = std::mem::take(&mut self.links)
            .into_iter()
            .partition(|link| matches!(link, PendingLink::Hard { .. }));
        for link in hard.into_iter().chain(symbolic) {
            self.check_cancel()?;
            match link {
                // A copy: the same contents, without tying the two files together.
                PendingLink::Hard { rel, source, meta } => {
                    let skipped = || ArchiveError::LinkSkipped {
                        link: rel.display().to_string(),
                        target: source.display().to_string(),
                    };
                    match self.written.get(&source).map(File::open) {
                        Some(Ok(mut data)) => self.file(&rel, &rel, meta, &mut data)?,
                        Some(Err(_)) | None => self.note(rel.clone(), skipped())?,
                    }
                }
                PendingLink::Symbolic { rel, target } => {
                    if let Err(error) = self.symlink(&rel, &target) {
                        self.note(rel, error)?;
                    }
                }
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    fn symlink(&mut self, rel: &Path, link: &str) -> Result<(), ArchiveError> {
        validate_symlink_target(rel, link)?;
        let Some(place) = self.resolve(rel, EntryKind::Symlink, Meta::default())? else {
            return Ok(());
        };
        let target = place.path;
        let io_error = |source| ArchiveError::Io {
            path: target.clone(),
            source,
        };
        if place.replaces && fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target).map_err(io_error)?;
        }
        std::os::unix::fs::symlink(link, &target).map_err(io_error)?;
        self.progress.files_done += 1;
        Ok(())
    }

    /// Creating links needs a special privilege on Windows: say so instead of losing them.
    #[cfg(not(unix))]
    fn symlink(&mut self, rel: &Path, link: &str) -> Result<(), ArchiveError> {
        validate_symlink_target(rel, link)?;
        Err(ArchiveError::LinkSkipped {
            link: rel.display().to_string(),
            target: link.to_owned(),
        })
    }
}

/// Extract a single file from `archive` into a managed temporary cache directory under
/// `cache_root` so it can be opened with the OS default application. The copy is read-only:
/// changes to it would never reach the archive.
pub fn extract_entry_to_cache(
    archive: &Path,
    inner: &Path,
    cache_root: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, ArchiveError> {
    extract_entry_to_cache_with(archive, inner, cache_root, None, cancel)
}

pub fn extract_entry_to_cache_with(
    archive: &Path,
    inner: &Path,
    cache_root: &Path,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    let format = detect(archive)?;
    let wanted = sanitize_archive_path(&inner.to_string_lossy())?;
    let meta = fs::metadata(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?;

    let buckets = cache_root.join("archives");
    let bucket = buckets.join(bucket_name(archive, &meta));
    let files = bucket.join("files");
    let io_error = |source| io_error(&files, source);
    fs::create_dir_all(&files).map_err(io_error)?;
    let _ = fs::write(bucket.join(CACHE_USED_MARK), b"");
    prune_cache(&buckets, &bucket);

    let target = validate_destination_path(&files, &wanted)?;
    if target.is_file() {
        return Ok(target);
    }
    let parent = target.parent().unwrap_or(&files);
    fs::create_dir_all(parent).map_err(io_error)?;
    let mut temp = new_temp(parent).map_err(io_error)?;
    copy_entry(archive, format, &wanted, &mut temp, password, cancel)?;
    temp.flush().map_err(io_error)?;
    if let Err(error) = temp.persist_noclobber(&target)
        && !target.is_file()
    {
        return Err(io_error(error.error));
    }
    if let Ok(meta) = fs::metadata(&target) {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = fs::set_permissions(&target, permissions);
    }
    Ok(target)
}

/// One bucket per version of an archive: path, size and date.
fn bucket_name(archive: &Path, meta: &fs::Metadata) -> String {
    let mut hasher = Sha256::new();
    hasher.update(archive.to_string_lossy().as_bytes());
    hasher.update(meta.len().to_le_bytes());
    if let Ok(modified) = meta.modified()
        && let Ok(since) = modified.duration_since(SystemTime::UNIX_EPOCH)
    {
        hasher.update(since.as_nanos().to_le_bytes());
    }
    hasher.finalize()[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Drop the buckets nobody used for [`CACHE_MAX_AGE`]. Only touches folders with our mark.
fn prune_cache(buckets: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(buckets) else {
        return;
    };
    for bucket in entries.flatten().map(|entry| entry.path()) {
        let old = fs::metadata(bucket.join(CACHE_USED_MARK))
            .and_then(|mark| mark.modified())
            .ok()
            .and_then(|used| used.elapsed().ok())
            .is_some_and(|age| age > CACHE_MAX_AGE);
        if old && bucket != current {
            make_writable(&bucket.join("files"));
            let _ = fs::remove_dir_all(&bucket);
        }
    }
}

/// Windows refuses to delete read-only files.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            make_writable(&entry.path());
        } else {
            let mut permissions = meta.permissions();
            permissions.set_readonly(false);
            let _ = fs::set_permissions(entry.path(), permissions);
        }
    }
}

#[cfg(not(windows))]
fn make_writable(_dir: &Path) {}

fn copy_entry(
    archive: &Path,
    format: ArchiveFormat,
    wanted: &Path,
    out: &mut dyn Write,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<(), ArchiveError> {
    let not_found = || ArchiveError::EntryNotFound {
        entry: wanted.display().to_string(),
    };
    let matches = |name: &str| sanitize_archive_path(name).is_ok_and(|path| path == wanted);
    match format {
        ArchiveFormat::Zip => {
            let mut zip = open_zip(archive)?;
            let index = (0..zip.len()).find(|&index| {
                zip.by_index_raw(index).is_ok_and(|entry| {
                    !entry.is_dir()
                        && !entry.is_symlink()
                        && entry.name().is_ok_and(|name| matches(&name))
                })
            });
            let index = index.ok_or_else(not_found)?;
            let encrypted = zip
                .by_index_raw(index)
                .map(|entry| entry.encrypted())
                .unwrap_or(false);
            let mut entry = if encrypted {
                let secret = password
                    .filter(|password| !password.is_empty())
                    .ok_or_else(|| password::required(archive))?;
                zip.by_index_decrypt(index, secret.as_bytes())
                    .map_err(|error| {
                        if password::zip_needs_password(&error) {
                            password::wrong(archive)
                        } else {
                            corrupt(archive, error)
                        }
                    })?
            } else {
                zip.by_index(index)
                    .map_err(|error| corrupt(archive, error))?
            };
            copy_protected(&mut entry, out, archive, encrypted, cancel)
        }
        ArchiveFormat::SevenZ => {
            let mut found = None;
            let mut reader = open_7z(archive, password)?;
            let encrypted = seven_z_encrypted(reader.archive());
            let mut next = 0;
            reader
                .for_each_entries_with_decision(|entry, data| {
                    let encrypted = encrypted.get(next) == Some(&true);
                    next += 1;
                    if cancel() {
                        found = Some(Err(ArchiveError::Cancelled));
                    } else if !entry.is_directory() && matches(entry.name()) {
                        found = Some(copy_protected(data, out, archive, encrypted, cancel));
                    } else {
                        return Ok(sevenz_rust2::EntryDecision::Continue);
                    }
                    Ok(sevenz_rust2::EntryDecision::Stop)
                })
                .map_err(|error| {
                    if password::sevenz_needs_password(&error) {
                        if password.is_some() {
                            password::wrong(archive)
                        } else {
                            password::required(archive)
                        }
                    } else {
                        corrupt(archive, error)
                    }
                })?;
            found.unwrap_or_else(|| Err(not_found()))
        }
        ArchiveFormat::Rar => {
            let rar = rar::Rar::open_with(archive, password)?;
            // A copy holds no data: read the file it names.
            let mut name = wanted.to_path_buf();
            for _ in 0..2 {
                let index = rar
                    .members
                    .iter()
                    .position(|member| {
                        matches!(member.kind, rar::Kind::File | rar::Kind::Copy)
                            && sanitize_archive_path(&member.name).is_ok_and(|path| path == name)
                    })
                    .ok_or_else(not_found)?;
                let member = &rar.members[index];
                if member.kind == rar::Kind::Copy {
                    name = member
                        .target
                        .as_deref()
                        .and_then(|target| sanitize_archive_path(target).ok())
                        .ok_or_else(not_found)?;
                    continue;
                }
                if !member.has_contents() {
                    return Ok(());
                }
                let encrypted = member.encrypted;
                if encrypted && password.is_none() {
                    return Err(password::required(archive));
                }
                let only = (0..rar.members.len()).map(|at| at == index).collect();
                let token = CancelToken::default();
                let mut contents = rar
                    .read(only, token)
                    .map_err(|error| io_error(archive, error))?;
                return match contents.next() {
                    Ok(Some(_)) => copy_protected(&mut contents, out, archive, encrypted, cancel),
                    Ok(None) => Err(not_found()),
                    Err(error) if Refused::of(&error).is_some() => {
                        if password.is_some() {
                            Err(password::wrong(archive))
                        } else {
                            Err(password::required(archive))
                        }
                    }
                    Err(error) => Err(corrupt(archive, error)),
                };
            }
            Err(not_found())
        }
        ArchiveFormat::Iso => {
            let table = bsdtar::Table::read(archive)?;
            let known = table.missing.clone();
            let entry = table
                .into_entries(archive, cancel)?
                .into_iter()
                .find(|entry| entry.path == wanted && entry.kind == EntryKind::File)
                .ok_or_else(not_found)?;
            let mut data = bsdtar::open_entry(archive, &entry, known.as_deref())?;
            copy_capped(&mut data, out, archive, cancel)
        }
        _ => {
            let read_error = |source| ArchiveError::Io {
                path: archive.to_path_buf(),
                source,
            };
            // A hard link holds no data: read again for the file it names.
            let mut name = wanted.to_path_buf();
            for _ in 0..2 {
                let mut linked = None;
                let mut tar = tar::Archive::new(decode::open_tar(archive, format)?);
                for entry in tar.entries().map_err(read_error)? {
                    if cancel() {
                        return Err(ArchiveError::Cancelled);
                    }
                    let mut entry = entry.map_err(read_error)?;
                    let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
                    if !sanitize_archive_path(&raw).is_ok_and(|path| path == name) {
                        continue;
                    }
                    let kind = entry.header().entry_type();
                    if kind.is_file() {
                        return copy_capped(&mut entry, out, archive, cancel);
                    }
                    if kind.is_hard_link() {
                        linked = entry.link_name_bytes().and_then(|target| {
                            sanitize_archive_path(&String::from_utf8_lossy(&target)).ok()
                        });
                        break;
                    }
                }
                name = linked.ok_or_else(not_found)?;
            }
            Err(not_found())
        }
    }
}

/// The same as [`copy_capped`]. What is encrypted and cannot be read needs another password.
fn copy_protected(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    archive: &Path,
    encrypted: bool,
    cancel: &dyn Fn() -> bool,
) -> Result<(), ArchiveError> {
    let mut reader = Watched::new(reader);
    let result = copy_capped(&mut reader, writer, archive, cancel);
    if encrypted && reader.failed {
        return Err(password::wrong(archive));
    }
    result
}

fn copy_capped(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    archive: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<(), ArchiveError> {
    let io_error = |source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    };
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut total = 0u64;
    loop {
        if cancel() {
            return Err(ArchiveError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(source) => return Err(io_error(source)),
        };
        total = total.saturating_add(n as u64);
        if total > MAX_CACHE_FILE_BYTES {
            return Err(corrupt(
                archive,
                "the file is too large to open from the archive; extract it instead",
            ));
        }
        writer.write_all(&buf[..n]).map_err(io_error)?;
    }
}
