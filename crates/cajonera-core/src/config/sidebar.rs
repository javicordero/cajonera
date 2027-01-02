//! User-defined sidebar folder sections and sidebar customization (`[sidebar]` in `config.toml`).
//!
//! Each custom section has a stable id, a display name, optional icon and color,
//! visibility/collapsed flags, and an ordered list of absolute folder paths.
//! Built-in sections (`bookmarks`, `devices`) share unified ordering, visibility,
//! icon, and color customization.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::favorites::{normalize_absolute, safe_dedup_key, same_path};

/// Prefix added to custom section ids inside the sidebar view model so they
/// can never collide with built-in ids (`"bookmarks"`, `"devices"`, `"trash"`).
pub const CUSTOM_SECTION_PREFIX: &str = "custom:";

/// Default section id seeded for Favorites on first launch. It behaves like
/// every other section: movable, editable (name, icon & color), collapsible, hideable, and deletable.
pub const FAVORITES_SECTION_ID: &str = "favorites";

/// Built-in sidebar section view id for Bookmarks.
pub const BOOKMARKS_SECTION_ID: &str = "bookmarks";

/// Built-in sidebar section view id for Devices.
pub const DEVICES_SECTION_ID: &str = "devices";
pub const NETWORK_SECTION_ID: &str = "network";
/// Built-in sidebar section view id for Cloud storage.
pub const CLOUD_SECTION_ID: &str = "cloud";

/// Built-in sidebar section view id for Tags.
pub const TAGS_SECTION_ID: &str = "tags";

/// Built-in sidebar section view id for Recents.
pub const RECENTS_SECTION_ID: &str = "recents";

/// Built-in sidebar utility id for Free Up Space (Clean).
pub const CLEAN_SECTION_ID: &str = "clean";

/// Built-in sidebar utility id for Trash.
pub const TRASH_SECTION_ID: &str = "trash";

/// Built-in sidebar utility id for the "Connect to server…" shortcut.
pub const CONNECT_SERVER_SECTION_ID: &str = "connect_server";

/// Default icon identifier for the Bookmarks section.
pub const DEFAULT_BOOKMARKS_ICON: &str = "bookmark";

/// Default icon identifier for the Devices section.
pub const DEFAULT_DEVICES_ICON: &str = "drive";
pub const DEFAULT_NETWORK_ICON: &str = "globe";
/// Default icon identifier for the Cloud section.
pub const DEFAULT_CLOUD_ICON: &str = "cloud";

/// Default icon identifier for the Tags section.
pub const DEFAULT_TAGS_ICON: &str = "tag";

/// Default icon identifier for the Recents section.
pub const DEFAULT_RECENTS_ICON: &str = "clock";

/// Sentinel stored in [`BuiltinSectionConfig::icon`] when a built-in section's
/// default icon is explicitly disabled.
pub const ICON_NONE_SENTINEL: &str = "none";

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_true() -> bool {
    true
}

/// Visual density / display mode for the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarDensity {
    /// Standard spacing with icons and labels.
    #[default]
    Normal,
    /// Tighter vertical padding for more visible rows.
    Compact,
    /// Narrow icon-only sidebar rail.
    IconsOnly,
}

impl SidebarDensity {
    /// Whether this density is the default (`Normal`).
    pub fn is_default(&self) -> bool {
        *self == Self::Normal
    }

    /// The TOML spelling of this density mode.
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::IconsOnly => "icons_only",
        }
    }

    /// Case-insensitive parse from a TOML string.
    pub fn from_name(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("normal") {
            Some(Self::Normal)
        } else if value.eq_ignore_ascii_case("compact") {
            Some(Self::Compact)
        } else if value.eq_ignore_ascii_case("icons_only") {
            Some(Self::IconsOnly)
        } else {
            None
        }
    }
}

/// Normalize a hex color string (`#RGB`, `RGB`, `#RRGGBB`, or `RRGGBB`) to `#RRGGBB`.
pub fn normalize_hex_color(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim().trim_start_matches('#');
    match text.len() {
        3 if text.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let bytes = text.as_bytes();
            let mut out = String::with_capacity(7);
            out.push('#');
            for &b in bytes {
                let c = (b as char).to_ascii_uppercase();
                out.push(c);
                out.push(c);
            }
            Some(out)
        }
        6 if text.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(format!("#{}", text.to_ascii_uppercase()))
        }
        _ => None,
    }
}

/// Configuration overrides for a built-in sidebar section (`bookmarks` or `devices`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuiltinSectionConfig {
    /// Whether the built-in section is hidden from the sidebar.
    #[serde(default)]
    pub hidden: bool,
    /// Whether the built-in section is collapsed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    /// Optional icon override: `None` uses the built-in default, `"none"` hides the icon,
    /// and any other non-empty identifier selects that built-in icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional hex color (`#RRGGBB`) for the section header icon/accent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl BuiltinSectionConfig {
    /// Default configuration for an opt-in built-in section that starts hidden.
    pub fn default_hidden() -> Self {
        Self {
            hidden: true,
            collapsed: false,
            icon: None,
            color: None,
        }
    }

    /// Whether all fields hold their defaults (omitted from TOML when true).
    pub fn is_default(&self) -> bool {
        !self.hidden && !self.collapsed && self.icon.is_none() && self.color.is_none()
    }

    /// Whether all fields hold the opt-in hidden default (omitted from TOML when true).
    pub fn is_default_hidden(&self) -> bool {
        self.hidden && !self.collapsed && self.icon.is_none() && self.color.is_none()
    }

    /// Resolve the icon identifier to render, falling back to `default_id`.
    pub fn resolved_icon<'a>(&'a self, default_id: &'a str) -> Option<&'a str> {
        match self.icon.as_deref().map(str::trim) {
            None => Some(default_id),
            Some("") | Some(ICON_NONE_SENTINEL) => None,
            Some(custom) => Some(custom),
        }
    }
}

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
    /// Optional hex color (`#RRGGBB`) for the section header icon/accent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Whether the section is hidden from the sidebar.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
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
        if let Some(local) = safe_dedup_key(&normalized)
            && let Ok(metadata) = fs::metadata(local)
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

