//! Per-pane navigation history: bounded back/forward stacks with an opaque selection
//! snapshot per location.

use std::path::PathBuf;

use crate::model::NavigationState;

use super::location::Location;

/// Maximum number of entries kept in each history stack.
pub const HISTORY_LIMIT: usize = 100;
/// Maximum number of entries shown by the history dropdown.
pub const HISTORY_MENU_LIMIT: usize = 25;

/// Selection and cursor state captured for one location.
///
/// The UI owns what it stores here; core only keeps it alongside the history entry so
/// Back/Forward can restore it when the location matches.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SelectionSnapshot {
    pub cursor: Option<PathBuf>,
    pub selected: Vec<PathBuf>,
}

/// One location in a history stack.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryEntry {
    pub location: Location,
    pub snapshot: Option<SelectionSnapshot>,
}

/// Per-pane navigation history.
///
/// The current location is stored separately from the two stacks. `navigate` always
/// truncates the forward stack; `back`/`forward` move entries between the stacks.
#[derive(Clone, Debug)]
pub struct History {
    current: Location,
    snapshot: Option<SelectionSnapshot>,
    back: Vec<HistoryEntry>,
    forward: Vec<HistoryEntry>,
    limit: usize,
}

impl History {
    pub fn new(current: impl Into<Location>) -> Self {
        Self::with_limit(current, HISTORY_LIMIT)
    }

