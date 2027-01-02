//! In-app file drags and spring-loaded folder cascades.
//!
//! Dragging a file or folder row starts a Rune payload drag carrying a [`FileDrag`].
//! Hovering a folder row for [`SPRING_DELAY`] opens an anchored panel listing that
//! folder; hovering a subfolder inside a panel cascades another panel from that row.
//! Dropping on a folder row, on a cascade panel background, or on a sidebar favorite
//! runs the move/copy through the core worker (`AppState::run_op`).
//!
//! Hovering an inactive tab for [`TAB_DELAY`] activates it. The drag outlives the row
//! it started from, so it can go on to a folder or the pane of that tab.
//!
//! The UI thread never touches the filesystem here: cascade listings run on
//! `rune::task::spawn_reply` workers and their replies are drained from `poll`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::ToastLevel;
use cajonera_core::{Destination, EntryId, FileEntry, FsOpRequest, MetaState, OpKind};
use rune::Tx;

use crate::i18n::{self, t};
use crate::state::AppState;
use crate::views::files::{FilesHost, Thumbnail};

/// Time the pointer must stay on a folder row before its cascade panel opens.
pub const SPRING_DELAY: Duration = Duration::from_millis(75);

/// Time the pointer must stay on an inactive tab before it is activated. Longer than
/// a folder's: this replaces the whole view, and crossing the strip must not do it.
pub const TAB_DELAY: Duration = Duration::from_millis(600);

/// Maximum number of nested cascade panels.
pub const MAX_DEPTH: usize = 8;
/// Panel width in logical points.
pub const PANEL_WIDTH: f32 = 260.0;
/// Panel body maximum height in logical points.
pub const PANEL_HEIGHT: f32 = 360.0;
/// Entries read per cascade directory (the rest are ignored).
pub const LIST_LIMIT: usize = 400;

/// What a row drag carries: all moved/copied paths and the entry under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDrag {
    /// Paths being moved or copied, in listing order.
    pub sources: Vec<PathBuf>,
    /// The row the drag started from.
    pub lead: PathBuf,
    /// The sources come out of the drawer, from any number of folders.
    pub from_drawer: bool,
}

impl FileDrag {
    /// Text for the drag preview pill: the file name for one item, a count otherwise.
    pub fn label(&self) -> String {
        if self.sources.len() <= 1 {
            self.lead
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.lead.display().to_string())
        } else {
            i18n::plural("drag.items", self.sources.len() as u64)
        }
    }
}

/// Entries shown by one cascade panel.
#[derive(Debug)]
pub enum CascadeEntries {
    /// Listed off-thread still.
    Loading,
    /// Sorted, metadata-filled entries (folders first).
    Ready(Vec<FileEntry>),
    /// The directory could not be read.
    Error(String),
}

/// One open cascade panel.
pub struct CascadeLevel {
    /// Directory listed by the panel and used as its drop target.
    pub dir: PathBuf,
    /// Key of the row that opened this panel (used for anchoring).
    pub anchor: String,
    /// Stable key of the panel itself.
    pub key: String,
    /// Listed entries or state.
    pub entries: CascadeEntries,
    /// Worker reply while the directory is being listed.
    pub job: Option<rune::task::Reply<Result<Vec<FileEntry>, String>>>,
    /// Opens to the left of its anchor instead of the right. Decided by the
    /// first panel (screen fraction) and inherited by every nested panel.
    pub left: bool,
    /// Index of the parent-panel row this panel hangs from (drives its Y when
    /// the chain is placed absolutely); `None` for the first panel.
    pub anchor_index: Option<usize>,
}

/// A folder hover waiting for the spring deadline.
#[derive(Debug)]
pub struct PendingSpring {
    /// Folder that will open.
    pub dir: PathBuf,
    /// Row key the new panel anchors to.
    pub anchor: String,
    /// Cascade depth the new panel will occupy (0 = from the file view).
    pub level: usize,
    /// When the hover has lasted long enough.
    pub deadline: Instant,
}

