//! Icon grid: a sectioned 2D virtual grid with a configurable icon size.
//!
//! The grid uses Rune's `El::virtual_grid_sections` (`GridSection { count, header_height,
//! sticky }`) inside a vertical scroll viewport. Entries are grouped into runs of folders and
//! files so the listing order is preserved exactly; each run gets a sticky header.
//!
//! Selection is the shared path-keyed model. Rubber-band selection is a small state machine
//! driven by `El::on_drag` (the drag gives element-local points at the pin), with hit testing
//! that accounts for the interleaved section headers.
//!
//! Grouping and section labels are cached per row-identity version, and marquee hit testing
//! walks only the rows/columns the band can touch, so a large listing costs O(visible) per
//! frame and O(hits) per drag move instead of O(entries).

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use cajonera_core::FileEntry;
use rune::{Align, El, GridSection, GridSectionItem, Phase, ScrollSpec, Tx, col, row, text};

use super::{
    FilesHost, grid_cols, listing_icon, name_color, nav_key, page_rows, row_flags, style_row,
    symlink_badge, tr,
};
use crate::i18n::Locale;
use crate::theme::{TYPE_SMALL, TYPE_SMALL_MEDIUM};
use rune_kit::ScrollBar as _;

/// Icon size in logical points, clamped to the 48-128 range the icon grid supports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IconSize(u16);

impl IconSize {
    /// Smallest icon.
    pub const MIN: u16 = 48;
    /// Largest icon.
    pub const MAX: u16 = 128;
    /// Default icon size (design §3.4).
    pub const DEFAULT: u16 = 64;

    /// Clamps `px` into 48..=128.
    pub fn new(px: u16) -> Self {
        Self(px.clamp(Self::MIN, Self::MAX))
    }

    /// The size in points.
    pub fn px(self) -> f32 {
        f32::from(self.0)
    }

    /// The square cell side: icon + 44 (two-line label included).
    pub fn cell(self) -> f32 {
        self.px() + 44.0
    }

    /// Width available to the label (design §3.4 table).
    pub fn label_width(self) -> f32 {
        match self.0 {
            48 => 80.0,
            64 => 96.0,
            96 => 124.0,
            128 => 156.0,
            other => f32::from(other) + 32.0,
        }
    }
}

impl Default for IconSize {
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

impl From<u16> for IconSize {
    fn from(px: u16) -> Self {
        Self::new(px)
    }
}

/// Rubber-band phase.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MarqueePhase {
    /// No drag in progress.
    #[default]
    Idle,
    /// Dragging from empty space.
    Dragging,
}

/// An axis-aligned rubber-band rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarqueeRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl MarqueeRect {
    /// Builds a normalized rectangle from two opposite corners.
    pub fn from_points(a: (f32, f32), b: (f32, f32)) -> Self {
        Self {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            w: (b.0 - a.0).abs(),
            h: (b.1 - a.1).abs(),
        }
    }

    /// Whether this rectangle overlaps the rectangle at `(x, y, w, h)`.
    pub fn intersects(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.x < x + w && x < self.x + self.w && self.y < y + h && y < self.y + self.h
    }
}

/// The rubber-band state machine.
#[derive(Clone, Copy, Debug, Default)]
pub struct Marquee {
    phase: MarqueePhase,
    start: (f32, f32),
    current: (f32, f32),
    additive: bool,
}

impl Marquee {
    /// Starts a band at `(x, y)`; `additive` keeps the existing selection on release.
    pub fn begin(&mut self, x: f32, y: f32, additive: bool) {
        self.phase = MarqueePhase::Dragging;
        self.start = (x, y);
        self.current = (x, y);
        self.additive = additive;
    }

    /// Moves the free corner; returns whether anything changed.
    pub fn update(&mut self, x: f32, y: f32) -> bool {
        if self.phase != MarqueePhase::Dragging {
            return false;
        }
        let changed = self.current != (x, y);
        self.current = (x, y);
        changed
    }

    /// The current rectangle, if a band is active.
    pub fn rect(&self) -> Option<MarqueeRect> {
        (self.phase == MarqueePhase::Dragging)
            .then(|| MarqueeRect::from_points(self.start, self.current))
    }

