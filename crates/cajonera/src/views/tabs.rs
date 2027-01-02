//! Window and per-panel tab strips: keyed tabs with close buttons, drag reordering
//! (within and across split panels), split-docking guides and preview shading, Ctrl
//! copy, active state and a new-tab button.

use super::{Ink, icons, metrics, txt};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};
use cajonera_core::session::DockSide;
use cajonera_core::{GroupId, TabId};
use rune::{El, Tx, col, el, row};

/// Target zone resolved while dragging a tab over a panel body or outer workspace edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabDockZone {
    /// Split a specific panel along Left/Right/Top/Bottom.
    PanelEdge { group: GroupId, side: DockSide },
    /// Move or copy the tab into another panel's tab strip.
    PanelCenter { group: GroupId },
    /// Full-height or full-width root split along the outer edge of the main area.
    OuterEdge { side: DockSide },
}

/// Identifies a tab being dragged, whether started in this window or a sibling explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraggingTab {
    pub window: u64,
    pub tab: TabId,
}

/// Transient UI state while dragging a tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabDockUi {
    /// Tab currently being dragged (`Some` between `on_payload_drag_start` and `end`).
    pub dragging: Option<DraggingTab>,
    /// Whether Ctrl (or Cmd) is currently held to copy instead of move.
    pub copy: bool,
    /// Panel whose body is currently under the pointer (shows the floating dock guides).
    pub hovered_group: Option<GroupId>,
    /// Resolved dock target driving the shaded preview rectangle and active guide button.
    pub zone: Option<TabDockZone>,
    /// Section of another window's sidebar under the tab, where its folder would be pinned.
    pub pin: Option<String>,
}

/// A tab's status mark, drawn in the slot before the close button.
///
/// The full vocabulary is kept: every state has a renderer and the app feeds the
/// ones it tracks today (`None`, `Busy`); attention and unread arrive with their
/// producers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TabStatus {
    /// Nothing to report.
    #[default]
    None,
    /// A job runs in this tab.
    Busy,
    /// The tab waits on the user (a conflict, a dialog).
    Attention,
    /// Something new arrived.
    Unread,
    /// Something new failed.
    Failed,
}

/// One tab in a strip.
#[derive(Clone, Debug, Default, Hash)]
pub struct TabView {
    /// Stable tab id; the element key is tab/<id>.
    pub id: String,
    /// Folder name of the tab.
    pub title: String,
    /// The tab shows the home page.
    pub home: bool,
    /// Shortest distinguishing parent path for repeated folder names.
    pub context: Option<String>,
    /// Full path shown as a tooltip.
    pub tooltip: Option<String>,
    /// Job / attention / unread mark.
    pub status: TabStatus,
    /// Whether the close button and middle click close it.
    pub closable: bool,
}

/// Only decorate the strip, never the saved tab name or its full path tooltip.
pub(crate) fn distinguish_folders(tabs: &mut [TabView]) {
    use std::{collections::HashMap, path::Path};
    let mut groups = HashMap::<&str, Vec<usize>>::new();
    for (index, tab) in tabs.iter().enumerate() {
        groups.entry(&tab.title).or_default().push(index);
    }
    let mut labels = vec![None; tabs.len()];
    for group in groups.values().filter(|group| group.len() > 1) {
        let parents: Vec<_> = group
            .iter()
            .map(|&i| {
                tabs[i]
                    .tooltip
                    .as_deref()
                    .and_then(|path| Path::new(path).parent())
                    .map(|parent| parent.components().rev().collect::<Vec<_>>())
                    .unwrap_or_default()
            })
            .collect();
        for (i, parent) in parents.iter().enumerate() {
            if parent.is_empty() {
                continue;
            }
            let depth = parents
                .iter()
                .filter(|other| *other != parent)
                .map(|other| parent.iter().zip(other).take_while(|(a, b)| a == b).count() + 1)
                .max()
                .unwrap_or(1)
                .min(parent.len());
            let suffix: std::path::PathBuf = parent[..depth].iter().rev().collect();
            let mut context = suffix.display().to_string();
            if parents.iter().filter(|other| *other == parent).count() > 1 {
                let ordinal = parents[..=i]
                    .iter()
                    .filter(|other| *other == parent)
                    .count();
                context.push_str(&format!(" · {ordinal}"));
            }
            labels[group[i]] = Some(context);
        }
    }
    for (tab, label) in tabs.iter_mut().zip(labels) {
        tab.context = label;
    }
}

/// One panel's tab strip state.
#[derive(Clone, Debug, Default, Hash)]
pub struct TabStripView {
    /// Owning split panel id (`GroupId::0`).
    pub group_id: u32,
    /// Tabs in strip order.
    pub tabs: Vec<TabView>,
    /// Index of the active tab within this panel.
    pub active: usize,
    /// Narrow window: tabs scroll horizontally with tighter widths.
    pub narrow: bool,
    /// Gap in this strip's current order, from zero through tabs.len(), during a tab drag.
    pub insertion: Option<usize>,
}

impl TabStripView {
    /// The active tab, if any.
    pub fn active_tab(&self) -> Option<&TabView> {
        self.tabs.get(self.active)
    }

    /// A representative strip for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        let mut tabs = vec![
            TabView {
                id: "home".into(),
                title: t("nav.sidebar.home"),
                closable: true,
                ..TabView::default()
            },
            TabView {
                id: "documents".into(),
                title: t("nav.sidebar.documents"),
                closable: true,
                ..TabView::default()
            },
            TabView {
                id: "proyecto".into(),
                title: "proyecto".into(),
                closable: true,
                ..TabView::default()
            },
        ];
        tabs[2].status = TabStatus::Busy;
        Self {
            group_id: 1,
            tabs,
            active: 2,
            narrow: false,
            insertion: None,
        }
    }
}

const TAB_FOOT: f32 = 8.0;
const DOCK_GUIDE_SIZE: f32 = 34.0;
const DOCK_GUIDE_GAP: f32 = 6.0;
const DOCK_EDGE_FRACTION: f32 = 0.25;
const OUTER_DOCK_BAND: f32 = 22.0;

#[derive(Clone, Copy)]
struct StripStyle {
    strip_height: f32,
    tab_height: f32,
    compact: bool,
    pane_active: bool,
    group_id: u32,
}

/// Sleek purple drop indicator (clean 3px accent bar + soft translucent purple wash
/// on the target side, matching the split-docking preview language with no circles).
fn insertion_beacon(at_start: bool, at_end: bool, p: &theme::Palette) -> El {
    let accent = p.accent.ink();
    let wash = accent.alpha(0.20);
    let (left, right, bar_left, bar_right) = if at_end {
        (None, Some(0.0), None, Some(0.0))
    } else if at_start {
        (Some(0.0), None, Some(0.0), None)
    } else {
        (Some(-2.0), None, Some(0.0), None)
    };
    el().key("tabs/insertion")
        .pin(left, Some(4.0), right, Some(4.0))
        .w(24.0)
        .radius(theme::RADIUS_SM)
        .fill(wash)
        .paint_order(10)
        .a11y_hidden()
        .child(
            el().pin(bar_left, Some(0.0), bar_right, Some(0.0))
                .w(3.0)
                .radius(1.5)
                .fill(accent),
        )
}

