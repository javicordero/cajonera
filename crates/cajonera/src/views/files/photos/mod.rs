//! Photos view: the folder's pictures at their own proportions, with the months and years beside
//! them.

pub mod timeline;
pub mod wall;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cajonera_core::{FileEntry, SortBy, ThumbClass};
use rune::{El, Key, KeyEvent, Phase, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit::ScrollBar as _;

use self::timeline::{Stretch, Timeline, local_date, month_abbreviation, month_badge};
use self::wall::{SHAPES, Step, Tile, Wall};
use super::grid::{IconSize, Marquee, MarqueeRect};
use super::kind::{self, FileKind};
use super::{
    FilesHost, FilesPane, FilesState, NavOutcome, entry_icon, row_flags, throw_icon_key, tr,
};
use crate::i18n::{self, Locale};
use crate::theme::{
    Palette, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, TYPE_MICRO, TYPE_SMALL,
    TYPE_SMALL_MEDIUM,
};

/// Height of the invisible rows the wall scrolls by; tiles are mounted as these come into view.
const BAND_H: f32 = 40.0;
/// Overscan above and below the visible viewport so fast scrolls never show blank edges.
const OVERSCAN_PX: f32 = 384.0;
/// Width kept free for the years on the right, on walls wide enough to spare it.
const SCRUBBER_RAIL_W: f32 = 72.0;
const SCRUBBER_MIN_WALL: f32 = 360.0;
/// Height a label of that rail takes, gap included.
const RAIL_LABEL_H: f32 = 26.0;
/// Years shown in the strip over the wall; the month list has them all.
const HEADER_YEARS: usize = 8;
const MONTHS_PER_ROW: usize = 4;

/// Preferred width of a picture: three times the icon size.
fn lane_width(icon_px: f32) -> f32 {
    icon_px * 3.0
}

/// Thumbnails for pictures of that width. The small ones may stretch a little: the large ones
/// take four times the memory.
pub(super) fn thumb_class(icon_px: f32, scale: f32) -> ThumbClass {
    if lane_width(icon_px) * scale <= ThumbClass::Px256.long_edge() as f32 * 1.25 {
        ThumbClass::Px256
    } else {
        ThumbClass::Px512
    }
}

/// Returns whether `entry` should be treated as a picture in the Photos wall.
pub fn is_photo_entry(entry: &FileEntry) -> bool {
    !entry.kind.is_dir() && kind::classify_entry(entry) == FileKind::Images
}

/// Cached layout + timeline built for one snapshot of the listing (photos only).
#[derive(Clone, Debug)]
struct CachedWall {
    version: Option<u64>,
    count: usize,
    first_id: Option<u32>,
    last_id: Option<u32>,
    width_px: u32,
    column_px: u32,
    density: super::Density,
    aspects_version: u64,
    locale: Locale,
    /// Width the wall was built for, without the rail of the years.
    wall_w: f32,
    wall: Rc<Wall>,
    timeline: Option<Rc<Timeline>>,
}

/// What shows at the top of the wall: a picture, and how far below its top edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    index: usize,
    into: f32,
    tile_h: f32,
}

impl Place {
    #[cfg(test)]
    pub fn index(&self) -> usize {
        self.index
    }
}

/// Per-pane state for the Photos view.
#[derive(Clone, Debug)]
pub struct PhotosState {
    /// Measured viewport `(width, height)` in logical points.
    pub viewport: (f32, f32),
    /// Where the viewport reports its scroll offset.
    scroll: Rc<Cell<f32>>,
    /// The offset and listing the last zoom left, with the place it kept. The next one keeps
    /// the same, or each would settle on a neighbour and the wall would drift.
    held: Option<(f32, Option<u64>, Place)>,
    /// First visible band reported by `virtual_rows`.
    pub visible_bands: std::ops::Range<usize>,
    /// Rubber-band marquee state.
    pub marquee: Marquee,
    /// Known image aspect ratios (`width / height`), learned from header probes and thumbnails.
    pub aspects: HashMap<PathBuf, f32>,
    /// Monotonic counter bumped whenever `aspects` changes so the wall rebuilds.
    pub aspects_version: u64,
    /// Paths already queued for background dimension probing.
    pub probed: HashSet<PathBuf>,
    /// Whether the month/year jump grid popover is open.
    pub jump_open: bool,
    /// Cached layout & date timeline.
    cache: RefCell<Option<CachedWall>>,
}

