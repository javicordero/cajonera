//! Live tab/pane workspace: tab operations and a recursive multi-pane split tree
//! (up to [`MAX_PANES_PER_TAB`] panes per tab).
//!
//! The workspace owns the layout only. Directory contents live in `PaneState.dir` and are
//! filled by the listing layer; this module never reads a directory.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::SavedLayoutNode;
use crate::ids::{Generation, PaneId, TabId};
use crate::model::{
    DirStats, DirectoryModel, ListingState, NavigationState, PaneNode, PaneSnapshot, PaneState,
    SortSpec, SplitAxis, TabSnapshot, TabState, ViewMode,
};
use crate::nav::{Location, nearest_existing_dir, normalize_path};

use super::restore::{RestoreIssue, restore_tab};
use super::snapshot::tab_snapshot;

/// Maximum number of panes a single tab can hold.
pub const MAX_PANES_PER_TAB: usize = 4;
/// Maximum number of closed tabs kept in memory for reopening during a session.
pub const MAX_CLOSED_TABS: usize = 20;
pub const MIN_SPLIT_RATIO: f32 = 0.1;
pub const MAX_SPLIT_RATIO: f32 = 0.9;
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;

/// Built-in multi-pane layout presets for a tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    /// One full-size pane.
    Single,
    /// Two panes side by side (vertical divider).
    DualVertical,
    /// Two panes stacked (horizontal divider).
    DualHorizontal,
    /// Three panes: one large left pane and two stacked on the right.
    ThreePanes,
    /// Four panes arranged in a 2×2 grid.
    QuadGrid,
}

impl LayoutPreset {
    /// Every preset in toolbar menu order.
    pub const ALL: [Self; 5] = [
        Self::Single,
        Self::DualVertical,
        Self::DualHorizontal,
        Self::ThreePanes,
        Self::QuadGrid,
    ];

    /// Number of leaf panes in this preset.
    pub const fn pane_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::DualVertical | Self::DualHorizontal => 2,
            Self::ThreePanes => 3,
            Self::QuadGrid => 4,
        }
    }

    /// Detect which preset matches a live pane tree's structure, if any.
    pub fn detect(node: &PaneNode) -> Option<Self> {
        match node {
            PaneNode::Leaf(_) => Some(Self::Single),
            PaneNode::Split {
                axis: SplitAxis::Horizontal,
                first,
                second,
                ..
            } => match (first.as_ref(), second.as_ref()) {
                (PaneNode::Leaf(_), PaneNode::Leaf(_)) => Some(Self::DualVertical),
                (
                    PaneNode::Leaf(_),
                    PaneNode::Split {
                        axis: SplitAxis::Vertical,
                        first: r1,
                        second: r2,
                        ..
                    },
                ) if matches!(
                    (r1.as_ref(), r2.as_ref()),
                    (PaneNode::Leaf(_), PaneNode::Leaf(_))
                ) =>
                {
                    Some(Self::ThreePanes)
                }
                _ => None,
            },
            PaneNode::Split {
                axis: SplitAxis::Vertical,
                first,
                second,
                ..
            } => match (first.as_ref(), second.as_ref()) {
                (PaneNode::Leaf(_), PaneNode::Leaf(_)) => Some(Self::DualHorizontal),
                (
                    PaneNode::Split {
                        axis: SplitAxis::Horizontal,
                        first: a,
                        second: b,
                        ..
                    },
                    PaneNode::Split {
                        axis: SplitAxis::Horizontal,
                        first: c,
                        second: d,
                        ..
                    },
                ) if matches!(
                    (a.as_ref(), b.as_ref(), c.as_ref(), d.as_ref()),
                    (
                        PaneNode::Leaf(_),
                        PaneNode::Leaf(_),
                        PaneNode::Leaf(_),
                        PaneNode::Leaf(_)
                    )
                ) =>
                {
                    Some(Self::QuadGrid)
                }
                _ => None,
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorkspaceError {
    #[error("no active tab")]
    NoActiveTab,
    #[error("a tab can hold at most {MAX_PANES_PER_TAB} panes")]
    PaneLimit,
    #[error("pane {0:?} is not part of the active tab")]
    PaneNotFound(PaneId),
}

/// Clamps a split ratio into the usable range; non-finite values become 50/50.
pub fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
    } else {
        DEFAULT_SPLIT_RATIO
    }
}

/// Pane ids in depth-first (visual) order.
pub fn pane_leaves(node: &PaneNode) -> Vec<PaneId> {
    let mut leaves = Vec::new();
    collect_leaves(node, &mut leaves);
    leaves
}

fn collect_leaves(node: &PaneNode, out: &mut Vec<PaneId>) {
    match node {
        PaneNode::Leaf(pane) => out.push(pane.id),
        PaneNode::Split { first, second, .. } => {
            collect_leaves(first, out);
            collect_leaves(second, out);
        }
    }
}

fn collect_pane_states(node: &PaneNode, out: &mut Vec<PaneState>) {
    match node {
        PaneNode::Leaf(pane) => out.push(pane.as_ref().clone()),
        PaneNode::Split { first, second, .. } => {
            collect_pane_states(first, out);
            collect_pane_states(second, out);
        }
    }
}

fn split_leaf_in_place(
    node: &mut PaneNode,
    target: PaneId,
    axis: SplitAxis,
    ratio: f32,
    new_pane: PaneState,
) -> bool {
    match node {
        PaneNode::Leaf(pane) if pane.id == target => {
            let old = pane.as_ref().clone();
            *node = PaneNode::Split {
                axis,
                ratio,
                first: Box::new(PaneNode::Leaf(Box::new(old))),
                second: Box::new(PaneNode::Leaf(Box::new(new_pane))),
            };
            true
        }
        PaneNode::Leaf(_) => false,
        PaneNode::Split { first, second, .. } => {
            if contains_pane(first, target) {
                split_leaf_in_place(first, target, axis, ratio, new_pane)
            } else if contains_pane(second, target) {
                split_leaf_in_place(second, target, axis, ratio, new_pane)
            } else {
                false
            }
        }
    }
}

fn collapse_parent_split(node: &mut PaneNode, target: PaneId) -> bool {
    match node {
        PaneNode::Leaf(_) => false,
        PaneNode::Split { first, second, .. } => {
            if matches!(first.as_ref(), PaneNode::Leaf(pane) if pane.id == target) {
                *node = first.as_ref().clone();
                true
            } else if matches!(second.as_ref(), PaneNode::Leaf(pane) if pane.id == target) {
                *node = second.as_ref().clone();
                true
            } else if contains_pane(first, target) {
                collapse_parent_split(first, target)
            } else if contains_pane(second, target) {
                collapse_parent_split(second, target)
            } else {
                false
            }
        }
    }
}

fn remove_pane_keep_sibling(node: &mut PaneNode, target: PaneId) -> Option<PaneId> {
    match node {
        PaneNode::Leaf(_) => None,
        PaneNode::Split { first, second, .. } => {
            if matches!(first.as_ref(), PaneNode::Leaf(pane) if pane.id == target) {
                let sibling = second.as_ref().clone();
                let focus = pane_leaves(&sibling).first().copied()?;
                *node = sibling;
                Some(focus)
            } else if matches!(second.as_ref(), PaneNode::Leaf(pane) if pane.id == target) {
                let sibling = first.as_ref().clone();
                let focus = pane_leaves(&sibling).first().copied()?;
                *node = sibling;
                Some(focus)
            } else if contains_pane(first, target) {
                remove_pane_keep_sibling(first, target)
            } else if contains_pane(second, target) {
                remove_pane_keep_sibling(second, target)
            } else {
                None
            }
        }
    }
}

fn swap_leaves(
    node: &mut PaneNode,
    id_a: PaneId,
    replacement_for_a: &PaneState,
    id_b: PaneId,
    replacement_for_b: &PaneState,
) {
    match node {
        PaneNode::Leaf(pane) => {
            if pane.id == id_a {
                **pane = replacement_for_a.clone();
            } else if pane.id == id_b {
                **pane = replacement_for_b.clone();
            }
        }
        PaneNode::Split { first, second, .. } => {
            swap_leaves(first, id_a, replacement_for_a, id_b, replacement_for_b);
            swap_leaves(second, id_a, replacement_for_a, id_b, replacement_for_b);
        }
    }
}

fn toggle_parent_split_axis(node: &mut PaneNode, target: PaneId) -> Option<SplitAxis> {
    match node {
        PaneNode::Leaf(_) => None,
        PaneNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let direct_child = matches!(first.as_ref(), PaneNode::Leaf(pane) if pane.id == target)
                || matches!(second.as_ref(), PaneNode::Leaf(pane) if pane.id == target);
            if direct_child {
                *axis = match *axis {
                    SplitAxis::Horizontal => SplitAxis::Vertical,
                    SplitAxis::Vertical => SplitAxis::Horizontal,
                };
                Some(*axis)
            } else if contains_pane(first, target) {
                toggle_parent_split_axis(first, target)
            } else if contains_pane(second, target) {
                toggle_parent_split_axis(second, target)
            } else {
                None
            }
        }
    }
}