/// `[sidebar]`: sidebar sections, unified order, built-in visibility/icons, and colors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarConfig {
    /// Whether the default Favorites section has already been seeded once.
    /// Once `true`, deleting Favorites keeps it deleted across restarts.
    pub initialized: bool,
    /// Custom sections (Favorites lives here too).
    pub sections: Vec<SidebarSectionConfig>,
    /// Unified display order of sidebar section view ids
    /// (e.g. `["custom:favorites", "bookmarks", "devices", "tags", "recents"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    /// Ordered view ids docked in the bottom fixed panel (`None` uses default `["clean", "trash"]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_order: Option<Vec<String>>,
    /// Visibility, collapsed state, icon, and color overrides for Bookmarks.
    #[serde(default, skip_serializing_if = "BuiltinSectionConfig::is_default")]
    pub bookmarks: BuiltinSectionConfig,
    /// Visibility, collapsed state, icon, and color overrides for Devices.
    #[serde(default, skip_serializing_if = "BuiltinSectionConfig::is_default")]
    pub devices: BuiltinSectionConfig,
    /// Network locations section preferences.
    #[serde(default, skip_serializing_if = "BuiltinSectionConfig::is_default")]
    pub network: BuiltinSectionConfig,
    /// Cloud storage section preferences.
    #[serde(default, skip_serializing_if = "BuiltinSectionConfig::is_default")]
    pub cloud: BuiltinSectionConfig,
    /// Visibility, collapsed state, icon, and color overrides for Tags (hidden by default).
    #[serde(
        default = "BuiltinSectionConfig::default_hidden",
        skip_serializing_if = "BuiltinSectionConfig::is_default_hidden"
    )]
    pub tags: BuiltinSectionConfig,
    /// Visibility, collapsed state, icon, and color overrides for Recents (hidden by default).
    #[serde(
        default = "BuiltinSectionConfig::default_hidden",
        skip_serializing_if = "BuiltinSectionConfig::is_default_hidden"
    )]
    pub recents: BuiltinSectionConfig,
    /// Optional sidebar background tint hex color (`#RRGGBB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    /// Optional default accent/icon hex color (`#RRGGBB`) for sidebar headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    /// Whether the fixed Clean item is visible at the bottom of the sidebar.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_clean: bool,
    /// Whether the fixed Trash item is visible at the bottom of the sidebar.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_trash: bool,
    /// Whether the "Connect to server…" utility shortcut is visible in the sidebar.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_connect_server: bool,
    /// Whether the disk capacity bar is visible at the bottom of the sidebar.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_capacity: bool,
    /// Whether mini free-space bars are shown inside device rows.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_device_bars: bool,
    /// Custom display aliases keyed by normalized absolute folder path string.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
    /// Device keys (UUID or mount point string) hidden from the Devices section.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_devices: Vec<String>,
    /// Whether hidden devices are temporarily revealed in the sidebar.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_hidden_devices: bool,
    /// Sidebar density / display mode.
    #[serde(default, skip_serializing_if = "SidebarDensity::is_default")]
    pub density: SidebarDensity,
    /// Whether visual dividers are rendered between sidebar sections.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_dividers: bool,
}

