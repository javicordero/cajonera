//! Session restore: validate a parsed snapshot against the filesystem and rebuild the
//! workspace.
//!
//! Restore validates local pane paths without listing directories. Network and
//! automount paths remain unopened until the user explicitly opens them. Every adjustment
//! is reported as a [`RestoreIssue`] instead of failing the whole session.
//!
//! Schema policy: schema v2 is the native per-panel tab format; schema v1 files from
//! earlier versions are migrated losslessly in [`migrate_snapshot`]. Newer schemas are
//! never reinterpreted.

use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ids::{GroupId, PaneId, TabId};
use crate::model::{
    GroupSnapshot, PaneGroup, PaneGroupSnapshot, PaneNode, PaneSnapshot, SessionSnapshot,
    SidebarSnapshot, SplitAxis, TabLeafSnapshot, TabSnapshot, TabState, ViewMode, WindowGeometry,
};
use crate::nav::{Location, normalize_path};

use super::snapshot::{DEFAULT_SIDEBAR_WIDTH, ScreenBounds, sanitize_geometry, sanitize_sidebar};
use super::store::{SessionError, snapshot_from_toml};
use super::workspace::{
    MAX_PANES_PER_TAB, Workspace, clamp_ratio, find_group, group_leaves, new_pane, tab_title,
};

/// Deepest split nesting restore walks before giving up on a branch.
const MAX_RESTORE_DEPTH: usize = 16;

/// Whether `general.session_restore` asks for the previous session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRestoreMode {
    /// Restore the previous session.
    #[default]
    Last,
    /// A single tab at Home, which [`RestoreOutcome::start_at`] can send elsewhere.
    Home,
}

/// One problem found while restoring. `Display` gives the toast-ready sentence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RestoreIssue {
    Corrupt {
        reason: String,
    },
    UnsupportedSchema {
        found: u32,
    },
    MissingPath {
        tab: usize,
        original: PathBuf,
        replacement: PathBuf,
    },
    /// Keep a network path without opening it during startup.
    DeferredNetwork {
        tab: usize,
        original: PathBuf,
    },
    /// A hand-edited snapshot had more panels than allowed; only the focused one survived.
    PaneLimit {
        tab: usize,
        found: usize,
    },
    /// Home is on a network or automount path and was not opened automatically.
    DeferredHome {
        home: PathBuf,
        replacement: Option<PathBuf>,
    },
    /// Home no longer exists; restore opened its nearest existing ancestor instead.
    HomeMissing {
        home: PathBuf,
        replacement: Option<PathBuf>,
    },
    DroppedTab {
        index: usize,
    },
    NoTabs,
}

impl fmt::Display for RestoreIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RestoreIssue::Corrupt { reason } => {
                write!(f, "session file was corrupt ({reason}); opened Home")
            }
            RestoreIssue::UnsupportedSchema { found } => {
                write!(f, "session schema {found} is not supported; opened Home")
            }
            RestoreIssue::MissingPath {
                original,
                replacement,
                ..
            } => write!(
                f,
                "{} no longer exists; opened {}",
                original.display(),
                replacement.display()
            ),
            RestoreIssue::DeferredNetwork { original, .. } => write!(
                f,
                "{} was not opened automatically; select Retry to open it",
                original.display()
            ),
            RestoreIssue::PaneLimit { tab, found } => write!(
                f,
                "tab {} had {found} panes; kept the focused pane (max {MAX_PANES_PER_TAB})",
                tab + 1
            ),
            RestoreIssue::DeferredHome { home, replacement } => write!(
                f,
                "Home {} was not opened automatically; using {}",
                home.display(),
                replacement
                    .as_deref()
                    .map_or_else(|| "no folder".to_owned(), |p| p.display().to_string())
            ),
            RestoreIssue::HomeMissing { home, replacement } => match replacement {
                Some(replacement) => write!(
                    f,
                    "Home {} is missing; opened {}",
                    home.display(),
                    replacement.display()
                ),
                None => write!(
                    f,
                    "Home {} is missing and no usable directory was found",
                    home.display()
                ),
            },
            RestoreIssue::DroppedTab { index } => {
                write!(f, "tab {} could not be restored", index + 1)
            }
            RestoreIssue::NoTabs => write!(f, "session had no restorable tabs; opened Home"),
        }
    }
}

/// Result of a restore: the workspace plus geometry and what had to be adjusted.
#[derive(Clone, Debug)]
pub struct RestoreOutcome {
    pub workspace: Workspace,
    pub window: WindowGeometry,
    pub sidebar: SidebarSnapshot,
    pub report: Vec<RestoreIssue>,
}

impl RestoreOutcome {
    /// True when at least one location had to be remapped or dropped.
    pub fn has_warnings(&self) -> bool {
        !self.report.is_empty()
    }

    /// Replaces the tabs with a single one at `location`. A folder follows the rules of a
    /// restored pane: a network one is not opened yet, and a missing one gives way to its
    /// nearest existing ancestor. When there is none, the tabs stay as they were.
    pub fn start_at(&mut self, location: Location, home: &Path) {
        let mut report = Vec::new();
        let location = match location {
            Location::Folder(path) => {
                match resolve_restore_path(&path, &normalize_path(home), 0, &mut report) {
                    Some(path) => Location::Folder(path),
                    None => return,
                }
            }
            other => other,
        };
        // Home is not what opens, so its problems do not matter.
        self.report.retain(|issue| {
            !matches!(
                issue,
                RestoreIssue::HomeMissing { .. } | RestoreIssue::DeferredHome { .. }
            )
        });
        self.report.extend(report);
        self.workspace = Workspace::new();
        self.workspace.open_tab(location, ViewMode::Details);
    }
}

/// Restores a parsed snapshot without knowledge of the screen.
pub fn restore(
    snapshot: &SessionSnapshot,
    mode: SessionRestoreMode,
    home: &Path,
) -> RestoreOutcome {
    restore_with_screen(snapshot, mode, home, None)
}

