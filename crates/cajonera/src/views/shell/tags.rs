//! Color Tags and Recent Folders sidebar sections, tag context/filter menus,
//! and the Tags main-pane view.
//!
//! All persistence uses [`cajonera_core::tags::TagStore`] and
//! [`cajonera_core::tags::RecentsStore`] (atomic JSON writes).

use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::config::sidebar::{RECENTS_SECTION_ID, TAGS_SECTION_ID};
use cajonera_core::tags::{RecentFolders, RecentsStore, TAG_COLOR_PRESETS, TagLibrary, TagStore};
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_CAPTION, TYPE_MICRO, TYPE_SMALL};
use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};
use crate::views::{Ink, glyph, icons, txt};

/// Sidebar row id prefix for color tag rows.
pub const ROW_TAG_PREFIX: &str = "tags:";
/// Sidebar row id prefix for recent folder rows.
pub const ROW_RECENT_PREFIX: &str = "recent:";

/// Transient form state for the Tags management tab in Settings.
#[derive(Clone, Debug)]
pub struct TagSettingsUi {
    /// Name input for creating a new tag.
    pub new_name: rune::TextEdit,
    /// Selected color hex for creating a new tag.
    pub new_color: String,
    /// Editable hex input for creating a new tag.
    pub new_hex: rune::TextEdit,
    /// Tag id currently open in the inline editor, if any.
    pub editing_id: Option<String>,
    /// Name input while editing an existing tag.
    pub edit_name: rune::TextEdit,
    /// Color hex while editing an existing tag.
    pub edit_color: String,
    /// Editable hex input while editing an existing tag.
    pub edit_hex: rune::TextEdit,
    /// Tag id awaiting a second click to confirm deletion.
    pub confirm_delete: Option<String>,
    /// Whether "Reset to defaults" is awaiting a second click to confirm.
    pub confirm_reset: bool,
}

impl Default for TagSettingsUi {
    fn default() -> Self {
        let initial = TAG_COLOR_PRESETS
            .get(7)
            .copied()
            .unwrap_or("#3B82F6")
            .to_owned();
        Self {
            new_name: rune::TextEdit::default(),
            new_color: initial.clone(),
            new_hex: rune::TextEdit::new(initial),
            editing_id: None,
            edit_name: rune::TextEdit::default(),
            edit_color: "#3B82F6".to_owned(),
            edit_hex: rune::TextEdit::new("#3B82F6".to_owned()),
            confirm_delete: None,
            confirm_reset: false,
        }
    }
}

impl TagSettingsUi {
    /// Clear transient confirmation and inline editing flags.
    pub fn reset_transient(&mut self) {
        self.editing_id = None;
        self.confirm_delete = None;
        self.confirm_reset = false;
    }

    /// Begin editing an existing tag inline.
    pub fn begin_edit(&mut self, id: &str, name: &str, color: &str) {
        self.confirm_delete = None;
        self.confirm_reset = false;
        self.editing_id = Some(id.to_owned());
        self.edit_name = rune::TextEdit::new(name.to_owned());
        self.edit_color = color.to_owned();
        self.edit_hex = rune::TextEdit::new(color.to_owned());
    }
}

/// Live Tags and Recents UI state owned by [`AppState`].
#[derive(Default)]
pub struct TagsUi {
    /// Active tag id shown in the main pane, if any.
    pub active_tag: Option<String>,
    /// Search/filter query inside the Tags main-pane view.
    pub filter_edit: rune::TextEdit,
    /// Loaded color tag definitions and path assignments.
    pub library: TagLibrary,
    /// Loaded recent folders LRU list.
    pub recents: RecentFolders,
    /// Settings → Tags form state.
    pub settings: TagSettingsUi,
    /// Tag panel of the status bar.
    pub panel: super::tag_panel::TagPanel,
}

impl TagsUi {
    /// Sidebar row id corresponding to the currently active tag, if any.
    pub fn active_sidebar_row_id(&self) -> Option<String> {
        self.active_tag
            .as_deref()
            .map(|id| format!("{ROW_TAG_PREFIX}{id}"))
    }
}

/// Install the tag library and recent folders loaded at startup and populate both sidebar sections.
pub fn install(s: &mut AppState, library: TagLibrary, recents: RecentFolders) {
    s.tags.library = library;
    s.tags.recents = recents;
    rebuild_sections(s);
}

