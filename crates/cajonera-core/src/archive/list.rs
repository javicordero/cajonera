//! Virtual directory listing inside archives (read-only).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use zip::ZipArchive;

use crate::model::{EntryKind, FileEntry, MetaState, MimeInfo, MimeSource};

use super::decode::{open_file, open_tar};
use super::password::{self, ArchivePassword};
use super::safety::{normalize_inner_dir, sanitize_archive_path};
use super::{ArchiveError, ArchiveFormat, bsdtar, rar};

/// One entry discovered when scanning an archive's table of contents.
#[derive(Clone, Debug)]
pub struct RawArchiveEntry {
    /// Original name in the archive (used by `bsdtar -xOf`).
    pub raw_name: String,
    /// Sanitized relative path (guaranteed safe against zip-slip).
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub link_target: Option<String>,
}

/// List direct children of `inner` inside `archive` as read-only [`FileEntry`] values.
pub fn list_dir(
    archive: &Path,
    inner: &Path,
    show_hidden: bool,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<FileEntry>, ArchiveError> {
    list_dir_with(archive, inner, show_hidden, None, cancel)
}

/// The same as [`list_dir`], with `password` when the archive needs one to be read.
pub fn list_dir_with(
    archive: &Path,
    inner: &Path,
    show_hidden: bool,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<FileEntry>, ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    let format = ArchiveFormat::detect(archive).ok_or_else(|| ArchiveError::UnsupportedFormat {
        path: archive.to_path_buf(),
    })?;
    let inner_dir = normalize_inner_dir(inner)?;
    let raw = cached_entries(archive, format, password, cancel)?;
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    Ok(build_virtual_dir(archive, &inner_dir, &raw, show_hidden))
}

/// Tables of contents kept in memory, so entering a subfolder does not decompress the
/// whole archive again.
const CACHED_ARCHIVES: usize = 4;
const CACHED_ENTRIES_MAX: usize = 200_000;

struct CachedListing {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    /// The password it was read with. The names are not given without it.
    password: Option<ArchivePassword>,
    entries: Arc<Vec<RawArchiveEntry>>,
}

static CACHE: Mutex<Vec<CachedListing>> = Mutex::new(Vec::new());

fn stamp(archive: &Path) -> Result<(u64, Option<SystemTime>), ArchiveError> {
    let meta = std::fs::metadata(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?;
    Ok((meta.len(), meta.modified().ok()))
}

/// The table of contents already read for this exact file, if it is still in memory and was
/// read without a password or with this one.
pub(super) fn known_entries(
    archive: &Path,
    password: Option<&ArchivePassword>,
) -> Option<Arc<Vec<RawArchiveEntry>>> {
    let (len, modified) = stamp(archive).ok()?;
    CACHE
        .lock()
        .iter()
        .find(|known| known.path == archive && known.len == len && known.modified == modified)
        .filter(|known| known.password.is_none() || known.password.as_ref() == password)
        .map(|known| Arc::clone(&known.entries))
}

fn cached_entries(
    archive: &Path,
    format: ArchiveFormat,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Arc<Vec<RawArchiveEntry>>, ArchiveError> {
    if let Some(entries) = known_entries(archive, password) {
        return Ok(entries);
    }
    // Stamped before reading: a file that changes meanwhile is read again next time.
    let (len, modified) = stamp(archive)?;
    let entries = Arc::new(list_raw_entries_with(archive, format, password, cancel)?);
    let mut cache = CACHE.lock();
    cache.retain(|known| known.path != archive);
    if entries.len() <= CACHED_ENTRIES_MAX {
        if cache.len() >= CACHED_ARCHIVES {
            cache.remove(0);
        }
        cache.push(CachedListing {
            path: archive.to_path_buf(),
            len,
            modified,
            // The names of a ZIP are never encrypted.
            password: password.filter(|_| format != ArchiveFormat::Zip).cloned(),
            entries: Arc::clone(&entries),
        });
    }
    Ok(entries)
}

/// Scan all raw entries from `archive`. Unsafe paths (zip-slip) are skipped during listing
/// so browsing a malicious archive never crashes or leaks outside paths.
pub fn list_raw_entries(
    archive: &Path,
    format: ArchiveFormat,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    list_raw_entries_with(archive, format, None, cancel)
}

pub fn list_raw_entries_with(
    archive: &Path,
    format: ArchiveFormat,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    match format {
        ArchiveFormat::Zip => list_zip(archive, cancel),
        ArchiveFormat::SevenZ => list_7z(archive, password, cancel),
        ArchiveFormat::Rar => rar::list_with(archive, password, cancel),
        ArchiveFormat::Iso => bsdtar::list_entries(archive, cancel),
        _ => list_tar(open_tar(archive, format)?, archive, cancel),
    }
}

fn list_zip(
    archive: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    let file = open_file(archive)?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|err| ArchiveError::Corrupt {
        path: archive.to_path_buf(),
        message: err.to_string(),
    })?;
    let mut entries = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if cancel() {
            return Err(ArchiveError::Cancelled);
        }
        let Ok(entry) = zip.by_index_raw(i) else {
            continue;
        };
        let Ok(raw_name) = entry.name().map(std::borrow::Cow::into_owned) else {
            continue;
        };
        let Ok(clean) = sanitize_archive_path(&raw_name) else {
            continue;
        };
        let kind = if entry.is_dir() {
            EntryKind::Dir
        } else if entry.is_symlink() {
            EntryKind::Symlink
        } else {
            EntryKind::File
        };
        let modified = super::time::zip_modified(&entry);
        entries.push(RawArchiveEntry {
            raw_name,
            path: clean,
            kind,
            size: entry.size(),
            modified,
            link_target: None,
        });
    }
    Ok(entries)
}

pub(super) fn list_tar<R: Read>(
    reader: R,
    archive_path: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    let mut tar = tar::Archive::new(reader);
    let iter = tar.entries().map_err(|source| ArchiveError::Io {
        path: archive_path.to_path_buf(),
        source,
    })?;
    let mut entries = Vec::new();
    for item in iter {
        if cancel() {
            return Err(ArchiveError::Cancelled);
        }
        let entry = item.map_err(|source| ArchiveError::Io {
            path: archive_path.to_path_buf(),
            source,
        })?;
        let raw_name = entry
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(clean) = sanitize_archive_path(&raw_name) else {
            continue;
        };
        let header = entry.header();
        let entry_type = header.entry_type();
        let kind = if entry_type.is_dir() {
            EntryKind::Dir
        } else if entry_type.is_symlink() {
            EntryKind::Symlink
        } else if entry_type.is_file() || entry_type.is_hard_link() {
            EntryKind::File
        } else {
            continue;
        };
        let size = header.size().unwrap_or(0);
        let modified = header
            .mtime()
            .ok()
            .and_then(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)));
        let link_target = entry
            .link_name()
            .ok()
            .flatten()
            .map(|p| p.to_string_lossy().into_owned());
        entries.push(RawArchiveEntry {
            raw_name,
            path: clean,
            kind,
            size,
            modified,
            link_target,
        });
    }
    Ok(entries)
}

