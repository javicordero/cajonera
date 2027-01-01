//! RAR archives: every version is read, including sets of volumes, and RAR 5 is written.

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use rars::filename::LegacyNameEncoding;
use rars::{
    ArchiveMember, ArchiveReadOptions, ArchiveReader, AttrSource, ExtractionDecision,
    ExtractionErrorAction, ReadCancellation,
};

use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::compress::{Shared, SourceItem, SourceKind};
use super::list::{RawArchiveEntry, is_symlink_mode};
use super::password::{self, ArchivePassword};
use super::pool::cpu_threads;
use super::safety::sanitize_archive_path;
use super::{ArchiveError, CompressionLevel, corrupt, io_error};

/// How an entry is stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Dir,
    File,
    /// A symbolic link whose target is in [`Member::target`], or is its contents.
    Link,
    /// The same contents as the entry named in [`Member::target`].
    Copy,
}

#[derive(Debug)]
pub(super) struct Member {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: Option<u32>,
    pub target: Option<String>,
    /// Whether there is anything to read.
    has_contents: bool,
    stored_name: Vec<u8>,
    pub encrypted: bool,
}

pub(super) struct Rar {
    volumes: Vec<rars::Archive>,
    pub members: Vec<Member>,
    password: Option<ArchivePassword>,
}

fn rar_error(path: &Path, error: rars::Error, had_password: bool) -> ArchiveError {
    if password::rar_needs_password(&error) || password::message_needs_password(&error.to_string())
    {
        return if had_password {
            password::wrong(path)
        } else {
            password::required(path)
        };
    }
    let message = match error {
        rars::Error::MissingVolume => "a volume of the archive is missing".to_owned(),
        error => error.to_string(),
    };
    corrupt(path, message)
}

impl Rar {
    /// Open `path` with `password` when the headers or the files are encrypted.
    pub(super) fn open_with(
        path: &Path,
        password: Option<&ArchivePassword>,
    ) -> Result<Self, ArchiveError> {
        let had_password = password.is_some_and(|password| !password.is_empty());
        let failed = |error| rar_error(path, error, had_password);
        // Opening it says whether it can be read at all.
        drop(super::decode::open_file(path)?);
        // With somebody to tell, a file that ends early still gives what comes before the cut.
        let carry_on = |_: &ArchiveMember, _: &rars::Error| Ok(ExtractionErrorAction::Continue);
        let secret = password
            .filter(|password| !password.is_empty())
            .map(ArchivePassword::as_bytes);
        let read = |path: &Path| {
            let mut options = ArchiveReadOptions::new().with_member_error_handler(&carry_on);
            options.password = secret;
            ArchiveReader::read_path_with_options(path, options)
        };
        let only = read(path).map_err(failed)?;
        let volumes = if only.is_volume() {
            let set = rars::volume_name::find_set(path);
            set.iter()
                .map(|volume| read(volume))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failed)?
        } else {
            vec![only]
        };
        let members = if volumes.len() == 1 && !volumes[0].is_volume() {
            volumes[0].members().collect()
        } else {
            rars::volume_members(&volumes).map_err(failed)?
        };
        let encoding =
            rars::detect_volume_legacy_name_encoding(&volumes).unwrap_or(LegacyNameEncoding::Cp850);
        let members = members
            .into_iter()
            .map(|member| Member::new(member, encoding))
            .collect();
        Ok(Self {
            volumes,
            members,
            password: password.cloned(),
        })
    }

    pub(super) fn needs_password(&self) -> bool {
        self.members.iter().any(|member| member.encrypted)
    }

    /// Whether the file ends before all its members do.
    pub(super) fn is_cut(&self) -> bool {
        self.volumes
            .iter()
            .filter_map(rars::Archive::truncation)
            .any(|cut| !cut.members_complete)
    }

    /// Read the contents of the members `wanted`, in the order of the archive.
    pub(super) fn read(self, wanted: Vec<bool>, cancel: CancelToken) -> io::Result<Contents> {
        // A few chunks, so decoding goes on while the previous ones are written.
        let (sender, messages) = sync_channel(16);
        let stop = ReadCancellation::new();
        let token = stop.clone();
        let thread = std::thread::Builder::new()
            .name("archive-reader".to_owned())
            .spawn(move || {
                let result = decode(&self, &wanted, &sender, &token);
                let _ = sender.send(Message::Finished(result.map_err(|error| error.to_string())));
            })?;
        Ok(Contents {
            messages,
            chunk: Vec::new(),
            position: 0,
            reading: false,
            stop,
            cancel,
            thread: Some(thread),
        })
    }
}