    /// Ends the band and returns its rectangle (for hit testing on release).
    pub fn finish(&mut self) -> Option<MarqueeRect> {
        let rect = self.rect();
        self.phase = MarqueePhase::Idle;
        rect
    }

    /// Abandons the band without selecting anything.
    pub fn cancel(&mut self) {
        self.phase = MarqueePhase::Idle;
    }

    /// Whether the band is active.
    pub fn is_active(&self) -> bool {
        self.phase == MarqueePhase::Dragging
    }

    /// Whether the band adds to the existing selection.
    pub fn is_additive(&self) -> bool {
        self.additive
    }
}

/// One run of consecutive folders or files in the listing, used as a grid section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridGroup {
    /// First entry index.
    pub start: usize,
    /// Entries in the run.
    pub count: usize,
    /// Whether the run holds folders.
    pub dir: bool,
}

/// Splits entries into consecutive folder/file runs, preserving order.
pub fn group_runs(entries: &[FileEntry]) -> Vec<GridGroup> {
    let mut groups: Vec<GridGroup> = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let dir = entry.kind.is_dir();
        match groups.last_mut() {
            Some(group) if group.dir == dir => group.count += 1,
            _ => groups.push(GridGroup {
                start: i,
                count: 1,
                dir,
            }),
        }
    }
    groups
}

/// Entry index range touched by the sectioned-grid item range reported by
/// `El::on_visible_rows`.
///
/// Items interleave one header per section with its tiles, so a range covering
/// only headers maps to no entries at all. Sections are walked in order, which
/// keeps the cost proportional to the number of folder/file runs, not entries.
pub fn entry_range_for_items(
    groups: &[GridGroup],
    items: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let mut first = usize::MAX;
    let mut end = 0;
    let mut base = 0;
    for group in groups {
        let tiles = base + 1..base + 1 + group.count;
        let start = items.start.max(tiles.start);
        let stop = items.end.min(tiles.end);
        if start < stop {
            first = first.min(group.start + (start - tiles.start));
            end = end.max(group.start + (stop - tiles.start));
        }
        base = tiles.end;
    }
    if first == usize::MAX {
        0..0
    } else {
        first..end
    }
}

/// Section header label for a run ("Folders · 3").
pub fn section_label(group: &GridGroup) -> String {
    let label = if group.dir {
        tr("view.section.folders", "Folders")
    } else {
        tr("view.section.files", "Files")
    };
    format!("{label} · {}", group.count)
}

/// Height of a section header row.
pub const SECTION_HEADER_H: f32 = 24.0;

/// The entry under `(x, y)` in a sectioned grid, if any.
pub fn tile_at(
    x: f32,
    y: f32,
    cols: usize,
    cell: (f32, f32),
    groups: &[GridGroup],
) -> Option<usize> {
    if cols == 0 || cell.0 <= 0.0 || cell.1 <= 0.0 || x < 0.0 {
        return None;
    }
    let col = (x / cell.0).floor() as usize;
    if col >= cols {
        return None;
    }
    let mut top = 0.0;
    for group in groups {
        top += SECTION_HEADER_H;
        if y < top {
            return None;
        }
        let rows = group.count.div_ceil(cols);
        let height = rows as f32 * cell.1;
        if y < top + height {
            let row = ((y - top) / cell.1).floor() as usize;
            let index = row * cols + col;
            return (index < group.count).then_some(group.start + index);
        }
        top += height;
    }
    None
}

