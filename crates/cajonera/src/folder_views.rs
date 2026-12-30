//! Folders that remember their view: applying it, saving it and the menu that does so.
//!
//! The rule is one sentence: a saved view changes only when the user asks. Any other
//! change is for now, and is gone when the pane leaves a folder with a saved view.
//! The normal view keeps following the pane, as it does without saved folders.

use std::path::{Path, PathBuf};

use cajonera_core::folder_views::{
    FolderLook, FolderViewLibrary, FolderViewSaver, FolderViewStore, LoadedFolderViews,
    ResolvedView, ViewOrigin,
};
use cajonera_core::{PaneFolderView, PaneId, PaneState, ToastLevel, ViewMode, session};

use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::views::files::grid::IconSize;
use crate::views::files::{FilesHost, FilesPane};
use crate::views::shell::{MenuCmd, MenuItemView, MenuView};

/// Rows a folder with a saved view buffers before it shows them unsorted. Until then it
/// opens already sorted.
pub const BUFFERED_ROWS: usize = 65_536;

#[derive(Default)]
pub struct FolderViews {
    pub library: FolderViewLibrary,
    saver: Option<FolderViewSaver>,
    /// Settings asked to clear everything and waits for the second press.
    pub confirm_clear: bool,
}

impl FolderViews {
    /// Wait for the last write before the program ends.
    pub fn finish(&mut self) {
        self.saver = None;
    }
}

/// What a menu entry does with the view of the open folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderViewCmd {
    /// Open the menu with the other commands.
    Menu,
    /// Keep the view on screen for this folder.
    Save,
    /// Apply it to the folders inside too, or stop doing so.
    ToggleBelow,
    /// Show the normal view here, whatever the folders above say.
    UseNormal,
    /// Drop what is saved here and follow the folder above.
    UseInherited,
}

/// What the status bar says about the open folder.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Hint {
    pub label: String,
    /// The view on screen is not the saved one.
    pub changed: bool,
}

pub fn install(s: &mut AppState, loaded: LoadedFolderViews) {
    s.folder_views.library = loaded.library;
    if loaded.damaged {
        s.push_toast(ToastLevel::Warning, t("folder_view.damaged"));
    }
    if let Some(paths) = s.history_paths() {
        let wake = s.wake.clone();
        let store = FolderViewStore::new(paths.folder_views_file());
        s.folder_views.saver = FolderViewSaver::start(store, move || {
            if let Some(wake) = &wake {
                wake();
            }
        });
    }
}

/// Show the reason when the last save failed.
pub fn poll(s: &mut AppState) -> bool {
    let saver = s.folder_views.saver.as_ref();
    let Some(reason) = saver.and_then(FolderViewSaver::take_error) else {
        return false;
    };
    s.push_toast(
        ToastLevel::Error,
        t_args("folder_view.save_failed", &[("reason", reason)]),
    );
    true
}

// ---- entering a folder ----------------------------------------------------------------

/// The view on screen in one pane.
fn live(s: &AppState, pane: &PaneState) -> FolderLook {
    let files = s.files.get(&pane.id).map(|files| files.files());
    FolderLook {
        mode: pane.view,
        sort: pane.dir.sort,
        spacing: Some(files.map_or(s.file_density, |f| f.density).values()),
        icon_size: files.map_or_else(|| normal_icon_size(s), |f| f.grid.icon_size.px() as u16),
        group_by_kind: files.is_some_and(|f| f.grid.group_by_kind),
    }
}

fn normal_icon_size(s: &AppState) -> u16 {
    match s.icon_size {
        0 => IconSize::DEFAULT,
        size => size,
    }
}

/// Give `pane` the view of the folder it is entering, before anything of it is drawn.
/// Returns the part that lives in the mounted file view; see [`dress`].
pub fn enter(s: &mut AppState, pane: PaneId, path: &Path) -> Option<FolderLook> {
    let state = s.pane(pane)?;
    let normal = match (&state.folder_view.applied, state.folder_view.normal) {
        (Some(_), Some(normal)) => normal,
        _ => live(s, state),
    };
    let resolved = s.folder_views.library.resolve(path);
    let mut look = resolved.look.unwrap_or(FolderLook {
        spacing: None,
        icon_size: normal_icon_size(s),
        ..normal
    });
    look.spacing.get_or_insert(s.file_density.values());
    let state = s.pane_mut(pane)?;
    state.view = look.mode;
    state.dir.sort = look.sort;
    state.folder_view = PaneFolderView {
        origin: resolved.origin,
        applied: resolved.look,
        normal: Some(normal),
    };
    Some(look)
}