impl Default for PhotosState {
    fn default() -> Self {
        Self::new()
    }
}

impl PhotosState {
    pub fn new() -> Self {
        Self {
            viewport: (0.0, 0.0),
            scroll: Rc::default(),
            held: None,
            visible_bands: 0..0,
            marquee: Marquee::default(),
            aspects: HashMap::new(),
            aspects_version: 0,
            probed: HashSet::new(),
            jump_open: false,
            cache: RefCell::new(None),
        }
    }

    /// Clears directory-specific probing and aspect state when navigating to a new folder.
    pub fn reset_for_directory(&mut self) {
        self.aspects = HashMap::new();
        self.aspects_version = self.aspects_version.wrapping_add(1);
        self.probed = HashSet::new();
        self.visible_bands = 0..0;
        self.held = None;
        self.jump_open = false;
        self.marquee.cancel();
        *self.cache.borrow_mut() = None;
    }

    /// Records a discovered `(width, height)` for `path`, bumping `aspects_version` if changed.
    pub fn record_dimensions(&mut self, path: &Path, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let ratio = (width as f32 / height as f32).clamp(*SHAPES.start(), *SHAPES.end());
        let changed = self
            .aspects
            .get(path)
            .is_none_or(|&prev| (prev - ratio).abs() > 0.01);
        if changed {
            self.aspects.insert(path.to_path_buf(), ratio);
            self.aspects_version = self.aspects_version.wrapping_add(1);
        }
        changed
    }

    /// Collects up to `limit` unprobed image paths from `entries`, prioritizing the
    /// currently visible window so on-screen tiles settle to their real aspect ratio first.
    pub fn take_unprobed(
        &mut self,
        entries: &[FileEntry],
        visible: std::ops::Range<usize>,
        limit: usize,
    ) -> Vec<PathBuf> {
        let mut batch = Vec::new();
        let len = entries.len();
        let vis_start = visible.start.min(len);
        let vis_end = visible.end.min(len);
        for entry in &entries[vis_start..vis_end] {
            if batch.len() >= limit {
                return batch;
            }
            if is_photo_entry(entry)
                && !self.aspects.contains_key(&entry.path())
                && self.probed.insert(entry.path())
            {
                batch.push(entry.path());
            }
        }
        for entry in entries {
            if batch.len() >= limit {
                break;
            }
            if is_photo_entry(entry)
                && !self.aspects.contains_key(&entry.path())
                && self.probed.insert(entry.path())
            {
                batch.push(entry.path());
            }
        }
        batch
    }

    /// Builds or reuses the cached wall and timeline.
    ///
    /// The pane narrows its entries to pictures in this view, so cell `i` is entry `i`.
    fn wall_and_timeline(
        &self,
        entries: &[FileEntry],
        version: Option<u64>,
        icon_px: f32,
        density: super::Density,
        locale: Locale,
    ) -> (Rc<Wall>, Option<Rc<Timeline>>) {
        let raw_w = if self.viewport.0 > 1.0 {
            self.viewport.0
        } else {
            760.0
        };
        let col_target = lane_width(icon_px);
        let width_px = raw_w.round() as u32;
        let column_px = col_target.round() as u32;
        let count = entries.len();
        let first_id = entries.first().map(|e| e.id);
        let last_id = entries.last().map(|e| e.id);

        if let Some(cached) = self.cache.borrow().as_ref()
            && cached.version == version
            && cached.count == count
            && cached.first_id == first_id
            && cached.last_id == last_id
            && cached.width_px == width_px
            && cached.column_px == column_px
            && cached.density == density
            && cached.aspects_version == self.aspects_version
            && cached.locale == locale
        {
            return (Rc::clone(&cached.wall), cached.timeline.clone());
        }

        let dates: Vec<_> = entries
            .iter()
            .map(|entry| entry.modified.and_then(local_date))
            .collect();
        let timeline = Timeline::new(&dates).map(Rc::new);
        let rail = if timeline.is_some() && raw_w > SCRUBBER_MIN_WALL {
            SCRUBBER_RAIL_W
        } else {
            0.0
        };
        let shapes = entries.iter().map(|e| self.aspects.get(&e.path()).copied());
        let wall_w = raw_w - rail;
        let wall = Rc::new(Wall::build(shapes, wall_w, col_target, density.photo_gap()));

        *self.cache.borrow_mut() = Some(CachedWall {
            version,
            count,
            first_id,
            last_id,
            width_px,
            column_px,
            density,
            aspects_version: self.aspects_version,
            locale,
            wall_w,
            wall: Rc::clone(&wall),
            timeline: timeline.clone(),
        });

        (wall, timeline)
    }

