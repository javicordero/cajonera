//! Live UI state owned by the Rune thread.
//!
//! The shell is a projection of the workspace: tabs and panes are core model types
//! ([\`Workspace\`]), and the Rune view models in [\`crate::views::shell\`] are rebuilt from
//! them. Background work is driven through [\`cajonera_core::Command\`]; results come back
//! as [\`cajonera_core::UiEvent\`] and are applied by \`poll\`.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cajonera_core::ToastLevel;
use cajonera_core::config::{
    ConfigFile, Paths, SESSION_DEBOUNCE, SessionRestore as ConfigSessionRestore, SessionStore,
};
use cajonera_core::fsops::{Journal, JournalRecovery};
use cajonera_core::nav::{self, History, Location};
use cajonera_core::session::{self, SessionRestoreMode, Workspace, snapshot_from_workspace};
use cajonera_core::{
    Command, CoreHandle, Destination, FileEntry, FsOpRequest, Generation, GenerationSource,
    GroupId, ListingState, OpKind, PaneGroup, PaneId, PaneState, SearchId, SearchOutcome,
    SearchQuery, SessionSnapshot, SidebarSnapshot, SortBy, SortSpec, TabId, ThumbKey, ViewMode,
};

use rune::{Pixels, Tx};

use crate::i18n::{t, t_args};
use crate::theme::ThemeMode;
use crate::views::breadcrumbs::{BreadcrumbsView, PathEdit, Segment};
use crate::views::files::filter::has_extension;
use crate::views::files::grid::IconSize;
use crate::views::files::{FilesHost, FilesPane, FilesState, ListingUi};
use crate::views::shell::{
    PaneContent, PaneLoadState, PaneView, ShellView, ToastAction, ToastView,
};
use crate::views::tabs::{TabStatus, TabStripView, TabView};
use crate::views::toolbar::{SearchField, SearchState, ToolbarView, ViewMode as ToolbarViewMode};

/// Where the deferred startup is in its lifecycle.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Startup {
    /// Nothing loaded yet: the first frame draws the shell only.
    #[default]
    Pending,
    /// Config, session and the initial listings are being wired.
    Running,
    /// Startup finished (successfully or with a fallback).
    Ready,
}

/// Hard cap on the hits the UI keeps for one search. The core walks with its own
/// larger limit; the shell keeps only what a view can show, so memory stays bounded.
pub const SEARCH_HIT_LIMIT: usize = 2000;

/// One running search as the UI sees it.
///
/// Views read categorized rows through [`AppState::search_rows`] and hits through
/// [`AppState::search_hits`] (bounded by [`SEARCH_HIT_LIMIT`]), and open one
/// result with [`AppState::open_search_hit`].
#[derive(Clone, Debug)]
pub struct SearchUi {
    pub id: SearchId,
    pub generation: Generation,
    pub query: String,
    /// Folder the search was launched from; result parents are shown
    /// relative to it (design section 2.5).
    pub root: PathBuf,
    /// Matches received so far, in arrival order, at most [`SEARCH_HIT_LIMIT`].
    pub hits: Vec<cajonera_core::SearchHit>,
    // Retain original arrival order only while a structured filter is active.
    all_hits: Option<Vec<cajonera_core::SearchHit>>,
    /// Categorized virtual list rows (section headers interleaved with ranked hits).
    pub rows: Vec<crate::search_results::SearchRow>,
    /// Monotonic version bumped whenever `rows` is rebuilt so virtual lists rekey.
    pub rows_version: u64,
    /// Path-keyed keyboard cursor in the search results list (always a hit, never a header).
    pub cursor_path: Option<PathBuf>,
    /// Viewport height of the search results scroll container, for PageUp/PageDown.
    pub viewport_h: f32,
    /// Visible row range reported by `virtual_rows`, for thumbnail planning.
    pub visible_rows: std::ops::Range<usize>,
    /// Whether visible image hits need a thumbnail scan on the next poll.
    pub visible_dirty: bool,
    /// Once a nested hit arrives, the virtual list needs two-line rows.
    pub has_nested_hits: bool,
    pub done: bool,
    pub outcome: Option<SearchOutcome>,
}

impl SearchUi {
    pub fn total_hits(&self) -> usize {
        self.all_hits.as_ref().unwrap_or(&self.hits).len()
    }

    fn filter_hits(&mut self, spec: &crate::views::files::filter::FilterSpec) {
        if spec.is_empty() {
            if let Some(all) = self.all_hits.take() {
                self.hits = all;
            }
        } else {
            let all = self
                .all_hits
                .get_or_insert_with(|| std::mem::take(&mut self.hits));
            self.hits = all
                .iter()
                .filter(|hit| spec.matches(&crate::views::shell::hit_entry(hit)))
                .cloned()
                .collect();
        }
        self.rebuild_rows(|_| None);
    }

    /// Start an empty search state for one recursive query.
    pub fn new(id: SearchId, generation: Generation, query: String, root: PathBuf) -> Self {
        Self {
            id,
            generation,
            query,
            root,
            hits: Vec::new(),
            all_hits: None,
            rows: Vec::new(),
            rows_version: 0,
            cursor_path: None,
            viewport_h: 0.0,
            visible_rows: 0..0,
            visible_dirty: true,
            has_nested_hits: false,
            done: false,
            outcome: None,
        }
    }

    /// Construct a search state with pre-populated hits and categorized rows (for tests).
    #[cfg(test)]
    pub fn with_hits(
        id: SearchId,
        generation: Generation,
        query: String,
        root: PathBuf,
        hits: Vec<cajonera_core::SearchHit>,
        done: bool,
    ) -> Self {
        let has_nested_hits = hits
            .iter()
            .any(|hit| hit.path.parent().is_some_and(|parent| parent != root));
        let mut ui = Self::new(id, generation, query, root);
        ui.hits = hits;
        ui.has_nested_hits = has_nested_hits;
        ui.done = done;
        ui.rebuild_rows(|_| None);
        ui
    }

    /// Rebuild categorized rows from `self.hits`, preserving per-category score ranking.
    pub fn rebuild_rows<'a>(
        &'a mut self,
        mime_for: impl Fn(&'a cajonera_core::SearchHit) -> Option<&'a str>,
    ) {
        self.rows = crate::search_results::build_categorized_rows(&self.hits, mime_for);
        self.rows_version = self.rows_version.wrapping_add(1);
        self.visible_dirty = true;
    }

    /// Record the visible row range reported by `virtual_rows`; returns whether it changed.
    pub fn set_visible_rows(&mut self, range: std::ops::Range<usize>) -> bool {
        let range = range.start.min(range.end)..range.end;
        if self.visible_rows == range {
            return false;
        }
        self.visible_rows = range;
        self.visible_dirty = true;
        true
    }

    /// Take the pending thumbnail-scan flag for visible search hits.
    pub fn take_visible_dirty(&mut self) -> bool {
        std::mem::take(&mut self.visible_dirty)
    }

    /// Visual row index of the current keyboard cursor, if any.
    pub fn cursor_row(&self) -> Option<usize> {
        let path = self.cursor_path.as_deref()?;
        crate::search_results::row_index_for_path(&self.rows, &self.hits, path)
    }

    /// Move the keyboard cursor to visual `row` (must be a selectable `Hit` row)
    /// and return its virtual-row key for scrolling into view.
    pub fn set_cursor_row(&mut self, row: usize) -> Option<String> {
        let hit_index = self.rows.get(row)?.hit_index()?;
        let hit = self.hits.get(hit_index)?;
        self.cursor_path = Some(hit.path.clone());
        Some(hit.path.to_string_lossy().into_owned())
    }

    /// Record the scroll viewport height for PageUp/PageDown stepping.
    pub fn update_viewport(&mut self, height: f32) {
        if height.is_finite() && height > 0.0 && (height - self.viewport_h).abs() > 0.5 {
            self.viewport_h = height;
        }
    }
}

/// One conflict the running operation is waiting on.
#[derive(Clone, Debug)]
pub struct ConflictUi {
    /// Operation that raised the conflict.
    pub id: cajonera_core::OpId,
    /// Item being copied or moved.
    pub source: PathBuf,
    /// Where it would land.
    pub destination: PathBuf,
    /// Source entry kind when reported by the core.
    pub source_kind: Option<cajonera_core::EntryKind>,
    /// Destination entry kind when reported by the core.
    pub destination_kind: Option<cajonera_core::EntryKind>,
    /// Size and modified timestamp metadata for source and destination.
    pub metadata: cajonera_core::ConflictMetadata,
    /// Whether further conflicts can still occur in this operation (multiple
    /// top-level sources or a directory).
    pub multiple: bool,
    /// True when this single conflict came from a 1-item pre-scan batch and must
    /// answer via `Command::ResolveConflictBatch`.
    pub from_batch: bool,
}

/// Password prompt for a protected archive.
pub struct ArchivePasswordUi {
    /// Identifies the wait, so a late answer is dropped.
    pub wait: u64,
    /// Archive that needs the password.
    pub archive: PathBuf,
    /// True when the last password did not open it.
    pub wrong: bool,
    /// What the user is typing. Never logged.
    pub password: rune::TextEdit,
}

impl std::fmt::Debug for ArchivePasswordUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArchivePasswordUi")
            .field("wait", &self.wait)
            .field("archive", &self.archive)
            .field("wrong", &self.wrong)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl Clone for ArchivePasswordUi {
    fn clone(&self) -> Self {
        Self {
            wait: self.wait,
            archive: self.archive.clone(),
            wrong: self.wrong,
            password: self.password.clone(),
        }
    }
}

/// Pre-scanned batch of destination conflicts shown before a copy or move starts.
#[derive(Clone, Debug)]
pub struct ConflictBatchUi {
    /// Operation waiting for a batch decision.
    pub id: cajonera_core::OpId,
    /// Conflicts detected during pre-scan.
    pub conflicts: Vec<cajonera_core::OpConflict>,
    /// True when the scan hit its entry cap and additional conflicts may exist.
    pub truncated: bool,
}

/// The shell's filesystem clipboard: paths plus whether a paste moves them.
#[derive(Clone, Debug, Default)]
pub struct ClipboardState {
    /// Copied or cut paths, in the order they were taken.
    pub sources: Vec<PathBuf>,
    /// A paste moves the sources (cut) instead of copying them.
    pub cut: bool,
}

impl ClipboardState {
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    pub fn clear(&mut self) {
        self.sources.clear();
        self.cut = false;
    }

    /// Whether the system clipboard's `files` are these sources, as they were published.
    fn published_as(&self, files: &[PathBuf]) -> bool {
        published_as(&self.sources, files)
    }
}

/// Bounded LRU cache of already-decoded RGBA thumbnails, ready for the file views.
///
/// Storing `Pixels` directly avoids decoding PNGs on the UI thread during `view()`
/// and avoids keeping duplicate encoded + decoded copies in memory.
#[derive(Default)]
pub struct ThumbCacheUi {
    map: HashMap<ThumbKey, ThumbCacheEntry>,
    total_bytes: usize,
    tick: u64,
}

struct ThumbCacheEntry {
    pixels: Pixels,
    bytes: usize,
    last_used: u64,
    last_used_at: Instant,
    // Set once drawn/scanned by a pane so scrolled-out entries can be capped tighter
    // than freshly decoded entries awaiting their first frame.
    seen_in_viewport: bool,
    // A viewport change or suspension releases this preference without pinning bytes.
    viewport: std::sync::Weak<()>,
}

impl ThumbCacheUi {
    /// One budget across all windows, tabs and panes. Bound tiny entries too.
    pub(crate) const CAPACITY: usize = 512;
    pub(crate) const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;
    /// Warm scroll-back cap for thumbnails that already scrolled out of every viewport.
    pub(crate) const OFF_VIEWPORT_MAX_BYTES: usize = 16 * 1024 * 1024;
    /// Release off-viewport decoded thumbnails after this idle window; visible rows
    /// keep their pixels and disk-cached thumbnails reload cheaply on scroll-back.
    pub(crate) const IDLE_RELEASE: Duration = Duration::from_secs(10);

    pub(crate) fn shared() -> Arc<Mutex<Self>> {
        #[cfg(not(test))]
        {
            static CACHE: std::sync::LazyLock<Arc<Mutex<ThumbCacheUi>>> =
                std::sync::LazyLock::new(Default::default);
            Arc::clone(&CACHE)
        }
        // Independent test scenes use overlapping synthetic keys.
        #[cfg(test)]
        {
            thread_local! {
                static CACHE: Arc<Mutex<ThumbCacheUi>> = Default::default();
            }
            CACHE.with(Arc::clone)
        }
    }

    /// Keep the original Rune image identity when workers deliver the same key.
    pub fn insert(&mut self, key: ThumbKey, pixels: Pixels) {
        self.insert_at(key, pixels, Instant::now());
    }

