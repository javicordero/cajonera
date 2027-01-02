//! Per-target custom sidebar icons (`[icon-overrides]` in `config.toml`).
//!
//! The map stores a stable target key -> the file name of a normalized PNG
//! kept by the application under its state directory (`icons/`). Only the
//! file name is stored, never a user path: the chosen source image is copied
//! and normalized at assignment time, so moving or deleting it afterwards
//! cannot break the override. Several keys may reference the same file
//! (identical content hashes to one name); removing the last reference is
//! the caller's cue to delete the file.
//!
//! Keys are namespaced strings built by [`favorite_key`] and [`device_key`]
//! so a folder path can never collide with a device identity.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::favorites::normalize_absolute;

/// `[icon-overrides]`: target key -> normalized PNG file name (state `icons/`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[serde(transparent)]
pub struct IconOverrides(
    /// Stable target key -> file name inside the app's `icons/` directory.
    pub BTreeMap<String, String>,
);

impl IconOverrides {
    /// Build from raw `(key, file name)` pairs, dropping empty keys/names and
    /// anything that is not a plain file name.
    pub fn from_entries(entries: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut overrides = Self::default();
        for (key, file) in entries {
            if !key.is_empty()
                && let Some(name) = plain_file_name(&file)
            {
                overrides.0.insert(key, name);
            }
        }
        overrides
    }

    /// The override file name for `key`, when one is assigned.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Whether `key` has an override.
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Assign `file_name` (the stored name only) to `key`; returns whether it changed.
    pub fn set(&mut self, key: &str, file_name: &str) -> bool {
        let Some(name) = plain_file_name(file_name) else {
            return false;
        };
        if key.is_empty() {
            return false;
        }
        let changed = self.0.get(key) != Some(&name);
        self.0.insert(key.to_owned(), name);
        changed
    }

    /// Remove the override for `key`; returns the file name that was stored.
    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    /// Every file name still referenced by at least one key.
    pub fn referenced_files(&self) -> BTreeSet<&str> {
        self.0.values().map(String::as_str).collect()
    }

    /// Number of assigned overrides.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no override is assigned.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The stored value is a file name only: reject anything path-like so a
/// hand-edited config cannot point the loader outside the app's `icons/`.
fn plain_file_name(value: &str) -> Option<String> {
    let path = Path::new(value);
    if !path.is_absolute()
        && path.components().count() == 1
        && let Some(name) = path.file_name().and_then(|name| name.to_str())
        && !name.is_empty()
    {
        return Some(name.to_owned());
    }
    None
}

/// Key for a Favorite folder: its lexically normalized absolute path, the
/// same normalization the favorites list itself stores.
pub fn favorite_key(path: &Path) -> Option<String> {
    normalize_absolute(path).map(|path| format!("path:{}", path.display()))
}

/// Key for a mounted device: its filesystem UUID when the snapshot carries
/// one, otherwise its mount point.
pub fn device_key(uuid: Option<&str>, mount_point: &Path) -> String {
    match uuid.map(str::trim).filter(|uuid| !uuid.is_empty()) {
        Some(uuid) => format!("uuid:{uuid}"),
        None => format!("mount:{}", mount_point.display()),
    }
}

/// Key for a sidebar section (custom or built-in): its view id
/// (`"custom:favorites"`, `"custom:s1"`, `"bookmarks"`, etc.).
pub fn section_key(view_id: &str) -> Option<String> {
    let id = view_id.trim();
    (!id.is_empty()).then(|| format!("section:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_remove_round_trip() {
        let mut overrides = IconOverrides::default();
        assert!(overrides.is_empty());
        assert!(overrides.set("path:/tmp/a", "one.png"));
        assert!(!overrides.set("path:/tmp/a", "one.png"));
        assert_eq!(overrides.get("path:/tmp/a"), Some("one.png"));
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides.remove("path:/tmp/a").as_deref(), Some("one.png"));
        assert!(overrides.is_empty());
        assert_eq!(overrides.remove("path:/tmp/a"), None);
    }

    #[test]
    fn path_like_values_are_never_stored() {
        let mut overrides = IconOverrides::default();
        assert!(!overrides.set("path:/tmp/a", "../escape.png"));
        assert!(!overrides.set("path:/tmp/a", "/etc/passwd"));
        assert!(!overrides.set("path:/tmp/a", "sub/dir.png"));
        assert!(!overrides.set("", "ok.png"));
        assert!(overrides.is_empty());
    }

    #[test]
    fn shared_files_survive_until_last_reference() {
        let mut overrides = IconOverrides::from_entries([
            ("path:/a".to_owned(), "shared.png".to_owned()),
            ("uuid:U1".to_owned(), "shared.png".to_owned()),
            ("path:/b".to_owned(), "other.png".to_owned()),
        ]);
        assert_eq!(overrides.referenced_files().len(), 2);
        let removed = overrides.remove("path:/a").unwrap();
        assert!(overrides.referenced_files().contains(removed.as_str()));
        overrides.remove("uuid:U1");
        assert!(!overrides.referenced_files().contains(removed.as_str()));
        assert_eq!(overrides.referenced_files(), BTreeSet::from(["other.png"]));
    }

    #[test]
    fn keys_are_namespaced_and_uuid_preferred() {
        let root = if cfg!(windows) { "C:/tmp" } else { "/tmp" };
        let raw = format!("{root}/./a/../b");
        let normalized = normalize_absolute(Path::new(&raw)).unwrap();
        assert_eq!(
            favorite_key(Path::new(&raw)),
            Some(format!("path:{}", normalized.display()))
        );
        assert_eq!(favorite_key(Path::new("relative")), None);
        assert_eq!(
            device_key(Some("1234-ABCD"), Path::new("/run/media/me/USB")),
            "uuid:1234-ABCD"
        );
        assert_eq!(
            device_key(None, Path::new("/run/media/me/USB")),
            "mount:/run/media/me/USB"
        );
        assert_eq!(device_key(Some("  "), Path::new("/")), "mount:/");
        assert_eq!(
            section_key("custom:s1").as_deref(),
            Some("section:custom:s1")
        );
        assert_eq!(
            section_key(" bookmarks ").as_deref(),
            Some("section:bookmarks")
        );
        assert_eq!(section_key("   "), None);
    }
}