/// Apply the icon size and the grouping to a file view.
pub fn dress(files: &mut FilesPane, look: FolderLook) {
    if let Some(v) = look.spacing {
        files.files_mut().density = crate::views::files::Density::custom(v);
    }
    files.files_mut().grid.set_icon_size(look.icon_size);
    files.set_group_by_kind(look.group_by_kind);
}

/// Whether `pane` shows a saved view, its own or an inherited one.
pub fn applied(s: &AppState, pane: PaneId) -> bool {
    s.pane(pane)
        .is_some_and(|pane| pane.folder_view.applied.is_some())
}

// ---- icon size ------------------------------------------------------------------------

/// Icon size of the active pane.
pub fn icon_size(s: &AppState) -> u16 {
    s.active_pane_id()
        .map_or_else(|| normal_icon_size(s), |pane| icon_size_in(s, pane))
}

pub fn icon_size_in(s: &AppState, pane: PaneId) -> u16 {
    match s.pane(pane) {
        Some(pane) if pane.folder_view.applied.is_some() => live(s, pane).icon_size,
        _ => normal_icon_size(s),
    }
}

/// The size Ctrl+0 goes back to: the saved one here, or the configured one.
pub fn reset_icon_size(s: &mut AppState) {
    let saved = s
        .workspace
        .active_pane()
        .and_then(|pane| pane.folder_view.applied)
        .map(|look| look.icon_size);
    let size = saved.unwrap_or_else(|| s.default_icon_size());
    pick_icon_size(s, size);
}

/// The user picked a size in the active pane; see [`pick_icon_size_in`].
pub fn pick_icon_size(s: &mut AppState, size: u16) {
    match s.active_pane_id() {
        Some(pane) => pick_icon_size_in(s, pane, size),
        None => s.set_icon_size(size),
    }
}

/// The user picked a size in a pane. With a saved view on screen only that pane changes;
/// otherwise the normal size does, in every pane that shows it.
pub fn pick_icon_size_in(s: &mut AppState, id: PaneId, size: u16) {
    let Some(pane) = s.pane(id) else {
        return s.set_icon_size(size);
    };
    let before = pane.folder_view.normal;
    if pane.folder_view.applied.is_some() {
        if let Some(files) = s.files.get_mut(&id) {
            files.files_mut().grid.set_icon_size(size);
        }
        return;
    }
    s.set_icon_size(size);
    // Saving the view of this folder gives the normal size back, so keep it.
    if let Some(pane) = s.pane_mut(id) {
        pane.folder_view.normal = before;
    }
}

/// `size` is the normal one from now on, wherever each pane is.
pub fn normal_icon_size_changed(s: &mut AppState, size: u16) {
    for pane in all_panes(s) {
        if let Some(normal) = s
            .pane_mut(pane)
            .and_then(|pane| pane.folder_view.normal.as_mut())
        {
            normal.icon_size = size;
        }
    }
}

// ---- commands -------------------------------------------------------------------------

fn all_panes(s: &AppState) -> Vec<PaneId> {
    s.workspace.all_pane_ids()
}

/// The folder on screen. `None` while the pane shows Trash, bookmarks, a tag or Home.
fn open_folder(s: &AppState) -> Option<&PaneState> {
    if s.trash.open {
        return None;
    }
    if s.bookmarks.active || s.tags.active_tag.is_some() {
        return None;
    }
    s.workspace
        .active_pane()
        .filter(|pane| pane.nav.current.folder().is_some())
}

fn changed(s: &AppState, pane: &PaneState) -> bool {
    let live = live(s, pane);
    pane.folder_view.applied.is_some_and(|saved| {
        // The other views show neither the icon size nor the grouping.
        let icons = saved.mode == ViewMode::Grid;
        let sized = icons || saved.mode == ViewMode::Photos;
        let saved_size = saved.icon_size.clamp(IconSize::MIN, IconSize::MAX);
        saved.mode != live.mode
            || saved.sort != live.sort
            || saved.spacing.unwrap_or(s.file_density.values()) != live.spacing.unwrap_or_default()
            || sized && saved_size != live.icon_size
            || icons && saved.group_by_kind != live.group_by_kind
    })
}