pub fn pane_count(node: &PaneNode) -> usize {
    pane_leaves(node).len()
}

pub(crate) fn contains_pane(node: &PaneNode, id: PaneId) -> bool {
    match node {
        PaneNode::Leaf(pane) => pane.id == id,
        PaneNode::Split { first, second, .. } => {
            contains_pane(first, id) || contains_pane(second, id)
        }
    }
}

pub(crate) fn find_pane(node: &PaneNode, id: PaneId) -> Option<&PaneState> {
    match node {
        PaneNode::Leaf(pane) => (pane.id == id).then(|| pane.as_ref()),
        PaneNode::Split { first, second, .. } => {
            find_pane(first, id).or_else(|| find_pane(second, id))
        }
    }
}

fn find_pane_mut(node: &mut PaneNode, id: PaneId) -> Option<&mut PaneState> {
    match node {
        PaneNode::Leaf(pane) => (pane.id == id).then(|| pane.as_mut()),
        PaneNode::Split { first, second, .. } => {
            if let Some(pane) = find_pane_mut(first, id) {
                Some(pane)
            } else {
                find_pane_mut(second, id)
            }
        }
    }
}

/// Tab title derived from a pane location: the final component, or the whole path at a
/// filesystem root.
pub fn tab_title_for_path(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Tab title for a pane location. The home page has none here: its name is translated
/// by the UI.
pub fn tab_title(location: &Location) -> String {
    location
        .folder()
        .map(tab_title_for_path)
        .unwrap_or_default()
}

pub(crate) fn empty_directory_model() -> DirectoryModel {
    DirectoryModel {
        generation: Generation::default(),
        state: ListingState::Complete,
        entries: Vec::new(),
        by_path: HashMap::new(),
        sort: SortSpec::default(),
        show_hidden: false,
        stats: DirStats::default(),
        error: None,
    }
}

pub(crate) fn new_pane(id: PaneId, location: impl Into<Location>, view: ViewMode) -> PaneState {
    PaneState {
        id,
        nav: NavigationState::new(location.into().normalized()),
        dir: empty_directory_model(),
        view,
        folder_view: Default::default(),
        cursor: None,
    }
}

fn collect_snapshot_paths<'a>(node: &'a PaneSnapshot, out: &mut Vec<&'a Path>) {
    match node {
        PaneSnapshot::Leaf(leaf) => out.push(leaf.path.as_path()),
        PaneSnapshot::Split { first, second, .. } => {
            collect_snapshot_paths(first, out);
            collect_snapshot_paths(second, out);
        }
    }
}

