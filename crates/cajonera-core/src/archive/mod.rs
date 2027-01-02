//! Read-only virtual archive browsing, safe extraction (with zip-slip protection),
//! single-entry cache extraction, and multi-format compression.
//!
//! Pure-Rust backends handle `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`,
//! `.tar.zst`/`.tzst`, `.7z` and `.rar`. An optional `bsdtar` backend (libarchive's `bsdtar`
//! on Unix or `%SystemRoot%\System32\tar.exe` on Windows) extends read/extract support to
//! `.iso` when available.

pub mod bsdtar;
mod chunks;
pub mod compress;
mod decode;
pub mod extract;
pub mod list;
pub mod password;
mod pool;
mod rar;
pub mod safety;
#[cfg(test)]
mod tests;
mod time;
mod zip_write;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::events::{ConflictPolicy, FsError, OpOutcome};
use crate::fsops::OpContext;
use crate::model::FileEntry;
use crate::nav::Location;

/// Archive container formats recognized for virtual browsing and extraction.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    SevenZ,
    Rar,
    Iso,
}

impl ArchiveFormat {
    /// Detect archive format from file name / extension (case-insensitive).
    pub fn detect(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
            Some(Self::TarXz)
        } else if name.ends_with(".tar.zst") || name.ends_with(".tzst") {
            Some(Self::TarZst)
        } else if name.ends_with(".tar") {
            Some(Self::Tar)
        } else if name.ends_with(".zip") {
            Some(Self::Zip)
        } else if name.ends_with(".7z") {
            Some(Self::SevenZ)
        } else if name.ends_with(".rar") {
            Some(Self::Rar)
        } else if name.ends_with(".iso") {
            Some(Self::Iso)
        } else {
            None
        }
    }

    /// True if `path` has a recognized archive extension.
    pub fn is_archive(path: &Path) -> bool {
        Self::detect(path).is_some()
    }

    /// Whether this format requires `bsdtar` (no pure-Rust reader).
    pub fn requires_bsdtar(self) -> bool {
        matches!(self, Self::Iso)
    }

    /// Strip the full archive suffix (including compound `.tar.gz`/`.tar.xz`/`.tar.zst`)
    /// to derive a clean folder/base name.
    pub fn stem_of(path: &Path) -> String {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return "archive".to_owned();
        };
        let lower = name.to_ascii_lowercase();
        for suffix in [
            ".tar.gz", ".tar.xz", ".tar.zst", ".tgz", ".txz", ".tzst", ".tar", ".zip", ".7z",
            ".rar", ".iso",
        ] {
            if lower.ends_with(suffix) && name.len() > suffix.len() {
                return name[..name.len() - suffix.len()].to_owned();
            }
        }
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("archive")
            .to_owned()
    }
}

/// Output formats supported for creating archives.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum CompressFormat {
    #[default]
    #[serde(rename = "zip")]
    Zip,
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "tar.xz")]
    TarXz,
    #[serde(rename = "tar.zst")]
    TarZst,
    #[serde(rename = "7z")]
    SevenZ,
    #[serde(rename = "rar")]
    Rar,
}

impl CompressFormat {
    pub const ALL: &'static [Self] = &[
        Self::Zip,
        Self::TarGz,
        Self::TarXz,
        Self::TarZst,
        Self::SevenZ,
        Self::Rar,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
        }
    }

    pub const fn extension(self) -> &'static str {
        self.name()
    }

    pub fn from_name(value: &str) -> Option<Self> {
        let value = value.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|format| value.eq_ignore_ascii_case(format.name()))
    }
}

/// Compression level presets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum CompressionLevel {
    #[serde(rename = "fast")]
    Fast,
    #[default]
    #[serde(rename = "normal")]
    Normal,
    #[serde(rename = "maximum")]
    Maximum,
}

