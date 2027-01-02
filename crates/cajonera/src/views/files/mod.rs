//! File views for one pane: Details (table), List, the icon Grid, Photos and Columns.
//!
//! All views share one [`SelectionModel`] keyed by path, so switching view mode or
//! refreshing a directory keeps the selection. These views are pure Rune elements: they never
//! touch the filesystem; opening an entry goes back through [`FilesHost::open_path`].
//!
//! [`FilesPane`] is the concrete host a shell pane can mount: it owns the listing entries,
//! sort/filter and [`FilesState`], and records view requests as [`FilesAction`]s. A shell
//! that already has its own pane state can implement [`FilesHost`] directly instead.
//!
//! Performance notes:
//! - Applied: stable path row keys plus an explicit identity version counter
//!   ([`FilesState::rows_version`], passed to `virtual_rows_version` and
//!   `virtual_rows_append_only`) so a pure append avoids Rune #203's O(k) key scan while a
//!   reorder still rekeys safely.
//! - Applied: row bodies are pure functions of `&S` with no per-row state, and every view is
//!   virtualized, so scrolling remounts only the visible window instead of rebuilding the tree.
//! - Applied: selection, cursor and anchor are path-keyed, never index-keyed.
//! - Applied: the listing is cached in the host, so typing a filter is one linear pass;
//!   sorting stays on the core worker (the UI thread never re-sorts a large listing).
//! - Deferred: staged publication (first 128 rows, adaptive 128-2048 chunks, 8 ms slices) owns
//!   the core listing/poll loop, not these views; they render whatever prefix has arrived.

pub mod columns;
pub mod details;
pub mod empty;
pub mod filter;
pub mod grid;
pub mod kind;
pub mod list;
pub mod photos;
pub mod selection;
pub(crate) mod tree;
pub mod type_icons;

pub use columns::ColumnsState;
pub use details::DetailsState;
pub use grid::GridState;
pub use kind::FileKind;
pub use list::ListState;
pub use photos::PhotosState;
pub use selection::{NavOutcome, SelectionModel};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use cajonera_core::{
    EntryKind, FileEntry, Generation, SortBy, SortSpec, ThumbClass, ThumbKey, ViewMode,
};
use rune::{El, KeyEvent, Pixels, SurfaceFit, Tx, el, text};

use crate::state::ThumbCacheUi;
use crate::theme::{Appearance, Palette, TYPE_MICRO};

/// File spacing, independent of the icon zoom and sidebar.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Density {
    /// Dense.
    Compact,
    /// The design default.
    #[default]
    Default,
    /// Roomy.
    Cozy,
    /// Details height, list height, grid spacing and photo gap.
    Custom([u8; 4]),
}

impl From<cajonera_core::config::FileDensity> for Density {
    fn from(value: cajonera_core::config::FileDensity) -> Self {
        use cajonera_core::config::FileDensity;
        match value {
            FileDensity::Compact => Self::Compact,
            FileDensity::Normal => Self::Default,
            FileDensity::Spacious => Self::Cozy,
        }
    }
}

impl Density {
    pub const fn values(self) -> [u8; 4] {
        match self {
            Self::Compact => [28, 22, 0, 4],
            Self::Default => [34, 26, 6, 8],
            Self::Cozy => [38, 30, 20, 14],
            Self::Custom(v) => v,
        }
    }
    pub fn custom(mut v: [u8; 4]) -> Self {
        for (x, (min, max)) in v.iter_mut().zip([(6, 70), (6, 64), (0, 64), (0, 64)]) {
            *x = (*x).clamp(min, max);
        }
        for d in [Self::Compact, Self::Default, Self::Cozy] {
            if d.values() == v {
                return d;
            }
        }
        Self::Custom(v)
    }
    pub const fn photo_gap(self) -> f32 {
        self.values()[3] as f32
    }
    pub const fn details_row(self) -> f32 {
        self.values()[0] as f32
    }
    pub const fn list_row(self) -> f32 {
        self.values()[1] as f32
    }
    pub const fn header(self) -> f32 {
        match self {
            Self::Compact => 26.,
            Self::Cozy => 34.,
            Self::Custom(v) => {
                if v[0] < 30 {
                    26.
                } else if v[0] > 36 {
                    34.
                } else {
                    30.
                }
            }
            Self::Default => 30.,
        }
    }
}

/// What a listing is doing right now, rendered by [`empty`].
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ListingUi {
    /// Entries (if any) are final.
    #[default]
    Ready,
    /// Streaming: a first page has not necessarily arrived.
    Loading,
    /// The directory could not be read; partial entries stay visible.
    Failed {
        /// Directory that failed.
        path: PathBuf,
        /// OS or core error, already human readable.
        reason: String,
    },
    /// Its disk is disconnected and an operation waits for it; the folder is listed again
    /// when it returns. The entries known until then stay visible.
    Away {
        /// Name of the disk or share.
        device: String,
    },
}

/// Internal drag state shared by the three views.
#[derive(Clone, Debug, Default)]
pub struct DragState {
    /// Folder under the pointer, if any.
    pub hovered: Option<PathBuf>,
    /// Source paths currently lifted into an active in-app drag.
    pub dragging: HashSet<PathBuf>,
}

/// Everything the three views add to one pane's UI state.
pub struct FilesState {
    /// Active view mode.
    pub mode: ViewMode,
    /// Row rhythm.
    pub density: Density,
    /// Shared selection, cursor and anchor.
    pub selection: SelectionModel,
    /// Details-only state (table header, sort, widths).
    pub details: DetailsState,
    /// List-only state.
    pub list: ListState,
    /// Grid-only state (icon size, marquee).
    pub grid: GridState,
    /// Photos-only state (wall layout, picture shapes, timeline).
    pub photos: PhotosState,
    /// Columns-only state (listings beside the current folder).
    pub columns: ColumnsState,
    /// Listing status for the empty/loading/error states.
    pub listing: ListingUi,
    /// Drag hover/source state.
    pub drag: DragState,
    /// Row-identity version for Rune's virtual lists (`None` = fast path disabled).
    ///
    /// Bump it with [`FilesState::entries_changed`] whenever entries are reordered,
    /// replaced or renamed in place. With a version set the views pass
    /// `virtual_rows_version` + `virtual_rows_append_only`, so a pure append does not
    /// re-scan every key (Rune #203) and a reorder still rekeys correctly.
    pub rows_version: Option<u64>,
    /// Entry indices the virtualized views last reported as on screen.
    ///
    /// Written from `El::on_visible_rows` during layout, never re-read per frame; the
    /// thumbnail planner in `poll` reads it to request only visible entries.
    pub visible: Range<usize>,
    /// The visible window changed since the last thumbnail scan.
    visible_dirty: bool,
    /// Bounded LRU cache of decoded thumbnail pixels (never decodes PNGs on the UI thread).
    thumbs: Arc<Mutex<ThumbCacheUi>>,
    thumb_viewport: Arc<()>,
    /// Entry path -> thumbnail key, learned when a `ThumbReady` is routed back.
    thumb_keys: HashMap<PathBuf, ThumbKey>,
    /// Request generation -> entry path, so `ThumbReady` can be matched to its entry.
    thumb_pending: HashMap<Generation, (PathBuf, Option<ThumbClass>)>,
    /// Paths already requested at `thumb_class`.
    thumb_requested: HashSet<PathBuf>,
    /// Class of the last request round (a zoom or DPI change re-requests).
    thumb_class: Option<ThumbClass>,
    /// Whether icons were large enough for document thumbnails at the last scan.
    thumb_documents: bool,
    /// Queued worker requests older than the next generation should be cancelled
    /// (directory switch, icon-size change or fast scroll past the previous viewport).
    thumb_cancel_needed: bool,
}

impl Default for FilesState {
    fn default() -> Self {
        Self::new(ViewMode::Details)
    }
}

impl FilesState {
    /// Fresh state showing `mode`.
    pub fn new(mode: ViewMode) -> Self {
        Self {
            mode,
            density: Density::default(),
            selection: SelectionModel::new(),
            details: DetailsState::new(),
            list: ListState::new(),
            grid: GridState::new(),
            photos: PhotosState::new(),
            columns: ColumnsState::default(),
            listing: ListingUi::Ready,
            drag: DragState::default(),
            rows_version: None,
            visible: 0..0,
            visible_dirty: true,
            thumbs: ThumbCacheUi::shared(),
            thumb_viewport: Arc::default(),
            thumb_keys: HashMap::new(),
            thumb_pending: HashMap::new(),
            thumb_requested: HashSet::new(),
            thumb_class: None,
            thumb_documents: false,
            thumb_cancel_needed: false,
        }
    }

    /// Marks the row list as changed (reordered, replaced or renamed in place).
    ///
    /// The first call enables the versioned fast path; later calls bump the counter.
    pub fn entries_changed(&mut self) {
        self.rows_version = Some(self.rows_version.unwrap_or(0).wrapping_add(1));
    }

    /// Records the visible entry window reported by a virtualized view.
    ///
    /// Returns whether it changed. The dirty flag makes `poll` scan for thumbnail
    /// candidates only when the window moved, never every frame.
    pub fn set_visible(&mut self, range: Range<usize>) -> bool {
        let range = range.start.min(range.end)..range.end;
        if self.visible == range {
            return false;
        }
        self.thumb_viewport = Arc::default();
        self.visible = range;
        self.visible_dirty = true;
        true
    }

    /// Takes the pending thumbnail scan flag.
    pub fn take_visible_dirty(&mut self) -> bool {
        std::mem::take(&mut self.visible_dirty)
    }

    /// Marks the visible window dirty so the next poll rescans for missing thumbnails.
    pub fn mark_visible_dirty(&mut self) {
        self.visible_dirty = true;
    }

    /// The thumbnail class the current view needs at `scale` DPI.
    ///
    /// The grid draws its icon slot, the table views their 20 pt row icon; the
    /// class is the smallest bucket whose long edge covers that at this scale.
    pub fn wanted_thumb_class(&self, scale: f32) -> ThumbClass {
        match self.mode {
            ViewMode::Photos => photos::thumb_class(self.grid.icon_size.px(), scale),
            ViewMode::Grid => thumb_class(self.grid.icon_size.px() * scale),
            _ => thumb_class(ROW_ICON * scale),
        }
    }

    /// Whether the current view asks for `entry`'s thumbnail: it has one and its icon is
    /// drawn large enough to show it.
    pub fn requests_thumbnail(&self, entry: &FileEntry) -> bool {
        has_thumbnail(entry) && thumbnail_reads_at(entry, self.thumb_slot())
    }

    /// Logical size entries are drawn at in the current view.
    fn thumb_slot(&self) -> f32 {
        match self.mode {
            ViewMode::Photos => f32::INFINITY,
            ViewMode::Grid => self.grid.icon_size.px(),
            _ => ROW_ICON,
        }
    }

    /// Opens a scan when the visible window or the needed class changed.
    ///
    /// Returns whether a scan is due; `false` keeps the per-frame path empty.
    #[cfg(test)]
    pub fn thumb_scan_due(&mut self, scale: f32) -> bool {
        self.thumb_scan_due_preserving(scale, None)
    }

    /// Like [`Self::thumb_scan_due`], keeping `pinned` (such as an in-flight
    /// inspector rendition) in `thumb_pending` when the view's icon class changes.
    pub fn thumb_scan_due_preserving(&mut self, scale: f32, pinned: Option<Generation>) -> bool {
        let class = self.wanted_thumb_class(scale);
        if self.thumb_class != Some(class) {
            // A sharper bucket needs new decodes: forget the round's bookkeeping
            // and cancel any queued decodes for the old size.
            if self.thumb_class.is_some() {
                self.thumb_cancel_needed = true;
            }
            self.thumb_class = Some(class);
            self.thumb_requested.clear();
            self.thumb_pending
                .retain(|generation, _| Some(*generation) == pinned);
            self.thumb_viewport = Arc::default();
            self.thumb_keys.clear();
            self.visible_dirty = true;
        }
        // Rows and small icons skip documents, so growing past the limit within the same
        // class still leaves some to ask for.
        let documents = self.thumb_slot() >= DOCUMENT_THUMB_MIN_SIZE;
        if self.thumb_documents != documents {
            self.thumb_documents = documents;
            self.visible_dirty = true;
        }
        self.take_visible_dirty()
    }

    /// Takes the flag requesting cancellation of older queued worker thumbnails.
    pub fn take_thumb_cancel_needed(&mut self) -> bool {
        std::mem::take(&mut self.thumb_cancel_needed)
    }

    /// Marks `paths` that are neither cached nor already in flight as requested,
    /// returning up to `limit` paths to fetch from the core thumbnail worker.
    pub fn plan_thumb_paths<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a Path>,
        limit: usize,
    ) -> Vec<PathBuf> {
        let mut wanted = Vec::new();
        {
            let mut thumbs = self.thumbs.lock().unwrap();
            for path in paths {
                let cached = self
                    .thumb_keys
                    .get(path)
                    .is_some_and(|key| thumbs.get(*key, &self.thumb_viewport).is_some());
                if cached || self.thumb_requested.contains(path) {
                    continue;
                }
                wanted.push(path.to_path_buf());
                if wanted.len() >= limit {
                    break;
                }
            }
        }
        if self.thumb_requested.len() > 4096 {
            self.thumb_requested.clear();
        }
        self.thumb_requested.extend(wanted.iter().cloned());
        wanted
    }

    /// Remembers which entry a request generation belongs to.
    pub fn note_thumb_request(&mut self, generation: Generation, path: PathBuf) {
        self.track_thumb_request(generation, path, None);
    }

    pub(crate) fn track_thumb_request(
        &mut self,
        generation: Generation,
        path: PathBuf,
        class: Option<ThumbClass>,
    ) {
        if self.thumb_pending.len() >= THUMB_PENDING_CAP {
            self.thumb_pending.clear();
        }
        self.thumb_pending.insert(generation, (path, class));
    }

    /// Only file-view requests participate in split-pane coalescing. Inspector
    /// and search requests have independent size and cancellation policies.
    pub(crate) fn pending_visible_thumbs(
        &self,
    ) -> impl Iterator<Item = ((PathBuf, ThumbClass), Generation)> + '_ {
        self.thumb_pending
            .iter()
            .filter_map(|(&generation, (path, class))| {
                class.map(|size| ((path.clone(), size), generation))
            })
    }

    /// The entry a request generation was issued for, while it is pending.
    pub fn pending_path(&self, generation: Generation) -> Option<PathBuf> {
        self.thumb_pending
            .get(&generation)
            .map(|(path, _)| path.clone())
    }

    /// Pending request generations, for tests that synthesize `ThumbReady`.
    #[cfg(test)]
    pub fn pending_generations(&self) -> Vec<Generation> {
        self.thumb_pending.keys().copied().collect()
    }

    /// Routes a ready thumbnail (already decoded to straight-alpha RGBA on the worker)
    /// to its entry.
    ///
    /// The core result carries the request generation, not the path, so the
    /// pending correlation is what preserves identity. Pending requests for the
    /// same path with a newer generation stay tracked (a lower-res result must not
    /// cancel the sharper one). Returns whether this pane wanted the thumbnail.
    pub fn accept_thumb(
        &mut self,
        generation: Generation,
        path: &Path,
        key: ThumbKey,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> bool {
        self.accept_shared_thumb(generation, path, key, width, height, &mut Some(rgba))
    }

    /// The first recipient consumes the buffer. Other panes bind the resident key.
    pub(crate) fn accept_shared_thumb(
        &mut self,
        generation: Generation,
        path: &Path,
        key: ThumbKey,
        width: u32,
        height: u32,
        rgba: &mut Option<Vec<u8>>,
    ) -> bool {
        let mut wanted = false;
        self.thumb_pending
            .retain(|pending_generation, (pending_path, _)| {
                if pending_path.as_path() == path && *pending_generation <= generation {
                    wanted = true;
                    false
                } else {
                    true
                }
            });
        if !wanted {
            return false;
        }
        self.thumb_requested.remove(path);
        let expected_len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if width == 0
            || height == 0
            || expected_len > ThumbCacheUi::MAX_DECODED_BYTES
            || rgba.as_ref().is_some_and(|data| data.len() != expected_len)
        {
            return false;
        }
        let mut thumbs = self.thumbs.lock().unwrap();
        if !thumbs.contains(key) {
            let Some(data) = rgba.take() else {
                return false;
            };
            thumbs.insert(key, Pixels::from_rgba(width, height, data));
        }
        // Other panes can evict our keys. Compact stale path hints lazily.
        if self.thumb_keys.len() >= ThumbCacheUi::CAPACITY {
            self.thumb_keys.retain(|_, cached| thumbs.contains(*cached));
        }
        drop(thumbs);
        if self.mode == ViewMode::Photos {
            self.photos.record_dimensions(path, width, height);
        }
        self.thumb_keys.insert(path.to_path_buf(), key);
        true
    }

    /// Convenience helper for headless scenes and tests that seed a PNG directly.
    pub fn accept_thumb_png(
        &mut self,
        generation: Generation,
        path: &Path,
        key: ThumbKey,
        png_bytes: &[u8],
    ) -> bool {
        let Some((width, height, rgba)) = rune::image::png_rgba_bytes(png_bytes) else {
            return false;
        };
        self.accept_thumb(generation, path, key, width, height, rgba)
    }

    /// Decoded thumbnail for an entry, if one arrived. O(1) LRU hit; never decodes on the UI thread.
    pub fn thumbnail(&self, entry: &FileEntry) -> Option<Thumbnail> {
        let key = *self.thumb_keys.get(&entry.path())?;
        self.thumbs
            .lock()
            .unwrap()
            .get(key, &self.thumb_viewport)
            .cloned()
            .map(Thumbnail)
    }

    /// Drops the cached path-to-thumbnail mapping for a single changed path so
    /// only that entry is re-requested on the next thumbnail scan.
    pub fn invalidate_thumb(&mut self, path: &Path) {
        let removed_key = self.thumb_keys.remove(path).is_some();
        let removed_req = self.thumb_requested.remove(path);
        if removed_key || removed_req {
            self.visible_dirty = true;
        }
    }

    /// Asks again for the thumbnails that never arrived, such as those of a disk that was
    /// unplugged meanwhile.
    pub(crate) fn retry_thumbs(&mut self) {
        if !self.thumb_requested.is_empty() {
            self.thumb_requested.clear();
            self.visible_dirty = true;
        }
    }

    /// Drops stale path-to-key mappings whose pixels were trimmed from the shared cache.
    pub(crate) fn prune_stale_thumb_keys(&mut self, thumbs: &ThumbCacheUi) {
        self.thumb_keys.retain(|_, key| thumbs.contains(*key));
        if self.thumb_keys.is_empty() && self.thumb_keys.capacity() > 0 {
            self.thumb_keys.shrink_to_fit();
        }
    }

    /// Switches view mode; the shared selection is untouched.
    pub fn set_mode(&mut self, mode: ViewMode) {
        if self.mode == ViewMode::Columns && mode != ViewMode::Columns {
            self.columns.clear();
        }
        if self.mode == ViewMode::Photos && mode != ViewMode::Photos {
            self.photos.reset_for_directory();
        }
        if self.mode == ViewMode::Details && mode != ViewMode::Details {
            self.details.clear_cache();
        }
        self.mode = mode;
    }
}

impl std::fmt::Debug for FilesState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilesState")
            .field("mode", &self.mode)
            .field("density", &self.density)
            .field("selection", &self.selection)
            .field("details", &self.details)
            .field("list", &self.list)
            .field("grid", &self.grid)
            .field("listing", &self.listing)
            .field("drag", &self.drag)
            .field("rows_version", &self.rows_version)
            .field("visible", &self.visible)
            .finish()
    }
}

