//! The app shell: tab strip, sidebar / main / inspector row, status bar and the overlay
//! layer, composed from the region views (design §2, architecture §5.2).

use std::path::{Component, Path, PathBuf};

use super::files::FilesHost;
use super::{
    Ink, badge, breadcrumbs, files, glyph, hairline, icons, metrics, mono, sidebar, status, tabs,
    toolbar, txt,
};
use cajonera_core::{Command, ConflictDecision};

use crate::i18n::{self, t, t_args};
use crate::state::AppState;
use crate::theme::{
    self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_HEADING, TYPE_MICRO, TYPE_MONO, TYPE_SMALL,
    TYPE_SMALL_MEDIUM,
};
use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col, el, row};

/// What the active pane's file view is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaneLoadState {
    /// The directory is empty.
    #[default]
    Empty,
    /// The listing is streaming in.
    Loading,
    /// Entries are available.
    Ready,
    /// The read failed; the previous listing may stay visible.
    Failed,
}

/// One file row in the shell's placeholder file view (W11 owns the real views).
#[derive(Clone, Debug, Default)]
pub struct FileRow {
    /// Display name.
    pub name: String,
    /// Size in bytes (None for folders).
    pub size: Option<u64>,
    /// Already-formatted modified time.
    pub modified: Option<String>,
    /// Whether it is a folder.
    pub dir: bool,
}

/// The file area of one pane.
#[derive(Clone, Debug, Default)]
pub struct PaneContent {
    /// Directory title.
    pub title: String,
    /// Loading state.
    pub state: PaneLoadState,
    /// OS error message when the read failed.
    pub error: Option<String>,
    /// Entries in display order.
    pub rows: Vec<FileRow>,
}

/// One pane: its toolbar, its file area and whether it owns the keyboard.
#[derive(Clone, Debug, Default)]
pub struct PaneView {
    /// Pane id.
    pub id: u32,
    /// Active pane (accent cues, keyboard shortcuts).
    pub active: bool,
    /// Per-pane toolbar.
    pub toolbar: toolbar::ToolbarView,
    /// File area.
    pub content: PaneContent,
}

impl PaneView {
    /// A representative pane for previews and headless tests.
    #[cfg(test)]
    pub fn sample(id: u32, active: bool) -> Self {
        Self {
            id,
            active,
            toolbar: toolbar::ToolbarView::sample(),
            content: PaneContent {
                title: "proyecto".into(),
                state: PaneLoadState::Ready,
                error: None,
                rows: vec![
                    FileRow {
                        name: "src".into(),
                        size: None,
                        modified: Some("10:24".into()),
                        dir: true,
                    },
                    FileRow {
                        name: "assets".into(),
                        size: None,
                        modified: Some("09:12".into()),
                        dir: true,
                    },
                    FileRow {
                        name: "main.rs".into(),
                        size: Some(4_312),
                        modified: Some("10:24".into()),
                        dir: false,
                    },
                    FileRow {
                        name: "README.md".into(),
                        size: Some(1_126),
                        modified: Some("09:12".into()),
                        dir: false,
                    },
                ],
            },
        }
    }
}

/// What a context-menu entry does when pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuCmd {
    /// Informational entry only.
    #[default]
    None,
    /// Open the cursor entry (folder navigates, file launches).
    Open,
    /// Open the cursor folder in a new tab.
    OpenTab,
    /// Copy the selection into the clipboard.
    Copy,
    /// Cut the selection into the clipboard.
    Cut,
    /// Paste the clipboard into the active pane.
    Paste,
    /// Rename the single selected entry.
    Rename,
    /// Move the selection to the trash.
    Trash,
    /// Delete the selection permanently (asks first).
    Delete,
    /// Create a folder (name dialog).
    NewFolder,
    /// Create an empty file (name dialog).
    NewFile,
    /// Select every entry.
    SelectAll,
    /// Clear the selection.
    DeselectAll,
    /// Show or hide hidden entries.
    ToggleHidden,
    /// Open a terminal in the active pane.
    OpenTerminal,
    /// Reload the active pane.
    Refresh,
    /// Empty the internal clipboard.
    ClearClipboard,
}

/// One context-menu entry.
#[derive(Clone, Debug, Default)]
pub struct MenuItemView {
    /// Stable id.
    pub key: String,
    /// Already-translated label.
    pub label: String,
    /// Right-aligned shortcut hint.
    pub shortcut: Option<String>,
    /// Destructive action.
    pub danger: bool,
    /// Enabled.
    pub enabled: bool,
    /// Checked (view mode, show hidden).
    pub checked: bool,
    /// Action dispatched on press.
    pub action: MenuCmd,
}