/// Restores a parsed snapshot, clamping the window into `screen` when it is known.
pub fn restore_with_screen(
    snapshot: &SessionSnapshot,
    mode: SessionRestoreMode,
    home: &Path,
    screen: Option<ScreenBounds>,
) -> RestoreOutcome {
    let home = normalize_path(home);
    let window = sanitize_geometry(snapshot.window, screen);
    let sidebar = sanitize_sidebar(snapshot.sidebar.clone());
    let mut report = Vec::new();

    if mode == SessionRestoreMode::Home {
        return home_outcome(&home, window, sidebar, report);
    }
    let snapshot = match migrate_snapshot(snapshot) {
        Ok(snapshot) => snapshot,
        Err(issue) => {
            report.push(issue);
            return home_outcome(&home, window, sidebar, report);
        }
    };
    let Some(layout) = snapshot.layout.as_ref() else {
        report.push(RestoreIssue::NoTabs);
        return home_outcome(&home, window, sidebar, report);
    };

    let mut next_group = 1u32;
    let mut next_tab = 1u32;
    let mut next_pane = 1u32;
    let mut tab_counter = 0usize;
    let Some(mut root) = restore_group_node(
        layout,
        &home,
        &mut report,
        &mut next_group,
        &mut next_tab,
        &mut next_pane,
        &mut tab_counter,
        0,
    ) else {
        report.push(RestoreIssue::NoTabs);
        return home_outcome(&home, window, sidebar, report);
    };
    let leaves = group_leaves(&root);
    if leaves.is_empty() {
        report.push(RestoreIssue::NoTabs);
        return home_outcome(&home, window, sidebar, report);
    }
    let active_index = snapshot.active_group.min(leaves.len() - 1);
    let active_group = leaves[active_index];
    if leaves.len() > MAX_PANES_PER_TAB {
        let Some(focused) = find_group(&root, active_group).cloned() else {
            report.push(RestoreIssue::NoTabs);
            return home_outcome(&home, window, sidebar, report);
        };
        root = PaneNode::Leaf(Box::new(focused));
        report.push(RestoreIssue::PaneLimit {
            tab: 0,
            found: leaves.len(),
        });
    }

    RestoreOutcome {
        workspace: Workspace::from_root(root, active_group),
        window,
        sidebar,
        report,
    }
}

/// Parses TOML and restores it, falling back to Home with a notice when it is corrupt.
/// `None` means no session file (first launch): Home without a notice.
pub fn restore_from_toml(
    text: Option<&str>,
    mode: SessionRestoreMode,
    home: &Path,
) -> RestoreOutcome {
    let home = normalize_path(home);
    let Some(text) = text else {
        return home_outcome(
            &home,
            sanitize_geometry(WindowGeometry::default(), None),
            default_sidebar(),
            Vec::new(),
        );
    };
    match snapshot_from_toml(text) {
        Ok(snapshot) => restore(&snapshot, mode, home.as_path()),
        Err(error) => match salvage_snapshot(text) {
            Salvage::Recovered { snapshot, dropped } => {
                let recovered = snapshot_tab_count(&snapshot);
                let total = recovered + dropped;
                let mut outcome = restore(&snapshot, mode, home.as_path());
                outcome.report.insert(
                    0,
                    RestoreIssue::Corrupt {
                        reason: format!(
                            "{}; recovered {} of {total} tabs",
                            corrupt_reason(&error),
                            recovered
                        ),
                    },
                );
                outcome
            }
            Salvage::Unsupported { found } => home_outcome(
                &home,
                sanitize_geometry(WindowGeometry::default(), None),
                default_sidebar(),
                vec![RestoreIssue::UnsupportedSchema { found }],
            ),
            Salvage::Failed => home_outcome(
                &home,
                sanitize_geometry(WindowGeometry::default(), None),
                default_sidebar(),
                vec![RestoreIssue::Corrupt {
                    reason: corrupt_reason(&error),
                }],
            ),
        },
    }
}

fn snapshot_tab_count(snapshot: &SessionSnapshot) -> usize {
    if let Some(layout) = &snapshot.layout {
        count_group_snapshot_tabs(layout)
    } else {
        snapshot.tabs.len()
    }
}

fn count_group_snapshot_tabs(node: &GroupSnapshot) -> usize {
    match node {
        GroupSnapshot::Leaf(group) => group.tabs.len(),
        GroupSnapshot::Split { first, second, .. } => {
            count_group_snapshot_tabs(first) + count_group_snapshot_tabs(second)
        }
    }
}

/// The parse error without the `corrupt session file:` prefix (the issue adds context).
fn corrupt_reason(error: &SessionError) -> String {
    match error {
        SessionError::Corrupt(reason) => reason.clone(),
        other => other.to_string(),
    }
}

/// Brings an older snapshot up to the current schema.
///
/// Schema 1 (one shared tab bar, splits inside tabs) migrates losslessly to schema 2
/// (per-panel tab strips): the active tab's split tree becomes the window layout and
/// any other tabs are preserved in the focused panel's strip.
fn migrate_snapshot<'a>(
    snapshot: &'a SessionSnapshot,
) -> Result<Cow<'a, SessionSnapshot>, RestoreIssue> {
    match snapshot.schema {
        SessionSnapshot::SCHEMA => {
            if snapshot.layout.is_some() || snapshot.tabs.is_empty() {
                Ok(Cow::Borrowed(snapshot))
            } else {
                Ok(Cow::Owned(migrate_v1_to_v2(snapshot)))
            }
        }
        1 => Ok(Cow::Owned(migrate_v1_to_v2(snapshot))),
        found => Err(RestoreIssue::UnsupportedSchema { found }),
    }
}