fn build_strip_tabs(
    m: &TabStripView,
    style: StripStyle,
    appearance: theme::Appearance,
    drag_over: Option<&str>,
    tabs_key: String,
    scroll_key: String,
) -> El {
    let p = appearance.palette();
    let group_id = m.group_id;
    let tabs = row()
        .key(tabs_key)
        .h_full()
        .center_y()
        .role("tablist")
        .label(t("app.name"))
        .children(m.tabs.iter().enumerate().map(|(i, tab)| {
            let item = tab_item(
                tab,
                i == m.active,
                m.narrow,
                style,
                appearance,
                m.tabs.len(),
                i,
            );
            let item = file_drag_target(item, &tab.id, drag_over == Some(tab.id.as_str()), &p);
            // Separate targets keep file hover (without a drop) on the tab. Rune
            // filters hover by registered drop types on the same element.
            // Include the curved feet in the edge targets so a release at
            // either end still lands after horizontal auto-scroll stops.
            let last = i + 1 == m.tabs.len();
            let mut slot = row()
                .key(format!("tab/{}/slot", tab.id))
                .h_full()
                .center_y()
                .pl(if i == 0 { TAB_FOOT } else { 1.0 })
                .pr(if last { TAB_FOOT } else { 1.0 })
                .child(item);
            if m.insertion == Some(i) || (last && m.insertion == Some(i + 1)) {
                let end = m.insertion == Some(i + 1);
                slot = slot.child(insertion_beacon(i == 0 && !end, end, &p));
            }
            tab_drop_target(slot, group_id, Some(i))
        }));

    // The scroller sizes to its tabs (no grow): the new-tab button must
    // sit right after the last tab, with any free width left after it.
    row()
        .key(scroll_key)
        .shrink()
        .min_w(0.0)
        .h_full()
        .center_y()
        .gap(super::sizing::px(super::sizing::TabGap, 2.))
        .scroll_x()
        .child(tabs)
}

/// The integrated window tab strip (42px tall), used when the window shows one panel.
pub fn tab_strip(
    m: &TabStripView,
    appearance: theme::Appearance,
    chrome: (f32, f32, Option<bool>),
    idle: bool,
    drag_over: Option<&str>,
) -> El {
    let p = appearance.palette();
    let group_id = m.group_id;
    let tab_height = super::sizing::px(super::sizing::Tabs, metrics::TAB_HEIGHT);
    let style = StripStyle {
        strip_height: tab_height + 6.,
        tab_height,
        compact: false,
        pane_active: true,
        group_id,
    };
    let scroller = build_strip_tabs(
        m,
        style,
        appearance,
        drag_over,
        "tabs".to_owned(),
        "tab-scroll".to_owned(),
    );

    let plus = super::icon_button(
        appearance,
        &icons::PLUS,
        Some(t("tabs.new")),
        true,
        false,
        |s, tx| {
            s.new_tab();
            super::shell::focus_new_tab(s, tx);
        },
    )
    .key("tabs/new");

    let hairline = el()
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .h(1.0)
        .fill(p.border_subtle.ink())
        .paint_order(-2)
        .a11y_hidden();

    let mut strip = row()
        .key("tab-strip")
        .w_full()
        .h(style.strip_height)
        .pl(chrome.0 + 8.0 - TAB_FOOT)
        .pr(chrome.1 + 8.0)
        .pt(style.strip_height - style.tab_height)
        .gap(super::sizing::px(super::sizing::TabGap, 2.))
        .center_y()
        .window_drag()
        .fill(crate::theme::window_fill(p.surface).ink())
        .child(hairline)
        .child(scroller)
        .child(row().h_full().center_y().child(plus))
        .child(tab_drop_target(
            el().key("tabs/spacer")
                .on_secondary_press(|s: &mut AppState, _, tx| {
                    super::sizing::open(s, tx, super::sizing::Tabs)
                })
                .grow(1.0)
                .min_w(metrics::TAB_DRAG_MIN)
                .h_full(),
            group_id,
            None,
        ));
    strip = rune_updater::pill!(
        @label on_press,
        strip,
        t("settings.updates.update"),
        p.accent.ink(),
        idle,
        |s: &mut AppState, tx: &mut Tx| {
            if s.windows.can_restart() && rune_updater::restart() {
                tx.quit();
            }
        }
    );
    if let Some(maximized) = chrome.2 {
        strip.child(rune_settings::window_controls::<AppState>(
            p.text_primary.to_rune(),
            maximized,
        ))
    } else {
        strip
    }
}

/// Per-panel tab strip (36px tall), rendered at the top of each panel in split layouts.
pub fn pane_tab_strip(
    m: &TabStripView,
    pane_active: bool,
    appearance: theme::Appearance,
    drag_over: Option<&str>,
) -> El {
    let p = appearance.palette();
    let group_id = m.group_id;
    let strip_height = super::sizing::px(super::sizing::Tabs, metrics::PANE_TAB_STRIP);
    let style = StripStyle {
        strip_height,
        tab_height: strip_height - (metrics::PANE_TAB_STRIP - metrics::PANE_TAB_HEIGHT),
        compact: true,
        pane_active,
        group_id,
    };
    let scroller = build_strip_tabs(
        m,
        style,
        appearance,
        drag_over,
        format!("pane/{group_id}/tabs"),
        format!("pane/{group_id}/tab-scroll"),
    );

    let plus = super::icon_button(
        appearance,
        &icons::PLUS,
        Some(t("tabs.new")),
        true,
        false,
        move |s, tx| {
            s.new_tab_in_group(GroupId(group_id));
            super::shell::focus_new_tab(s, tx);
        },
    )
    .size(28.0, 28.0)
    .key(format!("pane/{group_id}/tabs/new"));

    let hairline = el()
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .h(1.0)
        .fill(p.border_subtle.ink())
        .paint_order(-2)
        .a11y_hidden();

    let spacer = tab_drop_target(
        el().key(format!("pane/{group_id}/tabs/spacer"))
            .on_secondary_press(|s: &mut AppState, _, tx| {
                super::sizing::open(s, tx, super::sizing::Tabs)
            })
            .grow(1.0)
            .h_full(),
        group_id,
        None,
    );

    row()
        .key(format!("pane/{group_id}/tab-strip"))
        .w_full()
        .h(style.strip_height)
        .pl(6.0 - TAB_FOOT)
        .pr(6.0)
        .pt(style.strip_height - style.tab_height)
        .gap(super::sizing::px(super::sizing::TabGap, 2.))
        .center_y()
        .fill(crate::theme::window_fill(p.surface).ink())
        .child(hairline)
        .child(scroller)
        .child(row().h_full().center_y().child(plus))
        .child(spacer)
}

/// Resolve the source by stable id even if strips changed during the gesture.
pub(crate) struct TabDrag {
    window: u64,
    tab: TabId,
}

impl TabDrag {
    fn local(&self, s: &AppState) -> Option<TabId> {
        (self.window == s.windows.id).then_some(self.tab)
    }

    fn dragging(&self) -> DraggingTab {
        DraggingTab {
            window: self.window,
            tab: self.tab,
        }
    }

    fn accepted_by(&self, s: &AppState) -> bool {
        self.window == s.windows.id || s.windows.has_host(self.window)
    }
}

pub(crate) fn accepts_tab(s: &AppState, payload: &rune::DragPayload) -> bool {
    payload
        .downcast_ref::<TabDrag>()
        .is_some_and(|drag| drag.accepted_by(s))
}

/// The folder shown by the tab that `payload` drags, from this window or another one.
/// `None` for the home page and archives.
pub(crate) fn dragged_tab_folder(
    s: &AppState,
    payload: &rune::DragPayload,
) -> Option<std::path::PathBuf> {
    let drag = payload.downcast_ref::<TabDrag>()?;
    s.windows.dragged_folder(drag.window, drag.tab)
}

fn effective_drag_copy(s: &AppState, tx: &Tx) -> bool {
    tx.mods().ctrl || tx.mods().cmd || s.windows.drag_copy()
}