/// A tab hover waiting to activate the tab.
#[derive(Debug)]
pub struct PendingTab {
    /// Tab that will be activated.
    pub id: String,
    /// When the hover has lasted long enough.
    pub deadline: Instant,
}

/// What a drag takes along when it activates another tab: the pane it started from
/// drops its listing, and the preview is drawn again on every change.
pub struct Carried {
    /// The payload of the drag.
    pub drag: FileDrag,
    /// The entries the preview shows, with their thumbnails.
    pub entries: Vec<FileEntry>,
    thumbs: Vec<Option<Thumbnail>>,
}

impl Carried {
    /// Cards the drag preview stacks at most.
    const SHOWN: usize = 3;

    fn new(state: &AppState, drag: &FileDrag) -> Self {
        let shown: Vec<&PathBuf> = std::iter::once(&drag.lead)
            .chain(drag.sources.iter().filter(|path| **path != drag.lead))
            .take(Self::SHOWN)
            .collect();
        let (entries, thumbs) = shown
            .into_iter()
            .filter_map(|path| {
                state.files.values().find_map(|files| {
                    let entry = files.source_entries().iter().find(|e| e.path() == *path)?;
                    Some((entry.clone(), files.thumbnail(entry)))
                })
            })
            .unzip();
        Self {
            drag: drag.clone(),
            entries,
            thumbs,
        }
    }

    /// The thumbnail `path` had in the tab the drag left.
    pub fn thumbnail(&self, path: &Path) -> Option<Thumbnail> {
        let index = self.entries.iter().position(|entry| entry.path() == path)?;
        self.thumbs[index].clone()
    }
}

/// Insertion preview inside a cascade panel's listing: the dragged items would
/// land at `index`, so that many rows sit above the gap and the rest below it.
/// The panel grows by one row and the entries under the gap shift down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertPreview {
    /// Cascade level whose listing shows the gap.
    pub level: usize,
    /// Entry index the gap sits before (`len` = after the last entry).
    pub index: usize,
    /// Dragged items label shown inside the gap.
    pub label: String,
}

/// Anchor-center fraction past which a cascade opens left instead of right.
pub const LEFT_FRACTION: f32 = 0.75;

/// Whether a cascade whose first anchor is centered at window-relative
/// `anchor_center` opens to the left: the first panel decides by screen
/// fraction (right across the first three quarters of the window, left only
/// from the right quarter on); nested panels keep that direction.
pub fn opens_left(anchor_center: f32, window_w: f32) -> bool {
    window_w > 0.0 && anchor_center > LEFT_FRACTION * window_w
}

/// Drag-and-drop UI state (active cascade, pending spring, hovered drop target).
#[derive(Default)]
pub struct DragCascade {
    /// Folder hover waiting to open a panel.
    pub pending: Option<PendingSpring>,
    /// Tab hover waiting to activate the tab, which is highlighted meanwhile.
    pub pending_tab: Option<PendingTab>,
    /// Set once a drag of rows has activated another tab. The active pane is no longer
    /// the one it started from, so its background takes the drop.
    pub carried: Option<Carried>,
    /// Open panels, outermost first.
    pub levels: Vec<CascadeLevel>,
    /// Current drop target (folder row, panel directory or sidebar favorite).
    pub target: Option<PathBuf>,
    /// Source paths currently being dragged (lifted out of their grid slots).
    pub dragging: std::collections::HashSet<PathBuf>,
    /// Insertion gap shown in a cascade listing while the drag hovers it.
    pub insert: Option<InsertPreview>,
    /// Latest window width in points (kept across drags).
    pub window_w: f32,
    /// Latest laid-out rects of folder anchor elements, by anchor key. Kept
    /// across drags: an element reports its rect only when it first lays out
    /// or moves, so a dropped entry would not come back.
    pub anchor_rects: std::collections::HashMap<String, [f32; 4]>,
    /// The last poll found no app drag behind this state.
    orphaned: bool,
}

impl DragCascade {
    /// Whether any drag UI state is live.
    pub fn is_active(&self) -> bool {
        self.pending.is_some()
            || self.pending_tab.is_some()
            || self.carried.is_some()
            || !self.levels.is_empty()
            || self.target.is_some()
            || !self.dragging.is_empty()
            || self.insert.is_some()
    }