fn migrate_v1_to_v2(v1: &SessionSnapshot) -> SessionSnapshot {
    if v1.tabs.is_empty() {
        return SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: v1.window,
            sidebar: v1.sidebar.clone(),
            layout: None,
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        };
    }

    let active_tab = v1.active_tab.min(v1.tabs.len() - 1);
    let primary = &v1.tabs[active_tab];
    let primary_leaves = count_v1_leaves(&primary.root);
    let active_group = if primary_leaves == 0 {
        0
    } else {
        primary.active_pane.min(primary_leaves - 1)
    };

    let mut before_tabs = Vec::new();
    for tab in &v1.tabs[..active_tab] {
        flatten_v1_tab_leaves(tab, &mut before_tabs, 0);
    }
    let mut after_tabs = Vec::new();
    for tab in &v1.tabs[active_tab + 1..] {
        flatten_v1_tab_leaves(tab, &mut after_tabs, 0);
    }

    let mut leaf_cursor = 0usize;
    let layout = convert_v1_pane_node(
        &primary.root,
        active_group,
        &mut leaf_cursor,
        &mut before_tabs,
        &mut after_tabs,
        0,
    );

    SessionSnapshot {
        schema: SessionSnapshot::SCHEMA,
        windows: Vec::new(),
        window: v1.window,
        sidebar: v1.sidebar.clone(),
        layout,
        active_group,
        tabs: Vec::new(),
        active_tab: 0,
    }
}

fn count_v1_leaves(node: &PaneSnapshot) -> usize {
    fn inner(node: &PaneSnapshot, depth: usize) -> usize {
        if depth > MAX_RESTORE_DEPTH {
            return 0;
        }
        match node {
            PaneSnapshot::Leaf(_) => 1,
            PaneSnapshot::Split { first, second, .. } => {
                inner(first, depth + 1) + inner(second, depth + 1)
            }
        }
    }
    inner(node, 0)
}

fn flatten_v1_tab_leaves(tab: &TabSnapshot, out: &mut Vec<TabLeafSnapshot>, depth: usize) {
    fn walk(node: &PaneSnapshot, out: &mut Vec<TabLeafSnapshot>, depth: usize) {
        if depth > MAX_RESTORE_DEPTH {
            return;
        }
        match node {
            PaneSnapshot::Leaf(leaf) => {
                let title = if leaf.home {
                    String::new()
                } else {
                    super::workspace::tab_title_for_path(&leaf.path)
                };
                out.push(TabLeafSnapshot {
                    title,
                    pane: leaf.clone(),
                });
            }
            PaneSnapshot::Split { first, second, .. } => {
                walk(first, out, depth + 1);
                walk(second, out, depth + 1);
            }
        }
    }
    walk(&tab.root, out, depth);
}

fn convert_v1_pane_node(
    node: &PaneSnapshot,
    active_group: usize,
    leaf_cursor: &mut usize,
    before_tabs: &mut Vec<TabLeafSnapshot>,
    after_tabs: &mut Vec<TabLeafSnapshot>,
    depth: usize,
) -> Option<GroupSnapshot> {
    if depth > MAX_RESTORE_DEPTH {
        return None;
    }
    match node {
        PaneSnapshot::Leaf(leaf) => {
            let my_index = *leaf_cursor;
            *leaf_cursor += 1;
            let title = if leaf.home {
                String::new()
            } else {
                super::workspace::tab_title_for_path(&leaf.path)
            };
            let current = TabLeafSnapshot {
                title,
                pane: leaf.clone(),
            };
            if my_index == active_group {
                let mut tabs = std::mem::take(before_tabs);
                let active_tab = tabs.len();
                tabs.push(current);
                tabs.extend(std::mem::take(after_tabs));
                Some(GroupSnapshot::Leaf(PaneGroupSnapshot { tabs, active_tab }))
            } else {
                Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                    tabs: vec![current],
                    active_tab: 0,
                }))
            }
        }
        PaneSnapshot::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = convert_v1_pane_node(
                first,
                active_group,
                leaf_cursor,
                before_tabs,
                after_tabs,
                depth + 1,
            );
            let second = convert_v1_pane_node(
                second,
                active_group,
                leaf_cursor,
                before_tabs,
                after_tabs,
                depth + 1,
            );
            match (first, second) {
                (Some(first), Some(second)) => Some(GroupSnapshot::Split {
                    axis: *axis,
                    ratio: clamp_ratio(*ratio),
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            }
        }
    }
}

/// Best-effort recovery of a session whose TOML is not fully valid.
enum Salvage {
    /// The schema matched and at least one tab decoded; `dropped` tabs were discarded.
    Recovered {
        snapshot: SessionSnapshot,
        dropped: usize,
    },
    /// The document declares another schema; never guess across versions.
    Unsupported { found: u32 },
    /// Not even one tab could be recovered.
    Failed,
}

fn salvage_snapshot(text: &str) -> Salvage {
    let Ok(document) = text.parse::<toml::Table>() else {
        return Salvage::Failed;
    };
    let Some(schema) = document.get("schema").and_then(toml::Value::as_integer) else {
        return Salvage::Failed;
    };
    let supported = i64::from(SessionSnapshot::SCHEMA);
    if !(1..=supported).contains(&schema) {
        return Salvage::Unsupported {
            found: u32::try_from(schema).unwrap_or(u32::MAX),
        };
    }
    let window = document
        .get("window")
        .and_then(|value| value.clone().try_into::<WindowGeometry>().ok())
        .unwrap_or_default();
    let sidebar = document
        .get("sidebar")
        .and_then(|value| value.clone().try_into::<SidebarSnapshot>().ok())
        .unwrap_or_else(default_sidebar);

    if let Some(layout_val) = document.get("layout") {
        let mut dropped = 0usize;
        if let Some(layout) = salvage_group_value(layout_val, &mut dropped, 0) {
            let active_group = document
                .get("active_group")
                .and_then(toml::Value::as_integer)
                .and_then(|value| usize::try_from(value).ok())
                .unwrap_or(0);
            return Salvage::Recovered {
                snapshot: SessionSnapshot {
                    schema: SessionSnapshot::SCHEMA,
                    windows: Vec::new(),
                    window,
                    sidebar,
                    layout: Some(layout),
                    active_group,
                    tabs: Vec::new(),
                    active_tab: 0,
                },
                dropped,
            };
        }
    }

    let mut salvaged = Vec::new();
    let mut dropped = 0;
    if let Some(tabs) = document.get("tabs").and_then(toml::Value::as_array) {
        for tab in tabs {
            match tab.clone().try_into::<TabSnapshot>() {
                Ok(tab) => salvaged.push(tab),
                Err(_) => dropped += 1,
            }
        }
    }
    if salvaged.is_empty() {
        return Salvage::Failed;
    }
    let active_tab = document
        .get("active_tab")
        .and_then(toml::Value::as_integer)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0);
    Salvage::Recovered {
        snapshot: SessionSnapshot {
            schema: 1,
            windows: Vec::new(),
            window,
            sidebar,
            layout: None,
            active_group: 0,
            tabs: salvaged,
            active_tab,
        },
        dropped,
    }
}