pub fn run(s: &mut AppState, cmd: FolderViewCmd) {
    let Some(pane) = open_folder(s) else { return };
    let Some(path) = pane.nav.current.folder().map(Path::to_path_buf) else {
        return;
    };
    let (id, look) = (pane.id, live(s, pane));
    let own = s.folder_views.library.own(&path).cloned();
    let library = &mut s.folder_views.library;
    let (stored, message) = match cmd {
        FolderViewCmd::Menu => return,
        FolderViewCmd::Save => {
            let below = own.as_ref().is_some_and(|own| own.apply_below);
            (library.set(&path, Some(look), below), "folder_view.saved")
        }
        FolderViewCmd::ToggleBelow => match own {
            Some(own) => {
                let key = if own.apply_below {
                    "folder_view.below_off"
                } else {
                    "folder_view.below_on"
                };
                (library.set(&path, own.view, !own.apply_below), key)
            }
            None => (library.set(&path, Some(look), true), "folder_view.below_on"),
        },
        FolderViewCmd::UseNormal => {
            library.remove(&path);
            let inherited = library.above(&path).is_some();
            let stored = !inherited || library.set(&path, None, false);
            (stored, "folder_view.normal_again")
        }
        FolderViewCmd::UseInherited => (library.remove(&path), "folder_view.inherited_again"),
    };
    if !stored {
        s.push_toast(ToastLevel::Error, t("folder_view.unsupported_path"));
        return;
    }
    give_back_normal_size(s, id);
    library_changed(s);
    let name = folder_name(&path);
    s.push_toast(ToastLevel::Success, t_args(message, &[("name", name)]));
}

/// Promote the live sizes to a folder override and undo the temporary
/// change to the shared defaults, including the values written on release.
fn give_back_normal_size(s: &mut AppState, pane: PaneId) {
    let Some(pane) = s.pane(pane) else { return };
    let Some(path) = pane.nav.current.folder() else {
        return;
    };
    if pane.folder_view.applied.is_some() || s.folder_views.library.resolve(path).look.is_none() {
        return;
    }
    let Some(normal) = pane.folder_view.normal else {
        return;
    };
    let spacing = normal.spacing.filter(|v| *v != s.file_density.values());
    let zoom = (normal.icon_size != normal_icon_size(s)).then_some(normal.icon_size);
    if spacing.is_some() || zoom.is_some() {
        crate::views::sizing::restore_defaults(s, spacing, zoom);
    }
}

/// A slider release in a remembered folder edits only that folder's sizes.
/// Never silently edit an ancestor or save an unrelated sort/view change.
pub(crate) fn update_saved_sizes(s: &mut AppState, zoom: bool) {
    let Some(pane) = open_folder(s) else { return };
    let Some(path) = pane.nav.current.folder().map(Path::to_path_buf) else {
        return;
    };
    let Some(own) = s.folder_views.library.own(&path) else {
        return;
    };
    let Some(mut saved) = own.view else { return };
    let below = own.apply_below;
    let current = live(s, pane);
    if zoom {
        saved.icon_size = current.icon_size;
    } else {
        saved.spacing = current.spacing;
    }
    if Some(saved) == own.view {
        return;
    }
    if s.folder_views.library.set(&path, Some(saved), below) {
        // Keep unsaved view and sort changes in this pane.
        if let Some(p) = s
            .workspace
            .active_pane()
            .map(|p| p.id)
            .and_then(|id| s.pane_mut(id))
        {
            p.folder_view.applied = Some(saved);
        }
        library_changed(s);
    }
}

/// Forget every saved folder.
pub fn clear(s: &mut AppState) {
    s.folder_views.confirm_clear = false;
    if s.folder_views.library.clear() {
        library_changed(s);
    }
}

/// Follow folders renamed or moved by an operation, an undo or a redo.
pub fn folders_moved(s: &mut AppState, moves: &[(PathBuf, PathBuf)]) -> bool {
    let changed = s.folder_views.library.relocate(moves);
    if changed {
        library_changed(s);
    }
    changed
}

/// Save the library and update every pane, in any tab, whose folder it changed.
fn library_changed(s: &mut AppState) {
    if let Some(saver) = &s.folder_views.saver {
        saver.save(&s.folder_views.library);
    }
    s.windows
        .broadcast(&s.folder_views.library, |other, library| {
            other.folder_views.library = library;
            apply_library(other);
        });
    apply_library(s);
}