impl MenuItemView {
    /// An enabled, unchecked item.
    pub fn new(key: &str, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            enabled: true,
            ..Self::default()
        }
    }

    /// The same item bound to a shell action.
    pub fn action(mut self, action: MenuCmd) -> Self {
        self.action = action;
        self
    }
}

/// A context menu.
#[derive(Clone, Debug, Default)]
pub struct MenuView {
    /// Optional small heading.
    pub title: Option<String>,
    /// Items in order.
    pub items: Vec<MenuItemView>,
}

/// A modal dialog.
#[derive(Clone, Debug, Default)]
pub struct DialogView {
    /// Dialog title.
    pub title: String,
    /// Message body.
    pub message: String,
    /// Primary button label.
    pub confirm: String,
    /// Secondary button label, if any.
    pub cancel: Option<String>,
    /// Whether the primary action is destructive.
    pub danger: bool,
}

/// What the name-entry dialog will do with the typed name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NameKind {
    /// Create a folder in the active pane.
    #[default]
    NewFolder,
    /// Create an empty file in the active pane.
    NewFile,
    /// Rename this entry inside its own folder.
    Rename(PathBuf),
}

/// The single-field dialog behind Rename and New Folder/File.
#[derive(Clone, Debug, Default)]
pub struct NameDialog {
    /// Commit target.
    pub kind: NameKind,
    /// Text being typed.
    pub text: String,
}

impl NameDialog {
    /// Title of the dialog in the current catalog.
    pub fn title(&self) -> String {
        match self.kind {
            NameKind::NewFolder => t("ops.new_folder"),
            NameKind::NewFile => t("ops.new_file"),
            NameKind::Rename(_) => t("dialog.rename.title"),
        }
    }
}

/// What a confirmation dialog does when accepted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfirmCmd {
    /// Nothing (a purely informational dialog).
    #[default]
    None,
    /// Permanently delete the active pane's selection.
    DeleteSelection,
}

/// A modal confirmation with a real consequence behind its primary button.
#[derive(Clone, Debug, Default)]
pub struct ConfirmDialog {
    /// Dialog title.
    pub title: String,
    /// Message body.
    pub message: String,
    /// Primary button label.
    pub confirm: String,
    /// What the primary button runs.
    pub action: ConfirmCmd,
}

/// A toast.
#[derive(Clone, Debug, Default)]
pub struct ToastView {
    /// Message.
    pub message: String,
}

/// Everything that floats above the shell.
#[derive(Clone, Debug, Default)]
pub struct OverlayView {
    /// Context menu, if open.
    pub menu: Option<MenuView>,
    /// Where the context menu was requested (window points); None anchors it top right.
    pub menu_point: Option<(f32, f32)>,
    /// Key of the control that opened the context menu (focus returns to it when it closes).
    pub menu_trigger: Option<String>,
    /// Modal dialog, if open.
    pub dialog: Option<DialogView>,
    /// Rename / new folder / new file dialog, if open.
    pub name_dialog: Option<NameDialog>,
    /// Confirmation dialog with a real consequence, if open.
    pub confirm: Option<ConfirmDialog>,
    /// Task center sheet, if open.
    pub task_center: bool,
    /// Toasts, oldest first.
    pub toasts: Vec<ToastView>,
}

/// The whole window's view state.
///
/// This is the one struct the integrator needs to hang off AppState (or fill per frame
/// with ShellView::from_state). All fields are plain data.
#[derive(Clone, Debug)]
pub struct ShellView {
    /// Resolved appearance.
    pub appearance: theme::Appearance,
    /// Narrow window layout (design §2.3).
    pub narrow: bool,
    /// Sidebar hidden.
    pub sidebar_collapsed: bool,
    /// Sidebar peeking over the content (narrow layout).
    pub sidebar_peek: bool,
    /// Inspector visible.
    pub inspector_open: bool,
    /// Inspector width.
    pub inspector_width: f32,
    /// Tab strip.
    pub tabs: tabs::TabStripView,
    /// One or two panes.
    pub panes: Vec<PaneView>,
    /// Sidebar.
    pub sidebar: sidebar::SidebarView,
    /// Status bar.
    pub status: status::StatusView,
    /// Menus, dialogs and toasts.
    pub overlays: OverlayView,
}

