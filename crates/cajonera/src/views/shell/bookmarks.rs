//! Bookmarks view, sidebar section, modal dialogs, and non-blocking preview worker.
//!
//! All disk persistence uses [`cajonera_core::bookmarks::BookmarkStore`] (atomic JSON
//! writes), and all OpenGraph/favicon fetches + browser launches run strictly off the
//! UI thread via `rune::task::spawn_reply`.

use std::collections::{HashMap, HashSet};

use cajonera_core::ToastLevel;
use cajonera_core::bookmarks::{
    Bookmark, BookmarkDraft, BookmarkLibrary, BookmarkPreviewCache, BookmarkStore,
    DEFAULT_COLLECTION, PreviewOutcome, SystemPreviewFetcher,
};
use rune::task::Reply;
use rune::{El, Pixels, ScrollSpec, SurfaceFit, TextEdit, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::{self, t, t_args};
use crate::state::AppState;
use crate::theme::{
    self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_CAPTION, TYPE_MICRO, TYPE_SMALL, TYPE_SMALL_MEDIUM,
};
use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};
use crate::views::{Ink, glyph, icons, txt};

/// Sidebar section id for Bookmarks.
pub const SECTION_ID: &str = "bookmarks";
/// Sidebar row id for "All Bookmarks".
pub const ROW_ALL: &str = "bookmarks:all";
/// Sidebar row id prefix for individual collections.
pub const ROW_COL_PREFIX: &str = "bookmarks:col:";

/// Display layout inside the Bookmarks main pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BookmarkLayout {
    #[default]
    Grid,
    List,
}

/// Modal form for adding or editing a bookmark.
#[derive(Clone, Debug, Default)]
pub struct BookmarkDialog {
    pub editing_id: Option<String>,
    pub url: TextEdit,
    pub title: TextEdit,
    pub collection: TextEdit,
    pub note: TextEdit,
    pub tags: TextEdit,
    pub error: Option<String>,
}

/// Modal picker for moving a bookmark to an existing or new collection.
#[derive(Clone, Debug, Default)]
pub struct MoveBookmarkDialog {
    pub bookmark_id: String,
    pub bookmark_title: String,
    pub new_collection: TextEdit,
    pub error: Option<String>,
}

/// Modal form for creating or renaming a collection.
#[derive(Clone, Debug, Default)]
pub struct CollectionDialog {
    pub renaming: Option<String>,
    pub name: TextEdit,
    pub error: Option<String>,
}

/// Background preview load/fetch output.
pub struct PreviewJobResult {
    pub bookmark_id: String,
    pub hash: Option<String>,
    pub pixels: Option<Pixels>,
}

/// Live Bookmarks UI state owned by [`AppState`].
#[derive(Default)]
pub struct BookmarksUi {
    /// Whether the Bookmarks view is currently shown in the main pane.
    pub active: bool,
    /// Active collection filter (`None` = All Bookmarks).
    pub selected_collection: Option<String>,
    /// Loaded bookmark library.
    pub library: BookmarkLibrary,
    /// Grid or list presentation.
    pub layout: BookmarkLayout,
    /// Quick filter text input inside the Bookmarks view.
    pub filter: TextEdit,
    /// Add/Edit bookmark modal dialog.
    pub dialog: Option<BookmarkDialog>,
    /// Move-to-collection modal dialog.
    pub move_dialog: Option<MoveBookmarkDialog>,
    /// New/Rename collection modal dialog.
    pub collection_dialog: Option<CollectionDialog>,
    /// Decoded preview images keyed by `preview_hash`.
    pub previews: HashMap<String, Pixels>,
    /// Bookmark ids whose preview fetch has already been attempted this session.
    pub attempted_fetch: HashSet<String>,
    /// In-flight background preview decode/fetch job.
    pub preview_job: Option<Reply<PreviewJobResult>>,
    /// In-flight background browser launch job.
    pub open_url_job: Option<Reply<Result<(), String>>>,
}

impl BookmarksUi {
    /// Sidebar row id corresponding to the current bookmark selection.
    pub fn active_sidebar_row_id(&self) -> String {
        match &self.selected_collection {
            Some(col) => format!("{ROW_COL_PREFIX}{col}"),
            None => ROW_ALL.to_owned(),
        }
    }

    /// Close any open bookmark modal dialog. Returns true if one was closed.
    pub fn dismiss_dialog(&mut self) -> bool {
        self.dialog.take().is_some()
            || self.move_dialog.take().is_some()
            || self.collection_dialog.take().is_some()
    }
}

/// Install the bookmark library loaded at startup and populate the sidebar section.
pub fn install(s: &mut AppState, library: BookmarkLibrary) {
    s.bookmarks.library = library;
    rebuild_section(s);
}

/// Rebuild the sidebar's Bookmarks section from the in-memory library,
/// preserving its collapsed state.
pub fn rebuild_section(s: &mut AppState) {
    let mut rows = Vec::new();
    rows.push(SidebarRowView {
        id: ROW_ALL.into(),
        label: t("bookmarks.all"),
        glyph: SidebarGlyph::Bookmark,
        ..SidebarRowView::default()
    });
    for (name, _) in s.bookmarks.library.collections_with_counts() {
        rows.push(SidebarRowView {
            id: format!("{ROW_COL_PREFIX}{name}"),
            label: name,
            glyph: SidebarGlyph::BookmarkCollection,
            ..SidebarRowView::default()
        });
    }

    let icon = super::sidebar_sections::resolved_view_icon(s, SECTION_ID);
    let color = super::sidebar_sections::section_color(s, SECTION_ID);
    let hidden = super::sidebar_sections::is_view_hidden(s, SECTION_ID);
    let collapsed = super::sidebar_sections::is_view_collapsed(s, SECTION_ID);

    let sections = &mut s.shell.sidebar.sections;
    if let Some(section) = sections.iter_mut().find(|sec| sec.id == SECTION_ID) {
        section.title = t("nav.sidebar.bookmarks");
        section.icon = icon;
        section.color = color;
        section.hidden = hidden;
        section.collapsed = collapsed;
        section.rows = rows;
    } else {
        let insert_at = sections
            .iter()
            .position(|sec| sec.id == "devices")
            .unwrap_or(sections.len());
        sections.insert(
            insert_at,
            SidebarSectionView {
                id: SECTION_ID.into(),
                title: t("nav.sidebar.bookmarks"),
                icon,
                color,
                hidden,
                collapsed,
                rows,
            },
        );
    }
    super::sidebar_sections::apply_section_order(s);

    if s.bookmarks.active {
        s.shell.sidebar.active = Some(s.bookmarks.active_sidebar_row_id());
    }
}

