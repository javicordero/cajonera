//! Color tags and recent folders persistence.
//!
//! - [`ColorTag`], [`TagLibrary`], and [`TagStore`]: user-configurable color
//!   tags and path-to-tag assignments persisted as `tags.json`.
//! - [`RecentFolders`] and [`RecentsStore`]: bounded LRU list of recently
//!   visited folders persisted as `recents.json`.
//!
//! All stores take an explicit path and write atomically via
//! [`crate::config::atomic_write`], so tests never touch real user directories.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;
use crate::config::favorites::normalize_absolute;

/// Maximum number of paths kept by [`RecentFolders`] and [`RecentFiles`].
pub const MAX_RECENTS: usize = 12;

/// Built-in default color tag definitions seeded by [`TagLibrary::with_defaults`].
const DEFAULT_TAGS: &[(&str, &str, &str)] = &[
    ("red", "Red", "#F43F5E"),
    ("orange", "Orange", "#F97316"),
    ("amber", "Yellow", "#F59E0B"),
    ("green", "Green", "#10B981"),
    ("blue", "Blue", "#3B82F6"),
    ("purple", "Purple", "#A855F7"),
];

/// A single color tag definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorTag {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// Collection of color tags and path-to-tag assignments.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TagLibrary {
    pub tags: Vec<ColorTag>,
    /// Normalized path string -> list of assigned tag ids.
    pub assignments: BTreeMap<String, Vec<String>>,
}

impl TagLibrary {
    /// Create a library seeded with the default built-in color tag palette.
    pub fn with_defaults() -> Self {
        Self {
            tags: DEFAULT_TAGS
                .iter()
                .map(|(id, name, color)| ColorTag {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    color: (*color).to_owned(),
                })
                .collect(),
            assignments: BTreeMap::new(),
        }
    }

    /// All configured color tags in display order.
    pub fn tags(&self) -> &[ColorTag] {
        &self.tags
    }

    /// Look up a tag definition by id.
    pub fn tag(&self, id: &str) -> Option<&ColorTag> {
        self.tags.iter().find(|tag| tag.id == id)
    }

    /// Return all defined tags assigned to `path`, preserving assignment order.
    pub fn tags_for(&self, path: &Path) -> Vec<&ColorTag> {
        let Some(key) = self.find_assignment_key(path) else {
            return Vec::new();
        };
        let Some(ids) = self.assignments.get(key) else {
            return Vec::new();
        };
        ids.iter().filter_map(|id| self.tag(id)).collect()
    }

    /// Whether `path` currently has `tag_id` assigned.
    pub fn has_tag(&self, path: &Path, tag_id: &str) -> bool {
        let Some(key) = self.find_assignment_key(path) else {
            return false;
        };
        self.assignments
            .get(key)
            .is_some_and(|ids| ids.iter().any(|id| id == tag_id))
    }

    /// Toggle `tag_id` on `path`.
    ///
    /// Returns `true` if `path` is now tagged with `tag_id`, or `false` if it
    /// was untagged (or if `tag_id` does not exist). Empty path entries are
    /// removed automatically.
    pub fn toggle_tag(&mut self, path: &Path, tag_id: &str) -> bool {
        if self.tag(tag_id).is_none() {
            return false;
        }
        let key = self
            .find_assignment_key(path)
            .map(str::to_owned)
            .unwrap_or_else(|| normalize_path_string(path));

        let entry = self.assignments.entry(key.clone()).or_default();
        if let Some(pos) = entry.iter().position(|id| id == tag_id) {
            entry.remove(pos);
            if entry.is_empty() {
                self.assignments.remove(&key);
            }
            false
        } else {
            entry.push(tag_id.to_owned());
            true
        }
    }

    /// Return all paths currently tagged with `tag_id`.
    pub fn paths_for_tag(&self, tag_id: &str) -> Vec<PathBuf> {
        self.assignments
            .iter()
            .filter(|(_, ids)| ids.iter().any(|id| id == tag_id))
            .map(|(path, _)| PathBuf::from(path))
            .collect()
    }

    /// Count how many paths are currently tagged with `tag_id`.
    pub fn count_for_tag(&self, tag_id: &str) -> usize {
        self.assignments
            .values()
            .filter(|ids| ids.iter().any(|id| id == tag_id))
            .count()
    }

