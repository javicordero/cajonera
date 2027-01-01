//! Where a pane is: the home page or a folder.
//!
//! The home page has no path on disk, so it is its own variant instead of a made-up
//! path: anything that needs a folder has to ask for one with [`Location::folder`] and
//! decide what to do when there is none.

use std::fmt;
use std::path::{Path, PathBuf};

use super::path::normalize_path;

/// The location of one pane, and of every entry in its history.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum Location {
    /// The home page.
    Home,
    /// A folder on disk (or on a mounted remote).
    Folder(PathBuf),
    /// A read-only virtual location inside an archive file (`inner` is empty at archive root).
    Archive { archive: PathBuf, inner: PathBuf },
    /// A decrypted Secret Folder view: `root` is the encrypted vault
    /// folder on disk and `inner` the original-name relative directory
    /// inside it (empty at the vault root). Only ever shown while the
    /// pane holds an unlocked session; never persisted as active.
    Secret { root: PathBuf, inner: PathBuf },
}

impl Location {
    /// The folder shown, or `None` on the home page or inside an archive.
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Self::Home | Self::Archive { .. } | Self::Secret { .. } => None,
            Self::Folder(path) => Some(path),
        }
    }

    /// The archive file and internal relative directory when browsing an archive.
    pub fn archive(&self) -> Option<(&Path, &Path)> {
        match self {
            Self::Archive { archive, inner } => Some((archive, inner)),
            Self::Home | Self::Folder(_) | Self::Secret { .. } => None,
        }
    }

    /// The vault root and original-name relative directory when
    /// browsing a decrypted Secret Folder.
    pub fn secret(&self) -> Option<(&Path, &Path)> {
        match self {
            Self::Secret { root, inner } => Some((root, inner)),
            Self::Home | Self::Folder(_) | Self::Archive { .. } => None,
        }
    }

    pub fn is_home(&self) -> bool {
        matches!(self, Self::Home)
    }

    pub fn is_archive(&self) -> bool {
        matches!(self, Self::Archive { .. })
    }

    pub fn is_secret(&self) -> bool {
        matches!(self, Self::Secret { .. })
    }

    /// Construct a normalized archive location.
    pub fn in_archive(archive: impl Into<PathBuf>, inner: impl Into<PathBuf>) -> Self {
        Self::Archive {
            archive: archive.into(),
            inner: inner.into(),
        }
        .normalized()
    }

    /// Construct a normalized Secret Folder location.
    pub fn in_secret(root: impl Into<PathBuf>, inner: impl Into<PathBuf>) -> Self {
        Self::Secret {
            root: root.into(),
            inner: inner.into(),
        }
        .normalized()
    }

    /// The folder above on disk. `None` on the home page, inside an archive, or at a filesystem root.
    pub fn parent(&self) -> Option<PathBuf> {
        self.folder()?.parent().map(Path::to_path_buf)
    }

    /// The parent [`Location`]: steps up one subfolder inside an archive, exits the archive
    /// root to its containing folder on disk, or steps up one folder on disk.
    pub fn parent_location(&self) -> Option<Self> {
        match self {
            Self::Home => None,
            Self::Folder(path) => path.parent().map(|p| Self::Folder(p.to_path_buf())),
            Self::Archive { archive, inner } => {
                if inner.as_os_str().is_empty() {
                    archive.parent().map(|p| Self::Folder(p.to_path_buf()))
                } else {
                    let parent_inner = inner.parent().map(Path::to_path_buf).unwrap_or_default();
                    Some(Self::Archive {
                        archive: archive.clone(),
                        inner: parent_inner,
                    })
                }
            }
            Self::Secret { root, inner } => {
                if inner.as_os_str().is_empty() {
                    // Leaving the vault root lands on the locked folder.
                    Some(Self::Folder(root.clone()))
                } else {
                    let parent_inner = inner.parent().map(Path::to_path_buf).unwrap_or_default();
                    Some(Self::Secret {
                        root: root.clone(),
                        inner: parent_inner,
                    })
                }
            }
        }
    }

    /// The same location with its path normalized. Never touches the disk.
    #[must_use]
    pub fn normalized(self) -> Self {
        match self {
            Self::Home => Self::Home,
            Self::Folder(path) => Self::Folder(normalize_path(&path)),
            Self::Archive { archive, inner } => Self::Archive {
                archive: normalize_path(&archive),
                inner: crate::archive::safety::normalize_inner_dir(&inner).unwrap_or_default(),
            },
            Self::Secret { root, inner } => Self::Secret {
                root: normalize_path(&root),
                inner: crate::archive::safety::normalize_inner_dir(&inner).unwrap_or_default(),
            },
        }
    }
}

/// Folders show their path. The home page has no text of its own here: its name is
/// translated by the UI.
impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Home => Ok(()),
            Self::Folder(path) => path.display().fmt(f),
            Self::Archive { archive, inner } => {
                if inner.as_os_str().is_empty() {
                    archive.display().fmt(f)
                } else {
                    write!(f, "{}/{}", archive.display(), inner.display())
                }
            }
            Self::Secret { root, inner } => {
                if inner.as_os_str().is_empty() {
                    root.display().fmt(f)
                } else {
                    write!(f, "{}/{}", root.display(), inner.display())
                }
            }
        }
    }
}

impl From<PathBuf> for Location {
    fn from(path: PathBuf) -> Self {
        Self::Folder(path)
    }
}

impl From<&PathBuf> for Location {
    fn from(path: &PathBuf) -> Self {
        Self::Folder(path.clone())
    }
}

impl From<&Path> for Location {
    fn from(path: &Path) -> Self {
        Self::Folder(path.to_path_buf())
    }
}

impl From<&str> for Location {
    fn from(path: &str) -> Self {
        Self::Folder(PathBuf::from(path))
    }
}

impl From<&Location> for Location {
    fn from(location: &Location) -> Self {
        location.clone()
    }
}

/// The home page is never equal to a path.
impl PartialEq<Path> for Location {
    fn eq(&self, other: &Path) -> bool {
        self.folder() == Some(other)
    }
}

impl PartialEq<PathBuf> for Location {
    fn eq(&self, other: &PathBuf) -> bool {
        self == other.as_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_never_yields_a_path() {
        assert_eq!(Location::Home.folder(), None);
        assert_eq!(Location::Home.parent(), None);
        assert_eq!(Location::Home.to_string(), "");
        assert!(Location::Home != *Path::new(""));
        assert!(Location::Home != std::env::temp_dir());
        assert_eq!(Location::Home.normalized(), Location::Home);
    }

    #[test]
    fn a_folder_compares_with_its_path() {
        let path = std::env::temp_dir().join("a");
        let location = Location::from(&path);
        assert_eq!(location, path);
        assert_eq!(location.folder(), Some(path.as_path()));
        assert_eq!(location.parent(), path.parent().map(Path::to_path_buf));
        assert_eq!(
            Location::from(path.join("..").join("b")).normalized(),
            std::env::temp_dir().join("b")
        );
    }
}
