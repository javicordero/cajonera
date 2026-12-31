//! Details view: sortable, resizable, sticky table header over virtualized rows.
//!
//! The header is Rune Kit's `Table` + `TableState` (sorting, column widths, hiding,
//! double-click reset), used through its documented "header over rows the app draws" API.
//! Rows are our `virtual_rows` so all three views share one path-keyed selection model
//! instead of keeping a second selection inside `TableState`.
//!
//! Per-frame work is bounded: row text (size, type, date) is formatted once per entry and
//! cached, row flags are computed once per row, and layout updates ignore sub-pixel noise so
//! fractional DPI does not flap the optional columns.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use cajonera_core::{EntryKind, FileEntry, SortBy};
use jiff::civil::Date;
use rune::{Align, El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Kit, PaletteSeed, ScrollBar, SortDir, Table, TableColumn, TableState, TableStyle};

use super::{
    FilesHost, RowFlags, format_modified, format_size, listing_icon, name_color, nav_key,
    page_rows, row_flags, style_list_row, symlink_badge, tr, type_label,
};
use crate::i18n::Locale;
use crate::theme::{Palette, TYPE_BODY, TYPE_MONO, TYPE_SMALL};

/// Column identity used by sort state, widths and the header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColumnId {
    /// File name (+ icon).
    Name,
    /// Size in bytes.
    Size,
    /// MIME type.
    Type,
    /// Modification time.
    Modified,
}

impl ColumnId {
    /// The four columns in display order.
    pub const ALL: [ColumnId; 4] = [
        ColumnId::Name,
        ColumnId::Size,
        ColumnId::Type,
        ColumnId::Modified,
    ];

    /// Stable id shared with `TableColumn` and `TableState`.
    pub const fn id(self) -> &'static str {
        match self {
            ColumnId::Name => "name",
            ColumnId::Size => "size",
            ColumnId::Type => "type",
            ColumnId::Modified => "modified",
        }
    }

    /// The core sort key this column maps to.
    pub const fn sort_by(self) -> SortBy {
        match self {
            ColumnId::Name => SortBy::Name,
            ColumnId::Size => SortBy::Size,
            ColumnId::Type => SortBy::Type,
            ColumnId::Modified => SortBy::Modified,
        }
    }

    /// Parses a `TableState` column id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// How many formatted rows the text cache keeps before it starts over.
const ROW_TEXT_CACHE_CAP: usize = 4096;

/// Formatted cell text for one entry, shared as `Rc<str>` so a render clones
/// pointers instead of re-running formatting.
#[derive(Clone, Debug)]
struct RowText {
    name: Rc<str>,
    size: Rc<str>,
    kind: Rc<str>,
    modified: Rc<str>,
}

/// One cached row plus the entry metadata it was formatted from.
struct CachedRow {
    kind: EntryKind,
    name: OsString,
    size: Option<u64>,
    modified: Option<SystemTime>,
    mime: Option<cajonera_core::model::SharedStr>,
    locale: Locale,
    today: Date,
    text: RowText,
}

impl CachedRow {
    fn matches(&self, entry: &FileEntry, locale: Locale, today: Date) -> bool {
        self.kind == entry.kind
            && self.name == entry.name()
            && self.size == entry.size
            && self.modified == entry.modified
            && self.mime.as_deref() == entry.mime.as_ref().map(|m| m.mime.as_str())
            && self.locale == locale
            && self.today == today
    }
}

/// Bounded, path-keyed cache of formatted row text.
#[derive(Default)]
struct RowTextCache {
    rows: RefCell<HashMap<PathBuf, CachedRow>>,
}

/// Details-only state.
pub struct DetailsState {
    /// Header state: sort shown, column widths, hidden columns.
    pub table: TableState,
    /// Last sort key (mirrors `table.sort`).
    pub sort_by: SortBy,
    /// Last sort direction.
    pub sort_reverse: bool,
    /// Laid-out width of the view, to hide Type/Modified.
    pub available_width: f32,
    /// Height of the scrolling rows viewport.
    pub viewport_h: f32,
    /// Rubber-band multi-selection state.
    pub marquee: super::grid::Marquee,
    /// Formatted cell text, reused across frames.
    text_cache: RowTextCache,
}