    /// Drops every panel, timer and hover highlight.
    pub fn clear(&mut self) {
        self.close_panels();
        self.pending_tab = None;
        self.carried = None;
        self.dragging.clear();
        self.orphaned = false;
    }

    /// Drops every panel and the hovered target, but keeps the drag itself.
    fn close_panels(&mut self) {
        self.pending = None;
        self.levels.clear();
        self.target = None;
        self.insert = None;
    }
}

/// Panel-local Y where the listing rows start (top padding; panels have no
/// header row, the listing is the whole panel).
pub const BODY_TOP: f32 = 4.0;
/// Cascade listing row height.
pub const ROW_H: f32 = 26.0;
/// Vertical gap between listing rows.
pub const ROW_GAP: f32 = 1.0;

/// Insertion index for a pointer at panel-local `y` over a listing of `len`
/// entries, given the currently shown gap `current` (its row occupies a slot,
/// shifting the entries below it down by one row) and a minimum index the
/// caller allows (the first file position, so folder rows never shift).
pub fn insert_index(y: f32, len: usize, current: Option<usize>, min_index: usize) -> usize {
    let slot = ROW_H + ROW_GAP;
    let display = current.map_or(len, |_| len + 1);
    let boundary = (((y - BODY_TOP) / slot).round() as i32).clamp(0, display as i32) as usize;
    let index = match current {
        Some(gap) if boundary > gap => boundary - 1,
        _ => boundary,
    }
    .min(len);
    index.max(min_index.min(len))
}

/// Whether dropping `sources` into `target` is meaningful.
///
/// Rejects empty payloads, a source dropped onto itself or into one of its own
/// descendants, and a source already directly inside `target`.
pub fn can_drop_into(target: &Path, sources: &[PathBuf]) -> bool {
    !sources.is_empty()
        && !sources.iter().any(|source| {
            source == target || target.starts_with(source) || source.parent() == Some(target)
        })
}

/// Whether an in-app payload can be dropped on a target directory.
pub fn accepts_payload(payload: &rune::DragPayload, target: &Path) -> bool {
    payload.downcast_ref::<FileDrag>().is_some_and(|drag| {
        if drag.from_drawer {
            crate::drawer::can_drop_into(target, &drag.sources)
        } else {
            can_drop_into(target, &drag.sources)
        }
    })
}

/// Mirrors the current drop target and dragged source paths into every mounted file view.
pub fn sync_hover(state: &mut AppState) {
    let target = state.drag.target.clone();
    let dragging = state.drag.dragging.clone();
    for files in state.files.values_mut() {
        let drag = &mut files.files_mut().drag;
        drag.hovered = target.clone();
        drag.dragging = dragging.clone();
    }
}

/// The drag is over something that is not a folder: no folder is its target and the
/// spring-loaded panels close.
pub fn leave_folders(state: &mut AppState) {
    state.drag.pending = None;
    state.drag.levels.clear();
    state.drag.insert = None;
    state.drag.target = None;
    sync_hover(state);
}

/// Records the dragged sources when an in-app drag begins and temporarily omits
/// them from the listing so remaining tiles smoothly reflow to fill their slots.
pub fn start_drag(state: &mut AppState, payload: &FileDrag, tx: &mut Tx) {
    state.folder_highlights.clear_hover();
    state.drag.dragging = payload.sources.iter().cloned().collect();
    for files in state.files.values_mut() {
        files.set_omitted_paths(&payload.sources);
    }
    sync_hover(state);
    tx.animated();
}

/// Restores any dragged source paths that were temporarily omitted during a drag.
fn restore_dragged_paths(state: &mut AppState) {
    if state.drag.dragging.is_empty() {
        return;
    }
    let paths: Vec<PathBuf> = state.drag.dragging.iter().cloned().collect();
    for files in state.files.values_mut() {
        files.restore_paths(&paths);
    }
}