    /// The icon size `steps` zooms away from `size`. One zoom puts at least one picture more
    /// or fewer side by side, because sizes with the same number of them look the same.
    pub fn step_size(&self, size: u16, steps: i32, density: super::Density) -> u16 {
        let width = self.cache.borrow().as_ref().map(|cached| cached.wall_w);
        let width = width.unwrap_or(self.viewport.0);
        let lanes = |size: u16| {
            let lane = lane_width(f32::from(size));
            wall::lanes(width, lane, density.photo_gap())
        };
        let mut size = size;
        for _ in 0..steps.unsigned_abs().min(100) {
            let mut next = size;
            while lanes(next) == lanes(size) {
                let stepped = IconSize::new(next).step(steps.signum());
                if stepped == next {
                    return size;
                }
                next = stepped;
            }
            size = next;
        }
        size
    }

    /// The place to give [`return_to`] once the wall has another layout.
    pub fn place(&self) -> Option<Place> {
        let cache = self.cache.borrow();
        let cached = cache.as_ref()?;
        let top = self.scroll.get();
        if let Some((offset, version, place)) = self.held
            && (offset - top).abs() < 1.0
            && version == cached.version
        {
            return Some(place);
        }
        let from_top = |tile: &Tile| (tile.y - top).abs();
        let (index, tile) = cached
            .wall
            .between(top, top + self.viewport.1.max(1.0))
            .min_by(|(_, a), (_, b)| from_top(a).total_cmp(&from_top(b)))?;
        Some(Place {
            index,
            into: top - tile.y,
            tile_h: tile.h,
        })
    }

    /// Current scroll top in logical points estimated from the first visible band.
    fn scroll_top(&self) -> f32 {
        self.visible_bands.start as f32 * BAND_H
    }

    /// Current scroll bottom in logical points estimated from the last visible band.
    fn scroll_bottom(&self) -> f32 {
        let from_bands = self.visible_bands.end as f32 * BAND_H;
        let from_viewport = self.scroll_top() + self.viewport.1.max(600.0);
        from_bands.max(from_viewport)
    }
}

/// Key of the focusable Photos root. Active and inactive panes mount the same
/// elements, so keys that are looked up globally carry the pane id.
pub(crate) fn root_key(pane: u32) -> String {
    format!("files/photos/{pane}")
}

fn viewport_key(pane: u32) -> String {
    format!("files/photos/{pane}/viewport")
}

/// Lays out the wall of `pane` again and scrolls it to `place`.
pub(crate) fn return_to(files: &mut FilesPane, pane: u32, place: Place, tx: &mut Tx) {
    let state = files.files();
    let photos = &state.photos;
    let (wall, _) = photos.wall_and_timeline(
        files.entries(),
        state.rows_version,
        state.grid.icon_size.px(),
        state.density,
        i18n::current(),
    );
    let Some(tile) = wall.tiles.get(place.index) else {
        return;
    };
    // Space above the picture does not grow with it.
    let into = if place.into > 0.0 {
        place.into * tile.h / place.tile_h
    } else {
        place.into
    };
    let view_h = photos.viewport.1;
    let y = (tile.y + into).clamp(0.0, (wall.height - view_h).max(0.0));
    let version = state.rows_version;
    files.files_mut().photos.held = Some((y, version, place));
    // The next frame mounts the pictures there, without waiting for the scroll to report it.
    show_bands(
        files.files_mut(),
        &wall,
        band_at(y)..band_at(y + view_h) + 1,
    );
    tx.scroll_to_y(viewport_key(pane), y);
}

/// Scrolls the wall of `pane` to picture `index`, just below its top edge.
pub(crate) fn reveal(files: &mut FilesPane, pane: u32, index: usize, tx: &mut Tx) {
    let place = Place {
        index,
        into: -BAND_H,
        tile_h: 1.0,
    };
    return_to(files, pane, place, tx);
}