impl Default for DetailsState {
    fn default() -> Self {
        Self::new()
    }
}

impl DetailsState {
    /// Width dead-band before a layout change counts, so fractional DPI jitter is ignored.
    pub const LAYOUT_EPSILON: f32 = 0.5;
    /// Extra width needed before a hidden column comes back (avoids flapping at the breakpoint).
    pub const COLUMN_HYSTERESIS: f32 = 8.0;

    /// Fresh state sorted by name ascending.
    pub fn new() -> Self {
        let mut table = TableState::new()
            .key("files/details/table")
            .multi_select(true);
        table.set_sort(ColumnId::Name.id(), SortDir::Ascending);
        Self {
            table,
            sort_by: SortBy::Name,
            sort_reverse: false,
            available_width: 0.0,
            viewport_h: 0.0,
            marquee: super::grid::Marquee::default(),
            text_cache: RowTextCache::default(),
        }
    }

    /// Drops cached formatted row text so directory switches and suspended tabs
    /// release strings from previous listings.
    pub fn clear_cache(&mut self) {
        *self.text_cache.rows.borrow_mut() = HashMap::new();
    }

    /// Hides Type below 900 px and Modified below 760 px (design §3.4), with hysteresis.
    pub fn update_visibility(&mut self, width: f32) {
        self.available_width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
        let width = self.available_width;
        for (column, visible_from) in [(ColumnId::Type, 900.0), (ColumnId::Modified, 760.0)] {
            let hidden = self.table.is_column_hidden(column.id());
            let hide = if width <= 0.0 {
                false
            } else if hidden {
                width < visible_from + Self::COLUMN_HYSTERESIS
            } else {
                width < visible_from
            };
            if hide != hidden {
                self.table.set_column_hidden(column.id(), hide);
            }
        }
    }

    /// Records a laid-out size, ignoring changes below [`Self::LAYOUT_EPSILON`].
    ///
    /// Returns whether anything changed. Ignoring sub-pixel changes keeps the column
    /// visibility (and therefore the row layout) from oscillating at fractional scale
    /// factors while still reacting to real resizes.
    pub fn update_layout(&mut self, width: f32, viewport_h: f32) -> bool {
        let width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
        let viewport_h = if viewport_h.is_finite() {
            viewport_h.max(0.0)
        } else {
            0.0
        };
        let changed = (width - self.available_width).abs() > Self::LAYOUT_EPSILON
            || (viewport_h - self.viewport_h).abs() > Self::LAYOUT_EPSILON;
        if !changed {
            return false;
        }
        self.viewport_h = viewport_h;
        self.update_visibility(width);
        true
    }

    /// Formatted text for `entry`, from the cache when its metadata is unchanged.
    fn row_text(&self, entry: &FileEntry, locale: Locale, today: Date) -> RowText {
        if let Some(cached) = self.text_cache.rows.borrow().get(entry.path().as_path())
            && cached.matches(entry, locale, today)
        {
            return cached.text.clone();
        }
        let display = entry.display_name();
        let text = RowText {
            name: Rc::from(display.as_ref()),
            size: Rc::from(format_size(entry.size)),
            kind: Rc::from(type_label(entry)),
            modified: Rc::from(format_modified(entry.modified)),
        };
        let mut rows = self.text_cache.rows.borrow_mut();
        if rows.len() >= ROW_TEXT_CACHE_CAP && !rows.contains_key(entry.path().as_path()) {
            rows.clear();
        }
        rows.insert(
            entry.path(),
            CachedRow {
                kind: entry.kind,
                name: entry.name().to_os_string(),
                size: entry.size,
                modified: entry.modified,
                mime: entry.mime.as_ref().map(|m| m.mime.clone()),
                locale,
                today,
                text: text.clone(),
            },
        );
        text
    }
}

impl std::fmt::Debug for DetailsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DetailsState")
            .field("sort_by", &self.sort_by)
            .field("sort_reverse", &self.sort_reverse)
            .field("available_width", &self.available_width)
            .field("viewport_h", &self.viewport_h)
            .finish_non_exhaustive()
    }
}