/// Updates the drag state from a payload hover event over a drop target.
///
/// `parent_level` is `None` for targets outside the cascade (a row of the file view
/// or a sidebar favorite) and `Some(level)` for rows/background of panel `level`.
/// `spring` is true for folder rows that open a child panel after the delay.
pub fn hover(
    state: &mut AppState,
    target: &Path,
    anchor: &str,
    parent_level: Option<usize>,
    spring: bool,
    over: bool,
    tx: &mut Tx,
) {
    if !over {
        if state
            .drag
            .pending
            .as_ref()
            .is_some_and(|pending| pending.anchor == anchor && pending.dir == target)
        {
            state.drag.pending = None;
        }
        if state.drag.target.as_deref() == Some(target) {
            state.drag.target = None;
            sync_hover(state);
        }
        // Leaving a panel (or a folder row inside it) hides its insertion gap.
        if parent_level.is_some_and(|level| {
            state
                .drag
                .insert
                .as_ref()
                .is_some_and(|insert| insert.level == level)
        }) {
            state.drag.insert = None;
        }
        return;
    }

    if spring {
        // Targeting a folder row replaces the parent listing's insertion gap:
        // the child panel that opens carries its own listing.
        if parent_level.is_some_and(|parent| {
            state
                .drag
                .insert
                .as_ref()
                .is_some_and(|insert| insert.level == parent)
        }) {
            state.drag.insert = None;
        }
        let level = parent_level.map_or(0, |parent| parent + 1);
        if level >= MAX_DEPTH {
            state.drag.pending = None;
            if state.drag.target.as_deref() != Some(target) {
                state.drag.target = Some(target.to_path_buf());
                sync_hover(state);
            }
            return;
        }
        if state.drag.target.as_deref() != Some(target) {
            state.drag.target = Some(target.to_path_buf());
            sync_hover(state);
        }
        let already_open = state
            .drag
            .levels
            .get(level)
            .is_some_and(|open| open.dir == target);
        if already_open {
            state.drag.pending = None;
            return;
        }
        let same_pending = state.drag.pending.as_ref().is_some_and(|pending| {
            pending.dir == target && pending.anchor == anchor && pending.level == level
        });
        if !same_pending {
            state.drag.pending = Some(PendingSpring {
                dir: target.to_path_buf(),
                anchor: anchor.to_owned(),
                level,
                deadline: Instant::now() + SPRING_DELAY,
            });
            tx.wake_after(SPRING_DELAY);
        }
        return;
    }

    // A panel background (or a sidebar favorite) accepts the drop. A cascade panel
    // keeps its open descendants: crossing the narrow gap between a row and its child
    // panel must not tear the child down. A target outside the cascade closes them all.
    if parent_level.is_none() && !state.drag.levels.is_empty() {
        state.drag.levels.clear();
    }
    state.drag.pending = None;
    if state.drag.target.as_deref() != Some(target) {
        state.drag.target = Some(target.to_path_buf());
        sync_hover(state);
    }
}

/// A file drag entered, moved over or left the tab `id`. Entering closes the cascade,
/// like any other target outside it, and an inactive tab starts its wait.
pub fn hover_tab(state: &mut AppState, id: &str, over: bool, tx: &mut Tx) {
    let waiting = state
        .drag
        .pending_tab
        .as_ref()
        .is_some_and(|tab| tab.id == id);
    if !over {
        if waiting {
            state.drag.pending_tab = None;
        }
        return;
    }
    if waiting {
        return;
    }
    state.drag.close_panels();
    sync_hover(state);
    let visible = id
        .parse::<u32>()
        .ok()
        .map(cajonera_core::TabId)
        .map_or_else(
            || state.shell.active_tab().is_some_and(|tab| tab.id == id),
            |tab_id| state.workspace.is_tab_visible(tab_id),
        );
    state.drag.pending_tab = (!visible).then(|| PendingTab {
        id: id.to_owned(),
        deadline: Instant::now() + TAB_DELAY,
    });
    if !visible {
        tx.wake_after(TAB_DELAY);
    }
}

