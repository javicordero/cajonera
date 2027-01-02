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
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cajonera_core::FileEntry;
use rune::{
    Align, El, GridSection, GridSectionItem, Phase, Pixels, ScrollSpec, Spring, SurfaceFit, Tx,
    col, el, row, text,
};

use super::kind::{self, FileKind};
use super::{
    Density, FilesHost, grid_cols, listing_icon, name_color, nav_key, page_rows, row_flags,
    style_row, symlink_badge, throw_icon_key, tr,
};
use crate::i18n::Locale;
use crate::theme::{Palette, RADIUS_PILL, RADIUS_SM, TYPE_MICRO, TYPE_SMALL, TYPE_SMALL_MEDIUM};
use rune_kit::ScrollBar as _;

/// Spring curve for the folder front-flap tilt and preview-card fan-out (~320 ms).
const FOLDER_SPRING: Spring = Spring::new(0.32, 0.22);
/// Visual state of a layered folder icon in Icons view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FolderFlapState {
    /// Resting closed folder.
    Closed,
    /// Hovered past dwell (`IconSize >= 64`): open flap + fanned highlight cards.
    HoverHighlights,
    /// Active drag hovering this folder: open flap without preview cards.
    DropTarget,
}

/// Icon size in logical points, clamped to the 16-256 range the icon grid supports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IconSize(u16);

impl IconSize {
    /// Smallest icon.
    pub const MIN: u16 = cajonera_core::config::ICON_SIZE_MIN;
    /// Largest icon.
    pub const MAX: u16 = cajonera_core::config::ICON_SIZE_MAX;
    /// What one press of the zoom keys or one notch of the wheel changes.
    pub const STEP: u16 = 8;
    /// Default icon size (design §3.4).
    pub const DEFAULT: u16 = 64;

    /// Clamps `px` into 16..=256.
    pub fn new(px: u16) -> Self {
        Self(px.clamp(Self::MIN, Self::MAX))
    }

    /// The size in points.
    pub fn px(self) -> f32 {
        f32::from(self.0)
    }