fn columns() -> Vec<TableColumn> {
    use crate::i18n::t;
    vec![
        TableColumn::new(ColumnId::Name.id(), t("view.column.name"))
            .flex(2.0)
            .min(240.0)
            .sortable(),
        TableColumn::new(ColumnId::Size.id(), t("view.column.size"))
            .width(96.0)
            .align(Align::End)
            .sortable(),
        TableColumn::new(ColumnId::Type.id(), t("view.column.type"))
            .width(140.0)
            .sortable(),
        TableColumn::new(ColumnId::Modified.id(), t("view.column.modified"))
            .width(160.0)
            .sortable(),
    ]
}

fn kit_for(p: &Palette) -> Kit {
    Kit::from_palette(PaletteSeed {
        bg: p.bg.to_rune(),
        fg: p.text_primary.to_rune(),
        accent: p.accent.to_rune(),
    })
}

/// Mono face with tabular digits for sizes and dates.
fn mono_style() -> rune::tok::TextStyle {
    TYPE_MONO.rune().mono().features("'tnum' 1")
}

/// Renders the details view for one pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let kit = kit_for(&p);
    let row_h = s.files().density.details_row();
    let count = s.entries().len();
    let locale = crate::i18n::current();
    let today = jiff::ZonedDateTime::now().date();

    let mut table = Table::new(
        |s: &S| &s.files().details.table,
        |s: &mut S| &mut s.files_mut().details.table,
        |s: &S| s.entries().len(),
        |s: &S, i| {
            s.entries()
                .get(i)
                .map(super::row_key_entry)
                .unwrap_or(Cow::Borrowed(""))
        },
    );
    for column in columns() {
        table = table.column(column);
    }
    let table = table.on_sort(|s: &mut S, column: &str, dir: SortDir, _tx: &mut Tx| {
        let Some(column) = ColumnId::from_id(column) else {
            return;
        };
        let reverse = dir == SortDir::Descending;
        {
            let details = &mut s.files_mut().details;
            details.sort_by = column.sort_by();
            details.sort_reverse = reverse;
        }
        s.sort_requested(column.sort_by(), reverse);
    });

    let columns = table.visible_columns(s);
    let mut style = TableStyle::from_kit(&kit);
    style.header_height = s.files().density.header();
    style.row_height = row_h;

    let mut root = col()
        .key("files/details")
        .w_full()
        .h_full()
        .focusable(true)
        .role("grid")
        .label(tr("view.mode.details", "Details"))
        .row_count(count.saturating_add(1))
        .column_count(columns.len())
        .multiselectable(true)
        .on_layout(move |s: &mut S, r: [f32; 4]| {
            s.note_cascade_viewport(r);
            let header_h = s.files().density.header();
            let viewport = (r[3] - header_h).max(0.0);
            let _ = s.files_mut().details.update_layout(r[2], viewport);
        })
        .on_key(move |s: &mut S, ev, tx| {
            let page = {
                let files = s.files();
                page_rows(files.details.viewport_h, row_h)
            };
            nav_key(s, ev, page, "files/details", tx)
        });

    if let Some(cursor) = s.files().selection.cursor() {
        root = root.active_descendant(format!("details/{}", cursor.display()));
    }

    let header = table.style(style).header(s, &kit);

    if let Some(notice) = super::empty::render(s) {
        if count == 0 {
            return root.child(header).child(notice);
        }
        root = root.child(notice);
    }
    if matches!(s.files().listing, super::ListingUi::Loading) && count > 0 {
        root = root.child(super::empty::loading_status());
    }

    let mut rows = col()
        .key("files/details/rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            move |s: &S, i| {
                s.entries()
                    .get(i)
                    .map(super::row_key_entry)
                    .unwrap_or(Cow::Borrowed(""))
            },
            move |s: &S, i| row_el::<S>(s, i, row_h, &columns, locale, today),
        );
    if let Some(version) = s.files().rows_version {
        rows = rows
            .virtual_rows_version(version)
            .virtual_rows_append_only();
    }
    rows = rows
        .on_visible_rows(|s: &mut S, range| s.files_mut().set_visible(range) && s.track_sizes());

    let band_scroll = s.files().details.marquee.scroll();
    let mut content = col()
        .key("files/details/content")
        .w_full()
        .min_h(s.files().details.viewport_h.max(0.0))
        .frame_motion(rune::Anim::INSTANT)
        .on_drag(move |s: &mut S, d, _tx| match d.phase {
            rune::Phase::Down => {
                let mods = d.press_mods();
                s.files_mut()
                    .details
                    .marquee
                    .begin(d.start_x, d.start_y, mods.ctrl || mods.cmd);
            }
            rune::Phase::Move => {
                if s.files().details.marquee.is_active() {
                    s.files_mut().details.marquee.update(d.x, d.y);
                    if let Some(rect) = s.files().details.marquee.rect() {
                        let additive = s.files().details.marquee.is_additive();
                        let hits = super::grid::row_marquee_hits(rect, row_h, s.entries().len());
                        let paths: Vec<PathBuf> = hits
                            .iter()
                            .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                            .collect();
                        s.files_mut().selection.set_paths(paths, additive);
                    }
                }
            }
            rune::Phase::Up => {
                let additive = s.files().details.marquee.is_additive();
                if let Some(rect) = s.files_mut().details.marquee.finish() {
                    let hits = super::grid::row_marquee_hits(rect, row_h, s.entries().len());
                    let paths: Vec<PathBuf> = hits
                        .iter()
                        .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                        .collect();
                    s.files_mut().selection.set_paths(paths, additive);
                }
            }
        })
        .chain_on_background_press(move |s: &mut S, tx: &mut Tx| {
            let pane = s.pane_id();
            s.background_press(pane, tx);
        })
        .child(rows);
    if let Some(rect) = s.files().details.marquee.rect() {
        content = content.child(
            rune::el()
                .key("files/details/marquee")
                .pin(Some(rect.x), Some(rect.y), None, None)
                .size(rect.w.max(1.0), rect.h.max(1.0))
                .radius(2.0)
                .fill(p.accent.to_rune().alpha(0.16))
                .border(1.0, p.accent.to_rune())
                .paint_order(10)
                .a11y_hidden(),
        );
    }

    root.child(header).child(
        col()
            .key("files/details/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |at: rune::ScrollPos| band_scroll.set(at.offset[1]))
            .child(content)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn row_el<S: FilesHost>(
    s: &S,
    i: usize,
    row_h: f32,
    columns: &[TableColumn],
    locale: Locale,
    today: Date,
) -> El {
    let Some(entry) = s.entries().get(i) else {
        return row().h(row_h);
    };
    let p = s.palette();
    let mut flags = row_flags(s.files(), entry, s.view_focused());
    flags.empty_ends = super::has_empty_row_ends(s.background_double_click(), s.files().mode);
    let texts = s.files().details.row_text(entry, locale, today);

    let mut r = row()
        .key(format!("details/{}", entry.path().display()))
        .role("row")
        .row_index(i + 2)
        .radius(crate::theme::RADIUS_MD)
        .focus_selected(flags.selected)
        .w_full()
        .h(row_h);
    for (visible, column) in columns.iter().enumerate() {
        let width = s.files().details.table.column_width(column.id());
        r = r.child(column.size_el(
            cell_el::<S>(s, entry, column.id(), &texts, flags, &p, visible + 1),
            width,
        ));
    }
    r = style_list_row(r, &p, flags);

    let press_path = entry.path();
    r = r.on_press(move |s: &mut S, tx: &mut Tx| super::press_row(s, &press_path, tx));
    let open_path = entry.path();
    r = r.on_double_press(move |s: &mut S, tx: &mut Tx| super::open_row(s, &open_path, tx));
    let menu_path = entry.path();
    let is_dir = entry.kind.is_dir();
    if is_dir {
        let tab_path = entry.path();
        r = r.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            s.open_folder_in_new_tab(&tab_path, tx);
        });
    }
    r = super::attach_row_drag::<S>(
        r,
        &entry.path(),
        flags.selected,
        (i, row_h),
        |files| &mut files.details.marquee,
        s.files().details.marquee.is_active(),
    );
    if is_dir {
        r = super::attach_folder_drop::<S>(
            r,
            &entry.path(),
            super::entry_anchor_key(cajonera_core::ViewMode::Details, &entry.path()),
            None,
        );
    }
    r.on_secondary_press(move |s: &mut S, press, tx| {
        let exists = {
            let (files, entries) = s.split_mut();
            let exists = entries.iter().any(|e| e.path() == menu_path);
            if exists && !files.selection.is_selected(&menu_path) {
                files.selection.select_only(&menu_path);
            }
            exists
        };
        if exists {
            s.entry_context_menu(&menu_path, (press.x, press.y), tx);
        }
    })
}