fn panel_dock_capabilities(
    s: &AppState,
    dragging: DraggingTab,
    group: GroupId,
    copy: bool,
) -> (bool, bool) {
    if dragging.window == s.windows.id {
        let source_group = s.workspace.find_tab(dragging.tab).map(|(g, _, _)| g);
        let can_split = s.workspace.can_dock_to_group(dragging.tab, group, copy);
        let can_center = source_group.is_some_and(|src| src != group);
        (can_split, can_center)
    } else {
        let exists = s.workspace.group(group).is_some();
        let can_split =
            exists && s.workspace.group_count() < cajonera_core::session::MAX_PANES_PER_TAB;
        (can_split, exists)
    }
}

fn can_outer_dock(s: &AppState, dragging: DraggingTab, copy: bool) -> bool {
    if s.workspace.group_count() < 2 {
        return false;
    }
    if dragging.window == s.windows.id {
        s.workspace.can_dock_to_outer(dragging.tab, copy)
    } else {
        s.workspace.group_count() < cajonera_core::session::MAX_PANES_PER_TAB
    }
}

fn parse_tab_id(id: &str) -> Option<TabId> {
    id.parse::<u32>().ok().map(TabId)
}

fn resolve_target_group(s: &AppState, group_id: u32) -> Option<GroupId> {
    if group_id != 0 && s.workspace.group(GroupId(group_id)).is_some() {
        Some(GroupId(group_id))
    } else {
        s.workspace.active_group_id()
    }
}

fn set_insertion(s: &mut AppState, group_id: u32, insertion: Option<usize>) -> bool {
    let mut changed = false;
    let target = resolve_target_group(s, group_id)
        .map(|g| g.0)
        .unwrap_or(group_id);
    for pane in &mut s.shell.panes {
        let next = if pane.group_id == target {
            insertion
        } else {
            None
        };
        if pane.tabs.insertion != next {
            pane.tabs.insertion = next;
            changed = true;
        }
    }
    let next_top = if s.shell.tabs.group_id == target || s.shell.panes.len() <= 1 {
        insertion
    } else {
        None
    };
    if s.shell.tabs.insertion != next_top {
        s.shell.tabs.insertion = next_top;
        changed = true;
    }
    changed
}

fn clear_insertions(s: &mut AppState) {
    s.shell.tabs.insertion = None;
    for pane in &mut s.shell.panes {
        pane.tabs.insertion = None;
    }
}

pub(crate) fn clear_insertions_for_window(s: &mut AppState) {
    clear_insertions(s);
}

fn tab_display_title(s: &AppState, tab_id: TabId) -> Option<String> {
    let (group_id, index, _) = s.workspace.find_tab(tab_id)?;
    let strip = s
        .shell
        .panes
        .iter()
        .find(|pane| pane.group_id == group_id.0)
        .map(|pane| &pane.tabs)
        .unwrap_or(&s.shell.tabs);
    strip.tabs.get(index).map(|tab| tab.title.clone())
}

fn announce_tab_move(s: &AppState, tab_id: TabId, tx: &mut Tx) {
    let Some((group_id, index, _)) = s.workspace.find_tab(tab_id) else {
        return;
    };
    let strip = s
        .shell
        .panes
        .iter()
        .find(|pane| pane.group_id == group_id.0)
        .map(|pane| &pane.tabs)
        .unwrap_or(&s.shell.tabs);
    let Some(tab) = strip.tabs.get(index) else {
        return;
    };
    let key = format!("tab/{}", tab.id);
    tx.focus(key.clone(), tx.focus_visible());
    tx.scroll_into_view(key);
    tx.announce(
        t_args(
            "tabs.moved",
            &[
                ("name", tab.title.clone()),
                ("position", (index + 1).to_string()),
                ("total", strip.tabs.len().to_string()),
            ],
        ),
        rune::LiveRegion::Polite,
    );
}

fn announce_tab_dock(s: &AppState, tab_id: TabId, copy: bool, tx: &mut Tx) {
    let Some(name) = tab_display_title(s, tab_id) else {
        return;
    };
    let key = format!("tab/{}", tab_id.0);
    tx.focus(key.clone(), tx.focus_visible());
    tx.scroll_into_view(key);
    let msg_key = if copy { "tabs.copied" } else { "tabs.docked" };
    tx.announce(t_args(msg_key, &[("name", name)]), rune::LiveRegion::Polite);
}

pub(crate) fn announce_tab_move_public(s: &AppState, tab_id: TabId, tx: &mut Tx) {
    announce_tab_move(s, tab_id, tx);
}

pub(crate) fn announce_tab_dock_public(s: &AppState, tab_id: TabId, copy: bool, tx: &mut Tx) {
    announce_tab_dock(s, tab_id, copy, tx);
}

pub(super) fn move_one(s: &mut AppState, id: &str, right: bool, tx: &mut Tx) {
    let Some(tab_id) = parse_tab_id(id) else {
        return;
    };
    let Some((group_id, from, _)) = s.workspace.find_tab(tab_id) else {
        return;
    };
    let to = if right {
        from + 1
    } else {
        from.saturating_sub(1)
    };
    if s.move_tab_in_group(group_id, from, to) {
        announce_tab_move(s, tab_id, tx);
    }
}

/// Dock a tab into a new split panel via its context menu.
pub(super) fn dock_tab_from_menu(s: &mut AppState, id: &str, side: DockSide, tx: &mut Tx) {
    let Some(tab_id) = parse_tab_id(id) else {
        return;
    };
    let Some((group_id, _, _)) = s.workspace.find_tab(tab_id) else {
        return;
    };
    if let Some(docked) = s.dock_tab_to_group(tab_id, group_id, side, false) {
        tx.animated();
        announce_tab_dock(s, docked, false, tx);
    }
}

/// Pure hit-test for a panel body during a tab drag: checks the floating center guide
/// cross first, then the outer 25% directional edge bands (with diagonal corner split).
pub(crate) fn resolve_panel_dock_zone(
    [x, y, w, h]: [f32; 4],
    top_offset: f32,
    group: GroupId,
    can_split: bool,
    can_center: bool,
) -> Option<TabDockZone> {
    if (!can_split && !can_center) || !w.is_finite() || !h.is_finite() || w <= 0.0 {
        return None;
    }
    let by = y - top_offset;
    let bh = (h - top_offset).max(0.0);
    if bh <= 0.0 || !x.is_finite() || !by.is_finite() || x < 0.0 || by < 0.0 || x > w || by > bh {
        return None;
    }

    // 1. Floating guide cross centered over the panel body.
    let cx = w * 0.5;
    let cy = bh * 0.5;
    let dx = x - cx;
    let dy = by - cy;
    let half = DOCK_GUIDE_SIZE * 0.5;
    let stride = DOCK_GUIDE_SIZE + DOCK_GUIDE_GAP;
    if dx.abs() <= half && dy.abs() <= half {
        return can_center.then_some(TabDockZone::PanelCenter { group });
    }
    if can_split {
        if (dx + stride).abs() <= half && dy.abs() <= half {
            return Some(TabDockZone::PanelEdge {
                group,
                side: DockSide::Left,
            });
        }
        if (dx - stride).abs() <= half && dy.abs() <= half {
            return Some(TabDockZone::PanelEdge {
                group,
                side: DockSide::Right,
            });
        }
        if dx.abs() <= half && (dy + stride).abs() <= half {
            return Some(TabDockZone::PanelEdge {
                group,
                side: DockSide::Top,
            });
        }
        if dx.abs() <= half && (dy - stride).abs() <= half {
            return Some(TabDockZone::PanelEdge {
                group,
                side: DockSide::Bottom,
            });
        }

        // 2. Direct edge bands (outer 25% of each side, diagonal split at corners).
        let nx = x / w;
        let ny = by / bh;
        let mut best = (DockSide::Left, nx);
        if 1.0 - nx < best.1 {
            best = (DockSide::Right, 1.0 - nx);
        }
        if ny < best.1 {
            best = (DockSide::Top, ny);
        }
        if 1.0 - ny < best.1 {
            best = (DockSide::Bottom, 1.0 - ny);
        }
        if best.1 < DOCK_EDGE_FRACTION {
            return Some(TabDockZone::PanelEdge {
                group,
                side: best.0,
            });
        }
    }

    None
}