impl CompressionLevel {
    pub const ALL: &'static [Self] = &[Self::Fast, Self::Normal, Self::Maximum];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Maximum => "maximum",
        }
    }

    pub fn from_name(value: &str) -> Option<Self> {
        let value = value.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|level| value.eq_ignore_ascii_case(level.name()))
    }
}

/// Request to extract an archive (whole or selected inner entries) into `destination`.
#[derive(Clone, Debug)]
pub struct ExtractRequest {
    pub archive: PathBuf,
    pub destination: PathBuf,
    /// When `Some`, only extract entries matching these relative archive paths (or prefixes for folders).
    pub entries: Option<Vec<PathBuf>>,
    pub conflict: ConflictPolicy,
}

/// Request to compress `sources` into `destination`.
#[derive(Clone, Debug)]
pub struct CompressRequest {
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
    pub format: CompressFormat,
    pub level: CompressionLevel,
    /// What to do when `destination` already exists. `Rename` and `KeepBoth` number the
    /// new archive.
    pub conflict: ConflictPolicy,
}

/// Typed archive error converted to [`FsError`] at the worker boundary.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("unsafe archive path rejected (zip-slip): {path}")]
    ZipSlip { path: String },
    #[error("unsafe symlink target rejected: {link} -> {target}")]
    UnsafeSymlink { link: String, target: String },
    #[error("link not created: {link} -> {target}")]
    LinkSkipped { link: String, target: String },
    #[error("unsupported archive format: {path}")]
    UnsupportedFormat { path: PathBuf },
    #[error("bsdtar is required to read {path} but was not found on PATH")]
    MissingTool { path: PathBuf },
    #[error("entry not found in archive: {entry}")]
    EntryNotFound { entry: String },
    #[error("operation cancelled")]
    Cancelled,
    /// The archive, or one of its entries, needs a password that was not given.
    #[error("password required: {path}")]
    PasswordRequired { path: PathBuf },
    /// The password that was given does not open the archive or the entry.
    #[error("wrong password: {path}")]
    WrongPassword { path: PathBuf },
    #[error("Secret Folders are read-only: {0}")]
    SecretFolder(PathBuf),
    #[error("archive error at {path}: {message}")]
    Corrupt { path: PathBuf, message: String },
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io_error(path: &Path, source: std::io::Error) -> ArchiveError {
    ArchiveError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn corrupt(path: &Path, error: impl std::fmt::Display) -> ArchiveError {
    ArchiveError::Corrupt {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

/// A temporary file next to its final name, deleted unless it is persisted. Created with the
/// permissions a normal new file would get.
fn new_temp(dir: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".cajonera-").suffix(".tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(dir)
}

pub(crate) fn io_to_fs_error(path: PathBuf, source: std::io::Error) -> FsError {
    match source.kind() {
        std::io::ErrorKind::NotFound => FsError::NotFound { path },
        std::io::ErrorKind::PermissionDenied => FsError::PermissionDenied { path },
        std::io::ErrorKind::ReadOnlyFilesystem => FsError::ReadOnly { path },
        std::io::ErrorKind::StorageFull => FsError::NoSpace,
        _ => FsError::Io { path, source },
    }
}

impl ArchiveError {
    pub fn into_fs_error(self) -> FsError {
        match self {
            Self::Io { path, source } => io_to_fs_error(path, source),
            Self::SecretFolder(path) => FsError::SecretFolder { path },
            Self::ZipSlip { path } => FsError::Io {
                path: PathBuf::from(&path),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("unsafe archive path rejected (zip-slip): {path}"),
                ),
            },
            Self::UnsafeSymlink { link, target } => FsError::Io {
                path: PathBuf::from(&link),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("unsafe symlink target rejected: {link} -> {target}"),
                ),
            },
            Self::LinkSkipped { link, target } => FsError::Io {
                path: PathBuf::from(&link),
                source: std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    format!("link not created: {link} -> {target}"),
                ),
            },
            Self::UnsupportedFormat { path } => FsError::Io {
                path,
                source: std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "unsupported archive format",
                ),
            },
            Self::MissingTool { path } => FsError::Io {
                path,
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "bsdtar is required for this format and was not found on PATH",
                ),
            },
            Self::EntryNotFound { entry } => FsError::NotFound {
                path: PathBuf::from(entry),
            },
            Self::Cancelled => FsError::Io {
                path: PathBuf::new(),
                source: std::io::Error::new(std::io::ErrorKind::Interrupted, "operation cancelled"),
            },
            Self::PasswordRequired { path } | Self::WrongPassword { path } => {
                FsError::PasswordRequired { path }
            }
            Self::Corrupt { path, message } => FsError::Io {
                path,
                source: std::io::Error::new(std::io::ErrorKind::InvalidData, message),
            },
        }
    }
}