/// One drawable thumbnail: straight-alpha RGBA pixels for `El::pixels_fit`.
#[derive(Clone)]
pub struct Thumbnail(pub Pixels);

/// One tag of an entry, as the views draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryTag {
    pub color: crate::theme::Color,
    /// Missing while the views show only the colors.
    pub name: Option<String>,
}

/// The host state a file view is mounted into.
///
/// The integrator implements this on `AppState` (or a pane wrapper). `split_mut` is what
/// lets the keyboard handler mutate the selection while reading the entry order without
/// cloning the listing: an implementation splits two disjoint fields, e.g.
/// `(&mut self.pane_ui.files, &self.dir.entries)`.
pub trait FilesHost: 'static {
    fn rename_editor(&self, _path: &Path) -> Option<El> {
        None
    }

    /// How far below its cell the icon grid's rename field may reach, 0 with none open.
    fn rename_overflow(&self) -> f32 {
        0.0
    }

    /// The pane's file-view state.
    fn files(&self) -> &FilesState;
    /// The pane's file-view state, mutably.
    fn files_mut(&mut self) -> &mut FilesState;
    /// The current entries, in display order.
    fn entries(&self) -> &[FileEntry];
    /// Full listing before temporary omissions (e.g. items lifted into an active drag).
    fn source_entries(&self) -> &[FileEntry] {
        self.entries()
    }
    /// The entries a drag preview draws from.
    fn drag_entries(&self) -> &[FileEntry] {
        self.source_entries()
    }
    fn folder_size(&self, _path: &Path) -> Option<String> {
        None
    }
    fn request_size(&mut self, _path: PathBuf) {}
    fn track_sizes(&self) -> bool {
        false
    }
    /// Color tags assigned to `path`, in display order.
    fn entry_tags(&self, _path: &Path) -> Vec<EntryTag> {
        Vec::new()
    }
    /// Active incremental filter, when one narrows the listing (the empty state
    /// then says "no results" instead of "folder is empty").
    fn filter_query(&self) -> Option<&str> {
        None
    }
    /// Id of the pane this host currently shows (0 when it has only one).
    fn pane_id(&self) -> u32 {
        0
    }
    /// Makes `pane` the active one, so the rest of this host acts on it.
    fn focus_pane(&mut self, _pane: u32, _tx: &mut Tx) {}
    /// Handles a primary press on empty background space inside `pane`.
    /// Returns `true` when the press triggers a configured double-click action.
    fn background_press(&mut self, _pane: u32, _tx: &mut Tx) -> bool {
        false
    }
    /// Whether a double click on empty space does anything.
    fn background_double_click(&self) -> bool {
        false
    }
    /// File-view state of `pane`, active or not.
    fn pane_files_mut(&mut self, _pane: u32) -> Option<&mut FilesState> {
        Some(self.files_mut())
    }
    /// Makes a tile of `pane` draggable, active or not.
    fn pane_drag_source(el: El, _pane: u32, path: &Path) -> El
    where
        Self: Sized,
    {
        attach_drag_source::<Self>(el, path)
    }
    /// Selects `path`, an entry of another column of `pane`, in its own folder, and opens
    /// its context menu at `menu`.
    fn reveal_entry(
        &mut self,
        _pane: u32,
        _path: &Path,
        _is_dir: bool,
        _menu: Option<(f32, f32)>,
        _tx: &mut Tx,
    ) {
    }
    /// Opens an entry whose kind is known, listed or not.
    fn open_entry(&mut self, path: &Path, _is_dir: bool, tx: &mut Tx) {
        self.open_path(path, tx);
    }
    /// Whether folders have an arrow that opens them in place.
    fn has_arrows(&self) -> bool {
        false
    }
    /// Whether the arrows work now: a filter shows the plain folder.
    fn can_open_in_place(&self) -> bool {
        false
    }
    /// Whether the folder at `path` shows its contents below it.
    fn is_open_in_place(&self, _path: &Path) -> bool {
        false
    }
    /// How many folders open in place hold `path`.
    fn open_in_place_level(&self, _path: &Path) -> usize {
        0
    }
    /// Shows the contents of the folder at `path` below it, or hides them.
    fn toggle_in_place(&mut self, _path: &Path, _tx: &mut Tx) {}
    /// Columns view: go to the parent folder.
    fn leave_folder(&mut self, _tx: &mut Tx) {}
    /// Columns view: go into the selected folder.
    fn enter_selected(&mut self, _tx: &mut Tx) {}
    fn quick_preview(&mut self, _tx: &mut Tx) -> bool {
        false
    }
    /// First lines of a text file, or why there are none, once they were read.
    fn preview_text(&self, _entry: &FileEntry) -> Option<String> {
        None
    }
    /// The active palette.
    fn palette(&self) -> Palette;
    /// Whether this pane has keyboard focus (drives selection.inactive).
    fn view_focused(&self) -> bool;
    /// Opens a folder (navigate) or file (default app).
    fn open_path(&mut self, path: &Path, tx: &mut Tx);
    /// Open a folder (or folder inside an archive) in a new tab of the active panel.
    fn open_folder_in_new_tab(&mut self, _path: &Path, _tx: &mut Tx) {}
    /// Whether a plain single click opens entries directly instead of requiring a double click.
    fn single_click(&self) -> bool {
        false
    }
    /// Whether only the icon and name of a List or Details row stand for its entry, and the
    /// rest of the row counts as empty space.
    fn name_clicks(&self) -> bool {
        false
    }
    /// A row was single-clicked, after the selection moved to it. `can_rename` is true when
    /// the click landed on the entry's name (or tile) while it was already the sole selection.
    fn clicked(&mut self, _path: &Path, _can_rename: bool, _tx: &mut Tx) {}
    /// Both halves of the pane at once, for keyboard and click handling.
    fn split_mut(&mut self) -> (&mut FilesState, &[FileEntry]);
    /// A column header was pressed; the view already updated its sort state.
    fn sort_requested(&mut self, _by: SortBy, _reverse: bool) {}
    /// Retry the failed listing.
    fn retry_listing(&mut self, _tx: &mut Tx) {}
    /// Navigate to the failed directory's parent.
    fn open_parent(&mut self, _tx: &mut Tx) {}
    /// Fold or reopen a run of grid tiles.
    fn toggle_grid_section(&mut self, _section: usize, _dir: bool) {}
    /// Drill into a virtual file-kind category in Icons view.
    fn enter_kind(&mut self, _kind: FileKind, _tx: &mut Tx) {}
    /// Return from a drilled-in virtual file-kind category to the grouped overview.
    fn exit_kind(&mut self, _tx: &mut Tx) {}
    fn throw_fold(&self, _path: &Path) -> Option<f32> {
        None
    }
    /// Shared crumpled-sheet and tinted-ball textures for the active throw intro.
    fn throw_art(&self) -> Option<(Pixels, Pixels)> {
        None
    }

    /// Open the entry context menu after a secondary press on its row (the
    /// row handler has already fixed the selection). Rune dispatches a
    /// secondary press to the first ancestor (from the hit node) carrying
    /// `on_secondary_press`, so the pane-level handler never sees presses
    /// on rows: the row itself must open the menu. Hosts without a shell
    /// keep the no-op default.
    fn entry_context_menu(&mut self, _path: &Path, _point: (f32, f32), _tx: &mut Tx) {}
    /// Optional themed icon pixels for an entry at `size` (logical px).
    /// Drawn when the entry has no thumbnail; `None` keeps the placeholder.
    fn icon(&self, _entry: &FileEntry, _size: f32) -> Option<Pixels> {
        None
    }
    /// Per-folder appearance in the icon grid.
    fn folder_style(
        &self,
        _path: &Path,
    ) -> crate::views::shell::icon_overrides::folder::FolderStyle {
        Default::default()
    }
    /// Pointer entered or left a folder tile in Icons view.
    fn folder_hover_changed(&mut self, _path: &Path, _inside: bool, _tx: &mut Tx) {}
    /// Whether a folder tile in Icons view is in its open hover-highlight state.
    fn folder_hover_open(&self, _path: &Path) -> bool {
        false
    }
    /// Cached decoded highlight thumbnails (up to 3) for a folder in Icons view.
    fn folder_highlight_pixels(&self, _entry: &FileEntry) -> Vec<Pixels> {
        Vec::new()
    }
    /// Optional decoded thumbnail for an entry (falls back to [`Self::icon`]).
    ///
    /// Resolved from the mounted file state, so a host that only delegates
    /// [`Self::files`] (like `AppState`) draws thumbnails without its own cache.
    fn thumbnail(&self, entry: &FileEntry) -> Option<Thumbnail> {
        self.files().thumbnail(entry)
    }
    /// Accessible name for the file view (normally the directory it shows).
    fn accessible_name(&self) -> Option<String> {
        None
    }

    /// The drag in progress, once it has left the tab it started from.
    fn carried_drag(&self) -> Option<&crate::files_drag::Carried> {
        None
    }

    /// In-app drag payload for a row: the whole selection when the row is selected,
    /// otherwise just that row.
    fn file_drag_payload(&self, path: &Path) -> Option<crate::files_drag::FileDrag> {
        if let Some(carried) = self.carried_drag() {
            return Some(carried.drag.clone());
        }
        let files = self.files();
        let entries = self.source_entries();
        if !entries.iter().any(|entry| entry.path() == path) {
            return None;
        }
        let sources = if files.selection.is_selected(path) {
            files.selection.selected_in_order(entries)
        } else {
            vec![path.to_path_buf()]
        };
        (!sources.is_empty()).then(|| crate::files_drag::FileDrag {
            sources,
            lead: path.to_path_buf(),
            from_drawer: false,
        })
    }

    /// A payload drag hovered a target. `parent_level` is `None` outside the cascade;
    /// `spring` distinguishes folder rows (which open a child panel) from backgrounds.
    fn drag_hover_target(
        &mut self,
        target: &Path,
        _anchor: &str,
        _parent_level: Option<usize>,
        _spring: bool,
        over: bool,
        _tx: &mut Tx,
    ) {
        let hovered = &mut self.files_mut().drag.hovered;
        if over {
            *hovered = Some(target.to_path_buf());
        } else if hovered.as_deref() == Some(target) {
            *hovered = None;
        }
    }

    /// A payload was dropped on `target`.
    fn drag_drop_target(
        &mut self,
        _payload: &crate::files_drag::FileDrag,
        _target: &Path,
        _copy: bool,
        _tx: &mut Tx,
    ) {
    }

    /// An in-app payload drag started from a row.
    fn drag_session_started(&mut self, payload: &crate::files_drag::FileDrag, _tx: &mut Tx) {
        self.files_mut().drag.dragging = payload.sources.iter().cloned().collect();
    }

    /// The active payload drag finished (dropped, cancelled, escaped or handed off).
    fn drag_session_ended(&mut self, _outcome: rune::PayloadDragOutcome, _tx: &mut Tx) {
        self.files_mut().drag.dragging.clear();
    }

    /// A folder row's cascade anchor element laid out at `rect` (window
    /// points). The host remembers it so the first cascade panel can decide
    /// whether to open right or left of the screen fraction it sits in.
    fn note_cascade_anchor(&mut self, _key: &str, _rect: [f32; 4]) {}

    /// The file view's viewport laid out at `rect` (window points). The host
    /// derives the window width from it (plus inspector when open) for the
    /// cascade's first-panel side decision.
    fn note_cascade_viewport(&mut self, _rect: [f32; 4]) {}
}

/// One action a file view asked the host to perform.
///
/// Views never touch the filesystem: they record the intent and the shell drains it with
/// [`FilesPane::take_actions`] after the frame (navigate, launch, retry, re-sort).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FilesAction {
    /// Open a folder (navigate in-app) or a file (default application).
    Open(PathBuf),
    /// Retry the failed listing.
    Retry,
    /// Open the parent of the failed directory.
    OpenParent,
    /// A column header requested a new sort order.
    Sort {
        /// Sort key.
        by: SortBy,
        /// Descending when true.
        reverse: bool,
    },
}

/// How the visible row keys changed after a rebuild.
///
/// Drives Rune's virtual-row identity versioning: a pure append keeps the version so
/// `virtual_rows_append_only` only has to read the new keys, while any reorder, filter or
/// replacement bumps it and forces a full rekey.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowsDelta {
    /// Same keys in the same order (metadata refreshed in place).
    Unchanged,
    /// The old keys are a prefix of the new ones.
    Appended,
    /// Keys changed, moved or disappeared.
    Rekeyed,
}

/// Classifies `new` against `old` by path.
pub fn rows_delta(old: &[FileEntry], new: &[FileEntry]) -> RowsDelta {
    let prefix = old.iter().zip(new).all(|(a, b)| a.path() == b.path());
    if !prefix {
        return RowsDelta::Rekeyed;
    }
    match new.len().cmp(&old.len()) {
        std::cmp::Ordering::Equal => RowsDelta::Unchanged,
        std::cmp::Ordering::Greater => RowsDelta::Appended,
        std::cmp::Ordering::Less => RowsDelta::Rekeyed,
    }
}

/// One mountable file pane: the listing's entries plus [`FilesState`].
///
/// This is the concrete [`FilesHost`] the shell can hang off a pane. It owns the UI-side
/// listing model (sort, filter, visible entries) and records what the views ask for as
/// [`FilesAction`]s instead of touching the filesystem itself:
///
/// ```ignore
/// let mut pane = FilesPane::new(appearance);
/// pane.change_directory(dir.clone(), Vec::new());
/// pane.set_entries(entries);          // streaming batches, in listing order
/// pane.set_listing(ListingUi::Loading);
/// let el = files::view(&pane);        // inside the shell's view
/// for action in pane.take_actions() { // after the frame
///     // Open(p) -> navigate or launch, Up -> parent, Retry -> retry, ...
/// }
/// ```
///
/// Filtering runs in [`Self::set_entries`] / [`Self::set_filter`], never per frame.
/// Ordering is delegated: [`Self::set_sort`] records the requested [`SortSpec`] and the
/// shell feeds the core-sorted listing, so the UI thread never sorts a large listing.
/// [`Self::entries`] is the visible slice the virtualized views index.
pub struct FilesPane {
    files: FilesState,
    appearance: Appearance,
    focused: bool,
    sort: SortSpec,
    filters: filter::FilterSpec,
    filter: String,
    filter_lower: String,
    location: Option<PathBuf>,
    /// Full listing in display order (the core sorts off-thread).
    listing: Vec<FileEntry>,
    /// Unfiltered or every entry matches: all views borrow the original slice.
    use_listing: bool,
    /// Only materialized when the filter excludes some entries.
    entries: Vec<FileEntry>,
    /// Paths temporarily folded into a paper ball and hidden from the views.
    omitted: HashSet<PathBuf>,
    actions: Vec<FilesAction>,
    /// Listing generation the current listing was streamed for.
    stream_generation: Option<Generation>,
    /// Staging buffer for grouped navigation or a refresh so the visible listing,
    /// scroll position and thumbnails stay intact until the sorted result
    /// arrives and swaps in atomically.
    refresh_listing: Option<Vec<FileEntry>>,
    /// Folders open in place.
    tree: tree::Tree,
}

/// Thumbnail requests one scan may queue (covers a full 1080p/1440p icon grid).
pub const THUMB_REQUEST_LIMIT: usize = 128;
/// Entries assumed visible while a pane's viewport has not been measured yet.
const UNMEASURED_THUMB_WINDOW: usize = 48;
/// Pending request correlations kept before the oldest are dropped.
const THUMB_PENDING_CAP: usize = 512;

/// 1x1 transparent PNG, enough for tests to prove the decode-and-cache path
/// without pulling an encoder into the UI crate.
#[cfg(test)]
pub(crate) const TEST_PNG_1X1: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];

fn matches_filter(entry: &FileEntry, lower: &str) -> bool {
    let name = entry.name().as_encoded_bytes();
    if name.is_ascii() {
        let Some((&first, rest)) = lower.as_bytes().split_first() else {
            return true;
        };
        return name.windows(lower.len()).any(|window| {
            window[0].to_ascii_lowercase() == first && window[1..].eq_ignore_ascii_case(rest)
        });
    }
    entry.display_name().to_lowercase().contains(lower)
}

fn entry_visible(
    entry: &FileEntry,
    lower: &str,
    omitted: &HashSet<PathBuf>,
    active_kind: Option<FileKind>,
    filters: &filter::FilterSpec,
) -> bool {
    if omitted.contains(&entry.path()) {
        return false;
    }
    if let Some(kind) = active_kind
        && (entry.kind.is_dir() || kind::classify_entry(entry) != kind)
    {
        return false;
    }
    matches_filter(entry, lower) && filters.matches(entry)
}

/// Every row of a pane before filtering. A filter or another view leaves only its listing.
fn source_rows<'a>(
    tree: &'a tree::Tree,
    entries: &'a [FileEntry],
    listing: &'a [FileEntry],
) -> &'a [FileEntry] {
    if !tree.shown {
        listing
    } else if tree.full.is_empty() {
        entries
    } else {
        &tree.full
    }
}

impl FilesPane {
    /// Keep the rows, selection and decoded images. Pending requests belong to
    /// the old window's generation counter and cannot complete in the new one.
    pub(crate) fn change_window(&mut self) {
        self.cancel_refresh();
        self.files.thumb_class = None;
        self.files.thumb_pending.clear();
        self.files.visible_dirty = true;
        self.set_focused(true);
    }

    pub fn summary(&self) -> selection::Summary {
        self.files.selection.summary(self.entries())
    }

    /// Inactive tabs will re-list on activation. Keep their interaction state only.
    pub fn suspend(&mut self) {
        self.use_listing = true;
        self.files.grid.reset_folds();
        self.files.photos.reset_for_directory();
        self.files.details.clear_cache();
        self.listing = Vec::new();
        self.entries = Vec::new();
        self.omitted = HashSet::new();
        self.stream_generation = None;
        self.refresh_listing = None;
        self.files.columns.clear();
        self.tree.suspend();
        self.files.selection.invalidate();
        self.files.thumb_viewport = Arc::default();
        self.files.thumb_keys = HashMap::new();
        self.files.thumb_pending = HashMap::new();
        self.files.thumb_requested = HashSet::new();
        self.files.thumb_cancel_needed = true;
    }

    /// Hides `paths` from the visible entries until they are restored or vanish.
    pub fn set_omitted_paths(&mut self, paths: &[PathBuf]) {
        let next: HashSet<PathBuf> = paths.iter().cloned().collect();
        self.set_omitted(next);
    }

    /// Removes paths from the hidden set without touching the rest.
    pub fn restore_paths(&mut self, paths: &[PathBuf]) {
        if !paths.iter().any(|path| self.omitted.contains(path)) {
            return;
        }
        for path in paths {
            self.omitted.remove(path);
        }
        self.files.visible_dirty = true;
        self.refilter();
    }

    /// Shows every temporarily hidden entry again.
    pub fn clear_omitted(&mut self) {
        if !self.omitted.is_empty() {
            self.set_omitted(HashSet::new());
        }
    }

    fn set_omitted(&mut self, next: HashSet<PathBuf>) {
        if self.omitted == next {
            return;
        }
        self.omitted = next;
        self.files.visible_dirty = true;
        self.refilter();
    }

