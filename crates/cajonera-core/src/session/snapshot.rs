//! Session snapshots: build one from the live workspace and sanitize its geometry.
//!
//! A snapshot stores pane locations, view/sort flags and split ratios; it never stores
//! directory entries, navigation history or the cursor. Restoring and validating a
//! snapshot lives in [`super::restore`].

use crate::model::{
    GroupSnapshot, PaneGroupSnapshot, PaneLeafSnapshot, PaneNode, PaneState, SessionSnapshot,
    SidebarSnapshot, TabLeafSnapshot, TabState, WindowGeometry,
};

use super::workspace::{Workspace, clamp_ratio, group_leaves};

/// The smallest window the shell lets the user make, so restoring never enlarges one.
pub const MIN_WINDOW_WIDTH: u32 = 420;
pub const MIN_WINDOW_HEIGHT: u32 = 400;
pub const DEFAULT_WINDOW_WIDTH: u32 = 1100;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 720;

pub const MIN_SIDEBAR_WIDTH: f32 = 160.0;
pub const MAX_SIDEBAR_WIDTH: f32 = 600.0;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 240.0;

/// Builds a snapshot from the live workspace. Entries, history and cursor are never
/// stored: the snapshot only carries what is needed to rebuild the layout.
pub fn snapshot_from_workspace(
    workspace: &Workspace,
    window: WindowGeometry,
    sidebar: SidebarSnapshot,
) -> SessionSnapshot {
    let (layout, active_group) = match workspace.root() {
        Some(root) => {
            let active = workspace
                .active_group_id()
                .and_then(|id| group_leaves(root).iter().position(|leaf| *leaf == id))
                .unwrap_or(0);
            (Some(group_snapshot(root)), active)
        }
        None => (None, 0),
    };
    SessionSnapshot {
        schema: SessionSnapshot::SCHEMA,
        windows: Vec::new(),
        window,
        sidebar,
        layout,
        active_group,
        tabs: Vec::new(),
        active_tab: 0,
    }
}

pub(crate) fn tab_leaf_snapshot(tab: &TabState) -> TabLeafSnapshot {
    TabLeafSnapshot {
        title: tab.title.clone(),
        pane: pane_leaf_snapshot(&tab.pane),
    }
}

fn pane_leaf_snapshot(pane: &PaneState) -> PaneLeafSnapshot {
    // A folder's saved view is applied again on restore; the session keeps the
    // normal one.
    let (view, sort) = pane.normal_view();
    let location = &pane.nav.current;
    PaneLeafSnapshot {
        // An archive may be gone by the next start: go back to the folder that holds it.
        // A Secret Folder is never restored unlocked: its snapshot is
        // the locked vault folder itself.
        path: location
            .folder()
            .or_else(|| location.archive()?.0.parent())
            .or_else(|| location.secret().map(|(root, _)| root))
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default(),
        home: location.is_home(),
        view,
        sort,
        show_hidden: pane.dir.show_hidden,
    }
}

fn group_snapshot(node: &PaneNode) -> GroupSnapshot {
    match node {
        PaneNode::Leaf(group) => GroupSnapshot::Leaf(PaneGroupSnapshot {
            tabs: group.tabs.iter().map(tab_leaf_snapshot).collect(),
            active_tab: group.active_tab.min(group.tabs.len().saturating_sub(1)),
        }),
        PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => GroupSnapshot::Split {
            axis: *axis,
            ratio: clamp_ratio(*ratio),
            first: Box::new(group_snapshot(first)),
            second: Box::new(group_snapshot(second)),
        },
    }
}

/// Union of the visible monitors, in physical pixels.
///
/// `x`/`y` may be negative when a monitor sits left of or above the primary one; restore
/// clamps the window into this rectangle instead of assuming a 0,0 origin.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScreenBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Keeps window geometry usable: minimum size, and inside the monitor union when it is
/// known. Negative origins (a monitor left of the primary one) are preserved.
pub fn sanitize_geometry(geometry: WindowGeometry, screen: Option<ScreenBounds>) -> WindowGeometry {
    let mut width = if geometry.width == 0 {
        DEFAULT_WINDOW_WIDTH
    } else {
        geometry.width.max(MIN_WINDOW_WIDTH)
    };
    let mut height = if geometry.height == 0 {
        DEFAULT_WINDOW_HEIGHT
    } else {
        geometry.height.max(MIN_WINDOW_HEIGHT)
    };
    let mut x = geometry.x;
    let mut y = geometry.y;

    if let Some(screen) = screen {
        let screen_width = screen.width.max(1);
        let screen_height = screen.height.max(1);
        width = width
            .min(screen_width)
            .max(MIN_WINDOW_WIDTH.min(screen_width));
        height = height
            .min(screen_height)
            .max(MIN_WINDOW_HEIGHT.min(screen_height));
        let slack_x = i32::try_from(screen_width.saturating_sub(width)).unwrap_or(i32::MAX);
        let slack_y = i32::try_from(screen_height.saturating_sub(height)).unwrap_or(i32::MAX);
        x = x.clamp(screen.x, screen.x.saturating_add(slack_x));
        y = y.clamp(screen.y, screen.y.saturating_add(slack_y));
    }

    WindowGeometry {
        x,
        y,
        width,
        height,
        maximized: geometry.maximized,
        scale: geometry.scale,
    }
}

