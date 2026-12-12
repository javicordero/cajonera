//! Live tab/pane workspace: tab operations and a two-pane split tree.
//!
//! The workspace owns the layout only. Directory contents live in `PaneState.dir` and are
//! filled by the listing layer; this module never reads a directory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::ids::{Generation, PaneId, TabId};
use crate::model::{
    DirStats, DirectoryModel, ListingState, NavigationState, PaneNode, PaneState, SortSpec,
    SplitAxis, TabState, ViewMode,
};
use crate::nav::normalize_path;

/// v1 splits a tab into at most two panes.
pub const MAX_PANES_PER_TAB: usize = 2;
pub const MIN_SPLIT_RATIO: f32 = 0.1;
pub const MAX_SPLIT_RATIO: f32 = 0.9;
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;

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

pub(crate) fn empty_directory_model(path: PathBuf) -> DirectoryModel {
    DirectoryModel {
        path,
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

pub(crate) fn new_pane(id: PaneId, path: PathBuf, view: ViewMode) -> PaneState {
    PaneState {
        id,
        nav: NavigationState::new(path.clone()),
        dir: empty_directory_model(path),
        view,
        cursor: None,
    }
}

/// Tabs and panes of one window.
#[derive(Clone, Debug)]
pub struct Workspace {
    tabs: Vec<TabState>,
    active_tab: usize,
    next_tab_id: u32,
    next_pane_id: u32,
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
        }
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

    /// Opens a single-pane tab at `path` and activates it.
    pub fn open_tab(&mut self, path: impl AsRef<Path>, view: ViewMode) -> TabId {
        let pane_id = self.alloc_pane_id();
        let tab_id = self.alloc_tab_id();
        let path = normalize_path(path.as_ref());
        let pane = new_pane(pane_id, path.clone(), view);
        let tab = TabState {
            id: tab_id,
            title: tab_title_for_path(&path),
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
        if self.tabs.is_empty() {
            self.active_tab = 0;
        } else if index < self.active_tab {
            self.active_tab -= 1;
        } else if index == self.active_tab {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        }
        Some(removed)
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

    /// Splits the active pane in two (max two panes per tab) and focuses the new pane.
    pub fn split_active(
        &mut self,
        axis: SplitAxis,
        ratio: f32,
        path: impl AsRef<Path>,
        view: ViewMode,
    ) -> Result<PaneId, WorkspaceError> {
        if self.tabs.is_empty() {
            return Err(WorkspaceError::NoActiveTab);
        }
        if pane_count(&self.tabs[self.active_tab].root) >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::PaneLimit);
        }
        let active = self.tabs[self.active_tab].active_pane;
        let path = normalize_path(path.as_ref());
        let pane_id = self.alloc_pane_id();
        let tab = &mut self.tabs[self.active_tab];
        let old = match &tab.root {
            PaneNode::Leaf(pane) if pane.id == active => pane.as_ref().clone(),
            _ => return Err(WorkspaceError::PaneNotFound(active)),
        };
        let new_pane = new_pane(pane_id, path.clone(), view);
        tab.root = PaneNode::Split {
            axis,
            ratio: clamp_ratio(ratio),
            first: Box::new(PaneNode::Leaf(Box::new(old))),
            second: Box::new(PaneNode::Leaf(Box::new(new_pane))),
        };
        tab.active_pane = pane_id;
        tab.title = tab_title_for_path(&path);
        Ok(pane_id)
    }

    /// Closes the split, keeping the focused pane. Returns the kept pane id.
    pub fn close_split_active(&mut self) -> Option<PaneId> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        let active = tab.active_pane;
        let kept = match &tab.root {
            PaneNode::Split { first, second, .. } => {
                if contains_pane(first, active) {
                    first.as_ref().clone()
                } else if contains_pane(second, active) {
                    second.as_ref().clone()
                } else {
                    return None;
                }
            }
            PaneNode::Leaf(_) => return None,
        };
        tab.root = kept;
        Some(active)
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

    /// Flips horizontal/vertical for the active tab's split.
    pub fn toggle_orientation_active(&mut self) -> Option<SplitAxis> {
        let tab = self.tabs.get_mut(self.active_tab)?;
        match &mut tab.root {
            PaneNode::Split { axis, .. } => {
                *axis = match *axis {
                    SplitAxis::Horizontal => SplitAxis::Vertical,
                    SplitAxis::Vertical => SplitAxis::Horizontal,
                };
                Some(*axis)
            }
            PaneNode::Leaf(_) => None,
        }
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
    /// tab title. Returns the previous path.
    ///
    /// The directory model is superseded: entries and their path index are cleared, the
    /// state goes back to `Loading` and `generation` tags the new listing, so a stale
    /// batch from the old location is dropped by the UI.
    pub fn navigate_active_pane(
        &mut self,
        path: impl AsRef<Path>,
        generation: Generation,
    ) -> Option<PathBuf> {
        let active = self.tabs.get(self.active_tab)?.active_pane;
        let tab = self.tabs.get_mut(self.active_tab)?;
        let path = normalize_path(path.as_ref());
        let (previous, title) = {
            let pane = find_pane_mut(&mut tab.root, active)?;
            let previous = std::mem::replace(&mut pane.nav.current, path.clone());
            pane.dir.path = path;
            pane.dir.entries.clear();
            pane.dir.by_path.clear();
            pane.dir.stats = DirStats::default();
            pane.dir.error = None;
            pane.dir.state = ListingState::Loading;
            pane.dir.generation = generation;
            let title = tab_title_for_path(&pane.nav.current);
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
                tab.title = tab_title_for_path(&pane.nav.current);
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
    fn split_creates_second_pane_and_focuses_it() {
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
        assert_eq!(pane.dir.path, home.path());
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
}