impl Member {
    fn new(member: ArchiveMember, encoding: LegacyNameEncoding) -> Self {
        let name = if member.name_is_unicode() || str::from_utf8(member.meta.name_bytes()).is_ok() {
            member.meta.name_lossy()
        } else {
            member.decoded_name(Some(encoding)).map_or_else(
                |_| member.meta.name_lossy(),
                |name| String::from_utf8_lossy(&name).into_owned(),
            )
        };
        let mode = match member.meta.attr_source() {
            AttrSource::Unix => u32::try_from(member.meta.file_attr).ok(),
            _ => None,
        };
        let redirection = member.readable_redirection();
        let kind = match redirection.map(|link| link.redirection_type) {
            Some(1..=3) => Kind::Link,
            Some(_) => Kind::Copy,
            None if member.meta.is_directory => Kind::Dir,
            None if mode.is_some_and(is_symlink_mode) => Kind::Link,
            None => Kind::File,
        };
        Self {
            name,
            kind,
            size: member.meta.unpacked_size,
            modified: member
                .times()
                .ok()
                .and_then(|times| times.modified)
                .and_then(|time| SystemTime::try_from(time).ok()),
            mode,
            target: redirection.map(|link| String::from_utf8_lossy(&link.target_name).into_owned()),
            has_contents: redirection.is_none() && member.meta.has_payload(),
            stored_name: member.meta.name,
            encrypted: member.meta.is_encrypted,
        }
    }

    pub(super) fn has_contents(&self) -> bool {
        self.has_contents
    }
}

/// The entries for the virtual folder.
pub(super) fn list_with(
    archive: &Path,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    let members = Rar::open_with(archive, password)?.members;
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    Ok(members
        .into_iter()
        .filter_map(|member| {
            Some(RawArchiveEntry {
                path: sanitize_archive_path(&member.name).ok()?,
                raw_name: member.name,
                kind: match member.kind {
                    Kind::Dir => EntryKind::Dir,
                    Kind::Link => EntryKind::Symlink,
                    Kind::File | Kind::Copy => EntryKind::File,
                },
                size: member.size,
                modified: member.modified,
                link_target: member.target,
            })
        })
        .collect())
}

enum Message {
    Begin(usize),
    Data(Vec<u8>),
    /// The member is complete and its checksum is right.
    End,
    Failed(String),
    Finished(Result<(), String>),
}

/// Passes what is decoded to whoever reads it.
struct Sink(SyncSender<Message>);

fn closed() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .send(Message::Data(buf.to_vec()))
            .map_err(|_| closed())?;
        Ok(buf.len())
    }

    /// The decoder flushes once, after checking the member.
    fn flush(&mut self) -> io::Result<()> {
        self.0.send(Message::End).map_err(|_| closed())
    }
}

fn decode(
    rar: &Rar,
    wanted: &[bool],
    sender: &SyncSender<Message>,
    stop: &ReadCancellation,
) -> rars::Result<()> {
    // Failures of the members nobody asked for are not worth telling.
    let telling = std::sync::atomic::AtomicBool::new(false);
    let failed = |member: &ArchiveMember, error: &rars::Error| {
        let message = if member.meta.is_encrypted || password::rar_needs_password(error) {
            if rar.password.is_some() {
                "wrong password".to_owned()
            } else {
                "the file is protected with a password".to_owned()
            }
        } else {
            error.to_string()
        };
        let told = !telling.swap(false, Ordering::Relaxed)
            || sender.send(Message::Failed(message)).is_ok();
        Ok(if told {
            ExtractionErrorAction::Continue
        } else {
            ExtractionErrorAction::Abort
        })
    };
    let mut options = ArchiveReadOptions::new()
        .with_threads(cpu_threads())
        .with_solid_skip_budget(u64::MAX)
        .with_member_error_handler(&failed)
        .with_cancellation(stop);
    if let Some(password) = rar
        .password
        .as_ref()
        .filter(|password| !password.is_empty())
    {
        options.password = Some(password.as_bytes());
    }
    let begin = |index: usize| -> rars::Result<Box<dyn Write>> {
        telling.store(true, Ordering::Relaxed);
        sender.send(Message::Begin(index)).map_err(|_| closed())?;
        Ok(Box::new(Sink(sender.clone())))
    };
    let next = Cell::new(0);
    let take = |index: usize| {
        next.set(index + 1);
        telling.store(false, Ordering::Relaxed);
        wanted.get(index) == Some(&true)
    };
    if let [archive] = &rar.volumes[..]
        && !archive.is_volume()
    {
        archive.extract_with_control(options, |_| {
            let index = next.get();
            Ok(if take(index) {
                ExtractionDecision::Extract(begin(index)?)
            } else {
                ExtractionDecision::Skip
            })
        })?;
        return Ok(());
    }
    rars::extract_volumes_to_with_options(&rar.volumes, options, |meta| {
        // Links are left out here: look for the member with this name.
        let mut index = next.get();
        while rar
            .members
            .get(index)
            .is_some_and(|member| member.stored_name != meta.name)
        {
            index += 1;
        }
        if take(index) {
            begin(index)
        } else {
            Ok(Box::new(io::sink()))
        }
    })
}