    /// The size `steps` of [`Self::STEP`] away, smaller when negative.
    pub fn step(self, steps: i32) -> u16 {
        let change = steps.clamp(-100, 100) * i32::from(Self::STEP);
        (i32::from(self.0) + change).clamp(Self::MIN.into(), Self::MAX.into()) as u16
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

/// Travel along either axis, in points, below which a press is still a click. Matches
/// Rune's default, which decides whether the entry's own press runs.
const CLICK_SLOP: f32 = 4.0;

/// The rubber-band state machine.
#[derive(Clone, Debug, Default)]
pub struct Marquee {
    phase: MarqueePhase,
    start: (f32, f32),
    current: (f32, f32),
    additive: bool,
    /// Started on an entry and still within click distance: no band yet.
    pending: bool,
    /// The listing's scroll offset now, and when the band started. The row a band started
    /// on unmounts once it scrolls away, so its own coordinates can't follow the pointer.
    scroll: Rc<Cell<f32>>,
    scroll_start: f32,
}

impl Marquee {
    /// Starts a band at `(x, y)`; `additive` keeps the existing selection on release.
    pub fn begin(&mut self, x: f32, y: f32, additive: bool) {
        self.phase = MarqueePhase::Dragging;
        self.start = (x, y);
        self.current = (x, y);
        self.additive = additive;
        self.pending = false;
    }

    /// Starts a band on top of an entry. It shows up, and selects, only once the pointer
    /// leaves click distance, so clicking the entry keeps working.
    pub fn begin_on_entry(&mut self, x: f32, y: f32, additive: bool) {
        self.begin(x, y, additive);
        self.pending = true;
        self.scroll_start = self.scroll.get();
    }

    /// Moves the free corner to `(dx, dy)` points of pointer travel from the start.
    pub fn drag_by(&mut self, dx: f32, dy: f32) -> bool {
        let scrolled = self.scroll.get() - self.scroll_start;
        self.update(self.start.0 + dx, self.start.1 + dy + scrolled)
    }

    /// Where the viewport reports its scroll offset.
    pub fn scroll(&self) -> Rc<Cell<f32>> {
        Rc::clone(&self.scroll)
    }

    /// Moves the free corner; returns whether anything changed.
    pub fn update(&mut self, x: f32, y: f32) -> bool {
        if self.phase != MarqueePhase::Dragging {
            return false;
        }
        if self.pending
            && (x - self.start.0).abs() <= CLICK_SLOP
            && (y - self.start.1).abs() <= CLICK_SLOP
        {
            return false;
        }
        self.pending = false;
        let changed = self.current != (x, y);
        self.current = (x, y);
        changed
    }

    /// The current rectangle, if a band is active.
    pub fn rect(&self) -> Option<MarqueeRect> {
        (self.phase == MarqueePhase::Dragging && !self.pending)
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
/// Space between neighbouring tiles, and between a header and its tiles.
///
/// Hit testing and column counts must include it: without it they drift one
/// gap per column and row from what is on screen.
pub const TILE_GAP: f32 = 4.0;

/// Hides the tiles that scroll under the pinned section header.
///
/// Window surfaces can be translucent, so a fill behind the header would not cover them. The
/// viewport's top edge is masked instead: fully over the header, which is exempt, and easing
/// out across the gap below it. The mask is complete before the first tile gets there.
/// `ScrollFade::below_sticky` does not fit: it needs the header to be the first mounted item,
/// and the tiles of the previous section stay mounted above it.
pub(crate) fn header_mask() -> rune::ScrollFade {
    let height = SECTION_HEADER_H + TILE_GAP;
    rune::ScrollFade::strength(height)
        .stops(&[(SECTION_HEADER_H / height, 0.0)])
        .full_at(TILE_GAP)
        .with_end(rune::ScrollFade::strength(0.0))
}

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
    let pitch = (cell.0 + TILE_GAP, cell.1 + TILE_GAP);
    let col = (x / pitch.0).floor() as usize;
    if col >= cols || x - col as f32 * pitch.0 >= cell.0 {
        return None;
    }
    let mut top = 0.0;
    for group in groups {
        top += SECTION_HEADER_H + TILE_GAP;
        if y < top {
            return None;
        }
        let rows = group.count.div_ceil(cols);
        let height = rows as f32 * pitch.1;
        if y < top + height {
            let row = ((y - top) / pitch.1).floor() as usize;
            if y - top - row as f32 * pitch.1 >= cell.1 {
                return None;
            }
            let index = row * cols + col;
            return (index < group.count).then_some(group.start + index);
        }
        top += height;
    }
    None
}

/// Every row index in a vertical list (`0..count`, each `row_h` tall) whose vertical span
/// overlaps `rect`. Shared by List and Details marquee drag selection.
pub(crate) fn row_marquee_hits(rect: MarqueeRect, row_h: f32, count: usize) -> Vec<usize> {
    if count == 0 || !row_h.is_finite() || row_h <= 0.0 {
        return Vec::new();
    }
    let top = rect.y.max(0.0);
    let bottom = (rect.y + rect.h).max(0.0);
    if bottom <= top {
        return Vec::new();
    }
    let first = ((top / row_h).floor() as usize).min(count);
    let last = ((bottom / row_h).ceil() as usize).min(count);
    (first..last).collect()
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
    let pitch = (cell.0 + TILE_GAP, cell.1 + TILE_GAP);
    let mut top = 0.0;
    for group in groups {
        top += SECTION_HEADER_H + TILE_GAP;
        let rows = group.count.div_ceil(cols);
        if rows == 0 {
            continue;
        }
        let height = rows as f32 * pitch.1;
        if rect.y < top + height && top < rect.y + rect.h {
            let band_top = rect.y.max(0.0);
            let band_bottom = (rect.y + rect.h).max(0.0);
            let band_left = rect.x.max(0.0);
            let band_right = (rect.x + rect.w).max(0.0);
            let first_row = (((band_top - top) / pitch.1).floor().max(0.0) as usize).min(rows - 1);
            let last_row = (((band_bottom - top) / pitch.1).ceil().max(0.0) as usize).min(rows);
            let first_col = ((band_left / pitch.0).floor().max(0.0) as usize).min(cols - 1);
            let last_col = ((band_right / pitch.0).ceil().max(0.0) as usize).min(cols);
            for row in first_row..last_row {
                for col in first_col..last_col {
                    let index = row * cols + col;
                    if index < group.count {
                        let x = col as f32 * pitch.0;
                        let y = top + row as f32 * pitch.1;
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

/// One virtual category bucket in "Group by Kind" overview mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindBucket {
    /// File kind represented by this virtual folder.
    pub kind: FileKind,
    /// Number of loose files in this category.
    pub count: usize,
}

/// Splits entries into real subfolder indices and non-empty virtual kind buckets.
///
/// Folders keep their original listing order; loose files are counted into
/// [`FileKind::ALL`] order without modifying anything on disk.
pub fn group_by_kind(entries: &[FileEntry]) -> (Vec<usize>, Vec<KindBucket>) {
    let mut folders = Vec::new();
    let mut counts = [0usize; FileKind::ALL.len()];
    for (i, entry) in entries.iter().enumerate() {
        if entry.kind.is_dir() {
            folders.push(i);
        } else {
            let kind = kind::classify_entry(entry);
            let slot = FileKind::ALL
                .iter()
                .position(|&k| k == kind)
                .unwrap_or(FileKind::ALL.len() - 1);
            counts[slot] += 1;
        }
    }
    let buckets = FileKind::ALL
        .into_iter()
        .zip(counts)
        .filter_map(|(kind, count)| (count > 0).then_some(KindBucket { kind, count }))
        .collect();
    (folders, buckets)
}

/// Cached grouped-overview data shared between renders.
#[derive(Clone, Debug)]
struct GroupedData {
    folders: Rc<Vec<usize>>,
    buckets: Rc<Vec<KindBucket>>,
    labels: Rc<Vec<String>>,
}

/// The cached [`GroupedData`] plus the listing identity it was built from.
#[derive(Clone, Debug)]
struct GroupedCache {
    version: u64,
    count: usize,
    first: Option<u32>,
    last: Option<u32>,
    locale: Locale,
    data: GroupedData,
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
    /// Icon size (16-256).
    pub icon_size: IconSize,
    hovered_audio: Option<PathBuf>,
    /// Rubber-band state.
    pub marquee: Marquee,
    /// Viewport size in points.
    pub viewport: (f32, f32),
    /// Height of the open rename field, 0 until it is laid out.
    pub(crate) rename_height: f32,
    /// View-only virtual grouping of loose files by MIME/kind (off by default).
    pub group_by_kind: bool,
    /// Active drilled-in virtual category when `group_by_kind` is enabled.
    pub active_kind: Option<FileKind>,
    // Runs refer to the filtered listing before folding. Tile offsets refer to
    // the compact slice shared by navigation, selection and thumbnail requests.
    folded: std::collections::HashSet<(usize, bool)>,
    runs: Vec<GridGroup>,
    /// Cached section grouping for the current listing.
    section_cache: RefCell<Option<SectionCache>>,
    /// Cached virtual-kind grouping for the current listing.
    grouped_cache: RefCell<Option<GroupedCache>>,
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
            hovered_audio: None,
            marquee: Marquee::default(),
            viewport: (0.0, 0.0),
            rename_height: 0.0,
            group_by_kind: false,
            active_kind: None,
            folded: Default::default(),
            runs: Vec::new(),
            section_cache: RefCell::new(None),
            grouped_cache: RefCell::new(None),
        }
    }

    /// Enables or disables "Group by Kind". Turning it off also exits any
    /// drilled-in virtual category. Returns whether state changed.
    pub fn set_group_by_kind(&mut self, enabled: bool) -> bool {
        let next_active = if enabled { self.active_kind } else { None };
        let changed = self.group_by_kind != enabled || self.active_kind != next_active;
        self.group_by_kind = enabled;
        self.active_kind = next_active;
        changed
    }

    /// Drills into a virtual file-kind category (requires `group_by_kind`).
    /// Returns whether state changed.
    pub fn enter_kind(&mut self, kind: FileKind) -> bool {
        if !self.group_by_kind || self.active_kind == Some(kind) {
            return false;
        }
        self.active_kind = Some(kind);
        true
    }

    /// Exits the drilled-in virtual category back to the grouped overview.
    /// Returns whether a category was active.
    pub fn exit_kind(&mut self) -> bool {
        self.active_kind.take().is_some()
    }

    /// The active drilled-in virtual category, if any.
    pub fn active_kind(&self) -> Option<FileKind> {
        self.group_by_kind.then_some(self.active_kind).flatten()
    }

    /// Whether the grid should render real subfolders + virtual kind folders.
    pub fn is_grouped_overview(&self) -> bool {
        self.group_by_kind && self.active_kind.is_none()
    }

    /// Sets the icon size, clamped to 16..=256.
    pub fn set_icon_size(&mut self, px: u16) {
        self.icon_size = IconSize::new(px);
    }

    /// Cell side in points.
    pub fn cell(&self, density: Density) -> f32 {
        self.icon_size.cell() - 6. + f32::from(density.values()[2])
    }

    /// Columns that fit the measured viewport.
    pub fn cols(&self, density: Density) -> usize {
        grid_cols(self.viewport.0, self.cell(density))
    }

    /// Tiles in one viewport (one PageUp/PageDown step).
    pub fn page(&self, density: Density) -> usize {
        self.cols(density) * page_rows(self.viewport.1, self.cell(density))
    }

    pub(crate) fn has_folds(&self) -> bool {
        !self.folded.is_empty()
    }

    pub(crate) fn reset_folds(&mut self) -> bool {
        let changed = self.has_folds();
        self.folded.clear();
        self.runs.clear();
        self.section_cache.get_mut().take();
        changed
    }

    pub(super) fn toggle_section(&mut self, section: usize, dir: bool) {
        if !self.folded.remove(&(section, dir)) {
            self.folded.insert((section, dir));
        }
        self.marquee.cancel();
    }

    pub(super) fn project<'a>(
        &mut self,
        entries: impl Iterator<Item = &'a FileEntry>,
        visible: &mut Vec<FileEntry>,
        append: bool,
    ) {
        if !append {
            self.runs.clear();
            visible.clear();
        }
        for entry in entries {
            let dir = entry.kind.is_dir();
            if self.runs.last().is_none_or(|run| run.dir != dir) {
                self.runs.push(GridGroup {
                    start: visible.len(),
                    count: 0,
                    dir,
                });
            }
            let section = self.runs.len() - 1;
            self.runs[section].count += 1;
            if !self.folded.contains(&(section, dir)) {
                visible.push(entry.clone());
            }
        }
        self.section_cache.get_mut().take();
    }

    fn build_sections(&self, entries: &[FileEntry]) -> SectionData {
        let mut groups = if self.has_folds() {
            self.runs.clone()
        } else {
            group_runs(entries)
        };
        let labels = Rc::new(groups.iter().map(section_label).collect());
        for (section, group) in groups.iter_mut().enumerate() {
            if self.folded.contains(&(section, group.dir)) {
                group.count = 0;
            }
        }
        SectionData {
            offsets: Rc::new(groups.iter().map(|g| g.start).collect()),
            labels,
            groups: Rc::new(groups),
        }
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
            return self.build_sections(entries);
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
        let data = self.build_sections(entries);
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

    /// Folders and virtual kind buckets for `entries`, cached per row-identity version.
    fn grouped_data(
        &self,
        entries: &[FileEntry],
        version: Option<u64>,
        locale: Locale,
    ) -> GroupedData {
        let Some(version) = version else {
            return build_grouped(entries);
        };
        let count = entries.len();
        let first = entries.first().map(|e| e.id);
        let last = entries.last().map(|e| e.id);
        if let Some(cache) = self.grouped_cache.borrow().as_ref()
            && cache.version == version
            && cache.count == count
            && cache.first == first
            && cache.last == last
            && cache.locale == locale
        {
            return cache.data.clone();
        }
        let data = build_grouped(entries);
        *self.grouped_cache.borrow_mut() = Some(GroupedCache {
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

pub(crate) fn section_header(key: String, label: String, folded: bool, p: &Palette) -> El {
    use crate::views::{Ink, glyph, icons};

    let arrow = if folded {
        &icons::CHEVRON_RIGHT
    } else {
        &icons::CHEVRON_DOWN
    };
    row()
        .key(key)
        .w_full()
        .h(SECTION_HEADER_H)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .focusable(true)
        .focus_ring(1.0, -1.0, p.focus_ring.ink())
        .label(label.clone())
        .child(glyph(arrow, 12.0, p.text_muted.ink()))
        .child(
            text(label)
                .font(TYPE_SMALL_MEDIUM.rune())
                .color(p.text_muted.to_rune()),
        )
}

fn build_grouped(entries: &[FileEntry]) -> GroupedData {
    let (folders, buckets) = group_by_kind(entries);
    let mut labels = Vec::new();
    if !folders.is_empty() {
        labels.push(format!(
            "{} · {}",
            tr("view.section.folders", "Folders"),
            folders.len()
        ));
    }
    if !buckets.is_empty() {
        labels.push(format!(
            "{} · {}",
            tr("view.section.categories", "Categories"),
            buckets.len()
        ));
    }
    GroupedData {
        folders: Rc::new(folders),
        buckets: Rc::new(buckets),
        labels: Rc::new(labels),
    }
}

/// Renders the icon grid for one pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    if s.files().grid.is_grouped_overview() {
        return grouped_overview_view(s);
    }

    let p = s.palette();
    let cell = s.files().grid.cell(s.files().density);
    let label_w = s.files().grid.icon_size.label_width().min(cell - 8.0);
    let count = s.entries().len();
    let active_kind = s.files().grid.active_kind();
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
            let page = s.files().grid.page(s.files().density);
            nav_key(s, ev, page, "files/grid", tx)
        });

    if let Some(cursor) = s.files().selection.cursor() {
        root = root.active_descendant(format!("grid/{}", cursor.display()));
    }

    if let Some(kind) = active_kind {
        root = root.child(kind_back_bar(s, kind, count));
    }

    if (count != 0 || groups.is_empty())
        && let Some(notice) = super::empty::render(s)
    {
        if count == 0 {
            return root.child(notice);
        }
        root = root.child(notice);
    }
    if matches!(s.files().listing, super::ListingUi::Loading) && count > 0 {
        root = root.child(super::empty::loading_status());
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
    let headers = Rc::clone(&groups);
    let groups_drag = Rc::clone(&groups);

    let mut grid = col()
        .key("files/grid/rows")
        .instant_entrances()
        .w_full()
        .gap(TILE_GAP)
        .virtual_grid_sections(
            sections,
            (cell, cell),
            move |s: &S, item| match item {
                GridSectionItem::Header(section) => format!("grid-header/{section}").into(),
                GridSectionItem::Tile { section, index } => {
                    let i = offsets_key.get(section).copied().unwrap_or(0) + index;
                    s.entries()
                        .get(i)
                        .map(super::row_key_entry)
                        .unwrap_or(Cow::Borrowed(""))
                }
            },
            move |s: &S, item| match item {
                GridSectionItem::Header(section) => {
                    let label = labels_build.get(section).cloned().unwrap_or_default();
                    let group = headers[section];
                    section_header(
                        format!("grid-header/{section}"),
                        label,
                        group.count == 0,
                        &s.palette(),
                    )
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        s.toggle_grid_section(section, group.dir);
                        tx.focus("files/grid", false);
                    })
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

    let scroll = s.files().grid.marquee.scroll();
    let mut content = col()
        .key("files/grid/content")
        .w_full()
        .min_h(s.files().grid.viewport.1.max(0.0))
        .pb(s.rename_overflow())
        .frame_motion(rune::Anim::INSTANT)
        .on_drag(move |s: &mut S, d, _tx| {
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
                        if let Some(rect) = s.files().grid.marquee.rect() {
                            let additive = s.files().grid.marquee.is_additive();
                            let cols = grid_cols(d.w, cell);
                            let hits = marquee_hits(rect, cols, (cell, cell), &groups);
                            let paths: Vec<PathBuf> = hits
                                .iter()
                                .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                                .collect();
                            s.files_mut().selection.set_paths(paths, additive);
                        }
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
                            .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                            .collect();
                        s.files_mut().selection.set_paths(paths, additive);
                    }
                }
            }
        })
        .chain_on_background_press(move |s: &mut S, tx: &mut Tx| {
            let pane = s.pane_id();
            s.background_press(pane, tx);
        })
        .child(grid);
    if let Some(rect) = s.files().grid.marquee.rect() {
        content = content.child(
            el().key("files/grid/marquee")
                .pin(Some(rect.x), Some(rect.y), None, None)
                .size(rect.w.max(1.0), rect.h.max(1.0))
                .radius(2.0)
                .fill(p.accent.to_rune().alpha(0.16))
                .border(1.0, p.accent.to_rune())
                .paint_order(10)
                .a11y_hidden(),
        );
    }

    root.child(
        col()
            .key("files/grid/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_fade(header_mask())
            .on_scroll_offset(move |at: rune::ScrollPos| scroll.set(at.offset[1]))
            .on_layout(|s: &mut S, r: [f32; 4]| {
                s.note_cascade_viewport(r);
                let grid = &mut s.files_mut().grid;
                if grid.viewport != (r[2], r[3]) {
                    grid.viewport = (r[2], r[3]);
                }
            })
            .child(content)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn grouped_overview_view<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let cell = s.files().grid.cell(s.files().density);
    let label_w = s.files().grid.icon_size.label_width().min(cell - 8.0);
    let count = s.entries().len();
    let data =
        s.files()
            .grid
            .grouped_data(s.entries(), s.files().rows_version, crate::i18n::current());
    let folders = Rc::clone(&data.folders);
    let buckets = Rc::clone(&data.buckets);
    let labels = Rc::clone(&data.labels);
    let has_folders = !folders.is_empty();
    let folder_count = folders.len();
    let bucket_count = buckets.len();

    let mut root = col()
        .key("files/grid")
        .w_full()
        .h_full()
        .focusable(true)
        .role("listbox")
        .label(tr("view.mode.icons", "Icons"))
        .multiselectable(true)
        .on_key(move |s: &mut S, ev, tx| {
            let page = s.files().grid.page(s.files().density);
            nav_key(s, ev, page, "files/grid", tx)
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
        root = root.child(super::empty::loading_status());
    }

    let mut sections: Vec<GridSection> = Vec::new();
    if has_folders {
        sections.push(
            GridSection::new(folder_count)
                .header_height(SECTION_HEADER_H)
                .sticky(),
        );
    }
    if bucket_count > 0 {
        sections.push(
            GridSection::new(bucket_count)
                .header_height(SECTION_HEADER_H)
                .sticky(),
        );
    }

    let folders_key = Rc::clone(&folders);
    let buckets_key = Rc::clone(&buckets);
    let folders_build = Rc::clone(&folders);
    let buckets_build = Rc::clone(&buckets);
    let labels_build = Rc::clone(&labels);
    let folders_drag = Rc::clone(&folders);
    let folders_visible = Rc::clone(&folders);

    let mut grid = col()
        .key("files/grid/rows")
        .instant_entrances()
        .w_full()
        .gap(TILE_GAP)
        .virtual_grid_sections(
            sections,
            (cell, cell),
            move |s: &S, item| match item {
                GridSectionItem::Header(section) => format!("grid-gh{section}").into(),
                GridSectionItem::Tile { section, index } => {
                    if has_folders && section == 0 {
                        folders_key
                            .get(index)
                            .and_then(|&entry_i| s.entries().get(entry_i))
                            .map(super::row_key_entry)
                            .unwrap_or(Cow::Borrowed(""))
                    } else {
                        buckets_key
                            .get(index)
                            .map(|b| Cow::Owned(format!("kind:{}", b.kind.key())))
                            .unwrap_or(Cow::Borrowed(""))
                    }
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
                    if has_folders && section == 0 {
                        let Some(&entry_i) = folders_build.get(index) else {
                            return col().size(cell, cell);
                        };
                        tile::<S>(s, entry_i, cell, label_w, folder_count)
                    } else {
                        let Some(&bucket) = buckets_build.get(index) else {
                            return col().size(cell, cell);
                        };
                        kind_folder_tile::<S>(s, bucket, cell, label_w, index, bucket_count)
                    }
                }
            },
        );
    if let Some(version) = s.files().rows_version {
        grid = grid
            .virtual_rows_version(version)
            .virtual_rows_append_only();
    }
    let grid = grid.on_visible_rows(move |s: &mut S, items| {
        let range = if has_folders {
            let folder_group = [GridGroup {
                start: 0,
                count: folders_visible.len(),
                dir: true,
            }];
            let local = entry_range_for_items(&folder_group, items);
            if local.is_empty() {
                0..0
            } else {
                let first = folders_visible[local.start];
                let last = folders_visible[local.end - 1];
                first..last + 1
            }
        } else {
            0..0
        };
        s.files_mut().set_visible(range);
        false
    });
    let grid = grid
        .on_drag(move |s: &mut S, d, _tx| {
            let folder_groups: Vec<GridGroup> = if has_folders {
                vec![GridGroup {
                    start: 0,
                    count: folders_drag.len(),
                    dir: true,
                }]
            } else {
                Vec::new()
            };
            match d.phase {
                Phase::Down => {
                    let cols = grid_cols(d.w, cell);
                    let hit = tile_at(d.start_x, d.start_y, cols, (cell, cell), &folder_groups);
                    let mods = d.press_mods();
                    let marquee = &mut s.files_mut().grid.marquee;
                    if hit.is_some() || !has_folders {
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
                        let hits = marquee_hits(rect, cols, (cell, cell), &folder_groups);
                        let paths: Vec<PathBuf> = hits
                            .iter()
                            .filter_map(|&local_i| {
                                folders_drag
                                    .get(local_i)
                                    .and_then(|&entry_i| s.entries().get(entry_i))
                                    .map(|e| e.path())
                            })
                            .collect();
                        s.files_mut().selection.set_paths(paths, additive);
                    }
                }
            }
        })
        .chain_on_background_press(move |s: &mut S, tx: &mut Tx| {
            let pane = s.pane_id();
            s.background_press(pane, tx);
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
            .scroll_fade(header_mask())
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

fn kind_back_bar<S: FilesHost>(s: &S, kind: FileKind, count: usize) -> El {
    let p = s.palette();
    let back_label = tr("view.kind.back", "All kinds");
    row()
        .key("files/grid/kind-bar")
        .w_full()
        .h(32.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(crate::theme::window_fill(p.surface).to_rune())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.to_rune())
        .child(
            row()
                .key("files/grid/kind-back")
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(RADIUS_SM)
                .focusable(true)
                .role("button")
                .label(back_label.clone())
                .hover_fill(p.surface_hover.to_rune())
                .press_fill(p.surface_active.to_rune())
                .focus_ring(2.0, 1.0, p.focus_ring.to_rune())
                .on_press(|s: &mut S, tx: &mut Tx| s.exit_kind(tx))
                .child(super::super::glyph(
                    &super::super::icons::ARROW_LEFT,
                    12.0,
                    p.text_secondary.to_rune(),
                ))
                .child(
                    text(back_label)
                        .font(TYPE_SMALL_MEDIUM.rune())
                        .color(p.text_primary.to_rune()),
                ),
        )
        .child(
            text("·")
                .font(TYPE_SMALL.rune())
                .color(p.text_muted.to_rune()),
        )
        .child(super::super::glyph(
            &super::super::icons::FOLDER_SOLID,
            14.0,
            kind.tint(&p).to_rune(),
        ))
        .child(
            text(format!("{} · {count}", kind.label()))
                .font(TYPE_SMALL_MEDIUM.rune())
                .color(p.text_primary.to_rune()),
        )
}

fn kind_folder_tile<S: FilesHost>(
    s: &S,
    bucket: KindBucket,
    cell: f32,
    label_w: f32,
    index: usize,
    total: usize,
) -> El {
    let p = s.palette();
    let icon_size = s.files().grid.icon_size.px();
    let kind = bucket.kind;
    let label = kind.label();
    let count_badge = row()
        .min_w(18.0)
        .h(16.0)
        .px(5.0)
        .center()
        .radius(RADIUS_PILL)
        .fill(p.surface_overlay.to_rune())
        .border(1.0, p.border.to_rune())
        .child(
            text(bucket.count.to_string())
                .font(TYPE_MICRO.rune())
                .color(p.text_primary.to_rune()),
        )
        .pin(None, None, Some(0.0), Some(0.0));
    let graphic = col()
        .size(icon_size, icon_size)
        .center()
        .child(super::super::glyph(
            &super::super::icons::FOLDER_SOLID,
            icon_size,
            kind.tint(&p).to_rune(),
        ))
        .child(count_badge)
        .a11y_hidden();

    col()
        .key(format!("grid/kind/{}", kind.key()))
        .role("button")
        .position_in_set(index + 1, total)
        .label(format!("{label} ({})", bucket.count))
        .size(cell, cell)
        .padding(5.0)
        .radius(8.0)
        .gap(2.0)
        .items_center()
        .focusable(true)
        .hover_fill(p.surface_hover.to_rune())
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .press_fill(p.surface_active.to_rune())
        .focus_ring(2.0, 1.0, p.focus_ring.to_rune())
        .on_press(move |s: &mut S, tx: &mut Tx| s.enter_kind(kind, tx))
        .child(graphic)
        .child(
            text(label)
                .font(TYPE_SMALL_MEDIUM.rune())
                .color(p.text_primary.to_rune())
                .align(Align::Center)
                .max_lines(2)
                .wrap_anywhere()
                .w(label_w),
        )
}

fn tile<S: FilesHost>(s: &S, i: usize, cell: f32, label_w: f32, count: usize) -> El {
    let Some(entry) = s.entries().get(i) else {
        return col().size(cell, cell);
    };
    let p = s.palette();
    let flags = row_flags(s.files(), entry, s.view_focused());
    let icon_size = s.files().grid.icon_size.px();
    let is_dir = entry.kind.is_dir();
    let is_dragging_source = s.files().drag.dragging.contains(&entry.path());
    let vinyl = entry.kind == cajonera_core::EntryKind::File
        && cajonera_core::thumb::DocumentKind::of(&entry.path())
            == Some(cajonera_core::thumb::DocumentKind::Audio);
    let has_custom_folder_icon = is_dir && s.icon(entry, icon_size).is_some();
    // Folders report their whole tile rect as the cascade anchor (the panel
    // opens beside the tile, never over it); on_layout survives the virtual
    // grid's key remapping, unlike anchored_fit key lookup.
    let icon = if is_dir && !has_custom_folder_icon {
        let style = s.folder_style(&entry.path());
        let flap_state = if flags.drag_over {
            FolderFlapState::DropTarget
        } else if icon_size >= crate::folder_highlights::MIN_ICON_SIZE
            && s.folder_hover_open(&entry.path())
        {
            FolderFlapState::HoverHighlights
        } else {
            FolderFlapState::Closed
        };
        let highlights = if icon_size >= crate::folder_highlights::MIN_ICON_SIZE {
            s.folder_highlight_pixels(entry)
        } else {
            Vec::new()
        };
        let art = || {
            layered_folder_icon(
                &p,
                icon_size,
                &entry.path(),
                flap_state,
                &highlights,
                style.color,
            )
        };
        let layered = match s.throw_fold(&entry.path()) {
            Some(progress) => {
                let visual = s.throw_art();
                crate::throw::fold_icon(
                    art,
                    icon_size,
                    progress,
                    visual.as_ref().map(|(sheet, ball)| (sheet, ball)),
                )
            }
            None => art(),
        };
        style
            .decorate(layered.key(throw_icon_key(&entry.path())), icon_size, &p)
            .a11y_hidden()
    } else if vinyl {
        let hovered = s.files().grid.hovered_audio.as_ref() == Some(&entry.path());
        super::listing_art(s, entry, icon_size, || {
            super::type_icons::vinyl(entry, s.thumbnail(entry).map(|t| t.0), icon_size, hovered)
        })
        .a11y_hidden()
    } else {
        listing_icon(s, entry, icon_size).a11y_hidden()
    };
    let editor = s.rename_editor(&entry.path());
    let renaming = editor.is_some();
    let mut tile = col()
        .key(format!("grid/{}", entry.path().display()))
        .role("option")
        .checked(flags.selected)
        .position_in_set(i + 1, count)
        .size(cell, cell)
        .px(4.0)
        .py(if s.files().density.values()[2] < 6 {
            1.0
        } else {
            3.0
        })
        .radius(crate::theme::RADIUS_XL)
        .gap(if s.files().density.values()[2] < 6 {
            4.0
        } else {
            6.0
        })
        .items_center()
        .child(icon)
        .child(if let Some(editor) = editor {
            // Opening or growing brings the whole field into view; scrolling away does not.
            editor
                .w(label_w)
                .on_layout_tx(|s: &mut S, [_, _, _, height], tx: &mut Tx| {
                    let grid = &mut s.files_mut().grid;
                    if grid.rename_height == height {
                        tx.live_only();
                    } else {
                        grid.rename_height = height;
                        tx.scroll_into_view_in("files/grid/viewport", "rename-inline");
                    }
                })
        } else {
            text(entry.display_name())
                .opacity(1.0 - s.throw_fold(&entry.path()).unwrap_or_default())
                .font(
                    if flags.selected {
                        TYPE_SMALL_MEDIUM
                    } else {
                        TYPE_SMALL
                    }
                    .rune(),
                )
                .color(name_color(&p, flags))
                .align(Align::Center)
                .max_lines(2)
                .wrap_anywhere()
                .w(label_w)
        });
    if let Some(tags) = super::tag_corner(&s.entry_tags(&entry.path()), cell - 20.0, &p) {
        tile = tile.child(
            row()
                .pin(None, Some(5.0), Some(5.0), None)
                .px(4.0)
                .py(2.0)
                .radius(6.0)
                .fill(p.surface_overlay.to_rune().alpha(0.85))
                .border(1.0, p.border_subtle.to_rune().alpha(0.7))
                .child(tags),
        );
    }
    if flags.symlink {
        tile = tile.child(symlink_badge(&p).a11y_hidden());
    }
    if is_dragging_source {
        // Lifted into the consolidated drag stack: leave an empty slot in the grid
        // while dragging and spring smoothly back if the drag is cancelled.
        tile = tile
            .opacity(0.0)
            .scale(0.62)
            .scale_motion(FOLDER_SPRING)
            .motion(FOLDER_SPRING);
    } else {
        tile = style_row(tile, &p, flags);
        if !flags.selected && !flags.drag_over {
            tile = tile.press_fill(p.surface_active.to_rune());
        }
        // A directory swap must never crossfade old tiles over new names.
        tile = tile.frame_motion(rune::Anim::INSTANT);
    }
    if renaming {
        // A long name grows past the cell, over the tiles that follow.
        tile = tile.raise();
    }
    let press_path = entry.path();
    let open_path = entry.path();
    let menu_path = entry.path();
    let row_path = entry.path();
    tile = tile
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let mods = tx.mods();
            let (files, entries) = s.split_mut();
            let was_only_selected = files.selection.is_sole_selection(&press_path);
            if entries.iter().any(|e| e.path() == press_path) {
                files.selection.click(&press_path, mods, entries);
            }
            s.clicked(&press_path, was_only_selected, tx);
        })
        .on_double_press(move |s: &mut S, tx: &mut Tx| {
            if !s.single_click() {
                s.open_path(&open_path, tx);
            }
        })
        .on_secondary_press(move |s: &mut S, press, tx| {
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
        });
    if is_dir {
        let tab_path = entry.path();
        tile = tile.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            s.open_folder_in_new_tab(&tab_path, tx);
        });
        let layout_key = super::entry_anchor_key(cajonera_core::ViewMode::Grid, &entry.path());
        tile = tile.on_layout(move |s: &mut S, r: [f32; 4]| {
            s.note_cascade_anchor(&layout_key, r);
        });
        if !has_custom_folder_icon && icon_size >= crate::folder_highlights::MIN_ICON_SIZE {
            let hover_path = entry.path();
            tile = tile
                .hover_delays(
                    crate::folder_highlights::HOVER_DWELL,
                    std::time::Duration::ZERO,
                )
                .on_hover_change(move |s: &mut S, inside: bool, tx: &mut Tx| {
                    s.folder_hover_changed(&hover_path, inside, tx);
                });
        }
    }
    if vinyl {
        let pane = s.pane_id();
        let path = entry.path();
        tile = tile.on_hover_change(move |s: &mut S, inside: bool, tx: &mut Tx| {
            let Some(files) = s.pane_files_mut(pane) else {
                return;
            };
            let current = &mut files.grid.hovered_audio;
            if inside {
                *current = Some(path.clone());
            } else if current.as_ref() == Some(&path) {
                *current = None;
            } else {
                return;
            }
            tx.animated();
        });
    }
    tile = super::attach_drag_source::<S>(tile, &row_path);
    if is_dir {
        tile = super::attach_folder_drop::<S>(
            tile,
            &entry.path(),
            super::entry_anchor_key(cajonera_core::ViewMode::Grid, &entry.path()),
            None,
        );
    }
    tile
}

/// Fan-out pose `(dx, dy, angle_deg, scale, paint_order)` for card `index` out of `count` (1..=3).
fn highlight_card_pose(index: usize, count: usize, size: f32) -> (f32, f32, f32, f32, i16) {
    match (count, index) {
        (3, 0) => (-size * 0.23, -size * 0.20, -10.0, 1.0, 2),
        (3, 1) => (0.0, -size * 0.28, 0.0, 1.06, 3),
        (3, 2) => (size * 0.23, -size * 0.19, 10.0, 1.0, 2),
        (2, 0) => (-size * 0.15, -size * 0.22, -7.0, 1.0, 2),
        (2, 1) => (size * 0.15, -size * 0.25, 7.0, 1.04, 3),
        _ => (0.0, -size * 0.24, 0.0, 1.05, 3),
    }
}

/// Layered folder icon with back plate, inner pocket, 0–3 framed highlight cards,
/// and a front flap that tilts open on hover or drag-over with a ~320 ms spring.
fn layered_folder_icon(
    p: &Palette,
    size: f32,
    path: &Path,
    flap_state: FolderFlapState,
    highlights: &[Pixels],
    color: Option<crate::theme::Color>,
) -> El {
    let open = flap_state != FolderFlapState::Closed;
    let show_cards = flap_state == FolderFlapState::HoverHighlights && !highlights.is_empty();
    let path_tag = path.display();

    // Layer 1: back plate with tab.
    let back = el()
        .key(format!("folder-back/{path_tag}"))
        .pin(Some(0.0), Some(0.0), None, None)
        .size(size, size)
        .paint_order(0)
        .child(crate::views::glyph(
            &crate::views::icons::FOLDER_BACK,
            size,
            color
                .unwrap_or(p.accent_active)
                .mix(p.text_primary, 0.12)
                .to_rune(),
        ));

    // Layer 2: inner paper liner (rises gently when open with no image cards).
    let liner_dy = if open && !show_cards {
        -size * 0.07
    } else {
        0.0
    };
    let liner = el()
        .key(format!("folder-liner/{path_tag}"))
        .pin(Some(size * 0.115), Some(size * 0.315), None, None)
        .size(size * 0.77, size * 0.40)
        .radius((size * 0.05).max(2.0))
        .fill(
            p.accent
                .mix(crate::theme::Color::from_hex("#FFFFFF"), 0.85)
                .to_rune(),
        )
        .offset(0.0, liner_dy)
        .offset_motion(FOLDER_SPRING)
        .paint_order(1);

    let mut folder = el().size(size, size).child(back).child(liner);

    // Layer 3: 0–3 framed preview cards inside the pocket.
    // Mounted whenever cached highlights exist so pointer exit springs them smoothly back in.
    let card_count = highlights.len().min(3);
    if card_count > 0 {
        let card_w = (size * 0.48).round();
        let card_h = (size * 0.42).round();
        let base_x = (size - card_w) * 0.5;
        let base_y = size * 0.28;
        let card_radius = (size * 0.07).clamp(3.0, 6.0);
        let img_radius = (card_radius - 1.0).max(2.0);

        for (idx, pixels) in highlights.iter().take(card_count).enumerate() {
            let (fan_x, fan_y, fan_deg, fan_scale, z) = highlight_card_pose(idx, card_count, size);
            let (dx, dy, angle, scale, opacity) = if show_cards {
                (fan_x, fan_y, fan_deg.to_radians(), fan_scale, 1.0)
            } else {
                (0.0, size * 0.06, 0.0, 0.68, 0.0)
            };
            let card = el()
                .key(format!("folder-card/{path_tag}/{idx}"))
                .pin(Some(base_x), Some(base_y), None, None)
                .size(card_w, card_h)
                .padding(1.5)
                .radius(card_radius)
                .fill(p.tooltip_text.to_rune())
                .border(1.0, p.tooltip_text.to_rune().alpha(0.9))
                .shadow(2.0, 6.0, p.shadow.to_rune().alpha(0.32))
                .offset(dx, dy)
                .offset_motion(FOLDER_SPRING)
                .rotate(angle)
                .rotate_motion(FOLDER_SPRING)
                .scale(scale)
                .scale_motion(FOLDER_SPRING)
                .opacity(opacity)
                .motion(FOLDER_SPRING)
                .paint_order(z)
                .child(
                    el().w_full()
                        .h_full()
                        .radius(img_radius)
                        .pixels_fit(pixels, SurfaceFit::Fill),
                );
            folder = folder.child(card);
        }
    }

    // Layer 4: front flap tilting forward about its bottom edge when open.
    let flap_color = if flap_state == FolderFlapState::DropTarget {
        p.accent_hover.to_rune()
    } else {
        color
            .unwrap_or_else(|| p.icon_accent())
            .mix(p.surface, 0.13)
            .to_rune()
    };
    let (flap_tilt, flap_dy) = if open {
        (-0.44_f32, size * 0.04)
    } else {
        (0.0_f32, 0.0)
    };
    let front = el()
        .key(format!("folder-front/{path_tag}"))
        .pin(Some(0.0), Some(0.0), None, None)
        .size(size, size)
        .origin(0.5, 0.90)
        .perspective(size * 3.0)
        .rotate_x(flap_tilt)
        .rotate_x_motion(FOLDER_SPRING)
        .offset(0.0, flap_dy)
        .offset_motion(FOLDER_SPRING)
        .paint_order(4)
        .child(crate::views::glyph(
            &crate::views::icons::FOLDER_FRONT,
            size,
            flap_color,
        ));

    folder.child(front)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::{EntryKind, MetaState};

    fn entry(i: u32, dir: bool) -> FileEntry {
        FileEntry {
            id: i,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{i}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{i}"))),
            ))
            .1,
            kind: if dir { EntryKind::Dir } else { EntryKind::File },
            hidden: false,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn icon_size_clamps_to_the_supported_range() {
        assert_eq!(IconSize::new(10).px(), 16.0);
        assert_eq!(IconSize::new(64).px(), 64.0);
        assert_eq!(IconSize::new(500).px(), 256.0);
        assert_eq!(IconSize::new(64).cell(), 108.0);
        assert_eq!(IconSize::new(128).label_width(), 156.0);
        assert_eq!(IconSize::new(256).cell(), 300.0);
        assert_eq!(IconSize::new(256).label_width(), 288.0);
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
    fn folded_grid_preserves_headers_and_compacts_tile_indices() {
        let entries = [entry(0, true), entry(1, false), entry(2, true)];
        let mut grid = GridState::new();
        grid.toggle_section(0, true);
        let mut visible = Vec::new();
        grid.project(entries.iter(), &mut visible, false);
        let data = grid.section_data(&visible, Some(1), Locale::En);
        assert_eq!(visible[0].id, 1);
        assert_eq!(visible[1].id, 2);
        assert_eq!(data.groups[0].count, 0);
        assert_eq!(data.labels[0], section_label(&group_runs(&entries)[0]));
        assert_eq!(entry_range_for_items(&data.groups, 0..2), 0..0);
        assert_eq!(entry_range_for_items(&data.groups, 2..5), 0..2);
        let y = 2.0 * (SECTION_HEADER_H + TILE_GAP) + 1.0;
        assert_eq!(tile_at(1.0, y, 2, (100.0, 100.0), &data.groups), Some(0));
        let rect = MarqueeRect::from_points((1.0, y), (4.0, y + 4.0));
        assert_eq!(marquee_hits(rect, 2, (100.0, 100.0), &data.groups), [0]);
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
        let second = 2.0 * (SECTION_HEADER_H + TILE_GAP) + 2.0 * (100.0 + TILE_GAP);
        // The gaps between tiles belong to no tile.
        let first_row = SECTION_HEADER_H + TILE_GAP + 10.0;
        assert_eq!(tile_at(102.0, first_row, 2, cell, &groups), None);
        assert_eq!(tile_at(105.0, first_row, 2, cell, &groups), Some(1));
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
            top += SECTION_HEADER_H + TILE_GAP;
            for index in 0..group.count {
                let row = index / cols;
                let col = index % cols;
                let x = col as f32 * (cell.0 + TILE_GAP);
                let y = top + row as f32 * (cell.1 + TILE_GAP);
                if rect.intersects(x, y, cell.0, cell.1) {
                    hits.push(group.start + index);
                }
            }
            let rows = group.count.div_ceil(cols);
            top += rows as f32 * (cell.1 + TILE_GAP);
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
        assert_eq!(grid.cols(Density::Default), 3, "108 px cells in 400 px");
        assert_eq!(grid.page(Density::Default), 3 * 2);
        grid.set_icon_size(128);
        assert_eq!(grid.icon_size.px(), 128.0);
        assert_eq!(grid.cols(Density::Default), 2);
        grid.set_icon_size(256);
        assert_eq!(grid.icon_size.px(), 256.0);
        assert_eq!(grid.cols(Density::Default), 1);
    }

    fn typed_file(i: u32, name: &str, mime: Option<&str>) -> FileEntry {
        FileEntry {
            id: i,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .1,
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: Some(64),
            modified: None,
            mime: mime.map(|m| cajonera_core::MimeInfo {
                mime: m.into(),
                source: cajonera_core::MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn group_by_kind_separates_folders_and_buckets_loose_files() {
        let entries = vec![
            entry(0, true),
            typed_file(1, "photo.png", Some("image/png")),
            typed_file(2, "main.rs", Some("text/x-rust")),
            entry(3, true),
            typed_file(4, "banner.webp", Some("image/webp")),
            typed_file(5, "notes.pdf", Some("application/pdf")),
            typed_file(6, "blob.bin", Some("application/octet-stream")),
        ];
        let (folders, buckets) = group_by_kind(&entries);
        assert_eq!(folders, vec![0, 3]);
        assert_eq!(
            buckets,
            vec![
                KindBucket {
                    kind: FileKind::Images,
                    count: 2
                },
                KindBucket {
                    kind: FileKind::Documents,
                    count: 1
                },
                KindBucket {
                    kind: FileKind::Code,
                    count: 1
                },
                KindBucket {
                    kind: FileKind::Other,
                    count: 1
                },
            ]
        );
    }

    #[test]
    fn grouped_data_is_cached_per_identity_version() {
        let grid = GridState::new();
        let entries = vec![
            entry(0, true),
            typed_file(1, "a.png", Some("image/png")),
            typed_file(2, "b.rs", Some("text/x-rust")),
        ];
        let a = grid.grouped_data(&entries, Some(1), Locale::En);
        let b = grid.grouped_data(&entries, Some(1), Locale::En);
        assert!(Rc::ptr_eq(&a.folders, &b.folders));
        assert!(Rc::ptr_eq(&a.buckets, &b.buckets));
        let c = grid.grouped_data(&entries, Some(2), Locale::En);
        assert!(!Rc::ptr_eq(&a.buckets, &c.buckets));
    }

    #[test]
    fn grid_state_virtual_drill_in_transitions() {
        let mut grid = GridState::new();
        assert!(!grid.group_by_kind);
        assert_eq!(grid.active_kind(), None);
        assert!(!grid.is_grouped_overview());

        // Cannot drill in while grouping is disabled.
        assert!(!grid.enter_kind(FileKind::Images));
        assert_eq!(grid.active_kind(), None);

        // Enabling enters grouped overview.
        assert!(grid.set_group_by_kind(true));
        assert!(grid.is_grouped_overview());
        assert_eq!(grid.active_kind(), None);

        // Drilling into a kind exits overview and activates the slice.
        assert!(grid.enter_kind(FileKind::Images));
        assert!(!grid.is_grouped_overview());
        assert_eq!(grid.active_kind(), Some(FileKind::Images));
        assert!(!grid.enter_kind(FileKind::Images));

        // Exiting returns to grouped overview while keeping grouping on.
        assert!(grid.exit_kind());
        assert!(grid.group_by_kind);
        assert!(grid.is_grouped_overview());
        assert_eq!(grid.active_kind(), None);
        assert!(!grid.exit_kind());

        // Turning grouping off while drilled in clears active_kind.
        assert!(grid.enter_kind(FileKind::Code));
        assert!(grid.set_group_by_kind(false));
        assert!(!grid.group_by_kind);
        assert_eq!(grid.active_kind(), None);
        assert!(!grid.is_grouped_overview());
    }

    #[test]
    fn highlight_card_poses_fan_out_symmetrically_with_center_highest() {
        let (lx, ly, ldeg, _, lz) = highlight_card_pose(0, 3, 64.0);
        let (cx, cy, cdeg, cscale, cz) = highlight_card_pose(1, 3, 64.0);
        let (rx, ry, rdeg, _, rz) = highlight_card_pose(2, 3, 64.0);
        assert!(lx < 0.0 && rx > 0.0 && (lx + rx).abs() < 1e-4);
        assert_eq!(cx, 0.0);
        assert!(cy < ly && cy < ry, "center card must rise highest");
        assert!(cz > lz && cz > rz, "center card must be frontmost");
        assert_eq!((ldeg, cdeg, rdeg), (-10.0, 0.0, 10.0));
        assert!(cscale > 1.0);

        let (lx2, _, ldeg2, _, _) = highlight_card_pose(0, 2, 64.0);
        let (rx2, _, rdeg2, _, _) = highlight_card_pose(1, 2, 64.0);
        assert!(lx2 < 0.0 && rx2 > 0.0);
        assert_eq!(ldeg2, -rdeg2);

        let (cx1, cy1, cdeg1, _, _) = highlight_card_pose(0, 1, 64.0);
        assert_eq!((cx1, cdeg1), (0.0, 0.0));
        assert!(cy1 < 0.0);
    }

    #[test]
    fn layered_folder_highlights_and_drop_target_mount_cleanly() {
        use crate::folder_highlights::{HighlightKey, HoverTarget};
        use crate::state::AppState;
        use cajonera_core::ViewMode;
        use cajonera_core::session::Workspace;
        use rune::{Cx, Env, Runtime};

        fn app_grid_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
            view(s)
        }

        fn sample_pixels() -> Pixels {
            let (w, h, rgba) =
                rune::image::png_rgba_bytes(crate::views::files::TEST_PNG_1X1).unwrap();
            Pixels::from_rgba(w, h, rgba)
        }

        std::thread::Builder::new()
            .name("grid-highlights-test".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let root = PathBuf::from("/work");
                let photos = root.join("Photos");
                let custom = root.join("Custom");
                let mut workspace = Workspace::new();
                workspace.open_tab(&root, ViewMode::Grid);
                let mut state = AppState {
                    workspace,
                    ..AppState::default()
                };
                let pane_id = state.active_pane_id().unwrap();
                let entries = vec![
                    FileEntry {
                        id: 1,
                        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                            &(photos.clone()),
                        ))
                        .0,
                        name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                            &(photos.clone()),
                        ))
                        .1,
                        kind: EntryKind::Dir,
                        hidden: false,
                        readonly: false,
                        size: None,
                        modified: None,
                        mime: None,
                        icon: Default::default(),
                        meta: MetaState::Ready,
                        extra: None,
                    },
                    FileEntry {
                        id: 2,
                        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                            &(custom.clone()),
                        ))
                        .0,
                        name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                            &(custom.clone()),
                        ))
                        .1,
                        kind: EntryKind::Dir,
                        hidden: false,
                        readonly: false,
                        size: None,
                        modified: None,
                        mime: None,
                        icon: Default::default(),
                        meta: MetaState::Ready,
                        extra: None,
                    },
                ];
                state.folder_icons.insert(custom.clone(), sample_pixels());
                state
                    .files_pane_mut()
                    .change_directory(root.clone(), entries);
                state.files_pane_mut().set_mode(ViewMode::Grid);
                state.set_icon_size(64);

                let key = HighlightKey {
                    dir: photos.clone(),
                    mtime: None,
                    show_hidden: false,
                };
                state.folder_highlights.insert_scene_pixels(
                    pane_id,
                    key.clone(),
                    vec![
                        (photos.join("1.png"), sample_pixels()),
                        (photos.join("2.png"), sample_pixels()),
                        (photos.join("3.png"), sample_pixels()),
                    ],
                );
                state
                    .folder_highlights
                    .open_for_scene(HoverTarget { pane: pane_id, key });

                let mut rt =
                    Runtime::new(state, app_grid_view, (800.0, 500.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);

                // Layered folder mounts back, liner, front, and 3 highlight cards for Photos.
                assert!(
                    rt.find(&format!("folder-back/{}", photos.display()))
                        .is_some()
                );
                assert!(
                    rt.find(&format!("folder-front/{}", photos.display()))
                        .is_some()
                );
                for idx in 0..3 {
                    assert!(
                        rt.find(&format!("folder-card/{}/{idx}", photos.display()))
                            .is_some(),
                        "highlight card {idx} should mount at IconSize 64"
                    );
                }
                // Custom folder icon override stays clean without layered folder chrome.
                assert!(
                    rt.find(&format!("folder-back/{}", custom.display()))
                        .is_none()
                );

                // Clicking a layered folder tile selects it cleanly.
                let tile_key = crate::views::files::row_key(&photos).into_owned();
                assert!(rt.find(&tile_key).is_some(), "Photos tile mounted");
                rt.click(&tile_key);
                let _ = rt.frame(1.0 / 60.0);
                assert!(
                    rt.state.files().selection.is_selected(&photos),
                    "clicking a layered folder tile must select it"
                );

                // 48 px (the default IconSize) also shows highlight cards.
                let mut state_48 = rt.state;
                state_48.set_icon_size(48);
                let mut rt_48 =
                    Runtime::new(state_48, app_grid_view, (800.0, 500.0), Env::new(true, 1.0));
                let _ = rt_48.frame(0.0);
                assert!(
                    rt_48
                        .find(&format!("folder-card/{}/0", photos.display()))
                        .is_some(),
                    "highlight cards must also mount at 48 px"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }
}