    /// Rename an existing tag by id. Returns `true` if the name changed.
    pub fn rename_tag(&mut self, id: &str, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(tag) = self.tags.iter_mut().find(|tag| tag.id == id) else {
            return false;
        };
        if tag.name == trimmed {
            return false;
        }
        tag.name = trimmed.to_owned();
        true
    }

    /// Add a new color tag and return its generated unique id, or `None` if
    /// `name` or `color` is empty after trimming.
    pub fn add_tag(&mut self, name: &str, color: &str) -> Option<String> {
        let name = name.trim();
        let color = color.trim();
        if name.is_empty() || color.is_empty() {
            return None;
        }
        let base = slugify_id(name);
        let mut id = base.clone();
        let mut suffix = 2u32;
        while self.tags.iter().any(|tag| tag.id == id) {
            id = format!("{base}-{suffix}");
            suffix = suffix.saturating_add(1);
        }
        self.tags.push(ColorTag {
            id: id.clone(),
            name: name.to_owned(),
            color: color.to_owned(),
        });
        Some(id)
    }

    /// Remove a tag definition by id and strip it from all path assignments.
    /// Returns `true` if the tag existed and was removed.
    pub fn remove_tag(&mut self, id: &str) -> bool {
        let before = self.tags.len();
        self.tags.retain(|tag| tag.id != id);
        if self.tags.len() == before {
            return false;
        }
        for ids in self.assignments.values_mut() {
            ids.retain(|tag_id| tag_id != id);
        }
        self.assignments.retain(|_, ids| !ids.is_empty());
        true
    }

    fn find_assignment_key(&self, path: &Path) -> Option<&str> {
        let target = normalize_path_string(path);
        if self.assignments.contains_key(&target) {
            return self
                .assignments
                .get_key_value(&target)
                .map(|(k, _)| k.as_str());
        }
        #[cfg(windows)]
        {
            self.assignments
                .keys()
                .find(|key| key.eq_ignore_ascii_case(&target))
                .map(String::as_str)
        }
        #[cfg(not(windows))]
        None
    }
}

/// Persistent store for [`TagLibrary`] backed by an atomically written JSON file.
#[derive(Clone, Debug)]
pub struct TagStore {
    path: PathBuf,
}

impl TagStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the tag library from disk, falling back to [`TagLibrary::with_defaults`]
    /// if the file is missing, unreadable, or corrupt.
    pub fn load(&self) -> TagLibrary {
        let raw = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return TagLibrary::with_defaults();
            }
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "could not read tags file; using defaults"
                );
                return TagLibrary::with_defaults();
            }
        };

        match serde_json::from_slice(&raw) {
            Ok(library) => library,
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "could not parse tags file; using defaults"
                );
                TagLibrary::with_defaults()
            }
        }
    }

    /// Persist `library` atomically, skipping the write when unchanged.
    pub fn save(&self, library: &TagLibrary) -> Result<(), String> {
        let mut bytes = serde_json::to_vec_pretty(library)
            .map_err(|err| format!("could not serialize tags: {err}"))?;
        bytes.push(b'\n');

        if let Ok(existing) = fs::read(&self.path)
            && existing == bytes
        {
            return Ok(());
        }

        atomic_write(&self.path, &bytes)
            .map_err(|err| format!("could not write {}: {err}", self.path.display()))
    }
}

/// Bounded LRU list of recently visited folders (most recent first).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentFolders {
    pub paths: Vec<PathBuf>,
}

impl RecentFolders {
    /// Record `path` as the most recently visited folder.
    ///
    /// Relative paths are ignored. Existing duplicates are moved to the front
    /// (compared case-insensitively on Windows). The list is capped at
    /// [`MAX_RECENTS`]. Returns `true` if the list changed.
    pub fn record(&mut self, path: &Path) -> bool {
        let Some(normalized) = normalize_absolute(path) else {
            return false;
        };
        if self.paths.first().is_some_and(|head| head == &normalized) {
            return false;
        }
        self.paths
            .retain(|entry| !same_recent_path(entry, &normalized));
        self.paths.insert(0, normalized);
        self.paths.truncate(MAX_RECENTS);
        true
    }

    /// Remove `path` from the recents list. Returns `true` if it was present.
    pub fn remove(&mut self, path: &Path) -> bool {
        let target = normalize_absolute(path).unwrap_or_else(|| path.to_path_buf());
        let before = self.paths.len();
        self.paths.retain(|entry| !same_recent_path(entry, &target));
        self.paths.len() != before
    }

