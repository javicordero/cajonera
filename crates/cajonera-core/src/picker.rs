//! File-picker state persistence: remembers the last directory used to save each file
//! extension so `--pick save` opens in the right folder when given a suggested file name.
//!
//! Stored in `<state_dir>/picker-dirs.json` via atomic writes. UI-free and injectable.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;

const SCHEMA: u32 = 1;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Upper bound on stored extension mappings so the state file stays small.
pub const MAX_PICKER_DIRS: usize = 512;

/// Normalize an extension string: trim whitespace and leading dots, reject path
/// separators or control characters, and fold to lowercase.
pub fn normalize_extension(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('.');
    if trimmed.is_empty()
        || trimmed.contains(['/', '\\', '\0'])
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_lowercase())
}

/// Extract and normalize the file extension from a file name or path.
pub fn extension_for_name(name: &str) -> Option<String> {
    let ext = Path::new(name).extension()?.to_str()?;
    normalize_extension(ext)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedPickerDirs {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    dirs: BTreeMap<String, PathBuf>,
}

/// Last saved directory per normalized lowercase file extension.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PickerDirs {
    dirs: BTreeMap<String, PathBuf>,
}

impl PickerDirs {
    pub fn len(&self) -> usize {
        self.dirs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    /// Look up the last saved directory for an extension (case-insensitive, with or
    /// without a leading dot).
    pub fn dir_for_extension(&self, ext: &str) -> Option<&Path> {
        let key = normalize_extension(ext)?;
        self.dirs.get(&key).map(PathBuf::as_path)
    }

    /// Look up the last saved directory for a suggested file name or path.
    pub fn dir_for_name(&self, name: &str) -> Option<&Path> {
        let key = extension_for_name(name)?;
        self.dirs.get(&key).map(PathBuf::as_path)
    }

    /// Look up the last saved directory for a suggested file name, returning it only if
    /// the directory currently exists on disk.
    pub fn existing_dir_for_name(&self, name: &str) -> Option<PathBuf> {
        let dir = self.dir_for_name(name)?;
        dir.is_dir().then(|| dir.to_path_buf())
    }

    /// Record `dir` as the last save directory for `ext`. Returns whether the mapping changed.
    pub fn record_extension(&mut self, ext: &str, dir: &Path) -> bool {
        if !dir.is_absolute() {
            return false;
        }
        let Some(key) = normalize_extension(ext) else {
            return false;
        };
        if self.dirs.get(&key).map(PathBuf::as_path) == Some(dir) {
            return false;
        }
        if !self.dirs.contains_key(&key) && self.dirs.len() >= MAX_PICKER_DIRS {
            // Drop one arbitrary oldest-lexicographic key to stay bounded.
            if let Some(first) = self.dirs.keys().next().cloned() {
                self.dirs.remove(&first);
            }
        }
        self.dirs.insert(key, dir.to_path_buf());
        true
    }

    /// Record the parent directory of `file_path` for its extension.
    pub fn record_saved_path(&mut self, file_path: &Path) -> bool {
        let Some(dir) = file_path.parent().filter(|p| p.is_absolute()) else {
            return false;
        };
        let Some(ext) = file_path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        self.record_extension(ext, dir)
    }
}

/// Atomic JSON store for [`PickerDirs`] (`<state_dir>/picker-dirs.json`).
#[derive(Clone, Debug)]
pub struct PickerDirsStore {
    path: PathBuf,
}

impl PickerDirsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the mapping, falling back to an empty map if the file is missing or unreadable.
    pub fn load(&self) -> PickerDirs {
        let Ok(meta) = fs::metadata(&self.path) else {
            return PickerDirs::default();
        };
        if meta.len() > MAX_FILE_BYTES {
            return PickerDirs::default();
        }
        let Ok(bytes) = fs::read(&self.path) else {
            return PickerDirs::default();
        };
        let Ok(raw) = serde_json::from_slice::<PersistedPickerDirs>(&bytes) else {
            return PickerDirs::default();
        };
        let mut out = PickerDirs::default();
        for (ext, dir) in raw.dirs {
            out.record_extension(&ext, &dir);
        }
        out
    }

    /// Persist the mapping atomically.
    pub fn save(&self, dirs: &PickerDirs) -> io::Result<()> {
        let payload = PersistedPickerDirs {
            schema: SCHEMA,
            dirs: dirs.dirs.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&payload).map_err(io::Error::other)?;
        bytes.push(b'\n');
        atomic_write(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_extensions_to_lowercase_and_rejects_invalid() {
        assert_eq!(normalize_extension("PDF"), Some("pdf".into()));
        assert_eq!(normalize_extension(".Tar"), Some("tar".into()));
        assert_eq!(normalize_extension("  ..Png "), Some("png".into()));
        assert_eq!(normalize_extension(""), None);
        assert_eq!(normalize_extension("..."), None);
        assert_eq!(normalize_extension("a/b"), None);
        assert_eq!(normalize_extension("a\\b"), None);
        assert_eq!(extension_for_name("report.DOCX"), Some("docx".into()));
        assert_eq!(extension_for_name(".gitignore"), None);
        assert_eq!(extension_for_name("README"), None);
    }

    #[test]
    fn records_persists_and_reloads_last_dir_per_extension() {
        let temp = tempfile::tempdir().unwrap();
        let store = PickerDirsStore::new(temp.path().join("picker-dirs.json"));
        let docs = temp.path().join("docs");
        let pics = temp.path().join("pics");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&pics).unwrap();

        let mut dirs = PickerDirs::default();
        assert!(dirs.record_saved_path(&docs.join("invoice.PDF")));
        assert!(dirs.record_saved_path(&pics.join("photo.png")));
        // Relative paths are ignored.
        assert!(!dirs.record_extension("txt", Path::new("relative/dir")));
        store.save(&dirs).unwrap();

        let reloaded = store.load();
        assert_eq!(reloaded.dir_for_name("other.pdf"), Some(docs.as_path()));
        assert_eq!(reloaded.dir_for_extension("PNG"), Some(pics.as_path()));
        assert_eq!(
            reloaded.existing_dir_for_name("new.Pdf"),
            Some(docs.clone())
        );

        // Removing the directory makes existing_dir_for_name return None.
        fs::remove_dir(&docs).unwrap();
        assert_eq!(reloaded.existing_dir_for_name("new.pdf"), None);
    }

    #[test]
    fn updating_same_extension_overwrites_previous_directory() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("a");
        let second = temp.path().join("b");
        let mut dirs = PickerDirs::default();
        assert!(dirs.record_extension("md", &first));
        assert!(!dirs.record_extension("MD", &first));
        assert!(dirs.record_extension(".Md", &second));
        assert_eq!(dirs.dir_for_name("notes.md"), Some(second.as_path()));
    }

    #[test]
    fn missing_or_malformed_store_returns_empty() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("picker-dirs.json");
        let store = PickerDirsStore::new(&path);
        assert!(store.load().is_empty());

        fs::write(&path, b"{not valid json").unwrap();
        assert!(store.load().is_empty());
    }
}