impl Default for ShellView {
    fn default() -> Self {
        Self {
            appearance: theme::Appearance::Dark,
            narrow: false,
            sidebar_collapsed: false,
            sidebar_peek: false,
            inspector_open: false,
            inspector_width: metrics::INSPECTOR,
            tabs: tabs::TabStripView::default(),
            panes: vec![PaneView::default()],
            sidebar: sidebar::SidebarView::default(),
            status: status::StatusView::default(),
            overlays: OverlayView::default(),
        }
    }
}

impl ShellView {
    /// Index of the pane that owns the keyboard (the first active pane, else the first).
    pub fn active_pane_index(&self) -> Option<usize> {
        self.panes
            .iter()
            .position(|pane| pane.active)
            .or(if self.panes.is_empty() { None } else { Some(0) })
    }

    /// The pane that owns the keyboard.
    pub fn active_pane(&self) -> Option<&PaneView> {
        self.active_pane_index()
            .and_then(|index| self.panes.get(index))
    }

    /// The pane that owns the keyboard, mutably.
    pub fn active_pane_mut(&mut self) -> Option<&mut PaneView> {
        let index = self.active_pane_index()?;
        self.panes.get_mut(index)
    }

    /// The active pane's toolbar.
    pub fn active_toolbar(&self) -> Option<&toolbar::ToolbarView> {
        self.active_pane().map(|pane| &pane.toolbar)
    }

    /// The active pane's toolbar, mutably.
    pub fn active_toolbar_mut(&mut self) -> Option<&mut toolbar::ToolbarView> {
        self.active_pane_mut().map(|pane| &mut pane.toolbar)
    }

    /// The active tab, if any.
    pub fn active_tab(&self) -> Option<&tabs::TabView> {
        self.tabs.active_tab()
    }

    /// Fill the shell model from the live app state.
    ///
    /// A shell that already carries tabs is kept as it is (so actions, focus paths and
    /// scroll survive a refresh); a fresh state starts from the launch frame. Only the
    /// fields AppState carries outside the shell are refreshed.
    pub fn from_state(s: &AppState) -> Self {
        let mut v = if s.shell.tabs.tabs.is_empty() {
            Self::launch()
        } else {
            s.shell.clone()
        };
        if !s.status.is_empty() {
            v.status.message = Some(s.status.clone());
        }
        v.overlays.toasts = s
            .toasts
            .iter()
            .cloned()
            .map(|message| ToastView { message })
            .collect();
        v
    }

    /// The startup window: the user's home in one pane, Places in the sidebar, one tab.
    ///
    /// No listing runs yet, so the pane starts in the empty state. Everything shown is
    /// real (existing directories); missing places are simply omitted.
    pub fn launch() -> Self {
        let home = home_dir();
        let mut v = Self::launch_at(home.as_deref());
        // The real launch reads the platform's user directories (XDG on Linux,
        // Known Folders on Windows) and the mounted volumes. launch_at stays
        // deterministic for headless scenes and tests.
        let user = cajonera_core::platform::UserDirs::discover();
        v.sidebar = startup_sidebar(home.as_deref(), Some(&user));
        add_volumes(&mut v.sidebar);
        v
    }

    /// [`Self::launch`] for an explicit home. Headless scenes pass a deterministic
    /// fixture directory instead of reading the user's environment.
    pub fn launch_at(home: Option<&Path>) -> Self {
        let mut v = Self::default();
        let title = home
            .map(folder_label)
            .unwrap_or_else(|| t("nav.sidebar.home"));
        v.tabs = tabs::TabStripView {
            tabs: vec![tabs::TabView {
                id: "home".into(),
                title: title.clone(),
                tooltip: home.map(|path| path.display().to_string()),
                status: tabs::TabStatus::None,
                closable: false,
            }],
            active: 0,
            narrow: false,
        };
        let pane = PaneView {
            id: 0,
            active: true,
            toolbar: toolbar::ToolbarView {
                first_pane: true,
                active: true,
                up: home.is_some(),
                path: breadcrumbs::BreadcrumbsView {
                    segments: home
                        .map(|path| path_segments(path, home))
                        .unwrap_or_default(),
                    active_pane: true,
                    ..breadcrumbs::BreadcrumbsView::default()
                },
                ..toolbar::ToolbarView::default()
            },
            content: PaneContent {
                title,
                state: PaneLoadState::Empty,
                error: None,
                rows: Vec::new(),
            },
        };
        v.panes = vec![pane];
        v.sidebar = startup_sidebar(home, None);
        v
    }