fn salvage_group_value(
    value: &toml::Value,
    dropped: &mut usize,
    depth: usize,
) -> Option<GroupSnapshot> {
    if depth > MAX_RESTORE_DEPTH {
        return None;
    }
    let table = value.as_table()?;
    if let Some(leaf) = table.get("Leaf").and_then(toml::Value::as_table) {
        let mut tabs = Vec::new();
        if let Some(raw_tabs) = leaf.get("tabs").and_then(toml::Value::as_array) {
            for item in raw_tabs {
                match item.clone().try_into::<TabLeafSnapshot>() {
                    Ok(tab) => tabs.push(tab),
                    Err(_) => *dropped += 1,
                }
            }
        }
        if tabs.is_empty() {
            return None;
        }
        let active_tab = leaf
            .get("active_tab")
            .and_then(toml::Value::as_integer)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        return Some(GroupSnapshot::Leaf(PaneGroupSnapshot { tabs, active_tab }));
    }
    if let Some(split) = table.get("Split").and_then(toml::Value::as_table) {
        let axis = split
            .get("axis")
            .and_then(|v| v.clone().try_into::<SplitAxis>().ok())
            .unwrap_or(SplitAxis::Horizontal);
        let ratio = split
            .get("ratio")
            .and_then(toml::Value::as_float)
            .map_or(0.5, |v| clamp_ratio(v as f32));
        let first = split
            .get("first")
            .and_then(|v| salvage_group_value(v, dropped, depth + 1));
        let second = split
            .get("second")
            .and_then(|v| salvage_group_value(v, dropped, depth + 1));
        return match (first, second) {
            (Some(first), Some(second)) => Some(GroupSnapshot::Split {
                axis,
                ratio,
                first: Box::new(first),
                second: Box::new(second),
            }),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        };
    }
    None
}

fn default_sidebar() -> SidebarSnapshot {
    SidebarSnapshot {
        width: DEFAULT_SIDEBAR_WIDTH,
        visible: true,
    }
}

fn home_outcome(
    home: &Path,
    window: WindowGeometry,
    sidebar: SidebarSnapshot,
    mut report: Vec<RestoreIssue>,
) -> RestoreOutcome {
    let resolved = resolve_home(home, &mut report);
    let mut workspace = Workspace::new();
    if let Some(directory) = resolved {
        workspace.open_tab(directory, ViewMode::Details);
    }
    RestoreOutcome {
        workspace,
        window,
        sidebar,
        report,
    }
}

/// Home itself, its nearest existing ancestor, or the current directory, reporting when
/// Home had to be replaced.
fn safe_nearest_existing_dir(path: &Path) -> Option<PathBuf> {
    normalize_path(path)
        .ancestors()
        .find(|candidate| !crate::mounts::is_network_or_automount(candidate) && candidate.is_dir())
        .map(Path::to_path_buf)
}

fn resolve_home(home: &Path, report: &mut Vec<RestoreIssue>) -> Option<PathBuf> {
    let deferred = crate::mounts::is_network_or_automount(home);
    if !deferred && home.is_dir() {
        return Some(home.to_path_buf());
    }
    let replacement = safe_nearest_existing_dir(home).or_else(|| {
        std::env::current_dir().ok().filter(|directory| {
            !crate::mounts::is_network_or_automount(directory) && directory.is_dir()
        })
    });
    if deferred {
        report.push(RestoreIssue::DeferredHome {
            home: home.to_path_buf(),
            replacement: replacement.clone(),
        });
    } else {
        report.push(RestoreIssue::HomeMissing {
            home: home.to_path_buf(),
            replacement: replacement.clone(),
        });
    }
    replacement
}

#[allow(clippy::too_many_arguments)]
fn restore_group_node(
    snapshot: &GroupSnapshot,
    home: &Path,
    report: &mut Vec<RestoreIssue>,
    next_group: &mut u32,
    next_tab: &mut u32,
    next_pane: &mut u32,
    tab_counter: &mut usize,
    depth: usize,
) -> Option<PaneNode> {
    if depth > MAX_RESTORE_DEPTH {
        return None;
    }
    match snapshot {
        GroupSnapshot::Leaf(group_snap) => {
            let mut tabs = Vec::new();
            let mut active_tab = 0usize;
            for (local_index, tab_snap) in group_snap.tabs.iter().enumerate() {
                let global_index = *tab_counter;
                *tab_counter += 1;
                match restore_tab_leaf(tab_snap, global_index, home, report, next_tab, next_pane) {
                    Some(tab) => {
                        if local_index == group_snap.active_tab {
                            active_tab = tabs.len();
                        }
                        tabs.push(tab);
                    }
                    None => report.push(RestoreIssue::DroppedTab {
                        index: global_index,
                    }),
                }
            }
            if tabs.is_empty() {
                return None;
            }
            let id = GroupId(*next_group);
            *next_group = next_group.saturating_add(1);
            let active_tab = active_tab.min(tabs.len() - 1);
            Some(PaneNode::Leaf(Box::new(PaneGroup {
                id,
                tabs,
                active_tab,
            })))
        }
        GroupSnapshot::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = restore_group_node(
                first,
                home,
                report,
                next_group,
                next_tab,
                next_pane,
                tab_counter,
                depth + 1,
            );
            let second = restore_group_node(
                second,
                home,
                report,
                next_group,
                next_tab,
                next_pane,
                tab_counter,
                depth + 1,
            );
            combine_split(first, second, *axis, *ratio)
        }
    }
}

