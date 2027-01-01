//! Live tab/pane workspace: a recursive multi-pane split tree (up to
//! [`MAX_PANES_PER_TAB`] split panels per window) where each panel holds its own
//! independent tab strip.
//!
//! The workspace owns the layout only. Directory contents live in `PaneState.dir` and are
//! filled by the listing layer; this module never reads a directory.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::SavedLayoutNode;
use crate::ids::{Generation, GroupId, PaneId, TabId};
use crate::model::{
    DirStats, DirectoryModel, ListingState, NavigationState, PaneGroup, PaneNode, PaneState,
    SortSpec, SplitAxis, TabLeafSnapshot, TabState, ViewMode,
};
use crate::nav::{Location, nearest_existing_dir, normalize_path};

use super::restore::{RestoreIssue, restore_tab_leaf};
use super::snapshot::tab_leaf_snapshot;

/// Maximum number of split panels a single window can hold.
pub const MAX_PANES_PER_TAB: usize = 4;
/// Maximum number of closed tabs kept in memory for reopening during a session.
pub const MAX_CLOSED_TABS: usize = 20;
pub const MIN_SPLIT_RATIO: f32 = 0.1;
pub const MAX_SPLIT_RATIO: f32 = 0.9;
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;

/// Side of a panel (or outer workspace edge) where a dragged tab can dock to create a split.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DockSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockSide {
    pub const fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Top | Self::Bottom => SplitAxis::Vertical,
        }
    }

    pub const fn places_first(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

/// Built-in multi-pane layout presets for a window.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    /// One full-size panel.
    Single,
    /// Two panels side by side (vertical divider).
    DualVertical,
    /// Two panels stacked (horizontal divider).
    DualHorizontal,
    /// Three panels: one large left panel and two stacked on the right.
    ThreePanes,
    /// Four panels arranged in a 2×2 grid.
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

    /// Number of leaf panels in this preset.
    pub const fn pane_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::DualVertical | Self::DualHorizontal => 2,
            Self::ThreePanes => 3,
            Self::QuadGrid => 4,
        }
    }

    /// Detect which preset matches a live panel tree's structure, if any.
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
    #[error("a window can hold at most {MAX_PANES_PER_TAB} panes")]
    PaneLimit,
    #[error("pane {0:?} is not part of the workspace")]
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

/// Group ids in depth-first (visual) order.
pub fn group_leaves(node: &PaneNode) -> Vec<GroupId> {
    let mut leaves = Vec::new();
    collect_group_leaves(node, &mut leaves);
    leaves
}

fn collect_group_leaves(node: &PaneNode, out: &mut Vec<GroupId>) {
    match node {
        PaneNode::Leaf(group) => out.push(group.id),
        PaneNode::Split { first, second, .. } => {
            collect_group_leaves(first, out);
            collect_group_leaves(second, out);
        }
    }
}

/// Visible active pane ids (one per leaf panel) in depth-first (visual) order.
pub fn pane_leaves(node: &PaneNode) -> Vec<PaneId> {
    let mut leaves = Vec::new();
    collect_active_pane_leaves(node, &mut leaves);
    leaves
}

fn collect_active_pane_leaves(node: &PaneNode, out: &mut Vec<PaneId>) {
    match node {
        PaneNode::Leaf(group) => {
            if let Some(id) = group.active_pane_id() {
                out.push(id);
            }
        }
        PaneNode::Split { first, second, .. } => {
            collect_active_pane_leaves(first, out);
            collect_active_pane_leaves(second, out);
        }
    }
}

fn collect_groups<'a>(node: &'a PaneNode, out: &mut Vec<&'a PaneGroup>) {
    match node {
        PaneNode::Leaf(group) => out.push(group.as_ref()),
        PaneNode::Split { first, second, .. } => {
            collect_groups(first, out);
            collect_groups(second, out);
        }
    }
}

fn collect_groups_owned(node: PaneNode, out: &mut Vec<PaneGroup>) {
    match node {
        PaneNode::Leaf(group) => out.push(*group),
        PaneNode::Split { first, second, .. } => {
            collect_groups_owned(*first, out);
            collect_groups_owned(*second, out);
        }
    }
}

fn collect_all_pane_ids(node: &PaneNode, out: &mut Vec<PaneId>) {
    match node {
        PaneNode::Leaf(group) => {
            for tab in &group.tabs {
                out.push(tab.pane.id);
            }
        }
        PaneNode::Split { first, second, .. } => {
            collect_all_pane_ids(first, out);
            collect_all_pane_ids(second, out);
        }
    }
}

/// Number of leaf panels in a split tree.
pub fn pane_count(node: &PaneNode) -> usize {
    match node {
        PaneNode::Leaf(_) => 1,
        PaneNode::Split { first, second, .. } => pane_count(first) + pane_count(second),
    }
}

pub(crate) fn contains_group(node: &PaneNode, id: GroupId) -> bool {
    match node {
        PaneNode::Leaf(group) => group.id == id,
        PaneNode::Split { first, second, .. } => {
            contains_group(first, id) || contains_group(second, id)
        }
    }
}

pub(crate) fn find_group(node: &PaneNode, id: GroupId) -> Option<&PaneGroup> {
    match node {
        PaneNode::Leaf(group) => (group.id == id).then_some(group.as_ref()),
        PaneNode::Split { first, second, .. } => {
            find_group(first, id).or_else(|| find_group(second, id))
        }
    }
}

pub(crate) fn find_group_mut(node: &mut PaneNode, id: GroupId) -> Option<&mut PaneGroup> {
    match node {
        PaneNode::Leaf(group) => (group.id == id).then_some(group.as_mut()),
        PaneNode::Split { first, second, .. } => {
            if let Some(group) = find_group_mut(first, id) {
                Some(group)
            } else {
                find_group_mut(second, id)
            }
        }
    }
}

pub(crate) fn find_pane(node: &PaneNode, id: PaneId) -> Option<&PaneState> {
    match node {
        PaneNode::Leaf(group) => group
            .tabs
            .iter()
            .find(|tab| tab.pane.id == id)
            .map(|tab| &tab.pane),
        PaneNode::Split { first, second, .. } => {
            find_pane(first, id).or_else(|| find_pane(second, id))
        }
    }
}

pub(crate) fn find_pane_mut(node: &mut PaneNode, id: PaneId) -> Option<&mut PaneState> {
    match node {
        PaneNode::Leaf(group) => group
            .tabs
            .iter_mut()
            .find(|tab| tab.pane.id == id)
            .map(|tab| &mut tab.pane),
        PaneNode::Split { first, second, .. } => {
            if let Some(pane) = find_pane_mut(first, id) {
                Some(pane)
            } else {
                find_pane_mut(second, id)
            }
        }
    }
}

pub(crate) fn find_tab(node: &PaneNode, id: TabId) -> Option<(GroupId, usize, &TabState)> {
    match node {
        PaneNode::Leaf(group) => group
            .tabs
            .iter()
            .enumerate()
            .find(|(_, tab)| tab.id == id)
            .map(|(index, tab)| (group.id, index, tab)),
        PaneNode::Split { first, second, .. } => {
            find_tab(first, id).or_else(|| find_tab(second, id))
        }
    }
}

pub(crate) fn find_group_for_pane(node: &PaneNode, id: PaneId) -> Option<(GroupId, usize)> {
    match node {
        PaneNode::Leaf(group) => group
            .tabs
            .iter()
            .position(|tab| tab.pane.id == id)
            .map(|index| (group.id, index)),
        PaneNode::Split { first, second, .. } => {
            find_group_for_pane(first, id).or_else(|| find_group_for_pane(second, id))
        }
    }
}

fn split_group_on_side(
    node: &mut PaneNode,
    target: GroupId,
    side: DockSide,
    ratio: f32,
    new_group: PaneGroup,
) -> bool {
    match node {
        PaneNode::Leaf(group) if group.id == target => {
            let old = PaneNode::Leaf(Box::new(group.as_ref().clone()));
            let incoming = PaneNode::Leaf(Box::new(new_group));
            let (first, second) = if side.places_first() {
                (incoming, old)
            } else {
                (old, incoming)
            };
            *node = PaneNode::Split {
                axis: side.axis(),
                ratio,
                first: Box::new(first),
                second: Box::new(second),
            };
            true
        }
        PaneNode::Leaf(_) => false,
        PaneNode::Split { first, second, .. } => {
            if contains_group(first, target) {
                split_group_on_side(first, target, side, ratio, new_group)
            } else if contains_group(second, target) {
                split_group_on_side(second, target, side, ratio, new_group)
            } else {
                false
            }
        }
    }
}