/// Activate the Bookmarks view when a sidebar row in the Bookmarks section is pressed.
pub fn activate_sidebar_row(s: &mut AppState, row_id: &str) {
    super::tags::exit(s);
    s.bookmarks.active = true;
    if let Some(col) = row_id.strip_prefix(ROW_COL_PREFIX) {
        s.bookmarks.selected_collection = Some(col.to_owned());
    } else {
        s.bookmarks.selected_collection = None;
    }
    s.shell.sidebar.active = Some(s.bookmarks.active_sidebar_row_id());
    schedule_next_preview(s);
}

/// Exit the Bookmarks view and return to the active file pane.
pub fn exit(s: &mut AppState) {
    if !s.bookmarks.active {
        return;
    }
    s.bookmarks.active = false;
    s.bookmarks.dismiss_dialog();
    if let Some(path) = s
        .workspace
        .active_pane()
        .map(|pane| pane.nav.current.display().to_string())
    {
        s.shell.sidebar.active = Some(path);
    }
}

/// Open the context menu for the "All Bookmarks" row in the sidebar.
pub fn open_all_bookmarks_menu(s: &mut AppState, point: (f32, f32), trigger: String, tx: &mut Tx) {
    let items = vec![
        MenuItemView::new("add-bookmark", t("bookmarks.add")).action(MenuCmd::AddBookmark),
        MenuItemView::new("new-collection", t("bookmarks.new_collection"))
            .action(MenuCmd::NewBookmarkCollection),
        MenuItemView::separator(),
        MenuItemView::new("customize-bookmarks", t("sidebar.customize_section"))
            .action(MenuCmd::SidebarProperties)
            .arg(SECTION_ID),
    ];
    tx.focus_when_shown("menu/add-bookmark", true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

/// Open the context menu for a bookmark collection row in the sidebar.
pub fn open_collection_menu(
    s: &mut AppState,
    collection: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let items = vec![
        MenuItemView::new("add-bookmark", t("bookmarks.add"))
            .action(MenuCmd::AddBookmark)
            .arg(collection.clone()),
        MenuItemView::new("new-collection", t("bookmarks.new_collection"))
            .action(MenuCmd::NewBookmarkCollection),
        MenuItemView::separator(),
        MenuItemView::new("rename-collection", t("bookmarks.rename_collection"))
            .action(MenuCmd::RenameBookmarkCollection)
            .arg(collection.clone()),
        MenuItemView::separator(),
        MenuItemView {
            danger: true,
            ..MenuItemView::new("delete-collection", t("bookmarks.delete_collection"))
                .action(MenuCmd::DeleteBookmarkCollection)
                .arg(collection)
        },
    ];
    tx.focus_when_shown("menu/add-bookmark", true);
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

/// Open the Add Bookmark modal dialog, pre-filling the active collection if any.
pub fn open_add_dialog(s: &mut AppState) {
    let default_col = s
        .bookmarks
        .selected_collection
        .clone()
        .unwrap_or_else(|| DEFAULT_COLLECTION.to_owned());
    s.bookmarks.dialog = Some(BookmarkDialog {
        editing_id: None,
        url: TextEdit::default(),
        title: TextEdit::default(),
        collection: TextEdit::new(default_col),
        note: TextEdit::default(),
        tags: TextEdit::default(),
        error: None,
    });
}

/// Open the Edit Bookmark modal dialog pre-filled with an existing bookmark.
pub fn open_edit_dialog(s: &mut AppState, id: &str) {
    let Some(bm) = s.bookmarks.library.get(id).cloned() else {
        return;
    };
    s.bookmarks.dialog = Some(BookmarkDialog {
        editing_id: Some(bm.id),
        url: TextEdit::new(bm.url),
        title: TextEdit::new(bm.title),
        collection: TextEdit::new(bm.collection),
        note: TextEdit::new(bm.note.unwrap_or_default()),
        tags: TextEdit::new(bm.tags.join(", ")),
        error: None,
    });
}

/// Open the Move-to-Collection modal dialog for a bookmark.
pub fn open_move_dialog(s: &mut AppState, id: &str) {
    let Some(bm) = s.bookmarks.library.get(id).cloned() else {
        return;
    };
    s.bookmarks.move_dialog = Some(MoveBookmarkDialog {
        bookmark_id: bm.id,
        bookmark_title: bm.title,
        new_collection: TextEdit::default(),
        error: None,
    });
}

/// Open the New Collection modal dialog.
pub fn open_new_collection_dialog(s: &mut AppState) {
    s.bookmarks.collection_dialog = Some(CollectionDialog {
        renaming: None,
        name: TextEdit::default(),
        error: None,
    });
}

/// Open the Rename Collection modal dialog.
pub fn open_rename_collection_dialog(s: &mut AppState, old_name: String) {
    s.bookmarks.collection_dialog = Some(CollectionDialog {
        renaming: Some(old_name.clone()),
        name: TextEdit::new(old_name),
        error: None,
    });
}

/// Delete a collection (re-homing its bookmarks to the default collection).
pub fn delete_collection(s: &mut AppState, name: &str) {
    let target = if name.eq_ignore_ascii_case(DEFAULT_COLLECTION) {
        None
    } else {
        Some(DEFAULT_COLLECTION)
    };
    if s.bookmarks.library.delete_collection(name, target).is_ok() {
        if s.bookmarks
            .selected_collection
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(name))
        {
            s.bookmarks.selected_collection = None;
        }
        persist(s);
    }
}

fn persist(s: &mut AppState) {
    if let Some(paths) = &s.paths {
        let store = BookmarkStore::new(paths.bookmarks_file());
        if let Err(err) = store.save(&s.bookmarks.library) {
            s.push_toast(ToastLevel::Error, err.to_string());
        }
    }
    rebuild_section(s);
}

fn commit_bookmark_dialog(s: &mut AppState) {
    let Some(dialog) = s.bookmarks.dialog.as_ref() else {
        return;
    };
    let editing_id = dialog.editing_id.clone();
    let draft = BookmarkDraft {
        url: dialog.url.text.clone(),
        title: dialog.title.text.clone(),
        collection: dialog.collection.text.clone(),
        note: Some(dialog.note.text.clone()),
        tags: vec![dialog.tags.text.clone()],
    };

    let result = match editing_id {
        Some(ref id) => s.bookmarks.library.update_bookmark(id, draft),
        None => s.bookmarks.library.add_bookmark(draft),
    };

    match result {
        Ok(saved) => {
            s.bookmarks.attempted_fetch.remove(&saved.id);
            s.bookmarks.dialog = None;
            persist(s);
            s.push_toast(ToastLevel::Success, t("bookmarks.saved"));
            schedule_next_preview(s);
        }
        Err(err) => {
            if let Some(dialog) = s.bookmarks.dialog.as_mut() {
                dialog.error = Some(err.to_string());
            }
        }
    }
}

fn commit_move_bookmark(s: &mut AppState, target_collection: String) {
    let Some(id) = s
        .bookmarks
        .move_dialog
        .as_ref()
        .map(|d| d.bookmark_id.clone())
    else {
        return;
    };
    match s.bookmarks.library.move_bookmark(&id, &target_collection) {
        Ok(col) => {
            s.bookmarks.move_dialog = None;
            persist(s);
            s.push_toast(
                ToastLevel::Success,
                t_args("bookmarks.moved", &[("collection", col)]),
            );
        }
        Err(err) => {
            if let Some(dialog) = s.bookmarks.move_dialog.as_mut() {
                dialog.error = Some(err.to_string());
            }
        }
    }
}

fn commit_collection_dialog(s: &mut AppState) {
    let Some(dialog) = s.bookmarks.collection_dialog.as_ref() else {
        return;
    };
    let renaming = dialog.renaming.clone();
    let name = dialog.name.text.clone();
    let result = match renaming {
        Some(ref old) => s.bookmarks.library.rename_collection(old, &name),
        None => s.bookmarks.library.create_collection(&name),
    };
    match result {
        Ok(clean) => {
            if let Some(old) = renaming
                && s.bookmarks
                    .selected_collection
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&old))
            {
                s.bookmarks.selected_collection = Some(clean);
            }
            s.bookmarks.collection_dialog = None;
            persist(s);
        }
        Err(err) => {
            if let Some(dialog) = s.bookmarks.collection_dialog.as_mut() {
                dialog.error = Some(err.to_string());
            }
        }
    }
}

