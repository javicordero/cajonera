//! Saved web link collections (Bookmarks): data model, validation, atomic
//! persistence, and offline-safe preview caching.

pub mod preview;
pub mod store;
pub mod url;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use preview::{
    BookmarkPreviewCache, PreviewError, PreviewFetcher, PreviewOutcome, SystemPreviewFetcher,
};
pub use store::BookmarkStore;
pub use url::{extract_domain, resolve_relative_url, validate_url};

/// Default collection name used when no collection is specified.
pub const DEFAULT_COLLECTION: &str = "General";

/// Errors returned by bookmark validation, collection CRUD, and persistence.
#[derive(Debug, thiserror::Error)]
pub enum BookmarkError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("invalid collection name: {0}")]
    InvalidCollection(String),
    #[error("collection already exists: {0}")]
    CollectionExists(String),
    #[error("collection not found: {0}")]
    CollectionNotFound(String),
    #[error("bookmark not found: {0}")]
    BookmarkNotFound(String),
    #[error("bookmarks file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("corrupt bookmarks file: {0}")]
    Corrupt(String),
    #[error("could not serialize bookmarks: {0}")]
    Serialize(String),
}

/// One saved web bookmark.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    /// Stable unique identifier.
    pub id: String,
    /// Validated `http://` or `https://` URL.
    pub url: String,
    /// Display title (defaults to domain when omitted).
    pub title: String,
    /// Collection name this bookmark belongs to.
    pub collection: String,
    /// Optional user note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Optional user tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Creation timestamp (Unix seconds).
    pub created_at: u64,
    /// Optional SHA-256 hex hash of the cached PNG preview image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_hash: Option<String>,
}

impl Bookmark {
    /// Clean lowercase domain for display on bookmark cards.
    pub fn domain(&self) -> String {
        extract_domain(&self.url)
    }
}

/// Input payload for creating or updating a bookmark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookmarkDraft {
    pub url: String,
    pub title: String,
    pub collection: String,
    pub note: Option<String>,
    pub tags: Vec<String>,
}

/// Persistent collection of bookmarks and user-defined collection names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkLibrary {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub collections: Vec<String>,
    #[serde(default)]
    pub items: Vec<Bookmark>,
}

const fn default_schema() -> u32 {
    BookmarkLibrary::SCHEMA
}

impl Default for BookmarkLibrary {
    fn default() -> Self {
        Self {
            schema: Self::SCHEMA,
            collections: Vec::new(),
            items: Vec::new(),
        }
    }
}

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn next_bookmark_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("bm-{ts:x}-{seq:x}")
}

