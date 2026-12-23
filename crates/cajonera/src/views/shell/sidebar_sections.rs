//! User-defined sidebar folder sections.
//!
//! Sections live in the loaded [`cajonera_core::config::Config`] (`[[sidebar.sections]]`
//! in `config.toml`) and sit between the built-in Favorites and Devices sections.
//! Built-in sections keep their fixed positions; custom sections can be created,
//! renamed, collapsed, reordered, populated with folders, and deleted directly from
//! the sidebar via drag-and-drop and context menus.

use std::path::{Path, PathBuf};

use cajonera_core::config::Favorites;
use cajonera_core::config::sidebar::{CUSTOM_SECTION_PREFIX, SidebarSectionConfig};
use rune::Tx;

use super::{
    ConfirmCmd, ConfirmDialog, MenuCmd, MenuItemView, MenuView, NameDialog, NameKind, favorites,
};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::views::sidebar::{self, PinnedDragPreview, SidebarGlyph};

/// View-model section id prefix (`"custom:<raw-id>"`).
pub const CUSTOM_PREFIX: &str = CUSTOM_SECTION_PREFIX;

/// Payload for dragging a folder row out of a custom section.
#[derive(Clone, Debug)]
pub(crate) struct SectionFolderDrag {
    pub section_id: String,
    pub path: PathBuf,
}

/// Payload for dragging a custom section header to reorder custom sections.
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

/// Display name of custom section `raw`.
pub(crate) fn section_name(s: &AppState, raw: &str) -> Option<String> {
    s.config
        .as_ref()
        .and_then(|file| file.config().sidebar.section(raw))
        .map(|sec| sec.name.clone())
}

/// Create a new custom section with `name` and save atomically.
pub(crate) fn create_section(s: &mut AppState, name: &str) -> Option<String> {
    let file = s.config.as_mut()?;
    let previous = file.config().sidebar.clone();
    let id = file.config_mut().sidebar.add_section(name)?;
    match file.save() {
        Ok(()) => {
            rebuild_sections(s);
            Some(id)
        }
        Err(error) => {
            file.config_mut().sidebar = previous;
            let message = error.to_string();
            s.push_toast(message);
            None
        }
    }
}

/// Rename custom section `raw` to `name` and save atomically.
pub(crate) fn rename_section(s: &mut AppState, raw: &str, name: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.rename_section(raw, name) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Delete custom section `raw` (never touches folders on disk).
pub(crate) fn delete_section(s: &mut AppState, raw: &str) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
        return false;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.remove_section(raw) {
        return false;
    }
    save_sidebar_or_rollback(s, previous)
}

/// Move custom section `raw` by `delta` (`-1` up, `+1` down).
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

/// Persist the collapsed state of custom section `raw` (when a config is loaded).
pub(crate) fn set_collapsed(s: &mut AppState, raw: &str, collapsed: bool) {
    let Some(file) = s.config.as_mut() else {
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.set_collapsed(raw, collapsed) {
        return;
    }
    if let Err(error) = file.save() {
        file.config_mut().sidebar = previous;
        let message = error.to_string();
        s.push_toast(message);
    }
}

/// Pin every folder in `paths` into custom section `raw` (external OS drop).
pub(crate) fn add_folders(s: &mut AppState, raw: &str, paths: &[PathBuf]) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
        return;
    };
    let previous = file.config().sidebar.clone();
    let mut changed = false;
    for path in paths.iter().filter(|path| path.is_dir()) {
        changed |= file.config_mut().sidebar.add_path(raw, path);
    }
    if !changed {
        return;
    }
    save_sidebar_or_rollback(s, previous);
}

/// Unpin `path` from custom section `raw`.
pub(crate) fn remove_folder(s: &mut AppState, raw: &str, path: &Path) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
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
        s.push_toast(t("settings.unavailable"));
        return;
    };
    let previous = file.config().sidebar.clone();
    if !file.config_mut().sidebar.toggle_path(raw, path) {
        return;
    }
    save_sidebar_or_rollback(s, previous);
}