/// Activates the hovered tab once its wait is over; returns whether it did.
fn poll_tab(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(tab) = &state.drag.pending_tab else {
        return false;
    };
    // The button may already be up, with the end of the drag still on its way.
    let Some(active) = tx.active_app_drag() else {
        return false;
    };
    let left = tab.deadline.saturating_duration_since(Instant::now());
    if !left.is_zero() {
        tx.wake_after(left);
        return false;
    }
    let Some(tab) = state.drag.pending_tab.take() else {
        return false;
    };
    // The drawer keeps its own items, whatever tab is active.
    if let Some(drag) = active.payload().downcast_ref::<FileDrag>()
        && !drag.from_drawer
        && state.drag.carried.is_none()
    {
        state.drag.carried = Some(Carried::new(state, drag));
    }
    state.select_tab(tab.id);
    // The panes that just mounted do not know about the drag yet.
    sync_hover(state);
    true
}

/// Updates the insertion gap of panel `level` from a panel-local pointer Y.
/// Only a ready listing shows a gap; anything else (loading, error, empty)
/// clears it. `label` is the dragged items' preview text.
pub fn hover_insert(state: &mut AppState, level: usize, y: f32, label: &str) {
    let (len, first_file) = match state.drag.levels.get(level).map(|c| &c.entries) {
        Some(CascadeEntries::Ready(entries)) if !entries.is_empty() => (
            entries.len(),
            entries.iter().filter(|entry| entry.kind.is_dir()).count(),
        ),
        _ => {
            if state
                .drag
                .insert
                .as_ref()
                .is_some_and(|insert| insert.level == level)
            {
                state.drag.insert = None;
            }
            return;
        }
    };
    let current = state
        .drag
        .insert
        .as_ref()
        .filter(|insert| insert.level == level)
        .map(|insert| insert.index);
    // Like the reference video: folders never move. The gap can only open
    // at or after the first file, so folder rows stay put and only files
    // below the gap shift down. A folders-only listing therefore only
    // ever offers the very bottom position.
    let index = insert_index(y, len, current, first_file);
    state.drag.insert = Some(InsertPreview {
        level,
        index,
        label: label.to_owned(),
    });
}

/// Applies a drop on `target`. Defaults to moving; Ctrl copies.
pub fn drop_on_target(state: &mut AppState, payload: &FileDrag, target: &Path, copy: bool) {
    if state.is_inside_archive(target) {
        end_drag(state);
        state.push_toast(ToastLevel::Info, t("archive.read_only"));
        return;
    }
    // The rows of an unlocked Secret Folder are not on disk: a file dropped on one
    // would land next to the encrypted files, in plain text.
    if state.is_inside_secret(target)
        || payload
            .sources
            .iter()
            .any(|source| state.is_inside_secret(source))
    {
        end_drag(state);
        state.push_toast(ToastLevel::Info, t("secret.read_only"));
        return;
    }
    if payload.from_drawer {
        state.drag.clear();
        sync_hover(state);
        let kind = if copy { OpKind::Copy } else { OpKind::Move };
        crate::drawer::transfer(state, target, kind);
        return;
    }
    let invalid = payload.sources.is_empty()
        || payload
            .sources
            .iter()
            .any(|source| source == target || target.starts_with(source))
        || payload
            .sources
            .iter()
            .any(|source| source.parent() == Some(target))
        || !can_drop_into(target, &payload.sources);
    if copy || invalid {
        restore_dragged_paths(state);
    }
    state.drag.clear();
    sync_hover(state);

    if payload.sources.is_empty() {
        return;
    }
    if payload
        .sources
        .iter()
        .any(|source| source == target || target.starts_with(source))
    {
        state.push_toast(ToastLevel::Warning, t("ops.error.inside_itself"));
        return;
    }
    if payload
        .sources
        .iter()
        .any(|source| source.parent() == Some(target))
    {
        state.push_toast(ToastLevel::Info, t("ops.already_here"));
        return;
    }
    if !can_drop_into(target, &payload.sources) {
        state.push_toast(ToastLevel::Warning, t("ops.error.inside_itself"));
        return;
    }
    let request = FsOpRequest {
        sources: payload.sources.clone(),
        destination: Destination::IntoDir(target.to_path_buf()),
        kind: if copy { OpKind::Copy } else { OpKind::Move },
        options: Default::default(),
    };
    let _ = state.run_op(request);
}