/// Every tile index a rubber band overlaps, walking sections and their headers.
///
/// Only rows and columns the band intersects are visited, so the cost follows the band,
/// not the listing.
pub fn marquee_hits(
    rect: MarqueeRect,
    cols: usize,
    cell: (f32, f32),
    groups: &[GridGroup],
) -> Vec<usize> {
    let mut hits = Vec::new();
    if cols == 0 || !(cell.0.is_finite() && cell.1.is_finite()) || cell.0 <= 0.0 || cell.1 <= 0.0 {
        return hits;
    }
    let mut top = 0.0;
    for group in groups {
        top += SECTION_HEADER_H;
        let rows = group.count.div_ceil(cols);
        if rows == 0 {
            continue;
        }
        let height = rows as f32 * cell.1;
        if rect.y < top + height && top < rect.y + rect.h {
            let band_top = rect.y.max(0.0);
            let band_bottom = (rect.y + rect.h).max(0.0);
            let band_left = rect.x.max(0.0);
            let band_right = (rect.x + rect.w).max(0.0);
            let first_row = (((band_top - top) / cell.1).floor().max(0.0) as usize).min(rows - 1);
            let last_row = (((band_bottom - top) / cell.1).ceil().max(0.0) as usize).min(rows);
            let first_col = ((band_left / cell.0).floor().max(0.0) as usize).min(cols - 1);
            let last_col = ((band_right / cell.0).ceil().max(0.0) as usize).min(cols);
            for row in first_row..last_row {
                for col in first_col..last_col {
                    let index = row * cols + col;
                    if index < group.count {
                        let x = col as f32 * cell.0;
                        let y = top + row as f32 * cell.1;
                        if rect.intersects(x, y, cell.0, cell.1) {
                            hits.push(group.start + index);
                        }
                    }
                }
            }
        }
        top += height;
    }
    hits
}

/// Grouping, offsets and labels for the current listing, shared between renders.
#[derive(Clone, Debug)]
pub(crate) struct SectionData {
    pub(crate) groups: Rc<Vec<GridGroup>>,
    pub(crate) offsets: Rc<Vec<usize>>,
    pub(crate) labels: Rc<Vec<String>>,
}

/// The cached [`SectionData`] plus the listing identity it was built from.
#[derive(Clone, Debug)]
struct SectionCache {
    version: u64,
    count: usize,
    first: Option<u32>,
    last: Option<u32>,
    locale: Locale,
    data: SectionData,
}

/// State the grid view keeps across frames.
#[derive(Clone, Debug)]
pub struct GridState {
    /// Icon size (48-128).
    pub icon_size: IconSize,
    /// Rubber-band state.
    pub marquee: Marquee,
    /// Viewport size in points.
    pub viewport: (f32, f32),
    /// Cached section grouping for the current listing.
    section_cache: RefCell<Option<SectionCache>>,
}

impl Default for GridState {
    fn default() -> Self {
        Self::new()
    }
}

impl GridState {
    /// Fresh state at the default icon size.
    pub fn new() -> Self {
        Self {
            icon_size: IconSize::default(),
            marquee: Marquee::default(),
            viewport: (0.0, 0.0),
            section_cache: RefCell::new(None),
        }
    }

    /// Sets the icon size, clamped to 48..=128.
    pub fn set_icon_size(&mut self, px: u16) {
        self.icon_size = IconSize::new(px);
    }

    /// Cell side in points.
    pub fn cell(&self) -> f32 {
        self.icon_size.cell()
    }

    /// Columns that fit the measured viewport.
    pub fn cols(&self) -> usize {
        grid_cols(self.viewport.0, self.cell())
    }

    /// Tiles in one viewport (one PageUp/PageDown step).
    pub fn page(&self) -> usize {
        self.cols() * page_rows(self.viewport.1, self.cell())
    }

    /// Groups, offsets and labels for `entries`, reusing the last build when the
    /// row-identity `version` and the listing bounds are unchanged.
    ///
    /// Without a version the grouping is rebuilt every call: a stale cache would be
    /// worse than the scan.
    pub(crate) fn section_data(
        &self,
        entries: &[FileEntry],
        version: Option<u64>,
        locale: Locale,
    ) -> SectionData {
        let Some(version) = version else {
            return build_sections(entries);
        };
        let count = entries.len();
        let first = entries.first().map(|e| e.id);
        let last = entries.last().map(|e| e.id);
        if let Some(cache) = self.section_cache.borrow().as_ref()
            && cache.version == version
            && cache.count == count
            && cache.first == first
            && cache.last == last
            && cache.locale == locale
        {
            return cache.data.clone();
        }
        let data = build_sections(entries);
        *self.section_cache.borrow_mut() = Some(SectionCache {
            version,
            count,
            first,
            last,
            locale,
            data: data.clone(),
        });
        data
    }
}