    pub(crate) fn insert_at(&mut self, key: ThumbKey, pixels: Pixels, now: Instant) {
        let (w, h) = pixels.size();
        let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if bytes > Self::MAX_DECODED_BYTES || self.contains(key) {
            return;
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.map.insert(
            key,
            ThumbCacheEntry {
                pixels,
                bytes,
                last_used: tick,
                last_used_at: now,
                seen_in_viewport: false,
                viewport: Default::default(),
            },
        );
        self.total_bytes = self.total_bytes.saturating_add(bytes);

        let mut scrolled_out_bytes: usize = self
            .map
            .values()
            .filter(|e| e.seen_in_viewport && e.viewport.strong_count() == 0)
            .map(|e| e.bytes)
            .sum();
        while scrolled_out_bytes > Self::OFF_VIEWPORT_MAX_BYTES {
            let Some((&victim_key, _)) = self
                .map
                .iter()
                .filter(|&(&k, entry)| {
                    k != key && entry.seen_in_viewport && entry.viewport.strong_count() == 0
                })
                .min_by_key(|(_, entry)| entry.last_used)
            else {
                break;
            };
            if let Some(removed) = self.map.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
                scrolled_out_bytes = scrolled_out_bytes.saturating_sub(removed.bytes);
            }
        }

        while self.map.len() > 1
            && (self.map.len() > Self::CAPACITY || self.total_bytes > Self::MAX_DECODED_BYTES)
        {
            let Some((&victim_key, _)) = self
                .map
                .iter()
                .filter(|&(&k, _)| k != key)
                .min_by_key(|(_, entry)| (entry.viewport.strong_count() > 0, entry.last_used))
            else {
                break;
            };
            if let Some(removed) = self.map.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    /// Draws and visible scans promote a hit, even when Rune reuses a mounted row.
    /// If all candidates are visible, ordinary LRU still enforces the hard cap.
    pub fn get(&mut self, key: ThumbKey, viewport: &Arc<()>) -> Option<&Pixels> {
        let entry = self.map.get_mut(&key)?;
        self.tick = self.tick.wrapping_add(1);
        entry.last_used = self.tick;
        entry.last_used_at = Instant::now();
        entry.seen_in_viewport = true;
        entry.viewport = Arc::downgrade(viewport);
        Some(&entry.pixels)
    }

    /// Drops decoded thumbnails that no active pane viewport references and that have
    /// been idle for at least `max_age`.
    ///
    /// Returns `(removed, next_due)` where `next_due` is how long until the earliest
    /// remaining off-viewport entry expires (`None` when every cached entry is visible
    /// or the cache is empty).
    pub(crate) fn trim_off_viewport(
        &mut self,
        now: Instant,
        max_age: Duration,
    ) -> (usize, Option<Duration>) {
        let mut removed = 0usize;
        let mut next_due: Option<Duration> = None;
        let total_bytes = &mut self.total_bytes;
        self.map.retain(|_, entry| {
            if entry.viewport.strong_count() > 0 {
                return true;
            }
            let age = now.saturating_duration_since(entry.last_used_at);
            if age >= max_age {
                *total_bytes = total_bytes.saturating_sub(entry.bytes);
                removed += 1;
                false
            } else {
                let remaining = max_age.saturating_sub(age);
                next_due = Some(match next_due {
                    Some(current) => current.min(remaining),
                    None => remaining,
                });
                true
            }
        });
        if self.map.is_empty() && self.map.capacity() > 0 {
            self.map.shrink_to_fit();
        }
        (removed, next_due)
    }

    pub fn contains(&self, key: ThumbKey) -> bool {
        self.map.contains_key(&key)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// Captured menu anchor for a follow-up submenu: window point + focus trigger.
type OpenWithAnchor = (Option<(f32, f32)>, Option<String>);
/// Pending "Open with" load: (path, mime, worker reply of (desktop id, name)).
type OpenWithJob = (
    std::path::PathBuf,
    String,
    rune::task::Reply<Vec<(String, String)>>,
);
/// Pending KDE Connect device query: (files to send, worker reply of devices).
type KdeConnectJob = (
    Vec<PathBuf>,
    rune::task::Reply<Result<Vec<cajonera_core::kdeconnect::KdeConnectDevice>, String>>,
);
/// Pending KDE Connect transfer: (device display name, worker reply).
type KdeConnectSendJob = (String, rune::task::Reply<Result<(), String>>);
/// Pending KDE Connect SFTP mount: (device display name, navigate after mount, reply).
type KdeConnectMountJob = (String, bool, rune::task::Reply<Result<PathBuf, String>>);
/// Pending KDE Connect reachable-device refresh reply.
type KdeConnectRefreshJob =
    rune::task::Reply<Result<Vec<cajonera_core::kdeconnect::KdeConnectDevice>, String>>;

/// Selection and device names kept while the KDE Connect device-picker menu is open.
#[derive(Clone, Debug, Default)]
pub struct KdeConnectPending {
    pub paths: Vec<PathBuf>,
    pub devices: Vec<(String, String)>,
}

/// Outcome of an off-thread terminal detection and launch request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalOutcome {
    /// A terminal was found and spawned.
    Launched,
    /// No supported terminal executable was found on `PATH`.
    Missing,
    /// Spawning the detected terminal failed.
    Failed(String),
}

/// A background save of `operations.verify_after_copy`.
pub struct VerifySave {
    /// The value it writes.
    enabled: bool,
    /// The setting was toggled after it started. Even if it is back to `enabled`, another
    /// save may have written the value in between.
    toggled: bool,
    job: rune::task::Reply<Result<(), String>>,
}

/// Decoded background image reply: `(path, Option<(width, height, rgba)>)`.
pub type BackdropReply = rune::task::Reply<(PathBuf, Option<(u32, u32, Vec<u8>)>)>;
/// Background header-probe reply for Photos view: `(pane, Vec<(path, width, height)>)`.
pub type PhotoProbeReply = rune::task::Reply<(PaneId, Vec<(PathBuf, u32, u32)>)>;

/// One plain struct per window, as Rune requires.
#[derive(Default)]
pub struct AppState {
    /// The main native window, set once it is up.
    pub window: Option<rune::WindowHandle>,
    /// The Settings window opened last; only live while `shell.overlays.window.visible`.
    pub settings_window: Option<rune::WindowHandle>,
    /// The Sidebar Properties window opened last; only live while `shell.overlays.sidebar_props_window`.
    pub sidebar_props_window: Option<rune::WindowHandle>,
    /// The frame to open this window at next time.
    pub window_memory: crate::geometry::WindowMemory,
    /// Whether the main window was last asked to be transparent.
    pub window_transparent: bool,
    /// The opacity slider is being dragged: the native window must not change under it.
    pub opacity_dragging: bool,
    pub folder_highlights: crate::folder_highlights::FolderHighlights,
    pub folder_sizes: crate::folder_sizes::Sizes,
    /// Folders that remember their view, and the thread that saves them.
    pub folder_views: crate::folder_views::FolderViews,
    /// What is opened most, for the order of the search across the PC.
    pub usage: crate::usage::Usage,
    pub trash: crate::views::shell::trash::Trash,
    /// Undo history, its panel and the undo that is running.
    pub undo: crate::views::shell::undo::UndoUi,
    /// Free Up Space (Smart Clean) panel state.
    pub clean: crate::views::shell::clean::CleanUi,
    /// Saved web bookmarks state, dialogs, and non-blocking preview cache.
    pub bookmarks: crate::views::shell::bookmarks::BookmarksUi,
    /// Color tags library, active tag view, and recent folders state.
    pub tags: crate::views::shell::tags::TagsUi,
    /// Custom user actions (`.action` / `.nemo_action`), active runs and Settings editor.
    pub custom_actions: crate::views::shell::custom_actions::CustomActionsUi,
    /// The home page's search fields, recent files and background work.
    pub home_page: crate::views::shell::home::HomePage,
    /// "Throw to Trash" desktop overlay handle and pending selection.
    pub throw: crate::throw::ThrowUi,
    pub path_completion: crate::views::breadcrumbs::completion::Lookup,
    pub path_check: Option<
        rune::task::Reply<(
            PaneId,
            String,
            Location,
            crate::views::breadcrumbs::PathError,
        )>,
    >,
    pub launch: Option<rune::task::Reply<Result<crate::startup::Launch, String>>>,
    pub wake: Option<rune::Waker>,
    pub saving: Option<rune::task::Reply<Result<ConfigFile, String>>>,
    /// Background save of `operations.verify_after_copy`.
    pub verify_save: Option<VerifySave>,
    pub default_file_manager: crate::views::shell::preferences::DefaultFileManagerUi,
    pub termfilechooser: crate::views::shell::preferences::TermFileChooserUi,
    /// Active `--pick` file-picker session, when launched as a dedicated picker window.
    pub picker: Option<crate::picker::PickerState>,
    pub preview: crate::preview::Preview,
    pub quick_preview: Option<PathBuf>,
    pub quick_media: Option<crate::views::shell::media_preview::QuickMedia>,
    /// Sound muted by the user in the open Quick Look; the next files stay muted until it closes.
    pub quick_media_muted: bool,
    /// Zoom of Quick Look, back to normal each time it opens.
    pub preview_zoom: crate::preview::Zoom,
    /// Where Quick Look reports how far a zoomed picture is scrolled.
    pub preview_scroll: std::rc::Rc<Cell<[f32; 2]>>,
    /// Where that scroll was when the drag moving the picture began.
    pub preview_pan: Option<[f32; 2]>,
    /// In-app file drag payload and spring-loaded folder cascade.
    pub drag: crate::files_drag::DragCascade,
    /// Items gathered from any folder to copy or move together.
    pub drawer: crate::drawer::Drawer,
    /// Active tab drag and split-docking preview state.
    pub tab_dock: crate::views::tabs::TabDockUi,
    /// How much of its toolbar each pane has room for, from its last layout.
    pub pane_room: HashMap<u32, crate::views::toolbar::Room>,
    /// Width each command bar has for its buttons, from its last layout.
    pub command_bar_width: HashMap<u32, f32>,
    /// Row clicked in a pane that then took the keyboard: a second click on it
    /// completes the double click the view swap would otherwise split.
    pub inactive_click: Option<(PaneId, PathBuf, std::time::Instant)>,
    /// Last plain click on a file-view entry, used to start rename on a slow second click.
    pub entry_click: Option<(PaneId, PathBuf, Instant)>,
    /// Path whose rename editor was opened by a slow second click, so a late double click
    /// can still open the entry instead of leaving the editor up.
    pub click_rename: Option<PathBuf>,
    /// Last primary press on empty background space inside a file pane, used to
    /// detect the configured background double-click action.
    pub bg_click: Option<(PaneId, (f32, f32), std::time::Instant)>,
    /// Custom folder icons decoded off the UI thread.
    pub folder_icons: crate::views::shell::icon_overrides::FolderIcons,
    pub folder_icon_job:
        Option<rune::task::Reply<crate::views::shell::icon_overrides::FolderIcons>>,
    /// Running custom-icon normalizations: target + worker reply (file name).
    pub icon_jobs: Vec<(
        crate::views::shell::icon_overrides::IconJobTarget,
        rune::task::Reply<Result<String, String>>,
    )>,
    /// Deferred icon PNG file names waiting for in-flight jobs or the open dialog to finish before cleanup.
    pub icon_cleanup_queue: Vec<String>,
    /// Whether the pending Open with submenu sets the default application.
    pub open_with_set_default: bool,
    /// Anchor (point + trigger) captured for the pending Open with submenu.
    pub open_with_anchor: Option<OpenWithAnchor>,
    /// Details, hash or permission write, independent of the folder scan.
    pub property_task: Option<crate::views::shell::properties::Task>,
    /// Pending metadata or recursive size for the open Properties dialog.
    pub properties_job: Option<crate::views::shell::properties::Job>,
    /// Running blocking shell job (open-with launch, set default, mount actions).
    pub blocking_job: Option<(
        crate::views::shell::BlockingKind,
        rune::task::Reply<Result<(), String>>,
    )>,
    /// Running search for the programs behind the failures of the error summary.
    pub in_use_job: Option<crate::views::shell::in_use::Job>,
    /// Running "Open with" candidate load: (path, mime) + worker reply of (id, name).
    pub open_with_job: Option<OpenWithJob>,
    /// The same list, loading for the search of the open context menu.
    pub menu_apps_job: Option<crate::views::shell::menu_search::AppsJob>,
    /// Whether `org.kde.kdeconnect` was detected on the session bus at startup.
    pub kdeconnect_available: bool,
    /// Anchor (point + trigger) captured for the pending KDE Connect device menu.
    pub kdeconnect_anchor: Option<OpenWithAnchor>,
    /// Running KDE Connect reachable-device query.
    pub kdeconnect_job: Option<KdeConnectJob>,
    /// Selection waiting for a device choice in the KDE Connect menu.
    pub kdeconnect_pending: Option<KdeConnectPending>,
    /// Running KDE Connect file-transfer worker.
    pub kdeconnect_send_job: Option<KdeConnectSendJob>,
    /// Reachable paired KDE Connect devices cached for the sidebar and actions.
    pub kdeconnect_devices: Vec<cajonera_core::kdeconnect::KdeConnectDevice>,
    /// Set by the D-Bus signal listener whenever KDE Connect devices or mounts change.
    pub kdeconnect_dirty: Arc<std::sync::atomic::AtomicBool>,
    /// Background KDE Connect D-Bus signal listener handle (stopped on drop).
    pub kdeconnect_listener: Option<cajonera_core::kdeconnect::KdeConnectListener>,
    /// Running KDE Connect sidebar device refresh worker.
    pub kdeconnect_refresh_job: Option<KdeConnectRefreshJob>,
    /// Running KDE Connect SFTP mount worker.
    pub kdeconnect_mount_job: Option<KdeConnectMountJob>,
    /// Running KDE Connect SFTP unmount worker.
    pub kdeconnect_unmount_job: Option<KdeConnectSendJob>,
    /// Running off-thread terminal detection and spawn request.
    pub terminal_job: Option<rune::task::Reply<TerminalOutcome>>,
    /// Running search for the terminal that the Settings window offers.
    pub terminal_detect_job: Option<rune::task::Reply<Option<String>>>,
    /// Last volume snapshot, kept so device rows can be rebuilt after an icon change.
    pub volumes: Vec<cajonera_core::Volume>,
    #[cfg(target_os = "linux")]
    pub read_ahead: crate::read_ahead::ReadAhead,
    /// The core handle, installed by app::setup.
    pub core: Option<CoreHandle>,
    /// Last human-readable status line.
    pub status: String,
    /// Toasts queued by core events.
    pub toasts: Vec<String>,
    /// Events applied since startup.
    pub events_applied: u64,
    /// The window shell model drawn by app::view.
    ///
    /// Built once in app::setup (after i18n init) and refreshed from core events in
    /// poll::apply_event; the view only reads it.
    pub shell: ShellView,

    // ---- pipeline state -------------------------------------------------------------
    /// Deferred startup progress.
    pub startup: Startup,
    /// Resolved per-user directories, when the platform exposes them.
    pub paths: Option<Paths>,
    /// Loaded configuration (deferred to the first poll).
    pub config: Option<ConfigFile>,
    pub(crate) sizing: crate::views::sizing::State,
    /// Home directory used by the path bar and session restore.
    pub home: Option<PathBuf>,
    /// Tabs and panes; the shell is projected from it.
    pub workspace: Workspace,
    /// Per-pane navigation history (with selection snapshots).
    pub histories: HashMap<PaneId, History>,
    /// Monotonic source for listing/search generations.
    pub generations: GenerationSource,
    /// Generation of the latest listing requested per pane.
    pub pane_generations: HashMap<PaneId, Generation>,
    /// Record a navigation only after the listing succeeds.
    pub pending_recent: HashMap<PaneId, (Generation, PathBuf)>,
    /// Saved network paths held unopened during the initial projection.
    pub startup_deferred_paths: HashSet<PathBuf>,
    /// Panes waiting for an explicit retry of a restored network location.
    pub deferred_network_panes: HashSet<PaneId>,
    /// Panes with watcher events waiting for one coalesced re-listing.
    pub dirty_panes: HashSet<PaneId>,
    /// Hidden files are listed. Every change goes through [`Self::set_show_hidden`],
    /// which also updates the core flag before re-listing.
    pub show_hidden: bool,
    /// Last window visibility reported by Rune.
    pub visible: Option<bool>,
    /// Window title last sent to the OS window (see [`Self::sync_window_title`]).
    pub last_window_title: Option<String>,
    /// Native explorer identity and process-wide session coordination.
    pub windows: crate::windows::Explorer,
    /// The workspace changed since the last snapshot was handed to the saver.
    pub session_dirty: bool,
    /// Running search, if any.
    pub search: Option<SearchUi>,
    /// PC-wide `Ctrl+P` quick-open global search overlay state.
    pub quick_open: crate::views::shell::quick_open::QuickOpenState,
    /// The command palette and the actions it ran lately.
    pub palette: crate::views::shell::command_palette::Palette,
    /// Next search id.
    pub next_search: u64,
    /// `search.recursive_default`: initial scope shown by the search field.
    pub recursive_search: bool,
    /// Filesystem clipboard filled by copy/cut and consumed by paste.
    pub clipboard: ClipboardState,
    pub clipboard_owner: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub clipboard_revision: u64,
    /// Background workers and Cajonera-owned SMB connections.
    pub network_runtime: crate::views::shell::network_connect::NetworkConnectRuntime,
    /// Locked Secret Folder panes showing their in-tab unlock screen.
    pub secret_prompts: HashMap<PaneId, crate::views::shell::secret::SecretPrompt>,
    /// Unlocked Secret Folder panes: activity clocks for auto-lock.
    pub secret_activity: HashMap<PaneId, crate::views::shell::secret::SecretActivity>,
    /// Cache paths awaited for a QuickLook preview, by pane.
    pub pending_secret_preview: HashMap<PaneId, PathBuf>,
    /// Settings → Security setup form fields (transient, never saved).
    pub secret_setup_password: rune::TextEdit,
    pub secret_setup_confirm: rune::TextEdit,
    pub secret_setup_status: Option<(bool, String)>,
    pub secret_setup_running: bool,
    /// Staged first-time setup (intro → confirm → form); reset on open.
    pub secret_setup_stage: crate::views::shell::secret::SecretSetupStage,
    pub secret_setup_show_password: bool,
    pub secret_setup_show_confirm: bool,
    /// Settings → Security timeout draft fields (minutes, as text).
    pub secret_idle_edit: rune::TextEdit,
    pub secret_absolute_edit: rune::TextEdit,
    /// Reads the names of the folders of an open batch rename.
    pub batch_rename_names: Option<rune::task::Reply<cajonera_core::fsops::SiblingNames>>,
    /// Running operations by id, with the kind that labels progress.
    pub ops: HashMap<u64, OpKind>,
    /// Operations currently paused while waiting for a disconnected disk or share.
    pub waiting_ops: std::collections::BTreeMap<u64, crate::views::status::OpProgressView>,
    /// Set once the user confirms closing the window with active or waiting operations.
    pub force_close: bool,
    /// Original filesystem operation request by id, retained until completion so
    /// failed items can be retried normally or via `pkexec` on Linux.
    pub op_requests: HashMap<u64, FsOpRequest>,
    /// Labels of the running administrator retries (`pkexec`) by id.
    pub admin_ops: HashMap<u64, String>,
    /// Throw-to-Trash operations that stay out of the status bar, task count,
    /// tab busy mark and completion toast; their errors still surface.
    pub quiet_ops: HashSet<u64>,
    /// Next operation id. Seeded from the journal recovery so ids never repeat
    /// across launches (each id names one journal file).
    pub next_op: u64,
    /// Tab that started each running operation, for the tab busy mark.
    pub op_tabs: HashMap<u64, TabId>,
    /// Destination roots of the running operations, refreshed while they run so
    /// the watcher can suppress their own events.
    pub op_roots: HashMap<u64, Vec<PathBuf>>,
    /// Created paths of clipboard-image saves awaiting their `OpFinished` toast.
    pub created_image_paths: HashMap<u64, PathBuf>,
    /// Newly created file to select once a pane finishes sorting its next listing.
    pub pending_select: HashMap<PaneId, PathBuf>,
    /// Files other programs asked to see ("Show in folder").
    pub show: crate::show::Show,
    /// Running operations that started with more than one source path.
    pub op_multi: HashSet<u64>,
    /// Conflict the running operation waits on, shown as a modal dialog.
    pub conflict: Option<ConflictUi>,
    /// "Apply to all" toggle of the conflict dialog.
    pub conflict_apply_to_all: bool,
    /// Grouped pre-scan conflicts waiting for a batch decision before transfer starts.
    pub conflict_batch: Option<ConflictBatchUi>,
    /// Password prompts for protected archives. The first one is shown as a modal dialog.
    pub archive_passwords: std::collections::VecDeque<ArchivePasswordUi>,
    /// Whether copy/move operations flush, re-read and hash-verify copied files.
    pub verify_after_copy: bool,
    /// Operations recovered from the previous run's journals.
    pub journal_recovery: Option<JournalRecovery>,
    /// A cleanup of recovered leftovers is waiting for the user's confirmation.
    pub journal_cleanup_pending: bool,
    /// Theme setting from the configuration (System follows the OS).
    pub theme_mode: ThemeMode,
    /// Path of the currently loaded (or loading) window background image.
    pub backdrop_path: Option<PathBuf>,
    /// Decoded background image pixels rendered behind the shell, when configured.
    pub backdrop_pixels: Option<rune::Pixels>,
    /// Background decode task for the window background image.
    pub backdrop_job: Option<BackdropReply>,
    /// Background header-probe task for Photos view image aspect ratios.
    pub photo_probe_job: Option<PhotoProbeReply>,
    /// Draft custom accent hex input in the Settings window.
    pub accent_hex_edit: rune::TextEdit,
    /// Draft custom background tint hex input in the Settings window.
    pub tint_hex_edit: rune::TextEdit,
    /// Draft terminal command in the Settings window. Empty means automatic.
    pub terminal_edit: rune::TextEdit,
    /// Active keyboard shortcuts resolved from `config.toml` + defaults.
    pub keymap: cajonera_core::config::ResolvedKeymap,
    /// Search/filter query in the Shortcuts view.
    pub shortcuts_filter: rune::TextEdit,
    /// Action currently listening for a new key combination in Settings -> Shortcuts.
    pub shortcuts_recording: Option<cajonera_core::config::ShortcutAction>,
    /// Conflict warning shown while editing a shortcut in Settings -> Shortcuts.
    pub shortcuts_conflict: Option<String>,
    /// Last OS dark-mode value seen by the view (interior mutability: the view
    /// only gets `&AppState`).
    pub system_dark: Cell<bool>,
    /// Last window size in logical points seen by the view: it bounds the in-window
    /// context menu and places the native one.
    pub window_size: Cell<(f32, f32)>,
    /// Leading and trailing insets reserved by the window's integrated titlebar controls.
    pub chrome_insets: Cell<(f32, f32, Option<bool>)>,
    /// Native popup that draws the context menu outside the window.
    pub floating_menu: crate::views::shell::floating_menu::FloatingMenu,
    /// `appearance.icon_size` applied to mounted file views (0 = view default).
    pub icon_size: u16,
    pub file_density: crate::views::files::Density,
    /// Hover ownership is shared across the gap between each view button and its picker.
    pub view_hover: crate::views::toolbar::ViewHover,
    /// Hover ownership is shared across the gap between the Layouts button and its popover.
    pub layouts_hover: crate::views::toolbar::LayoutsHover,
    /// Action executed when clicking the toolbar Layouts button directly.
    pub default_layout_action: cajonera_core::config::DefaultLayoutAction,
    /// Part of a zoom step turned with the wheel but not applied yet.
    pub zoom_rest: f32,
    /// Mounted file views (selection, filter, sort) per pane, keyed by pane id.
    pub files: HashMap<PaneId, FilesPane>,
    /// Stand-in file state for a pane that has not mounted its file view yet.
    pub files_fallback: FilesState,
}

impl AppState {
    /// Rebuild the active keymap from the loaded configuration (or defaults).
    pub fn sync_keymap(&mut self) {
        self.keymap = self
            .config
            .as_ref()
            .map(|file| cajonera_core::config::ResolvedKeymap::from_config(&file.config().keymap))
            .unwrap_or_default();
    }

    /// Human-readable label for the current binding of `action`.
    pub fn shortcut_label(&self, action: cajonera_core::config::ShortcutAction) -> String {
        self.keymap.display(action)
    }

    // ---- plumbing -------------------------------------------------------------------

    /// Send one command to the core. The UI is the producer, so a full command queue
    /// applies backpressure here instead of growing memory.
    pub fn send(&self, command: Command) -> bool {
        match &self.core {
            Some(core) => core.commands.send(command).is_ok(),
            None => false,
        }
    }

    /// Kind of an entry by path, from in-memory UI state (mounted listings,
    /// drawer, search hits, and drag cascade panels). Never touches the disk:
    /// deciding whether Open navigates, launches, or filters drags must not
    /// block the UI thread.
    pub fn entry_kind(&self, path: &Path) -> Option<cajonera_core::EntryKind> {
        if let Some(files) = self.files_pane()
            && let Some(entry) = files.entries().iter().find(|entry| entry.path() == path)
        {
            return Some(entry.kind);
        }
        for files in self.files.values() {
            if let Some(entry) = files.entries().iter().find(|entry| entry.path() == path) {
                return Some(entry.kind);
            }
        }
        if let Some(item) = self
            .drawer
            .items
            .iter()
            .find(|item| item.entry.path() == path)
        {
            return Some(item.entry.kind);
        }
        if let Some(search) = &self.search
            && let Some(hit) = search.hits.iter().find(|hit| hit.path == path)
        {
            return Some(hit.kind);
        }
        for level in &self.drag.levels {
            if let crate::files_drag::CascadeEntries::Ready(entries) = &level.entries
                && let Some(entry) = entries.iter().find(|entry| entry.path() == path)
            {
                return Some(entry.kind);
            }
        }
        None
    }

    /// Where opening `path` leads without leaving Cajonera: a folder, an archive that can be
    /// browsed, or a folder of the archive `pane` shows. `None` for everything else.
    pub fn place_of(&self, pane: PaneId, path: &Path, is_dir: bool) -> Option<Location> {
        if let Some((root, inner)) = self.secret_of(pane, path) {
            return is_dir.then(|| Location::in_secret(root, inner));
        }
        if let Some((archive, inner)) = self.archived(pane, path) {
            return is_dir.then(|| Location::in_archive(archive, inner));
        }
        if is_dir {
            Some(path.into())
        } else {
            cajonera_core::archive::can_browse(path).then(|| Location::in_archive(path, ""))
        }
    }

    /// The archive `pane` shows and the place of `path` inside it.
    fn archived(&self, pane: PaneId, path: &Path) -> Option<(PathBuf, PathBuf)> {
        let (archive, _) = self.pane(pane)?.nav.current.archive()?;
        let inner = path.strip_prefix(archive).ok()?;
        (!inner.as_os_str().is_empty()).then(|| (archive.to_path_buf(), inner.to_path_buf()))
    }

    /// Open an item in `pane`: folders and archives in place, files with their application.
    /// Returns whether the pane went somewhere.
    pub fn open_item(&mut self, pane: PaneId, path: &Path, is_dir: bool) -> bool {
        if let Some(place) = self.place_of(pane, path, is_dir) {
            if !is_dir {
                crate::views::shell::home::record_file(self, path);
            }
            self.open_path(pane, place, true);
            return true;
        }
        if let Some((root, original)) = self.secret_of(pane, path) {
            // Decrypt into the pane session's protected cache, then open
            // through the normal external pipeline (core side).
            self.touch_secret(pane);
            self.send(Command::SecretOpenEntry {
                pane,
                root,
                original,
                preview: false,
                app: None,
                config_home: None,
            });
            return false;
        }
        match self.archived(pane, path) {
            // Only a file on disk can be chosen.
            Some(_) if self.windows.offered().is_some() => {}
            Some((archive, inner)) => {
                self.send(Command::OpenArchiveEntry { archive, inner });
            }
            None => self.open_external(pane, path),
        }
        false
    }

    fn open_external(&mut self, pane: PaneId, path: &Path) {
        // A window that chooses a file takes it, and launches nothing.
        let choosing = self.windows.offered();
        if choosing.is_some_and(|offered| has_extension(path, offered)) {
            crate::windows::finish_picker(self, Some(path.to_path_buf()));
            return;
        }
        if !self.send(Command::OpenPath {
            pane,
            path: path.to_path_buf(),
            folders_only: choosing.is_some(),
        }) {
            self.push_toast(
                ToastLevel::Error,
                format!("could not open {}", path.display()),
            );
            return;
        }
        if choosing.is_none() {
            crate::views::shell::home::record_file(self, path);
        }
    }

    pub fn change_filter(&mut self, action: crate::views::files::filter::FilterAction) {
        let Some(files) = self.active_pane_id().and_then(|id| self.files.get_mut(&id)) else {
            return;
        };
        files.change_filter(action, &self.tags.library);
        self.refilter_search();
    }

    /// Update the panes filtered by tag after changing the tags or their assignments.
    pub fn refresh_tag_filters(&mut self) {
        let active = self.active_pane_id();
        let mut active_changed = false;
        for (id, files) in &mut self.files {
            if files.tags_changed(&self.tags.library) && Some(*id) == active {
                active_changed = true;
            }
        }
        if active_changed {
            self.refilter_search();
        }
    }

    /// Apply the filters of the active pane to the results of its search.
    fn refilter_search(&mut self) {
        let Some(files) = self.active_pane_id().and_then(|id| self.files.get(&id)) else {
            return;
        };
        if let Some(search) = &mut self.search {
            search.filter_hits(files.filters());
            search.has_nested_hits = search
                .hits
                .iter()
                .any(|hit| hit.path.parent().is_some_and(|p| p != search.root));
            self.shell.status.search_results = Some(search.hits.len() as u64);
        }
    }

    pub fn filter_extension_counts(&self) -> Vec<(String, usize)> {
        if let Some(search) = &self.search {
            let mut counts = std::collections::BTreeMap::new();
            for hit in search.all_hits.as_ref().unwrap_or(&search.hits) {
                if !hit.kind.is_dir()
                    && let Some(ext) = hit.path.extension().filter(|ext| !ext.is_empty())
                {
                    *counts
                        .entry(ext.to_string_lossy().to_lowercase())
                        .or_default() += 1;
                }
            }
            return counts.into_iter().collect();
        }
        self.active_pane_id()
            .and_then(|id| self.files.get(&id))
            .map(|f| f.extension_counts())
            .unwrap_or_default()
    }

    /// Push the toolbar query into the active pane's incremental filter.
    pub fn apply_filter(&mut self) {
        let query = self
            .shell
            .active_toolbar()
            .map(|toolbar| toolbar.search.query.text.clone())
            .unwrap_or_default();
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        if let Some(files) = self.files.get_mut(&pane) {
            files.set_filter(&query);
        }
    }

    /// Answer the pending conflict dialog and let the operation continue.
    pub fn resolve_conflict(&mut self, decision: cajonera_core::ConflictDecision) {
        let Some(conflict) = self.conflict.take() else {
            return;
        };
        if conflict.from_batch {
            let batch_decision = if decision == cajonera_core::ConflictDecision::Cancel {
                cajonera_core::ConflictBatchDecision::Cancel
            } else {
                cajonera_core::ConflictBatchDecision::ApplyAll(decision)
            };
            self.send(Command::ResolveConflictBatch {
                id: conflict.id,
                decision: batch_decision,
            });
        } else {
            self.send(Command::ResolveConflict {
                id: conflict.id,
                decision,
                apply_to_all: self.conflict_apply_to_all,
            });
        }
        self.conflict_apply_to_all = false;
    }

    /// Dismiss the conflict dialog by cancelling the operation.
    pub fn cancel_conflict(&mut self) {
        self.resolve_conflict(cajonera_core::ConflictDecision::Cancel);
    }

    /// Answer the grouped pre-scan conflict dialog and let the operation continue.
    pub fn resolve_conflict_batch(&mut self, decision: cajonera_core::ConflictBatchDecision) {
        let Some(batch) = self.conflict_batch.take() else {
            return;
        };
        self.send(Command::ResolveConflictBatch {
            id: batch.id,
            decision,
        });
    }

    /// Dismiss the grouped pre-scan conflict dialog by cancelling the operation.
    pub fn cancel_conflict_batch(&mut self) {
        self.resolve_conflict_batch(cajonera_core::ConflictBatchDecision::Cancel);
    }

    /// Send the typed password and let the archive operation continue. Nothing typed, nothing
    /// sent.
    pub fn submit_archive_password(&mut self) {
        let typed = self.archive_passwords.front();
        if typed.is_some_and(|prompt| prompt.password.text.is_empty()) {
            return;
        }
        let Some(prompt) = self.archive_passwords.pop_front() else {
            return;
        };
        let password = prompt.password.text.clone();
        self.send(Command::ResolveArchivePassword {
            wait: prompt.wait,
            password: Some(cajonera_core::archive::password::ArchivePassword::new(
                password,
            )),
        });
    }

    /// Dismiss the password dialog and stop waiting.
    pub fn cancel_archive_password(&mut self) {
        let Some(prompt) = self.archive_passwords.pop_front() else {
            return;
        };
        self.send(Command::ResolveArchivePassword {
            wait: prompt.wait,
            password: None,
        });
    }

    /// Toggle post-copy hash verification from the operations panel and keep config in sync.
    pub fn toggle_verify_after_copy(&mut self) {
        self.verify_after_copy = !self.verify_after_copy;
        if let Some(file) = self.config.as_mut() {
            file.config_mut().operations.verify_after_copy = self.verify_after_copy;
        }
        self.save_verify_after_copy();
    }

    /// Write the verification setting in the background: it is toggled while copies keep
    /// the disk busy. One save runs at a time, and [`Self::poll_verify_save`] starts
    /// another if the setting was touched meanwhile, so the last choice is the one that stays.
    fn save_verify_after_copy(&mut self) {
        if let Some(running) = &mut self.verify_save {
            running.toggled = true;
            return;
        }
        let Some(mut file) = self.config.clone() else {
            return;
        };
        let enabled = self.verify_after_copy;
        file.config_mut().operations.verify_after_copy = enabled;
        // `self.config` doesn't know what earlier background saves wrote.
        file.mark_changed("operations", "verify_after_copy");
        match rune::task::spawn_reply("save-verify-setting", self.wake.clone(), move || {
            file.save().map_err(|error| error.to_string())
        }) {
            Ok(job) => {
                self.verify_save = Some(VerifySave {
                    enabled,
                    toggled: false,
                    job,
                });
            }
            Err(error) => self.push_toast(ToastLevel::Error, error.to_string()),
        }
    }

    /// Finish a background save of the verification setting; returns whether one ended.
    pub fn poll_verify_save(&mut self) -> bool {
        let Some(save) = &mut self.verify_save else {
            return false;
        };
        let Some(result) = save.job.take() else {
            return false;
        };
        let again = save.toggled || save.enabled != self.verify_after_copy;
        self.verify_save = None;
        if let Err(error) = result.unwrap_or_else(|error| Err(error.to_string())) {
            // The next save of any setting includes it.
            if let Some(file) = self.config.as_mut() {
                file.mark_changed("operations", "verify_after_copy");
            }
            self.push_toast(ToastLevel::Error, error);
        }
        if again {
            self.save_verify_after_copy();
        }
        true
    }

    /// The active panel's active pane.
    pub fn active_pane_id(&self) -> Option<PaneId> {
        self.workspace.active_pane().map(|pane| pane.id)
    }

    /// Whether this window is running in `--pick` file-picker mode.
    pub fn is_picker(&self) -> bool {
        self.picker.is_some()
    }

    /// Where browsing itself is remembered (recents, folder views): nowhere in a picker,
    /// which must leave the user's own state as it found it.
    pub fn history_paths(&self) -> Option<&cajonera_core::config::Paths> {
        self.paths.as_ref().filter(|_| !self.is_picker())
    }

    /// Display name for a saved network connection matching `path`, if any.
    pub fn network_label_for(&self, path: &Path) -> Option<String> {
        let owned_id = self
            .network_runtime
            .owned_connections
            .iter()
            .find(|(_, mount)| *mount == path)
            .map(|(id, _)| id.as_str());
        self.network_runtime
            .saved_connections
            .iter()
            .find(|conn| owned_id.is_some_and(|id| conn.id == id) || conn.matches_mount_path(path))
            .map(|conn| conn.label.trim())
            .filter(|label| !label.is_empty())
            .map(str::to_owned)
    }

    /// Name of the folder `path` before any alias: its saved connection's name, else its
    /// last component, else the whole path (a root).
    pub fn default_folder_label(&self, path: &Path) -> String {
        self.network_label_for(path)
            .or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| path.display().to_string())
    }

    /// Name shown for the pinned folder `path`: the user's alias, else its default name.
    pub fn folder_label(&self, path: &Path) -> String {
        self.config
            .as_ref()
            .and_then(|file| file.config().sidebar.alias_for(path))
            .map_or_else(|| self.default_folder_label(path), str::to_owned)
    }

    /// Title Rune shows for this window (title bar, Alt-Tab, taskbar): the
    /// active pane's folder plus the product name. Search mode does not
    /// change it, and with no folder it stays the plain product name.
    pub fn window_title(&self) -> String {
        if let Some(picker) = &self.picker {
            return format!("{} — Cajonera", picker.mode().window_title());
        }
        if let Some(picker) = &self.windows.picker {
            return format!("{} — Cajonera", picker.title);
        }
        self.workspace.active_pane().map_or_else(
            || "Cajonera".to_owned(),
            |pane| {
                if let Some(label) = pane
                    .nav
                    .current
                    .folder()
                    .and_then(|path| self.network_label_for(path))
                {
                    format!("{label} — Cajonera")
                } else {
                    window_title_for(&pane.nav.current, self.home.as_deref())
                }
            },
        )
    }

    /// The folder the active pane shows; `None` on the home page. Everything that acts on
    /// "the current folder" starts here.
    pub fn active_folder(&self) -> Option<&Path> {
        self.workspace.active_pane()?.nav.current.folder()
    }

    /// Whether the active pane shows the home page.
    pub fn on_home(&self) -> bool {
        self.workspace
            .active_pane()
            .is_some_and(|pane| pane.nav.current.is_home())
    }

    /// Whether `pane` shows the home page.
    pub fn is_home_pane(&self, pane: PaneId) -> bool {
        self.pane(pane)
            .is_some_and(|pane| pane.nav.current.is_home())
    }

    /// The sidebar row to mark as current: the active folder's, if it has one.
    pub fn active_folder_row(&self) -> Option<String> {
        self.active_folder().map(|path| path.display().to_string())
    }

    /// Push [`Self::window_title`] to the window when it changed, so poll
    /// never rewrites the same title every frame. Returns whether it sent.
    pub fn sync_window_title(&mut self, tx: &mut Tx) -> bool {
        let title = self.window_title();
        if self.last_window_title.as_deref() == Some(title.as_str()) {
            return false;
        }
        tx.set_title(title.clone());
        self.last_window_title = Some(title);
        true
    }

    /// One pane of any tab in any panel.
    pub fn pane(&self, id: PaneId) -> Option<&PaneState> {
        self.workspace.pane(id)
    }

    /// One pane of any tab in any panel, mutably.
    pub fn pane_mut(&mut self, id: PaneId) -> Option<&mut PaneState> {
        self.workspace.pane_mut(id)
    }

    /// The mounted file view of the active pane, if any.
    pub fn files_pane(&self) -> Option<&FilesPane> {
        let id = self.active_pane_id()?;
        self.files.get(&id)
    }

    /// The mounted file view of the active pane, created on first use.
    pub fn files_pane_mut(&mut self) -> &mut FilesPane {
        let id = self.active_pane_id().unwrap_or(PaneId(0));
        self.mount_files_pane(id)
    }

    /// Mount the file view of one pane, applying the configured icon size on creation.
    fn mount_files_pane(&mut self, pane: PaneId) -> &mut FilesPane {
        let appearance = self.appearance();
        let icon_size = self.icon_size;
        let density = self.file_density;
        let offered = self.windows.offered();
        self.files.entry(pane).or_insert_with(|| {
            let mut files = FilesPane::new(appearance);
            files.offer_only(offered);
            files.files_mut().density = density;
            if icon_size > 0 {
                files.files_mut().grid.set_icon_size(icon_size);
            }
            files
        })
    }

    /// Set the normal icon size (0 leaves the view default). It reaches every mounted view
    /// except the ones of folders with a saved view.
    pub fn set_icon_size(&mut self, icon_size: u16) {
        self.icon_size = icon_size;
        crate::folder_views::normal_icon_size_changed(self, icon_size);
        let panes: Vec<PaneId> = self.files.keys().copied().collect();
        for pane in panes {
            if !crate::folder_views::applied(self, pane)
                && let Some(files) = self.files.get_mut(&pane)
            {
                files.files_mut().grid.set_icon_size(icon_size);
            }
        }
    }

    /// The icon size to go back to.
    pub fn default_icon_size(&self) -> u16 {
        self.config
            .as_ref()
            .map_or(48, |file| file.config().appearance.icon_size)
    }

    /// Grow (or shrink, when negative) the icons or photos of `pane` by steps, within the
    /// sizes its view draws, so that every step shows.
    pub fn step_icon_size(&mut self, pane: PaneId, steps: i32) {
        let current = match self.icon_size {
            0 if !crate::folder_views::applied(self, pane) => self.default_icon_size(),
            _ => crate::folder_views::icon_size_in(self, pane),
        };
        let current = current.clamp(IconSize::MIN, IconSize::MAX);
        let files = self.files.get(&pane).map(FilesPane::files);
        let size = match files.filter(|files| files.mode == ViewMode::Photos) {
            Some(files) => files.photos.step_size(current, steps, files.density),
            None => IconSize::new(current).step(steps),
        };
        crate::folder_views::pick_icon_size_in(self, pane, size);
    }

    /// Run `change`, which sets the size of the icons or photos of `pane`, keeping the photos
    /// on screen where they are. Does nothing in the views without a size.
    pub fn resize_icons(&mut self, pane: PaneId, tx: &mut Tx, change: impl FnOnce(&mut Self)) {
        let mode = self.files.get(&pane).map(FilesPane::mode);
        if !mode.is_some_and(has_icon_size) {
            return;
        }
        // Panes share the size, so another one can change too.
        let places: Vec<_> = self
            .visible_panes()
            .into_iter()
            .filter_map(|id| {
                let files = self.files.get(&id)?.files();
                let photos = files.mode == ViewMode::Photos;
                Some((id, photos.then(|| files.photos.place()).flatten()?))
            })
            .collect();
        change(self);
        for (id, place) in places {
            if let Some(files) = self.files.get_mut(&id) {
                crate::views::files::photos::return_to(files, id.0, place, tx);
            }
        }
    }

    /// Whole zoom steps in `notches` of the wheel. Touchpads and fine wheels send fractions,
    /// which add up until they make a step.
    pub fn zoom_steps(&mut self, notches: f32) -> i32 {
        if self.zoom_rest * notches < 0.0 {
            self.zoom_rest = 0.0;
        }
        let turned = self.zoom_rest + notches;
        self.zoom_rest = turned.fract();
        turned.trunc() as i32
    }

    /// Zoom the icons or photos of `pane` by `notches` of the wheel.
    pub fn zoom_icons(&mut self, pane: PaneId, notches: f32, tx: &mut Tx) {
        let steps = self.zoom_steps(notches);
        if steps != 0 {
            self.resize_icons(pane, tx, |s| s.step_icon_size(pane, steps));
        }
    }

    /// Visible panes (the active tab of each split panel).
    pub fn visible_panes(&self) -> Vec<PaneId> {
        self.workspace.visible_panes()
    }

    fn ensure_history(&mut self, pane: PaneId) {
        if self.histories.contains_key(&pane) {
            return;
        }
        if let Some(current) = self.pane(pane).map(|pane| pane.nav.current.clone()) {
            self.histories.insert(pane, History::new(current));
        }
    }

    /// Show the home page in `pane`: nothing is listed or watched, and whatever is still
    /// arriving from the folder it showed before belongs to an old generation.
    fn show_home(&mut self, pane: PaneId) {
        crate::usage::show(self, pane, None);
        let generation = self.generations.next();
        self.pane_generations.insert(pane, generation);
        self.pending_recent.remove(&pane);
        self.deferred_network_panes.remove(&pane);
        self.dirty_panes.remove(&pane);
        self.files.remove(&pane);
        if let Some(state) = self.pane_mut(pane) {
            state.dir.generation = generation;
            state.dir.state = ListingState::Complete;
            state.dir.stats = Default::default();
            state.dir.error = None;
        }
        if let Some(view) = self.shell.panes.iter_mut().find(|view| view.id == pane.0) {
            view.toolbar.search = SearchField::default();
        }
        self.send(Command::ReleasePane { pane });
        self.send(Command::RefreshVolumes);
        crate::views::shell::home::opened(self, pane);
        self.refresh_pane_content(pane);
    }

    /// Start one listing generation for \`pane\` and subscribe the watcher to it. On the
    /// home page there is no folder to list: the page is shown again instead.
    pub fn start_listing(&mut self, pane: PaneId, location: impl Into<Location>) {
        match location.into() {
            Location::Home => {
                self.show_home(pane);
            }
            Location::Archive { archive, inner } => {
                self.start_archive_listing(pane, archive, inner);
            }
            Location::Secret { root, inner } => {
                self.start_secret_listing(pane, root, inner);
            }
            Location::Folder(path) => {
                self.start_folder_listing(pane, path);
            }
        }
    }

    fn start_archive_listing(&mut self, pane: PaneId, archive: PathBuf, inner: PathBuf) {
        self.deferred_network_panes.remove(&pane);
        crate::usage::show(self, pane, None);
        let generation = self.begin_listing(pane, &archive.join(&inner));
        self.send(Command::ListArchive {
            pane,
            archive,
            inner,
            generation,
        });
        // The entries only exist inside the archive: there is no folder to watch.
        self.send(Command::WatchDir {
            pane,
            path: PathBuf::new(),
        });
        self.refresh_pane_content(pane);
    }

    fn start_secret_listing(&mut self, pane: PaneId, root: PathBuf, inner: PathBuf) {
        self.deferred_network_panes.remove(&pane);
        crate::usage::show(self, pane, None);
        let synthetic = root.join(&inner);
        let generation = self.begin_listing(pane, &synthetic);
        if self.secret_prompts.contains_key(&pane) {
            // Locked: the in-tab unlock screen replaces the listing;
            // there is no folder to watch and nothing to list yet.
            self.send(Command::WatchDir {
                pane,
                path: PathBuf::new(),
            });
            self.refresh_pane_content(pane);
            return;
        }
        self.send(Command::ListSecret {
            pane,
            root,
            inner,
            generation,
        });
        self.send(Command::WatchDir {
            pane,
            path: PathBuf::new(),
        });
        self.refresh_pane_content(pane);
    }

    /// Prepare `pane` for a new listing of `path`, which may be a folder inside an archive.
    fn begin_listing(&mut self, pane: PaneId, path: &Path) -> Generation {
        let generation = self.generations.next();
        self.pending_recent.remove(&pane);
        self.pane_generations.insert(pane, generation);
        self.dirty_panes.remove(&pane);

        // The file view follows the new directory: filter, selection and cursor from
        // the old listing must never leak into it. A re-listing of the same directory
        // (reload, watcher) keeps them, as the selection is path-keyed.
        let appearance = self.appearance();
        let show_hidden = self.show_hidden;
        let switched = self.files.get(&pane).and_then(FilesPane::location) != Some(path);
        let look = switched
            .then(|| crate::folder_views::enter(self, pane, path))
            .flatten();
        let buffered = self.pane(pane).is_some_and(|p| {
            // Grouped tiles jump between sections if we paint read_dir order, and a
            // folder with a saved view opens already sorted.
            matches!(p.view, ViewMode::Grid | ViewMode::Photos) || p.folder_view.applied.is_some()
        });
        let failed = self
            .pane(pane)
            .is_some_and(|pane| pane.dir.state == ListingState::Failed);
        let files = self.mount_files_pane(pane);
        files.set_appearance(appearance);
        if failed {
            files.files_mut().retry_thumbs();
        }
        if switched {
            files.change_directory(path.to_path_buf(), Vec::new());
            if let Some(look) = look {
                crate::folder_views::dress(files, look);
            }
            if buffered {
                files.begin_refresh(generation);
            } else {
                files.begin_stream(generation);
            }
            files.set_listing(ListingUi::Loading);
        } else {
            files.begin_refresh(generation);
        }
        if switched {
            self.folder_highlights.clear_hover();
            if let Some(view) = self.shell.panes.iter_mut().find(|view| view.id == pane.0) {
                // The filter belonged to the previous directory.
                view.toolbar.search = SearchField::default();
            }
        }

        if let Some(state) = self.pane_mut(pane) {
            state.dir.generation = generation;
            if switched || state.dir.state == ListingState::Failed {
                state.dir.state = ListingState::Loading;
                if switched {
                    state.dir.stats = Default::default();
                }
            }
            state.dir.error = None;
            state.dir.show_hidden = show_hidden;
        }
        generation
    }

    fn start_folder_listing(&mut self, pane: PaneId, path: PathBuf) {
        let deferred_network = self.deferred_network_panes.remove(&pane);
        crate::usage::show(self, pane, Some(&path));
        let generation = self.begin_listing(pane, &path);
        self.send(Command::ListDir {
            pane,
            path: path.clone(),
            generation,
        });
        // Network paths may block a watcher or its fallback scans indefinitely.
        // Listing was explicitly requested; do not start a background watcher.
        let network = deferred_network
            || self
                .network_runtime
                .owned_connections
                .values()
                .any(|mount| path.starts_with(mount))
            || self
                .startup_deferred_paths
                .iter()
                .any(|saved| path.starts_with(saved))
            || self
                .volumes
                .iter()
                .any(|volume| cajonera_core::mounts::network::contains_path(volume, &path));
        self.send(Command::WatchDir {
            pane,
            path: if network { PathBuf::new() } else { path },
        });
        self.refresh_pane_content(pane);
    }

    /// Navigate one pane, pushing history when \`record\` is set.
    pub fn open_path(&mut self, pane: PaneId, target: impl Into<Location>, record: bool) {
        self.bookmarks.active = false;
        self.tags.active_tag = None;
        crate::views::shell::trash::exit(self);
        let target = match (target.into(), &self.home) {
            (Location::Folder(path), Some(home)) => nav::expand_home(&path, home).into(),
            (target, _) => target,
        }
        .normalized();
        if target.is_secret() {
            self.touch_secret(pane);
        }
        self.cancel_results();
        self.ensure_history(pane);
        if record {
            let moved = self
                .histories
                .get_mut(&pane)
                .and_then(|history| history.navigate(&target, false));
            if moved.is_none() {
                if self.files.get_mut(&pane).is_some_and(FilesPane::exit_kind) {
                    self.sync_shell();
                    return;
                }
                // Same location: refresh without touching the history stacks.
                self.start_listing(pane, target);
                return;
            }
        }
        if let Some(history) = self.histories.get(&pane) {
            let navigation = history.navigation_state();
            if let Some(state) = self.pane_mut(pane) {
                state.nav = navigation;
            }
        }
        self.workspace.refresh_tab_title(pane);
        self.start_listing(pane, target);
        self.sync_shell();
        self.session_dirty = true;
    }

    /// Seed a freshly created pane from another still-listed pane showing the same
    /// folder. Runs before the old tab's panes are suspended so the new tab can
    /// render the sorted rows immediately instead of streaming then jumping.
    fn seed_fresh_pane(&mut self, pane: PaneId) -> bool {
        if self.files.contains_key(&pane) {
            return false;
        }
        let Some(target) = self.pane(pane) else {
            return false;
        };
        let Some(path) = target.nav.current.folder().map(Path::to_path_buf) else {
            return false;
        };
        let donor = self.files.iter().find_map(|(id, files)| {
            if *id == pane || !self.pane_generations.contains_key(id) {
                return None;
            }
            if files.location() != Some(path.as_path()) {
                return None;
            }
            let state = self.pane(*id)?;
            (state.dir.state == ListingState::Complete).then_some(*id)
        });
        let Some(donor) = donor else {
            return false;
        };
        let Some((sort, normal_sort, stats)) = self
            .pane(donor)
            .map(|state| (state.dir.sort, state.normal_view().1, state.dir.stats))
        else {
            return false;
        };
        let Some(look) = crate::folder_views::enter(self, pane, &path) else {
            return false;
        };
        let applied = crate::folder_views::applied(self, pane);
        if let Some(normal) = self
            .pane_mut(pane)
            .and_then(|state| state.folder_view.normal.as_mut())
        {
            normal.sort = normal_sort;
        }
        if applied && look.sort != sort {
            // The donor was sorted by hand: list the folder in its saved order instead.
            return false;
        }
        let appearance = self.appearance();
        let Some(source) = self.files.get(&donor) else {
            return false;
        };
        let mut seeded = FilesPane::new(appearance);
        seeded.offer_only(self.windows.offered());
        seeded.files_mut().density = self.file_density;
        crate::folder_views::dress(&mut seeded, look);
        seeded.set_mode(look.mode);
        if !seeded.seed_from(source) {
            return false;
        }
        self.files.insert(pane, seeded);
        if let Some(state) = self.pane_mut(pane) {
            state.dir.state = ListingState::Complete;
            state.dir.sort = sort;
            state.dir.stats = stats;
            state.dir.error = None;
        }
        true
    }

    /// List and watch the panes of the active tab; stop watching the others.
    pub fn activate_visible_panes(&mut self) {
        self.cancel_results();
        let visible = self.visible_panes();
        let leaving: Vec<_> = self
            .pane_generations
            .keys()
            .copied()
            .filter(|id| !visible.contains(id))
            .collect();
        // Seed new panes (new/duplicated tabs, splits) before the old tab is
        // suspended: the donor's listing and thumbs are still mounted right now.
        for pane in &visible {
            if !self.pane_generations.contains_key(pane) {
                self.seed_fresh_pane(*pane);
            }
        }
        for pane in leaving {
            crate::usage::hide(self, pane);
            self.send(Command::ReleasePane { pane });
            self.pane_generations.remove(&pane);
            self.pending_recent.remove(&pane);
            self.deferred_network_panes.remove(&pane);
            self.dirty_panes.remove(&pane);
            if let Some(files) = self.files.get_mut(&pane) {
                files.suspend();
            }
            self.folder_highlights.invalidate_pane(pane);
        }
        for pane in visible {
            if self.pane_generations.contains_key(&pane) {
                continue;
            }
            let Some(location) = self.pane(pane).map(|state| state.nav.current.clone()) else {
                continue;
            };
            self.ensure_history(pane);
            let deferred = location
                .folder()
                .filter(|path| {
                    self.startup != Startup::Ready && self.startup_deferred_paths.contains(*path)
                })
                .map(Path::to_path_buf);
            if let Some(path) = deferred {
                let generation = self.generations.next();
                self.pane_generations.insert(pane, generation);
                self.deferred_network_panes.insert(pane);
                let look = crate::folder_views::enter(self, pane, &path);
                let files = self.mount_files_pane(pane);
                files.change_directory(path, Vec::new());
                if let Some(look) = look {
                    crate::folder_views::dress(files, look);
                }
                if let Some(state) = self.pane_mut(pane) {
                    state.dir.state = ListingState::Failed;
                    state.dir.error = None;
                }
                self.refresh_pane_content(pane);
            } else {
                self.start_listing(pane, location);
            }
        }
    }

    /// Set the global hidden-files option.
    ///
    /// The core keeps it in an atomic that only affects new listings, so the flag is
    /// sent first and every visible pane is then re-listed (the mounted filter and
    /// selection survive: the path does not change).
    pub fn set_show_hidden(&mut self, show_hidden: bool) {
        self.show_hidden = show_hidden;
        self.send(Command::SetShowHidden { show_hidden });
        let panes: Vec<PaneId> = self.workspace.all_pane_ids();
        for pane in panes {
            if let Some(pane_state) = self.pane_mut(pane) {
                pane_state.dir.show_hidden = show_hidden;
            }
        }
        for pane in self.visible_panes() {
            if let Some(path) = self.pane(pane).map(|pane| pane.nav.current.clone()) {
                self.start_listing(pane, path);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
    }

    /// Flip the hidden-files option (toolbar/menu entry point).
    pub fn toggle_show_hidden(&mut self) {
        self.set_show_hidden(!self.show_hidden);
    }

    // ---- shell projection -----------------------------------------------------------

    /// Appearance for the current frame. ThemeMode::System follows the OS value the
    /// view last reported through [`Self::system_dark`].
    pub fn appearance(&self) -> crate::theme::Appearance {
        self.shell
            .overlays
            .preferences
            .as_ref()
            .and_then(|panel| panel.preview_theme())
            .unwrap_or(self.theme_mode)
            .resolve(self.system_dark.get())
    }

    /// Active custom color overrides (draft settings preview takes priority over saved config).
    pub fn active_theme_custom(&self) -> crate::theme::ThemeCustom {
        let appearance_cfg = self
            .shell
            .overlays
            .preferences
            .as_ref()
            .and_then(|panel| panel.preview_appearance())
            .or_else(|| self.config.as_ref().map(|file| &file.config().appearance));
        let Some(cfg) = appearance_cfg else {
            return crate::theme::ThemeCustom::default();
        };
        crate::theme::ThemeCustom {
            accent: cfg.active_accent().and_then(crate::theme::Color::parse_hex),
            background_tint: cfg
                .background_tint
                .as_deref()
                .and_then(crate::theme::Color::parse_hex),
            has_background_image: self.backdrop_pixels.is_some(),
            // An opaque window cannot show translucent fills: preview them on release.
            opacity: if self.opacity_dragging && !self.window_transparent {
                100
            } else {
                cfg.opacity
            },
        }
    }

    /// Whether the native window should be transparent. It stays opaque at 100%, and once
    /// transparent it stays so while Settings is open, so dragging the slider back and
    /// forth does not rebuild the native window (Windows and X11 recreate it).
    fn wants_window_transparency(&self) -> bool {
        self.active_theme_custom().translucent()
            || (self.window_transparent && self.shell.overlays.preferences.is_some())
    }

    /// Switches the main window between opaque and transparent when the setting asks for it.
    pub fn sync_window_transparency(&mut self) {
        self.opacity_dragging &= self.shell.overlays.preferences.is_some();
        if self.opacity_dragging {
            return;
        }
        let wanted = self.wants_window_transparency();
        if wanted == self.window_transparent {
            return;
        }
        if let Some(window) = &self.window {
            window.set_transparent(wanted);
            self.window_transparent = wanted;
        }
    }

    /// Puts Settings back in front of the main window. A rebuilt native window opens above
    /// every other one, which would leave Settings covered and out of reach.
    pub fn raise_settings(&self) {
        if self.shell.overlays.window.visible
            && let Some(settings) = &self.settings_window
            && !settings.raise()
        {
            // Raising without activating only exists on Windows and macOS.
            settings.focus();
        }
    }

    /// Desired background image path (from Settings draft preview or saved config).
    pub fn desired_backdrop_path(&self) -> Option<PathBuf> {
        let appearance_cfg = self
            .shell
            .overlays
            .preferences
            .as_ref()
            .and_then(|panel| panel.preview_appearance())
            .or_else(|| self.config.as_ref().map(|file| &file.config().appearance));
        appearance_cfg
            .and_then(|cfg| cfg.background_image.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }

    /// Starts or clears the background image decode job when the configured path changes,
    /// and collects finished decodes.
    pub fn poll_backdrop(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.backdrop_job.as_mut().and_then(|job| job.take()) {
            self.backdrop_job = None;
            if let Ok((path, decoded)) = result
                && self.backdrop_path.as_ref() == Some(&path)
            {
                self.backdrop_pixels = decoded.and_then(|(w, h, rgba)| {
                    if w > 0 && h > 0 && rgba.len() == (w as usize) * (h as usize) * 4 {
                        Some(rune::Pixels::from_rgba(w, h, rgba))
                    } else {
                        None
                    }
                });
                changed = true;
            }
        }
        let wanted = self.desired_backdrop_path();
        if wanted != self.backdrop_path {
            self.backdrop_path = wanted.clone();
            self.backdrop_job = None;
            match wanted {
                None => {
                    if self.backdrop_pixels.take().is_some() {
                        changed = true;
                    }
                }
                Some(path) => {
                    let source = path.clone();
                    if let Ok(job) =
                        rune::task::spawn_reply("load-backdrop", self.wake.clone(), move || {
                            let decoded = cajonera_core::thumb::render_backdrop(&source, 1920).ok();
                            (source, decoded)
                        })
                    {
                        self.backdrop_job = Some(job);
                    }
                }
            }
        }
        changed
    }

    fn project_group_tabs(
        &self,
        group: &PaneGroup,
        busy: &HashSet<TabId>,
        total_tabs: usize,
        insertion: Option<usize>,
    ) -> TabStripView {
        let mut tabs: Vec<TabView> = group
            .tabs
            .iter()
            .map(|tab| {
                let location = &tab.pane.nav.current;
                let home = location.is_home();
                TabView {
                    id: tab.id.0.to_string(),
                    title: if home {
                        t("home.title")
                    } else if let Some(label) = location
                        .folder()
                        .and_then(|path| self.network_label_for(path))
                    {
                        label
                    } else {
                        tab.title.clone()
                    },
                    home,
                    context: None,
                    tooltip: location.folder().map(|path| path.display().to_string()),
                    status: if busy.contains(&tab.id) {
                        TabStatus::Busy
                    } else {
                        TabStatus::None
                    },
                    closable: total_tabs > 1,
                }
            })
            .collect();
        crate::views::tabs::distinguish_folders(&mut tabs);
        TabStripView {
            group_id: group.id.0,
            tabs,
            active: group.active_tab,
            narrow: self.shell.narrow,
            insertion,
        }
    }

    fn sync_tabs(&mut self) {
        let busy: HashSet<TabId> = self.op_tabs.values().copied().collect();
        let total_tabs = self.workspace.total_tab_count();
        let active_group = self.workspace.active_group_id();
        let insertions: HashMap<u32, Option<usize>> = self
            .shell
            .panes
            .iter()
            .map(|pane| (pane.group_id, pane.tabs.insertion))
            .collect();
        let strips: Vec<(u32, TabStripView)> = self
            .workspace
            .groups()
            .into_iter()
            .map(|group| {
                let insertion = insertions.get(&group.id.0).copied().flatten().or_else(|| {
                    (self.shell.tabs.group_id == group.id.0)
                        .then_some(self.shell.tabs.insertion)
                        .flatten()
                });
                (
                    group.id.0,
                    self.project_group_tabs(group, &busy, total_tabs, insertion),
                )
            })
            .collect();
        for pane in &mut self.shell.panes {
            if let Some((_, strip)) = strips.iter().find(|(id, _)| *id == pane.group_id) {
                pane.tabs = strip.clone();
            }
        }
        if let Some(active) = active_group
            && let Some((_, strip)) = strips.into_iter().find(|(id, _)| *id == active.0)
        {
            self.shell.tabs = strip;
        } else {
            self.shell.tabs = TabStripView::default();
        }
    }

    pub fn sync_shell(&mut self) {
        let busy: HashSet<TabId> = self.op_tabs.values().copied().collect();
        let total_tabs = self.workspace.total_tab_count();
        let old: HashMap<u32, PaneView> = std::mem::take(&mut self.shell.panes)
            .into_iter()
            .map(|pane| (pane.id, pane))
            .collect();
        let old_insertions: HashMap<u32, Option<usize>> = old
            .values()
            .map(|pane| (pane.group_id, pane.tabs.insertion))
            .collect();
        let active_group = self.workspace.active_group_id();
        let groups = self.workspace.groups();
        let mut panes = Vec::with_capacity(groups.len());
        let mut active_tabs = None;
        for (index, group) in groups.iter().enumerate() {
            let Some(pane) = group.active_pane() else {
                continue;
            };
            let is_active = active_group == Some(group.id);
            let insertion = old_insertions
                .get(&group.id.0)
                .copied()
                .flatten()
                .or_else(|| {
                    (self.shell.tabs.group_id == group.id.0)
                        .then_some(self.shell.tabs.insertion)
                        .flatten()
                });
            let tabs = self.project_group_tabs(group, &busy, total_tabs, insertion);
            if is_active {
                active_tabs = Some(tabs.clone());
            }
            let mut view = self.project_pane(pane, index, is_active, old.get(&pane.id.0));
            view.group_id = group.id.0;
            view.tabs = tabs;
            panes.push(view);
        }
        self.shell.panes = panes;
        self.shell.tabs = active_tabs.unwrap_or_default();
        self.shell.sidebar.width = self.shell.sidebar.resolved_width();
        let trash_open = self.trash.open;
        if self.bookmarks.active {
            self.shell.sidebar.active = Some(self.bookmarks.active_sidebar_row_id());
        } else if let Some(tag_row) = self.tags.active_sidebar_row_id() {
            self.shell.sidebar.active = Some(tag_row);
        } else if trash_open {
            self.shell.sidebar.active = Some("trash".into());
        } else {
            self.shell.sidebar.active = self.active_folder_row();
        }
        self.shell.status.read_only =
            self.active_archive().is_some() || self.active_secret().is_some();
    }

    fn project_pane(
        &self,
        pane: &PaneState,
        index: usize,
        active: bool,
        old: Option<&PaneView>,
    ) -> PaneView {
        let history = self.histories.get(&pane.id);
        let editing = old.and_then(|view| view.toolbar.path.editing.clone());
        let overflow_open = old.map(|view| view.toolbar.overflow_open).unwrap_or(false);
        let crumb_overflow = old
            .map(|view| view.toolbar.path.overflow_open)
            .unwrap_or(false);
        let search = old
            .map(|view| view.toolbar.search.clone())
            .unwrap_or_default();
        let has_rows = self
            .files
            .get(&pane.id)
            .is_some_and(|files| !files.entries().is_empty());
        let group_by_kind = self
            .files
            .get(&pane.id)
            .is_some_and(FilesPane::group_by_kind);
        let virtual_kind = self
            .files
            .get(&pane.id)
            .and_then(FilesPane::drilled_kind)
            .map(crate::views::files::FileKind::label);
        let mut crumb_segments = match &pane.nav.current {
            Location::Home => Vec::new(),
            Location::Folder(path) => segments(path, self.home.as_deref()),
            Location::Archive { archive, inner } => {
                archive_segments(archive, inner, self.home.as_deref())
            }
            Location::Secret { root, inner } => secret_segments(root, inner, self.home.as_deref()),
        };
        for seg in &mut crumb_segments {
            if let Some(label) = self.network_label_for(Path::new(&seg.path)) {
                seg.label = label;
            }
        }
        if virtual_kind.is_some()
            && let Some(last) = crumb_segments.last_mut()
        {
            last.current = false;
        }
        PaneView {
            id: pane.id.0,
            group_id: 0,
            active,
            tabs: TabStripView::default(),
            toolbar: ToolbarView {
                pane_id: pane.id.0,
                first_pane: index == 0,
                active,
                sidebar_collapsed: self.shell.sidebar.collapsed,
                back: virtual_kind.is_some() || history.is_some_and(History::can_back),
                forward: history.is_some_and(History::can_forward),
                up: virtual_kind.is_some() || pane.nav.current.parent_location().is_some(),
                path: BreadcrumbsView {
                    segments: crumb_segments,
                    home_page: pane.nav.current.is_home(),
                    overflow_open: crumb_overflow,
                    editing,
                    virtual_kind,
                    active_pane: active,
                    ..BreadcrumbsView::default()
                },
                search,
                view: toolbar_view(shown_view(pane)),
                group_by_kind,
                narrow: self.shell.narrow,
                overflow_open,
                // The layout renders every visible pane side by side, so the
                // split command is offered whenever the window is not narrow.
                show_split: !self.shell.narrow,
                split_active: self.visible_panes().len() >= 2,
                layouts_open: self.shell.overlays.layouts_open,
                default_layout_action: self.default_layout_action,
                show_hidden: self.show_hidden,
            },
            content: PaneContent {
                state: content_state(&pane.dir.state, has_rows),
                error: pane
                    .dir
                    .error
                    .as_ref()
                    .map(crate::views::files::empty::listing_error),
            },
        }
    }

    /// Entries of one pane in display order.
    pub fn refresh_pane_content(&mut self, pane: PaneId) {
        let Some(state) = self.pane(pane) else { return };
        let items = self
            .files
            .get(&pane)
            .map_or(0, |files| files.entries().len());
        let error = if self.deferred_network_panes.contains(&pane) {
            Some(crate::i18n::t("nav.network.deferred"))
        } else {
            state
                .dir
                .error
                .as_ref()
                .map(crate::views::files::empty::listing_error)
        };
        let away = state
            .nav
            .current
            .folder()
            .and_then(|folder| self.device_awaited(folder));
        let listing = match state.dir.state {
            ListingState::Loading => ListingUi::Loading,
            ListingState::Streaming | ListingState::Complete => ListingUi::Ready,
            ListingState::Failed if away.is_some() => ListingUi::Away {
                device: away.unwrap_or_default().to_owned(),
            },
            ListingState::Failed => ListingUi::Failed {
                path: state
                    .nav
                    .current
                    .folder()
                    .map(Path::to_path_buf)
                    .unwrap_or_default(),
                reason: error.clone().unwrap_or_default(),
            },
        };
        let mode = shown_view(state);
        let sort = state.dir.sort;
        let content = PaneContent {
            state: content_state(&state.dir.state, items > 0),
            error,
        };
        if let Some(view) = self.shell.panes.iter_mut().find(|view| view.id == pane.0) {
            view.content = content;
        }
        let focused = self.active_pane_id() == Some(pane);
        let appearance = self.appearance();
        if let Some(files) = self.files.get_mut(&pane) {
            files.set_appearance(appearance);
            files.set_mode(mode);
            files.set_sort(sort);
            files.set_listing(listing);
            files.set_focused(focused);
        }
        if focused {
            self.shell.status.items = items as u64;
        }
    }

    /// The disconnected disk or share that holds `path`, when an operation waits for it.
    fn device_awaited(&self, path: &Path) -> Option<&str> {
        self.waiting_ops
            .values()
            .filter_map(|op| op.waiting.as_ref())
            .find(|waiting| cajonera_core::mounts::volume_holds(&waiting.root, path))
            .map(|waiting| waiting.device.as_str())
    }

    /// The visible panes that show a folder of the volume mounted at `root`.
    fn panes_on(&self, root: &Path) -> Vec<PaneId> {
        let mut panes = self.visible_panes();
        panes.retain(|pane| {
            self.pane(*pane)
                .and_then(|pane| pane.nav.current.folder())
                .is_some_and(|folder| cajonera_core::mounts::volume_holds(root, folder))
        });
        panes
    }

    /// An operation began to wait for the volume at `root`: a pane that already failed to
    /// read it says so instead of showing an error.
    pub(crate) fn device_left(&mut self, root: &Path) {
        for pane in self.panes_on(root) {
            self.refresh_pane_content(pane);
        }
    }

    /// Nothing waits for the volume at `root` any more: list again the panes that could not
    /// read it, and ask again for the thumbnails it did not deliver.
    pub(crate) fn device_answered(&mut self, root: &Path) {
        for pane in self.panes_on(root) {
            if self
                .pane(pane)
                .is_some_and(|pane| pane.dir.state == ListingState::Failed)
            {
                self.dirty_panes.insert(pane);
            }
            if let Some(files) = self.files.get_mut(&pane) {
                files.files_mut().retry_thumbs();
            }
        }
    }

    pub fn set_status(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.status = message.clone();
        self.shell.status.message = Some(message);
    }

    /// Queue one toast, keeping the lists bounded.
    pub fn push_toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        let message = message.into();
        self.status = message.clone();
        self.toasts.push(message.clone());
        if self.toasts.len() > 32 {
            self.toasts.drain(..self.toasts.len() - 32);
        }
        self.shell
            .overlays
            .toasts
            .push(ToastView::new(level, message));
        let overflow = self.shell.overlays.toasts.len().saturating_sub(3);
        if overflow > 0 {
            self.shell.overlays.toasts.drain(..overflow);
        }
    }

    /// Close one visible toast before its time.
    pub fn dismiss_toast(&mut self, index: usize) {
        let toasts = &mut self.shell.overlays.toasts;
        if index < toasts.len() {
            toasts.remove(index);
        }
    }

    // ---- search ---------------------------------------------------------------------

    /// Start a recursive search from the active pane. The previous one is cancelled by
    /// the core (latest wins).
    pub fn start_search(&mut self, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            self.clear_search();
            return;
        }
        // The home page has no folder to search in. Inside a decrypted
        // Secret Folder the search runs over original names in the
        // vault (synthetic root), never over ciphertext on disk.
        let secret_root = self.active_secret().map(|(root, _)| root.to_path_buf());
        let Some(root) = secret_root
            .as_ref()
            .map(|root| {
                self.active_secret()
                    .map(|(_, inner)| root.join(inner))
                    .unwrap_or_else(|| root.clone())
            })
            .or_else(|| self.active_folder().map(Path::to_path_buf))
        else {
            return;
        };
        self.next_search = self.next_search.saturating_add(1);
        let id = SearchId(self.next_search);
        let generation = self.generations.next();
        self.search = Some(SearchUi::new(id, generation, text.clone(), root.clone()));
        if let Some(view) = self.shell.active_pane_mut() {
            view.toolbar.search.state = SearchState::Searching;
            if view.toolbar.search.query.text.trim() != text {
                view.toolbar.search.query = rune::TextEdit::new(text.clone());
            }
        }
        if let (Some(vault_root), Some(pane)) = (secret_root, self.active_pane_id()) {
            self.send(Command::SecretSearch {
                id,
                pane,
                root: vault_root,
                query: text,
                generation,
            });
        } else {
            self.send(Command::Search {
                id,
                root,
                query: SearchQuery {
                    text,
                    smart_case: true,
                    respect_gitignore: false,
                    max_results: 10_000,
                },
                generation,
            });
        }
    }

    /// Append one search batch, bounded, and rebuild categorized rows.
    pub fn push_search_hits(
        &mut self,
        id: SearchId,
        generation: Generation,
        hits: Vec<cajonera_core::SearchHit>,
    ) {
        let active_pane = self.active_pane_id();
        let files = active_pane.and_then(|pane| self.files.get(&pane));
        let Some(search) = &mut self.search else {
            return;
        };
        if search.id != id || search.generation != generation {
            return;
        }
        let start = search.hits.len();
        let incoming = hits
            .into_iter()
            .take(SEARCH_HIT_LIMIT.saturating_sub(search.total_hits()));
        if let Some(spec) = files.map(|f| f.filters()).filter(|spec| !spec.is_empty()) {
            let all = search
                .all_hits
                .get_or_insert_with(|| std::mem::take(&mut search.hits));
            for hit in incoming {
                if spec.matches(&crate::views::shell::hit_entry(&hit)) {
                    search.hits.push(hit.clone());
                }
                all.push(hit);
            }
        } else {
            search.hits.extend(incoming);
        }
        if !search.has_nested_hits {
            search.has_nested_hits = search.hits[start..].iter().any(|hit| {
                hit.path
                    .parent()
                    .is_some_and(|parent| parent != search.root)
            });
        }
        if search.hits.len() != start {
            search.rebuild_rows(|hit| {
                files
                    .filter(|f| f.location() == hit.path.parent())
                    .and_then(|f| f.entries().iter().find(|e| e.path() == hit.path))
                    .and_then(|e| e.mime.as_ref())
                    .map(|m| m.mime.as_str())
            });
        }
        self.shell.status.search_results = Some(search.hits.len() as u64);
    }

    pub fn finish_search(&mut self, id: SearchId, generation: Generation, outcome: SearchOutcome) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.id != id || search.generation != generation {
            return;
        }
        search.done = true;
        search.outcome = Some(outcome.clone());
        let message = match &outcome {
            SearchOutcome::Completed { errors, capped } => format!(
                "{} results{}{}",
                search.hits.len(),
                if *capped { " (capped)" } else { "" },
                if *errors > 0 {
                    format!(", {errors} folders skipped")
                } else {
                    String::new()
                }
            ),
            SearchOutcome::Cancelled => "search cancelled".to_owned(),
            SearchOutcome::Failed(error) => format!("search failed: {error}"),
        };
        self.set_status(message);
        if let Some(view) = self.shell.active_pane_mut() {
            view.toolbar.search.state = SearchState::Idle;
        }
    }

    /// Matches of the running (or last) search, bounded by [`SEARCH_HIT_LIMIT`].
    /// Views render this list and open one result with [`Self::open_search_hit`].
    pub fn search_hits(&self) -> &[cajonera_core::SearchHit] {
        self.search
            .as_ref()
            .map(|search| search.hits.as_slice())
            .unwrap_or(&[])
    }

    /// Categorized rows (section headers + ranked hits) for the active search.
    pub fn search_rows(&self) -> &[crate::search_results::SearchRow] {
        self.search
            .as_ref()
            .map(|search| search.rows.as_slice())
            .unwrap_or(&[])
    }

    /// Query of the running (or last) search.
    pub fn search_query(&self) -> Option<&str> {
        self.search.as_ref().map(|search| search.query.as_str())
    }

    /// Whether the running search already finished (its hits are final).
    pub fn search_done(&self) -> bool {
        self.search.as_ref().is_some_and(|search| search.done)
    }

    /// Open one search result in the active pane: folders navigate in place, files
    /// open with their default application. Returns whether the index existed.
    pub fn open_search_hit(&mut self, index: usize) -> bool {
        let Some(hit) = self
            .search
            .as_ref()
            .and_then(|search| search.hits.get(index))
            .cloned()
        else {
            return false;
        };
        if hit.kind == cajonera_core::EntryKind::Dir {
            // Opening a result folder leaves search mode (header and filter)
            // instead of carrying the query into the new folder.
            self.clear_search();
            if let Some(pane) = self.active_pane_id() {
                let secret_target = self
                    .pane(pane)
                    .and_then(|p| p.nav.current.secret())
                    .and_then(|(root, _)| {
                        hit.path
                            .strip_prefix(root)
                            .ok()
                            .map(|rel| Location::in_secret(root, rel))
                    });
                match secret_target {
                    Some(target) => self.open_path(pane, target, true),
                    None => self.open_path(pane, hit.path, true),
                }
            }
        } else if let Some(pane) = self.active_pane_id() {
            if self.place_of(pane, &hit.path, false).is_some() {
                self.clear_search();
            }
            self.open_item(pane, &hit.path, false);
        }
        true
    }

    /// Navigate the active pane to the hit's parent folder (or the folder itself
    /// for directories) and select the hit. Returns whether the index existed.
    pub fn reveal_search_hit(&mut self, index: usize) -> bool {
        let Some(hit) = self
            .search
            .as_ref()
            .and_then(|search| search.hits.get(index))
            .cloned()
        else {
            return false;
        };
        let target_dir = if hit.kind == cajonera_core::EntryKind::Dir {
            hit.path.clone()
        } else {
            hit.path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| hit.path.clone())
        };
        self.clear_search();
        if let Some(pane) = self.active_pane_id() {
            self.open_path(pane, target_dir, true);
            if hit.kind != cajonera_core::EntryKind::Dir
                && let Some(files) = self.files.get_mut(&pane)
            {
                files.files_mut().selection.select_only(&hit.path);
            }
        }
        true
    }

    /// Open one search result in a new tab: folders open directly, files open
    /// their parent folder and select the file. Returns whether the index existed.
    pub fn open_search_hit_in_new_tab(&mut self, index: usize) -> bool {
        let Some(hit) = self
            .search
            .as_ref()
            .and_then(|search| search.hits.get(index))
            .cloned()
        else {
            return false;
        };
        let target_dir = if hit.kind == cajonera_core::EntryKind::Dir {
            hit.path.clone()
        } else {
            hit.path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| hit.path.clone())
        };
        self.clear_search();
        let view = self.default_view();
        self.exit_virtual_views();
        self.workspace.open_tab(&target_dir, view);
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
        if hit.kind != cajonera_core::EntryKind::Dir
            && let Some(pane) = self.active_pane_id()
            && let Some(files) = self.files.get_mut(&pane)
        {
            files.files_mut().selection.select_only(&hit.path);
        }
        true
    }