    pub fn finish_stream(&mut self) {
        if self.refresh_listing.is_some() {
            return;
        }
        self.stream_generation = None;
        if self.listing.capacity() > self.listing.len() + 1024 {
            self.listing.shrink_to_fit();
        }
        // A streamed listing starts without the contents of the open folders.
        if self.has_tree() && !self.tree.shown {
            self.refilter();
        }
        self.prune_after_stream();
        if self.listing.len() >= 4096 {
            cajonera_core::platform::trim_process_heap();
        }
    }

    fn prune_after_stream(&mut self) {
        let before = self.omitted.len();
        let listing = source_rows(&self.tree, &self.entries, &self.listing);
        self.omitted
            .retain(|path| listing.iter().any(|entry| entry.path() == *path));
        if self.omitted.len() != before {
            self.refilter();
        }
        if !self.files.thumb_keys.is_empty() || !self.files.thumb_requested.is_empty() {
            let live: HashSet<PathBuf> =
                self.source_entries().iter().map(FileEntry::path).collect();
            self.files
                .thumb_keys
                .retain(|path, _| live.contains(path.as_path()));
            self.files
                .thumb_requested
                .retain(|path| live.contains(path.as_path()));
        }
        self.files
            .selection
            .retain_entries(source_rows(&self.tree, &self.entries, &self.listing));
        if !self.use_listing {
            self.files.selection.retain_visible(&self.entries);
        }
    }

    /// Starts a buffered listing: incoming batches and metadata
    /// accumulate off-screen until [`Self::apply_order`] swaps the sorted
    /// listing in atomically, preventing empty-frame flashes and scroll resets.
    pub fn begin_refresh(&mut self, generation: Generation) {
        if self.stream_generation == Some(generation) && self.refresh_listing.is_some() {
            return;
        }
        self.stream_generation = Some(generation);
        self.refresh_listing = Some(Vec::with_capacity(self.listing.len()));
    }

    /// Seeds a freshly created pane from another pane's ready listing of the same
    /// folder, including its cached thumbnails when both show the same view.
    ///
    /// The new pane can render the sorted rows immediately; its first listing then
    /// runs as a buffered same-directory refresh so rows neither stream unsorted
    /// nor flash through an empty frame while the worker catches up.
    pub fn seed_from(&mut self, source: &FilesPane) -> bool {
        if self.location.is_some() {
            return false;
        }
        let Some(path) = source.location() else {
            return false;
        };
        self.location = Some(path.to_path_buf());
        self.sort = source.sort;
        self.tree.clear();
        self.listing = source.listing.clone();
        self.use_listing = true;
        self.entries.clear();
        self.omitted.clear();
        self.filters.clear();
        self.filter.clear();
        self.filter_lower.clear();
        self.files.selection.clear();
        if self.files.mode == ViewMode::Columns {
            self.files.columns.navigate(path, None);
        }
        if self.files.mode == source.files.mode {
            self.files.thumb_class = source.files.thumb_class;
            self.files.thumb_documents = source.files.thumb_documents;
            self.files.thumb_keys = source.files.thumb_keys.clone();
        }
        self.files.listing = ListingUi::Ready;
        self.files.entries_changed();
        self.refilter();
        self.files.visible_dirty = true;
        true
    }

    /// Bound the initial buffer to `limit` rows. Large folders still stream, while
    /// same-directory refreshes keep the existing rows until the atomic swap.
    pub(crate) fn release_large_listing(&mut self, generation: Generation, limit: usize) -> bool {
        if !matches!(self.files.listing, ListingUi::Loading)
            || !self.listing.is_empty()
            || self
                .refresh_listing
                .as_ref()
                .is_none_or(|rows| rows.len() <= limit)
        {
            return false;
        }
        let rows = self.refresh_listing.take().unwrap();
        self.cancel_refresh();
        self.begin_stream(generation);
        self.append_entries(rows);
        true
    }

    /// Whether a listing is currently buffering off-screen.
    pub fn is_refreshing(&self) -> bool {
        self.refresh_listing.is_some()
    }

    /// Discards an in-flight buffered refresh (e.g. on `ListingFailed`).
    pub fn cancel_refresh(&mut self) {
        self.refresh_listing = None;
        self.stream_generation = None;
    }

    /// Invalidates the cached thumbnail for a single path (e.g. modified or
    /// renamed by the watcher or an operation) without flashing the rest of the
    /// directory.
    pub fn invalidate_thumb(&mut self, path: &Path) {
        self.files.invalidate_thumb(path);
    }

    // Metadata always precedes ListingDone; only completed listings are sorted.
    pub fn update_metadata(&mut self, updates: Vec<cajonera_core::MetaUpdate>) {
        if let Some(pending) = &mut self.refresh_listing {
            for update in updates {
                if let Some(entry) = pending.get_mut(update.id as usize)
                    && entry.id == update.id
                {
                    entry.readonly = update.readonly;
                    entry.size = update.size;
                    entry.modified = update.modified;
                    entry.mime = update.mime;
                    if let Some(icon) = update.icon {
                        entry.icon = icon;
                    }
                    entry.meta = update.meta;
                    entry.extra = update.extra;
                }
            }
            return;
        }
        self.files.selection.invalidate();
        self.files.visible_dirty = true;
        let mut mime_changed = false;
        let mut membership_changed = false;
        let check_membership = self.filters.depends_on_metadata();
        for update in updates {
            if let Some(entry) = self.listing.get_mut(update.id as usize)
                && entry.id == update.id
            {
                if entry.mime.as_ref().map(|m| m.mime.as_str())
                    != update.mime.as_ref().map(|m| m.mime.as_str())
                {
                    mime_changed = true;
                }
                let was_match =
                    check_membership && !membership_changed && self.filters.matches(entry);
                entry.readonly = update.readonly;
                entry.size = update.size;
                entry.modified = update.modified;
                entry.mime = update.mime;
                if let Some(icon) = update.icon {
                    entry.icon = icon;
                }
                entry.meta = update.meta;
                entry.extra = update.extra;
                if check_membership && !membership_changed {
                    membership_changed = was_match != self.filters.matches(entry);
                }
                if !self.use_listing
                    && !self.tree.shown
                    && let Ok(i) = self.entries.binary_search_by_key(&entry.id, |e| e.id)
                {
                    self.entries[i].clone_from(entry);
                }
            }
        }
        if mime_changed
            && (self.files.mode == ViewMode::Photos
                || (self.files.mode == ViewMode::Grid && self.files.grid.group_by_kind))
        {
            self.files.entries_changed();
            membership_changed |= self.active_kind().is_some();
        }
        if membership_changed || self.tree.shown {
            self.refilter();
        }
    }

    /// Apply a worker permutation in place. IDs are dense within one listing;
    /// positions, unlike IDs, change on every sort.
    pub fn apply_order(&mut self, order: &[u32]) -> bool {
        if let Some(mut pending) = self.refresh_listing.take() {
            self.stream_generation = None;
            if order.len() == pending.len()
                && !pending.iter().map(|e| e.id).eq(order.iter().copied())
            {
                let mut positions = vec![0; order.len()];
                let mut valid = true;
                for (i, entry) in pending.iter().enumerate() {
                    if let Some(pos) = positions.get_mut(entry.id as usize) {
                        *pos = i;
                    } else {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    for (i, &id) in order.iter().enumerate() {
                        if let Some(&j) = positions.get(id as usize) {
                            positions[pending[i].id as usize] = j;
                            pending.swap(i, j);
                        }
                    }
                }
            }
            if pending.capacity() > pending.len() + 1024 {
                pending.shrink_to_fit();
            }
            self.listing = pending;
            self.files.selection.invalidate();
            self.files.entries_changed();
            self.refilter();
            self.prune_after_stream();
            self.files.visible_dirty = true;
            return true;
        }
        if self.listing.capacity() > self.listing.len() + 1024 {
            self.listing.shrink_to_fit();
        }
        if order.len() != self.listing.len()
            || self.listing.iter().map(|e| e.id).eq(order.iter().copied())
        {
            return false;
        }
        let mut positions = vec![0; order.len()];
        for (i, entry) in self.listing.iter().enumerate() {
            let Some(pos) = positions.get_mut(entry.id as usize) else {
                return false;
            };
            *pos = i;
        }
        for (i, &id) in order.iter().enumerate() {
            let Some(&j) = positions.get(id as usize) else {
                return false;
            };
            positions[self.listing[i].id as usize] = j;
            self.listing.swap(i, j);
        }
        self.files.entries_changed();
        self.refilter();
        true
    }

    /// A pane in Details mode.
    pub fn new(appearance: Appearance) -> Self {
        let mut files = FilesState::new(ViewMode::Details);
        // Enable Rune's versioned row identity from the start; rebuild() maintains it.
        files.entries_changed();
        Self {
            files,
            appearance,
            focused: true,
            sort: SortSpec::default(),
            filters: filter::FilterSpec::default(),
            filter: String::new(),
            filter_lower: String::new(),
            location: None,
            listing: Vec::new(),
            use_listing: true,
            entries: Vec::new(),
            omitted: HashSet::new(),
            actions: Vec::new(),
            stream_generation: None,
            refresh_listing: None,
            tree: tree::Tree::default(),
        }
    }

    /// The directory shown, if known (used as the accessible name).
    pub fn location(&self) -> Option<&Path> {
        self.location.as_deref()
    }

    /// Points the pane at another directory.
    ///
    /// Clears the filter, selection, cut marks, anchor and cursor: paths from the old
    /// listing must never leak into the new one.
    pub fn change_directory(&mut self, path: impl Into<PathBuf>, entries: Vec<FileEntry>) {
        self.files.entries_changed();
        let path = path.into();
        let left = std::mem::take(&mut self.listing);
        let left_large = left.len() >= 4096;
        self.files.columns.navigate(
            &path,
            (self.files.mode == ViewMode::Columns).then_some(left),
        );
        if left_large && self.files.mode != ViewMode::Columns {
            cajonera_core::platform::trim_process_heap();
        }
        self.location = Some(path);
        self.files.selection.clear();
        self.files.grid.exit_kind();
        self.files.grid.reset_folds();
        self.files.photos.reset_for_directory();
        self.files.details.clear_cache();
        self.filters.clear();
        self.filter.clear();
        self.filter_lower.clear();
        self.omitted.clear();
        self.tree.clear();
        self.listing = entries;
        // Leave shared pixels available to other panes. Forget local correlations.
        self.stream_generation = None;
        self.refresh_listing = None;
        self.files.thumb_viewport = Arc::default();
        self.files.thumb_keys.clear();
        self.files.thumb_pending.clear();
        self.files.thumb_requested.clear();
        self.files.thumb_class = None;
        self.files.thumb_cancel_needed = true;
        self.files.set_visible(0..0);
        self.files.visible_dirty = true;
        self.rebuild();
    }

    /// Replaces the listing (streaming batches included) without losing identity.
    ///
    /// `entries` must be in display order: the core sorts on its worker (architecture
    /// §"Background sort") and the UI never re-sorts a large listing. Selection and cursor
    /// survive by path; vanished paths are dropped, filtered-out paths stay selected. The
    /// filter runs once here, not per frame.
    #[cfg(test)]
    pub fn set_entries(&mut self, entries: Vec<FileEntry>) {
        if rows_delta(&self.listing, &entries) == RowsDelta::Rekeyed {
            self.files.entries_changed();
        }
        self.listing = entries;
        self.stream_generation = None;
        self.rebuild();
    }

    /// Starts a streaming listing: the first batch of `generation` replaces the
    /// previous listing instead of appending to it.
    ///
    /// A watcher re-list of the same directory reuses paths, so appending its
    /// batches to the previous listing would duplicate rows. Selection survives
    /// (it is path-keyed); the row version is bumped because the row list shrank.
    pub fn begin_stream(&mut self, generation: Generation) {
        self.files.selection.invalidate();
        if self.stream_generation == Some(generation) && self.refresh_listing.is_none() {
            return;
        }
        self.stream_generation = Some(generation);
        self.refresh_listing = None;
        self.use_listing = true;
        self.tree.shown = false;
        self.tree.full = Vec::new();
        if self.listing.capacity() > 4096 {
            self.listing = Vec::new();
        } else {
            self.listing.clear();
        }
        if self.entries.capacity() > 4096 {
            self.entries = Vec::new();
        } else {
            self.entries.clear();
        }
        self.files.grid.reset_folds();
        self.files.set_visible(0..0);
        self.files.visible_dirty = true;
        // Keep cached thumbnails across same-directory refreshes so unchanged
        // files do not flash back to generic placeholders; changed paths are
        // invalidated individually and vanished paths are pruned in
        // `finish_stream`.
        self.files.entries_changed();
    }

    /// Appends one streaming batch, keeping row identity by path.
    ///
    /// The listing extends in arrival order (the core re-sorts at the end) and only
    /// the delta is filtered: with no filter the visible slice is a prefix extension,
    /// so Rune's append-only fast path stays enabled. Selection is path-keyed, so it
    /// survives; with a filter the cursor is kept on a visible row.
    pub fn append_entries(&mut self, entries: Vec<FileEntry>) {
        if let Some(pending) = &mut self.refresh_listing {
            pending.extend(entries);
            return;
        }
        self.files.selection.invalidate();
        if entries.is_empty() {
            return;
        }
        let active_kind = self.active_kind();
        let matches = |e: &FileEntry| {
            entry_visible(
                e,
                &self.filter_lower,
                &self.omitted,
                active_kind,
                &self.filters,
            )
        };
        if self.files.grid.has_folds() {
            self.files.grid.project(
                entries.iter().filter(|e| matches(e)),
                &mut self.entries,
                true,
            );
            self.listing.extend(entries);
            self.files.visible_dirty = true;
            return;
        }
        let filtered = !self.filters.is_empty()
            || !self.filter_lower.is_empty()
            || !self.omitted.is_empty()
            || active_kind.is_some();
        if self.use_listing && filtered {
            let gap = entries.iter().position(|e| !matches(e));
            if let Some(gap) = gap {
                let mut visible: Vec<FileEntry> = self
                    .listing
                    .iter()
                    .filter(|e| matches(e))
                    .cloned()
                    .collect();
                visible.extend(entries[..gap].iter().filter(|e| matches(e)).cloned());
                visible.extend(entries[gap + 1..].iter().filter(|e| matches(e)).cloned());
                self.use_listing = false;
                self.entries = visible;
            }
        } else if !self.use_listing {
            self.entries
                .extend(entries.iter().filter(|e| matches(e)).cloned());
        }
        self.listing.extend(entries);
        self.files.visible_dirty = true;
    }

    /// Records the requested sort order (the shell asks the core to apply it).
    ///
    /// The host does not reorder entries itself: a header press becomes
    /// [`FilesAction::Sort`] and the next listing arrives already ordered.
    pub fn set_sort(&mut self, sort: SortSpec) {
        self.sort = sort;
        self.files.details.sort_by = sort.by;
        self.files.details.sort_reverse = sort.reverse;
        let col = match sort.by {
            SortBy::Name => Some(details::ColumnId::Name),
            SortBy::Size => Some(details::ColumnId::Size),
            SortBy::Type => Some(details::ColumnId::Type),
            SortBy::Modified => Some(details::ColumnId::Modified),
            SortBy::Extension
            | SortBy::Created
            | SortBy::Accessed
            | SortBy::Permissions
            | SortBy::Owner
            | SortBy::Group => None,
        };
        let dir = if sort.reverse {
            rune_kit::SortDir::Descending
        } else {
            rune_kit::SortDir::Ascending
        };
        match col {
            Some(col) => self.files.details.table.set_sort(col.id(), dir),
            None => self.files.details.table.set_sort("", dir),
        }
    }

    /// The current sort order.
    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    /// Sets the case-insensitive name filter; `""` clears it.
    ///
    /// Only the filter pass runs over the cached listing, never a re-sort.
    pub fn set_filter(&mut self, query: &str) {
        if self.filter == query {
            return;
        }
        let lower = query.to_lowercase();
        self.filter = query.to_owned();
        if self.filter_lower == lower {
            return;
        }

        // Test the folded strings: Unicode lowercasing can change earlier
        // characters as the query grows (for example, Greek final sigma).
        let narrower = !self.filter_lower.is_empty() && lower.contains(&self.filter_lower);
        let wider = !lower.is_empty() && self.filter_lower.contains(&lower);
        if self.filter_lower.is_empty() || lower.is_empty() {
            self.files.entries_changed();
        }
        self.filter_lower = lower;
        self.files.visible_dirty = true;
        if self.files.grid.reset_folds()
            || !self.filters.is_empty()
            || !self.omitted.is_empty()
            || self.active_kind().is_some()
        {
            self.refilter();
            return;
        }
        if self.use_listing {
            if !wider {
                self.refilter();
            }
        } else if narrower {
            // Every possible match is already visible. Retain keeps listing
            // order and owns the same paths, icons and metadata as before.
            let old_len = self.entries.len();
            self.entries
                .retain(|entry| matches_filter(entry, &self.filter_lower));
            if self.entries.len() != old_len {
                self.files.entries_changed();
                if self.entries.len() < self.entries.capacity() / 4 {
                    self.entries.shrink_to_fit();
                }
                self.files.selection.retain_visible(&self.entries);
            }
        } else if wider {
            self.widen_filter();
        } else {
            self.refilter();
        }
    }

    /// The previous matches are an ordered subsequence and all still match.
    /// Keep the common prefix and rebuild only from the first new match.
    fn widen_filter(&mut self) {
        let mut next = 0;
        for (i, entry) in self.listing.iter().enumerate() {
            if self.entries.get(next).is_some_and(|old| {
                old.id == entry.id && old.path().as_os_str() == entry.path().as_os_str()
            }) {
                next += 1;
            } else if matches_filter(entry, &self.filter_lower) {
                if i == next {
                    // Everything through this new match is visible. The wider
                    // query may now cover the whole folder again.
                    self.refilter_after_prefix(i + 1);
                    return;
                }
                if next < self.entries.len() {
                    self.files.entries_changed();
                }
                self.entries.truncate(next);
                self.entries.push(entry.clone());
                self.entries.extend(
                    self.listing[i + 1..]
                        .iter()
                        .filter(|e| matches_filter(e, &self.filter_lower))
                        .cloned(),
                );
                self.files.selection.retain_visible(&self.entries);
                return;
            }
        }
    }

    /// The current filter text.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The active view mode.
    pub fn mode(&self) -> ViewMode {
        self.files.mode
    }

    /// Switches Details / List / Grid; the shared selection is untouched.
    ///
    /// Leaving Grid mode exits any virtual kind drill-in so Details/List show
    /// the full directory while preserving the pane's `group_by_kind` toggle.
    pub fn set_mode(&mut self, mode: ViewMode) {
        let shown = self.active_kind();
        self.files.set_mode(mode);
        if mode != ViewMode::Grid {
            self.files.grid.exit_kind();
        }
        // Only Details shows folders open in place.
        if self.has_tree() != self.tree.shown {
            self.files.visible_dirty = true;
            self.rebuild();
        }
        // Photos shows pictures only, and so does a drilled-in category.
        if self.active_kind() != shown || (mode != ViewMode::Grid && self.files.grid.has_folds()) {
            self.files.grid.reset_folds();
            self.files.entries_changed();
            self.files.visible_dirty = true;
            self.refilter();
        }
    }

    /// The only selected entry, when it is a folder.
    pub fn selected_dir(&self) -> Option<PathBuf> {
        columns::selected_dir(&self.files, self.entries())
    }

    /// Whether Icons view groups loose files into virtual category folders.
    pub fn group_by_kind(&self) -> bool {
        self.files.grid.group_by_kind
    }

    /// The only kind of file shown: the category drilled into in Icons view, or
    /// pictures in Photos view. Selection, Ctrl+A, ranges and the item count all
    /// follow the narrowed entries.
    pub fn active_kind(&self) -> Option<FileKind> {
        match self.files.mode {
            ViewMode::Grid => self.files.grid.active_kind(),
            ViewMode::Photos => Some(FileKind::Images),
            _ => None,
        }
    }

    /// The virtual file-kind category drilled into in Icons view ("Group by Kind").
    /// Unlike [`active_kind`](Self::active_kind), this is `None` in Photos view so
    /// switching to Photos never appends a fake `Images` breadcrumb segment or
    /// enables Back/Up navigation.
    pub fn drilled_kind(&self) -> Option<FileKind> {
        match self.files.mode {
            ViewMode::Grid => self.files.grid.active_kind(),
            _ => None,
        }
    }

    /// Enables or disables "Group by Kind" for this pane's Icons view.
    pub fn set_group_by_kind(&mut self, enabled: bool) {
        if self.files.grid.set_group_by_kind(enabled) {
            self.files.grid.reset_folds();
            self.files.entries_changed();
            self.files.visible_dirty = true;
            self.refilter();
        }
    }

    /// Toggles "Group by Kind" for this pane's Icons view.
    pub fn toggle_group_by_kind(&mut self) {
        self.set_group_by_kind(!self.files.grid.group_by_kind);
    }

    /// Drills into a virtual file-kind category in Icons view.
    pub fn enter_kind(&mut self, kind: FileKind) {
        if self.files.mode != ViewMode::Grid || !self.files.grid.group_by_kind {
            return;
        }
        if self.files.grid.enter_kind(kind) {
            self.files.selection.clear();
            self.files.entries_changed();
            self.files.visible_dirty = true;
            self.refilter();
        }
    }

    /// Returns from a drilled-in virtual category to the grouped overview.
    pub fn exit_kind(&mut self) -> bool {
        if self.files.grid.exit_kind() {
            self.files.grid.reset_folds();
            self.files.selection.clear();
            self.files.entries_changed();
            self.files.visible_dirty = true;
            self.refilter();
            true
        } else {
            false
        }
    }

    /// Light or dark palette.
    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.appearance = appearance;
    }