fn delete_bookmark(s: &mut AppState, id: &str) {
    if s.bookmarks.library.delete_bookmark(id) {
        s.bookmarks.attempted_fetch.remove(id);
        persist(s);
        s.push_toast(ToastLevel::Success, t("bookmarks.deleted"));
    }
}

fn open_bookmark_url(s: &mut AppState, url: String) {
    if s.bookmarks.open_url_job.is_some() {
        return;
    }
    match rune::task::spawn_reply("bookmark-open-url", s.wake.clone(), move || {
        cajonera_core::platform::open_url(&url).map_err(|e| e.to_string())
    }) {
        Ok(job) => s.bookmarks.open_url_job = Some(job),
        Err(err) => {
            s.push_toast(
                ToastLevel::Error,
                t_args("bookmarks.open_failed", &[("error", err.to_string())]),
            );
        }
    }
}

/// Poll in-flight background browser launches and preview image fetch/decode jobs.
pub fn poll(s: &mut AppState) -> bool {
    let mut changed = false;

    if let Some(reply) = s.bookmarks.open_url_job.as_mut().and_then(Reply::take) {
        s.bookmarks.open_url_job = None;
        if let Err(err) = reply.unwrap_or_else(|e| Err(e.to_string())) {
            s.push_toast(
                ToastLevel::Error,
                t_args("bookmarks.open_failed", &[("error", err)]),
            );
            changed = true;
        }
    }

    if let Some(reply) = s.bookmarks.preview_job.as_mut().and_then(Reply::take) {
        s.bookmarks.preview_job = None;
        if let Ok(result) = reply
            && let (Some(hash), Some(pixels)) = (result.hash.clone(), result.pixels)
        {
            s.bookmarks.previews.insert(hash.clone(), pixels);
            if s.bookmarks
                .library
                .set_preview_hash(&result.bookmark_id, Some(hash))
            {
                persist(s);
            }
            changed = true;
        }
        if s.bookmarks.active {
            schedule_next_preview(s);
        }
    }

    changed
}

