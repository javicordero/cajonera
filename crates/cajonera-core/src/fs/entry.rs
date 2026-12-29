//! Name rules and entry classification shared by listing and sorting.

use std::ffi::OsStr;
use std::fs::FileType;
use std::io;
use std::path::{Path, PathBuf};

use crate::events::FsError;
use crate::model::EntryKind;

/// Hidden by name: a leading dot (the Unix convention, also honored on Windows).
///
/// Windows callers also check the hidden file attribute.
pub fn is_hidden_name(name: &OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

#[cfg(windows)]
pub(crate) fn hidden_attribute(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x2 != 0
}

/// Classify a `read_dir`/`metadata` file type. Symlinks stay [`EntryKind::Symlink`]:
/// the type is never resolved to its target.
///
/// The symlink check comes first: on Windows a reparse point (symlink or junction) can
/// also carry the directory attribute, and it must never be mistaken for a real directory.
pub fn kind_of(file_type: FileType) -> EntryKind {
    if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// Map a filesystem error to the typed [`FsError`] used by the event contract.
pub fn io_error(path: &Path, error: io::Error) -> FsError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => FsError::PermissionDenied {
            path: path.to_path_buf(),
        },
        io::ErrorKind::NotFound => FsError::NotFound {
            path: path.to_path_buf(),
        },
        io::ErrorKind::NotADirectory => FsError::NotADirectory {
            path: path.to_path_buf(),
        },
        _ => FsError::Io {
            path: path.to_path_buf(),
            source: error,
        },
    }
}

/// One entry-level failure; listings collect these instead of aborting.
#[derive(Clone, Debug)]
pub struct EntryError {
    pub path: PathBuf,
    pub error: FsError,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_names_are_hidden() {
        assert!(is_hidden_name(OsStr::new(".bashrc")));
        assert!(is_hidden_name(OsStr::new(".ñandú")));
        assert!(!is_hidden_name(OsStr::new("notes.txt")));
        assert!(!is_hidden_name(OsStr::new("a.b")));
    }

    #[test]
    fn classifies_without_following_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"x").unwrap();

        let dir_type = std::fs::metadata(dir.path()).unwrap().file_type();
        assert_eq!(kind_of(dir_type), EntryKind::Dir);

        let file_type = std::fs::metadata(&file).unwrap().file_type();
        assert_eq!(kind_of(file_type), EntryKind::File);

        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let link_type = std::fs::symlink_metadata(&link).unwrap().file_type();
            assert_eq!(kind_of(link_type), EntryKind::Symlink);
        }
    }

    #[cfg(windows)]
    #[test]
    fn junctions_classify_as_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let link = dir.path().join("link");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        // Junction creation may be unavailable in a restricted environment.
        if !matches!(status, Ok(status) if status.success()) {
            return;
        }

        let file_type = std::fs::symlink_metadata(&link).unwrap().file_type();
        assert_eq!(kind_of(file_type), EntryKind::Symlink);
    }

    #[test]
    fn maps_common_io_errors() {
        let path = Path::new("somewhere");
        assert!(matches!(
            io_error(path, io::Error::from(io::ErrorKind::PermissionDenied)),
            FsError::PermissionDenied { .. }
        ));
        assert!(matches!(
            io_error(path, io::Error::from(io::ErrorKind::NotFound)),
            FsError::NotFound { .. }
        ));
        assert!(matches!(
            io_error(path, io::Error::from(io::ErrorKind::Other)),
            FsError::Io { .. }
        ));
    }
}