    /// Whether this pane owns the keyboard (drives the active vs inactive selection).
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Sets the listing status shown by the empty/loading/error states.
    pub fn set_listing(&mut self, listing: ListingUi) {
        self.files.listing = listing;
    }

    /// Drains the actions requested since the last call.
    pub fn take_actions(&mut self) -> Vec<FilesAction> {
        std::mem::take(&mut self.actions)
    }

    /// The visible entries, in display order.
    pub fn entries(&self) -> &[FileEntry] {
        if self.use_listing {
            &self.listing
        } else {
            &self.entries
        }
    }

    /// Every row in display order (before filtering), with those of the folders open in place.
    pub fn source_entries(&self) -> &[FileEntry] {
        source_rows(&self.tree, &self.entries, &self.listing)
    }

    /// The entries of the folder the pane shows, and nothing from the ones open in place.
    pub fn own_entries(&self) -> &[FileEntry] {
        &self.listing
    }

    // ---- folders open in place ------------------------------------------------------

    /// Whether folders can be opened in place now. A filter shows the plain folder.
    fn can_open_folders(&self) -> bool {
        self.files.mode == ViewMode::Details
            && self.filter_lower.is_empty()
            && self.filters.is_empty()
    }

    /// Whether rows of folders open in place are due among the visible ones.
    pub(crate) fn has_tree(&self) -> bool {
        !self.tree.open.is_empty() && self.can_open_folders()
    }

    /// The folders open in place, for the loader.
    pub(crate) fn open_folders(
        &mut self,
    ) -> impl Iterator<Item = (&PathBuf, &mut tree::OpenFolder)> {
        self.tree.open.iter_mut()
    }

    /// Opens the folder at `path` in place. Its contents come later, from the loader.
    pub(crate) fn open_in_place(&mut self, path: &Path) {
        self.tree.open.entry(path.to_path_buf()).or_default();
        self.refresh_tree();
    }

    /// Hides the contents of the folder at `path`. The selection leaves with them.
    pub(crate) fn close_in_place(&mut self, path: &Path) {
        self.tree.close(path);
        let inside = |at: &Path| at != path && at.starts_with(path);
        if self.files.selection.cursor().is_some_and(inside) {
            self.files.selection.select_only(path);
        }
        self.refresh_tree();
    }

    /// Shows what the open folders hold now.
    pub(crate) fn refresh_tree(&mut self) {
        self.files.entries_changed();
        self.files.visible_dirty = true;
        self.rebuild();
    }

    fn show_tree(&mut self) {
        let rows = self.tree.rows(&self.listing);
        let visible = if self.omitted.is_empty() {
            self.tree.full = Vec::new();
            rows
        } else {
            let visible = tree::without(&rows, &self.omitted);
            self.tree.full = rows;
            visible
        };
        let current = if self.use_listing {
            &self.listing
        } else {
            &self.entries
        };
        if rows_delta(current, &visible) == RowsDelta::Rekeyed {
            self.files.entries_changed();
        }
        self.tree.shown = true;
        self.use_listing = false;
        self.entries = visible;
        self.files.selection.retain_visible(&self.entries);
    }

    // ---- thumbnails -----------------------------------------------------------------

    /// The entry window the views can show, before the first `on_visible_rows` report.
    fn visible_entries(&self) -> Range<usize> {
        let len = self.entries().len();
        let range = if self.files.visible.is_empty() {
            // A freshly mounted pane (new split, re-listed folder) has not been
            // measured yet, and a re-list resets the reported window to empty
            // without the view reporting it again. A 1x1 page would request only
            // the first thumbnail, so assume a generous window until a real
            // measurement arrives (the plan is bounded by THUMB_REQUEST_LIMIT).
            let measured = match self.files.mode {
                ViewMode::Grid => {
                    self.files.grid.viewport.0 > 0.0 && self.files.grid.viewport.1 > 0.0
                }
                ViewMode::Photos => {
                    self.files.photos.viewport.0 > 0.0 && self.files.photos.viewport.1 > 0.0
                }
                ViewMode::Details => self.files.details.viewport_h > 0.0,
                ViewMode::List | ViewMode::Columns => self.files.list.viewport_h > 0.0,
            };
            if !measured {
                return 0..UNMEASURED_THUMB_WINDOW.min(len);
            }
            let page = match self.files.mode {
                ViewMode::Grid => {
                    let grid = &self.files.grid;
                    grid.page(self.files.density)
                }
                ViewMode::Photos => UNMEASURED_THUMB_WINDOW,
                ViewMode::Details => page_rows(
                    self.files.details.viewport_h,
                    self.files.density.details_row(),
                ),
                ViewMode::List | ViewMode::Columns => {
                    page_rows(self.files.list.viewport_h, self.files.density.list_row())
                }
            };
            0..page.max(1)
        } else {
            self.files.visible.clone()
        };
        range.start.min(len)..range.end.min(len)
    }

    /// Paths in the visible window that still need a thumbnail, at most `limit`.
    #[cfg(test)]
    pub fn plan_thumb_requests(&mut self, limit: usize) -> Vec<PathBuf> {
        self.plan_thumb_requests_preserving(limit, None)
    }

    /// Like [`Self::plan_thumb_requests`], keeping `pinned` (such as an in-flight
    /// inspector rendition registered in `thumb_pending`) from being pruned or
    /// cancelled when the user scrolls away from the selected entry.
    pub fn plan_thumb_requests_preserving(
        &mut self,
        limit: usize,
        pinned: Option<Generation>,
    ) -> Vec<PathBuf> {
        let range = self.visible_entries();
        let len = self.entries().len();

        // Keep pending/requested bookkeeping only for the visible window plus a
        // small overscan margin; if every pending request scrolled out of view,
        // flag the worker queue to cancel stale decodes before queueing new ones.
        if !self.files.thumb_pending.is_empty() || !self.files.thumb_requested.is_empty() {
            let entries = if self.use_listing {
                &self.listing
            } else {
                &self.entries
            };
            let overscan = range.len().max(32);
            let keep = range.start.saturating_sub(overscan)..(range.end + overscan).min(len);
            let keep_paths: HashSet<PathBuf> = entries[keep].iter().map(FileEntry::path).collect();
            let had_pending = !self.files.thumb_pending.is_empty();
            self.files.thumb_pending.retain(|generation, (path, _)| {
                Some(*generation) == pinned || keep_paths.contains(path.as_path())
            });
            self.files
                .thumb_requested
                .retain(|path| keep_paths.contains(path.as_path()));
            if had_pending && self.files.thumb_pending.is_empty() {
                self.files.thumb_cancel_needed = true;
            }
        }

        let mut wanted = Vec::new();
        let mut has_more = false;
        {
            let mut thumbs = self.files.thumbs.lock().unwrap();
            for entry in &self.entries()[range] {
                if entry.kind != EntryKind::File || !self.files.requests_thumbnail(entry) {
                    continue;
                }
                // A key whose pixels were evicted from the bounded LRU cache is
                // re-requested: the on-disk cache makes it cheap.
                let cached = self
                    .files
                    .thumb_keys
                    .get(&entry.path())
                    .is_some_and(|key| thumbs.get(*key, &self.files.thumb_viewport).is_some());
                if cached || self.files.thumb_requested.contains(&entry.path()) {
                    continue;
                }
                if wanted.len() >= limit {
                    has_more = true;
                    break;
                }
                wanted.push(entry.path());
            }
        }
        if has_more {
            self.files.visible_dirty = true;
        }
        if self.files.thumb_requested.len() > 4096 {
            self.files.thumb_requested.clear();
        }
        self.files.thumb_requested.extend(wanted.iter().cloned());
        wanted
    }

    /// Filters the listing and reconciles selection and row identity.
    ///
    /// Runs when entries or the filter change, never per frame.
    fn rebuild(&mut self) {
        // Paths that still exist survive; filtered-out ones stay selected on purpose.
        if self.has_tree() {
            self.refilter();
            self.files.selection.retain_entries(source_rows(
                &self.tree,
                &self.entries,
                &self.listing,
            ));
            return;
        }
        self.files.selection.retain_entries(&self.listing);
        self.refilter();
    }

    /// Filters the cached listing and reconciles row identity and the cursor.
    fn refilter(&mut self) {
        self.refilter_after_prefix(0);
    }

    fn refilter_after_prefix(&mut self, matched: usize) {
        if self.has_tree() {
            self.show_tree();
            return;
        }
        if std::mem::take(&mut self.tree.shown) {
            self.tree.full = Vec::new();
            self.files.entries_changed();
        }
        let filter = &self.filter_lower;
        let active_kind = self.active_kind();
        // A broad first query (e.g. ".jpg") can cover the entire folder.
        // Borrow the listing until the first gap, then copy only matching rows.
        let omitted = &self.omitted;
        if self.files.grid.has_folds() {
            self.files.grid.project(
                self.listing
                    .iter()
                    .filter(|e| entry_visible(e, filter, omitted, active_kind, &self.filters)),
                &mut self.entries,
                false,
            );
            self.use_listing = false;
            self.files.entries_changed();
            self.files.selection.retain_visible(&self.entries);
            let selected = self.files.selection.selected_in_order(&self.entries);
            self.files.selection.set_paths(selected, false);
            return;
        }
        let gap = self.listing[matched..]
            .iter()
            .position(|e| !entry_visible(e, filter, omitted, active_kind, &self.filters))
            .map(|offset| matched + offset);
        let Some(gap) = gap else {
            if !self.use_listing {
                self.files.entries_changed();
            }
            self.use_listing = true;
            self.entries = Vec::new();
            self.files.selection.retain_visible(&self.listing);
            return;
        };
        let mut visible = self.listing[..gap].to_vec();
        visible.extend(
            self.listing[gap + 1..]
                .iter()
                .filter(|e| entry_visible(e, filter, &self.omitted, active_kind, &self.filters))
                .cloned(),
        );
        if self.use_listing || rows_delta(&self.entries, &visible) == RowsDelta::Rekeyed {
            self.files.entries_changed();
        }
        self.use_listing = false;
        self.entries = visible;
        self.files.selection.retain_visible(&self.entries);
    }
}

impl FilesHost for FilesPane {
    fn files(&self) -> &FilesState {
        &self.files
    }

    fn files_mut(&mut self) -> &mut FilesState {
        &mut self.files
    }

    fn entries(&self) -> &[FileEntry] {
        if self.use_listing {
            &self.listing
        } else {
            &self.entries
        }
    }

    fn source_entries(&self) -> &[FileEntry] {
        FilesPane::source_entries(self)
    }

    fn has_arrows(&self) -> bool {
        self.files.mode == ViewMode::Details
    }

    fn can_open_in_place(&self) -> bool {
        self.can_open_folders()
    }

    fn is_open_in_place(&self, path: &Path) -> bool {
        self.tree.open.contains_key(path)
    }

    fn open_in_place_level(&self, path: &Path) -> usize {
        if self.tree.shown {
            tree::level(self.location(), path)
        } else {
            0
        }
    }

    fn toggle_in_place(&mut self, path: &Path, _tx: &mut Tx) {
        if self.is_open_in_place(path) {
            self.close_in_place(path);
        } else {
            self.open_in_place(path);
        }
    }

    fn filter_query(&self) -> Option<&str> {
        (!self.filter.is_empty()).then_some(self.filter.as_str())
    }

    fn palette(&self) -> Palette {
        self.appearance.palette()
    }

    fn view_focused(&self) -> bool {
        self.focused
    }

    fn open_path(&mut self, path: &Path, _tx: &mut Tx) {
        self.actions.push(FilesAction::Open(path.to_path_buf()));
    }

    fn split_mut(&mut self) -> (&mut FilesState, &[FileEntry]) {
        (
            &mut self.files,
            if self.use_listing {
                &self.listing
            } else {
                &self.entries
            },
        )
    }

    fn sort_requested(&mut self, by: SortBy, reverse: bool) {
        self.actions.push(FilesAction::Sort { by, reverse });
    }

    fn retry_listing(&mut self, _tx: &mut Tx) {
        self.actions.push(FilesAction::Retry);
    }

    fn open_parent(&mut self, _tx: &mut Tx) {
        self.actions.push(FilesAction::OpenParent);
    }

    fn toggle_grid_section(&mut self, section: usize, dir: bool) {
        self.files.grid.toggle_section(section, dir);
        self.files.set_visible(0..0);
        self.files.visible_dirty = true;
        self.refilter();
    }

    fn enter_kind(&mut self, kind: FileKind, _tx: &mut Tx) {
        self.enter_kind(kind);
    }

    fn exit_kind(&mut self, _tx: &mut Tx) {
        self.exit_kind();
    }

    fn thumbnail(&self, entry: &FileEntry) -> Option<Thumbnail> {
        self.files.thumbnail(entry)
    }

    fn accessible_name(&self) -> Option<String> {
        self.location
            .as_ref()
            .map(|path| path.display().to_string())
    }
}

/// Renders the active view for `s` with its container role and accessible name.
pub fn view<S: FilesHost>(s: &S) -> El {
    let (mut root, role) = match s.files().mode {
        ViewMode::Details => (details::view(s), "grid"),
        ViewMode::List => (list::view(s), "list"),
        ViewMode::Grid => (grid::view(s), "grid"),
        ViewMode::Photos => (photos::view(s), "grid"),
        ViewMode::Columns => (columns::view(s), "group"),
    };
    root = root.role(role);
    if let Some(name) = s.accessible_name() {
        root = root.label(name);
    }
    root
}

/// Anchor key a cascade panel uses for a folder row in the main file view.
///
/// Details/List anchor to the folder name text at natural width (keyed on
/// the label element, rect reported via `on_layout`), so the panel opens
/// just right of the folder name. Grid anchors to the whole tile rect (also
/// via `on_layout`): the tile's own key is remapped by the virtual grid.
pub(crate) fn entry_anchor_key(mode: ViewMode, path: &Path) -> String {
    match mode {
        ViewMode::Details => format!("details/anchor/{}", path.display()),
        ViewMode::List | ViewMode::Columns => format!("list/anchor/{}", path.display()),
        ViewMode::Grid => format!("grid/anchor/{}", path.display()),
        ViewMode::Photos => format!("photo/{}", path.display()),
    }
}

/// Attaches the in-app drag payload, preview pill, drag-end hook and OS drag-out to a row.
pub(crate) fn attach_drag_source<S: FilesHost>(el: El, path: &Path) -> El {
    let source = path.to_path_buf();
    attach_drag::<S>(el, path, move |s: &S| s.file_drag_payload(&source))
}

/// [`attach_drag_source`] for an entry that is not in the pane's own listing: it drags alone.
pub(crate) fn attach_entry_drag<S: FilesHost>(el: El, path: &Path) -> El {
    let lead = path.to_path_buf();
    attach_drag::<S>(el, path, move |_: &S| {
        Some(crate::files_drag::FileDrag {
            sources: vec![lead.clone()],
            lead: lead.clone(),
            from_drawer: false,
        })
    })
}

fn attach_drag<S: FilesHost>(
    el: El,
    path: &Path,
    payload: impl Fn(&S) -> Option<crate::files_drag::FileDrag> + Clone + 'static,
) -> El {
    let preview_path = path.to_path_buf();
    let out = payload.clone();
    el.on_drag_payload(move |s: &S| payload(s).map(rune::DragPayload::new))
        .drag_preview(move |s: &S| drag_preview_pill(s, &preview_path))
        .on_payload_drag_start(|s: &mut S, payload, tx| {
            if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
                s.drag_session_started(drag, tx);
            }
        })
        .on_payload_drag_end(|s: &mut S, outcome, tx| s.drag_session_ended(outcome, tx))
        .drag_out(move |s: &S| {
            let drag = out(s)?;
            let mut item = rune::DragItem::new();
            for source in drag.sources {
                item = item.file(source);
            }
            Some(item.within_app())
        })
}

/// A click on the row of `path`: moves the selection, then tells the host.
pub(crate) fn press_entry<S: FilesHost>(s: &mut S, path: &Path, on_name: bool, tx: &mut Tx) {
    if columns::press_twice(s, s.pane_id(), tx) {
        return;
    }
    let mods = tx.mods();
    let (files, entries) = s.split_mut();
    let was_only_selected = files.selection.is_sole_selection(path);
    if entries.iter().any(|entry| entry.path() == path) {
        files.selection.click(path, mods, entries);
    }
    s.clicked(path, on_name && was_only_selected, tx);
}

/// The ends of a List or Details row that count as empty space while a double click there
/// does something: a listing that fills the pane has no other. Nothing marks them. The left
/// one stops before the icon.
const EMPTY_ROW_ENDS: [f32; 2] = [10.0, 60.0];

/// Whether the rows of `mode` have [`EMPTY_ROW_ENDS`]. `armed` tells whether a double click
/// on empty space does anything. Columns are too narrow to give any width up.
pub(crate) fn has_empty_row_ends(armed: bool, mode: ViewMode) -> bool {
    armed && mode != ViewMode::Columns
}

/// Covers for the [`EMPTY_ROW_ENDS`] of a row, which does not light up under the pointer
/// there. They take no press: the row tells its ends apart by itself.
pub(crate) fn empty_row_ends() -> [El; 2] {
    let [left, right] = EMPTY_ROW_ENDS;
    let cover = |from_left, from_right, width| {
        rune::el()
            .pin(from_left, Some(0.0), from_right, Some(0.0))
            .w(width)
            .hover_alone()
            .a11y_hidden()
    };
    [cover(Some(0.0), None, left), cover(None, Some(0.0), right)]
}