impl Default for SidebarConfig {
    fn default() -> Self {
        Self {
            initialized: false,
            sections: Vec::new(),
            order: Vec::new(),
            bottom_order: None,
            bookmarks: BuiltinSectionConfig::default(),
            devices: BuiltinSectionConfig::default(),
            cloud: BuiltinSectionConfig::default(),
            network: BuiltinSectionConfig::default(),
            tags: BuiltinSectionConfig::default_hidden(),
            recents: BuiltinSectionConfig::default_hidden(),
            background_color: None,
            accent_color: None,
            show_clean: true,
            show_trash: true,
            show_connect_server: true,
            show_capacity: true,
            show_device_bars: true,
            aliases: BTreeMap::new(),
            hidden_devices: Vec::new(),
            show_hidden_devices: false,
            density: SidebarDensity::default(),
            show_dividers: false,
        }
    }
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
                    color: None,
                    hidden: false,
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
            section.color = normalize_hex_color(section.color.as_deref());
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
            color: None,
            hidden: false,
            collapsed: false,
            paths: Vec::new(),
        });
        if !self.order.is_empty() {
            let view_id = format!("{CUSTOM_SECTION_PREFIX}{id}");
            if !self.order.contains(&view_id) {
                let pos = self
                    .order
                    .iter()
                    .position(|entry| {
                        entry == BOOKMARKS_SECTION_ID
                            || entry == DEVICES_SECTION_ID
                            || entry == CLOUD_SECTION_ID
                            || entry == NETWORK_SECTION_ID
                            || entry == TAGS_SECTION_ID
                            || entry == RECENTS_SECTION_ID
                    })
                    .unwrap_or(self.order.len());
                self.order.insert(pos, view_id);
            }
        }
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
        let removed = self.sections.len() != before;
        if removed {
            let vid = format!("{CUSTOM_SECTION_PREFIX}{id}");
            self.order.retain(|entry| entry != &vid);
            if let Some(bottom) = &mut self.bottom_order {
                bottom.retain(|entry| entry != &vid);
            }
        }
        removed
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

    /// Unified display order of all known sidebar section view ids
    /// (custom sections as `"custom:<id>"`, plus `"bookmarks"`, `"devices"`, `"tags"`, and `"recents"`).
    pub fn effective_order(&self) -> Vec<String> {
        let mut known: Vec<String> = self
            .sections
            .iter()
            .map(|sec| format!("{CUSTOM_SECTION_PREFIX}{}", sec.id))
            .collect();
        known.push(BOOKMARKS_SECTION_ID.to_owned());
        known.push(DEVICES_SECTION_ID.to_owned());
        known.push(CLOUD_SECTION_ID.to_owned());
        known.push(NETWORK_SECTION_ID.to_owned());
        known.push(TAGS_SECTION_ID.to_owned());
        known.push(RECENTS_SECTION_ID.to_owned());

        let mut out = Vec::with_capacity(known.len());
        for entry in &self.order {
            if known.contains(entry) && !out.contains(entry) {
                out.push(entry.clone());
            }
        }
        for entry in known {
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
        out
    }

    /// Persist a new unified section order (filtering unknown or duplicate ids).
    pub fn set_order(&mut self, order: Vec<String>) -> bool {
        let mut known: Vec<String> = self
            .sections
            .iter()
            .map(|sec| format!("{CUSTOM_SECTION_PREFIX}{}", sec.id))
            .collect();
        known.push(BOOKMARKS_SECTION_ID.to_owned());
        known.push(DEVICES_SECTION_ID.to_owned());
        known.push(CLOUD_SECTION_ID.to_owned());
        known.push(NETWORK_SECTION_ID.to_owned());
        known.push(TAGS_SECTION_ID.to_owned());
        known.push(RECENTS_SECTION_ID.to_owned());

        let mut next = Vec::with_capacity(known.len());
        for entry in order {
            if known.contains(&entry) && !next.contains(&entry) {
                next.push(entry);
            }
        }
        for entry in known {
            if !next.contains(&entry) {
                next.push(entry);
            }
        }
        if self.effective_order() == next && !self.order.is_empty() {
            return false;
        }
        // Keep `self.sections` aligned with the relative custom order as well.
        let mut reordered_custom = Vec::with_capacity(self.sections.len());
        for vid in &next {
            if let Some(raw) = vid.strip_prefix(CUSTOM_SECTION_PREFIX)
                && let Some(sec) = self.sections.iter().find(|s| s.id == raw)
            {
                reordered_custom.push(sec.clone());
            }
        }
        if reordered_custom.len() == self.sections.len() {
            self.sections = reordered_custom;
        }
        self.order = next;
        true
    }

    /// Move any section (custom or built-in) by `delta` (`-1` up, `+1` down) in the unified order.
    pub fn move_view_section(&mut self, view_id: &str, delta: isize) -> bool {
        let mut order = self.effective_order();
        let Some(from) = order.iter().position(|id| id == view_id) else {
            return false;
        };
        let target = (from as isize + delta)
            .max(0)
            .min(order.len().saturating_sub(1) as isize) as usize;
        if from == target {
            return false;
        }
        let item = order.remove(from);
        order.insert(target, item);
        self.set_order(order)
    }

    /// Ordered view ids docked in the bottom fixed panel.
    /// Defaults to `["clean", "trash"]` when `bottom_order` has not been customized.
    pub fn effective_bottom_order(&self) -> Vec<String> {
        let mut known = self.effective_order();
        known.push(CONNECT_SERVER_SECTION_ID.to_owned());
        known.push(CLEAN_SECTION_ID.to_owned());
        known.push(TRASH_SECTION_ID.to_owned());

        let Some(custom) = &self.bottom_order else {
            return vec![CLEAN_SECTION_ID.to_owned(), TRASH_SECTION_ID.to_owned()];
        };
        let mut out = Vec::with_capacity(custom.len());
        for entry in custom {
            if known.contains(entry) && !out.contains(entry) {
                out.push(entry.clone());
            }
        }
        out
    }

    /// Ordered view ids shown in the top scrollable area (all known sections & utilities
    /// that are not docked in the bottom panel).
    pub fn effective_top_order(&self) -> Vec<String> {
        let bottom = self.effective_bottom_order();
        let mut known = self.effective_order();
        if let Some(pos) = known.iter().position(|id| id == NETWORK_SECTION_ID) {
            known.insert(pos + 1, CONNECT_SERVER_SECTION_ID.to_owned());
        } else {
            known.push(CONNECT_SERVER_SECTION_ID.to_owned());
        }
        known.push(CLEAN_SECTION_ID.to_owned());
        known.push(TRASH_SECTION_ID.to_owned());

        let mut out = Vec::new();
        for entry in &self.order {
            if known.contains(entry) && !bottom.contains(entry) && !out.contains(entry) {
                out.push(entry.clone());
            }
        }
        for entry in known {
            if !bottom.contains(&entry) && !out.contains(&entry) {
                out.push(entry);
            }
        }
        out
    }

    /// Whether `view_id` is currently docked in the bottom fixed panel.
    pub fn is_bottom_docked(&self, view_id: &str) -> bool {
        self.effective_bottom_order()
            .iter()
            .any(|entry| entry == view_id)
    }

    /// Dock `view_id` into the bottom fixed panel; returns whether anything changed.
    pub fn move_to_bottom(&mut self, view_id: &str) -> bool {
        let mut bottom = self.effective_bottom_order();
        if bottom.iter().any(|entry| entry == view_id) {
            return false;
        }
        let mut known = self.effective_order();
        known.push(CONNECT_SERVER_SECTION_ID.to_owned());
        known.push(CLEAN_SECTION_ID.to_owned());
        known.push(TRASH_SECTION_ID.to_owned());
        if !known.iter().any(|entry| entry == view_id) {
            return false;
        }
        bottom.push(view_id.to_owned());
        self.bottom_order = Some(bottom);
        true
    }

    /// Move `view_id` from the bottom fixed panel to the top scrollable area.
    pub fn move_to_top(&mut self, view_id: &str) -> bool {
        let mut bottom = self.effective_bottom_order();
        let before = bottom.len();
        bottom.retain(|entry| entry != view_id);
        if bottom.len() == before {
            return false;
        }
        self.bottom_order = Some(bottom);
        let mut top = self.effective_top_order();
        if !top.iter().any(|entry| entry == view_id) {
            top.push(view_id.to_owned());
        }
        self.order = top;
        true
    }

    /// Move `view_id` by `delta` (`-1` up, `+1` down) within its current zone (top or bottom).
    pub fn move_in_zone(&mut self, view_id: &str, delta: isize) -> bool {
        if self.is_bottom_docked(view_id) {
            let mut bottom = self.effective_bottom_order();
            let Some(from) = bottom.iter().position(|id| id == view_id) else {
                return false;
            };
            let target = (from as isize + delta)
                .max(0)
                .min(bottom.len().saturating_sub(1) as isize) as usize;
            if from == target {
                return false;
            }
            let item = bottom.remove(from);
            bottom.insert(target, item);
            self.bottom_order = Some(bottom);
            true
        } else {
            let mut top = self.effective_top_order();
            let Some(from) = top.iter().position(|id| id == view_id) else {
                return false;
            };
            let target = (from as isize + delta)
                .max(0)
                .min(top.len().saturating_sub(1) as isize) as usize;
            if from == target {
                return false;
            }
            let item = top.remove(from);
            top.insert(target, item);
            self.order = top;
            true
        }
    }

    /// Reorder `view_id` within its current zone or move it to the other zone
    /// (`target_bottom`: `true` for the bottom panel, `false` for the top panel).
    /// When `target_index` is `None`, the item is appended to the end of the target zone.
    pub fn reorder_or_move_to_zone(
        &mut self,
        view_id: &str,
        target_bottom: bool,
        target_index: Option<usize>,
    ) -> bool {
        let mut known = self.effective_order();
        known.push(CONNECT_SERVER_SECTION_ID.to_owned());
        known.push(CLEAN_SECTION_ID.to_owned());
        known.push(TRASH_SECTION_ID.to_owned());
        if !known.iter().any(|entry| entry == view_id) {
            return false;
        }

        let from_bottom = self.is_bottom_docked(view_id);
        if target_bottom {
            let before = self.effective_bottom_order();
            let mut bottom = before.clone();
            if let Some(pos) = bottom.iter().position(|id| id == view_id) {
                bottom.remove(pos);
            }
            let insert_at = target_index.unwrap_or(bottom.len()).min(bottom.len());
            bottom.insert(insert_at, view_id.to_owned());
            if from_bottom && bottom == before {
                return false;
            }
            self.bottom_order = Some(bottom);
            true
        } else {
            let before_top = self.effective_top_order();
            let mut top = before_top.clone();
            if from_bottom {
                let mut bottom = self.effective_bottom_order();
                bottom.retain(|entry| entry != view_id);
                self.bottom_order = Some(bottom);
            } else if let Some(pos) = top.iter().position(|id| id == view_id) {
                top.remove(pos);
            }
            let insert_at = target_index.unwrap_or(top.len()).min(top.len());
            top.insert(insert_at, view_id.to_owned());
            if !from_bottom && top == before_top {
                return false;
            }
            self.order = top;
            true
        }
    }

    /// Whether the section or utility identified by `view_id` is hidden.
    pub fn is_hidden(&self, view_id: &str) -> bool {
        match view_id {
            BOOKMARKS_SECTION_ID => self.bookmarks.hidden,
            DEVICES_SECTION_ID => self.devices.hidden,
            CLOUD_SECTION_ID => self.cloud.hidden,
            NETWORK_SECTION_ID => self.network.hidden,
            TAGS_SECTION_ID => self.tags.hidden,
            RECENTS_SECTION_ID => self.recents.hidden,
            CLEAN_SECTION_ID => !self.show_clean,
            TRASH_SECTION_ID => !self.show_trash,
            CONNECT_SERVER_SECTION_ID => !self.show_connect_server,
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .and_then(|raw| self.section(raw))
                .is_some_and(|sec| sec.hidden),
        }
    }

    /// Show or hide any section or utility by `view_id`; returns whether it changed.
    pub fn set_hidden(&mut self, view_id: &str, hidden: bool) -> bool {
        match view_id {
            BOOKMARKS_SECTION_ID => {
                if self.bookmarks.hidden == hidden {
                    return false;
                }
                self.bookmarks.hidden = hidden;
                true
            }
            DEVICES_SECTION_ID => {
                if self.devices.hidden == hidden {
                    return false;
                }
                self.devices.hidden = hidden;
                true
            }
            CLOUD_SECTION_ID => {
                if self.cloud.hidden == hidden {
                    return false;
                }
                self.cloud.hidden = hidden;
                true
            }
            NETWORK_SECTION_ID => {
                if self.network.hidden == hidden {
                    return false;
                }
                self.network.hidden = hidden;
                true
            }
            TAGS_SECTION_ID => {
                if self.tags.hidden == hidden {
                    return false;
                }
                self.tags.hidden = hidden;
                true
            }
            RECENTS_SECTION_ID => {
                if self.recents.hidden == hidden {
                    return false;
                }
                self.recents.hidden = hidden;
                true
            }
            CLEAN_SECTION_ID => {
                let show = !hidden;
                if self.show_clean == show {
                    return false;
                }
                self.show_clean = show;
                true
            }
            TRASH_SECTION_ID => {
                let show = !hidden;
                if self.show_trash == show {
                    return false;
                }
                self.show_trash = show;
                true
            }
            CONNECT_SERVER_SECTION_ID => {
                let show = !hidden;
                if self.show_connect_server == show {
                    return false;
                }
                self.show_connect_server = show;
                true
            }
            other => {
                let Some(raw) = other.strip_prefix(CUSTOM_SECTION_PREFIX) else {
                    return false;
                };
                let Some(sec) = self.section_mut(raw) else {
                    return false;
                };
                if sec.hidden == hidden {
                    return false;
                }
                sec.hidden = hidden;
                true
            }
        }
    }

    /// Whether the section identified by `view_id` is collapsed.
    pub fn is_collapsed(&self, view_id: &str) -> bool {
        match view_id {
            BOOKMARKS_SECTION_ID => self.bookmarks.collapsed,
            DEVICES_SECTION_ID => self.devices.collapsed,
            CLOUD_SECTION_ID => self.cloud.collapsed,
            NETWORK_SECTION_ID => self.network.collapsed,
            TAGS_SECTION_ID => self.tags.collapsed,
            RECENTS_SECTION_ID => self.recents.collapsed,
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .and_then(|raw| self.section(raw))
                .is_some_and(|sec| sec.collapsed),
        }
    }

    /// Persist the collapsed flag of any section (custom or built-in).
    pub fn set_view_collapsed(&mut self, view_id: &str, collapsed: bool) -> bool {
        match view_id {
            BOOKMARKS_SECTION_ID => {
                if self.bookmarks.collapsed == collapsed {
                    return false;
                }
                self.bookmarks.collapsed = collapsed;
                true
            }
            DEVICES_SECTION_ID => {
                if self.devices.collapsed == collapsed {
                    return false;
                }
                self.devices.collapsed = collapsed;
                true
            }
            CLOUD_SECTION_ID => {
                if self.cloud.collapsed == collapsed {
                    return false;
                }
                self.cloud.collapsed = collapsed;
                true
            }
            NETWORK_SECTION_ID => {
                if self.network.collapsed == collapsed {
                    return false;
                }
                self.network.collapsed = collapsed;
                true
            }
            TAGS_SECTION_ID => {
                if self.tags.collapsed == collapsed {
                    return false;
                }
                self.tags.collapsed = collapsed;
                true
            }
            RECENTS_SECTION_ID => {
                if self.recents.collapsed == collapsed {
                    return false;
                }
                self.recents.collapsed = collapsed;
                true
            }
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .is_some_and(|raw| self.set_collapsed(raw, collapsed)),
        }
    }

    /// Resolved icon identifier to display for any section (built-in or custom).
    pub fn resolved_icon(&self, view_id: &str) -> Option<String> {
        match view_id {
            BOOKMARKS_SECTION_ID => self
                .bookmarks
                .resolved_icon(DEFAULT_BOOKMARKS_ICON)
                .map(str::to_owned),
            DEVICES_SECTION_ID => self
                .devices
                .resolved_icon(DEFAULT_DEVICES_ICON)
                .map(str::to_owned),
            CLOUD_SECTION_ID => self
                .cloud
                .resolved_icon(DEFAULT_CLOUD_ICON)
                .map(str::to_owned),
            NETWORK_SECTION_ID => self
                .network
                .resolved_icon(DEFAULT_NETWORK_ICON)
                .map(str::to_owned),
            TAGS_SECTION_ID => self
                .tags
                .resolved_icon(DEFAULT_TAGS_ICON)
                .map(str::to_owned),
            RECENTS_SECTION_ID => self
                .recents
                .resolved_icon(DEFAULT_RECENTS_ICON)
                .map(str::to_owned),
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .and_then(|raw| self.section(raw))
                .and_then(|sec| sec.icon.clone()),
        }
    }

    /// Set the icon of any section (`None` disables the icon, even for built-in sections).
    pub fn set_view_icon(&mut self, view_id: &str, icon: Option<&str>) -> bool {
        let normalized = normalize_icon_id(icon);
        match view_id {
            BOOKMARKS_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_BOOKMARKS_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.bookmarks.icon == stored {
                    return false;
                }
                self.bookmarks.icon = stored;
                true
            }
            DEVICES_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_DEVICES_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.devices.icon == stored {
                    return false;
                }
                self.devices.icon = stored;
                true
            }
            CLOUD_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_CLOUD_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.cloud.icon == stored {
                    return false;
                }
                self.cloud.icon = stored;
                true
            }
            NETWORK_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_NETWORK_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.network.icon == stored {
                    return false;
                }
                self.network.icon = stored;
                true
            }
            TAGS_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_TAGS_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.tags.icon == stored {
                    return false;
                }
                self.tags.icon = stored;
                true
            }
            RECENTS_SECTION_ID => {
                let stored = match normalized.as_deref() {
                    None => Some(ICON_NONE_SENTINEL.to_owned()),
                    Some(id) if id == DEFAULT_RECENTS_ICON => None,
                    Some(id) => Some(id.to_owned()),
                };
                if self.recents.icon == stored {
                    return false;
                }
                self.recents.icon = stored;
                true
            }
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .is_some_and(|raw| self.set_icon(raw, normalized.as_deref())),
        }
    }

    /// Optional hex color (`#RRGGBB`) for a specific section header.
    pub fn section_color(&self, view_id: &str) -> Option<&str> {
        match view_id {
            BOOKMARKS_SECTION_ID => self.bookmarks.color.as_deref(),
            DEVICES_SECTION_ID => self.devices.color.as_deref(),
            CLOUD_SECTION_ID => self.cloud.color.as_deref(),
            NETWORK_SECTION_ID => self.network.color.as_deref(),
            TAGS_SECTION_ID => self.tags.color.as_deref(),
            RECENTS_SECTION_ID => self.recents.color.as_deref(),
            other => other
                .strip_prefix(CUSTOM_SECTION_PREFIX)
                .and_then(|raw| self.section(raw))
                .and_then(|sec| sec.color.as_deref()),
        }
    }

    /// Set or clear the optional hex color (`#RRGGBB`) of any section header.
    pub fn set_section_color(&mut self, view_id: &str, color: Option<&str>) -> bool {
        let normalized = normalize_hex_color(color);
        match view_id {
            BOOKMARKS_SECTION_ID => {
                if self.bookmarks.color == normalized {
                    return false;
                }
                self.bookmarks.color = normalized;
                true
            }
            DEVICES_SECTION_ID => {
                if self.devices.color == normalized {
                    return false;
                }
                self.devices.color = normalized;
                true
            }
            CLOUD_SECTION_ID => {
                if self.cloud.color == normalized {
                    return false;
                }
                self.cloud.color = normalized;
                true
            }
            NETWORK_SECTION_ID => {
                if self.network.color == normalized {
                    return false;
                }
                self.network.color = normalized;
                true
            }
            TAGS_SECTION_ID => {
                if self.tags.color == normalized {
                    return false;
                }
                self.tags.color = normalized;
                true
            }
            RECENTS_SECTION_ID => {
                if self.recents.color == normalized {
                    return false;
                }
                self.recents.color = normalized;
                true
            }
            other => {
                let Some(raw) = other.strip_prefix(CUSTOM_SECTION_PREFIX) else {
                    return false;
                };
                let Some(sec) = self.section_mut(raw) else {
                    return false;
                };
                if sec.color == normalized {
                    return false;
                }
                sec.color = normalized;
                true
            }
        }
    }

    /// Return the custom display alias configured for `path`, if any.
    pub fn alias_for(&self, path: &Path) -> Option<&str> {
        let key = normalize_absolute(path)?.to_string_lossy().into_owned();
        self.aliases.get(&key).map(String::as_str)
    }

    /// Set or clear the custom display alias for `path`; returns whether it changed.
    ///
    /// Trims whitespace from `alias`; `None` or an empty string removes the alias.
    pub fn set_alias(&mut self, path: &Path, alias: Option<&str>) -> bool {
        let Some(normalized) = normalize_absolute(path) else {
            return false;
        };
        let key = normalized.to_string_lossy().into_owned();
        let cleaned = alias
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        match cleaned {
            Some(label) => {
                if self.aliases.get(&key).map(String::as_str) == Some(label.as_str()) {
                    return false;
                }
                self.aliases.insert(key, label);
                true
            }
            None => self.aliases.remove(&key).is_some(),
        }
    }

    /// Whether the device identified by `key` (UUID or mount point) is hidden.
    pub fn is_device_hidden(&self, key: &str) -> bool {
        let key = key.trim();
        !key.is_empty() && self.hidden_devices.iter().any(|entry| entry == key)
    }

    /// Hide the device identified by `key`; returns whether the list changed.
    pub fn hide_device(&mut self, key: &str) -> bool {
        let key = key.trim();
        if key.is_empty() || self.hidden_devices.iter().any(|entry| entry == key) {
            return false;
        }
        self.hidden_devices.push(key.to_owned());
        true
    }

    /// Unhide the device identified by `key`; returns whether the list changed.
    pub fn unhide_device(&mut self, key: &str) -> bool {
        let key = key.trim();
        let before = self.hidden_devices.len();
        self.hidden_devices.retain(|entry| entry != key);
        self.hidden_devices.len() != before
    }

    /// Show or hide hidden devices in the sidebar; returns whether it changed.
    pub fn set_show_hidden_devices(&mut self, show: bool) -> bool {
        if self.show_hidden_devices == show {
            return false;
        }
        self.show_hidden_devices = show;
        true
    }

    /// Set the sidebar density / display mode; returns whether it changed.
    pub fn set_density(&mut self, density: SidebarDensity) -> bool {
        if self.density == density {
            return false;
        }
        self.density = density;
        true
    }

    /// Toggle visual dividers between sidebar sections; returns whether it changed.
    pub fn set_show_dividers(&mut self, show: bool) -> bool {
        if self.show_dividers == show {
            return false;
        }
        self.show_dividers = show;
        true
    }

    /// Set or clear the sidebar background tint hex color.
    pub fn set_background_color(&mut self, color: Option<&str>) -> bool {
        let normalized = normalize_hex_color(color);
        if self.background_color == normalized {
            return false;
        }
        self.background_color = normalized;
        true
    }

    /// Set or clear the default sidebar header icon/accent hex color.
    pub fn set_accent_color(&mut self, color: Option<&str>) -> bool {
        let normalized = normalize_hex_color(color);
        if self.accent_color == normalized {
            return false;
        }
        self.accent_color = normalized;
        true
    }

    /// Restore sidebar visibility, default icons, colors, and order without deleting
    /// user-defined sections, pinned folders, or aliases.
    pub fn reset_appearance_defaults(&mut self) -> bool {
        let before = self.clone();
        self.order.clear();
        self.bottom_order = None;
        self.bookmarks = BuiltinSectionConfig::default();
        self.devices = BuiltinSectionConfig::default();
        self.cloud = BuiltinSectionConfig::default();
        self.network = BuiltinSectionConfig::default();
        self.tags = BuiltinSectionConfig::default_hidden();
        self.recents = BuiltinSectionConfig::default_hidden();
        self.background_color = None;
        self.accent_color = None;
        self.show_clean = true;
        self.show_trash = true;
        self.show_connect_server = true;
        self.show_capacity = true;
        self.show_device_bars = true;
        self.hidden_devices.clear();
        self.show_hidden_devices = false;
        self.density = SidebarDensity::Normal;
        self.show_dividers = false;
        for sec in &mut self.sections {
            sec.hidden = false;
            sec.color = None;
            if sec.id == FAVORITES_SECTION_ID {
                sec.icon = Some("star".to_owned());
            }
        }
        *self != before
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
                color: None,
                hidden: false,
                collapsed: false,
                paths: vec![a.clone(), PathBuf::from("rel"), a.clone()],
            },
            SidebarSectionConfig {
                id: "x".into(),
                name: "   ".into(),
                icon: None,
                color: None,
                hidden: false,
                collapsed: false,
                paths: vec![],
            },
            SidebarSectionConfig {
                id: "dup".into(),
                name: "Second".into(),
                icon: Some("   ".into()),
                color: None,
                hidden: false,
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

    #[test]
    fn unified_order_visibility_icons_and_colors() {
        let mut cfg = SidebarConfig::default();
        cfg.ensure_default_sections("Favorites");
        assert_eq!(
            cfg.effective_order(),
            [
                "custom:favorites",
                "bookmarks",
                "devices",
                "cloud",
                "network",
                "tags",
                "recents"
            ]
        );
        assert!(cfg.is_hidden(TAGS_SECTION_ID));
        assert!(cfg.is_hidden(RECENTS_SECTION_ID));
        assert_eq!(
            cfg.resolved_icon(BOOKMARKS_SECTION_ID).as_deref(),
            Some(DEFAULT_BOOKMARKS_ICON)
        );
        assert_eq!(
            cfg.resolved_icon(DEVICES_SECTION_ID).as_deref(),
            Some(DEFAULT_DEVICES_ICON)
        );
        assert_eq!(
            cfg.resolved_icon(TAGS_SECTION_ID).as_deref(),
            Some(DEFAULT_TAGS_ICON)
        );
        assert_eq!(
            cfg.resolved_icon(RECENTS_SECTION_ID).as_deref(),
            Some(DEFAULT_RECENTS_ICON)
        );

        assert!(cfg.move_view_section(DEVICES_SECTION_ID, -1));
        assert_eq!(
            cfg.effective_order(),
            [
                "custom:favorites",
                "devices",
                "bookmarks",
                "cloud",
                "network",
                "tags",
                "recents"
            ]
        );

        assert!(cfg.set_hidden(BOOKMARKS_SECTION_ID, true));
        assert!(cfg.is_hidden(BOOKMARKS_SECTION_ID));
        assert!(cfg.set_hidden(TAGS_SECTION_ID, false));
        assert!(!cfg.is_hidden(TAGS_SECTION_ID));
        assert!(cfg.set_view_collapsed(RECENTS_SECTION_ID, true));
        assert!(cfg.is_collapsed(RECENTS_SECTION_ID));

        assert!(cfg.set_view_icon(BOOKMARKS_SECTION_ID, None));
        assert_eq!(cfg.resolved_icon(BOOKMARKS_SECTION_ID), None);

        assert!(cfg.set_section_color(DEVICES_SECTION_ID, Some("#f59e0b")));
        assert_eq!(cfg.section_color(DEVICES_SECTION_ID), Some("#F59E0B"));
        assert!(!cfg.set_background_color(Some("not-a-color")));
        assert!(cfg.set_background_color(Some("3b82f6")));
        assert_eq!(cfg.background_color.as_deref(), Some("#3B82F6"));

        let folder = absolute_base().join("projects");
        assert!(cfg.set_alias(&folder, Some("  My Projects  ")));
        assert_eq!(cfg.alias_for(&folder), Some("My Projects"));
        assert!(cfg.hide_device("UUID-1"));
        assert!(cfg.is_device_hidden("UUID-1"));
        assert!(cfg.set_show_hidden_devices(true));
        assert!(cfg.set_density(SidebarDensity::Compact));
        assert!(cfg.set_show_dividers(true));
        cfg.show_clean = false;
        cfg.show_trash = false;
        cfg.show_connect_server = false;
        cfg.show_capacity = false;
        cfg.show_device_bars = false;

        assert!(cfg.reset_appearance_defaults());
        assert!(!cfg.is_hidden(BOOKMARKS_SECTION_ID));
        assert!(cfg.is_hidden(TAGS_SECTION_ID));
        assert!(cfg.is_hidden(RECENTS_SECTION_ID));
        assert!(!cfg.is_collapsed(RECENTS_SECTION_ID));
        assert_eq!(
            cfg.resolved_icon(BOOKMARKS_SECTION_ID).as_deref(),
            Some(DEFAULT_BOOKMARKS_ICON)
        );
        assert_eq!(cfg.section_color(DEVICES_SECTION_ID), None);
        assert_eq!(cfg.background_color, None);
        assert!(cfg.show_clean);
        assert!(cfg.show_trash);
        assert!(cfg.show_connect_server);
        assert!(cfg.show_capacity);
        assert!(cfg.show_device_bars);
        assert!(cfg.hidden_devices.is_empty());
        assert!(!cfg.show_hidden_devices);
        assert_eq!(cfg.density, SidebarDensity::Normal);
        assert!(!cfg.show_dividers);
        // Aliases are preserved on appearance reset.
        assert_eq!(cfg.alias_for(&folder), Some("My Projects"));
    }

    #[test]
    fn reorder_or_move_to_zone_handles_same_and_cross_zone_drops() {
        let mut cfg = SidebarConfig::default();
        cfg.ensure_default_sections("Favorites");

        // Unknown id is ignored.
        assert!(!cfg.reorder_or_move_to_zone("unknown", false, Some(0)));
        assert!(!cfg.reorder_or_move_to_zone("unknown", true, None));

        // Initial top: ["custom:favorites", "bookmarks", "devices", "cloud", "network", "connect_server", "tags", "recents"]
        // Initial bottom: ["clean", "trash"]
        assert_eq!(
            cfg.effective_top_order(),
            [
                "custom:favorites",
                "bookmarks",
                "devices",
                "cloud",
                "network",
                "connect_server",
                "tags",
                "recents"
            ]
        );
        assert_eq!(cfg.effective_bottom_order(), ["clean", "trash"]);

        // Hiding and showing connect_server toggles show_connect_server.
        assert!(cfg.set_hidden(CONNECT_SERVER_SECTION_ID, true));
        assert!(cfg.is_hidden(CONNECT_SERVER_SECTION_ID));
        assert!(!cfg.show_connect_server);
        assert!(cfg.set_hidden(CONNECT_SERVER_SECTION_ID, false));
        assert!(!cfg.is_hidden(CONNECT_SERVER_SECTION_ID));
        assert!(cfg.show_connect_server);

        // Reorder within top: drop devices onto index 0.
        assert!(cfg.reorder_or_move_to_zone(DEVICES_SECTION_ID, false, Some(0)));
        assert_eq!(
            cfg.effective_top_order(),
            [
                "devices",
                "custom:favorites",
                "bookmarks",
                "cloud",
                "network",
                "connect_server",
                "tags",
                "recents"
            ]
        );
        // Dropping onto same index is a no-op.
        assert!(!cfg.reorder_or_move_to_zone(DEVICES_SECTION_ID, false, Some(0)));

        // Reorder within top: drop devices onto index 2.
        assert!(cfg.reorder_or_move_to_zone(DEVICES_SECTION_ID, false, Some(2)));
        assert_eq!(
            cfg.effective_top_order(),
            [
                "custom:favorites",
                "bookmarks",
                "devices",
                "cloud",
                "network",
                "connect_server",
                "tags",
                "recents"
            ]
        );

        // Move from top to bottom at a specific index (before trash -> index 1).
        assert!(cfg.reorder_or_move_to_zone(TAGS_SECTION_ID, true, Some(1)));
        assert_eq!(cfg.effective_bottom_order(), ["clean", "tags", "trash"]);
        assert!(!cfg.effective_top_order().contains(&TAGS_SECTION_ID.into()));

        // Move from top to bottom at end (None).
        assert!(cfg.reorder_or_move_to_zone(RECENTS_SECTION_ID, true, None));
        assert_eq!(
            cfg.effective_bottom_order(),
            ["clean", "tags", "trash", "recents"]
        );

        // Reorder within bottom: drop recents onto index 0.
        assert!(cfg.reorder_or_move_to_zone(RECENTS_SECTION_ID, true, Some(0)));
        assert_eq!(
            cfg.effective_bottom_order(),
            ["recents", "clean", "tags", "trash"]
        );

        // Move from bottom back to top at index 1.
        assert!(cfg.reorder_or_move_to_zone(CLEAN_SECTION_ID, false, Some(1)));
        assert_eq!(
            cfg.effective_top_order(),
            [
                "custom:favorites",
                "clean",
                "bookmarks",
                "devices",
                "cloud",
                "network",
                "connect_server"
            ]
        );
        assert_eq!(cfg.effective_bottom_order(), ["recents", "tags", "trash"]);

        // Move from bottom to top end (None).
        assert!(cfg.reorder_or_move_to_zone(TAGS_SECTION_ID, false, None));
        assert_eq!(
            cfg.effective_top_order(),
            [
                "custom:favorites",
                "clean",
                "bookmarks",
                "devices",
                "cloud",
                "network",
                "connect_server",
                "tags"
            ]
        );
        assert_eq!(cfg.effective_bottom_order(), ["recents", "trash"]);
    }
}
