//! Color Tags and Recent Folders sidebar sections and the Tags main-pane view.
//!
//! All persistence uses [`cajonera_core::tags::TagStore`] and
//! [`cajonera_core::tags::RecentsStore`] (atomic JSON writes).

use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::config::sidebar::{RECENTS_SECTION_ID, TAGS_SECTION_ID};
use cajonera_core::tags::{RecentFolders, RecentsStore, TagLibrary, TagStore};
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY_MEDIUM, TYPE_CAPTION, TYPE_MICRO, TYPE_SMALL};
use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};
use crate::views::{Ink, glyph, icons, txt};

/// Sidebar row id prefix for color tag rows.
pub const ROW_TAG_PREFIX: &str = "tags:";
/// Sidebar row id prefix for recent folder rows.
pub const ROW_RECENT_PREFIX: &str = "recent:";

/// Live Tags and Recents UI state owned by [`AppState`].
#[derive(Default)]
pub struct TagsUi {
    /// Active tag id shown in the main pane, if any.
    pub active_tag: Option<String>,
    /// Loaded color tag definitions and path assignments.
    pub library: TagLibrary,
    /// Loaded recent folders LRU list.
    pub recents: RecentFolders,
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
                color_dot: Some(tag.color.clone()),
                badge: (count > 0).then_some(count as u32),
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
    s.tags.active_tag = Some(tag_id.to_owned());
    s.shell.sidebar.active = Some(row_id.to_owned());
}

/// Exit the Tags view and restore the sidebar active highlight to the active pane path.
pub fn exit(s: &mut AppState) {
    if s.tags.active_tag.take().is_none() {
        return;
    }
    if let Some(path) = s
        .workspace
        .active_pane()
        .map(|pane| pane.nav.current.display().to_string())
    {
        s.shell.sidebar.active = Some(path);
    }
}

/// Toggle `tag_id` on each path in `paths`, persist the library, and rebuild sections.
pub fn toggle_tag_on_paths(s: &mut AppState, paths: &[PathBuf], tag_id: &str) {
    if paths.is_empty() || s.tags.library.tag(tag_id).is_none() {
        return;
    }
    for path in paths {
        s.tags.library.toggle_tag(path, tag_id);
    }
    persist_tags(s);
    rebuild_sections(s);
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

fn persist_tags(s: &mut AppState) {
    if let Some(paths) = &s.paths {
        let store = TagStore::new(paths.tags_file());
        if let Err(err) = store.save(&s.tags.library) {
            s.push_toast(ToastLevel::Error, err);
        }
    }
}

fn persist_recents(s: &mut AppState) {
    if let Some(paths) = &s.paths {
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
    let tagged_paths = s.tags.library.paths_for_tag(tag_id);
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
        .child(el().grow(1.0));

    let body: El = if tagged_paths.is_empty() {
        col()
            .key("tags/empty")
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .px(32.0)
            .child(glyph(&icons::TAG, 28.0, p.text_muted.ink()))
            .child(txt(
                t("tags.empty_title"),
                TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            ))
            .child(txt(
                t("tags.empty_hint"),
                TYPE_SMALL,
                p.text_secondary.ink(),
            ))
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
        assert_eq!(blue.badge, Some(1));
        assert_eq!(blue.color_dot.as_deref(), Some("#3B82F6"));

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
    fn toggle_tag_on_paths_updates_counts() {
        let mut s = AppState::default();
        install(
            &mut s,
            TagLibrary::with_defaults(),
            RecentFolders::default(),
        );
        let a = test_folder("a");
        let b = test_folder("b");

        toggle_tag_on_paths(&mut s, &[a.clone(), b], "red");
        assert_eq!(s.tags.library.count_for_tag("red"), 2);
        let red_badge = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|sec| sec.id == TAGS_SECTION_ID)
            .and_then(|sec| sec.rows.iter().find(|r| r.id == "tags:red"))
            .and_then(|r| r.badge);
        assert_eq!(red_badge, Some(2));

        toggle_tag_on_paths(&mut s, &[a], "red");
        assert_eq!(s.tags.library.count_for_tag("red"), 1);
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