/// Spawn one background preview decode/fetch job for the next visible bookmark
/// that has not been loaded or attempted yet. Strictly non-blocking.
fn schedule_next_preview(s: &mut AppState) {
    if !s.bookmarks.active || s.bookmarks.preview_job.is_some() {
        return;
    }
    let Some(cache_dir) = s.paths.as_ref().map(|p| p.bookmarks_cache_dir()) else {
        return;
    };

    let next_target = s
        .bookmarks
        .library
        .filter(
            s.bookmarks.selected_collection.as_deref(),
            &s.bookmarks.filter.text,
        )
        .into_iter()
        .find(|bm| {
            let has_pixels = bm
                .preview_hash
                .as_deref()
                .is_some_and(|h| s.bookmarks.previews.contains_key(h));
            !has_pixels && !s.bookmarks.attempted_fetch.contains(&bm.id)
        })
        .cloned();

    let Some(bm) = next_target else {
        return;
    };
    s.bookmarks.attempted_fetch.insert(bm.id.clone());

    let bookmark_id = bm.id;
    let url = bm.url;
    let existing_hash = bm.preview_hash;

    if let Ok(job) = rune::task::spawn_reply("bookmark-preview", s.wake.clone(), move || {
        let cache = BookmarkPreviewCache::new(cache_dir);
        if let Some(hash) = existing_hash
            && let Some(bytes) = cache.read_cached(&hash)
            && let Some(pixels) = decode_png_pixels(&bytes)
        {
            return PreviewJobResult {
                bookmark_id,
                hash: Some(hash),
                pixels: Some(pixels),
            };
        }
        match cache.fetch_and_cache(&url, &SystemPreviewFetcher) {
            PreviewOutcome::Cached { hash, png_bytes } => PreviewJobResult {
                bookmark_id,
                hash: Some(hash),
                pixels: decode_png_pixels(&png_bytes),
            },
            PreviewOutcome::Fallback => PreviewJobResult {
                bookmark_id,
                hash: None,
                pixels: None,
            },
        }
    }) {
        s.bookmarks.preview_job = Some(job);
    }
}

fn decode_png_pixels(bytes: &[u8]) -> Option<Pixels> {
    let (width, height, rgba) = rune::image::png_rgba_bytes(bytes)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some(Pixels::from_rgba(width, height, rgba))
}

// ---- Settings-aligned visual primitives ---------------------------------------------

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

/// Settings-style button (matches `rune_settings` Cancel / OK buttons).
fn settings_button(
    label: String,
    appearance: theme::Appearance,
    primary: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = appearance.palette();
    let (bg, border, fg, hover) = if primary {
        (
            p.accent.ink().alpha(0.18),
            p.accent.ink(),
            p.text_primary.ink(),
            p.accent.ink().alpha(0.28),
        )
    } else {
        (
            p.surface_overlay.ink(),
            p.border.ink(),
            p.text_primary.ink(),
            p.surface_hover.ink(),
        )
    };
    row()
        .h(30.0)
        .min_w(64.0)
        .px(11.0)
        .center()
        .radius(7.0)
        .fill(bg)
        .border(1.0, border)
        .focusable(true)
        .role("button")
        .label(label.clone())
        .hover_fill(hover)
        .press_fill(p.surface_active.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_SMALL_MEDIUM, fg))
}

/// Vertically centred single-line input box (same optical centering as `toolbar::search_field`).
fn centered_input(
    container_key: &'static str,
    input: El,
    leading_icon: Option<&'static rune::Icon>,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let mut box_row = row()
        .key(container_key)
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink());
    if let Some(ic) = leading_icon {
        box_row = box_row.child(glyph(ic, 13.0, p.text_muted.ink()));
    }
    box_row.child(
        input
            .grow(1.0)
            .min_w(0.0)
            .h(22.0)
            .pt(2.0)
            .single_line()
            .color(p.text_primary.ink())
            .focus_ring(1.0, 1.0, p.focus_ring.ink()),
    )
}

// ---- Main pane view -----------------------------------------------------------------

/// Render the Bookmarks main pane styled consistently with Cajonera's settings panels.
pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let bm = &s.bookmarks;
    let filtered: Vec<Bookmark> = bm
        .library
        .filter(bm.selected_collection.as_deref(), &bm.filter.text)
        .into_iter()
        .cloned()
        .collect();

    let heading = bm
        .selected_collection
        .clone()
        .unwrap_or_else(|| t("bookmarks.all"));
    let count_label = i18n::plural("bookmarks.count", filtered.len() as u64);

    let filter_box = centered_input(
        "bookmarks/filter/box",
        rune::text_input(&bm.filter, TYPE_BODY.rune())
            .key("bookmarks/filter")
            .placeholder(t("bookmarks.filter_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.filter_placeholder"))
            .on_edit(|s: &mut AppState| &mut s.bookmarks.filter),
        Some(&icons::SEARCH),
        appearance,
    )
    .w(185.0)
    .min_w(120.0)
    .shrink();

    let seg_btn = |key: &'static str,
                   ic: &'static rune::Icon,
                   help: String,
                   active: bool,
                   layout: BookmarkLayout| {
        row()
            .key(key)
            .size(28.0, 26.0)
            .center()
            .radius(5.0)
            .fill(if active {
                p.accent.ink().alpha(0.18)
            } else {
                rune::Color::TRANSPARENT
            })
            .hover_fill(p.surface_hover.ink())
            .focusable(true)
            .role("button")
            .label(help.clone())
            .help(help)
            .focus_ring(1.5, 1.0, p.focus_ring.ink())
            .on_press(move |s: &mut AppState, _: &mut Tx| s.bookmarks.layout = layout)
            .child(glyph(
                ic,
                14.0,
                if active {
                    p.accent.ink()
                } else {
                    p.text_secondary.ink()
                },
            ))
    };

    let layout_switch = row()
        .h(30.0)
        .px(2.0)
        .gap(2.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .child(seg_btn(
            "bookmarks/layout/grid",
            &icons::GRID,
            t("bookmarks.view.grid"),
            bm.layout == BookmarkLayout::Grid,
            BookmarkLayout::Grid,
        ))
        .child(seg_btn(
            "bookmarks/layout/list",
            &icons::LIST,
            t("bookmarks.view.list"),
            bm.layout == BookmarkLayout::List,
            BookmarkLayout::List,
        ));

    let new_col_btn = settings_button(t("bookmarks.new_collection"), appearance, false, |s, _| {
        open_new_collection_dialog(s)
    })
    .key("bookmarks/new-collection");

    let add_btn = settings_button(t("bookmarks.add"), appearance, true, |s, _| {
        open_add_dialog(s)
    })
    .key("bookmarks/add");

    let back_btn = row()
        .key("bookmarks/back")
        .size(30.0, 30.0)
        .center()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .focusable(true)
        .role("button")
        .label(t("bookmarks.back_to_files"))
        .help(t("bookmarks.back_to_files"))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, _: &mut Tx| exit(s))
        .child(glyph(&icons::ARROW_LEFT, 14.0, p.text_primary.ink()));

    let header = row()
        .key("bookmarks/header")
        .w_full()
        .px(20.0)
        .pt(18.0)
        .pb(12.0)
        .gap(8.0)
        .center_y()
        .child(back_btn)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .shrink()
                .child(
                    rune::text(heading.clone())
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
        .child(layout_switch)
        .child(new_col_btn)
        .child(add_btn);

    let body = if filtered.is_empty() {
        empty_view(&bm.filter.text, appearance)
    } else {
        match bm.layout {
            BookmarkLayout::Grid => grid_view(s, &filtered, appearance),
            BookmarkLayout::List => list_view(s, &heading, &filtered, appearance),
        }
    };

    col()
        .key("bookmarks/view")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(theme::window_fill(p.surface).ink())
        .child(header)
        .child(body)
}