    /// A representative window (design §2.1) for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        Self {
            inspector_open: true,
            tabs: tabs::TabStripView::sample(),
            panes: vec![PaneView::sample(0, true)],
            sidebar: sidebar::SidebarView::sample(),
            status: status::StatusView::sample(),
            ..Self::default()
        }
    }

    /// The narrow layout (design §2.3): sidebar as a peek, inspector as a sheet and the
    /// view switcher folded into the overflow menu.
    #[cfg(test)]
    pub fn sample_narrow() -> Self {
        let mut v = Self::sample();
        v.narrow = true;
        v.sidebar_collapsed = true;
        v.sidebar_peek = true;
        v.tabs.narrow = true;
        for pane in &mut v.panes {
            pane.toolbar = toolbar::ToolbarView::sample_narrow();
        }
        v.status.narrow = true;
        v
    }

    /// The window with a context menu, a confirm dialog and a toast open.
    #[cfg(test)]
    pub fn sample_overlays() -> Self {
        let mut v = Self::sample();
        v.overlays = OverlayView {
            menu: Some(MenuView {
                title: None,
                items: vec![
                    MenuItemView {
                        shortcut: Some("Enter".into()),
                        ..MenuItemView::new("open", t("ops.open"))
                    },
                    MenuItemView::new("open-tab", t("ops.open_new_tab")),
                    MenuItemView {
                        danger: true,
                        ..MenuItemView::new("trash", t("ops.trash"))
                    },
                ],
            }),
            menu_point: Some((160.0, 240.0)),
            menu_trigger: None,
            task_center: false,
            dialog: Some(DialogView {
                title: t("delete.title"),
                message: t("delete.confirm"),
                confirm: t("ops.delete"),
                cancel: Some(t("common.cancel")),
                danger: true,
            }),
            toasts: vec![ToastView {
                message: t("settings.saved"),
            }],
            ..OverlayView::default()
        };
        v
    }
}

/// The user's home directory, from the platform environment variable.
mod keys;
mod layout;
mod overlays;
mod path;

