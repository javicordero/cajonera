//! User-defined sidebar folder sections.
//!
//! All pinned folder sections — including the default Favorites section (`id = "favorites"`,
//! seeded with the `star` icon on first launch) — live in `[[sidebar.sections]]` inside
//! `config.toml` and sit above the built-in Devices section. Every section can be renamed,
//! assigned a built-in icon, collapsed, reordered, populated with folders, and deleted
//! directly from the sidebar via drag-and-drop and context menus.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::ToastLevel;
use cajonera_core::config::sidebar::{
    BOOKMARKS_SECTION_ID, CLOUD_SECTION_ID, CUSTOM_SECTION_PREFIX, DEFAULT_BOOKMARKS_ICON,
    DEFAULT_CLOUD_ICON, DEFAULT_DEVICES_ICON, DEFAULT_NETWORK_ICON, DEFAULT_RECENTS_ICON,
    DEFAULT_TAGS_ICON, DEVICES_SECTION_ID, FAVORITES_SECTION_ID, NETWORK_SECTION_ID,
    RECENTS_SECTION_ID, SidebarDensity, SidebarSectionConfig, TAGS_SECTION_ID,
};
use rune::Tx;

use super::{ConfirmCmd, ConfirmDialog, MenuCmd, MenuItemView, MenuView, NameDialog, NameKind};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::views::sidebar::{self, PinnedDragPreview, SidebarGlyph};

/// One built-in icon available for custom sidebar sections.
#[derive(Clone, Copy)]
pub(crate) struct SectionIcon {
    pub id: &'static str,
    pub icon: &'static rune::Icon,
    pub label_key: &'static str,
}

/// Default icon library offered when creating or editing a custom sidebar section.
/// Shared by the section dialog and the sidebar properties window.
pub(crate) const SECTION_ICONS: &[SectionIcon] = &[
    SectionIcon {
        id: "folder",
        icon: &crate::views::icons::FOLDER,
        label_key: "sidebar.icon.folder",
    },
    SectionIcon {
        id: "star",
        icon: &crate::views::icons::STAR,
        label_key: "sidebar.icon.star",
    },
    SectionIcon {
        id: "star-filled",
        icon: &crate::views::icons::STAR_FILLED,
        label_key: "sidebar.icon.star_filled",
    },
    SectionIcon {
        id: "bookmark",
        icon: &crate::views::icons::BOOKMARK,
        label_key: "sidebar.icon.bookmark",
    },
    SectionIcon {
        id: "heart",
        icon: &crate::views::icons::HEART,
        label_key: "sidebar.icon.heart",
    },
    SectionIcon {
        id: "briefcase",
        icon: &crate::views::icons::BRIEFCASE,
        label_key: "sidebar.icon.briefcase",
    },
    SectionIcon {
        id: "code",
        icon: &crate::views::icons::CODE,
        label_key: "sidebar.icon.code",
    },
    SectionIcon {
        id: "terminal",
        icon: &rune_settings::TERMINAL,
        label_key: "sidebar.icon.terminal",
    },
    SectionIcon {
        id: "globe",
        icon: &rune_settings::GLOBE,
        label_key: "sidebar.icon.globe",
    },
    SectionIcon {
        id: "home",
        icon: &crate::views::icons::HOME,
        label_key: "sidebar.icon.home",
    },
    SectionIcon {
        id: "document",
        icon: &crate::views::icons::DOCUMENT,
        label_key: "sidebar.icon.document",
    },
    SectionIcon {
        id: "photo",
        icon: &crate::views::icons::PHOTO,
        label_key: "sidebar.icon.photo",
    },
    SectionIcon {
        id: "video",
        icon: &crate::views::icons::VIDEO,
        label_key: "sidebar.icon.video",
    },
    SectionIcon {
        id: "music",
        icon: &crate::views::icons::MUSIC,
        label_key: "sidebar.icon.music",
    },
    SectionIcon {
        id: "archive",
        icon: &crate::views::icons::ARCHIVE,
        label_key: "sidebar.icon.archive",
    },
    SectionIcon {
        id: "download",
        icon: &crate::views::icons::DOWNLOAD,
        label_key: "sidebar.icon.download",
    },
    SectionIcon {
        id: "cloud",
        icon: &crate::views::icons::CLOUD,
        label_key: "sidebar.icon.cloud",
    },
    SectionIcon {
        id: "tag",
        icon: &crate::views::icons::TAG,
        label_key: "sidebar.icon.tag",
    },
    SectionIcon {
        id: "layers",
        icon: &crate::views::icons::LAYERS,
        label_key: "sidebar.icon.layers",
    },
    SectionIcon {
        id: "wrench",
        icon: &crate::views::icons::WRENCH,
        label_key: "sidebar.icon.wrench",
    },
    SectionIcon {
        id: "sparkles",
        icon: &crate::views::icons::SPARKLES,
        label_key: "sidebar.icon.sparkles",
    },
    SectionIcon {
        id: "box",
        icon: &crate::views::icons::PACKAGE,
        label_key: "sidebar.icon.box",
    },
    SectionIcon {
        id: "drive",
        icon: &crate::views::icons::DRIVE,
        label_key: "sidebar.icon.drive",
    },
    SectionIcon {
        id: "clipboard",
        icon: &crate::views::icons::CLIPBOARD,
        label_key: "sidebar.icon.clipboard",
    },
    SectionIcon {
        id: "clock",
        icon: &crate::views::icons::CLOCK,
        label_key: "sidebar.icon.clock",
    },
];

/// Curated color swatches offered for sidebar sections and sidebar customization.
pub(crate) const COLOR_SWATCHES: &[(&str, &str)] = &[
    ("#6366F1", "sidebar.color.indigo"),
    ("#3B82F6", "sidebar.color.blue"),
    ("#14B8A6", "sidebar.color.teal"),
    ("#10B981", "sidebar.color.emerald"),
    ("#F59E0B", "sidebar.color.amber"),
    ("#F97316", "sidebar.color.orange"),
    ("#F43F5E", "sidebar.color.rose"),
    ("#A855F7", "sidebar.color.purple"),
    ("#64748B", "sidebar.color.slate"),
];

/// Resolve a stored section icon id to its built-in Rune icon, if known.
pub(crate) fn resolve_icon(id: Option<&str>) -> Option<&'static rune::Icon> {
    let id = id?.trim();
    SECTION_ICONS
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.icon)
}

/// View-model section id prefix (`"custom:<raw-id>"`).
pub const CUSTOM_PREFIX: &str = CUSTOM_SECTION_PREFIX;

/// Payload for dragging a folder row out of a custom section.
#[derive(Clone, Debug)]
pub(crate) struct SectionFolderDrag {
    pub section_id: String,
    pub path: PathBuf,
}

/// Payload for dragging any sidebar section header (custom or built-in) to reorder sections.
/// Carries the section's view id (`"custom:favorites"`, `"bookmarks"`, `"devices"`, etc.).
#[derive(Clone, Debug)]
pub(crate) struct SectionDrag(pub String);

/// Whether a sidebar view section id belongs to a user-defined section.
pub(crate) fn is_custom_id(view_id: &str) -> bool {
    view_id.starts_with(CUSTOM_PREFIX)
}

/// Strip the `"custom:"` prefix from a sidebar view section id.
pub(crate) fn raw_id(view_id: &str) -> Option<&str> {
    view_id.strip_prefix(CUSTOM_PREFIX)
}

/// Build the sidebar view section id for a raw config section id.
pub(crate) fn view_id(raw: &str) -> String {
    format!("{CUSTOM_PREFIX}{raw}")
}

/// Snapshot of the configured custom sections.
pub(crate) fn sections_of(s: &AppState) -> Vec<SidebarSectionConfig> {
    s.config
        .as_ref()
        .map_or_else(Vec::new, |file| file.config().sidebar.sections().to_vec())
}

/// Folder paths currently pinned in custom section `raw`.
pub(crate) fn section_paths(s: &AppState, raw: &str) -> Vec<PathBuf> {
    s.config
        .as_ref()
        .and_then(|file| file.config().sidebar.section(raw))
        .map_or_else(Vec::new, |sec| sec.paths.clone())
}

/// Whether `path` is pinned inside custom section `raw`.
pub(crate) fn contains_path(s: &AppState, raw: &str, path: &Path) -> bool {
    s.config
        .as_ref()
        .is_some_and(|file| file.config().sidebar.contains_path(raw, path))
}

/// Whether `path` is pinned in any sidebar custom section.
pub(crate) fn is_folder_pinned(s: &AppState, path: &Path) -> bool {
    s.config.as_ref().is_some_and(|file| {
        file.config()
            .sidebar
            .sections()
            .iter()
            .any(|sec| sec.contains(path))
    })
}

/// Display name of custom section `raw`.
pub(crate) fn section_name(s: &AppState, raw: &str) -> Option<String> {
    s.config
        .as_ref()
        .and_then(|file| file.config().sidebar.section(raw))
        .map(|sec| sec.name.clone())
}

/// Optional icon id of custom section `raw`.
pub(crate) fn section_icon(s: &AppState, raw: &str) -> Option<String> {
    s.config
        .as_ref()
        .and_then(|file| file.config().sidebar.section(raw))
        .and_then(|sec| sec.icon.clone())
}

/// Optional color hex of custom section `raw`.
pub(crate) fn section_color(s: &AppState, view_id: &str) -> Option<String> {
    s.config
        .as_ref()
        .and_then(|file| file.config().sidebar.section_color(view_id))
        .map(str::to_owned)
}

/// Resolved icon id for any section (custom or built-in, with built-in defaults).
pub(crate) fn resolved_view_icon(s: &AppState, view_id: &str) -> Option<String> {
    if let Some(file) = s.config.as_ref() {
        return file.config().sidebar.resolved_icon(view_id);
    }
    match view_id {
        BOOKMARKS_SECTION_ID => Some(DEFAULT_BOOKMARKS_ICON.to_owned()),
        DEVICES_SECTION_ID => Some(DEFAULT_DEVICES_ICON.to_owned()),
        CLOUD_SECTION_ID => Some(DEFAULT_CLOUD_ICON.to_owned()),
        NETWORK_SECTION_ID => Some(DEFAULT_NETWORK_ICON.to_owned()),
        TAGS_SECTION_ID => Some(DEFAULT_TAGS_ICON.to_owned()),
        RECENTS_SECTION_ID => Some(DEFAULT_RECENTS_ICON.to_owned()),
        _ => None,
    }
}