/// Ends a drag session, discarding any cascade panels and highlights.
pub fn end_drag(state: &mut AppState) {
    // A drag that only hovered a sidebar section (no cascade state) must
    // still drop its highlight when the session ends.
    state.shell.sidebar.drop_hover_section = None;
    state.shell.sidebar.drop_hover_tag = None;
    state.shell.sidebar.pinned_drag_preview = None;
    state.shell.sidebar.section_order_preview = None;
    if state.drag.is_active() {
        restore_dragged_paths(state);
        state.drag.clear();
        sync_hover(state);
    }
}

/// Advances spring timers and drains cascade listing replies. Called from `poll`.
///
/// Panels and listings are born in these poll commits, which no input caused:
/// Rune would mount them instantly despite their entrance transitions, so the
/// commits that open a panel or land a listing are marked animated — and only
/// those, since animated poll commits elsewhere disturb payload-drop delivery.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut animated = false;

    // A drag can end without a source callback (window focus loss, external
    // handoff edge cases): never leave panels floating outside a drag session.
    // On release Rune can poll before it delivers the drop, so the panels must
    // outlive that first poll or the pane underneath receives the files.
    if state.drag.is_active() && tx.active_app_drag().is_none() {
        if state.drag.orphaned {
            restore_dragged_paths(state);
            state.drag.clear();
            sync_hover(state);
            animated = true;
            changed = true;
        } else {
            state.drag.orphaned = true;
            tx.wake_after(Duration::from_millis(50));
        }
    } else {
        state.drag.orphaned = false;
    }

    changed |= poll_tab(state, tx);

    if let Some(pending) = &state.drag.pending {
        let now = Instant::now();
        if now >= pending.deadline {
            let pending = state.drag.pending.take().expect("checked pending");
            animated |= open_level(state, pending, tx);
        } else {
            tx.wake_after(pending.deadline.saturating_duration_since(now));
        }
    }

    for index in 0..state.drag.levels.len() {
        let result = state.drag.levels[index]
            .job
            .as_mut()
            .and_then(rune::task::Reply::take);
        let Some(result) = result else {
            continue;
        };
        state.drag.levels[index].job = None;
        state.drag.levels[index].entries = match result {
            Ok(Ok(entries)) => CascadeEntries::Ready(entries),
            Ok(Err(error)) => CascadeEntries::Error(error),
            Err(error) => CascadeEntries::Error(error.to_string()),
        };
        changed = true;
        animated = true;
    }

    if animated {
        tx.animated();
        changed = true;
    }
    changed
}