/// Records the bands on screen and the pictures to ask thumbnails for.
fn show_bands(files: &mut FilesState, wall: &Wall, bands: std::ops::Range<usize>) {
    let top = bands.start as f32 * BAND_H;
    let bottom = bands.end as f32 * BAND_H;
    files.photos.visible_bands = bands;
    let mut shown = wall
        .between(top - OVERSCAN_PX, bottom + OVERSCAN_PX)
        .map(|(i, _)| i);
    if let Some(first) = shown.next() {
        files.set_visible(first..shown.last().unwrap_or(first) + 1);
    }
}

fn band_at(y: f32) -> usize {
    (y / BAND_H).floor().max(0.0) as usize
}

/// Scrolls the wall of `pane` until `band` shows. The scope has to contain the
/// viewport: Rune only scrolls viewports at or inside it.
fn jump_to_band(pane: u32, band: usize, tx: &mut Tx) {
    tx.scroll_into_view_in(root_key(pane), format!("pb/{band}"));
}

/// Message for a folder without pictures.
pub(crate) fn no_photos(p: &Palette) -> El {
    super::empty::empty_pane(
        p,
        &crate::views::icons::PHOTOS,
        tr("photos.empty", "No photos in this folder"),
        None,
    )
    .key("files/photos/empty")
}

/// Renders the Photos view of the host's active pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    render(s, s.files(), s.entries(), s.pane_id(), s.view_focused())
}