/// Whether a section (custom or built-in) is currently hidden.
pub(crate) fn is_view_hidden(s: &AppState, view_id: &str) -> bool {
    s.config
        .as_ref()
        .is_some_and(|file| file.config().sidebar.is_hidden(view_id))
}

/// Whether a section (custom or built-in) is currently collapsed.
pub(crate) fn is_view_collapsed(s: &AppState, view_id: &str) -> bool {
    s.config
        .as_ref()
        .is_some_and(|file| file.config().sidebar.is_collapsed(view_id))
}

/// Create a new custom section with `name` and no icon, saving atomically.
#[cfg(test)]
pub(crate) fn create_section(s: &mut AppState, name: &str) -> Option<String> {
    create_section_with_icon(s, name, None)
}

/// Create a new custom section with `name`, optional icon id, and optional hex color, saving atomically.
pub(crate) fn create_section_with_style(
    s: &mut AppState,
    name: &str,
    icon: Option<&str>,
    color: Option<&str>,
) -> Option<String> {
    let file = s.config.as_mut()?;
    let previous = file.config().sidebar.clone();
    let id = file
        .config_mut()
        .sidebar
        .add_section_with_icon(name, icon)?;
    if color.is_some() {
        let vid = view_id(&id);
        file.config_mut().sidebar.set_section_color(&vid, color);
    }
    match file.save() {
        Ok(()) => {
            rebuild_sections(s);
            Some(id)
        }
        Err(error) => {
            file.config_mut().sidebar = previous;
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
            None
        }
    }
}

/// Create a new custom section with `name` and an optional icon id, saving atomically.
#[cfg(test)]
pub(crate) fn create_section_with_icon(
    s: &mut AppState,
    name: &str,
    icon: Option<&str>,
) -> Option<String> {
    create_section_with_style(s, name, icon, None)
}