/// Opens a cascade panel for `pending`, replacing anything at or below its level.
fn open_level(state: &mut AppState, pending: PendingSpring, tx: &mut Tx) -> bool {
    let _ = tx;
    // Direction: the first panel picks by where its anchor sits on screen;
    // nested panels inherit it, so a cascade never folds back on itself
    // unless `anchored_fit` finds no room on the chosen side at all.
    let inherited = if pending.level > 0 {
        state
            .drag
            .levels
            .get(pending.level - 1)
            .map(|parent| parent.left)
    } else {
        None
    };
    // Details/List first panels drop below the row; their nested panels
    // continue rightward, so the stored direction is never left for them.
    let down_first = pending.level == 0
        && (pending.anchor.starts_with("details/anchor/")
            || pending.anchor.starts_with("list/anchor/"));
    let left = if down_first {
        false
    } else {
        inherited.unwrap_or_else(|| {
            let anchor_center = state
                .drag
                .anchor_rects
                .get(&pending.anchor)
                .map(|rect| rect[0] + rect[2] * 0.5)
                .unwrap_or(0.0);
            opens_left(anchor_center, state.drag.window_w)
        })
    };
    // Row index inside the parent panel (for absolute Y placement). The
    // anchor key is `cascade/{parent}/row/{path}` for nested rows.
    let anchor_index = if pending.level > 0 {
        let prefix = format!("cascade/{}/row/", pending.level - 1);
        let path = pending.anchor.strip_prefix(&prefix).map(Path::new);
        let parent = state.drag.levels.get(pending.level - 1);
        match (path, parent.map(|p| &p.entries)) {
            (Some(path), Some(CascadeEntries::Ready(entries))) => {
                entries.iter().position(|entry| entry.path() == path)
            }
            _ => None,
        }
    } else {
        None
    };
    state.drag.levels.truncate(pending.level);
    let show_hidden = state.show_hidden;
    let dir = pending.dir.clone();
    let worker_dir = dir.clone();
    let job = rune::task::spawn_reply("drag-cascade", state.wake.clone(), move || {
        list_cascade(&worker_dir, show_hidden)
    });
    let (entries, job) = match job {
        Ok(reply) => (CascadeEntries::Loading, Some(reply)),
        Err(error) => (CascadeEntries::Error(error.to_string()), None),
    };
    let key = format!("cascade/{}/panel", pending.level);
    state.drag.levels.push(CascadeLevel {
        dir: dir.clone(),
        anchor: pending.anchor,
        key,
        entries,
        job,
        left,
        anchor_index,
    });
    state.drag.target = Some(dir);
    sync_hover(state);
    true
}