/// Rebuild the `TAGS_SECTION_ID` and `RECENTS_SECTION_ID` sidebar sections from in-memory state.
pub fn rebuild_sections(s: &mut AppState) {
    let tag_rows: Vec<SidebarRowView> = s
        .tags
        .library
        .tags()
        .iter()
        .map(|tag| {
            let count = s.tags.library.count_for_tag(&tag.id);
            SidebarRowView {
                id: format!("{ROW_TAG_PREFIX}{}", tag.id),
                label: tag.name.clone(),
                tag_color: Some(tag.color.clone()),
                detail: (count > 0).then(|| count.to_string()),
                ..SidebarRowView::default()
            }
        })
        .collect();

    let recent_rows: Vec<SidebarRowView> = s
        .tags
        .recents
        .paths()
        .iter()
        .map(|path| {
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| path.display().to_string());
            let full = path.display().to_string();
            SidebarRowView {
                id: format!("{ROW_RECENT_PREFIX}{full}"),
                label,
                tooltip: Some(full),
                glyph: SidebarGlyph::Folder,
                ..SidebarRowView::default()
            }
        })
        .collect();

    upsert_section(s, TAGS_SECTION_ID, t("nav.sidebar.tags"), tag_rows);
    upsert_section(s, RECENTS_SECTION_ID, t("nav.sidebar.recents"), recent_rows);
    super::sidebar_sections::apply_section_order(s);

    if let Some(row_id) = s.tags.active_sidebar_row_id() {
        s.shell.sidebar.active = Some(row_id);
    }
}

fn upsert_section(s: &mut AppState, section_id: &str, title: String, rows: Vec<SidebarRowView>) {
    let icon = super::sidebar_sections::resolved_view_icon(s, section_id);
    let color = super::sidebar_sections::section_color(s, section_id);
    let hidden = super::sidebar_sections::is_view_hidden(s, section_id);
    let collapsed = super::sidebar_sections::is_view_collapsed(s, section_id);

    let sections = &mut s.shell.sidebar.sections;
    if let Some(section) = sections.iter_mut().find(|sec| sec.id == section_id) {
        section.title = title;
        section.icon = icon;
        section.color = color;
        section.hidden = hidden;
        section.collapsed = collapsed;
        section.rows = rows;
    } else {
        sections.push(SidebarSectionView {
            id: section_id.into(),
            title,
            icon,
            color,
            hidden,
            collapsed,
            rows,
        });
    }
}

/// Activate the Tags view when a sidebar row in the Tags section is pressed.
pub fn activate_tag_row(s: &mut AppState, row_id: &str) {
    let Some(tag_id) = row_id.strip_prefix(ROW_TAG_PREFIX) else {
        return;
    };
    super::bookmarks::exit(s);
    super::trash::exit(s);
    if s.tags.active_tag.as_deref() != Some(tag_id) {
        s.tags.filter_edit = rune::TextEdit::default();
    }
    s.tags.active_tag = Some(tag_id.to_owned());
    s.shell.sidebar.active = Some(row_id.to_owned());
}

/// Exit the Tags view and restore the sidebar active highlight to the active pane path.
pub fn exit(s: &mut AppState) {
    if s.tags.active_tag.take().is_none() {
        return;
    }
    s.tags.filter_edit = rune::TextEdit::default();
    s.shell.sidebar.active = s.active_folder_row();
}

/// A drop only adds assignments, even when every source already has this tag.
pub(crate) fn assign_tag_on_paths(s: &mut AppState, paths: &[PathBuf], tag_id: &str) {
    let mut changed = false;
    for path in paths {
        changed |= s.tags.library.set_tag(path, tag_id, true);
    }
    if changed {
        library_changed(s);
        rebuild_sections(s);
    }
}

/// Toggle `tag_id` across `paths` using batch semantics (if every path has the tag,
/// remove from all; otherwise assign to all), persist the library, and refresh views.
pub fn toggle_tag_on_paths(s: &mut AppState, paths: &[PathBuf], tag_id: &str) {
    if paths.is_empty() || s.tags.library.tag(tag_id).is_none() {
        return;
    }
    s.tags.library.toggle_tag_batch(paths, tag_id);
    library_changed(s);
    rebuild_sections(s);
}

/// Create a new custom colored tag, persist, and rebuild sidebar sections.
pub fn create_tag(s: &mut AppState, name: &str, color: &str) -> Option<String> {
    let id = s.tags.library.add_tag(name, color)?;
    library_changed(s);
    rebuild_sections(s);
    s.sync_shell();
    Some(id)
}