/// Renders the Photos view (timeline header + uncropped wall + scrubber) of `pane`.
///
/// Inactive panes go through here too: the same elements stay mounted when the
/// keyboard moves to another pane, so the scroll position and the gesture that
/// activates a pane both survive.
pub(crate) fn render<S: FilesHost>(
    s: &S,
    files: &FilesState,
    entries: &[FileEntry],
    pane: u32,
    focused: bool,
) -> El {
    let p = s.palette();
    let count = entries.len();
    let locale = i18n::current();
    let photos = &files.photos;
    let (wall, timeline) = photos.wall_and_timeline(
        entries,
        files.rows_version,
        files.grid.icon_size.px(),
        files.density,
        locale,
    );

    let mut root = col()
        .key(root_key(pane))
        .w_full()
        .h_full()
        .focusable(true)
        .role("listbox")
        .label(tr("view.mode.photos", "Photos"))
        .multiselectable(true)
        .on_key({
            let wall = Rc::clone(&wall);
            move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| handle_photo_key(s, ev, &wall, pane, tx)
        });

    if focused && let Some(notice) = super::empty::render(s) {
        root = root.child(notice);
    }
    if count == 0 {
        return root;
    }
    if matches!(files.listing, super::ListingUi::Loading) {
        root = root.child(super::empty::loading_status());
    }

    let scroll_top = photos.scroll_top();
    let scroll_bottom = photos.scroll_bottom();
    let showing = timeline
        .as_ref()
        .map(|timeline| timeline.at(wall.first_from(scroll_top)));

    // Top timeline strip: current month/year + quick year pills (or "Sort by date" prompt).
    root = root.child(timeline_header::<S>(
        pane,
        photos.jump_open,
        &p,
        &wall,
        timeline.as_deref(),
        showing,
        locale,
    ));

    let band_count = ((wall.height / BAND_H).ceil() as usize).max(1);
    let wall_vis = Rc::clone(&wall);
    let bands = col()
        .key("files/photos/bands")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            band_count,
            BAND_H,
            |_s: &S, i| format!("pb/{i}").into(),
            |_s: &S, _i| el().w_full().h(BAND_H).a11y_hidden(),
        )
        .on_visible_rows(move |s: &mut S, range| {
            let Some(files) = s.pane_files_mut(pane) else {
                return false;
            };
            let prev = files.photos.visible_bands.clone();
            if prev == range {
                return false;
            }
            let chunk_changed =
                (prev.start / 4) != (range.start / 4) || (prev.end / 4) != (range.end / 4);
            show_bands(files, &wall_vis, range);
            prev.is_empty() || chunk_changed
        });

    let wall_drag = Rc::clone(&wall);
    let mut content = col()
        .key("files/photos/content")
        .w_full()
        .h(wall.height.max(photos.viewport.1.max(0.0)))
        .frame_motion(rune::Anim::INSTANT)
        .on_drag(move |s: &mut S, d, tx| match d.phase {
            Phase::Down => {
                if wall_drag.covers(d.start_x, d.start_y) {
                    if let Some(files) = s.pane_files_mut(pane) {
                        files.photos.marquee.cancel();
                    }
                    return;
                }
                s.focus_pane(pane, tx);
                tx.focus(root_key(pane), false);
                let mods = d.press_mods();
                let additive = mods.ctrl || mods.cmd;
                s.files_mut()
                    .photos
                    .marquee
                    .begin(d.start_x, d.start_y, additive);
            }
            Phase::Move => {
                if let Some(files) = s.pane_files_mut(pane)
                    && files.photos.marquee.is_active()
                {
                    files.photos.marquee.update(d.x, d.y);
                    let rect = files.photos.marquee.rect();
                    select_marquee(s, &wall_drag, rect);
                }
            }
            Phase::Up => {
                let rect = s
                    .pane_files_mut(pane)
                    .and_then(|files| files.photos.marquee.finish());
                select_marquee(s, &wall_drag, rect);
            }
        })
        .chain_on_background_press(move |s: &mut S, tx: &mut Tx| {
            s.background_press(pane, tx);
        })
        .child(bands);

    for (i, tile) in wall.between(scroll_top - OVERSCAN_PX, scroll_bottom + OVERSCAN_PX) {
        if let Some(entry) = entries.get(i) {
            content = content.child(photo_tile::<S>(
                s,
                files,
                entry,
                pane,
                focused,
                *tile,
                (i + 1, count),
            ));
        }
    }

    if let Some(rect) = photos.marquee.rect() {
        content = content.child(
            el().key("files/photos/marquee")
                .pin(Some(rect.x), Some(rect.y), None, None)
                .size(rect.w.max(1.0), rect.h.max(1.0))
                .radius(2.0)
                .fill(p.accent.to_rune().alpha(0.16))
                .border(1.0, p.accent.to_rune())
                .paint_order(10)
                .a11y_hidden(),
        );
    }

    let scroll = Rc::clone(&photos.scroll);
    let viewport = col()
        .key(viewport_key(pane))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |at: rune::ScrollPos| scroll.set(at.offset[1]))
        .on_layout(move |s: &mut S, r: [f32; 4]| {
            if s.pane_id() == pane {
                s.note_cascade_viewport(r);
            }
            let Some(files) = s.pane_files_mut(pane) else {
                return;
            };
            let photos = &mut files.photos;
            if (photos.viewport.0 - r[2]).abs() > 0.5 || (photos.viewport.1 - r[3]).abs() > 0.5 {
                photos.viewport = (r[2], r[3]);
            }
        })
        .child(content)
        .scroll_bar_styled(p.scroll_bar_style());

    let mut stage = col()
        .key("files/photos/stage")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(viewport);

    // Right-edge Month/Year scrubber rail beside the scrolling wall.
    if let Some(tl) = timeline.as_deref() {
        stage = stage.child(scrubber_rail::<S>(
            pane,
            &p,
            &wall,
            tl,
            scroll_top,
            photos.viewport.1,
            locale,
        ));
        if photos.jump_open {
            stage = stage.child(month_jump_popover::<S>(pane, &p, &wall, tl, locale));
        }
    }

    root.child(stage)
}

/// Selects the pictures under the rubber band of the active pane.
fn select_marquee<S: FilesHost>(s: &mut S, wall: &Wall, rect: Option<MarqueeRect>) {
    let Some(rect) = rect else { return };
    let (files, entries) = s.split_mut();
    let paths: Vec<PathBuf> = wall
        .under(rect)
        .filter_map(|i| entries.get(i).map(|e| e.path()))
        .collect();
    let additive = files.photos.marquee.is_additive();
    files.selection.set_paths(paths, additive);
}