pub(crate) fn restore_tab_leaf(
    tab: &TabLeafSnapshot,
    tab_index: usize,
    home: &Path,
    report: &mut Vec<RestoreIssue>,
    next_tab: &mut u32,
    next_pane: &mut u32,
) -> Option<TabState> {
    let leaf = &tab.pane;
    let resolved = if leaf.home {
        Location::Home
    } else {
        resolve_restore_path(&leaf.path, home, tab_index, report)?.into()
    };
    let pane_id = PaneId(*next_pane);
    *next_pane = next_pane.saturating_add(1);
    let mut pane = new_pane(pane_id, resolved, leaf.view);
    pane.dir.sort = leaf.sort;
    pane.dir.show_hidden = leaf.show_hidden;

    let id = TabId(*next_tab);
    *next_tab = next_tab.saturating_add(1);
    let title = tab_title(&pane.nav.current);
    Some(TabState { id, title, pane })
}

/// Joins both sides of a split, collapsing to the surviving side when one failed.
fn combine_split(
    first: Option<PaneNode>,
    second: Option<PaneNode>,
    axis: SplitAxis,
    ratio: f32,
) -> Option<PaneNode> {
    match (first, second) {
        (Some(first), Some(second)) => Some(PaneNode::Split {
            axis,
            ratio: clamp_ratio(ratio),
            first: Box::new(first),
            second: Box::new(second),
        }),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => None,
    }
}

fn resolve_restore_path(
    path: &Path,
    home: &Path,
    tab_index: usize,
    report: &mut Vec<RestoreIssue>,
) -> Option<PathBuf> {
    let normalized = normalize_path(path);
    let deferred = crate::mounts::is_network_or_automount(&normalized);
    resolve_restore_path_classified(normalized, home, tab_index, report, deferred)
}