    /// Clear all recent folders. Returns `true` if the list was non-empty.
    pub fn clear(&mut self) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        self.paths.clear();
        true
    }

    /// Recent folder paths, most recent first.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

/// The files opened from Cajonera: the same bounded list, in its own store
/// (`recent-files.json`).
pub type RecentFiles = RecentFolders;

/// Persistent store for [`RecentFolders`] backed by an atomically written JSON file.
#[derive(Clone, Debug)]
pub struct RecentsStore {
    path: PathBuf,
}

impl RecentsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load recent folders from disk, falling back to an empty list if the file
    /// is missing, unreadable, or corrupt.
    pub fn load(&self) -> RecentFolders {
        let raw = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return RecentFolders::default();
            }
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "could not read recents file; starting empty"
                );
                return RecentFolders::default();
            }
        };

        match serde_json::from_slice::<RecentFolders>(&raw) {
            Ok(mut recents) => {
                recents.paths.truncate(MAX_RECENTS);
                recents
            }
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "could not parse recents file; starting empty"
                );
                RecentFolders::default()
            }
        }
    }

    /// Persist `recents` atomically, skipping the write when unchanged.
    pub fn save(&self, recents: &RecentFolders) -> Result<(), String> {
        let mut bytes = serde_json::to_vec_pretty(recents)
            .map_err(|err| format!("could not serialize recents: {err}"))?;
        bytes.push(b'\n');

        if let Ok(existing) = fs::read(&self.path)
            && existing == bytes
        {
            return Ok(());
        }

        atomic_write(&self.path, &bytes)
            .map_err(|err| format!("could not write {}: {err}", self.path.display()))
    }
}