/// Arrows follow the wall's geometry; every other key does what it does in the
/// other views (Home/End, pages, Space, Enter, Ctrl+A, Ctrl+Shift+A).
fn handle_photo_key<S: FilesHost>(
    s: &mut S,
    ev: &KeyEvent,
    wall: &Wall,
    pane: u32,
    tx: &mut Tx,
) -> bool {
    s.focus_pane(pane, tx);
    if super::plain_space(ev) && s.quick_preview(tx) {
        return true;
    }
    let (files, entries) = s.split_mut();
    if entries.is_empty() {
        return false;
    }
    let before = files.selection.cursor_index(entries);
    let step = match ev.key {
        Key::Left => Some(Step::Left),
        Key::Right => Some(Step::Right),
        Key::Up => Some(Step::Up),
        Key::Down => Some(Step::Down),
        _ => None,
    };
    if let Some(step) = step.filter(|_| !ev.mods.alt) {
        let target = before.and_then(|i| wall.step(i, step));
        // At an edge the cursor stays where it is.
        let target = target.or(before).unwrap_or(0);
        files
            .selection
            .move_to(target, entries, ev.mods.shift, ev.mods.ctrl || ev.mods.cmd);
    } else {
        // A page is the pictures that fit in the viewport.
        let page = (entries.len() as f32 * files.photos.viewport.1 / wall.height.max(1.0)) as usize;
        match files
            .selection
            .handle_key(entries, ev, page.max(wall.lanes))
        {
            NavOutcome::Ignored => return false,
            NavOutcome::Handled => {}
            NavOutcome::Open(i) => {
                let path = entries.get(i).map(|e| e.path());
                if let Some(path) = path {
                    s.open_path(&path, tx);
                }
                return true;
            }
        }
    }
    let after = files.selection.cursor_index(entries);
    if after != before
        && let Some(cell) = after.and_then(|i| wall.tiles.get(i))
    {
        // Reveal the edge the cursor moves towards, so the whole picture shows.
        let from = before.and_then(|i| wall.tiles.get(i)).map_or(0.0, |c| c.y);
        let down = cell.y > from && cell.h < files.photos.viewport.1;
        let edge = if down { cell.bottom() } else { cell.y };
        jump_to_band(pane, band_at(edge), tx);
    }
    true
}

/// The strip over the wall: the period on screen, which opens the list of months, and the
/// years; or an offer to sort by date when the listing is in another order.
fn timeline_header<S: FilesHost>(
    pane: u32,
    open: bool,
    p: &Palette,
    wall: &Wall,
    timeline: Option<&Timeline>,
    showing: Option<Stretch>,
    locale: Locale,
) -> El {
    let bar = row()
        .key("files/photos/timeline-bar")
        .w_full()
        .h(32.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(crate::theme::window_fill(p.surface).to_rune())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.to_rune());
    let (Some(timeline), Some(showing)) = (timeline, showing) else {
        let hint = tr(
            "photos.sort_hint",
            "Sort by modified date to show the months and years timeline",
        );
        let sort = tr("photos.sort_by_date", "Sort by date");
        return bar
            .child(
                text(hint)
                    .font(TYPE_SMALL.rune())
                    .color(p.text_muted.to_rune())
                    .grow(1.0)
                    .truncate(),
            )
            .child(
                chip("photos/sort-by-date".to_owned(), sort, false, p).on_press(
                    move |s: &mut S, tx: &mut Tx| {
                        s.focus_pane(pane, tx);
                        s.sort_requested(SortBy::Modified, true);
                    },
                ),
            );
    };

    let arrow = if open { "▴" } else { "▾" };
    let title = format!("{} {arrow}", timeline.title(showing, locale));
    let toggle = chip("files/photos/period-toggle".to_owned(), title, open, p)
        .label(tr("photos.jump_dates", "Jump to month or year"))
        .on_press(move |s: &mut S, tx: &mut Tx| {
            s.focus_pane(pane, tx);
            let photos = &mut s.files_mut().photos;
            photos.jump_open = !photos.jump_open;
        });
    let year_showing = showing.date.map(|date| date.year());
    bar.child(toggle).children(
        timeline
            .years()
            .into_iter()
            .filter_map(|(year, months)| Some((year, months.first()?.1)))
            .take(HEADER_YEARS)
            .map(|(year, first)| {
                let key = format!("photos/bar-year/{year}");
                let chip = chip(key, year.to_string(), year_showing == Some(year), p);
                chip.on_press(jump_to::<S>(pane, wall, first))
            }),
    )
}

/// A small text button of the timeline.
fn chip(key: String, label: String, active: bool, p: &Palette) -> El {
    let (fill, ink) = if active {
        (p.accent_muted, p.accent)
    } else {
        (p.surface_hover, p.text_primary)
    };
    row()
        .key(key)
        .h(24.0)
        .px(9.0)
        .center()
        .radius(RADIUS_PILL)
        .fill(fill.to_rune())
        .hover_fill(p.surface_active.to_rune())
        .focusable(true)
        .role("button")
        .label(label.clone())
        .child(text(label).font(TYPE_SMALL.rune()).color(ink.to_rune()))
}