fn cell_el<S: FilesHost>(
    s: &S,
    entry: &FileEntry,
    column: &str,
    texts: &RowText,
    flags: RowFlags,
    p: &Palette,
    col_index: usize,
) -> El {
    let row_h = s.files().density.details_row();
    let content = match column {
        "name" => {
            // The folder name carries the cascade anchor at its natural
            // width: the panel opens just right of the folder name (never
            // covering it); a flexible spacer absorbs the rest of the cell.
            let mut label = text(texts.name.clone())
                .opacity(1.0 - s.throw_fold(&entry.path()).unwrap_or_default())
                .font(TYPE_BODY.fit(row_h).rune())
                .color(name_color(p, flags))
                .truncate();
            if let Some(editor) = s.rename_editor(&entry.path()) {
                label = editor.w(180.0).shrink();
            } else if entry.kind.is_dir() {
                let anchor_key =
                    super::entry_anchor_key(cajonera_core::ViewMode::Details, &entry.path());
                let layout_key = anchor_key.clone();
                label = label
                    .key(anchor_key)
                    .on_layout(move |s: &mut S, r: [f32; 4]| {
                        s.note_cascade_anchor(&layout_key, r);
                    });
            }
            let mut name = row()
                .gap(8.0)
                .center_y()
                .w_full()
                .h_full()
                .child(super::row_handle::<S>(
                    &entry.path(),
                    entry.kind.is_dir(),
                    listing_icon(s, entry, row_h.min(20.)).a11y_hidden(),
                    label,
                ))
                .child(el().grow(1.0));
            name = name.children(super::tag_marks(&s.entry_tags(&entry.path()), row_h, p));
            if flags.symlink {
                name = name.child(symlink_badge(p).a11y_hidden());
            }
            name
        }
        "size" => super::size_cell(s, entry, || text(texts.size.clone()))
            .font(if row_h < 18. {
                crate::theme::TYPE_MONO.fit(row_h).rune().mono()
            } else {
                mono_style()
            })
            .color(p.text_secondary.to_rune())
            .align(Align::End)
            .max_lines(1)
            .w_full(),
        "type" => text(texts.kind.clone())
            .font(TYPE_SMALL.fit(row_h).rune())
            .color(p.text_secondary.to_rune())
            .max_lines(1)
            .w_full(),
        "modified" => text(texts.modified.clone())
            .font(if row_h < 18. {
                crate::theme::TYPE_MONO.fit(row_h).rune().mono()
            } else {
                mono_style()
            })
            .color(p.text_secondary.to_rune())
            .max_lines(1)
            .w_full(),
        _ => text(""),
    };
    row()
        .key(column)
        .role("gridcell")
        .column_index(col_index)
        .h_full()
        .center_y()
        .px(10.0)
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::MetaState;

    fn entry(id: u32, dir: bool) -> FileEntry {
        FileEntry {
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{id}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{id}"))),
            ))
            .1,
            kind: if dir { EntryKind::Dir } else { EntryKind::File },
            hidden: false,
            readonly: false,
            size: Some(1024),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Ready,
        }
    }

    fn today() -> Date {
        Date::constant(2026, 12, 11)
    }

    #[test]
    fn column_ids_round_trip_and_map_to_core_sort_keys() {
        for column in ColumnId::ALL {
            assert_eq!(ColumnId::from_id(column.id()), Some(column));
        }
        assert_eq!(ColumnId::Size.sort_by(), SortBy::Size);
        assert_eq!(ColumnId::Modified.sort_by(), SortBy::Modified);
        assert_eq!(ColumnId::from_id("nope"), None);
    }

    #[test]
    fn visibility_follows_the_design_breakpoints() {
        let mut state = DetailsState::new();
        state.update_visibility(1000.0);
        assert!(!state.table.is_column_hidden("type"));
        assert!(!state.table.is_column_hidden("modified"));
        state.update_visibility(800.0);
        assert!(state.table.is_column_hidden("type"));
        assert!(!state.table.is_column_hidden("modified"));
        state.update_visibility(600.0);
        assert!(state.table.is_column_hidden("modified"));
        assert_eq!(state.available_width, 600.0);
    }

    #[test]
    fn visibility_has_hysteresis_around_each_breakpoint() {
        let mut state = DetailsState::new();
        state.update_visibility(1000.0);
        state.update_visibility(895.0);
        assert!(state.table.is_column_hidden("type"));
        state.update_visibility(902.0);
        assert!(
            state.table.is_column_hidden("type"),
            "must cross the whole hysteresis band before showing again"
        );
        state.update_visibility(909.0);
        assert!(!state.table.is_column_hidden("type"));
    }

    #[test]
    fn layout_ignores_subpixel_noise() {
        let mut state = DetailsState::new();
        assert!(state.update_layout(1000.0, 500.0), "first measure applies");
        assert!(!state.update_layout(1000.2, 500.1));
        assert!(state.update_layout(1001.0, 500.0));
        assert_eq!(state.available_width, 1001.0);
        assert_eq!(state.viewport_h, 500.0);
    }

    #[test]
    fn row_text_is_cached_and_invalidated_by_metadata_locale_and_day() {
        let state = DetailsState::new();
        let file = entry(1, true);
        let first = state.row_text(&file, Locale::En, today());
        let again = state.row_text(&file, Locale::En, today());
        assert!(Rc::ptr_eq(&first.name, &again.name));
        assert!(Rc::ptr_eq(&first.kind, &again.kind));

        let mut resized = file.clone();
        resized.size = Some(42);
        let resized_text = state.row_text(&resized, Locale::En, today());
        assert!(!Rc::ptr_eq(&first.size, &resized_text.size));

        let spanish = state.row_text(&resized, Locale::Es, today());
        assert!(
            !Rc::ptr_eq(&resized_text.kind, &spanish.kind),
            "a locale change must not reuse the cached text"
        );

        let tomorrow = Date::constant(2026, 12, 12);
        let next_day = state.row_text(&resized, Locale::Es, tomorrow);
        assert!(
            !Rc::ptr_eq(&spanish.modified, &next_day.modified),
            "a day change must re-evaluate Today/Yesterday"
        );
    }

    struct Host {
        files: crate::views::files::FilesState,
        entries: Vec<FileEntry>,
        palette: &'static crate::theme::Palette,
    }

    impl FilesHost for Host {
        fn files(&self) -> &crate::views::files::FilesState {
            &self.files
        }
        fn files_mut(&mut self) -> &mut crate::views::files::FilesState {
            &mut self.files
        }
        fn entries(&self) -> &[FileEntry] {
            &self.entries
        }
        fn palette(&self) -> crate::theme::Palette {
            *self.palette
        }
        fn view_focused(&self) -> bool {
            true
        }
        fn open_path(&mut self, _path: &std::path::Path, _tx: &mut Tx) {}
        fn split_mut(&mut self) -> (&mut crate::views::files::FilesState, &[FileEntry]) {
            (&mut self.files, &self.entries)
        }
    }

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .name("details-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn host_view(s: &Host, _cx: &mut rune::Cx<Host>) -> El {
        view::<Host>(s)
    }

    #[test]
    fn details_exposes_grid_table_semantics() {
        use rune::{Env, Runtime};

        on_big_stack(|| {
            let host = Host {
                files: crate::views::files::FilesState::default(),
                entries: vec![entry(1, false), entry(2, true)],
                palette: &crate::theme::DARK,
            };
            let mut rt = Runtime::new(host, host_view, (1000.0, 600.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let elements = rt.elements();
            let root = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("files/details"))
                .expect("details root");
            assert_eq!(root.role, "grid");
            assert!(root.label.is_some(), "the grid has an accessible name");
            assert_eq!(
                elements.iter().filter(|e| e.role == "columnheader").count(),
                4,
                "one columnheader per visible column"
            );
            assert_eq!(
                elements.iter().filter(|e| e.role == "row").count(),
                3,
                "header row plus two body rows"
            );
            assert_eq!(
                elements.iter().filter(|e| e.role == "gridcell").count(),
                8,
                "four cells per body row"
            );
        });
    }
}