fn split_group_in_place(
    node: &mut PaneNode,
    target: GroupId,
    axis: SplitAxis,
    ratio: f32,
    new_group: PaneGroup,
) -> bool {
    let side = match axis {
        SplitAxis::Horizontal => DockSide::Right,
        SplitAxis::Vertical => DockSide::Bottom,
    };
    split_group_on_side(node, target, side, ratio, new_group)
}

fn collapse_parent_split(node: &mut PaneNode, target: GroupId) -> bool {
    match node {
        PaneNode::Leaf(_) => false,
        PaneNode::Split { first, second, .. } => {
            if matches!(first.as_ref(), PaneNode::Leaf(group) if group.id == target) {
                *node = first.as_ref().clone();
                true
            } else if matches!(second.as_ref(), PaneNode::Leaf(group) if group.id == target) {
                *node = second.as_ref().clone();
                true
            } else if contains_group(first, target) {
                collapse_parent_split(first, target)
            } else if contains_group(second, target) {
                collapse_parent_split(second, target)
            } else {
                false
            }
        }
    }
}

fn remove_group_keep_sibling(node: &mut PaneNode, target: GroupId) -> Option<(PaneGroup, GroupId)> {
    match node {
        PaneNode::Leaf(_) => None,
        PaneNode::Split { first, second, .. } => {
            if matches!(first.as_ref(), PaneNode::Leaf(group) if group.id == target) {
                let removed = match first.as_ref() {
                    PaneNode::Leaf(group) => group.as_ref().clone(),
                    PaneNode::Split { .. } => unreachable!(),
                };
                let sibling = second.as_ref().clone();
                let focus = group_leaves(&sibling).first().copied()?;
                *node = sibling;
                Some((removed, focus))
            } else if matches!(second.as_ref(), PaneNode::Leaf(group) if group.id == target) {
                let removed = match second.as_ref() {
                    PaneNode::Leaf(group) => group.as_ref().clone(),
                    PaneNode::Split { .. } => unreachable!(),
                };
                let sibling = first.as_ref().clone();
                let focus = group_leaves(&sibling).first().copied()?;
                *node = sibling;
                Some((removed, focus))
            } else if contains_group(first, target) {
                remove_group_keep_sibling(first, target)
            } else if contains_group(second, target) {
                remove_group_keep_sibling(second, target)
            } else {
                None
            }
        }
    }
}

fn swap_group_leaves(
    node: &mut PaneNode,
    id_a: GroupId,
    replacement_for_a: &PaneGroup,
    id_b: GroupId,
    replacement_for_b: &PaneGroup,
) {
    match node {
        PaneNode::Leaf(group) => {
            if group.id == id_a {
                **group = replacement_for_a.clone();
            } else if group.id == id_b {
                **group = replacement_for_b.clone();
            }
        }
        PaneNode::Split { first, second, .. } => {
            swap_group_leaves(first, id_a, replacement_for_a, id_b, replacement_for_b);
            swap_group_leaves(second, id_a, replacement_for_a, id_b, replacement_for_b);
        }
    }
}

