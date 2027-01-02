//! Independent explorer hosts on Rune's UI thread. The family coordinates session
//! writes, operation IDs, settings and library notifications, and live tab handoffs.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use cajonera_core::{
    Command, GroupId, SessionSnapshot, SidebarSnapshot, TabId, TabState, ToastLevel, ViewMode,
    WindowSnapshot,
    nav::{History, Location},
    session::{DockSide, Workspace, snapshot_from_workspace},
};
use rune::{CloseResponse, El, Tx, WindowHandle, WindowOptions, WindowSpec, col, el, row};

use crate::{
    geometry,
    i18n::t,
    startup::{Launch, SessionStart},
    state::{AppState, SessionSaver, Startup},
    theme::{self, TYPE_BODY_MEDIUM, TYPE_CAPTION},
    views::{
        Ink as _,
        files::FilesPane,
        glyph, icons,
        shell::folder_picker::{FolderPicker, Wanted},
        tabs::{DraggingTab, TabDockUi},
        txt,
    },
};

const TEAR_OUT_GHOST_W: f32 = 268.0;
const TEAR_OUT_GHOST_H: f32 = 108.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TearOutGhostState {
    title: String,
    home: bool,
    copy: bool,
    appearance: theme::Appearance,
}

impl Default for TearOutGhostState {
    fn default() -> Self {
        Self {
            title: String::new(),
            home: false,
            copy: false,
            appearance: theme::Appearance::Dark,
        }
    }
}

struct TearOutGhost {
    app: rune::AppHandle<TearOutGhostState>,
    window: WindowHandle,
    visible: bool,
    last_position: (i32, i32),
    state: TearOutGhostState,
}