    // ---- thumbnails -----------------------------------------------------------------

    // ---- operations -----------------------------------------------------------------

    /// One authoritative sort path: the pane model, the mounted view and the core all
    /// agree, and the session is marked dirty so the order survives a restart.
    pub fn request_sort(&mut self, pane: PaneId, sort: SortSpec) {
        if let Some(pane_state) = self.pane_mut(pane) {
            pane_state.dir.sort = sort;
        }
        if let Some(files) = self.files.get_mut(&pane) {
            files.set_sort(sort);
        }
        self.mark_session_dirty();
        if self
            .pane(pane)
            .is_some_and(|p| p.dir.state == ListingState::Complete)
            && let Some(generation) = self.pane_generations.get(&pane).copied()
        {
            self.send(Command::SortDir {
                pane,
                generation,
                sort,
            });
        }
        if sort.by == SortBy::Size {
            self.apply_folder_size_sort(pane);
        }
    }

    /// Re-order directory entries in a pane sorted by `SortBy::Size` using any
    /// calculated totals cached in `self.folder_sizes`.
    ///
    /// Returns `true` when the displayed order changed.
    pub fn apply_folder_size_sort(&mut self, pane: PaneId) -> bool {
        let Some(sort) = self.files.get(&pane).map(|files| files.sort()) else {
            return false;
        };
        if sort.by != SortBy::Size {
            return false;
        }
        let sizes = &self.folder_sizes;
        let Some(files) = self.files.get_mut(&pane) else {
            return false;
        };
        let entries = files.entries();
        if entries.len() < 2 {
            return false;
        }
        let mut dir_indices: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.kind.is_dir().then_some(i))
            .collect();
        if dir_indices.len() < 2 {
            return false;
        }
        let has_any = dir_indices
            .iter()
            .any(|&i| sizes.sort_bytes(&entries[i].path()).is_some());
        if !has_any {
            return false;
        }
        let mut order: Vec<cajonera_core::EntryId> = entries.iter().map(|e| e.id).collect();
        let mut sorted_dirs = dir_indices.clone();
        sorted_dirs.sort_by(|&a, &b| {
            let sa = sizes.sort_bytes(&entries[a].path());
            let sb = sizes.sort_bytes(&entries[b].path());
            let by_size = match (sa, sb) {
                (Some(a_b), Some(b_b)) => {
                    if sort.reverse {
                        b_b.cmp(&a_b)
                    } else {
                        a_b.cmp(&b_b)
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            by_size.then_with(|| {
                let na = entries[a].name().to_string_lossy().to_lowercase();
                let nb = entries[b].name().to_string_lossy().to_lowercase();
                na.cmp(&nb)
            })
        });
        if dir_indices == sorted_dirs {
            return false;
        }
        for (slot, src) in dir_indices.drain(..).zip(sorted_dirs) {
            order[slot] = entries[src].id;
        }
        files.apply_order(&order)
    }

    /// Seed the operation counter with the first id the new process may use
    /// (`JournalRecovery::next_op_id`), so ids never repeat across launches.
    pub fn seed_operation_ids(&mut self, next_op_id: u64) {
        self.windows.seed_operations(next_op_id);
        self.next_op = self.next_op.max(next_op_id);
    }

    /// Journal files use operation IDs as names across all explorer windows.
    pub(crate) fn allocate_operation(&mut self) -> u64 {
        let id = self.windows.allocate_operation(self.next_op);
        self.next_op = id.saturating_add(1);
        id
    }

    /// Project the running operations onto every tab strip's busy marks.
    fn refresh_tab_status(&mut self) {
        let busy: Vec<TabId> = self.op_tabs.values().copied().collect();
        let apply = |tabs: &mut [TabView]| {
            for view in tabs {
                let Ok(id) = view.id.parse::<u32>() else {
                    continue;
                };
                let id = TabId(id);
                view.status = if busy.contains(&id) {
                    TabStatus::Busy
                } else {
                    TabStatus::None
                };
            }
        };
        apply(&mut self.shell.tabs.tabs);
        for pane in &mut self.shell.panes {
            apply(&mut pane.tabs.tabs);
        }
    }

    /// Run one filesystem operation in the core with its normal progress and
    /// completion feedback.
    pub fn run_op(&mut self, request: FsOpRequest) -> Option<u64> {
        self.run_op_inner(request, false)
    }

    /// Run a throw-to-trash operation without status bar progress, task count,
    /// tab busy mark or completion/cancellation toast.
    pub fn run_quiet_op(&mut self, request: FsOpRequest) -> Option<u64> {
        self.run_op_inner(request, true)
    }

    pub(crate) fn track_operation(&mut self, id: u64, kind: OpKind) {
        self.ops.insert(id, kind);
        self.windows.set_busy(true);
    }

    fn run_op_inner(&mut self, mut request: FsOpRequest, quiet: bool) -> Option<u64> {
        if matches!(
            request.kind,
            OpKind::Copy | OpKind::Move | OpKind::Duplicate
        ) {
            request.options.verify_after_copy |= self.verify_after_copy;
        }
        let id = self.allocate_operation();
        self.track_operation(id, request.kind);
        if request.sources.len() > 1 {
            self.op_multi.insert(id);
        }
        if quiet {
            self.quiet_ops.insert(id);
        } else if let Some(tab) = self.workspace.active_tab().map(|tab| tab.id) {
            self.op_tabs.insert(id, tab);
            self.refresh_tab_status();
        }
        // Suppress the watcher events this operation causes: its progress events
        // already tell the UI what changed. Registered before the op starts.
        if matches!(
            request.kind,
            OpKind::Move | OpKind::Rename | OpKind::RestoreTrash
        ) {
            for source in request.sources.iter().take(65) {
                self.folder_sizes.changed(source);
            }
            if request.sources.len() > 65 {
                self.folder_sizes.invalidate();
            }
        }
        let roots = op_roots(&request);
        if !roots.is_empty() {
            self.op_roots.insert(id, roots.clone());
            self.send(Command::RegisterOpRoots {
                id: cajonera_core::OpId(id),
                roots,
            });
        }
        self.op_requests.insert(id, request.clone());
        if !self.send(Command::FsOp {
            id: cajonera_core::OpId(id),
            request,
        }) {
            // The core is gone (shutdown or a failed start): do not leave the
            // operation looking alive forever.
            if !quiet {
                self.push_toast(ToastLevel::Error, t("ops.error.unknown"));
            }
            self.op_requests.remove(&id);
            self.op_roots.remove(&id);
            self.finish_op(id);
            return None;
        }
        Some(id)
    }

    /// Retry only the permission-denied items of an operation via `pkexec` on Linux.
    pub fn run_admin_op(
        &mut self,
        label: String,
        request: cajonera_core::fsops::admin::AdminRequest,
    ) -> Option<u64> {
        let id = self.allocate_operation();
        let roots = request.affected_roots();
        if !roots.is_empty() {
            self.op_roots.insert(id, roots.clone());
            self.send(Command::RegisterOpRoots {
                id: cajonera_core::OpId(id),
                roots,
            });
        }
        self.admin_ops.insert(id, label);
        self.refresh_busy();
        if !self.send(Command::AdminFsOp {
            id: cajonera_core::OpId(id),
            request,
        }) {
            self.finish_admin_op(id);
            self.op_roots.remove(&id);
            self.push_toast(ToastLevel::Error, t("ops.error.unknown"));
            return None;
        }
        Some(id)
    }

    /// Keep this window open and the app from restarting while an operation runs.
    fn refresh_busy(&self) {
        self.windows
            .set_busy(!self.ops.is_empty() || !self.admin_ops.is_empty());
    }

    /// Forget one finished administrator retry. Returns its label.
    pub fn finish_admin_op(&mut self, id: u64) -> Option<String> {
        let label = self.admin_ops.remove(&id);
        self.refresh_busy();
        label
    }

    /// Forget one finished operation and refresh the tab busy marks.
    pub fn finish_op(&mut self, id: u64) {
        self.ops.remove(&id);
        let waiting = self.waiting_ops.remove(&id).and_then(|op| op.waiting);
        self.shell.status.waiting_tasks = self.waiting_ops.len() as u32;
        if let Some(waiting) = waiting {
            self.device_answered(&waiting.root);
        }
        self.op_requests.remove(&id);
        self.refresh_busy();
        self.op_multi.remove(&id);
        self.quiet_ops.remove(&id);
        self.op_tabs.remove(&id);
        self.refresh_tab_status();
    }

    /// Whether an operation is a silent throw-to-trash operation.
    pub fn is_quiet_op(&self, id: u64) -> bool {
        self.quiet_ops.contains(&id)
    }

    /// Running operations that should be represented in the task count.
    pub fn visible_tasks(&self) -> u32 {
        self.ops
            .keys()
            .filter(|id| !self.quiet_ops.contains(id))
            .count() as u32
    }

    /// Selected paths of the active pane, in listing order.
    pub fn selection_in_order(&self) -> Vec<PathBuf> {
        match self.files_pane() {
            Some(files) => files.files().selection.selected_in_order(files.entries()),
            None => Vec::new(),
        }
    }

    /// Copy the active pane's selection into the clipboard. Returns the item count.
    pub fn selected_entry(&self) -> Option<&FileEntry> {
        let files = self.files_pane()?;
        let i = files.summary().single?;
        files.entries().get(i)
    }

    pub fn copy_selection(&mut self) -> usize {
        let sources = self.selection_in_order();
        if sources.is_empty() {
            return 0;
        }
        self.clear_clipboard();
        self.clipboard = ClipboardState {
            sources,
            cut: false,
        };
        self.shell.status.clipboard = self.clipboard.len() as u32;
        self.clipboard.len()
    }

    /// Cut the active pane's selection into the clipboard. Returns the item count.
    pub fn cut_selection(&mut self) -> usize {
        let sources = self.selection_in_order();
        if sources.is_empty() {
            return 0;
        }
        self.clear_clipboard();
        if let Some(files) = self
            .active_pane_id()
            .and_then(|pane| self.files.get_mut(&pane))
        {
            files
                .files_mut()
                .selection
                .mark_cut(sources.iter().cloned());
        }
        self.clipboard = ClipboardState { sources, cut: true };
        self.shell.status.clipboard = self.clipboard.len() as u32;
        self.clipboard.len()
    }

    /// Empty the clipboard and drop the cut marks.
    pub fn clear_clipboard(&mut self) {
        if let Some(owner) = self.clipboard_owner.take() {
            self.windows.end_cut(&owner);
        }
        self.clipboard_revision = self.clipboard_revision.wrapping_add(1);
        self.clipboard.clear();
        self.shell.status.clipboard = 0;
        for files in self.files.values_mut() {
            files.files_mut().selection.clear_cut();
        }
    }

    /// Whether this window still owns its last published clipboard offer.
    pub fn owns_clipboard(&self) -> bool {
        self.clipboard_owner
            .as_ref()
            .is_some_and(|o| o.load(std::sync::atomic::Ordering::Acquire))
    }

    /// Take the files read from the system clipboard. They are moved only when a window of
    /// this app cut them and still owns the offer; anything else is a copy.
    pub fn accept_files(&mut self, files: &[PathBuf]) {
        if self.owns_clipboard() && self.clipboard.published_as(files) {
            return;
        }
        self.clear_clipboard();
        if let Some((sources, owner)) = self.windows.offered_cut(files) {
            self.shell.status.clipboard = sources.len() as u32;
            self.clipboard = ClipboardState { sources, cut: true };
            self.clipboard_owner = Some(owner);
            return;
        }
        if files
            .iter()
            .all(|p| p.is_absolute() && p.file_name().is_some())
        {
            self.clipboard.sources = files.to_vec();
            self.shell.status.clipboard = files.len() as u32;
        }
    }

    /// Paste the clipboard into the active pane. A copy keeps the clipboard; a cut is
    /// consumed when the move starts.
    pub fn paste(&mut self) -> Option<u64> {
        if self.clipboard.is_empty() {
            self.set_status(t("ops.nothing_to_paste"));
            return None;
        }
        let directory = self.current_folder_for_op()?;
        let request = paste_request(&self.clipboard, directory)?;
        let cut = self.clipboard.cut;
        let id = self.run_op(request)?;
        if cut {
            self.clear_clipboard();
        }
        Some(id)
    }

    /// Save PNG bytes read from the clipboard into the active pane's folder.
    ///
    /// The clipboard worker already encoded them. Writing runs on the operations worker and
    /// records an undoable `CreateFile` step.
    pub fn paste_image(&mut self, png: Vec<u8>) -> Option<u64> {
        if png.is_empty() {
            self.set_status(t("ops.nothing_to_paste"));
            return None;
        }
        let directory = self.current_folder_for_op()?;
        let stem = jiff::ZonedDateTime::now()
            .strftime("clipboard-%Y%m%d-%H%M%S")
            .to_string();
        let id = self.allocate_operation();
        self.track_operation(id, OpKind::CreateFile);
        if let Some(tab) = self.workspace.active_tab().map(|tab| tab.id) {
            self.op_tabs.insert(id, tab);
            self.refresh_tab_status();
        }
        let roots = vec![directory.clone()];
        self.op_roots.insert(id, roots.clone());
        self.send(Command::RegisterOpRoots {
            id: cajonera_core::OpId(id),
            roots,
        });
        if !self.send(Command::SaveClipboardImage {
            id: cajonera_core::OpId(id),
            directory,
            stem,
            png,
        }) {
            self.push_toast(ToastLevel::Error, t("ops.error.unknown"));
            self.op_roots.remove(&id);
            self.finish_op(id);
            return None;
        }
        Some(id)
    }

    /// Move the active pane's selection to the trash.
    pub fn trash_selection(&mut self) -> Option<u64> {
        self.selection_op(OpKind::Trash)
    }

    /// Start the "Throw to Trash" desktop overlay for the active pane's selection.
    /// Nothing is moved until the overlay reports a scored throw.
    pub fn begin_throw_to_trash(&mut self, press: Option<[f32; 2]>, rect: Option<[f32; 4]>) {
        if self.throw.pending.is_some() {
            return;
        }
        let sources = self.selection_in_order();
        if sources.is_empty() {
            return;
        }
        let Some(pane_id) = self.active_pane_id() else {
            return;
        };
        let Some(directory) = self.active_folder().map(Path::to_path_buf) else {
            return;
        };
        let overlay = match self.throw.overlay.clone() {
            Some(overlay) => overlay,
            None => {
                let Some(app) = self.throw.app.clone() else {
                    self.push_toast(ToastLevel::Warning, t("throw.unavailable"));
                    return;
                };
                let overlay = crate::throw::create(&app);
                self.throw.overlay = Some(overlay.clone());
                overlay
            }
        };
        if overlay.availability() == rune::Availability::Unavailable {
            self.push_toast(ToastLevel::Warning, t("throw.unavailable"));
            return;
        }
        let appearance = self.appearance();
        let launch = rect.map(|[x, y, w, h]| crate::throw::Launch {
            center: [x + w / 2., y + h / 2.],
            press,
            size: w.min(h),
        });
        let source_path = self
            .throw
            .source
            .clone()
            .or_else(|| sources.first().cloned());
        let kind = self.throw_selection_kind(&sources);
        let (icon_rgba, is_dir) = source_path
            .as_deref()
            .map(|path| self.throw_source_icon(path, launch.map_or(64.0, |l| l.size)))
            .unwrap_or((None, false));
        let sheet = crate::throw::Sheet::new(icon_rgba, is_dir, kind);
        let ball_art = crate::throw::ball_artwork(kind);
        self.throw.fold = 0.;
        self.throw.sheet_image = Some(sheet.image().clone());
        self.throw.ball_art = Some(ball_art.clone());
        self.throw.pending = Some(crate::throw::PendingThrow { sources, directory });
        if let Some(files) = self.files.get_mut(&pane_id) {
            files.clear_omitted();
        }
        overlay.update(move |game, _| game.begin(appearance, launch, kind, Some(sheet), ball_art));
        overlay.show();
        overlay.request_keys();
    }

    fn throw_selection_kind(&self, sources: &[PathBuf]) -> crate::throw::PaperKind {
        use crate::throw::PaperKind;
        let entries = self.files_pane().map(|f| f.entries());
        if let [single] = sources {
            let is_dir = entries
                .and_then(|list| list.iter().find(|e| e.path() == *single))
                .map_or_else(|| single.is_dir(), |e| e.kind.is_dir());
            return if is_dir {
                PaperKind::Folder
            } else {
                PaperKind::from_path(single)
            };
        }
        let dirs: Option<HashSet<PathBuf>> = entries.map(|list| {
            list.iter()
                .filter(|e| e.kind.is_dir())
                .map(FileEntry::path)
                .collect()
        });
        PaperKind::of_selection(sources.iter().map(|path| {
            let is_dir = match &dirs {
                Some(set) => set.contains(path.as_path()),
                None => path.is_dir(),
            };
            if is_dir {
                PaperKind::Folder
            } else {
                PaperKind::from_path(path)
            }
        }))
    }

    fn throw_source_icon(&self, path: &Path, size: f32) -> (Option<(u32, u32, Vec<u8>)>, bool) {
        let Some(files) = self.files_pane() else {
            return (None, path.is_dir());
        };
        let Some(entry) = files.entries().iter().find(|e| e.path() == path) else {
            return (None, path.is_dir());
        };
        if entry.kind.is_dir() {
            let custom = self
                .folder_icons
                .get(&entry.path())
                .and_then(Pixels::to_rgba);
            if custom.is_some() {
                return (custom, true);
            }
            let accent = self.appearance().palette().accent;
            let hex = format!("#{:02x}{:02x}{:02x}", accent.r, accent.g, accent.b);
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="#7964D4" d="M.8 3.6Q.8 2 2.4 2h3q.7 0 1.2.5l.8.8q.4.4 1 .4h4.4q1.6 0 1.6 1.6v6.8H.8Z"/><rect x="2" y="4.65" width="11.4" height="6" rx=".7" fill="#F0F1FB"/><path fill="{hex}" d="M.65 7.6q0-1.3 1.3-1.3h5.3q.6 0 1-.4l.5-.5q.4-.4 1-.4h4.3q1.3 0 1.3 1.3v6q0 1.7-1.7 1.7H2.35q-1.7 0-1.7-1.7Z"/><rect x="6" y="8.1" width="4" height=".85" rx=".425" fill="#211740" fill-opacity=".52"/></svg>"##
            );
            return (rune::image::svg_rgba(svg.as_bytes(), 256).ok(), true);
        }
        let in_photos = files.files().mode == ViewMode::Photos;
        if (in_photos || crate::views::files::thumbnail_reads_at(entry, size))
            && let Some(rgba) = self.thumbnail(entry).and_then(|t| t.0.to_rgba())
        {
            return (Some(rgba), false);
        }
        if let Some(rgba) = self.icon(entry, size).and_then(|p| p.to_rgba()) {
            return (Some(rgba), false);
        }
        (
            crate::views::files::type_icons::icon_rgba(entry, 256),
            false,
        )
    }

    /// Once the entry has folded into the paper ball, hide the captured sources
    /// from the file view so the remaining entries close the gap immediately.
    pub fn collapse_throw_sources(&mut self) {
        let Some(pending) = &self.throw.pending else {
            return;
        };
        let sources = pending.sources.clone();
        self.files_pane_mut().set_omitted_paths(&sources);
    }

    fn restore_throw_sources(&mut self) {
        if self.active_pane_id().is_some() {
            self.files_pane_mut().clear_omitted();
        }
    }

    /// Consume the overlay outcome: only a scored throw queues the Trash job.
    pub fn finish_throw(&mut self, outcome: crate::throw::ThrowOutcome) {
        if let Some(overlay) = self.throw.overlay.clone() {
            overlay.hide();
            overlay.release_keys();
        }
        self.throw.sheet_image = None;
        self.throw.ball_art = None;
        let Some(pending) = self.throw.pending.take() else {
            return;
        };
        if outcome != crate::throw::ThrowOutcome::Scored {
            self.restore_throw_sources();
            return;
        }
        let started = selection_request(OpKind::Trash, pending.sources, pending.directory)
            .and_then(|request| self.run_quiet_op(request));
        if started.is_none() {
            self.restore_throw_sources();
        }
    }

    /// The overlay surface could not be shown: cancel the pending attempt without
    /// touching the selection and explain why nothing happened.
    pub fn throw_unavailable(&mut self) {
        let active = self.throw.pending.take().is_some();
        self.throw.sheet_image = None;
        self.throw.ball_art = None;
        if let Some(overlay) = self.throw.overlay.clone() {
            overlay.hide();
            overlay.release_keys();
        }
        if active {
            self.restore_throw_sources();
            self.push_toast(ToastLevel::Warning, t("throw.unavailable"));
        }
    }

    /// Permanently delete the active pane's selection. The caller must have confirmed.
    pub fn duplicate_selection(&mut self) -> Option<u64> {
        self.selection_op(OpKind::Duplicate)
    }

    pub fn trash_targets(&mut self, sources: Vec<PathBuf>) -> Option<u64> {
        self.confirm_targets(OpKind::Trash, sources)
    }

    pub fn delete_targets(&mut self, sources: Vec<PathBuf>) -> Option<u64> {
        self.confirm_targets(OpKind::Delete, sources)
    }

    fn confirm_targets(&mut self, kind: OpKind, sources: Vec<PathBuf>) -> Option<u64> {
        if self.selection_in_order() != sources {
            self.push_toast(ToastLevel::Warning, t("ops.selection_changed"));
            return None;
        }
        let directory = self.active_folder()?.to_path_buf();
        self.run_op(selection_request(kind, sources, directory)?)
    }

    /// Whether a plain single click opens files and folders.
    pub fn single_click(&self) -> bool {
        self.config.as_ref().is_some_and(|file| {
            file.config().navigation.click_mode == cajonera_core::config::ClickMode::Single
        })
    }

    /// Whether only the icon and name of a List or Details row stand for its entry.
    pub fn name_clicks(&self) -> bool {
        self.config.as_ref().is_some_and(|file| {
            file.config().navigation.click_area == cajonera_core::config::ClickArea::Name
        })
    }

    /// Records a plain click on `path` in `pane` so a later slow click can start rename.
    pub fn note_entry_click(&mut self, pane: PaneId, path: &Path, mods: rune::Mods) {
        if mods == rune::Mods::NONE {
            self.entry_click = Some((pane, path.to_path_buf(), Instant::now()));
        } else {
            self.entry_click = None;
        }
    }

    /// Slow second click on the already selected name starts rename (design §7.4).
    /// Returns `true` when rename opened.
    fn rename_from_slow_click(&mut self, pane: PaneId, path: &Path, tx: &mut Tx) -> bool {
        const RENAME_CLICK: Duration = Duration::from_millis(500);
        if tx.mods() != rune::Mods::NONE || self.single_click() {
            return false;
        }
        let Some((last_pane, last, at)) = self.entry_click.as_ref() else {
            return false;
        };
        if *last_pane != pane || last.as_path() != path || at.elapsed() <= RENAME_CLICK {
            return false;
        }
        let selection = self.selection_in_order();
        if selection.len() != 1 || selection[0] != path {
            return false;
        }
        if self.trash.open
            || self.bookmarks.active
            || self.is_picker()
            || self.active_archive().is_some()
            || self.shell.overlays.name_dialog.is_some()
        {
            return false;
        }
        crate::views::shell::keys::rename_selection(self, tx);
        if self.shell.overlays.name_dialog.is_some() {
            self.click_rename = Some(path.to_path_buf());
            true
        } else {
            false
        }
    }

    /// A double click that still arrives after a click-started rename opens the entry.
    fn dismiss_click_rename(&mut self, path: &Path) {
        if self.click_rename.as_deref() != Some(path) {
            return;
        }
        if matches!(
            self.shell.overlays.name_dialog.as_ref().map(|dialog| &dialog.kind),
            Some(crate::views::shell::NameKind::Rename(target)) if target == path
        ) {
            self.shell.overlays.name_dialog = None;
        }
        self.click_rename = None;
    }

    /// Configured action for double-clicking empty background space inside a file pane.
    pub fn background_double_click_action(&self) -> cajonera_core::config::BackgroundDoubleClick {
        self.config
            .as_ref()
            .map(|file| file.config().navigation.background_double_click)
            .unwrap_or_default()
    }

    /// Handles a primary press on empty background space inside `pane`.
    ///
    /// Returns `true` when the press completes a configured double-click action.
    pub fn handle_background_press(&mut self, pane: PaneId, tx: &mut Tx) -> bool {
        const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);
        const DOUBLE_CLICK_SLOP: f32 = 4.0;
        self.entry_click = None;

        let action = self.background_double_click_action();
        if action == cajonera_core::config::BackgroundDoubleClick::None
            || tx.mods() != rune::Mods::NONE
            || self.is_home_pane(pane)
            || (self.active_pane_id() == Some(pane) && self.search.is_some())
        {
            self.bg_click = None;
            return false;
        }
        let Some(point) = tx.press_point().map(|p| (p.window_x, p.window_y)) else {
            self.bg_click = None;
            return false;
        };
        if let Some((prev_pane, prev_point, prev_at)) = self.bg_click.take() {
            let near = (point.0 - prev_point.0).abs() <= DOUBLE_CLICK_SLOP
                && (point.1 - prev_point.1).abs() <= DOUBLE_CLICK_SLOP;
            if prev_pane == pane && near && prev_at.elapsed() <= DOUBLE_CLICK {
                match action {
                    cajonera_core::config::BackgroundDoubleClick::OpenTerminal => {
                        crate::views::shell::keys::open_terminal(self);
                    }
                    cajonera_core::config::BackgroundDoubleClick::None => {}
                }
                return true;
            }
        }
        self.bg_click = Some((pane, point, std::time::Instant::now()));
        false
    }

