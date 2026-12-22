//! Favorites: the folders pinned to the top of the sidebar.
//!
//! The list lives in the loaded [`cajonera_core::config::Config`]
//! (`[favorites]` in `config.toml`); these helpers mutate it, save it
//! atomically through the existing config store, and rebuild the sidebar's
//! Favorites section from it. A folder that no longer exists stays pinned:
//! activating its row fails in the pane like any other missing location.

use std::path::{Path, PathBuf};

use cajonera_core::config::Favorites;
use rune::Tx;

use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::t;
use crate::state::AppState;
use crate::views::sidebar::{self, SidebarGlyph};

/// Payload for reordering an existing pinned folder in the sidebar.
#[derive(Clone, Debug)]
pub(crate) struct FavoriteDrag(pub PathBuf);

/// Persist the pinned folders shown in the insertion preview.
pub(crate) fn persist_preview(s: &mut AppState) {
    let Some(order) = s.shell.sidebar.favorites_order_preview.take() else {
        return;
    };
    let favorites = Favorites::from_paths(order.into_iter().map(PathBuf::from));
    if favorites.paths != favorite_paths(s) {
        persist(s, favorites);
    }
}

/// The pinned folders, in insertion order (empty without a loaded config).
pub(crate) fn favorite_paths(s: &AppState) -> Vec<PathBuf> {
    s.config
        .as_ref()
        .map_or_else(Vec::new, |file| file.config().favorites.paths().to_vec())
}

/// The pinned list as the core value type.
pub(crate) fn favorites_of(s: &AppState) -> Favorites {
    Favorites {
        paths: favorite_paths(s),
    }
}

/// Whether `path` is pinned (canonical equality when both sides exist).
pub(crate) fn is_favorite(s: &AppState, path: &Path) -> bool {
    favorites_of(s).contains(path)
}

/// Pin `path` when it is not pinned, unpin it when it is. Only folders pin:
/// an existing non-folder is rejected by the core list and changes nothing.
pub(crate) fn toggle_favorite(s: &mut AppState, path: &Path) {
    let mut favorites = favorites_of(s);
    if favorites.toggle(path) {
        persist(s, favorites);
    }
}

/// Pin every folder in `paths` (a drop on the Favorites section); files and
/// duplicates are ignored, in order.
pub(crate) fn add_folders(s: &mut AppState, paths: &[PathBuf]) {
    let mut favorites = favorites_of(s);
    let mut changed = false;
    for path in paths.iter().filter(|path| path.is_dir()) {
        changed |= favorites.add(path);
    }
    if changed {
        persist(s, favorites);
    }
}

/// Write the new list into the loaded config and save; on failure the
/// in-memory list is restored and the error is reported, never lost silently.
fn persist(s: &mut AppState, favorites: Favorites) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(t("settings.unavailable"));
        return;
    };
    let previous = file.config().favorites.clone();
    file.config_mut().favorites = favorites;
    match file.save() {
        Ok(()) => rebuild_section(s),
        Err(error) => {
            file.config_mut().favorites = previous;
            let message = error.to_string();
            s.push_toast(message);
        }
    }
}

/// Rebuild the sidebar's Favorites section from the config, keeping its
/// collapsed state. The section always exists (even empty, as a drop target)
/// and stays first.
pub(crate) fn rebuild_section(s: &mut AppState) {
    let mut rows = favorite_rows(&favorite_paths(s));
    apply_custom_icons(s, &mut rows);
    let sections = &mut s.shell.sidebar.sections;
    if let Some(section) = sections
        .iter_mut()
        .find(|section| section.id == "favorites")
    {
        section.title = t("nav.sidebar.favorites");
        section.rows = rows;
    } else {
        sections.insert(
            0,
            sidebar::SidebarSectionView {
                id: "favorites".into(),
                title: t("nav.sidebar.favorites"),
                collapsed: false,
                rows,
            },
        );
    }
}

/// Sidebar rows for `paths`: folder icon, last component as the label and
/// the full absolute path as the tooltip.
pub(crate) fn favorite_rows(paths: &[PathBuf]) -> Vec<sidebar::SidebarRowView> {
    paths
        .iter()
        .map(|path| sidebar::SidebarRowView {
            id: path.display().to_string(),
            label: folder_label(path),
            glyph: SidebarGlyph::Folder,
            tooltip: Some(path.display().to_string()),
            ..sidebar::SidebarRowView::default()
        })
        .collect()
}