fn toggle_parent_split_axis(node: &mut PaneNode, target: GroupId) -> Option<SplitAxis> {
    match node {
        PaneNode::Leaf(_) => None,
        PaneNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let direct_child = matches!(first.as_ref(), PaneNode::Leaf(group) if group.id == target)
                || matches!(second.as_ref(), PaneNode::Leaf(group) if group.id == target);
            if direct_child {
                *axis = match *axis {
                    SplitAxis::Horizontal => SplitAxis::Vertical,
                    SplitAxis::Vertical => SplitAxis::Horizontal,
                };
                Some(*axis)
            } else if contains_group(first, target) {
                toggle_parent_split_axis(first, target)
            } else if contains_group(second, target) {
                toggle_parent_split_axis(second, target)
            } else {
                None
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
    match location {
        Location::Home => String::new(),
        Location::Folder(path) => tab_title_for_path(path),
        Location::Archive { archive, inner } if inner.as_os_str().is_empty() => {
            tab_title_for_path(archive)
        }
        Location::Archive { inner, .. } => tab_title_for_path(inner),
        Location::Secret { root, inner } if inner.as_os_str().is_empty() => {
            tab_title_for_path(root)
        }
        Location::Secret { inner, .. } => tab_title_for_path(inner),
    }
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

/// A tab closed during the current session, kept in memory so it can be reopened.
#[derive(Clone, Debug)]
pub struct ClosedTab {
    /// Group where the tab lived right before it was closed.
    pub group: GroupId,
    /// Strip index where the tab lived right before it was closed.
    pub index: usize,
    /// Pane path, view mode, sort flags and hidden flag.
    pub snapshot: TabLeafSnapshot,
}

impl ClosedTab {
    /// Title of the closed tab.
    pub fn title(&self) -> &str {
        &self.snapshot.title
    }

    /// Path of the closed tab, if it has one. The home page has none.
    pub fn active_path(&self) -> Option<&Path> {
        (!self.snapshot.pane.home && !self.snapshot.pane.path.as_os_str().is_empty())
            .then_some(self.snapshot.pane.path.as_path())
    }
}

/// Split panels and per-panel tabs of one window.
#[derive(Clone, Debug)]
pub struct Workspace {
    root: Option<PaneNode>,
    active_group: GroupId,
    next_group_id: u32,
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
            root: None,
            active_group: GroupId(0),
            next_group_id: 1,
            next_tab_id: 1,
            next_pane_id: 1,
            closed_tabs: Vec::new(),
        }
    }

    /// Builds a workspace from a split tree of already constructed pane groups
    /// (used by session restore).
    pub fn from_root(mut root: PaneNode, active_group: GroupId) -> Self {
        let mut max_group = 0u32;
        let mut max_tab = 0u32;
        let mut max_pane = 0u32;
        fn scan(node: &mut PaneNode, max_group: &mut u32, max_tab: &mut u32, max_pane: &mut u32) {
            match node {
                PaneNode::Leaf(group) => {
                    *max_group = (*max_group).max(group.id.0);
                    if !group.tabs.is_empty() {
                        group.active_tab = group.active_tab.min(group.tabs.len() - 1);
                    } else {
                        group.active_tab = 0;
                    }
                    for tab in &group.tabs {
                        *max_tab = (*max_tab).max(tab.id.0);
                        *max_pane = (*max_pane).max(tab.pane.id.0);
                    }
                }
                PaneNode::Split { first, second, .. } => {
                    scan(first, max_group, max_tab, max_pane);
                    scan(second, max_group, max_tab, max_pane);
                }
            }
        }
        scan(&mut root, &mut max_group, &mut max_tab, &mut max_pane);
        let active_group = if contains_group(&root, active_group) {
            active_group
        } else {
            group_leaves(&root).first().copied().unwrap_or(GroupId(1))
        };
        Self {
            root: Some(root),
            active_group,
            next_group_id: max_group.saturating_add(1),
            next_tab_id: max_tab.saturating_add(1),
            next_pane_id: max_pane.saturating_add(1),
            closed_tabs: Vec::new(),
        }
    }

    /// Builds a single-panel workspace from already constructed tabs.
    pub fn from_tabs(tabs: Vec<TabState>, active_tab: usize) -> Self {
        if tabs.is_empty() {
            return Self::new();
        }
        let active_tab = active_tab.min(tabs.len() - 1);
        let group = PaneGroup {
            id: GroupId(1),
            tabs,
            active_tab,
        };
        Self::from_root(PaneNode::Leaf(Box::new(group)), GroupId(1))
    }

    pub fn root(&self) -> Option<&PaneNode> {
        self.root.as_ref()
    }

    /// Closed tabs kept in memory for this session, most recently closed first.
    pub fn closed_tabs(&self) -> &[ClosedTab] {
        &self.closed_tabs
    }

    /// Whether there is at least one closed tab available to reopen.
    pub fn can_reopen_tab(&self) -> bool {
        !self.closed_tabs.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// Number of split panels currently in the window.
    pub fn group_count(&self) -> usize {
        self.root.as_ref().map_or(0, pane_count)
    }

    /// All split panels in depth-first (visual) order.
    pub fn groups(&self) -> Vec<&PaneGroup> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            collect_groups(root, &mut out);
        }
        out
    }

    pub fn active_group_id(&self) -> Option<GroupId> {
        self.root.as_ref().map(|_| self.active_group)
    }

    pub fn active_group(&self) -> Option<&PaneGroup> {
        let root = self.root.as_ref()?;
        find_group(root, self.active_group)
    }

    pub fn active_group_mut(&mut self) -> Option<&mut PaneGroup> {
        let active = self.active_group;
        let root = self.root.as_mut()?;
        find_group_mut(root, active)
    }

    pub fn group(&self, id: GroupId) -> Option<&PaneGroup> {
        self.root.as_ref().and_then(|root| find_group(root, id))
    }

    pub fn group_mut(&mut self, id: GroupId) -> Option<&mut PaneGroup> {
        self.root.as_mut().and_then(|root| find_group_mut(root, id))
    }

    /// Tabs of the active panel.
    pub fn tabs(&self) -> &[TabState] {
        self.active_group()
            .map_or(&[], |group| group.tabs.as_slice())
    }

    /// Number of tabs in the active panel.
    pub fn tab_count(&self) -> usize {
        self.active_group().map_or(0, |group| group.tabs.len())
    }

    /// Total number of tabs across every panel in the window.
    pub fn total_tab_count(&self) -> usize {
        self.groups().iter().map(|group| group.tabs.len()).sum()
    }

    /// Active tab index within the active panel.
    pub fn active_index(&self) -> usize {
        self.active_group().map_or(0, |group| group.active_tab)
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        self.active_group()?.active_tab()
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.active_group_mut()?.active_tab_mut()
    }

    pub fn tab(&self, index: usize) -> Option<&TabState> {
        self.active_group()?.tabs.get(index)
    }

    pub fn tab_mut(&mut self, index: usize) -> Option<&mut TabState> {
        self.active_group_mut()?.tabs.get_mut(index)
    }

    /// Locate a tab anywhere in the window.
    pub fn find_tab(&self, id: TabId) -> Option<(GroupId, usize, &TabState)> {
        self.root.as_ref().and_then(|root| find_tab(root, id))
    }

    /// Whether `id` is currently the active (visible) tab of its owning panel.
    pub fn is_tab_visible(&self, id: TabId) -> bool {
        let Some((group_id, index, _)) = self.find_tab(id) else {
            return false;
        };
        self.group(group_id)
            .is_some_and(|group| group.active_tab == index)
    }

    pub fn active_pane(&self) -> Option<&PaneState> {
        self.active_group()?.active_pane()
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut PaneState> {
        self.active_group_mut()?.active_pane_mut()
    }

    /// One pane of any tab in any panel.
    pub fn pane(&self, id: PaneId) -> Option<&PaneState> {
        self.root.as_ref().and_then(|root| find_pane(root, id))
    }

    /// One pane of any tab in any panel, mutably.
    pub fn pane_mut(&mut self, id: PaneId) -> Option<&mut PaneState> {
        self.root.as_mut().and_then(|root| find_pane_mut(root, id))
    }

    /// Every pane id currently alive across all tabs and panels.
    pub fn all_pane_ids(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            collect_all_pane_ids(root, &mut out);
        }
        out
    }

    /// Visible active panes (one per split panel) in depth-first visual order.
    pub fn visible_panes(&self) -> Vec<PaneId> {
        self.root.as_ref().map_or_else(Vec::new, pane_leaves)
    }

    fn alloc_group_id(&mut self) -> GroupId {
        let id = GroupId(self.next_group_id);
        self.next_group_id = self.next_group_id.saturating_add(1);
        id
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

    fn make_tab(&mut self, location: impl Into<Location>, view: ViewMode) -> TabState {
        let pane_id = self.alloc_pane_id();
        let tab_id = self.alloc_tab_id();
        let pane = new_pane(pane_id, location, view);
        TabState {
            id: tab_id,
            title: tab_title(&pane.nav.current),
            pane,
        }
    }

    /// Opens a tab at `location` in the active panel (creating the first panel if empty)
    /// and activates it.
    pub fn open_tab(&mut self, location: impl Into<Location>, view: ViewMode) -> TabId {
        let tab = self.make_tab(location, view);
        let tab_id = tab.id;
        if let Some(group) = self.active_group_mut() {
            group.tabs.push(tab);
            group.active_tab = group.tabs.len() - 1;
        } else {
            let group_id = self.alloc_group_id();
            let group = PaneGroup {
                id: group_id,
                tabs: vec![tab],
                active_tab: 0,
            };
            self.root = Some(PaneNode::Leaf(Box::new(group)));
            self.active_group = group_id;
        }
        tab_id
    }

    /// Opens a tab at `location` in `group_id`, activates it and focuses `group_id`.
    pub fn open_tab_in_group(
        &mut self,
        group_id: GroupId,
        location: impl Into<Location>,
        view: ViewMode,
    ) -> Option<TabId> {
        self.group(group_id)?;
        let tab = self.make_tab(location, view);
        let tab_id = tab.id;
        let group = self.group_mut(group_id)?;
        group.tabs.push(tab);
        group.active_tab = group.tabs.len() - 1;
        self.active_group = group_id;
        Some(tab_id)
    }

    /// Activates tab `index` within the active panel.
    pub fn activate_tab(&mut self, index: usize) -> bool {
        let Some(group) = self.active_group_mut() else {
            return false;
        };
        if index < group.tabs.len() {
            group.active_tab = index;
            true
        } else {
            false
        }
    }

    /// Activates tab `id` in whichever panel owns it and focuses that panel.
    pub fn activate_tab_id(&mut self, id: TabId) -> bool {
        let Some((group_id, index, _)) = self.find_tab(id) else {
            return false;
        };
        if let Some(group) = self.group_mut(group_id) {
            group.active_tab = index;
            self.active_group = group_id;
            true
        } else {
            false
        }
    }

    /// Activates tab `id` in its owning panel without changing which panel is focused.
    pub fn activate_tab_id_in_place(&mut self, id: TabId) -> bool {
        let Some((group_id, index, _)) = self.find_tab(id) else {
            return false;
        };
        if let Some(group) = self.group_mut(group_id) {
            group.active_tab = index;
            true
        } else {
            false
        }
    }

    /// Activates the next tab in the active panel, wrapping around.
    pub fn next_tab(&mut self) -> Option<usize> {
        let group = self.active_group_mut()?;
        if group.tabs.is_empty() {
            return None;
        }
        group.active_tab = (group.active_tab + 1) % group.tabs.len();
        Some(group.active_tab)
    }

    /// Activates the previous tab in the active panel, wrapping around.
    pub fn prev_tab(&mut self) -> Option<usize> {
        let group = self.active_group_mut()?;
        if group.tabs.is_empty() {
            return None;
        }
        group.active_tab = (group.active_tab + group.tabs.len() - 1) % group.tabs.len();
        Some(group.active_tab)
    }

    fn record_closed_tab(&mut self, group: GroupId, index: usize, tab: &TabState) {
        self.closed_tabs.insert(
            0,
            ClosedTab {
                group,
                index,
                snapshot: tab_leaf_snapshot(tab),
            },
        );
        self.closed_tabs.truncate(MAX_CLOSED_TABS);
    }

    fn close_tab_in_group(&mut self, group_id: GroupId, index: usize) -> Option<TabState> {
        let removed = self.remove_tab(group_id, index)?;
        self.record_closed_tab(group_id, index, &removed);
        Some(removed)
    }

    /// Hand off a live tab without adding it to the closed-tab history.
    pub fn detach_tab(&mut self, id: TabId) -> Option<TabState> {
        let (group, index, _) = self.find_tab(id)?;
        self.remove_tab(group, index)
    }

    fn remove_tab(&mut self, group_id: GroupId, index: usize) -> Option<TabState> {
        let group = self.group_mut(group_id)?;
        if index >= group.tabs.len() {
            return None;
        }
        let removed = group.tabs.remove(index);
        let emptied = group.tabs.is_empty();
        if !emptied {
            if index < group.active_tab {
                group.active_tab -= 1;
            } else if index == group.active_tab {
                group.active_tab = group.active_tab.min(group.tabs.len() - 1);
            }
        }
        if emptied {
            if self.group_count() > 1 {
                if let Some(root) = self.root.as_mut()
                    && let Some((_, next_focus)) = remove_group_keep_sibling(root, group_id)
                    && self.active_group == group_id
                {
                    self.active_group = next_focus;
                }
            } else {
                self.root = None;
                self.active_group = GroupId(0);
            }
        }
        Some(removed)
    }

    /// Closes tab `index` in the active panel. If it was the panel's last tab and
    /// another panel exists, collapses the panel and promotes its sibling.
    pub fn close_tab(&mut self, index: usize) -> Option<TabState> {
        let group_id = self.active_group_id()?;
        self.close_tab_in_group(group_id, index)
    }

    /// Closes tab `id` in whichever panel owns it.
    pub fn close_tab_id(&mut self, id: TabId) -> Option<TabState> {
        let (group_id, index, _) = self.find_tab(id)?;
        self.close_tab_in_group(group_id, index)
    }

    /// Reopens the most recently closed tab at its former panel and position (falling
    /// back to the active panel when its former panel no longer exists).
    pub fn reopen_closed_tab(&mut self, home: &Path) -> Option<(TabId, Vec<RestoreIssue>)> {
        let home = normalize_path(home);
        while !self.closed_tabs.is_empty() {
            let closed = self.closed_tabs.remove(0);
            let mut report = Vec::new();
            if let Some(tab) = restore_tab_leaf(
                &closed.snapshot,
                closed.index,
                &home,
                &mut report,
                &mut self.next_tab_id,
                &mut self.next_pane_id,
            ) {
                let id = tab.id;
                let target_group = self
                    .root
                    .as_ref()
                    .and_then(|root| contains_group(root, closed.group).then_some(closed.group))
                    .or_else(|| self.active_group_id());
                if let Some(group_id) = target_group
                    && let Some(group) = self.group_mut(group_id)
                {
                    let target = closed.index.min(group.tabs.len());
                    group.tabs.insert(target, tab);
                    group.active_tab = target;
                    self.active_group = group_id;
                } else {
                    let group_id = self.alloc_group_id();
                    let group = PaneGroup {
                        id: group_id,
                        tabs: vec![tab],
                        active_tab: 0,
                    };
                    self.root = Some(PaneNode::Leaf(Box::new(group)));
                    self.active_group = group_id;
                }
                return Some((id, report));
            }
        }
        None
    }

    /// Moves a tab within the active panel, keeping the active tab active.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        let Some(group_id) = self.active_group_id() else {
            return false;
        };
        self.move_tab_in_group(group_id, from, to)
    }

    /// Moves a tab within `group_id`, keeping that panel's active tab active and
    /// leaving `active_group` unchanged.
    pub fn move_tab_in_group(&mut self, group_id: GroupId, from: usize, to: usize) -> bool {
        let Some(group) = self.group_mut(group_id) else {
            return false;
        };
        if from >= group.tabs.len() || to >= group.tabs.len() || from == to {
            return false;
        }
        let tab = group.tabs.remove(from);
        group.tabs.insert(to, tab);
        if group.active_tab == from {
            group.active_tab = to;
        } else if from < group.active_tab && to >= group.active_tab {
            group.active_tab -= 1;
        } else if from > group.active_tab && to <= group.active_tab {
            group.active_tab += 1;
        }
        true
    }

    /// Moves tab `id` to insertion gap `gap` (`0..=len`) in `target_group`.
    ///
    /// Within the same panel this reorders without changing the active tab or focus.
    /// Across panels this transfers the tab, activates it in `target_group`, focuses
    /// `target_group`, and collapses the source panel if it became empty (without
    /// recording the moved tab as closed).
    pub fn move_tab_to_group(&mut self, id: TabId, target_group: GroupId, gap: usize) -> bool {
        let Some((source_group, from, _)) = self.find_tab(id) else {
            return false;
        };
        if self.group(target_group).is_none() {
            return false;
        }
        if source_group == target_group {
            let len = self.group(source_group).map_or(0, |g| g.tabs.len());
            if len < 2 {
                return false;
            }
            let at = gap.min(len);
            let to = at.saturating_sub(usize::from(from < at));
            return self.move_tab_in_group(source_group, from, to);
        }
        let removed = {
            let Some(group) = self.group_mut(source_group) else {
                return false;
            };
            let tab = group.tabs.remove(from);
            if !group.tabs.is_empty() {
                if from < group.active_tab {
                    group.active_tab -= 1;
                } else if from == group.active_tab {
                    group.active_tab = group.active_tab.min(group.tabs.len() - 1);
                }
            }
            (tab, group.tabs.is_empty())
        };
        let (tab, emptied) = removed;
        if emptied && let Some(root) = self.root.as_mut() {
            let _ = remove_group_keep_sibling(root, source_group);
        }
        let Some(dest) = self.group_mut(target_group) else {
            return false;
        };
        let index = gap.min(dest.tabs.len());
        dest.tabs.insert(index, tab);
        dest.active_tab = index;
        self.active_group = target_group;
        true
    }

    /// Creates a fresh copy of `id` (cloning its location, normal view, sort and hidden
    /// flags) and inserts it into `target_group` at insertion gap `gap`. Activates the
    /// copy and focuses `target_group`.
    pub fn copy_tab_to_group(
        &mut self,
        id: TabId,
        target_group: GroupId,
        gap: usize,
    ) -> Option<TabId> {
        let (_, _, source) = self.find_tab(id)?;
        let location = source.pane.nav.current.clone();
        let (view, sort) = source.pane.normal_view();
        let show_hidden = source.pane.dir.show_hidden;
        self.group(target_group)?;

        let mut tab = self.make_tab(location, view);
        tab.pane.dir.sort = sort;
        tab.pane.dir.show_hidden = show_hidden;
        let new_id = tab.id;
        let dest = self.group_mut(target_group)?;
        let index = gap.min(dest.tabs.len());
        dest.tabs.insert(index, tab);
        dest.active_tab = index;
        self.active_group = target_group;
        Some(new_id)
    }

    /// Whether docking `id` onto an edge of `target_group` is valid (respecting the
    /// 4-panel cap and disallowing a no-op move of a panel's sole tab onto itself).
    pub fn can_dock_to_group(&self, id: TabId, target_group: GroupId, copy: bool) -> bool {
        let Some((source_group, _, _)) = self.find_tab(id) else {
            return false;
        };
        let Some(source) = self.group(source_group) else {
            return false;
        };
        if self.group(target_group).is_none() {
            return false;
        }
        if !copy && source_group == target_group && source.tabs.len() <= 1 {
            return false;
        }
        let collapses_source = !copy && source.tabs.len() <= 1;
        collapses_source || self.group_count() < MAX_PANES_PER_TAB
    }

    /// Whether docking `id` onto an outer edge of the entire workspace is valid.
    pub fn can_dock_to_outer(&self, id: TabId, copy: bool) -> bool {
        let Some((source_group, _, _)) = self.find_tab(id) else {
            return false;
        };
        let Some(source) = self.group(source_group) else {
            return false;
        };
        let groups = self.group_count();
        if !copy && groups <= 1 && source.tabs.len() <= 1 {
            return false;
        }
        let collapses_source = !copy && source.tabs.len() <= 1;
        collapses_source || groups < MAX_PANES_PER_TAB
    }

    fn take_or_clone_tab_for_dock(&mut self, id: TabId, copy: bool) -> Option<(TabState, bool)> {
        let (source_group, from, source) = self.find_tab(id)?;
        if copy {
            let location = source.pane.nav.current.clone();
            let (view, sort) = source.pane.normal_view();
            let show_hidden = source.pane.dir.show_hidden;
            let mut tab = self.make_tab(location, view);
            tab.pane.dir.sort = sort;
            tab.pane.dir.show_hidden = show_hidden;
            return Some((tab, false));
        }
        let (tab, emptied) = {
            let group = self.group_mut(source_group)?;
            let tab = group.tabs.remove(from);
            if !group.tabs.is_empty() {
                if from < group.active_tab {
                    group.active_tab -= 1;
                } else if from == group.active_tab {
                    group.active_tab = group.active_tab.min(group.tabs.len() - 1);
                }
            }
            (tab, group.tabs.is_empty())
        };
        if emptied && let Some(root) = self.root.as_mut() {
            let _ = remove_group_keep_sibling(root, source_group);
        }
        Some((tab, emptied))
    }

    /// Docks `id` onto `side` of `target_group`, creating a new split panel (or copying
    /// the tab into one when `copy` is true). Never records the tab in `closed_tabs`.
    pub fn dock_tab_to_group(
        &mut self,
        id: TabId,
        target_group: GroupId,
        side: DockSide,
        copy: bool,
    ) -> Result<TabId, WorkspaceError> {
        if self.root.is_none() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if !self.can_dock_to_group(id, target_group, copy) {
            let collapses_source = !copy
                && self
                    .find_tab(id)
                    .and_then(|(g, _, _)| self.group(g))
                    .is_some_and(|g| g.tabs.len() <= 1);
            if !collapses_source && self.group_count() >= MAX_PANES_PER_TAB {
                return Err(WorkspaceError::PaneLimit);
            }
            return Err(WorkspaceError::PaneNotFound(PaneId(id.0)));
        }
        let (tab, _) = self
            .take_or_clone_tab_for_dock(id, copy)
            .ok_or(WorkspaceError::NoActiveTab)?;
        let docked_id = tab.id;
        let new_group_id = self.alloc_group_id();
        let new_group = PaneGroup {
            id: new_group_id,
            tabs: vec![tab],
            active_tab: 0,
        };
        let root = self.root.as_mut().ok_or(WorkspaceError::NoActiveTab)?;
        if !split_group_on_side(root, target_group, side, DEFAULT_SPLIT_RATIO, new_group) {
            return Err(WorkspaceError::NoActiveTab);
        }
        self.active_group = new_group_id;
        Ok(docked_id)
    }

    /// Docks `id` onto `side` of the entire workspace (full-height left/right or
    /// full-width top/bottom root split). Never records the tab in `closed_tabs`.
    pub fn dock_tab_to_outer(
        &mut self,
        id: TabId,
        side: DockSide,
        copy: bool,
    ) -> Result<TabId, WorkspaceError> {
        if self.root.is_none() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if !self.can_dock_to_outer(id, copy) {
            let collapses_source = !copy
                && self
                    .find_tab(id)
                    .and_then(|(g, _, _)| self.group(g))
                    .is_some_and(|g| g.tabs.len() <= 1);
            if !collapses_source && self.group_count() >= MAX_PANES_PER_TAB {
                return Err(WorkspaceError::PaneLimit);
            }
            return Err(WorkspaceError::PaneNotFound(PaneId(id.0)));
        }
        let (tab, _) = self
            .take_or_clone_tab_for_dock(id, copy)
            .ok_or(WorkspaceError::NoActiveTab)?;
        let docked_id = tab.id;
        let new_group_id = self.alloc_group_id();
        let incoming = PaneNode::Leaf(Box::new(PaneGroup {
            id: new_group_id,
            tabs: vec![tab],
            active_tab: 0,
        }));
        let old_root = self.root.take().ok_or(WorkspaceError::NoActiveTab)?;
        let (first, second) = if side.places_first() {
            (incoming, old_root)
        } else {
            (old_root, incoming)
        };
        self.root = Some(PaneNode::Split {
            axis: side.axis(),
            ratio: DEFAULT_SPLIT_RATIO,
            first: Box::new(first),
            second: Box::new(second),
        });
        self.active_group = new_group_id;
        Ok(docked_id)
    }

    /// Clones a tab's navigation, view and sort state for transfer to another window
    /// (for example `Ctrl`-drag copy to a new or existing window) without mutating this one.
    pub fn clone_tab_for_export(&self, id: TabId) -> Option<TabState> {
        let (_, _, source) = self.find_tab(id)?;
        let (view, sort) = source.pane.normal_view();
        let mut pane = new_pane(source.pane.id, source.pane.nav.current.clone(), view);
        pane.nav = source.pane.nav.clone();
        pane.dir.sort = sort;
        pane.dir.show_hidden = source.pane.dir.show_hidden;
        pane.view = source.pane.view;
        pane.folder_view = source.pane.folder_view.clone();
        Some(TabState {
            id: source.id,
            title: source.title.clone(),
            pane,
        })
    }

    fn adopt_external_tab(&mut self, mut tab: TabState) -> TabState {
        tab.id = self.alloc_tab_id();
        tab.pane.id = self.alloc_pane_id();
        tab.pane.dir.generation = Generation(0);
        tab
    }

    /// Inserts a tab transferred from another window into `target_group` at `gap`,
    /// assigning fresh tab and pane IDs so they never collide with local ones.
    /// Falls back to the active group if `target_group` no longer exists.
    pub fn insert_external_tab(
        &mut self,
        tab: TabState,
        target_group: GroupId,
        gap: usize,
    ) -> Option<(TabId, PaneId)> {
        let tab = self.adopt_external_tab(tab);
        let ids = (tab.id, tab.pane.id);
        if self.root.is_none() {
            let group_id = self.alloc_group_id();
            self.root = Some(PaneNode::Leaf(Box::new(PaneGroup {
                id: group_id,
                tabs: vec![tab],
                active_tab: 0,
            })));
            self.active_group = group_id;
            return Some(ids);
        }
        let dest_id = if self.group(target_group).is_some() {
            target_group
        } else {
            self.active_group_id()?
        };
        let dest = self.group_mut(dest_id)?;
        let index = gap.min(dest.tabs.len());
        dest.tabs.insert(index, tab);
        dest.active_tab = index;
        self.active_group = dest_id;
        Some(ids)
    }

    /// Docks a tab transferred from another window onto `side` of `target_group`,
    /// creating a new split panel with fresh tab and pane IDs.
    pub fn dock_external_tab_to_group(
        &mut self,
        tab: TabState,
        target_group: GroupId,
        side: DockSide,
    ) -> Result<(TabId, PaneId), WorkspaceError> {
        if self.root.is_none() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if self.group_count() >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::PaneLimit);
        }
        if self.group(target_group).is_none() {
            return Err(WorkspaceError::PaneNotFound(PaneId(target_group.0)));
        }
        let tab = self.adopt_external_tab(tab);
        let ids = (tab.id, tab.pane.id);
        let new_group_id = self.alloc_group_id();
        let new_group = PaneGroup {
            id: new_group_id,
            tabs: vec![tab],
            active_tab: 0,
        };
        let root = self.root.as_mut().ok_or(WorkspaceError::NoActiveTab)?;
        if !split_group_on_side(root, target_group, side, DEFAULT_SPLIT_RATIO, new_group) {
            return Err(WorkspaceError::NoActiveTab);
        }
        self.active_group = new_group_id;
        Ok(ids)
    }

    /// Docks a tab transferred from another window onto `side` of the entire workspace
    /// (full-height left/right or full-width top/bottom root split).
    pub fn dock_external_tab_to_outer(
        &mut self,
        tab: TabState,
        side: DockSide,
    ) -> Result<(TabId, PaneId), WorkspaceError> {
        if self.root.is_none() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if self.group_count() >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::PaneLimit);
        }
        let tab = self.adopt_external_tab(tab);
        let ids = (tab.id, tab.pane.id);
        let new_group_id = self.alloc_group_id();
        let incoming = PaneNode::Leaf(Box::new(PaneGroup {
            id: new_group_id,
            tabs: vec![tab],
            active_tab: 0,
        }));
        let old_root = self.root.take().ok_or(WorkspaceError::NoActiveTab)?;
        let (first, second) = if side.places_first() {
            (incoming, old_root)
        } else {
            (old_root, incoming)
        };
        self.root = Some(PaneNode::Split {
            axis: side.axis(),
            ratio: DEFAULT_SPLIT_RATIO,
            first: Box::new(first),
            second: Box::new(second),
        });
        self.active_group = new_group_id;
        Ok(ids)
    }

    /// Splits the active panel in two (up to [`MAX_PANES_PER_TAB`] panels per window)
    /// and focuses the new panel.
    pub fn split_active(
        &mut self,
        axis: SplitAxis,
        ratio: f32,
        location: impl Into<Location>,
        view: ViewMode,
    ) -> Result<PaneId, WorkspaceError> {
        if self.root.is_none() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if self.group_count() >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::PaneLimit);
        }
        let active_group = self.active_group;
        let active_pane = self.active_pane().map(|pane| pane.id).unwrap_or(PaneId(0));
        let tab = self.make_tab(location, view);
        let pane_id = tab.pane.id;
        let new_group_id = self.alloc_group_id();
        let new_group = PaneGroup {
            id: new_group_id,
            tabs: vec![tab],
            active_tab: 0,
        };
        let root = self.root.as_mut().ok_or(WorkspaceError::NoActiveTab)?;
        if !split_group_in_place(root, active_group, axis, clamp_ratio(ratio), new_group) {
            return Err(WorkspaceError::PaneNotFound(active_pane));
        }
        self.active_group = new_group_id;
        Ok(pane_id)
    }

    /// Closes the split containing the focused panel, keeping the focused panel (and
    /// all its tabs). Returns the kept panel's active pane id.
    pub fn close_split_active(&mut self) -> Option<PaneId> {
        let active = self.active_group;
        let root = self.root.as_mut()?;
        if !collapse_parent_split(root, active) {
            return None;
        }
        self.active_pane().map(|pane| pane.id)
    }

    /// Closes the focused panel itself, promoting its sibling in place and focusing
    /// the sibling's first panel. Returns the closed panel's active pane id, or `None`
    /// if this is the only panel in the window.
    pub fn close_active_pane(&mut self) -> Option<PaneId> {
        let active = self.active_group;
        let root = self.root.as_mut()?;
        let (removed, next_focus) = remove_group_keep_sibling(root, active)?;
        let closed_pane = removed.active_pane_id()?;
        self.active_group = next_focus;
        // Push inactive tabs first, then the active tab last so Ctrl+Alt+W restores
        // the focused tab first.
        for (index, tab) in removed.tabs.iter().enumerate() {
            if index != removed.active_tab {
                self.record_closed_tab(removed.id, index, tab);
            }
        }
        if let Some(tab) = removed.tabs.get(removed.active_tab) {
            self.record_closed_tab(removed.id, removed.active_tab, tab);
        }
        Some(closed_pane)
    }

    /// Swaps the two split panels owning panes `a` and `b`, preserving all tabs,
    /// ids and states in both panels. Focuses `a`'s panel.
    pub fn swap_panes(&mut self, a: PaneId, b: PaneId) -> bool {
        if a == b {
            return false;
        }
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        let (Some((group_a, _)), Some((group_b, _))) =
            (find_group_for_pane(root, a), find_group_for_pane(root, b))
        else {
            return false;
        };
        if group_a == group_b {
            return false;
        }
        let (Some(state_a), Some(state_b)) = (
            find_group(root, group_a).cloned(),
            find_group(root, group_b).cloned(),
        ) else {
            return false;
        };
        if let Some(root) = self.root.as_mut() {
            swap_group_leaves(root, group_a, &state_b, group_b, &state_a);
        }
        self.active_group = group_a;
        true
    }

    /// Applies a layout preset to the window while preserving existing panels and
    /// their tabs (and always keeping the focused panel intact when shrinking).
    pub fn apply_preset_active(
        &mut self,
        preset: LayoutPreset,
        fallback_path: impl AsRef<Path>,
        fallback_view: ViewMode,
    ) -> bool {
        let Some(old_root) = self.root.take() else {
            return false;
        };
        let active_id = self.active_group;
        let mut existing = Vec::new();
        collect_groups_owned(old_root, &mut existing);
        if existing.is_empty() {
            return false;
        }
        let active_pos = existing
            .iter()
            .position(|group| group.id == active_id)
            .unwrap_or(0);
        let active_pane = existing[active_pos].active_pane();
        let active_location = active_pane
            .map(|pane| pane.nav.current.clone())
            .unwrap_or_else(|| fallback_path.as_ref().into());
        let active_view = active_pane
            .map(|pane| pane.normal_view().0)
            .unwrap_or(fallback_view);
        let target = preset.pane_count();

        let mut kept = if existing.len() >= target {
            if active_pos < target {
                existing.truncate(target);
                existing
            } else {
                let active_group = existing.remove(active_pos);
                let mut kept: Vec<PaneGroup> = existing.into_iter().take(target - 1).collect();
                kept.push(active_group);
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
            let tab = self.make_tab(spawn_location.clone(), spawn_view);
            let group_id = self.alloc_group_id();
            kept.push(PaneGroup {
                id: group_id,
                tabs: vec![tab],
                active_tab: 0,
            });
        }

        let mut iter = kept.into_iter();
        let leaf = |group: PaneGroup| Box::new(PaneNode::Leaf(Box::new(group)));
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

        if !contains_group(&new_root, self.active_group)
            && let Some(first) = group_leaves(&new_root).first().copied()
        {
            self.active_group = first;
        }
        self.root = Some(new_root);
        true
    }

    /// Replaces the window's split layout with a saved layout tree.
    pub fn apply_saved_layout_active(
        &mut self,
        layout: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
    ) -> bool {
        if self.root.is_none() {
            return false;
        }
        let Some(sanitized) = layout.sanitized() else {
            return false;
        };
        let root = self.build_node_from_saved(&sanitized, fallback_dir, view, &mut Vec::new());
        let Some(first_group) = group_leaves(&root).first().copied() else {
            return false;
        };
        self.root = Some(root);
        self.active_group = first_group;
        true
    }

    /// Opens a saved layout without discarding existing tabs: a single-pane layout
    /// opens as a new tab in the active panel, while a multi-pane layout arranges
    /// its panels and appends each saved location as a new active tab.
    pub fn open_saved_layout_tab(
        &mut self,
        layout: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
    ) -> Option<TabId> {
        let sanitized = layout.sanitized()?;
        match &sanitized {
            SavedLayoutNode::Leaf { path } => {
                let location = resolve_saved_path(path, fallback_dir);
                Some(self.open_tab(location, view))
            }
            SavedLayoutNode::Home => Some(self.open_tab(Location::Home, view)),
            SavedLayoutNode::Split { .. } => {
                let mut existing = Vec::new();
                if let Some(old_root) = self.root.take() {
                    collect_groups_owned(old_root, &mut existing);
                }
                existing.reverse();
                let root =
                    self.build_node_from_saved(&sanitized, fallback_dir, view, &mut existing);
                let first_group = group_leaves(&root).first().copied()?;
                let active_tab_id = find_group(&root, first_group)?.active_tab()?.id;
                self.root = Some(root);
                self.active_group = first_group;
                Some(active_tab_id)
            }
        }
    }

    fn build_node_from_saved(
        &mut self,
        node: &SavedLayoutNode,
        fallback_dir: &Path,
        view: ViewMode,
        reuse: &mut Vec<PaneGroup>,
    ) -> PaneNode {
        match node {
            SavedLayoutNode::Leaf { path } => {
                let resolved = resolve_saved_path(path, fallback_dir);
                let tab = self.make_tab(resolved, view);
                let group = if let Some(mut existing) = reuse.pop() {
                    existing.tabs.push(tab);
                    existing.active_tab = existing.tabs.len() - 1;
                    existing
                } else {
                    PaneGroup {
                        id: self.alloc_group_id(),
                        tabs: vec![tab],
                        active_tab: 0,
                    }
                };
                PaneNode::Leaf(Box::new(group))
            }
            SavedLayoutNode::Home => {
                let tab = self.make_tab(Location::Home, view);
                let group = if let Some(mut existing) = reuse.pop() {
                    existing.tabs.push(tab);
                    existing.active_tab = existing.tabs.len() - 1;
                    existing
                } else {
                    PaneGroup {
                        id: self.alloc_group_id(),
                        tabs: vec![tab],
                        active_tab: 0,
                    }
                };
                PaneNode::Leaf(Box::new(group))
            }
            SavedLayoutNode::Split {
                axis,
                ratio,
                first,
                second,
            } => PaneNode::Split {
                axis: *axis,
                ratio: clamp_ratio(*ratio),
                first: Box::new(self.build_node_from_saved(first, fallback_dir, view, reuse)),
                second: Box::new(self.build_node_from_saved(second, fallback_dir, view, reuse)),
            },
        }
    }

    /// Focuses `group_id` and returns its active pane id.
    pub fn focus_group(&mut self, group_id: GroupId) -> Option<PaneId> {
        let pane = self.group(group_id)?.active_pane_id()?;
        self.active_group = group_id;
        Some(pane)
    }

    /// Focuses the panel owning `pane` (and activates its tab if inactive).
    pub fn focus_pane_id(&mut self, pane: PaneId) -> bool {
        let Some((group_id, tab_index)) = self
            .root
            .as_ref()
            .and_then(|root| find_group_for_pane(root, pane))
        else {
            return false;
        };
        if let Some(group) = self.group_mut(group_id) {
            group.active_tab = tab_index;
            self.active_group = group_id;
            true
        } else {
            false
        }
    }

    /// Focuses the panel at `index` in depth-first visual order (0-based).
    pub fn focus_pane_index(&mut self, index: usize) -> Option<PaneId> {
        let root = self.root.as_ref()?;
        let leaves = group_leaves(root);
        let target = *leaves.get(index)?;
        self.focus_group(target)
    }

    pub fn focus_next_pane(&mut self) -> Option<PaneId> {
        self.focus_pane_step(1)
    }

    pub fn focus_prev_pane(&mut self) -> Option<PaneId> {
        self.focus_pane_step(-1)
    }

    fn focus_pane_step(&mut self, step: isize) -> Option<PaneId> {
        let root = self.root.as_ref()?;
        let leaves = group_leaves(root);
        if leaves.is_empty() {
            return None;
        }
        let current = leaves
            .iter()
            .position(|id| *id == self.active_group)
            .unwrap_or(0);
        let len = leaves.len() as isize;
        let next = (current as isize + step).rem_euclid(len) as usize;
        self.focus_group(leaves[next])
    }

    /// Flips horizontal/vertical for the split containing the active panel.
    pub fn toggle_orientation_active(&mut self) -> Option<SplitAxis> {
        let active = self.active_group;
        let root = self.root.as_mut()?;
        toggle_parent_split_axis(root, active)
    }

    pub fn split_ratio(&self) -> Option<f32> {
        match self.root.as_ref()? {
            PaneNode::Split { ratio, .. } => Some(*ratio),
            PaneNode::Leaf(_) => None,
        }
    }

    /// Sets the root split ratio, clamped. Returns the stored ratio.
    pub fn set_split_ratio(&mut self, ratio: f32) -> Option<f32> {
        match self.root.as_mut()? {
            PaneNode::Split { ratio: current, .. } => {
                *current = clamp_ratio(ratio);
                Some(*current)
            }
            PaneNode::Leaf(_) => None,
        }
    }

    /// Changes the active pane location (the caller owns the history) and refreshes its
    /// tab title. Returns the previous location.
    pub fn navigate_active_pane(
        &mut self,
        location: impl Into<Location>,
        generation: Generation,
    ) -> Option<Location> {
        let tab = self.active_tab_mut()?;
        let location = location.into().normalized();
        let previous = std::mem::replace(&mut tab.pane.nav.current, location);
        tab.pane.dir.entries.clear();
        tab.pane.dir.by_path.clear();
        tab.pane.dir.stats = DirStats::default();
        tab.pane.dir.error = None;
        tab.pane.dir.state = ListingState::Loading;
        tab.pane.dir.generation = generation;
        tab.title = tab_title(&tab.pane.nav.current);
        Some(previous)
    }

    /// Recomputes the active tab title from its pane.
    pub fn refresh_active_title(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.title = tab_title(&tab.pane.nav.current);
        }
    }

    /// Recomputes the title of the tab owning `pane`.
    pub fn refresh_tab_title(&mut self, pane: PaneId) {
        let Some((group_id, index)) = self
            .root
            .as_ref()
            .and_then(|root| find_group_for_pane(root, pane))
        else {
            return;
        };
        if let Some(tab) = self
            .group_mut(group_id)
            .and_then(|group| group.tabs.get_mut(index))
        {
            tab.title = tab_title(&tab.pane.nav.current);
        }
    }
}