/// Rename custom section `raw` to `name` and save atomically.
#[cfg(test)]
pub(crate) fn rename_section(s: &mut AppState, raw: &str, name: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.rename_section(raw, name) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Update custom section `raw`'s name and optional icon id atomically.
#[cfg(test)]
pub(crate) fn update_section(s: &mut AppState, raw: &str, name: &str, icon: Option<&str>) -> bool {
    let color = section_color(s, &view_id(raw));
    update_section_with_color(s, raw, name, icon, color.as_deref())
}

/// Update custom section `raw`'s name, optional icon id, and optional hex color atomically.
pub(crate) fn update_section_with_color(
    s: &mut AppState,
    raw: &str,
    name: &str,
    icon: Option<&str>,
    color: Option<&str>,
) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().sidebar.clone();
    let vid = view_id(raw);
    let mut changed = file.config_mut().sidebar.update_section(raw, name, icon);
    changed |= file.config_mut().sidebar.set_section_color(&vid, color);
    if !changed {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Delete custom section `raw` (never touches folders on disk).
pub(crate) fn delete_section(s: &mut AppState, raw: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.remove_section(raw) {
        return false;
    }
    let deleted = save_sidebar_or_rollback(s, previous);
    if deleted && let Some(key) = super::icon_overrides::section_icon_key(&view_id(raw)) {
        super::icon_overrides::reset_icon(s, &key);
    }
    deleted
}

/// Move custom section `raw` by `delta` (`-1` up, `+1` down).
#[cfg(test)]
pub(crate) fn move_section_by(s: &mut AppState, raw: &str, delta: isize) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let Some(index) = file
        .config()
        .sidebar
        .sections()
        .iter()
        .position(|sec| sec.id == raw)
    else {
        return false;
    };
    let target = (index as isize + delta)
        .max(0)
        .min(file.config().sidebar.sections().len().saturating_sub(1) as isize)
        as usize;
    if target == index {
        return false;
    }
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.move_section(raw, target) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Move any section (custom or built-in) by `delta` (`-1` up, `+1` down) in the unified order.
#[cfg(test)]
pub(crate) fn move_view_section_by(s: &mut AppState, target_view_id: &str, delta: isize) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file
        .config_mut()
        .sidebar
        .move_view_section(target_view_id, delta)
    {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Show or hide any section (custom or built-in) and persist atomically.
pub(crate) fn set_view_hidden(s: &mut AppState, target_view_id: &str, hidden: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_hidden(target_view_id, hidden) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Persist the collapsed state of any section (custom or built-in).
pub(crate) fn set_view_collapsed(s: &mut AppState, target_view_id: &str, collapsed: bool) {
    let Some(file) = s.config.as_mut() else {
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file
        .config_mut()
        .sidebar
        .set_view_collapsed(target_view_id, collapsed)
    {
        return;
    }
    if let Err(error) = file.save() {
        file.config_mut().sidebar = previous;
        let message = error.to_string();
        s.push_toast(ToastLevel::Error, message);
    }
}

/// Update the icon of any section (custom or built-in) and save atomically.
pub(crate) fn set_view_icon(s: &mut AppState, target_view_id: &str, icon: Option<&str>) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file
        .config_mut()
        .sidebar
        .set_view_icon(target_view_id, icon)
    {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Update the header color of any section (custom or built-in) and save atomically.
pub(crate) fn set_section_color(
    s: &mut AppState,
    target_view_id: &str,
    color: Option<&str>,
) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file
        .config_mut()
        .sidebar
        .set_section_color(target_view_id, color)
    {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Update the sidebar background tint color and save atomically.
pub(crate) fn set_background_color(s: &mut AppState, color: Option<&str>) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_background_color(color) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Update the default sidebar header accent/icon color and save atomically.
pub(crate) fn set_accent_color(s: &mut AppState, color: Option<&str>) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_accent_color(color) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Restore sidebar visibility, default icons, colors, and order (preserving custom sections).
pub(crate) fn reset_sidebar_defaults(s: &mut AppState) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    let mut changed = file.config_mut().sidebar.reset_appearance_defaults();
    let builtin_ids = [
        view_id(FAVORITES_SECTION_ID),
        BOOKMARKS_SECTION_ID.to_owned(),
        DEVICES_SECTION_ID.to_owned(),
        NETWORK_SECTION_ID.to_owned(),
        TAGS_SECTION_ID.to_owned(),
        RECENTS_SECTION_ID.to_owned(),
    ];
    let saved = if changed {
        save_sidebar_or_rollback(s, previous)
    } else {
        true
    };
    if saved {
        for vid in &builtin_ids {
            if let Some(key) = super::icon_overrides::section_icon_key(vid) {
                changed |= super::icon_overrides::reset_icon(s, &key);
            }
        }
    }
    saved && changed
}

/// Set or clear a custom display alias for a pinned folder path.
/// Clears the alias when `alias` is blank or matches the folder's default name.
pub(crate) fn set_alias(s: &mut AppState, path: &Path, alias: Option<&str>) -> bool {
    let default_name = s.default_folder_label(path);
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let cleaned = alias
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != default_name);
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_alias(path, cleaned) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Set the sidebar density / display mode and save atomically.
pub(crate) fn set_density(s: &mut AppState, density: SidebarDensity) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_density(density) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Toggle hairline dividers between sidebar sections and save atomically.
pub(crate) fn set_show_dividers(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_show_dividers(show) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Toggle revealing hidden devices in the sidebar and save atomically.
pub(crate) fn set_show_hidden_devices(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_show_hidden_devices(show) {
        return false;
    }
    if save_sidebar_or_rollback(s, previous) {
        let volumes = s.volumes.clone();
        crate::poll::apply_volumes(s, &volumes);
        true
    } else {
        false
    }
}

/// Toggle visibility of the bottom Free Up Space (Clean) item and save atomically.
#[allow(dead_code)]
pub(crate) fn set_show_clean(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if file.config().sidebar.show_clean == show {
        return false;
    }
    file.config_mut().sidebar.show_clean = show;
    save_sidebar_or_rollback(s, previous)
}

/// Toggle visibility of the bottom Trash item and save atomically.
#[allow(dead_code)]
pub(crate) fn set_show_trash(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if file.config().sidebar.show_trash == show {
        return false;
    }
    file.config_mut().sidebar.show_trash = show;
    save_sidebar_or_rollback(s, previous)
}

/// Toggle visibility of the bottom disk capacity bar and save atomically.
pub(crate) fn set_show_capacity(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if file.config().sidebar.show_capacity == show {
        return false;
    }
    file.config_mut().sidebar.show_capacity = show;
    save_sidebar_or_rollback(s, previous)
}

/// Toggle visibility of mini capacity bars inside device rows and save atomically.
pub(crate) fn set_show_device_bars(s: &mut AppState, show: bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if file.config().sidebar.show_device_bars == show {
        return false;
    }
    file.config_mut().sidebar.show_device_bars = show;
    save_sidebar_or_rollback(s, previous)
}

/// Hide a specific device (by icon key / UUID / mount point) and save atomically.
pub(crate) fn hide_device(s: &mut AppState, key: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.hide_device(key) {
        return false;
    }
    if save_sidebar_or_rollback(s, previous) {
        let volumes = s.volumes.clone();
        crate::poll::apply_volumes(s, &volumes);
        true
    } else {
        false
    }
}

/// Unhide a specific device (by icon key / UUID / mount point) and save atomically.
pub(crate) fn unhide_device(s: &mut AppState, key: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.unhide_device(key) {
        return false;
    }
    if save_sidebar_or_rollback(s, previous) {
        let volumes = s.volumes.clone();
        crate::poll::apply_volumes(s, &volumes);
        true
    } else {
        false
    }
}

/// Pin every folder in `paths` into custom section `raw` (external OS drop).
pub(crate) fn add_folders(s: &mut AppState, raw: &str, paths: &[PathBuf]) {
    // Do not probe a network target merely to validate an external drop.
    let local_paths: Vec<_> = paths
        .iter()
        .filter(|path| {
            !s.volumes
                .iter()
                .any(|volume| cajonera_core::mounts::network::contains_path(volume, path))
        })
        .collect();
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let previous = file.config().sidebar.clone();
    let mut changed = false;
    for path in local_paths.into_iter().filter(|path| path.is_dir()) {
        changed |= file.config_mut().sidebar.add_path(raw, path);
    }
    if !changed {
        return;
    }
    file.config_mut()
        .sidebar
        .set_view_collapsed(&view_id(raw), false);
    save_sidebar_or_rollback(s, previous);
}

/// Unpin `path` from custom section `raw`.
pub(crate) fn remove_folder(s: &mut AppState, raw: &str, path: &Path) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.remove_path(raw, path) {
        return;
    }
    save_sidebar_or_rollback(s, previous);
}

/// Pin or unpin `path` in custom section `raw`.
pub(crate) fn toggle_folder(s: &mut AppState, raw: &str, path: &Path) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.toggle_path(raw, path) {
        return;
    }
    save_sidebar_or_rollback(s, previous);
}

/// Seed the default Favorites section (with the `star` icon) on first launch,
/// save atomically when initialized, and rebuild the sidebar view.
pub(crate) fn ensure_defaults_and_rebuild(s: &mut AppState) {
    if let Some(file) = s.config.as_mut() {
        let previous = file.config().sidebar.clone();
        if file
            .config_mut()
            .sidebar
            .ensure_default_sections(&t("nav.sidebar.favorites"))
            && let Err(error) = file.save()
        {
            file.config_mut().sidebar = previous;
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    }
    rebuild_sections(s);
}

/// Persist the live folder reorder / cross-section move preview atomically.
pub(crate) fn persist_folder_preview(s: &mut AppState) {
    let Some(preview) = s.shell.sidebar.pinned_drag_preview.take() else {
        return;
    };
    s.shell.sidebar.drop_hover_section = None;
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let prev_sidebar = file.config().sidebar.clone();
    let mut changed = false;

    // Remove moving folders from the source section when moving across sections.
    if let Some(source) = &preview.source_section
        && source != &preview.target_section
        && let Some(raw) = raw_id(source)
    {
        for id in &preview.moving_ids {
            changed |= file
                .config_mut()
                .sidebar
                .remove_path(raw, &PathBuf::from(id));
        }
    }

    // Apply the new order to the target section.
    if let Some(raw) = raw_id(&preview.target_section) {
        let target_paths: Vec<PathBuf> = preview
            .target_order
            .into_iter()
            .map(PathBuf::from)
            .collect();
        changed |= file.config_mut().sidebar.set_paths(raw, target_paths);
    }

    if !changed {
        return;
    }
    // What was just dropped has to be on screen, also in a section that was collapsed.
    file.config_mut()
        .sidebar
        .set_view_collapsed(&preview.target_section, false);
    save_sidebar_or_rollback(s, prev_sidebar);
}

/// Title of the section where the dragged folders would be pinned.
pub(crate) fn drop_section_title(s: &AppState) -> Option<&str> {
    let target = &s.shell.sidebar.pinned_drag_preview.as_ref()?.target_section;
    let sections = &s.shell.sidebar.sections;
    let section = sections.iter().find(|sec| sec.id == *target)?;
    Some(&section.title)
}

/// Time a drag must rest on a collapsed section before it opens. The same as for a tab:
/// the rows below move, and crossing the sidebar must not do it.
const SECTION_DELAY: Duration = crate::files_drag::TAB_DELAY;

/// Rune can poll between the release and the drop, which still needs the rows.
const SPRING_CLOSE_DELAY: Duration = Duration::from_millis(50);

/// A drag that ends over another window tells this one nothing.
const SPRING_CHECK: Duration = Duration::from_millis(250);

/// A drag that the section takes is over it (`over`) or has left it.
pub(crate) fn spring_hover(s: &mut AppState, view_id: &str, over: bool, tx: &mut Tx) {
    let sidebar = &mut s.shell.sidebar;
    let pending = &mut sidebar.section_spring.pending;
    let waiting = pending.as_ref().is_some_and(|(id, _)| id == view_id);
    if !over {
        if waiting {
            *pending = None;
        }
        return;
    }
    let collapsed = sidebar
        .sections
        .iter()
        .any(|sec| sec.id == view_id && sec.collapsed);
    if collapsed && !waiting {
        *pending = Some((view_id.to_owned(), Instant::now() + SECTION_DELAY));
        tx.wake_after(SECTION_DELAY);
    }
}

/// Opens the section a drag rests on, and collapses the opened ones after the drag.
/// Only the view changes: the saved state stays collapsed unless a folder is pinned.
pub(crate) fn poll_spring(s: &mut AppState, tx: &mut Tx) -> bool {
    let sidebar = &mut s.shell.sidebar;
    let spring = &mut sidebar.section_spring;
    if spring.pending.is_none() && spring.opened.is_empty() {
        return false;
    }
    let now = Instant::now();
    if tx.active_app_drag().is_none() && !spring.external {
        spring.pending = None;
        if spring.opened.is_empty() {
            return false;
        }
        let closing = *spring.closing.get_or_insert(now + SPRING_CLOSE_DELAY);
        if now < closing {
            tx.wake_after(closing - now);
            return false;
        }
        spring.closing = None;
        for id in std::mem::take(&mut spring.opened) {
            let collapsed = is_view_collapsed(s, &id);
            let sections = &mut s.shell.sidebar.sections;
            if let Some(sec) = sections.iter_mut().find(|sec| sec.id == id) {
                sec.collapsed = collapsed;
            }
        }
        tx.animated();
        return true;
    }
    spring.closing = None;
    if !spring.opened.is_empty() {
        tx.wake_after(SPRING_CHECK);
    }
    let Some((_, deadline)) = &spring.pending else {
        return false;
    };
    if now < *deadline {
        tx.wake_after(*deadline - now);
        return false;
    }
    let Some((id, _)) = spring.pending.take() else {
        return false;
    };
    let Some(sec) = sidebar.sections.iter_mut().find(|sec| sec.id == id) else {
        return false;
    };
    sec.collapsed = false;
    spring.opened.push(id);
    tx.wake_after(SPRING_CHECK);
    tx.animated();
    true
}

/// Update `pinned_drag_preview` while dragging pinned folders over `target_view_id`.
pub(crate) fn update_folder_preview(
    s: &mut AppState,
    target_view_id: &str,
    source_view_id: Option<String>,
    moving_paths: Vec<PathBuf>,
    slot: usize,
) -> bool {
    let Some(raw) = raw_id(target_view_id) else {
        return false;
    };
    let mut current: Vec<PathBuf> = section_paths(s, raw);

    // Normalize moving paths so deduplication matches core rules without
    // touching the filesystem on drag-hover events.
    let mut normalized_moving = Vec::new();
    for path in moving_paths {
        if source_view_id.is_none() && s.entry_kind(&path).is_some_and(|k| !k.is_dir()) {
            continue;
        }
        let Some(norm) = cajonera_core::config::favorites::normalize_absolute(&path) else {
            continue;
        };
        if !normalized_moving.contains(&norm) {
            normalized_moving.push(norm);
        }
    }
    if normalized_moving.is_empty() {
        return false;
    }

    // The line tracks the original rows. Discount pins above it that
    // will be removed before the dragged block is inserted.
    let slot = slot.min(current.len());
    let index = current[..slot]
        .iter()
        .filter(|p| !normalized_moving.contains(p))
        .count();
    current.retain(|p| !normalized_moving.contains(p));
    current.splice(index..index, normalized_moving.iter().cloned());

    let next = PinnedDragPreview {
        slot,
        source_section: source_view_id,
        target_section: target_view_id.to_owned(),
        moving_ids: normalized_moving
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        target_order: current.iter().map(|p| p.display().to_string()).collect(),
    };
    if s.shell.sidebar.pinned_drag_preview.as_ref() != Some(&next) {
        s.shell.sidebar.pinned_drag_preview = Some(next);
        true
    } else {
        false
    }
}

/// Update `section_order_preview` while dragging any section header over another.
pub(crate) fn update_section_order_preview(
    s: &mut AppState,
    dragging_view_id: &str,
    over_view_id: &str,
) -> bool {
    let mut order: Vec<String> = s
        .shell
        .sidebar
        .section_order_preview
        .clone()
        .unwrap_or_else(|| {
            s.config.as_ref().map_or_else(
                || {
                    s.shell
                        .sidebar
                        .sections
                        .iter()
                        .filter(|sec| sec.id != "trash")
                        .map(|sec| sec.id.clone())
                        .collect()
                },
                |file| file.config().sidebar.effective_order(),
            )
        });
    let (Some(from), Some(to)) = (
        order.iter().position(|id| id == dragging_view_id),
        order.iter().position(|id| id == over_view_id),
    ) else {
        return false;
    };
    if from == to {
        return false;
    }
    let item = order.remove(from);
    order.insert(to, item);
    if s.shell.sidebar.section_order_preview.as_ref() != Some(&order) {
        s.shell.sidebar.section_order_preview = Some(order);
        true
    } else {
        false
    }
}

/// Persist the live unified section order preview atomically.
pub(crate) fn persist_section_order_preview(s: &mut AppState) {
    let Some(order) = s.shell.sidebar.section_order_preview.take() else {
        return;
    };
    let Some(file) = s.config.as_mut() else {
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_order(order) {
        return;
    }
    save_sidebar_or_rollback(s, previous);
}

fn save_sidebar_or_rollback(
    s: &mut AppState,
    previous: cajonera_core::config::SidebarConfig,
) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    match file.save() {
        Ok(()) => {
            rebuild_sections(s);
            true
        }
        Err(error) => {
            file.config_mut().sidebar = previous;
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
            false
        }
    }
}

/// Sidebar rows for pinned folder `paths`: folder icon, last component as the label
/// and the full absolute path as the tooltip.
#[cfg(test)]
pub(crate) fn folder_rows(paths: &[PathBuf]) -> Vec<sidebar::SidebarRowView> {
    paths
        .iter()
        .map(|path| sidebar::SidebarRowView {
            id: path.display().to_string(),
            label: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            glyph: SidebarGlyph::Folder,
            tooltip: Some(path.display().to_string()),
            ..sidebar::SidebarRowView::default()
        })
        .collect()
}

/// Sidebar rows for pinned folder `paths`, named by [`AppState::folder_label`] while
/// keeping the full absolute path in `tooltip`.
pub(crate) fn folder_rows_with_aliases(
    s: &AppState,
    paths: &[PathBuf],
) -> Vec<sidebar::SidebarRowView> {
    paths
        .iter()
        .map(|path| sidebar::SidebarRowView {
            id: path.display().to_string(),
            label: s.folder_label(path),
            glyph: SidebarGlyph::Folder,
            tooltip: Some(path.display().to_string()),
            ..sidebar::SidebarRowView::default()
        })
        .collect()
}

/// Rename the pinned and recent folder rows in place after the saved connections change.
pub(crate) fn refresh_folder_labels(s: &mut AppState) {
    let mut sections = std::mem::take(&mut s.shell.sidebar.sections);
    for section in &mut sections {
        if is_custom_id(&section.id) {
            for row in &mut section.rows {
                row.label = s.folder_label(Path::new(&row.id));
            }
        } else if section.id == RECENTS_SECTION_ID {
            for row in &mut section.rows {
                if let Some(path) = row.id.strip_prefix(super::tags::ROW_RECENT_PREFIX) {
                    row.label = s.default_folder_label(Path::new(path));
                }
            }
        }
    }
    s.shell.sidebar.sections = sections;
}

/// Fill each row's custom icon from the loaded overrides (sidebar only).
pub(crate) fn apply_custom_icons(s: &AppState, rows: &mut [sidebar::SidebarRowView]) {
    for row in rows {
        let path = Path::new(&row.id);
        if let Some(key) = super::icon_overrides::favorite_icon_key(path)
            && let Some(pixels) = super::icon_overrides::load_override_pixels(s, &key)
        {
            row.custom_icon = Some(sidebar::RowIcon(pixels));
            row.icon_key = Some(key);
        }
    }
}

/// Apply the configured unified order, display flags, and built-in section styles to `s.shell.sidebar`.
pub(crate) fn apply_section_order(s: &mut AppState) {
    let cfg = s.config.as_ref().map(|file| file.config().sidebar.clone());
    let order = cfg
        .as_ref()
        .map(cajonera_core::config::SidebarConfig::effective_order)
        .unwrap_or_default();
    if let Some(c) = &cfg {
        s.shell.sidebar.background_color = c.background_color.clone();
        s.shell.sidebar.accent_color = c.accent_color.clone();
        s.shell.sidebar.show_clean = c.show_clean;
        s.shell.sidebar.show_trash = c.show_trash;
        s.shell.sidebar.show_connect_server = c.show_connect_server;
        s.shell.sidebar.show_capacity = c.show_capacity;
        s.shell.sidebar.show_device_bars = c.show_device_bars;
        s.shell.sidebar.density = c.density;
        s.shell.sidebar.show_dividers = c.show_dividers;
        s.shell.sidebar.top_order = c.effective_top_order();
        s.shell.sidebar.bottom_order = c.effective_bottom_order();
    } else {
        s.shell.sidebar.background_color = None;
        s.shell.sidebar.accent_color = None;
    }

    let mut sections = std::mem::take(&mut s.shell.sidebar.sections);
    for sec in &mut sections {
        if matches!(
            sec.id.as_str(),
            BOOKMARKS_SECTION_ID
                | DEVICES_SECTION_ID
                | CLOUD_SECTION_ID
                | NETWORK_SECTION_ID
                | TAGS_SECTION_ID
                | RECENTS_SECTION_ID
        ) {
            if let Some(c) = &cfg {
                sec.icon = c.resolved_icon(&sec.id);
                sec.color = c.section_color(&sec.id).map(str::to_owned);
                sec.hidden = c.is_hidden(&sec.id);
                sec.collapsed = c.is_collapsed(&sec.id);
            } else {
                sec.icon = match sec.id.as_str() {
                    BOOKMARKS_SECTION_ID => Some(DEFAULT_BOOKMARKS_ICON.to_owned()),
                    DEVICES_SECTION_ID => Some(DEFAULT_DEVICES_ICON.to_owned()),
                    CLOUD_SECTION_ID => Some(DEFAULT_CLOUD_ICON.to_owned()),
                    NETWORK_SECTION_ID => Some(DEFAULT_NETWORK_ICON.to_owned()),
                    TAGS_SECTION_ID => Some(DEFAULT_TAGS_ICON.to_owned()),
                    RECENTS_SECTION_ID => Some(DEFAULT_RECENTS_ICON.to_owned()),
                    _ => None,
                };
            }
        }
        sec.custom_icon = super::icon_overrides::section_icon_key(&sec.id)
            .and_then(|key| super::icon_overrides::load_override_pixels(s, &key))
            .map(sidebar::RowIcon);
    }
    s.shell.sidebar.sections = sections;

    if order.is_empty() {
        return;
    }
    let existing = std::mem::take(&mut s.shell.sidebar.sections);
    let mut ordered = Vec::with_capacity(existing.len());
    let mut remaining = existing;
    for vid in &order {
        if let Some(pos) = remaining.iter().position(|sec| &sec.id == vid) {
            ordered.push(remaining.remove(pos));
        }
    }
    ordered.extend(remaining);
    s.shell.sidebar.sections = ordered;
}

/// Rebuild all pinned folder sections (including Favorites) and apply unified ordering,
/// built-in icons, visibility, and colors.
pub(crate) fn rebuild_sections(s: &mut AppState) {
    let configured = sections_of(s);
    let mut custom_views: Vec<sidebar::SidebarSectionView> = configured
        .into_iter()
        .map(|sec| {
            let mut rows = folder_rows_with_aliases(s, &sec.paths);
            apply_custom_icons(s, &mut rows);
            sidebar::SidebarSectionView {
                id: view_id(&sec.id),
                title: sec.name,
                icon: sec.icon,
                custom_icon: None,
                color: sec.color,
                hidden: sec.hidden,
                collapsed: sec.collapsed,
                rows,
            }
        })
        .collect();

    let sections = &mut s.shell.sidebar.sections;
    sections.retain(|sec| !is_custom_id(&sec.id) && sec.id != FAVORITES_SECTION_ID);
    let insert_at = sections
        .iter()
        .position(|sec| {
            sec.id == BOOKMARKS_SECTION_ID
                || sec.id == DEVICES_SECTION_ID
                || sec.id == CLOUD_SECTION_ID
                || sec.id == NETWORK_SECTION_ID
        })
        .unwrap_or(sections.len());
    let tail = sections.split_off(insert_at);
    sections.append(&mut custom_views);
    sections.extend(tail);

    apply_section_order(s);
}

/// Open the modal to create a new custom section (with icon, local image & color picker).
pub(crate) fn open_new_section_dialog(s: &mut AppState, tx: &mut Tx) {
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::NewSidebarSection,
        ..NameDialog::default()
    });
    tx.focus_when_shown("name-dialog/field", true);
}

/// Open the modal to edit custom section `raw`'s name, icon, local image, and color.
pub(crate) fn open_rename_section_dialog(s: &mut AppState, raw: String, tx: &mut Tx) {
    let current = section_name(s, &raw).unwrap_or_default();
    let icon = section_icon(s, &raw);
    let vid = view_id(&raw);
    let color = section_color(s, &vid);
    let image_key = super::icon_overrides::section_icon_key(&vid);
    let custom_image_file = image_key
        .as_deref()
        .and_then(|key| super::icon_overrides::override_file_name(s, key));
    let custom_image_preview = custom_image_file
        .as_deref()
        .and_then(|name| super::icon_overrides::load_file_pixels(s, name))
        .map(sidebar::RowIcon);
    let len = current.len();
    let mut edit = rune::TextEdit::new(current);
    edit.set_selection(0, len);
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::RenameSidebarSection(raw),
        text: edit,
        icon,
        color,
        custom_image_file,
        custom_image_preview,
        staged_images: Vec::new(),
        pending_image_token: None,
    });
    tx.focus_when_shown("name-dialog/field", true);
}

/// Open the modal to edit the custom sidebar alias for a pinned folder.
pub(crate) fn open_rename_alias_dialog(s: &mut AppState, path: PathBuf, tx: &mut Tx) {
    let current = s.folder_label(&path);
    let len = current.len();
    let mut edit = rune::TextEdit::new(current);
    edit.set_selection(0, len);
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::RenameSidebarAlias(path),
        text: edit,
        ..NameDialog::default()
    });
    tx.focus_when_shown("name-dialog/field", true);
}

