//! Path helpers: home, breadcrumb segments and the Favorites sidebar.

use super::*;

/// The last path component, or the whole path when there is none (a root).
pub(super) fn folder_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Breadcrumb segments from the filesystem root down to `path`.
///
/// The segment that equals `home` is labelled "~" and draws the home icon.
pub(super) fn path_segments(path: &Path, home: Option<&Path>) -> Vec<breadcrumbs::Segment> {
    let mut segments = Vec::new();
    let mut acc = PathBuf::new();
    for component in path.components() {
        acc.push(component);
        // A Windows drive prefix ("C:") is only navigable once joined with the root.
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let is_home = home == Some(acc.as_path());
        let label = if is_home {
            "~".to_owned()
        } else if matches!(component, Component::RootDir) {
            acc.display().to_string()
        } else {
            component.as_os_str().to_string_lossy().into_owned()
        };
        segments.push(breadcrumbs::Segment {
            id: acc.display().to_string(),
            label,
            path: acc.display().to_string(),
            location: None,
            current: acc == path,
            home: is_home,
        });
    }
    segments
}

/// The startup sidebar: a single Favorites section with the folders the
/// user pinned in config.toml ([favorites]). There are no fixed Places:
/// Home, Desktop and the other XDG folders appear only when pinned, and the
/// Devices section is added later by the volume refresh. The section exists
/// even when empty so it stays visible as a drop target.
pub(super) fn default_sidebar() -> sidebar::SidebarView {
    sidebar::SidebarView {
        width: metrics::SIDEBAR_WIDTH,
        active: None,
        sections: vec![sidebar::SidebarSectionView {
            id: "custom:favorites".into(),
            title: t("nav.sidebar.favorites"),
            icon: Some("star".into()),
            color: None,
            hidden: false,
            collapsed: false,
            rows: Vec::new(),
        }],
        ..sidebar::SidebarView::default()
    }
}