fn tear_out_ghost_view(g: &TearOutGhostState, _: &mut rune::Cx<TearOutGhostState>) -> El {
    let p = g.appearance.palette();
    let accent = p.accent.ink();
    let tab_icon = if g.home {
        &icons::HOME
    } else {
        &icons::FOLDER_SOLID
    };
    let action_icon = if g.copy {
        &icons::PLUS
    } else {
        &icons::NEW_WINDOW
    };
    let hint = t(if g.copy {
        "tabs.drag.copy_window_hint"
    } else {
        "tabs.drag.new_window_hint"
    });
    let card = col()
        .w_full()
        .h_full()
        .padding(7.0)
        .gap(6.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(2.0, accent)
        .shadow(6.0, 16.0, accent.alpha(0.36))
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(8.0)
                .gap(7.0)
                .center_y()
                .radius(theme::RADIUS_MD)
                .fill(accent.alpha(0.18))
                .child(glyph(tab_icon, 15.0, accent))
                .child(
                    txt(g.title.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .px(4.0)
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .fill(accent)
                        .child(glyph(action_icon, 13.0, p.bg.ink())),
                )
                .child(
                    txt(hint, TYPE_CAPTION, p.text_primary.ink())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    el().size(TEAR_OUT_GHOST_W, TEAR_OUT_GHOST_H)
        .padding(12.0)
        .child(card)
}

fn open_tear_out_ghost(
    key: String,
    state: TearOutGhostState,
    position: (i32, i32),
) -> TearOutGhost {
    let app = rune::App::new(rune::AppSpec::new(
        "Cajonera",
        (TEAR_OUT_GHOST_W, TEAR_OUT_GHOST_H),
        TearOutGhostState::default,
        tear_out_ghost_view,
    ));
    let app_handle = app.handle();
    let options = WindowOptions::default()
        .transparent(true)
        .borderless(true)
        .click_through(true)
        .always_on_top(true)
        .resizable(false)
        .min_size((0.0, 0.0))
        .position(position)
        .windows(|w| w.no_activate(true).tool_window(true).skip_taskbar(true))
        .linux(|l| l.skip_taskbar(true))
        .macos(|m| m.nonactivating_panel(true).shadow(false));
    let spec = WindowSpec::from_app(key, app)
        .state(state.clone())
        .inactive()
        .options(options);
    let window = rune::open_window(spec);
    TearOutGhost {
        app: app_handle,
        window,
        visible: true,
        last_position: position,
        state,
    }
}

/// Where a tab dragged from another explorer window should land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CrossDropTarget {
    Strip { group: GroupId, gap: usize },
    PanelCenter { group: GroupId },
    PanelEdge { group: GroupId, side: DockSide },
    OuterEdge { side: DockSide },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveTabDrag {
    window: u64,
    tab: TabId,
    title: String,
    home: bool,
    copy: bool,
    /// Folder the tab shows, for a sidebar that pins it.
    folder: Option<PathBuf>,
    /// Section of another window that would pin it, as last told to the source window.
    pin: Option<String>,
    last_outside: Option<(i32, i32, u32)>,
}

struct CrossTransferRequest {
    tab: TabId,
    target_window: u64,
    destination: CrossDropTarget,
    copy: bool,
}

struct CrossTransferDelivery {
    tab: TabState,
    files: Option<FilesPane>,
    history: Option<History>,
    deferred: bool,
    destination: CrossDropTarget,
    copy: bool,
}

#[derive(Default)]
struct Family {
    next_window: u64,
    next_operation: u64,
    next_transfer: u64,
    next_ghost: u64,
    busy: BTreeSet<u64>,
    hosts: BTreeMap<u64, rune::AppHandle<AppState>>,
    window_handles: BTreeMap<u64, WindowHandle>,
    snapshots: BTreeMap<u64, SessionSnapshot>,
    saver: Option<SessionSaver>,
    active_drag: Option<ActiveTabDrag>,
    tear_out_ghost: Option<TearOutGhost>,
    /// Window that chooses a folder or a file for each window that asked.
    pickers: BTreeMap<u64, OpenPicker>,
    cross_requests: BTreeMap<u64, CrossTransferRequest>,
    cross_deliveries: BTreeMap<u64, CrossTransferDelivery>,
    /// Window with tabs that had the focus last.
    last_focused: Option<u64>,
    /// Files cut in one window, so a paste in any other one moves them too.
    cut: Option<OfferedCut>,
    quitting: bool,
}

/// Cut files, whether their clipboard offer still stands, and how to wake their window.
type OfferedCut = (Vec<PathBuf>, Arc<AtomicBool>, Option<rune::Waker>);

struct OpenPicker {
    id: u64,
    window: WindowHandle,
    /// It was asked for in Settings, so it stays above that window.
    over_settings: bool,
}

impl Family {
    fn contains_screen_point(&self, sx: i32, sy: i32) -> bool {
        self.window_handles.values().any(|handle| {
            let Some(p) = handle.placement() else {
                return false;
            };
            let x0 = p.content_position.0;
            let y0 = p.content_position.1;
            let x1 = x0.saturating_add(p.content_size.0 as i32);
            let y1 = y0.saturating_add(p.content_size.1 as i32);
            sx >= x0 && sx < x1 && sy >= y0 && sy < y1
        })
    }

    fn close_tear_out_ghost(&mut self) {
        if let Some(ghost) = self.tear_out_ghost.take() {
            ghost.window.close();
        }
    }

    fn hide_tear_out_ghost(&mut self) {
        if let Some(ghost) = &mut self.tear_out_ghost
            && ghost.visible
        {
            ghost.window.hide();
            ghost.visible = false;
        }
    }

    fn show_or_move_tear_out_ghost(
        &mut self,
        sx: i32,
        sy: i32,
        scale_milli: u32,
        next: TearOutGhostState,
    ) {
        let scale = f64::from(scale_milli.max(100)) / 1000.0;
        let offset_x = (f64::from(TEAR_OUT_GHOST_W) * 0.5 * scale).round() as i32;
        let offset_y = (16.0 * scale).round() as i32;
        let pos = (sx.saturating_sub(offset_x), sy.saturating_add(offset_y));
        if let Some(ghost) = &mut self.tear_out_ghost
            && !ghost.window.is_closed()
        {
            if ghost.state != next {
                ghost.state = next.clone();
                ghost.app.update(move |state, _| *state = next);
            }
            if ghost.last_position != pos {
                ghost.last_position = pos;
                ghost.window.set_position(pos);
            }
            if !ghost.visible {
                ghost.window.show();
                ghost.visible = true;
            }
        } else {
            self.next_ghost += 1;
            let key = format!("tear-out-ghost-{}", self.next_ghost);
            self.tear_out_ghost = Some(open_tear_out_ghost(key, next, pos));
        }
    }

    fn snapshot(&self) -> Option<SessionSnapshot> {
        let mut iter = self.snapshots.values();
        let mut first = iter.next()?.clone();
        first.windows = iter
            .filter_map(|s| {
                Some(WindowSnapshot {
                    window: s.window,
                    sidebar: s.sidebar.clone(),
                    layout: s.layout.clone()?,
                    active_group: s.active_group,
                })
            })
            .collect();
        Some(first)
    }

    fn save(&self) {
        if let Some(saver) = &self.saver
            && let Some(snapshot) = self.snapshot()
        {
            saver.schedule(snapshot);
        }
    }
}

#[derive(Default)]
pub(crate) struct Explorer {
    pub id: u64,
    family: Rc<RefCell<Family>>,
    pub start: Option<SessionStart>,
    config_revision: u64,
    outgoing: Option<Outgoing>,
    incoming: Option<Transfer>,
    launch: Option<Box<Launch>>,
    /// This window is here only to choose a folder or a file.
    pub picker: Option<FolderPicker>,
}

impl Explorer {
    /// Extensions of the files this window can choose; `None` when it does not choose one.
    pub fn offered(&self) -> Option<&'static [&'static str]> {
        match self.picker.as_ref()?.wanted {
            Wanted::Folder => None,
            Wanted::File(extensions) => Some(extensions),
        }
    }

    pub fn register(&self, handle: rune::AppHandle<AppState>) {
        self.family.borrow_mut().hosts.insert(self.id, handle);
    }

    pub fn register_window(&self, window: WindowHandle) {
        self.family
            .borrow_mut()
            .window_handles
            .insert(self.id, window);
    }

    pub fn unregister_window(&self) {
        self.family.borrow_mut().window_handles.remove(&self.id);
    }

    pub fn host(&self, id: u64) -> Option<rune::AppHandle<AppState>> {
        self.family.borrow().hosts.get(&id).cloned()
    }

    pub fn note_focus(&self) {
        if self.picker.is_none() {
            self.family.borrow_mut().last_focused = Some(self.id);
        }
    }

    /// The window with tabs that was used last.
    pub fn front(&self) -> u64 {
        let family = self.family.borrow();
        // Only the windows with tabs have a snapshot.
        let open = |id: &u64| family.hosts.contains_key(id) && family.snapshots.contains_key(id);
        family
            .last_focused
            .filter(|id| open(id))
            .or_else(|| self.picker.is_none().then_some(self.id))
            .or_else(|| family.snapshots.keys().copied().find(|id| open(id)))
            .unwrap_or(self.id)
    }

    /// Another window with a tab in `folder`.
    pub fn window_showing(&self, folder: &std::path::Path) -> Option<u64> {
        let family = self.family.borrow();
        family
            .snapshots
            .iter()
            .find(|(id, snapshot)| {
                **id != self.id
                    && family.hosts.contains_key(id)
                    && snapshot
                        .layout
                        .as_ref()
                        .is_some_and(|layout| crate::show::snapshot_shows(layout, folder))
            })
            .map(|(id, _)| *id)
    }

    /// Shows window `id`, restored when minimized, in front of the others.
    pub fn raise(&self, id: u64) {
        if let Some(host) = self.host(id) {
            host.open();
        }
    }

    /// The receiving hook only applies the change, never persists it again.
    pub fn broadcast<T: Clone + Send + 'static>(&self, data: &T, apply: fn(&mut AppState, T)) {
        for (&id, host) in &self.family.borrow().hosts {
            if id != self.id {
                let value = data.clone();
                host.update(move |s, _| apply(s, value));
            }
        }
    }

    /// Publishes the cut of this window to the others; `None` after a copy.
    pub fn offer_cut(&self, cut: Option<OfferedCut>) {
        self.family.borrow_mut().cut = cut;
    }

    /// The cut that `files`, read from the system clipboard, come from, while it stands.
    pub fn offered_cut(&self, files: &[PathBuf]) -> Option<(Vec<PathBuf>, Arc<AtomicBool>)> {
        let family = self.family.borrow();
        let (sources, owner, _) = family.cut.as_ref()?;
        (owner.load(Ordering::Acquire) && crate::state::published_as(sources, files))
            .then(|| (sources.clone(), owner.clone()))
    }

    /// Ends the cut of `owner` once pasted or cleared, and wakes its window to drop the marks.
    pub fn end_cut(&self, owner: &Arc<AtomicBool>) {
        let ended = self
            .family
            .borrow_mut()
            .cut
            .take_if(|(_, offered, _)| Arc::ptr_eq(offered, owner));
        if let Some((_, owner, wake)) = ended {
            owner.store(false, Ordering::Release);
            if let Some(wake) = wake {
                wake();
            }
        }
    }

    pub fn use_config_hidden(&self) -> bool {
        self.incoming.is_none()
    }

    pub fn primary(&self) -> bool {
        self.id == 0
    }

    fn child(&self, start: SessionStart) -> Self {
        let mut family = self.family.borrow_mut();
        family.next_window += 1;
        Self {
            id: family.next_window,
            family: self.family.clone(),
            start: Some(start),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn sibling(&self) -> Self {
        self.child(SessionStart::Detach)
    }

    pub fn set_saver(&self, saver: SessionSaver) {
        self.family.borrow_mut().saver = Some(saver);
    }

    pub fn record(&self, snapshot: SessionSnapshot) {
        if self.picker.is_some() {
            return;
        }
        let mut family = self.family.borrow_mut();
        family.snapshots.insert(self.id, snapshot);
        family.save();
    }

    pub fn seed_operations(&self, next: u64) {
        let mut family = self.family.borrow_mut();
        family.next_operation = family.next_operation.max(next);
    }

    pub fn allocate_operation(&self, minimum: u64) -> u64 {
        let mut family = self.family.borrow_mut();
        let id = family.next_operation.max(minimum).max(1);
        family.next_operation = id.saturating_add(1);
        id
    }

    pub fn set_busy(&self, busy: bool) {
        let mut family = self.family.borrow_mut();
        if busy {
            family.busy.insert(self.id);
        } else {
            family.busy.remove(&self.id);
        }
    }

    pub fn can_restart(&self) -> bool {
        self.family.borrow().busy.is_empty()
    }

    pub fn can_detach(&self) -> bool {
        self.outgoing.is_none() && self.incoming.is_none()
    }

    pub fn has_host(&self, id: u64) -> bool {
        self.family.borrow().hosts.contains_key(&id)
    }

    pub fn drag_copy(&self) -> bool {
        self.family
            .borrow()
            .active_drag
            .as_ref()
            .is_some_and(|d| d.copy)
    }

    /// The folder shown by `tab` of `window`, while it is being dragged.
    pub fn dragged_folder(&self, window: u64, tab: TabId) -> Option<PathBuf> {
        let family = self.family.borrow();
        let drag = family.active_drag.as_ref()?;
        (drag.window == window && drag.tab == tab).then(|| drag.folder.clone())?
    }

    /// Tells the window of the dragged tab which section of this one is under it: that
    /// window draws the preview, also over the others.
    pub fn set_drag_pin(&self, pin: Option<String>) {
        let host = {
            let mut family = self.family.borrow_mut();
            let Some(drag) = &mut family.active_drag else {
                return;
            };
            if drag.window == self.id || drag.pin == pin {
                return;
            }
            drag.pin.clone_from(&pin);
            let window = drag.window;
            family.hosts.get(&window).cloned()
        };
        if let Some(host) = host {
            host.update(move |source, tx| {
                // The drag may be over by now.
                if source.tab_dock.dragging.is_some() {
                    source.tab_dock.pin = pin;
                    tx.instant();
                }
            });
        }
    }

    pub fn begin_tab_drag(
        &self,
        tab: TabId,
        title: String,
        home: bool,
        copy: bool,
        folder: Option<PathBuf>,
    ) {
        self.family.borrow_mut().active_drag = Some(ActiveTabDrag {
            window: self.id,
            tab,
            title,
            home,
            copy,
            folder,
            pin: None,
            last_outside: None,
        });
        let info = (self.id, tab, copy);
        self.broadcast(&info, |other, (window, tab, copy)| {
            crate::views::tabs::clear_insertions_for_window(other);
            other.tab_dock = TabDockUi {
                dragging: Some(DraggingTab { window, tab }),
                copy,
                ..TabDockUi::default()
            };
            other.close_layouts();
        });
    }

    pub fn set_tab_drag_copy(&self, copy: bool, can_tear_out: bool, appearance: theme::Appearance) {
        let mut family = self.family.borrow_mut();
        let outside = if let Some(active) = &mut family.active_drag
            && active.window == self.id
        {
            active.copy = copy;
            active
                .last_outside
                .map(|(sx, sy, scale)| (sx, sy, scale, active.title.clone(), active.home))
        } else {
            None
        };
        if let Some((sx, sy, scale, title, home)) = outside {
            if can_tear_out {
                family.show_or_move_tear_out_ghost(
                    sx,
                    sy,
                    scale,
                    TearOutGhostState {
                        title,
                        home,
                        copy,
                        appearance,
                    },
                );
            } else {
                family.hide_tear_out_ghost();
            }
        }
        drop(family);
        self.broadcast(&copy, |other, copy| {
            if other.tab_dock.dragging.is_some() && other.tab_dock.copy != copy {
                other.tab_dock.copy = copy;
            }
        });
    }

    pub fn end_tab_drag(&self) {
        let owned = {
            let mut family = self.family.borrow_mut();
            if family
                .active_drag
                .as_ref()
                .is_some_and(|d| d.window == self.id)
            {
                family.active_drag = None;
                family.close_tear_out_ghost();
                true
            } else {
                false
            }
        };
        if owned {
            self.broadcast(&(), |other, ()| {
                crate::views::tabs::clear_insertions_for_window(other);
                other.tab_dock = TabDockUi::default();
            });
        }
    }
}

// Match Rune's inner_position: flip AppKit points around the primary
// display, then use the source window's backing scale, even off-screen.
#[cfg(any(target_os = "macos", test))]
fn appkit_to_screen(x: f64, y: f64, primary_height: f64, scale: f64) -> (i32, i32) {
    (
        (x * scale).round() as i32,
        ((primary_height - y) * scale).round() as i32,
    )
}

#[test]
fn appkit_cursor_matches_rune_screen_coordinates() {
    assert_eq!(appkit_to_screen(10.5, 800., 800., 2.), (21, 0));
    assert_eq!(appkit_to_screen(-100., 850., 800., 2.), (-200, -100));
    assert_eq!(appkit_to_screen(20., -30., 800., 1.), (20, 830));
}

fn cursor_screen_position(_scale: f64) -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        cajonera_winshare::cursor_screen_position()
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSEvent, NSScreen};
        let screens = NSScreen::screens(objc2::MainThreadMarker::new()?);
        let height = screens.firstObject()?.frame().size.height;
        let point = NSEvent::mouseLocation();
        Some(appkit_to_screen(point.x, point.y, height, _scale))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

fn update_tear_out_ghost_at(s: &AppState, sx: i32, sy: i32, scale: f64, copy: bool) {
    let scale_milli = (scale * 1000.0).round().clamp(100.0, 8000.0) as u32;
    let can_tear_out = copy || s.workspace.total_tab_count() > 1;
    let appearance = s.appearance();
    let mut family = s.windows.family.borrow_mut();
    let inside = family.contains_screen_point(sx, sy);
    let info = if let Some(active) = &mut family.active_drag
        && active.window == s.windows.id
    {
        active.last_outside = (!inside).then_some((sx, sy, scale_milli));
        Some((active.title.clone(), active.home))
    } else {
        None
    };
    if inside || !can_tear_out {
        family.hide_tear_out_ghost();
    } else if let Some((title, home)) = info {
        family.show_or_move_tear_out_ghost(
            sx,
            sy,
            scale_milli,
            TearOutGhostState {
                title,
                home,
                copy,
                appearance,
            },
        );
    }
}

/// Polls the desktop cursor while this window owns an active tab drag so the
/// floating tear-out preview keeps following smoothly even when Rune routes
/// outside-window pointer moves away from `on_window_event`.
pub(crate) fn poll_tear_out_ghost(s: &AppState, tx: &mut Tx) {
    if !s
        .tab_dock
        .dragging
        .is_some_and(|d| d.window == s.windows.id)
    {
        return;
    }
    let Some(window) = &s.window else { return };
    let scale = window.scale().unwrap_or(1.0);
    if let Some((sx, sy)) = cursor_screen_position(scale) {
        update_tear_out_ghost_at(s, sx, sy, scale, s.tab_dock.copy);
        tx.wake_after(std::time::Duration::from_millis(16));
    }
}

/// Tracks the pointer while dragging a tab so leaving every Cajonera window shows a
/// floating desktop preview card right under the cursor (Windows, macOS and X11).
pub(crate) fn on_window_event(s: &mut AppState, ev: &rune::WindowEvent, tx: &mut Tx) -> bool {
    if !s
        .tab_dock
        .dragging
        .is_some_and(|d| d.window == s.windows.id)
    {
        return false;
    }
    let rune::WindowEvent::PointerMoved {
        physical_x,
        physical_y,
        mods,
        ..
    } = ev
    else {
        return false;
    };
    let copy = mods.ctrl || mods.cmd;
    if s.tab_dock.copy != copy {
        s.tab_dock.copy = copy;
        s.windows.set_tab_drag_copy(
            copy,
            copy || s.workspace.total_tab_count() > 1,
            s.appearance(),
        );
        tx.instant();
    }
    let Some(placement) = s.window.as_ref().and_then(|w| w.placement()) else {
        return false;
    };
    let sx = placement
        .content_position
        .0
        .saturating_add(physical_x.round() as i32);
    let sy = placement
        .content_position
        .1
        .saturating_add(physical_y.round() as i32);
    update_tear_out_ghost_at(s, sx, sy, placement.scale, copy);
    false
}

// Both hosts run on the UI thread. Workers never touch the live file view.
struct LiveTab {
    workspace: Workspace,
    files: Option<FilesPane>,
    history: Option<History>,
    show_hidden: bool,
    deferred: bool,
}

enum Stage {
    Starting,
    Ready(rune::Waker),
    Delivered(Box<LiveTab>),
    Cancelled,
}

struct Handoff {
    source: Option<rune::Waker>,
    stage: Stage,
}

type Transfer = Rc<RefCell<Handoff>>;

struct Outgoing {
    tab: TabId,
    target: u64,
    copy: bool,
    handle: WindowHandle,
    transfer: Transfer,
}

fn child_state(s: &AppState, windows: Explorer) -> AppState {
    AppState {
        windows,
        paths: s.paths.clone(),
        home: s.home.clone(),
        ..AppState::default()
    }
}

fn spec(s: &AppState, windows: Explorer) -> WindowSpec<AppState> {
    spec_for(child_state(s, windows))
}

fn spec_for(child: AppState) -> WindowSpec<AppState> {
    let key = format!("explorer-{}", child.windows.id);
    WindowSpec::from_app(key, crate::explorer_app(false)).state(child)
}

fn open(s: &AppState, windows: Explorer, position: Option<(i32, i32)>) -> WindowHandle {
    let mut spec = spec(s, windows);
    if let Some(pos) = position {
        let options = spec.options.clone().position(pos);
        spec = spec.options(options);
    }
    rune::open_window(spec)
}

/// The start of a window with one tab at `location`, that looks like this one.
fn start_at(s: &AppState, location: Location) -> SessionStart {
    let view = s
        .workspace
        .active_pane()
        .map_or(ViewMode::Details, |pane| pane.normal_view().0);
    let mut workspace = Workspace::new();
    workspace.open_tab(location, view);
    let snapshot = snapshot_from_workspace(
        &workspace,
        Default::default(),
        SidebarSnapshot {
            width: s.shell.sidebar.resolved_width(),
            visible: !s.shell.sidebar_collapsed,
        },
    );
    SessionStart::Restore(Box::new(WindowSnapshot {
        window: snapshot.window,
        sidebar: snapshot.sidebar,
        layout: snapshot.layout.expect("new tab"),
        active_group: 0,
    }))
}

pub(crate) fn new_window(s: &AppState) {
    // A second window would outlive the choice and keep the caller waiting.
    if s.is_picker() {
        return;
    }
    let Some(pane) = s.workspace.active_pane() else {
        return;
    };
    let start = start_at(s, pane.nav.current.clone());
    open(s, s.windows.child(start), None);
}

/// Logical size of the window that chooses a folder or a file.
const PICKER_SIZE: (f64, f64) = (920.0, 600.0);

/// What to ask for in a window that chooses a folder or a file.
pub(crate) struct Ask {
    pub wanted: Wanted,
    /// Folder the window opens at; the home page without one.
    pub start: Option<PathBuf>,
    /// What it is for.
    pub title: String,
    /// Text of the button that chooses.
    pub button: String,
    /// Settings asked for it, so it goes above that window instead of this one.
    pub over_settings: bool,
}

/// Open a window of our own to choose a folder or a file, instead of the system dialog.
/// `accept` runs in this window with what was chosen.
pub(crate) fn pick(
    s: &AppState,
    ask: Ask,
    accept: impl FnOnce(&mut AppState, PathBuf, &mut Tx) + Send + 'static,
) {
    close_picker(s);
    let owner = s.windows.id;
    let start = ask.start.map_or(Location::Home, Location::Folder);
    let settings = s.settings_window.clone().filter(|_| ask.over_settings);
    let over_settings = settings.is_some();
    let over = settings.clone().or_else(|| s.window.clone());
    let mut child = s.windows.child(start_at(s, start));
    child.picker = Some(FolderPicker {
        owner,
        settings,
        wanted: ask.wanted,
        title: ask.title,
        button: ask.button,
        accept: Some(Box::new(accept)),
    });
    let id = child.id;
    let mut spec = spec(s, child);
    if let Some(window) = over {
        if let Some(place) = window.placement() {
            let (w, h) = (PICKER_SIZE.0 * place.scale, PICKER_SIZE.1 * place.scale);
            let middle = |start: i32, length: u32, size: f64| {
                start.saturating_add(((f64::from(length) - size) / 2.0) as i32)
            };
            let options = spec
                .options
                .clone()
                .physical_size((w as u32, h as u32))
                .position((
                    middle(place.content_position.0, place.content_size.0, w),
                    middle(place.content_position.1, place.content_size.1, h).max(0),
                ));
            spec = spec.options(options);
        }
        // This is for Linux; see `attach_picker` and `focus_picker`.
        spec = spec.transient_for(window).modal(true);
    }
    let window = rune::open_window(spec);
    s.windows.family.borrow_mut().pickers.insert(
        owner,
        OpenPicker {
            id,
            window,
            over_settings,
        },
    );
}

#[cfg(windows)]
fn native_handle(window: &WindowHandle) -> Option<isize> {
    use rune::raw_window_handle::RawWindowHandle;
    window
        .with_raw_handle(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
        .ok()
        .flatten()
}

/// On Windows, tie the window that chooses to the one that asked: the system keeps it above
/// and minimizes both together. Runs whenever the native window is created.
pub(crate) fn attach_picker(s: &AppState) {
    let (Some(picker), Some(window)) = (&s.windows.picker, &s.window) else {
        return;
    };
    #[cfg(windows)]
    {
        let family = s.windows.family.borrow();
        let owner = picker.above(&family.window_handles).and_then(native_handle);
        if let (Some(window), Some(owner)) = (native_handle(window), owner)
            && let Err(error) = cajonera_winshare::set_window_owner(window, owner)
        {
            tracing::warn!(%error, "the folder window is not tied to its owner");
        }
    }
    #[cfg(not(windows))]
    let _ = (picker, window);
}

/// Bring forward the window that chooses for this one, if there is one. `settings` says
/// whether it is Settings that got the focus.
pub(crate) fn focus_picker(s: &AppState, settings: bool) {
    let family = s.windows.family.borrow();
    if let Some(picker) = family.pickers.get(&s.windows.id)
        && picker.over_settings == settings
        && !picker.window.is_closed()
    {
        picker.window.focus();
    }
}

/// Settings is closing: what it asked for has nowhere to go.
pub(crate) fn close_settings_picker(s: &AppState) {
    let asked = |picker: &OpenPicker| picker.over_settings;
    let over = s
        .windows
        .family
        .borrow()
        .pickers
        .get(&s.windows.id)
        .is_some_and(asked);
    if over {
        close_picker(s);
    }
}

/// Close the window that chooses for this one.
fn close_picker(s: &AppState) {
    let picker = s.windows.family.borrow_mut().pickers.remove(&s.windows.id);
    let Some(picker) = picker else {
        return;
    };
    // The system destroys a window along with its owner, before Rune can close it.
    #[cfg(windows)]
    if picker.over_settings
        && let Some(window) = native_handle(&picker.window)
        && let Err(error) = cajonera_winshare::set_window_owner(window, 0)
    {
        tracing::warn!(%error, "the folder window is still tied to Settings");
    }
    picker.window.close();
}

/// End this window, opened to choose a folder or a file, with `chosen` or without any.
pub(crate) fn finish_picker(s: &mut AppState, chosen: Option<PathBuf>) {
    let Some(picker) = &mut s.windows.picker else {
        return;
    };
    if let Some(chosen) = chosen
        && let Some(host) = s.windows.family.borrow().hosts.get(&picker.owner)
        && let Some(accept) = picker.accept.take()
    {
        host.update(move |owner, tx| accept(owner, chosen, tx));
    }
    if let Some(window) = &s.window {
        window.close();
    }
}

pub(crate) fn restore(s: &AppState, snapshot: WindowSnapshot) {
    rune::open_window(restored_spec(s, snapshot));
}

fn restored_spec(s: &AppState, snapshot: WindowSnapshot) -> WindowSpec<AppState> {
    let window = snapshot.window;
    let child = s
        .windows
        .child(SessionStart::Restore(Box::new(snapshot.clone())));
    // Keep the saved layout while its native host and workers are starting.
    child
        .family
        .borrow_mut()
        .snapshots
        .insert(child.id, snapshot.into());
    let mut child = child_state(s, child);
    child.window_memory = geometry::WindowMemory::restored(window);
    let spec = spec_for(child);
    match geometry::placement(window) {
        Some(placement) => spec.window_placement(placement),
        None => spec,
    }
}

pub(crate) fn detach(s: &mut AppState, tab: TabId) {
    detach_at(s, tab, None, false);
}

pub(crate) fn detach_at(s: &mut AppState, tab: TabId, position: Option<(i32, i32)>, copy: bool) {
    if s.is_picker() || !s.windows.can_detach() || s.workspace.find_tab(tab).is_none() {
        return;
    }
    let transfer = Rc::new(RefCell::new(Handoff {
        source: s.wake.clone(),
        stage: Stage::Starting,
    }));
    let mut child = s.windows.child(SessionStart::Detach);
    child.incoming = Some(transfer.clone());
    let target = child.id;
    let handle = open(s, child, position);
    s.windows.outgoing = Some(Outgoing {
        tab,
        target,
        copy,
        handle,
        transfer,
    });
}

/// Native creation and worker startup have both succeeded. Only now may
/// the source release its live tab. A failed launch never takes ownership.
pub(crate) fn loaded(s: &mut AppState, launch: Launch) {
    if let Some(transfer) = &s.windows.incoming {
        let mut handoff = transfer.borrow_mut();
        if matches!(handoff.stage, Stage::Starting)
            && let Some(wake) = &s.wake
        {
            s.windows.launch = Some(Box::new(launch));
            handoff.stage = Stage::Ready(wake.clone());
            if let Some(source) = &handoff.source {
                source();
            }
        }
    } else {
        crate::poll::install(s, launch);
    }
}

fn take_tab(s: &mut AppState, tab: TabId, target: u64) -> Option<Box<LiveTab>> {
    let active = s.workspace.active_tab().is_some_and(|t| t.id == tab);
    let tab = s.workspace.detach_tab(tab)?;
    let pane = tab.pane.id;
    let mut files = s.files.remove(&pane);
    if let Some(files) = &mut files {
        files.change_window();
    }
    let live = Box::new(LiveTab {
        workspace: Workspace::from_tabs(vec![tab], 0),
        files,
        history: s.histories.remove(&pane),
        show_hidden: s.show_hidden,
        deferred: s.deferred_network_panes.contains(&pane),
    });
    let snapshot = snapshot_from_workspace(
        &live.workspace,
        Default::default(),
        SidebarSnapshot {
            width: s.shell.sidebar.resolved_width(),
            visible: !s.shell.sidebar_collapsed,
        },
    );
    // Record both sides together, even if the process quits before the next poll.
    s.windows
        .family
        .borrow_mut()
        .snapshots
        .insert(target, snapshot);
    s.forget_tab(pane, active);
    s.schedule_session_save();
    Some(live)
}

fn clone_tab(s: &mut AppState, tab: TabId, target: u64) -> Option<Box<LiveTab>> {
    let cloned = s.workspace.clone_tab_for_export(tab)?;
    let pane = cloned.pane.id;
    let live = Box::new(LiveTab {
        workspace: Workspace::from_tabs(vec![cloned], 0),
        files: None,
        history: s.histories.get(&pane).cloned(),
        show_hidden: s.show_hidden,
        deferred: s.deferred_network_panes.contains(&pane),
    });
    let snapshot = snapshot_from_workspace(
        &live.workspace,
        Default::default(),
        SidebarSnapshot {
            width: s.shell.sidebar.resolved_width(),
            visible: !s.shell.sidebar_collapsed,
        },
    );
    s.windows
        .family
        .borrow_mut()
        .snapshots
        .insert(target, snapshot);
    s.schedule_session_save();
    Some(live)
}

/// Ask another open explorer window to transfer or copy `tab` into this window.
pub(crate) fn request_cross_window_transfer(
    s: &mut AppState,
    source_window: u64,
    tab: TabId,
    destination: CrossDropTarget,
    copy: bool,
) -> bool {
    if source_window == s.windows.id {
        return false;
    }
    let (source_host, transfer_id) = {
        let mut family = s.windows.family.borrow_mut();
        let Some(host) = family.hosts.get(&source_window).cloned() else {
            return false;
        };
        family.next_transfer += 1;
        let id = family.next_transfer;
        family.cross_requests.insert(
            id,
            CrossTransferRequest {
                tab,
                target_window: s.windows.id,
                destination,
                copy,
            },
        );
        (host, id)
    };
    source_host.update(move |source, tx| fulfill_cross_window_transfer(source, tx, transfer_id));
    true
}

fn fulfill_cross_window_transfer(s: &mut AppState, tx: &mut Tx, transfer_id: u64) {
    let Some(req) = s
        .windows
        .family
        .borrow_mut()
        .cross_requests
        .remove(&transfer_id)
    else {
        return;
    };
    let Some(target_host) = s
        .windows
        .family
        .borrow()
        .hosts
        .get(&req.target_window)
        .cloned()
    else {
        return;
    };
    if s.workspace.find_tab(req.tab).is_none() {
        return;
    }

    let (delivery, close_source) = if req.copy {
        let Some(tab) = s.workspace.clone_tab_for_export(req.tab) else {
            return;
        };
        let pane = tab.pane.id;
        (
            CrossTransferDelivery {
                tab,
                files: None,
                history: s.histories.get(&pane).cloned(),
                deferred: s.deferred_network_panes.contains(&pane),
                destination: req.destination,
                copy: true,
            },
            false,
        )
    } else {
        let active = s.workspace.active_tab().is_some_and(|t| t.id == req.tab);
        let Some(tab) = s.workspace.detach_tab(req.tab) else {
            return;
        };
        let pane = tab.pane.id;
        let mut files = s.files.remove(&pane);
        if let Some(files) = &mut files {
            files.change_window();
        }
        let history = s.histories.remove(&pane);
        let deferred = s.deferred_network_panes.contains(&pane);
        let close_source = s.workspace.is_empty()
            && s.ops.is_empty()
            && s.admin_ops.is_empty()
            && s.windows.can_detach();
        if close_source {
            s.send(Command::ReleasePane { pane });
            s.pane_generations.remove(&pane);
            s.pending_recent.remove(&pane);
            s.deferred_network_panes.remove(&pane);
            s.dirty_panes.remove(&pane);
            s.folder_highlights.invalidate_pane(pane);
        } else {
            s.forget_tab(pane, active);
            s.schedule_session_save();
        }
        (
            CrossTransferDelivery {
                tab,
                files,
                history,
                deferred,
                destination: req.destination,
                copy: false,
            },
            close_source,
        )
    };

    let delivery_id = {
        let mut family = s.windows.family.borrow_mut();
        family.next_transfer += 1;
        let id = family.next_transfer;
        family.cross_deliveries.insert(id, delivery);
        id
    };
    target_host.update(move |dest, dest_tx| receive_cross_window_tab(dest, dest_tx, delivery_id));
    if close_source {
        tx.close_window();
    }
}

fn receive_cross_window_tab(s: &mut AppState, tx: &mut Tx, delivery_id: u64) {
    let Some(delivery) = s
        .windows
        .family
        .borrow_mut()
        .cross_deliveries
        .remove(&delivery_id)
    else {
        return;
    };
    let copy = delivery.copy;
    let tab_backup = delivery.tab.clone();
    let (ids, docked) =
        match delivery.destination {
            CrossDropTarget::Strip { group, gap } => (
                s.workspace.insert_external_tab(delivery.tab, group, gap),
                false,
            ),
            CrossDropTarget::PanelCenter { group } => {
                let end = s
                    .workspace
                    .group(group)
                    .map_or(usize::MAX, |g| g.tabs.len());
                (
                    s.workspace.insert_external_tab(delivery.tab, group, end),
                    false,
                )
            }
            CrossDropTarget::PanelEdge { group, side } => match s
                .workspace
                .dock_external_tab_to_group(delivery.tab, group, side)
            {
                Ok(ids) => (Some(ids), true),
                Err(_) => {
                    let end = s
                        .workspace
                        .group(group)
                        .map_or(usize::MAX, |g| g.tabs.len());
                    (
                        s.workspace.insert_external_tab(tab_backup, group, end),
                        false,
                    )
                }
            },
            CrossDropTarget::OuterEdge { side } => {
                match s.workspace.dock_external_tab_to_outer(delivery.tab, side) {
                    Ok(ids) => (Some(ids), true),
                    Err(_) => {
                        let group = s.workspace.active_group_id().unwrap_or(GroupId(0));
                        let end = s
                            .workspace
                            .group(group)
                            .map_or(usize::MAX, |g| g.tabs.len());
                        (
                            s.workspace.insert_external_tab(tab_backup, group, end),
                            false,
                        )
                    }
                }
            }
        };
    let Some((new_tab, new_pane)) = ids else {
        return;
    };
    if let Some(mut files) = delivery.files {
        files.set_appearance(s.appearance());
        s.files.insert(new_pane, files);
    }
    if let Some(history) = delivery.history {
        s.histories.insert(new_pane, history);
    }
    if delivery.deferred {
        s.deferred_network_panes.insert(new_pane);
    }
    s.exit_virtual_views();
    for (pane_id, files) in &mut s.files {
        files.set_focused(*pane_id == new_pane);
    }
    s.mark_session_dirty();
    s.sync_shell();
    s.activate_visible_panes();
    s.schedule_session_save();
    if let Some(window) = &s.window {
        window.focus();
    }
    tx.animated();
    if docked {
        crate::views::tabs::announce_tab_dock_public(s, new_tab, copy, tx);
    } else {
        crate::views::tabs::announce_tab_move_public(s, new_tab, tx);
    }
}

fn receive(s: &mut AppState, mut launch: Launch, live: LiveTab) {
    let pane = live.workspace.active_pane().expect("detached tab").id;
    launch.outcome.workspace = live.workspace;
    launch.outcome.report.clear();
    launch.restored = true;
    if let Some(snapshot) = s.windows.family.borrow().snapshots.get(&s.windows.id) {
        launch.outcome.sidebar = snapshot.sidebar.clone();
    }
    if let Some(files) = live.files {
        s.files.insert(pane, files);
    }
    if let Some(history) = live.history {
        s.histories.insert(pane, history);
    }
    if live.deferred
        && let Some(path) = launch
            .outcome
            .workspace
            .active_pane()
            .and_then(|p| p.nav.current.folder())
    {
        s.startup_deferred_paths.insert(path.to_owned());
    }
    s.show_hidden = live.show_hidden;
    crate::poll::install(s, launch);
}

fn publish_config(s: &mut AppState) {
    let Some(file) = &s.config else { return };
    if file.saved_revision() <= s.windows.config_revision {
        return;
    }
    s.windows.config_revision = file.saved_revision();
    s.windows.broadcast(file, |other, file| {
        if other
            .config
            .as_ref()
            .is_some_and(|previous| previous.saved_revision() < file.saved_revision())
        {
            other.windows.config_revision = file.saved_revision();
            crate::views::shell::preferences::apply_saved_config(other, file);
            crate::views::shell::sidebar_sections::rebuild_sections(other);
            crate::views::shell::icon_overrides::refresh_folder_icons(other);
        }
    });
}

pub(crate) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    publish_config(s);
    if let Some(transfer) = s.windows.incoming.clone() {
        let mut handoff = transfer.borrow_mut();
        if matches!(handoff.stage, Stage::Cancelled) {
            tx.close_window();
            return false;
        }
        if matches!(handoff.stage, Stage::Delivered(_)) {
            let Stage::Delivered(live) = std::mem::replace(&mut handoff.stage, Stage::Cancelled)
            else {
                unreachable!()
            };
            let launch = s.windows.launch.take().expect("ready explorer");
            receive(s, *launch, *live);
            s.windows.incoming = None;
            return true;
        }
    }
    let Some(out) = s.windows.outgoing.take() else {
        return false;
    };
    if out.handle.is_closed() || matches!(out.transfer.borrow().stage, Stage::Cancelled) {
        s.push_toast(ToastLevel::Error, t("tabs.window_failed"));
        return true;
    }
    let transfer = out.transfer.clone();
    let mut handoff = transfer.borrow_mut();
    if let Stage::Ready(wake) = &handoff.stage {
        let wake = wake.clone();
        let live = if out.copy {
            clone_tab(s, out.tab, out.target)
        } else {
            take_tab(s, out.tab, out.target)
        };
        handoff.stage = live.map_or(Stage::Cancelled, Stage::Delivered);
        wake();
        return true;
    }
    s.windows.outgoing = Some(out);
    tx.wake_after(std::time::Duration::from_millis(150));
    false
}

pub(crate) fn request_close(s: &mut AppState, tx: &mut Tx) -> CloseResponse {
    if s.force_close {
        return CloseResponse::Close;
    }
    if !s.admin_ops.is_empty()
        || s.windows.outgoing.is_some()
        || s.windows
            .incoming
            .as_ref()
            .is_some_and(|t| matches!(t.borrow().stage, Stage::Delivered(_)))
    {
        s.push_toast(ToastLevel::Warning, t("undo.busy"));
        CloseResponse::Defer
    } else if !s.ops.is_empty() {
        s.shell.overlays.confirm = Some(crate::views::shell::ConfirmDialog {
            title: t("window.close_ops.title"),
            message: t("window.close_ops.message"),
            confirm: t("window.close_ops.confirm"),
            action: crate::views::shell::ConfirmCmd::CloseWindow,
            targets: Vec::new(),
            arg: None,
            admin_request: None,
        });
        tx.focus_when_shown("confirm/cancel", true);
        CloseResponse::Defer
    } else {
        CloseResponse::Close
    }
}

fn shutdown(s: &mut AppState) {
    if let Some(mut core) = s.core.take() {
        core.shutdown();
    }
    s.folder_views.finish();
    crate::usage::leave_all(s);
    s.usage.finish();
}

pub(crate) fn closed(s: &mut AppState, _: &mut Tx) {
    if let Some(picker) = s.picker.as_mut() {
        picker.write_cancelled();
    }
    s.floating_menu.parent_closed();
    if !s.is_picker() {
        publish_config(s);
    }
    s.windows.end_tab_drag();
    close_picker(s);
    {
        let mut family = s.windows.family.borrow_mut();
        if let Some(picker) = &s.windows.picker
            && family
                .pickers
                .get(&picker.owner)
                .is_some_and(|open| open.id == s.windows.id)
            && family.pickers.remove(&picker.owner).is_some()
            && let Some(above) = picker.above(&family.window_handles)
        {
            above.focus();
        }
        family.hosts.remove(&s.windows.id);
        family.window_handles.remove(&s.windows.id);
    }
    s.windows.set_busy(false);
    if let Some(transfer) = s.windows.incoming.take() {
        let mut handoff = transfer.borrow_mut();
        handoff.stage = Stage::Cancelled;
        if let Some(source) = &handoff.source {
            source();
        }
    }
    if !s.is_picker() && !s.workspace.is_empty() {
        s.schedule_session_save();
    }
    let mut family = s.windows.family.borrow_mut();
    if !s.is_picker()
        && !rune::quitting()
        && !family.quitting
        && s.startup == Startup::Ready
        && family.snapshots.len() > 1
    {
        family.snapshots.remove(&s.windows.id);
        family.save();
    }
    drop(family);
    shutdown(s);
}

pub(crate) fn quit(s: &mut AppState, _: &mut Tx) {
    if let Some(picker) = s.picker.as_mut() {
        picker.write_cancelled();
    }
    if !s.is_picker() {
        s.schedule_session_save();
    }
    shutdown(s);
    let mut family = s.windows.family.borrow_mut();
    family.close_tear_out_ghost();
    if !family.quitting {
        family.quitting = true;
        // Rune can end the process before dropping the retained trees. Join the
        // single writer here so a fast last-window close cannot resurrect a sibling.
        drop(family.saver.take());
        cajonera_core::network::rclone::shutdown_all();
        rune_updater::on_quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::files::FilesHost;
    use cajonera_core::{
        EntryKind, FileEntry, MetaState, OpKind, SplitAxis, ViewMode,
        config::{Paths, SessionStore},
        nav::Location,
        session::{SessionRestoreMode, restore as restore_session},
    };
    use std::time::Duration;

    fn on_ui(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(12 * 1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    fn pair(root: &std::path::Path) -> (AppState, AppState, TabId) {
        let paths = Paths::with_roots(root.join("config"), root.join("state"), root.join("cache"));
        let mut source = AppState {
            startup: Startup::Ready,
            home: Some(root.into()),
            paths: Some(paths.clone()),
            ..AppState::default()
        };
        source.workspace.open_tab(root, ViewMode::Details);
        source
            .workspace
            .split_active(SplitAxis::Horizontal, 0.4, root, ViewMode::List)
            .unwrap();
        source.sync_shell();
        source.activate_visible_panes();
        let tab = source.workspace.active_tab().unwrap().id;
        let mut windows = source.windows.child(SessionStart::Detach);
        let transfer = Rc::new(RefCell::new(Handoff {
            source: None,
            stage: Stage::Starting,
        }));
        windows.incoming = Some(transfer.clone());
        source.windows.outgoing = Some(Outgoing {
            tab,
            target: windows.id,
            copy: false,
            handle: WindowHandle::new("test"),
            transfer,
        });
        let destination = AppState {
            windows,
            startup: Startup::Running,
            wake: Some(Arc::new(|| {})),
            paths: Some(paths),
            home: Some(root.into()),
            ..AppState::default()
        };
        (source, destination, tab)
    }

    #[test]
    fn each_window_keeps_its_own_frame() {
        on_ui(|| {
            let root = tempfile::tempdir().unwrap();
            let frame = |x| cajonera_core::WindowGeometry {
                x,
                y: 30,
                width: 900,
                height: 600,
                maximized: false,
                scale: 1.0,
            };
            let mut first = AppState::default();
            first.workspace.open_tab(root.path(), ViewMode::Details);
            let mut second = child_state(&first, first.windows.child(SessionStart::Detach));
            second.workspace.open_tab(root.path(), ViewMode::Details);
            for (state, x) in [(&mut first, 10), (&mut second, 500)] {
                state.window_memory = geometry::WindowMemory::restored(frame(x));
                state.mark_session_dirty();
                state.schedule_session_save();
            }
            let mut saved = first.windows.family.borrow().snapshot().unwrap();
            assert_eq!(saved.window, frame(10));
            assert_eq!(saved.windows[0].window, frame(500));

            // Reopening the second one keeps its frame before the workspace has loaded.
            let restored = AppState::default();
            drop(restored_spec(&restored, saved.windows.remove(0)));
            let family = restored.windows.family.borrow();
            assert_eq!(family.snapshots[&1].window, frame(500));
        });
    }

    #[test]
    fn failed_window_never_removes_the_source_tab() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let (mut source, _destination, tab) = pair(dir.path());
            let mut tx = Tx::default();
            assert!(!poll(&mut source, &mut tx));
            source
                .windows
                .outgoing
                .as_ref()
                .unwrap()
                .handle
                .mark_closed(Some("failed".into()));
            assert!(poll(&mut source, &mut tx));
            assert!(source.workspace.find_tab(tab).is_some());
            assert_eq!(source.workspace.group_count(), 2);
            assert!(!source.workspace.can_reopen_tab());
            assert!(source.windows.can_detach());
        });
    }

    #[test]
    fn ready_window_gets_the_live_tab_and_keeps_the_other_listing_intact() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let (mut source, mut destination, tab) = pair(dir.path());
            let left = source.visible_panes()[0];
            let generation = source.pane_generations[&left];
            let pane = source.active_pane_id().unwrap();
            let folder = dir.path().join("second");
            std::fs::create_dir(&folder).unwrap();
            source.open_path(pane, &folder, true);
            let path = folder.join("item.txt");
            let files = source.files_pane_mut();
            files.change_directory(
                &folder,
                vec![FileEntry {
                    id: 1,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(path.clone()),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(path.clone()),
                    ))
                    .1,
                    kind: EntryKind::File,
                    readonly: false,
                    hidden: false,
                    size: Some(2),
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Ready,
                    extra: None,
                }],
            );
            files.files_mut().selection.select_only(&path);
            let launch = crate::startup::load_fixture(&destination);
            loaded(&mut destination, launch);
            assert!(source.workspace.find_tab(tab).is_some());
            let mut tx = Tx::default();
            assert!(poll(&mut source, &mut tx));
            assert_eq!(source.workspace.group_count(), 1);
            assert_eq!(source.pane_generations[&left], generation);
            assert!(!source.pane_generations.contains_key(&pane));
            assert!(!source.files.contains_key(&pane));
            assert!(!source.workspace.can_reopen_tab());
            assert!(matches!(
                request_close(&mut destination, &mut tx),
                CloseResponse::Defer
            ));
            assert!(poll(&mut destination, &mut tx));
            assert_eq!(destination.workspace.active_tab().unwrap().id, tab);
            assert_eq!(destination.active_folder(), Some(folder.as_path()));
            assert!(destination.histories[&pane].can_back());
            assert_eq!(destination.selection_in_order(), vec![path]);
            assert!(destination.pane_generations.contains_key(&pane));
            destination.new_tab();
            assert_eq!(destination.workspace.total_tab_count(), 2);
            assert_eq!(source.workspace.total_tab_count(), 1);
        });
    }

    #[test]
    fn saved_preferences_reach_the_other_host_without_resetting_its_location() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let config = cajonera_core::config::ConfigFile::load(dir.path().join("config.toml"));
            let mut source = AppState {
                config: Some(config.clone()),
                ..Default::default()
            };
            let mut other = AppState {
                windows: source.windows.child(SessionStart::Detach),
                config: Some(config),
                show_hidden: true,
                ..Default::default()
            };
            other.workspace.open_tab(dir.path(), ViewMode::List);
            let app = rune::App::new(rune::AppSpec::new(
                "other",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            other.windows.register(app.handle());
            let mut runtime = app
                .init(move || other)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));
            let file = source.config.as_mut().unwrap();
            file.config_mut().appearance.icon_size = 96;
            file.save().unwrap();
            publish_config(&mut source);
            let _ = runtime.frame(0.);
            assert_eq!(
                runtime
                    .state
                    .config
                    .as_ref()
                    .unwrap()
                    .config()
                    .appearance
                    .icon_size,
                96
            );
            assert_eq!(runtime.state.active_folder(), Some(dir.path()));
            assert!(runtime.state.show_hidden);
        });
    }

    #[test]
    fn a_picker_gives_its_folder_to_the_owner_and_stays_out_of_the_session() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let owner = AppState {
                startup: Startup::Ready,
                ..Default::default()
            };
            let mut child = owner.windows.child(SessionStart::Detach);
            child.picker = Some(FolderPicker {
                owner: owner.windows.id,
                settings: None,
                wanted: Wanted::Folder,
                title: "Choose".into(),
                button: "OK".into(),
                accept: Some(Box::new(|s, folder, _| {
                    s.set_status(folder.display().to_string());
                })),
            });
            let mut picker = AppState {
                startup: Startup::Ready,
                windows: child,
                ..Default::default()
            };
            let app = rune::App::new(rune::AppSpec::new(
                "owner",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            owner.windows.register(app.handle());
            let mut runtime = app
                .init(move || owner)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));

            picker.workspace.open_tab(dir.path(), ViewMode::Details);
            picker.mark_session_dirty();
            picker.schedule_session_save();
            assert!(picker.windows.family.borrow().snapshots.is_empty());
            assert_eq!(picker.window_title(), "Choose — Cajonera");

            finish_picker(&mut picker, None);
            let _ = runtime.frame(0.);
            let before = runtime.state.shell.status.message.clone();
            finish_picker(&mut picker, Some(dir.path().into()));
            let _ = runtime.frame(0.);
            assert_ne!(runtime.state.shell.status.message, before);
        });
    }

    #[test]
    fn opening_an_image_in_its_picker_chooses_it() {
        on_ui(|| {
            let owner = AppState::default();
            let mut child = owner.windows.child(SessionStart::Detach);
            child.picker = Some(FolderPicker {
                owner: owner.windows.id,
                settings: None,
                wanted: Wanted::IMAGE,
                title: "Choose".into(),
                button: "OK".into(),
                accept: Some(Box::new(|s, image, _| {
                    s.set_status(image.display().to_string());
                })),
            });
            let mut picker = AppState {
                windows: child,
                ..Default::default()
            };
            let app = rune::App::new(rune::AppSpec::new(
                "owner",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            owner.windows.register(app.handle());
            let mut runtime = app
                .init(move || owner)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));
            let folder = std::env::temp_dir();
            picker.workspace.open_tab(folder.clone(), ViewMode::Details);
            let pane = picker.active_pane_id().unwrap();

            picker.open_item(pane, &folder.join("notes.txt"), false);
            let _ = runtime.frame(0.);
            assert!(picker.windows.picker.as_ref().unwrap().accept.is_some());
            picker.open_item(pane, &folder.join("photo.png"), false);
            let _ = runtime.frame(0.);
            assert!(picker.windows.picker.as_ref().unwrap().accept.is_none());
            let status = format!("{:?}", runtime.state.shell.status.message);
            assert!(status.contains("photo.png"), "{status}");
        });
    }

    #[test]
    fn windows_share_journal_ids_and_only_the_busy_window_blocks_close() {
        on_ui(|| {
            let mut a = AppState::default();
            let mut b = AppState {
                windows: a.windows.child(SessionStart::Detach),
                ..Default::default()
            };
            a.seed_operation_ids(51);
            let id = a.allocate_operation();
            assert_eq!(id, 51);
            assert_eq!(b.allocate_operation(), 52);
            assert_eq!(a.allocate_operation(), 53);
            a.track_operation(id, OpKind::Copy);
            let mut tx = Tx::default();
            assert!(!b.windows.can_restart());
            assert!(matches!(
                request_close(&mut a, &mut tx),
                CloseResponse::Defer
            ));
            assert!(matches!(
                request_close(&mut b, &mut tx),
                CloseResponse::Close
            ));
            a.finish_op(id);
            assert!(b.windows.can_restart());
            assert!(matches!(
                request_close(&mut a, &mut tx),
                CloseResponse::Close
            ));
        });
    }

    #[test]
    fn session_restores_splits_then_promotes_the_survivor_on_fast_close() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let store = SessionStore::new(dir.path().join("session.toml"));
            let mut a = AppState {
                startup: Startup::Ready,
                ..Default::default()
            };
            let mut b = AppState {
                startup: Startup::Ready,
                windows: a.windows.child(SessionStart::Detach),
                ..Default::default()
            };
            a.workspace.open_tab(dir.path(), ViewMode::Details);
            b.workspace.open_tab(Location::Home, ViewMode::List);
            b.workspace
                .split_active(SplitAxis::Vertical, 0.35, dir.path(), ViewMode::Grid)
                .unwrap();
            b.workspace.open_tab(Location::Home, ViewMode::Details);
            a.windows
                .set_saver(SessionSaver::start(store.clone(), Duration::from_secs(60)));
            for state in [&mut a, &mut b] {
                state.mark_session_dirty();
                state.schedule_session_save();
            }
            let snapshot = a.windows.family.borrow().snapshot().unwrap();
            let encoded = toml::to_string(&snapshot).unwrap();
            let mut decoded: SessionSnapshot = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.windows.len(), 1);
            let second = restore_session(
                &decoded.windows.remove(0).into(),
                SessionRestoreMode::Last,
                dir.path(),
            );
            assert_eq!(second.workspace.group_count(), 2);
            assert_eq!(second.workspace.total_tab_count(), 3);
            let mut tx = Tx::default();
            closed(&mut a, &mut tx);
            closed(&mut b, &mut tx);
            drop(b.windows.family.borrow_mut().saver.take());
            let saved = store.load().snapshot.unwrap();
            assert!(saved.windows.is_empty());
            let restored = restore_session(&saved, SessionRestoreMode::Last, dir.path());
            assert_eq!(restored.workspace.total_tab_count(), 3);
            assert!(
                restored
                    .workspace
                    .active_pane()
                    .unwrap()
                    .nav
                    .current
                    .is_home()
            );
        });
    }

    #[test]
    fn copy_detach_clones_tab_to_new_window_and_keeps_source_intact() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let (mut source, mut destination, tab) = pair(dir.path());
            source.windows.outgoing.as_mut().unwrap().copy = true;
            let folder = dir.path().join("cloned");
            std::fs::create_dir(&folder).unwrap();
            let pane = source.active_pane_id().unwrap();
            source.open_path(pane, &folder, true);

            let launch = crate::startup::load_fixture(&destination);
            loaded(&mut destination, launch);
            let mut tx = Tx::default();
            assert!(poll(&mut source, &mut tx));
            assert!(source.workspace.find_tab(tab).is_some());
            assert_eq!(source.workspace.group_count(), 2);

            assert!(poll(&mut destination, &mut tx));
            assert_eq!(destination.active_folder(), Some(folder.as_path()));
            let dest_pane = destination.active_pane_id().unwrap();
            assert!(destination.histories[&dest_pane].can_back());
        });
    }

    #[test]
    fn cross_window_move_and_dock_transfer_live_tab_with_fresh_ids() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let folder_a = dir.path().join("alpha");
            let folder_b = dir.path().join("beta");
            std::fs::create_dir(&folder_a).unwrap();
            std::fs::create_dir(&folder_b).unwrap();

            let mut a_state = AppState {
                startup: Startup::Ready,
                home: Some(dir.path().into()),
                ..Default::default()
            };
            let tab_keep = a_state.workspace.open_tab(dir.path(), ViewMode::Details);
            let tab_move = a_state.workspace.open_tab(&folder_a, ViewMode::Grid);
            a_state.sync_shell();
            a_state.activate_visible_panes();
            let moved_pane = a_state.active_pane_id().unwrap();
            let item_path = folder_a.join("doc.txt");
            let files = a_state.files_pane_mut();
            files.change_directory(
                &folder_a,
                vec![FileEntry {
                    id: 1,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(item_path.clone()),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(item_path.clone()),
                    ))
                    .1,
                    kind: EntryKind::File,
                    readonly: false,
                    hidden: false,
                    size: Some(4),
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Ready,
                    extra: None,
                }],
            );
            files.files_mut().selection.select_only(&item_path);
            a_state.open_path(moved_pane, &folder_b, true);
            // Keep selection on the moved pane after history step.
            a_state.files_pane_mut().change_directory(
                &folder_b,
                vec![FileEntry {
                    id: 2,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(folder_b.join("note.txt")),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(folder_b.join("note.txt")),
                    ))
                    .1,
                    kind: EntryKind::File,
                    readonly: false,
                    hidden: false,
                    size: Some(8),
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Ready,
                    extra: None,
                }],
            );
            let note_path = folder_b.join("note.txt");
            a_state
                .files_pane_mut()
                .files_mut()
                .selection
                .select_only(&note_path);

            let mut b_state = AppState {
                startup: Startup::Ready,
                windows: a_state.windows.child(SessionStart::Detach),
                home: Some(dir.path().into()),
                ..Default::default()
            };
            let b_existing = b_state.workspace.open_tab(dir.path(), ViewMode::Details);
            let b_group = b_state.workspace.active_group_id().unwrap();
            b_state.sync_shell();
            b_state.activate_visible_panes();
            let b_existing_pane = b_state.active_pane_id().unwrap();
            let b_existing_gen = b_state.pane_generations[&b_existing_pane];

            let app_a = rune::App::new(rune::AppSpec::new(
                "a",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            let app_b = rune::App::new(rune::AppSpec::new(
                "b",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            a_state.windows.register(app_a.handle());
            b_state.windows.register(app_b.handle());
            let a_id = a_state.windows.id;

            let mut rt_a = app_a
                .init(move || a_state)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));
            let mut rt_b = app_b
                .init(move || b_state)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));

            assert!(request_cross_window_transfer(
                &mut rt_b.state,
                a_id,
                tab_move,
                CrossDropTarget::PanelEdge {
                    group: b_group,
                    side: DockSide::Right,
                },
                false,
            ));
            let _ = rt_a.frame(0.0);
            let _ = rt_b.frame(0.0);

            assert_eq!(rt_a.state.workspace.total_tab_count(), 1);
            assert_eq!(rt_a.state.workspace.active_tab().unwrap().id, tab_keep);
            assert!(!rt_a.state.workspace.can_reopen_tab());

            assert_eq!(rt_b.state.workspace.group_count(), 2);
            assert_eq!(rt_b.state.workspace.total_tab_count(), 2);
            let new_tab = rt_b.state.workspace.active_tab().unwrap().id;
            let new_pane = rt_b.state.active_pane_id().unwrap();
            assert_ne!(new_tab, b_existing);
            assert_ne!(new_pane, b_existing_pane);
            assert_eq!(
                rt_b.state.pane_generations[&b_existing_pane],
                b_existing_gen
            );
            assert_eq!(rt_b.state.active_folder(), Some(folder_b.as_path()));
            assert!(rt_b.state.histories[&new_pane].can_back());
            assert_eq!(rt_b.state.selection_in_order(), vec![note_path]);
        });
    }

    #[test]
    fn cross_window_copy_and_sole_tab_move_respect_busy_state() {
        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("only");
            std::fs::create_dir(&folder).unwrap();

            let mut a_state = AppState {
                startup: Startup::Ready,
                home: Some(dir.path().into()),
                ..Default::default()
            };
            let sole_tab = a_state.workspace.open_tab(&folder, ViewMode::List);
            a_state.sync_shell();
            a_state.activate_visible_panes();

            let mut b_state = AppState {
                startup: Startup::Ready,
                windows: a_state.windows.child(SessionStart::Detach),
                home: Some(dir.path().into()),
                ..Default::default()
            };
            b_state.workspace.open_tab(dir.path(), ViewMode::Details);
            let b_group = b_state.workspace.active_group_id().unwrap();
            b_state.sync_shell();
            b_state.activate_visible_panes();

            let app_a = rune::App::new(rune::AppSpec::new(
                "a",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            let app_b = rune::App::new(rune::AppSpec::new(
                "b",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            a_state.windows.register(app_a.handle());
            b_state.windows.register(app_b.handle());
            let a_id = a_state.windows.id;

            let mut rt_a = app_a
                .init(move || a_state)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));
            let mut rt_b = app_b
                .init(move || b_state)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));

            // 1. Copy keeps the source window intact and adds a second tab in B.
            assert!(request_cross_window_transfer(
                &mut rt_b.state,
                a_id,
                sole_tab,
                CrossDropTarget::Strip {
                    group: b_group,
                    gap: 1,
                },
                true,
            ));
            let _ = rt_a.frame(0.0);
            let _ = rt_b.frame(0.0);
            assert_eq!(rt_a.state.workspace.total_tab_count(), 1);
            assert_eq!(rt_a.state.active_folder(), Some(folder.as_path()));
            assert_eq!(rt_b.state.workspace.total_tab_count(), 2);
            assert_eq!(rt_b.state.active_folder(), Some(folder.as_path()));

            // 2. Moving the sole tab while an operation runs keeps A open on Home.
            let op_id = rt_a.state.allocate_operation();
            rt_a.state.track_operation(op_id, OpKind::Copy);
            assert!(request_cross_window_transfer(
                &mut rt_b.state,
                a_id,
                sole_tab,
                CrossDropTarget::PanelCenter { group: b_group },
                false,
            ));
            let _ = rt_a.frame(0.0);
            let _ = rt_b.frame(0.0);
            assert_eq!(rt_a.state.workspace.total_tab_count(), 1);
            assert_eq!(rt_a.state.active_folder(), Some(dir.path()));
            assert_eq!(rt_b.state.workspace.total_tab_count(), 3);

            // 3. Moving the sole tab when idle empties A so it can close cleanly.
            rt_a.state.finish_op(op_id);
            let fallback_tab = rt_a.state.workspace.active_tab().unwrap().id;
            assert!(request_cross_window_transfer(
                &mut rt_b.state,
                a_id,
                fallback_tab,
                CrossDropTarget::PanelCenter { group: b_group },
                false,
            ));
            let _ = rt_a.frame(0.0);
            let _ = rt_b.frame(0.0);
            assert!(rt_a.state.workspace.is_empty());
            assert_eq!(rt_b.state.workspace.total_tab_count(), 4);
        });
    }

    #[test]
    fn a_tab_dropped_on_the_favorites_of_another_window_is_pinned_there() {
        use crate::views::shell::sidebar_sections;
        const FAVORITES: &str = "custom:favorites";

        type Shell = rune::Runtime<AppState>;
        fn center(rt: &Shell, key: &str) -> (f32, f32) {
            let element = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            let [x, y, w, h] = element.target;
            (x + w * 0.5, y + h * 0.5)
        }
        fn window(state: AppState) -> Shell {
            let app = rune::App::new(rune::AppSpec::new(
                "cajonera",
                (1100., 720.),
                AppState::default,
                crate::app::view,
            ));
            state.windows.register(app.handle());
            let mut rt = app
                .init(move || state)
                .headless_runtime((1100., 720.), rune::Env::new(true, 1.));
            let _ = rt.frame(0.0);
            rt
        }

        on_ui(|| {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("alpha");
            std::fs::create_dir(&folder).unwrap();
            let state = |windows: Option<Explorer>| {
                let mut state = AppState {
                    startup: Startup::Ready,
                    home: Some(dir.path().into()),
                    ..Default::default()
                };
                if let Some(windows) = windows {
                    state.windows = windows;
                }
                state.workspace.open_tab(dir.path(), ViewMode::Details);
                state
            };
            let mut a_state = state(None);
            let tab = a_state.workspace.open_tab(&folder, ViewMode::Details);
            a_state.sync_shell();
            let mut b_state = state(Some(a_state.windows.child(SessionStart::Detach)));
            b_state.config = Some(cajonera_core::config::ConfigFile::load(
                dir.path().join("config.toml"),
            ));
            sidebar_sections::ensure_defaults_and_rebuild(&mut b_state);
            b_state.toggle_section(FAVORITES);
            b_state.sync_shell();
            let mut rt_a = window(a_state);
            let mut rt_b = window(b_state);

            let (x, y) = center(&rt_a, &format!("tab/{}", tab.0));
            rt_a.pointer_down(x, y);
            rt_a.pointer_move(x + 30.0, y);
            let _ = rt_a.frame(0.016);
            assert!(rt_a.is_app_dragging());
            rt_a.pointer_leave();
            let _ = rt_a.frame(0.016);

            let header = format!("sidebar/section/{FAVORITES}/header");
            let (x, y) = center(&rt_b, &header);
            rt_b.pointer_move(x, y);
            let _ = rt_b.frame(0.016);
            let _ = rt_a.frame(0.016);
            assert_eq!(
                rt_a.state.tab_dock.pin,
                Some(t("nav.sidebar.favorites")),
                "the source draws the preview"
            );
            assert!(rt_b.state.shell.sidebar.section_spring.pending.is_some());

            // Leaving the section takes the hint back.
            let (away_x, away_y) = center(&rt_b, "shell/work");
            rt_b.pointer_move(away_x, away_y);
            let _ = rt_b.frame(0.016);
            let _ = rt_a.frame(0.016);
            assert_eq!(rt_a.state.tab_dock.pin, None);

            rt_b.pointer_move(x, y);
            let _ = rt_b.frame(0.016);
            rt_b.pointer_up(x, y);
            let _ = rt_b.frame(0.016);
            let _ = rt_a.frame(0.016);
            let _ = rt_b.frame(0.016);
            assert!(sidebar_sections::contains_path(
                &rt_b.state,
                "favorites",
                &folder
            ));
            assert!(!sidebar_sections::is_view_collapsed(&rt_b.state, FAVORITES));
            // The tab did not move, and both windows forgot the drag.
            assert!(rt_a.state.workspace.find_tab(tab).is_some());
            assert_eq!(rt_b.state.workspace.total_tab_count(), 1);
            assert_eq!(rt_a.state.tab_dock, TabDockUi::default());
            assert_eq!(rt_b.state.tab_dock, TabDockUi::default());
        });
    }

    #[test]
    fn drag_state_broadcast_syncs_and_clears_sibling_windows() {
        on_ui(|| {
            let mut a_state = AppState::default();
            let tab = a_state.workspace.open_tab("/a", ViewMode::Details);
            let b_state = AppState {
                windows: a_state.windows.child(SessionStart::Detach),
                ..Default::default()
            };
            let app_b = rune::App::new(rune::AppSpec::new(
                "b",
                (640., 480.),
                AppState::default,
                |_, _| rune::el(),
            ));
            b_state.windows.register(app_b.handle());
            let mut rt_b = app_b
                .init(move || b_state)
                .headless_runtime((640., 480.), rune::Env::new(true, 1.));

            a_state
                .windows
                .begin_tab_drag(tab, "a".into(), false, false, None);
            let _ = rt_b.frame(0.0);
            assert_eq!(
                rt_b.state.tab_dock.dragging,
                Some(DraggingTab {
                    window: a_state.windows.id,
                    tab,
                })
            );
            assert!(!rt_b.state.tab_dock.copy);

            a_state
                .windows
                .set_tab_drag_copy(true, true, theme::Appearance::Dark);
            let _ = rt_b.frame(0.0);
            assert!(rt_b.state.tab_dock.copy);
            assert!(rt_b.state.windows.drag_copy());

            a_state.windows.end_tab_drag();
            let _ = rt_b.frame(0.0);
            assert_eq!(rt_b.state.tab_dock, TabDockUi::default());
            assert!(!rt_b.state.windows.drag_copy());
        });
    }
}