use self::path::{add_volumes, folder_label, home_dir, path_segments, startup_sidebar};
pub use keys::{close_breadcrumb_overflow, close_overflow, path_key, search_key};
pub use layout::view;

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn test_view(state: &(AppState, ShellView), _cx: &mut rune::Cx<(AppState, ShellView)>) -> El {
        view(&state.0, &state.1)
    }

    fn runtime(m: ShellView, width: f32) -> Runtime<(AppState, ShellView)> {
        let mut rt = Runtime::new(
            (AppState::default(), m),
            test_view,
            (width, 760.0),
            Env::new(true, 1.0),
        );
        let _ = rt.frame(0.0);
        rt
    }

    #[test]
    fn shell_renders_its_regions() {
        on_big_stack(|| {
            let rt = runtime(ShellView::sample(), 1180.0);
            for key in [
                "shell",
                "tab-strip",
                "tabs/new",
                "sidebar",
                "toolbar",
                "status-bar",
                "inspector",
            ] {
                assert!(rt.find(key).is_some(), "missing key {key}");
            }
        });
    }

    #[test]
    fn narrow_shell_folds_the_view_switcher_and_peeks_the_sidebar() {
        on_big_stack(|| {
            let rt = runtime(ShellView::sample_narrow(), 800.0);
            assert!(
                rt.find("toolbar/views").is_none(),
                "the switcher folds into the overflow menu"
            );
            assert!(
                rt.find("sidebar-peek").is_some(),
                "the sidebar peeks in the narrow layout"
            );
            assert!(
                rt.find("inspector-sheet").is_some(),
                "the inspector becomes a sheet"
            );
        });
    }

    #[test]
    fn invalid_path_and_failed_listing_stay_visible() {
        on_big_stack(|| {
            let mut m = ShellView::sample();
            m.panes[0].content.state = PaneLoadState::Failed;
            m.panes[0].content.error = Some("permission denied".into());
            m.panes[0].toolbar.path = crate::views::breadcrumbs::BreadcrumbsView::sample_invalid();
            let rt = runtime(m, 1180.0);
            assert!(
                rt.find("path-field").is_some(),
                "the path field keeps the invalid text"
            );
            assert!(
                rt.find("files/error").is_some(),
                "the error panel replaces the listing"
            );
        });
    }

    #[test]
    fn loading_pane_renders_skeletons() {
        on_big_stack(|| {
            let mut m = ShellView::sample();
            m.panes[0].content.state = PaneLoadState::Loading;
            let rt = runtime(m, 1180.0);
            assert!(
                rt.find("files/loading").is_some(),
                "the loading state draws skeleton rows"
            );
        });
    }

    #[test]
    fn split_view_renders_two_independent_panes_in_light_theme() {
        on_big_stack(|| {
            let mut m = ShellView::sample();
            m.appearance = theme::Appearance::Light;
            m.panes = vec![PaneView::sample(0, true), PaneView::sample(1, false)];
            let rt = runtime(m, 1180.0);
            assert!(rt.find("pane/0").is_some(), "first pane");
            assert!(rt.find("pane/1").is_some(), "second pane");
            assert!(
                rt.find("divider/panes").is_some(),
                "draggable divider between panes"
            );
        });
    }

    #[test]
    fn conflict_dialog_renders_every_real_choice() {
        on_big_stack(|| {
            let mut state = AppState::default();
            state.conflict = Some(crate::state::ConflictUi {
                id: cajonera_core::OpId(7),
                source: PathBuf::from("C:/src/a.txt"),
                destination: PathBuf::from("C:/dst/a.txt"),
            });
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("overlay/conflict").is_some());
            for key in [
                "conflict/replace",
                "conflict/rename",
                "conflict/keep-both",
                "conflict/merge",
                "conflict/cancel",
                "conflict/apply-all",
            ] {
                assert!(rt.find(key).is_some(), "missing {key}");
            }
        });
    }

    #[test]
    fn overlays_render_last() {
        on_big_stack(|| {
            let rt = runtime(ShellView::sample_overlays(), 1180.0);
            for key in ["overlay/menu", "overlay/dialog", "overlay/toasts"] {
                assert!(rt.find(key).is_some(), "missing overlay {key}");
            }
        });
    }

    fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
        view(state, &state.shell)
    }

    fn app_runtime(shell: ShellView) -> Runtime<AppState> {
        let state = AppState {
            shell,
            ..AppState::default()
        };
        let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt
    }

    fn press(rt: &mut Runtime<AppState>, key: Key, mods: rune::Mods) {
        rt.key(KeyEvent { key, mods });
        let _ = rt.frame(0.0);
    }

    #[test]
    fn keyboard_shortcuts_reach_the_shell_actions() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            press(&mut rt, Key::Command('b'), rune::Mods::CMD);
            assert!(rt.state.shell.sidebar_collapsed, "Ctrl+B hides the sidebar");
            press(&mut rt, Key::Command('f'), rune::Mods::CMD);
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/search"),
                "Ctrl+F focuses the search entry"
            );
        });
    }

    #[test]
    fn overflow_menu_returns_focus_to_its_trigger() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.update(|_, tx| tx.focus("toolbar/overflow", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.shell.panes[0].toolbar.overflow_open,
                "Space opens the overflow menu"
            );
            assert_eq!(
                rt.presented_focus_key(),
                Some("overflow/details"),
                "the first menu item takes focus"
            );
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(
                !rt.state.shell.panes[0].toolbar.overflow_open,
                "Escape closes the menu"
            );
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/overflow"),
                "focus returns to the trigger"
            );
        });
    }

    #[test]
    fn at_rest_the_shell_requests_no_frames() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            let _ = rt.frame(1.0);
            let _ = rt.frame(1.0);
            assert!(!rt.animating(), "the chrome has no permanent animation");
        });
    }

    #[test]
    fn from_state_keeps_a_live_shell_model() {
        let mut state = AppState {
            shell: ShellView::sample(),
            ..AppState::default()
        };
        state.shell.sidebar_collapsed = true;
        let kept = ShellView::from_state(&state);
        assert!(kept.sidebar_collapsed, "actions are not reset by a refresh");
        assert_eq!(kept.tabs.tabs.len(), state.shell.tabs.tabs.len());
        let launch = ShellView::from_state(&AppState::default());
        assert_eq!(launch.tabs.tabs.len(), 1, "a fresh state starts at launch");
    }

    #[test]
    fn the_shell_hosts_the_file_views() {
        use crate::views::files::FilesHost;
        use cajonera_core::ViewMode;
        use cajonera_core::session::Workspace;

        let root = PathBuf::from("C:/work");
        let mut workspace = Workspace::new();
        workspace.open_tab(&root, ViewMode::Details);
        let pane = workspace.active_pane().expect("a pane").id;
        let mut state = AppState {
            workspace,
            ..AppState::default()
        };
        state.sync_shell();
        // No mounted view yet: the host answers with the stand-in state.
        assert!(state.files_pane().is_none());
        assert!(state.entries().is_empty());
        // First use mounts one pane per id.
        state.files_pane_mut().set_entries(Vec::new());
        assert!(state.files_pane().is_some());
        assert!(state.files.contains_key(&pane), "one mounted pane per id");
        let (files, entries) = state.split_mut();
        assert_eq!(files.mode, ViewMode::Details);
        assert!(entries.is_empty());
    }

    #[test]
    fn a_mounted_listing_renders_the_file_view() {
        use cajonera_core::session::Workspace;
        use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};

        on_big_stack(|| {
            let root = PathBuf::from("C:/work");
            let mut workspace = Workspace::new();
            workspace.open_tab(&root, ViewMode::Details);
            let mut state = AppState {
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            state.files_pane_mut().change_directory(
                root.clone(),
                vec![FileEntry {
                    id: 1,
                    path: root.join("src"),
                    name: "src".into(),
                    kind: EntryKind::Dir,
                    hidden: false,
                    size: None,
                    modified: None,
                    mime: None,
                    icon: String::new(),
                    meta: MetaState::Pending,
                }],
            );
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(
                rt.find("files/details/rows").is_some(),
                "the active pane mounts the real details view"
            );
        });
    }

    #[test]
    fn activate_pane_moves_the_workspace_focus() {
        use cajonera_core::session::Workspace;
        use cajonera_core::{SplitAxis, ViewMode};
        let root = PathBuf::from("C:/work");
        let mut workspace = Workspace::new();
        workspace.open_tab(&root, ViewMode::Details);
        let second = workspace
            .split_active(SplitAxis::Horizontal, 0.5, &root, ViewMode::List)
            .expect("the split opens a second pane");
        let first = {
            let tab = workspace.active_tab().expect("one tab");
            let leaves = cajonera_core::session::pane_leaves(&tab.root);
            leaves
                .into_iter()
                .find(|id| *id != second)
                .expect("the first pane survives the split")
        };
        let mut state = AppState {
            workspace,
            ..AppState::default()
        };
        state.sync_shell();
        keys::activate_pane(&mut state, first.0);
        assert_eq!(
            state.workspace.active_tab().map(|tab| tab.active_pane),
            Some(first)
        );
        assert!(
            state
                .shell
                .panes
                .iter()
                .any(|pane| pane.id == first.0 && pane.active),
            "the shell projection follows"
        );
    }

    // ---- operations, search, journal and places -----------------------------

    fn entry(id: u32, path: PathBuf) -> cajonera_core::FileEntry {
        cajonera_core::FileEntry {
            id,
            name: path.file_name().unwrap_or_default().to_os_string(),
            path,
            kind: cajonera_core::EntryKind::File,
            hidden: false,
            size: Some(10),
            modified: None,
            mime: None,
            icon: String::new(),
            meta: cajonera_core::MetaState::Ready,
        }
    }

    /// A state with one real pane and one mounted file view holding two entries,
    /// the first one selected.
    fn state_with_files() -> (AppState, cajonera_core::PaneId, PathBuf) {
        use cajonera_core::ViewMode;
        use cajonera_core::session::Workspace;

        let root = std::env::temp_dir().join("cajonera-shell-tests");
        let mut workspace = Workspace::new();
        workspace.open_tab(&root, ViewMode::Details);
        let pane = workspace.active_pane().expect("a pane").id;
        let mut state = AppState {
            workspace,
            ..AppState::default()
        };
        state.sync_shell();
        let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(
            root.clone(),
            vec![entry(0, root.join("a.txt")), entry(1, root.join("b.txt"))],
        );
        files.files_mut().selection.select_only(&root.join("a.txt"));
        state.files.insert(pane, files);
        (state, pane, root)
    }

    fn runtime_with(state: AppState) -> Runtime<AppState> {
        let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt
    }

    #[test]
    fn hidden_toggle_in_the_overflow_menu_updates_app_state() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.update(|_, tx| tx.focus("toolbar/overflow", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            rt.update(|_, tx| tx.focus("overflow/hidden", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.show_hidden,
                "the toolbar toggle flips the global flag instead of local state"
            );
        });
    }

    #[test]
    fn recursive_toggle_in_the_search_field_updates_state() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            assert!(!rt.state.recursive_search);
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.recursive_search,
                "the scope toggle is bound to AppState::recursive_search"
            );
        });
    }

    #[test]
    fn search_panel_virtualizes_hits_and_escape_restores_focus() {
        use crate::state::SearchUi;
        use cajonera_core::{Generation, SearchId};

        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.search = Some(SearchUi {
                id: SearchId(1),
                generation: Generation(1),
                query: "needle".into(),
                hits: (0..2000)
                    .map(|i| cajonera_core::SearchHit {
                        path: PathBuf::from(format!("C:/root/dir/file-{i}.txt")),
                        name: format!("file-{i}.txt").into(),
                        kind: cajonera_core::EntryKind::File,
                        score: i as u32,
                    })
                    .collect(),
                done: false,
                outcome: None,
            });
            let mut rt = runtime_with(state);
            assert!(
                rt.find("search/results").is_some(),
                "the results panel shows"
            );
            assert!(rt.find("search/rows").is_some());
            // Virtual row wrappers are keyed by the key function (the hit path), so
            // counting them measures the mounted window without rebuilding rows.
            let mounted = rt
                .elements()
                .into_iter()
                .filter(|element| {
                    element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("C:/root/dir/file-"))
                })
                .count();
            assert!(mounted > 0, "the first window of hits is mounted");
            assert!(
                mounted < 2000,
                "only the visible window is built, got {mounted} of 2000"
            );

            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.search.is_none(), "Escape closes the search");
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/search"),
                "focus returns to the search field"
            );
        });
    }

    #[test]
    fn clipboard_shortcuts_reach_the_state_and_the_badge() {
        on_big_stack(|| {
            let (state, _, _) = state_with_files();
            let mut rt = runtime_with(state);

            press(&mut rt, Key::Command('c'), rune::Mods::CMD);
            assert_eq!(rt.state.clipboard.len(), 1, "Ctrl+C fills the clipboard");
            assert_eq!(
                rt.state.shell.status.clipboard, 1,
                "the status badge reads the real clipboard"
            );

            press(&mut rt, Key::Command('x'), rune::Mods::CMD);
            assert!(rt.state.clipboard.cut, "Ctrl+X marks the paste as a move");

            // No core in the test: paste must not panic and must keep the cut
            // clipboard because no operation started.
            press(&mut rt, Key::Command('v'), rune::Mods::CMD);
            assert_eq!(rt.state.clipboard.len(), 1);
        });
    }

    #[test]
    fn rename_dialog_opens_for_one_selection_and_escape_closes_it() {
        on_big_stack(|| {
            let (state, _, _) = state_with_files();
            let mut rt = runtime_with(state);
            press(&mut rt, Key::Function(2), rune::Mods::NONE);
            assert!(
                rt.find("name-dialog").is_some(),
                "F2 opens the rename field"
            );
            assert!(rt.state.shell.overlays.name_dialog.is_some());
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
        });
    }

    #[test]
    fn context_menu_opens_from_the_keyboard_and_escape_closes_it() {
        on_big_stack(|| {
            let (state, _, _) = state_with_files();
            let mut rt = runtime_with(state);
            press(
                &mut rt,
                Key::Function(10),
                rune::Mods {
                    shift: true,
                    ..rune::Mods::NONE
                },
            );
            assert!(
                rt.find("overlay/menu").is_some(),
                "Shift+F10 opens the menu"
            );
            assert!(rt.find("menu/copy").is_some(), "the copy entry is offered");
            rt.update(|_, tx| tx.focus("menu/new-folder", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .name_dialog
                    .as_ref()
                    .map(|dialog| dialog.kind.clone()),
                Some(NameKind::NewFolder),
                "the menu entry opens the real name dialog"
            );
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
        });
    }

    #[test]
    fn permanent_delete_asks_before_deleting() {
        on_big_stack(|| {
            let (state, _, _) = state_with_files();
            let mut rt = runtime_with(state);
            press(
                &mut rt,
                Key::Delete,
                rune::Mods {
                    shift: true,
                    ..rune::Mods::NONE
                },
            );
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .confirm
                    .as_ref()
                    .map(|dialog| dialog.action),
                Some(ConfirmCmd::DeleteSelection),
                "Shift+Delete opens the confirmation, it does not delete"
            );
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.confirm.is_none());
        });
    }

    #[test]
    fn journal_cleanup_deletes_only_after_confirmation() {
        use cajonera_core::OpId;
        use cajonera_core::fsops::{JournalRecovery, PendingRename, RecoveredOp};

        on_big_stack(|| {
            let root = std::env::temp_dir().join(format!(
                "cajonera-journal-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or_default()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let leftover = root.join(".cajonera-test.tmp");
            std::fs::write(&leftover, b"partial").unwrap();
            let pending_temp = root.join(".cajonera-rename-1.tmp");
            std::fs::write(&pending_temp, b"only copy").unwrap();

            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.shell.overlays.task_center = true;
            state.journal_recovery = Some(JournalRecovery {
                ops: vec![RecoveredOp {
                    id: OpId(7),
                    finished: false,
                    kind: "Copy".into(),
                    sources: vec![root.join("source.bin")],
                    destination: Some(root.join("dest")),
                    files_total: Some(1),
                    bytes_total: None,
                    started_at_unix_ms: 0,
                    leftover_temps: vec![leftover.clone(), pending_temp.clone()],
                    pending_renames: vec![PendingRename {
                        source: root.join("a"),
                        temp: pending_temp.clone(),
                        target: root.join("A"),
                    }],
                }],
                max_op_id: 7,
            });
            let mut rt = runtime_with(state);
            assert!(
                rt.find("tasks/journal").is_some(),
                "recovered ops are listed"
            );
            assert!(
                rt.find("tasks/journal/pending").is_some(),
                "pending renames are warned about"
            );
            assert!(rt.find("tasks/journal/clean").is_some());
            assert!(
                leftover.exists() && pending_temp.exists(),
                "showing the report deletes nothing"
            );

            rt.update(|_, tx| tx.focus("tasks/journal/clean", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.journal_cleanup_pending,
                "Review only opens the confirmation"
            );
            assert!(rt.find("overlay/journal").is_some());
            assert!(leftover.exists(), "still nothing deleted before confirming");

            rt.update(|_, tx| tx.focus("journal/confirm/clean", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                !leftover.exists(),
                "the safe staging temp is removed after confirming"
            );
            assert!(
                pending_temp.exists(),
                "a pending rename temp is never deleted"
            );
            assert!(!rt.state.journal_cleanup_pending);
            assert!(rt.state.journal_recovery.is_none());
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn inactive_split_pane_keeps_its_virtualized_file_view() {
        use cajonera_core::session::Workspace;
        use cajonera_core::{SplitAxis, ViewMode};

        on_big_stack(|| {
            let root = PathBuf::from("C:/work");
            let mut workspace = Workspace::new();
            workspace.open_tab(&root, ViewMode::Details);
            workspace
                .split_active(SplitAxis::Horizontal, 0.5, &root, ViewMode::Details)
                .expect("the split opens a second pane");
            let mut state = AppState {
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            let active = state.active_pane_id();
            let inactive = state
                .visible_panes()
                .into_iter()
                .find(|pane| Some(*pane) != active)
                .expect("the split keeps an inactive pane");
            for pane in state.visible_panes() {
                let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
                files.change_directory(
                    root.clone(),
                    vec![entry(0, root.join(format!("f{}.txt", pane.0)))],
                );
                files.set_focused(active == Some(pane));
                state.files.insert(pane, files);
            }
            let rt = runtime_with(state);
            let views = rt
                .elements()
                .into_iter()
                .filter(|element| element.key.as_deref() == Some("files/details"))
                .count();
            assert_eq!(views, 1, "the active pane keeps the mounted file view");
            assert!(
                rt.find(&format!("pane/{}/files/rows", inactive.0))
                    .is_some(),
                "the inactive pane renders its own virtualized rows, not every row"
            );
        });
    }

    #[test]
    fn places_prefer_the_platform_user_dirs() {
        let root = std::env::temp_dir().join(format!("cajonera-places-{}", std::process::id()));
        let home = root.join("home");
        let desktop = root.join("Escritorio");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&desktop).unwrap();
        let dirs = cajonera_core::platform::UserDirs {
            home: Some(home.clone()),
            desktop: Some(desktop.clone()),
            ..cajonera_core::platform::UserDirs::default()
        };

        let resolved = path::startup_sidebar(Some(&home), Some(&dirs));
        let rows = &resolved.sections[0].rows;
        assert!(
            rows.iter()
                .any(|row| row.id == desktop.display().to_string()),
            "the platform's localized desktop folder is used"
        );
        assert!(
            !rows
                .iter()
                .any(|row| row.id == home.join("Desktop").display().to_string()),
            "the English name is not invented when the platform knows better"
        );

        // Without platform dirs (headless scenes), the deterministic home-relative
        // fallback still only lists folders that exist.
        let desktop_en = home.join("Desktop");
        std::fs::create_dir_all(&desktop_en).unwrap();
        let fallback = path::startup_sidebar(Some(&home), None);
        assert!(
            fallback.sections[0]
                .rows
                .iter()
                .any(|row| row.id == desktop_en.display().to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
