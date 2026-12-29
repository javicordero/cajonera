//! Tabs, split panes and session persistence.
//!
//! `Workspace` is the live layout, `snapshot` builds the serializable session, `restore`
//! validates it against the filesystem and `store` maps it to a TOML file. No directory
//! listing ever enters a snapshot.

pub mod restore;
pub mod snapshot;
pub mod store;
pub mod workspace;

pub use restore::{
    RestoreIssue, RestoreOutcome, SessionRestoreMode, restore, restore_from_toml,
    restore_with_screen,
};
pub use snapshot::{
    DEFAULT_SIDEBAR_WIDTH, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MAX_SIDEBAR_WIDTH,
    MIN_SIDEBAR_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, ScreenBounds, sanitize_geometry,
    sanitize_sidebar, snapshot_from_workspace,
};
pub use store::{
    FileSessionStore, SessionError, SessionStore, snapshot_from_toml, snapshot_to_toml,
};
pub use workspace::{
    ClosedTab, DEFAULT_SPLIT_RATIO, DockSide, LayoutPreset, MAX_CLOSED_TABS, MAX_PANES_PER_TAB,
    MAX_SPLIT_RATIO, MIN_SPLIT_RATIO, Workspace, WorkspaceError, clamp_ratio, group_leaves,
    pane_count, pane_leaves, tab_title, tab_title_for_path,
};