/// Create a tag with the least used color of the palette and put it on `paths`.
pub(super) fn create_tag_on_paths(
    s: &mut AppState,
    paths: &[PathBuf],
    name: &str,
) -> Option<String> {
    let color = s.tags.library.next_color();
    let id = s.tags.library.add_tag(name, color)?;
    for path in paths {
        s.tags.library.set_tag(path, &id, true);
    }
    library_changed(s);
    rebuild_sections(s);
    Some(id)
}

/// Update an existing tag's name and color, persist, and refresh views.
pub fn update_tag(s: &mut AppState, id: &str, name: &str, color: &str) -> bool {
    if !s.tags.library.update_tag(id, name, color) {
        return false;
    }
    library_changed(s);
    rebuild_sections(s);
    s.sync_shell();
    true
}

/// Delete a tag and strip all assignments, persisting and updating open views.
pub fn delete_tag(s: &mut AppState, id: &str) -> bool {
    if !s.tags.library.remove_tag(id) {
        return false;
    }
    if s.tags.active_tag.as_deref() == Some(id) {
        exit(s);
    }
    if s.tags.settings.editing_id.as_deref() == Some(id) {
        s.tags.settings.editing_id = None;
    }
    if s.tags.settings.confirm_delete.as_deref() == Some(id) {
        s.tags.settings.confirm_delete = None;
    }
    library_changed(s);
    rebuild_sections(s);
    s.sync_shell();
    true
}

/// Reset all tag definitions back to the built-in default palette.
pub fn reset_defaults(s: &mut AppState) {
    s.tags.library.reset_defaults();
    s.tags.settings.reset_transient();
    if let Some(active) = s.tags.active_tag.as_deref()
        && s.tags.library.tag(active).is_none()
    {
        exit(s);
    }
    library_changed(s);
    rebuild_sections(s);
    s.sync_shell();
}

/// Relocate tag assignments when files or folders are moved or renamed.
pub fn paths_moved(s: &mut AppState, moves: &[(PathBuf, PathBuf)]) -> bool {
    super::tag_panel::paths_moved(s, moves);
    let changed = s.tags.library.relocate_paths(moves);
    if changed {
        library_changed(s);
        rebuild_sections(s);
    }
    changed
}