/// Persist the live folder reorder / cross-section move preview atomically.
pub(crate) fn persist_folder_preview(s: &mut AppState) {
    let Some(preview) = s.shell.sidebar.pinned_drag_preview.take() else {
        return;
    };
    s.shell.sidebar.drop_hover_section = None;
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
        return;
    };
    let prev_fav = file.config().favorites.clone();
    let prev_sidebar = file.config().sidebar.clone();
    let mut changed = false;

    // Remove moving folders from the source section when moving across sections.
    if let Some(source) = &preview.source_section
        && source != &preview.target_section
    {
        for id in &preview.moving_ids {
            let path = PathBuf::from(id);
            if source == "favorites" {
                changed |= file.config_mut().favorites.remove(&path);
            } else if let Some(raw) = raw_id(source) {
                changed |= file.config_mut().sidebar.remove_path(raw, &path);
            }
        }
    }

    // Apply the new order to the target section.
    let target_paths: Vec<PathBuf> = preview
        .target_order
        .into_iter()
        .map(PathBuf::from)
        .collect();
    if preview.target_section == "favorites" {
        let next = Favorites::from_paths(target_paths);
        if file.config().favorites != next {
            file.config_mut().favorites = next;
            changed = true;
        }
    } else if let Some(raw) = raw_id(&preview.target_section) {
        changed |= file.config_mut().sidebar.set_paths(raw, target_paths);
    }

    if !changed {
        return;
    }
    match file.save() {
        Ok(()) => {
            favorites::rebuild_section(s);
            rebuild_sections(s);
        }
        Err(error) => {
            file.config_mut().favorites = prev_fav;
            file.config_mut().sidebar = prev_sidebar;
            let message = error.to_string();
            s.push_toast(message);
        }
    }
}

/// Update `pinned_drag_preview` while dragging pinned folders over `target_view_id`.
pub(crate) fn update_folder_preview(
    s: &mut AppState,
    target_view_id: &str,
    source_view_id: Option<String>,
    moving_paths: Vec<PathBuf>,
    point_y: f32,
) -> bool {
    let mut current: Vec<PathBuf> = if target_view_id == "favorites" {
        favorites::favorite_paths(s)
    } else if let Some(raw) = raw_id(target_view_id) {
        section_paths(s, raw)
    } else {
        return false;
    };

    // Normalize moving paths so deduplication matches core rules.
    let mut normalized_moving = Vec::new();
    for path in moving_paths {
        let Some(norm) = cajonera_core::config::favorites::normalize_absolute(&path) else {
            continue;
        };
        if let Ok(meta) = std::fs::metadata(&norm)
            && !meta.is_dir()
        {
            continue;
        }
        if !normalized_moving.contains(&norm) {
            normalized_moving.push(norm);
        }
    }
    if normalized_moving.is_empty() {
        return false;
    }

    for path in &normalized_moving {
        if !current.iter().any(|p| p == path) {
            current.push(path.clone());
        }
    }
    let mut extracted = Vec::new();
    for path in &normalized_moving {
        if let Some(pos) = current.iter().position(|p| p == path) {
            extracted.push(current.remove(pos));
        }
    }
    if extracted.is_empty() {
        return false;
    }

    let slot = (((point_y - crate::views::metrics::SECTION_HEADER - 1.0)
        / (crate::views::metrics::SIDEBAR_ROW + 1.0))
        .floor() as isize)
        .max(0) as usize;
    let index = slot.min(current.len());
    current.splice(index..index, extracted);

    let next = PinnedDragPreview {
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

/// Update `custom_sections_preview` while dragging a custom section header over another.
pub(crate) fn update_section_order_preview(
    s: &mut AppState,
    dragging_raw: &str,
    over_raw: &str,
) -> bool {
    let mut order: Vec<String> = s
        .shell
        .sidebar
        .custom_sections_preview
        .clone()
        .unwrap_or_else(|| {
            sections_of(s)
                .into_iter()
                .map(|sec| sec.id)
                .collect::<Vec<_>>()
        });
    let (Some(from), Some(to)) = (
        order.iter().position(|id| id == dragging_raw),
        order.iter().position(|id| id == over_raw),
    ) else {
        return false;
    };
    if from == to {
        return false;
    }
    let item = order.remove(from);
    order.insert(to, item);
    if s.shell.sidebar.custom_sections_preview.as_ref() != Some(&order) {
        s.shell.sidebar.custom_sections_preview = Some(order);
        true
    } else {
        false
    }
}

/// Persist the live custom section order preview atomically.
pub(crate) fn persist_section_order_preview(s: &mut AppState) {
    let Some(order) = s.shell.sidebar.custom_sections_preview.take() else {
        return;
    };
    let Some(file) = s.config.as_mut() else {
        return;
    };
    let previous = file.config().sidebar.clone();
    let mut reordered = Vec::with_capacity(previous.sections.len());
    for id in &order {
        if let Some(sec) = previous.sections.iter().find(|sec| &sec.id == id) {
            reordered.push(sec.clone());
        }
    }
    for sec in &previous.sections {
        if !reordered.iter().any(|existing| existing.id == sec.id) {
            reordered.push(sec.clone());
        }
    }
    if reordered == previous.sections {
        return;
    }
    file.config_mut().sidebar.sections = reordered;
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
            s.push_toast(message);
            false
        }
    }
}