fn empty_view(filter_query: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let trimmed = filter_query.trim();
    let mut inner = col()
        .key("bookmarks/empty")
        .w_full()
        .center()
        .gap(10.0)
        .padding(36.0)
        .child(glyph(&icons::BOOKMARK, 32.0, p.text_muted.ink()));

    if !trimmed.is_empty() {
        inner = inner.child(
            rune::text(t_args(
                "bookmarks.no_results",
                &[("query", trimmed.to_owned())],
            ))
            .font(rune_settings::TITLE.family(look.family))
            .color(look.text),
        );
    } else {
        inner = inner
            .child(
                rune::text(t("bookmarks.empty.title"))
                    .font(rune_settings::TITLE.family(look.family))
                    .color(look.text),
            )
            .child(txt(t("bookmarks.empty.body"), TYPE_BODY, p.text_secondary.ink()).wrap())
            .child(
                settings_button(t("bookmarks.add"), appearance, true, |s, _| {
                    open_add_dialog(s)
                })
                .key("bookmarks/empty/add"),
            );
    }

    col()
        .w_full()
        .grow(1.0)
        .px(20.0)
        .pb(20.0)
        .child(rune_settings::card(look.surface, look.border, 1.0).child(inner))
}

fn grid_view(s: &AppState, items: &[Bookmark], appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let cols = if s.shell.narrow { 1 } else { 3 };
    let mut rows_col = col()
        .key("bookmarks/grid")
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0);

    for (row_idx, chunk) in items.chunks(cols).enumerate() {
        let mut line = row()
            .key(format!("bookmarks/grid/row/{row_idx}"))
            .w_full()
            .gap(12.0);
        for item in chunk {
            line = line.child(bookmark_card(s, item, appearance));
        }
        // Pad incomplete final row so cards keep uniform width.
        for pad in chunk.len()..cols {
            line = line.child(
                el().key(format!("bookmarks/grid/pad/{row_idx}/{pad}"))
                    .grow(1.0)
                    .min_w(0.0),
            );
        }
        rows_col = rows_col.child(line);
    }

    col()
        .key("bookmarks/scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows_col)
        .scroll_bar_styled(p.scroll_bar_style())
}

fn bookmark_card(s: &AppState, item: &Bookmark, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let domain = item.domain();
    let preview = item
        .preview_hash
        .as_deref()
        .and_then(|hash| s.bookmarks.previews.get(hash));

    let banner = if let Some(pixels) = preview {
        el().w_full()
            .h(96.0)
            .fill(p.surface_inset.ink())
            .pixels_fit(pixels, SurfaceFit::Fit)
    } else {
        fallback_banner(&domain, appearance)
    };

    let open_url = item.url.clone();
    let click_area = col()
        .key(format!("bookmarks/card/{}/open", item.id))
        .w_full()
        .focusable(true)
        .role("button")
        .label(item.title.clone())
        .help(item.url.clone())
        .hover_fill(p.surface_hover.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            open_bookmark_url(s, open_url.clone());
        })
        .child(banner)
        .child(rune_settings::divider(look.border))
        .child(
            col()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(3.0)
                .child(txt(item.title.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate())
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(glyph(&icons::GLOBE, 12.0, p.text_muted.ink()))
                        .child(
                            txt(domain, TYPE_SMALL, p.text_secondary.ink())
                                .shrink()
                                .truncate(),
                        ),
                ),
        );

    let mut card = col()
        .key(format!("bookmarks/card/{}", item.id))
        .grow(1.0)
        .min_w(0.0)
        .radius(12.0)
        .fill(look.surface)
        .border(1.0, look.border)
        .clip_soft(12.0)
        .child(click_area);

    if let Some(note) = &item.note {
        card = card.child(
            row()
                .w_full()
                .px(14.0)
                .pb(6.0)
                .child(txt(note.clone(), TYPE_CAPTION, p.text_muted.ink()).truncate()),
        );
    }

    let mut meta_row = row()
        .w_full()
        .px(14.0)
        .pb(10.0)
        .gap(6.0)
        .center_y()
        .child(collection_pill(&item.collection, appearance));
    for tag in item.tags.iter().take(2) {
        meta_row = meta_row.child(tag_pill(tag, appearance));
    }
    card = card.child(meta_row);

    card = card
        .child(rune_settings::divider(look.border))
        .child(card_actions(item, appearance));

    card
}