fn resolve_restore_path_classified(
    normalized: PathBuf,
    home: &Path,
    tab_index: usize,
    report: &mut Vec<RestoreIssue>,
    deferred: bool,
) -> Option<PathBuf> {
    if deferred {
        report.push(RestoreIssue::DeferredNetwork {
            tab: tab_index,
            original: normalized.clone(),
        });
        return Some(normalized);
    }
    if normalized.is_dir() {
        return Some(normalized);
    }
    let fallback = safe_nearest_existing_dir(&normalized).or_else(|| {
        (!crate::mounts::is_network_or_automount(home) && home.is_dir()).then(|| home.to_path_buf())
    });
    match fallback {
        Some(replacement) => {
            report.push(RestoreIssue::MissingPath {
                tab: tab_index,
                original: normalized,
                replacement: replacement.clone(),
            });
            Some(replacement)
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PaneLeafSnapshot, SortBy, SortSpec};
    use crate::session::store::snapshot_to_toml;
    use crate::session::workspace::{find_pane, pane_leaves};

    fn leaf_tab(path: &Path) -> TabLeafSnapshot {
        TabLeafSnapshot {
            title: "tab".to_owned(),
            pane: PaneLeafSnapshot {
                path: path.to_path_buf(),
                view: ViewMode::Details,
                sort: SortSpec::default(),
                home: false,
                show_hidden: false,
            },
        }
    }

    fn leaf_group(path: &Path) -> GroupSnapshot {
        GroupSnapshot::Leaf(PaneGroupSnapshot {
            tabs: vec![leaf_tab(path)],
            active_tab: 0,
        })
    }

    fn one_tab_snapshot(path: &Path) -> SessionSnapshot {
        SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(leaf_group(path)),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        }
    }

    /// Builds a TOML document where the second tab is deliberately invalid.
    fn document_with_one_bad_tab(home: &Path, schema: i64) -> String {
        let good = leaf_tab(home);
        let mut leaf = toml::Table::new();
        leaf.insert("active_tab".to_owned(), toml::Value::Integer(5));
        leaf.insert(
            "tabs".to_owned(),
            toml::Value::Array(vec![
                toml::Value::try_from(good).unwrap(),
                toml::Value::String("not a tab".to_owned()),
            ]),
        );
        let mut layout = toml::Table::new();
        layout.insert("Leaf".to_owned(), toml::Value::Table(leaf));

        let mut document = toml::Table::new();
        document.insert("schema".to_owned(), toml::Value::Integer(schema));
        document.insert(
            "window".to_owned(),
            toml::Value::try_from(WindowGeometry::default()).unwrap(),
        );
        document.insert(
            "sidebar".to_owned(),
            toml::Value::try_from(SidebarSnapshot {
                width: 240.0,
                visible: true,
            })
            .unwrap(),
        );
        document.insert("layout".to_owned(), toml::Value::Table(layout));
        toml::to_string(&document).unwrap()
    }

    #[test]
    fn deferred_network_session_path_is_preserved_without_metadata_access() {
        let path = PathBuf::from("/nonexistent-network-location/child");
        let mut report = Vec::new();
        let result =
            resolve_restore_path_classified(path.clone(), Path::new("/"), 0, &mut report, true);
        assert_eq!(result, Some(path.clone()));
        assert!(
            matches!(report.as_slice(), [RestoreIssue::DeferredNetwork { original, .. }] if original == &path)
        );
    }

    #[test]
    fn a_pane_on_the_home_page_is_remembered_per_pane() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("folder");
        std::fs::create_dir_all(&folder).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(&folder, ViewMode::List);
        workspace
            .split_active(SplitAxis::Horizontal, 0.5, Location::Home, ViewMode::List)
            .unwrap();
        workspace.open_tab(Location::Home, ViewMode::Details);
        let snapshot = crate::session::snapshot::snapshot_from_workspace(
            &workspace,
            WindowGeometry::default(),
            SidebarSnapshot::default(),
        );
        let toml = snapshot_to_toml(&snapshot).unwrap();
        assert_eq!(toml.matches("home = true").count(), 2, "{toml}");
        assert!(!toml.contains("home = false"));
        let outcome = restore_from_toml(Some(&toml), SessionRestoreMode::Last, tmp.path());

        assert!(outcome.report.is_empty(), "report: {:?}", outcome.report);
        let root = outcome.workspace.root().unwrap();
        let leaves = pane_leaves(root);
        let shown = |pane| find_pane(root, pane).unwrap().nav.current.clone();
        assert_eq!(shown(leaves[0]), folder);
        assert_eq!(shown(leaves[1]), Location::Home);
        assert!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .is_home()
        );
    }

    #[test]
    fn a_v1_session_migrates_losslessly_with_splits_and_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        let extra = tmp.path().join("extra");
        for dir in [&left, &right, &extra] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let v1 = SessionSnapshot {
            schema: 1,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: None,
            active_group: 0,
            tabs: vec![
                TabSnapshot {
                    title: "extra".to_owned(),
                    root: PaneSnapshot::Leaf(PaneLeafSnapshot {
                        path: extra.clone(),
                        home: false,
                        view: ViewMode::List,
                        sort: SortSpec::default(),
                        show_hidden: false,
                    }),
                    active_pane: 0,
                },
                TabSnapshot {
                    title: "right".to_owned(),
                    root: PaneSnapshot::Split {
                        axis: SplitAxis::Horizontal,
                        ratio: 0.4,
                        first: Box::new(PaneSnapshot::Leaf(PaneLeafSnapshot {
                            path: left.clone(),
                            home: false,
                            view: ViewMode::Details,
                            sort: SortSpec::default(),
                            show_hidden: false,
                        })),
                        second: Box::new(PaneSnapshot::Leaf(PaneLeafSnapshot {
                            path: right.clone(),
                            home: false,
                            view: ViewMode::Grid,
                            sort: SortSpec::default(),
                            show_hidden: true,
                        })),
                    },
                    active_pane: 1,
                },
            ],
            active_tab: 1,
        };
        let toml = snapshot_to_toml(&v1).unwrap();
        let outcome = restore_from_toml(Some(&toml), SessionRestoreMode::Last, tmp.path());
        assert!(outcome.report.is_empty(), "report: {:?}", outcome.report);
        assert_eq!(outcome.workspace.group_count(), 2);
        let groups = outcome.workspace.groups();
        assert_eq!(groups[0].tabs.len(), 1);
        assert_eq!(groups[0].tabs[0].pane.nav.current, left);
        assert_eq!(groups[1].tabs.len(), 2);
        assert_eq!(groups[1].tabs[0].pane.nav.current, extra);
        assert_eq!(groups[1].tabs[1].pane.nav.current, right);
        assert_eq!(groups[1].active_tab, 1);
        assert_eq!(outcome.workspace.active_pane().unwrap().nav.current, right);
    }

    #[test]
    fn a_session_from_before_the_home_page_still_opens() {
        let tmp = tempfile::tempdir().unwrap();
        let path = toml::Value::String(tmp.path().display().to_string());
        let text = format!(
            r#"schema = 1
active_tab = 0

[window]
x = 0
y = 0
width = 1100
height = 720
maximized = false

[sidebar]
width = 240.0
visible = true

[[tabs]]
title = "old"
active_pane = 0

[tabs.root.Leaf]
path = {path}
view = "Details"
show_hidden = false

[tabs.root.Leaf.sort]
by = "Name"
dirs_first = true
natural = true
reverse = false
"#
        );
        let outcome = restore_from_toml(Some(&text), SessionRestoreMode::Last, tmp.path());
        assert!(outcome.report.is_empty(), "report: {:?}", outcome.report);
        assert_eq!(
            outcome.workspace.active_pane().unwrap().nav.current,
            tmp.path().to_path_buf()
        );
    }

    #[test]
    fn snapshot_roundtrip_preserves_layout_and_per_panel_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let sub = home.join("sub");
        let extra = home.join("extra");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&extra).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(&home, ViewMode::Details);
        workspace.open_tab(&extra, ViewMode::List);
        workspace.activate_tab(0);
        workspace
            .split_active(SplitAxis::Vertical, 0.75, &sub, ViewMode::Grid)
            .unwrap();
        {
            let pane = workspace.active_pane_mut().unwrap();
            pane.dir.sort = SortSpec {
                by: SortBy::Size,
                dirs_first: false,
                natural: false,
                reverse: true,
            };
            pane.dir.show_hidden = true;
        }
        let window = WindowGeometry {
            x: 10,
            y: 20,
            width: 1280,
            height: 800,
            maximized: false,
            scale: 1.0,
        };
        let sidebar = SidebarSnapshot {
            width: 300.0,
            visible: true,
        };
        let snapshot =
            crate::session::snapshot::snapshot_from_workspace(&workspace, window, sidebar);
        let toml = snapshot_to_toml(&snapshot).unwrap();
        let outcome = restore_from_toml(Some(&toml), SessionRestoreMode::Last, &home);

        assert!(outcome.report.is_empty(), "report: {:?}", outcome.report);
        assert_eq!(outcome.workspace.group_count(), 2);
        let root = outcome.workspace.root().unwrap();
        match root {
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                assert_eq!(*axis, SplitAxis::Vertical);
                assert!((ratio - 0.75).abs() < f32::EPSILON);
                match first.as_ref() {
                    PaneNode::Leaf(group) => {
                        assert_eq!(group.tabs.len(), 2);
                        assert_eq!(group.active_tab, 0);
                        assert_eq!(group.tabs[0].pane.nav.current, home);
                        assert_eq!(group.tabs[1].pane.nav.current, extra);
                    }
                    PaneNode::Split { .. } => panic!("expected leaf"),
                }
                match second.as_ref() {
                    PaneNode::Leaf(group) => {
                        let pane = group.active_pane().unwrap();
                        assert_eq!(pane.nav.current, sub);
                        assert_eq!(pane.view, ViewMode::Grid);
                        assert_eq!(pane.dir.sort.by, SortBy::Size);
                        assert!(pane.dir.sort.reverse);
                        assert!(pane.dir.show_hidden);
                    }
                    PaneNode::Split { .. } => panic!("expected leaf"),
                }
            }
            PaneNode::Leaf(_) => panic!("expected split"),
        }
        assert_eq!(
            outcome.workspace.active_pane().unwrap().id,
            pane_leaves(root)[1]
        );
        assert_eq!(outcome.window.width, 1280);
        assert_eq!(outcome.sidebar.width, 300.0);
    }

    #[test]
    fn restore_remaps_deleted_path_to_nearest_ancestor() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let gone = home.join("gone").join("deeper");
        let snapshot = one_tab_snapshot(&gone);

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(home)
        );
        match outcome.report.as_slice() {
            [
                RestoreIssue::MissingPath {
                    tab,
                    original,
                    replacement,
                },
            ] => {
                assert_eq!(*tab, 0);
                assert_eq!(original.as_path(), gone.as_path());
                assert_eq!(replacement.as_path(), home);
            }
            other => panic!("unexpected report: {other:?}"),
        }
    }

    #[test]
    fn restore_remaps_a_file_path_to_its_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let file = home.join("notes.txt");
        std::fs::write(&file, b"x").unwrap();
        let snapshot = one_tab_snapshot(&file);

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(home)
        );
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::MissingPath { .. }]
        ));
    }

    #[test]
    fn one_missing_tab_does_not_lose_the_others() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let other = home.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let gone = home.join("gone");
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                tabs: vec![leaf_tab(home), leaf_tab(&gone)],
                active_tab: 1,
            })),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        };

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 2);
        assert_eq!(outcome.workspace.active_index(), 1);
        assert_eq!(
            outcome.workspace.tabs()[1].pane.nav.current.folder(),
            Some(home)
        );
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::MissingPath { tab: 1, .. }]
        ));
    }

    #[test]
    fn corrupt_snapshot_falls_back_home_with_notice() {
        let tmp = tempfile::tempdir().unwrap();
        let outcome = restore_from_toml(Some("schema = [[["), SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(tmp.path())
        );
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::Corrupt { .. }]
        ));
        assert!(outcome.has_warnings());
    }

    #[test]
    fn corrupt_toml_salvages_the_decodable_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let text = document_with_one_bad_tab(home, i64::from(SessionSnapshot::SCHEMA));

        let outcome = restore_from_toml(Some(&text), SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(home)
        );
        match outcome.report.as_slice() {
            [RestoreIssue::Corrupt { reason }] => {
                assert!(reason.contains("recovered 1 of 2 tabs"), "{reason}");
            }
            other => panic!("unexpected report: {other:?}"),
        }
        assert_eq!(outcome.workspace.active_index(), 0);
    }

    #[test]
    fn salvage_never_guesses_a_different_schema() {
        let tmp = tempfile::tempdir().unwrap();
        let text = document_with_one_bad_tab(tmp.path(), 99);
        let outcome = restore_from_toml(Some(&text), SessionRestoreMode::Last, tmp.path());
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::UnsupportedSchema { found: 99 }]
        ));
    }

    #[test]
    fn missing_snapshot_opens_home_without_notice() {
        let tmp = tempfile::tempdir().unwrap();
        let outcome = restore_from_toml(None, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(outcome.report.is_empty());
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(tmp.path())
        );
    }

    #[test]
    fn home_mode_ignores_the_snapshot_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                tabs: vec![leaf_tab(home), leaf_tab(home)],
                active_tab: 1,
            })),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        };

        let outcome = restore(&snapshot, SessionRestoreMode::Home, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(outcome.workspace.active_index(), 0);
        assert!(outcome.report.is_empty());
    }

    #[test]
    fn a_start_location_replaces_the_home_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let shown = |outcome: &RestoreOutcome| {
            assert_eq!(outcome.workspace.tab_count(), 1);
            outcome.workspace.active_pane().unwrap().nav.current.clone()
        };
        let mut outcome = restore_from_toml(None, SessionRestoreMode::Home, tmp.path());
        outcome.start_at(Location::Folder(work.clone()), tmp.path());
        assert_eq!(shown(&outcome), Location::Folder(work.clone()));
        outcome.start_at(Location::Home, tmp.path());
        assert_eq!(shown(&outcome), Location::Home);
        assert!(outcome.report.is_empty());

        let gone = work.join("gone");
        outcome.start_at(Location::Folder(gone.clone()), tmp.path());
        assert_eq!(shown(&outcome), Location::Folder(work.clone()));
        assert_eq!(
            outcome.report,
            [RestoreIssue::MissingPath {
                tab: 0,
                original: gone,
                replacement: work,
            }]
        );
    }

    #[test]
    fn unsupported_schema_falls_back_home() {
        let tmp = tempfile::tempdir().unwrap();
        let mut snapshot = one_tab_snapshot(tmp.path());
        snapshot.schema = 99;
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::UnsupportedSchema { found: 99 }]
        ));
    }

    #[test]
    fn older_schema_zero_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let mut snapshot = one_tab_snapshot(tmp.path());
        snapshot.schema = 0;
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::UnsupportedSchema { found: 0 }]
        ));
    }

    #[test]
    fn empty_snapshot_falls_back_home() {
        let tmp = tempfile::tempdir().unwrap();
        let snapshot = SessionSnapshot::default();
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(matches!(outcome.report.as_slice(), [RestoreIssue::NoTabs]));
    }

    #[test]
    fn active_tab_index_is_clamped() {
        let tmp = tempfile::tempdir().unwrap();
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                tabs: vec![leaf_tab(tmp.path())],
                active_tab: 7,
            })),
            active_group: 9,
            tabs: Vec::new(),
            active_tab: 0,
        };
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.active_index(), 0);
    }

    #[test]
    fn nested_split_with_more_than_four_panes_is_collapsed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let nested = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(GroupSnapshot::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.4,
                first: Box::new(GroupSnapshot::Split {
                    axis: SplitAxis::Vertical,
                    ratio: 0.5,
                    first: Box::new(leaf_group(home)),
                    second: Box::new(leaf_group(home)),
                }),
                second: Box::new(GroupSnapshot::Split {
                    axis: SplitAxis::Vertical,
                    ratio: 0.3,
                    first: Box::new(leaf_group(home)),
                    second: Box::new(GroupSnapshot::Split {
                        axis: SplitAxis::Horizontal,
                        ratio: 0.5,
                        first: Box::new(leaf_group(home)),
                        second: Box::new(leaf_group(home)),
                    }),
                }),
            }),
            active_group: 4,
            tabs: Vec::new(),
            active_tab: 0,
        };

        let outcome = restore(&nested, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.group_count(), 1);
        assert!(matches!(outcome.workspace.root(), Some(PaneNode::Leaf(_))));
        assert!(
            outcome
                .report
                .iter()
                .any(|issue| matches!(issue, RestoreIssue::PaneLimit { tab: 0, found: 5 }))
        );
    }

    #[test]
    fn pathologically_deep_split_is_bounded_not_a_stack_overflow() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let mut root = leaf_group(home);
        for _ in 0..10_000 {
            root = GroupSnapshot::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                first: Box::new(root),
                second: Box::new(leaf_group(home)),
            };
        }
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: Some(root),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        };

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert!(!outcome.workspace.visible_panes().is_empty());
    }

    #[test]
    fn missing_home_falls_back_to_an_existing_ancestor() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("missing-home");
        let outcome = restore_from_toml(None, SessionRestoreMode::Last, &home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(
            outcome
                .workspace
                .active_pane()
                .unwrap()
                .nav
                .current
                .folder(),
            Some(tmp.path())
        );
        assert!(matches!(
            outcome.report.as_slice(),
            [RestoreIssue::HomeMissing {
                replacement: Some(_),
                ..
            }]
        ));
    }

    #[test]
    fn split_with_one_invalid_side_collapses_to_the_valid_side() {
        let valid = PaneNode::Leaf(Box::new(PaneGroup {
            id: GroupId(1),
            tabs: vec![TabState {
                id: TabId(1),
                title: "valid".to_owned(),
                pane: new_pane(PaneId(1), PathBuf::from("valid"), ViewMode::Details),
            }],
            active_tab: 0,
        }));
        let collapsed = combine_split(Some(valid), None, SplitAxis::Horizontal, 0.5).unwrap();
        assert!(matches!(collapsed, PaneNode::Leaf(_)));

        let other = PaneNode::Leaf(Box::new(PaneGroup {
            id: GroupId(2),
            tabs: vec![TabState {
                id: TabId(2),
                title: "other".to_owned(),
                pane: new_pane(PaneId(2), PathBuf::from("other"), ViewMode::List),
            }],
            active_tab: 0,
        }));
        let collapsed = combine_split(None, Some(other), SplitAxis::Vertical, 5.0).unwrap();
        assert!(matches!(collapsed, PaneNode::Leaf(_)));

        assert!(combine_split(None, None, SplitAxis::Vertical, 0.5).is_none());
    }

    #[test]
    fn restore_with_screen_clamps_the_window() {
        let tmp = tempfile::tempdir().unwrap();
        let mut snapshot = one_tab_snapshot(tmp.path());
        snapshot.window = WindowGeometry {
            x: -5000,
            y: 5000,
            width: 4000,
            height: 3000,
            maximized: false,
            scale: 1.0,
        };
        let screen = ScreenBounds {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        let outcome = restore_with_screen(
            &snapshot,
            SessionRestoreMode::Last,
            tmp.path(),
            Some(screen),
        );
        assert_eq!(outcome.window.x, -1920);
        assert!(outcome.window.width <= 3840);
        assert!(outcome.window.y >= 0);
        assert!(outcome.window.y <= 1080 - outcome.window.height as i32);
    }

    #[test]
    fn snapshot_roundtrip_preserves_three_and_four_pane_trees() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let d1 = home.join("d1");
        let d2 = home.join("d2");
        let d3 = home.join("d3");
        let d4 = home.join("d4");
        for d in [&d1, &d2, &d3, &d4] {
            std::fs::create_dir_all(d).unwrap();
        }

        let mut workspace = Workspace::new();
        workspace.open_tab(&d1, ViewMode::Details);
        assert!(workspace.apply_preset_active(
            crate::session::LayoutPreset::QuadGrid,
            &home,
            ViewMode::Details
        ));
        workspace.focus_pane_index(1);
        workspace.navigate_active_pane(&d2, crate::ids::Generation(3));
        workspace.focus_pane_index(2);
        workspace.navigate_active_pane(&d3, crate::ids::Generation(4));
        workspace.focus_pane_index(3);
        workspace.navigate_active_pane(&d4, crate::ids::Generation(5));
        workspace.active_pane_mut().unwrap().view = ViewMode::Grid;

        let snapshot = crate::session::snapshot::snapshot_from_workspace(
            &workspace,
            WindowGeometry::default(),
            SidebarSnapshot::default(),
        );
        let toml = snapshot_to_toml(&snapshot).unwrap();
        let outcome = restore_from_toml(Some(&toml), SessionRestoreMode::Last, &home);

        assert!(outcome.report.is_empty(), "report: {:?}", outcome.report);
        let root = outcome.workspace.root().unwrap();
        let leaves = pane_leaves(root);
        assert_eq!(leaves.len(), 4);
        assert_eq!(
            crate::session::LayoutPreset::detect(root),
            Some(crate::session::LayoutPreset::QuadGrid)
        );
        assert_eq!(outcome.workspace.active_pane().unwrap().id, leaves[3]);
        assert_eq!(find_pane(root, leaves[0]).unwrap().nav.current, d1);
        assert_eq!(find_pane(root, leaves[1]).unwrap().nav.current, d2);
        assert_eq!(find_pane(root, leaves[2]).unwrap().nav.current, d3);
        assert_eq!(find_pane(root, leaves[3]).unwrap().nav.current, d4);
        assert_eq!(find_pane(root, leaves[3]).unwrap().view, ViewMode::Grid);
    }
}