pub(super) fn seven_z_modified(entry: &sevenz_rust2::ArchiveEntry) -> Option<SystemTime> {
    entry
        .has_last_modified_date
        .then(|| SystemTime::from(entry.last_modified_date()))
}

/// The Unix mode 7-Zip keeps in the high half of the attributes, flagged by `0x8000`.
pub(super) fn seven_z_mode(entry: &sevenz_rust2::ArchiveEntry) -> Option<u32> {
    let attributes = entry.windows_attributes();
    (entry.has_windows_attributes && attributes & 0x8000 != 0).then_some(attributes >> 16)
}

pub(super) fn is_symlink_mode(mode: u32) -> bool {
    mode & 0o170_000 == 0o120_000
}

fn list_7z(
    archive: &Path,
    password: Option<&ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<RawArchiveEntry>, ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    let secret = match password {
        Some(password) if !password.is_empty() => sevenz_rust2::Password::new(password.as_str()),
        _ => sevenz_rust2::Password::empty(),
    };
    let reader = sevenz_rust2::ArchiveReader::open(archive, secret).map_err(|err| {
        if password::sevenz_needs_password(&err) {
            if password.is_some() {
                password::wrong(archive)
            } else {
                password::required(archive)
            }
        } else {
            ArchiveError::Corrupt {
                path: archive.to_path_buf(),
                message: err.to_string(),
            }
        }
    })?;
    let mut entries = Vec::with_capacity(reader.archive().files.len());
    for entry in &reader.archive().files {
        if cancel() {
            return Err(ArchiveError::Cancelled);
        }
        let raw_name = entry.name().to_owned();
        let Ok(clean) = sanitize_archive_path(&raw_name) else {
            continue;
        };
        let kind = if entry.is_directory() {
            EntryKind::Dir
        } else if seven_z_mode(entry).is_some_and(is_symlink_mode) {
            EntryKind::Symlink
        } else {
            EntryKind::File
        };
        let modified = seven_z_modified(entry);
        entries.push(RawArchiveEntry {
            raw_name,
            path: clean,
            kind,
            size: entry.size(),
            modified,
            link_target: None,
        });
    }
    Ok(entries)
}