fn normalize_path_string(path: &Path) -> String {
    normalize_absolute(path)
        .unwrap_or_else(|| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Same path, ignoring ASCII case on Windows. Never touches the disk.
pub fn same_recent_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left == right
            || left
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn slugify_id(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "tag".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute_base() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\tmp\cajonera-tags")
        } else {
            PathBuf::from("/tmp/cajonera-tags")
        }
    }

    #[test]
    fn default_palette_is_seeded() {
        let lib = TagLibrary::with_defaults();
        assert_eq!(lib.tags().len(), 6);
        assert_eq!(lib.tag("red").map(|t| t.color.as_str()), Some("#F43F5E"));
        assert_eq!(lib.tag("amber").map(|t| t.name.as_str()), Some("Yellow"));
        assert!(lib.tag("missing").is_none());
    }

    #[test]
    fn tag_crud_and_assignment_cleanup() {
        let mut lib = TagLibrary::with_defaults();
        assert!(lib.add_tag("   ", "#123456").is_none());
        assert!(lib.add_tag("Work", "").is_none());

        let id = lib.add_tag("Work Files", "#0EA5E9").unwrap();
        assert_eq!(id, "work-files");
        let dup_id = lib.add_tag("Work Files", "#6366F1").unwrap();
        assert_eq!(dup_id, "work-files-2");

        assert!(lib.rename_tag(&id, "Projects"));
        assert!(!lib.rename_tag(&id, "Projects"));
        assert!(!lib.rename_tag(&id, "   "));
        assert!(!lib.rename_tag("unknown", "Nope"));
        assert_eq!(lib.tag(&id).unwrap().name, "Projects");

        let file = absolute_base().join("doc.txt");
        assert!(lib.toggle_tag(&file, &id));
        assert!(lib.has_tag(&file, &id));
        assert_eq!(lib.count_for_tag(&id), 1);

        assert!(lib.remove_tag(&id));
        assert!(!lib.remove_tag(&id));
        assert!(lib.tag(&id).is_none());
        assert!(!lib.has_tag(&file, &id));
        assert_eq!(lib.count_for_tag(&id), 0);
        assert!(lib.assignments.is_empty());
    }

    #[test]
    fn toggle_counts_and_path_lookup() {
        let mut lib = TagLibrary::with_defaults();
        let a = absolute_base().join("a");
        let b = absolute_base().join("sub").join("..").join("b");
        let b_norm = absolute_base().join("b");

        assert!(!lib.toggle_tag(&a, "does-not-exist"));
        assert!(lib.toggle_tag(&a, "red"));
        assert!(lib.toggle_tag(&a, "blue"));
        assert!(lib.toggle_tag(&b, "red"));

        assert_eq!(lib.count_for_tag("red"), 2);
        assert_eq!(lib.count_for_tag("blue"), 1);
        assert_eq!(lib.tags_for(&a).len(), 2);
        assert_eq!(lib.tags_for(&b_norm).len(), 1);
        assert_eq!(lib.paths_for_tag("blue"), vec![a.clone()]);
        assert!(lib.paths_for_tag("red").contains(&b_norm));

        // Untoggling removes empty assignment entries.
        assert!(!lib.toggle_tag(&b_norm, "red"));
        assert_eq!(lib.count_for_tag("red"), 1);
        assert_eq!(lib.assignments.len(), 1);
    }

    #[test]
    fn tag_store_roundtrip_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tags.json");
        let store = TagStore::new(path.clone());

        // Missing file loads defaults.
        let mut lib = store.load();
        assert_eq!(lib.tags().len(), 6);

        let file = absolute_base().join("notes.md");
        lib.toggle_tag(&file, "green");
        let custom = lib.add_tag("Archive", "#64748B").unwrap();
        lib.toggle_tag(&file, &custom);
        store.save(&lib).unwrap();

        let loaded = store.load();
        assert_eq!(loaded, lib);
        assert!(loaded.has_tag(&file, "green"));
        assert!(loaded.has_tag(&file, &custom));

        // Corrupt file falls back to defaults.
        fs::write(&path, "{not json").unwrap();
        assert_eq!(store.load(), TagLibrary::with_defaults());
    }

    #[test]
    fn recents_lru_capping_dedup_and_clear() {
        let base = absolute_base();
        let mut recents = RecentFolders::default();

        // Relative paths are ignored.
        assert!(!recents.record(Path::new("relative/dir")));
        assert!(recents.paths().is_empty());

        for i in 0..(MAX_RECENTS + 3) {
            let p = base.join(format!("dir-{i}"));
            assert!(recents.record(&p));
        }
        assert_eq!(recents.paths().len(), MAX_RECENTS);
        assert_eq!(
            recents.paths()[0],
            base.join(format!("dir-{}", MAX_RECENTS + 2))
        );

        // Re-recording the head is a no-op.
        let head = recents.paths()[0].clone();
        assert!(!recents.record(&head));

        // Recording a normalized duplicate moves it to the front.
        let older = base.join("dir-5");
        let older_dot = base.join("sub").join("..").join("dir-5");
        assert!(recents.record(&older_dot));
        assert_eq!(recents.paths()[0], older);
        assert_eq!(recents.paths().len(), MAX_RECENTS);

        // Remove and clear.
        assert!(recents.remove(&older));
        assert!(!recents.remove(&older));
        assert_eq!(recents.paths().len(), MAX_RECENTS - 1);
        assert!(recents.clear());
        assert!(!recents.clear());
    }

    #[cfg(windows)]
    #[test]
    fn windows_case_insensitive_dedup_and_tag_lookup() {
        let mut recents = RecentFolders::default();
        let upper = PathBuf::from(r"C:\Tmp\Projects");
        let lower = PathBuf::from(r"c:\tmp\projects");
        assert!(recents.record(&upper));
        assert!(recents.record(&PathBuf::from(r"C:\Tmp\Other")));
        assert!(recents.record(&lower));
        assert_eq!(recents.paths().len(), 2);
        assert_eq!(recents.paths()[0], lower);

        let mut lib = TagLibrary::with_defaults();
        assert!(lib.toggle_tag(&upper, "blue"));
        assert!(lib.has_tag(&lower, "blue"));
        assert_eq!(lib.tags_for(&lower).len(), 1);
        assert!(!lib.toggle_tag(&lower, "blue"));
        assert!(lib.assignments.is_empty());
    }

    #[test]
    fn recents_store_roundtrip_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recents.json");
        let store = RecentsStore::new(path.clone());

        assert!(store.load().paths().is_empty());

        let base = absolute_base();
        let mut recents = RecentFolders::default();
        recents.record(&base.join("one"));
        recents.record(&base.join("two"));
        store.save(&recents).unwrap();

        let loaded = store.load();
        assert_eq!(loaded, recents);
        assert_eq!(loaded.paths()[0], base.join("two"));

        fs::write(&path, "invalid").unwrap();
        assert!(store.load().paths().is_empty());
    }
}