/// Update `AppState::tab_dock` while a tab drag hovers over a panel's body.
pub(crate) fn handle_panel_dock_hover(
    s: &mut AppState,
    group_id: u32,
    top_offset: f32,
    hover: &rune::PayloadHover,
    tx: &mut Tx,
) {
    let Some(drag) = hover.downcast_ref::<TabDrag>() else {
        return;
    };
    if !drag.accepted_by(s) {
        return;
    }
    let dragging = drag.dragging();
    let group = GroupId(group_id);
    let copy = effective_drag_copy(s, tx);
    let prev = s.tab_dock.clone();
    s.tab_dock.dragging = Some(dragging);
    s.tab_dock.copy = copy;
    if hover.phase() == rune::PayloadHoverPhase::Leave {
        if s.tab_dock.hovered_group == Some(group) {
            s.tab_dock.hovered_group = None;
        }
        if matches!(
            s.tab_dock.zone,
            Some(TabDockZone::PanelEdge { group: g, .. } | TabDockZone::PanelCenter { group: g })
                if g == group
        ) {
            s.tab_dock.zone = None;
        }
    } else if let Some(point) = hover.point() {
        clear_insertions(s);
        let (can_split, can_center) = panel_dock_capabilities(s, dragging, group, copy);
        s.tab_dock.hovered_group = (can_split || can_center).then_some(group);
        s.tab_dock.zone = resolve_panel_dock_zone(
            [point.x, point.y, point.w, point.h],
            top_offset,
            group,
            can_split,
            can_center,
        );
    }
    if s.tab_dock != prev {
        tx.instant();
    } else if hover.phase() == rune::PayloadHoverPhase::Over {
        tx.live_only();
    }
}

/// Commit a tab drop onto a panel's body (splitting on an edge or merging on center).
pub(crate) fn handle_panel_dock_drop(
    s: &mut AppState,
    group_id: u32,
    top_offset: f32,
    drag: &TabDrag,
    point: rune::PointerEvent,
    tx: &mut Tx,
) {
    clear_insertions(s);
    let copy = effective_drag_copy(s, tx);
    s.tab_dock = TabDockUi::default();
    if !drag.accepted_by(s) {
        return;
    }
    let dragging = drag.dragging();
    let group = GroupId(group_id);
    let (can_split, can_center) = panel_dock_capabilities(s, dragging, group, copy);
    let Some(zone) = resolve_panel_dock_zone(
        [point.x, point.y, point.w, point.h],
        top_offset,
        group,
        can_split,
        can_center,
    ) else {
        return;
    };
    if let Some(tab_id) = drag.local(s) {
        match zone {
            TabDockZone::PanelEdge { group, side } => {
                if let Some(docked) = s.dock_tab_to_group(tab_id, group, side, copy) {
                    tx.animated();
                    announce_tab_dock(s, docked, copy, tx);
                }
            }
            TabDockZone::PanelCenter { group } => {
                let end = s.workspace.group(group).map_or(0, |g| g.tabs.len());
                if copy {
                    if let Some(copied) = s.copy_tab_to_group(tab_id, group, end) {
                        tx.animated();
                        announce_tab_move(s, copied, tx);
                    }
                } else if s.move_tab_to_group(tab_id, group, end) {
                    tx.animated();
                    announce_tab_move(s, tab_id, tx);
                }
            }
            TabDockZone::OuterEdge { side } => {
                if let Some(docked) = s.dock_tab_to_outer(tab_id, side, copy) {
                    tx.animated();
                    announce_tab_dock(s, docked, copy, tx);
                }
            }
        }
    } else {
        let destination = match zone {
            TabDockZone::PanelEdge { group, side } => {
                crate::windows::CrossDropTarget::PanelEdge { group, side }
            }
            TabDockZone::PanelCenter { group } => {
                crate::windows::CrossDropTarget::PanelCenter { group }
            }
            TabDockZone::OuterEdge { side } => crate::windows::CrossDropTarget::OuterEdge { side },
        };
        crate::windows::request_cross_window_transfer(s, drag.window, drag.tab, destination, copy);
    }
}

/// Shaded destination preview + floating guide cross overlaid on one panel's body.
pub(crate) fn panel_dock_overlay(
    s: &AppState,
    group_id: u32,
    top_offset: f32,
    appearance: theme::Appearance,
) -> Option<El> {
    let dragging = s.tab_dock.dragging?;
    let group = GroupId(group_id);
    let zone = s.tab_dock.zone;
    let active_for_panel = matches!(
        zone,
        Some(TabDockZone::PanelEdge { group: g, .. } | TabDockZone::PanelCenter { group: g })
            if g == group
    );
    let hovered = s.tab_dock.hovered_group == Some(group);
    if !active_for_panel && !hovered {
        return None;
    }
    let copy = s.tab_dock.copy;
    let (can_split, can_center) = panel_dock_capabilities(s, dragging, group, copy);
    if !can_split && !can_center {
        return None;
    }
    let p = appearance.palette();
    let mut layer = el()
        .key(format!("pane/{group_id}/dock-overlay"))
        .pin(Some(0.0), Some(top_offset), Some(0.0), Some(0.0))
        .a11y_hidden();

    match zone {
        Some(TabDockZone::PanelEdge { group: g, side }) if g == group => {
            layer = layer.child(dock_preview_shade(Some(side), &p));
        }
        Some(TabDockZone::PanelCenter { group: g }) if g == group => {
            layer = layer.child(dock_preview_shade(None, &p));
        }
        _ => {}
    }

    if hovered {
        let active_side = match zone {
            Some(TabDockZone::PanelEdge { group: g, side }) if g == group => Some(side),
            _ => None,
        };
        let center_active =
            matches!(zone, Some(TabDockZone::PanelCenter { group: g }) if g == group);
        let guide = |key: &str, glyph_icon: &'static rune::Icon, active: bool, visible: bool| {
            if !visible {
                return el().size(DOCK_GUIDE_SIZE, DOCK_GUIDE_SIZE);
            }
            let bg = if active {
                p.accent.ink()
            } else {
                p.surface_overlay.ink().alpha(0.92)
            };
            let fg = if active {
                p.bg.ink()
            } else {
                p.text_primary.ink()
            };
            let border = if active {
                p.accent.ink()
            } else {
                p.border.ink()
            };
            row()
                .key(key.to_owned())
                .size(DOCK_GUIDE_SIZE, DOCK_GUIDE_SIZE)
                .center()
                .radius(theme::RADIUS_MD)
                .fill(bg)
                .border(1.5, border)
                .shadow(4.0, 12.0, p.shadow.ink().alpha(0.22))
                .child(super::glyph(glyph_icon, 16.0, fg))
        };

        let cross = col()
            .key("dock/guides")
            .gap(DOCK_GUIDE_GAP)
            .items_center()
            .child(guide(
                "dock/guide/top",
                &icons::DOCK_TOP,
                active_side == Some(DockSide::Top),
                can_split,
            ))
            .child(
                row()
                    .gap(DOCK_GUIDE_GAP)
                    .center_y()
                    .child(guide(
                        "dock/guide/left",
                        &icons::DOCK_LEFT,
                        active_side == Some(DockSide::Left),
                        can_split,
                    ))
                    .child(guide(
                        "dock/guide/center",
                        &icons::DOCK_CENTER,
                        center_active,
                        can_center,
                    ))
                    .child(guide(
                        "dock/guide/right",
                        &icons::DOCK_RIGHT,
                        active_side == Some(DockSide::Right),
                        can_split,
                    )),
            )
            .child(guide(
                "dock/guide/bottom",
                &icons::DOCK_BOTTOM,
                active_side == Some(DockSide::Bottom),
                can_split,
            ));

        layer = layer.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .child(cross),
        );
    }

    Some(layer)
}

