//! User-defined sidebar folder sections (`[sidebar]` / `[[sidebar.sections]]` in `config.toml`).
//!
//! Each section has a stable id, a display name, a collapsed flag, and an ordered list
//! of absolute folder paths following the same normalization and deduplication rules as
//! [`Favorites`](super::Favorites). Built-in sections (Favorites, Devices, Trash) are
//! not stored here and keep their fixed positions.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::favorites::{normalize_absolute, same_path};

/// Prefix added to custom section ids inside the sidebar view model so they
/// can never collide with built-in ids (`"devices"`, `"trash"`).
pub const CUSTOM_SECTION_PREFIX: &str = "custom:";

/// Default section id seeded for Favorites on first launch. It behaves like
/// every other section: movable, editable (name & icon), collapsible, and deletable.
pub const FAVORITES_SECTION_ID: &str = "favorites";

/// One user-defined collapsible folder section in the sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarSectionConfig {
    /// Stable identifier within `[sidebar].sections` (e.g. `"s1"`).
    pub id: String,
    /// User-visible section title.
    pub name: String,
    /// Optional built-in icon identifier displayed in the section header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether the section's rows are collapsed.
    pub collapsed: bool,
    /// Absolute folder paths in display order; duplicates are not stored.
    pub paths: Vec<PathBuf>,
}

/// Normalize an optional icon identifier: trim whitespace and drop empty values.
pub fn normalize_icon_id(icon: Option<&str>) -> Option<String> {
    icon.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

impl SidebarSectionConfig {
    /// Normalized, deduplicated paths from `paths`, dropping relative entries.
    pub fn normalize_paths(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for path in paths {
            if let Some(normalized) = normalize_absolute(&path)
                && !out.iter().any(|existing| same_path(existing, &normalized))
            {
                out.push(normalized);
            }
        }
        out
    }

    /// Whether `path` is pinned in this section.
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.iter().any(|pinned| same_path(pinned, path))
    }

    /// Pin `path` at the end of this section; returns whether the list changed.
    ///
    /// Only absolute paths are accepted. An existing path must be a folder; a
    /// path that does not exist yet is kept so mounts can appear later.
    pub fn add(&mut self, path: &Path) -> bool {
        let Some(normalized) = normalize_absolute(path) else {
            return false;
        };
        if let Ok(metadata) = fs::metadata(&normalized)
            && !metadata.is_dir()
        {
            return false;
        }
        if self.contains(&normalized) {
            return false;
        }
        self.paths.push(normalized);
        true
    }

    /// Unpin `path` from this section; returns whether the list changed.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.paths.len();
        self.paths.retain(|pinned| !same_path(pinned, path));
        self.paths.len() != before
    }

    /// Unpin `path` when pinned here, otherwise pin it; returns whether it changed.
    pub fn toggle(&mut self, path: &Path) -> bool {
        if self.contains(path) {
            self.remove(path)
        } else {
            self.add(path)
        }
    }
}

/// `[sidebar]`: user-defined sidebar sections in display order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarConfig {
    /// Whether the default Favorites section has already been seeded once.
    /// Once `true`, deleting Favorites keeps it deleted across restarts.
    pub initialized: bool,
    /// Custom sections displayed above Devices (Favorites lives here too).
    pub sections: Vec<SidebarSectionConfig>,
}

impl SidebarConfig {
    /// Seed the default Favorites section (with the `star` icon) on first launch.
    /// Returns `true` when the config changed and should be saved.
    pub fn ensure_default_sections(&mut self, favorites_name: &str) -> bool {
        if self.initialized {
            return false;
        }
        self.initialized = true;
        if !self.sections.iter().any(|s| s.id == FAVORITES_SECTION_ID) {
            let name = favorites_name.trim();
            let name = if name.is_empty() { "Favorites" } else { name };
            self.sections.insert(
                0,
                SidebarSectionConfig {
                    id: FAVORITES_SECTION_ID.to_owned(),
                    name: name.to_owned(),
                    icon: Some("star".to_owned()),
                    collapsed: false,
                    paths: Vec::new(),
                },
            );
        }
        true
    }
    /// Sanitize loaded sections: drop entries with empty names, ensure unique
    /// non-empty ids, and normalize/deduplicate paths in each section.
    pub fn from_sections(raw: impl IntoIterator<Item = SidebarSectionConfig>) -> Self {
        let mut config = Self::default();
        let mut used = HashSet::new();
        for mut section in raw {
            let name = section.name.trim().to_owned();
            if name.is_empty() {
                continue;
            }
            let id = section.id.trim().to_owned();
            let id = if id.is_empty() || used.contains(&id) {
                next_free_id(&used)
            } else {
                id
            };
            used.insert(id.clone());
            section.id = id;
            section.name = name;
            section.icon = normalize_icon_id(section.icon.as_deref());
            section.paths = SidebarSectionConfig::normalize_paths(section.paths);
            config.sections.push(section);
        }
        config
    }