fn list_view(
    s: &AppState,
    section_title: &str,
    items: &[Bookmark],
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);

    let mut group = look.group(section_title).key("bookmarks/list");

    for item in items {
        let domain = item.domain();
        let preview = item
            .preview_hash
            .as_deref()
            .and_then(|hash| s.bookmarks.previews.get(hash));

        let thumb = if let Some(pixels) = preview {
            el().size(48.0, 32.0)
                .radius(6.0)
                .fill(p.surface_inset.ink())
                .pixels_fit(pixels, SurfaceFit::Fit)
        } else {
            row()
                .size(48.0, 32.0)
                .center()
                .radius(6.0)
                .fill(p.surface.ink())
                .border(1.0, p.border_subtle.ink())
                .child(glyph(&icons::GLOBE, 14.0, p.accent.ink()))
        };

        let open_url = item.url.clone();
        let info = row()
            .key(format!("bookmarks/row/{}/open", item.id))
            .grow(1.0)
            .min_w(0.0)
            .gap(12.0)
            .py(6.0)
            .center_y()
            .focusable(true)
            .role("button")
            .label(item.title.clone())
            .help(item.url.clone())
            .radius(6.0)
            .hover_fill(p.surface_hover.ink())
            .focus_ring(1.5, 1.0, p.focus_ring.ink())
            .on_press(move |s: &mut AppState, _: &mut Tx| {
                open_bookmark_url(s, open_url.clone());
            })
            .child(thumb)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        txt(item.title.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate(),
                    )
                    .child(
                        txt(
                            format!("{domain} · {}", item.url),
                            TYPE_CAPTION,
                            p.text_muted.ink(),
                        )
                        .truncate(),
                    ),
            );

        let line = row()
            .key(format!("bookmarks/row/{}", item.id))
            .w_full()
            .min_h(52.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .child(info)
            .child(collection_pill(&item.collection, appearance))
            .child(card_actions(item, appearance));

        group = group.child(rune_settings::divider(look.border)).child(line);
    }

    col()
        .key("bookmarks/scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(20.0).pb(20.0).child(group))
        .scroll_bar_styled(p.scroll_bar_style())
}

fn fallback_banner(domain: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let tint = match domain.bytes().fold(0u8, |acc, b| acc.wrapping_add(b)) % 4 {
        0 => (p.accent_muted, p.accent),
        1 => (p.info_muted, p.info),
        2 => (p.success_muted, p.success),
        _ => (p.warning_muted, p.warning),
    };
    let initial = domain
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "W".into());

    col()
        .w_full()
        .h(96.0)
        .center()
        .gap(5.0)
        .fill(tint.0.ink())
        .child(
            row()
                .size(32.0, 32.0)
                .center()
                .radius(8.0)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .child(txt(initial, TYPE_BODY_MEDIUM, tint.1.ink())),
        )
        .child(txt(domain.to_owned(), TYPE_MICRO, p.text_secondary.ink()).truncate())
}

fn collection_pill(name: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    rune_settings::chip()
        .fill(p.accent.ink().alpha(0.16))
        .child(txt(name.to_owned(), TYPE_MICRO, p.accent.ink()).truncate())
}

fn tag_pill(tag: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    rune_settings::chip()
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .child(txt(format!("#{tag}"), TYPE_MICRO, p.text_secondary.ink()).truncate())
}

fn card_actions(item: &Bookmark, appearance: theme::Appearance) -> El {
    let id_edit = item.id.clone();
    let id_move = item.id.clone();
    let id_del = item.id.clone();
    let url_open = item.url.clone();
    let url_copy = item.url.clone();

    row()
        .px(10.0)
        .py(6.0)
        .gap(4.0)
        .center_y()
        .child(action_chip(
            format!("bookmarks/action/{}/open", item.id),
            &icons::EXTERNAL_LINK,
            t("bookmarks.open"),
            false,
            appearance,
            move |s, _| open_bookmark_url(s, url_open.clone()),
        ))
        .child(action_chip(
            format!("bookmarks/action/{}/copy", item.id),
            &icons::CLIPBOARD,
            t("bookmarks.copy_url"),
            false,
            appearance,
            move |s, tx| {
                tx.copy(url_copy.clone());
                s.push_toast(ToastLevel::Success, t("bookmarks.copied"));
            },
        ))
        .child(action_chip(
            format!("bookmarks/action/{}/edit", item.id),
            &icons::EDIT,
            t("bookmarks.edit"),
            false,
            appearance,
            move |s, _| open_edit_dialog(s, &id_edit),
        ))
        .child(action_chip(
            format!("bookmarks/action/{}/move", item.id),
            &icons::FOLDER,
            t("bookmarks.move"),
            false,
            appearance,
            move |s, _| open_move_dialog(s, &id_move),
        ))
        .child(el().grow(1.0))
        .child(action_chip(
            format!("bookmarks/action/{}/delete", item.id),
            &icons::TRASH,
            t("bookmarks.delete"),
            true,
            appearance,
            move |s, _| delete_bookmark(s, &id_del),
        ))
}