/// Outer-edge drop targets and full-span preview overlay for `main_area` when the
/// workspace already has two or more panels.
pub(crate) fn outer_dock_targets(s: &AppState, appearance: theme::Appearance) -> Vec<El> {
    let Some(dragging) = s.tab_dock.dragging else {
        return Vec::new();
    };
    if !can_outer_dock(s, dragging, s.tab_dock.copy) {
        return Vec::new();
    }
    let p = appearance.palette();
    let active_outer = match s.tab_dock.zone {
        Some(TabDockZone::OuterEdge { side }) => Some(side),
        _ => None,
    };
    let mut out = Vec::with_capacity(5);
    if let Some(side) = active_outer {
        out.push(
            el().key("dock/outer/preview")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .a11y_hidden()
                .child(dock_preview_shade(Some(side), &p)),
        );
    }
    for (side, key, glyph_icon, band) in [
        (
            DockSide::Left,
            "dock/outer/left",
            &icons::DOCK_LEFT,
            el().pin(Some(0.0), Some(metrics::PANE_TAB_STRIP), None, Some(0.0))
                .w(OUTER_DOCK_BAND)
                .center(),
        ),
        (
            DockSide::Right,
            "dock/outer/right",
            &icons::DOCK_RIGHT,
            el().pin(None, Some(metrics::PANE_TAB_STRIP), Some(0.0), Some(0.0))
                .w(OUTER_DOCK_BAND)
                .center(),
        ),
        (
            DockSide::Top,
            "dock/outer/top",
            &icons::DOCK_TOP,
            el().pin(Some(0.0), Some(metrics::PANE_TAB_STRIP), Some(0.0), None)
                .h(OUTER_DOCK_BAND)
                .center(),
        ),
        (
            DockSide::Bottom,
            "dock/outer/bottom",
            &icons::DOCK_BOTTOM,
            el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(OUTER_DOCK_BAND)
                .center(),
        ),
    ] {
        let active = active_outer == Some(side);
        let pill = row()
            .size(22.0, 22.0)
            .center()
            .radius(theme::RADIUS_SM)
            .fill(if active {
                p.accent.ink()
            } else {
                p.surface_overlay.ink().alpha(0.88)
            })
            .border(
                1.0,
                if active {
                    p.accent.ink()
                } else {
                    p.border.ink()
                },
            )
            .child(super::glyph(
                glyph_icon,
                13.0,
                if active {
                    p.bg.ink()
                } else {
                    p.text_secondary.ink()
                },
            ));
        out.push(
            band.key(key)
                .a11y_hidden()
                .accepts_payload(accepts_tab)
                .on_payload_hover(move |s: &mut AppState, hover, tx| {
                    let Some(drag) = hover.downcast_ref::<TabDrag>() else {
                        return;
                    };
                    if !drag.accepted_by(s) {
                        return;
                    }
                    let dragging = drag.dragging();
                    let copy = effective_drag_copy(s, tx);
                    let prev = s.tab_dock.clone();
                    s.tab_dock.dragging = Some(dragging);
                    s.tab_dock.copy = copy;
                    if hover.phase() == rune::PayloadHoverPhase::Leave {
                        if s.tab_dock.zone == Some(TabDockZone::OuterEdge { side }) {
                            s.tab_dock.zone = None;
                        }
                    } else if can_outer_dock(s, dragging, copy) {
                        clear_insertions(s);
                        s.tab_dock.hovered_group = None;
                        s.tab_dock.zone = Some(TabDockZone::OuterEdge { side });
                    }
                    if s.tab_dock != prev {
                        tx.instant();
                    } else if hover.phase() == rune::PayloadHoverPhase::Over {
                        tx.live_only();
                    }
                })
                .on_payload_drop_as(move |s: &mut AppState, drag: &TabDrag, _, tx| {
                    clear_insertions(s);
                    let copy = effective_drag_copy(s, tx);
                    s.tab_dock = TabDockUi::default();
                    if !drag.accepted_by(s) {
                        return;
                    }
                    if let Some(tab_id) = drag.local(s) {
                        if let Some(docked) = s.dock_tab_to_outer(tab_id, side, copy) {
                            tx.animated();
                            announce_tab_dock(s, docked, copy, tx);
                        }
                    } else {
                        crate::windows::request_cross_window_transfer(
                            s,
                            drag.window,
                            drag.tab,
                            crate::windows::CrossDropTarget::OuterEdge { side },
                            copy,
                        );
                    }
                })
                .child(pill),
        );
    }
    out
}

/// Shades the exact 50% destination half (`Some(side)`) or full panel (`None`).
fn dock_preview_shade(side: Option<DockSide>, p: &theme::Palette) -> El {
    let shade = el()
        .key("dock/preview")
        .w_full()
        .h_full()
        .radius(theme::RADIUS_LG)
        .fill(p.accent.ink().alpha(0.16))
        .border(2.0, p.accent.ink());
    let wrapped = el().grow(0.5).w_full().h_full().padding(6.0).child(shade);
    let empty = el().grow(0.5).w_full().h_full();
    let container = match side {
        Some(DockSide::Left) => row().w_full().h_full().child(wrapped).child(empty),
        Some(DockSide::Right) => row().w_full().h_full().child(empty).child(wrapped),
        Some(DockSide::Top) => col().w_full().h_full().child(wrapped).child(empty),
        Some(DockSide::Bottom) => col().w_full().h_full().child(empty).child(wrapped),
        None => el().w_full().h_full().padding(6.0).child(
            el().key("dock/preview")
                .w_full()
                .h_full()
                .radius(theme::RADIUS_LG)
                .fill(p.accent.ink().alpha(0.16))
                .border(2.0, p.accent.ink()),
        ),
    };
    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(container)
}

/// The two halves of each slot select the adjacent gaps. The empty strip
/// after the new-tab button always inserts at the end of that panel's strip.
fn tab_drop_target(slot: El, group_id: u32, index: Option<usize>) -> El {
    let gap = move |s: &AppState, target_group: GroupId, point: rune::PointerEvent| {
        index.map_or_else(
            || s.workspace.group(target_group).map_or(0, |g| g.tabs.len()),
            |i| i + usize::from(point.x >= point.w * 0.5),
        )
    };
    slot.accepts_payload(accepts_tab)
        .on_payload_hover(move |s: &mut AppState, hover, tx| {
            let copy = effective_drag_copy(s, tx);
            let target_group = resolve_target_group(s, group_id);
            let insertion = hover.point().and_then(|point| {
                let target_group = target_group?;
                let drag = hover.downcast_ref::<TabDrag>()?;
                if !drag.accepted_by(s) {
                    return None;
                }
                let at = gap(s, target_group, point);
                if let Some(tab_id) = drag.local(s) {
                    let (source_group, from, _) = s.workspace.find_tab(tab_id)?;
                    if !copy && source_group == target_group {
                        (at != from && at != from + 1).then_some(at)
                    } else {
                        Some(at)
                    }
                } else {
                    Some(at)
                }
            });
            let dock_changed = if let Some(drag) = hover.downcast_ref::<TabDrag>()
                && drag.accepted_by(s)
            {
                let prev = s.tab_dock.clone();
                s.tab_dock.dragging = Some(drag.dragging());
                s.tab_dock.copy = copy;
                if hover.phase() != rune::PayloadHoverPhase::Leave {
                    s.tab_dock.hovered_group = None;
                    s.tab_dock.zone = None;
                }
                s.tab_dock != prev
            } else {
                false
            };
            let changed = match hover.phase() {
                rune::PayloadHoverPhase::Leave => {
                    let owns = target_group.is_some_and(|g| {
                        s.shell
                            .panes
                            .iter()
                            .any(|p| p.group_id == g.0 && p.tabs.insertion.is_some())
                            || (s.shell.tabs.group_id == g.0 && s.shell.tabs.insertion.is_some())
                    });
                    owns && set_insertion(s, group_id, None)
                }
                _ => set_insertion(s, group_id, insertion),
            };
            if changed || dock_changed {
                tx.instant();
            } else if hover.phase() == rune::PayloadHoverPhase::Over {
                // Leave and Enter share a transaction when crossing between slots.
                tx.live_only();
            }
        })
        .on_payload_drop_as(move |s: &mut AppState, drag: &TabDrag, point, tx| {
            clear_insertions(s);
            let copy = effective_drag_copy(s, tx);
            s.tab_dock = TabDockUi::default();
            if !drag.accepted_by(s) {
                return;
            }
            let Some(target_group) = resolve_target_group(s, group_id) else {
                return;
            };
            let at = gap(s, target_group, point);
            // A second drag must hit the tab at its new position immediately.
            tx.instant();
            if let Some(tab_id) = drag.local(s) {
                if copy {
                    if let Some(copied) = s.copy_tab_to_group(tab_id, target_group, at) {
                        announce_tab_move(s, copied, tx);
                    }
                } else if s.move_tab_to_group(tab_id, target_group, at) {
                    announce_tab_move(s, tab_id, tx);
                }
            } else {
                crate::windows::request_cross_window_transfer(
                    s,
                    drag.window,
                    drag.tab,
                    crate::windows::CrossDropTarget::Strip {
                        group: target_group,
                        gap: at,
                    },
                    copy,
                );
            }
        })
}