/// Build the direct children of `inner_dir` from a flat list of sanitized archive entries,
/// synthesizing intermediate directories when an archive omits explicit directory records.
pub fn build_virtual_dir(
    archive: &Path,
    inner_dir: &Path,
    raw: &[RawArchiveEntry],
    show_hidden: bool,
) -> Vec<FileEntry> {
    let mut children: BTreeMap<OsString, ChildRecord> = BTreeMap::new();

    for entry in raw {
        let Ok(rest) = entry.path.strip_prefix(inner_dir) else {
            continue;
        };
        let mut comps = rest.components();
        let Some(Component::Normal(first)) = comps.next() else {
            continue;
        };
        let has_more = comps.next().is_some();
        let name = first.to_os_string();

        if has_more {
            // Synthesize intermediate directory.
            children
                .entry(name)
                .and_modify(|rec| {
                    rec.kind = EntryKind::Dir;
                    rec.size = None;
                })
                .or_insert_with(|| ChildRecord {
                    kind: EntryKind::Dir,
                    size: None,
                    modified: entry.modified,
                });
        } else {
            let is_dir = entry.kind == EntryKind::Dir;
            children
                .entry(name)
                .and_modify(|rec| {
                    // Explicit directory record upgrades metadata; file never downgrades a dir.
                    if is_dir {
                        rec.kind = EntryKind::Dir;
                        rec.size = None;
                        if entry.modified.is_some() {
                            rec.modified = entry.modified;
                        }
                    } else if rec.kind != EntryKind::Dir {
                        rec.kind = entry.kind;
                        rec.size = Some(entry.size);
                        rec.modified = entry.modified;
                    }
                })
                .or_insert_with(|| ChildRecord {
                    kind: entry.kind,
                    size: if is_dir { None } else { Some(entry.size) },
                    modified: entry.modified,
                });
        }
    }

    let mut result = Vec::with_capacity(children.len());
    let shared_parent = crate::model::SharedPath::new(if inner_dir.as_os_str().is_empty() {
        archive.to_path_buf()
    } else {
        archive.join(inner_dir)
    });
    let mut next_id: u32 = 1;
    for (name, rec) in children {
        let display = name.to_string_lossy();
        let hidden = display.starts_with('.');
        if hidden && !show_hidden {
            continue;
        }
        let rel = if inner_dir.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            inner_dir.join(&name)
        };
        let (mime, icon) = if rec.kind == EntryKind::Dir {
            (None, "folder".to_owned())
        } else {
            let mime_str = mime_guess::from_path(&rel)
                .first_raw()
                .unwrap_or(crate::mime::OCTET_STREAM);
            let icon = icon_for_mime(mime_str);
            (
                Some(MimeInfo {
                    mime: crate::model::SharedStr::new(mime_str),
                    source: MimeSource::Extension,
                }),
                icon,
            )
        };
        result.push(FileEntry {
            id: next_id,
            parent: Some(shared_parent.clone()),
            name: name.into_boxed_os_str(),
            kind: rec.kind,
            hidden,
            readonly: true,
            size: rec.size,
            modified: rec.modified,
            mime,
            icon: crate::model::SharedStr::from(icon),
            meta: MetaState::Ready,
            extra: None,
        });
        next_id = next_id.saturating_add(1);
    }
    result
}

struct ChildRecord {
    kind: EntryKind,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

fn icon_for_mime(mime: &str) -> String {
    if mime.starts_with("image/") {
        "image-x-generic".to_owned()
    } else if mime.starts_with("video/") {
        "video-x-generic".to_owned()
    } else if mime.starts_with("audio/") {
        "audio-x-generic".to_owned()
    } else if mime.starts_with("text/") {
        "text-x-generic".to_owned()
    } else if mime == "application/pdf" {
        "application-pdf".to_owned()
    } else if mime.contains("zip")
        || mime.contains("tar")
        || mime.contains("compressed")
        || mime.contains("archive")
    {
        "package-x-generic".to_owned()
    } else {
        "application-octet-stream".to_owned()
    }
}