/// Rebuild all custom sections between Favorites and Devices, keeping
/// built-in sections in their fixed positions.
pub(crate) fn rebuild_sections(s: &mut AppState) {
    let configured = sections_of(s);
    let mut custom_views: Vec<sidebar::SidebarSectionView> = configured
        .into_iter()
        .map(|sec| {
            let mut rows = favorites::favorite_rows(&sec.paths);
            favorites::apply_custom_icons(s, &mut rows);
            sidebar::SidebarSectionView {
                id: view_id(&sec.id),
                title: sec.name,
                collapsed: sec.collapsed,
                rows,
            }
        })
        .collect();

    let sections = &mut s.shell.sidebar.sections;
    sections.retain(|sec| !is_custom_id(&sec.id));
    let insert_at = sections
        .iter()
        .position(|sec| sec.id == "devices")
        .unwrap_or(sections.len());
    let tail = sections.split_off(insert_at);
    sections.append(&mut custom_views);
    sections.extend(tail);
}

/// Open the single-field modal to create a new custom section.
pub(crate) fn open_new_section_dialog(s: &mut AppState, tx: &mut Tx) {
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::NewSidebarSection,
        text: rune::TextEdit::default(),
    });
    tx.focus_when_shown("name-dialog/field", true);
}

/// Open the single-field modal to rename custom section `raw`.
pub(crate) fn open_rename_section_dialog(s: &mut AppState, raw: String, tx: &mut Tx) {
    let current = section_name(s, &raw).unwrap_or_default();
    let len = current.len();
    let mut edit = rune::TextEdit::new(current);
    edit.set_selection(0, len);
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::RenameSidebarSection(raw),
        text: edit,
    });
    tx.focus_when_shown("name-dialog/field", true);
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
    });
}

/// Context menu for the empty area of the sidebar or the built-in Favorites header.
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
        ],
    };
    tx.focus_when_shown("menu/new-sidebar-section", true);
    s.shell.overlays.menu = Some(menu);
    s.shell.overlays.menu_point = Some(point);
    s.shell.overlays.menu_trigger = Some(trigger);
}

