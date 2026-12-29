//! Session restore: validate a parsed snapshot against the filesystem and rebuild the
//! workspace.
//!
//! Restore validates local pane paths without listing directories. Network and
//! automount paths remain unopened until the user explicitly opens them. Every adjustment is reported as a
//! [`RestoreIssue`] instead of failing the whole session.
//!
//! Schema policy: the snapshot schema must match [`SessionSnapshot::SCHEMA`] exactly. A
//! file from a newer version is never reinterpreted as an older one; when a second schema
//! ships, add its migration arm in [`migrate_snapshot`] instead of guessing here.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ids::{PaneId, TabId};
use crate::model::{
    PaneNode, PaneSnapshot, SessionSnapshot, SidebarSnapshot, TabSnapshot, ViewMode, WindowGeometry,
};
use crate::nav::{Location, normalize_path};

use super::snapshot::{DEFAULT_SIDEBAR_WIDTH, ScreenBounds, sanitize_geometry, sanitize_sidebar};
use super::store::{SessionError, snapshot_from_toml};
use super::workspace::{
    MAX_PANES_PER_TAB, Workspace, clamp_ratio, find_pane, new_pane, pane_leaves, tab_title,
};

/// Deepest split nesting restore walks before giving up on a branch.
///
/// v1 allows one split (two panes), so this only bounds a hand-edited or corrupt file
/// instead of letting the recursion overflow the stack.
const MAX_RESTORE_DEPTH: usize = 16;

/// What the user asked for in `general.session_restore`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRestoreMode {
    /// Restore the previous session.
    #[default]
    Last,
    /// Always open a single tab at Home.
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
    /// A hand-edited snapshot had more panes than allowed; only the focused one survived.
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
}

/// Restores a parsed snapshot without knowledge of the screen.
///
/// The UI must re-clamp the returned geometry (or call [`restore_with_screen`]) when it
/// knows the monitor layout.
///
/// Tabs whose panes cannot be resolved are dropped; missing paths are remapped to their
/// nearest existing ancestor (or Home) and reported. `mode == Home` ignores the snapshot.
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
    if snapshot.tabs.is_empty() {
        report.push(RestoreIssue::NoTabs);
        return home_outcome(&home, window, sidebar, report);
    }

    let mut tabs = Vec::new();
    let mut next_tab = 1u32;
    let mut next_pane = 1u32;
    for (index, tab) in snapshot.tabs.iter().enumerate() {
        match restore_tab(
            tab,
            index,
            &home,
            &mut report,
            &mut next_tab,
            &mut next_pane,
        ) {
            Some(tab) => tabs.push(tab),
            None => report.push(RestoreIssue::DroppedTab { index }),
        }
    }
    if tabs.is_empty() {
        report.push(RestoreIssue::NoTabs);
        return home_outcome(&home, window, sidebar, report);
    }

    RestoreOutcome {
        workspace: Workspace::from_tabs(tabs, snapshot.active_tab),
        window,
        sidebar,
        report,
    }
}