/// Open the unified quick folder editor (alias when pinned, color, badge/icon, and local image).
pub(crate) fn open_edit_folder_dialog(
    s: &mut AppState,
    path: PathBuf,
    edit_alias: bool,
    tx: &mut Tx,
) {
    let current_label = if edit_alias {
        s.folder_label(&path)
    } else {
        s.default_folder_label(&path)
    };
    let len = current_label.len();
    let mut edit = rune::TextEdit::new(current_label);
    if edit_alias {
        edit.set_selection(0, len);
    }
    let color = super::icon_overrides::folder::color_hex(s, &path);
    let badge = super::icon_overrides::folder::badge_id(s, &path);
    let image_key = super::icon_overrides::favorite_icon_key(&path);
    let custom_image_file = image_key
        .as_deref()
        .and_then(|key| super::icon_overrides::override_file_name(s, key));
    let custom_image_preview = custom_image_file
        .as_deref()
        .and_then(|name| super::icon_overrides::load_file_pixels(s, name))
        .map(sidebar::RowIcon);
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::EditFolder { path, edit_alias },
        text: edit,
        icon: badge,
        color,
        custom_image_file,
        custom_image_preview,
        staged_images: Vec::new(),
        pending_image_token: None,
    });
    if edit_alias {
        tx.focus_when_shown("name-dialog/field", true);
    } else {
        tx.focus_when_shown("name-dialog/choose-image", true);
    }
}