/// Whether a press lands on one of the [`EMPTY_ROW_ENDS`].
pub(crate) fn on_empty_row_end(armed: bool, mode: ViewMode, tx: &Tx) -> bool {
    let [left, right] = EMPTY_ROW_ENDS;
    has_empty_row_ends(armed, mode)
        && tx
            .press_point()
            .is_some_and(|at| at.x < left || at.x > at.w - right)
}

/// A click on a row outside its [`row_handle`].
fn press_row<S: FilesHost>(s: &mut S, path: &Path, tx: &mut Tx) {
    if on_empty_row_end(s.background_double_click(), s.files().mode, tx) {
        press_row_space(s, tx);
    } else {
        press_entry(s, path, false, tx);
    }
}

/// A double click on a row outside its [`row_handle`].
fn open_row<S: FilesHost>(s: &mut S, path: &Path, tx: &mut Tx) {
    if !s.single_click() && !on_empty_row_end(s.background_double_click(), s.files().mode, tx) {
        s.open_path(path, tx);
    }
}

/// A click on the part of a row that counts as empty space.
fn press_row_space<S: FilesHost>(s: &mut S, tx: &mut Tx) {
    if tx.mods() == rune::Mods::NONE {
        s.files_mut().selection.none();
    }
    let pane = s.pane_id();
    s.background_press(pane, tx);
}

fn finish_row_key(h1: u64, h2: u64, total_len: usize) -> Cow<'static, str> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mix = |mut x: u64| -> u64 {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    };
    let mut bits = (u128::from(mix(h1 ^ (total_len as u64))) << 64)
        | u128::from(mix(h2 ^ (total_len as u64).rotate_left(32)));
    let mut out = [0u8; 22];
    for slot in &mut out {
        *slot = B64[(bits & 0x3f) as usize];
        bits >>= 6;
    }
    Cow::Owned(String::from_utf8(out.to_vec()).expect("ASCII base64url"))
}

#[inline]
fn feed_row_key(h1: &mut u64, h2: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h1 ^= u64::from(b);
        *h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        *h2 = h2.wrapping_mul(0x0000_0100_0000_01b3);
        *h2 ^= u64::from(b).wrapping_add(0x9e37_79b9_7f4a_7c15);
    }
}

/// The key of an entry's row or tile in a virtualized listing: a slash-free
/// 22-byte base64url 128-bit hash of the path's raw bytes.
///
/// Keeping every key `<= 22` bytes fits inside Rune's `RowKey::INLINE_CAP`
/// (zero `Rc<str>` heap allocations per row in 100k+ listings), avoids `/`
/// escaping mismatches with Rune's element path lookups, and distinguishes
/// arbitrary non-UTF-8 paths.
pub(crate) fn row_key(path: &Path) -> Cow<'_, str> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    feed_row_key(&mut h1, &mut h2, bytes);
    finish_row_key(h1, h2, bytes.len())
}

/// Allocation-free equivalent of `row_key(&entry.path())` for [`FileEntry`]:
/// hashes `parent` + separator + `name` directly without allocating a `PathBuf`.
pub(crate) fn row_key_entry(entry: &FileEntry) -> Cow<'static, str> {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    let name_bytes = entry.name().as_encoded_bytes();
    let mut total_len = name_bytes.len();
    if let Some(parent) = entry.parent_path() {
        let pbytes = parent.as_os_str().as_encoded_bytes();
        feed_row_key(&mut h1, &mut h2, pbytes);
        total_len += pbytes.len();
        let needs_sep = !pbytes.is_empty() && !matches!(pbytes.last(), Some(b'/' | b'\\'));
        if needs_sep {
            let sep = [std::path::MAIN_SEPARATOR as u8];
            feed_row_key(&mut h1, &mut h2, &sep);
            total_len += 1;
        }
    }
    feed_row_key(&mut h1, &mut h2, name_bytes);
    finish_row_key(h1, h2, total_len)
}

/// Whether the rows of this listing answer clicks only on their icon and name. Columns keep
/// whole rows, as their side columns do.
pub(crate) fn name_only_rows<S: FilesHost>(s: &S) -> bool {
    s.name_clicks() && s.files().mode != ViewMode::Columns
}

/// Breathing room around the icon and name when they carry the selection on their own.
pub(crate) const NAME_PAD: f32 = 6.0;

/// The icon and name of a List or Details row: the part that drags the entry away while
/// the rest of an unselected row starts a rubber band. With `name_only` it also carries the
/// row's visual states and its context menu.
pub(crate) fn row_handle<S: FilesHost>(
    path: &Path,
    is_dir: bool,
    icon: El,
    label: El,
    name_only: Option<(&Palette, RowFlags)>,
) -> El {
    let mut handle = rune::row()
        .key(format!("handle/{}", path.display()))
        .h_full()
        .shrink()
        .gap(8.0)
        .center_y()
        .child(icon)
        .child(label);
    if let Some((p, flags)) = name_only {
        // The whole row shows these two: it is the drop target, and the cut dims it all.
        let flags = RowFlags {
            cut: false,
            drag_over: false,
            empty_ends: false,
            ..flags
        };
        handle = style_list_row(
            handle.px(NAME_PAD).radius(crate::theme::RADIUS_MD),
            p,
            flags,
        );
    }
    attach_drag_source::<S>(entry_presses::<S>(handle, path, is_dir), path)
}

/// The visual states and the clicks of a whole List or Details row.
pub(crate) fn row_presses<S: FilesHost>(
    s: &S,
    row: El,
    path: &Path,
    is_dir: bool,
    p: &Palette,
    flags: RowFlags,
) -> El {
    if name_only_rows(s) {
        let row = if flags.drag_over {
            style_list_row(row, p, flags)
        } else if flags.cut {
            row.opacity(0.55)
        } else {
            row
        };
        // No secondary press: the pane opens the folder's menu, as on any empty space.
        return row.on_background_press(press_row_space::<S>);
    }
    let row = style_list_row(row, p, flags);
    let (press_path, open_path) = (path.to_path_buf(), path.to_path_buf());
    entry_presses::<S>(row, path, is_dir)
        .on_press(move |s: &mut S, tx: &mut Tx| press_row(s, &press_path, tx))
        .on_double_press(move |s: &mut S, tx: &mut Tx| open_row(s, &open_path, tx))
}

/// What the mouse buttons do on the entry at `path`.
fn entry_presses<S: FilesHost>(el: El, path: &Path, is_dir: bool) -> El {
    let press_path = path.to_path_buf();
    let open_path = path.to_path_buf();
    let menu_path = path.to_path_buf();
    let mut el = el
        .on_press(move |s: &mut S, tx: &mut Tx| press_entry(s, &press_path, true, tx))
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
        let tab_path = path.to_path_buf();
        el = el
            .on_middle_press(move |s: &mut S, tx: &mut Tx| s.open_folder_in_new_tab(&tab_path, tx));
    }
    el
}

/// What a drag from a row outside its [`row_handle`] does: a selected row carries the whole
/// selection, any other starts a rubber band. `index` and `row_h` place the row in the
/// listing, and `marquee` picks the view's band.
pub(crate) fn attach_row_drag<S: FilesHost>(
    el: El,
    path: &Path,
    selected: bool,
    (index, row_h): (usize, f32),
    marquee: fn(&mut FilesState) -> &mut grid::Marquee,
    band_active: bool,
) -> El {
    // The band selects the row it started on; that row must keep the drag it is in.
    if selected && !band_active {
        return attach_drag_source::<S>(el, path);
    }
    let top = index as f32 * row_h;
    // A vertical finger drag still scrolls the listing.
    el.touch_drag_axis(true)
        .on_drag(move |s: &mut S, d, _tx| match d.phase {
            rune::Phase::Down => {
                let mods = d.press_mods();
                marquee(s.files_mut()).begin_on_entry(
                    d.start_x,
                    top + d.start_y,
                    mods.ctrl || mods.cmd,
                );
            }
            rune::Phase::Move => {
                let band = marquee(s.files_mut());
                band.drag_by(d.dx, d.dy);
                let (rect, additive) = (band.rect(), band.is_additive());
                select_row_band(s, rect, additive, row_h);
            }
            rune::Phase::Up => {
                let band = marquee(s.files_mut());
                let (additive, rect) = (band.is_additive(), band.finish());
                select_row_band(s, rect, additive, row_h);
            }
        })
}

/// Selects the rows under a band that started on a row.
fn select_row_band<S: FilesHost>(
    s: &mut S,
    rect: Option<grid::MarqueeRect>,
    additive: bool,
    row_h: f32,
) {
    let Some(mut rect) = rect else { return };
    // A level drag has no height but still crosses its row.
    rect.h = rect.h.max(1.0);
    let paths: Vec<PathBuf> = grid::row_marquee_hits(rect, row_h, s.entries().len())
        .into_iter()
        .filter_map(|i| s.entries().get(i).map(|entry| entry.path()))
        .collect();
    s.files_mut().selection.set_paths(paths, additive);
}

pub(crate) fn drag_preview_pill<S: FilesHost>(s: &S, path: &Path) -> El {
    let drag = s
        .file_drag_payload(path)
        .unwrap_or_else(|| crate::files_drag::FileDrag {
            sources: vec![path.to_path_buf()],
            lead: path.to_path_buf(),
            from_drawer: false,
        });
    let entries: Vec<&FileEntry> = s.drag_entries().iter().collect();
    stacked_drag_preview(s, &drag, &entries)
}

/// Framed card preview for 1 item, or a compact fanned stack with a circular count
/// badge (`N`) for multi-item drags. `entries` holds the dragged ones among others.
pub(crate) fn stacked_drag_preview<S: FilesHost>(
    s: &S,
    drag: &crate::files_drag::FileDrag,
    entries: &[&FileEntry],
) -> El {
    let p = s.palette();
    let count = drag.sources.len().max(1);

    // Pick up to 3 entries for the visible card / fanned stack, keeping the lead item frontmost.
    let mut stack_entries: Vec<&FileEntry> = Vec::with_capacity(3);
    if let Some(&lead) = entries.iter().find(|e| e.path() == drag.lead) {
        stack_entries.push(lead);
    }
    for source in &drag.sources {
        if stack_entries.len() >= 3 {
            break;
        }
        if stack_entries.iter().any(|e| e.path() == *source) {
            continue;
        }
        if let Some(&entry) = entries.iter().find(|e| e.path() == *source) {
            stack_entries.push(entry);
        }
    }

    let card_count = if count == 1 {
        1
    } else {
        stack_entries.len().clamp(2, 3)
    };
    let mut container = el().key("drag-preview/stack").size(66.0, 60.0);

    // Paint back-to-front: index 0 is the frontmost (lead) card.
    for layer in (0..card_count).rev() {
        let (dx, dy, deg, z) = match (card_count, layer) {
            (3, 2) => (-5.0, 2.0, -9.0_f32, 0i16),
            (3, 1) => (5.0, 1.0, 7.0_f32, 1i16),
            (2, 1) => (5.0, 1.0, 7.0_f32, 1i16),
            _ => (0.0, 0.0, 0.0_f32, 2i16),
        };
        let card = item_card(s, stack_entries.get(layer).copied(), 44.0)
            .key(format!("drag-preview/card/{layer}"))
            .pin(Some(8.0), Some(10.0), None, None)
            .offset(dx, dy)
            .rotate(deg.to_radians())
            .paint_order(z);
        container = container.child(card);
    }

    if count > 1 {
        let badge = rune::row()
            .key("drag-preview/badge")
            .pin(None, Some(2.0), Some(2.0), None)
            .min_w(22.0)
            .h(22.0)
            .px(5.0)
            .center()
            .radius(crate::theme::RADIUS_PILL)
            .fill(p.accent.to_rune())
            .border(1.5, p.surface_overlay.to_rune())
            .shadow(1.0, 4.0, p.shadow.to_rune().alpha(0.35))
            .paint_order(4)
            .child(
                text(count.to_string())
                    .font(TYPE_MICRO.rune())
                    .color(p.text_on_accent.to_rune())
                    .max_lines(1),
            );
        container = container.child(badge);
    }

    container
}

/// Framed square card of one item: its thumbnail, or its icon while there is none.
/// The drag preview and the drawer share it, so an item looks the same in both.
pub(crate) fn item_card<S: FilesHost>(s: &S, entry: Option<&FileEntry>, size: f32) -> El {
    let p = s.palette();
    let content = match entry {
        Some(entry) => {
            if let Some(Thumbnail(pixels)) = s.thumbnail(entry) {
                if is_framed(entry, size - 8.0) {
                    // A page or a video whole, as in the folder, not a crop of it.
                    type_icons::framed_thumbnail(entry, &pixels, size - 8.0, &p)
                } else {
                    el().size(size - 8.0, size - 8.0)
                        .radius(crate::theme::RADIUS_XS)
                        .pixels_fit(&pixels, SurfaceFit::Fill)
                }
            } else {
                entry_icon(s, entry, 28.0)
            }
        }
        None => super::glyph(&super::icons::DOCUMENT, 24.0, p.text_secondary.to_rune()),
    };
    el().size(size, size)
        .center()
        .radius(crate::theme::RADIUS_MD)
        .fill(p.surface_overlay.to_rune())
        .border(1.0, p.border.to_rune())
        .shadow(2.0, 8.0, p.shadow.to_rune().alpha(0.30))
        .child(content)
}

/// Makes a folder row a payload drop target: hovering it starts the spring timer
/// and dropping moves or copies the dragged sources into it.
pub(crate) fn attach_folder_drop<S: FilesHost>(
    el: El,
    path: &Path,
    anchor: String,
    parent_level: Option<usize>,
) -> El {
    attach_dir_drop::<S>(el, path, anchor, parent_level, true)
}

/// Makes `el` a drop target for the folder at `path`; `spring` opens its contents on hover.
pub(crate) fn attach_dir_drop<S: FilesHost>(
    el: El,
    path: &Path,
    anchor: String,
    parent_level: Option<usize>,
    spring: bool,
) -> El {
    let accept_target = path.to_path_buf();
    let hover_target = path.to_path_buf();
    let drop_target = path.to_path_buf();
    el.accepts_payload(move |_s: &S, payload: &rune::DragPayload| {
        crate::files_drag::accepts_payload(payload, &accept_target)
    })
    .on_payload_hover(move |s: &mut S, hover: &rune::PayloadHover, tx: &mut Tx| {
        s.drag_hover_target(
            &hover_target,
            &anchor,
            parent_level,
            spring,
            hover.over(),
            tx,
        );
    })
    .on_payload_drop(
        move |s: &mut S, payload: &rune::DragPayload, _point: rune::PointerEvent, tx: &mut Tx| {
            let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() else {
                return;
            };
            let mods = tx.mods();
            s.drag_drop_target(drag, &drop_target, mods.ctrl || mods.cmd, tx);
        },
    )
}

pub(crate) fn plain_space(ev: &KeyEvent) -> bool {
    matches!(&ev.key, rune::Key::Text(t) if t == " ")
        && !ev.mods.ctrl
        && !ev.mods.cmd
        && !ev.mods.alt
        && !ev.mods.shift
}

/// Runs one key event through the shared navigation model and reveals the cursor.
///
/// `page` is the number of rows in a viewport; `scroll_key` is the key of the view,
/// which contains the scrolling viewport: Rune only scrolls viewports at or inside that scope,
/// so the rows container within the viewport would not do.
pub fn nav_key<S: FilesHost>(
    s: &mut S,
    ev: &KeyEvent,
    page: usize,
    scroll_key: &'static str,
    tx: &mut Tx,
) -> bool {
    if plain_space(ev) && s.quick_preview(tx) {
        return true;
    }
    enum Effect {
        Ignored,
        Reveal(Option<String>),
        Open(PathBuf),
    }
    let effect = {
        let (files, entries) = s.split_mut();
        match files.selection.handle_key(entries, ev, page.max(1)) {
            NavOutcome::Ignored => Effect::Ignored,
            NavOutcome::Handled => {
                Effect::Reveal(files.selection.cursor().map(|p| row_key(p).into_owned()))
            }
            NavOutcome::Open(i) => entries
                .get(i)
                .map(|e| Effect::Open(e.path()))
                .unwrap_or(Effect::Ignored),
        }
    };
    match effect {
        Effect::Ignored => false,
        Effect::Reveal(id) => {
            if let Some(id) = id {
                tx.scroll_into_view_in(scroll_key.to_owned(), id);
            }
            true
        }
        Effect::Open(path) => {
            s.open_path(&path, tx);
            true
        }
    }
}

/// Visual row states (design §5.7).
#[derive(Clone, Copy, Debug, Default)]
pub struct RowFlags {
    /// In the selection.
    pub selected: bool,
    /// Holds the keyboard cursor.
    pub focused: bool,
    /// Marked as cut.
    pub cut: bool,
    /// A drag hovers this folder.
    pub drag_over: bool,
    /// Symbolic link (badge shown).
    pub symlink: bool,
    /// Hidden entry (dimmed when shown).
    pub hidden: bool,
    /// The pane has focus (selection vs selection.inactive).
    pub pane_focused: bool,
    /// The row has [`EMPTY_ROW_ENDS`].
    pub empty_ends: bool,
}

/// Computes the row states for one entry.
pub fn row_flags(files: &FilesState, entry: &FileEntry, pane_focused: bool) -> RowFlags {
    RowFlags {
        selected: files.selection.is_selected(&entry.path()),
        focused: files.selection.cursor() == Some(entry.path().as_path()),
        cut: files.selection.is_cut(&entry.path()),
        drag_over: files.drag.hovered.as_deref() == Some(entry.path().as_path()),
        symlink: entry.kind == EntryKind::Symlink,
        hidden: entry.hidden,
        pane_focused,
        empty_ends: false,
    }
}

/// Keep the entire virtual row clickable while leaving a gap between selections.
pub(super) fn style_list_row(row: El, p: &Palette, flags: RowFlags) -> El {
    if !flags.selected || flags.drag_over {
        return style_row(row, p, flags);
    }
    let background = rune::el()
        .pin(Some(2.0), Some(1.0), Some(2.0), Some(1.0))
        .radius(crate::theme::RADIUS_MD)
        .paint_order(-1)
        .a11y_hidden();
    let row = if flags.cut { row.opacity(0.55) } else { row };
    row.child(style_row(
        background,
        p,
        RowFlags {
            cut: false,
            ..flags
        },
    ))
}

/// Applies the row background/border/opacity states to `el`.
pub fn style_row(mut el: El, p: &Palette, f: RowFlags) -> El {
    if f.drag_over {
        el = el
            .fill(p.accent_muted.to_rune())
            .border(1.0, p.accent.to_rune());
    } else if f.selected {
        let fill = if f.pane_focused {
            p.selection
        } else {
            p.selection_inactive
        };
        el = el.fill(fill.to_rune());
        if f.pane_focused && !f.focused {
            el = el.outline(1.0, -1.0, fill.mix(p.accent, 0.32).to_rune());
        }
    }
    if f.focused {
        el = el.outline(1.0, -1.0, p.focus_ring.to_rune());
    }
    if f.cut {
        el = el.opacity(0.55);
    }
    if f.selected || f.drag_over {
        el
    } else {
        // Hover/pressed are native per-element states, not a global "hot row" in the model.
        // The row's own hover motion cuts instantly on leave (the app root's
        // hover_motion_within does the same for the rest of the chrome): moving
        // fast across rows must not overlap one row's fade-out with the next.
        let el = el
            .hover_fill(p.surface_hover.to_rune())
            .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT);
        if f.empty_ends {
            // A pressed row would flash under a press on its ends.
            return el.children(empty_row_ends());
        }
        el.press_fill(p.surface_active.to_rune())
    }
}