/// True when `path` is a recognized archive file by extension.
pub fn is_archive(path: &Path) -> bool {
    ArchiveFormat::is_archive(path)
}

/// Whether an archive with this name can be opened as a folder on this system.
pub fn can_browse(path: &Path) -> bool {
    ArchiveFormat::detect(path)
        .is_some_and(|format| !format.requires_bsdtar() || bsdtar_available())
}

/// The place inside an archive that `path` spells ("…/photos.zip/2024"), if one of its
/// parts is an archive file. Reads the disk.
pub fn locate(path: &Path) -> Option<Location> {
    let archive = path
        .ancestors()
        .find(|part| can_browse(part) && part.is_file())?;
    let inner = path.strip_prefix(archive).ok()?;
    Some(Location::in_archive(archive, inner))
}

/// Whether `bsdtar` (or Windows `tar.exe`) is available on this system.
pub fn bsdtar_available() -> bool {
    bsdtar::is_available()
}

/// List direct children of `inner` inside `archive` as read-only [`FileEntry`] values.
pub fn list_dir(
    archive: &Path,
    inner: &Path,
    show_hidden: bool,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<FileEntry>, FsError> {
    list::list_dir(archive, inner, show_hidden, cancel).map_err(ArchiveError::into_fs_error)
}

/// The same as [`list_dir`], with `password` when the names are encrypted.
pub fn list_dir_with(
    archive: &Path,
    inner: &Path,
    show_hidden: bool,
    password: Option<&password::ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<FileEntry>, FsError> {
    list::list_dir_with(archive, inner, show_hidden, password, cancel)
        .map_err(ArchiveError::into_fs_error)
}

/// Safely extract an archive using Cajonera's operation context (progress, conflicts, cancel).
pub fn extract(request: ExtractRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
    extract::extract(request, ctx)
}

/// Compress files/folders into an archive using Cajonera's operation context (progress, cancel).
pub fn compress(request: CompressRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
    compress::compress(request, ctx)
}

/// Extract a single file from `archive` into a managed temporary cache directory so it can
/// be opened with the system default application.
pub fn extract_entry_to_cache(
    archive: &Path,
    inner: &Path,
    cache_root: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, FsError> {
    extract::extract_entry_to_cache(archive, inner, cache_root, cancel)
        .map_err(ArchiveError::into_fs_error)
}

/// The same as [`extract_entry_to_cache`], with `password` when the file is encrypted.
pub fn extract_entry_to_cache_with(
    archive: &Path,
    inner: &Path,
    cache_root: &Path,
    password: Option<&password::ArchivePassword>,
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, FsError> {
    extract::extract_entry_to_cache_with(archive, inner, cache_root, password, cancel)
        .map_err(ArchiveError::into_fs_error)
}

/// Base name offered for a new archive: the item's own name, or its folder's when several
/// are compressed. Folders keep their dots ("site.old").
pub fn default_archive_stem(sources: &[PathBuf], first_is_dir: bool) -> String {
    let name = match sources {
        [only] if first_is_dir => only.file_name(),
        [only] => only.file_stem(),
        [first, ..] => first.parent().and_then(Path::file_name),
        [] => None,
    };
    name.map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "archive".to_owned())
}