/// The tab context menu.
#[allow(clippy::too_many_arguments)]
fn open_tab_menu(
    s: &mut AppState,
    id: String,
    closable: bool,
    group_total: usize,
    index: usize,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    use crate::views::shell::{MenuCmd, MenuItemView, MenuView};
    use cajonera_core::config::ShortcutAction as SA;
    let can_dock_split = parse_tab_id(&id).is_some_and(|tab_id| {
        s.workspace
            .find_tab(tab_id)
            .is_some_and(|(group_id, _, _)| s.workspace.can_dock_to_group(tab_id, group_id, false))
    });
    let item = |key: &str, cmd: MenuCmd, enabled: bool| MenuItemView {
        enabled,
        ..MenuItemView::new(
            key,
            t(match key {
                "close" => "tabs.close",
                "close-others" => "tabs.close_others",
                "close-right" => "tabs.close_right",
                "reopen" => "tabs.reopen",
                "move-left" => "tabs.move_left",
                "move-right" => "tabs.move_right",
                "dock-right" => "tabs.dock_right",
                "dock-down" => "tabs.dock_down",
                "detach" => "tabs.detach",
                "secret-lock" => "secret.lock",
                _ => "tabs.duplicate",
            }),
        )
        .action(cmd)
        .arg(id.clone())
    };
    let reopen = MenuItemView {
        shortcut: Some(s.shortcut_label(SA::ReopenTab)),
        ..item("reopen", MenuCmd::ReopenTab, s.workspace.can_reopen_tab())
    };
    let is_secret_tab = parse_tab_id(&id).is_some_and(|tab_id| {
        s.workspace
            .find_tab(tab_id)
            .is_some_and(|(_, _, tab)| tab.pane.nav.current.is_secret())
    });
    let mut menu_items = vec![
        item("close", MenuCmd::CloseTab, closable),
        item("close-others", MenuCmd::CloseOtherTabs, group_total > 1),
        item(
            "close-right",
            MenuCmd::CloseTabsRight,
            index + 1 < group_total,
        ),
        MenuItemView::separator(),
        MenuItemView {
            shortcut: Some(s.shortcut_label(SA::MoveTabLeft)),
            ..item("move-left", MenuCmd::MoveTabLeft, index > 0)
        },
        MenuItemView {
            shortcut: Some(s.shortcut_label(SA::MoveTabRight)),
            ..item("move-right", MenuCmd::MoveTabRight, index + 1 < group_total)
        },
        item("dock-right", MenuCmd::DockTabRight, can_dock_split),
        item("dock-down", MenuCmd::DockTabDown, can_dock_split),
        item("detach", MenuCmd::DetachTab, s.windows.can_detach()),
        MenuItemView::separator(),
        item("duplicate", MenuCmd::DuplicateTab, true),
        reopen,
    ];
    if is_secret_tab {
        menu_items.insert(0, item("secret-lock", MenuCmd::SecretLock, true));
        menu_items.insert(1, MenuItemView::separator());
    }
    let menu = MenuView {
        title: None,
        items: menu_items,
    };
    tx.focus_when_shown(
        if closable {
            "menu/close"
        } else {
            "menu/duplicate"
        },
        true,
    );
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Lets a file drag activate the tab by waiting on it. The tab takes no drop: which
/// folder it would reach is not on screen, so a release there leaves the files alone.
fn file_drag_target(item: El, id: &str, waiting: bool, p: &theme::Palette) -> El {
    let id = id.to_owned();
    let item = item
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
            payload
                .downcast_ref::<crate::files_drag::FileDrag>()
                .is_some()
        })
        .on_payload_hover(
            move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                crate::files_drag::hover_tab(s, &id, hover.over(), tx);
            },
        );
    if waiting {
        item.fill(p.accent_muted.ink())
            .hover_fill(p.accent_muted.ink())
            .border(1.0, p.accent.ink())
    } else {
        item
    }
}