/// Lists one cascade directory off the UI thread: folders first, natural name order.
pub fn list_cascade(dir: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
    let read_dir = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    let mut entries: Vec<FileEntry> = Vec::new();
    for item in read_dir {
        if entries.len() >= LIST_LIMIT {
            break;
        }
        let item = match item {
            Ok(item) => item,
            Err(_) => continue,
        };
        let path = item.path();
        let name = item.file_name();
        let hidden = cajonera_core::fs::is_hidden_name(&name);
        if hidden && !show_hidden {
            continue;
        }
        let kind = match item.file_type() {
            Ok(file_type) => cajonera_core::fs::kind_of(file_type),
            Err(_) => continue,
        };
        let mut entry = FileEntry {
            readonly: false,
            id: entries.len() as EntryId,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).1,
            kind,
            hidden,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Pending,
            extra: None,
        };
        let update = cajonera_core::fs::fill_entry(&entry);
        entry.size = update.size;
        entry.modified = update.modified;
        entry.mime = update.mime;
        entry.icon = update.icon.unwrap_or_default();
        entry.meta = update.meta;
        entry.extra = update.extra;
        entries.push(entry);
    }
    entries.sort_by(|a, b| {
        b.kind
            .is_dir()
            .cmp(&a.kind.is_dir())
            .then_with(|| {
                cajonera_core::fs::natural_cmp_ci(
                    a.name().as_encoded_bytes(),
                    b.name().as_encoded_bytes(),
                )
            })
            .then_with(|| a.name().cmp(b.name()))
    });
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_self_descendant_and_same_parent() {
        let target = Path::new("/tmp/work/target");
        assert!(can_drop_into(target, &[PathBuf::from("/tmp/other.txt")]));
        assert!(can_drop_into(
            target,
            &[PathBuf::from("/tmp/work/other.txt")]
        ));
        assert!(!can_drop_into(target, &[PathBuf::from("/tmp/work/target")]));
        assert!(!can_drop_into(target, &[PathBuf::from("/tmp/work")]));
        assert!(!can_drop_into(
            target,
            &[PathBuf::from("/tmp/work/target/a.txt")]
        ));
        assert!(!can_drop_into(target, &[]));
        assert!(!can_drop_into(
            Path::new("/tmp/other/folder"),
            &[
                PathBuf::from("/tmp/one.txt"),
                PathBuf::from("/tmp/other/folder/inside.txt")
            ]
        ));
    }

    #[test]
    fn first_panel_opens_left_only_past_seventyfive_percent() {
        assert!(!opens_left(0.0, 1180.0));
        assert!(!opens_left(0.5 * 1180.0, 1180.0), "the middle opens right");
        assert!(!opens_left(0.74 * 1180.0, 1180.0));
        assert!(opens_left(0.76 * 1180.0, 1180.0));
        assert!(opens_left(1179.0, 1180.0));
        assert!(!opens_left(500.0, 0.0), "unknown width keeps the default");
    }

    #[test]
    fn insert_index_tracks_the_pointer_and_the_open_gap() {
        // Two rows, no gap yet: the nearest row boundary wins.
        assert_eq!(insert_index(BODY_TOP - 5.0, 2, None, 0), 0);
        assert_eq!(insert_index(BODY_TOP + 13.0, 2, None, 0), 0);
        assert_eq!(insert_index(BODY_TOP + 14.0, 2, None, 0), 1);
        assert_eq!(insert_index(BODY_TOP + 40.0, 2, None, 0), 1);
        assert_eq!(insert_index(BODY_TOP + 41.0, 2, None, 0), 2);
        assert_eq!(insert_index(10_000.0, 2, None, 0), 2);
        // Gap open at 1: the second entry sits one slot lower, and pointing
        // at its top still means "insert before it" instead of after it.
        let slot = ROW_H + ROW_GAP;
        assert_eq!(insert_index(BODY_TOP + slot, 2, Some(1), 0), 1);
        assert_eq!(insert_index(BODY_TOP + 2.0 * slot, 2, Some(1), 0), 1);
        assert_eq!(insert_index(BODY_TOP + 2.0 * slot + 14.0, 2, Some(1), 0), 2);
        assert_eq!(insert_index(BODY_TOP, 2, Some(1), 0), 0);
        // Empty listing: only the end position exists.
        assert_eq!(insert_index(BODY_TOP + 100.0, 0, None, 0), 0);
        // A minimum at the first file (folders first) never opens the gap
        // among the folders, however the pointer enters the listing.
        assert_eq!(insert_index(BODY_TOP - 5.0, 2, None, 1), 1);
        assert_eq!(insert_index(BODY_TOP, 2, Some(1), 1), 1);
        assert_eq!(insert_index(BODY_TOP + 100.0, 1, None, 1), 1);
        assert_eq!(insert_index(BODY_TOP - 5.0, 4, None, 2), 2);
        assert_eq!(insert_index(BODY_TOP + slot, 4, None, 2), 2);
        assert_eq!(insert_index(BODY_TOP + 2.0 * slot + 14.0, 4, None, 2), 3);
    }

    #[test]
    fn preview_label_names_one_file_and_counts_many() {
        let one = FileDrag {
            sources: vec![PathBuf::from("/tmp/Invoice.pdf")],
            lead: PathBuf::from("/tmp/Invoice.pdf"),
            from_drawer: false,
        };
        assert_eq!(one.label(), "Invoice.pdf");
        let many = FileDrag {
            sources: vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")],
            lead: PathBuf::from("/tmp/a"),
            from_drawer: false,
        };
        assert_eq!(many.label(), "2 items");
    }

    #[test]
    fn cascade_listing_puts_folders_first_and_skips_hidden() {
        let root =
            std::env::temp_dir().join(format!("cajonera-cascade-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Zeta")).unwrap();
        std::fs::create_dir_all(root.join("Alpha")).unwrap();
        std::fs::write(root.join("file10.txt"), b"x").unwrap();
        std::fs::write(root.join("file2.txt"), b"xx").unwrap();
        std::fs::write(root.join(".hidden"), b"x").unwrap();

        let entries = list_cascade(&root, false).unwrap();
        let names: Vec<String> = entries
            .iter()
            .map(|entry| entry.display_name().into_owned())
            .collect();
        assert_eq!(names, ["Alpha", "Zeta", "file2.txt", "file10.txt"]);
        assert!(entries[2].size == Some(2));
        assert!(entries[0].modified.is_some());

        let with_hidden = list_cascade(&root, true).unwrap();
        assert!(with_hidden.iter().any(|entry| entry.hidden));
        let _ = std::fs::remove_dir_all(&root);
    }
}