/// Open the Tags assignment submenu for the current file/folder selection.
pub fn open_assign_menu(s: &mut AppState, point: Option<(f32, f32)>, trigger: String, tx: &mut Tx) {
    let selected_paths = s.selection_in_order();
    let mut items: Vec<MenuItemView> = Vec::new();
    for tag in s.tags.library.tags() {
        let all_have = !selected_paths.is_empty()
            && selected_paths
                .iter()
                .all(|path| s.tags.library.has_tag(path, &tag.id));
        let mut item = MenuItemView::new(&format!("tag-toggle-{}", tag.id), tag.name.clone())
            .action(MenuCmd::ToggleTag)
            .arg(tag.id.clone())
            .color_dot(tag.color.clone());
        item.checked = all_have;
        items.push(item);
    }
    if !items.is_empty() {
        items.push(MenuItemView::separator());
    }
    items.push(MenuItemView::new("manage-tags", t("tags.manage")).action(MenuCmd::ManageTags));
    if let Some(first) = items.first().filter(|i| !i.separator) {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
    s.shell.overlays.open_menu(
        MenuView {
            title: Some(t("nav.sidebar.tags")),
            items,
        },
        point,
        Some(trigger),
    );
}

/// Open the context menu for a color tag row in the sidebar Tags section.
pub fn open_tag_row_menu(
    s: &mut AppState,
    tag_id: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let mut delete_item = MenuItemView::new("tag-delete", t("tags.delete"))
        .action(MenuCmd::DeleteTag)
        .arg(tag_id.clone());
    delete_item.danger = true;
    let items = vec![
        MenuItemView::new("tag-view", t("tags.view_items"))
            .action(MenuCmd::ViewTag)
            .arg(tag_id),
        MenuItemView::separator(),
        MenuItemView::new("manage-tags", t("tags.manage")).action(MenuCmd::ManageTags),
        delete_item,
    ];
    tx.focus_when_shown("menu/tag-view", true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

/// Record `path` in the recent folders LRU list; if changed, persist and rebuild sections.
pub fn record_recent(s: &mut AppState, path: &Path) {
    if !s.tags.recents.record(path) {
        return;
    }
    persist_recents(s);
    rebuild_sections(s);
}

/// Remove `path` from recent folders, persist if changed, and rebuild sections.
pub fn remove_recent(s: &mut AppState, path: &Path) {
    if !s.tags.recents.remove(path) {
        return;
    }
    persist_recents(s);
    rebuild_sections(s);
}

/// Forget every recent folder.
pub(super) fn clear_recents(s: &mut AppState) {
    if s.tags.recents.clear() {
        persist_recents(s);
        rebuild_sections(s);
    }
}

/// Save the library and update the panes filtered by tag.
fn library_changed(s: &mut AppState) {
    s.windows.broadcast(&s.tags.library, |other, library| {
        other.tags.library = library;
        other.tags.panel.refresh(&other.tags.library);
        other.refresh_tag_filters();
        rebuild_sections(other);
    });
    s.tags.panel.refresh(&s.tags.library);
    s.refresh_tag_filters();
    if let Some(paths) = &s.paths {
        let store = TagStore::new(paths.tags_file());
        if let Err(err) = store.save(&s.tags.library) {
            s.push_toast(ToastLevel::Error, err);
        }
    }
}

fn persist_recents(s: &mut AppState) {
    s.windows.broadcast(&s.tags.recents, |other, recents| {
        other.tags.recents = recents;
        rebuild_sections(other);
    });
    if let Some(paths) = s.history_paths() {
        let store = RecentsStore::new(paths.recents_file());
        if let Err(err) = store.save(&s.tags.recents) {
            s.push_toast(ToastLevel::Error, err);
        }
    }
}

/// Open the context menu for a row in the Recents sidebar section.
pub fn open_recent_row_menu(
    s: &mut AppState,
    path: PathBuf,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let items = vec![
        MenuItemView::new("open-recent", t("ops.open"))
            .action(MenuCmd::OpenTarget)
            .target(path.clone()),
        MenuItemView::new("open-recent-tab", t("ops.open_new_tab"))
            .action(MenuCmd::OpenTargetInNewTab)
            .target(path.clone()),
        MenuItemView::separator(),
        MenuItemView::new("remove-recent", t("recents.remove"))
            .action(MenuCmd::RemoveRecent)
            .target(path),
    ];
    tx.focus_when_shown("menu/open-recent", true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

fn settings_look(appearance: theme::Appearance) -> rune_settings::Look {
    let p = appearance.palette();
    rune_settings::Look {
        family: rune::Family::Sans,
        background: p.surface.ink(),
        surface: p.surface_overlay.ink(),
        text: p.text_primary.ink(),
        muted: p.text_secondary.ink(),
        accent: p.accent.ink(),
        border: p.border.ink(),
    }
}

/// Render the main pane when a Color Tag is selected in the sidebar.
pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let Some(tag_id) = s.tags.active_tag.as_deref() else {
        return el().grow(1.0);
    };
    let tag = s.tags.library.tag(tag_id);
    let tag_name = tag.map(|t| t.name.clone()).unwrap_or_else(|| tag_id.into());
    let dot_color = tag
        .and_then(|t| theme::Color::parse_hex(&t.color))
        .unwrap_or(p.accent);
    let all_tagged_paths = s.tags.library.paths_for_tag(tag_id);
    let query = s.tags.filter_edit.text.trim().to_lowercase();
    let tagged_paths: Vec<PathBuf> = if query.is_empty() {
        all_tagged_paths
    } else {
        all_tagged_paths
            .into_iter()
            .filter(|path| path.to_string_lossy().to_lowercase().contains(&query))
            .collect()
    };
    let count_label = i18n::plural("tags.count", tagged_paths.len() as u64);

    let back_btn = row()
        .key("tags/back")
        .size(30.0, 30.0)
        .center()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .focusable(true)
        .role("button")
        .label(t("tags.back_to_files"))
        .help(t("tags.back_to_files"))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, _: &mut Tx| exit(s))
        .child(glyph(&icons::ARROW_LEFT, 14.0, p.text_primary.ink()));

    let filter_box = row()
        .key("tags/filter-box")
        .w(210.0)
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .child(glyph(&icons::SEARCH, 13.0, p.text_muted.ink()))
        .child(
            rune::text_input(&s.tags.filter_edit, TYPE_BODY.rune())
                .key("tags/filter")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(p.text_primary.ink())
                .placeholder(t("tags.filter.placeholder"), p.text_muted.ink())
                .label(t("tags.filter.placeholder"))
                .on_edit(|s: &mut AppState| &mut s.tags.filter_edit),
        );

    let manage_btn = row()
        .key("tags/manage")
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .focusable(true)
        .role("button")
        .label(t("tags.manage"))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            super::preferences::launch_tab(s, tx, super::preferences::SettingsTab::Tags);
        })
        .child(glyph(&icons::TAG, 13.0, p.text_secondary.ink()))
        .child(txt(t("tags.manage"), TYPE_SMALL, p.text_primary.ink()));

    let header = row()
        .key("tags/header")
        .w_full()
        .px(20.0)
        .pt(18.0)
        .pb(12.0)
        .gap(10.0)
        .center_y()
        .child(back_btn)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .shrink()
                .child(el().size(10.0, 10.0).radius(5.0).fill(dot_color.ink()))
                .child(
                    rune::text(tag_name)
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text)
                        .truncate(),
                )
                .child(
                    rune_settings::chip()
                        .fill(p.surface_overlay.ink())
                        .border(1.0, p.border_subtle.ink())
                        .child(txt(count_label, TYPE_MICRO, p.text_secondary.ink())),
                ),
        )
        .child(el().grow(1.0))
        .child(filter_box)
        .child(manage_btn);

    let body: El = if tagged_paths.is_empty() {
        let (title, hint) = if query.is_empty() {
            (t("tags.empty_title"), Some(t("tags.empty_hint")))
        } else {
            (t("tags.filter.empty"), None)
        };
        crate::views::files::empty::empty_pane(&p, &icons::TAG, title, hint).key("tags/empty")
    } else {
        let mut list = col().key("tags/list").w_full().px(20.0).pb(20.0).gap(4.0);
        let active_tag_owned = tag_id.to_owned();
        for path in tagged_paths {
            let is_dir = path.is_dir();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| path.display().to_string());
            let parent = path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let nav_target = if is_dir {
                path.clone()
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| path.clone())
            };
            let untag_path = path.clone();
            let untag_id = active_tag_owned.clone();
            let row_key = format!("tags/item/{}", path.display());
            let icon = if is_dir {
                &icons::FOLDER
            } else {
                &icons::DOCUMENT
            };

            let mut item_dots = row().gap(4.0).center_y().a11y_hidden();
            for item_tag in s.tags.library.tags_for(&path) {
                if let Some(c) = theme::Color::parse_hex(&item_tag.color) {
                    item_dots = item_dots.child(
                        el().size(8.0, 8.0)
                            .radius(4.0)
                            .fill(c.ink())
                            .border(1.0, p.bg.ink().alpha(0.5)),
                    );
                }
            }

            let item = row()
                .key(row_key)
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .radius(theme::RADIUS_MD)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border_subtle.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focusable(true)
                .role("button")
                .label(name.clone())
                .help(path.display().to_string())
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut AppState, _: &mut Tx| {
                    exit(s);
                    s.navigate(nav_target.display().to_string());
                })
                .child(glyph(icon, 16.0, p.text_secondary.ink()))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(txt(name, TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate())
                        .child(txt(parent, TYPE_CAPTION, p.text_muted.ink()).truncate()),
                )
                .child(item_dots)
                .child(
                    row()
                        .key(format!("tags/untag/{}", path.display()))
                        .size(24.0, 24.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .label(t("tags.remove"))
                        .help(t("tags.remove"))
                        .hover_fill(p.surface_active.ink())
                        .focus_ring(1.5, 1.0, p.focus_ring.ink())
                        .on_press(move |s: &mut AppState, _: &mut Tx| {
                            toggle_tag_on_paths(s, std::slice::from_ref(&untag_path), &untag_id);
                        })
                        .child(glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
                );
            list = list.child(item);
        }
        col()
            .grow(1.0)
            .w_full()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
            .scroll_bar_styled(p.scroll_bar_style())
    };

    col()
        .key("tags/view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(theme::window_fill(p.bg).ink())
        .child(header)
        .child(super::super::hairline(p.border_subtle.ink()))
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!(r"C:\tmp\cajonera-tags-ui\{name}"))
        } else {
            PathBuf::from(format!("/tmp/cajonera-tags-ui/{name}"))
        }
    }

    #[test]
    fn install_and_rebuild_sections_populate_rows() {
        let mut s = AppState::default();
        let mut lib = TagLibrary::with_defaults();
        let folder = test_folder("docs");
        lib.toggle_tag(&folder, "blue");

        let mut recents = RecentFolders::default();
        recents.record(&folder);

        install(&mut s, lib, recents);

        let tags_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == TAGS_SECTION_ID)
            .expect("tags section present");
        assert_eq!(tags_sec.rows.len(), 6);
        let blue = tags_sec
            .rows
            .iter()
            .find(|row| row.id == "tags:blue")
            .expect("blue row present");
        assert_eq!(blue.tag_color.as_deref(), Some("#3B82F6"));
        assert_eq!(blue.detail.as_deref(), Some("1"));

        let recents_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == RECENTS_SECTION_ID)
            .expect("recents section present");
        assert_eq!(recents_sec.rows.len(), 1);
        assert_eq!(recents_sec.rows[0].label, "docs");
        assert_eq!(
            recents_sec.rows[0].id,
            format!("{ROW_RECENT_PREFIX}{}", folder.display())
        );
    }

    #[test]
    fn dropping_a_mixed_selection_twice_only_adds_the_target_tag() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let paths = [test_folder("docs"), test_folder("note.txt")];
        s.tags.library.set_tag(&paths[0], "red", true);
        s.tags.library.set_tag(&paths[1], "blue", true);
        for _ in 0..2 {
            assign_tag_on_paths(&mut s, &paths, "red");
            assert_eq!(s.tags.library.count_for_tag("red"), 2);
            assert!(s.tags.library.has_tag(&paths[1], "blue"));
        }
    }

    #[test]
    fn toggle_tag_on_paths_updates_counts_with_batch_semantics() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let a = test_folder("a");
        let b = test_folder("b");

        toggle_tag_on_paths(&mut s, std::slice::from_ref(&a), "red");
        assert_eq!(s.tags.library.count_for_tag("red"), 1);

        // Selecting both `a` (tagged) and `b` (untagged) tags both.
        toggle_tag_on_paths(&mut s, &[a.clone(), b.clone()], "red");
        assert_eq!(s.tags.library.count_for_tag("red"), 2);

        // Selecting both when both are tagged removes from both.
        toggle_tag_on_paths(&mut s, &[a, b], "red");
        assert_eq!(s.tags.library.count_for_tag("red"), 0);
    }

    #[test]
    fn a_renamed_file_and_a_moved_folder_keep_their_tags() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let (file, folder) = (test_folder("a.txt"), test_folder("docs"));
        let inside = folder.join("b.txt");
        toggle_tag_on_paths(&mut s, &[file.clone(), inside.clone()], "red");

        let (new_file, new_folder) = (test_folder("z.txt"), test_folder("papers"));
        for moved in [
            cajonera_core::UiEvent::FilesMoved(vec![(file.clone(), new_file.clone())]),
            cajonera_core::UiEvent::FoldersMoved(vec![(folder, new_folder.clone())]),
        ] {
            assert!(crate::poll::apply_event(&mut s, moved));
        }

        assert!(s.tags.library.has_tag(&new_file, "red"));
        assert!(s.tags.library.has_tag(&new_folder.join("b.txt"), "red"));
        assert!(!s.tags.library.has_tag(&file, "red"));
        assert!(!s.tags.library.has_tag(&inside, "red"));
    }

    #[test]
    fn create_update_delete_and_reset_tags_work() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let id = create_tag(&mut s, "Invoices", "#ec4899").expect("created");
        assert_eq!(s.tags.library.tag(&id).unwrap().color, "#EC4899");
        assert!(update_tag(&mut s, &id, "Taxes", "#14b8a6"));
        assert_eq!(s.tags.library.tag(&id).unwrap().name, "Taxes");
        assert_eq!(s.tags.library.tag(&id).unwrap().color, "#14B8A6");
        assert!(delete_tag(&mut s, &id));
        assert!(s.tags.library.tag(&id).is_none());

        delete_tag(&mut s, "red");
        assert_eq!(s.tags.library.tags().len(), 5);
        reset_defaults(&mut s);
        assert_eq!(s.tags.library.tags().len(), 6);
    }

    #[test]
    fn record_and_remove_recent_update_sidebar() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let first = test_folder("first");
        let second = test_folder("second");

        record_recent(&mut s, &first);
        record_recent(&mut s, &second);
        assert_eq!(s.tags.recents.paths(), &[second.clone(), first.clone()]);

        let recents_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == RECENTS_SECTION_ID)
            .expect("recents section");
        assert_eq!(recents_sec.rows.len(), 2);
        assert_eq!(recents_sec.rows[0].label, "second");

        remove_recent(&mut s, &second);
        assert_eq!(s.tags.recents.paths(), &[first]);
        let recents_sec = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == RECENTS_SECTION_ID)
            .expect("recents section");
        assert_eq!(recents_sec.rows.len(), 1);
        assert_eq!(recents_sec.rows[0].label, "first");
    }
}