/// Name colour for a row (hidden entries are secondary, design §5.7).
pub fn name_color(p: &Palette, f: RowFlags) -> rune::Color {
    if f.hidden {
        p.text_secondary.to_rune()
    } else {
        p.text_primary.to_rune()
    }
}

pub(crate) fn throw_icon_key(path: &Path) -> String {
    format!("throw/source/{}", path.display())
}

/// Keep the slot in the virtual row while the actual artwork folds in place.
fn listing_icon<S: FilesHost>(s: &S, entry: &FileEntry, size: f32) -> El {
    listing_art(s, entry, size, || entry_icon(s, entry, size))
}

fn listing_art<S: FilesHost>(s: &S, entry: &FileEntry, size: f32, art: impl Fn() -> El) -> El {
    let icon = match s.throw_fold(&entry.path()) {
        Some(progress) => {
            let visual = s.throw_art();
            crate::throw::fold_icon(
                art,
                size,
                progress,
                visual.as_ref().map(|(sheet, ball)| (sheet, ball)),
            )
        }
        None => art(),
    };
    icon.key(throw_icon_key(&entry.path()))
}

/// Folders keep the same silhouette across views. Files prefer thumbnails and theme icons.
pub fn entry_icon<S: FilesHost>(s: &S, entry: &FileEntry, size: f32) -> El {
    if entry.kind.is_dir() {
        let style = s.folder_style(&entry.path());
        let palette = s.palette();
        let art = if let Some(pixels) = s.icon(entry, size) {
            el().size(size, size).pixels_fit(&pixels, SurfaceFit::Fit)
        } else {
            super::glyph(
                &super::icons::FOLDER_SOLID,
                size,
                style
                    .color
                    .unwrap_or_else(|| palette.icon_accent())
                    .to_rune(),
            )
        };
        return style.decorate(art, size, &palette);
    }
    if thumbnail_reads_at(entry, size)
        && let Some(Thumbnail(pixels)) = s.thumbnail(entry)
    {
        return if is_framed(entry, size) {
            type_icons::framed_thumbnail(entry, &pixels, size, &s.palette())
        } else {
            let art = el()
                .size(size, size)
                .radius(3.0)
                .pixels_fit(&pixels, SurfaceFit::Fit);
            type_icons::with_shortcut_mark(entry, art, size)
        };
    }
    if let Some(pixels) = s.icon(entry, size) {
        return el().size(size, size).pixels_fit(&pixels, SurfaceFit::Fit);
    }
    type_icons::view(entry, size)
}

/// Icon size of the Details and List rows.
const ROW_ICON: f32 = 20.0;

/// Below this logical size a page, a cover or a font sample is a smudge, so the type icon
/// stands in for it. Pictures and videos stay recognisable at any size.
const DOCUMENT_THUMB_MIN_SIZE: f32 = 48.0;

/// Whether the thumbnail service can show the content of `entry`.
pub fn has_thumbnail(entry: &FileEntry) -> bool {
    let mime = entry.mime.as_ref().map(|info| info.mime.as_str());
    cajonera_core::thumb::has_thumbnail(&entry.path(), mime)
}

/// A page, a cover or a font sample, as opposed to a picture, a video or a program icon.
fn is_document_thumbnail(entry: &FileEntry) -> bool {
    use cajonera_core::thumb::DocumentKind;
    DocumentKind::of(&entry.path())
        .is_some_and(|kind| !matches!(kind, DocumentKind::Photo | DocumentKind::Program))
}

/// Whether a thumbnail of `entry` at `size` gets the frame, and the tag or play mark, that
/// tell it apart from a photo.
fn is_framed(entry: &FileEntry, size: f32) -> bool {
    size >= DOCUMENT_THUMB_MIN_SIZE
        && (is_document_thumbnail(entry) || cajonera_core::thumb::is_video_path(&entry.path()))
}

/// Whether `entry` shows its thumbnail bare, like a photo, at `size`.
pub fn has_plain_thumbnail(entry: &FileEntry, size: f32) -> bool {
    thumbnail_reads_at(entry, size)
        && !is_framed(entry, size)
        && !type_icons::is_shortcut(&entry.path())
}

pub(crate) fn thumbnail_reads_at(entry: &FileEntry, size: f32) -> bool {
    size >= DOCUMENT_THUMB_MIN_SIZE || !is_document_thumbnail(entry)
}

/// Smallest thumbnail class whose long edge covers `need` physical pixels.
pub fn thumb_class(need: f32) -> ThumbClass {
    let need = if need.is_finite() { need.max(0.0) } else { 0.0 };
    [ThumbClass::Px128, ThumbClass::Px256, ThumbClass::Px512]
        .into_iter()
        .find(|class| class.long_edge() as f32 >= need)
        .unwrap_or(ThumbClass::Px512)
}

/// Badge shown next to a symlink's name.
pub fn symlink_badge(p: &Palette) -> El {
    text("↗")
        .font(TYPE_MICRO.rune())
        .color(p.text_muted.to_rune())
}

/// Tags drawn on one entry; the rest are counted.
const MAX_TAG_DOTS: usize = 4;
const MAX_TAG_NAMES: usize = 3;

fn tag_dot(color: crate::theme::Color, p: &Palette) -> El {
    el().size(8.0, 8.0)
        .radius(4.0)
        .fill(color.to_rune())
        .border(1.0, p.bg.to_rune().alpha(0.55))
        .a11y_hidden()
}

fn tag_rest(count: usize, p: &Palette) -> Option<El> {
    (count > 0).then(|| {
        text(format!("+{count}"))
            .font(TYPE_MICRO.rune())
            .color(p.text_muted.to_rune())
            .a11y_hidden()
    })
}

/// The tags at the end of a row `row_h` high: a pill with each name, or only the dots.
///
/// The name of the file goes first. When both do not fit the pills shrink down to their
/// dot, so narrow rows need no rule of their own.
pub(in crate::views) fn tag_marks(tags: &[EntryTag], row_h: f32, p: &Palette) -> Option<El> {
    if !tags.iter().any(|tag| tag.name.is_some()) {
        return tag_dots(tags, p);
    }
    const PILL_MIN: f32 = 18.0;
    const GAP: f32 = 4.0;
    let shown = tags.len().min(MAX_TAG_NAMES);
    let rest = tag_rest(tags.len() - shown, p);
    let rest_w = if rest.is_some() { 18.0 } else { 0.0 };
    let pills = tags.iter().take(shown).map(|tag| {
        rune::row()
            .h((row_h - 4.0).clamp(12.0, 18.0))
            .min_w(PILL_MIN)
            .max_w(120.0)
            .shrink()
            .px(5.0)
            .gap(4.0)
            .center_y()
            .clip_rounded(9.0)
            .fill(tag.color.to_rune().alpha(0.14))
            .border(1.0, tag.color.to_rune().alpha(0.4))
            .child(tag_dot(tag.color, p))
            .child(
                text(tag.name.clone().unwrap_or_default())
                    .font(TYPE_MICRO.fit(row_h).rune())
                    .color(p.text_primary.to_rune())
                    .shrink()
                    .truncate(),
            )
    });
    let strip = rune::row()
        .shrink_by(1000.0)
        .min_w(shown as f32 * (PILL_MIN + GAP) + rest_w)
        .gap(GAP)
        .center_y()
        .children(pills);
    Some(strip.children(rest))
}

/// The tags in the corner of an icon: with names on, the first one says its own.
fn tag_corner(tags: &[EntryTag], width: f32, p: &Palette) -> Option<El> {
    let dots = tag_dots(tags, p)?;
    let Some(name) = tags.first().and_then(|tag| tag.name.clone()) else {
        return Some(dots);
    };
    // Too small for a word.
    if width < 72.0 {
        return Some(dots);
    }
    let first = tag_dot(tags[0].color, p);
    let name = text(name)
        .font(TYPE_MICRO.rune())
        .color(p.text_primary.to_rune())
        .shrink()
        .truncate();
    let strip = rune::row()
        .max_w(width)
        .gap(4.0)
        .center_y()
        .child(first)
        .child(name);
    Some(strip.children(tag_dots(&tags[1..], p)))
}

/// Compact row of colored tag dots shown on tagged files and folders.
fn tag_dots(tags: &[EntryTag], p: &Palette) -> Option<El> {
    if tags.is_empty() {
        return None;
    }
    let dots = tags
        .iter()
        .take(MAX_TAG_DOTS)
        .map(|tag| tag_dot(tag.color, p));
    let strip = rune::row().gap(3.0).center_y().a11y_hidden().children(dots);
    Some(strip.children(tag_rest(tags.len().saturating_sub(MAX_TAG_DOTS), p)))
}

/// Human size, or an en dash while metadata is pending.
pub fn format_size(size: Option<u64>) -> String {
    match size {
        Some(bytes) => crate::i18n::size(bytes),
        None => "–".to_owned(),
    }
}

fn size_cell<S: FilesHost>(s: &S, entry: &FileEntry, fallback: impl FnOnce() -> El) -> El {
    if entry.kind.is_dir()
        && let Some(label) = s.folder_size(&entry.path())
    {
        let path = entry.path();
        let help = crate::i18n::t("sizes.calculate");
        return text(label)
            .key(format!("folder-size/{}", entry.id))
            .min_w(48.)
            .role("button")
            .label(help.clone())
            .help(help)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut S| s.request_size(path.clone()));
    }
    fallback()
}

/// Local date/time: "Today 10:24", "Yesterday 09:12", else "2026-12-09 18:02".
pub fn format_modified(modified: Option<SystemTime>) -> String {
    let Some(modified) = modified else {
        return "–".to_owned();
    };
    let Ok(ts) = jiff::Timestamp::try_from(modified) else {
        return "–".to_owned();
    };
    let zoned = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
    let now = jiff::ZonedDateTime::now();
    if zoned.date() == now.date() {
        format!(
            "{} {}",
            tr("view.date.today", "Today"),
            zoned.strftime("%H:%M")
        )
    } else if now.yesterday().is_ok_and(|y| y.date() == zoned.date()) {
        format!(
            "{} {}",
            tr("view.date.yesterday", "Yesterday"),
            zoned.strftime("%H:%M")
        )
    } else {
        zoned.strftime("%Y-%m-%d %H:%M").to_string()
    }
}

/// Use short labels for common formats and retain unfamiliar MIME types.
pub fn type_label(entry: &FileEntry) -> String {
    if entry.kind.is_dir() {
        return tr("view.type.folder", "Folder");
    }
    let mime = entry
        .mime
        .as_ref()
        .map(|m| m.mime.as_str())
        .unwrap_or_else(|| {
            mime_guess::from_path(entry.path())
                .first_raw()
                .unwrap_or("application/octet-stream")
        });
    mime_label(mime)
}

pub(crate) fn mime_label(mime: &str) -> String {
    match mime {
        "application/octet-stream" => crate::i18n::t("view.type.binary"),
        "text/plain" => crate::i18n::t("view.type.text"),
        "image/png" => crate::i18n::t("view.type.png"),
        "image/jpeg" => crate::i18n::t("view.type.jpeg"),
        "image/webp" => crate::i18n::t("view.type.webp"),
        "image/svg+xml" => crate::i18n::t("view.type.svg"),
        "application/zip" => crate::i18n::t("view.type.zip"),
        "application/pdf" => crate::i18n::t("view.type.pdf"),
        "video/mp4" => crate::i18n::t("view.type.mp4"),
        "audio/mpeg" => crate::i18n::t("view.type.mpeg"),
        "text/markdown" => "Markdown".into(),
        "text/html" => "HTML".into(),
        "application/json" => "JSON".into(),
        _ => mime.to_owned(),
    }
}

/// Translate `key`, falling back to `fallback` while the catalog lacks it.
pub fn tr(key: &str, fallback: &str) -> String {
    let text = crate::i18n::t(key);
    if text == key {
        fallback.to_owned()
    } else {
        text
    }
}

/// Clamps a grid column count from a width.
pub fn grid_cols(width: f32, cell: f32) -> usize {
    if !(width.is_finite() && cell.is_finite()) || cell <= 0.0 {
        return 1;
    }
    (((width + grid::TILE_GAP) / (cell + grid::TILE_GAP)).floor() as usize).max(1)
}