    /// Custom sections in display order.
    pub fn sections(&self) -> &[SidebarSectionConfig] {
        &self.sections
    }

    /// Find a section by its stable id.
    pub fn section(&self, id: &str) -> Option<&SidebarSectionConfig> {
        self.sections.iter().find(|section| section.id == id)
    }

    /// Find a section mutably by its stable id.
    pub fn section_mut(&mut self, id: &str) -> Option<&mut SidebarSectionConfig> {
        self.sections.iter_mut().find(|section| section.id == id)
    }

    /// Create a new empty section at the end and return its id.
    /// Returns `None` when `name` is empty after trimming.
    pub fn add_section(&mut self, name: &str) -> Option<String> {
        self.add_section_with_icon(name, None)
    }

    /// Create a new empty section with an optional icon identifier and return its id.
    /// Returns `None` when `name` is empty after trimming.
    pub fn add_section_with_icon(&mut self, name: &str, icon: Option<&str>) -> Option<String> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let used: HashSet<String> = self.sections.iter().map(|s| s.id.clone()).collect();
        let id = next_free_id(&used);
        self.sections.push(SidebarSectionConfig {
            id: id.clone(),
            name: name.to_owned(),
            icon: normalize_icon_id(icon),
            collapsed: false,
            paths: Vec::new(),
        });
        Some(id)
    }

    /// Rename section `id`; returns whether the name changed.
    pub fn rename_section(&mut self, id: &str, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let Some(section) = self.section_mut(id) else {
            return false;
        };
        if section.name == name {
            return false;
        }
        section.name = name.to_owned();
        true
    }

    /// Update the name and optional icon of section `id`; returns whether anything changed.
    pub fn update_section(&mut self, id: &str, name: &str, icon: Option<&str>) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let icon = normalize_icon_id(icon);
        let Some(section) = self.section_mut(id) else {
            return false;
        };
        if section.name == name && section.icon == icon {
            return false;
        }
        section.name = name.to_owned();
        section.icon = icon;
        true
    }

    /// Update only the optional icon of section `id`; returns whether it changed.
    pub fn set_icon(&mut self, id: &str, icon: Option<&str>) -> bool {
        let icon = normalize_icon_id(icon);
        let Some(section) = self.section_mut(id) else {
            return false;
        };
        if section.icon == icon {
            return false;
        }
        section.icon = icon;
        true
    }

    /// Delete section `id`; returns whether a section was removed.
    pub fn remove_section(&mut self, id: &str) -> bool {
        let before = self.sections.len();
        self.sections.retain(|section| section.id != id);
        self.sections.len() != before
    }

    /// Update the collapsed flag of section `id`; returns whether it changed.
    pub fn set_collapsed(&mut self, id: &str, collapsed: bool) -> bool {
        let Some(section) = self.section_mut(id) else {
            return false;
        };
        if section.collapsed == collapsed {
            return false;
        }
        section.collapsed = collapsed;
        true
    }

    /// Move section `id` to `to_index` (clamped); returns whether order changed.
    pub fn move_section(&mut self, id: &str, to_index: usize) -> bool {
        let Some(from) = self.sections.iter().position(|section| section.id == id) else {
            return false;
        };
        let target = to_index.min(self.sections.len().saturating_sub(1));
        if from == target {
            return false;
        }
        let section = self.sections.remove(from);
        self.sections.insert(target, section);
        true
    }

    /// Whether `path` is pinned in section `id`.
    pub fn contains_path(&self, id: &str, path: &Path) -> bool {
        self.section(id)
            .is_some_and(|section| section.contains(path))
    }

    /// Pin `path` into section `id`; returns whether the section changed.
    pub fn add_path(&mut self, id: &str, path: &Path) -> bool {
        self.section_mut(id)
            .is_some_and(|section| section.add(path))
    }

    /// Unpin `path` from section `id`; returns whether the section changed.
    pub fn remove_path(&mut self, id: &str, path: &Path) -> bool {
        self.section_mut(id)
            .is_some_and(|section| section.remove(path))
    }

    /// Toggle `path` in section `id`; returns whether the section changed.
    pub fn toggle_path(&mut self, id: &str, path: &Path) -> bool {
        self.section_mut(id)
            .is_some_and(|section| section.toggle(path))
    }

    /// Replace the paths of section `id` with normalized, deduplicated `paths`.
    pub fn set_paths(&mut self, id: &str, paths: impl IntoIterator<Item = PathBuf>) -> bool {
        let Some(section) = self.section_mut(id) else {
            return false;
        };
        let normalized = SidebarSectionConfig::normalize_paths(paths);
        if section.paths == normalized {
            return false;
        }
        section.paths = normalized;
        true
    }
}

