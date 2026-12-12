//! Path helpers: home, breadcrumb segments and the startup Places sidebar.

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
            current: acc == path,
            home: is_home,
        });
    }
    segments
}

/// The startup sidebar: a Places section with the home folder and the standard
/// folders that actually exist, so nothing points at a missing directory.
///
/// `user` carries the platform directories (from `cajonera_core::platform::UserDirs`,
/// which wraps `directories` already compiled into the core): on Linux this honours
/// XDG user dirs and on Windows the Known Folders, instead of assuming
/// `$HOME/Desktop`. Without it (headless scenes and tests) the same names are
/// resolved under the given home so the result stays deterministic.
pub(super) fn startup_sidebar(
    home: Option<&Path>,
    user: Option<&cajonera_core::platform::UserDirs>,
) -> sidebar::SidebarView {
    let mut rows = Vec::new();
    if let Some(home) = home {
        rows.push(places_row(
            home,
            "nav.sidebar.home",
            sidebar::SidebarGlyph::Home,
            true,
        ));
    }
    for (key, name, known) in [
        (
            "nav.sidebar.desktop",
            "Desktop",
            user.and_then(|dirs| dirs.desktop.clone()),
        ),
        (
            "nav.sidebar.documents",
            "Documents",
            user.and_then(|dirs| dirs.documents.clone()),
        ),
        (
            "nav.sidebar.downloads",
            "Downloads",
            user.and_then(|dirs| dirs.downloads.clone()),
        ),
        (
            "nav.sidebar.pictures",
            "Pictures",
            user.and_then(|dirs| dirs.pictures.clone()),
        ),
        (
            "nav.sidebar.videos",
            "Videos",
            user.and_then(|dirs| dirs.videos.clone()),
        ),
    ] {
        let path = known.or_else(|| home.map(|home| home.join(name)));
        let Some(path) = path else {
            continue;
        };
        if !path.is_dir() {
            continue;
        }
        let id = path.display().to_string();
        if rows
            .iter()
            .any(|row: &sidebar::SidebarRowView| row.id == id)
        {
            continue;
        }
        rows.push(places_row(&path, key, sidebar::SidebarGlyph::Folder, false));
    }
    let mut v = sidebar::SidebarView {
        width: metrics::SIDEBAR_WIDTH,
        ..sidebar::SidebarView::default()
    };
    if !rows.is_empty() {
        v.active = rows.first().map(|row| row.id.clone());
        v.sections.push(sidebar::SidebarSectionView {
            id: "places".into(),
            title: t("nav.sidebar.title"),
            collapsed: false,
            rows,
        });
    }
    v
}

pub(super) fn places_row(
    path: &Path,
    key: &'static str,
    glyph: sidebar::SidebarGlyph,
    active: bool,
) -> sidebar::SidebarRowView {
    sidebar::SidebarRowView {
        id: path.display().to_string(),
        label: t(key),
        label_key: Some(key),
        glyph,
        active,
        ..sidebar::SidebarRowView::default()
    }
}
