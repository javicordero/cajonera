//! Atomic JSON persistence for bookmark collections and items.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::atomic_write;

use super::{BookmarkError, BookmarkLibrary};

/// Persistent bookmark store backed by a single JSON file written atomically.
///
/// The path is always injected (production passes `Paths::bookmarks_file()`,
/// tests pass a tempfile path), so unit tests never touch the user's real state
/// directory.
#[derive(Clone, Debug)]
pub struct BookmarkStore {
    path: PathBuf,
}

impl BookmarkStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the bookmark library from disk.
    ///
    /// A missing file returns an empty default library. A corrupt or unsupported
    /// schema file returns [`BookmarkError::Corrupt`].
    pub fn load(&self) -> Result<BookmarkLibrary, BookmarkError> {
        let raw = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(BookmarkLibrary::default());
            }
            Err(source) => {
                return Err(BookmarkError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };

        let mut library: BookmarkLibrary =
            serde_json::from_slice(&raw).map_err(|err| BookmarkError::Corrupt(err.to_string()))?;
        if library.schema == 0 || library.schema > BookmarkLibrary::SCHEMA {
            return Err(BookmarkError::Corrupt(format!(
                "unsupported bookmarks schema version {}",
                library.schema
            )));
        }
        library.normalize();
        Ok(library)
    }

    /// Load the bookmark library, falling back to an empty library if the file
    /// cannot be read or parsed (logging a warning).
    pub fn load_or_default(&self) -> BookmarkLibrary {
        match self.load() {
            Ok(library) => library,
            Err(err) => {
                tracing::warn!(path = %self.path.display(), error = %err, "could not load bookmarks; starting empty");
                BookmarkLibrary::default()
            }
        }
    }

    /// Persist `library` atomically, skipping the write when the serialized
    /// bytes match what is already on disk.
    pub fn save(&self, library: &BookmarkLibrary) -> Result<(), BookmarkError> {
        let mut stamped = library.clone();
        stamped.schema = BookmarkLibrary::SCHEMA;
        stamped.normalize();

        let mut bytes = serde_json::to_vec_pretty(&stamped)
            .map_err(|err| BookmarkError::Serialize(err.to_string()))?;
        bytes.push(b'\n');

        if let Ok(existing) = fs::read(&self.path)
            && existing == bytes
        {
            return Ok(());
        }

        atomic_write(&self.path, &bytes).map_err(|source| BookmarkError::Io {
            path: self.path.clone(),
            source,
        })
    }
}