fn apply_library(s: &mut AppState) {
    for id in all_panes(s) {
        let Some(pane) = s.pane(id) else { continue };
        let Some(path) = pane.nav.current.folder() else {
            continue;
        };
        let resolved = s.folder_views.library.resolve(path);
        if resolved.look != pane.folder_view.applied {
            reapply(s, id, resolved);
        } else if let Some(pane) = s.pane_mut(id) {
            pane.folder_view.origin = resolved.origin;
        }
    }
    s.mark_session_dirty();
    s.sync_shell();
}

fn reapply(s: &mut AppState, id: PaneId, resolved: ResolvedView) {
    let Some(pane) = s.pane(id) else { return };
    let live = live(s, pane);
    // What was changed in this folder stays with it, so the normal view is the one the
    // pane came in with.
    let normal = pane.folder_view.normal.unwrap_or(live);
    let mut look = resolved.look.unwrap_or(FolderLook {
        spacing: None,
        icon_size: normal_icon_size(s),
        ..normal
    });
    look.spacing.get_or_insert(s.file_density.values());
    let resort = pane.dir.sort != look.sort;
    if let Some(pane) = s.pane_mut(id) {
        pane.view = look.mode;
        pane.folder_view = PaneFolderView {
            origin: resolved.origin,
            applied: resolved.look,
            normal: Some(normal),
        };
    }
    if let Some(files) = s.files.get_mut(&id) {
        files.set_mode(look.mode);
        dress(files, look);
        files.files_mut().mark_visible_dirty();
    }
    if resort {
        s.request_sort(id, look.sort);
    }
}

// ---- texts and menu -------------------------------------------------------------------

fn folder_name(path: &Path) -> String {
    session::tab_title_for_path(path)
}

/// What the status bar shows for the open folder; nothing when its view is the normal one.
pub fn hint(s: &AppState) -> Option<Hint> {
    let pane = open_folder(s)?;
    let label = match &pane.folder_view.origin {
        ViewOrigin::Normal => return None,
        ViewOrigin::Own if pane.folder_view.applied.is_none() => t("folder_view.hint.normal"),
        ViewOrigin::Own => t("folder_view.hint.own"),
        ViewOrigin::Inherited(from) => {
            t_args("folder_view.hint.inherited", &[("name", folder_name(from))])
        }
    };
    Some(Hint {
        label,
        changed: changed(s, pane),
    })
}

/// Whether there is an open folder to save a view for.
pub fn available(s: &AppState) -> bool {
    open_folder(s).is_some()
}

/// Whether the view on screen is the one saved for this folder.
pub fn is_saved(s: &AppState) -> bool {
    open_folder(s).is_some_and(|pane| {
        pane.folder_view.origin == ViewOrigin::Own
            && pane.folder_view.applied.is_some()
            && !changed(s, pane)
    })
}

pub fn menu_model(s: &AppState) -> Option<MenuView> {
    let pane = open_folder(s)?;
    let path = pane.nav.current.folder()?;
    let own = s.folder_views.library.own(path);
    let own_view = own.is_some_and(|own| own.view.is_some());
    let saved = is_saved(s);
    let entry =
        |key: &str, label: String, enabled: bool, checked: bool, cmd: FolderViewCmd| MenuItemView {
            enabled,
            checked,
            ..MenuItemView::new(key, label).action(MenuCmd::FolderView(cmd))
        };
    let save = if own_view && !saved {
        t("folder_view.save_changes")
    } else {
        t("folder_view.save")
    };
    let below = own.is_some_and(|own| own.apply_below);
    let mut items = vec![
        entry("folder-view-save", save, !saved, saved, FolderViewCmd::Save),
        entry(
            "folder-view-below",
            t("folder_view.apply_below"),
            true,
            below,
            FolderViewCmd::ToggleBelow,
        ),
        MenuItemView::separator(),
        entry(
            "folder-view-normal",
            t("folder_view.use_normal"),
            pane.folder_view.applied.is_some(),
            false,
            FolderViewCmd::UseNormal,
        ),
    ];
    if own.is_some()
        && let Some(above) = s.folder_views.library.above(path)
    {
        let name = folder_name(Path::new(&above.path));
        items.push(entry(
            "folder-view-inherit",
            t_args("folder_view.use_inherited", &[("name", name)]),
            true,
            false,
            FolderViewCmd::UseInherited,
        ));
    }
    let name = folder_name(path);
    Some(MenuView {
        title: Some(t_args("folder_view.title", &[("name", name)])),
        items,
    })
}

#[cfg(test)]
#[path = "folder_views_tests.rs"]
mod tests;