/// Context menu for a custom section header.
pub(crate) fn open_section_header_menu(
    s: &mut AppState,
    raw: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let list = sections_of(s);
    let pos = list.iter().position(|sec| sec.id == raw);
    let can_up = pos.is_some_and(|i| i > 0);
    let can_down = pos.is_some_and(|i| i + 1 < list.len());
    let mut move_up = MenuItemView::new("section-move-up", t("sidebar.move_up"))
        .action(MenuCmd::MoveSidebarSectionUp)
        .arg(raw.clone());
    move_up.enabled = can_up;
    let mut move_down = MenuItemView::new("section-move-down", t("sidebar.move_down"))
        .action(MenuCmd::MoveSidebarSectionDown)
        .arg(raw.clone());
    move_down.enabled = can_down;
    let mut delete = MenuItemView::new("section-delete", t("sidebar.delete_section"))
        .action(MenuCmd::DeleteSidebarSection)
        .arg(raw.clone());
    delete.danger = true;

    let menu = MenuView {
        title: None,
        items: vec![
            MenuItemView::new("section-rename", t("sidebar.rename_section"))
                .action(MenuCmd::RenameSidebarSection)
                .arg(raw),
            move_up,
            move_down,
            MenuItemView::separator(),
            MenuItemView::new("new-sidebar-section", t("sidebar.new_section"))
                .action(MenuCmd::NewSidebarSection),
            MenuItemView::separator(),
            delete,
        ],
    };
    tx.focus_when_shown("menu/section-rename", true);
    s.shell.overlays.menu = Some(menu);
    s.shell.overlays.menu_point = Some(point);
    s.shell.overlays.menu_trigger = Some(trigger);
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
    items.extend([
        MenuItemView::separator(),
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
    s.shell.overlays.menu = Some(menu);
    s.shell.overlays.menu_point = Some(point);
    s.shell.overlays.menu_trigger = Some(trigger);
}

/// Build the sidebar row list for a section, honoring any active pinned-folder drag preview.
pub(crate) fn preview_rows_for_section(
    s: &AppState,
    sec: &sidebar::SidebarSectionView,
) -> Vec<sidebar::SidebarRowView> {
    let Some(preview) = &s.shell.sidebar.pinned_drag_preview else {
        return sec.rows.clone();
    };
    if preview.target_section == sec.id {
        return preview
            .target_order
            .iter()
            .map(|id| {
                sec.rows
                    .iter()
                    .find(|r| &r.id == id)
                    .cloned()
                    .unwrap_or_else(|| {
                        let mut rows = favorites::favorite_rows(&[PathBuf::from(id)]);
                        favorites::apply_custom_icons(s, &mut rows);
                        rows.remove(0)
                    })
            })
            .collect();
    }
    if preview.source_section.as_deref() == Some(sec.id.as_str()) {
        return sec
            .rows
            .iter()
            .filter(|r| !preview.moving_ids.contains(&r.id))
            .cloned()
            .collect();
    }
    sec.rows.clone()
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
        favorites::rebuild_section(&mut s);
        s.shell.sidebar.sections.push(sidebar::SidebarSectionView {
            id: "devices".into(),
            title: "Devices".into(),
            collapsed: false,
            rows: vec![],
        });
        s
    }

    #[test]
    fn custom_sections_sit_between_favorites_and_devices() {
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
        assert_eq!(ids, ["favorites", "custom:s1", "custom:s2", "devices"]);

        assert!(move_section_by(&mut s, &clients, -1));
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(ids, ["favorites", "custom:s2", "custom:s1", "devices"]);

        assert!(rename_section(&mut s, &work, "Projects"));
        assert_eq!(section_name(&s, &work).as_deref(), Some("Projects"));

        assert!(delete_section(&mut s, &work));
        let ids: Vec<&str> = s
            .shell
            .sidebar
            .sections
            .iter()
            .map(|sec| sec.id.as_str())
            .collect();
        assert_eq!(ids, ["favorites", "custom:s2", "devices"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_section_drag_moves_folder_from_favorites_to_custom_atomically() {
        let root = temp_root("cross");
        let dir = root.join("alpha");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        favorites::add_folders(&mut s, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        let target_view = view_id(&work);

        assert!(update_folder_preview(
            &mut s,
            &target_view,
            Some("favorites".into()),
            vec![dir.clone()],
            40.0,
        ));
        persist_folder_preview(&mut s);

        assert!(!favorites::is_favorite(&s, &dir));
        assert!(contains_path(&s, &work, &dir));

        let reloaded = ConfigFile::load(root.join("config.toml"));
        assert!(reloaded.config().favorites.paths().is_empty());
        assert_eq!(
            reloaded.config().sidebar.section(&work).unwrap().paths,
            [cajonera_core::config::favorites::normalize_absolute(&dir).unwrap()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_preview_hides_source_row_during_cross_section_drag() {
        let root = temp_root("preview");
        let dir = root.join("beta");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        favorites::add_folders(&mut s, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        let target_view = view_id(&work);

        update_folder_preview(
            &mut s,
            &target_view,
            Some("favorites".into()),
            vec![dir.clone()],
            40.0,
        );
        let fav_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == "favorites")
            .unwrap();
        let work_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == target_view)
            .unwrap();
        assert!(preview_rows_for_section(&s, fav_sec).is_empty());
        assert_eq!(preview_rows_for_section(&s, work_sec).len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_folder_in_favorites_and_custom_section_renders_unique_keys() {
        let root = temp_root("keys");
        let dir = root.join("shared");
        fs::create_dir_all(&dir).unwrap();
        let mut s = state_with_config(&root);
        favorites::add_folders(&mut s, std::slice::from_ref(&dir));
        let work = create_section(&mut s, "Work").unwrap();
        add_folders(&mut s, &work, std::slice::from_ref(&dir));

        let fav_key = format!("sidebar/row/{}", dir.display());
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
}