fn action_chip(
    key: String,
    icon_ref: &'static rune::Icon,
    label: String,
    danger: bool,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = appearance.palette();
    let fg = if danger { p.danger } else { p.text_secondary };
    let hover = if danger {
        p.danger_muted
    } else {
        p.surface_hover
    };
    row()
        .key(key)
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .focusable(true)
        .role("button")
        .label(label.clone())
        .help(label)
        .hover_fill(hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(1.5, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(glyph(icon_ref, 14.0, fg.ink()))
}

// ---- Modal overlays -----------------------------------------------------------------

/// Render any active bookmark modal dialog (Add/Edit, Move, or Collection).
pub(super) fn overlays(s: &AppState, appearance: theme::Appearance) -> Option<El> {
    if let Some(dialog) = &s.bookmarks.dialog {
        return Some(bookmark_dialog_overlay(s, dialog, appearance));
    }
    if let Some(dialog) = &s.bookmarks.move_dialog {
        return Some(move_dialog_overlay(s, dialog, appearance));
    }
    if let Some(dialog) = &s.bookmarks.collection_dialog {
        return Some(collection_dialog_overlay(dialog, appearance));
    }
    None
}

fn modal_shell(
    key: &'static str,
    title: String,
    width: f32,
    appearance: theme::Appearance,
    on_close: impl Fn(&mut AppState) + 'static,
    body: El,
    footer: El,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    el().key(format!("overlay/{key}"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key(format!("overlay/{key}/scrim"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key(key)
                .w(width)
                .padding(20.0)
                .gap(14.0)
                .radius(12.0)
                .fill(look.background)
                .border(1.0, look.border)
                .role("dialog")
                .label(title.clone())
                .modal(true, on_close)
                .child(
                    rune::text(title)
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text),
                )
                .child(body)
                .child(rune_settings::divider(look.border))
                .child(footer),
        )
}

fn form_row(label: String, control: El, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .w_full()
        .min_h(44.0)
        .px(14.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .child(
            txt(label, TYPE_BODY, p.text_primary.ink())
                .w(92.0)
                .truncate(),
        )
        .child(control.grow(1.0).min_w(0.0))
}

fn bookmark_dialog_overlay(
    s: &AppState,
    dialog: &BookmarkDialog,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let title = if dialog.editing_id.is_some() {
        t("bookmarks.edit")
    } else {
        t("bookmarks.add")
    };

    let url_input = centered_input(
        "bookmark-dialog/url/box",
        rune::text_input(&dialog.url, TYPE_BODY.rune())
            .key("bookmark-dialog/url")
            .autofocus()
            .placeholder(t("bookmarks.field.url_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.field.url"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.dialog.as_mut()?.url))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_bookmark_dialog(s)),
        None,
        appearance,
    );

    let title_input = centered_input(
        "bookmark-dialog/title/box",
        rune::text_input(&dialog.title, TYPE_BODY.rune())
            .key("bookmark-dialog/title")
            .placeholder(t("bookmarks.field.title_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.field.title"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.dialog.as_mut()?.title))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_bookmark_dialog(s)),
        None,
        appearance,
    );

    let collection_input = centered_input(
        "bookmark-dialog/collection/box",
        rune::text_input(&dialog.collection, TYPE_BODY.rune())
            .key("bookmark-dialog/collection")
            .placeholder(t("bookmarks.collection_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.field.collection"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.dialog.as_mut()?.collection))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_bookmark_dialog(s)),
        None,
        appearance,
    );

    let note_input = centered_input(
        "bookmark-dialog/note/box",
        rune::text_input(&dialog.note, TYPE_BODY.rune())
            .key("bookmark-dialog/note")
            .placeholder(t("bookmarks.field.note_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.field.note"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.dialog.as_mut()?.note))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_bookmark_dialog(s)),
        None,
        appearance,
    );

    let tags_input = centered_input(
        "bookmark-dialog/tags/box",
        rune::text_input(&dialog.tags, TYPE_BODY.rune())
            .key("bookmark-dialog/tags")
            .placeholder(t("bookmarks.field.tags_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.field.tags"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.dialog.as_mut()?.tags))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_bookmark_dialog(s)),
        None,
        appearance,
    );

    let mut card = rune_settings::card(look.surface, look.border, 1.0)
        .child(form_row(t("bookmarks.field.url"), url_input, appearance))
        .child(rune_settings::divider(look.border))
        .child(form_row(
            t("bookmarks.field.title"),
            title_input,
            appearance,
        ))
        .child(rune_settings::divider(look.border))
        .child(form_row(
            t("bookmarks.field.collection"),
            collection_input,
            appearance,
        ));

    // Quick-pick chips for existing collections aligned under the collection input.
    let existing = s.bookmarks.library.collections_with_counts();
    if !existing.is_empty() {
        let mut pills = row()
            .w_full()
            .px(14.0)
            .pb(8.0)
            .gap(6.0)
            .center_y()
            .child(el().w(92.0 + 12.0));
        for (col_name, _) in existing.into_iter().take(4) {
            let pick = col_name.clone();
            let active = dialog.collection.text.eq_ignore_ascii_case(&col_name);
            pills = pills.child(
                rune_settings::chip()
                    .key(format!("bookmark-dialog/pick/{col_name}"))
                    .h(22.0)
                    .fill(if active {
                        p.accent.ink().alpha(0.18)
                    } else {
                        p.surface.ink()
                    })
                    .border(
                        1.0,
                        if active {
                            p.accent.ink()
                        } else {
                            p.border_subtle.ink()
                        },
                    )
                    .hover_fill(p.surface_hover.ink())
                    .focusable(true)
                    .role("button")
                    .label(col_name.clone())
                    .on_press(move |s: &mut AppState, _: &mut Tx| {
                        if let Some(d) = s.bookmarks.dialog.as_mut() {
                            d.collection = TextEdit::new(pick.clone());
                        }
                    })
                    .child(txt(
                        col_name,
                        TYPE_MICRO,
                        if active {
                            p.accent.ink()
                        } else {
                            p.text_secondary.ink()
                        },
                    )),
            );
        }
        card = card.child(pills);
    }

    card = card
        .child(rune_settings::divider(look.border))
        .child(form_row(t("bookmarks.field.note"), note_input, appearance))
        .child(rune_settings::divider(look.border))
        .child(form_row(t("bookmarks.field.tags"), tags_input, appearance));

    let mut body = col().w_full().gap(8.0).child(card);
    if let Some(err) = &dialog.error {
        body = body.child(txt(err.clone(), TYPE_SMALL, p.danger.ink()).wrap());
    }

    let cancel = settings_button(t("common.cancel"), appearance, false, |s, _| {
        s.bookmarks.dialog = None;
    })
    .key("bookmark-dialog/cancel");
    let save = settings_button(t("bookmarks.save"), appearance, true, |s, _| {
        commit_bookmark_dialog(s);
    })
    .key("bookmark-dialog/save")
    .default_button();

    let footer = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(save);

    modal_shell(
        "bookmark-dialog",
        title,
        520.0,
        appearance,
        |s: &mut AppState| s.bookmarks.dialog = None,
        body,
        footer,
    )
}