/// The last path component, or the whole path when there is none (a root).
fn folder_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Fill each row's custom icon from the loaded overrides (sidebar only).
fn apply_custom_icons(s: &AppState, rows: &mut [sidebar::SidebarRowView]) {
    for row in rows {
        let path = Path::new(&row.id);
        if let Some(key) = super::icon_overrides::favorite_icon_key(path)
            && let Some(pixels) = super::icon_overrides::load_override_pixels(s, &key)
        {
            row.custom_icon = Some(sidebar::RowIcon(pixels));
            row.icon_key = Some(key);
        }
    }
}

/// Open the Favorites row menu at a window point.
pub(crate) fn open_favorite_menu(
    s: &mut AppState,
    path: PathBuf,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let icon_key = super::icon_overrides::favorite_icon_key(&path);
    let has_icon = icon_key
        .as_ref()
        .is_some_and(|key| super::icon_overrides::has_override(s, key));
    let mut items = vec![
        MenuItemView::new("open", t("ops.open"))
            .action(MenuCmd::OpenTarget)
            .target(path.clone()),
        MenuItemView::separator(),
        MenuItemView::new("change-icon", t("ops.change_icon"))
            .action(MenuCmd::ChangeIcon)
            .target(path.clone()),
    ];
    if has_icon {
        items.push(
            MenuItemView::new("reset-icon", t("ops.reset_icon"))
                .action(MenuCmd::ResetIcon)
                .target(path.clone()),
        );
    }
    items.extend([
        MenuItemView::separator(),
        MenuItemView::new("remove-favorite", t("ops.remove_favorite"))
            .action(MenuCmd::ToggleFavorite)
            .target(path.clone()),
        MenuItemView::new("properties", t("ops.properties"))
            .action(MenuCmd::Properties)
            .target(path),
    ]);
    let menu = MenuView { title: None, items };
    tx.focus_when_shown("menu/open", true);
    s.shell.overlays.menu = Some(menu);
    s.shell.overlays.menu_point = Some(point);
    s.shell.overlays.menu_trigger = Some(trigger);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::config::ConfigFile;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("cajonera-favorites-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn state_with_config(root: &Path) -> AppState {
        AppState {
            config: Some(ConfigFile::load(root.join("config.toml"))),
            ..AppState::default()
        }
    }

    fn favorite_labels(s: &AppState) -> Vec<String> {
        s.shell
            .sidebar
            .sections
            .iter()
            .find(|section| section.id == "favorites")
            .map(|section| section.rows.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn toggle_pins_unpins_and_persists_in_insertion_order() {
        let root = temp_root("toggle");
        let (a, b) = (root.join("alpha"), root.join("beta"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let mut s = state_with_config(&root);

        toggle_favorite(&mut s, &a);
        toggle_favorite(&mut s, &b);
        toggle_favorite(&mut s, &a);
        assert_eq!(favorite_labels(&s), ["beta"]);
        assert!(is_favorite(&s, &b));
        assert!(!is_favorite(&s, &a));

        let reloaded = ConfigFile::load(root.join("config.toml"));
        assert_eq!(
            reloaded.config().favorites.paths(),
            [cajonera_core::config::favorites::normalize_absolute(&b).unwrap()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn files_cannot_be_pinned_and_drops_add_only_folders() {
        let root = temp_root("drop");
        let folder = root.join("pinned");
        let file = root.join("note.txt");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&file, b"x").unwrap();
        let mut s = state_with_config(&root);

        toggle_favorite(&mut s, &file);
        assert!(favorite_labels(&s).is_empty());

        add_folders(&mut s, &[folder.clone(), file, folder]);
        assert_eq!(favorite_labels(&s), ["pinned"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_favorite_is_kept_visible_and_removable() {
        let root = temp_root("gone");
        let gone = root.join("no-such-folder");
        fs::write(
            root.join("config.toml"),
            format!("[favorites]\npaths = ['{}']\n", gone.display()),
        )
        .unwrap();
        let mut s = state_with_config(&root);
        rebuild_section(&mut s);

        let section = s
            .shell
            .sidebar
            .sections
            .iter()
            .find(|section| section.id == "favorites")
            .unwrap();
        assert_eq!(section.rows.len(), 1);
        assert_eq!(section.rows[0].label, "no-such-folder");
        assert_eq!(
            section.rows[0].tooltip.as_deref(),
            Some(gone.display().to_string().as_str())
        );

        toggle_favorite(&mut s, &gone);
        assert!(favorite_labels(&s).is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