fn normalize_collection_name(raw: &str) -> Result<String, BookmarkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BookmarkError::InvalidCollection(
            "collection name cannot be empty".into(),
        ));
    }
    if trimmed.len() > 80 {
        return Err(BookmarkError::InvalidCollection(
            "collection name is too long".into(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(BookmarkError::InvalidCollection(
            "collection name cannot contain control characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in tags {
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
            {
                out.push(trimmed.to_owned());
            }
        }
    }
    out
}

fn normalize_note(note: Option<String>) -> Option<String> {
    note.and_then(|n| {
        let trimmed = n.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

impl BookmarkLibrary {
    pub const SCHEMA: u32 = 1;

    /// Default library for first-time users when no `bookmarks.json` exists yet.
    pub fn starter() -> Self {
        let mut lib = Self::default();
        let _ = lib.add_bookmark(BookmarkDraft {
            url: "https://github.com/javicordero".into(),
            title: "javicordero · GitHub".into(),
            collection: DEFAULT_COLLECTION.into(),
            note: Some("My PC My Software repositories".into()),
            tags: vec!["github".into(), "rust".into()],
        });
        lib
    }

    /// Ensure collections list is deduplicated and includes every collection
    /// referenced by existing items.
    pub fn normalize(&mut self) {
        let mut deduped: Vec<String> = Vec::new();
        for name in self.collections.drain(..) {
            let trimmed = name.trim();
            if !trimmed.is_empty() && !deduped.iter().any(|c| c.eq_ignore_ascii_case(trimmed)) {
                deduped.push(trimmed.to_owned());
            }
        }
        for item in &mut self.items {
            let col = item.collection.trim();
            if col.is_empty() {
                item.collection = DEFAULT_COLLECTION.to_owned();
            } else if item.collection != col {
                item.collection = col.to_owned();
            }
            if let Some(existing) = deduped
                .iter()
                .find(|c| c.eq_ignore_ascii_case(&item.collection))
                .cloned()
            {
                item.collection = existing;
            } else {
                deduped.push(item.collection.clone());
            }
        }
        self.collections = deduped;
    }

    pub fn total_count(&self) -> usize {
        self.items.len()
    }

    pub fn get(&self, id: &str) -> Option<&Bookmark> {
        self.items.iter().find(|b| b.id == id)
    }

    /// Ensure a collection exists (case-insensitive) and return its canonical name.
    fn ensure_collection(&mut self, raw: &str) -> Result<String, BookmarkError> {
        let name = if raw.trim().is_empty() {
            DEFAULT_COLLECTION.to_owned()
        } else {
            normalize_collection_name(raw)?
        };
        if let Some(existing) = self
            .collections
            .iter()
            .find(|c| c.eq_ignore_ascii_case(&name))
            .cloned()
        {
            return Ok(existing);
        }
        self.collections.push(name.clone());
        Ok(name)
    }

    /// Create a new empty collection. Fails if a collection with the same name
    /// (case-insensitive) already exists.
    pub fn create_collection(&mut self, name: &str) -> Result<String, BookmarkError> {
        let clean = normalize_collection_name(name)?;
        if self
            .collections
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&clean))
        {
            return Err(BookmarkError::CollectionExists(clean));
        }
        self.collections.push(clean.clone());
        Ok(clean)
    }

    /// Rename an existing collection and update all bookmarks inside it.
    pub fn rename_collection(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<String, BookmarkError> {
        let clean_new = normalize_collection_name(new_name)?;
        let Some(pos) = self
            .collections
            .iter()
            .position(|c| c.eq_ignore_ascii_case(old_name))
        else {
            return Err(BookmarkError::CollectionNotFound(old_name.to_owned()));
        };
        if self
            .collections
            .iter()
            .enumerate()
            .any(|(i, c)| i != pos && c.eq_ignore_ascii_case(&clean_new))
        {
            return Err(BookmarkError::CollectionExists(clean_new));
        }
        let previous = self.collections[pos].clone();
        self.collections[pos] = clean_new.clone();
        for item in &mut self.items {
            if item.collection.eq_ignore_ascii_case(&previous) {
                item.collection = clean_new.clone();
            }
        }
        Ok(clean_new)
    }

    /// Delete a collection.
    ///
    /// If `move_items_to` is `Some(target)`, bookmarks in the deleted collection
    /// are reassigned to `target` (creating it if needed). If `None`, bookmarks
    /// in the deleted collection are removed as well. Returns the number of
    /// affected bookmarks.
    pub fn delete_collection(
        &mut self,
        name: &str,
        move_items_to: Option<&str>,
    ) -> Result<usize, BookmarkError> {
        let Some(pos) = self
            .collections
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
        else {
            return Err(BookmarkError::CollectionNotFound(name.to_owned()));
        };
        let removed_name = self.collections.remove(pos);

        if let Some(target) = move_items_to {
            let target_col = self.ensure_collection(target)?;
            let mut moved = 0;
            for item in &mut self.items {
                if item.collection.eq_ignore_ascii_case(&removed_name) {
                    item.collection = target_col.clone();
                    moved += 1;
                }
            }
            Ok(moved)
        } else {
            let before = self.items.len();
            self.items
                .retain(|item| !item.collection.eq_ignore_ascii_case(&removed_name));
            Ok(before - self.items.len())
        }
    }

    /// Return all collections in display order with their bookmark counts.
    pub fn collections_with_counts(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for item in &self.items {
            *counts
                .entry(item.collection.to_ascii_lowercase())
                .or_insert(0) += 1;
        }
        self.collections
            .iter()
            .map(|name| {
                let count = counts.get(&name.to_ascii_lowercase()).copied().unwrap_or(0);
                (name.clone(), count)
            })
            .collect()
    }

    /// Add a new bookmark after validating its URL and collection.
    pub fn add_bookmark(&mut self, draft: BookmarkDraft) -> Result<Bookmark, BookmarkError> {
        let url = validate_url(&draft.url)?;
        let collection = self.ensure_collection(&draft.collection)?;
        let title = {
            let trimmed = draft.title.trim();
            if trimmed.is_empty() {
                extract_domain(&url)
            } else {
                trimmed.to_owned()
            }
        };
        let bookmark = Bookmark {
            id: next_bookmark_id(),
            url,
            title,
            collection,
            note: normalize_note(draft.note),
            tags: normalize_tags(draft.tags),
            created_at: now_unix_secs(),
            preview_hash: None,
        };
        self.items.insert(0, bookmark.clone());
        Ok(bookmark)
    }

    /// Update an existing bookmark by id. Resets `preview_hash` if the URL changed.
    pub fn update_bookmark(
        &mut self,
        id: &str,
        draft: BookmarkDraft,
    ) -> Result<Bookmark, BookmarkError> {
        let url = validate_url(&draft.url)?;
        let collection = self.ensure_collection(&draft.collection)?;
        let title = {
            let trimmed = draft.title.trim();
            if trimmed.is_empty() {
                extract_domain(&url)
            } else {
                trimmed.to_owned()
            }
        };
        let Some(item) = self.items.iter_mut().find(|b| b.id == id) else {
            return Err(BookmarkError::BookmarkNotFound(id.to_owned()));
        };
        if item.url != url {
            item.preview_hash = None;
        }
        item.url = url;
        item.title = title;
        item.collection = collection;
        item.note = normalize_note(draft.note);
        item.tags = normalize_tags(draft.tags);
        Ok(item.clone())
    }

    /// Move a bookmark to another collection (creating it if needed).
    pub fn move_bookmark(
        &mut self,
        id: &str,
        target_collection: &str,
    ) -> Result<String, BookmarkError> {
        let collection = self.ensure_collection(target_collection)?;
        let Some(item) = self.items.iter_mut().find(|b| b.id == id) else {
            return Err(BookmarkError::BookmarkNotFound(id.to_owned()));
        };
        item.collection = collection.clone();
        Ok(collection)
    }

    /// Delete a bookmark by id. Returns `true` if an item was removed.
    pub fn delete_bookmark(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|b| b.id != id);
        self.items.len() != before
    }

    /// Record or clear the cached preview image hash for a bookmark.
    pub fn set_preview_hash(&mut self, id: &str, hash: Option<String>) -> bool {
        let Some(item) = self.items.iter_mut().find(|b| b.id == id) else {
            return false;
        };
        if item.preview_hash == hash {
            return false;
        }
        item.preview_hash = hash;
        true
    }

    /// Filter bookmarks by optional collection and case-insensitive search query.
    pub fn filter(&self, collection: Option<&str>, query: &str) -> Vec<&Bookmark> {
        let needle = query.trim().to_ascii_lowercase();
        self.items
            .iter()
            .filter(|item| {
                if let Some(col) = collection
                    && !item.collection.eq_ignore_ascii_case(col)
                {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                item.title.to_ascii_lowercase().contains(&needle)
                    || item.url.to_ascii_lowercase().contains(&needle)
                    || item.collection.to_ascii_lowercase().contains(&needle)
                    || item
                        .note
                        .as_deref()
                        .is_some_and(|n| n.to_ascii_lowercase().contains(&needle))
                    || item
                        .tags
                        .iter()
                        .any(|tag| tag.to_ascii_lowercase().contains(&needle))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_roundtrip_and_atomic_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let store = BookmarkStore::new(&path);

        // Missing file loads as empty library.
        let mut lib = store.load().unwrap();
        assert_eq!(lib.total_count(), 0);

        let added = lib
            .add_bookmark(BookmarkDraft {
                url: "https://www.rust-lang.org".into(),
                title: "Rust Language".into(),
                collection: "Dev".into(),
                note: Some("Systems language".into()),
                tags: vec!["rust, systems".into(), "RUST".into()],
            })
            .unwrap();
        assert_eq!(added.domain(), "rust-lang.org");
        assert_eq!(added.tags, vec!["rust", "systems"]);

        store.save(&lib).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.total_count(), 1);
        assert_eq!(loaded.collections, vec!["Dev"]);
        assert_eq!(loaded.items[0].title, "Rust Language");
        assert_eq!(loaded.items[0].note.as_deref(), Some("Systems language"));

        // Corrupt file is reported as Corrupt.
        std::fs::write(&path, "{not valid json").unwrap();
        assert!(matches!(store.load(), Err(BookmarkError::Corrupt(_))));
        assert_eq!(store.load_or_default().total_count(), 0);
    }

    #[test]
    fn collection_crud_and_move_operations() {
        let mut lib = BookmarkLibrary::default();
        assert_eq!(lib.create_collection("Reading").unwrap(), "Reading");
        assert!(matches!(
            lib.create_collection("reading"),
            Err(BookmarkError::CollectionExists(_))
        ));
        assert!(matches!(
            lib.create_collection("   "),
            Err(BookmarkError::InvalidCollection(_))
        ));

        let bm = lib
            .add_bookmark(BookmarkDraft {
                url: "https://docs.rs".into(),
                title: "".into(),
                collection: "Reading".into(),
                ..Default::default()
            })
            .unwrap();
        // Empty title defaults to domain.
        assert_eq!(bm.title, "docs.rs");
        assert_eq!(lib.collections_with_counts(), vec![("Reading".into(), 1)]);

        // Rename collection updates items too.
        lib.rename_collection("Reading", "Docs").unwrap();
        assert_eq!(lib.get(&bm.id).unwrap().collection, "Docs");
        assert_eq!(lib.collections_with_counts(), vec![("Docs".into(), 1)]);

        // Move bookmark to a new collection.
        lib.move_bookmark(&bm.id, "Tools").unwrap();
        assert_eq!(
            lib.collections_with_counts(),
            vec![("Docs".into(), 0), ("Tools".into(), 1)]
        );

        // Delete collection moving items to General.
        let moved = lib
            .delete_collection("Tools", Some(DEFAULT_COLLECTION))
            .unwrap();
        assert_eq!(moved, 1);
        assert_eq!(lib.get(&bm.id).unwrap().collection, DEFAULT_COLLECTION);

        // Delete bookmark.
        assert!(lib.delete_bookmark(&bm.id));
        assert!(!lib.delete_bookmark(&bm.id));
        assert_eq!(lib.total_count(), 0);
    }

    #[test]
    fn filter_matches_collection_title_url_note_and_tags() {
        let mut lib = BookmarkLibrary::default();
        lib.add_bookmark(BookmarkDraft {
            url: "https://github.com/anomalyco/rune".into(),
            title: "Rune UI".into(),
            collection: "Code".into(),
            note: Some("GPU native framework".into()),
            tags: vec!["ui".into(), "rust".into()],
        })
        .unwrap();
        lib.add_bookmark(BookmarkDraft {
            url: "https://archlinux.org".into(),
            title: "Arch Linux".into(),
            collection: "Linux".into(),
            ..Default::default()
        })
        .unwrap();

        assert_eq!(lib.filter(None, "").len(), 2);
        assert_eq!(lib.filter(Some("Code"), "").len(), 1);
        assert_eq!(lib.filter(None, "gpu").len(), 1);
        assert_eq!(lib.filter(None, "archlinux").len(), 1);
        assert_eq!(lib.filter(Some("Linux"), "rune").len(), 0);
    }

    #[test]
    fn starter_library_includes_default_github_bookmark() {
        let lib = BookmarkLibrary::starter();
        assert_eq!(lib.total_count(), 1);
        assert_eq!(lib.items[0].url, "https://github.com/javicordero");
        assert_eq!(lib.items[0].domain(), "github.com");
    }
}