/// The contents of the wanted members, one after another. Reading gives the current one.
pub(super) struct Contents {
    messages: Receiver<Message>,
    chunk: Vec<u8>,
    position: usize,
    reading: bool,
    stop: ReadCancellation,
    cancel: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl Contents {
    fn message(&self) -> io::Result<Message> {
        loop {
            if self.cancel.is_cancelled() {
                return Err(io::Error::other("cancelled"));
            }
            match self.messages.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => return Ok(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("the reader stopped unexpectedly"));
                }
            }
        }
    }

    /// Go to the next member and return its index.
    pub(super) fn next(&mut self) -> io::Result<Option<usize>> {
        loop {
            match self.message()? {
                Message::Begin(index) => {
                    self.reading = true;
                    self.chunk.clear();
                    self.position = 0;
                    return Ok(Some(index));
                }
                Message::Finished(Ok(())) => return Ok(None),
                Message::Finished(Err(message)) => return Err(io::Error::other(message)),
                // The rest of a member that was not read to the end.
                Message::Data(_) | Message::End | Message::Failed(_) => {}
            }
        }
    }
}

impl Read for Contents {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.reading && self.position == self.chunk.len() {
            match self.message()? {
                Message::Data(chunk) => {
                    self.chunk = chunk;
                    self.position = 0;
                }
                Message::Failed(message) | Message::Finished(Err(message)) => {
                    self.reading = false;
                    return Err(io::Error::new(io::ErrorKind::InvalidData, message));
                }
                Message::End | Message::Begin(_) | Message::Finished(Ok(())) => {
                    self.reading = false;
                }
            }
        }
        if !self.reading {
            return Ok(0);
        }
        let n = (&self.chunk[self.position..]).read(buf)?;
        self.position += n;
        Ok(n)
    }
}

impl Drop for Contents {
    fn drop(&mut self) {
        self.stop.cancel();
        // The decoder may be waiting for room to send.
        while self.messages.recv().is_ok() {}
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Progress<'a>(&'a Shared, &'a [SourceItem]);

impl rars::WriteProgress for Progress<'_> {
    fn report(&self, event: rars::WriteProgressEvent<'_>) {
        use rars::{WriteOperation::Compression, WriteProgressEvent as Event};
        match event {
            Event::Advanced {
                operation: Compression,
                completed_bytes,
                ..
            } => {
                self.0.bytes.fetch_max(completed_bytes, Ordering::Relaxed);
            }
            Event::EntryFinished {
                operation: Compression,
                index,
                ..
            } if self
                .1
                .get(index)
                .is_some_and(|item| matches!(item.kind, SourceKind::File)) =>
            {
                self.0.files.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
    }

    fn is_cancelled(&self) -> bool {
        self.0.cancel.is_cancelled()
    }
}

/// Write `items` as a RAR 5 archive. `scratch` is a folder for large temporary data.
pub(super) fn write(
    out: &mut dyn Write,
    destination: &Path,
    scratch: &Path,
    items: &[SourceItem],
    level: CompressionLevel,
    shared: &Shared,
) -> Result<(), ArchiveError> {
    let mut builder =
        rars::Builder::new(rars::ArchiveVersion::Rar50).compression_level(Some(match level {
            CompressionLevel::Fast => 1,
            CompressionLevel::Normal => 3,
            CompressionLevel::Maximum => 5,
        }));
    for item in items {
        let name = item.archive_name.as_bytes().to_vec();
        let modified = item
            .meta
            .modified()
            .ok()
            .and_then(|time| rars::Timestamp::try_from(time).ok());
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            Some(item.meta.permissions().mode())
        };
        #[cfg(not(unix))]
        let mode = None;
        match &item.kind {
            SourceKind::Dir => builder.add_directory(name, modified, mode),
            SourceKind::File => {
                let source = rars::EntrySource::from_path(&item.disk_path);
                builder.add_source(name, source, modified, mode)
            }
            SourceKind::Link(target) => {
                let target = target.to_string_lossy().replace('\\', "/");
                builder.add_unix_symlink(name, target.into_bytes(), false, modified, mode)
            }
        }
        .map_err(|error| rar_error(&item.disk_path, error, false))?;
    }
    let resources = rars::WriterResources::default().with_temp_dir(scratch);
    builder
        .write_to(out, &resources, Some(&Progress(shared, items)))
        .map_err(|error| match error {
            rars::Error::Io(source) => {
                io_error(destination, io::Error::new(source.kind, source.message))
            }
            error => rar_error(destination, error, false),
        })
}