fn move_dialog_overlay(
    s: &AppState,
    dialog: &MoveBookmarkDialog,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);

    let mut card = rune_settings::card(look.surface, look.border, 1.0);
    let cols = s.bookmarks.library.collections_with_counts();
    for (idx, (name, count)) in cols.into_iter().enumerate() {
        if idx > 0 {
            card = card.child(rune_settings::divider(look.border));
        }
        let target = name.clone();
        card = card.child(
            row()
                .key(format!("move-dialog/col/{name}"))
                .w_full()
                .min_h(rune_settings::ROW_HEIGHT)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .hover_fill(p.surface_hover.ink())
                .focusable(true)
                .role("button")
                .label(name.clone())
                .on_press(move |s: &mut AppState, _: &mut Tx| {
                    commit_move_bookmark(s, target.clone());
                })
                .child(glyph(&icons::BOOKMARK, 14.0, p.accent.ink()))
                .child(txt(name, TYPE_BODY, p.text_primary.ink()).grow(1.0))
                .child(txt(count.to_string(), TYPE_MICRO, p.text_muted.ink())),
        );
    }

    let new_input = centered_input(
        "move-dialog/new/box",
        rune::text_input(&dialog.new_collection, TYPE_BODY.rune())
            .key("move-dialog/new")
            .autofocus()
            .placeholder(t("bookmarks.move.new_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.move.new_placeholder"))
            .on_edit_opt(|s: &mut AppState| {
                Some(&mut s.bookmarks.move_dialog.as_mut()?.new_collection)
            })
            .on_submit(|s: &mut AppState, _: &mut Tx| {
                if let Some(name) = s
                    .bookmarks
                    .move_dialog
                    .as_ref()
                    .map(|d| d.new_collection.text.clone())
                {
                    commit_move_bookmark(s, name);
                }
            }),
        None,
        appearance,
    );

    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(txt(
            dialog.bookmark_title.clone(),
            TYPE_SMALL,
            p.text_secondary.ink(),
        ))
        .child(card)
        .child(new_input);

    if let Some(err) = &dialog.error {
        body = body.child(txt(err.clone(), TYPE_SMALL, p.danger.ink()).wrap());
    }

    let cancel = settings_button(t("common.cancel"), appearance, false, |s, _| {
        s.bookmarks.move_dialog = None;
    })
    .key("move-dialog/cancel");
    let ok = settings_button(t("common.ok"), appearance, true, |s, _| {
        if let Some(name) = s
            .bookmarks
            .move_dialog
            .as_ref()
            .map(|d| d.new_collection.text.clone())
        {
            commit_move_bookmark(s, name);
        }
    })
    .key("move-dialog/ok")
    .default_button();

    let footer = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(ok);

    modal_shell(
        "move-bookmark-dialog",
        t("bookmarks.move.title"),
        420.0,
        appearance,
        |s: &mut AppState| s.bookmarks.move_dialog = None,
        body,
        footer,
    )
}

fn collection_dialog_overlay(dialog: &CollectionDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let title = if dialog.renaming.is_some() {
        t("bookmarks.rename_collection")
    } else {
        t("bookmarks.new_collection")
    };

    let input = centered_input(
        "collection-dialog/name/box",
        rune::text_input(&dialog.name, TYPE_BODY.rune())
            .key("collection-dialog/name")
            .autofocus()
            .placeholder(t("bookmarks.collection_placeholder"), p.text_muted.ink())
            .label(t("bookmarks.collection_placeholder"))
            .on_edit_opt(|s: &mut AppState| Some(&mut s.bookmarks.collection_dialog.as_mut()?.name))
            .on_submit(|s: &mut AppState, _: &mut Tx| commit_collection_dialog(s)),
        None,
        appearance,
    );

    let card = rune_settings::card(look.surface, look.border, 1.0).child(form_row(
        t("bookmarks.field.collection"),
        input,
        appearance,
    ));

    let mut body = col().w_full().gap(8.0).child(card);
    if let Some(err) = &dialog.error {
        body = body.child(txt(err.clone(), TYPE_SMALL, p.danger.ink()).wrap());
    }

    let cancel = settings_button(t("common.cancel"), appearance, false, |s, _| {
        s.bookmarks.collection_dialog = None;
    })
    .key("collection-dialog/cancel");
    let save = settings_button(t("bookmarks.save"), appearance, true, |s, _| {
        commit_collection_dialog(s);
    })
    .key("collection-dialog/save")
    .default_button();

    let footer = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(save);

    modal_shell(
        "collection-dialog",
        title,
        420.0,
        appearance,
        |s: &mut AppState| s.bookmarks.collection_dialog = None,
        body,
        footer,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use rune::{Env, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .name("bookmarks-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn bookmarks_sidebar_grid_list_and_dialog_render_in_dark_and_light() {
        on_big_stack(|| {
            for (mode, dark) in [(ThemeMode::Dark, true), (ThemeMode::Light, false)] {
                let mut state = AppState {
                    theme_mode: mode,
                    shell: crate::views::shell::ShellView::sample(),
                    ..Default::default()
                };

                let mut lib = BookmarkLibrary::default();
                lib.add_bookmark(BookmarkDraft {
                    url: "https://www.rust-lang.org".into(),
                    title: "Rust".into(),
                    collection: "Dev".into(),
                    note: Some("Systems programming".into()),
                    tags: vec!["rust".into()],
                })
                .unwrap();
                install(&mut state, lib);
                activate_sidebar_row(&mut state, ROW_ALL);

                let mut rt = Runtime::new(
                    state,
                    |s: &AppState, _| crate::views::shell::view(s, &s.shell),
                    (1180.0, 760.0),
                    Env::new(dark, 1.0),
                );
                let _ = rt.frame(0.0);
                for key in [
                    "sidebar/section/bookmarks",
                    "sidebar/row/bookmarks:all",
                    "sidebar/row/bookmarks:col:Dev",
                    "bookmarks/view",
                    "bookmarks/grid",
                ] {
                    assert!(rt.find(key).is_some(), "missing key {key}");
                }

                // Switch to List mode and open Add dialog via their real UI controls.
                rt.click("bookmarks/layout/list");
                let _ = rt.frame(0.016);
                assert!(rt.find("bookmarks/list").is_some());

                rt.click("bookmarks/add");
                let _ = rt.frame(0.032);
                assert!(rt.find("bookmark-dialog").is_some());
            }
        });
    }
}
