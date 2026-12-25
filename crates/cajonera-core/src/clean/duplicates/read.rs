//! Reading one file safely: never through a symlink, never from the cloud, and only
//! trusted when the file did not change meanwhile.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

use super::Digest;

const CHUNK_BYTES: u64 = 256 * 1024;

#[derive(Debug)]
pub(super) enum ReadError {
    Cancelled,
    CloudOnly,
    /// Unreadable, no longer a regular file, or modified while it was read.
    Unusable,
}

impl From<io::Error> for ReadError {
    fn from(_: io::Error) -> Self {
        Self::Unusable
    }
}

/// What reading a file established.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Reading {
    pub digest: Digest,
    pub stamp: Stamp,
}

/// Cheap facts that change when a file is modified.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Stamp {
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Stamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

/// Current facts of a local regular file, without opening it.
pub(super) fn stamp(path: &Path) -> Result<Stamp, ReadError> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(ReadError::Unusable);
    }
    if cloud_only(&metadata) {
        return Err(ReadError::CloudOnly);
    }
    Ok(Stamp::of(&metadata))
}

/// Hash the first `limit` bytes of a file, or all of it.
pub(super) fn digest(
    path: &Path,
    limit: Option<u64>,
    stop: &(dyn Fn() -> bool + Sync),
    on_bytes: &(dyn Fn(u64) + Sync),
) -> Result<Reading, ReadError> {
    if stop() {
        return Err(ReadError::Cancelled);
    }
    // A link, a pipe or a cloud file is refused before it is opened.
    stamp(path)?;
    let file = open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(ReadError::Unusable);
    }
    if cloud_only(&metadata) {
        return Err(ReadError::CloudOnly);
    }
    let before = Stamp::of(&metadata);
    let wanted = limit.map_or(before.size, |limit| limit.min(before.size));

    let mut hasher = Sha256::new();
    let mut buffer = vec![0; wanted.clamp(1, CHUNK_BYTES) as usize];
    let mut reader = (&file).take(wanted);
    let mut total = 0;
    loop {
        if stop() {
            return Err(ReadError::Cancelled);
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        hasher.update(&buffer[..read]);
        total += read as u64;
        on_bytes(read as u64);
    }
    if total != wanted || Stamp::of(&file.metadata()?) != before {
        return Err(ReadError::Unusable);
    }
    Ok(Reading {
        digest: hasher.finalize().into(),
        stamp: before,
    })
}

#[cfg(unix)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    use rustix::fs::OFlags;

    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
}

/// `FILE_FLAG_OPEN_REPARSE_POINT` is deliberately absent: on deduplicated volumes it reads
/// placeholder bytes, which would make different files look identical.
#[cfg(windows)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

/// Whether the content is not on this computer (OneDrive Files On-Demand and similar):
/// reading it would download it.
#[cfg(windows)]
pub(super) fn cloud_only(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    recalls(metadata.file_attributes())
}

#[cfg(not(windows))]
pub(super) fn cloud_only(_: &Metadata) -> bool {
    false
}

/// `FILE_ATTRIBUTE_OFFLINE`, `_RECALL_ON_OPEN` or `_RECALL_ON_DATA_ACCESS`.
#[cfg(any(windows, test))]
pub(super) fn recalls(attributes: u32) -> bool {
    attributes & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

/// Dot names everywhere, plus the hidden attribute on Windows.
pub(super) fn hidden(name: &OsStr, metadata: &Metadata) -> bool {
    if name.as_encoded_bytes().starts_with(b".") {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}