/// Press handler that closes the month list and scrolls to picture `index`.
fn jump_to<S: FilesHost>(
    pane: u32,
    wall: &Wall,
    index: usize,
) -> impl Fn(&mut S, &mut Tx) + 'static {
    let band = wall.tiles.get(index).map_or(0, |tile| band_at(tile.y));
    move |s: &mut S, tx: &mut Tx| {
        s.focus_pane(pane, tx);
        s.files_mut().photos.jump_open = false;
        jump_to_band(pane, band, tx);
    }
}

/// Years down the right edge at the height they have on the wall, and the period on screen
/// at the height of the scroll position.
fn scrubber_rail<S: FilesHost>(
    pane: u32,
    p: &Palette,
    wall: &Wall,
    timeline: &Timeline,
    scroll_top: f32,
    viewport_h: f32,
    locale: Locale,
) -> El {
    // Labels travel over the viewport minus their own height, as the scroll thumb does.
    let travel = (viewport_h - RAIL_LABEL_H).max(0.0);
    let scrollable = (wall.height - viewport_h).max(1.0);
    let at = |y: f32| travel * (y / scrollable).clamp(0.0, 1.0);
    let here = at(scroll_top);

    let mut taken = vec![here];
    let mut rail = col()
        .key("files/photos/scrubber")
        .pin(None, Some(0.0), Some(12.0), Some(0.0))
        .w(SCRUBBER_RAIL_W)
        .paint_order(15);
    for (year, months) in timeline.years() {
        let Some(&(_, first)) = months.first() else {
            continue;
        };
        let y = wall.tiles.get(first).map_or(0.0, |tile| at(tile.y));
        if taken.iter().any(|other| (other - y).abs() < RAIL_LABEL_H) {
            continue;
        }
        taken.push(y);
        rail = rail.child(
            chip(
                format!("photos/scrub-year/{year}"),
                year.to_string(),
                false,
                p,
            )
            .pin(None, Some(y), Some(0.0), None)
            .on_press(jump_to::<S>(pane, wall, first)),
        );
    }

    let showing = timeline.at(wall.first_from(scroll_top));
    rail.child(
        row()
            .key("photos/scrub-active")
            .pin(None, Some(here), Some(0.0), None)
            .h(24.0)
            .px(8.0)
            .center()
            .radius(RADIUS_PILL)
            .fill(p.accent.to_rune())
            .a11y_hidden()
            .child(
                text(timeline.badge(showing, locale))
                    .font(TYPE_MICRO.rune())
                    .color(p.text_on_accent.to_rune()),
            ),
    )
}

/// The months that have pictures, under their year; pressing one scrolls to it.
fn month_jump_popover<S: FilesHost>(
    pane: u32,
    p: &Palette,
    wall: &Wall,
    timeline: &Timeline,
    locale: Locale,
) -> El {
    let years = timeline.years().into_iter().map(|(year, months)| {
        let rows = months.chunks(MONTHS_PER_ROW).map(|months| {
            row()
                .gap(4.0)
                .children(months.iter().map(|&(month, first)| {
                    chip(
                        format!("photos/jump/{year}/{month}"),
                        month_abbreviation(month, locale),
                        false,
                        p,
                    )
                    .label(month_badge(month, year, locale))
                    .w(52.0)
                    .on_press(jump_to::<S>(pane, wall, first))
                }))
        });
        row()
            .key(format!("photos/jump/{year}"))
            .gap(12.0)
            .child(
                text(year.to_string())
                    .font(TYPE_SMALL_MEDIUM.rune())
                    .color(p.text_secondary.to_rune())
                    .w(36.0),
            )
            .child(col().gap(4.0).children(rows))
    });
    col()
        .key("files/photos/jump-popover")
        .pin(Some(12.0), Some(8.0), None, None)
        .max_h(320.0)
        .padding(12.0)
        .gap(12.0)
        .radius(RADIUS_LG)
        .fill(p.surface_overlay.to_rune())
        .border(1.0, p.border.to_rune())
        .paint_order(25)
        .scroll(ScrollSpec::default())
        .on_escape(move |s: &mut S, tx: &mut Tx| {
            s.focus_pane(pane, tx);
            s.files_mut().photos.jump_open = false;
        })
        .children(years)
}