/// Clamps the sidebar width into a usable range.
pub fn sanitize_sidebar(sidebar: SidebarSnapshot) -> SidebarSnapshot {
    let width = if sidebar.width.is_finite() && sidebar.width > 0.0 {
        sidebar.width.clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
    } else {
        DEFAULT_SIDEBAR_WIDTH
    };
    SidebarSnapshot {
        width,
        visible: sidebar.visible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ViewMode;

    #[test]
    fn geometry_is_clamped_to_the_screen() {
        let screen = ScreenBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let geometry = WindowGeometry {
            x: -50,
            y: -20,
            width: 10,
            height: 0,
            maximized: false,
            scale: 1.0,
        };
        let sanitized = sanitize_geometry(geometry, Some(screen));
        assert_eq!(sanitized.x, 0);
        assert_eq!(sanitized.y, 0);
        assert!(sanitized.width >= MIN_WINDOW_WIDTH);
        assert!(sanitized.height >= MIN_WINDOW_HEIGHT);

        let overflowing = WindowGeometry {
            x: 5000,
            y: 5000,
            width: 1920,
            height: 1080,
            maximized: true,
            scale: 1.0,
        };
        let sanitized = sanitize_geometry(overflowing, Some(screen));
        assert!(sanitized.x <= 1920 - sanitized.width as i32);
        assert!(sanitized.y <= 1080 - sanitized.height as i32);
        assert!(sanitized.maximized);
    }

    #[test]
    fn geometry_keeps_a_negative_monitor_origin() {
        // A monitor placed left of the primary one has negative coordinates.
        let screen = ScreenBounds {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        let geometry = WindowGeometry {
            x: -2500,
            y: 500,
            width: 800,
            height: 600,
            maximized: false,
            scale: 1.0,
        };
        let sanitized = sanitize_geometry(geometry, Some(screen));
        assert_eq!(sanitized.x, -1920);
        // y = 500 would overflow the bottom edge, so it is pulled back to 1080 - 600.
        assert_eq!(sanitized.y, 1080 - 600);
        assert!(sanitized.x + sanitized.width as i32 <= 1920);
    }

    #[test]
    fn sidebar_width_is_clamped() {
        assert_eq!(
            sanitize_sidebar(SidebarSnapshot {
                width: 10.0,
                visible: true
            })
            .width,
            MIN_SIDEBAR_WIDTH
        );
        assert_eq!(
            sanitize_sidebar(SidebarSnapshot {
                width: 9000.0,
                visible: true
            })
            .width,
            MAX_SIDEBAR_WIDTH
        );
        assert_eq!(
            sanitize_sidebar(SidebarSnapshot {
                width: f32::NAN,
                visible: false
            })
            .width,
            DEFAULT_SIDEBAR_WIDTH
        );
    }

    #[test]
    fn snapshot_stores_no_history_entries_or_cursor() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let visited = home.join("visited");
        std::fs::create_dir_all(&visited).unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(home, ViewMode::Details);
        {
            let pane = workspace.active_pane_mut().unwrap();
            pane.nav.back.push(visited.clone().into());
            pane.nav.forward.push(visited.clone().into());
            pane.cursor = Some(7);
            pane.dir.by_path.insert(visited.clone(), 0);
        }
        let window = WindowGeometry::default();
        let sidebar = SidebarSnapshot::default();
        let with_history = snapshot_from_workspace(&workspace, window, sidebar.clone());

        let mut clean = workspace.clone();
        {
            let pane = clean.active_pane_mut().unwrap();
            pane.nav.back.clear();
            pane.nav.forward.clear();
            pane.cursor = None;
            pane.dir.by_path.clear();
        }
        let without_history = snapshot_from_workspace(&clean, window, sidebar);

        // History, cursor and the directory index never reach the serialized session.
        assert_eq!(
            crate::session::store::snapshot_to_toml(&with_history).unwrap(),
            crate::session::store::snapshot_to_toml(&without_history).unwrap()
        );
        match with_history.layout.as_ref().unwrap() {
            GroupSnapshot::Leaf(group) => assert_eq!(group.tabs[0].pane.path, home),
            GroupSnapshot::Split { .. } => panic!("expected a single leaf"),
        }
    }

    #[test]
    fn snapshot_from_an_empty_workspace_has_no_tabs() {
        let snapshot = snapshot_from_workspace(
            &Workspace::new(),
            WindowGeometry::default(),
            SidebarSnapshot::default(),
        );
        assert!(snapshot.layout.is_none());
        assert_eq!(snapshot.active_group, 0);
        assert_eq!(snapshot.schema, SessionSnapshot::SCHEMA);
    }
}