    /// Whether tagged files show the names of their tags, not only the colors.
    pub fn tag_names(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|file| file.config().appearance.tag_names)
    }

    /// Whether moving files to the Trash asks for confirmation first.
    pub fn confirm_trash(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|file| file.config().operations.confirm_trash)
    }

    /// Whether folders are grouped before files when sorting.
    pub fn folders_first(&self) -> bool {
        self.config
            .as_ref()
            .is_none_or(|file| file.config().appearance.folders_first)
    }

    fn selection_op(&mut self, kind: OpKind) -> Option<u64> {
        let sources = self.selection_in_order();
        if sources.is_empty() {
            return None;
        }
        let directory = self.active_folder()?.to_path_buf();
        self.run_op(selection_request(kind, sources, directory)?)
    }

    /// Rename one entry inside its own folder.
    pub fn rename_entry(&mut self, path: &Path, new_name: &str) -> Option<u64> {
        let name = new_name.trim();
        if !valid_entry_name(name) {
            self.set_status(t_args("ops.invalid_name", &[("name", new_name.to_owned())]));
            return None;
        }
        if path.file_name().is_some_and(|current| current == name)
            || self.refuse_in_archive()
            || self.refuse_in_secret()
        {
            return None;
        }
        self.run_op(rename_request(path, name))
    }

    /// Rename multiple entries in one atomic batch operation.
    pub fn batch_rename_entries(&mut self, pairs: Vec<(PathBuf, PathBuf)>) -> Option<u64> {
        if pairs.is_empty() || self.refuse_in_secret() {
            return None;
        }
        let (sources, targets): (Vec<PathBuf>, Vec<PathBuf>) = pairs.into_iter().unzip();
        self.run_op(FsOpRequest {
            sources,
            destination: Destination::Targets(targets),
            kind: OpKind::Rename,
            options: Default::default(),
        })
    }

    /// Create a folder in the active pane.
    pub fn create_folder(&mut self, name: &str) -> Option<u64> {
        self.create_entry(name, OpKind::CreateDir)
    }

    /// Create an empty file in the active pane.
    pub fn create_file(&mut self, name: &str) -> Option<u64> {
        self.create_entry(name, OpKind::CreateFile)
    }

    /// The folder an operation of the active pane writes to. The home page has none, and
    /// says so instead of doing nothing.
    pub(crate) fn current_folder_for_op(&mut self) -> Option<PathBuf> {
        if self.refuse_in_archive() || self.refuse_in_secret() {
            return None;
        }
        let folder = self.active_folder().map(Path::to_path_buf);
        if folder.is_none() && self.on_home() {
            self.push_toast(ToastLevel::Info, t("home.needs_folder"));
        }
        folder
    }

    fn create_entry(&mut self, name: &str, kind: OpKind) -> Option<u64> {
        let name = name.trim();
        if !valid_entry_name(name) {
            self.set_status(t_args("ops.invalid_name", &[("name", name.to_owned())]));
            return None;
        }
        let directory = self.current_folder_for_op()?;
        self.run_op(create_request(&directory, name, kind)?)
    }

    /// Label an operation kind with a catalog string.
    pub fn op_label(kind: OpKind) -> String {
        let key = match kind {
            OpKind::Copy => "ops.copy",
            OpKind::Move => "ops.cut",
            OpKind::Duplicate => "ops.duplicate",
            OpKind::Trash => "ops.trash",
            OpKind::Delete => "ops.delete",
            OpKind::RestoreTrash => "ops.restore",
            OpKind::Rename => "ops.rename",
            OpKind::CreateDir => "ops.new_folder",
            OpKind::CreateFile => "ops.new_file",
            OpKind::ExtractArchive => "ops.extract",
            OpKind::CompressArchive => "ops.compress",
        };
        t(key)
    }

    // ---- archive operations ---------------------------------------------------------

    /// True if `pane` is currently browsing inside a read-only archive.
    pub fn is_archive_pane(&self, pane: PaneId) -> bool {
        self.pane(pane).is_some_and(|p| p.nav.current.is_archive())
    }

    /// The archive and the folder inside it that the active pane shows. `None` while the
    /// Trash, the bookmarks or a tag cover it.
    pub fn active_archive(&self) -> Option<(&Path, &Path)> {
        if self.trash.open || self.bookmarks.active || self.tags.active_tag.is_some() {
            return None;
        }
        self.pane(self.active_pane_id()?)?.nav.current.archive()
    }

    /// Whether `path` is inside an archive on screen, where nothing can be written.
    pub fn is_inside_archive(&self, path: &Path) -> bool {
        self.visible_panes().into_iter().any(|pane| {
            self.pane(pane)
                .and_then(|pane| pane.nav.current.archive())
                .is_some_and(|(archive, _)| path.starts_with(archive))
        })
    }

    /// Say that an archive is read-only when the active pane shows one. Returns whether the
    /// action has to stop there.
    pub fn refuse_in_archive(&mut self) -> bool {
        let refuse = self.active_archive().is_some();
        if refuse {
            self.push_toast(ToastLevel::Info, t("archive.read_only"));
        }
        refuse
    }

    /// The Secret Folder the active pane shows, if any (vault root and
    /// original relative directory).
    pub fn active_secret(&self) -> Option<(&Path, &Path)> {
        if self.trash.open || self.bookmarks.active || self.tags.active_tag.is_some() {
            return None;
        }
        self.pane(self.active_pane_id()?)?.nav.current.secret()
    }

    /// Whether `path` is a row of an unlocked Secret Folder on screen. Such paths carry
    /// original names and do not exist on disk.
    pub fn is_inside_secret(&self, path: &Path) -> bool {
        self.visible_panes().into_iter().any(|pane| {
            self.pane(pane)
                .and_then(|pane| pane.nav.current.secret())
                .is_some_and(|(root, _)| path != root && path.starts_with(root))
        })
    }

    /// Whether `pane` shows a decrypted Secret Folder.
    pub fn pane_is_secret(&self, pane: PaneId) -> bool {
        self.pane(pane).is_some_and(|p| p.nav.current.is_secret())
    }

    /// The vault root and original relative path of the entry at
    /// `path` when `pane` browses a Secret Folder (entries are direct
    /// children, so the file name completes the original path).
    pub(crate) fn secret_of(&self, pane: PaneId, path: &Path) -> Option<(PathBuf, PathBuf)> {
        let (root, _) = self.pane(pane)?.nav.current.secret()?;
        // Entry and search-hit paths are synthetic: root joined with
        // the original relative path. Stripping the root recovers it
        // at any depth.
        let rel = path.strip_prefix(root).ok()?;
        Some((root.to_path_buf(), rel.to_path_buf()))
    }

    pub fn refuse_in_secret(&mut self) -> bool {
        let refuse = self.active_secret().is_some();
        if refuse {
            self.push_toast(ToastLevel::Info, t("secret.read_only"));
        }
        refuse
    }

    /// Panes currently browsing the Secret Folder at `root` (any depth).
    pub(crate) fn panes_with_secret_root(&self, root: &Path) -> Vec<PaneId> {
        self.workspace
            .groups()
            .iter()
            .flat_map(|group| group.tabs.iter())
            .filter(|tab| {
                tab.pane
                    .nav
                    .current
                    .secret()
                    .is_some_and(|(r, _)| r == root)
            })
            .map(|tab| tab.pane.id)
            .collect()
    }

    /// Record user activity for a pane's Secret Folder session.
    pub(crate) fn touch_secret(&mut self, pane: PaneId) {
        if let Some(activity) = self.secret_activity.get_mut(&pane) {
            activity.last_activity = Instant::now();
        }
    }

    /// Navigate the active pane to an explicit [`Location`] (folder, home, or archive).
    pub fn open_active_location(&mut self, location: Location) {
        crate::views::shell::tags::exit(self);
        if let Some(pane) = self.active_pane_id() {
            self.open_path(pane, location, true);
        }
    }

    /// Start extracting an archive (all entries or selected inner paths) in the ops worker.
    pub fn start_extract_archive(
        &mut self,
        archive: PathBuf,
        destination: PathBuf,
        entries: Option<Vec<PathBuf>>,
    ) -> Option<u64> {
        let id = self.allocate_operation();
        self.track_operation(id, OpKind::ExtractArchive);
        self.op_multi.insert(id);
        if let Some(tab) = self.workspace.active_tab().map(|tab| tab.id) {
            self.op_tabs.insert(id, tab);
            self.refresh_tab_status();
        }
        let roots = vec![destination.clone()];
        self.op_roots.insert(id, roots.clone());
        self.send(Command::RegisterOpRoots {
            id: cajonera_core::OpId(id),
            roots,
        });
        let request = cajonera_core::archive::ExtractRequest {
            archive,
            destination,
            entries,
            conflict: cajonera_core::ConflictPolicy::Ask,
        };
        if !self.send(Command::ExtractArchive {
            id: cajonera_core::OpId(id),
            request,
        }) {
            self.push_toast(ToastLevel::Error, t("ops.error.unknown"));
            self.op_roots.remove(&id);
            self.finish_op(id);
            return None;
        }
        Some(id)
    }

    /// Start compressing `sources` into `destination` in the ops worker. `conflict` says what
    /// to do when `destination` exists.
    pub fn start_compress_archive(
        &mut self,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        format: cajonera_core::archive::CompressFormat,
        level: cajonera_core::archive::CompressionLevel,
        conflict: cajonera_core::ConflictPolicy,
    ) -> Option<u64> {
        if sources.is_empty() {
            return None;
        }
        let id = self.allocate_operation();
        self.track_operation(id, OpKind::CompressArchive);
        if let Some(tab) = self.workspace.active_tab().map(|tab| tab.id) {
            self.op_tabs.insert(id, tab);
            self.refresh_tab_status();
        }
        if let Some(parent) = destination.parent() {
            let roots = vec![parent.to_path_buf()];
            self.op_roots.insert(id, roots.clone());
            self.send(Command::RegisterOpRoots {
                id: cajonera_core::OpId(id),
                roots,
            });
        }
        let request = cajonera_core::archive::CompressRequest {
            sources,
            destination,
            format,
            level,
            conflict,
        };
        if !self.send(Command::CompressArchive {
            id: cajonera_core::OpId(id),
            request,
        }) {
            self.push_toast(ToastLevel::Error, t("ops.error.unknown"));
            self.op_roots.remove(&id);
            self.finish_op(id);
            return None;
        }
        Some(id)
    }

    /// Last chosen archive format and level from `config.toml`.
    pub fn last_archive_prefs(
        &self,
    ) -> (
        cajonera_core::archive::CompressFormat,
        cajonera_core::archive::CompressionLevel,
    ) {
        self.config
            .as_ref()
            .map(|c| {
                (
                    c.config().operations.archive_format,
                    c.config().operations.archive_level,
                )
            })
            .unwrap_or_default()
    }

    /// Write `config.toml` after changing a setting in memory, and say so if it fails.
    ///
    /// For settings remembered as part of another action, which goes on either way. The
    /// change stays in memory, so the next save that works includes it.
    pub(crate) fn save_config(&mut self) {
        if let Some(Err(error)) = self.config.as_mut().map(ConfigFile::save) {
            self.push_toast(ToastLevel::Error, error.to_string());
        }
    }

    /// Persist the user's chosen archive format and level into `config.toml`.
    pub fn save_archive_prefs(
        &mut self,
        format: cajonera_core::archive::CompressFormat,
        level: cajonera_core::archive::CompressionLevel,
    ) {
        if let Some(file) = self.config.as_mut() {
            let ops = &mut file.config_mut().operations;
            if ops.archive_format == format && ops.archive_level == level {
                return;
            }
            ops.archive_format = format;
            ops.archive_level = level;
            self.save_config();
        }
    }

    // ---- journal recovery -----------------------------------------------------------

    /// Install the recovery read at startup: seed the operation ids and remember the
    /// interrupted operations for the task panel.
    ///
    /// Nothing is deleted here: leftovers are only cleaned through
    /// [`Self::confirm_journal_cleanup`] after the user confirms.
    pub fn install_journal_recovery(&mut self, recovery: JournalRecovery) {
        self.seed_operation_ids(recovery.next_op_id());
        if recovery.is_empty() {
            return;
        }
        let count = recovery.ops.len() as u64;
        self.journal_recovery = Some(recovery);
        self.push_toast(
            ToastLevel::Warning,
            crate::i18n::plural("journal.recovered_toast", count),
        );
        if let Some(toast) = self.shell.overlays.toasts.last_mut() {
            toast.offer_action(ToastAction::ReviewJournal);
        }
    }

    /// Operations recovered from the previous run, for the task panel.
    pub fn recovered_operations(&self) -> &[cajonera_core::fsops::RecoveredOp] {
        self.journal_recovery
            .as_ref()
            .map(|recovery| recovery.ops.as_slice())
            .unwrap_or(&[])
    }

    /// Paths a confirmed cleanup would delete (temporary staging files only).
    pub fn journal_cleanup_candidates(&self) -> Vec<PathBuf> {
        self.journal_recovery
            .as_ref()
            .map(JournalRecovery::cleanup_candidates)
            .unwrap_or_default()
    }

    /// Interrupted case-only renames: reported, never deleted by cleanup.
    pub fn journal_pending_renames(&self) -> usize {
        self.journal_recovery
            .as_ref()
            .map(|recovery| recovery.ops.iter().map(|op| op.pending_renames.len()).sum())
            .unwrap_or(0)
    }

    /// Whether any recovered operation has leftover temp files or pending renames
    /// that require explicit confirmation before clearing.
    pub fn journal_has_leftovers(&self) -> bool {
        !self.journal_cleanup_candidates().is_empty() || self.journal_pending_renames() > 0
    }

    /// Clear recovered journals directly when there are no leftover temporary files
    /// or pending renames to review. Returns how many journals were cleared.
    pub fn dismiss_journal_recovery(&mut self) -> usize {
        if self.journal_has_leftovers() {
            return 0;
        }
        self.journal_cleanup_pending = false;
        let Some(recovery) = self.journal_recovery.take() else {
            return 0;
        };
        let mut cleared = 0;
        if let Some(paths) = &self.paths {
            for op in &recovery.ops {
                if Journal::clear(paths.state_dir(), op.id).is_ok() {
                    cleared += 1;
                }
            }
        }
        cleared
    }

    /// Ask to clean the recovered leftovers; the UI must confirm first.
    pub fn request_journal_cleanup(&mut self) -> bool {
        let available = self.journal_recovery.is_some();
        self.journal_cleanup_pending = available;
        available
    }

    /// Dismiss the cleanup request without deleting anything.
    pub fn cancel_journal_cleanup(&mut self) {
        self.journal_cleanup_pending = false;
    }

    /// Clean only after confirmation: deletes the listed staging temporaries, then
    /// clears each attended journal. Returns (removed files, cleared journals).
    pub fn confirm_journal_cleanup(&mut self) -> (usize, usize) {
        if !self.journal_cleanup_pending {
            return (0, 0);
        }
        self.journal_cleanup_pending = false;
        let Some(recovery) = self.journal_recovery.take() else {
            return (0, 0);
        };
        let removed = recovery.cleanup_leftovers();
        let mut cleared = 0;
        if let Some(paths) = &self.paths {
            for op in &recovery.ops {
                if Journal::clear(paths.state_dir(), op.id).is_ok() {
                    cleared += 1;
                }
            }
        }
        (removed, cleared)
    }

    // ---- session --------------------------------------------------------------------

    pub fn mark_session_dirty(&mut self) {
        if self.is_picker() {
            return;
        }
        self.session_dirty = true;
    }

    /// Hand the current workspace to the debounced saver; a no-op when nothing changed.
    pub fn schedule_session_save(&mut self) {
        if self.is_picker() || !self.session_dirty {
            return;
        }
        self.session_dirty = false;
        if self.workspace.is_empty() {
            return;
        }
        let snapshot = snapshot_from_workspace(
            &self.workspace,
            self.window_memory.geometry,
            SidebarSnapshot {
                width: self.shell.sidebar.resolved_width(),
                visible: !self.shell.sidebar_collapsed,
            },
        );
        self.windows.record(snapshot);
    }

    // ---- shell actions ----------------------------------------------------------------

    pub fn toggle_sidebar(&mut self) {
        self.shell.sidebar_collapsed = !self.shell.sidebar_collapsed;
        self.shell.sidebar.collapsed = self.shell.sidebar_collapsed;
        self.mark_session_dirty();
    }

    pub fn toggle_section(&mut self, section: &str) {
        let mut next = None;
        if let Some(found) = self
            .shell
            .sidebar
            .sections
            .iter_mut()
            .find(|candidate| candidate.id == section)
        {
            found.collapsed = !found.collapsed;
            next = Some(found.collapsed);
        }
        if let Some(collapsed) = next {
            crate::views::shell::sidebar_sections::set_view_collapsed(self, section, collapsed);
        }
    }

    pub fn cancel_results(&mut self) {
        if let Some(search) = self.search.take()
            && !search.done
        {
            self.send(Command::CancelSearch { id: search.id });
        }
        self.shell.status.search_results = None;
    }

    pub fn query_changed(&mut self) {
        self.cancel_results();
        if let Some(bar) = self.shell.active_toolbar_mut() {
            bar.search.state = if bar.search.query.text.is_empty() {
                SearchState::Idle
            } else {
                SearchState::Filtering
            };
        }
        self.apply_filter();
        // With subfolders on, typing relaunches the recursive search
        // instead of leaving only the current-level filter on screen while
        // the toggle shows as on. The core search cancels the previous walk
        // (latest wins), so each keystroke replaces rather than accumulates.
        if self.recursive_search {
            let query = self
                .shell
                .active_toolbar()
                .map(|bar| bar.search.query.text.clone())
                .unwrap_or_default();
            if !query.trim().is_empty() {
                self.start_search(query);
            }
        }
    }

    pub fn clear_search(&mut self) {
        self.cancel_results();
        if let Some(bar) = self.shell.active_toolbar_mut() {
            bar.search = SearchField::default();
        }
        self.apply_filter();
    }

    pub fn navigate(&mut self, path: String) {
        self.navigate_to(PathBuf::from(path));
    }

    /// Open a folder the user chose in the active pane; it is remembered as recent once
    /// it lists.
    pub fn navigate_to(&mut self, dir: PathBuf) {
        crate::views::shell::tags::exit(self);
        if let Some(pane) = self.active_pane_id() {
            self.open_path(pane, dir.clone(), true);
            if let Some(generation) = self.pane_generations.get(&pane).copied() {
                self.pending_recent.insert(pane, (generation, dir));
            }
        }
    }

    pub fn back(&mut self) {
        if self.exit_kind() {
            return;
        }
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        self.ensure_history(pane);
        let target = self.histories.get_mut(&pane).and_then(History::back);
        if let Some(location) = target {
            self.open_path(pane, location, false);
        }
    }

    pub fn forward(&mut self) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        self.ensure_history(pane);
        let target = self.histories.get_mut(&pane).and_then(History::forward);
        if let Some(location) = target {
            self.open_path(pane, location, false);
        }
    }

    pub fn up(&mut self) {
        if self.exit_kind() {
            return;
        }
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        if let Some(parent) = self
            .pane(pane)
            .and_then(|state| state.nav.current.parent_location())
        {
            self.open_path(pane, parent, true);
        }
    }

    pub fn reload(&mut self) {
        if self.core.is_none() && self.startup == Startup::Pending && self.wake.is_some() {
            crate::startup::start(self);
            return;
        }
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        let Some(location) = self.pane(pane).map(|state| state.nav.current.clone()) else {
            return;
        };
        if let Some(path) = location.folder() {
            self.folder_sizes.changed(path);
            self.folder_highlights.invalidate_pane(pane);
        }
        self.start_listing(pane, location);
    }

    /// Open the home page in the active pane.
    pub fn go_home_page(&mut self) {
        self.exit_virtual_views();
        if let Some(pane) = self.active_pane_id() {
            self.open_path(pane, Location::Home, true);
        }
    }

    // OK closes Settings before its worker finishes. Use the accepted draft for
    // new panes until the save succeeds or fails. Never read an unconfirmed edit.
    fn new_pane_config(&self) -> Option<&cajonera_core::config::Config> {
        if let Some(crate::views::shell::preferences::Panel::Saving(config)) =
            &self.shell.overlays.preferences
        {
            return Some(config);
        }
        self.config.as_ref().map(|file| file.config())
    }

    fn new_tab_location(&self, current: Option<&Location>) -> Location {
        self.new_pane_config().map_or(Location::Home, |config| {
            config.home.new_tab_location(current)
        })
    }

    pub(crate) fn default_view(&self) -> ViewMode {
        match self
            .new_pane_config()
            .map(|config| config.views.default_mode)
            .unwrap_or_default()
        {
            cajonera_core::config::DefaultView::Details => ViewMode::Details,
            cajonera_core::config::DefaultView::List => ViewMode::List,
            cajonera_core::config::DefaultView::Icons => ViewMode::Grid,
            cajonera_core::config::DefaultView::Photos => ViewMode::Photos,
            cajonera_core::config::DefaultView::Columns => ViewMode::Columns,
        }
    }

    /// Apply a newly saved default view to open panes that are not using a
    /// per-folder saved view, and update each pane's remembered normal mode so
    /// leaving a saved folder returns to the new default.
    pub(crate) fn apply_default_view(&mut self, view: ViewMode) {
        let panes: Vec<PaneId> = self.workspace.all_pane_ids();
        let mut changed = false;
        for pane_id in panes {
            let allow = !self.is_archive_pane(pane_id) || works_in_archives(view);
            let mut apply_live = false;
            if let Some(pane) = self.pane_mut(pane_id) {
                if let Some(normal) = pane.folder_view.normal.as_mut() {
                    normal.mode = view;
                }
                if pane.folder_view.applied.is_none() && allow && pane.view != view {
                    pane.view = view;
                    apply_live = true;
                }
            }
            if apply_live {
                if let Some(files) = self.files.get_mut(&pane_id) {
                    files.set_mode(view);
                }
                changed = true;
            }
        }
        if changed {
            self.mark_session_dirty();
        }
    }

    /// Open a tab in the active panel where `home.new_tab` says.
    pub fn new_tab(&mut self) {
        if let Some(group) = self.workspace.active_group_id() {
            self.new_tab_in_group(group);
            return;
        }
        self.exit_virtual_views();
        let location = self.new_tab_location(None);
        self.workspace.open_tab(location, self.default_view());
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
    }

    /// Open a tab in `group`, activate it and focus `group`.
    pub fn new_tab_in_group(&mut self, group: GroupId) {
        self.exit_virtual_views();
        let current = self
            .workspace
            .group(group)
            .and_then(PaneGroup::active_pane)
            .map(|pane| &pane.nav.current);
        let location = self.new_tab_location(current);
        let view = self.default_view();
        if self
            .workspace
            .open_tab_in_group(group, location.clone(), view)
            .is_none()
        {
            self.workspace.open_tab(location, view);
        }
        if let Some(active) = self.active_pane_id() {
            for (id, files) in &mut self.files {
                files.set_focused(*id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
    }

    /// `[home]`, or its defaults while there is no configuration.
    pub fn home_config(&self) -> std::borrow::Cow<'_, cajonera_core::config::HomeConfig> {
        match &self.config {
            Some(file) => std::borrow::Cow::Borrowed(&file.config().home),
            None => std::borrow::Cow::Owned(Default::default()),
        }
    }

    /// Leave the virtual Bookmarks, Tags and Trash views so the active file pane
    /// (and any tab opened or selected from here) shows its folder again.
    pub(crate) fn exit_virtual_views(&mut self) {
        crate::views::shell::bookmarks::exit(self);
        crate::views::shell::tags::exit(self);
        crate::views::shell::trash::exit(self);
    }

    /// Stop watching and discard UI state for any pane in `before` that is no longer
    /// part of the workspace.
    fn cleanup_removed_panes(&mut self, before: Vec<PaneId>) {
        let after = self.workspace.all_pane_ids();
        for pane in before {
            if after.contains(&pane) {
                continue;
            }
            crate::usage::leave(self, pane);
            self.send(Command::ReleasePane { pane });
            self.histories.remove(&pane);
            self.pane_generations.remove(&pane);
            self.pending_recent.remove(&pane);
            self.deferred_network_panes.remove(&pane);
            self.dirty_panes.remove(&pane);
            self.files.remove(&pane);
        }
    }

    /// Split the active panel in two, or close the split. Keeps per-pane state in
    /// step with the workspace so closed panels stop watching and listing.
    pub fn toggle_split(&mut self) {
        let before = self.workspace.all_pane_ids();
        if self.workspace.group_count() >= 2 {
            self.workspace.close_split_active();
        } else if let Some(pane) = self.workspace.active_pane() {
            let path = pane.nav.current.clone();
            let view = self.default_view();
            let _ =
                self.workspace
                    .split_active(cajonera_core::SplitAxis::Horizontal, 0.5, path, view);
        }
        self.cleanup_removed_panes(before);
        self.activate_visible_panes();
        self.sync_shell();
        self.mark_session_dirty();
    }

    /// Split the active panel along `axis` (Horizontal = right, Vertical = down), up to
    /// [`cajonera_core::session::MAX_PANES_PER_TAB`] panels per window.
    pub fn split_pane(&mut self, axis: cajonera_core::SplitAxis) -> bool {
        let Some(pane) = self.workspace.active_pane() else {
            return false;
        };
        let path = pane.nav.current.clone();
        let view = self.default_view();
        if self.workspace.split_active(axis, 0.5, path, view).is_err() {
            return false;
        }
        self.activate_visible_panes();
        self.sync_shell();
        self.mark_session_dirty();
        true
    }

    /// Close the active panel, promoting its sibling in the split tree.
    pub fn close_active_pane(&mut self) -> bool {
        let before = self.workspace.all_pane_ids();
        if self.workspace.close_active_pane().is_none() {
            return false;
        }
        self.cleanup_removed_panes(before);
        self.activate_visible_panes();
        self.sync_shell();
        self.mark_session_dirty();
        true
    }

    /// Apply one of the built-in multi-pane presets to the window, preserving
    /// existing panels and their tabs when shrinking.
    pub fn apply_layout_preset(&mut self, preset: cajonera_core::session::LayoutPreset) {
        let before = self.workspace.all_pane_ids();
        let fallback_path = self.home.clone().unwrap_or_default();
        let fallback_view = self.default_view();
        if !self
            .workspace
            .apply_preset_active(preset, &fallback_path, fallback_view)
        {
            return;
        }
        self.cleanup_removed_panes(before);
        self.activate_visible_panes();
        self.sync_shell();
        self.mark_session_dirty();
    }

    /// Focus the `index`-th pane (0-based, depth-first visual order) in the active tab.
    pub fn focus_pane_index(&mut self, index: usize) -> bool {
        let Some(pane) = self.workspace.focus_pane_index(index) else {
            return false;
        };
        self.cancel_results();
        for (id, files) in &mut self.files {
            files.set_focused(*id == pane);
        }
        self.mark_session_dirty();
        self.sync_shell();
        true
    }

    /// Named layouts saved in `config.toml`.
    pub fn saved_layouts(&self) -> Vec<cajonera_core::config::SavedLayout> {
        self.config
            .as_ref()
            .map_or_else(Vec::new, |file| file.config().layouts.clone())
    }

    /// Save the window's split tree, ratios and active folder paths under `name`.
    pub fn save_current_layout(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(root) = self.workspace.root() else {
            return false;
        };
        let Some(layout) = cajonera_core::config::SavedLayout::from_pane_node(trimmed, root) else {
            return false;
        };
        let Some(file) = self.config.as_mut() else {
            self.push_toast(ToastLevel::Error, t("settings.unavailable"));
            return false;
        };
        let previous = file.config().layouts.clone();
        let layouts = &mut file.config_mut().layouts;
        if let Some(existing) = layouts
            .iter_mut()
            .find(|item| item.name.eq_ignore_ascii_case(&layout.name))
        {
            *existing = layout.clone();
        } else {
            layouts.push(layout.clone());
        }
        match file.save() {
            Ok(()) => {
                self.shell.overlays.layouts_name = rune::TextEdit::default();
                self.push_toast(
                    ToastLevel::Success,
                    t_args("layouts.saved", &[("name", layout.name)]),
                );
                true
            }
            Err(error) => {
                file.config_mut().layouts = previous;
                let message = error.to_string();
                self.push_toast(ToastLevel::Error, message);
                false
            }
        }
    }

    /// Delete a saved layout by index and persist `config.toml`.
    pub fn delete_saved_layout(&mut self, index: usize) -> bool {
        let Some(file) = self.config.as_mut() else {
            self.push_toast(ToastLevel::Error, t("settings.unavailable"));
            return false;
        };
        if index >= file.config().layouts.len() {
            return false;
        }
        let previous = file.config().layouts.clone();
        file.config_mut().layouts.remove(index);
        match file.save() {
            Ok(()) => true,
            Err(error) => {
                file.config_mut().layouts = previous;
                let message = error.to_string();
                self.push_toast(ToastLevel::Error, message);
                false
            }
        }
    }

    /// Open a saved layout in either the current tab or a new tab.
    pub fn apply_saved_layout(&mut self, index: usize, new_tab: bool) -> bool {
        let Some(layout) = self
            .config
            .as_ref()
            .and_then(|file| file.config().layouts.get(index))
            .cloned()
        else {
            return false;
        };
        let fallback_dir = self.home.clone().unwrap_or_default();
        let view = self
            .workspace
            .active_pane()
            .map(|pane| pane.normal_view().0)
            .unwrap_or(ViewMode::Details);
        if new_tab {
            if self
                .workspace
                .open_saved_layout_tab(&layout.root, &fallback_dir, view)
                .is_none()
            {
                return false;
            }
        } else {
            let before = self.workspace.all_pane_ids();
            if !self
                .workspace
                .apply_saved_layout_active(&layout.root, &fallback_dir, view)
            {
                return false;
            }
            self.cleanup_removed_panes(before);
        }
        self.exit_virtual_views();
        self.activate_visible_panes();
        self.sync_shell();
        self.mark_session_dirty();
        true
    }

    /// Reorder a tab inside `group` without changing focus or listings.
    pub fn move_tab_in_group(&mut self, group: GroupId, from: usize, to: usize) -> bool {
        if !self.workspace.move_tab_in_group(group, from, to) {
            return false;
        }
        self.mark_session_dirty();
        self.sync_tabs();
        true
    }

    /// Move tab `id` to insertion gap `gap` in `target_group`.
    pub fn move_tab_to_group(&mut self, id: TabId, target_group: GroupId, gap: usize) -> bool {
        let Some((source_group, _, _)) = self.workspace.find_tab(id) else {
            return false;
        };
        if !self.workspace.move_tab_to_group(id, target_group, gap) {
            return false;
        }
        self.mark_session_dirty();
        if source_group == target_group {
            self.sync_tabs();
        } else {
            self.exit_virtual_views();
            if let Some(active) = self.active_pane_id() {
                for (pane_id, files) in &mut self.files {
                    files.set_focused(*pane_id == active);
                }
            }
            self.sync_shell();
            self.activate_visible_panes();
        }
        true
    }

    /// Copy tab `id` into `target_group` at insertion gap `gap` (Ctrl+drop).
    pub fn copy_tab_to_group(
        &mut self,
        id: TabId,
        target_group: GroupId,
        gap: usize,
    ) -> Option<TabId> {
        let new_id = self.workspace.copy_tab_to_group(id, target_group, gap)?;
        self.exit_virtual_views();
        if let Some(active) = self.active_pane_id() {
            for (pane_id, files) in &mut self.files {
                files.set_focused(*pane_id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
        Some(new_id)
    }

    /// Dock tab `id` onto `side` of `target_group` (splitting that panel), moving or
    /// copying (`Ctrl`) the tab into the new split panel.
    pub fn dock_tab_to_group(
        &mut self,
        id: TabId,
        target_group: GroupId,
        side: session::DockSide,
        copy: bool,
    ) -> Option<TabId> {
        let docked = self
            .workspace
            .dock_tab_to_group(id, target_group, side, copy)
            .ok()?;
        self.exit_virtual_views();
        if let Some(active) = self.active_pane_id() {
            for (pane_id, files) in &mut self.files {
                files.set_focused(*pane_id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
        Some(docked)
    }

    /// Dock tab `id` onto `side` of the entire workspace (full-height or full-width split).
    pub fn dock_tab_to_outer(
        &mut self,
        id: TabId,
        side: session::DockSide,
        copy: bool,
    ) -> Option<TabId> {
        let docked = self.workspace.dock_tab_to_outer(id, side, copy).ok()?;
        self.exit_virtual_views();
        if let Some(active) = self.active_pane_id() {
            for (pane_id, files) in &mut self.files {
                files.set_focused(*pane_id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
        Some(docked)
    }

    pub fn select_tab(&mut self, id: String) {
        let Ok(number) = id.parse::<u32>() else {
            return;
        };
        if self.workspace.activate_tab_id(TabId(number)) {
            self.exit_virtual_views();
            if let Some(active) = self.active_pane_id() {
                for (pane_id, files) in &mut self.files {
                    files.set_focused(*pane_id == active);
                }
            }
            self.mark_session_dirty();
            self.sync_shell();
            self.activate_visible_panes();
        }
    }

    pub fn close_tab(&mut self, id: String) {
        let Ok(number) = id.parse::<u32>() else {
            return;
        };
        let tab_id = TabId(number);
        let was_active_tab = self
            .workspace
            .active_tab()
            .is_some_and(|tab| tab.id == tab_id);
        let Some(removed) = self.workspace.close_tab_id(tab_id) else {
            return;
        };
        self.forget_tab(removed.pane.id, was_active_tab);
    }

    pub(crate) fn forget_tab(&mut self, pane: PaneId, was_active_tab: bool) {
        crate::usage::leave(self, pane);
        self.send(Command::ReleasePane { pane });
        self.histories.remove(&pane);
        self.pane_generations.remove(&pane);
        self.pending_recent.remove(&pane);
        self.secret_prompts.remove(&pane);
        self.secret_activity.remove(&pane);
        self.pending_secret_preview.remove(&pane);
        self.deferred_network_panes.remove(&pane);
        self.dirty_panes.remove(&pane);
        self.files.remove(&pane);
        self.folder_highlights.invalidate_pane(pane);
        if self.workspace.is_empty() {
            let home = self.home.clone().unwrap_or_default();
            self.workspace.open_tab(&home, ViewMode::Details);
        }
        if was_active_tab {
            self.exit_virtual_views();
        }
        if let Some(active) = self.active_pane_id() {
            for (pane_id, files) in &mut self.files {
                files.set_focused(*pane_id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
    }

    /// Close every tab except `id` in the same panel (the kept tab is activated).
    pub fn close_other_tabs(&mut self, id: &str) {
        let Ok(number) = id.parse::<u32>() else {
            return;
        };
        let keep = TabId(number);
        let Some((group_id, _, _)) = self.workspace.find_tab(keep) else {
            return;
        };
        let others: Vec<String> = self
            .workspace
            .group(group_id)
            .map(|group| {
                group
                    .tabs
                    .iter()
                    .filter(|tab| tab.id != keep)
                    .map(|tab| tab.id.0.to_string())
                    .collect()
            })
            .unwrap_or_default();
        for other in others {
            self.close_tab(other);
        }
        self.select_tab(keep.0.to_string());
    }

    /// Close every tab after `id` in the same panel.
    pub fn close_tabs_right(&mut self, id: &str) {
        let Ok(number) = id.parse::<u32>() else {
            return;
        };
        let Some((group_id, index, _)) = self.workspace.find_tab(TabId(number)) else {
            return;
        };
        let right: Vec<String> = self
            .workspace
            .group(group_id)
            .map(|group| {
                group
                    .tabs
                    .iter()
                    .skip(index + 1)
                    .map(|tab| tab.id.0.to_string())
                    .collect()
            })
            .unwrap_or_default();
        for tab in right {
            self.close_tab(tab);
        }
    }

    /// Duplicate the tab `id` in its panel: same directory and view.
    pub fn duplicate_tab(&mut self, id: &str) {
        let Ok(number) = id.parse::<u32>() else {
            return;
        };
        let Some((group_id, _, tab)) = self.workspace.find_tab(TabId(number)) else {
            return;
        };
        let (path, view) = (tab.pane.nav.current.clone(), tab.pane.normal_view().0);
        self.exit_virtual_views();
        if self
            .workspace
            .open_tab_in_group(group_id, &path, view)
            .is_none()
        {
            self.workspace.open_tab(&path, view);
        }
        // Duplicating a decrypted tab never copies its session: the new
        // tab starts locked at its unlock screen.
        if let Some((root, _)) = path.secret()
            && let Some(pane) = self.active_pane_id()
            && !self.secret_activity.contains_key(&pane)
        {
            self.secret_prompts.insert(
                pane,
                crate::views::shell::secret::SecretPrompt::new(root.to_path_buf()),
            );
        }
        if let Some(active) = self.active_pane_id() {
            for (pane_id, files) in &mut self.files {
                files.set_focused(*pane_id == active);
            }
        }
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
    }

    /// Reopen the most recently closed tab at its former position.
    pub fn reopen_closed_tab(&mut self) -> bool {
        let home = self.home.clone().unwrap_or_default();
        let Some((_id, report)) = self.workspace.reopen_closed_tab(&home) else {
            return false;
        };
        for issue in report {
            if let session::RestoreIssue::DeferredNetwork { original, .. } = &issue {
                self.startup_deferred_paths.insert(original.clone());
            } else {
                self.push_toast(ToastLevel::Warning, issue.to_string());
            }
        }
        self.exit_virtual_views();
        self.mark_session_dirty();
        self.sync_shell();
        self.activate_visible_panes();
        true
    }

    pub fn set_view_mode(&mut self, mode: ToolbarViewMode) {
        let Some(pane_id) = self.active_pane_id() else {
            return;
        };
        let view = mode.model();
        if self.is_archive_pane(pane_id) && !works_in_archives(view) {
            self.push_toast(ToastLevel::Info, t("archive.view_unavailable"));
            return;
        }
        if let Some(pane) = self.pane_mut(pane_id) {
            pane.view = view;
        }
        if let Some(files) = self.files.get_mut(&pane_id) {
            files.set_mode(view);
        }
        self.mark_session_dirty();
        self.sync_shell();
    }

    pub fn toggle_group_by_kind(&mut self) {
        let Some(pane_id) = self.active_pane_id() else {
            return;
        };
        let files = self.mount_files_pane(pane_id);
        files.toggle_group_by_kind();
        self.sync_shell();
    }

    pub fn enter_kind(&mut self, kind: crate::views::files::FileKind) {
        let Some(pane_id) = self.active_pane_id() else {
            return;
        };
        if let Some(files) = self.files.get_mut(&pane_id) {
            files.enter_kind(kind);
        }
        self.sync_shell();
    }

    pub fn exit_kind(&mut self) -> bool {
        let Some(pane_id) = self.active_pane_id() else {
            return false;
        };
        let exited = self
            .files
            .get_mut(&pane_id)
            .is_some_and(FilesPane::exit_kind);
        if exited {
            self.sync_shell();
        }
        exited
    }

    pub fn toggle_path_edit(&mut self) {
        self.path_check = None;
        self.path_completion.cancel();
        let index = self.shell.panes.iter().position(|view| view.active).or(
            if self.shell.panes.is_empty() {
                None
            } else {
                Some(0)
            },
        );
        let Some(index) = index else {
            return;
        };
        let view = &mut self.shell.panes[index];
        let path = view
            .toolbar
            .path
            .segments
            .last()
            .map(|segment| segment.path.clone())
            .unwrap_or_default();
        view.toolbar.path.editing = match &view.toolbar.path.editing {
            Some(_) => None,
            None => Some(PathEdit {
                text: rune::TextEdit::new(path),
                ..Default::default()
            }),
        };
    }

    pub fn submit_path(&mut self) {
        use crate::views::breadcrumbs::PathError;
        let Some(pane) = self.workspace.active_pane() else {
            return;
        };
        let Some(edit) = self
            .shell
            .active_toolbar()
            .and_then(|b| b.path.editing.as_ref())
        else {
            return;
        };
        let text = edit.text.text.clone();
        let path = self.home.as_ref().map_or_else(
            || PathBuf::from(&text),
            |home| nav::expand_home(Path::new(&text), home),
        );
        // A relative path hangs from the folder shown, or from the personal folder on the
        // home page.
        let base = pane.nav.current.folder().or(self.home.as_deref());
        let path = nav::normalize_path(&base.map_or(path.clone(), |base| base.join(&path)));
        let id = pane.id;
        match rune::task::spawn_reply("validate-path", self.wake.clone(), move || {
            let error = match path.metadata() {
                Ok(m) if m.is_dir() => PathError::None,
                found => {
                    if let Some(place) = cajonera_core::archive::locate(&path) {
                        return (id, text, place, PathError::None);
                    }
                    if found.is_ok() {
                        PathError::NotFolder
                    } else {
                        PathError::NotFound
                    }
                }
            };
            (id, text, Location::Folder(path), error)
        }) {
            Ok(reply) => self.path_check = Some(reply),
            Err(error) => self.push_toast(ToastLevel::Error, error.to_string()),
        }
    }

    pub fn finish_path_check(&mut self) -> bool {
        let Some(result) = self.path_check.as_mut().and_then(|job| job.take()) else {
            return false;
        };
        self.path_check = None;
        let (pane, text, path, error) = match result {
            Ok(data) => data,
            Err(e) => {
                self.push_toast(ToastLevel::Error, e.to_string());
                return true;
            }
        };
        if self.active_pane_id() != Some(pane) {
            return false;
        }
        let Some(bar) = self.shell.active_toolbar_mut() else {
            return false;
        };
        let Some(edit) = bar.path.editing.as_mut() else {
            return false;
        };
        if edit.text.text != text {
            return false;
        }
        if error == crate::views::breadcrumbs::PathError::None {
            bar.path.editing = None;
            self.open_path(pane, path, true);
        } else {
            edit.error = error;
        }
        true
    }

    pub fn cancel_path_edit(&mut self) {
        self.path_completion.cancel();
        self.path_check = None;
        for pane in &mut self.shell.panes {
            pane.toolbar.path.editing = None;
        }
    }

    /// Close the Layouts popover in both pinned (overflow) and hover modes.
    pub fn close_layouts(&mut self) {
        self.shell.overlays.layouts_open = false;
        self.layouts_hover.clear();
    }

    /// Remember the action executed on a direct click of the toolbar Layouts button.
    pub fn set_default_layout_action(
        &mut self,
        action: cajonera_core::config::DefaultLayoutAction,
    ) {
        self.default_layout_action = action;
        for pane in &mut self.shell.panes {
            pane.toolbar.default_layout_action = action;
        }
        if let Some(file) = self.config.as_mut()
            && file.config().views.default_layout_action != action
        {
            file.config_mut().views.default_layout_action = action;
            self.save_config();
        }
    }

    /// Execute the remembered default action of the toolbar Layouts button.
    pub fn apply_default_layout_action(&mut self) {
        use cajonera_core::config::DefaultLayoutAction;
        use cajonera_core::session::LayoutPreset;
        match self.default_layout_action {
            DefaultLayoutAction::SplitRight => {
                self.split_pane(cajonera_core::SplitAxis::Horizontal);
            }
            DefaultLayoutAction::SplitDown => {
                self.split_pane(cajonera_core::SplitAxis::Vertical);
            }
            DefaultLayoutAction::Single => self.apply_layout_preset(LayoutPreset::Single),
            DefaultLayoutAction::DualVertical => {
                let current = self.workspace.root().and_then(LayoutPreset::detect);
                if current != Some(LayoutPreset::DualVertical) {
                    self.apply_layout_preset(LayoutPreset::DualVertical);
                }
            }
            DefaultLayoutAction::ThreePanes => {
                let current = self.workspace.root().and_then(LayoutPreset::detect);
                if current != Some(LayoutPreset::ThreePanes) {
                    self.apply_layout_preset(LayoutPreset::ThreePanes);
                }
            }
            DefaultLayoutAction::QuadGrid => {
                let current = self.workspace.root().and_then(LayoutPreset::detect);
                if current != Some(LayoutPreset::QuadGrid) {
                    self.apply_layout_preset(LayoutPreset::QuadGrid);
                }
            }
        }
    }

    pub fn toggle_overflow(&mut self) {
        self.close_layouts();
        let currently_open = self
            .shell
            .panes
            .iter()
            .find(|view| view.active)
            .is_some_and(|view| view.toolbar.overflow_open);
        for view in &mut self.shell.panes {
            view.toolbar.overflow_open = view.active && !currently_open;
        }
    }

    pub fn toggle_breadcrumb_overflow(&mut self) {
        if let Some(view) = self.shell.panes.iter_mut().find(|view| view.active) {
            view.toolbar.path.overflow_open = !view.toolbar.path.overflow_open;
        }
    }

    pub fn cancel_operation(&mut self, id: u64) {
        self.send(Command::CancelOp {
            id: cajonera_core::OpId(id),
        });
    }

    pub fn finish_waiting_operation(&mut self, id: u64) {
        self.send(Command::FinishWaitingOp {
            id: cajonera_core::OpId(id),
        });
    }
}

impl FilesHost for AppState {
    fn rename_editor(&self, path: &Path) -> Option<rune::El> {
        crate::views::shell::rename_editor(self, path)
    }

    fn rename_overflow(&self) -> f32 {
        crate::views::shell::rename_overflow(self)
    }

    fn entry_tags(&self, path: &Path) -> Vec<crate::views::files::EntryTag> {
        let named = self.tag_names();
        self.tags
            .library
            .tags_for(path)
            .into_iter()
            .filter_map(|tag| {
                Some(crate::views::files::EntryTag {
                    color: crate::theme::Color::parse_hex(&tag.color)?,
                    name: named.then(|| tag.name.clone()),
                })
            })
            .collect()
    }

    fn thumbnail(&self, entry: &FileEntry) -> Option<crate::views::files::Thumbnail> {
        // The drawer keeps its own: its items may be in folders no pane shows.
        // So does a drag that left its tab.
        self.files()
            .thumbnail(entry)
            .or_else(|| self.carried_drag()?.thumbnail(&entry.path()))
            .or_else(|| {
                let pixels = self.drawer.thumbnail(&entry.path())?;
                Some(crate::views::files::Thumbnail(pixels))
            })
    }

    fn carried_drag(&self) -> Option<&crate::files_drag::Carried> {
        self.drag.carried.as_ref()
    }

    fn drag_entries(&self) -> &[FileEntry] {
        match self.carried_drag() {
            Some(carried) => &carried.entries,
            None => self.source_entries(),
        }
    }

    fn drag_hover_target(
        &mut self,
        target: &Path,
        anchor: &str,
        parent_level: Option<usize>,
        spring: bool,
        over: bool,
        tx: &mut Tx,
    ) {
        crate::files_drag::hover(self, target, anchor, parent_level, spring, over, tx);
    }

    fn drag_drop_target(
        &mut self,
        payload: &crate::files_drag::FileDrag,
        target: &Path,
        copy: bool,
        _tx: &mut Tx,
    ) {
        crate::files_drag::drop_on_target(self, payload, target, copy);
    }

    fn single_click(&self) -> bool {
        AppState::single_click(self)
    }

    fn name_clicks(&self) -> bool {
        AppState::name_clicks(self)
    }

    fn clicked(&mut self, path: &Path, can_rename: bool, tx: &mut Tx) {
        let Some(pane) = self.active_pane_id() else {
            self.entry_click = None;
            return;
        };
        if self.single_click() && tx.mods() == rune::Mods::NONE {
            self.inactive_click = None;
            self.entry_click = None;
            FilesHost::open_path(self, path, tx);
            return;
        }
        let opened = self
            .inactive_click
            .take()
            .is_some_and(|(clicked_pane, clicked, at)| {
                clicked_pane == pane
                    && clicked == path
                    && at.elapsed() <= Duration::from_millis(500)
            });
        if opened {
            self.entry_click = None;
            FilesHost::open_path(self, path, tx);
            return;
        }
        if can_rename && self.rename_from_slow_click(pane, path, tx) {
            self.entry_click = None;
            return;
        }
        self.note_entry_click(pane, path, tx.mods());
    }

    fn reveal_entry(
        &mut self,
        pane: u32,
        path: &Path,
        is_dir: bool,
        menu: Option<(f32, f32)>,
        tx: &mut Tx,
    ) {
        self.reveal_in_columns(PaneId(pane), path, is_dir, menu, tx);
        if menu.is_none() {
            if !is_dir && self.single_click() && tx.mods() == rune::Mods::NONE {
                self.open_item(PaneId(pane), path, false);
            } else if let Some(files) = self.pane_files_mut(pane) {
                files.columns.note_press(path, is_dir, tx.press_point());
            }
        }
    }

    fn open_entry(&mut self, path: &Path, is_dir: bool, _tx: &mut Tx) {
        if let Some(pane) = self.active_pane_id() {
            self.open_item(pane, path, is_dir);
        }
    }

    fn leave_folder(&mut self, tx: &mut Tx) {
        self.leave_column(tx);
    }

    fn enter_selected(&mut self, tx: &mut Tx) {
        self.enter_column(tx);
    }

    fn quick_preview(&mut self, tx: &mut Tx) -> bool {
        if self.shell.overlays.name_dialog.is_some() || self.shell.overlays.batch_rename.is_some() {
            return false;
        }
        let Some(entry) = self.selected_entry() else {
            return false;
        };
        if entry.kind != cajonera_core::EntryKind::File || self.active_archive().is_some() {
            return false;
        }
        if let Some(pane) = self.active_pane_id()
            && let Some((root, original)) = self.secret_of(pane, &entry.path())
        {
            // Decrypt into the protected cache first; the preview opens
            // when SecretEntryReady arrives (see poll).
            self.touch_secret(pane);
            self.pending_secret_preview.insert(pane, original.clone());
            self.send(Command::SecretOpenEntry {
                pane,
                root,
                original,
                preview: true,
                app: None,
                config_home: None,
            });
            return true;
        }
        self.quick_preview = Some(entry.path());
        self.preview_zoom = Default::default();
        self.preview_pan = None;
        tx.focus_when_shown("quick-preview/close", false);
        true
    }

    fn preview_text(&self, entry: &FileEntry) -> Option<String> {
        self.preview.text_for(entry)
    }

    fn drag_session_started(&mut self, payload: &crate::files_drag::FileDrag, tx: &mut Tx) {
        crate::files_drag::start_drag(self, payload, tx);
    }

    fn drag_session_ended(&mut self, _outcome: rune::PayloadDragOutcome, tx: &mut Tx) {
        crate::files_drag::end_drag(self);
        tx.animated();
    }

    fn note_cascade_anchor(&mut self, key: &str, rect: [f32; 4]) {
        self.drag.anchor_rects.insert(key.to_owned(), rect);
    }

    fn note_cascade_viewport(&mut self, rect: [f32; 4]) {
        // Viewport right edge in window points, plus the inspector (and its
        // divider) when one is docked past the panes.
        let mut width = rect[0] + rect[2];
        if self.shell.inspector_open && !self.shell.narrow {
            width += 8.0 + self.shell.inspector_width;
        }
        self.drag.window_w = width;
    }

    fn folder_size(&self, path: &Path) -> Option<String> {
        (crate::folder_sizes::mode(self) != cajonera_core::config::FolderSizes::Off
            && self.search.is_none())
        .then(|| self.folder_sizes.label(path))
    }

    fn request_size(&mut self, path: PathBuf) {
        self.folder_sizes.request(path);
    }

    fn track_sizes(&self) -> bool {
        crate::folder_sizes::mode(self) == cajonera_core::config::FolderSizes::Smart
            || self.folder_sizes.started()
    }

    fn pane_id(&self) -> u32 {
        self.active_pane_id().map_or(0, |pane| pane.0)
    }

    fn focus_pane(&mut self, pane: u32, tx: &mut Tx) {
        if self.active_pane_id() != Some(PaneId(pane)) {
            tx.animated();
            crate::views::shell::activate_pane(self, pane);
        }
    }

    fn background_press(&mut self, pane: u32, tx: &mut Tx) -> bool {
        self.handle_background_press(PaneId(pane), tx)
    }

    fn background_double_click(&self) -> bool {
        self.background_double_click_action() != cajonera_core::config::BackgroundDoubleClick::None
    }

    fn pane_files_mut(&mut self, pane: u32) -> Option<&mut FilesState> {
        self.files.get_mut(&PaneId(pane)).map(FilesPane::files_mut)
    }

    fn pane_drag_source(el: rune::El, pane: u32, path: &Path) -> rune::El {
        crate::views::shell::pane_drag_source(el, PaneId(pane), path)
    }

    fn files(&self) -> &FilesState {
        self.files_pane()
            .map(FilesPane::files)
            .unwrap_or(&self.files_fallback)
    }

    fn files_mut(&mut self) -> &mut FilesState {
        self.files_pane_mut().files_mut()
    }

    fn entries(&self) -> &[FileEntry] {
        self.files_pane().map(FilesPane::entries).unwrap_or(&[])
    }

    fn source_entries(&self) -> &[FileEntry] {
        self.files_pane()
            .map(FilesPane::source_entries)
            .unwrap_or(&[])
    }

    fn has_arrows(&self) -> bool {
        // The folders inside an archive are not on disk.
        self.files_pane().is_some_and(FilesHost::has_arrows) && self.active_archive().is_none()
    }

    fn can_open_in_place(&self) -> bool {
        self.has_arrows() && self.files_pane().is_some_and(FilesHost::can_open_in_place)
    }

    fn is_open_in_place(&self, path: &Path) -> bool {
        self.files_pane()
            .is_some_and(|pane| pane.is_open_in_place(path))
    }

    fn open_in_place_level(&self, path: &Path) -> usize {
        self.files_pane()
            .map_or(0, |pane| pane.open_in_place_level(path))
    }

    fn toggle_in_place(&mut self, path: &Path, tx: &mut Tx) {
        self.files_pane_mut().toggle_in_place(path, tx);
        // Rune caps how fast rows travel: closing a folder would take half a second, while
        // opening one shows its rows at once.
        tx.instant();
        tx.request_poll();
    }

    fn filter_query(&self) -> Option<&str> {
        self.files_pane().and_then(|pane| pane.filter_query())
    }

    fn palette(&self) -> crate::theme::Palette {
        self.appearance().palette()
    }

    fn view_focused(&self) -> bool {
        self.active_pane_id().is_some()
    }

    fn open_path(&mut self, path: &Path, _tx: &mut Tx) {
        self.dismiss_click_rename(path);
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        // The kind comes from the listing already in memory: a stat here could
        // block on a slow or network filesystem.
        let is_dir = self.entry_kind(path) == Some(cajonera_core::EntryKind::Dir);
        self.open_item(pane, path, is_dir);
    }

    fn open_folder_in_new_tab(&mut self, path: &Path, tx: &mut Tx) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        if let Some(place) = self.place_of(pane, path, true) {
            self.exit_virtual_views();
            crate::views::shell::open_in_new_tab(self, place);
            crate::views::shell::focus_listing_after_click(self, tx);
        }
    }

    fn toggle_grid_section(&mut self, section: usize, dir: bool) {
        self.files_pane_mut().toggle_grid_section(section, dir);
    }

    fn enter_kind(&mut self, kind: crate::views::files::FileKind, _tx: &mut Tx) {
        self.enter_kind(kind);
    }

    fn exit_kind(&mut self, _tx: &mut Tx) {
        self.exit_kind();
    }

    fn split_mut(&mut self) -> (&mut FilesState, &[FileEntry]) {
        self.files_pane_mut().split_mut()
    }

    fn sort_requested(&mut self, by: SortBy, reverse: bool) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        let sort = SortSpec {
            by,
            reverse,
            dirs_first: self.folders_first(),
            ..SortSpec::default()
        };
        self.request_sort(pane, sort);
    }

    fn retry_listing(&mut self, _tx: &mut Tx) {
        self.reload();
    }

    fn open_parent(&mut self, _tx: &mut Tx) {
        self.up();
    }

    fn throw_fold(&self, path: &Path) -> Option<f32> {
        (self.throw.pending.is_some() && self.throw.source.as_deref() == Some(path))
            .then_some(self.throw.fold)
    }

    fn throw_art(&self) -> Option<(Pixels, Pixels)> {
        self.throw.pending.as_ref()?;
        self.throw
            .sheet_image
            .clone()
            .zip(self.throw.ball_art.clone())
    }

    fn entry_context_menu(&mut self, path: &Path, point: (f32, f32), tx: &mut Tx) {
        crate::views::shell::open_context_menu(self, Some(point), tx);
        self.throw.source = Some(path.to_owned());
    }

    fn folder_hover_changed(&mut self, path: &Path, inside: bool, tx: &mut Tx) {
        crate::folder_highlights::on_tile_hover(self, path, inside, tx);
    }

    fn folder_style(
        &self,
        path: &Path,
    ) -> crate::views::shell::icon_overrides::folder::FolderStyle {
        crate::views::shell::icon_overrides::folder::style(self, path)
    }

    fn folder_hover_open(&self, path: &Path) -> bool {
        self.active_pane_id()
            .is_some_and(|pane| self.folder_highlights.is_open(pane, path))
    }

    fn folder_highlight_pixels(&self, entry: &FileEntry) -> Vec<Pixels> {
        let Some(pane) = self.active_pane_id() else {
            return Vec::new();
        };
        self.folder_highlights
            .pixels_for(pane, &entry.path(), entry.modified, self.show_hidden)
    }

    /// Freedesktop theme icon for the entry (design §6.2): the metadata
    /// pass stores the candidate name; the raster comes from the cached
    /// theme lookup. Unresolved names fall back to the drawn placeholder.
    fn icon(&self, entry: &FileEntry, size: f32) -> Option<Pixels> {
        if entry.kind.is_dir() {
            return self.folder_icons.get(&entry.path()).cloned();
        }
        crate::theme_icons::themed_icon(entry, size, self.window.as_ref())
    }
}
// ---- helpers -------------------------------------------------------------------------

/// Whether `files`, read back from the system clipboard, are `sources`. Publishing respells
/// some Windows paths, so the originals cannot be compared directly.
pub(crate) fn published_as(sources: &[PathBuf], files: &[PathBuf]) -> bool {
    sources.len() == files.len()
        && sources
            .iter()
            .zip(files)
            .all(|(source, file)| crate::views::shell::clipboard_uri_path(source) == *file)
}

/// Clipboard paste into `directory`: a copy, or a move for a cut.
fn paste_request(clipboard: &ClipboardState, directory: PathBuf) -> Option<FsOpRequest> {
    if clipboard.is_empty() {
        return None;
    }
    Some(FsOpRequest {
        sources: clipboard.sources.clone(),
        destination: Destination::IntoDir(directory),
        kind: if clipboard.cut {
            OpKind::Move
        } else {
            OpKind::Copy
        },
        options: Default::default(),
    })
}

/// An in-place operation (trash, delete) over `sources` inside `directory`.
fn selection_request(
    kind: OpKind,
    sources: Vec<PathBuf>,
    directory: PathBuf,
) -> Option<FsOpRequest> {
    if sources.is_empty() {
        return None;
    }
    Some(FsOpRequest {
        sources,
        destination: Destination::IntoDir(directory),
        kind,
        options: Default::default(),
    })
}

/// A file name the UI can hand to the core: non-empty, not a dot entry and free of
/// separators or NUL. The core validates again before touching the disk.
pub(crate) fn valid_entry_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

fn rename_request(path: &Path, name: &str) -> FsOpRequest {
    let target = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(name);
    FsOpRequest {
        sources: vec![path.to_path_buf()],
        destination: Destination::Replace(target),
        kind: OpKind::Rename,
        options: Default::default(),
    }
}

fn create_request(directory: &Path, name: &str, kind: OpKind) -> Option<FsOpRequest> {
    if !valid_entry_name(name) {
        return None;
    }
    let target = directory.join(name);
    Some(FsOpRequest {
        sources: vec![target.clone()],
        destination: Destination::Replace(target),
        kind,
        options: Default::default(),
    })
}

/// Destination roots of one operation, for watcher self-event suppression.
fn op_roots(request: &FsOpRequest) -> Vec<PathBuf> {
    if matches!(request.kind, OpKind::Trash | OpKind::Delete) {
        // These act on every source in place: guard each source's folder.
        let mut roots: Vec<PathBuf> = Vec::new();
        for source in &request.sources {
            if let Some(parent) = source
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                && !roots.iter().any(|root| root == parent)
            {
                roots.push(parent.to_path_buf());
            }
        }
        return roots;
    }
    match &request.destination {
        Destination::IntoDir(dir) => vec![dir.clone()],
        // A replace touches the target and its siblings (temp files, directory
        // mtime): guard the containing directory. External changes under it are
        // reconciled by the one rescan emitted when the registration ends.
        Destination::Replace(path) => vec![
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(path)
                .to_path_buf(),
        ],
        Destination::Targets(targets) => {
            let mut roots: Vec<PathBuf> = Vec::new();
            for path in request.sources.iter().chain(targets.iter()) {
                if let Some(parent) = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    && !roots.iter().any(|root| root == parent)
                {
                    roots.push(parent.to_path_buf());
                }
            }
            roots
        }
    }
}

fn content_state(state: &ListingState, has_rows: bool) -> PaneLoadState {
    match state {
        ListingState::Loading | ListingState::Streaming => PaneLoadState::Loading,
        ListingState::Complete => {
            if has_rows {
                PaneLoadState::Ready
            } else {
                PaneLoadState::Empty
            }
        }
        ListingState::Failed => PaneLoadState::Failed,
    }
}

/// OS window title for a location: its label plus the product name, so
/// Alt-Tab and the taskbar name the open folder. The root keeps `/`, as the path bar
/// shows it.
fn window_title_for(location: &Location, home: Option<&Path>) -> String {
    let label = match location {
        Location::Home => t("home.title"),
        Location::Folder(path) if home.is_some_and(|home| nav::same_location(path, home)) => {
            t("nav.home")
        }
        location => session::tab_title(location),
    };
    if label.is_empty() {
        "Cajonera".to_owned()
    } else {
        format!("{label} — Cajonera")
    }
}

/// Whether a view draws its entries at a size the user can change.
pub fn has_icon_size(view: ViewMode) -> bool {
    matches!(view, ViewMode::Grid | ViewMode::Photos)
}

fn segments(path: &Path, home: Option<&Path>) -> Vec<Segment> {
    nav::breadcrumbs(path, home)
        .into_iter()
        .map(|crumb| Segment {
            id: crumb.path.display().to_string(),
            label: crumb.label.clone(),
            home: crumb.label == "~",
            current: crumb.path == path,
            path: crumb.path.display().to_string(),
            location: None,
        })
        .collect()
}

/// Columns and Photos read folders and pictures straight from the disk.
fn works_in_archives(view: ViewMode) -> bool {
    !matches!(view, ViewMode::Columns | ViewMode::Photos)
}

/// The view `pane` is drawn with. Its own comes back when it leaves the archive.
fn shown_view(pane: &PaneState) -> ViewMode {
    match pane.view {
        view if !pane.nav.current.is_archive() || works_in_archives(view) => view,
        ViewMode::Photos => ViewMode::Grid,
        _ => ViewMode::Details,
    }
}

fn archive_segments(archive: &Path, inner: &Path, home: Option<&Path>) -> Vec<Segment> {
    let mut out = archive
        .parent()
        .map(|parent| segments(parent, home))
        .unwrap_or_default();
    for segment in &mut out {
        segment.current = false;
    }
    // The archive itself and every folder on the way to `inner`.
    let mut parts: Vec<&Path> = inner.ancestors().collect();
    parts.reverse();
    out.extend(parts.into_iter().map(|part| {
        let full = archive.join(part);
        let label = if part.as_os_str().is_empty() {
            archive.file_name()
        } else {
            part.file_name()
        };
        let path = if part.as_os_str().is_empty() {
            archive.display().to_string()
        } else {
            full.display().to_string()
        };
        Segment {
            id: path.clone(),
            label: label.map_or_else(
                || path.clone(),
                |label| label.to_string_lossy().into_owned(),
            ),
            path,
            location: Some(Location::in_archive(archive, part)),
            current: part == inner,
            home: false,
        }
    }));
    out
}

fn secret_segments(root: &Path, inner: &Path, home: Option<&Path>) -> Vec<Segment> {
    let mut out = root
        .parent()
        .map(|parent| segments(parent, home))
        .unwrap_or_default();
    for segment in &mut out {
        segment.current = false;
    }
    let mut parts: Vec<&Path> = inner.ancestors().collect();
    parts.reverse();
    out.extend(parts.into_iter().map(|part| {
        let label = if part.as_os_str().is_empty() {
            root.file_name()
        } else {
            part.file_name()
        };
        let path = if part.as_os_str().is_empty() {
            root.display().to_string()
        } else {
            root.join(part).display().to_string()
        };
        Segment {
            id: path.clone(),
            label: label.map_or_else(
                || path.clone(),
                |label| label.to_string_lossy().into_owned(),
            ),
            path,
            location: Some(Location::in_secret(root, part)),
            current: part == inner,
            home: false,
        }
    }));
    out
}

fn toolbar_view(mode: ViewMode) -> ToolbarViewMode {
    match mode {
        ViewMode::Details => ToolbarViewMode::Details,
        ViewMode::List => ToolbarViewMode::List,
        ViewMode::Grid => ToolbarViewMode::Icons,
        ViewMode::Photos => ToolbarViewMode::Photos,
        ViewMode::Columns => ToolbarViewMode::Columns,
    }
}

/// Default sort spec from the user configuration.
pub fn sort_from_config(config: &cajonera_core::config::Config) -> SortSpec {
    let by = match config.views.default_sort {
        cajonera_core::config::SortKey::Name => SortBy::Name,
        cajonera_core::config::SortKey::Size => SortBy::Size,
        cajonera_core::config::SortKey::Type => SortBy::Type,
        cajonera_core::config::SortKey::Modified => SortBy::Modified,
        cajonera_core::config::SortKey::Extension => SortBy::Extension,
        cajonera_core::config::SortKey::Created => SortBy::Created,
        cajonera_core::config::SortKey::Accessed => SortBy::Accessed,
        cajonera_core::config::SortKey::Permissions => SortBy::Permissions,
        cajonera_core::config::SortKey::Owner => SortBy::Owner,
        cajonera_core::config::SortKey::Group => SortBy::Group,
    };
    SortSpec {
        by,
        dirs_first: config.appearance.folders_first,
        natural: true,
        reverse: matches!(
            config.views.default_sort_direction,
            cajonera_core::config::SortDirection::Desc
        ),
    }
}

/// Session restore mode from the user configuration.
pub fn restore_mode(config: &cajonera_core::config::Config) -> SessionRestoreMode {
    match config.general.session_restore {
        ConfigSessionRestore::Last => SessionRestoreMode::Last,
        ConfigSessionRestore::HomePage
        | ConfigSessionRestore::Home
        | ConfigSessionRestore::Devices
        | ConfigSessionRestore::Folder => SessionRestoreMode::Home,
    }
}

/// The user's home directory, from the platform environment.
pub fn home_dir() -> Option<PathBuf> {
    let vars: &[&str] = if cfg!(windows) {
        &["USERPROFILE", "HOME"]
    } else {
        &["HOME", "USERPROFILE"]
    };
    vars.iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

// ---- off-thread session persistence ------------------------------------------------

#[derive(Default)]
struct SaverState {
    pending: Option<SessionSnapshot>,
    /// Fingerprint of the last written snapshot, so an unchanged workspace never
    /// rewrites the file.
    last_saved: Option<String>,
    revision: u64,
    stop: bool,
}

/// Stable comparison key for a snapshot (the model has no PartialEq).
fn fingerprint(snapshot: &SessionSnapshot) -> Option<String> {
    toml::to_string(snapshot).ok()
}

/// Debounced session writer: the UI only replaces one slot; the thread waits for a
/// quiet period, writes atomically and never rewrites an unchanged snapshot.
pub struct SessionSaver {
    slot: Arc<(Mutex<SaverState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl SessionSaver {
    pub fn start(store: SessionStore, debounce: Duration) -> Self {
        let slot = Arc::new((Mutex::new(SaverState::default()), Condvar::new()));
        let thread_slot = Arc::clone(&slot);
        let thread = std::thread::Builder::new()
            .name("cajonera-session-save".to_owned())
            .spawn(move || saver_loop(store, debounce, thread_slot))
            .ok();
        Self { slot, thread }
    }

    /// Queue the latest snapshot; a newer one replaces it.
    pub fn schedule(&self, snapshot: SessionSnapshot) {
        let (lock, condvar) = &*self.slot;
        let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
        // Replace even a pending change that takes us back to the last saved
        // snapshot. Fingerprinting and deduplication happen on the writer.
        state.pending = Some(snapshot);
        state.revision = state.revision.wrapping_add(1);
        condvar.notify_one();
    }
}

impl Drop for SessionSaver {
    fn drop(&mut self) {
        {
            let (lock, condvar) = &*self.slot;
            let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
            state.stop = true;
            condvar.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn saver_loop(store: SessionStore, debounce: Duration, slot: Arc<(Mutex<SaverState>, Condvar)>) {
    loop {
        let snapshot = {
            let (lock, condvar) = &*slot;
            let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
            while state.pending.is_none() && !state.stop {
                state = condvar
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if state.pending.is_none() {
                return;
            }
            if !state.stop {
                // Debounce: restart the window whenever a newer snapshot arrives.
                let mut deadline = Instant::now() + debounce;
                let mut seen = state.revision;
                loop {
                    let now = Instant::now();
                    if now >= deadline || state.stop {
                        break;
                    }
                    let (next, _) = condvar
                        .wait_timeout(state, deadline - now)
                        .unwrap_or_else(|error| error.into_inner());
                    state = next;
                    if state.revision != seen {
                        seen = state.revision;
                        deadline = Instant::now() + debounce;
                    }
                }
            }
            match state.pending.take() {
                Some(snapshot) => {
                    let fingerprint = fingerprint(&snapshot);
                    if fingerprint.is_some() && state.last_saved == fingerprint {
                        None
                    } else {
                        Some((snapshot, fingerprint))
                    }
                }
                None => None,
            }
        };
        if let Some((snapshot, fingerprint)) = snapshot {
            match store.save(&snapshot) {
                Ok(()) => {
                    let (lock, _) = &*slot;
                    let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
                    state.last_saved = fingerprint;
                }
                Err(error) => tracing::warn!(%error, "could not save the session"),
            }
        }
    }
}

/// Session debounce used by the saver (re-exported for app wiring and tests).
pub const SAVER_DEBOUNCE: Duration = SESSION_DEBOUNCE;

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_pane(path: &Path) -> (AppState, PaneId) {
        let mut workspace = Workspace::new();
        workspace.open_tab(path, ViewMode::Details);
        let pane = workspace.active_pane().map(|pane| pane.id).unwrap();
        (
            AppState {
                workspace,
                ..AppState::default()
            },
            pane,
        )
    }

    #[test]
    fn window_title_follows_the_active_folder() {
        crate::i18n::set_language(crate::i18n::Locale::En);
        let prd = "Cajoner\u{61}";
        // Nested folder: its basename (the tab label) plus the product name.
        let (mut state, pane) = state_with_pane(Path::new("/home/user/Documents/docs"));
        state.home = Some(PathBuf::from("/home/user"));
        assert_eq!(state.window_title(), format!("docs — {prd}"));
        // The personal folder and the home page have names of their own.
        state.open_path(pane, PathBuf::from("/home/user"), true);
        assert_eq!(state.window_title(), format!("Home Folder — {prd}"));
        state.open_path(pane, Location::Home, true);
        assert_eq!(state.window_title(), format!("Home — {prd}"));
        // The root keeps the path-bar label.
        let root = std::env::current_dir()
            .unwrap()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        state.open_path(pane, root.clone(), true);
        assert_eq!(state.window_title(), format!("{} — {prd}", root.display()));
        // No folder at all: the plain product name (the AppSpec fallback).
        assert_eq!(AppState::default().window_title(), prd);
    }

    #[test]
    fn window_title_follows_tab_switch_and_split_focus() {
        let (mut state, _pane) = state_with_pane(Path::new("/work/alpha"));
        state
            .workspace
            .open_tab(Path::new("/work/beta"), ViewMode::Details);
        assert_eq!(state.window_title(), "beta — Cajoner\u{61}");
        assert!(state.workspace.activate_tab(0));
        assert_eq!(state.window_title(), "alpha — Cajoner\u{61}");
        // Splitting focuses the new pane; moving focus back retitles again.
        state
            .workspace
            .split_active(
                cajonera_core::SplitAxis::Horizontal,
                0.5,
                Path::new("/work/gamma"),
                ViewMode::Details,
            )
            .expect("split");
        assert_eq!(state.window_title(), "gamma — Cajoner\u{61}");
        state.workspace.focus_next_pane();
        assert_eq!(state.window_title(), "alpha — Cajoner\u{61}");
    }

    #[test]
    fn window_title_ignores_search_and_syncs_only_on_change() {
        let (mut state, pane) = state_with_pane(Path::new("/work/alpha"));
        let mut tx = Tx::default();
        assert!(state.sync_window_title(&mut tx));
        assert!(
            !state.sync_window_title(&mut tx),
            "an unchanged folder is not resent to the window"
        );
        // Search mode is not a folder change: the title stays with the pane.
        state.search = Some(SearchUi::new(
            SearchId(1),
            Generation(1),
            "needle".into(),
            PathBuf::from("/elsewhere"),
        ));
        assert_eq!(state.window_title(), "alpha — Cajoner\u{61}");
        assert!(!state.sync_window_title(&mut tx));
        // Navigating the active pane does retitle.
        state.open_path(pane, PathBuf::from("/work/beta"), true);
        assert!(state.sync_window_title(&mut tx));
        assert_eq!(
            state.last_window_title.as_deref(),
            Some("beta — Cajoner\u{61}")
        );
    }

    #[test]
    fn navigation_keeps_back_and_forward_history() {
        let start = std::env::temp_dir().join("cajonera-nav-start");
        let a = std::env::temp_dir().join("cajonera-nav-a");
        let b = std::env::temp_dir().join("cajonera-nav-b");
        let (mut state, pane) = state_with_pane(&start);

        state.open_path(pane, a.clone(), true);
        state.open_path(pane, b.clone(), true);
        state.back();
        assert_eq!(
            state.pane(pane).unwrap().nav.current,
            nav::normalize_path(&a)
        );
        state.forward();
        assert_eq!(
            state.pane(pane).unwrap().nav.current,
            nav::normalize_path(&b)
        );
        // Navigating after going back truncates the forward stack.
        state.back();
        state.open_path(pane, start.clone(), true);
        assert!(!state.histories[&pane].can_forward());
    }

    fn file_entry(id: u32, path: PathBuf) -> FileEntry {
        FileEntry {
            readonly: false,
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).1,
            kind: cajonera_core::EntryKind::File,
            hidden: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Pending,
            extra: None,
        }
    }

    #[test]
    fn toolbar_query_filters_the_active_pane_and_is_exposed() {
        let dir = std::env::temp_dir().join("cajonera-filter-test");
        let (mut state, pane) = state_with_pane(&dir);
        let entries = vec![
            file_entry(0, dir.join("alpha.txt")),
            file_entry(1, dir.join("beta.txt")),
        ];
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(dir, entries);
        state.files.insert(pane, files);
        state.shell.panes = vec![crate::views::shell::PaneView {
            id: pane.0,
            ..Default::default()
        }];

        state.shell.panes[0].toolbar.search.query.text = "beta".into();
        state.apply_filter();
        assert_eq!(state.files_pane().unwrap().entries().len(), 1);
        assert_eq!(state.files_pane().unwrap().filter_query(), Some("beta"));

        // Clearing the field restores the whole listing.
        state.shell.panes[0].toolbar.search.query.text.clear();
        state.apply_filter();
        assert_eq!(state.files_pane().unwrap().entries().len(), 2);
        assert_eq!(state.files_pane().unwrap().filter_query(), None);
    }

    #[test]
    fn session_saver_flushes_pending_snapshot_on_drop() {
        let mut root = std::env::temp_dir();
        root.push(format!(
            "cajonera-saver-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        let store = SessionStore::new(root.join("session.toml"));

        // A long debounce: only the drop path can write before the assertion.
        let saver = SessionSaver::start(store.clone(), Duration::from_secs(60));
        saver.schedule(SessionSnapshot::default());
        drop(saver);

        assert!(store.load().snapshot.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn show_hidden_updates_every_visible_pane_and_relists() {
        let dir = std::env::temp_dir().join("cajonera-hidden-test");
        let (mut state, first) = state_with_pane(&dir);
        let second = state
            .workspace
            .split_active(
                cajonera_core::SplitAxis::Horizontal,
                0.5,
                &dir,
                ViewMode::Details,
            )
            .expect("second pane");
        state.sync_shell();

        state.set_show_hidden(true);
        assert!(state.show_hidden);
        for pane in [first, second] {
            assert!(state.pane(pane).unwrap().dir.show_hidden);
            assert!(
                state.pane_generations.contains_key(&pane),
                "pane {pane:?} was not re-listed"
            );
            assert!(
                state.files.contains_key(&pane),
                "pane {pane:?} did not mount"
            );
        }
        let generation = state.pane_generations[&first];
        state.set_show_hidden(false);
        assert!(!state.pane(first).unwrap().dir.show_hidden);
        assert!(state.pane_generations[&first] > generation);
        assert!(state.session_dirty);
    }

    #[test]
    fn sort_request_is_authoritative_for_pane_view_and_session() {
        let dir = std::env::temp_dir().join("cajonera-sort-test");
        let (mut state, pane) = state_with_pane(&dir);
        state
            .files
            .insert(pane, FilesPane::new(crate::theme::Appearance::Dark));
        let sort = SortSpec {
            by: SortBy::Size,
            reverse: true,
            ..SortSpec::default()
        };

        state.request_sort(pane, sort);

        let persisted = state.pane(pane).unwrap().dir.sort;
        assert_eq!(persisted.by, SortBy::Size);
        assert!(persisted.reverse);
        let mounted = state.files[&pane].sort();
        assert_eq!(mounted.by, SortBy::Size);
        assert!(mounted.reverse);
        assert!(state.session_dirty);
    }

    #[test]
    fn recursive_filters_retain_unmatched_batches_and_restore_order() {
        use crate::views::files::filter::FilterAction;
        let root = std::env::temp_dir();
        let (mut state, pane) = state_with_pane(&root);
        state
            .files
            .insert(pane, FilesPane::new(crate::theme::Appearance::Dark));
        state.search = Some(SearchUi::new(
            SearchId(1),
            Generation(1),
            "a".into(),
            root.clone(),
        ));
        let hit = |name: &str| cajonera_core::SearchHit {
            path: root.join("nested").join(name),
            name: name.into(),
            kind: cajonera_core::EntryKind::File,
            score: 1,
            metadata: None,
            hidden: false,
        };
        state.push_search_hits(SearchId(1), Generation(1), vec![hit("a.pdf"), hit("a.JPG")]);
        state.change_filter(FilterAction::ToggleExtension("jpg".into()));
        state.push_search_hits(
            SearchId(1),
            Generation(1),
            vec![hit("aa.pdf"), hit("aa.jpg")],
        );
        assert_eq!(state.search_hits().len(), 2);
        assert_eq!(
            state.filter_extension_counts(),
            vec![("jpg".into(), 2), ("pdf".into(), 2)]
        );
        state.change_filter(FilterAction::Clear);
        assert_eq!(state.search_hits().len(), 4);
        assert_eq!(state.search_hits()[2].name, "aa.pdf");

        state.tags.library = cajonera_core::tags::TagLibrary::with_defaults();
        state.change_filter(FilterAction::ToggleTag("red".into()));
        assert!(state.search_hits().is_empty());
        let tagged = root.join("nested").join("aa.pdf");
        crate::views::shell::tags::toggle_tag_on_paths(&mut state, &[tagged], "red");
        assert_eq!(state.search_hits().len(), 1, "tagging updates the results");
        assert_eq!(state.search_hits()[0].name, "aa.pdf");
    }

    #[test]
    fn search_hits_are_bounded_and_exposed_to_views() {
        let (mut state, _) = state_with_pane(&std::env::temp_dir().join("cajonera-search-test"));
        state.search = Some(SearchUi::new(
            SearchId(1),
            Generation(1),
            "needle".into(),
            std::env::temp_dir().join("cajonera-search-test"),
        ));
        let hits: Vec<cajonera_core::SearchHit> = (0..(SEARCH_HIT_LIMIT + 10))
            .map(|index| cajonera_core::SearchHit {
                metadata: None,
                hidden: false,
                path: PathBuf::from(format!("hit-{index}")),
                name: format!("hit-{index}").into(),
                kind: cajonera_core::EntryKind::File,
                score: index as u32,
            })
            .collect();

        state.push_search_hits(SearchId(1), Generation(1), hits);

        assert_eq!(state.search_hits().len(), SEARCH_HIT_LIMIT);
        assert_eq!(state.search_query(), Some("needle"));
        assert!(!state.search_done());
        state.finish_search(SearchId(1), Generation(1), SearchOutcome::Cancelled);
        assert!(state.search_done());
        assert!(state.open_search_hit(0));
        assert!(!state.open_search_hit(SEARCH_HIT_LIMIT));
    }

    #[test]
    fn opening_a_folder_search_hit_navigates_the_active_pane() {
        let dir = std::env::temp_dir().join("cajonera-hit-test");
        let (mut state, pane) = state_with_pane(&dir);
        let sub = dir.join("sub");
        state.search = Some(SearchUi::with_hits(
            SearchId(1),
            Generation(1),
            "sub".into(),
            dir.clone(),
            vec![cajonera_core::SearchHit {
                metadata: None,
                hidden: false,
                path: sub.clone(),
                name: "sub".into(),
                kind: cajonera_core::EntryKind::Dir,
                score: 1,
            }],
            true,
        ));

        assert!(state.open_search_hit(0));

        assert_eq!(
            state.pane(pane).unwrap().nav.current,
            nav::normalize_path(&sub)
        );
        assert!(!state.open_search_hit(1));
    }

    struct TestWake;

    impl cajonera_core::Wake for TestWake {
        fn wake(&self) {}
    }

    fn core_state() -> AppState {
        AppState {
            core: Some(
                cajonera_core::CoreHandle::start(
                    cajonera_core::Config::default(),
                    Arc::new(TestWake),
                )
                .expect("core starts"),
            ),
            ..AppState::default()
        }
    }

    fn sample_request() -> FsOpRequest {
        FsOpRequest {
            sources: vec![PathBuf::from("a")],
            destination: Destination::IntoDir(PathBuf::from("b")),
            kind: OpKind::Copy,
            options: Default::default(),
        }
    }

    #[test]
    fn operation_ids_continue_after_a_journal_seed() {
        let mut state = core_state();
        // The seed is the first id the process may use (`next_op_id`).
        state.seed_operation_ids(42);
        assert_eq!(state.run_op(sample_request()), Some(42));
        assert_eq!(state.run_op(sample_request()), Some(43));
        assert_eq!(state.ops.len(), 2);
        // A lower seed never rewinds the counter.
        state.seed_operation_ids(10);
        assert_eq!(state.run_op(sample_request()), Some(44));
    }

    #[test]
    fn throw_outcome_trashes_only_after_a_scored_throw() {
        let directory = std::env::temp_dir().join("cajonera-throw-state-test");
        let sources = vec![directory.join("a.txt"), directory.join("b.txt")];

        let mut state = core_state();
        state.throw.pending = Some(crate::throw::PendingThrow {
            sources: sources.clone(),
            directory: directory.clone(),
        });
        state.finish_throw(crate::throw::ThrowOutcome::Cancelled);
        assert!(state.throw.pending.is_none());
        assert!(
            state.ops.is_empty(),
            "cancelling must not start an operation"
        );
        assert_eq!(state.next_op, 0);

        let mut state = core_state();
        state.throw.pending = Some(crate::throw::PendingThrow {
            sources: sources.clone(),
            directory: directory.clone(),
        });
        state.finish_throw(crate::throw::ThrowOutcome::Scored);
        assert!(state.throw.pending.is_none());
        assert_eq!(state.ops.len(), 1);
        assert_eq!(state.ops.values().next(), Some(&OpKind::Trash));
        assert_eq!(state.visible_tasks(), 0, "throw jobs have no task count");
        assert!(state.quiet_ops.contains(&1));
    }

    #[test]
    fn throw_collapse_hides_sources_until_cancelled() {
        let dir = PathBuf::from("/work/throw-collapse");
        let (mut state, pane) = state_with_pane(&dir);
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let c = dir.join("c.txt");
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(
            dir.clone(),
            vec![
                file_entry(0, a.clone()),
                file_entry(1, b.clone()),
                file_entry(2, c.clone()),
            ],
        );
        files.files_mut().selection.set_paths([b.clone()], false);
        state.files.insert(pane, files);
        state.throw.pending = Some(crate::throw::PendingThrow {
            sources: vec![b.clone()],
            directory: dir,
        });
        state.collapse_throw_sources();
        let visible: Vec<_> = state
            .files_pane()
            .unwrap()
            .entries()
            .iter()
            .map(|e| e.path())
            .collect();
        assert_eq!(visible, [a.clone(), c.clone()]);
        assert!(
            state
                .files_pane()
                .unwrap()
                .files()
                .selection
                .is_selected(&b)
        );
        state.finish_throw(crate::throw::ThrowOutcome::Cancelled);
        let visible: Vec<_> = state
            .files_pane()
            .unwrap()
            .entries()
            .iter()
            .map(|e| e.path())
            .collect();
        assert_eq!(visible, [a, b.clone(), c]);
        assert!(
            state
                .files_pane()
                .unwrap()
                .files()
                .selection
                .is_selected(&b)
        );
    }

    #[test]
    fn throw_without_an_overlay_leaves_the_selection_and_reports_unavailable() {
        let dir = std::env::temp_dir().join("cajonera-throw-no-overlay");
        let (mut state, pane) = state_with_pane(&dir);
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(dir.clone(), vec![file_entry(0, dir.join("a.txt"))]);
        files
            .files_mut()
            .selection
            .set_paths([dir.join("a.txt")], false);
        state.files.insert(pane, files);
        state.begin_throw_to_trash(None, None);
        assert!(state.throw.pending.is_none());
        assert!(state.ops.is_empty());
        assert!(!state.toasts.is_empty());
    }

    #[test]
    fn throw_kind_and_icon_follow_the_selection_and_view_entries() {
        use crate::throw::PaperKind;
        let dir = PathBuf::from("/work/throw-kind");
        let (mut state, pane) = state_with_pane(&dir);
        let pdf = dir.join("report.pdf");
        let zip = dir.join("backup.zip");
        let folder = dir.join("docs");
        let mut folder_entry = file_entry(2, folder.clone());
        folder_entry.kind = cajonera_core::EntryKind::Dir;
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(
            dir,
            vec![
                file_entry(0, pdf.clone()),
                file_entry(1, zip.clone()),
                folder_entry,
            ],
        );
        state.files.insert(pane, files);

        assert_eq!(
            state.throw_selection_kind(std::slice::from_ref(&pdf)),
            PaperKind::Pdf
        );
        assert_eq!(state.throw_selection_kind(&[zip]), PaperKind::Archive);
        assert_eq!(
            state.throw_selection_kind(std::slice::from_ref(&folder)),
            PaperKind::Folder
        );
        assert_eq!(
            state.throw_selection_kind(&[pdf.clone(), folder.clone()]),
            PaperKind::Other
        );

        let (pdf_icon, pdf_is_dir) = state.throw_source_icon(&pdf, 64.0);
        assert!(!pdf_is_dir);
        let (w, h, rgba) = pdf_icon.expect("bundled file-type icon rasterizes");
        assert!(w > 0 && h > 0 && rgba.len() == (w as usize) * (h as usize) * 4);

        let (dir_icon, dir_is_dir) = state.throw_source_icon(&folder, 64.0);
        assert!(dir_is_dir);
        assert!(dir_icon.is_some());
    }

    #[test]
    fn journal_recovery_seeds_ids_and_cleanup_needs_confirmation() {
        let root = std::env::temp_dir().join(format!(
            "cajonera-recovery-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let leftover = root.join(".cajonera-7-abc.tmp");
        std::fs::write(&leftover, b"partial").unwrap();
        let recovery = cajonera_core::fsops::JournalRecovery {
            ops: vec![cajonera_core::fsops::RecoveredOp {
                id: cajonera_core::OpId(7),
                finished: false,
                kind: "Copy".to_owned(),
                sources: Vec::new(),
                destination: None,
                files_total: None,
                bytes_total: None,
                started_at_unix_ms: 0,
                leftover_temps: vec![leftover.clone()],
                pending_renames: Vec::new(),
            }],
            max_op_id: 7,
        };

        let mut state = AppState::default();
        state.install_journal_recovery(recovery);
        assert_eq!(state.next_op, 8, "the next id follows the recovered max");
        assert_eq!(state.recovered_operations().len(), 1);
        assert_eq!(state.journal_cleanup_candidates(), vec![leftover.clone()]);

        // Confirmation is required: nothing is deleted without a request.
        assert_eq!(state.confirm_journal_cleanup(), (0, 0));
        assert!(leftover.exists());
        assert!(state.request_journal_cleanup());
        state.cancel_journal_cleanup();
        assert_eq!(state.confirm_journal_cleanup(), (0, 0));
        assert!(leftover.exists());

        assert!(state.request_journal_cleanup());
        let (removed, cleared) = state.confirm_journal_cleanup();
        assert_eq!(removed, 1);
        assert_eq!(cleared, 0, "no state directory is wired in this state");
        assert!(!leftover.exists());
        assert!(state.recovered_operations().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dismiss_journal_recovery_clears_clean_records_only() {
        let root = std::env::temp_dir().join(format!(
            "cajonera-dismiss-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        let paths = cajonera_core::config::Paths::with_roots(
            root.join("config"),
            root.join("state"),
            root.join("cache"),
        );
        let op_id = cajonera_core::OpId(9);
        {
            let mut journal =
                cajonera_core::fsops::Journal::open(paths.state_dir(), op_id).expect("journal");
            let request = cajonera_core::FsOpRequest {
                sources: vec![root.join("a.txt")],
                destination: cajonera_core::Destination::IntoDir(root.clone()),
                kind: cajonera_core::OpKind::Copy,
                options: Default::default(),
            };
            journal.record(&cajonera_core::fsops::JournalRecord::start(
                op_id,
                &request.kind,
                &request,
                None,
                None,
            ));
        }

        // With leftovers present, direct dismiss refuses to act.
        let leftover = root.join(".cajonera-9.tmp");
        std::fs::write(&leftover, b"partial").unwrap();
        let mut with_leftover = AppState {
            paths: Some(paths.clone()),
            ..AppState::default()
        };
        with_leftover.install_journal_recovery(cajonera_core::fsops::JournalRecovery {
            ops: vec![cajonera_core::fsops::RecoveredOp {
                id: op_id,
                finished: false,
                kind: "Copy".to_owned(),
                sources: Vec::new(),
                destination: None,
                files_total: None,
                bytes_total: None,
                started_at_unix_ms: 0,
                leftover_temps: vec![leftover.clone()],
                pending_renames: Vec::new(),
            }],
            max_op_id: 9,
        });
        assert!(with_leftover.journal_has_leftovers());
        assert_eq!(with_leftover.dismiss_journal_recovery(), 0);
        assert_eq!(with_leftover.recovered_operations().len(), 1);
        assert!(leftover.exists());

        // Without leftovers or pending renames, direct dismiss clears the journal file.
        let mut clean = AppState {
            paths: Some(paths.clone()),
            ..AppState::default()
        };
        clean.install_journal_recovery(cajonera_core::fsops::JournalRecovery {
            ops: vec![cajonera_core::fsops::RecoveredOp {
                id: op_id,
                finished: false,
                kind: "Copy".to_owned(),
                sources: Vec::new(),
                destination: None,
                files_total: None,
                bytes_total: None,
                started_at_unix_ms: 0,
                leftover_temps: Vec::new(),
                pending_renames: Vec::new(),
            }],
            max_op_id: 9,
        });
        assert!(!clean.journal_has_leftovers());
        assert_eq!(clean.dismiss_journal_recovery(), 1);
        assert!(clean.recovered_operations().is_empty());
        assert!(
            cajonera_core::fsops::Journal::recover(paths.state_dir())
                .expect("recover")
                .is_empty(),
            "journal file was removed from disk"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn losing_ownership_turns_even_the_same_paths_into_a_copy() {
        let mut state = AppState::default();
        let paths = vec![std::env::temp_dir().join("photo.png")];
        state.clipboard = ClipboardState {
            sources: paths.clone(),
            cut: true,
        };
        let owner = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        state.clipboard_owner = Some(owner.clone());
        state.accept_files(&paths);
        assert!(state.clipboard.cut);
        owner.store(false, std::sync::atomic::Ordering::Release);
        state.accept_files(&paths);
        assert!(!state.clipboard.cut);
        assert_eq!(state.clipboard.sources, paths);
        state.accept_files(&[]);
        assert!(state.clipboard.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn an_owned_cut_of_verbatim_paths_stays_a_cut() {
        let owner = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut state = AppState {
            clipboard: ClipboardState {
                sources: vec![PathBuf::from(r"\\?\C:\Users\Test\photo.png")],
                cut: true,
            },
            clipboard_owner: Some(owner),
            ..AppState::default()
        };
        state.accept_files(&[PathBuf::from("C:/Users/Test/photo.png")]);
        assert!(state.clipboard.cut);
    }

    #[test]
    fn clipboard_and_request_builders_feed_operations() {
        let dir = std::env::temp_dir().join("cajonera-clipboard-test");
        let (mut state, pane) = state_with_pane(&dir);
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(
            dir.clone(),
            vec![
                file_entry(0, dir.join("a.txt")),
                file_entry(1, dir.join("b.txt")),
            ],
        );
        files
            .files_mut()
            .selection
            .set_paths([dir.join("a.txt"), dir.join("b.txt")], false);
        state.files.insert(pane, files);

        assert_eq!(state.copy_selection(), 2);
        assert!(!state.clipboard.cut);
        assert_eq!(state.shell.status.clipboard, 2);
        let request = paste_request(&state.clipboard, dir.clone()).expect("paste request");
        assert_eq!(request.kind, OpKind::Copy);
        assert!(matches!(
            request.destination,
            Destination::IntoDir(ref path) if path == &dir
        ));

        assert_eq!(state.cut_selection(), 2);
        assert!(state.clipboard.cut);
        assert!(
            state.files[&pane]
                .files()
                .selection
                .is_cut(&dir.join("a.txt"))
        );
        let request = paste_request(&state.clipboard, dir.clone()).expect("move request");
        assert_eq!(request.kind, OpKind::Move);

        let request = selection_request(OpKind::Trash, vec![dir.join("a.txt")], dir.clone())
            .expect("trash request");
        assert_eq!(request.kind, OpKind::Trash);
        assert!(selection_request(OpKind::Delete, Vec::new(), dir.clone()).is_none());

        assert!(valid_entry_name("ok.txt"));
        assert!(!valid_entry_name(""));
        assert!(!valid_entry_name(".."));
        assert!(!valid_entry_name("a/b"));
        let rename = rename_request(&dir.join("a.txt"), "c.txt");
        assert_eq!(rename.kind, OpKind::Rename);
        assert!(matches!(
            rename.destination,
            Destination::Replace(ref target) if target == &dir.join("c.txt")
        ));
        let create = create_request(&dir, "new", OpKind::CreateDir).expect("create request");
        assert!(matches!(
            create.destination,
            Destination::Replace(ref target) if target == &dir.join("new")
        ));
        assert!(create_request(&dir, "", OpKind::CreateFile).is_none());

        state.clear_clipboard();
        assert!(state.clipboard.is_empty());
        assert!(
            !state.files[&pane]
                .files()
                .selection
                .is_cut(&dir.join("a.txt"))
        );
    }

    #[test]
    fn tab_creation_and_switch_exit_virtual_views() {
        let (mut state, _pane) = state_with_pane(Path::new("/tmp/caj-tab-a"));
        state
            .workspace
            .open_tab(Path::new("/tmp/caj-tab-b"), ViewMode::Details);
        state.bookmarks.active = true;
        state.tags.active_tag = Some("work".into());
        state.trash.open = true;

        state.new_tab();
        assert!(!state.bookmarks.active);
        assert!(state.tags.active_tag.is_none());
        assert!(!state.trash.open);
        assert_eq!(state.workspace.tab_count(), 3);

        state.bookmarks.active = true;
        state.tags.active_tag = Some("work".into());
        state.trash.open = true;
        let first = state.workspace.tabs()[0].id.0.to_string();
        state.select_tab(first);
        assert!(!state.bookmarks.active);
        assert!(state.tags.active_tag.is_none());
        assert!(!state.trash.open);
        assert_eq!(state.workspace.active_index(), 0);
    }

    #[test]
    fn tab_close_others_right_and_duplicate() {
        let (mut state, _pane) = state_with_pane(Path::new("/tmp/caj-tab-a"));
        state
            .workspace
            .open_tab(Path::new("/tmp/caj-tab-b"), ViewMode::Details);
        state
            .workspace
            .open_tab(Path::new("/tmp/caj-tab-c"), ViewMode::Details);
        let ids: Vec<String> = state
            .workspace
            .tabs()
            .iter()
            .map(|tab| tab.id.0.to_string())
            .collect();
        assert_eq!(ids.len(), 3);

        state.duplicate_tab(&ids[0]);
        assert_eq!(state.workspace.tab_count(), 4);
        assert_eq!(
            state.workspace.tabs().last().map(|tab| tab.title.as_str()),
            Some("caj-tab-a")
        );

        state.close_tabs_right(&ids[0]);
        assert_eq!(state.workspace.tab_count(), 1);
        assert_eq!(state.workspace.tabs()[0].id.0.to_string(), ids[0]);

        state
            .workspace
            .open_tab(Path::new("/tmp/caj-tab-b"), ViewMode::Details);
        state
            .workspace
            .open_tab(Path::new("/tmp/caj-tab-c"), ViewMode::Details);
        state.close_other_tabs(&ids[0]);
        assert_eq!(state.workspace.tab_count(), 1);
        assert_eq!(state.workspace.tabs()[0].id.0.to_string(), ids[0]);
    }

    #[test]
    fn reopen_restores_tabs_from_close_right_and_close_others() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        let c = temp.path().join("c");
        for dir in [&a, &b, &c] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let (mut state, _pane) = state_with_pane(&a);
        state.home = Some(temp.path().to_path_buf());
        state.workspace.open_tab(&b, ViewMode::Grid);
        state.workspace.open_tab(&c, ViewMode::List);
        let ids: Vec<String> = state
            .workspace
            .tabs()
            .iter()
            .map(|tab| tab.id.0.to_string())
            .collect();

        // Close tabs to the right (b, c), then reopen both in reverse order.
        state.close_tabs_right(&ids[0]);
        assert_eq!(state.workspace.tab_count(), 1);
        assert!(state.reopen_closed_tab());
        assert!(state.reopen_closed_tab());
        let titles: Vec<&str> = state
            .workspace
            .tabs()
            .iter()
            .map(|tab| tab.title.as_str())
            .collect();
        assert_eq!(titles, vec!["a", "b", "c"]);
        assert_eq!(state.workspace.tabs()[1].pane.view, ViewMode::Grid);
        assert_eq!(state.workspace.tabs()[2].pane.view, ViewMode::List);

        // Close other tabs keeping the middle tab (b), then reopen both.
        let keep = state.workspace.tabs()[1].id.0.to_string();
        state.close_other_tabs(&keep);
        assert_eq!(state.workspace.tab_count(), 1);
        assert!(state.reopen_closed_tab());
        assert!(state.reopen_closed_tab());
        let titles: Vec<&str> = state
            .workspace
            .tabs()
            .iter()
            .map(|tab| tab.title.as_str())
            .collect();
        assert_eq!(titles, vec!["a", "b", "c"]);
    }

    #[test]
    fn settings_remembered_by_an_action_report_a_failed_save_and_are_kept() {
        use cajonera_core::archive::{CompressFormat, CompressionLevel};
        use cajonera_core::config::DefaultLayoutAction;

        let dir = tempfile::tempdir().unwrap();
        // A file where the configuration directory should be: nothing can be saved.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let path = blocker.join("config.toml");
        let mut state = AppState {
            config: Some(ConfigFile::from_source(path.clone(), "")),
            ..AppState::default()
        };
        let (format, level) = state.last_archive_prefs();
        let format = CompressFormat::ALL
            .iter()
            .copied()
            .find(|other| *other != format)
            .unwrap();
        let action = DefaultLayoutAction::SplitDown;
        assert_ne!(
            state
                .config
                .as_ref()
                .unwrap()
                .config()
                .views
                .default_layout_action,
            action
        );

        state.save_archive_prefs(format, level);
        assert_eq!(state.toasts.len(), 1);
        state.set_default_layout_action(action);
        assert_eq!(state.toasts.len(), 2);
        // Choosing the same again has nothing to save, so it doesn't repeat the error.
        state.save_archive_prefs(format, level);
        state.set_default_layout_action(action);
        assert_eq!(state.toasts.len(), 2);

        // Once the file can be written, the next save includes both.
        std::fs::remove_file(&blocker).unwrap();
        state.save_archive_prefs(format, other_level(level));
        assert_eq!(state.toasts.len(), 2);
        let saved = ConfigFile::load(path);
        assert_eq!(saved.config().operations.archive_format, format);
        assert_eq!(saved.config().operations.archive_level, other_level(level));
        assert_eq!(saved.config().views.default_layout_action, action);

        fn other_level(level: CompressionLevel) -> CompressionLevel {
            CompressionLevel::ALL
                .iter()
                .copied()
                .find(|other| *other != level)
                .unwrap()
        }
    }

    fn finish_verify_save(state: &mut AppState) {
        let start = std::time::Instant::now();
        while state.verify_save.is_some() {
            assert!(start.elapsed() < std::time::Duration::from_secs(30));
            if !state.poll_verify_save() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn verify_after_copy_saves_the_last_choice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut state = AppState {
            config: Some(ConfigFile::load(path.clone())),
            ..AppState::default()
        };
        let saved = || {
            ConfigFile::load(path.clone())
                .config()
                .operations
                .verify_after_copy
        };
        for enabled in [true, false, true] {
            state.toggle_verify_after_copy();
            finish_verify_save(&mut state);
            assert_eq!(saved(), enabled);
        }
        // Toggled off, on and off before the first save is settled. That save writes "off",
        // but then another setting is saved while this one is on.
        state.toggle_verify_after_copy();
        while saved() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        state.toggle_verify_after_copy();
        state.config.as_mut().unwrap().config_mut().general.language =
            cajonera_core::config::Language::Es;
        state.save_config();
        state.toggle_verify_after_copy();
        finish_verify_save(&mut state);
        assert!(!saved());
        assert!(state.toasts.is_empty());
    }

    #[test]
    fn a_failed_save_of_verify_after_copy_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the configuration directory should be: nothing can be saved.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let path = blocker.join("config.toml");
        let mut state = AppState {
            config: Some(ConfigFile::from_source(path.clone(), "")),
            ..AppState::default()
        };
        state.toggle_verify_after_copy();
        finish_verify_save(&mut state);
        assert_eq!(state.toasts.len(), 1);
        assert!(state.verify_after_copy);

        std::fs::remove_file(&blocker).unwrap();
        state.save_config();
        assert_eq!(state.toasts.len(), 1);
        let saved = ConfigFile::load(path);
        assert!(saved.config().operations.verify_after_copy);
    }
}