/// A tab closed during the current session, kept in memory so it can be reopened.
#[derive(Clone, Debug)]
pub struct ClosedTab {
    /// Strip index where the tab lived right before it was closed.
    pub index: usize,
    /// Layout, pane paths, view modes, sort flags and active pane index.
    pub snapshot: TabSnapshot,
}

impl ClosedTab {
    /// Title of the closed tab.
    pub fn title(&self) -> &str {
        &self.snapshot.title
    }

    /// Active pane path of the closed tab, if it has one. The home page has none.
    pub fn active_path(&self) -> Option<&Path> {
        let mut paths = Vec::new();
        collect_snapshot_paths(&self.snapshot.root, &mut paths);
        paths
            .get(self.snapshot.active_pane)
            .or_else(|| paths.first())
            .copied()
            .filter(|path| !path.as_os_str().is_empty())
    }
}

/// Tabs and panes of one window.
#[derive(Clone, Debug)]
pub struct Workspace {
    tabs: Vec<TabState>,
    active_tab: usize,
    next_tab_id: u32,
    next_pane_id: u32,
    closed_tabs: Vec<ClosedTab>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            next_pane_id: 1,
            closed_tabs: Vec::new(),
        }
    }

    /// Builds a workspace from already constructed tabs (used by session restore).
    pub fn from_tabs(tabs: Vec<TabState>, active_tab: usize) -> Self {
        let max_tab = tabs.iter().map(|tab| tab.id.0).max().unwrap_or(0);
        let max_pane = tabs
            .iter()
            .flat_map(|tab| pane_leaves(&tab.root))
            .map(|id| id.0)
            .max()
            .unwrap_or(0);
        let active_tab = if tabs.is_empty() {
            0
        } else {
            active_tab.min(tabs.len() - 1)
        };
        Self {
            tabs,
            active_tab,
            next_tab_id: max_tab.saturating_add(1),
            next_pane_id: max_pane.saturating_add(1),
            closed_tabs: Vec::new(),
        }
    }

    /// Closed tabs kept in memory for this session, most recently closed first.
    pub fn closed_tabs(&self) -> &[ClosedTab] {
        &self.closed_tabs
    }

    /// Whether there is at least one closed tab available to reopen.
    pub fn can_reopen_tab(&self) -> bool {
        !self.closed_tabs.is_empty()
    }

    pub fn tabs(&self) -> &[TabState] {
        &self.tabs
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_index(&self) -> usize {
        self.active_tab
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn tab(&self, index: usize) -> Option<&TabState> {
        self.tabs.get(index)
    }

    pub fn tab_mut(&mut self, index: usize) -> Option<&mut TabState> {
        self.tabs.get_mut(index)
    }

    pub fn active_pane(&self) -> Option<&PaneState> {
        let tab = self.active_tab()?;
        find_pane(&tab.root, tab.active_pane)
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut PaneState> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let active = tab.active_pane;
        find_pane_mut(&mut tab.root, active)
    }

    fn alloc_tab_id(&mut self) -> TabId {
        let id = TabId(self.next_tab_id);
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        id
    }

    fn alloc_pane_id(&mut self) -> PaneId {
        let id = PaneId(self.next_pane_id);
        self.next_pane_id = self.next_pane_id.saturating_add(1);
        id
    }

    /// Opens a single-pane tab at `location` and activates it.
    pub fn open_tab(&mut self, location: impl Into<Location>, view: ViewMode) -> TabId {
        let pane_id = self.alloc_pane_id();
        let tab_id = self.alloc_tab_id();
        let pane = new_pane(pane_id, location, view);
        let tab = TabState {
            id: tab_id,
            title: tab_title(&pane.nav.current),
            root: PaneNode::Leaf(Box::new(pane)),
            active_pane: pane_id,
        };
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        tab_id
    }

    pub fn activate_tab(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active_tab = index;
            true
        } else {
            false
        }
    }

    pub fn activate_tab_id(&mut self, id: TabId) -> bool {
        match self.tabs.iter().position(|tab| tab.id == id) {
            Some(index) => {
                self.active_tab = index;
                true
            }
            None => false,
        }
    }

    /// Activates the next tab, wrapping around. Returns the new index.
    pub fn next_tab(&mut self) -> Option<usize> {
        if self.tabs.is_empty() {
            return None;
        }
        self.active_tab = (self.active_tab + 1) % self.tabs.len();
        Some(self.active_tab)
    }

    /// Activates the previous tab, wrapping around. Returns the new index.
    pub fn prev_tab(&mut self) -> Option<usize> {
        if self.tabs.is_empty() {
            return None;
        }
        self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
        Some(self.active_tab)
    }

    pub fn close_tab(&mut self, index: usize) -> Option<TabState> {
        if index >= self.tabs.len() {
            return None;
        }
        let removed = self.tabs.remove(index);
        self.closed_tabs.insert(
            0,
            ClosedTab {
                index,
                snapshot: tab_snapshot(&removed),
            },
        );
        self.closed_tabs.truncate(MAX_CLOSED_TABS);
        if self.tabs.is_empty() {
            self.active_tab = 0;
        } else if index < self.active_tab {
            self.active_tab -= 1;
        } else if index == self.active_tab {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        }
        Some(removed)
    }

    /// Reopens the most recently closed tab at its former position (clamped to the
    /// current strip length), resolving missing or deferred paths the same way as
    /// session restore. Returns the reopened tab id and any restore issues.
    pub fn reopen_closed_tab(&mut self, home: &Path) -> Option<(TabId, Vec<RestoreIssue>)> {
        let home = normalize_path(home);
        while !self.closed_tabs.is_empty() {
            let closed = self.closed_tabs.remove(0);
            let mut report = Vec::new();
            if let Some(tab) = restore_tab(
                &closed.snapshot,
                closed.index,
                &home,
                &mut report,
                &mut self.next_tab_id,
                &mut self.next_pane_id,
            ) {
                let id = tab.id;
                let target = closed.index.min(self.tabs.len());
                self.tabs.insert(target, tab);
                self.active_tab = target;
                return Some((id, report));
            }
        }
        None
    }

    /// Moves a tab, keeping the active tab active.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if self.active_tab == from {
            self.active_tab = to;
        } else if from < self.active_tab && to >= self.active_tab {
            self.active_tab -= 1;
        } else if from > self.active_tab && to <= self.active_tab {
            self.active_tab += 1;
        }
        true
    }

    /// Splits the active pane in two (up to [`MAX_PANES_PER_TAB`] panes per tab) and
    /// focuses the new pane.
    pub fn split_active(
        &mut self,
        axis: SplitAxis,
        ratio: f32,
        location: impl Into<Location>,
        view: ViewMode,
    ) -> Result<PaneId, WorkspaceError> {
        if self.tabs.is_empty() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if pane_count(&self.tabs[self.active_tab].root) >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::PaneLimit);
        }
        let active = self.tabs[self.active_tab].active_pane;
        let pane_id = self.alloc_pane_id();
        let tab = &mut self.tabs[self.active_tab];
        let new_pane = new_pane(pane_id, location, view);
        let title = tab_title(&new_pane.nav.current);
        if !split_leaf_in_place(&mut tab.root, active, axis, clamp_ratio(ratio), new_pane) {
            return Err(WorkspaceError::PaneNotFound(active));
        }
        tab.active_pane = pane_id;
        tab.title = title;
        Ok(pane_id)
    }

    /// Closes the split containing the focused pane, keeping the focused pane.
    /// Returns the kept pane id.
    pub fn close_split_active(&mut self) -> Option<PaneId> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let active = tab.active_pane;
        if !collapse_parent_split(&mut tab.root, active) {
            return None;
        }
        Some(active)
    }

    /// Closes the focused pane itself, promoting its sibling in place and focusing
    /// the sibling's first leaf. Returns the closed pane id, or `None` if this is the
    /// only pane in the tab.
    pub fn close_active_pane(&mut self) -> Option<PaneId> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let active = tab.active_pane;
        let next_focus = remove_pane_keep_sibling(&mut tab.root, active)?;
        tab.active_pane = next_focus;
        self.refresh_active_title();
        Some(active)
    }

    /// Swaps two panes' positions in the active tab's split tree, preserving both
    /// panes' ids and states. Focuses `a`.
    pub fn swap_panes(&mut self, a: PaneId, b: PaneId) -> bool {
        if a == b {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        let (Some(state_a), Some(state_b)) = (
            find_pane(&tab.root, a).cloned(),
            find_pane(&tab.root, b).cloned(),
        ) else {
            return false;
        };
        swap_leaves(&mut tab.root, a, &state_b, b, &state_a);
        tab.active_pane = a;
        self.refresh_active_title();
        true
    }

    /// Applies a layout preset to the active tab while preserving existing pane states
    /// (and always keeping the active pane intact when shrinking).
    pub fn apply_preset_active(
        &mut self,
        preset: LayoutPreset,
        fallback_path: impl AsRef<Path>,
        fallback_view: ViewMode,
    ) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let tab_index = self.active_tab;
        let active_id = self.tabs[tab_index].active_pane;
        let mut existing = Vec::new();
        collect_pane_states(&self.tabs[tab_index].root, &mut existing);
        if existing.is_empty() {
            return false;
        }
        let active_pos = existing
            .iter()
            .position(|pane| pane.id == active_id)
            .unwrap_or(0);
        let active_location = existing[active_pos].nav.current.clone();
        let active_view = existing[active_pos].normal_view().0;
        let target = preset.pane_count();

        let mut kept = if existing.len() >= target {
            if active_pos < target {
                existing.truncate(target);
                existing
            } else {
                let active_pane = existing.remove(active_pos);
                let mut kept: Vec<PaneState> = existing.into_iter().take(target - 1).collect();
                kept.push(active_pane);
                kept
            }
        } else {
            existing
        };

        let spawn_location = match active_location {
            Location::Folder(path) if path.as_os_str().is_empty() => fallback_path.as_ref().into(),
            location => location,
        };
        let spawn_view = if kept.is_empty() {
            fallback_view
        } else {
            active_view
        };

        while kept.len() < target {
            let pane_id = self.alloc_pane_id();
            kept.push(new_pane(pane_id, spawn_location.clone(), spawn_view));
        }

        let mut iter = kept.into_iter();
        let leaf = |pane: PaneState| Box::new(PaneNode::Leaf(Box::new(pane)));
        let new_root = match preset {
            LayoutPreset::Single => PaneNode::Leaf(Box::new(iter.next().unwrap())),
            LayoutPreset::DualVertical => PaneNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: DEFAULT_SPLIT_RATIO,
                first: leaf(iter.next().unwrap()),
                second: leaf(iter.next().unwrap()),
            },
            LayoutPreset::DualHorizontal => PaneNode::Split {
                axis: SplitAxis::Vertical,
                ratio: DEFAULT_SPLIT_RATIO,
                first: leaf(iter.next().unwrap()),
                second: leaf(iter.next().unwrap()),
            },
            LayoutPreset::ThreePanes => PaneNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: DEFAULT_SPLIT_RATIO,
                first: leaf(iter.next().unwrap()),
                second: Box::new(PaneNode::Split {
                    axis: SplitAxis::Vertical,
                    ratio: DEFAULT_SPLIT_RATIO,
                    first: leaf(iter.next().unwrap()),
                    second: leaf(iter.next().unwrap()),
                }),
            },
            LayoutPreset::QuadGrid => PaneNode::Split {
                axis: SplitAxis::Vertical,
                ratio: DEFAULT_SPLIT_RATIO,
                first: Box::new(PaneNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: DEFAULT_SPLIT_RATIO,
                    first: leaf(iter.next().unwrap()),
                    second: leaf(iter.next().unwrap()),
                }),
                second: Box::new(PaneNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: DEFAULT_SPLIT_RATIO,
                    first: leaf(iter.next().unwrap()),
                    second: leaf(iter.next().unwrap()),
                }),
            },
        };

        let tab = &mut self.tabs[tab_index];
        tab.root = new_root;
        if !contains_pane(&tab.root, tab.active_pane)
            && let Some(first) = pane_leaves(&tab.root).first().copied()
        {
            tab.active_pane = first;
        }
        self.refresh_active_title();
        true
    }

    /// Replaces the active tab's layout with a saved layout tree.
    pub fn apply_saved_layout_active(
        &mut self,
        layout: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
    ) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let Some(sanitized) = layout.sanitized() else {
            return false;
        };
        let root = self.build_node_from_saved(&sanitized, fallback_dir, view);
        let Some(first_pane) = pane_leaves(&root).first().copied() else {
            return false;
        };
        let tab = &mut self.tabs[self.active_tab];
        tab.root = root;
        tab.active_pane = first_pane;
        self.refresh_active_title();
        true
    }

    /// Opens a saved layout tree in a brand-new tab and activates it.
    pub fn open_saved_layout_tab(
        &mut self,
        layout: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
    ) -> Option<TabId> {
        let sanitized = layout.sanitized()?;
        let root = self.build_node_from_saved(&sanitized, fallback_dir, view);
        let first_pane = pane_leaves(&root).first().copied()?;
        let title = find_pane(&root, first_pane)
            .map(|pane| tab_title(&pane.nav.current))
            .unwrap_or_default();
        let tab_id = self.alloc_tab_id();
        self.tabs.push(TabState {
            id: tab_id,
            title,
            root,
            active_pane: first_pane,
        });
        self.active_tab = self.tabs.len() - 1;
        Some(tab_id)
    }

    fn build_node_from_saved(
        &mut self,
        node: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
    ) -> PaneNode {
        match node {
            SavedLayoutNode::Leaf { path } => {
                let normalized = normalize_path(path);
                let resolved = if normalized.is_dir() {
                    normalized
                } else {
                    nearest_existing_dir(&normalized)
                        .unwrap_or_else(|| normalize_path(fallback_dir))
                };
                let pane_id = self.alloc_pane_id();
                PaneNode::Leaf(Box::new(new_pane(pane_id, resolved, view)))
            }
            SavedLayoutNode::Home => {
                let pane_id = self.alloc_pane_id();
                PaneNode::Leaf(Box::new(new_pane(pane_id, Location::Home, view)))
            }
            SavedLayoutNode::Split {
                axis,
                ratio,
                first,
                second,
            } => PaneNode::Split {
                axis: *axis,
                ratio: clamp_ratio(*ratio),
                first: Box::new(self.build_node_from_saved(first, fallback_dir, view)),
                second: Box::new(self.build_node_from_saved(second, fallback_dir, view)),
            },
        }
    }

    /// Focuses the pane at `index` in depth-first visual order (0-based).
    pub fn focus_pane_index(&mut self, index: usize) -> Option<PaneId> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let leaves = pane_leaves(&tab.root);
        let target = *leaves.get(index)?;
        tab.active_pane = target;
        self.refresh_active_title();
        Some(target)
    }

    pub fn focus_next_pane(&mut self) -> Option<PaneId> {
        self.focus_pane(1)
    }

    pub fn focus_prev_pane(&mut self) -> Option<PaneId> {
        self.focus_pane(-1)
    }

    fn focus_pane(&mut self, step: isize) -> Option<PaneId> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let leaves = pane_leaves(&tab.root);
        if leaves.is_empty() {
            return None;
        }
        let current = leaves
            .iter()
            .position(|id| *id == tab.active_pane)
            .unwrap_or(0);
        let len = leaves.len() as isize;
        let next = (current as isize + step).rem_euclid(len) as usize;
        tab.active_pane = leaves[next];
        Some(tab.active_pane)
    }

    /// Flips horizontal/vertical for the split containing the active pane.
    pub fn toggle_orientation_active(&mut self) -> Option<SplitAxis> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let active = tab.active_pane;
        toggle_parent_split_axis(&mut tab.root, active)
    }

    pub fn split_ratio(&self) -> Option<f32> {
        match &self.active_tab()?.root {
            PaneNode::Split { ratio, .. } => Some(*ratio),
            PaneNode::Leaf(_) => None,
        }
    }

    /// Sets the split ratio on the active tab, clamped. Returns the stored ratio.
    pub fn set_split_ratio(&mut self, ratio: f32) -> Option<f32> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        match &mut tab.root {
            PaneNode::Split { ratio: current, .. } => {
                *current = clamp_ratio(ratio);
                Some(*current)
            }
            PaneNode::Leaf(_) => None,
        }
    }

    /// Changes the active pane location (the caller owns the history) and refreshes the
    /// tab title. Returns the previous location.
    ///
    /// The directory model is superseded: entries and their path index are cleared, the
    /// state goes back to `Loading` and `generation` tags the new listing, so a stale
    /// batch from the old location is dropped by the UI.
    pub fn navigate_active_pane(
        &mut self,
        location: impl Into<Location>,
        generation: Generation,
    ) -> Option<Location> {
        let active = self.tabs.get(self.active_tab)?.active_pane;
        let tab = self.tabs.get_mut(self.active_tab)?;
        let location = location.into().normalized();
        let (previous, title) = {
            let pane = find_pane_mut(&mut tab.root, active)?;
            let previous = std::mem::replace(&mut pane.nav.current, location);
            pane.dir.entries.clear();
            pane.dir.by_path.clear();
            pane.dir.stats = DirStats::default();
            pane.dir.error = None;
            pane.dir.state = ListingState::Loading;
            pane.dir.generation = generation;
            let title = tab_title(&pane.nav.current);
            (previous, title)
        };
        tab.title = title;
        Some(previous)
    }

    /// Recomputes the active tab title from its active pane.
    pub fn refresh_active_title(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let active = tab.active_pane;
            if let Some(pane) = find_pane(&tab.root, active) {
                tab.title = tab_title(&pane.nav.current);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SortSpec;

    fn temp_home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn open_tab_creates_and_activates() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        let first = workspace.open_tab(home.path(), ViewMode::Details);
        let second = workspace.open_tab(home.path(), ViewMode::Grid);
        assert_ne!(first, second);
        assert_eq!(workspace.tab_count(), 2);
        assert_eq!(workspace.active_index(), 1);
        assert_eq!(workspace.active_tab().unwrap().id, second);
    }

    #[test]
    fn split_creates_up_to_four_panes_and_enforces_limit() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let first = workspace.active_tab().unwrap().active_pane;

        let second = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(workspace.active_tab().unwrap().active_pane, second);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 2);

        let third = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Grid)
            .unwrap();
        assert_eq!(workspace.active_tab().unwrap().active_pane, third);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 3);

        let fourth = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::Details)
            .unwrap();
        assert_eq!(workspace.active_tab().unwrap().active_pane, fourth);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 4);

        assert_eq!(
            workspace.split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Grid),
            Err(WorkspaceError::PaneLimit)
        );
    }

    #[test]
    fn close_split_keeps_the_focused_pane() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let first = workspace.active_tab().unwrap().active_pane;
        let second = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();

        // Focus the first pane, then close the split: the first pane must survive.
        assert_eq!(workspace.focus_prev_pane(), Some(first));
        assert_eq!(workspace.close_split_active(), Some(first));
        match &workspace.active_tab().unwrap().root {
            PaneNode::Leaf(pane) => assert_eq!(pane.id, first),
            PaneNode::Split { .. } => panic!("split should be collapsed"),
        }

        // Split again and close while the new pane is focused.
        let third = workspace
            .split_active(SplitAxis::Horizontal, 0.3, home.path(), ViewMode::Grid)
            .unwrap();
        assert_ne!(third, second);
        assert_eq!(workspace.close_split_active(), Some(third));
        match &workspace.active_tab().unwrap().root {
            PaneNode::Leaf(pane) => assert_eq!(pane.id, third),
            PaneNode::Split { .. } => panic!("split should be collapsed"),
        }
    }

    #[test]
    fn focus_cycles_between_two_panes() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let first = workspace.active_tab().unwrap().active_pane;
        let second = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();

        assert_eq!(workspace.focus_next_pane(), Some(first));
        assert_eq!(workspace.focus_next_pane(), Some(second));
        assert_eq!(workspace.focus_prev_pane(), Some(first));
    }

    #[test]
    fn orientation_toggles() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        assert_eq!(workspace.toggle_orientation_active(), None);
        workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();
        assert_eq!(
            workspace.toggle_orientation_active(),
            Some(SplitAxis::Horizontal)
        );
        assert_eq!(
            workspace.toggle_orientation_active(),
            Some(SplitAxis::Vertical)
        );
    }

    #[test]
    fn ratio_is_clamped() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace
            .split_active(SplitAxis::Vertical, 5.0, home.path(), ViewMode::List)
            .unwrap();
        assert_eq!(workspace.split_ratio(), Some(MAX_SPLIT_RATIO));
        assert_eq!(workspace.set_split_ratio(0.0), Some(MIN_SPLIT_RATIO));
        assert_eq!(
            workspace.set_split_ratio(f32::NAN),
            Some(DEFAULT_SPLIT_RATIO)
        );
        assert_eq!(workspace.set_split_ratio(0.42), Some(0.42));
    }

    #[test]
    fn tab_cycle_wraps_around() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        assert!(workspace.activate_tab(0));
        assert_eq!(workspace.next_tab(), Some(1));
        assert_eq!(workspace.next_tab(), Some(2));
        assert_eq!(workspace.next_tab(), Some(0));
        assert_eq!(workspace.prev_tab(), Some(2));
        assert!(!workspace.activate_tab(9));
    }

    #[test]
    fn close_tab_adjusts_active_index() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        assert_eq!(workspace.active_index(), 2);

        let closed = workspace.close_tab(2).unwrap();
        assert_eq!(closed.id, TabId(3));
        assert_eq!(workspace.active_index(), 1);

        workspace.activate_tab(1);
        workspace.close_tab(0);
        assert_eq!(workspace.active_index(), 0);
    }

    #[test]
    fn move_tab_keeps_active_tab_active() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        let a = workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace.activate_tab(0);

        assert!(workspace.move_tab(0, 2));
        assert_eq!(workspace.active_index(), 2);
        assert_eq!(workspace.tabs()[2].id, a);
        assert!(!workspace.move_tab(0, 9));
    }

    #[test]
    fn tab_title_follows_the_active_pane() {
        let home = temp_home();
        let docs = home.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let mut workspace = Workspace::new();
        workspace.open_tab(&docs, ViewMode::Details);
        assert_eq!(workspace.active_tab().unwrap().title, "docs");

        workspace.navigate_active_pane(home.path(), Generation(7));
        assert_eq!(
            workspace.active_tab().unwrap().title,
            home.path().file_name().unwrap().to_string_lossy()
        );
    }

    #[test]
    fn navigate_active_pane_supersedes_the_listing() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        {
            let pane = workspace.active_pane_mut().unwrap();
            pane.dir.generation = Generation(1);
            pane.dir.state = ListingState::Complete;
            pane.dir.by_path.insert(home.path().join("stale"), 0);
        }

        workspace.navigate_active_pane(home.path(), Generation(9));
        let pane = workspace.active_pane().unwrap();
        assert_eq!(pane.dir.generation, Generation(9));
        assert_eq!(pane.dir.state, ListingState::Loading);
        assert!(pane.dir.entries.is_empty());
        assert!(pane.dir.by_path.is_empty());
    }

    #[test]
    fn active_pane_exposes_directory_state() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        {
            let pane = workspace.active_pane_mut().unwrap();
            pane.dir.sort = SortSpec {
                reverse: true,
                ..SortSpec::default()
            };
            pane.dir.show_hidden = true;
        }
        let pane = workspace.active_pane().unwrap();
        assert!(pane.dir.sort.reverse);
        assert!(pane.dir.show_hidden);
        assert_eq!(pane.nav.current, home.path().to_path_buf());
    }

    #[test]
    fn from_tabs_clamps_the_active_tab_and_continues_id_allocation() {
        let home = temp_home();
        let pane = new_pane(PaneId(7), home.path().to_path_buf(), ViewMode::Details);
        let tab = TabState {
            id: TabId(3),
            title: "restored".to_owned(),
            root: PaneNode::Leaf(Box::new(pane)),
            active_pane: PaneId(7),
        };

        let mut workspace = Workspace::from_tabs(vec![tab], 9);
        // A stale active index from the file is clamped instead of panicking.
        assert_eq!(workspace.active_index(), 0);

        // Restored ids are never handed out again.
        let tab_id = workspace.open_tab(home.path(), ViewMode::Details);
        assert!(
            tab_id.0 > 3,
            "tab id {tab_id:?} must not reuse a restored id"
        );
        let pane_id = workspace.active_tab().unwrap().active_pane;
        assert!(
            pane_id.0 > 7,
            "pane id {pane_id:?} must not reuse a restored id"
        );
    }

    #[test]
    fn pane_count_and_leaves_agree() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::List)
            .unwrap();
        let root = &workspace.tabs()[0].root;
        assert_eq!(pane_count(root), 2);
        assert_eq!(pane_leaves(root).len(), 2);
    }

    #[test]
    fn split_and_close_in_three_and_four_pane_trees() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let p1 = workspace.active_tab().unwrap().active_pane;
        let p2 = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::List)
            .unwrap();
        let p3 = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::Grid)
            .unwrap();
        let p4 = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Details)
            .unwrap();

        assert_eq!(
            pane_leaves(&workspace.active_tab().unwrap().root),
            vec![p1, p2, p3, p4]
        );
        assert_eq!(workspace.focus_pane_index(0), Some(p1));
        assert_eq!(workspace.focus_pane_index(2), Some(p3));
        assert_eq!(workspace.focus_pane_index(3), Some(p4));
        assert_eq!(workspace.focus_pane_index(4), None);

        // Toggle orientation flips only p3/p4's parent split.
        assert_eq!(
            workspace.toggle_orientation_active(),
            Some(SplitAxis::Vertical)
        );
        // Closing split while p4 is active collapses p3/p4 to p4, leaving 3 panes.
        assert_eq!(workspace.close_split_active(), Some(p4));
        assert_eq!(
            pane_leaves(&workspace.active_tab().unwrap().root),
            vec![p1, p2, p4]
        );
    }

    #[test]
    fn presets_grow_and_shrink_preserving_active_pane() {
        let home = temp_home();
        let special = home.path().join("special");
        std::fs::create_dir_all(&special).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);

        for preset in LayoutPreset::ALL {
            assert!(workspace.apply_preset_active(preset, home.path(), ViewMode::Details));
            let root = &workspace.active_tab().unwrap().root;
            assert_eq!(pane_count(root), preset.pane_count());
            assert_eq!(LayoutPreset::detect(root), Some(preset));
        }

        // In QuadGrid, customize pane 3 (index 2) and keep it focused while shrinking.
        let p3 = workspace.focus_pane_index(2).unwrap();
        workspace.navigate_active_pane(&special, Generation(3));
        workspace.active_pane_mut().unwrap().view = ViewMode::Grid;

        assert!(workspace.apply_preset_active(
            LayoutPreset::DualVertical,
            home.path(),
            ViewMode::Details
        ));
        assert_eq!(workspace.active_tab().unwrap().active_pane, p3);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 2);
        assert_eq!(workspace.active_pane().unwrap().nav.current, special);
        assert_eq!(workspace.active_pane().unwrap().view, ViewMode::Grid);

        assert!(workspace.apply_preset_active(
            LayoutPreset::Single,
            home.path(),
            ViewMode::Details
        ));
        assert_eq!(workspace.active_tab().unwrap().active_pane, p3);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 1);
        assert_eq!(workspace.active_pane().unwrap().nav.current, special);
        assert_eq!(workspace.active_pane().unwrap().view, ViewMode::Grid);
    }

    #[test]
    fn saved_layout_applies_to_current_or_new_tab() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();

        let layout = SavedLayoutNode::Split {
            axis: SplitAxis::Horizontal,
            ratio: 0.4,
            first: Box::new(SavedLayoutNode::Leaf { path: a.clone() }),
            second: Box::new(SavedLayoutNode::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.6,
                first: Box::new(SavedLayoutNode::Leaf { path: b.clone() }),
                second: Box::new(SavedLayoutNode::Leaf { path: c.clone() }),
            }),
        };

        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        assert!(workspace.apply_saved_layout_active(&layout, home.path(), ViewMode::List));
        assert_eq!(workspace.tab_count(), 1);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 3);
        assert_eq!(
            LayoutPreset::detect(&workspace.active_tab().unwrap().root),
            Some(LayoutPreset::ThreePanes)
        );
        assert_eq!(workspace.active_pane().unwrap().nav.current, a);

        let new_tab = workspace
            .open_saved_layout_tab(&layout, home.path(), ViewMode::Grid)
            .unwrap();
        assert_eq!(workspace.tab_count(), 2);
        assert_eq!(workspace.active_tab().unwrap().id, new_tab);
        assert_eq!(pane_count(&workspace.active_tab().unwrap().root), 3);
    }

    #[test]
    fn swap_panes_and_close_active_pane_preserve_siblings() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(&a, ViewMode::Details);
        workspace.apply_preset_active(LayoutPreset::ThreePanes, home.path(), ViewMode::Details);
        let leaves = pane_leaves(&workspace.active_tab().unwrap().root);
        let (p1, p2, p3) = (leaves[0], leaves[1], leaves[2]);
        workspace.focus_pane_index(1);
        workspace.navigate_active_pane(&b, Generation(1));
        workspace.focus_pane_index(2);
        workspace.navigate_active_pane(&c, Generation(2));

        assert!(workspace.swap_panes(p1, p3));
        assert_eq!(
            pane_leaves(&workspace.active_tab().unwrap().root),
            vec![p3, p2, p1]
        );
        assert_eq!(workspace.active_tab().unwrap().active_pane, p1);
        assert_eq!(workspace.active_pane().unwrap().nav.current, a);

        // Closing p1 promotes its sibling p2, leaving [p3, p2].
        assert_eq!(workspace.close_active_pane(), Some(p1));
        assert_eq!(
            pane_leaves(&workspace.active_tab().unwrap().root),
            vec![p3, p2]
        );
        assert_eq!(workspace.active_tab().unwrap().active_pane, p2);
    }

    #[test]
    fn a_closed_home_page_reopens_as_the_home_page() {
        let home = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::List);
        workspace.open_tab(Location::Home, ViewMode::List);
        workspace.close_tab(1);
        assert_eq!(workspace.closed_tabs()[0].active_path(), None);
        let (_, issues) = workspace.reopen_closed_tab(home.path()).unwrap();
        assert!(issues.is_empty());
        assert_eq!(workspace.active_pane().unwrap().nav.current, Location::Home);
    }

    #[test]
    fn reopen_closed_tab_restores_position_layout_and_views() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        let d = home.path().join("d");
        for dir in [&a, &b, &c, &d] {
            std::fs::create_dir_all(dir).unwrap();
        }

        let mut workspace = Workspace::new();
        workspace.open_tab(&a, ViewMode::Details);
        workspace.open_tab(&b, ViewMode::Grid);
        workspace
            .split_active(SplitAxis::Horizontal, 0.35, &c, ViewMode::List)
            .unwrap();
        workspace.open_tab(&d, ViewMode::Columns);

        assert!(!workspace.can_reopen_tab());
        assert!(workspace.reopen_closed_tab(home.path()).is_none());

        // Close middle tab (index 1, split b | c with ratio 0.35).
        workspace.close_tab(1);
        assert_eq!(workspace.tab_count(), 2);
        assert!(workspace.can_reopen_tab());
        assert_eq!(workspace.closed_tabs().len(), 1);
        assert_eq!(workspace.closed_tabs()[0].title(), "c");
        assert_eq!(workspace.closed_tabs()[0].active_path(), Some(c.as_path()));

        // Reopen puts it back at index 1 with its split, ratio, paths and views intact.
        let (reopened_id, issues) = workspace.reopen_closed_tab(home.path()).unwrap();
        assert!(issues.is_empty());
        assert_eq!(workspace.tab_count(), 3);
        assert_eq!(workspace.active_index(), 1);
        assert_eq!(workspace.tabs()[1].id, reopened_id);
        match &workspace.tabs()[1].root {
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                assert_eq!(*axis, SplitAxis::Horizontal);
                assert!((*ratio - 0.35).abs() < 1e-4);
                match (first.as_ref(), second.as_ref()) {
                    (PaneNode::Leaf(left), PaneNode::Leaf(right)) => {
                        assert_eq!(left.nav.current, b);
                        assert_eq!(left.view, ViewMode::Grid);
                        assert_eq!(right.nav.current, c);
                        assert_eq!(right.view, ViewMode::List);
                    }
                    _ => panic!("expected two leaf panes"),
                }
            }
            PaneNode::Leaf(_) => panic!("expected split layout"),
        }
        assert!(!workspace.can_reopen_tab());
    }

    #[test]
    fn reopen_closed_tabs_is_lifo_and_bounded() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        for i in 0..(MAX_CLOSED_TABS + 5) {
            let dir = home.path().join(format!("dir-{i}"));
            std::fs::create_dir_all(&dir).unwrap();
            workspace.open_tab(&dir, ViewMode::Details);
        }

        // Close every tab from the front, mimicking close_other_tabs.
        for _ in 0..(MAX_CLOSED_TABS + 5) {
            workspace.close_tab(0);
        }

        assert_eq!(workspace.closed_tabs().len(), MAX_CLOSED_TABS);
        // Most recently closed first.
        let newest = format!("dir-{}", MAX_CLOSED_TABS + 4);
        assert_eq!(workspace.closed_tabs()[0].title(), newest);
        // Oldest retained is index 5 (0..5 were dropped).
        assert_eq!(
            workspace.closed_tabs()[MAX_CLOSED_TABS - 1].title(),
            "dir-5"
        );

        let (_, _) = workspace.reopen_closed_tab(home.path()).unwrap();
        assert_eq!(workspace.active_tab().unwrap().title, newest);
        assert_eq!(workspace.closed_tabs().len(), MAX_CLOSED_TABS - 1);
    }

    #[test]
    fn reopen_closed_tab_falls_back_when_folder_is_missing() {
        let home = temp_home();
        let parent = home.path().join("parent");
        let gone = parent.join("gone");
        std::fs::create_dir_all(&gone).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(&gone, ViewMode::Grid);
        workspace.close_tab(0);

        std::fs::remove_dir_all(&gone).unwrap();
        let (_, issues) = workspace.reopen_closed_tab(home.path()).unwrap();
        assert_eq!(workspace.active_pane().unwrap().nav.current, parent);
        assert_eq!(workspace.active_pane().unwrap().view, ViewMode::Grid);
        assert!(issues.iter().any(|issue| matches!(
            issue,
            RestoreIssue::MissingPath { original, replacement, .. }
            if original == &gone && replacement == &parent
        )));
    }
}