fn build_sections(entries: &[FileEntry]) -> SectionData {
    let groups = group_runs(entries);
    SectionData {
        offsets: Rc::new(groups.iter().map(|g| g.start).collect()),
        labels: Rc::new(groups.iter().map(section_label).collect()),
        groups: Rc::new(groups),
    }
}

/// Renders the icon grid for one pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let cell = s.files().grid.cell();
    let label_w = s.files().grid.icon_size.label_width();
    let count = s.entries().len();
    let data =
        s.files()
            .grid
            .section_data(s.entries(), s.files().rows_version, crate::i18n::current());
    let groups = Rc::clone(&data.groups);
    let offsets = Rc::clone(&data.offsets);
    let labels = Rc::clone(&data.labels);

    let mut root = col()
        .key("files/grid")
        .w_full()
        .h_full()
        .focusable(true)
        .role("listbox")
        .label(tr("view.mode.icons", "Icons"))
        .multiselectable(true)
        .on_key(move |s: &mut S, ev, tx| {
            let page = s.files().grid.page();
            nav_key(s, ev, page, "files/grid/rows", tx)
        });

    if let Some(cursor) = s.files().selection.cursor() {
        root = root.active_descendant(format!("grid/{}", cursor.display()));
    }

    if let Some(notice) = super::empty::render(s) {
        if count == 0 {
            return root.child(notice);
        }
        root = root.child(notice);
    }
    if matches!(s.files().listing, super::ListingUi::Loading) && count > 0 {
        root = root.child(super::empty::loading_line(p));
    }

    let sections: Vec<GridSection> = groups
        .iter()
        .map(|g| {
            GridSection::new(g.count)
                .header_height(SECTION_HEADER_H)
                .sticky()
        })
        .collect();

    let offsets_key = Rc::clone(&offsets);
    let offsets_build = Rc::clone(&offsets);
    let labels_build = Rc::clone(&labels);
    let groups_drag = Rc::clone(&groups);

    let mut grid = col()
        .key("files/grid/rows")
        .w_full()
        .gap(4.0)
        .virtual_grid_sections(
            sections,
            (cell, cell),
            move |s: &S, item| match item {
                GridSectionItem::Header(section) => format!("grid-h{section}").into(),
                GridSectionItem::Tile { section, index } => {
                    let i = offsets_key.get(section).copied().unwrap_or(0) + index;
                    s.entries()
                        .get(i)
                        .map(|e| e.path.to_string_lossy())
                        .unwrap_or(Cow::Borrowed(""))
                }
            },
            move |s: &S, item| match item {
                GridSectionItem::Header(section) => {
                    let label = labels_build.get(section).cloned().unwrap_or_default();
                    row()
                        .key(format!("grid-header/{section}"))
                        .w_full()
                        .h(SECTION_HEADER_H)
                        .px(12.0)
                        .center_y()
                        .a11y_hidden()
                        .child(
                            text(label)
                                .font(TYPE_SMALL_MEDIUM.rune())
                                .color(s.palette().text_muted.to_rune()),
                        )
                }
                GridSectionItem::Tile { section, index } => {
                    let i = offsets_build.get(section).copied().unwrap_or(0) + index;
                    tile::<S>(s, i, cell, label_w, count)
                }
            },
        );
    if let Some(version) = s.files().rows_version {
        grid = grid
            .virtual_rows_version(version)
            .virtual_rows_append_only();
    }
    let groups_visible = Rc::clone(&groups);
    let grid = grid.on_visible_rows(move |s: &mut S, items| {
        let range = entry_range_for_items(&groups_visible, items);
        s.files_mut().set_visible(range);
        // Bookkeeping only: the view does not read the range, so no extra run.
        false
    });
    let grid = grid.on_drag(move |s: &mut S, d, _tx| {
        let groups = Rc::clone(&groups_drag);
        match d.phase {
            Phase::Down => {
                let cols = grid_cols(d.w, cell);
                let hit = tile_at(d.start_x, d.start_y, cols, (cell, cell), &groups);
                let mods = d.press_mods();
                let marquee = &mut s.files_mut().grid.marquee;
                if hit.is_some() {
                    marquee.cancel();
                } else {
                    marquee.begin(d.start_x, d.start_y, mods.ctrl || mods.cmd);
                }
            }
            Phase::Move => {
                let active = s.files().grid.marquee.is_active();
                if active {
                    s.files_mut().grid.marquee.update(d.x, d.y);
                }
            }
            Phase::Up => {
                let additive = s.files().grid.marquee.is_additive();
                let rect = s.files_mut().grid.marquee.finish();
                if let Some(rect) = rect {
                    let cols = grid_cols(d.w, cell);
                    let hits = marquee_hits(rect, cols, (cell, cell), &groups);
                    let paths: Vec<PathBuf> = hits
                        .iter()
                        .filter_map(|&i| s.entries().get(i).map(|e| e.path.clone()))
                        .collect();
                    s.files_mut().selection.set_paths(paths, additive);
                }
            }
        }
    });

    root.child(
        col()
            .key("files/grid/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_layout(|s: &mut S, r: [f32; 4]| {
                s.note_cascade_viewport(r);
                let grid = &mut s.files_mut().grid;
                if grid.viewport != (r[2], r[3]) {
                    grid.viewport = (r[2], r[3]);
                }
            })
            .child(grid)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn tile<S: FilesHost>(s: &S, i: usize, cell: f32, label_w: f32, count: usize) -> El {
    let Some(entry) = s.entries().get(i) else {
        return col().size(cell, cell);
    };
    let p = s.palette();
    let flags = row_flags(s.files(), entry, s.view_focused());
    let icon_size = s.files().grid.icon_size.px();
    // Folders report their whole tile rect as the cascade anchor (the panel
    // opens beside the tile, never over it); on_layout survives the virtual
    // grid's key remapping, unlike anchored_fit key lookup.
    let icon = listing_icon(s, entry, icon_size).a11y_hidden();
    let mut tile = col()
        .key(format!("grid/{}", entry.path.display()))
        .role("option")
        .checked(flags.selected)
        .position_in_set(i + 1, count)
        .size(cell, cell)
        .padding(5.0)
        .radius(8.0)
        .gap(2.0)
        .items_center()
        .child(icon)
        .child(
            text(entry.display_name())
                .opacity(1.0 - s.throw_fold(&entry.path).unwrap_or_default())
                .font(TYPE_SMALL.rune())
                .color(name_color(p, flags))
                .align(Align::Center)
                .max_lines(2)
                .w(label_w),
        );
    if flags.symlink {
        tile = tile.child(symlink_badge(p).a11y_hidden());
    }
    tile = style_row(tile, p, flags);
    if !flags.selected && !flags.drag_over {
        tile = tile.press_fill(p.surface_active.to_rune());
    }
    let press_path = entry.path.clone();
    let open_path = entry.path.clone();
    let menu_path = entry.path.clone();
    let row_path = entry.path.clone();
    let is_dir = entry.kind.is_dir();
    tile = tile
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let mods = tx.mods();
            let (files, entries) = s.split_mut();
            if entries.iter().any(|e| e.path == press_path) {
                files.selection.click(&press_path, mods, entries);
            }
        })
        .on_double_press(move |s: &mut S, tx: &mut Tx| s.open_path(&open_path, tx))
        .on_secondary_press(move |s: &mut S, press, tx| {
            let exists = {
                let (files, entries) = s.split_mut();
                let exists = entries.iter().any(|e| e.path == menu_path);
                if exists && !files.selection.is_selected(&menu_path) {
                    files.selection.select_only(&menu_path);
                }
                exists
            };
            if exists {
                s.entry_context_menu(&menu_path, (press.x, press.y), tx);
            }
        });
    if is_dir {
        let layout_key = super::entry_anchor_key(cajonera_core::ViewMode::Grid, &entry.path);
        tile = tile.on_layout(move |s: &mut S, r: [f32; 4]| {
            s.note_cascade_anchor(&layout_key, r);
        });
    }
    tile = super::attach_drag_source::<S>(tile, &row_path);
    if is_dir {
        tile = super::attach_folder_drop::<S>(
            tile,
            &entry.path,
            super::entry_anchor_key(cajonera_core::ViewMode::Grid, &entry.path),
            None,
        );
    }
    tile
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::{EntryKind, MetaState};

    fn entry(i: u32, dir: bool) -> FileEntry {
        FileEntry {
            id: i,
            path: PathBuf::from(format!("/tmp/f{i}")),
            name: format!("f{i}").into(),
            kind: if dir { EntryKind::Dir } else { EntryKind::File },
            hidden: false,
            size: None,
            modified: None,
            mime: None,
            icon: String::new(),
            meta: MetaState::Ready,
        }
    }

    #[test]
    fn icon_size_clamps_to_the_supported_range() {
        assert_eq!(IconSize::new(10).px(), 48.0);
        assert_eq!(IconSize::new(64).px(), 64.0);
        assert_eq!(IconSize::new(500).px(), 128.0);
        assert_eq!(IconSize::new(64).cell(), 108.0);
        assert_eq!(IconSize::new(128).label_width(), 156.0);
    }

    #[test]
    fn runs_preserve_order_and_split_on_kind() {
        let entries = vec![
            entry(0, true),
            entry(1, true),
            entry(2, false),
            entry(3, true),
            entry(4, false),
            entry(5, false),
        ];
        let groups = group_runs(&entries);
        assert_eq!(
            groups,
            vec![
                GridGroup {
                    start: 0,
                    count: 2,
                    dir: true
                },
                GridGroup {
                    start: 2,
                    count: 1,
                    dir: false
                },
                GridGroup {
                    start: 3,
                    count: 1,
                    dir: true
                },
                GridGroup {
                    start: 4,
                    count: 2,
                    dir: false
                },
            ]
        );
        assert_eq!(groups[0].start + groups[0].count, groups[1].start);
    }

    #[test]
    fn section_data_is_cached_per_identity_version() {
        let grid = GridState::new();
        let entries = vec![entry(0, true), entry(1, false), entry(2, false)];
        let a = grid.section_data(&entries, Some(3), Locale::En);
        let b = grid.section_data(&entries, Some(3), Locale::En);
        assert!(Rc::ptr_eq(&a.groups, &b.groups));
        assert!(Rc::ptr_eq(&a.labels, &b.labels));
        let c = grid.section_data(&entries, Some(4), Locale::En);
        assert!(!Rc::ptr_eq(&a.groups, &c.groups));
        let d = grid.section_data(&entries, None, Locale::En);
        let e = grid.section_data(&entries, None, Locale::En);
        assert!(
            !Rc::ptr_eq(&d.groups, &e.groups),
            "without a version the grouping must not be reused"
        );
    }

    #[test]
    fn tile_at_accounts_for_section_headers() {
        let groups = vec![
            GridGroup {
                start: 0,
                count: 3,
                dir: true,
            },
            GridGroup {
                start: 3,
                count: 2,
                dir: false,
            },
        ];
        let cell = (100.0, 100.0);
        assert_eq!(
            tile_at(10.0, 10.0, 2, cell, &groups),
            None,
            "inside the first header"
        );
        // First section has 2 tile rows (3 tiles at 2 columns).
        assert_eq!(
            tile_at(10.0, SECTION_HEADER_H + 10.0, 2, cell, &groups),
            Some(0)
        );
        assert_eq!(
            tile_at(110.0, SECTION_HEADER_H + 10.0, 2, cell, &groups),
            Some(1)
        );
        assert_eq!(
            tile_at(10.0, SECTION_HEADER_H + 110.0, 2, cell, &groups),
            Some(2)
        );
        // Second section starts after header + two rows + its own header.
        let second = SECTION_HEADER_H + 200.0 + SECTION_HEADER_H;
        assert_eq!(tile_at(10.0, second + 10.0, 2, cell, &groups), Some(3));
        assert_eq!(tile_at(110.0, second + 10.0, 2, cell, &groups), Some(4));
    }

    /// The previous all-tiles scan, kept as the reference for the bounded one.
    fn reference_marquee_hits(
        rect: MarqueeRect,
        cols: usize,
        cell: (f32, f32),
        groups: &[GridGroup],
    ) -> Vec<usize> {
        let mut hits = Vec::new();
        if cols == 0 {
            return hits;
        }
        let mut top = 0.0;
        for group in groups {
            top += SECTION_HEADER_H;
            for index in 0..group.count {
                let row = index / cols;
                let col = index % cols;
                let x = col as f32 * cell.0;
                let y = top + row as f32 * cell.1;
                if rect.intersects(x, y, cell.0, cell.1) {
                    hits.push(group.start + index);
                }
            }
            let rows = group.count.div_ceil(cols);
            top += rows as f32 * cell.1;
        }
        hits
    }

    #[test]
    fn marquee_hits_match_the_brute_force_scan() {
        let groups = vec![
            GridGroup {
                start: 0,
                count: 5,
                dir: true,
            },
            GridGroup {
                start: 5,
                count: 1,
                dir: false,
            },
            GridGroup {
                start: 6,
                count: 8,
                dir: true,
            },
            GridGroup {
                start: 14,
                count: 3,
                dir: false,
            },
        ];
        let cell = (80.0, 60.0);
        let rects = [
            MarqueeRect::from_points((0.0, 0.0), (0.0, 0.0)),
            MarqueeRect::from_points(
                (5.0, SECTION_HEADER_H + 5.0),
                (100.0, SECTION_HEADER_H + 40.0),
            ),
            MarqueeRect::from_points((10.0, 30.0), (400.0, 200.0)),
            MarqueeRect::from_points((75.0, 25.0), (85.0, 35.0)),
            MarqueeRect::from_points((0.0, 0.0), (1000.0, 1000.0)),
            MarqueeRect::from_points((160.0, 90.0), (170.0, 150.0)),
        ];
        for cols in [1, 2, 3, 5] {
            for rect in rects {
                assert_eq!(
                    marquee_hits(rect, cols, cell, &groups),
                    reference_marquee_hits(rect, cols, cell, &groups),
                    "cols {cols}, rect {rect:?}"
                );
            }
        }
    }

    #[test]
    fn marquee_hits_only_overlapping_tiles() {
        let groups = vec![GridGroup {
            start: 0,
            count: 4,
            dir: false,
        }];
        let rect =
            MarqueeRect::from_points((0.0, SECTION_HEADER_H), (120.0, SECTION_HEADER_H + 20.0));
        let hits = marquee_hits(rect, 2, (100.0, 100.0), &groups);
        assert_eq!(hits, vec![0, 1]);
    }

    #[test]
    fn marquee_state_machine_normalizes_and_resets() {
        let mut m = Marquee::default();
        assert!(m.rect().is_none());
        m.begin(50.0, 60.0, true);
        assert!(m.update(10.0, 20.0));
        let rect = m.rect().unwrap();
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (10.0, 20.0, 40.0, 40.0));
        assert!(m.finish().is_some());
        assert!(!m.is_active());
        assert!(m.rect().is_none());
    }

    #[test]
    fn visible_items_map_to_entries_across_headers() {
        let groups = vec![
            GridGroup {
                start: 0,
                count: 3,
                dir: true,
            },
            GridGroup {
                start: 3,
                count: 2,
                dir: false,
            },
        ];
        // Item layout: header 0, tiles 1..4, header 4, tiles 5..7.
        assert_eq!(entry_range_for_items(&groups, 0..2), 0..1);
        assert_eq!(entry_range_for_items(&groups, 1..3), 0..2);
        assert_eq!(entry_range_for_items(&groups, 0..5), 0..3);
        assert_eq!(entry_range_for_items(&groups, 4..6), 3..4);
        assert_eq!(
            entry_range_for_items(&groups, 4..5),
            0..0,
            "a header-only window maps to no entries"
        );
        assert_eq!(entry_range_for_items(&groups, 0..100), 0..5);
        assert_eq!(entry_range_for_items(&[], 0..10), 0..0);
    }

    #[test]
    fn grid_page_is_columns_times_visible_rows() {
        let mut grid = GridState::new();
        grid.viewport = (400.0, 300.0);
        assert_eq!(grid.cols(), 3, "108 px cells in 400 px");
        assert_eq!(grid.page(), 3 * 2);
        grid.set_icon_size(128);
        assert_eq!(grid.icon_size.px(), 128.0);
        assert_eq!(grid.cols(), 2);
    }
}