fn tab_item(
    tab: &TabView,
    active: bool,
    narrow: bool,
    style: StripStyle,
    appearance: theme::Appearance,
    group_total: usize,
    index: usize,
) -> El {
    let p = appearance.palette();
    let fg = if active && style.pane_active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let (min_w, max_w) = if style.compact {
        (if narrow { 92.0 } else { 108.0 }, 200.0)
    } else if narrow {
        (132.0, 180.0)
    } else {
        (metrics::TAB_MIN, metrics::TAB_MAX)
    };
    let label = tab.context.as_ref().map_or_else(
        || tab.title.clone(),
        |context| format!("{} · {context}", tab.title),
    );
    let drag_title = label.clone();
    let closable = tab.closable;
    let drag_offset_y = style.strip_height;
    let mut item = row()
        .key(format!("tab/{}", tab.id))
        .h(if active {
            style.tab_height
        } else {
            style.tab_height - 4.0
        })
        .min_w(min_w)
        .max_w(max_w)
        .shrink()
        .px(if style.compact { 10.0 } else { 12.0 })
        .gap(if style.compact { 6.0 } else { 8.0 })
        .center_y()
        .radius(if active {
            theme::RADIUS_XL
        } else {
            theme::RADIUS_MD
        })
        .focusable(true)
        .role("tab")
        .label(label.clone())
        .a11y_selected(active)
        .hover_group()
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let id = tab.id.clone();
            move |s: &mut AppState, _: &mut Tx| s.select_tab(id.clone())
        })
        .on_middle_press({
            let id = tab.id.clone();
            move |s: &mut AppState, _: &mut Tx| {
                if closable {
                    s.close_tab(id.clone());
                }
            }
        })
        .on_secondary_press({
            let id = tab.id.clone();
            let trigger = format!("tab/{}", tab.id);
            move |s: &mut AppState, press, tx| {
                open_tab_menu(
                    s,
                    id.clone(),
                    closable,
                    group_total,
                    index,
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            }
        })
        .on_drag_payload({
            let tab = parse_tab_id(&tab.id);
            move |s: &AppState| {
                Some(rune::DragPayload::new(TabDrag {
                    window: s.windows.id,
                    tab: tab?,
                }))
            }
        })
        // Keep the destination and insertion line visible under the pointer.
        .drag_ghost_offset(0.0, drag_offset_y)
        .drag_preview(move |s: &AppState| {
            // Over a sidebar section the tab stays where it is and its folder gets pinned.
            let pin = crate::views::shell::sidebar_sections::drop_section_title(s)
                .or(s.tab_dock.pin.as_deref());
            let copy = s.tab_dock.copy && pin.is_none();
            let hint = if let Some(name) = pin {
                t_args("sidebar.add_to_section", &[("name", name.to_owned())])
            } else if copy {
                t("tabs.drag.copy_hint")
            } else {
                t("tabs.drag.move_hint")
            };
            col()
                .px(10.0)
                .py(6.0)
                .gap(2.0)
                .max_w(metrics::TAB_MAX)
                .radius(theme::RADIUS_MD)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.accent.ink())
                .shadow(4.0, 14.0, p.shadow.ink().alpha(0.24))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(super::glyph(
                            if copy {
                                &icons::PLUS
                            } else {
                                &icons::FOLDER_SOLID
                            },
                            14.0,
                            p.accent.ink(),
                        ))
                        .child(
                            txt(label.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                                .min_w(0.0)
                                .truncate(),
                        ),
                )
                .child(
                    txt(
                        hint,
                        theme::TYPE_CAPTION,
                        if copy {
                            p.accent.ink()
                        } else {
                            p.text_muted.ink()
                        },
                    )
                    .min_w(0.0)
                    .truncate(),
                )
        })
        .on_payload_drag_start({
            let drag_home = tab.home;
            move |s: &mut AppState, payload, tx| {
                if let Some(drag) = payload.downcast_ref::<TabDrag>()
                    && let Some(tab) = drag.local(s)
                {
                    let copy = tx.mods().ctrl || tx.mods().cmd;
                    s.tab_dock.dragging = Some(drag.dragging());
                    s.tab_dock.copy = copy;
                    s.tab_dock.hovered_group = None;
                    s.tab_dock.zone = None;
                    s.close_layouts();
                    let folder = s.workspace.find_tab(tab).and_then(|(_, _, tab)| {
                        let folder = tab.pane.nav.current.folder()?;
                        Some(folder.to_path_buf())
                    });
                    s.windows
                        .begin_tab_drag(tab, drag_title.clone(), drag_home, copy, folder);
                    tx.request_poll();
                    tx.instant();
                }
            }
        })
        .on_payload_drag_end({
            let tab = parse_tab_id(&tab.id);
            move |s: &mut AppState, outcome, tx| {
                let dragged = s
                    .tab_dock
                    .dragging
                    .filter(|d| d.window == s.windows.id)
                    .map(|d| d.tab)
                    .or(tab);
                let copy = s.tab_dock.copy || tx.mods().ctrl || tx.mods().cmd;
                clear_insertions(s);
                s.tab_dock = TabDockUi::default();
                s.windows.end_tab_drag();
                if let rune::PayloadDragOutcome::ReleasedOutside { screen } = outcome
                    && let Some(tab_id) = dragged
                    && (copy || s.workspace.total_tab_count() > 1)
                {
                    let position =
                        screen.map(|(x, y)| (x.saturating_sub(80), y.saturating_sub(24)));
                    crate::windows::detach_at(s, tab_id, position, copy);
                }
            }
        });

    if !active {
        item = item
            .mb(2.0)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }

    let icon_color = if active && style.pane_active {
        p.icon_accent().ink()
    } else {
        p.text_secondary.ink()
    };
    item = item
        .child(super::glyph(
            if tab.home {
                &icons::HOME
            } else if active {
                &icons::FOLDER_SOLID
            } else {
                &icons::FOLDER
            },
            if style.compact { 14.0 } else { 16.0 },
            icon_color,
        ))
        .child({
            let title = txt(
                tab.title.clone(),
                if active { TYPE_BODY_MEDIUM } else { TYPE_BODY },
                fg.ink(),
            )
            .min_w(0.0)
            .truncate();
            if let Some(context) = &tab.context {
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .justify_center()
                    .child(title.w_full())
                    .child(
                        txt(context.clone(), theme::TYPE_CAPTION, p.text_muted.ink())
                            .w_full()
                            .truncate(),
                    )
            } else {
                title.grow(1.0)
            }
        });

    if let Some(tooltip) = &tab.tooltip {
        item = item.help(tooltip.clone());
    }

    let mark = match tab.status {
        TabStatus::None => None,
        TabStatus::Busy => Some((p.accent, None)),
        TabStatus::Attention => Some((p.warning, Some(t("ops.progress.waiting")))),
        TabStatus::Unread => Some((p.accent, None)),
        TabStatus::Failed => Some((p.danger, Some(t("ops.error.unknown")))),
    };
    if let Some((color, help)) = mark {
        let mut dot = el().size(6.0, 6.0).radius(3.0).fill(color.ink());
        if let Some(help) = help {
            dot = dot.help(help);
        }
        item = item.child(dot);
    }

    if tab.closable {
        let close_size = if style.compact { 20.0 } else { 24.0 };
        let mut close = row()
            .key(format!("tab/{}/close", tab.id))
            .size(close_size, close_size)
            .center()
            .radius(theme::RADIUS_SM)
            .cursor(rune::Cursor::Pointer)
            .focusable(true)
            .role("button")
            .label(t("tabs.close"))
            .help(t("tabs.close"))
            .hover_fill(if active {
                p.surface_hover.ink()
            } else {
                p.surface_active.ink()
            })
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press({
                let id = tab.id.clone();
                move |s: &mut AppState, tx: &mut Tx| {
                    s.close_tab(id.clone());
                    if let Some(next) = s.shell.active_tab().map(|tab| tab.id.clone()) {
                        tx.focus(format!("tab/{next}"), false);
                    }
                }
            })
            .child(super::glyph(
                &icons::CLOSE,
                if style.compact { 12.0 } else { 14.0 },
                if active && style.pane_active {
                    p.text_primary.ink()
                } else {
                    p.text_secondary.ink()
                },
            ));
        if !active {
            close = close.group_opacity(0.0, 1.0);
        }
        item = item.child(close);
    }

    if active {
        let active_bg = crate::theme::window_fill(p.bg).ink();
        // Inverse corners meet the navigation surface outside the tab's hit box.
        let foot = |icon, left, right| {
            super::glyph(icon, TAB_FOOT, active_bg)
                .pin(left, None, right, Some(0.0))
                .a11y_hidden()
        };
        item = item
            .fill(active_bg)
            .child(
                el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(theme::RADIUS_XL)
                    .fill(active_bg)
                    .paint_order(-1)
                    .a11y_hidden(),
            )
            .child(foot(&icons::TAB_LEFT, Some(-TAB_FOOT), None))
            .child(foot(&icons::TAB_RIGHT, None, Some(-TAB_FOOT)));
        if style.compact && style.pane_active {
            item = item.child(
                el().key(format!("pane/{}/active-cue", style.group_id))
                    .pin(Some(10.0), Some(0.0), Some(10.0), None)
                    .h(2.0)
                    .radius(1.0)
                    .fill(p.accent.ink())
                    .a11y_hidden(),
            );
        }
    }

    item
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn render(m: TabStripView) -> Runtime<TabStripView> {
        render_at(m, 1180.0)
    }

    fn render_at(m: TabStripView, width: f32) -> Runtime<TabStripView> {
        let mut rt = Runtime::new(
            m,
            |m: &TabStripView, _cx| {
                tab_strip(
                    m,
                    crate::theme::Appearance::Dark,
                    (0.0, 0.0, None),
                    true,
                    None,
                )
            },
            (width, 760.0),
            Env::new(true, 1.0),
        );
        let _ = rt.frame(0.0);
        let _ = rt.frame(1.0 / 60.0);
        rt
    }

    fn rect_of(rt: &Runtime<TabStripView>, suffix: &str) -> [f32; 4] {
        let elements = rt.elements();
        elements
            .iter()
            .find(|e| {
                e.path.ends_with(suffix)
                    || e.key
                        .as_deref()
                        .is_some_and(|k| k == suffix || k.ends_with(suffix))
            })
            .unwrap_or_else(|| {
                let keys: Vec<&str> = elements.iter().filter_map(|e| e.key.as_deref()).collect();
                panic!("element {suffix} is mounted; keys: {keys:?}")
            })
            .target
    }

    fn assert_plus_follows_last_tab(m: TabStripView) {
        let last_id = m.tabs.last().expect("at least one tab").id.clone();
        let rt = render(m);
        let tab = rect_of(&rt, &format!("tab/{last_id}"));
        let plus = rect_of(&rt, "new");
        let gap = plus[0] - (tab[0] + tab[2]);
        assert!(
            (gap - TAB_FOOT - 2.0).abs() <= 1.0,
            "plus sits {gap}px after the last tab (expected the curved foot and a 2px gap)"
        );
        assert!(
            plus[0] + plus[2] < 1180.0 - 100.0,
            "plus is not pinned to the right edge of the strip"
        );
    }

    #[test]
    fn a_foreign_drag_cannot_move_a_local_tab_with_the_same_id() {
        let state = AppState::default();
        let drag = |window| {
            rune::DragPayload::new(TabDrag {
                window,
                tab: TabId(1),
            })
        };
        assert!(accepts_tab(&state, &drag(state.windows.id)));
        assert!(!accepts_tab(&state, &drag(state.windows.id + 1)));
    }

    #[test]
    fn foreign_drag_capabilities_allow_center_merge_and_cap_splits_at_four() {
        use cajonera_core::{SplitAxis, ViewMode};
        let mut state = AppState::default();
        state.workspace.open_tab("/one", ViewMode::Details);
        let first_group = state.workspace.active_group_id().unwrap();
        let foreign = DraggingTab {
            window: state.windows.id + 1,
            tab: TabId(1),
        };
        assert_eq!(
            panel_dock_capabilities(&state, foreign, first_group, false),
            (true, true)
        );
        assert!(!can_outer_dock(&state, foreign, false));

        state
            .workspace
            .split_active(SplitAxis::Horizontal, 0.5, "/two", ViewMode::Details)
            .unwrap();
        assert!(can_outer_dock(&state, foreign, false));

        state
            .workspace
            .split_active(SplitAxis::Vertical, 0.5, "/three", ViewMode::Details)
            .unwrap();
        state
            .workspace
            .split_active(SplitAxis::Horizontal, 0.5, "/four", ViewMode::Details)
            .unwrap();
        assert_eq!(state.workspace.group_count(), 4);
        assert_eq!(
            panel_dock_capabilities(&state, foreign, first_group, false),
            (false, true)
        );
        assert!(!can_outer_dock(&state, foreign, false));
    }

    #[test]
    fn duplicate_names_get_the_shortest_distinct_parent_suffix() {
        let mut tabs = [
            "a/src/tests",
            "b/src/tests",
            "lib/tests",
            "lib/tests",
            "a/data",
        ]
        .map(|path| TabView {
            title: path.rsplit('/').next().unwrap().into(),
            tooltip: Some(path.into()),
            ..TabView::default()
        });
        distinguish_folders(&mut tabs);
        assert_eq!(
            tabs[0].context.as_deref(),
            Some(std::path::Path::new("a").join("src").to_str().unwrap())
        );
        assert_eq!(
            tabs[1].context.as_deref(),
            Some(std::path::Path::new("b").join("src").to_str().unwrap())
        );
        assert_eq!(tabs[2].context.as_deref(), Some("lib · 1"));
        assert_eq!(tabs[3].context.as_deref(), Some("lib · 2"));
        assert!(tabs[4].context.is_none());
        distinguish_folders(&mut tabs[..1]);
        assert!(tabs[0].context.is_none());
    }

    #[test]
    fn dock_zone_hit_test_covers_guides_edges_and_neutral_center() {
        let g = GroupId(1);
        // Edge bands (outer 25%).
        assert_eq!(
            resolve_panel_dock_zone([20.0, 200.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Left
            })
        );
        assert_eq!(
            resolve_panel_dock_zone([380.0, 200.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Right
            })
        );
        assert_eq!(
            resolve_panel_dock_zone([200.0, 20.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Top
            })
        );
        assert_eq!(
            resolve_panel_dock_zone([200.0, 380.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Bottom
            })
        );

        // Center is neutral on the same panel, and PanelCenter on another panel.
        assert_eq!(
            resolve_panel_dock_zone([200.0, 200.0, 400.0, 400.0], 0.0, g, true, false),
            None
        );
        assert_eq!(
            resolve_panel_dock_zone([200.0, 200.0, 400.0, 400.0], 0.0, g, true, true),
            Some(TabDockZone::PanelCenter { group: g })
        );

        // Center guide cross buttons resolve their exact direction.
        assert_eq!(
            resolve_panel_dock_zone([160.0, 200.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Left
            })
        );
        assert_eq!(
            resolve_panel_dock_zone([240.0, 200.0, 400.0, 400.0], 0.0, g, true, false),
            Some(TabDockZone::PanelEdge {
                group: g,
                side: DockSide::Right
            })
        );
    }

    #[test]
    fn new_tab_button_follows_the_only_tab() {
        let mut m = TabStripView::sample();
        m.tabs.truncate(1);
        m.active = 0;
        assert_plus_follows_last_tab(m);
    }

    #[test]
    fn new_tab_button_follows_the_last_of_several_tabs() {
        assert_plus_follows_last_tab(TabStripView::sample());
    }

    #[test]
    fn new_tab_button_stays_visible_when_tabs_overflow() {
        let mut m = TabStripView::sample();
        let first = m.tabs[0].clone();
        m.tabs = (0..12)
            .map(|i| TabView {
                id: format!("t{i}"),
                title: format!("tab-{i}"),
                ..first.clone()
            })
            .collect();
        m.active = 0;
        let rt = render(m);
        let scroller = rect_of(&rt, "tab-scroll");
        let plus = rect_of(&rt, "new");
        let gap = plus[0] - (scroller[0] + scroller[2]);
        assert!(
            (gap - 2.0).abs() <= 1.0,
            "plus sits {gap}px after the (clipped) scroller edge"
        );
        assert!(
            plus[0] + plus[2] <= 1180.0,
            "plus stays inside the strip when tabs overflow"
        );
    }

    #[test]
    fn overflowing_tabs_leave_room_to_drag_the_window() {
        for (width, narrow) in [(1180.0, false), (480.0, true)] {
            let mut m = TabStripView::sample();
            let first = m.tabs[0].clone();
            m.tabs = (0..12)
                .map(|i| TabView {
                    id: format!("t{i}"),
                    ..first.clone()
                })
                .collect();
            m.active = 0;
            m.narrow = narrow;
            let mut rt = render_at(m, width);
            let plus = rect_of(&rt, "tabs/new");
            let [x, y, w, h] = rect_of(&rt, "tabs/spacer");
            assert!(w >= metrics::TAB_DRAG_MIN, "only {w}px left at {width}px");
            assert!(x >= plus[0] + plus[2] && x + w <= width);

            let (x, y) = (x + w * 0.5, y + h * 0.5);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            // Some platforms wait for the pointer to move before dragging.
            let action = rt.take_titlebar_action().or_else(|| {
                rt.pointer_move(x + 12.0, y);
                rt.take_titlebar_action()
            });
            assert!(action.is_some(), "the free area drags the window");
        }
    }
}