/// Rows in a viewport.
pub fn page_rows(viewport: f32, row: f32) -> usize {
    if !(viewport.is_finite() && row.is_finite()) || row <= 0.0 {
        return 1;
    }
    ((viewport / row).floor() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_matches_the_design_table() {
        assert_eq!(Density::Compact.details_row(), 28.0);
        assert_eq!(Density::Default.details_row(), 34.0);
        assert_eq!(Density::Cozy.details_row(), 38.0);
        assert_eq!(Density::Compact.list_row(), 22.0);
        assert_eq!(Density::Default.list_row(), 26.0);
        assert_eq!(Density::Cozy.list_row(), 30.0);
        assert_eq!(Density::Default.header(), 30.0);
    }

    #[test]
    fn grid_and_page_helpers_clamp() {
        assert_eq!(grid_cols(400.0, 108.0), 3);
        assert_eq!(grid_cols(0.0, 108.0), 1);
        assert_eq!(grid_cols(f32::NAN, 108.0), 1);
        assert_eq!(page_rows(280.0, 28.0), 10);
        assert_eq!(page_rows(0.0, 28.0), 1);
    }

    #[test]
    fn rows_version_starts_disabled_and_bumps() {
        let mut files = FilesState::default();
        assert_eq!(files.rows_version, None);
        files.entries_changed();
        assert_eq!(files.rows_version, Some(1));
        files.entries_changed();
        assert_eq!(files.rows_version, Some(2));
    }

    #[test]
    fn files_state_switches_mode_without_losing_selection() {
        let mut files = FilesState::new(ViewMode::Details);
        files.selection.set_paths([PathBuf::from("/tmp/a")], false);
        files.set_mode(ViewMode::Grid);
        assert_eq!(files.mode, ViewMode::Grid);
        assert_eq!(files.selection.selected_len(), 1);
    }

    // ---- FilesPane: the mountable host -------------------------------------

    use rune::{Env, Key, Mods, Runtime};

    fn entry(i: u32, name: &str) -> FileEntry {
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
            size: Some(u64::from(i) * 10),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn type_labels_prefer_detected_mime_and_preserve_unrecognized_types() {
        let mut file = entry(1, "picture.png");
        assert_eq!(type_label(&file), crate::i18n::t("view.type.png"));
        file.mime = Some(cajonera_core::MimeInfo {
            mime: "application/x-example".into(),
            source: cajonera_core::MimeSource::Extension,
        });
        assert_eq!(type_label(&file), "application/x-example");
        file.kind = EntryKind::Dir;
        assert_eq!(type_label(&file), crate::i18n::t("view.type.folder"));
    }

    fn listing(names: &[&str]) -> Vec<FileEntry> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| entry(i as u32, name))
            .collect()
    }

    #[test]
    #[ignore = "manual timing, run with --ignored --nocapture"]
    fn filter_typing_timings() {
        for count in [10_000, 100_000] {
            let mut pane = FilesPane::new(Appearance::Dark);
            pane.set_entries(
                (0..count)
                    .map(|id| {
                        let prefix = if id % 10 == 0 { "Photo" } else { "Report" };
                        entry(id, &format!("{prefix}-{id:06}.jpg"))
                    })
                    .collect(),
            );
            for queries in [
                &["p", "ph", "pho", "phot", "photo", "photo-", "photo-0"][..],
                &[".j", ".jp", ".jpg"][..],
                &["photo", "phot", "pho", "ph", "p"][..],
            ] {
                let mut times = Vec::new();
                for _ in 0..7 {
                    pane.set_filter("");
                    let start = std::time::Instant::now();
                    for query in queries {
                        pane.set_filter(query);
                        std::hint::black_box(pane.entries());
                    }
                    times.push(start.elapsed());
                }
                times.sort();
                println!("{count} {queries:?}: median {:?}", times[3]);
            }
        }
    }

    #[test]
    fn fast_filter_matches_unicode_lowercase_semantics() {
        for name in ["README.TXT", "aB-x-ABC", "İstanbul", "ΟΣ", "Árbol", ""] {
            let item = entry(1, name);
            for query in ["read", "TXT", "-abc", "i", "ΟΣ", "ÁR", "", "é"] {
                let lower = query.to_lowercase();
                assert_eq!(
                    matches_filter(&item, &lower),
                    name.to_lowercase().contains(&lower)
                );
            }
        }
    }

    #[test]
    fn broad_filter_borrows_listing_until_a_streamed_row_breaks_the_match() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.begin_stream(Generation(9));
        pane.append_entries(listing(&["a.jpg", "b.JPG"]));
        pane.set_filter(".j");
        pane.set_filter(".jpg");
        assert!(std::ptr::eq(pane.entries(), pane.source_entries()));
        assert_eq!(pane.entries.capacity(), 0);
        pane.append_entries(vec![entry(2, "c.jpg")]);
        assert!(std::ptr::eq(pane.entries(), pane.source_entries()));
        pane.append_entries(vec![entry(3, "d.txt"), entry(4, "e.JPG")]);
        assert_eq!(
            pane.entries().iter().map(|e| e.id).collect::<Vec<_>>(),
            [0, 1, 2, 4]
        );
        pane.finish_stream();
        pane.set_filter("txt");
        assert_eq!(pane.entries()[0].id, 3);
        pane.set_filter(".txt");
        pane.set_filter(".");
        assert!(std::ptr::eq(pane.entries(), pane.source_entries()));
        assert_eq!(pane.entries.capacity(), 0);
        pane.set_filter("");
        assert_eq!(pane.entries().len(), 5);
    }

    #[test]
    fn filter_edits_match_a_fresh_scan_across_streaming_and_sorting() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.begin_stream(Generation(1));
        pane.append_entries(listing(&["Alpha", "άλφα", "ΟΣ", "ΟΣΑ", "beta", "alphabet"]));
        pane.set_filter("a");
        pane.append_entries(vec![entry(6, "Alpine")]);
        pane.finish_stream();
        for query in [
            "al",
            "ALP",
            "alp",
            "al",
            "a",
            "bet",
            "b",
            "lph",
            "alpha",
            "alphabet!",
            "abet",
            "ΟΣ",
            "ΟΣΑ",
            "άλ",
            "",
        ] {
            pane.set_filter(query);
            let lower = query.to_lowercase();
            let expected: Vec<_> = pane
                .source_entries()
                .iter()
                .filter(|e| e.display_name().to_lowercase().contains(&lower))
                .map(|e| e.id)
                .collect();
            assert_eq!(
                pane.entries().iter().map(|e| e.id).collect::<Vec<_>>(),
                expected,
                "{query}"
            );
        }
        pane.set_filter("al");
        assert!(pane.apply_order(&[6, 5, 4, 3, 2, 1, 0]));
        pane.set_filter("alph");
        assert_eq!(
            pane.entries().iter().map(|e| e.id).collect::<Vec<_>>(),
            [5, 0]
        );
    }

    #[test]
    fn narrowing_preserves_surviving_paths_and_refreshes_thumbnail_range() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["alpha", "alpine", "beta", "zoo"]));
        pane.set_filter("a");
        let name_ptr = pane.entries()[0].name().as_encoded_bytes().as_ptr();
        let version = pane.files().rows_version;
        pane.files_mut().take_visible_dirty();
        pane.set_filter("al");
        assert!(pane.files_mut().take_visible_dirty());
        assert_ne!(pane.files().rows_version, version);
        let version = pane.files().rows_version;
        pane.set_filter("AlP");
        assert_eq!(pane.files().rows_version, version);
        assert_eq!(
            pane.entries()[0].name().as_encoded_bytes().as_ptr(),
            name_ptr
        );
    }

    #[test]
    fn filter_keeps_hidden_selection_and_moves_the_cursor() {
        let mut pane = FilesPane::new(Appearance::Dark);
        let es = listing(&["alpha", "beta", "gamma"]);
        pane.set_entries(es.clone());
        pane.files_mut()
            .selection
            .click(&es[0].path(), Mods::NONE, &es);
        pane.files_mut()
            .selection
            .click(&es[2].path(), Mods::CTRL, &es);

        pane.set_filter("BETA");
        assert_eq!(pane.entries().len(), 1, "case-insensitive name filter");
        assert_eq!(pane.entries()[0].path(), es[1].path());
        assert_eq!(
            pane.files().selection.selected_len(),
            2,
            "filtering must not drop the selection"
        );
        assert_eq!(
            pane.files().selection.cursor(),
            Some(es[1].path().as_path()),
            "the cursor lands on the visible row"
        );

        pane.set_filter("");
        assert_eq!(pane.entries().len(), 3);
        assert_eq!(pane.files().selection.selected_len(), 2);
    }

    #[test]
    fn appends_keep_the_rows_version_and_rekeys_bump_it() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["a", "b"]));
        let version = pane.files().rows_version;
        assert!(
            version.is_some(),
            "the host enables Rune's versioned row identity"
        );

        let mut refreshed = listing(&["a", "b"]);
        refreshed[0].size = Some(999);
        pane.set_entries(refreshed);
        assert_eq!(
            pane.files().rows_version,
            version,
            "in-place metadata keeps the keys"
        );

        pane.set_entries(listing(&["a", "b", "c"]));
        assert_eq!(
            pane.files().rows_version,
            version,
            "a pure append keeps the append-only fast path"
        );

        pane.set_entries(vec![entry(2, "c"), entry(1, "b"), entry(0, "a")]);
        assert_ne!(
            pane.files().rows_version,
            version,
            "a reorder forces a full rekey"
        );
    }

    #[test]
    fn rows_delta_classifies_prefix_changes() {
        let es = listing(&["a", "b"]);
        assert_eq!(rows_delta(&es, &es), RowsDelta::Unchanged);
        let mut appended = es.clone();
        appended.push(entry(2, "c"));
        assert_eq!(rows_delta(&es, &appended), RowsDelta::Appended);
        assert_eq!(rows_delta(&appended, &es), RowsDelta::Rekeyed);
        assert_eq!(
            rows_delta(&es, &[es[1].clone(), es[0].clone()]),
            RowsDelta::Rekeyed
        );
    }

    #[test]
    fn row_key_entry_matches_row_key_for_all_path_shapes() {
        for raw in [
            "/tmp/dir/file.txt",
            "/file.txt",
            "bare.txt",
            "/",
            #[cfg(windows)]
            r"C:\Users\demo\file.txt",
            #[cfg(windows)]
            r"C:\file.txt",
        ] {
            let (parent, name) = FileEntry::split_path(Path::new(raw));
            let e = FileEntry {
                parent,
                name,
                ..entry(0, "")
            };
            assert_eq!(
                row_key_entry(&e),
                row_key(&e.path()),
                "row_key_entry diverged from row_key for {raw:?}"
            );
        }
    }

    #[test]
    fn thumbnail_class_covers_the_slot_at_dpi_scale() {
        assert_eq!(thumb_class(20.0), ThumbClass::Px128);
        assert_eq!(thumb_class(128.0), ThumbClass::Px128);
        assert_eq!(thumb_class(129.0), ThumbClass::Px256);
        assert_eq!(thumb_class(256.0), ThumbClass::Px256);
        assert_eq!(thumb_class(257.0), ThumbClass::Px512);
        assert_eq!(thumb_class(1024.0), ThumbClass::Px512);
        assert_eq!(thumb_class(f32::NAN), ThumbClass::Px128);
        assert_eq!(thumb_class(-1.0), ThumbClass::Px128);
    }

    #[test]
    fn appends_extend_the_listing_without_a_rekey() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["a"]));
        // A watcher re-list starts a new generation: rows are replaced, not duplicated.
        pane.begin_stream(Generation(7));
        assert!(pane.entries().is_empty());
        let version = pane.files().rows_version;
        pane.append_entries(listing(&["a", "b"]));
        assert_eq!(pane.entries().len(), 2);
        assert_eq!(pane.source_entries().len(), 2);
        pane.append_entries(listing(&["c"]));
        assert_eq!(pane.entries().len(), 3);
        assert_eq!(
            pane.files().rows_version,
            version,
            "a pure append keeps Rune's append-only fast path"
        );
    }

    #[test]
    fn appends_keep_selection_and_cursor_by_path() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["a", "b"]));
        let visible = pane.entries().to_vec();
        pane.files_mut()
            .selection
            .click(&visible[1].path(), Mods::NONE, &visible);
        pane.begin_stream(Generation(8));
        pane.append_entries(listing(&["a", "b", "c"]));
        assert_eq!(
            pane.files().selection.cursor(),
            Some(Path::new("/tmp/b")),
            "the cursor follows its path through a re-stream"
        );
        assert!(pane.files().selection.is_selected(Path::new("/tmp/b")));
    }

    #[test]
    fn appends_filter_only_the_delta() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["alpha"]));
        pane.set_filter("beta");
        pane.append_entries(listing(&["beta", "gamma", "beta2"]));
        let names: Vec<String> = pane
            .entries()
            .iter()
            .map(|entry| entry.display_name().into_owned())
            .collect();
        assert_eq!(names, ["beta", "beta2"]);
        pane.set_filter("");
        assert_eq!(
            pane.entries().len(),
            4,
            "clearing restores the whole listing"
        );
        assert_eq!(pane.filter_query(), None);
    }

    #[test]
    fn filter_without_matches_reports_the_query_and_clearing_restores() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["alpha", "beta"]));
        pane.set_filter("nothing-matches");
        assert!(pane.entries().is_empty());
        assert_eq!(pane.filter_query(), Some("nothing-matches"));
        pane.set_filter("");
        assert_eq!(pane.entries().len(), 2);
        assert_eq!(pane.filter_query(), None);
    }

    fn image_entry(i: u32, name: &str) -> FileEntry {
        let mut entry = entry(i, name);
        entry.mime = Some(cajonera_core::MimeInfo {
            mime: "image/png".into(),
            source: cajonera_core::MimeSource::Extension,
        });
        entry
    }

    #[test]
    fn vinyl_requests_covers_and_slides_inside_each_grid_size() {
        on_big_stack(|| {
            for size in [48, 64, 80, 96, 128, 256] {
                let mut pane = FilesPane::new(Appearance::Dark);
                pane.set_mode(ViewMode::Grid);
                pane.files_mut().grid.set_icon_size(size);
                let song = entry(1, "song.MP3");
                pane.set_entries(vec![song.clone()]);
                pane.files_mut().set_visible(0..1);
                assert!(pane.files_mut().thumb_scan_due(1.0));
                assert_eq!(
                    pane.plan_thumb_requests(1),
                    std::slice::from_ref(&song.path())
                );
                let key = format!("vinyl/{}", song.path().display());
                let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let _ = rt.frame(1.0 / 60.0);
                let (x, y) = rt.find(&key).expect("record behind the fallback sleeve");
                rt.pointer_move(x, y);
                for _ in 0..30 {
                    let _ = rt.frame(1.0 / 60.0);
                }
                assert!(rt.find(&key).unwrap().0 > x);
                rt.pointer_move(850.0, 550.0);
                for _ in 0..30 {
                    let _ = rt.frame(1.0 / 60.0);
                }
                assert!((rt.find(&key).unwrap().0 - x).abs() < 0.5);
            }
        });
    }

    #[test]
    fn documents_ask_for_thumbnails_only_when_large_enough_to_read() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Details);
        pane.set_entries(vec![
            image_entry(0, "a.png"),
            entry(1, "b.pdf"),
            entry(2, "c.mp3"),
            entry(3, "d.epub"),
            entry(4, "e.ttf"),
            entry(5, "f.docx"),
        ]);
        pane.files_mut().set_visible(0..6);
        assert!(pane.files_mut().thumb_scan_due(1.0));
        assert_eq!(pane.plan_thumb_requests(THUMB_REQUEST_LIMIT).len(), 1);
        assert!(!pane.files_mut().thumb_scan_due(1.0));

        // The class is the same, but pages and covers are legible now.
        pane.files_mut().set_mode(ViewMode::Grid);
        pane.files_mut().grid.set_icon_size(96);
        assert_eq!(
            pane.files().wanted_thumb_class(1.0),
            thumb_class(ROW_ICON),
            "same class"
        );
        assert!(pane.files_mut().thumb_scan_due(1.0));
        let mut wanted: Vec<_> = pane
            .plan_thumb_requests(THUMB_REQUEST_LIMIT)
            .into_iter()
            .map(|path| path.extension().unwrap().to_str().unwrap().to_owned())
            .collect();
        wanted.sort();
        assert_eq!(wanted, ["epub", "mp3", "pdf", "ttf"]);
    }

    #[test]
    fn thumb_requests_are_visible_and_deduplicated_per_class() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Grid);
        pane.files_mut().grid.set_icon_size(128);
        pane.set_entries(vec![image_entry(0, "a.png"), image_entry(1, "b.png")]);
        pane.files_mut().set_visible(0..2);

        assert!(pane.files_mut().thumb_scan_due(1.0));
        assert_eq!(
            pane.plan_thumb_requests(THUMB_REQUEST_LIMIT).len(),
            2,
            "both visible images are requested"
        );
        assert!(
            !pane.files_mut().thumb_scan_due(1.0),
            "no scan without a change"
        );
        assert!(
            pane.plan_thumb_requests(THUMB_REQUEST_LIMIT).is_empty(),
            "a path is never requested twice in one round"
        );

        // A bigger DPI bucket re-opens the round (a sharper thumbnail is needed).
        assert!(pane.files_mut().thumb_scan_due(3.0));
        assert_eq!(pane.plan_thumb_requests(THUMB_REQUEST_LIMIT).len(), 2);
    }

    #[test]
    fn thumb_requests_skip_entries_outside_the_visible_window() {
        let mut pane = FilesPane::new(Appearance::Dark);
        let entries: Vec<FileEntry> = (0..100)
            .map(|i| image_entry(i, &format!("f{i}.png")))
            .collect();
        pane.set_entries(entries);
        pane.files_mut().set_visible(40..42);
        assert!(pane.files_mut().thumb_scan_due(1.0));
        let wanted = pane.plan_thumb_requests(THUMB_REQUEST_LIMIT);
        assert_eq!(wanted.len(), 2);
        assert_eq!(wanted[0], PathBuf::from("/tmp/f40.png"));
        assert_eq!(wanted[1], PathBuf::from("/tmp/f41.png"));
    }

    #[test]
    fn unmeasured_grid_pane_requests_every_image_up_to_the_window() {
        // A pane mounted by a layout switch has no measured viewport and its
        // reported window was reset by the re-list: it must still ask for all of
        // its first screenful, not just the first tile.
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Grid);
        let entries: Vec<FileEntry> = (0..4)
            .map(|i| image_entry(i, &format!("f{i}.png")))
            .collect();
        pane.set_entries(entries);
        assert!(pane.files().visible.is_empty());
        assert!(pane.files_mut().thumb_scan_due(1.0));
        assert_eq!(pane.plan_thumb_requests(THUMB_REQUEST_LIMIT).len(), 4);
    }

    #[test]
    fn shared_byte_budget_promotes_visible_hits_and_reloads_evicted_paths() {
        let mut left = FilesState::default();
        let mut right = FilesState::default();
        assert!(Arc::ptr_eq(&left.thumbs, &right.thumbs));
        let item = |i| image_entry(i, &format!("image-{i}.png"));
        let load = |files: &mut FilesState, i: u32| {
            let path = item(i).path();
            let generation = Generation(u64::from(i));
            files.note_thumb_request(generation, path.clone());
            assert!(files.accept_thumb(
                generation,
                &path,
                ThumbKey(i.into()),
                512,
                512,
                vec![0; 1024 * 1024]
            ));
        };
        load(&mut left, 0);
        assert!(
            left.plan_thumb_paths([item(0).path().as_path()], 1)
                .is_empty()
        );
        load(&mut left, 1);
        for i in 2..64 {
            load(&mut right, i);
        }
        load(&mut right, 64);
        assert_eq!(right.thumbs.lock().unwrap().len(), 64);
        assert!(left.thumbs.lock().unwrap().contains(ThumbKey(0)));
        assert!(left.thumbnail(&item(1)).is_none());
        let path = item(1).path();
        assert_eq!(
            left.plan_thumb_paths([path.as_path()], 1),
            vec![path.clone()]
        );
        assert!(left.plan_thumb_paths([path.as_path()], 1).is_empty());
        load(&mut left, 1);
        assert!(left.thumbnail(&item(1)).is_some());
        load(&mut right, 1);
        assert_eq!(right.thumbs.lock().unwrap().len(), 64);
        assert!(right.thumbnail(&item(3)).is_some());
        // After scrolling, the old viewport no longer protects key 0.
        left.set_visible(2..3);
        load(&mut right, 65);
        assert!(left.thumbnail(&item(0)).is_none());
    }

    #[test]
    fn scrolling_evicts_only_the_oldest_thumbnail_and_its_path() {
        let mut files = FilesState::default();
        let total = (ThumbCacheUi::CAPACITY + 64) as u32;
        for i in 0..total {
            let item = image_entry(i, &format!("image-{i}.png"));
            let generation = Generation(u64::from(i));
            files.note_thumb_request(generation, item.path());
            assert!(files.accept_thumb_png(
                generation,
                &item.path(),
                ThumbKey(u64::from(i)),
                TEST_PNG_1X1,
            ));
            assert!(files.thumbnail(&item).is_some());
            let expected = (i as usize + 1).min(ThumbCacheUi::CAPACITY);
            assert_eq!(files.thumb_keys.len(), expected);
            assert_eq!(files.thumbs.lock().unwrap().len(), expected);
        }
        assert!(files.thumbnail(&image_entry(0, "image-0.png")).is_none());
        assert!(
            files
                .thumbnail(&image_entry(total - 1, &format!("image-{}.png", total - 1)))
                .is_some()
        );
    }

    #[test]
    fn trim_off_viewport_releases_stale_thumbnails_and_keeps_visible_ones() {
        let mut files = FilesState::default();
        let kept = image_entry(0, "kept.png");
        let stale = image_entry(1, "stale.png");
        for (i, item) in [&kept, &stale].into_iter().enumerate() {
            let generation = Generation(i as u64);
            files.note_thumb_request(generation, item.path());
            assert!(files.accept_thumb(
                generation,
                &item.path(),
                ThumbKey(i as u64),
                64,
                64,
                vec![0; 64 * 64 * 4],
            ));
        }
        // Only `kept` is drawn in the current viewport; `stale` is off-viewport.
        assert!(files.thumbnail(&kept).is_some());

        let now = std::time::Instant::now();
        let (removed_early, due) = files
            .thumbs
            .lock()
            .unwrap()
            .trim_off_viewport(now, ThumbCacheUi::IDLE_RELEASE);
        assert_eq!(removed_early, 0);
        assert!(due.is_some());

        let later = now + ThumbCacheUi::IDLE_RELEASE + std::time::Duration::from_secs(1);
        let shared = Arc::clone(&files.thumbs);
        let (removed_late, next_due) = {
            let mut thumbs = shared.lock().unwrap();
            let res = thumbs.trim_off_viewport(later, ThumbCacheUi::IDLE_RELEASE);
            files.prune_stale_thumb_keys(&thumbs);
            res
        };
        assert_eq!(removed_late, 1);
        assert_eq!(next_due, None);
        assert!(files.thumbnail(&kept).is_some());
        assert!(files.thumbnail(&stale).is_none());
        assert!(!files.thumb_keys.contains_key(&stale.path()));
    }

    #[test]
    fn directory_change_and_suspend_clear_photos_aspects() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Photos);
        let item = image_entry(0, "pic.jpg");
        pane.set_entries(vec![item.clone()]);
        pane.files_mut()
            .note_thumb_request(Generation(1), item.path());
        assert!(pane.files_mut().accept_thumb(
            Generation(1),
            &item.path(),
            ThumbKey(1),
            200,
            100,
            vec![0; 200 * 100 * 4],
        ));
        assert!(pane.files().photos.aspects.contains_key(&item.path()));

        pane.change_directory(PathBuf::from("/tmp/other"), Vec::new());
        assert!(pane.files().photos.aspects.is_empty());

        pane.files_mut()
            .photos
            .record_dimensions(&item.path(), 200, 100);
        assert!(!pane.files().photos.aspects.is_empty());
        pane.suspend();
        assert!(pane.files().photos.aspects.is_empty());
    }

    #[test]
    fn ready_thumbnail_is_routed_by_generation_and_drawn_once() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(vec![image_entry(0, "a.png")]);
        let generation = Generation(42);
        pane.files_mut()
            .note_thumb_request(generation, PathBuf::from("/tmp/a.png"));
        assert_eq!(
            pane.files().pending_path(generation),
            Some(PathBuf::from("/tmp/a.png"))
        );

        assert!(pane.files_mut().accept_thumb_png(
            generation,
            Path::new("/tmp/a.png"),
            ThumbKey(7),
            TEST_PNG_1X1,
        ));
        assert_eq!(pane.files().pending_path(generation), None, "routed once");
        assert!(!pane.files_mut().accept_thumb_png(
            generation,
            Path::new("/tmp/a.png"),
            ThumbKey(7),
            TEST_PNG_1X1,
        ));

        let entry = pane.entries()[0].clone();
        assert!(matches!(pane.files().thumbnail(&entry), Some(Thumbnail(_))));
        assert!(
            pane.files().thumbnail(&entry).is_some(),
            "decoded pixels stay cached across frames"
        );
        // A thumbnail for a path nobody requested is not stored.
        assert!(!pane.files_mut().accept_thumb_png(
            Generation(43),
            Path::new("/tmp/other.png"),
            ThumbKey(9),
            TEST_PNG_1X1,
        ));
        // A same-directory re-list keeps cached thumbnails for unchanged files
        // so they do not flash back to placeholders on paste/undo/watcher events.
        pane.begin_stream(Generation(44));
        pane.append_entries(vec![entry.clone()]);
        pane.finish_stream();
        assert!(pane.files().thumbnail(&entry).is_some());

        // Invalidating the specific changed path drops only that entry's thumb.
        pane.invalidate_thumb(&entry.path());
        assert!(pane.files().thumbnail(&entry).is_none());
    }

    #[test]
    fn fresh_pane_seeds_listing_and_thumbnails_from_the_same_folder() {
        let entries = listing(&["a.png", "b.png"]);
        let mut source = FilesPane::new(Appearance::Dark);
        source.change_directory(PathBuf::from("/tmp"), entries.clone());
        let generation = Generation(7);
        source
            .files_mut()
            .note_thumb_request(generation, entries[0].path());
        assert!(source.files_mut().accept_thumb_png(
            generation,
            &entries[0].path(),
            ThumbKey(11),
            TEST_PNG_1X1,
        ));

        let mut seeded = FilesPane::new(Appearance::Dark);
        assert!(seeded.seed_from(&source));
        assert_eq!(seeded.location(), Some(Path::new("/tmp")));
        assert_eq!(
            seeded
                .entries()
                .iter()
                .map(FileEntry::path)
                .collect::<Vec<_>>(),
            entries.iter().map(FileEntry::path).collect::<Vec<_>>()
        );
        assert!(seeded.thumbnail(&entries[0]).is_some());
        assert_eq!(seeded.files().selection.selected_len(), 0);
        // Only a pane that has not loaded its own location can be seeded.
        assert!(!seeded.seed_from(&source));
    }

    #[test]
    fn change_directory_clears_filter_selection_and_cursor() {
        let mut pane = FilesPane::new(Appearance::Dark);
        let es = listing(&["a", "b"]);
        pane.set_entries(es.clone());
        pane.files_mut()
            .selection
            .click(&es[0].path(), Mods::NONE, &es);
        pane.set_filter("a");

        pane.change_directory(PathBuf::from("/tmp/other"), listing(&["z"]));
        assert_eq!(pane.filter(), "");
        assert_eq!(pane.files().selection.selected_len(), 0);
        assert_eq!(pane.files().selection.cursor(), None);
        assert_eq!(pane.location(), Some(Path::new("/tmp/other")));
        assert_eq!(pane.entries().len(), 1);
    }

    #[test]
    fn view_requests_leave_as_actions() {
        let mut pane = FilesPane::new(Appearance::Dark);
        let mut tx = Tx::default();
        pane.open_path(Path::new("/tmp/x"), &mut tx);
        pane.retry_listing(&mut tx);
        pane.open_parent(&mut tx);
        pane.sort_requested(SortBy::Size, true);
        assert_eq!(
            pane.take_actions(),
            vec![
                FilesAction::Open(PathBuf::from("/tmp/x")),
                FilesAction::Retry,
                FilesAction::OpenParent,
                FilesAction::Sort {
                    by: SortBy::Size,
                    reverse: true
                },
            ]
        );
        assert!(pane.take_actions().is_empty());
    }

    #[test]
    fn nav_key_moves_the_cursor_and_opens_through_the_host() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(listing(&["a", "b", "c"]));
        let mut tx = Tx::default();
        let down = KeyEvent {
            key: Key::Down,
            mods: Mods::NONE,
        };
        assert!(nav_key(&mut pane, &down, 2, "rows", &mut tx));
        assert_eq!(pane.files().selection.cursor(), Some(Path::new("/tmp/a")));
        let enter = KeyEvent {
            key: Key::Enter,
            mods: Mods::NONE,
        };
        assert!(nav_key(&mut pane, &enter, 2, "rows", &mut tx));
        assert_eq!(
            pane.take_actions(),
            vec![FilesAction::Open(PathBuf::from("/tmp/a"))]
        );
    }

    fn host_view(pane: &FilesPane, _cx: &mut rune::Cx<FilesPane>) -> El {
        view(pane)
    }

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn listing_states_render_the_real_empty_ui() {
        on_big_stack(|| {
            let frame = |pane: FilesPane| {
                let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                rt
            };

            let mut pane = FilesPane::new(Appearance::Dark);
            pane.set_listing(ListingUi::Loading);
            assert!(frame(pane).find("files/loading").is_some());

            let mut pane = FilesPane::new(Appearance::Dark);
            pane.set_listing(ListingUi::Failed {
                path: PathBuf::from("/tmp/nope"),
                reason: "permission denied".into(),
            });
            assert!(frame(pane).find("files/error").is_some());

            let pane = FilesPane::new(Appearance::Dark);
            assert!(frame(pane).find("files/empty").is_some());
        });
    }

    #[test]
    fn folder_size_click_is_lazy_in_both_views() {
        on_big_stack(|| {
            use crate::state::AppState;
            use cajonera_core::config::ConfigFile;
            let cfg_dir = tempfile::tempdir().unwrap();
            let cfg_path = cfg_dir.path().join("config.toml");
            std::fs::write(&cfg_path, "[appearance]\nfolder_sizes = \"manual\"\n").unwrap();
            for mode in [ViewMode::Details, ViewMode::List] {
                let mut state = AppState {
                    config: Some(ConfigFile::load(&cfg_path)),
                    ..AppState::default()
                };
                state.workspace.open_tab(PathBuf::from("/tmp"), mode);
                state.workspace.active_pane_mut().unwrap().dir.state =
                    cajonera_core::ListingState::Complete;
                state.files_pane_mut().set_mode(mode);
                let root = tempfile::tempdir().unwrap();
                std::fs::write(root.path().join("file"), b"abcd").unwrap();
                let mut dir = entry(0, "folder");
                dir.set_path(root.path());
                dir.kind = EntryKind::Dir;
                dir.size = None;
                state.files_pane_mut().set_entries(vec![dir.clone()]);
                let mut rt = rune::Runtime::new(
                    state,
                    |s, _| view(s),
                    (1024., 640.),
                    rune::Env::new(true, 1.),
                );
                let _ = rt.frame(0.);
                rt.update(|s, tx| {
                    crate::folder_sizes::poll(s, tx);
                });
                assert!(!rt.state.folder_sizes.started());
                assert!(rt.find("folder-size/0").is_some());
                rt.click("folder-size/0");
                assert_eq!(rt.state.folder_size(&dir.path()).as_deref(), Some("…"));
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while rt.state.folder_size(&dir.path()).as_deref() == Some("…") {
                    assert!(std::time::Instant::now() < deadline);
                    rt.update(|s, tx| {
                        crate::folder_sizes::poll(s, tx);
                    });
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                assert_eq!(
                    rt.state.folder_size(&dir.path()),
                    Some(crate::i18n::size(4))
                );
                assert_eq!(rt.state.entries()[0].size, None);
            }
        });
    }

    #[test]
    fn row_keys_have_no_slash_and_stay_distinct() {
        let key = |path: &str| row_key(Path::new(path)).into_owned();
        for p in ["/home/ana/100%.txt", "/a/b", "/a%2Fb", r"C:\Users\100%.txt"] {
            let k = key(p);
            assert!(k.len() <= 22, "key {k:?} must fit Rune RowKey inline cap");
            assert!(!k.contains('/'), "key {k:?} must not contain '/'");
            assert!(!k.contains('%'), "key {k:?} must not contain '%'");
        }
        assert_ne!(key("/a/b"), key("/a%2Fb"));
        assert_eq!(key("/home/ana/100%.txt"), key("/home/ana/100%.txt"));
    }

    #[test]
    fn finishing_a_listing_does_not_move_the_first_entry() {
        on_big_stack(|| {
            for mode in [ViewMode::Grid, ViewMode::List, ViewMode::Details] {
                let mut pane = FilesPane::new(Appearance::Light);
                pane.set_mode(mode);
                let first = entry(0, "first");
                let key = row_key(&first.path()).into_owned();
                pane.set_entries(vec![first]);
                pane.set_listing(ListingUi::Loading);
                let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(false, 1.0));
                let _ = rt.frame(0.0);
                let before = rt.find(&key).unwrap();
                assert!(rt.find("files/loading-status").is_some());
                rt.update(|pane, _| pane.set_listing(ListingUi::Ready));
                let _ = rt.frame(0.016);
                assert_eq!(rt.find(&key), Some(before), "{mode:?}");
            }
        });
    }

    #[test]
    fn every_mode_mounts_only_the_visible_window() {
        on_big_stack(|| {
            let entries: Vec<FileEntry> = (0..10_000)
                .map(|i| entry(i as u32, &format!("e{i:05}")))
                .collect();
            for mode in [ViewMode::Details, ViewMode::List, ViewMode::Grid] {
                let mut pane = FilesPane::new(Appearance::Dark);
                pane.set_mode(mode);
                pane.set_entries(entries.clone());
                let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                // virtual_rows uses the key closure's path as the mounted row key.
                let first = row_key(&entries[0].path()).into_owned();
                let last = row_key(&entries[9_999].path()).into_owned();
                assert!(rt.find(&first).is_some(), "{mode:?}: first row mounts");
                assert!(
                    rt.find(&last).is_none(),
                    "{mode:?}: 10k rows must not be built to hide them"
                );
            }
        });
    }

    #[test]
    fn omitted_paths_shift_entries_and_restore_cleanly() {
        let entries: Vec<FileEntry> = (0..3).map(|i| entry(i, &format!("r{i}"))).collect();
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(entries.clone());
        pane.files_mut()
            .selection
            .set_paths([entries[1].path()], false);
        let before = pane.files().rows_version;
        pane.set_omitted_paths(&[entries[1].path()]);
        let visible: Vec<_> = pane.entries().iter().map(|e| e.path()).collect();
        assert_eq!(visible, [entries[0].path(), entries[2].path()]);
        assert_ne!(pane.files().rows_version, before, "rows rekeyed");
        assert!(
            pane.files().selection.is_selected(&entries[1].path()),
            "hidden path stays selected"
        );
        pane.clear_omitted();
        let visible: Vec<_> = pane.entries().iter().map(|e| e.path()).collect();
        assert_eq!(
            visible,
            [entries[0].path(), entries[1].path(), entries[2].path()]
        );
        assert!(pane.files().selection.is_selected(&entries[1].path()));

        pane.set_omitted_paths(&[entries[0].path(), entries[1].path()]);
        pane.restore_paths(&[entries[1].path()]);
        let visible: Vec<_> = pane.entries().iter().map(|e| e.path()).collect();
        assert_eq!(visible, [entries[1].path(), entries[2].path()]);
    }

    #[test]
    fn list_row_hover_exit_is_instant_without_app_context() {
        on_big_stack(|| {
            let entries: Vec<FileEntry> = (0..8).map(|i| entry(i, &format!("r{i}"))).collect();
            let mut pane = FilesPane::new(Appearance::Dark);
            pane.set_mode(ViewMode::List);
            pane.set_entries(entries.clone());
            let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let _ = rt.frame(1.0 / 60.0);
            assert!(!rt.frame(1.0 / 60.0), "at rest before hovering");
            let first = row_key(&entries[0].path()).into_owned();
            let second = row_key(&entries[1].path()).into_owned();
            let (x0, y0) = rt.find(&first).expect("first row mounted");
            rt.pointer_move(x0, y0);
            let _ = rt.frame(1.0 / 60.0);
            let (x1, y1) = rt.find(&second).expect("second row mounted");
            rt.pointer_move(x1, y1);
            assert!(
                !rt.frame(1.0 / 120.0),
                "list row hover must cut instantly on leave, with no fade-out"
            );
        });
    }

    fn typed_entry(id: u32, name: &str, kind: EntryKind, mime: Option<&str>) -> FileEntry {
        FileEntry {
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/dir/{name}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/dir/{name}"))),
            ))
            .1,
            kind,
            hidden: false,
            readonly: false,
            size: Some(256),
            modified: None,
            mime: mime.map(|m| cajonera_core::MimeInfo {
                mime: m.into(),
                source: cajonera_core::MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn folded_grid_headers_remain_clickable_when_all_tiles_are_hidden() {
        on_big_stack(|| {
            let mut pane = FilesPane::new(Appearance::Dark);
            pane.set_mode(ViewMode::Grid);
            pane.set_entries(vec![
                typed_entry(0, "sub", EntryKind::Dir, None),
                typed_entry(1, "a", EntryKind::File, None),
            ]);
            let mut rt = Runtime::new(pane, host_view, (900.0, 600.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            rt.click("grid-header/0");
            let _ = rt.frame(0.1);
            assert_eq!(rt.state.entries().len(), 1);
            rt.click("grid-header/1");
            let _ = rt.frame(0.2);
            assert!(rt.state.entries().is_empty());
            assert!(rt.find("files/empty").is_none());
            assert!(rt.find("grid-header/1").is_some());
            rt.click("grid-header/0");
            let _ = rt.frame(0.3);
            assert_eq!(rt.state.entries()[0].id, 0);
        });
    }

    #[test]
    fn folded_grid_navigates_only_visible_entries_and_reopens_after_append() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Grid);
        let folder = typed_entry(0, "sub", EntryKind::Dir, None);
        let file = typed_entry(1, "a", EntryKind::File, None);
        pane.change_directory("/dir", vec![folder.clone(), file.clone()]);
        pane.files.selection.select_only(&folder.path());
        let version = pane.files.rows_version;
        pane.toggle_grid_section(0, true);
        assert_ne!(pane.files.rows_version, version);
        assert_eq!(pane.files.selection.selected_len(), 0);
        assert_eq!(pane.files.selection.cursor(), Some(file.path().as_path()));
        let down = KeyEvent {
            key: Key::Down,
            mods: Mods::NONE,
        };
        assert!(nav_key(
            &mut pane,
            &down,
            2,
            "files/grid",
            &mut Tx::default()
        ));
        assert_eq!(pane.files.selection.cursor(), Some(file.path().as_path()));
        pane.toggle_grid_section(1, false);
        pane.append_entries(vec![typed_entry(2, "b", EntryKind::File, None)]);
        assert!(pane.entries().is_empty());
        assert_eq!(pane.files.selection.cursor(), None);
        assert_eq!(pane.source_entries().len(), 3);
        pane.toggle_grid_section(1, false);
        assert_eq!(pane.entries().len(), 2);
        pane.set_mode(ViewMode::Details);
        assert_eq!(pane.entries().len(), 3);
        assert!(!pane.files.grid.has_folds());
    }

    #[test]
    fn files_pane_virtual_kind_drill_in_and_exit_transitions() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Grid);
        let listing = vec![
            typed_entry(0, "sub", EntryKind::Dir, None),
            typed_entry(1, "a.png", EntryKind::File, Some("image/png")),
            typed_entry(2, "notes.pdf", EntryKind::File, Some("application/pdf")),
            typed_entry(3, "b.jpg", EntryKind::File, Some("image/jpeg")),
        ];
        pane.change_directory("/dir", listing);

        assert!(!pane.group_by_kind());
        assert_eq!(pane.active_kind(), None);
        assert_eq!(pane.entries().len(), 4);

        // Enable grouping: full listing remains available for overview bucketing.
        pane.set_group_by_kind(true);
        assert!(pane.group_by_kind());
        assert_eq!(pane.active_kind(), None);
        assert_eq!(pane.entries().len(), 4);

        // Drill into Images: only image files on their real paths are exposed.
        pane.enter_kind(FileKind::Images);
        assert_eq!(pane.active_kind(), Some(FileKind::Images));
        let paths: Vec<_> = pane.entries().iter().map(|e| e.path()).collect();
        assert_eq!(
            paths,
            [PathBuf::from("/dir/a.png"), PathBuf::from("/dir/b.jpg")]
        );

        // Selection operates on real underlying paths inside the virtual slice.
        pane.files_mut()
            .selection
            .select_only(Path::new("/dir/a.png"));
        assert!(pane.files().selection.is_selected(Path::new("/dir/a.png")));

        // Exit returns to the grouped overview with all entries visible again.
        assert!(pane.exit_kind());
        assert!(pane.group_by_kind());
        assert_eq!(pane.active_kind(), None);
        assert_eq!(pane.entries().len(), 4);

        // Switching away from Grid clears active_kind but keeps group_by_kind persisted.
        pane.enter_kind(FileKind::Documents);
        assert_eq!(pane.entries().len(), 1);
        pane.set_mode(ViewMode::Details);
        assert_eq!(pane.active_kind(), None);
        assert!(pane.group_by_kind());
        assert_eq!(pane.entries().len(), 4);

        // Changing directory clears active_kind while keeping group_by_kind enabled.
        pane.set_mode(ViewMode::Grid);
        pane.enter_kind(FileKind::Images);
        assert_eq!(pane.active_kind(), Some(FileKind::Images));
        pane.change_directory("/other", Vec::new());
        assert_eq!(pane.active_kind(), None);
        assert!(pane.group_by_kind());
    }

    #[test]
    fn files_pane_virtual_kind_survives_watcher_stream_and_metadata_updates() {
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_mode(ViewMode::Grid);
        pane.set_group_by_kind(true);
        pane.change_directory(
            "/dir",
            vec![
                typed_entry(0, "a.png", EntryKind::File, Some("image/png")),
                typed_entry(1, "mystery", EntryKind::File, None),
            ],
        );
        pane.enter_kind(FileKind::Images);
        assert_eq!(pane.entries().len(), 1);

        // Metadata batch reveals that `mystery` is actually a PNG (magic sniff):
        // it enters the active Images slice automatically.
        pane.update_metadata(vec![cajonera_core::MetaUpdate {
            readonly: false,
            id: 1,
            size: Some(512),
            modified: None,
            mime: Some(cajonera_core::MimeInfo {
                mime: "image/png".into(),
                source: cajonera_core::MimeSource::Magic,
            }),
            icon: None,
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        }]);
        let names: Vec<_> = pane.entries().iter().map(|e| e.display_name()).collect();
        assert_eq!(names, ["a.png", "mystery"]);

        // Simulated DirChanged re-list stream preserves the active kind filter.
        pane.begin_stream(Generation(2));
        pane.append_entries(vec![
            typed_entry(0, "sub", EntryKind::Dir, None),
            typed_entry(1, "c.webp", EntryKind::File, Some("image/webp")),
            typed_entry(2, "notes.txt", EntryKind::File, Some("text/plain")),
        ]);
        pane.finish_stream();
        assert_eq!(pane.active_kind(), Some(FileKind::Images));
        let names: Vec<_> = pane.entries().iter().map(|e| e.display_name()).collect();
        assert_eq!(names, ["c.webp"]);
    }

    #[test]
    fn drag_preview_renders_pill_for_one_and_fanned_stack_for_many() {
        on_big_stack(|| {
            fn preview_view(
                state: &(FilesPane, PathBuf),
                _cx: &mut rune::Cx<(FilesPane, PathBuf)>,
            ) -> El {
                drag_preview_pill(&state.0, &state.1)
            }

            let entries: Vec<FileEntry> =
                (0..4).map(|i| entry(i, &format!("item{i}.txt"))).collect();
            let lead = entries[0].path();

            // Single item -> single framed card without count badge.
            let mut single = FilesPane::new(Appearance::Dark);
            single.set_entries(entries.clone());
            let mut rt = Runtime::new(
                (single, lead.clone()),
                preview_view,
                (300.0, 200.0),
                Env::new(true, 1.0),
            );
            let _ = rt.frame(0.0);
            assert!(rt.find("drag-preview/stack").is_some());
            assert!(rt.find("drag-preview/card/0").is_some());
            assert!(rt.find("drag-preview/card/1").is_none());
            assert!(rt.find("drag-preview/badge").is_none());

            // Multi-item selection (even while omitted during active drag) -> fanned stack + count badge.
            let mut multi = FilesPane::new(Appearance::Light);
            multi.set_entries(entries.clone());
            let all_paths: Vec<PathBuf> = entries.iter().map(|e| e.path()).collect();
            multi
                .files_mut()
                .selection
                .set_paths(all_paths.clone(), false);
            multi.set_omitted_paths(&all_paths);
            let mut rt = Runtime::new(
                (multi, lead),
                preview_view,
                (300.0, 200.0),
                Env::new(true, 1.0),
            );
            let _ = rt.frame(0.0);
            assert!(rt.find("drag-preview/stack").is_some());
            assert!(rt.find("drag-preview/badge").is_some());
            for layer in 0..3 {
                assert!(
                    rt.find(&format!("drag-preview/card/{layer}")).is_some(),
                    "stack card {layer} should mount"
                );
            }
        });
    }
}