    pub fn with_limit(current: impl Into<Location>, limit: usize) -> Self {
        Self {
            current: current.into().normalized(),
            snapshot: None,
            back: Vec::new(),
            forward: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Builds a history from the plain location stacks kept in the model.
    pub fn from_navigation_state(state: NavigationState) -> Self {
        let mut history = Self::new(state.current);
        let limit = history.limit;
        history.back = state
            .back
            .into_iter()
            .map(|location| HistoryEntry {
                location: location.normalized(),
                snapshot: None,
            })
            .collect();
        history.forward = state
            .forward
            .into_iter()
            .map(|location| HistoryEntry {
                location: location.normalized(),
                snapshot: None,
            })
            .collect();
        Self::trim(&mut history.back, limit);
        Self::trim(&mut history.forward, limit);
        history
    }

    /// Plain location stacks for the model (`NavigationState` keeps no snapshots).
    pub fn navigation_state(&self) -> NavigationState {
        NavigationState {
            current: self.current.clone(),
            back: self
                .back
                .iter()
                .map(|entry| entry.location.clone())
                .collect(),
            forward: self
                .forward
                .iter()
                .map(|entry| entry.location.clone())
                .collect(),
        }
    }

    pub fn current(&self) -> &Location {
        &self.current
    }

    pub fn selection_snapshot(&self) -> Option<&SelectionSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn set_selection_snapshot(&mut self, snapshot: SelectionSnapshot) {
        self.snapshot = Some(snapshot);
    }

    pub fn clear_selection_snapshot(&mut self) {
        self.snapshot = None;
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn back_entries(&self) -> &[HistoryEntry] {
        &self.back
    }

    pub fn forward_entries(&self) -> &[HistoryEntry] {
        &self.forward
    }

    /// Entries for the history dropdown: most recent first, capped at
    /// [`HISTORY_MENU_LIMIT`].
    pub fn menu(&self) -> Vec<&Location> {
        self.back
            .iter()
            .rev()
            .take(HISTORY_MENU_LIMIT)
            .map(|entry| &entry.location)
            .collect()
    }

    /// Navigates to `target`.
    ///
    /// Returns the previous location when the navigation happened, or `None` when the
    /// location is already current (refresh keeps both stacks and the forward history).
    /// `keep_selection_snapshot` attaches the current selection snapshot to the entry
    /// pushed onto the back stack so `back()` can restore it.
    pub fn navigate(
        &mut self,
        target: impl Into<Location>,
        keep_selection_snapshot: bool,
    ) -> Option<Location> {
        let next = target.into().normalized();
        if next == self.current {
            return None;
        }
        let snapshot = self.snapshot.take();
        let snapshot = if keep_selection_snapshot {
            snapshot
        } else {
            None
        };
        let previous = std::mem::replace(&mut self.current, next);
        self.back.push(HistoryEntry {
            location: previous.clone(),
            snapshot,
        });
        Self::trim(&mut self.back, self.limit);
        self.forward.clear();
        Some(previous)
    }

    /// Goes back one entry. Returns the new current location.
    pub fn back(&mut self) -> Option<Location> {
        let entry = self.back.pop()?;
        let current = std::mem::replace(&mut self.current, entry.location);
        self.forward.push(HistoryEntry {
            location: current,
            snapshot: self.snapshot.take(),
        });
        Self::trim(&mut self.forward, self.limit);
        self.snapshot = entry.snapshot;
        Some(self.current.clone())
    }

    /// Goes forward one entry. Returns the new current location.
    pub fn forward(&mut self) -> Option<Location> {
        let entry = self.forward.pop()?;
        let current = std::mem::replace(&mut self.current, entry.location);
        self.back.push(HistoryEntry {
            location: current,
            snapshot: self.snapshot.take(),
        });
        Self::trim(&mut self.back, self.limit);
        self.snapshot = entry.snapshot;
        Some(self.current.clone())
    }

    /// Navigates to the parent directory. Returns `None` at a filesystem root and on the
    /// home page.
    pub fn up(&mut self) -> Option<Location> {
        let parent = self.current.parent()?;
        self.navigate(parent, true)
    }

    fn trim(stack: &mut Vec<HistoryEntry>, limit: usize) {
        if stack.len() > limit {
            let excess = stack.len() - limit;
            stack.drain(..excess);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::path::normalize_path;
    use super::*;

    fn base() -> PathBuf {
        std::env::temp_dir().join("cajonera-history-tests")
    }

    fn root() -> PathBuf {
        #[cfg(unix)]
        {
            PathBuf::from("/")
        }
        #[cfg(windows)]
        {
            PathBuf::from("C:\\")
        }
    }

    #[test]
    fn back_restores_previous_path_and_forward_returns() {
        let a = base().join("a");
        let b = base().join("b");
        let mut history = History::new(&a);

        assert_eq!(history.navigate(&b, false), Some(normalize_path(&a).into()));
        assert_eq!(history.current(), normalize_path(&b).as_path());
        assert_eq!(history.back(), Some(normalize_path(&a).into()));
        assert_eq!(history.current(), normalize_path(&a).as_path());
        assert_eq!(history.forward(), Some(normalize_path(&b).into()));
    }

    #[test]
    fn navigating_after_back_truncates_forward() {
        let a = base().join("a");
        let b = base().join("b");
        let c = base().join("c");
        let mut history = History::new(&a);
        history.navigate(&b, false);
        history.back();
        assert!(history.can_forward());

        history.navigate(&c, false);
        assert!(!history.can_forward());
        assert_eq!(history.forward_len(), 0);
    }

    #[test]
    fn back_stack_is_limited_to_one_hundred() {
        let start = base();
        let mut history = History::new(&start);
        for index in 0..150 {
            history.navigate(start.join(index.to_string()), false);
        }
        assert_eq!(history.limit(), HISTORY_LIMIT);
        assert_eq!(history.back_len(), HISTORY_LIMIT);
        // The oldest 50 entries were dropped.
        assert_eq!(history.back_entries()[0].location, start.join("49"));
    }

    #[test]
    fn custom_limit_is_respected() {
        let start = base();
        let mut history = History::with_limit(&start, 3);
        for index in 0..5 {
            history.navigate(start.join(index.to_string()), false);
        }
        assert_eq!(history.back_len(), 3);
        assert_eq!(history.back_entries()[0].location, start.join("1"));
    }

    #[test]
    fn up_at_root_is_disabled() {
        let mut history = History::new(root());
        assert_eq!(history.up(), None);
        assert!(!history.can_back());
    }

    #[test]
    fn up_navigates_to_parent_and_back_returns() {
        let child = base().join("child");
        let mut history = History::new(&child);
        assert_eq!(history.up(), Some(normalize_path(&child).into()));
        assert_eq!(history.current(), base().as_path());
        assert_eq!(history.back(), Some(normalize_path(&child).into()));
    }

    #[test]
    fn histories_are_isolated_per_pane() {
        let a = base().join("a");
        let b = base().join("b");
        let mut left = History::new(&a);
        let right = History::new(&a);

        left.navigate(&b, false);
        assert!(left.can_back());
        assert!(!right.can_back());
        assert_eq!(right.current(), normalize_path(&a).as_path());
    }

    #[test]
    fn selection_snapshot_survives_back_when_kept() {
        let a = base().join("a");
        let b = base().join("b");
        let mut history = History::new(&a);
        let snapshot = SelectionSnapshot {
            cursor: Some(a.join("file")),
            selected: vec![a.join("file")],
        };
        history.set_selection_snapshot(snapshot.clone());

        history.navigate(&b, true);
        assert!(history.selection_snapshot().is_none());
        history.back();
        assert_eq!(history.selection_snapshot(), Some(&snapshot));
    }

    #[test]
    fn selection_snapshot_is_dropped_when_not_kept() {
        let a = base().join("a");
        let b = base().join("b");
        let mut history = History::new(&a);
        history.set_selection_snapshot(SelectionSnapshot::default());
        history.navigate(&b, false);
        history.back();
        assert!(history.selection_snapshot().is_none());
    }

    #[test]
    fn menu_lists_last_25_most_recent_first() {
        let start = base();
        let mut history = History::new(&start);
        for index in 0..30 {
            history.navigate(start.join(index.to_string()), false);
        }
        let menu = history.menu();
        assert_eq!(menu.len(), HISTORY_MENU_LIMIT);
        assert_eq!(*menu[0], start.join("28"));
        assert_eq!(*menu[24], start.join("4"));
    }

    #[test]
    fn home_is_one_more_stop_in_the_history() {
        let a = base().join("a");
        let mut history = History::new(Location::Home);
        assert_eq!(history.up(), None, "the home page has no parent");
        assert_eq!(history.navigate(Location::Home, false), None);

        history.navigate(&a, false);
        assert_eq!(history.back(), Some(Location::Home));
        assert_eq!(history.forward(), Some(a.clone().into()));
        history.navigate(Location::Home, false);
        assert!(history.current().is_home());
        assert_eq!(history.back(), Some(a.into()));

        let rebuilt = History::from_navigation_state(history.navigation_state());
        assert_eq!(rebuilt.back_entries()[0].location, Location::Home);
        assert_eq!(rebuilt.forward_entries()[0].location, Location::Home);
    }

    #[test]
    fn navigate_normalizes_the_destination() {
        let start = base();
        let mut history = History::new(&start);
        history.navigate(start.join("a").join("..").join("b"), false);
        assert_eq!(history.current(), start.join("b").as_path());
    }

    #[test]
    fn navigating_to_current_path_is_a_no_op() {
        let start = base();
        let mut history = History::new(&start);
        history.navigate(start.join("a"), false);
        history.back();
        let forward_before = history.forward_len();
        assert_eq!(history.navigate(&start, false), None);
        assert_eq!(history.forward_len(), forward_before);
        assert_eq!(history.back_len(), 0);
    }

    #[test]
    fn navigation_state_roundtrip_keeps_paths() {
        let start = base();
        let mut history = History::new(&start);
        history.navigate(start.join("a"), false);
        history.navigate(start.join("b"), false);
        history.back();
        let state = history.navigation_state();
        let rebuilt = History::from_navigation_state(state);
        assert_eq!(rebuilt.current(), history.current());
        assert_eq!(rebuilt.back_len(), history.back_len());
        assert_eq!(rebuilt.forward_len(), history.forward_len());
    }

    #[test]
    fn forward_stack_is_trimmed_to_the_limit() {
        let start = base();
        let mut state = NavigationState::new(start.clone());
        state.forward = (0..150)
            .map(|index| start.join(index.to_string()).into())
            .collect();
        let history = History::from_navigation_state(state);
        assert_eq!(history.forward_len(), HISTORY_LIMIT);
        assert_eq!(history.forward_entries()[0].location, start.join("50"));
    }

    #[test]
    fn menu_after_back_excludes_the_forward_location() {
        let start = base();
        let mut history = History::new(&start);
        history.navigate(start.join("a"), false);
        history.navigate(start.join("b"), false);
        history.back();
        let menu = history.menu();
        assert_eq!(menu, vec![&Location::from(start)]);
    }

    #[test]
    fn forward_restores_the_selection_snapshot() {
        let a = base().join("a");
        let b = base().join("b");
        let mut history = History::new(&a);
        history.navigate(b.clone(), false);
        let snapshot = SelectionSnapshot {
            cursor: Some(b.join("file")),
            selected: vec![b.join("file")],
        };
        history.set_selection_snapshot(snapshot.clone());
        history.back();
        assert!(history.selection_snapshot().is_none());
        history.forward();
        assert_eq!(history.selection_snapshot(), Some(&snapshot));
    }

    #[test]
    fn navigating_to_the_same_path_keeps_the_selection_snapshot() {
        let a = base().join("a");
        let mut history = History::new(&a);
        let snapshot = SelectionSnapshot {
            cursor: Some(a.join("file")),
            selected: vec![a.join("file")],
        };
        history.set_selection_snapshot(snapshot.clone());
        assert_eq!(history.navigate(a, true), None);
        assert_eq!(history.selection_snapshot(), Some(&snapshot));
        assert!(!history.can_back());
        assert!(!history.can_forward());
    }
}