/// Renders one placed photo tile (uncropped at its own aspect ratio).
///
/// `position` is the 1-based place of the picture and how many there are.
fn photo_tile<S: FilesHost>(
    s: &S,
    files: &FilesState,
    entry: &FileEntry,
    pane: u32,
    focused: bool,
    cell: Tile,
    position: (usize, usize),
) -> El {
    let p = s.palette();
    let f = row_flags(files, entry, focused);
    let path = entry.path();
    let name = entry.display_name().into_owned();
    let thumb = files.thumbnail(entry);
    let has_thumb = thumb.is_some();

    let click_path = path.clone();
    let open_path = path.clone();
    let menu_path = path.clone();

    let accent = if f.pane_focused {
        p.accent.to_rune()
    } else {
        p.border_strong.to_rune()
    };
    let (border_w, border_color) = if f.selected {
        (2.0, accent)
    } else {
        (1.0, p.border_subtle.to_rune().alpha(0.45))
    };

    let mut tile = col()
        .key(format!("photo/{}", path.display()))
        .pin(Some(cell.x), Some(cell.y), None, None)
        .size(cell.w, cell.h)
        .radius(RADIUS_MD)
        .fill(p.surface.to_rune())
        .border(border_w, border_color)
        .role("option")
        .label(name.clone())
        .checked(f.selected)
        .position_in_set(position.0, position.1)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let mods = tx.mods();
            s.focus_pane(pane, tx);
            let (files, entries) = s.split_mut();
            let was_only_selected = files.selection.is_sole_selection(&click_path);
            if entries.iter().any(|e| e.path() == click_path) {
                files.selection.click(&click_path, mods, entries);
            }
            s.clicked(&click_path, was_only_selected, tx);
            tx.focus(root_key(pane), false);
        })
        .on_double_press(move |s: &mut S, tx: &mut Tx| {
            s.focus_pane(pane, tx);
            if !s.single_click() {
                s.open_path(&open_path, tx);
            }
        })
        .on_secondary_press(move |s: &mut S, press, tx: &mut Tx| {
            s.focus_pane(pane, tx);
            let (files, entries) = s.split_mut();
            if !entries.iter().any(|e| e.path() == menu_path) {
                return;
            }
            if !files.selection.is_selected(&menu_path) {
                files.selection.select_only(&menu_path);
            }
            s.entry_context_menu(&menu_path, (press.x, press.y), tx);
        });
    if f.focused && f.pane_focused {
        tile = tile.outline(1.0, 1.0, p.focus_ring.to_rune());
    }

    let art = || match &thumb {
        // Uncropped: the tile already has the picture's own aspect ratio.
        Some(thumb) => el()
            .size(cell.w, cell.h)
            .pixels_fit(&thumb.0, SurfaceFit::Fit),
        None => entry_icon(s, entry, (cell.w * 0.34).clamp(28.0, 56.0)),
    };
    let throwing = s.throw_fold(&path).filter(|_| focused);
    let picture = match throwing {
        Some(progress) => {
            let visual = s.throw_art();
            crate::throw::fold_icon(
                art,
                cell.w.min(cell.h),
                progress,
                visual.as_ref().map(|(sheet, ball)| (sheet, ball)),
            )
        }
        None => art(),
    };
    tile = tile
        .center()
        .child(picture.key(throw_icon_key(&path)).a11y_hidden());

    if f.selected {
        tile = tile.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(accent.alpha(0.18))
                .a11y_hidden(),
        );
    }

    // Subtle filename caption bar at the bottom when selected or while thumbnail is loading.
    if throwing.is_none() && (f.selected || !has_thumb) {
        tile = tile.child(
            row()
                .pin(Some(4.0), None, Some(4.0), Some(4.0))
                .px(6.0)
                .py(3.0)
                .radius(RADIUS_SM)
                .fill(p.scrim.to_rune().alpha(0.74))
                .child(
                    text(name)
                        .font(TYPE_MICRO.rune())
                        .color(p.tooltip_text.to_rune())
                        .truncate(),
                ),
        );
    }

    if files.drag.dragging.contains(&path) {
        tile = tile.opacity(0.0);
    } else if f.cut {
        tile = tile.opacity(0.55);
    } else if f.hidden {
        tile = tile.opacity(0.7);
    }
    S::pane_drag_source(tile, pane, &path)
}