/// Parses TOML and restores it, falling back to Home with a notice when it is corrupt.
/// `None` means no session file (first launch): Home without a notice.
///
/// A corrupt file is never treated as an empty session: when the document still parses
/// as TOML, the tabs that decode are salvaged so one bad tab does not throw the session
/// away.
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
                let total = snapshot.tabs.len() + dropped;
                let mut outcome = restore(&snapshot, mode, home.as_path());
                outcome.report.insert(
                    0,
                    RestoreIssue::Corrupt {
                        reason: format!(
                            "{}; recovered {} of {total} tabs",
                            corrupt_reason(&error),
                            snapshot.tabs.len()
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

/// The parse error without the `corrupt session file:` prefix (the issue adds context).
fn corrupt_reason(error: &SessionError) -> String {
    match error {
        SessionError::Corrupt(reason) => reason.clone(),
        other => other.to_string(),
    }
}

/// Brings an older snapshot up to the current schema.
///
/// v1 is the first released format, so there is nothing to migrate yet; the exact match
/// keeps a file from another version from being silently reinterpreted. A v2 migration
/// belongs here (`1 => migrate_v1_to_v2(snapshot)`).
fn migrate_snapshot(snapshot: &SessionSnapshot) -> Result<&SessionSnapshot, RestoreIssue> {
    if snapshot.schema == SessionSnapshot::SCHEMA {
        Ok(snapshot)
    } else {
        Err(RestoreIssue::UnsupportedSchema {
            found: snapshot.schema,
        })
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
    if schema != i64::from(SessionSnapshot::SCHEMA) {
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
            schema: SessionSnapshot::SCHEMA,
            window,
            sidebar,
            tabs: salvaged,
            active_tab,
        },
        dropped,
    }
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

pub(crate) fn restore_tab(
    tab: &TabSnapshot,
    index: usize,
    home: &Path,
    report: &mut Vec<RestoreIssue>,
    next_tab: &mut u32,
    next_pane: &mut u32,
) -> Option<crate::model::TabState> {
    let mut root = restore_pane(&tab.root, index, home, report, next_pane, 0)?;
    let leaves = pane_leaves(&root);
    if leaves.is_empty() {
        return None;
    }
    let active_index = tab.active_pane.min(leaves.len() - 1);
    let active_pane = leaves[active_index];
    if leaves.len() > MAX_PANES_PER_TAB {
        // A hand-edited snapshot with more than MAX_PANES_PER_TAB panes is collapsed to
        // the focused pane instead of producing a layout the workspace cannot operate on.
        let focused = find_pane(&root, active_pane)?.clone();
        root = PaneNode::Leaf(Box::new(focused));
        report.push(RestoreIssue::PaneLimit {
            tab: index,
            found: leaves.len(),
        });
    }
    let id = TabId(*next_tab);
    *next_tab = next_tab.saturating_add(1);
    let title = find_pane(&root, active_pane)
        .map(|pane| tab_title(&pane.nav.current))
        .unwrap_or_else(|| tab.title.clone());
    Some(crate::model::TabState {
        id,
        title,
        root,
        active_pane,
    })
}

fn restore_pane(
    snapshot: &PaneSnapshot,
    tab_index: usize,
    home: &Path,
    report: &mut Vec<RestoreIssue>,
    next_pane: &mut u32,
    depth: usize,
) -> Option<PaneNode> {
    if depth > MAX_RESTORE_DEPTH {
        return None;
    }
    match snapshot {
        PaneSnapshot::Leaf(leaf) => {
            let resolved = if leaf.home {
                Location::Home
            } else {
                resolve_restore_path(&leaf.path, home, tab_index, report)?.into()
            };
            let id = PaneId(*next_pane);
            *next_pane = next_pane.saturating_add(1);
            let mut pane = new_pane(id, resolved, leaf.view);
            pane.dir.sort = leaf.sort;
            pane.dir.show_hidden = leaf.show_hidden;
            Some(PaneNode::Leaf(Box::new(pane)))
        }
        PaneSnapshot::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = restore_pane(first, tab_index, home, report, next_pane, depth + 1);
            let second = restore_pane(second, tab_index, home, report, next_pane, depth + 1);
            combine_split(first, second, *axis, *ratio)
        }
    }
}

/// Joins both sides of a split, collapsing to the surviving side when one failed.
fn combine_split(
    first: Option<PaneNode>,
    second: Option<PaneNode>,
    axis: crate::model::SplitAxis,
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
    use crate::model::{PaneLeafSnapshot, SortBy, SortSpec, SplitAxis, TabState};
    use crate::session::store::snapshot_to_toml;

    fn leaf(path: &Path) -> PaneSnapshot {
        PaneSnapshot::Leaf(PaneLeafSnapshot {
            path: path.to_path_buf(),
            view: ViewMode::Details,
            sort: SortSpec::default(),
            home: false,
            show_hidden: false,
        })
    }

    fn one_tab_snapshot(path: &Path) -> SessionSnapshot {
        SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            tabs: vec![TabSnapshot {
                title: "tab".to_owned(),
                root: leaf(path),
                active_pane: 0,
            }],
            active_tab: 0,
        }
    }

    /// Builds a TOML document where the second tab is deliberately invalid.
    fn document_with_one_bad_tab(home: &Path, schema: i64) -> String {
        let good = TabSnapshot {
            title: "good".to_owned(),
            root: leaf(home),
            active_pane: 0,
        };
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
        document.insert(
            "tabs".to_owned(),
            toml::Value::Array(vec![
                toml::Value::try_from(good).unwrap(),
                toml::Value::String("not a tab".to_owned()),
            ]),
        );
        document.insert("active_tab".to_owned(), toml::Value::Integer(5));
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
        let tabs = outcome.workspace.tabs();
        let leaves = pane_leaves(&tabs[0].root);
        let shown = |pane| find_pane(&tabs[0].root, pane).unwrap().nav.current.clone();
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
    fn snapshot_roundtrip_preserves_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let sub = home.join("sub");
        std::fs::create_dir_all(&sub).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(&home, ViewMode::Details);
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
        assert_eq!(outcome.workspace.tab_count(), 1);
        let tab = &outcome.workspace.tabs()[0];
        match &tab.root {
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                assert_eq!(*axis, SplitAxis::Vertical);
                assert!((ratio - 0.75).abs() < f32::EPSILON);
                match first.as_ref() {
                    PaneNode::Leaf(pane) => assert_eq!(pane.nav.current, home),
                    PaneNode::Split { .. } => panic!("expected leaf"),
                }
                match second.as_ref() {
                    PaneNode::Leaf(pane) => {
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
            outcome.workspace.active_tab().unwrap().active_pane,
            pane_leaves(&tab.root)[1]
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
        let mut snapshot = one_tab_snapshot(home);
        snapshot.tabs.push(TabSnapshot {
            title: "second".to_owned(),
            root: leaf(&gone),
            active_pane: 0,
        });
        snapshot.active_tab = 1;

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 2);
        assert_eq!(outcome.workspace.active_index(), 1);
        assert_eq!(
            outcome.workspace.tabs()[1].root_leaf_path(),
            Some(home.to_path_buf())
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
        // The out-of-range active_tab from the file is clamped, not trusted.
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
        let mut snapshot = one_tab_snapshot(home);
        snapshot.tabs.push(TabSnapshot {
            title: "second".to_owned(),
            root: leaf(home),
            active_pane: 0,
        });
        snapshot.active_tab = 1;

        let outcome = restore(&snapshot, SessionRestoreMode::Home, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert_eq!(outcome.workspace.active_index(), 0);
        assert!(outcome.report.is_empty());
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
    fn older_schema_is_not_reinterpreted_as_v1() {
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
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            tabs: Vec::new(),
            active_tab: 0,
        };
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(matches!(outcome.report.as_slice(), [RestoreIssue::NoTabs]));
    }

    #[test]
    fn active_tab_index_is_clamped() {
        let tmp = tempfile::tempdir().unwrap();
        let mut snapshot = one_tab_snapshot(tmp.path());
        snapshot.active_tab = 7;
        let outcome = restore(&snapshot, SessionRestoreMode::Last, tmp.path());
        assert_eq!(outcome.workspace.active_index(), 0);
    }

    #[test]
    fn nested_split_with_more_than_four_panes_is_collapsed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let nested = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            tabs: vec![TabSnapshot {
                title: "hand edited".to_owned(),
                root: PaneSnapshot::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.4,
                    first: Box::new(PaneSnapshot::Split {
                        axis: SplitAxis::Vertical,
                        ratio: 0.5,
                        first: Box::new(leaf(home)),
                        second: Box::new(leaf(home)),
                    }),
                    second: Box::new(PaneSnapshot::Split {
                        axis: SplitAxis::Vertical,
                        ratio: 0.3,
                        first: Box::new(leaf(home)),
                        second: Box::new(PaneSnapshot::Split {
                            axis: SplitAxis::Horizontal,
                            ratio: 0.5,
                            first: Box::new(leaf(home)),
                            second: Box::new(leaf(home)),
                        }),
                    }),
                },
                active_pane: 4,
            }],
            active_tab: 0,
        };

        let outcome = restore(&nested, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        let tab = outcome.workspace.active_tab().unwrap();
        assert!(matches!(&tab.root, PaneNode::Leaf(_)));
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
        let mut root = leaf(home);
        for _ in 0..10_000 {
            root = PaneSnapshot::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                first: Box::new(root),
                second: Box::new(leaf(home)),
            };
        }
        let snapshot = SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            tabs: vec![TabSnapshot {
                title: "deep".to_owned(),
                root,
                active_pane: 0,
            }],
            active_tab: 0,
        };

        // The depth cap stops before the stack does; the tab survives with the panes
        // that were within the limit.
        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        assert_eq!(outcome.workspace.tab_count(), 1);
        assert!(!pane_leaves(&outcome.workspace.tabs()[0].root).is_empty());
    }

    #[test]
    fn active_pane_index_is_clamped() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let mut snapshot = one_tab_snapshot(home);
        snapshot.tabs[0].root = PaneSnapshot::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.5,
            first: Box::new(leaf(home)),
            second: Box::new(leaf(home)),
        };
        snapshot.tabs[0].active_pane = 9;

        let outcome = restore(&snapshot, SessionRestoreMode::Last, home);
        let tab = outcome.workspace.active_tab().unwrap();
        let leaves = pane_leaves(&tab.root);
        assert_eq!(tab.active_pane, *leaves.last().unwrap());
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
        let valid = PaneNode::Leaf(Box::new(new_pane(
            PaneId(1),
            PathBuf::from("valid"),
            ViewMode::Details,
        )));
        let collapsed = combine_split(Some(valid), None, SplitAxis::Horizontal, 0.5).unwrap();
        assert!(matches!(collapsed, PaneNode::Leaf(_)));

        let other = PaneNode::Leaf(Box::new(new_pane(
            PaneId(2),
            PathBuf::from("other"),
            ViewMode::List,
        )));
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

    // Small helper so the tests can assert on a tab's only pane without matching twice.
    trait RootLeafPath {
        fn root_leaf_path(&self) -> Option<PathBuf>;
    }

    impl RootLeafPath for TabState {
        fn root_leaf_path(&self) -> Option<PathBuf> {
            match &self.root {
                PaneNode::Leaf(pane) => pane.nav.current.folder().map(Path::to_path_buf),
                PaneNode::Split { .. } => None,
            }
        }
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
        // Tab 0: 3-pane preset with active pane 2.
        workspace.open_tab(&d1, ViewMode::Details);
        assert!(workspace.apply_preset_active(
            crate::session::LayoutPreset::ThreePanes,
            &home,
            ViewMode::Details
        ));
        workspace.focus_pane_index(1);
        workspace.navigate_active_pane(&d2, crate::ids::Generation(1));
        workspace.focus_pane_index(2);
        workspace.navigate_active_pane(&d3, crate::ids::Generation(2));
        workspace.active_pane_mut().unwrap().view = ViewMode::List;

        // Tab 1: 4-pane QuadGrid with active pane 3.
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
        assert_eq!(outcome.workspace.tab_count(), 2);

        let tab0 = &outcome.workspace.tabs()[0];
        let leaves0 = pane_leaves(&tab0.root);
        assert_eq!(leaves0.len(), 3);
        assert_eq!(
            crate::session::LayoutPreset::detect(&tab0.root),
            Some(crate::session::LayoutPreset::ThreePanes)
        );
        assert_eq!(tab0.active_pane, leaves0[2]);
        assert_eq!(find_pane(&tab0.root, leaves0[0]).unwrap().nav.current, d1);
        assert_eq!(find_pane(&tab0.root, leaves0[1]).unwrap().nav.current, d2);
        assert_eq!(find_pane(&tab0.root, leaves0[2]).unwrap().nav.current, d3);
        assert_eq!(
            find_pane(&tab0.root, leaves0[2]).unwrap().view,
            ViewMode::List
        );

        let tab1 = &outcome.workspace.tabs()[1];
        let leaves1 = pane_leaves(&tab1.root);
        assert_eq!(leaves1.len(), 4);
        assert_eq!(
            crate::session::LayoutPreset::detect(&tab1.root),
            Some(crate::session::LayoutPreset::QuadGrid)
        );
        assert_eq!(tab1.active_pane, leaves1[3]);
        assert_eq!(find_pane(&tab1.root, leaves1[0]).unwrap().nav.current, d1);
        assert_eq!(find_pane(&tab1.root, leaves1[1]).unwrap().nav.current, d2);
        assert_eq!(find_pane(&tab1.root, leaves1[2]).unwrap().nav.current, d3);
        assert_eq!(find_pane(&tab1.root, leaves1[3]).unwrap().nav.current, d4);
        assert_eq!(
            find_pane(&tab1.root, leaves1[3]).unwrap().view,
            ViewMode::Grid
        );
    }
}
