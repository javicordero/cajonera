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
}

impl Location {
    /// The folder shown, or `None` on the home page.
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Self::Home => None,
            Self::Folder(path) => Some(path),
        }
    }

    pub fn is_home(&self) -> bool {
        matches!(self, Self::Home)
    }

    /// The folder above. `None` on the home page and at a filesystem root.
    pub fn parent(&self) -> Option<PathBuf> {
        self.folder()?.parent().map(Path::to_path_buf)
    }

    /// The same location with its path normalized. Never touches the disk.
    #[must_use]
    pub fn normalized(self) -> Self {
        match self {
            Self::Home => Self::Home,
            Self::Folder(path) => Self::Folder(normalize_path(&path)),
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