fn resolve_saved_path(path: &Path, fallback_dir: &Path) -> Location {
    let normalized = normalize_path(path);
    if normalized.is_dir() {
        normalized.into()
    } else {
        nearest_existing_dir(&normalized)
            .unwrap_or_else(|| normalize_path(fallback_dir))
            .into()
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
        let first = workspace.active_pane().unwrap().id;

        let second = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(workspace.active_pane().unwrap().id, second);
        assert_eq!(workspace.group_count(), 2);

        let third = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Grid)
            .unwrap();
        assert_eq!(workspace.active_pane().unwrap().id, third);
        assert_eq!(workspace.group_count(), 3);

        let fourth = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::Details)
            .unwrap();
        assert_eq!(workspace.active_pane().unwrap().id, fourth);
        assert_eq!(workspace.group_count(), 4);

        assert_eq!(
            workspace.split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Grid),
            Err(WorkspaceError::PaneLimit)
        );
    }

    #[test]
    fn per_panel_tabs_are_independent_across_split_panels() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        for dir in [&a, &b, &c] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut workspace = Workspace::new();
        let tab_a = workspace.open_tab(&a, ViewMode::Details);
        let tab_b = workspace.open_tab(&b, ViewMode::List);
        let left_group = workspace.active_group_id().unwrap();

        workspace
            .split_active(SplitAxis::Horizontal, 0.5, &c, ViewMode::Grid)
            .unwrap();
        let right_group = workspace.active_group_id().unwrap();
        let right_pane = workspace.active_pane().unwrap().id;

        // Switching tabs on the left leaves the right panel's active pane intact.
        assert!(workspace.activate_tab_id(tab_a));
        assert_eq!(workspace.active_group_id(), Some(left_group));
        assert_eq!(workspace.visible_panes()[1], right_pane);
        assert_eq!(workspace.group(left_group).unwrap().tabs.len(), 2);
        assert_eq!(workspace.group(right_group).unwrap().tabs.len(), 1);
        assert_eq!(workspace.active_tab().unwrap().id, tab_a);

        // Moving a tab from the left panel into the right panel transfers it cleanly
        // without adding it to closed_tabs.
        assert!(workspace.move_tab_to_group(tab_b, right_group, 1));
        assert!(!workspace.can_reopen_tab());
        assert_eq!(workspace.group(left_group).unwrap().tabs.len(), 1);
        assert_eq!(workspace.group(right_group).unwrap().tabs.len(), 2);
        assert_eq!(workspace.active_group_id(), Some(right_group));
        assert_eq!(workspace.active_tab().unwrap().id, tab_b);

        // Closing the sole remaining tab in the left panel collapses the left panel.
        assert!(workspace.close_tab_id(tab_a).is_some());
        assert_eq!(workspace.group_count(), 1);
        assert_eq!(workspace.active_group_id(), Some(right_group));
    }

    #[test]
    fn docking_tabs_splits_moves_copies_and_respects_four_panel_limit() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        let d = home.path().join("d");
        for dir in [&a, &b, &c, &d] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut workspace = Workspace::new();
        let tab_a = workspace.open_tab(&a, ViewMode::Details);
        let group1 = workspace.active_group_id().unwrap();

        // A sole tab cannot move-dock onto its own edge, but Ctrl+copy can.
        assert!(!workspace.can_dock_to_group(tab_a, group1, false));
        assert!(workspace.can_dock_to_group(tab_a, group1, true));
        let copy_id = workspace
            .dock_tab_to_group(tab_a, group1, DockSide::Right, true)
            .unwrap();
        assert_ne!(copy_id, tab_a);
        assert_eq!(workspace.group_count(), 2);
        assert!(!workspace.can_reopen_tab());

        // Add two more tabs to group1 and dock the active tab to the Left of group1.
        let tab_b = workspace
            .open_tab_in_group(group1, &b, ViewMode::List)
            .unwrap();
        let tab_c = workspace
            .open_tab_in_group(group1, &c, ViewMode::Grid)
            .unwrap();
        let docked = workspace
            .dock_tab_to_group(tab_c, group1, DockSide::Left, false)
            .unwrap();
        assert_eq!(docked, tab_c);
        assert_eq!(workspace.group_count(), 3);
        assert_eq!(workspace.groups()[0].active_tab().unwrap().id, tab_c);
        // group1 falls back to its remaining neighbor tab_b.
        assert_eq!(
            workspace.group(group1).unwrap().active_tab().unwrap().id,
            tab_b
        );

        // Outer-edge dock wraps the full workspace into a 4th panel at the bottom.
        let docked_outer = workspace
            .dock_tab_to_outer(tab_b, DockSide::Bottom, false)
            .unwrap();
        assert_eq!(docked_outer, tab_b);
        assert_eq!(workspace.group_count(), 4);
        assert!(matches!(
            workspace.root(),
            Some(PaneNode::Split {
                axis: SplitAxis::Vertical,
                ..
            })
        ));

        // At 4 panels, adding a 5th panel is refused, but moving a 1-tab panel onto
        // another panel's edge collapses the source so net count stays 4!
        let tab_d = workspace
            .open_tab_in_group(group1, &d, ViewMode::Details)
            .unwrap();
        assert!(!workspace.can_dock_to_group(tab_d, group1, false));
        assert_eq!(
            workspace.dock_tab_to_group(tab_d, group1, DockSide::Top, false),
            Err(WorkspaceError::PaneLimit)
        );
        let right_group = workspace.find_tab(copy_id).unwrap().0;
        assert!(workspace.can_dock_to_group(tab_b, right_group, false));
        assert_eq!(
            workspace.dock_tab_to_group(tab_b, right_group, DockSide::Top, false),
            Ok(tab_b)
        );
        assert_eq!(workspace.group_count(), 4);

        // Ctrl+copy onto a tab strip inserts a copy at the requested gap.
        let copied_tab = workspace.copy_tab_to_group(tab_a, right_group, 0).unwrap();
        assert_ne!(copied_tab, tab_a);
        assert_eq!(workspace.group(right_group).unwrap().tabs[0].id, copied_tab);
    }

    #[test]
    fn close_split_keeps_the_focused_pane() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let first = workspace.active_pane().unwrap().id;
        let second = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::List)
            .unwrap();

        assert_eq!(workspace.focus_prev_pane(), Some(first));
        assert_eq!(workspace.close_split_active(), Some(first));
        assert_eq!(workspace.group_count(), 1);
        assert_eq!(workspace.active_pane().unwrap().id, first);

        let third = workspace
            .split_active(SplitAxis::Horizontal, 0.3, home.path(), ViewMode::Grid)
            .unwrap();
        assert_ne!(third, second);
        assert_eq!(workspace.close_split_active(), Some(third));
        assert_eq!(workspace.group_count(), 1);
        assert_eq!(workspace.active_pane().unwrap().id, third);
    }

    #[test]
    fn focus_cycles_between_two_panes() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let first = workspace.active_pane().unwrap().id;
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
            pane,
        };

        let mut workspace = Workspace::from_tabs(vec![tab], 9);
        assert_eq!(workspace.active_index(), 0);

        let tab_id = workspace.open_tab(home.path(), ViewMode::Details);
        assert!(
            tab_id.0 > 3,
            "tab id {tab_id:?} must not reuse a restored id"
        );
        let pane_id = workspace.active_pane().unwrap().id;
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
        let root = workspace.root().unwrap();
        assert_eq!(pane_count(root), 2);
        assert_eq!(pane_leaves(root).len(), 2);
    }

    #[test]
    fn split_and_close_in_three_and_four_pane_trees() {
        let home = temp_home();
        let mut workspace = Workspace::new();
        workspace.open_tab(home.path(), ViewMode::Details);
        let p1 = workspace.active_pane().unwrap().id;
        let p2 = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::List)
            .unwrap();
        let p3 = workspace
            .split_active(SplitAxis::Vertical, 0.5, home.path(), ViewMode::Grid)
            .unwrap();
        let p4 = workspace
            .split_active(SplitAxis::Horizontal, 0.5, home.path(), ViewMode::Details)
            .unwrap();

        assert_eq!(workspace.visible_panes(), vec![p1, p2, p3, p4]);
        assert_eq!(workspace.focus_pane_index(0), Some(p1));
        assert_eq!(workspace.focus_pane_index(2), Some(p3));
        assert_eq!(workspace.focus_pane_index(3), Some(p4));
        assert_eq!(workspace.focus_pane_index(4), None);

        assert_eq!(
            workspace.toggle_orientation_active(),
            Some(SplitAxis::Vertical)
        );
        assert_eq!(workspace.close_split_active(), Some(p4));
        assert_eq!(workspace.visible_panes(), vec![p1, p2, p4]);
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
            let root = workspace.root().unwrap();
            assert_eq!(pane_count(root), preset.pane_count());
            assert_eq!(LayoutPreset::detect(root), Some(preset));
        }

        let p3 = workspace.focus_pane_index(2).unwrap();
        workspace.navigate_active_pane(&special, Generation(3));
        workspace.active_pane_mut().unwrap().view = ViewMode::Grid;

        assert!(workspace.apply_preset_active(
            LayoutPreset::DualVertical,
            home.path(),
            ViewMode::Details
        ));
        assert_eq!(workspace.active_pane().unwrap().id, p3);
        assert_eq!(workspace.group_count(), 2);
        assert_eq!(workspace.active_pane().unwrap().nav.current, special);
        assert_eq!(workspace.active_pane().unwrap().view, ViewMode::Grid);

        assert!(workspace.apply_preset_active(
            LayoutPreset::Single,
            home.path(),
            ViewMode::Details
        ));
        assert_eq!(workspace.active_pane().unwrap().id, p3);
        assert_eq!(workspace.group_count(), 1);
        assert_eq!(workspace.active_pane().unwrap().nav.current, special);
        assert_eq!(workspace.active_pane().unwrap().view, ViewMode::Grid);
    }

    #[test]
    fn saved_layout_applies_to_current_or_appends_tabs() {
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
        assert_eq!(workspace.group_count(), 3);
        assert_eq!(
            LayoutPreset::detect(workspace.root().unwrap()),
            Some(LayoutPreset::ThreePanes)
        );
        assert_eq!(workspace.active_pane().unwrap().nav.current, a);

        let new_tab = workspace
            .open_saved_layout_tab(&layout, home.path(), ViewMode::Grid)
            .unwrap();
        assert_eq!(workspace.active_tab().unwrap().id, new_tab);
        assert_eq!(workspace.group_count(), 3);
        assert_eq!(workspace.tab_count(), 2);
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
        let leaves = workspace.visible_panes();
        let (p1, p2, p3) = (leaves[0], leaves[1], leaves[2]);
        workspace.focus_pane_index(1);
        workspace.navigate_active_pane(&b, Generation(1));
        workspace.focus_pane_index(2);
        workspace.navigate_active_pane(&c, Generation(2));

        assert!(workspace.swap_panes(p1, p3));
        assert_eq!(workspace.visible_panes(), vec![p3, p2, p1]);
        assert_eq!(workspace.active_pane().unwrap().id, p1);
        assert_eq!(workspace.active_pane().unwrap().nav.current, a);

        assert_eq!(workspace.close_active_pane(), Some(p1));
        assert_eq!(workspace.visible_panes(), vec![p3, p2]);
        assert_eq!(workspace.active_pane().unwrap().id, p2);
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
    fn reopen_closed_tab_restores_panel_position_and_views() {
        let home = temp_home();
        let a = home.path().join("a");
        let b = home.path().join("b");
        let c = home.path().join("c");
        for dir in [&a, &b, &c] {
            std::fs::create_dir_all(dir).unwrap();
        }

        let mut workspace = Workspace::new();
        workspace.open_tab(&a, ViewMode::Details);
        workspace.open_tab(&b, ViewMode::Grid);
        workspace.open_tab(&c, ViewMode::Columns);

        assert!(!workspace.can_reopen_tab());
        assert!(workspace.reopen_closed_tab(home.path()).is_none());

        workspace.close_tab(1);
        assert_eq!(workspace.tab_count(), 2);
        assert!(workspace.can_reopen_tab());
        assert_eq!(workspace.closed_tabs().len(), 1);
        assert_eq!(workspace.closed_tabs()[0].title(), "b");
        assert_eq!(workspace.closed_tabs()[0].active_path(), Some(b.as_path()));

        let (reopened_id, issues) = workspace.reopen_closed_tab(home.path()).unwrap();
        assert!(issues.is_empty());
        assert_eq!(workspace.tab_count(), 3);
        assert_eq!(workspace.active_index(), 1);
        assert_eq!(workspace.tabs()[1].id, reopened_id);
        assert_eq!(workspace.tabs()[1].pane.nav.current, b);
        assert_eq!(workspace.tabs()[1].pane.view, ViewMode::Grid);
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

        for _ in 0..(MAX_CLOSED_TABS + 5) {
            workspace.close_tab(0);
        }

        assert_eq!(workspace.closed_tabs().len(), MAX_CLOSED_TABS);
        let newest = format!("dir-{}", MAX_CLOSED_TABS + 4);
        assert_eq!(workspace.closed_tabs()[0].title(), newest);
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

    #[test]
    fn external_tab_insert_and_dock_reassign_ids_and_respect_pane_limit() {
        let home = temp_home();
        let alpha = home.path().join("alpha");
        let beta = home.path().join("beta");
        let dest_one = home.path().join("dest-one");
        std::fs::create_dir_all(&alpha).unwrap();
        std::fs::create_dir_all(&beta).unwrap();
        std::fs::create_dir_all(&dest_one).unwrap();

        let mut source = Workspace::new();
        let src_tab = source.open_tab(&alpha, ViewMode::Grid);
        source.open_tab(&beta, ViewMode::List);

        let mut dest = Workspace::new();
        let dest_tab = dest.open_tab(&dest_one, ViewMode::Details);
        let dest_group = dest.active_group_id().unwrap();
        assert_eq!(src_tab, dest_tab, "both workspaces start from the same id");

        let exported = source.clone_tab_for_export(src_tab).unwrap();
        assert_eq!(source.total_tab_count(), 2);

        let orig_dest_pane = dest.active_pane().unwrap().id;
        let (new_tab, new_pane) = dest.insert_external_tab(exported, dest_group, 0).unwrap();
        assert_ne!(new_tab, dest_tab);
        assert_ne!(new_pane, orig_dest_pane);
        assert_eq!(dest.group(dest_group).unwrap().tabs.len(), 2);
        assert_eq!(dest.active_tab().unwrap().id, new_tab);
        assert_eq!(dest.active_pane().unwrap().nav.current, alpha);

        let detached = source.detach_tab(src_tab).unwrap();
        let (docked_tab, _) = dest
            .dock_external_tab_to_group(detached, dest_group, DockSide::Right)
            .unwrap();
        assert_eq!(dest.group_count(), 2);
        assert_eq!(dest.active_tab().unwrap().id, docked_tab);

        let third = source
            .clone_tab_for_export(source.active_tab().unwrap().id)
            .unwrap();
        let (outer_tab, _) = dest
            .dock_external_tab_to_outer(third, DockSide::Bottom)
            .unwrap();
        assert_eq!(dest.group_count(), 3);
        assert_eq!(dest.active_tab().unwrap().id, outer_tab);

        let fourth = source
            .clone_tab_for_export(source.active_tab().unwrap().id)
            .unwrap();
        dest.dock_external_tab_to_outer(fourth, DockSide::Left)
            .unwrap();
        assert_eq!(dest.group_count(), MAX_PANES_PER_TAB);

        let fifth = source
            .clone_tab_for_export(source.active_tab().unwrap().id)
            .unwrap();
        assert_eq!(
            dest.dock_external_tab_to_group(fifth.clone(), dest_group, DockSide::Top),
            Err(WorkspaceError::PaneLimit)
        );
        assert_eq!(
            dest.dock_external_tab_to_outer(fifth, DockSide::Right),
            Err(WorkspaceError::PaneLimit)
        );
    }
}