/// Smallest free `"s<n>"` id not present in `used`.
fn next_free_id(used: &HashSet<String>) -> String {
    let mut n = 1usize;
    loop {
        let candidate = format!("s{n}");
        if !used.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute_base() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\tmp")
        } else {
            PathBuf::from("/tmp")
        }
    }

    #[test]
    fn section_crud_and_unique_ids() {
        let mut cfg = SidebarConfig::default();
        assert_eq!(cfg.add_section("   "), None);

        let work = cfg.add_section("  Work ").unwrap();
        let clients = cfg.add_section("Clients").unwrap();
        assert_eq!(work, "s1");
        assert_eq!(clients, "s2");
        assert_eq!(cfg.section(&work).unwrap().name, "Work");

        assert!(cfg.rename_section(&work, "Projects"));
        assert!(!cfg.rename_section(&work, "Projects"));
        assert!(!cfg.rename_section(&work, ""));
        assert_eq!(cfg.section(&work).unwrap().name, "Projects");

        assert!(cfg.set_collapsed(&work, true));
        assert!(!cfg.set_collapsed(&work, true));
        assert!(cfg.section(&work).unwrap().collapsed);

        assert!(cfg.remove_section(&work));
        assert!(!cfg.remove_section(&work));
        let reused = cfg.add_section("Personal").unwrap();
        assert_eq!(reused, "s1");
        assert_eq!(cfg.sections().len(), 2);
    }

    #[test]
    fn move_section_reorders_and_clamps() {
        let mut cfg = SidebarConfig::default();
        let a = cfg.add_section("A").unwrap();
        let b = cfg.add_section("B").unwrap();
        let c = cfg.add_section("C").unwrap();

        assert!(!cfg.move_section(&a, 0));
        assert!(cfg.move_section(&a, 99));
        let ids: Vec<&str> = cfg.sections().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, [b.as_str(), c.as_str(), a.as_str()]);

        assert!(cfg.move_section(&c, 0));
        let ids: Vec<&str> = cfg.sections().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, [c.as_str(), b.as_str(), a.as_str()]);
    }

    #[test]
    fn paths_normalize_dedup_and_reject_files_or_relative() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.txt");
        fs::write(&file, b"hello").unwrap();

        let mut cfg = SidebarConfig::default();
        let id = cfg.add_section("Work").unwrap();
        assert!(!cfg.add_path(&id, Path::new("relative/dir")));
        assert!(!cfg.add_path(&id, &file));
        assert!(cfg.add_path(&id, dir.path()));
        assert!(!cfg.add_path(&id, dir.path()));
        assert!(cfg.contains_path(&id, dir.path()));
        assert!(cfg.toggle_path(&id, dir.path()));
        assert!(!cfg.contains_path(&id, dir.path()));
    }

    #[test]
    fn from_sections_sanitizes_duplicates_and_empty_names() {
        let base = absolute_base();
        let a = base.join("alpha");
        let b = base.join("beta");
        let cfg = SidebarConfig::from_sections([
            SidebarSectionConfig {
                id: "dup".into(),
                name: "First".into(),
                icon: Some("  star  ".into()),
                collapsed: false,
                paths: vec![a.clone(), PathBuf::from("rel"), a.clone()],
            },
            SidebarSectionConfig {
                id: "x".into(),
                name: "   ".into(),
                icon: None,
                collapsed: false,
                paths: vec![],
            },
            SidebarSectionConfig {
                id: "dup".into(),
                name: "Second".into(),
                icon: Some("   ".into()),
                collapsed: true,
                paths: vec![b.clone()],
            },
        ]);
        assert_eq!(cfg.sections().len(), 2);
        assert_eq!(cfg.sections()[0].id, "dup");
        assert_eq!(cfg.sections()[0].icon.as_deref(), Some("star"));
        assert_eq!(cfg.sections()[0].paths, [normalize_absolute(&a).unwrap()]);
        assert_eq!(cfg.sections()[1].id, "s1");
        assert_eq!(cfg.sections()[1].name, "Second");
        assert_eq!(cfg.sections()[1].icon, None);
        assert!(cfg.sections()[1].collapsed);
        assert_eq!(cfg.sections()[1].paths, [normalize_absolute(&b).unwrap()]);
    }

    #[test]
    fn default_favorites_is_seeded_once_and_can_be_deleted() {
        let mut cfg = SidebarConfig::default();
        assert!(!cfg.initialized);
        assert!(cfg.ensure_default_sections("Favoritos"));
        assert!(cfg.initialized);
        assert_eq!(cfg.sections().len(), 1);
        let fav = &cfg.sections()[0];
        assert_eq!(fav.id, FAVORITES_SECTION_ID);
        assert_eq!(fav.name, "Favoritos");
        assert_eq!(fav.icon.as_deref(), Some("star"));

        assert!(!cfg.ensure_default_sections("Favoritos"));
        assert!(cfg.remove_section(FAVORITES_SECTION_ID));
        assert!(!cfg.ensure_default_sections("Favoritos"));
        assert!(cfg.sections().is_empty());
    }
}