/// Move any section or utility up/down within its current zone (top or bottom).
pub(crate) fn move_in_zone(s: &mut AppState, target_view_id: &str, delta: isize) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file
        .config_mut()
        .sidebar
        .move_in_zone(target_view_id, delta)
    {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Dock `target_view_id` into the bottom fixed panel and persist atomically.
pub(crate) fn move_to_bottom(s: &mut AppState, target_view_id: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.move_to_bottom(target_view_id) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Move `target_view_id` from the bottom fixed panel into the top scrollable area.
pub(crate) fn move_to_top(s: &mut AppState, target_view_id: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.move_to_top(target_view_id) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Reorder or move any section or utility across top/bottom zones and persist atomically.
pub(crate) fn reorder_or_move_to_zone(
    s: &mut AppState,
    target_view_id: &str,
    target_bottom: bool,
    target_index: Option<usize>,
) -> bool {
    let Some(file) = s.config.as_mut() else {
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.reorder_or_move_to_zone(
        target_view_id,
        target_bottom,
        target_index,
    ) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Sync the Sidebar Properties hex input fields from the current sidebar config.
pub(crate) fn sync_properties_hex_fields(s: &mut AppState) {
    let cfg = s
        .config
        .as_ref()
        .map(|file| file.config().sidebar.clone())
        .unwrap_or_default();
    if let Some(dialog) = s.shell.overlays.sidebar_properties.as_mut() {
        let sel = dialog
            .selected_section
            .as_deref()
            .and_then(|vid| cfg.section_color(vid))
            .unwrap_or_default();
        dialog.section_hex = rune::TextEdit::new(sel.to_owned());
        dialog.bg_hex = rune::TextEdit::new(cfg.background_color.clone().unwrap_or_default());
        dialog.accent_hex = rune::TextEdit::new(cfg.accent_color.clone().unwrap_or_default());
    }
}

/// Open the Sidebar Properties window (native resizable window, like Settings),
/// optionally pre-selecting a section to customize.
pub(crate) fn open_sidebar_properties(
    s: &mut AppState,
    selected_section: Option<String>,
    tx: &mut Tx,
) {
    let tab = if selected_section.is_some() {
        super::SidebarPropertiesTab::Colors
    } else {
        super::SidebarPropertiesTab::Sections
    };
    let cfg = s
        .config
        .as_ref()
        .map(|file| file.config().sidebar.clone())
        .unwrap_or_default();
    let effective_sel = selected_section.or_else(|| cfg.effective_order().into_iter().next());
    let sec_hex = effective_sel
        .as_deref()
        .and_then(|vid| cfg.section_color(vid))
        .unwrap_or_default()
        .to_owned();
    s.shell.overlays.sidebar_properties = Some(super::SidebarPropertiesDialog {
        tab,
        selected_section: effective_sel,
        section_hex: rune::TextEdit::new(sec_hex),
        bg_hex: rune::TextEdit::new(cfg.background_color.unwrap_or_default()),
        accent_hex: rune::TextEdit::new(cfg.accent_color.unwrap_or_default()),
        choice: rune_settings::Choice::default(),
        drag_preview: None,
    });
    if s.shell.overlays.sidebar_props_window {
        tx.focus_window("sidebar-properties");
        return;
    }
    s.shell.overlays.sidebar_props_window = true;
    let spec = rune::SharedWindowSpec::new(
        "sidebar-properties",
        t("sidebar.properties_title"),
        rune_settings::WINDOW_SIZE,
        super::sidebar_properties::window_view,
    )
    .min_size((580.0, 420.0))
    .titlebar(rune_settings::integrated_titlebar(
        rune_settings::TITLEBAR_HEIGHT,
    ))
    .on_close(|st: &mut AppState, _| {
        st.shell.overlays.sidebar_props_window = false;
        st.shell.overlays.sidebar_properties = None;
        st.sidebar_props_window = None;
    });
    s.sidebar_props_window = Some(tx.open_shared_window(spec));
}

/// Context menu for a sidebar utility row (`clean` / `trash`).
pub(crate) fn open_utility_menu(
    s: &mut AppState,
    target_view_id: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let is_bottom = s
        .config
        .as_ref()
        .is_none_or(|f| f.config().sidebar.is_bottom_docked(&target_view_id));
    let dock_item = if is_bottom {
        MenuItemView::new("section-move-top", t("sidebar.move_to_top"))
            .action(MenuCmd::MoveSectionToTop)
            .arg(target_view_id.clone())
    } else {
        MenuItemView::new("section-move-bottom", t("sidebar.move_to_bottom"))
            .action(MenuCmd::MoveSectionToBottom)
            .arg(target_view_id.clone())
    };
    let items = vec![
        dock_item,
        MenuItemView::new("section-move-up", t("sidebar.move_up"))
            .action(MenuCmd::MoveSidebarSectionUp)
            .arg(target_view_id.clone()),
        MenuItemView::new("section-move-down", t("sidebar.move_down"))
            .action(MenuCmd::MoveSidebarSectionDown)
            .arg(target_view_id.clone()),
        MenuItemView::new("section-hide", t("sidebar.hide_section"))
            .action(MenuCmd::HideSidebarSection)
            .arg(target_view_id),
        MenuItemView::separator(),
        MenuItemView::new("sidebar-properties", t("sidebar.properties_menu"))
            .action(MenuCmd::SidebarProperties),
    ];
    let first = items[0].key.clone();
    tx.focus_when_shown(format!("menu/{first}"), true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

/// Context menu for the bottom disk capacity bar.
pub(crate) fn open_capacity_menu(
    s: &mut AppState,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let items = vec![
        MenuItemView::new("capacity-hide", t("sidebar.hide_capacity"))
            .action(MenuCmd::HideCapacityBar),
        MenuItemView::separator(),
        MenuItemView::new("sidebar-properties", t("sidebar.properties_menu"))
            .action(MenuCmd::SidebarProperties),
    ];
    tx.focus_when_shown("menu/capacity-hide", true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

/// Open the confirmation modal before deleting a custom section.
pub(crate) fn request_delete_section(s: &mut AppState, raw: &str) {
    let Some(name) = section_name(s, raw) else {
        return;
    };
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t_args("sidebar.delete_section_title", &[("name", name)]),
        message: t("sidebar.delete_section_message"),
        confirm: t("sidebar.delete_section"),
        action: ConfirmCmd::DeleteSidebarSection,
        targets: Vec::new(),
        arg: Some(raw.to_owned()),
        admin_request: None,
    });
}

/// Context menu for the empty area of the sidebar.
pub(crate) fn open_new_section_menu(
    s: &mut AppState,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let menu = MenuView {
        title: None,
        items: vec![
            MenuItemView::new("new-sidebar-section", t("sidebar.new_section"))
                .action(MenuCmd::NewSidebarSection),
            MenuItemView::separator(),
            MenuItemView::new("sidebar-properties", t("sidebar.properties_menu"))
                .action(MenuCmd::SidebarProperties),
        ],
    };
    tx.focus_when_shown("menu/new-sidebar-section", true);
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Context menu for any sidebar section header (custom or built-in).
pub(crate) fn open_section_header_menu(
    s: &mut AppState,
    target_view_id: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let visible_ids: Vec<&str> = s
        .shell
        .sidebar
        .sections
        .iter()
        .filter(|sec| sec.id != "trash" && !sec.hidden)
        .map(|sec| sec.id.as_str())
        .collect();
    let pos = visible_ids.iter().position(|id| *id == target_view_id);
    let can_up = pos.is_some_and(|i| i > 0);
    let can_down = pos.is_some_and(|i| i + 1 < visible_ids.len());

    let mut move_up = MenuItemView::new("section-move-up", t("sidebar.move_up"))
        .action(MenuCmd::MoveSidebarSectionUp)
        .arg(target_view_id.clone());
    move_up.enabled = can_up;
    let mut move_down = MenuItemView::new("section-move-down", t("sidebar.move_down"))
        .action(MenuCmd::MoveSidebarSectionDown)
        .arg(target_view_id.clone());
    move_down.enabled = can_down;

    let hide = MenuItemView::new("section-hide", t("sidebar.hide_section"))
        .action(MenuCmd::HideSidebarSection)
        .arg(target_view_id.clone());

    let mut items = Vec::new();
    let is_favorites = raw_id(&target_view_id) == Some(FAVORITES_SECTION_ID);
    let is_bookmarks = target_view_id == "bookmarks";
    if is_bookmarks {
        items.push(
            MenuItemView::new("add-bookmark", t("bookmarks.add")).action(MenuCmd::AddBookmark),
        );
        items.push(
            MenuItemView::new("new-bookmark-collection", t("bookmarks.new_collection"))
                .action(MenuCmd::NewBookmarkCollection),
        );
        items.push(MenuItemView::separator());
    }
    if target_view_id == TAGS_SECTION_ID {
        items.push(MenuItemView::new("manage-tags", t("tags.manage")).action(MenuCmd::ManageTags));
        items.push(MenuItemView::separator());
    }
    if let Some(raw) = raw_id(&target_view_id)
        && !is_favorites
    {
        items.push(
            MenuItemView::new("section-rename", t("sidebar.edit_section"))
                .action(MenuCmd::RenameSidebarSection)
                .arg(raw.to_owned()),
        );
    } else {
        items.push(
            MenuItemView::new("section-customize", t("sidebar.customize_section"))
                .action(MenuCmd::SidebarProperties)
                .arg(target_view_id.clone()),
        );
    }
    let is_bottom = s
        .config
        .as_ref()
        .is_some_and(|f| f.config().sidebar.is_bottom_docked(&target_view_id));
    let dock_item = if is_bottom {
        MenuItemView::new("section-move-top", t("sidebar.move_to_top"))
            .action(MenuCmd::MoveSectionToTop)
            .arg(target_view_id.clone())
    } else {
        MenuItemView::new("section-move-bottom", t("sidebar.move_to_bottom"))
            .action(MenuCmd::MoveSectionToBottom)
            .arg(target_view_id.clone())
    };
    items.extend([
        MenuItemView::separator(),
        move_up,
        move_down,
        dock_item,
        hide,
        MenuItemView::separator(),
        MenuItemView::new("new-sidebar-section", t("sidebar.new_section"))
            .action(MenuCmd::NewSidebarSection),
        MenuItemView::new("sidebar-properties", t("sidebar.properties_menu"))
            .action(MenuCmd::SidebarProperties),
    ]);
    if let Some(raw) = raw_id(&target_view_id)
        && !is_favorites
    {
        let mut delete = MenuItemView::new("section-delete", t("sidebar.delete_section"))
            .action(MenuCmd::DeleteSidebarSection)
            .arg(raw.to_owned());
        delete.danger = true;
        items.push(MenuItemView::separator());
        items.push(delete);
    }

    let menu = MenuView { title: None, items };
    let _ = tx;
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Context menu for a folder row inside a custom section.
pub(crate) fn open_section_row_menu(
    s: &mut AppState,
    raw: String,
    path: PathBuf,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let name = section_name(s, &raw).unwrap_or_default();
    let icon_key = super::icon_overrides::favorite_icon_key(&path);
    let has_icon = icon_key
        .as_ref()
        .is_some_and(|key| super::icon_overrides::has_override(s, key));
    let mut items = vec![
        MenuItemView::new("open", t("ops.open"))
            .action(MenuCmd::OpenTarget)
            .target(path.clone()),
        MenuItemView::new("open-tab", t("ops.open_new_tab"))
            .action(MenuCmd::OpenTargetInNewTab)
            .target(path.clone()),
        MenuItemView::separator(),
        MenuItemView::new("edit-folder", t("sidebar.edit_folder"))
            .action(MenuCmd::EditFolder)
            .target(path.clone())
            .arg("alias"),
        MenuItemView::new("customize-folder", t("ops.customize_folder"))
            .action(MenuCmd::CustomizeFolder)
            .target(path.clone()),
        MenuItemView::new("change-icon", t("ops.change_icon"))
            .action(MenuCmd::ChangeIcon)
            .target(path.clone()),
    ];
    if has_icon {
        items.push(
            MenuItemView::new("reset-icon", t("ops.reset_icon"))
                .action(MenuCmd::ResetIcon)
                .target(path.clone()),
        );
    }
    let pinned = super::home::all_pinned(s, std::slice::from_ref(&path));
    items.push(super::home::pin_entry(pinned).target(path.clone()));
    items.extend([
        MenuItemView::separator(),
        MenuItemView::new("rename-alias", t("sidebar.rename_alias"))
            .action(MenuCmd::RenameSidebarAlias)
            .target(path.clone()),
        MenuItemView::new(
            "remove-section-folder",
            t_args("sidebar.remove_from_section", &[("name", name)]),
        )
        .action(MenuCmd::RemoveSectionFolder)
        .target(path.clone())
        .arg(raw),
        MenuItemView::new("properties", t("ops.properties"))
            .action(MenuCmd::Properties)
            .target(path),
    ]);
    let menu = MenuView { title: None, items };
    tx.focus_when_shown("menu/open", true);
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Ensure a row's glyph matches its kind when building sample/preview rows.
#[allow(dead_code)]
fn _folder_glyph() -> SidebarGlyph {
    SidebarGlyph::Folder
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::config::ConfigFile;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "cajonera-sidebar-sections-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn state_with_config(root: &Path) -> AppState {
        let mut s = AppState {
            config: Some(ConfigFile::load(root.join("config.toml"))),
            ..AppState::default()
        };
        s.shell.sidebar.sections.push(sidebar::SidebarSectionView {
            id: "devices".into(),
            title: "Devices".into(),
            icon: Some(DEFAULT_DEVICES_ICON.into()),
            ..sidebar::SidebarSectionView::default()
        });
        ensure_defaults_and_rebuild(&mut s);
        s
    }

    #[test]
    fn custom_sections_sit_above_devices_and_favorites_behaves_like_one() {
        let root = temp_root("order");
        let mut s = state_with_config(&root);
        let work = create_section(&mut s, "Work").unwrap();
        let clients = create_section(&mut s, "Clients").unwrap();

        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["custom:favorites", "custom:s1", "custom:s2", "devices"]
        );
        assert_eq!(
            section_icon(&s, FAVORITES_SECTION_ID).as_deref(),
            Some("star")
        );

        // Favorites itself can move down, be renamed, and be deleted.
        assert!(move_section_by(&mut s, FAVORITES_SECTION_ID, 1));
        assert!(move_section_by(&mut s, &clients, -1));
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["custom:s1", "custom:s2", "custom:favorites", "devices"]
        );

        assert!(rename_section(&mut s, &work, "Projects"));
        assert_eq!(section_name(&s, &work).as_deref(), Some("Projects"));

        assert!(delete_section(&mut s, FAVORITES_SECTION_ID));
        assert!(delete_section(&mut s, &work));
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(ids, ["custom:s2", "devices"]);

        // Re-running default initialization must not bring Favorites back.
        ensure_defaults_and_rebuild(&mut s);
        assert!(section_name(&s, FAVORITES_SECTION_ID).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_section_drag_moves_folder_from_favorites_to_custom_atomically() {
        let root = temp_root("cross");
        let dir = root.join("alpha");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        add_folders(&mut s, FAVORITES_SECTION_ID, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        let fav_view = view_id(FAVORITES_SECTION_ID);
        let target_view = view_id(&work);

        assert!(update_folder_preview(
            &mut s,
            &target_view,
            Some(fav_view),
            vec![dir.clone()],
            0,
        ));
        persist_folder_preview(&mut s);

        assert!(!contains_path(&s, FAVORITES_SECTION_ID, &dir));
        assert!(contains_path(&s, &work, &dir));

        let reloaded = ConfigFile::load(root.join("config.toml"));
        assert!(
            reloaded
                .config()
                .sidebar
                .section(FAVORITES_SECTION_ID)
                .unwrap()
                .paths
                .is_empty()
        );
        assert_eq!(
            reloaded.config().sidebar.section(&work).unwrap().paths,
            [cajonera_core::config::favorites::normalize_absolute(&dir).unwrap()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sidebar_line_accounts_for_source_above_destination() {
        let root = temp_root("marker");
        let paths = ["a", "b", "c"].map(|name| root.join(name));
        for path in &paths {
            fs::create_dir_all(path).unwrap();
        }
        let mut s = state_with_config(&root);
        add_folders(&mut s, FAVORITES_SECTION_ID, &paths);
        let id = view_id(FAVORITES_SECTION_ID);
        for slot in [2, 3] {
            assert!(update_folder_preview(
                &mut s,
                &id,
                Some(id.clone()),
                vec![paths[0].clone()],
                slot
            ));
            let preview = s.shell.sidebar.pinned_drag_preview.as_ref().unwrap();
            assert_eq!(preview.slot, slot);
            assert_eq!(
                preview.target_order[slot - 1],
                paths[0].display().to_string()
            );
        }
        persist_folder_preview(&mut s);
        assert_eq!(
            section_paths(&s, FAVORITES_SECTION_ID),
            [paths[1].clone(), paths[2].clone(), paths[0].clone()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_preview_preserves_saved_rows_until_drop() {
        let root = temp_root("preview");
        let dir = root.join("beta");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        add_folders(&mut s, FAVORITES_SECTION_ID, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        let fav_view = view_id(FAVORITES_SECTION_ID);
        let target_view = view_id(&work);

        update_folder_preview(
            &mut s,
            &target_view,
            Some(fav_view.clone()),
            vec![dir.clone()],
            0,
        );
        let fav_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == fav_view)
            .unwrap();
        let work_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == target_view)
            .unwrap();
        assert_eq!(fav_sec.rows.len(), 1);
        assert!(work_sec.rows.is_empty());
        assert_eq!(
            s.shell.sidebar.pinned_drag_preview.as_ref().unwrap().slot,
            0
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pinned_and_recent_shares_show_the_name_of_their_saved_connection() {
        use super::super::{network_connect, tags};
        use cajonera_core::config::Paths;
        use cajonera_core::network::{NetworkTarget, SavedConnection, SavedConnectionsStore};

        fn label(s: &AppState, section: &str) -> String {
            let sections = &s.shell.sidebar.sections;
            let section = sections.iter().find(|sec| sec.id == section).unwrap();
            section.rows[0].label.clone()
        }

        let root = temp_root("share-name");
        let share = PathBuf::from(if cfg!(windows) {
            r"\\192.168.1.10\media"
        } else {
            "/run/user/1000/gvfs/smb-share:server=192.168.1.10,share=media"
        });
        let favorites = view_id(FAVORITES_SECTION_ID);
        let mut s = state_with_config(&root);
        let paths = Paths::with_roots(root.join("config"), root.join("state"), root.join("cache"));
        // Pinned in the config: `add_folders` would look for the share on the network.
        let sidebar = &mut s.config.as_mut().unwrap().config_mut().sidebar;
        assert!(sidebar.add_path(FAVORITES_SECTION_ID, &share));
        rebuild_sections(&mut s);
        s.tags.recents.record(&share);
        tags::rebuild_sections(&mut s);
        let mount_name = label(&s, &favorites);
        assert_ne!(mount_name, "WesternDigital");

        // The connections load after the sidebar: its rows take the name then.
        let store = SavedConnectionsStore::new(paths.network_connections_file());
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        let target = NetworkTarget::parse("smb://192.168.1.10/media").unwrap();
        let name = Some("WesternDigital".to_owned());
        let conn = SavedConnection::from_target(&target, name, None, false);
        store.upsert(conn.clone()).unwrap();
        s.paths = Some(paths);
        crate::poll::apply_volumes(&mut s, &[]);
        assert_eq!(label(&s, &favorites), "WesternDigital");
        assert_eq!(label(&s, RECENTS_SECTION_ID), "WesternDigital");
        rebuild_sections(&mut s);
        assert_eq!(label(&s, &favorites), "WesternDigital");

        // The user's own alias wins; going back to the connection's name clears it.
        assert!(set_alias(&mut s, &share, Some("Backup")));
        assert_eq!(label(&s, &favorites), "Backup");
        assert!(set_alias(&mut s, &share, Some("WesternDigital")));
        let sidebar = &s.config.as_ref().unwrap().config().sidebar;
        assert_eq!(sidebar.alias_for(&share), None);
        assert_eq!(label(&s, &favorites), "WesternDigital");

        // Without the saved connection the folder shows its own name again.
        store.remove(&conn.id).unwrap();
        network_connect::refresh_saved_connections(&mut s);
        assert_eq!(label(&s, &favorites), mount_name);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_folder_in_favorites_and_custom_section_renders_unique_keys() {
        let root = temp_root("keys");
        let dir = root.join("shared");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        add_folders(&mut s, FAVORITES_SECTION_ID, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        add_folders(&mut s, &work, std::slice::from_ref(&dir));

        let fav_key = format!(
            "sidebar/row/{}/{}",
            view_id(FAVORITES_SECTION_ID),
            dir.display()
        );
        let custom_key = format!("sidebar/row/{}/{}", view_id(&work), dir.display());
        let header_key = format!("sidebar/section/{}/header", view_id(&work));

        let mut rt = rune::Runtime::new(
            s,
            |st: &AppState, _cx: &mut rune::Cx<AppState>| {
                crate::views::sidebar::sidebar(
                    st,
                    &st.shell.sidebar,
                    crate::theme::Appearance::Dark,
                )
            },
            (320.0, 600.0),
            rune::Env::new(true, 1.0),
        );
        let _ = rt.frame(0.0);
        assert!(rt.find("sidebar/new-section").is_some());
        assert!(rt.find(&fav_key).is_some());
        assert!(rt.find(&custom_key).is_some());
        assert!(rt.find(&header_key).is_some());

        // Clicking the custom section header collapses and persists it.
        rt.click(&header_key);
        let _ = rt.frame(0.0);
        let reloaded = ConfigFile::load(root.join("config.toml"));
        assert!(reloaded.config().sidebar.section(&work).unwrap().collapsed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn new_section_dialog_centers_input_and_persists_chosen_icon() {
        use std::cell::RefCell;

        thread_local! {
            static CARET: RefCell<Option<[f32; 4]>> = const { RefCell::new(None) };
        }

        fn capturing_view(st: &AppState, cx: &mut rune::Cx<AppState>) -> rune::El {
            CARET.with_borrow_mut(|c| *c = cx.caret("name-dialog/field"));
            let mut root = rune::el()
                .w_full()
                .h_full()
                .child(crate::views::sidebar::sidebar(
                    st,
                    &st.shell.sidebar,
                    crate::theme::Appearance::Dark,
                ));
            if let Some(dialog) = &st.shell.overlays.name_dialog {
                root = root.child(crate::views::shell::overlays::name_dialog_overlay(
                    dialog,
                    crate::theme::Appearance::Dark,
                    st.shell.sidebar.accent_color.as_deref(),
                ));
            }
            root
        }

        std::thread::Builder::new()
            .name("section-dialog-centre".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let root = temp_root("dialog-icon");
                let mut s = state_with_config(&root);
                s.shell.overlays.name_dialog = Some(NameDialog {
                    kind: NameKind::NewSidebarSection,
                    text: rune::TextEdit::new("Work"),
                    ..NameDialog::default()
                });

                let mut rt = rune::Runtime::new(
                    s,
                    capturing_view,
                    (800.0, 600.0),
                    rune::Env::new(true, 1.25),
                );
                rt.update(|_, tx| tx.focus("name-dialog/field", true));
                let _ = rt.frame(0.0);
                let _ = rt.frame(1.0 / 60.0);

                // Every built-in icon tile plus "no icon" must be mounted.
                assert!(rt.find("name-dialog/icon-picker").is_some());
                assert!(rt.find("name-dialog/icon/none").is_some());
                for entry in SECTION_ICONS {
                    assert!(
                        rt.find(&format!("name-dialog/icon/{}", entry.id)).is_some(),
                        "missing icon tile {}",
                        entry.id
                    );
                }

                // Input text/caret must be vertically centred inside its box.
                let container = rt
                    .presented("name-dialog/field/container")
                    .expect("field container")
                    .0;
                let caret = CARET.with_borrow(|c| *c).expect("field caret");
                let caret_centre = caret[1] + caret[3] / 2.0;
                let box_centre = container[1] + container[3] / 2.0;
                assert!(
                    (caret_centre - box_centre).abs() <= 0.5,
                    "caret centre {caret_centre} vs box centre {box_centre}"
                );

                // Pick an icon and confirm.
                rt.click("name-dialog/icon/star");
                let _ = rt.frame(0.0);
                rt.click("name-dialog/ok");
                let _ = rt.frame(0.0);

                let reloaded = ConfigFile::load(root.join("config.toml"));
                let fav = &reloaded.config().sidebar.sections()[0];
                assert_eq!(fav.id, FAVORITES_SECTION_ID);
                assert_eq!(fav.icon.as_deref(), Some("star"));
                let sec = &reloaded.config().sidebar.sections()[1];
                assert_eq!(sec.name, "Work");
                assert_eq!(sec.icon.as_deref(), Some("star"));
                let id = sec.id.clone();

                // Editing the section with no icon clears it from config.toml.
                assert!(update_section(&mut rt.state, &id, "Projects", None));
                let reloaded = ConfigFile::load(root.join("config.toml"));
                let sec = reloaded.config().sidebar.section(&id).unwrap();
                assert_eq!(sec.name, "Projects");
                assert_eq!(sec.icon, None);

                let _ = fs::remove_dir_all(&root);
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn builtin_sections_support_default_icons_hiding_reordering_and_colors() {
        let root = temp_root("builtin-custom");
        let mut s = state_with_config(&root);
        s.shell.sidebar.sections.push(sidebar::SidebarSectionView {
            id: BOOKMARKS_SECTION_ID.into(),
            title: "Bookmarks".into(),
            ..sidebar::SidebarSectionView::default()
        });
        rebuild_sections(&mut s);

        // Built-in sections get their default icons and default order.
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(ids, ["custom:favorites", "bookmarks", "devices"]);
        assert_eq!(
            s.shell
                .sidebar
                .sections
                .iter()
                .find(|sec| sec.id == BOOKMARKS_SECTION_ID)
                .unwrap()
                .icon
                .as_deref(),
            Some(DEFAULT_BOOKMARKS_ICON)
        );
        assert_eq!(
            s.shell
                .sidebar
                .sections
                .iter()
                .find(|sec| sec.id == DEVICES_SECTION_ID)
                .unwrap()
                .icon
                .as_deref(),
            Some(DEFAULT_DEVICES_ICON)
        );

        // Reorder Devices above Bookmarks and Favorites.
        assert!(move_view_section_by(&mut s, DEVICES_SECTION_ID, -1));
        assert!(move_view_section_by(&mut s, DEVICES_SECTION_ID, -1));
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(ids, ["devices", "custom:favorites", "bookmarks"]);

        // Hide Bookmarks, customize Devices icon & color, set sidebar tint.
        assert!(set_view_hidden(&mut s, BOOKMARKS_SECTION_ID, true));
        assert!(set_view_icon(&mut s, DEVICES_SECTION_ID, Some("cloud")));
        assert!(set_section_color(
            &mut s,
            DEVICES_SECTION_ID,
            Some("#3B82F6")
        ));
        assert!(set_background_color(&mut s, Some("#6366F1")));
        assert!(set_accent_color(&mut s, Some("#10B981")));

        let reloaded = ConfigFile::load(root.join("config.toml"));
        let cfg = &reloaded.config().sidebar;
        assert!(cfg.is_hidden(BOOKMARKS_SECTION_ID));
        assert_eq!(
            cfg.resolved_icon(DEVICES_SECTION_ID).as_deref(),
            Some("cloud")
        );
        assert_eq!(cfg.section_color(DEVICES_SECTION_ID), Some("#3B82F6"));
        assert_eq!(cfg.background_color.as_deref(), Some("#6366F1"));
        assert_eq!(cfg.accent_color.as_deref(), Some("#10B981"));

        // Clearing just the section must restore inheritance, including after reload.
        assert!(set_section_color(&mut s, DEVICES_SECTION_ID, None));
        let reloaded = ConfigFile::load(root.join("config.toml"));
        let cfg = &reloaded.config().sidebar;
        assert_eq!(cfg.section_color(DEVICES_SECTION_ID), None);
        assert_eq!(cfg.accent_color.as_deref(), Some("#10B981"));
        assert_eq!(
            s.shell
                .sidebar
                .sections
                .iter()
                .find(|sec| sec.id == DEVICES_SECTION_ID)
                .unwrap()
                .color,
            None
        );

        // Reset defaults restores visibility, icons, colors, and order.
        assert!(reset_sidebar_defaults(&mut s));
        let reloaded = ConfigFile::load(root.join("config.toml"));
        let cfg = &reloaded.config().sidebar;
        assert!(!cfg.is_hidden(BOOKMARKS_SECTION_ID));
        assert_eq!(
            cfg.resolved_icon(DEVICES_SECTION_ID).as_deref(),
            Some(DEFAULT_DEVICES_ICON)
        );
        assert_eq!(cfg.background_color, None);
        assert_eq!(cfg.accent_color, None);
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

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn section_editor_supports_local_image_reset_and_cleanup() {
        use cajonera_core::config::Paths;

        const SAMPLE_PNG: &[u8] = include_bytes!("../../../../../assets/icons/png/cajonera-64.png");

        fn dialog_view(st: &AppState, _cx: &mut rune::Cx<AppState>) -> rune::El {
            let mut root = rune::el()
                .w_full()
                .h_full()
                .child(crate::views::sidebar::sidebar(
                    st,
                    &st.shell.sidebar,
                    crate::theme::Appearance::Dark,
                ));
            if let Some(dialog) = &st.shell.overlays.name_dialog {
                root = root.child(crate::views::shell::overlays::name_dialog_overlay(
                    dialog,
                    crate::theme::Appearance::Dark,
                    st.shell.sidebar.accent_color.as_deref(),
                ));
            }
            root
        }

        std::thread::Builder::new()
            .name("section-local-image".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let root = temp_root("section-local-image");
                let paths =
                    Paths::with_roots(root.join("cfg"), root.join("state"), root.join("cache"));
                let icons_dir = paths.icons_dir();
                fs::create_dir_all(&icons_dir).unwrap();
                let source_png = root.join("custom.png");
                fs::write(&source_png, SAMPLE_PNG).unwrap();
                let normalized =
                    super::super::icon_overrides::normalize_icon(&source_png, &icons_dir).unwrap();

                let mut s = state_with_config(&root);
                s.paths = Some(paths);
                let preview = super::super::icon_overrides::load_file_pixels(&s, &normalized)
                    .map(sidebar::RowIcon);
                assert!(preview.is_some());

                s.shell.overlays.name_dialog = Some(NameDialog {
                    kind: NameKind::NewSidebarSection,
                    text: rune::TextEdit::new("Design"),
                    custom_image_file: Some(normalized.clone()),
                    custom_image_preview: preview.clone(),
                    staged_images: vec![normalized.clone()],
                    ..NameDialog::default()
                });

                let mut rt =
                    rune::Runtime::new(s, dialog_view, (800.0, 680.0), rune::Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                assert!(rt.find("name-dialog/image-picker").is_some());
                assert!(rt.find("name-dialog/choose-image").is_some());
                assert!(rt.find("name-dialog/reset-image").is_some());
                assert!(rt.find("name-dialog/custom-image-preview").is_some());

                // Confirming persists the section and its local image override.
                rt.click("name-dialog/ok");
                let _ = rt.frame(0.0);

                let reloaded = ConfigFile::load(root.join("config.toml"));
                let sec = reloaded
                    .config()
                    .sidebar
                    .sections()
                    .iter()
                    .find(|sec| sec.name == "Design")
                    .expect("created Design section");
                let vid = view_id(&sec.id);
                let key = super::super::icon_overrides::section_icon_key(&vid).unwrap();
                assert_eq!(
                    reloaded.config().icon_overrides.get(&key),
                    Some(normalized.as_str())
                );
                assert!(
                    rt.state
                        .shell
                        .sidebar
                        .sections
                        .iter()
                        .find(|entry| entry.id == vid)
                        .unwrap()
                        .custom_icon
                        .is_some()
                );

                // Opening Edit Section loads the existing local image; clicking a built-in icon clears it.
                let sec_id = sec.id.clone();
                rt.update(|st, tx| open_rename_section_dialog(st, sec_id.clone(), tx));
                let _ = rt.frame(0.0);
                assert_eq!(
                    rt.state
                        .shell
                        .overlays
                        .name_dialog
                        .as_ref()
                        .unwrap()
                        .custom_image_file
                        .as_deref(),
                    Some(normalized.as_str())
                );
                rt.click("name-dialog/icon/star");
                let _ = rt.frame(0.0);
                assert!(
                    rt.state
                        .shell
                        .overlays
                        .name_dialog
                        .as_ref()
                        .unwrap()
                        .custom_image_file
                        .is_none()
                );
                rt.click("name-dialog/ok");
                let _ = rt.frame(0.0);

                let reloaded = ConfigFile::load(root.join("config.toml"));
                assert_eq!(reloaded.config().icon_overrides.get(&key), None);
                assert!(
                    !icons_dir.join(&normalized).exists(),
                    "unreferenced section image should be deleted on reset"
                );

                // Cancelling a dialog with a staged image cleans up the unreferenced copy.
                let staged =
                    super::super::icon_overrides::normalize_icon(&source_png, &icons_dir).unwrap();
                assert!(icons_dir.join(&staged).exists());
                rt.state.shell.overlays.name_dialog = Some(NameDialog {
                    kind: NameKind::RenameSidebarSection(sec_id.clone()),
                    text: rune::TextEdit::new("Design"),
                    custom_image_file: Some(staged.clone()),
                    staged_images: vec![staged.clone()],
                    ..NameDialog::default()
                });
                let _ = rt.frame(0.0);
                rt.click("name-dialog/cancel");
                let _ = rt.frame(0.0);
                assert!(!icons_dir.join(&staged).exists());

                // Deleting a section also removes its local image override.
                let staged2 =
                    super::super::icon_overrides::normalize_icon(&source_png, &icons_dir).unwrap();
                assert!(super::super::icon_overrides::apply_file_or_reset(
                    &mut rt.state,
                    &key,
                    Some(&staged2)
                ));
                assert!(delete_section(&mut rt.state, &sec_id));
                let reloaded = ConfigFile::load(root.join("config.toml"));
                assert_eq!(reloaded.config().icon_overrides.get(&key), None);
                assert!(!icons_dir.join(&staged2).exists());

                let _ = fs::remove_dir_all(&root);
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn unified_folder_editor_updates_alias_color_badge_and_local_image() {
        use cajonera_core::config::Paths;

        const SAMPLE_PNG: &[u8] = include_bytes!("../../../../../assets/icons/png/cajonera-64.png");

        fn dialog_view(st: &AppState, _cx: &mut rune::Cx<AppState>) -> rune::El {
            let mut root = rune::el()
                .w_full()
                .h_full()
                .child(crate::views::sidebar::sidebar(
                    st,
                    &st.shell.sidebar,
                    crate::theme::Appearance::Dark,
                ));
            if let Some(dialog) = &st.shell.overlays.name_dialog {
                root = root.child(crate::views::shell::overlays::name_dialog_overlay(
                    dialog,
                    crate::theme::Appearance::Dark,
                    st.shell.sidebar.accent_color.as_deref(),
                ));
            }
            root
        }

        std::thread::Builder::new()
            .name("unified-folder-editor".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let root = temp_root("folder-editor");
                let pinned_dir = root.join("photos");
                let plain_dir = root.join("notes");
                fs::create_dir_all(&pinned_dir).unwrap();
                fs::create_dir_all(&plain_dir).unwrap();

                let paths =
                    Paths::with_roots(root.join("cfg"), root.join("state"), root.join("cache"));
                let icons_dir = paths.icons_dir();
                fs::create_dir_all(&icons_dir).unwrap();
                let source_png = root.join("folder.png");
                fs::write(&source_png, SAMPLE_PNG).unwrap();
                let normalized =
                    super::super::icon_overrides::normalize_icon(&source_png, &icons_dir).unwrap();

                let mut s = state_with_config(&root);
                s.paths = Some(paths);
                add_folders(
                    &mut s,
                    FAVORITES_SECTION_ID,
                    std::slice::from_ref(&pinned_dir),
                );

                let mut rt =
                    rune::Runtime::new(s, dialog_view, (800.0, 680.0), rune::Env::new(true, 1.0));

                // Pinned folder opens with alias field, local image, badge, and color pickers.
                let pinned_clone = pinned_dir.clone();
                rt.update(|st, tx| open_edit_folder_dialog(st, pinned_clone.clone(), true, tx));
                let preview =
                    super::super::icon_overrides::load_file_pixels(&rt.state, &normalized)
                        .map(sidebar::RowIcon);
                if let Some(d) = rt.state.shell.overlays.name_dialog.as_mut() {
                    d.text = rune::TextEdit::new("My Photos");
                    d.custom_image_file = Some(normalized.clone());
                    d.custom_image_preview = preview;
                    d.staged_images.push(normalized.clone());
                }
                let _ = rt.frame(0.0);
                assert!(rt.find("name-dialog/field").is_some());
                assert!(rt.find("name-dialog/image-picker").is_some());
                assert!(rt.find("name-dialog/icon-picker").is_some());
                assert!(rt.find("name-dialog/color-picker").is_some());

                // Pick badge and color; badge must NOT clear the folder's custom image.
                rt.click("name-dialog/icon/heart");
                let _ = rt.frame(0.0);
                assert_eq!(
                    rt.state
                        .shell
                        .overlays
                        .name_dialog
                        .as_ref()
                        .unwrap()
                        .custom_image_file
                        .as_deref(),
                    Some(normalized.as_str())
                );
                rt.click("name-dialog/color/#14B8A6");
                let _ = rt.frame(0.0);
                rt.click("name-dialog/ok");
                let _ = rt.frame(0.0);

                assert_eq!(rt.state.folder_label(&pinned_dir), "My Photos");
                let style = super::super::icon_overrides::folder::style(&rt.state, &pinned_dir);
                assert_eq!(style.color, Some(crate::theme::Color::from_hex("#14B8A6")));
                assert_eq!(style.badge.unwrap().name, crate::views::icons::HEART.name);
                let fav_key = super::super::icon_overrides::favorite_icon_key(&pinned_dir).unwrap();
                assert!(super::super::icon_overrides::has_override(
                    &rt.state, &fav_key
                ));
                let fav_row = rt
                    .state
                    .shell
                    .sidebar
                    .sections
                    .iter()
                    .find(|sec| sec.id == view_id(FAVORITES_SECTION_ID))
                    .unwrap()
                    .rows
                    .first()
                    .unwrap();
                assert_eq!(fav_row.label, "My Photos");
                assert!(fav_row.custom_icon.is_some());

                // Non-pinned folder opens without alias input, showing the folder preview card instead.
                let plain_clone = plain_dir.clone();
                rt.update(|st, tx| open_edit_folder_dialog(st, plain_clone.clone(), false, tx));
                let _ = rt.frame(0.0);
                assert!(rt.find("name-dialog/folder-preview").is_some());
                assert!(rt.find("name-dialog/field").is_none());
                rt.click("name-dialog/icon/code");
                let _ = rt.frame(0.0);
                rt.click("name-dialog/color/#3B82F6");
                let _ = rt.frame(0.0);
                rt.click("name-dialog/ok");
                let _ = rt.frame(0.0);

                let plain_style =
                    super::super::icon_overrides::folder::style(&rt.state, &plain_dir);
                assert_eq!(
                    plain_style.color,
                    Some(crate::theme::Color::from_hex("#3B82F6"))
                );
                assert_eq!(
                    plain_style.badge.unwrap().name,
                    crate::views::icons::CODE.name
                );

                let _ = fs::remove_dir_all(&root);
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }
}
