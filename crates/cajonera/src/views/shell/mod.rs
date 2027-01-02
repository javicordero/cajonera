//! The app shell: tab strip, sidebar / main / inspector row, status bar and the overlay
//! layer, composed from the region views (design §2, architecture §5.2).

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use super::files::FilesHost;
use super::{
    Ink, badge, breadcrumbs, files, glyph, hairline, icons, metrics, mono, sidebar, status, tabs,
    toolbar, txt,
};
use cajonera_core::{Command, ConflictDecision, ToastLevel};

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

/// The file area of one pane.
#[derive(Clone, Debug, Default)]
pub struct PaneContent {
    /// Loading state.
    pub state: PaneLoadState,
    /// OS error message when the read failed.
    pub error: Option<String>,
}

/// One visible panel: its tab strip, toolbar, file area and whether it owns the keyboard.
#[derive(Clone, Debug, Default)]
pub struct PaneView {
    /// Active tab's pane id.
    pub id: u32,
    /// Owning split panel id (`GroupId::0`).
    pub group_id: u32,
    /// Active panel (accent cues, keyboard shortcuts).
    pub active: bool,
    /// Per-panel tab strip.
    pub tabs: tabs::TabStripView,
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
            group_id: id,
            active,
            tabs: tabs::TabStripView {
                group_id: id,
                ..tabs::TabStripView::default()
            },
            toolbar: toolbar::ToolbarView::sample(),
            content: PaneContent {
                state: PaneLoadState::Ready,
                error: None,
            },
        }
    }
}

/// What a context-menu entry does when pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuCmd {
    Filter(filter_menu::FilterCommand),
    /// Do what a configurable shortcut does.
    Shortcut(cajonera_core::config::ShortcutAction),
    /// Informational entry only.
    #[default]
    None,
    /// Open the cursor entry (folder navigates, file launches).
    Open,
    /// Open the cursor folder in a new tab.
    OpenTab,
    /// Encrypt the cursor folder in place as a Secret Folder.
    SecretEncrypt,
    /// Open the cursor Secret Folder unlocked in a new tab.
    SecretOpenNow,
    /// Permanently decrypt the cursor Secret Folder.
    SecretDecrypt,
    /// Lock the target pane's Secret Folder session («arg» may carry a tab id).
    SecretLock,
    /// Copy the selection into the clipboard.
    Copy,
    CopyPath,
    /// Open the menu with the other ways to write the path.
    CopyPathMenu,
    /// Copy the path of the selection, or of the open folder, in one of them.
    CopyAs(cajonera_core::path_format::PathFormat),
    /// Remember the selection in the drawer.
    AddToDrawer,
    Duplicate,
    /// Cut the selection into the clipboard.
    Cut,
    /// Paste the clipboard into the active pane.
    Paste,
    /// Rename the selected entry, or all of them with one pattern.
    Rename,
    /// Open the system share sheet for the selected files (Windows).
    Share,
    /// Query reachable KDE Connect devices and pick a destination for selected files.
    SendViaKdeConnect,
    /// Send the pending file selection to the KDE Connect device identified by `arg`.
    SendViaKdeConnectTo,
    /// Open a KDE Connect SFTP device identified by `arg` (mounting if needed).
    KdeConnectOpenDevice,
    /// Mount the KDE Connect SFTP device identified by `arg`.
    KdeConnectMountDevice,
    /// Unmount the KDE Connect SFTP device identified by `arg`.
    KdeConnectUnmountDevice,
    /// Move the selection to the trash.
    Trash,
    /// Throw the selection into the trash through the desktop overlay game.
    ThrowToTrash,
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
    /// Execute the custom user action identified by `arg`.
    RunCustomAction,
    /// Reload the active pane.
    Refresh,
    /// Search the selected folder, or the open one, for duplicate files.
    FindDuplicates,
    /// Analyze disk usage (Treemap / Sunburst) for the selected folder or drive.
    DiskUsageMap,
    /// Empty the internal clipboard.
    ClearClipboard,
    /// Open the dialog to create a new custom sidebar section.
    NewSidebarSection,
    /// Open the dialog to rename the custom sidebar section named by `arg`.
    RenameSidebarSection,
    /// Ask to delete the custom sidebar section named by `arg`.
    DeleteSidebarSection,
    /// Move the sidebar section or utility named by `arg` (view id) one slot up.
    MoveSidebarSectionUp,
    /// Move the sidebar section or utility named by `arg` (view id) one slot down.
    MoveSidebarSectionDown,
    /// Dock the sidebar section or utility named by `arg` (view id) in the bottom panel.
    MoveSectionToBottom,
    /// Move the sidebar section or utility named by `arg` (view id) to the top panel.
    MoveSectionToTop,
    /// Hide the sidebar section named by `arg` (view id).
    HideSidebarSection,
    /// Hide the bottom disk capacity bar.
    HideCapacityBar,
    /// Open the Sidebar Properties modal (optionally pre-selecting `arg` view id).
    SidebarProperties,
    /// Toggle `target` folder in custom sidebar section `arg`.
    ToggleSectionFolder,
    /// Remove `target` folder from custom sidebar section `arg`.
    RemoveSectionFolder,
    /// Open the dialog to rename the custom display alias for pinned folder `target`.
    RenameSidebarAlias,
    /// Open the unified quick folder appearance/alias editor for `target` (or cursor folder).
    EditFolder,
    /// Hide the device identified by `arg` (icon key / UUID / mount point) from the sidebar.
    HideDevice,
    /// Unhide the device identified by `arg` (icon key / UUID / mount point) in the sidebar.
    UnhideDevice,
    /// Navigate the active pane to the menu item's target path.
    OpenTarget,
    /// Show the "Open with" candidate list for the target file.
    OpenWith,
    /// Open the target file with the application named by the item argument.
    OpenWithApp,
    /// Show the candidate list for choosing a new default application.
    SetDefaultApp,
    /// Set the default application from the item argument, then open with it.
    SetDefaultAndOpen,
    /// Open Properties directly on the folder appearance tab (color, badge, image).
    CustomizeFolder,
    /// Choose a custom sidebar icon image for the target.
    ChangeIcon,
    /// Remove the custom sidebar icon of the target.
    ResetIcon,
    /// Show the full properties of the target (or the selection).
    Properties,
    VolumeProperties,
    /// Copy the item target path as text.
    CopyTargetPath,
    /// Open the item target folder in a new tab.
    OpenTargetInNewTab,
    /// Close the tab named by the item argument.
    CloseTab,
    /// Close every tab except the one named by the item argument.
    CloseOtherTabs,
    /// Close every tab after the one named by the item argument.
    CloseTabsRight,
    /// Duplicate the tab named by the item argument.
    DuplicateTab,
    /// Reopen the most recently closed tab.
    ReopenTab,
    /// Move the tab named by the item argument one slot along the strip.
    MoveTabLeft,
    MoveTabRight,
    /// Move the tab named by the item argument into a new split panel.
    DockTabRight,
    DockTabDown,
    DetachTab,
    /// Mount the device behind the item target.
    MountDevice,
    /// Ask to unmount the device mounted at the item target.
    UnmountDevice,
    /// Disconnect a mounted network location at the item target.
    DisconnectNetwork,
    /// Ask to eject the device named by the item argument.
    EjectDevice,
    /// Open the Add Bookmark modal (optional `arg` pre-fills collection).
    AddBookmark,
    /// Open the New Bookmark Collection modal.
    NewBookmarkCollection,
    /// Rename the bookmark collection named by the item argument.
    RenameBookmarkCollection,
    /// Delete the bookmark collection named by the item argument.
    DeleteBookmarkCollection,
    /// Toggle the color tag identified by `arg` on the current selection.
    ToggleTag,
    /// Open the Tags assignment submenu for the current selection.
    OpenTagsMenu,
    /// Open Settings directly to the Tags management tab.
    ManageTags,
    /// Open the global Tags view for the tag identified by `arg`.
    ViewTag,
    /// Delete the tag identified by `arg`.
    DeleteTag,
    /// Remove the recent folder identified by `target` from Recents.
    RemoveRecent,
    /// Restore the trash item at index `arg` from the current trash listing.
    TrashRestore,
    /// Reveal the trash item at index `arg` in Finder (macOS).
    TrashReveal,
    /// Open the system Trash in Finder (macOS).
    TrashOpenFinder,
    /// Ask to permanently delete the trash item at index `arg`.
    TrashDelete,
    /// Ask to permanently empty the trash.
    TrashEmpty,
    /// Reload the trash listing.
    TrashReload,
    /// Open the menu with the formats to compress to.
    CompressMenu,
    /// Compress selected entries directly into a specific archive format.
    CompressFormat(cajonera_core::archive::CompressFormat),
    /// Open the custom compression dialog (format + level + name).
    CompressCustom,
    /// Extract the selected archive (or open archive) into its containing folder.
    ExtractHere,
    /// Pick a destination folder and extract the selected archive (or open archive) there.
    ExtractTo,
    /// Sort the active pane by the given key, preserving direction.
    SortBy(cajonera_core::SortBy),
    ToggleCalculateFolderSizes,
    /// Change the active pane's sort direction, preserving the key.
    SortReverse(bool),
    /// Save, share or drop the view of the open folder.
    FolderView(crate::folder_views::FolderViewCmd),
    /// Pin `target` (or the selection) to the home page, or take it off.
    TogglePin,
    /// Move the pin `target` one place earlier.
    PinEarlier,
    /// Move the pin `target` one place later.
    PinLater,
    /// Move the home page block named by `arg` one place up.
    HomeBlockUp,
    /// Move the home page block named by `arg` one place down.
    HomeBlockDown,
    /// Show or hide the home page block named by `arg`.
    HomeToggleBlock,
    /// Forget every recent folder.
    ClearRecentFolders,
    /// Forget every recent file.
    ClearRecentFiles,
    /// Forget the recent file `target`.
    RemoveRecentFile,
    /// Open the file `target` with its default application.
    OpenTargetFile,
    /// Open the saved layout at index `arg` in the active tab.
    OpenLayout,
    /// Open the saved layout at index `arg` in a new tab.
    OpenLayoutInNewTab,
    /// Open one of the command bar's own menus.
    CommandMenu(command_bar::CommandMenu),
    /// Open the toolbar editor.
    CustomizeToolbar,
    /// Remove the action `arg` from the command bar.
    RemoveToolbarItem,
    /// Show or hide the name of the action `arg` in the command bar.
    ToggleToolbarLabel,
}

/// What a running blocking shell job was asked to do (for its completion handling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockingKind {
    /// Open a file with a chosen application.
    OpenWith,
    /// Record a new default application and open with it.
    #[cfg(unix)]
    SetDefault,
    /// A mount action finished: refresh the device list on success.
    MountAction,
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
    /// Right-aligned example of what it does. The first thing cut when there is no room.
    pub preview: Option<String>,
    /// Destructive action.
    pub danger: bool,
    /// Enabled.
    pub enabled: bool,
    /// Checked (view mode, show hidden).
    pub checked: bool,
    /// Action dispatched on press.
    pub action: MenuCmd,
    /// Path the action applies to (sidebar Favorites entries); None means
    /// the file view's cursor entry.
    pub target: Option<PathBuf>,
    /// Separator row (no label, no action, not focusable).
    pub separator: bool,
    /// Free-form argument (desktop id for Open with, tab id for tab menus).
    pub arg: Option<String>,
    /// Optional hex color (`#RRGGBB`) rendered as a small dot beside the label.
    pub color_dot: Option<String>,
    /// Entries that open beside this one, which then has no action of its own.
    pub submenu: Option<Box<MenuView>>,
    /// Pressing it leaves the menu open, to choose several.
    pub keep_open: bool,
    /// Icon name of a custom action.
    pub icon: Option<String>,
}

pub(super) fn settings_look(appearance: theme::Appearance) -> rune_settings::Look {
    crate::views::look(&appearance.palette())
}

impl MenuView {
    /// Whether to reserve a shared slot for icons and check marks.
    pub(super) fn has_leading_marks(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.checked || item.keep_open || overlays::item_icon(item).is_some())
    }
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

    /// The same item bound to a path (a sidebar Favorites entry).
    pub fn target(mut self, target: PathBuf) -> Self {
        self.target = Some(target);
        self
    }

    /// The same item bound to an argument (desktop id, tab id).
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.arg = Some(arg.into());
        self
    }

    /// Attach a color swatch dot (`#RRGGBB`) to this menu item.
    pub fn color_dot(mut self, hex: impl Into<String>) -> Self {
        self.color_dot = Some(hex.into());
        self
    }

    /// The same item opening `menu` beside it.
    pub fn submenu(mut self, menu: MenuView) -> Self {
        self.submenu = Some(Box::new(menu));
        self
    }

    /// A non-interactive separator between menu groups.
    pub fn separator() -> Self {
        Self {
            key: String::new(),
            separator: true,
            ..Self::default()
        }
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
    Filter(&'static str, Vec<String>, bool),
    /// Create a folder in the active pane.
    #[default]
    NewFolder,
    /// Create an empty file in the active pane.
    NewFile,
    /// Rename this entry inside its own folder.
    Rename(PathBuf),
    /// Create a new custom sidebar section.
    NewSidebarSection,
    /// Rename an existing custom sidebar section by its raw id.
    RenameSidebarSection(String),
    /// Set or clear the custom display alias for a pinned sidebar folder.
    RenameSidebarAlias(PathBuf),
    /// Unified quick editor for a folder's appearance (color, badge, local image) and optional sidebar alias.
    EditFolder {
        path: PathBuf,
        edit_alias: bool,
    },
}

/// The dialog behind Rename, New Folder/File, custom sidebar sections, and quick folder editing.
#[derive(Clone, Debug, Default)]
pub struct NameDialog {
    /// Commit target.
    pub kind: NameKind,
    /// Text being typed.
    pub text: rune::TextEdit,
    /// Optional built-in icon id (sections) or badge icon id (folders).
    pub icon: Option<String>,
    /// Optional hex color (`#RRGGBB`) for the section header icon or folder glyph.
    pub color: Option<String>,
    /// Optional normalized PNG file name staged as a custom local image.
    pub custom_image_file: Option<String>,
    /// Decoded pixels of `custom_image_file` for live preview in the dialog.
    pub custom_image_preview: Option<sidebar::RowIcon>,
    /// Newly normalized PNG file names produced during this dialog session,
    /// cleaned up on cancel/commit when unreferenced.
    pub staged_images: Vec<String>,
    /// Token of the currently in-flight image normalization job for this dialog,
    /// preventing stale worker completions from overwriting newer edits or dialogs.
    pub pending_image_token: Option<u64>,
}

/// Active navigation tab inside the Sidebar Properties modal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarPropertiesTab {
    #[default]
    Sections,
    Colors,
    Appearance,
}

/// Modal dialog for customizing the sidebar (section visibility, order, icons, and colors).
#[derive(Clone, Debug, Default)]
pub struct SidebarPropertiesDialog {
    /// Active settings-style navigation tab.
    pub tab: SidebarPropertiesTab,
    /// View id of the section currently selected for icon & color customization.
    pub selected_section: Option<String>,
    /// Hex color text input for the selected section's color wheel.
    pub section_hex: rune::TextEdit,
    /// Hex color text input for the sidebar background tint wheel.
    pub bg_hex: rune::TextEdit,
    /// Hex color text input for the sidebar header icon color wheel.
    pub accent_hex: rune::TextEdit,
    /// Dropdown state for Settings-style `Form::select` controls.
    pub choice: rune_settings::Choice,
    /// Temporary `(top_order, bottom_order)` preview while dragging rows in Sections & Panels.
    pub drag_preview: Option<(Vec<String>, Vec<String>)>,
}

impl NameDialog {
    /// Title of the dialog in the current catalog.
    pub fn title(&self) -> String {
        match self.kind {
            NameKind::Filter(mode, ..) => filter_dialog::title(mode),
            NameKind::NewFolder => t("ops.new_folder"),
            NameKind::NewFile => t("ops.new_file"),
            NameKind::Rename(_) => t("dialog.rename.title"),
            NameKind::NewSidebarSection => t("sidebar.new_section"),
            NameKind::RenameSidebarSection(_) => t("sidebar.edit_section"),
            NameKind::RenameSidebarAlias(_) => t("sidebar.rename_alias_title"),
            NameKind::EditFolder { .. } => t("sidebar.edit_folder_title"),
        }
    }
}

/// What a confirmation dialog does when accepted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfirmCmd {
    /// Nothing (a purely informational dialog).
    #[default]
    None,
    /// Move the active pane's selection to the Trash after confirmation.
    TrashSelection,
    /// Move the item chosen in the disk usage map to the Trash.
    TrashDiskUsage,
    /// Permanently delete the active pane's selection.
    DeleteSelection,
    /// Unmount the device mounted at each target.
    UnmountDevices,
    /// Eject the device named by each target's file name.
    EjectDevices,
    /// Delete the custom sidebar section named by `ConfirmDialog::arg`.
    DeleteSidebarSection,
    /// Overwrite an existing file in `--pick save` mode.
    PickerOverwrite,
    /// Permanently delete system files as administrator via `pkexec` after Trash failed.
    AdminPermanentDelete,
    /// Cancel active or waiting operations and close the window.
    CloseWindow,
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
    pub targets: Vec<PathBuf>,
    /// Optional string payload (custom section id).
    pub arg: Option<String>,
    /// Elevated admin request executed when [`ConfirmCmd::AdminPermanentDelete`] is accepted.
    pub admin_request: Option<cajonera_core::fsops::admin::AdminRequest>,
}

/// One failed entry shown in the operation error summary dialog.
#[derive(Clone, Debug)]
pub struct OpErrorEntry {
    pub path: PathBuf,
    pub message: String,
    /// What is known, or being found out, about who has the entry open.
    pub note: Option<String>,
}

/// Modal summary for an operation that finished with errors, with normal and admin retry.
#[derive(Clone, Debug)]
pub struct OpErrorSummary {
    pub operation: String,
    pub completed: u64,
    pub errors: Vec<OpErrorEntry>,
    /// Ordinary operations that repeat only what failed; empty when there is no retry.
    pub retry_requests: Vec<cajonera_core::FsOpRequest>,
    pub admin_plan: Option<cajonera_core::fsops::admin::AdminRetryPlan>,
    /// The search for the programs in the way, while there is one.
    pub lookup: Option<std::sync::Arc<in_use::Lookup>>,
}

pub use properties::PropertiesView;

/// Secondary action button shown on a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastAction {
    /// Open the task center to review interrupted operations.
    ReviewJournal,
    /// Open the settings where the terminal is chosen.
    TerminalSettings,
}

/// A toast.
#[derive(Clone, Debug)]
pub struct ToastView {
    /// Picks the status icon.
    pub level: ToastLevel,
    /// Message.
    pub message: String,
    /// The step its Undo button takes back.
    pub undo: Option<cajonera_core::UndoStepId>,
    /// Optional non-undo action button.
    pub action: Option<ToastAction>,
    /// When it closes by itself.
    pub until: Instant,
}

/// How long a toast that only confirms something stays.
const TOAST_SHORT: Duration = Duration::from_millis(3500);
/// How long a toast stays when there is something to read or to press.
const TOAST_LONG: Duration = Duration::from_secs(7);

impl ToastView {
    pub fn new(level: ToastLevel, message: String) -> Self {
        let stay = match level {
            ToastLevel::Info | ToastLevel::Success => TOAST_SHORT,
            ToastLevel::Warning | ToastLevel::Error => TOAST_LONG,
        };
        Self {
            level,
            message,
            undo: None,
            action: None,
            until: Instant::now() + stay,
        }
    }

    /// Offer to undo `step`, with the time to decide.
    pub fn offer_undo(&mut self, step: cajonera_core::UndoStepId) {
        self.undo = Some(step);
        self.until = Instant::now() + TOAST_LONG;
    }

    /// Offer a secondary action on this toast, with the time to decide.
    pub fn offer_action(&mut self, action: ToastAction) {
        self.action = Some(action);
        self.until = Instant::now() + TOAST_LONG;
    }
}

/// Everything that floats above the shell.
#[derive(Clone, Debug, Default)]
pub struct OverlayView {
    pub window: rune_settings::Window,
    pub preferences: Option<preferences::Panel>,
    /// Context menu, if open.
    pub menu: Option<MenuView>,
    /// Search field and pinned entries of the open menu, when it has them.
    pub menu_search: Option<menu_search::MenuSearch>,
    /// Bumped by [`Self::open_menu`], so a menu's popup is never confused with the next one.
    pub menu_serial: u64,
    /// Bumped by [`Self::refresh_menu`], for the popup to show the new entries.
    pub menu_version: u64,
    /// Submenu of the open menu.
    pub submenu: submenu::Submenu,
    /// Where the context menu was requested (window points); None anchors it top right.
    pub menu_point: Option<(f32, f32)>,
    /// Key of the control that opened the context menu (focus returns to it when it closes).
    pub menu_trigger: Option<String>,
    /// Modal dialog, if open.
    pub dialog: Option<DialogView>,
    /// Rename / new folder / new file dialog, if open.
    pub name_dialog: Option<NameDialog>,
    /// Batch rename modal dialog, if open.
    pub batch_rename: Option<batch_rename::BatchRenameDialog>,
    /// Confirmation dialog with a real consequence, if open.
    pub confirm: Option<ConfirmDialog>,
    /// Operation error summary dialog with retry / admin-retry actions, if open.
    pub op_error_summary: Option<OpErrorSummary>,
    /// Connect to Server (SMB) modal dialog, if open.
    pub network_connect: Option<network_connect::NetworkConnectDialog>,
    /// Secret Folder encrypt/decrypt passphrase dialog, if open.
    pub secret_op: Option<secret::SecretOpDialog>,
    /// Custom archive compression modal dialog, if open.
    pub compress_dialog: Option<archive::CompressDialog>,
    /// Full properties dialog, if open.
    pub properties: Option<PropertiesView>,
    /// Sidebar properties dialog, if open.
    pub sidebar_properties: Option<SidebarPropertiesDialog>,
    /// Whether Sidebar Properties is open in its own native resizable window.
    pub sidebar_props_window: bool,
    /// Toolbar editor, if open.
    pub toolbar_editor: Option<toolbar_editor::ToolbarEditor>,
    /// Whether the toolbar editor is open in its own window.
    pub toolbar_editor_window: bool,
    /// Task center sheet, if open.
    pub task_center: bool,
    /// Multi-pane layouts popover, if open.
    pub layouts_open: bool,
    /// Name input inside the layouts popover for saving the current tab's layout.
    pub layouts_name: rune::TextEdit,
    /// Toasts, oldest first.
    pub toasts: Vec<ToastView>,
}

impl OverlayView {
    /// Show `menu` at `point` (window points; None anchors it top right), giving
    /// focus back to `trigger` when it closes.
    pub fn open_menu(
        &mut self,
        menu: MenuView,
        point: Option<(f32, f32)>,
        trigger: Option<String>,
    ) {
        self.menu = Some(menu);
        self.menu_search = None;
        self.menu_serial = self.menu_serial.wrapping_add(1);
        self.submenu = submenu::Submenu::default();
        self.menu_point = point;
        self.menu_trigger = trigger;
    }

    /// Replace the entries of the open menu, leaving it and its submenu where they are.
    pub(super) fn refresh_menu(&mut self, menu: MenuView) {
        if self.menu.is_some() {
            self.menu = Some(menu);
            self.menu_version = self.menu_version.wrapping_add(1);
        }
    }
}

/// The whole window's view state.
///
/// This is the one struct the integrator needs to hang off AppState (or fill per frame
/// with ShellView::from_state). All fields are plain data.
#[derive(Clone, Debug)]
pub struct ShellView {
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

    /// The active panel's active tab, if any.
    pub fn active_tab(&self) -> Option<&tabs::TabView> {
        self.active_pane()
            .and_then(|pane| pane.tabs.active_tab())
            .or_else(|| self.tabs.active_tab())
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
            .map(|message| ToastView::new(ToastLevel::Info, message))
            .collect();
        v
    }

    pub fn localize_sidebar(&mut self) {
        for section in &mut self.sidebar.sections {
            match section.id.as_str() {
                "devices" => section.title = t("nav.sidebar.devices"),
                "cloud" => section.title = t("nav.sidebar.cloud"),
                "network" => section.title = t("nav.sidebar.network"),
                "bookmarks" => {
                    section.title = t("nav.sidebar.bookmarks");
                    if let Some(first) =
                        section.rows.iter_mut().find(|r| r.id == bookmarks::ROW_ALL)
                    {
                        first.label = t("bookmarks.all");
                    }
                }
                "tags" => section.title = t("nav.sidebar.tags"),
                "recents" => section.title = t("nav.sidebar.recents"),
                _ => {}
            }
        }
    }

    pub fn launch() -> Self {
        Self::launch_at(None)
    }

    /// [`Self::launch`] for an explicit home. Headless scenes pass a deterministic
    /// fixture directory instead of reading the user's environment.
    pub fn launch_at(home: Option<&Path>) -> Self {
        let mut v = Self::default();
        let title = home
            .map(folder_label)
            .unwrap_or_else(|| t("nav.sidebar.home"));
        v.tabs = tabs::TabStripView {
            group_id: 1,
            tabs: vec![tabs::TabView {
                id: "home".into(),
                title: title.clone(),
                home: false,
                context: None,
                tooltip: home.map(|path| path.display().to_string()),
                status: tabs::TabStatus::None,
                closable: false,
            }],
            active: 0,
            narrow: false,
            insertion: None,
        };
        let pane = PaneView {
            id: 0,
            group_id: 1,
            active: true,
            tabs: v.tabs.clone(),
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
                state: PaneLoadState::Loading,
                error: None,
            },
        };
        v.panes = vec![pane];
        v.sidebar = path::default_sidebar();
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
            menu_serial: 0,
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
            toasts: vec![ToastView::new(ToastLevel::Success, t("settings.saved"))],
            ..OverlayView::default()
        };
        v
    }
}

/// The user's home directory, from the platform environment variable.
mod actions;
pub mod archive;
pub(crate) mod batch_rename;
pub(crate) mod bookmarks;
pub(crate) mod cascade;
pub mod clean;
mod command_bar;
pub(crate) mod command_palette;
pub(crate) mod copy_as;
pub(crate) mod custom_actions;
mod data_preview;
pub(crate) mod devices;
mod drawer;
mod filter_dialog;
mod filter_menu;
pub(crate) use filter_menu::preview as filter_menu_preview;
pub mod floating_menu;
pub mod folder_picker;
pub(crate) mod home;
pub(crate) mod icon_overrides;
pub mod in_use;
pub(crate) mod kdeconnect;
pub(crate) mod keys;
mod layout;
pub(crate) mod menu_search;
pub mod network_connect;
mod overlays;
pub(crate) use overlays::hit_entry;
pub(crate) use overlays::{rename_editor, rename_overflow};
pub(crate) mod media_preview;
mod path;
pub mod preferences;
pub(crate) mod properties;
pub(crate) mod quick_open;
mod rich_preview;
pub(crate) mod secret;
pub(crate) mod sidebar_properties;
pub(crate) mod sidebar_sections;
mod submenu;
pub(crate) mod tag_panel;
pub(crate) mod tags;
mod text_preview;
pub(crate) mod toolbar_editor;
pub mod trash;
pub(crate) mod undo;

pub(crate) fn discover_sidebar() -> sidebar::SidebarView {
    path::default_sidebar()
}

use self::path::{folder_label, path_segments};
pub(crate) use keys::{
    activate_pane, clipboard_uri_path, focus_file_view, focus_listing_after_click, focus_new_tab,
    open_context_menu, open_folder_view_menu, open_in_new_tab,
};
pub use keys::{close_breadcrumb_overflow, close_overflow, picker_escape};
pub(crate) use layout::pane_drag_source;
pub use layout::view;
pub(crate) use menu_search::base_letters;

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::time::Duration;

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
    fn sidebar_divider_tracks_pointer_in_both_directions() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            let (x, y) = rt.find("divider/sidebar").unwrap();
            let width = rt.state.shell.sidebar.resolved_width();
            rt.pointer_down(x, y);
            rt.pointer_move(x + 48.0, y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.shell.sidebar.resolved_width(), width + 48.0);
            rt.pointer_move(x - 24.0, y);
            rt.pointer_up(x - 24.0, y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.shell.sidebar.resolved_width(), width - 24.0);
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
    fn view_hover_changes_spacing_without_changing_icon_zoom() {
        on_big_stack(|| {
            let tree = TempTree::new("view-spacing");
            let mut rt = runtime_with(drag_state(tree.path(), vec![]));
            rt.state.set_icon_size(96);
            for _ in 0..5 {
                let _ = rt.frame(0.016);
            }
            for mode in ["list", "details", "columns", "photos", "icons"] {
                hover_row(&mut rt, &format!("toolbar/view/{mode}"));
                for _ in 0..20 {
                    let _ = rt.frame(0.016);
                }
                assert_eq!(
                    rt.find("size/zoom").is_some(),
                    matches!(mode, "icons" | "photos")
                );
                let key = match mode {
                    "icons" => "grid",
                    "columns" => "list",
                    other => other,
                };
                let (x, y) = hover_row(&mut rt, &format!("size/{key}"));
                rt.pointer_down(x, y);
                let end = if mode == "columns" { x - 25. } else { x + 25. };
                rt.pointer_move(end, y);
                let _ = rt.frame(0.016);
                rt.pointer_up(end, y);
                let _ = rt.frame(0.016);
                assert_eq!(rt.state.icon_size, 96);
                assert_eq!(
                    rt.state.workspace.active_pane().unwrap().view,
                    match mode {
                        "icons" => cajonera_core::ViewMode::Grid,
                        "details" => cajonera_core::ViewMode::Details,
                        "photos" => cajonera_core::ViewMode::Photos,
                        "columns" => cajonera_core::ViewMode::Columns,
                        _ => cajonera_core::ViewMode::List,
                    }
                );
            }
        });
    }

    #[test]
    fn zoom_keys_move_the_size_slider_of_icons_and_photos() {
        on_big_stack(|| {
            let tree = TempTree::new("zoom-slider");
            use crate::views::toolbar::ViewMode;
            for (mode, view) in [("icons", ViewMode::Icons), ("photos", ViewMode::Photos)] {
                let mut rt = runtime_with(drag_state(tree.path(), vec![]));
                rt.state.set_icon_size(64);
                let settle = |rt: &mut Runtime<AppState>| {
                    for _ in 0..20 {
                        let _ = rt.frame(0.016);
                    }
                };
                settle(&mut rt);
                rt.state.set_view_mode(view);
                settle(&mut rt);
                hover_row(&mut rt, &format!("toolbar/view/{mode}"));
                settle(&mut rt);
                text_rect(&rt, "64 px");

                press(&mut rt, Key::Command('+'), rune::Mods::CTRL);
                settle(&mut rt);
                let size = rt.state.icon_size;
                assert!(size > 64, "{mode}: {size}");
                text_rect(&rt, &format!("{size} px"));

                let (x, y) = hover_row(&mut rt, "size/zoom");
                rt.pointer_down(x, y);
                rt.pointer_move(x + 60.0, y);
                let _ = rt.frame(0.016);
                rt.pointer_up(x + 60.0, y);
                settle(&mut rt);
                let dragged = rt.state.icon_size;
                assert!(dragged > size, "{mode}: {dragged}");
                let grid = &rt.state.files_pane().unwrap().files().grid;
                assert_eq!(grid.icon_size.px(), f32::from(dragged), "{mode}");
            }
        });
    }

    #[test]
    fn grid_size_picker_survives_the_gap_and_applies_the_size() {
        on_big_stack(|| {
            let tree = TempTree::new("grid-size");
            let mut rt = runtime_with(drag_state(tree.path(), vec![]));
            for _ in 0..5 {
                let _ = rt.frame(0.016);
            }
            hover_row(&mut rt, "toolbar/view/icons");
            assert!(rt.find("size/zoom").is_none());
            for _ in 0..20 {
                let _ = rt.frame(0.016);
            }
            assert!(rt.state.view_hover.mode().is_some());
            assert!(rt.find("size/zoom").is_some());
            hover_row(&mut rt, "size/zoom");
            for _ in 0..15 {
                let _ = rt.frame(0.016);
            }
            rt.pointer_move(20.0, 400.0);
            for _ in 0..15 {
                let _ = rt.frame(0.016);
            }
            assert!(rt.find("size/zoom").is_none());
            hover_row(&mut rt, "toolbar/view/icons");
            for _ in 0..20 {
                let _ = rt.frame(0.016);
            }
            hover_row(&mut rt, "size/zoom");
            for _ in 0..15 {
                let _ = rt.frame(0.016);
            }
            assert!(rt.find("size/zoom").is_some());
            rt.click("size/zoom");
            let _ = rt.frame(0.016);
            assert!(
                (134..=138).contains(&rt.state.icon_size),
                "{}",
                rt.state.icon_size
            );
            let old = rt.state.icon_size;
            let (x, y) = hover_row(&mut rt, "size/zoom");
            rt.wheel_event(rune::WheelEvent::new(0., -40.).at(x, y));
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.icon_size, old - 1);
            for _ in 0..50 {
                let _ = rt.frame(0.016);
            }
            rt.click("size/zoom");
            let _ = rt.frame(0.016);
            rt.click("size/zoom");
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.icon_size, 48);
        });
    }

    #[test]
    fn location_editor_restores_breadcrumbs_without_taking_focus_back() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.click("breadcrumbs/edit-target");
            let _ = rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("path-field"));
            rt.click("toolbar/search");
            let _ = rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("toolbar/search"));
            assert!(rt.find("path-field").is_none());
            assert!(rt.find("breadcrumbs").is_some());
            rt.click("breadcrumbs/edit-target");
            let _ = rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("path-field"));
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            let _ = rt.frame(0.016);
            assert!(rt.find("path-field").is_none());
        });
    }

    #[test]
    fn location_enter_starts_validation() {
        on_big_stack(|| {
            let tree = TempTree::new("location-enter");
            let mut rt = runtime_with(drag_state(tree.path(), vec![]));
            rt.click("breadcrumbs/edit-target");
            let _ = rt.frame(0.016);
            press(&mut rt, Key::Enter, rune::Mods::NONE);
            assert!(rt.state.path_check.is_some());
        });
    }

    #[test]
    fn location_space_opens_and_cancels_the_inline_editor() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.click("breadcrumbs/edit-target");
            let _ = rt.frame(0.1);
            assert!(rt.find("path-field").is_some());
            rt.click("path-field/cancel");
            let _ = rt.frame(0.2);
            assert!(rt.find("path-field").is_none());
            assert!(rt.find("breadcrumbs/edit-target").is_some());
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
            m.panes = vec![PaneView::sample(0, true), PaneView::sample(1, false)];
            let mut rt = app_runtime(m);
            rt.state.theme_mode = theme::ThemeMode::Light;
            let _ = rt.frame(0.0);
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
                source: PathBuf::from("C:/src/folder"),
                destination: PathBuf::from("C:/dst/folder"),
                source_kind: Some(cajonera_core::EntryKind::Dir),
                destination_kind: Some(cajonera_core::EntryKind::Dir),
                metadata: cajonera_core::ConflictMetadata::default(),
                multiple: true,
                from_batch: false,
            });
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("overlay/conflict").is_some());
            for key in [
                "conflict/replace",
                "conflict/newer-only",
                "conflict/rename",
                "conflict/rename-existing",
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
    fn single_file_conflict_hides_merge_and_apply_to_all() {
        on_big_stack(|| {
            let mut state = AppState::default();
            state.conflict = Some(crate::state::ConflictUi {
                id: cajonera_core::OpId(8),
                source: PathBuf::from("C:/src/a.txt"),
                destination: PathBuf::from("C:/dst/a.txt"),
                source_kind: Some(cajonera_core::EntryKind::File),
                destination_kind: Some(cajonera_core::EntryKind::File),
                metadata: cajonera_core::ConflictMetadata::default(),
                multiple: false,
                from_batch: false,
            });
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("conflict/replace").is_some());
            assert!(rt.find("conflict/newer-only").is_some());
            assert!(rt.find("conflict/skip").is_some());
            assert!(rt.find("conflict/rename").is_some());
            assert!(rt.find("conflict/rename-existing").is_some());
            assert!(rt.find("conflict/keep-both").is_some());
            assert!(rt.find("conflict/cancel").is_some());
            assert!(
                rt.find("conflict/merge").is_none(),
                "Merge must not show for single-file conflicts"
            );
            assert!(
                rt.find("conflict/apply-all").is_none(),
                "Apply-to-all must not show for single-file conflicts"
            );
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
        let size = (1180., 760.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            AppState::default,
            app_view,
        ))
        .init(move || state)
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);
        rt
    }

    fn press(rt: &mut Runtime<AppState>, key: Key, mods: rune::Mods) {
        rt.key(KeyEvent { key, mods });
        let _ = rt.frame(0.0);
    }

    #[test]
    fn settings_ok_controls_the_next_tab_and_survives_reload() {
        on_big_stack(|| {
            use cajonera_core::{
                ViewMode,
                config::{ConfigFile, DefaultView, NewTab},
                nav::Location,
            };
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let mut rt = app_runtime(ShellView::sample());
            rt.state.config = Some(ConfigFile::load(path.clone()));
            rt.state.workspace.open_tab(dir.path(), ViewMode::Grid);
            rt.update(|s, tx| preferences::launch(s, tx, true));
            rt.with_window("settings", |rt| {
                for key in [
                    "settings-startup-value",
                    "settings-startup-option-3",
                    "settings-new-tab-value",
                    "settings-new-tab-option-1",
                    "settings-tab/files",
                    "settings-default-view-value",
                    "settings-default-view-option-1",
                    "preferences/save",
                ] {
                    let _ = rt.frame(0.0);
                    assert!(rt.find(key).is_some(), "missing {key}");
                    rt.click(key);
                }
            });
            assert!(rt.state.saving.is_some());
            assert_eq!(
                rt.state.workspace.active_pane().unwrap().view,
                ViewMode::Grid
            );
            rt.state.new_tab();
            let pending = rt.state.workspace.active_pane().unwrap();
            assert_eq!(pending.nav.current, Location::from(dir.path()));
            assert_eq!(pending.view, ViewMode::List);
            for _ in 0..1000 {
                if preferences::settle(&mut rt.state) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let saved = ConfigFile::load(path);
            assert_eq!(saved.config().home.new_tab, NewTab::Current);
            assert_eq!(
                saved.config().general.session_restore,
                cajonera_core::config::SessionRestore::Devices
            );
            assert_eq!(saved.config().views.default_mode, DefaultView::List);
            assert!(rt.state.saving.is_none());
            rt.state.new_tab();
            let pane = rt.state.workspace.active_pane().unwrap();
            assert_eq!(pane.nav.current, Location::from(dir.path()));
            assert_eq!(pane.view, ViewMode::List);
        });
    }

    #[test]
    fn theme_preview_follows_system_and_cancel_restores_saved_mode() {
        on_big_stack(|| {
            use theme::{Appearance, ThemeMode};
            let mut rt = app_runtime(ShellView::sample());
            rt.state.theme_mode = ThemeMode::Dark;
            rt.update(|s, tx| preferences::launch(s, tx, true));
            rt.with_window("settings", |rt| {
                let _ = rt.frame(0.0);
                rt.click("settings-theme-value");
                let _ = rt.frame(0.0);
                rt.click("settings-theme-option-5");
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.appearance(), Appearance::LightRose);
                rt.click("settings-theme-value");
                let _ = rt.frame(0.0);
                rt.click("settings-theme-option-4");
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.appearance(), Appearance::DarkLegacy);
                assert_eq!(
                    rt.state.appearance().base_palette().accent,
                    theme::Color::from_hex("#B9A5FF")
                );
                rt.click("settings-theme-value");
                let _ = rt.frame(0.0);
                rt.click("settings-theme-option-2");
                let _ = rt.frame(0.0);
                rt.state.system_dark.set(true);
                assert_eq!(rt.state.appearance(), Appearance::Light);
                rt.click("settings-theme-value");
                let _ = rt.frame(0.0);
                rt.click("settings-theme-option-0");
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.appearance(), Appearance::Dark);
                rt.state.system_dark.set(false);
                assert_eq!(rt.state.appearance(), Appearance::Light);
                rt.click("preferences/close");
            })
            .expect("preferences window");
            let _ = rt.frame(0.0);
            assert_eq!(rt.state.appearance(), Appearance::Dark);
            assert!(rt.state.shell.overlays.preferences.is_none());
        });
    }

    #[test]
    fn sidebar_properties_offer_all_three_size_sliders() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.update(|s, tx| sidebar_sections::open_sidebar_properties(s, None, tx));
            rt.with_window("sidebar-properties", |rt| {
                let _ = rt.frame(0.);
                rt.click("sidebar-props/tab/appearance");
                let _ = rt.frame(0.016);
                for key in ["size/sidebar", "size/sidebar_icons", "size/sections"] {
                    assert!(rt.find(key).is_some(), "{key}");
                    rt.update(|_, tx| tx.focus(key, true));
                    let _ = rt.frame(0.);
                    press(rt, Key::Right, rune::Mods::default());
                }
            });
            crate::views::sizing::with_sizes(&rt.state.sizing, || {
                use crate::views::sizing::{Sections, Side, SideIcon, px};
                assert_eq!(
                    [px(Side, 0.), px(SideIcon, 0.), px(Sections, 0.)],
                    [33., 17., 16.]
                );
            });
        });
    }

    #[test]
    fn sizes_preview_updates_the_shell_and_cancels() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            let before = rt.state.file_density;
            rt.update(|s, tx| crate::views::sizing::open(s, tx, crate::views::sizing::Tools));
            rt.with_window("settings", |rt| {
                let _ = rt.frame(0.);
                assert!(rt.find("size/toolbar").is_some());
                rt.update(|_, tx| tx.focus("size/general", true));
                let _ = rt.frame(0.);
                press(rt, Key::End, rune::Mods::default());
                assert_eq!(rt.state.file_density.values(), [70, 64, 64, 64]);
                press(rt, Key::Home, rune::Mods::default());
                assert_eq!(rt.state.file_density.values(), [6, 6, 0, 0]);
                press(rt, Key::Escape, rune::Mods::default());
            });
            let _ = rt.frame(0.);
            assert_eq!(rt.state.file_density, before);
        });
    }

    #[test]
    fn opacity_slider_previews_in_the_colors_tab() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            rt.update(|s, tx| preferences::launch(s, tx, true));
            if let Some(preferences::Panel::Settings { tab, .. }) =
                &mut rt.state.shell.overlays.preferences
            {
                *tab = preferences::SettingsTab::Colors;
            }
            rt.with_window("settings", |rt| {
                let _ = rt.frame(0.0);
                assert!(rt.find("settings.opacity").is_some());
                rt.update(|_, tx| tx.focus("settings.opacity", true));
                let _ = rt.frame(0.0);
                press(rt, Key::Left, rune::Mods::default());
                press(rt, Key::Left, rune::Mods::default());
                assert_eq!(rt.state.active_theme_custom().opacity, 98);
                press(rt, Key::Home, rune::Mods::default());
                assert_eq!(rt.state.active_theme_custom().opacity, 40);
                rt.click("preferences/close");
            })
            .expect("preferences window");
            let _ = rt.frame(0.0);
            assert_eq!(rt.state.active_theme_custom().opacity, 100);
        });
    }

    #[test]
    fn hidden_files_shortcut_respects_search_focus() {
        on_big_stack(|| {
            // Toggling hidden files rebuilds the shell from the workspace.
            let (state, _, _) = state_with_files();
            let mut rt = runtime_with(state);
            let hidden = rt.state.show_hidden;
            #[cfg(target_os = "macos")]
            let chord = (
                Key::Command('.'),
                rune::Mods {
                    shift: true,
                    ..rune::Mods::CMD
                },
            );
            #[cfg(not(target_os = "macos"))]
            let chord = (Key::Command('h'), rune::Mods::CMD);
            press(&mut rt, chord.0.clone(), chord.1);
            assert_eq!(rt.state.show_hidden, !hidden);
            press(&mut rt, Key::Command('f'), rune::Mods::CMD);
            assert_eq!(rt.presented_focus_key(), Some("toolbar/search"));
            press(&mut rt, chord.0, chord.1);
            assert_eq!(rt.state.show_hidden, !hidden);
            assert_eq!(rt.presented_focus_key(), Some("toolbar/search"));
        });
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
    fn reopen_closed_tab_shortcut_uses_ctrl_alt_w() {
        on_big_stack(|| {
            let temp = tempfile::tempdir().unwrap();
            let a = temp.path().join("a");
            let b = temp.path().join("b");
            let c = temp.path().join("c");
            for dir in [&a, &b, &c] {
                std::fs::create_dir_all(dir).unwrap();
            }
            let mut rt = app_runtime(ShellView::sample());
            rt.state.home = Some(temp.path().to_path_buf());
            rt.state
                .workspace
                .open_tab(&a, cajonera_core::ViewMode::Details);
            rt.state
                .workspace
                .open_tab(&b, cajonera_core::ViewMode::Grid);
            rt.state
                .workspace
                .open_tab(&c, cajonera_core::ViewMode::List);
            rt.state.workspace.activate_tab(1);
            rt.state.sync_shell();

            // Close tab "b" (index 1) with Ctrl+W.
            press(&mut rt, Key::Command('w'), rune::Mods::CMD);
            assert_eq!(rt.state.workspace.tab_count(), 2);
            assert!(rt.state.workspace.can_reopen_tab());

            // Ctrl+Shift+T must NOT reopen it.
            press(
                &mut rt,
                Key::Command('t'),
                rune::Mods::CMD | rune::Mods::SHIFT,
            );
            assert_eq!(rt.state.workspace.tab_count(), 2);
            assert!(rt.state.workspace.can_reopen_tab());

            // Ctrl+Alt+W reopens tab "b" back at index 1.
            press(
                &mut rt,
                Key::Command('w'),
                rune::Mods::CMD | rune::Mods::ALT,
            );
            assert_eq!(rt.state.workspace.tab_count(), 3);
            assert_eq!(rt.state.workspace.active_index(), 1);
            assert_eq!(rt.state.workspace.tabs()[1].title, "b");
            assert!(!rt.state.workspace.can_reopen_tab());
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
                    readonly: false,
                    id: 1,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join("src")),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join("src")),
                    ))
                    .1,
                    kind: EntryKind::Dir,
                    hidden: false,
                    size: None,
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Pending,
                    extra: None,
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
            let leaves = workspace.visible_panes();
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
        assert_eq!(state.active_pane_id(), Some(first));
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
            readonly: false,
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).1,
            kind: cajonera_core::EntryKind::File,
            hidden: false,
            size: Some(10),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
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
    fn type_ahead_selects_without_filtering_the_focused_file_view() {
        on_big_stack(|| {
            let (state, pane, root) = state_with_files();
            let mut rt = runtime_with(state);
            rt.update(|_, tx| tx.focus("files/details", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text("b".into()), rune::Mods::NONE);
            let files = &rt.state.files[&pane];
            assert_eq!(files.entries().len(), 2);
            assert!(files.files().selection.is_selected(&root.join("b.txt")));
            assert_eq!(files.files().selection.selected_len(), 1);
        });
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
    fn recursive_chip_toggles_both_ways_and_ctrl_shift_f_enables_it() {
        on_big_stack(|| {
            let mut rt = app_runtime(ShellView::sample());
            assert!(
                rt.find("toolbar/search/recursive").is_some(),
                "the visible scope chip is mounted in the search field"
            );
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(rt.state.recursive_search, "first press enables subfolders");
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/search"),
                "activating the chip hands focus back to the search entry"
            );
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(!rt.state.recursive_search, "second press disables it again");
            press(
                &mut rt,
                Key::Command('f'),
                rune::Mods {
                    cmd: true,
                    shift: true,
                    ..rune::Mods::NONE
                },
            );
            assert!(
                rt.state.recursive_search,
                "Ctrl+Shift+F enables subfolder search"
            );
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/search"),
                "Ctrl+Shift+F focuses the search entry"
            );
        });
    }

    #[test]
    fn enabling_the_chip_with_a_query_searches_recursively_immediately() {
        on_big_stack(|| {
            // A workspace-backed state: start_search needs the active pane root.
            let mut rt = runtime_with(state_with_files().0);
            rt.state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("needle".to_owned());
            let _ = rt.frame(0.0);
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(rt.state.recursive_search, "the chip turns subfolders on");
            assert!(
                rt.state
                    .search
                    .as_ref()
                    .is_some_and(|search| search.query == "needle"),
                "enabling with a typed query starts the recursive search at once"
            );
            assert_eq!(
                rt.presented_focus_key(),
                Some("toolbar/search"),
                "activating the chip hands focus back to the search entry"
            );
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(!rt.state.recursive_search, "the chip turns subfolders off");
            assert!(
                rt.state.search.is_none(),
                "disabling drops the recursive results and returns to local filtering"
            );
        });
    }

    #[test]
    fn enter_with_the_chip_on_starts_the_recursive_search() {
        on_big_stack(|| {
            let mut rt = runtime_with(state_with_files().0);
            rt.state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("needle".to_owned());
            rt.state.recursive_search = true;
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Enter, rune::Mods::NONE);
            assert!(
                rt.state
                    .search
                    .as_ref()
                    .is_some_and(|search| search.query == "needle"),
                "Enter with the chip on starts the recursive search"
            );
        });
    }

    #[test]
    fn typing_with_the_toggle_on_relaunches_the_recursive_search() {
        on_big_stack(|| {
            let mut rt = runtime_with(state_with_files().0);
            rt.state.recursive_search = true;
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.0);
            for ch in "needle".chars() {
                press(&mut rt, Key::Text(ch.to_string()), rune::Mods::NONE);
            }
            let first = rt.state.search.as_ref().map(|search| search.id);
            assert!(
                rt.state
                    .search
                    .as_ref()
                    .is_some_and(|search| search.query == "needle"),
                "typing with subfolders on starts the recursive search without Enter"
            );
            press(&mut rt, Key::Text("x".to_owned()), rune::Mods::NONE);
            assert!(
                rt.state
                    .search
                    .as_ref()
                    .is_some_and(|search| search.query == "needlex")
                    && rt.state.search.as_ref().map(|search| search.id) != first,
                "further typing replaces the recursive search instead of accumulating"
            );
            rt.update(|_, tx| tx.focus("toolbar/search/recursive", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                !rt.state.recursive_search,
                "the toggle turns subfolders off"
            );
            assert!(
                rt.state.search.is_none(),
                "turning it off returns to the current-level filter"
            );
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert_eq!(
                rt.state.shell.panes[0].toolbar.search.query.text, "needlex ",
                "trailing spaces typed while composing a multi-word query must not be stripped"
            );
            press(&mut rt, Key::Text("two".into()), rune::Mods::NONE);
            assert_eq!(
                rt.state.shell.panes[0].toolbar.search.query.text, "needlex two",
                "multi-word recursive search queries keep spaces intact"
            );
        });
    }

    #[test]
    fn search_toggle_is_mounted_at_normal_and_narrow_widths() {
        on_big_stack(|| {
            // Normal width: the sample mounts the inspector, which narrows
            // the pane and shrinks the search field.
            let rt = app_runtime(ShellView::sample());
            assert!(
                rt.find("inspector").is_some(),
                "the sample mounts the inspector beside the pane"
            );
            assert!(
                rt.find("toolbar/search/recursive").is_some(),
                "the icon-only toggle stays reachable at normal width with the inspector open"
            );
            let rt = app_runtime(ShellView::sample_narrow());
            assert!(
                rt.find("toolbar/search/recursive").is_some(),
                "the icon-only toggle stays reachable when narrow"
            );
        });
    }

    #[test]
    fn search_keeps_the_normal_toolbar_and_clear_exits() {
        on_big_stack(|| {
            let mut rt = runtime_with(state_with_files().0);
            rt.state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("needle".to_owned());
            let _ = rt.frame(0.0);
            assert!(
                rt.find("toolbar/search/exit").is_none(),
                "searching does not replace the toolbar with an exit-header"
            );
            assert!(
                rt.find("breadcrumbs").is_some(),
                "the breadcrumb stays visible while searching"
            );
            for key in [
                "toolbar/sidebar",
                "toolbar/back",
                "toolbar/forward",
                "toolbar/up",
                "toolbar/reload",
            ] {
                assert!(
                    rt.find(key).is_some(),
                    "the normal toolbar action {key} stays visible while searching"
                );
            }
            assert!(
                rt.find("toolbar/search/container").is_some(),
                "the search field stays mounted in its toolbar slot"
            );
            assert!(
                rt.find("toolbar/search/recursive").is_some(),
                "the subfolder toggle stays reachable while searching"
            );
            let field = rt
                .presented("toolbar/search/container")
                .expect("search container")
                .0;
            assert!(
                field[2] <= 420.5,
                "the search field must not expand across the toolbar: {}",
                field[2]
            );
            rt.update(|_, tx| tx.focus("toolbar/search/clear", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.shell.panes[0].toolbar.search.query.text.is_empty(),
                "the clear button exits the search"
            );
            assert!(rt.find("toolbar/search/clear").is_none());
            assert!(rt.find("breadcrumbs").is_some());
        });
    }

    #[test]
    fn result_rows_show_parent_below_the_name_only_under_the_root() {
        on_big_stack(|| {
            use crate::state::SearchUi;
            use cajonera_core::{Generation, SearchId};
            let root = std::env::temp_dir().join("cajonera-shell-tests");
            let mut state = state_with_files().0;
            state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("needle".to_owned());
            state.search = Some(SearchUi::with_hits(
                SearchId(1),
                Generation(1),
                "needle".into(),
                root.clone(),
                vec![
                    cajonera_core::SearchHit {
                        metadata: None,
                        hidden: false,
                        path: root.join("docs").join("a.txt"),
                        name: "a.txt".into(),
                        kind: cajonera_core::EntryKind::File,
                        score: 1,
                    },
                    cajonera_core::SearchHit {
                        metadata: None,
                        hidden: false,
                        path: root.join("b.txt"),
                        name: "b.txt".into(),
                        kind: cajonera_core::EntryKind::File,
                        score: 1,
                    },
                ],
                true,
            ));
            let rt = runtime_with(state);
            assert!(rt.find("search/results").is_some());
            assert!(
                rt.find("search/hit/0/parent").is_some(),
                "a hit below the root shows its parent folder under the name"
            );
            assert!(
                rt.find("search/hit/1/parent").is_none(),
                "a hit in the root itself has no second line"
            );
            assert!(
                rt.find("search/hit/0/icon").is_some(),
                "hit rows carry the typed entry icon, not a fixed list glyph"
            );
            assert!(rt.find("search/hit/1/icon").is_some());
            assert!(
                rt.find("search/header").is_none() && rt.find("search/close").is_none(),
                "no floating panel header or close button is mounted"
            );
        });
    }

    #[test]
    fn local_filter_stays_in_the_main_view_without_a_results_area() {
        on_big_stack(|| {
            let mut rt = runtime_with(state_with_files().0);
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text("a".to_owned()), rune::Mods::NONE);
            assert!(
                rt.state.search.is_none(),
                "local typing starts no recursive search"
            );
            assert!(
                rt.find("search/results").is_none(),
                "the local filter has no separate results area"
            );
            assert!(
                rt.find("toolbar/search/exit").is_none() && rt.find("breadcrumbs").is_some(),
                "local filtering keeps the normal toolbar mounted"
            );
            assert!(
                rt.elements().iter().any(|element| element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.contains("a.txt"))),
                "filtered entries render in the main list"
            );
        });
    }

    #[test]
    fn opening_a_result_folder_leaves_search_mode() {
        on_big_stack(|| {
            use crate::state::SearchUi;
            use cajonera_core::{Generation, SearchId};
            let root = std::env::temp_dir().join("cajonera-shell-tests");
            let mut state = state_with_files().0;
            state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("docs".to_owned());
            state.search = Some(SearchUi::with_hits(
                SearchId(1),
                Generation(1),
                "docs".into(),
                root.clone(),
                vec![cajonera_core::SearchHit {
                    metadata: None,
                    hidden: false,
                    path: root.join("docs"),
                    name: "docs".into(),
                    kind: cajonera_core::EntryKind::Dir,
                    score: 1,
                }],
                true,
            ));
            let mut rt = runtime_with(state);
            assert!(rt.find("search/results").is_some());
            assert!(rt.find("toolbar/search/exit").is_none());
            // Virtual rows key off the hit path, so drive the same state
            // transition the row press performs.
            rt.update(|s, _| {
                s.open_search_hit(0);
            });
            let _ = rt.frame(0.0);
            assert!(
                rt.state.search.is_none(),
                "opening the folder ends the search"
            );
            assert!(
                rt.state.shell.panes[0].toolbar.search.query.text.is_empty(),
                "the query is cleared when opening a result"
            );
            assert!(rt.find("toolbar/search/clear").is_none());
            assert!(rt.find("breadcrumbs").is_some());
        });
    }

    #[test]
    fn narrow_shell_keeps_the_search_toggle_reachable() {
        on_big_stack(|| {
            let rt = app_runtime(ShellView::sample_narrow());
            assert!(
                rt.find("toolbar/search/container").is_some(),
                "the search field mounts in a narrow pane"
            );
            assert!(
                rt.find("toolbar/search/recursive").is_some(),
                "the icon-only scope toggle stays reachable when narrow"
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
            state.search = Some(SearchUi::with_hits(
                SearchId(1),
                Generation(1),
                "needle".into(),
                PathBuf::from("C:/root"),
                (0..2000)
                    .map(|i| cajonera_core::SearchHit {
                        metadata: None,
                        hidden: false,
                        path: PathBuf::from(format!("C:/root/dir/file-{i}.txt")),
                        name: format!("file-{i}.txt").into(),
                        kind: cajonera_core::EntryKind::File,
                        score: i as u32,
                    })
                    .collect(),
                false,
            ));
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

            // The keyboard brings a far hit into view.
            rt.update(|_, tx| tx.focus("search/results", true));
            let _ = rt.frame(0.1);
            press(&mut rt, Key::End, rune::Mods::NONE);
            for i in 0..20 {
                let _ = rt.frame(0.2 + 0.1 * f64::from(i));
            }
            let cursor = rt.state.search.as_ref().unwrap().cursor_path.clone();
            let cursor = cursor.expect("End moves the cursor");
            assert!(
                rt.presented(&cursor.to_string_lossy()).is_some(),
                "{cursor:?} is revealed"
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
    fn categorized_search_renders_headers_and_keyboard_skips_them() {
        use crate::state::SearchUi;
        use cajonera_core::{EntryKind, Generation, SearchHit, SearchId};

        on_big_stack(|| {
            let root = std::env::temp_dir().join("cajonera-categorized-search");
            let mut state = state_with_files().0;
            state.shell.panes[0].toolbar.search.query = rune::TextEdit::new("item".to_owned());
            let folder_path = root.join("item-folder");
            let img_path = root.join("item.png");
            let doc_path = root.join("sub").join("item.pdf");
            state.search = Some(SearchUi::with_hits(
                SearchId(1),
                Generation(1),
                "item".into(),
                root.clone(),
                vec![
                    SearchHit {
                        metadata: None,
                        hidden: false,
                        path: doc_path.clone(),
                        name: "item.pdf".into(),
                        kind: EntryKind::File,
                        score: 30,
                    },
                    SearchHit {
                        metadata: None,
                        hidden: false,
                        path: img_path.clone(),
                        name: "item.png".into(),
                        kind: EntryKind::File,
                        score: 40,
                    },
                    SearchHit {
                        metadata: None,
                        hidden: false,
                        path: folder_path.clone(),
                        name: "item-folder".into(),
                        kind: EntryKind::Dir,
                        score: 20,
                    },
                ],
                true,
            ));

            let mut rt = runtime_with(state);
            // Category headers and per-category count badges are mounted in Dark theme.
            for header_key in [
                "search/category/folders",
                "search/category/folders/count",
                "search/category/images",
                "search/category/images/count",
                "search/category/documents",
                "search/category/documents/count",
            ] {
                assert!(rt.find(header_key).is_some(), "missing {header_key}");
            }
            // Light theme renders the same headers without issues.
            rt.state.theme_mode = theme::ThemeMode::Light;
            let _ = rt.frame(0.0);
            assert!(rt.find("search/category/folders").is_some());

            // Pressing Down from the search field hands focus to search/results
            // and selects the first hit (skipping the Folders header at row 0).
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Down, rune::Mods::NONE);
            assert_eq!(rt.presented_focus_key(), Some("search/results"));
            assert_eq!(
                rt.state
                    .search
                    .as_ref()
                    .and_then(|s| s.cursor_path.as_deref()),
                Some(folder_path.as_path()),
                "first Down lands on Folders hit, skipping header"
            );

            // Next Down skips the Images header and lands on item.png.
            press(&mut rt, Key::Down, rune::Mods::NONE);
            assert_eq!(
                rt.state
                    .search
                    .as_ref()
                    .and_then(|s| s.cursor_path.as_deref()),
                Some(img_path.as_path()),
                "second Down skips Images header"
            );

            // End jumps straight to the last hit (item.pdf); Home returns to item-folder.
            press(&mut rt, Key::End, rune::Mods::NONE);
            assert_eq!(
                rt.state
                    .search
                    .as_ref()
                    .and_then(|s| s.cursor_path.as_deref()),
                Some(doc_path.as_path())
            );
            press(&mut rt, Key::Home, rune::Mods::NONE);
            assert_eq!(
                rt.state
                    .search
                    .as_ref()
                    .and_then(|s| s.cursor_path.as_deref()),
                Some(folder_path.as_path())
            );

            // Ctrl+Enter opens the selected folder hit in a new tab.
            let tabs_before = rt.state.workspace.tab_count();
            press(&mut rt, Key::Enter, rune::Mods::CTRL);
            assert_eq!(
                rt.state.workspace.tab_count(),
                tabs_before + 1,
                "Ctrl+Enter opens the hit in a new tab"
            );
            assert!(
                rt.state.search.is_none(),
                "opening in a new tab exits search mode"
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
    fn copy_in_one_pane_and_paste_in_another_pane() {
        on_big_stack(|| {
            use cajonera_core::{Config, CoreHandle, SplitAxis, ViewMode};
            use std::sync::Arc;
            let temp = tempfile::tempdir().expect("tempdir");
            let dir_a = temp.path().join("left");
            let dir_b = temp.path().join("right");
            std::fs::create_dir_all(&dir_a).expect("dir_a");
            std::fs::create_dir_all(&dir_b).expect("dir_b");
            let src_file = dir_b.join("hello.txt");
            std::fs::write(&src_file, b"payload").expect("src_file");

            struct NoopWake;
            impl cajonera_core::Wake for NoopWake {
                fn wake(&self) {}
            }
            let core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).expect("core");

            let mut workspace = cajonera_core::session::Workspace::new();
            workspace.open_tab(&dir_a, ViewMode::Details);
            let left = workspace.active_pane().expect("left pane").id;
            let right = workspace
                .split_active(SplitAxis::Horizontal, 0.5, &dir_b, ViewMode::Details)
                .expect("right pane");

            let mut state = AppState {
                core: Some(core),
                workspace,
                ..AppState::default()
            };
            state.sync_shell();

            let mut left_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            left_files.change_directory(dir_a.clone(), Vec::new());
            state.files.insert(left, left_files);

            let mut right_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            right_files.change_directory(dir_b.clone(), vec![entry(0, src_file.clone())]);
            right_files.files_mut().selection.select_only(&src_file);
            state.files.insert(right, right_files);

            let board = rune::clipboard::memory();
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            rt.use_clipboard(&board);
            let _ = rt.frame(0.0);

            assert_eq!(rt.state.active_pane_id(), Some(right));

            // Ctrl+C in the right pane.
            press(&mut rt, Key::Command('c'), rune::Mods::CMD);
            let _ = rt.frame(0.0);
            assert_eq!(rt.state.clipboard.sources, vec![src_file.clone()]);
            assert!(!rt.state.clipboard.cut);
            let written = board.content().expect("clipboard content written");
            assert_eq!(
                written.files(),
                std::slice::from_ref(&src_file),
                "memory clipboard received the copied file"
            );

            // Click/focus the left pane.
            rt.click(&format!("pane/{}", left.0));
            let _ = rt.frame(0.0);
            assert_eq!(
                rt.state.active_pane_id(),
                Some(left),
                "clicking the left pane activates it"
            );

            // Ctrl+V in the left pane.
            press(&mut rt, Key::Command('v'), rune::Mods::CMD);
            let _ = rt.frame(0.0);

            let dst_file = dir_a.join("hello.txt");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !dst_file.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                dst_file.exists(),
                "file should be copied into left pane dir (status={:?}, ops={:?})",
                rt.state.status,
                rt.state.ops
            );
            assert_eq!(std::fs::read(&dst_file).expect("read dst"), b"payload");
        });
    }

    #[test]
    fn cut_in_one_window_and_paste_in_another_moves_the_file() {
        on_big_stack(|| {
            use cajonera_core::{Config, CoreHandle, ViewMode};
            use std::sync::Arc;
            struct NoopWake;
            impl cajonera_core::Wake for NoopWake {
                fn wake(&self) {}
            }
            let temp = tempfile::tempdir().expect("tempdir");
            let (from, to) = (temp.path().join("from"), temp.path().join("to"));
            std::fs::create_dir_all(&from).expect("from");
            std::fs::create_dir_all(&to).expect("to");
            let file = from.join("hello.txt");
            std::fs::write(&file, b"payload").expect("file");

            let board = rune::clipboard::memory();
            let window = |windows, dir: &Path, entries: Vec<cajonera_core::FileEntry>| {
                let core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).expect("core");
                let mut state = AppState {
                    core: Some(core),
                    windows,
                    ..AppState::default()
                };
                state.workspace.open_tab(dir, ViewMode::Details);
                state.sync_shell();
                let pane = state.active_pane_id().expect("pane");
                let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
                files.change_directory(dir.to_path_buf(), entries);
                files.files_mut().selection.select_only(&file);
                state.files.insert(pane, files);
                let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
                rt.use_clipboard(&board);
                let _ = rt.frame(0.0);
                rt
            };
            let first = crate::windows::Explorer::default();
            let second = first.sibling();
            let mut source = window(first, &from, vec![entry(0, file.clone())]);
            let mut target = window(second, &to, Vec::new());

            press(&mut source, Key::Command('x'), rune::Mods::CMD);
            let _ = source.frame(0.0);
            assert!(source.state.clipboard.cut);
            press(&mut target, Key::Command('v'), rune::Mods::CMD);
            let _ = target.frame(0.0);

            let moved = to.join("hello.txt");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while (file.exists() || !moved.exists()) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(
                std::fs::read(&moved).unwrap_or_else(|e| panic!(
                    "{e}: {:?} {:?}",
                    target.state.status, target.state.ops
                )),
                b"payload"
            );
            assert!(!file.exists(), "the cut file left its folder");
            assert!(target.state.clipboard.is_empty(), "the cut is consumed");
            assert!(
                !source.state.owns_clipboard(),
                "the first window is told to drop its cut marks"
            );
            crate::poll::poll(&mut source.state, 0.0, &mut rune::Tx::default());
            assert!(source.state.clipboard.is_empty());
        });
    }

    #[test]
    fn paste_keeps_owned_local_clipboard_when_os_read_is_empty() {
        on_big_stack(|| {
            use cajonera_core::{Config, CoreHandle, SplitAxis, ViewMode};
            use std::sync::Arc;
            let temp = tempfile::tempdir().expect("tempdir");
            let dir_a = temp.path().join("left");
            let dir_b = temp.path().join("right");
            std::fs::create_dir_all(&dir_a).expect("dir_a");
            std::fs::create_dir_all(&dir_b).expect("dir_b");
            let src_file = dir_b.join("fallback.txt");
            std::fs::write(&src_file, b"ok").expect("src_file");

            struct NoopWake;
            impl cajonera_core::Wake for NoopWake {
                fn wake(&self) {}
            }
            let core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).expect("core");

            let mut workspace = cajonera_core::session::Workspace::new();
            workspace.open_tab(&dir_a, ViewMode::Details);
            let left = workspace.active_pane().expect("left pane").id;
            let right = workspace
                .split_active(SplitAxis::Horizontal, 0.5, &dir_b, ViewMode::Details)
                .expect("right pane");

            let mut state = AppState {
                core: Some(core),
                workspace,
                ..AppState::default()
            };
            state.sync_shell();

            let mut left_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            left_files.change_directory(dir_a.clone(), Vec::new());
            state.files.insert(left, left_files);

            let mut right_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            right_files.change_directory(dir_b.clone(), vec![entry(0, src_file.clone())]);
            right_files.files_mut().selection.select_only(&src_file);
            state.files.insert(right, right_files);

            let board = rune::clipboard::memory();
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            rt.use_clipboard(&board);
            let _ = rt.frame(0.0);

            // Ctrl+C in right pane, then simulate an OS clipboard that returns
            // no readable forms (offered-types-only) while ownership is still true.
            press(&mut rt, Key::Command('c'), rune::Mods::CMD);
            let _ = rt.frame(0.0);
            let owner = rt.state.clipboard_owner.clone().expect("owner set");
            board.set_content(
                rune::ClipboardContent::default()
                    .with_offered_types(vec!["text/uri-list".into()])
                    .into_offered_only(),
            );
            // Restore ownership flag to simulate an empty CF_HDROP read on our own offer.
            owner.store(true, std::sync::atomic::Ordering::Release);

            rt.click(&format!("pane/{}", left.0));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Command('v'), rune::Mods::CMD);
            let _ = rt.frame(0.0);

            let dst_file = dir_a.join("fallback.txt");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !dst_file.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                dst_file.exists(),
                "owned local clipboard fallback should paste"
            );
        });
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_uri_path_strips_windows_verbatim_drive_prefix() {
        let verbatim = Path::new(r"\\?\C:\Users\Test\hello.txt");
        assert_eq!(
            keys::clipboard_uri_path(verbatim),
            PathBuf::from(r"C:\Users\Test\hello.txt")
        );
        let normal = Path::new(r"C:\Users\Test\hello.txt");
        assert_eq!(keys::clipboard_uri_path(normal), normal.to_path_buf());
    }

    #[test]
    fn paste_saves_clipboard_image_when_no_file_uris() {
        on_big_stack(|| {
            use cajonera_core::{Config, CoreHandle, ViewMode};
            use std::sync::Arc;
            let dir = tempfile::tempdir().expect("tempdir");
            struct NoopWake;
            impl cajonera_core::Wake for NoopWake {
                fn wake(&self) {}
            }
            let core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).expect("core");
            let mut workspace = cajonera_core::session::Workspace::new();
            workspace.open_tab(dir.path(), ViewMode::Details);
            let pane = workspace.active_pane().expect("active pane").id;
            let mut state = AppState {
                core: Some(core),
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            files.change_directory(dir.path().to_path_buf(), Vec::new());
            state.files.insert(pane, files);

            let image = rune::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255])
                .expect("valid rgba");
            let expected_png = image.png().to_vec();
            let board = rune::clipboard::memory();
            board.set_content(rune::ClipboardContent::default().with_image(image));

            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            rt.use_clipboard(&board);
            let _ = rt.frame(0.0);

            press(&mut rt, Key::Command('v'), rune::Mods::CMD);
            let _ = rt.frame(0.0);

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let saved = loop {
                let found = std::fs::read_dir(dir.path()).ok().and_then(|rd| {
                    rd.flatten()
                        .map(|e| e.path())
                        .find(|p| p.extension().is_some_and(|ext| ext == "png"))
                });
                if let Some(path) = found {
                    break path;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "clipboard image was not saved to disk"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            let name = saved.file_name().and_then(|n| n.to_str()).unwrap();
            assert!(
                name.starts_with("clipboard-") && name.ends_with(".png"),
                "unexpected image filename: {name}"
            );
            assert_eq!(std::fs::read(&saved).expect("read png"), expected_png);
        });
    }

    #[test]
    fn rename_dialog_inline_preserves_extension_and_rejects_invalid_input() {
        on_big_stack(|| {
            use toolbar::ViewMode;
            for mode in [ViewMode::Details, ViewMode::List, ViewMode::Icons] {
                let (mut state, _, _) = state_with_files();
                state.set_view_mode(mode);
                let mut rt = runtime_with(state);
                press(&mut rt, Key::Function(2), rune::Mods::NONE);
                assert!(rt.find("rename-inline").is_some(), "{mode:?}");
                assert!(rt.find("name-dialog").is_none());
                press(&mut rt, Key::Text("/".into()), rune::Mods::NONE);
                press(&mut rt, Key::Enter, rune::Mods::NONE);
                let dialog = rt.state.shell.overlays.name_dialog.as_ref().unwrap();
                assert_eq!(dialog.text.text, "/.txt");
                press(&mut rt, Key::Escape, rune::Mods::NONE);
                assert!(rt.state.shell.overlays.name_dialog.is_none());
            }
        });
    }

    #[test]
    fn grid_rename_keeps_label_origin() {
        on_big_stack(|| {
            for name in [
                "artifacts",
                "academia-acordes",
                "academia-acordes-gaditanos",
                "abcdefghijklmnopqrstuvwxyz12345",
            ] {
                let (mut state, pane, root) = state_with_files();
                let path = root.join(name);
                let files = state.files.get_mut(&pane).unwrap();
                files.change_directory(root, vec![entry(0, path.clone())]);
                files.files_mut().selection.select_only(&path);
                state.set_view_mode(toolbar::ViewMode::Icons);
                thread_local! {static CARET:std::cell::Cell<Option<[f32;4]>>=const{std::cell::Cell::new(None)};}
                let mut rt = Runtime::new(
                    state,
                    |s, cx| {
                        CARET.set(cx.caret("name-dialog/field"));
                        app_view(s, cx)
                    },
                    (1180., 760.),
                    Env::new(true, 1.75),
                );
                let _ = rt.frame(0.);
                let before = text_rect(&rt, name);
                press(&mut rt, Key::Function(2), rune::Mods::NONE);
                for _ in 0..3 {
                    let _ = rt.frame(0.016);
                }
                let field = rt.presented("rename-inline").unwrap().0;
                assert_eq!(field[..3], before[..3], "{name}");
                // Names the label shows whole keep its height; the rest grow.
                if name.len() < 20 {
                    assert_eq!(field[3], before[3], "{name}");
                } else {
                    assert!(field[3] >= before[3], "{name}");
                }
                assert_eq!(text_rect(&rt, name), field);
                let initial = CARET.get().unwrap();
                assert_eq!(initial[1], before[1]);
                press(&mut rt, Key::Right, rune::Mods::NONE);
                for _ in 0..10 {
                    let _ = rt.frame(0.016);
                }
                let caret = CARET.get().unwrap();
                assert_eq!(
                    rt.state
                        .shell
                        .overlays
                        .name_dialog
                        .as_ref()
                        .unwrap()
                        .text
                        .focus,
                    name.len()
                );
                assert!(caret[1] >= field[1] && caret[1] + caret[3] <= field[1] + field[3]);
                press(&mut rt, Key::Escape, rune::Mods::NONE);
                assert_eq!(text_rect(&rt, name), before);
            }
        });
    }

    #[test]
    fn grid_rename_stays_inline_for_long_names() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let path = root.join("apps-angular-technical-test-111.txt");
            let files = state.files.get_mut(&pane).unwrap();
            files.change_directory(root, vec![entry(0, path.clone())]);
            files.files_mut().selection.select_only(&path);
            state.set_view_mode(toolbar::ViewMode::Icons);
            let mut rt = runtime_with(state);
            press(&mut rt, Key::Function(2), rune::Mods::NONE);
            assert!(rt.find("rename-inline").is_some());
            assert!(rt.find("name-dialog").is_none());
            press(&mut rt, Key::Text("x".into()), rune::Mods::NONE);
            assert!(rt.find("rename-inline").is_some());
            assert!(rt.find("name-dialog").is_none());
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .name_dialog
                    .as_ref()
                    .unwrap()
                    .text
                    .text,
                "x.txt"
            );
        });
    }

    /// The icon grid with 200 long names, renaming the one at `index`.
    fn grid_renaming_long_name(index: usize) -> (Runtime<AppState>, String) {
        let (mut state, pane, root) = state_with_files();
        let names: Vec<String> = (0..200)
            .map(|i| {
                format!("{i:03}-a-very-long-file-name-that-needs-many-more-lines-than-two.txt")
            })
            .collect();
        let path = root.join(&names[index]);
        let entries = names
            .iter()
            .enumerate()
            .map(|(i, name)| entry(i as u32, root.join(name)))
            .collect();
        let files = state.files.get_mut(&pane).unwrap();
        files.change_directory(root, entries);
        files.files_mut().selection.select_only(&path);
        state.set_view_mode(toolbar::ViewMode::Icons);
        let mut rt = runtime_with(state);
        if index == names.len() - 1 {
            rt.update(|_, tx| tx.scroll_to_bottom_instant("files/grid/viewport"));
        }
        for _ in 0..60 {
            let _ = rt.frame(0.016);
        }
        press(&mut rt, Key::Function(2), rune::Mods::NONE);
        for _ in 0..60 {
            let _ = rt.frame(0.016);
        }
        (rt, names[index].clone())
    }

    #[test]
    fn grid_rename_shows_every_line_of_a_long_name() {
        on_big_stack(|| {
            for index in [0, 199] {
                let (mut rt, name) = grid_renaming_long_name(index);
                let field = rt.presented("rename-inline").unwrap().0;
                let text = text_rect(&rt, &name);
                let viewport = rt.presented("files/grid/viewport").unwrap().0;
                assert!(field[3] >= 4. * 16., "{index}: {field:?}");
                assert_eq!(field[3], text[3], "{index}: nothing left to scroll");
                assert!(
                    field[1] >= viewport[1] && field[1] + field[3] <= viewport[1] + viewport[3],
                    "{index}: {field:?} inside {viewport:?}"
                );
                // The lines below the cell belong to the field, not to the next tile.
                let (x, y) = (field[0] + field[2] / 2., field[1] + field[3] - 4.);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                let _ = rt.frame(0.);
                let dialog = rt.state.shell.overlays.name_dialog.as_ref();
                assert!(
                    dialog.is_some_and(|d| d.text.focus > name.len() / 2),
                    "{index}"
                );
                // It keeps growing in view while the name does.
                press(&mut rt, Key::Text("y".repeat(40)), rune::Mods::NONE);
                for _ in 0..60 {
                    let _ = rt.frame(0.016);
                }
                let grown = rt.presented("rename-inline").unwrap().0;
                assert!(grown[3] > field[3], "{index}: {grown:?}");
                assert!(
                    grown[1] + grown[3] <= viewport[1] + viewport[3],
                    "{index}: {grown:?} inside {viewport:?}"
                );
            }
        });
    }

    #[test]
    fn grid_rename_scrolls_past_the_line_cap() {
        on_big_stack(|| {
            let (mut rt, _) = grid_renaming_long_name(0);
            press(&mut rt, Key::Text("x".repeat(240)), rune::Mods::NONE);
            for _ in 0..10 {
                let _ = rt.frame(0.016);
            }
            assert_eq!(rt.presented("rename-inline").unwrap().0[3], 8. * 16.);
        });
    }

    #[test]
    fn rename_dialog_falls_back_in_columns() {
        on_big_stack(|| {
            let (mut state, _, _) = state_with_files();
            state.set_view_mode(toolbar::ViewMode::Columns);
            let mut rt = runtime_with(state);
            press(&mut rt, Key::Function(2), rune::Mods::NONE);
            assert!(rt.find("name-dialog").is_some());
            assert!(rt.find("rename-inline").is_none());
        });
    }

    fn age_entry_click(rt: &mut Runtime<AppState>) {
        if let Some((_, _, at)) = rt.state.entry_click.as_mut() {
            *at -= Duration::from_millis(550);
        }
    }

    #[test]
    fn a_slow_second_click_on_the_selected_name_starts_rename() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let target = root.join("a.txt");
            let handle_key = format!("handle/{}", target.display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(
                rt.find("rename-inline").is_some(),
                "a slow second click on the name edits it in place"
            );
            assert!(
                rt.state.entry_click.is_none(),
                "opening rename clears entry_click instead of re-arming it"
            );
            assert!(matches!(
                rt.state
                    .shell
                    .overlays
                    .name_dialog
                    .as_ref()
                    .map(|dialog| &dialog.kind),
                Some(NameKind::Rename(path)) if path == &target
            ));
        });
    }

    #[test]
    fn a_slow_second_click_outside_the_name_does_not_start_rename() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let target = root.join("a.txt");
            let row_key = files::row_key(&target).into_owned();
            click_with(&mut rt, &row_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            click_with(&mut rt, &row_key, rune::Mods::NONE);
            assert!(
                rt.state.shell.overlays.name_dialog.is_none(),
                "clicking outside the name handle in Details must not start rename"
            );
        });
    }

    #[test]
    fn a_quick_second_click_does_not_start_rename() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            let folder = root.join("sub");
            let mut entries = state.files_pane().expect("pane").entries().to_vec();
            let mut dir_entry = entries[0].clone();
            dir_entry.set_path(&folder);
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            dir_entry.size = None;
            entries.push(dir_entry);
            state.files_pane_mut().set_entries(entries);
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", folder.display());
            let (x, y) = rt.find(&handle_key).expect("folder handle");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.05);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.05);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
            assert_eq!(
                rt.state.active_folder().map(std::path::Path::to_path_buf),
                Some(folder),
                "a quick double click still opens the folder"
            );
        });
    }

    #[test]
    fn a_modified_second_click_does_not_start_rename() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::CTRL);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
        });
    }

    #[test]
    fn reselecting_after_deselection_does_not_start_rename() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            rt.state.files_pane_mut().files_mut().selection.none();
            let _ = rt.frame(0.0);
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(
                rt.state.shell.overlays.name_dialog.is_none(),
                "a first click that reselects an unselected entry must not start rename"
            );
        });
    }

    #[test]
    fn a_slow_second_click_in_archive_is_ignored_without_toast() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            if let Some(p) = state.pane_mut(pane) {
                p.nav.current = cajonera_core::nav::Location::Archive {
                    archive: root.join("pack.zip"),
                    inner: PathBuf::new(),
                };
            }
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
            assert!(
                rt.state.toasts.is_empty(),
                "slow second click inside an archive must be ignored silently without a toast"
            );
        });
    }

    #[test]
    fn a_slow_second_click_in_columns_opens_the_rename_dialog() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            state.set_view_mode(toolbar::ViewMode::Columns);
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(rt.find("name-dialog").is_some());
            assert!(rt.find("rename-inline").is_none());
        });
    }

    #[test]
    fn single_click_mode_does_not_rename_on_a_slow_second_click() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            let config_path = std::env::temp_dir()
                .join(format!("cajonera-click-rename-{}.toml", std::process::id()));
            let mut file = cajonera_core::config::ConfigFile::load(&config_path);
            let mut cfg = file.config().clone();
            cfg.navigation.click_mode = cajonera_core::config::ClickMode::Single;
            file.set(cfg);
            state.config = Some(file);
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
            let _ = std::fs::remove_file(&config_path);
        });
    }

    #[test]
    fn dragging_a_previously_clicked_file_does_not_start_rename() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let handle_key = format!("handle/{}", root.join("a.txt").display());
            click_with(&mut rt, &handle_key, rune::Mods::NONE);
            age_entry_click(&mut rt);
            let (x, y) = rt.find(&handle_key).expect("handle");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + 40.0, y + 40.0);
            let _ = rt.frame(0.1);
            rt.pointer_up(x + 40.0, y + 40.0);
            let _ = rt.frame(0.1);
            assert!(
                rt.state.shell.overlays.name_dialog.is_none(),
                "dragging a previously selected file must not open rename"
            );
        });
    }

    #[test]
    fn context_menu_opens_from_the_keyboard_and_escape_closes_it() {
        on_big_stack(|| {
            let (state, pane, _) = state_with_files();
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
            // New-folder lives in the background menu: close, clear the
            // selection and reopen so that menu is the one built.
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            rt.update(|s, _| {
                s.files.get_mut(&pane).unwrap().files_mut().selection.none();
            });
            press(
                &mut rt,
                Key::Function(10),
                rune::Mods {
                    shift: true,
                    ..rune::Mods::NONE
                },
            );
            assert!(
                rt.find("menu/new-folder").is_some(),
                "the background menu offers new folder"
            );
            for _ in 0..20 {
                let search = rt.state.shell.overlays.menu_search.as_ref();
                let menu = rt.state.shell.overlays.menu.as_ref().unwrap();
                if search.and_then(|s| s.selected_key(menu)).as_deref() == Some("menu/new-folder") {
                    break;
                }
                press(&mut rt, Key::Down, rune::Mods::NONE);
            }
            press(&mut rt, Key::Enter, rune::Mods::NONE);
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
    fn move_to_trash_confirms_only_when_enabled() {
        on_big_stack(|| {
            let (mut state, _, _) = state_with_files();
            let config_path = std::env::temp_dir().join(format!(
                "cajonera-confirm-trash-{}.toml",
                std::process::id()
            ));
            let mut file = cajonera_core::config::ConfigFile::load(&config_path);
            let mut cfg = file.config().clone();
            cfg.operations.confirm_trash = true;
            file.set(cfg);
            state.config = Some(file);

            let mut rt = runtime_with(state);
            press(&mut rt, Key::Delete, rune::Mods::NONE);
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .confirm
                    .as_ref()
                    .map(|dialog| dialog.action),
                Some(ConfirmCmd::TrashSelection),
                "Delete opens Trash confirmation when operations.confirm_trash = true"
            );
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.confirm.is_none());
        });
    }

    #[test]
    fn single_click_mode_opens_folder_without_modifiers() {
        on_big_stack(|| {
            let (mut state, _, _) = state_with_files();
            let config_path = std::env::temp_dir()
                .join(format!("cajonera-single-click-{}.toml", std::process::id()));
            let mut file = cajonera_core::config::ConfigFile::load(&config_path);
            let mut cfg = file.config().clone();
            cfg.navigation.click_mode = cajonera_core::config::ClickMode::Single;
            file.set(cfg);
            state.config = Some(file);

            let start_dir = state.active_folder().expect("active folder").to_path_buf();
            let folder_path = start_dir.join("sub");
            let mut entries = state.files_pane().expect("pane").entries().to_vec();
            let mut dir_entry = entries[0].clone();
            dir_entry.set_path(&folder_path);
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            dir_entry.size = None;
            entries.push(dir_entry);
            state.files_pane_mut().set_entries(entries);

            let mut rt = runtime_with(state);
            rt.update(|s, tx| {
                assert!(s.single_click());
                crate::views::files::FilesHost::clicked(s, &folder_path, true, tx);
            });
            let _ = rt.frame(0.0);
            assert_ne!(
                rt.state.active_folder().map(std::path::Path::to_path_buf),
                Some(start_dir),
                "single click without modifiers navigates into the folder"
            );
            assert_eq!(
                rt.state.active_folder().map(std::path::Path::to_path_buf),
                Some(folder_path),
            );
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
    fn journal_toast_opens_task_center_and_dismisses_clean_recovery() {
        use cajonera_core::OpId;
        use cajonera_core::fsops::{JournalRecovery, RecoveredOp};

        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.shell.status.operation = None;
            state.shell.status.tasks = 0;
            state.shell.overlays.toasts.clear();
            state.install_journal_recovery(JournalRecovery {
                ops: vec![RecoveredOp {
                    id: OpId(11),
                    finished: false,
                    kind: "Rename".into(),
                    sources: vec![PathBuf::from("C:/work/old")],
                    destination: Some(PathBuf::from("C:/work/new")),
                    files_total: Some(1),
                    bytes_total: None,
                    started_at_unix_ms: 0,
                    leftover_temps: Vec::new(),
                    pending_renames: Vec::new(),
                }],
                max_op_id: 11,
            });
            let mut rt = runtime_with(state);
            assert!(
                rt.find("toast/journal").is_some(),
                "startup toast offers a Review action"
            );
            assert!(!rt.state.shell.overlays.task_center);

            rt.update(|_, tx| tx.focus("toast/journal", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                rt.state.shell.overlays.task_center,
                "clicking Review opens the task center"
            );
            assert!(rt.find("tasks/journal/clean").is_some());

            rt.update(|_, tx| tx.focus("tasks/journal/clean", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(
                !rt.state.journal_cleanup_pending,
                "no confirmation modal when there are no leftovers"
            );
            assert!(rt.find("overlay/journal").is_none());
            assert!(rt.state.journal_recovery.is_none());
            assert!(!rt.state.shell.overlays.task_center);
        });
    }

    #[test]
    fn missing_terminal_toast_opens_the_files_settings() {
        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.shell.overlays.toasts.clear();
            state.terminal_job = Some(
                rune::task::spawn_reply("test-terminal", state.wake.clone(), || {
                    crate::state::TerminalOutcome::Missing
                })
                .expect("worker"),
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            while !keys::poll_terminal_job(&mut state) {
                assert!(Instant::now() < deadline, "the worker never answered");
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut rt = runtime_with(state);
            rt.update(|_, tx| tx.focus("toast/terminal-settings", true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            assert!(rt.state.shell.overlays.toasts.is_empty());
            assert!(matches!(
                rt.state.shell.overlays.preferences,
                Some(preferences::Panel::Settings {
                    tab: preferences::SettingsTab::Files,
                    ..
                })
            ));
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
    fn default_sidebar_starts_with_favorites_star_section() {
        let empty = path::default_sidebar();
        assert_eq!(empty.sections.len(), 1, "only default Favorites at startup");
        let section = &empty.sections[0];
        assert_eq!(section.id, "custom:favorites");
        assert_eq!(section.icon.as_deref(), Some("star"));
        assert!(section.rows.is_empty());
    }
    fn menu_keys(menu: &MenuView) -> Vec<&str> {
        menu.items.iter().map(|item| item.key.as_str()).collect()
    }

    fn menu_item<'a>(menu: &'a MenuView, key: &str) -> &'a MenuItemView {
        menu.items
            .iter()
            .find(|item| item.key == key)
            .unwrap_or_else(|| panic!("menu item {key} present"))
    }

    /// Runtime with one long danger item open near a corner (1180x760 window).
    fn runtime_with_open_menu(point: (f32, f32)) -> Runtime<AppState> {
        let (mut state, pane, root) = state_with_files();
        let _ = pane;
        state.shell.overlays.menu = Some(MenuView {
            title: None,
            items: vec![MenuItemView {
                shortcut: Some("Shift+Del".to_owned()),
                danger: true,
                ..MenuItemView::new("delete", "Eliminar permanentemente")
                    .action(MenuCmd::Delete)
                    .target(root.join("a.txt"))
            }],
        });
        state.shell.overlays.menu_point = Some(point);
        runtime_with(state)
    }

    fn menu_rect(rt: &Runtime<AppState>) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.role == "menu")
            .expect("the context menu is mounted")
            .target
    }

    fn text_rect(rt: &Runtime<AppState>, text: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(text))
            .unwrap_or_else(|| panic!("text {text:?} is mounted"))
            .target
    }

    #[test]
    fn menu_near_the_right_and_bottom_edges_stays_inside_the_window() {
        let rt = runtime_with_open_menu((1100.0, 740.0));
        let m = menu_rect(&rt);
        assert!(m[0] >= 0.0 && m[1] >= 0.0, "menu origin inside: {m:?}");
        assert!(
            m[0] + m[2] <= 1180.0,
            "menu right edge inside the window: {m:?}"
        );
        assert!(
            m[1] + m[3] <= 760.0,
            "menu bottom edge inside the window: {m:?}"
        );
    }

    #[test]
    fn menu_width_fits_label_and_shortcut() {
        let rt = runtime_with_open_menu((100.0, 100.0));
        let m = menu_rect(&rt);
        let shortcut = text_rect(&rt, "Shift+Del");
        assert!(
            shortcut[0] + shortcut[2] <= m[0] + m[2] - 4.0,
            "shortcut ends inside the menu: menu={m:?} shortcut={shortcut:?}"
        );
        let label = text_rect(&rt, "Eliminar permanentemente");
        assert!(
            label[0] + label[2] <= shortcut[0],
            "label ends before the shortcut starts: label={label:?} shortcut={shortcut:?}"
        );
    }

    /// The native popup is sized before its first frame, so the estimate has to
    /// match what the shared menu surface really lays out.
    #[test]
    fn native_menu_size_matches_the_laid_out_menu() {
        on_big_stack(|| {
            let (mut state, _, _) = state_with_files();
            let mut menu = super::keys::context_menu_model(&state);
            menu.items.truncate(12);
            for title in [None, Some("Heading".to_owned())] {
                menu.title = title;
                let (w, h) = super::overlays::menu_size(&menu);
                state
                    .shell
                    .overlays
                    .open_menu(menu.clone(), Some((20.0, 20.0)), None);
                let mut rt = runtime_with(std::mem::take(&mut state));
                let _ = rt.frame(1.0);
                let rect = menu_rect(&rt);
                assert!(
                    w >= rect[2] && w - rect[2] <= 1.0 && (h - rect[3]).abs() <= 1.0,
                    "estimated {w}x{h}, laid out {rect:?}"
                );
                state = std::mem::take(&mut rt.state);
            }
        });
    }

    #[test]
    fn overflowing_menu_keeps_shortcuts_clear_of_the_scroll_bar() {
        on_big_stack(|| {
            let (mut state, _, _) = state_with_files();
            let menu = super::keys::context_menu_model(&state);
            state
                .shell
                .overlays
                .open_menu(menu, Some((100.0, 100.0)), None);
            let mut rt = Runtime::new(
                state,
                crate::app::view,
                (1180.0, 400.0),
                rune::Env::new(true, 1.0),
            );
            for t in [0.0, 0.5, 1.0] {
                let _ = rt.frame(t);
            }
            let m = menu_rect(&rt);
            assert!(m[3] <= 400.0, "the in-window menu still fits: {m:?}");
            let shortcut = text_rect(
                &rt,
                if cfg!(target_os = "macos") {
                    "⌘+C"
                } else {
                    "Ctrl+C"
                },
            );
            // 1pt border side, 4pt padding, 10pt scroll bar strip.
            assert!(
                shortcut[0] + shortcut[2] <= m[0] + m[2] - 14.0,
                "menu={m:?} shortcut={shortcut:?}"
            );
        });
    }

    #[test]
    fn each_opened_menu_gets_its_own_serial() {
        let mut overlays = OverlayView::default();
        overlays.open_menu(MenuView::default(), None, None);
        let first = overlays.menu_serial;
        overlays.open_menu(MenuView::default(), None, None);
        assert_ne!(first, overlays.menu_serial);
        assert!(super::floating_menu::FloatingMenu::default().draws_in_window(first));
    }

    #[test]
    fn background_menu_is_separate_from_the_element_menu() {
        on_big_stack(|| {
            let (mut state, pane, _root) = state_with_files();
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .none();
            let menu = super::keys::context_menu_model(&state);
            assert_eq!(
                menu_keys(&menu),
                [
                    "paste",
                    "",
                    "new-folder",
                    "new-file",
                    "",
                    "copy-path",
                    "copy-path-as",
                    "terminal",
                    "find-duplicates",
                    "disk-usage-map",
                    "refresh",
                    "hidden",
                    "folder-view",
                    "select-all",
                    "",
                    "customize-folder",
                    "properties"
                ]
            );
            assert!(menu_item(&menu, "paste").enabled);
            assert!(menu_item(&menu, "select-all").enabled);
        });
    }

    #[test]
    fn element_menu_groups_actions_with_separators() {
        on_big_stack(|| {
            let (state, _pane, _root) = state_with_files();
            let menu = super::keys::context_menu_model(&state);
            let separators = menu.items.iter().filter(|item| item.separator).count();
            assert!(separators >= 3, "groups are separated: {}", separators);
            assert!(
                menu_item(&menu, "open-with").enabled,
                "single file offers Open with"
            );
            assert!(
                !menu_keys(&menu)
                    .iter()
                    .any(|k| k.starts_with("section-toggle-")),
                "files cannot be pinned to sidebar sections"
            );
            assert!(menu_item(&menu, "properties").enabled);
            assert!(
                !menu_keys(&menu).contains(&"change-icon"),
                "files get no icon entry"
            );
            assert!(
                !menu_keys(&menu).contains(&"customize-folder"),
                "files get no folder appearance entry"
            );
        });
    }

    /// Secondary-click the element whose key ends with `key` (down+up at its center).
    fn secondary_click(rt: &mut Runtime<AppState>, key: &str) {
        // Row keys are "<view>/<absolute path>"; the mounted element key is
        // the path's `row_key`, so match on the stripped remainder too.
        let _ = rt.frame(1.0 / 60.0);
        let bare = key.split_once('/').map(|(_, rest)| rest).unwrap_or(key);
        let bare = crate::views::files::row_key(Path::new(bare));
        let found = rt.elements().into_iter().find(|element| {
            element.key.as_deref() == Some(&*bare)
                || element.key.as_deref() == Some(key)
                || element.path.ends_with(key)
        });
        let el = found.unwrap_or_else(|| panic!("element {key} is mounted"));
        // ElementInfo.target is [x, y, w, h] (same as the drawn rect).
        let [x0, y0, w, h] = el.target;
        let (x, y) = (x0 + w / 2.0, y0 + h / 2.0);
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        let _ = rt.frame(1.0 / 60.0);
        rt.secondary_up(x, y);
        let _ = rt.frame(1.0 / 60.0);
        let _ = rt.frame(1.0 / 60.0);
    }

    fn settle_properties(rt: &mut Runtime<AppState>) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while rt.state.properties_job.is_some() || rt.state.property_task.is_some() {
            assert!(std::time::Instant::now() < until, "worker did not finish");
            properties::poll(&mut rt.state);
            std::thread::yield_now();
        }
        rt.update(|_, _| {});
        let _ = rt.frame(0.016);
    }

    #[test]
    fn properties_tabs_edit_a_fixture_and_hash_only_on_request() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("example.txt");
            std::fs::write(&file, b"abc").unwrap();
            let (mut state, _, _) = state_with_files();
            properties::open_properties(&mut state, vec![file.clone()]);
            let mut rt = runtime_with(state);
            settle_properties(&mut rt);
            rt.update(|_, tx| tx.focus("properties/general", true));
            let _ = rt.frame(0.);
            press(&mut rt, Key::Down, Default::default());
            assert!(rt.find("properties/apply").is_none());
            press(&mut rt, Key::Down, Default::default());
            settle_properties(&mut rt);
            assert!(text_rect(&rt, "MIME")[2] > 0.);
            rt.click("properties/permissions");
            let _ = rt.frame(0.016);
            let mode = cajonera_core::properties::access(&file.metadata().unwrap());
            let mask = if cfg!(unix) { 0o100 } else { 1 };
            rt.click(&format!("properties/mode-{mask}"));
            let _ = rt.frame(0.016);
            assert_eq!(
                cajonera_core::properties::access(&file.metadata().unwrap()),
                mode
            );
            rt.click("properties/apply");
            settle_properties(&mut rt);
            assert_eq!(
                cajonera_core::properties::access(&file.metadata().unwrap()),
                mode ^ mask
            );
            rt.click("properties/integrity");
            let _ = rt.frame(0.016);
            assert!(rt.state.property_task.is_none());
            rt.click("properties/hash");
            settle_properties(&mut rt);
            assert!(
                text_rect(
                    &rt,
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                )[2] > 0.
            );
        });
    }

    #[test]
    fn properties_device_never_walks_the_mount() {
        on_big_stack(|| {
            let (mut state, _, path) = state_with_files();
            state.volumes.push(cajonera_core::Volume {
                id: "disk".into(),
                label: "Example".into(),
                mount_point: path.clone(),
                fs_type: Some("NTFS".into()),
                total_bytes: Some(1024),
                free_bytes: Some(512),
                removable: true,
                uuid: None,
                source: None,
                health: None,
            });
            properties::open_volume(&mut state, &path);
            let mut rt = runtime_with(state);
            settle_properties(&mut rt);
            assert!(rt.find("properties/information").is_some());
            assert!(rt.find("properties/integrity").is_none());
            assert!(rt.find("properties/permissions").is_none());
            assert!(text_rect(&rt, "NTFS")[2] > 0.);
        });
    }

    #[test]
    fn loaded_properties_fit_small_and_large_windows() {
        on_big_stack(|| {
            for (height, theme) in [
                (400.0, theme::ThemeMode::Light),
                (760.0, theme::ThemeMode::Dark),
            ] {
                let (mut state, _, _) = state_with_files();
                state.theme_mode = theme;
                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
                properties::open_properties(&mut state, vec![path.clone()]);
                let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while !properties::poll(&mut state) {
                    assert!(std::time::Instant::now() < until, "metadata timeout");
                    std::thread::yield_now();
                }
                let mut rt = Runtime::new(state, app_view, (800.0, height), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let rect = |key: &str| {
                    rt.elements()
                        .into_iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap()
                        .target
                };
                let [_, top, _, h] = rect("properties-dialog");
                assert!(h <= height * 0.84 + 1.0);
                let [x, y, _, body] = rect("properties/rows");
                let [left, _, width, _] = rect("properties/sidebar");
                assert!(left + width <= x);
                assert!(rect("properties/general")[1] < rect("properties/permissions")[1]);
                assert!(
                    y > top && body >= 84.0 && y + body <= rect("properties/close")[1],
                    "top={top} y={y} body={body} close={:?}",
                    rect("properties/close")
                );
                let [_, first, _, line] = rt
                    .elements()
                    .into_iter()
                    .find(|e| {
                        e.path.contains("properties-dialog")
                            && e.text.as_deref() == Some(&t("dialog.properties.location"))
                    })
                    .unwrap()
                    .target;
                assert!(first >= y && first + line <= y + body);
                rt.click("properties/copy");
                assert_eq!(rt.take_copy_request().as_deref(), path.to_str());
                rt.click("properties/dismiss");
                assert!(rt.state.shell.overlays.properties.is_none());
            }
        });
    }

    #[test]
    fn properties_from_context_menu() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(cajonera_core::ViewMode::List);
            let mut rt = runtime_with(state);
            secondary_click(&mut rt, &format!("list/{}", root.join("b.txt").display()));
            // The last items of a long menu are scrolled to.
            let (x, y) = rt.find("menu/open").unwrap();
            rt.wheel(x, y, -900.0);
            let _ = rt.frame(0.5);
            rt.click("menu/properties");
            let _ = rt.frame(0.016);
            assert!(rt.state.shell.overlays.menu.is_none());
            assert!(rt.state.shell.overlays.properties.is_some());
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .properties
                    .as_ref()
                    .unwrap()
                    .paths
                    .as_ref(),
                &[root.join("b.txt")]
            );
            let rows = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("properties/rows"))
                .unwrap();
            assert!(
                rows.target[3] >= 28.0,
                "metadata must have a visible viewport"
            );
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.properties.is_none());
            press(
                &mut rt,
                Key::Enter,
                rune::Mods {
                    alt: true,
                    ..rune::Mods::NONE
                },
            );
            assert!(rt.state.shell.overlays.properties.is_some());
            assert!(rt.find("properties-dialog").is_some());
            rt.click("properties/close");
            assert!(rt.state.shell.overlays.properties.is_none());
        });
    }

    #[test]
    fn secondary_click_on_a_list_row_opens_the_menu_and_reselects() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            let (mut state, pane, root) = state_with_files();
            state.files.get_mut(&pane).unwrap().set_mode(ViewMode::List);
            let mut rt = runtime_with(state);
            let row = format!("list/{}", root.join("b.txt").display());
            secondary_click(&mut rt, &row);
            assert_eq!(
                rt.state.selection_in_order(),
                [root.join("b.txt")],
                "the clicked row becomes the selection"
            );
            let menu = rt
                .state
                .shell
                .overlays
                .menu
                .as_ref()
                .expect("secondary click on a list row opens the menu");
            assert!(
                menu_item(menu, "open-with").enabled,
                "single file offers Open with"
            );
            assert!(menu_item(menu, "properties").enabled);
        });
    }

    #[test]
    fn secondary_click_on_empty_space_deselects_and_opens_the_folder_menu() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for (mode, prefix) in [
                (ViewMode::List, "list"),
                (ViewMode::Grid, "grid"),
                (ViewMode::Details, "details"),
            ] {
                let (mut state, pane, root) = state_with_files();
                state.files.get_mut(&pane).unwrap().set_mode(mode);
                let mut rt = runtime_with(state);
                let row = format!("{prefix}/{}", root.join("b.txt").display());
                secondary_click(&mut rt, &row);
                press(&mut rt, Key::Escape, rune::Mods::NONE);
                assert_eq!(rt.state.selection_in_order(), [root.join("b.txt")]);

                let content = format!("pane/{}/content", pane.0);
                let [x, y, w, h] = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(content.as_str()))
                    .expect("pane content is mounted")
                    .target;
                let (x, y) = (x + w / 2.0, y + h - 12.0);
                rt.pointer_move(x, y);
                rt.secondary_down(x, y);
                let _ = rt.frame(1.0 / 60.0);
                rt.secondary_up(x, y);
                let _ = rt.frame(1.0 / 60.0);

                assert!(rt.state.selection_in_order().is_empty(), "{prefix}");
                let menu = rt.state.shell.overlays.menu.as_ref().expect("folder menu");
                assert!(!menu_keys(menu).contains(&"open"), "{prefix}");
                assert!(menu_keys(menu).contains(&"new-folder"), "{prefix}");
            }
        });
    }

    #[test]
    fn folder_menu_offers_encrypt_for_normal_and_open_now_for_locked() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let plain = root.join("secret-menu-normal/plain");
            let _ = std::fs::remove_dir_all(root.join("secret-menu-normal"));
            std::fs::create_dir_all(&plain).unwrap();
            std::fs::write(plain.join("readme.txt"), b"x").unwrap();
            let mut dir_entry = entry(2, plain.clone());
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(root.clone(), vec![dir_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&plain);
            let menu = super::keys::context_menu_model(&state);
            let keys = menu_keys(&menu);
            assert!(keys.contains(&"secret-encrypt"), "{keys:?}");
            assert!(!keys.contains(&"secret-open-now"), "{keys:?}");
            assert!(!keys.contains(&"secret-decrypt"), "{keys:?}");

            // A locked vault: hashed child names only.
            let vault = root.join("secret-menu-locked/vault");
            let _ = std::fs::remove_dir_all(root.join("secret-menu-locked"));
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("0123456789abcdef.cajonera"), b"XYRIS01\x01rest").unwrap();
            let mut dir_entry = entry(3, vault.clone());
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(root.clone(), vec![dir_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&vault);
            let menu = super::keys::context_menu_model(&state);
            let keys = menu_keys(&menu);
            assert!(keys.contains(&"secret-open-now"), "{keys:?}");
            assert!(keys.contains(&"secret-decrypt"), "{keys:?}");
            assert!(!keys.contains(&"secret-encrypt"), "{keys:?}");
        });
    }

    #[test]
    fn open_now_without_setup_redirects_to_security_settings() {
        if super::secret::is_set_up() {
            return;
        }
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let vault = root.join("secret-menu-locked/vault");
            let mut dir_entry = entry(3, vault.clone());
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(root.clone(), vec![dir_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&vault);
            let mut rt = runtime_with(state);
            rt.update(|s, tx| {
                super::keys::run_menu_cmd_on(s, MenuCmd::SecretOpenNow, None, None, tx);
            });
            assert!(matches!(
                rt.state.shell.overlays.preferences,
                Some(super::preferences::Panel::Settings {
                    tab: super::preferences::SettingsTab::Security,
                    ..
                })
            ));
            assert!(rt.state.secret_prompts.is_empty());
        });
    }

    #[test]
    fn secret_setup_stages_transition_and_cancel_generates_nothing() {
        if super::secret::is_set_up() {
            return;
        }
        let (mut state, _, _) = state_with_files();
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Intro
        );
        super::secret::begin_setup(&mut state);
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Confirm
        );
        super::secret::cancel_setup(&mut state);
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Intro
        );
        assert!(!super::secret::is_set_up(), "cancel must not generate keys");

        super::secret::begin_setup(&mut state);
        super::secret::confirm_setup(&mut state);
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Form
        );
        assert!(state.secret_setup_password.text.is_empty());
        super::secret::cancel_setup(&mut state);
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Intro
        );
        assert!(!super::secret::is_set_up());

        // Reopening Settings restarts at the introduction.
        super::secret::begin_setup(&mut state);
        super::secret::confirm_setup(&mut state);
        super::preferences::open_at(&mut state, true, super::preferences::SettingsTab::Security);
        assert_eq!(
            state.secret_setup_stage,
            super::secret::SecretSetupStage::Intro
        );
    }

    #[test]
    fn security_settings_render_each_setup_stage() {
        if super::secret::is_set_up() {
            return;
        }
        on_big_stack(|| {
            for stage in [
                super::secret::SecretSetupStage::Intro,
                super::secret::SecretSetupStage::Confirm,
                super::secret::SecretSetupStage::Form,
            ] {
                let (mut state, _, _) = state_with_files();
                state.secret_setup_stage = stage;
                state.shell.overlays.preferences = Some(super::preferences::Panel::Settings {
                    config: Box::new(cajonera_core::config::Config::default()),
                    tab: super::preferences::SettingsTab::Security,
                });
                let rt = runtime_with(state);
                let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
                let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
                match stage {
                    super::secret::SecretSetupStage::Intro => {
                        assert!(
                            texts
                                .iter()
                                .any(|t| t == &crate::i18n::t("secret.intro.set_up")),
                            "intro action missing: {texts:?}"
                        );
                        assert!(
                            texts
                                .iter()
                                .any(|t| t == &crate::i18n::t("secret.intro.description"))
                        );
                        assert!(
                            !keys.iter().any(|k| k == "settings-secret/password"),
                            "intro must not show passphrase fields"
                        );
                    }
                    super::secret::SecretSetupStage::Confirm => {
                        assert!(
                            texts
                                .iter()
                                .any(|t| t == &crate::i18n::t("secret.confirm.continue")),
                            "confirm action missing: {texts:?}"
                        );
                        assert!(
                            !keys.iter().any(|k| k == "settings-secret/password"),
                            "confirm must not show passphrase fields"
                        );
                    }
                    super::secret::SecretSetupStage::Form => {
                        assert!(
                            keys.iter().any(|k| k == "settings-secret/password"),
                            "form must show the passphrase field: {keys:?}"
                        );
                        assert!(
                            keys.iter().any(|k| k == "settings-secret/confirm"),
                            "form must show the confirm field: {keys:?}"
                        );
                        assert!(
                            texts
                                .iter()
                                .any(|t| t == &crate::i18n::t("secret.setup.password")),
                            "passphrase label missing: {texts:?}"
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn secret_op_dialog_is_centered_and_bounded_at_any_window_size() {
        on_big_stack(|| {
            for (width, height) in [(1180.0, 760.0), (800.0, 600.0)] {
                let (mut state, _, root) = state_with_files();
                state.shell.overlays.secret_op = Some(super::secret::SecretOpDialog {
                    kind: super::secret::SecretOpKind::Encrypt,
                    path: root.join("a-very-long-folder-name-that-must-wrap-inside-the-card"),
                    password: super::network_connect::secure_text_edit(),
                    error: None,
                    show_password: false,
                });
                let mut rt = Runtime::new(state, app_view, (width, height), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let card = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some("overlay/secret-op/card"))
                    .map(|e| e.target)
                    .expect("secret op card rendered");
                let [x, y, w, h] = card;
                assert!(w <= 381.0, "card too wide: {w} at {width}x{height}");
                assert!(
                    x >= 0.0 && x + w <= width + 1.0,
                    "card outside window: {card:?}"
                );
                assert!(
                    y >= 0.0 && y + h <= height + 1.0,
                    "card outside window: {card:?}"
                );
                let center_x = x + w / 2.0;
                assert!(
                    (center_x - width / 2.0).abs() <= 2.0,
                    "card not centered: center {center_x} vs window {width} ({card:?})"
                );
            }
        });
    }

    #[test]
    fn secret_op_dialog_explains_private_key_passphrase() {
        on_big_stack(|| {
            for (kind, description_key, support_key) in [
                (
                    super::secret::SecretOpKind::Encrypt,
                    "secret.op.encrypt_description",
                    "secret.op.encrypt_support",
                ),
                (
                    super::secret::SecretOpKind::Decrypt,
                    "secret.op.decrypt_description",
                    "secret.op.decrypt_support",
                ),
            ] {
                let (mut state, _, root) = state_with_files();
                state.shell.overlays.secret_op = Some(super::secret::SecretOpDialog {
                    kind,
                    path: root.join("vault"),
                    password: super::network_connect::secure_text_edit(),
                    error: None,
                    show_password: false,
                });
                let rt = runtime_with(state);
                let texts: Vec<String> = rt
                    .elements()
                    .iter()
                    .filter_map(|e| e.text.clone())
                    .collect();
                let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
                assert!(
                    texts.iter().any(|t| t == &crate::i18n::t(description_key)),
                    "description missing for {kind:?}: {texts:?}"
                );
                assert!(
                    texts.iter().any(|t| t == &crate::i18n::t(support_key)),
                    "supporting text missing for {kind:?}: {texts:?}"
                );
                assert!(
                    texts
                        .iter()
                        .any(|t| t == &crate::i18n::t("secret.op.passphrase_label")),
                    "visible passphrase label missing for {kind:?}: {texts:?}"
                );
                assert!(
                    keys.iter().any(|k| k == "secret-op/toggle-password"),
                    "show/hide toggle missing for {kind:?}: {keys:?}"
                );
            }
        });
    }

    #[test]
    fn secret_pane_menu_offers_open_with_for_files_only_and_routes_choice() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let vault = root.join("vault");
            state.open_path(
                pane,
                cajonera_core::nav::Location::in_secret(vault.clone(), ""),
                true,
            );
            assert!(state.active_secret().is_some());

            // A file inside the vault: Open With appears.
            let file_path = vault.join("notes.txt");
            let mut file_entry = entry(5, file_path.clone());
            file_entry.kind = cajonera_core::EntryKind::File;
            file_entry.mime = Some(cajonera_core::MimeInfo {
                mime: "text/plain".into(),
                source: cajonera_core::MimeSource::Extension,
            });
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(vault.clone(), vec![file_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&file_path);
            let menu = super::keys::context_menu_model(&state);
            assert!(
                menu_keys(&menu).contains(&"open-with"),
                "{:?}",
                menu_keys(&menu)
            );

            // The choice routes to the secret cache command with the
            // entry's MIME and the config home from Paths.
            let cfg = root.join("cfg");
            state.paths = Some(cajonera_core::config::Paths::with_roots(
                cfg.join("config"),
                cfg.join("state"),
                cfg.join("cache"),
            ));
            assert!(super::secret::try_secret_open_with(
                &mut state,
                &file_path,
                "fake-reader.desktop".to_string(),
                true,
            ));
            // A normal folder path is not intercepted.
            assert!(!super::secret::try_secret_open_with(
                &mut state,
                &root.join("normal.txt"),
                "fake-reader.desktop".to_string(),
                false,
            ));

            // A directory inside the vault: no Open With.
            let dir_path = vault.join("sub");
            let mut dir_entry = entry(6, dir_path.clone());
            dir_entry.kind = cajonera_core::EntryKind::Dir;
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(vault.clone(), vec![dir_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&dir_path);
            let menu = super::keys::context_menu_model(&state);
            assert!(
                !menu_keys(&menu).contains(&"open-with"),
                "{:?}",
                menu_keys(&menu)
            );
        });
    }

    #[test]
    fn secret_file_opening_is_not_blocked_by_read_only_gate() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let vault = root.join("vault");
            state.open_path(
                pane,
                cajonera_core::nav::Location::in_secret(vault.clone(), ""),
                true,
            );
            let file_path = vault.join("notes.txt");
            let mut file_entry = entry(5, file_path.clone());
            file_entry.kind = cajonera_core::EntryKind::File;
            file_entry.mime = Some(cajonera_core::MimeInfo {
                mime: "text/plain".into(),
                source: cajonera_core::MimeSource::Extension,
            });
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(vault.clone(), vec![file_entry]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&file_path);

            // Double-click path: open_item must route to the secret
            // cache command, never the read-only refusal toast.
            let toasts_before = state.shell.overlays.toasts.len();
            state.open_item(pane, &file_path, false);
            assert_eq!(
                state.shell.overlays.toasts.len(),
                toasts_before,
                "double-click must not be blocked: {:?}",
                state
                    .shell
                    .overlays
                    .toasts
                    .iter()
                    .map(|t| t.message.as_str())
                    .collect::<Vec<_>>()
            );

            // Open With: the chooser loading must start (Unix) instead
            // of tripping the read-only gate.
            #[cfg(unix)]
            {
                let mut rt = runtime_with(state);
                rt.update(|s, tx| {
                    super::keys::run_menu_cmd_on(s, MenuCmd::OpenWith, None, None, tx);
                });
                assert!(
                    rt.state.shell.overlays.toasts.iter().all(|t| !t
                        .message
                        .contains(crate::i18n::t("secret.read_only").as_str())),
                    "Open With blocked by read-only gate: {:?}",
                    rt.state
                        .shell
                        .overlays
                        .toasts
                        .iter()
                        .map(|t| t.message.as_str())
                        .collect::<Vec<_>>()
                );
                assert!(
                    rt.state.open_with_job.is_some(),
                    "Open With chooser load must start for secret files"
                );
            }
        });
    }

    #[test]
    fn secondary_click_on_a_list_folder_row_offers_favorite_and_icon() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            let (mut state, pane, root) = state_with_files();
            let mut folder = entry(2, root.join("sub"));
            folder.kind = cajonera_core::EntryKind::Dir;
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .change_directory(root.clone(), vec![entry(0, root.join("a.txt")), folder]);
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .select_only(&root.join("a.txt"));
            let mut state = state;
            let cfg_dir = root.join(".cfg");
            std::fs::create_dir_all(&cfg_dir).unwrap();
            state.config = Some(cajonera_core::config::ConfigFile::load(
                cfg_dir.join("config.toml"),
            ));
            sidebar_sections::ensure_defaults_and_rebuild(&mut state);
            state.files.get_mut(&pane).unwrap().set_mode(ViewMode::List);
            let mut rt = runtime_with(state);
            let row = format!("list/{}", root.join("sub").display());
            secondary_click(&mut rt, &row);
            assert_eq!(rt.state.selection_in_order(), [root.join("sub")]);
            let menu = rt
                .state
                .shell
                .overlays
                .menu
                .as_ref()
                .expect("secondary click on a folder row opens the menu");
            assert!(
                menu_keys(menu).iter().any(|k| k.contains("favorites")),
                "folder offers default Favorites section: {:?}",
                menu_keys(menu)
            );
            assert!(
                menu_item(menu, "customize-folder").enabled,
                "folder offers Customize folder"
            );
            assert!(
                menu_item(menu, "change-icon").enabled,
                "folder offers Change icon"
            );
            let customize_pos = menu_keys(menu)
                .iter()
                .position(|k| *k == "customize-folder")
                .unwrap();
            let change_icon_pos = menu_keys(menu)
                .iter()
                .position(|k| *k == "change-icon")
                .unwrap();
            assert!(
                customize_pos < change_icon_pos,
                "Customize folder appears before Change icon"
            );
            let (x, y) = rt.find("menu/open").unwrap();
            rt.wheel(x, y, -900.0);
            let _ = rt.frame(0.5);
            rt.click("menu/customize-folder");
            let _ = rt.frame(0.016);
            assert!(rt.state.shell.overlays.menu.is_none());
            assert!(rt.state.shell.overlays.properties.is_some());
            assert_eq!(
                rt.state
                    .shell
                    .overlays
                    .properties
                    .as_ref()
                    .unwrap()
                    .paths
                    .as_ref(),
                &[root.join("sub")]
            );
            assert!(
                rt.find("properties/style").is_some(),
                "folder appearance tab is visible immediately"
            );
        });
    }

    #[test]
    fn throw_uses_the_clicked_icon_in_each_file_view() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for (mode, prefix) in [
                (ViewMode::Grid, "grid"),
                (ViewMode::Details, "details"),
                (ViewMode::List, "list"),
                (ViewMode::Photos, "photo"),
            ] {
                let (mut state, pane, root) = state_with_files();
                let path = root.join(match mode {
                    ViewMode::Photos => "b.png",
                    _ => "b.txt",
                });
                let files = state.files.get_mut(&pane).unwrap();
                files.set_mode(mode);
                if mode == ViewMode::Photos {
                    files.set_entries(vec![entry(0, path.clone())]);
                }
                let mut rt = runtime_with(state);
                // The photo wall lays out again once its viewport is measured.
                for t in [0.002, 0.004, 0.006] {
                    rt.update(|_, tx| tx.instant());
                    let _ = rt.frame(t);
                }
                secondary_click(&mut rt, &format!("{prefix}/{}", path.display()));
                assert_eq!(rt.state.throw.source.as_ref(), Some(&path));
                let key = files::throw_icon_key(&path);
                let [left, top, w, h] = rt.presented(&key).expect("mounted source icon").0;
                let (x, y) = (left + w / 2., top + h / 2.);
                rt.update(move |_, tx| {
                    tx.read_layout(key, move |s: &mut AppState, rect, tx| {
                        let [left, top, w, h] = rect.expect("icon rect");
                        assert!((x - left - w / 2.).abs() < 1. && (y - top - h / 2.).abs() < 1.);
                        s.shell.overlays.menu = None;
                        s.throw.pending = Some(crate::throw::PendingThrow {
                            sources: vec![path],
                            directory: root,
                        });
                        s.throw.fold = 0.5;
                        tx.instant();
                    });
                });
                let _ = rt.frame(0.2);
                assert_eq!(rt.state.throw.fold, 0.5);
                assert!(rt.find("throw/folds").is_some(), "{prefix}");
                rt.update(|s, tx| {
                    s.throw.fold = 0.93;
                    tx.instant();
                });
                let _ = rt.frame(0.25);
                let (bx, by) = rt.find("throw/ball").expect("ball forms in the row");
                assert!(
                    (bx - x).abs() < 1. && (by - y).abs() < 1.,
                    "{prefix}: ({x},{y}) -> ({bx},{by})"
                );
                rt.update(|s, _| s.finish_throw(crate::throw::ThrowOutcome::Cancelled));
                let _ = rt.frame(0.3);
                assert!(rt.state.throw.pending.is_none());
            }
        });
    }

    #[test]
    fn secondary_click_opens_the_menu_in_grid_and_details_too() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for mode in [ViewMode::Grid, ViewMode::Details] {
                let (mut state, pane, root) = state_with_files();
                state.files.get_mut(&pane).unwrap().set_mode(mode);
                let mut rt = runtime_with(state);
                let prefix = match mode {
                    ViewMode::Grid => "grid",
                    _ => "details",
                };
                let row = format!("{prefix}/{}", root.join("b.txt").display());
                secondary_click(&mut rt, &row);
                assert_eq!(rt.state.selection_in_order(), [root.join("b.txt")]);
                assert!(
                    rt.state.shell.overlays.menu.is_some(),
                    "secondary click opens the menu in {prefix} view"
                );
            }
        });
    }
    #[test]
    fn multi_selection_keeps_open_and_rename_enabled() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .files_mut()
                .selection
                .set_paths([root.join("a.txt"), root.join("b.txt")], false);
            let menu = super::keys::context_menu_model(&state);
            assert!(menu_item(&menu, "open").enabled);
            assert!(menu_item(&menu, "rename").enabled);
            assert!(!menu_item(&menu, "open-with").enabled);
            assert!(menu_item(&menu, "copy").enabled);
            assert!(menu_item(&menu, "trash").enabled);
            assert!(menu_item(&menu, "throw-trash").enabled);
        });
    }

    // ---- in-app drag, spring-loaded cascade and favorite drops -----------------

    /// F2 on several files, from the keyboard only: preview, conflict, apply and undo entry.
    #[test]
    fn several_files_are_renamed_from_the_batch_dialog() {
        on_big_stack(|| {
            let tree = TempTree::new("batch-rename");
            let names = ["a.txt", "b.txt"];
            let paths = names.map(|name| tree.path().join(name));
            for path in &paths {
                std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
            }
            // The listing does not show this one.
            std::fs::write(tree.path().join(".taken_2.txt"), "").unwrap();
            let entries = vec![entry(0, paths[0].clone()), entry(1, paths[1].clone())];
            let mut state = drag_state(tree.path(), entries);
            let pane = state.active_pane_id().unwrap();
            let files = state.files.get_mut(&pane).unwrap().files_mut();
            files.selection.set_paths(paths.clone(), false);
            let mut rt = runtime_with(state);
            rt.update(|s, tx| super::keys::focus_file_view(s, tx));
            let _ = rt.frame(0.0);

            press(&mut rt, Key::Function(2), rune::Mods::NONE);
            let _ = rt.frame(0.0);
            assert!(rt.state.shell.overlays.name_dialog.is_none());
            wait_for("the folder names", Duration::from_secs(10), || {
                rt.update(|s, _| {
                    super::batch_rename::poll(s);
                });
                rt.state.batch_rename_names.is_none()
            });
            // The field is focused with its text selected, so typing replaces it.
            let preview = |rt: &Runtime<AppState>| {
                let dialog = rt.state.shell.overlays.batch_rename.as_ref();
                dialog.expect("the dialog is open").preview()
            };
            press(
                &mut rt,
                Key::Text(".taken_{n}.{ext}".into()),
                rune::Mods::NONE,
            );
            assert_eq!(preview(&rt).items[0].new_name, ".taken_1.txt");
            assert_eq!(preview(&rt).error_count(), 1, "a hidden file has that name");
            press(&mut rt, Key::Enter, rune::Mods::NONE);
            assert!(rt.state.ops.is_empty(), "nothing runs with a conflict");

            press(&mut rt, Key::Text("x".into()), rune::Mods::NONE);
            assert!(preview(&rt).can_apply());
            press(&mut rt, Key::Enter, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.batch_rename.is_none());
            let renamed = [".taken_1.txtx", ".taken_2.txtx"].map(|name| tree.path().join(name));
            wait_for("the renames", Duration::from_secs(10), || {
                renamed.iter().all(|path| path.exists())
            });
            assert_eq!(std::fs::read(&renamed[1]).unwrap(), b"b.txt");
            assert!(paths.iter().all(|path| !path.exists()));
        });
    }

    #[test]
    fn escape_closes_the_batch_dialog_and_renames_nothing() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let files = state.files.get_mut(&pane).unwrap().files_mut();
            let both = [root.join("a.txt"), root.join("b.txt")];
            files.selection.set_paths(both.clone(), false);
            let mut rt = runtime_with(state);
            rt.update(super::batch_rename::open);
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text("x{orig}".into()), rune::Mods::NONE);
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.shell.overlays.batch_rename.is_none());
            assert!(rt.state.ops.is_empty());
            assert_eq!(rt.state.selection_in_order(), both);
        });
    }

    struct TestWake;

    impl cajonera_core::Wake for TestWake {
        fn wake(&self) {}
    }

    /// Self-cleaning temp directory for the drag tests.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(tag: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "cajonera-{tag}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp root");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dir_entry(id: u32, path: PathBuf) -> cajonera_core::FileEntry {
        cajonera_core::FileEntry {
            readonly: false,
            kind: cajonera_core::EntryKind::Dir,
            size: None,
            ..entry(id, path)
        }
    }

    fn drag_state(root: &Path, entries: Vec<cajonera_core::FileEntry>) -> AppState {
        use cajonera_core::ViewMode;
        use cajonera_core::session::Workspace;
        let mut workspace = Workspace::new();
        workspace.open_tab(root, ViewMode::Details);
        let pane = workspace.active_pane().expect("a pane").id;
        let mut state = AppState {
            workspace,
            core: Some(
                cajonera_core::CoreHandle::start(
                    cajonera_core::Config::default(),
                    std::sync::Arc::new(TestWake),
                )
                .expect("core starts"),
            ),
            ..AppState::default()
        };
        state.sync_shell();
        let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(root.to_path_buf(), entries);
        state.files.insert(pane, files);
        if let Some(pane_state) = state.pane_mut(pane) {
            pane_state.dir.state = cajonera_core::ListingState::Complete;
        }
        state.refresh_pane_content(pane);
        state
    }

    fn wait_for(label: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
        let until = std::time::Instant::now() + timeout;
        while !done() {
            assert!(std::time::Instant::now() < until, "timed out: {label}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Advances a pending spring deadline and opens its panel.
    fn open_pending_spring(rt: &mut Runtime<AppState>) {
        rt.update(|s, tx| {
            if let Some(pending) = s.drag.pending.as_mut() {
                pending.deadline = std::time::Instant::now() - Duration::from_millis(1);
            }
            crate::files_drag::poll(s, tx);
        });
        let _ = rt.frame(0.016);
    }

    /// Polls cascade worker replies until `level` has its listing, giving the UI a frame.
    fn wait_cascade_ready(rt: &mut Runtime<AppState>, level: usize) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            rt.update(|s, tx| {
                crate::files_drag::poll(s, tx);
            });
            let _ = rt.frame(0.016);
            let ready = matches!(
                rt.state.drag.levels.get(level).map(|c| &c.entries),
                Some(crate::files_drag::CascadeEntries::Ready(_))
            );
            if ready {
                return;
            }
            assert!(
                std::time::Instant::now() < until,
                "cascade level {level} never finished listing"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn assert_first_panel_clear(rt: &Runtime<AppState>) {
        let anchor = &rt.state.drag.levels[0].anchor;
        let [x, y, width, height] = rt.state.drag.anchor_rects[anchor];
        let panel = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("cascade/0/panel"))
            .expect("mounted first panel");
        if anchor.starts_with("details/anchor/") || anchor.starts_with("list/anchor/") {
            // Downward first panel: aligned with the name, below its row.
            assert!((panel.target[0] - x).abs() <= 1.0);
            assert!((panel.target[1] - y - height - 8.0).abs() <= 1.0);
        } else {
            assert!((panel.target[0] - x - width - 8.0).abs() <= 1.0);
        }
    }

    /// Center of the mounted element for `key`. Rows inside virtual lists and anchored
    /// panels can carry the bare path or a scoped key path, so scan mounted elements first.
    fn element_center(rt: &Runtime<AppState>, key: &str) -> Option<(f32, f32)> {
        let bare = key.split_once('/').map(|(_, rest)| rest).unwrap_or(key);
        let bare = crate::views::files::row_key(Path::new(bare));
        let handle = key.starts_with("handle/");
        if let Some(el) = rt.elements().into_iter().find(|el| {
            if handle {
                return el.key.as_deref() == Some(key);
            }
            el.key.as_deref() == Some(key)
                || el.key.as_deref() == Some(&*bare)
                || el.path.ends_with(key)
        }) {
            let [x, y, w, h] = el.target;
            return Some((x + w * 0.5, y + h * 0.5));
        }
        rt.find(key)
    }

    fn hover_row(rt: &mut Runtime<AppState>, key: &str) -> (f32, f32) {
        let (x, y) = element_center(rt, key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_move(x, y);
        let _ = rt.frame(0.016);
        (x, y)
    }

    /// Rests the pointer on a Layouts button until its hover popover opens.
    fn hover_layouts_button(rt: &mut Runtime<AppState>, key: &str) {
        hover_row(rt, key);
        for _ in 0..20 {
            let _ = rt.frame(0.016);
        }
        assert!(
            rt.state.layouts_hover.visible(),
            "layouts hover armed on {key}"
        );
        assert!(
            rt.find("layouts-popover").is_some(),
            "layouts popover open from {key}"
        );
    }

    fn start_drag_from(rt: &mut Runtime<AppState>, key: &str) {
        let (x, y) = element_center(rt, key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y);
        let _ = rt.frame(0.016);
        assert!(rt.is_app_dragging(), "drag starts after the threshold");
    }

    #[test]
    fn dragging_a_file_through_three_spring_loaded_folders_moves_it_there() {
        on_big_stack(|| {
            let tree = TempTree::new("cascade-drop");
            let root = tree.path();
            let clients = root.join("Clients");
            let year = clients.join("2025");
            let invoices = year.join("Invoices");
            std::fs::create_dir_all(&invoices).unwrap();
            std::fs::write(invoices.join("a.txt"), b"a").unwrap();
            std::fs::write(invoices.join("b.txt"), b"b").unwrap();
            let source = root.join("Invoice December.pdf");
            std::fs::write(&source, b"invoice").unwrap();

            let state = drag_state(
                root,
                vec![dir_entry(0, clients.clone()), entry(1, source.clone())],
            );
            let mut rt = runtime_with(state);
            let source_key = format!("handle/{}", source.display());
            start_drag_from(&mut rt, &source_key);

            // Hover Clients: the row is the target and arms a level-0 spring.
            let clients_key = format!("details/{}", clients.display());
            hover_row(&mut rt, &clients_key);
            assert_eq!(rt.state.drag.target.as_deref(), Some(clients.as_path()));
            {
                let pending = rt.state.drag.pending.as_ref().expect("pending spring");
                assert_eq!(pending.dir, clients);
                assert_eq!(pending.level, 0);
            }
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 0);
            assert_first_panel_clear(&rt);
            assert!(
                rt.find("cascade/0/panel").is_some(),
                "the first panel renders anchored to the folder row"
            );
            let anchor_key = format!("details/anchor/{}", clients.display());
            assert!(
                rt.find(&anchor_key).is_some(),
                "the panel anchor is mounted on the folder name"
            );

            // Hover 2025 inside the first panel: arms a level-1 spring.
            let year_key = format!("cascade/0/row/{}", year.display());
            hover_row(&mut rt, &year_key);
            {
                let pending = rt.state.drag.pending.as_ref().expect("pending spring");
                assert_eq!(pending.dir, year);
                assert_eq!(pending.level, 1);
            }
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 1);
            assert!(rt.find("cascade/1/panel").is_some());

            // Hover Invoices inside the second panel: arms a level-2 spring.
            let invoices_key = format!("cascade/1/row/{}", invoices.display());
            hover_row(&mut rt, &invoices_key);
            {
                let pending = rt.state.drag.pending.as_ref().expect("pending spring");
                assert_eq!(pending.dir, invoices);
                assert_eq!(pending.level, 2);
            }
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 2);
            assert!(rt.find("cascade/2/panel").is_some());
            assert_eq!(
                rt.state.drag.target.as_deref(),
                Some(invoices.as_path()),
                "opening the third panel marks Invoices as the target"
            );

            // Hover between the two files already in Invoices: an insertion
            // gap opens there (pushing the second file down) and releasing
            // over the listing moves the dragged file into that directory.
            let a_key = format!("cascade/2/row/{}", invoices.join("a.txt").display());
            let (ax, ay) = element_center(&rt, &a_key).expect("first listing row");
            rt.pointer_move(ax, ay + crate::files_drag::ROW_H * 0.5 + 1.0);
            let _ = rt.frame(0.016);
            assert_eq!(
                rt.state
                    .drag
                    .insert
                    .as_ref()
                    .map(|insert| (insert.level, insert.index)),
                Some((2, 1)),
                "the gap sits between the two existing files"
            );
            assert!(
                rt.find("cascade/2/insert").is_some(),
                "the insertion gap row is mounted in the listing"
            );
            let (x, y) = (ax, ay + crate::files_drag::ROW_H * 0.5 + 1.0);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(!rt.is_app_dragging());
            assert!(
                !rt.state.drag.is_active(),
                "drop ends the drag and clears every cascade panel"
            );
            let destination = invoices.join("Invoice December.pdf");
            wait_for(
                "the move lands in the nested folder",
                Duration::from_secs(10),
                || destination.is_file() && !source.exists(),
            );
            assert_eq!(std::fs::read(&destination).unwrap(), b"invoice");
        });
    }

    #[test]
    fn a_second_drag_still_opens_the_cascade_beside_the_folder() {
        on_big_stack(|| {
            let tree = TempTree::new("icons-second-drag");
            let root = tree.path();
            let clients = root.join("Clients");
            std::fs::create_dir_all(clients.join("2025")).unwrap();
            let source = root.join("Invoice December.pdf");
            std::fs::write(&source, b"invoice").unwrap();

            let mut state = drag_state(
                root,
                vec![dir_entry(0, clients.clone()), entry(1, source.clone())],
            );
            let pane = state.active_pane_id().expect("active pane");
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(cajonera_core::ViewMode::Grid);
            let mut rt = runtime_with(state);

            // The folder tile never moves between drags, so it reports its
            // rect only once: the second drag must still find it.
            for drag in 1..=2 {
                start_drag_from(&mut rt, &format!("grid/{}", source.display()));
                hover_row(&mut rt, &format!("grid/{}", clients.display()));
                open_pending_spring(&mut rt);
                wait_cascade_ready(&mut rt, 0);
                assert!(
                    rt.find("cascade/0/panel").is_some(),
                    "drag {drag} shows the panel"
                );
                assert_first_panel_clear(&rt);
                rt.pointer_up(2.0, 2.0);
                for _ in 0..30 {
                    let _ = rt.frame(0.1);
                }
                assert!(!rt.state.drag.is_active());
            }
        });
    }

    #[test]
    fn dragging_in_icons_view_cascades_and_drops_into_the_last_listing() {
        on_big_stack(|| {
            let tree = TempTree::new("icons-cascade-drop");
            let root = tree.path();
            let clients = root.join("Clients");
            let year = clients.join("2025");
            let invoices = year.join("Invoices");
            std::fs::create_dir_all(&invoices).unwrap();
            std::fs::write(invoices.join("a.txt"), b"a").unwrap();
            let source = root.join("Invoice December.pdf");
            std::fs::write(&source, b"invoice").unwrap();

            let mut state = drag_state(
                root,
                vec![dir_entry(0, clients.clone()), entry(1, source.clone())],
            );
            let pane = state.active_pane_id().expect("active pane");
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(cajonera_core::ViewMode::Grid);
            let mut rt = runtime_with(state);
            start_drag_from(&mut rt, &format!("grid/{}", source.display()));

            hover_row(&mut rt, &format!("grid/{}", clients.display()));
            assert_eq!(rt.state.drag.target.as_deref(), Some(clients.as_path()));
            {
                let pending = rt.state.drag.pending.as_ref().expect("pending spring");
                assert_eq!(pending.dir, clients);
                assert_eq!(pending.level, 0);
            }
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 0);
            assert_first_panel_clear(&rt);
            assert!(rt.find("cascade/0/panel").is_some());

            hover_row(&mut rt, &format!("cascade/0/row/{}", year.display()));
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 1);
            assert!(rt.find("cascade/1/panel").is_some());

            // Settle entrances, then release over the Invoices listing: the
            // drop must land inside Invoices, guided by its open listing.
            for _ in 0..25 {
                let _ = rt.frame(0.016);
            }
            let (x, y) = element_center(&rt, "cascade/1/body").expect("invoices listing");
            rt.pointer_move(x, y);
            let _ = rt.frame(0.016);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(!rt.is_app_dragging());
            assert!(!rt.state.drag.is_active());
            let destination = invoices.join("Invoice December.pdf");
            wait_for(
                "the icons-view drop lands in Invoices",
                Duration::from_secs(10),
                || destination.is_file() && !source.exists(),
            );
            assert_eq!(std::fs::read(&destination).unwrap(), b"invoice");
        });
    }

    #[test]
    fn dropping_into_a_folder_of_only_folders_uses_its_panel_listing() {
        on_big_stack(|| {
            // `2025` holds no files, only the `Invoices` folder. Dropping on
            // the panel background below that sole row must land the file in
            // `2025` itself, with the insertion gap after the folder row.
            let tree = TempTree::new("folders-only-drop");
            let root = tree.path();
            let clients = root.join("Clients");
            let year = clients.join("2025");
            let invoices = year.join("Invoices");
            std::fs::create_dir_all(&invoices).unwrap();
            let source = root.join("Invoice December.pdf");
            std::fs::write(&source, b"invoice").unwrap();

            let state = drag_state(
                root,
                vec![dir_entry(0, clients.clone()), entry(1, source.clone())],
            );
            let mut rt = runtime_with(state);
            start_drag_from(&mut rt, &format!("handle/{}", source.display()));

            hover_row(&mut rt, &format!("details/{}", clients.display()));
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 0);

            hover_row(&mut rt, &format!("cascade/0/row/{}", year.display()));
            open_pending_spring(&mut rt);
            wait_cascade_ready(&mut rt, 1);
            assert!(rt.find("cascade/1/panel").is_some());
            // Let the panel's entrance settle: hit-testing follows the
            // presented (still travelling) rect while it enters.
            for _ in 0..25 {
                let _ = rt.frame(0.016);
            }

            // Just below the sole Invoices row: panel background, not the row.
            let row_key = format!("cascade/1/row/{}", invoices.display());
            let (ax, ay) = element_center(&rt, &row_key).expect("sole folder row");
            let (x, y) = (ax, ay + crate::files_drag::ROW_H * 0.5 + 1.0);
            rt.pointer_move(x, y);
            let _ = rt.frame(0.016);
            assert_eq!(
                rt.state
                    .drag
                    .insert
                    .as_ref()
                    .map(|insert| (insert.level, insert.index)),
                Some((1, 1)),
                "the gap sits after the only folder row"
            );
            assert!(rt.find("cascade/1/insert").is_some());
            assert_eq!(
                rt.state.drag.target.as_deref(),
                Some(year.as_path()),
                "the folders-only panel itself is the drop target"
            );
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(!rt.is_app_dragging());
            assert!(!rt.state.drag.is_active());
            let destination = year.join("Invoice December.pdf");
            wait_for(
                "the move lands in the intermediate folder",
                Duration::from_secs(10),
                || destination.is_file() && !source.exists(),
            );
            assert_eq!(std::fs::read(&destination).unwrap(), b"invoice");
        });
    }

    #[test]
    fn dragging_a_file_onto_a_tag_highlights_then_assigns_without_moving() {
        on_big_stack(|| {
            let tree = TempTree::new("tag-drop");
            let root = tree.path();
            let source = root.join("a.txt");
            std::fs::write(&source, b"hello").unwrap();
            let mut state = drag_state(root, vec![entry(0, source.clone())]);
            state.shell.sidebar = discover_sidebar();
            state.shell.sidebar.sections.clear();
            state.tags.library = cajonera_core::tags::TagLibrary::with_defaults();
            tags::rebuild_sections(&mut state);
            let mut rt = runtime_with(state);
            start_drag_from(&mut rt, &format!("handle/{}", source.display()));
            let (x, y) = hover_row(&mut rt, "sidebar/row/tags:red");
            assert_eq!(
                rt.state.shell.sidebar.drop_hover_tag.as_deref(),
                Some("tags:red")
            );
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(rt.state.shell.sidebar.drop_hover_tag.is_none());
            assert!(rt.state.tags.library.has_tag(&source, "red"));
            assert_eq!(std::fs::read(&source).unwrap(), b"hello");
        });
    }

    /// On Wayland the files offered to other apps are read once the drag has started, when
    /// the listing already hides them.
    #[test]
    fn a_started_drag_still_carries_every_selected_file() {
        on_big_stack(|| {
            let tree = TempTree::new("drag-out-selection");
            let paths = ["a.txt", "b.txt"].map(|name| tree.path().join(name));
            for path in &paths {
                std::fs::write(path, b"hello").unwrap();
            }
            let entries = vec![entry(0, paths[0].clone()), entry(1, paths[1].clone())];
            let mut rt = runtime_with(drag_state(tree.path(), entries));
            rt.update(|s, _| {
                let selection = &mut s.files_pane_mut().files_mut().selection;
                selection.set_paths(paths.iter().cloned(), false);
            });
            let _ = rt.frame(0.016);
            start_drag_from(&mut rt, &format!("handle/{}", paths[0].display()));
            let _ = rt.frame(0.016);

            let files = rt.state.files_pane().unwrap();
            assert!(files.entries().is_empty(), "the rows are lifted out");
            let payload = crate::views::files::FilesHost::file_drag_payload;
            assert_eq!(payload(&rt.state, &paths[0]).unwrap().sources, paths);
        });
    }

    #[test]
    fn dragging_a_file_onto_a_favorite_moves_it_into_that_folder() {
        on_big_stack(|| {
            let tree = TempTree::new("favorite-drop");
            let root = tree.path();
            let favorite = root.join("Pinned");
            std::fs::create_dir_all(&favorite).unwrap();
            let source = root.join("a.txt");
            std::fs::write(&source, b"hello").unwrap();

            let mut state = drag_state(root, vec![entry(0, source.clone())]);
            state.shell.sidebar = discover_sidebar();
            state.shell.sidebar.sections[0].rows =
                sidebar_sections::folder_rows(std::slice::from_ref(&favorite));
            let mut rt = runtime_with(state);
            let source_key = format!("handle/{}", source.display());
            start_drag_from(&mut rt, &source_key);

            let favorite_key = format!("sidebar/row/custom:favorites/{}", favorite.display());
            let (x, y) = hover_row(&mut rt, &favorite_key);
            assert_eq!(rt.state.drag.target.as_deref(), Some(favorite.as_path()));
            assert!(
                rt.state.drag.pending.is_none(),
                "favorites accept the drop without a cascade spring"
            );
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(!rt.is_app_dragging());
            assert!(!rt.state.drag.is_active());
            let destination = favorite.join("a.txt");
            wait_for(
                "the drop moves into the favorite",
                Duration::from_secs(10),
                || destination.is_file() && !source.exists(),
            );
            assert_eq!(std::fs::read(&destination).unwrap(), b"hello");
        });
    }

    #[test]
    fn typing_after_a_click_in_the_sidebar_selects_in_the_opened_folder() {
        on_big_stack(|| {
            let tree = TempTree::new("sidebar-type-ahead");
            let root = tree.path();
            let favorite = root.join("Pinned");
            std::fs::create_dir_all(&favorite).unwrap();
            for name in ["agua.txt", "boca.txt"] {
                std::fs::write(favorite.join(name), b"x").unwrap();
            }
            let row = format!("sidebar/row/custom:favorites/{}", favorite.display());
            let start = || {
                let mut state = drag_state(root, vec![entry(0, favorite.clone())]);
                state.shell.sidebar = discover_sidebar();
                state.shell.sidebar.sections[0].rows =
                    sidebar_sections::folder_rows(std::slice::from_ref(&favorite));
                runtime_with(state)
            };
            let loaded = |rt: &Runtime<AppState>| {
                location(rt) == favorite
                    && rt
                        .state
                        .files_pane()
                        .is_some_and(|f| f.entries().len() == 2)
            };

            let mut rt = start();
            click_with(&mut rt, &row, rune::Mods::NONE);
            columns_until(&mut rt, "the clicked folder", loaded);
            press(&mut rt, Key::Text("b".into()), rune::Mods::NONE);
            assert_eq!(rt.state.selection_in_order(), [favorite.join("boca.txt")]);

            // With the keyboard, the sidebar keeps the focus.
            let mut rt = start();
            rt.update(|_, tx| tx.focus(row.clone(), true));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Text(" ".into()), rune::Mods::NONE);
            columns_until(&mut rt, "the folder opened with the keyboard", loaded);
            assert_eq!(rt.presented_focus_key(), Some(row.as_str()));
        });
    }

    fn middle_click(rt: &mut Runtime<AppState>, key: &str) {
        let (x, y) = element_center(rt, key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_move(x, y);
        rt.button_down(x, y, rune::PointerButton::Middle);
        rt.button_up(x, y, rune::PointerButton::Middle);
        let _ = rt.frame(1.0);
    }

    /// The key of the path-bar segment of `folder` in the active panel.
    fn crumb_key(rt: &Runtime<AppState>, folder: &Path) -> String {
        let suffix = format!("/{}", folder.display());
        rt.elements()
            .into_iter()
            .filter_map(|el| el.key)
            .find(|key| {
                key.strip_prefix("crumb/")
                    .and_then(|key| key.split_once('/'))
                    .is_some_and(|(_, path)| suffix[1..] == *path)
            })
            .unwrap_or_else(|| panic!("no segment for {}", folder.display()))
    }

    fn tab_folders(rt: &Runtime<AppState>) -> Vec<PathBuf> {
        let tabs = rt.state.workspace.tabs().iter();
        tabs.filter_map(|tab| tab.pane.nav.current.folder().map(Path::to_path_buf))
            .collect()
    }

    #[test]
    fn middle_click_in_the_path_opens_a_tab_and_keeps_the_current_one() {
        on_big_stack(|| {
            let tree = TempTree::new("crumb-middle");
            let parent = tree.path().join("parent");
            let here = parent.join("here");
            std::fs::create_dir_all(&here).unwrap();
            let mut rt = runtime_with(drag_state(&here, Vec::new()));
            // Another tab after this one: the new one goes last, like the others.
            let first = rt.state.workspace.active_tab().unwrap().id;
            rt.state.new_tab();
            rt.state.select_tab(first.0.to_string());
            let _ = rt.frame(0.0);

            let key = crumb_key(&rt, &parent);
            middle_click(&mut rt, &key);
            assert_eq!(rt.state.workspace.tab_count(), 3);
            assert_eq!(rt.state.workspace.active_index(), 2, "last and active");
            assert_eq!(location(&rt), parent);
            assert_eq!(tab_folders(&rt), [here.clone(), parent.clone()]);
            let old = rt.state.workspace.tabs()[0].pane.id;
            assert!(
                !rt.state
                    .histories
                    .get(&old)
                    .is_some_and(cajonera_core::nav::History::can_back),
                "the first tab went nowhere"
            );

            // The keys go to the listing, as after a click.
            columns_until(&mut rt, "the parent is listed", |rt| {
                rt.state
                    .files_pane()
                    .is_some_and(|f| f.entries().len() == 1)
            });
            press(&mut rt, Key::Text("h".into()), rune::Mods::NONE);
            assert_eq!(rt.state.selection_in_order(), [here]);

            // The segment of the folder on screen opens it again.
            let key = crumb_key(&rt, &parent);
            middle_click(&mut rt, &key);
            assert_eq!(rt.state.workspace.tab_count(), 4);
            assert_eq!(location(&rt), parent);
        });
    }

    #[test]
    fn middle_click_in_the_hidden_segments_opens_a_tab_and_closes_the_menu() {
        on_big_stack(|| {
            let tree = TempTree::new("crumb-middle-hidden");
            let deep = tree.path().join("one").join("two").join("three");
            std::fs::create_dir_all(&deep).unwrap();
            let mut rt = runtime_with(drag_state(&deep, Vec::new()));
            click_with(&mut rt, "crumb/overflow", rune::Mods::NONE);
            let (hidden, folder) = {
                let path = &rt.state.shell.active_toolbar().unwrap().path;
                let (_, hidden, _) = path.visible_parts(false);
                (hidden.len(), PathBuf::from(&hidden.last().unwrap().path))
            };
            assert_eq!(folder, tree.path().join("one"));

            middle_click(&mut rt, &format!("crumb/overflow/{}", hidden - 1));
            assert_eq!(tab_folders(&rt), [deep.clone(), folder]);
            assert_eq!(rt.state.workspace.active_index(), 1);
            rt.state
                .select_tab(rt.state.workspace.tabs()[0].id.0.to_string());
            let _ = rt.frame(1.0);
            assert_eq!(location(&rt), deep);
            assert!(!has_key(&rt, "crumb/overflow-menu"));
        });
    }

    #[test]
    fn middle_click_in_the_path_stays_in_its_panel() {
        on_big_stack(|| {
            let tree = TempTree::new("crumb-middle-split");
            let here = tree.path().join("here");
            std::fs::create_dir_all(&here).unwrap();
            let mut state = drag_state(&here, Vec::new());
            let left = state.workspace.active_group_id().unwrap();
            let left_pane = state.active_pane_id().unwrap();
            assert!(state.split_pane(cajonera_core::SplitAxis::Horizontal));
            let right = state.workspace.active_group_id().unwrap();
            state.navigate_to(tree.path().to_path_buf());
            let mut rt = runtime_with(state);
            let _ = rt.frame(1.0);

            // The left panel is not the active one until the press.
            let bounds = rt.presented(&format!("pane/{}", left_pane.0)).unwrap().0;
            let key = crumb_key(&rt, &here);
            let (x, _) = rt.find(&key).unwrap();
            assert!(
                x < bounds[0] + bounds[2],
                "the segment is in the left panel"
            );
            middle_click(&mut rt, &key);
            let tabs =
                |rt: &Runtime<AppState>, group| rt.state.workspace.group(group).unwrap().tabs.len();
            assert_eq!((tabs(&rt, left), tabs(&rt, right)), (2, 1));
            assert_eq!(rt.state.workspace.active_group_id(), Some(left));
            assert_eq!(location(&rt), here);

            // Each panel has its own menu of hidden segments.
            let right_pane = rt.state.workspace.group(right).unwrap().tabs[0].pane.id;
            let button = format!("pane/{}/crumb/overflow", right_pane.0);
            click_with(&mut rt, &button, rune::Mods::NONE);
            middle_click(&mut rt, "crumb/overflow/0");
            assert_eq!((tabs(&rt, left), tabs(&rt, right)), (2, 2));
            assert_eq!(rt.state.workspace.active_group_id(), Some(right));
        });
    }

    #[test]
    fn middle_click_on_a_folder_in_the_listing_opens_a_tab_and_ignores_files() {
        on_big_stack(|| {
            let tree = TempTree::new("listing-middle");
            let folder = tree.path().join("alpha");
            let file = tree.path().join("notes.txt");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(&file, b"hello").unwrap();

            for mode in [
                cajonera_core::ViewMode::Details,
                cajonera_core::ViewMode::List,
                cajonera_core::ViewMode::Grid,
            ] {
                let mut state = drag_state(
                    tree.path(),
                    vec![dir_entry(0, folder.clone()), entry(1, file.clone())],
                );
                let pane = state.active_pane_id().expect("active pane");
                state.files.get_mut(&pane).unwrap().set_mode(mode);
                let mut rt = runtime_with(state);
                let _ = rt.frame(1.0);
                let first = rt.state.workspace.tabs()[0].id;
                let (file_key, folder_key) = if mode == cajonera_core::ViewMode::Grid {
                    (
                        format!("grid/{}", file.display()),
                        format!("grid/{}", folder.display()),
                    )
                } else {
                    (
                        format!("handle/{}", file.display()),
                        format!("handle/{}", folder.display()),
                    )
                };

                // Middle-clicking a regular file does not open a tab.
                middle_click(&mut rt, &file_key);
                assert_eq!(rt.state.workspace.tab_count(), 1, "{mode:?} file");

                // Middle-clicking a folder opens it in a new tab and keeps the source tab.
                middle_click(&mut rt, &folder_key);
                assert_eq!(rt.state.workspace.tab_count(), 2, "{mode:?} folder");
                assert_eq!(location(&rt), folder, "{mode:?}");
                rt.state.select_tab(first.0.to_string());
                let _ = rt.frame(1.0);
                assert_eq!(location(&rt), tree.path(), "{mode:?} source tab");
            }
        });
    }

    #[test]
    fn middle_click_on_a_sidebar_place_opens_a_tab_and_keeps_the_current_one() {
        on_big_stack(|| {
            let tree = TempTree::new("sidebar-middle");
            let here = tree.path().join("here");
            let pinned = tree.path().join("pinned");
            std::fs::create_dir_all(&here).unwrap();
            std::fs::create_dir_all(&pinned).unwrap();
            let mut state = drag_state(&here, Vec::new());
            state.shell.sidebar = discover_sidebar();
            state.shell.sidebar.sections[0].rows =
                sidebar_sections::folder_rows(std::slice::from_ref(&pinned));
            let mut rt = runtime_with(state);
            let _ = rt.frame(0.0);

            let row_key = format!("sidebar/row/custom:favorites/{}", pinned.display());
            assert!(rt.find(&row_key).is_some(), "missing sidebar row {row_key}");
            middle_click(&mut rt, &row_key);
            assert_eq!(rt.state.workspace.tab_count(), 2);
            assert_eq!(rt.state.workspace.active_index(), 1);
            assert_eq!(location(&rt), pinned);
            assert_eq!(tab_folders(&rt), [here.clone(), pinned]);
        });
    }

    #[test]
    fn device_bars_and_sizes_line_up_whatever_the_size_and_the_eject_button() {
        use sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};
        on_big_stack(|| {
            let tree = TempTree::new("sidebar-device-columns");
            let mut state = drag_state(tree.path(), Vec::new());
            let sizes = ["42.9 GiB", "763.8 MiB", "168 GiB", "1.4 TiB"];
            state.shell.sidebar = discover_sidebar();
            state.shell.sidebar.sections = vec![SidebarSectionView {
                id: "devices".into(),
                title: "Devices".into(),
                rows: sizes
                    .iter()
                    .map(|size| SidebarRowView {
                        id: (*size).into(),
                        label: "disk".into(),
                        glyph: SidebarGlyph::Drive,
                        detail: Some((*size).into()),
                        capacity_ratio: Some(0.5),
                        ejectable: *size == "1.4 TiB",
                        ..SidebarRowView::default()
                    })
                    .collect(),
                ..SidebarSectionView::default()
            }];
            let rt = runtime_with(state);
            let elements = rt.elements();
            let rect = |key: String| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                    .unwrap_or_else(|| panic!("{key} is mounted"))
                    .target
            };
            let columns = |size: &str| {
                let bar = rect(format!("sidebar/row/{size}/bar"));
                let detail = rect(format!("sidebar/row/{size}/detail"));
                (bar[0], bar[2], detail[0], detail[2])
            };
            let first = columns(sizes[0]);
            for size in sizes {
                assert_eq!(columns(size), first, "{size}");
            }
            let detail = rect("sidebar/row/1.4 TiB/detail".into());
            let eject = rect("sidebar/row/1.4 TiB/eject".into());
            assert!(
                detail[0] + detail[2] <= eject[0],
                "the size {detail:?} runs under the eject button {eject:?}"
            );
        });
    }

    #[test]
    fn multipane_presets_alt_shortcuts_and_saved_layouts_popover() {
        on_big_stack(|| {
            let tree = TempTree::new("multipane-ui");
            let root = tree.path().to_path_buf();
            let mut state = AppState {
                home: Some(root.clone()),
                config: Some(cajonera_core::config::ConfigFile::load(
                    root.join("config.toml"),
                )),
                ..AppState::default()
            };
            state
                .workspace
                .open_tab(&root, cajonera_core::ViewMode::Details);
            state.sync_shell();

            let mut rt = Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);

            // Hovering the Layouts button opens its popover; pick Quad grid (4 panes).
            hover_layouts_button(&mut rt, "toolbar/layouts");
            rt.click("layouts/preset/quad-grid");
            let _ = rt.frame(0.0);
            assert!(
                rt.find("layouts-popover").is_none(),
                "popover closes after preset"
            );
            assert!(
                !rt.state.layouts_hover.visible(),
                "hover state clears after preset"
            );
            assert_eq!(rt.state.visible_panes().len(), 4);
            // Let the closed popover finish its exit transition before hovering elsewhere.
            let _ = rt.frame(0.2);
            for id in rt.state.visible_panes() {
                assert!(
                    rt.find(&format!("pane/{}", id.0)).is_some(),
                    "pane {}",
                    id.0
                );
            }

            // Alt+1..4 focuses panes 1..4 in depth-first visual order.
            let leaves = rt.state.visible_panes();
            for (idx, digit) in ['1', '2', '3', '4'].into_iter().enumerate() {
                press(&mut rt, Key::Command(digit), rune::Mods::ALT);
                assert_eq!(rt.state.active_pane_id(), Some(leaves[idx]));
            }

            // Light theme renders all 4 panes and the Layouts popover cleanly.
            rt.state.theme_mode = theme::ThemeMode::Light;
            let _ = rt.frame(0.016);
            let active_id = rt.state.active_pane_id().unwrap().0;
            hover_layouts_button(&mut rt, &format!("pane/{active_id}/toolbar/layouts"));

            // Save the 4-pane layout, switch to single pane, then restore from saved layout.
            rt.update(|s, _| {
                assert!(s.save_current_layout("Quad Work"));
            });
            let _ = rt.frame(0.0);
            assert!(rt.find("layouts/saved/0").is_some());

            rt.click("layouts/preset/single");
            let _ = rt.frame(0.0);
            assert_eq!(rt.state.visible_panes().len(), 1);
            let _ = rt.frame(0.2);

            hover_layouts_button(&mut rt, "toolbar/layouts");
            rt.click("layouts/saved/0/new-tab");
            let _ = rt.frame(0.0);
            assert_eq!(rt.state.workspace.tab_count(), 2);
            assert_eq!(rt.state.visible_panes().len(), 4);
        });
    }

    #[test]
    fn layouts_button_click_applies_default_and_hover_opens_popover() {
        on_big_stack(|| {
            use cajonera_core::config::DefaultLayoutAction;
            use cajonera_core::session::LayoutPreset;
            let tree = TempTree::new("layouts-hover");
            let root = tree.path().to_path_buf();
            let mut state = AppState {
                home: Some(root.clone()),
                ..AppState::default()
            };
            state
                .workspace
                .open_tab(&root, cajonera_core::ViewMode::Details);
            state.sync_shell();
            let mut rt = Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
            for _ in 0..3 {
                let _ = rt.frame(0.016);
            }
            assert_eq!(rt.state.visible_panes().len(), 1);
            assert_eq!(
                rt.state.default_layout_action,
                DefaultLayoutAction::SplitRight
            );

            // A direct click applies the default action (Split right) without opening the popover.
            rt.click("toolbar/layouts");
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.visible_panes().len(), 2);
            assert_eq!(
                LayoutPreset::detect(rt.state.workspace.root().unwrap()),
                Some(LayoutPreset::DualVertical)
            );
            assert!(rt.find("layouts-popover").is_none());

            // Hover rests before opening; moving into the popover keeps it open across the gap.
            let active = rt.state.active_pane_id().unwrap().0;
            let layouts_key = format!("pane/{active}/toolbar/layouts");
            rt.pointer_move(5.0, 420.0);
            let _ = rt.frame(0.016);
            hover_row(&mut rt, &layouts_key);
            let _ = rt.frame(0.050);
            assert!(
                rt.find("layouts-popover").is_none(),
                "hover does not open at once"
            );
            for _ in 0..20 {
                let _ = rt.frame(0.016);
            }
            assert!(
                rt.find("layouts-popover").is_some(),
                "popover opens on rest"
            );
            assert!(rt.state.layouts_hover.visible());
            let (px, py) = element_center(&rt, "layouts/split-down").expect("split down row");
            rt.pointer_move(px, py);
            for _ in 0..20 {
                let _ = rt.frame(0.016);
            }
            assert!(
                rt.find("layouts-popover").is_some(),
                "popover stays under pointer"
            );

            // Picking Split down marks it as the default and applies it immediately.
            rt.click("layouts/split-down");
            let _ = rt.frame(0.016);
            assert_eq!(
                rt.state.default_layout_action,
                DefaultLayoutAction::SplitDown
            );
            assert_eq!(rt.state.visible_panes().len(), 3);
            assert!(rt.find("layouts-popover").is_none());
            let _ = rt.frame(0.2);

            // A subsequent direct click on Layouts executes the newly marked Split down default.
            let active = rt.state.active_pane_id().unwrap().0;
            let layouts_key = format!("pane/{active}/toolbar/layouts");
            rt.click(&layouts_key);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.visible_panes().len(), 4);
            assert!(rt.find("layouts-popover").is_none());

            // Picking a preset (Dual vertical) marks it as the default too.
            let active = rt.state.active_pane_id().unwrap().0;
            let layouts_key = format!("pane/{active}/toolbar/layouts");
            hover_layouts_button(&mut rt, &layouts_key);
            rt.click("layouts/preset/dual-vertical");
            let _ = rt.frame(0.016);
            assert_eq!(
                rt.state.default_layout_action,
                DefaultLayoutAction::DualVertical
            );
            assert_eq!(rt.state.visible_panes().len(), 2);
            let _ = rt.frame(0.2);

            // Leaving closes it, and Escape dismisses it too.
            let active = rt.state.active_pane_id().unwrap().0;
            let layouts_key = format!("pane/{active}/toolbar/layouts");
            hover_layouts_button(&mut rt, &layouts_key);
            rt.pointer_move(5.0, 420.0);
            for _ in 0..20 {
                let _ = rt.frame(0.016);
            }
            assert!(
                rt.find("layouts-popover").is_none(),
                "popover closes on leave"
            );
            assert!(!rt.state.layouts_hover.visible());
            hover_layouts_button(&mut rt, &layouts_key);
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(
                rt.find("layouts-popover").is_none(),
                "Escape closes the hover popover"
            );
            assert!(!rt.state.layouts_hover.visible());

            // Each split pane shows its own toolbar close button; clicking it closes that pane.
            let closing_pane = rt.state.visible_panes()[0].0;
            let close_key = format!("pane/{closing_pane}/toolbar/close-pane");
            assert!(
                rt.find(&close_key).is_some(),
                "close button shown when split"
            );
            rt.click(&close_key);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.visible_panes().len(), 1);
            let remaining = rt.state.visible_panes()[0].0;
            assert!(
                rt.find(&format!("pane/{remaining}/toolbar/close-pane"))
                    .is_none(),
                "close button hidden in single pane"
            );
        });
    }

    #[test]
    fn hovering_inactive_pane_layouts_button_targets_that_pane() {
        on_big_stack(|| {
            let tree = TempTree::new("layouts-hover-inactive");
            let root = tree.path().to_path_buf();
            let folder = root.join("sub");
            std::fs::create_dir_all(&folder).unwrap();
            let listing = vec![dir_entry(0, folder)];
            let mut state = drag_state(&root, listing.clone());
            let first = state.active_pane_id().unwrap();
            let second = state
                .workspace
                .split_active(
                    cajonera_core::SplitAxis::Horizontal,
                    0.5,
                    &root,
                    cajonera_core::ViewMode::Details,
                )
                .expect("second pane");
            let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            files.change_directory(root.clone(), listing);
            state.files.insert(second, files);
            keys::activate_pane(&mut state, first.0);
            state.sync_shell();
            let mut rt = Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.active_pane_id(), Some(first));

            let second_key = format!("pane/{}/toolbar/layouts", second.0);
            hover_layouts_button(&mut rt, &second_key);
            assert_eq!(
                rt.state.active_pane_id(),
                Some(first),
                "hovering must not change the active pane"
            );
            assert_eq!(rt.state.visible_panes().len(), 2);

            let first_right = rt
                .presented(&format!("pane/{}", first.0))
                .expect("left pane")
                .0;
            let first_right = first_right[0] + first_right[2];
            let panel = rt.presented("layouts-popover").expect("layouts popover").0;
            assert!(
                panel[0] >= first_right - 1.0,
                "popover ({panel:?}) must anchor to the hovered right pane (left ends {first_right})"
            );

            rt.click("layouts/preset/single");
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.visible_panes().len(), 1);
            assert_eq!(rt.state.active_pane_id(), Some(second));
            assert_eq!(rt.state.visible_panes()[0], second);
            assert!(rt.find(&format!("pane/{}", second.0)).is_some());
            assert!(rt.find(&format!("pane/{}", first.0)).is_none());
        });
    }

    #[test]
    fn split_overflow_menu_stays_anchored_and_tab_drag_docks_the_pane() {
        on_big_stack(|| {
            let tree = TempTree::new("split-overflow-swap");
            let root = tree.path().to_path_buf();
            let mut state = AppState {
                home: Some(root.clone()),
                ..AppState::default()
            };
            state
                .workspace
                .open_tab(&root, cajonera_core::ViewMode::Details);
            state.workspace.apply_preset_active(
                cajonera_core::session::LayoutPreset::DualVertical,
                &root,
                cajonera_core::ViewMode::Details,
            );
            state.workspace.focus_pane_index(0);
            state.sync_shell();

            let mut rt = Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let leaves = rt.state.visible_panes();
            assert_eq!(leaves.len(), 2);
            let (p1, p2) = (leaves[0], leaves[1]);

            let tabs_before = rt.presented("window-titlebar").expect("window-titlebar").0;
            let p1_before = rt.presented(&format!("pane/{}", p1.0)).expect("p1").0;
            let p2_before = rt.presented(&format!("pane/{}", p2.0)).expect("p2").0;
            let btn_key = format!("pane/{}/toolbar/overflow", p1.0);
            let btn_rect = rt.presented(&btn_key).expect("overflow btn").0;

            // Clicking `⋯` on the left pane must NOT shift tabs or panes, and must anchor
            // under the left pane's button (not the right edge of the window).
            rt.click(&btn_key);
            let _ = rt.frame(0.0);
            let _ = rt.frame(0.2);

            let tabs_after = rt
                .presented("window-titlebar")
                .expect("window-titlebar after")
                .0;
            let p1_after = rt.presented(&format!("pane/{}", p1.0)).expect("p1 after").0;
            let p2_after = rt.presented(&format!("pane/{}", p2.0)).expect("p2 after").0;
            let menu_rect = rt.presented("overflow-menu").expect("overflow menu").0;

            assert_eq!(tabs_before, tabs_after, "window-titlebar must not move");
            assert_eq!(p1_before, p1_after, "left pane must not move");
            assert_eq!(p2_before, p2_after, "right pane must not move");
            assert!(
                menu_rect[0] + menu_rect[2] <= btn_rect[0] + btn_rect[2] + 8.0,
                "overflow menu ({menu_rect:?}) must anchor under left pane button ({btn_rect:?})"
            );

            // Close overflow menu via Escape, then dock pane 1's tab onto the right edge of pane 2.
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            let _ = rt.frame(0.2);
            assert!(rt.find("overflow-menu").is_none());

            let tab1 = rt.state.workspace.groups()[0].active_tab().unwrap().id.0;
            let [tx, ty, tw, th] = rt
                .presented(&format!("pane/{}", p2.0))
                .expect("pane 2 rect")
                .0;
            start_drag_from(&mut rt, &format!("tab/{tab1}"));
            let drop_x = tx + tw - 24.0;
            let drop_y = ty + th * 0.5;
            rt.pointer_move(drop_x, drop_y);
            let _ = rt.frame(0.016);
            rt.pointer_up(drop_x, drop_y);
            let _ = rt.frame(0.016);

            assert_eq!(
                rt.state.visible_panes(),
                vec![p2, p1],
                "docking pane 1's tab onto the right edge of pane 2 must place pane 1 on the right"
            );
        });
    }

    #[test]
    fn inactive_grid_pane_stays_grid_when_other_pane_is_list() {
        on_big_stack(|| {
            let tree = TempTree::new("inactive-grid-vs-list");
            let root = tree.path().to_path_buf();
            let dir1 = root.join("left");
            let dir2 = root.join("right");
            std::fs::create_dir_all(&dir1).unwrap();
            std::fs::create_dir_all(&dir2).unwrap();
            let mut entries1 = Vec::new();
            let mut entries2 = Vec::new();
            for i in 0..6u32 {
                let p1 = dir1.join(format!("doc_{i}.txt"));
                let p2 = dir2.join(format!("img_{i}.png"));
                std::fs::write(&p1, b"txt").unwrap();
                std::fs::write(&p2, b"png").unwrap();
                entries1.push(entry(i, p1));
                entries2.push(entry(i, p2));
            }
            let mut state = AppState {
                home: Some(root.clone()),
                ..AppState::default()
            };
            state
                .workspace
                .open_tab(&dir1, cajonera_core::ViewMode::List);
            state.workspace.apply_preset_active(
                cajonera_core::session::LayoutPreset::DualVertical,
                &dir1,
                cajonera_core::ViewMode::List,
            );
            let leaves = state.visible_panes();
            let (p1, p2) = (leaves[0], leaves[1]);
            for (pane, dir, entries, mode) in [
                (p1, &dir1, &entries1, cajonera_core::ViewMode::List),
                (p2, &dir2, &entries2, cajonera_core::ViewMode::Grid),
            ] {
                let mut f = files::FilesPane::new(theme::Appearance::Dark);
                f.change_directory(dir.clone(), entries.clone());
                f.set_mode(mode);
                state.files.insert(pane, f);
                if let Some(ps) = state.pane_mut(pane) {
                    ps.nav.current = dir.clone().into();
                    ps.view = mode;
                }
            }
            state.workspace.focus_pane_index(1);
            state.sync_shell();

            let mut rt = Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let _ = rt.frame(0.016);
            // Right pane (p2) starts active in Grid mode.
            assert_eq!(rt.state.active_pane_id(), Some(p2));
            assert!(rt.find("files/grid").is_some());

            // Now click on the left pane (p1) to activate it.
            let (lx, ly) = element_center(&rt, &format!("pane/{}", p1.0)).expect("left pane");
            rt.pointer_down(lx, ly);
            rt.pointer_up(lx, ly);
            let _ = rt.frame(0.032);
            let _ = rt.frame(0.048);

            assert_eq!(rt.state.active_pane_id(), Some(p1));
            assert_eq!(
                rt.state.files.get(&p2).unwrap().mode(),
                cajonera_core::ViewMode::Grid,
                "p2 mode must stay Grid"
            );
            assert!(
                rt.find(&format!("pane/{}/files/grid", p2.0)).is_some(),
                "inactive right pane must render as grid"
            );
            let k0 = format!("p{}:{}", p2.0, entries2[0].path().to_string_lossy());
            let k1 = format!("p{}:{}", p2.0, entries2[1].path().to_string_lossy());
            let t0 = rt.presented(&k0).expect("tile 0").0;
            let t1 = rt.presented(&k1).expect("tile 1").0;
            assert!(
                t1[0] > t0[0],
                "grid tiles must be laid out side-by-side: t0={t0:?}, t1={t1:?}"
            );
            assert!(
                (t1[1] - t0[1]).abs() < 1.0,
                "first two grid tiles must share the same row: t0={t0:?}, t1={t1:?}"
            );
        });
    }
    #[test]
    fn inactive_pane_takes_the_first_click_double_click_and_drag() {
        on_big_stack(|| {
            let tree = TempTree::new("inactive-first-press");
            let root = tree.path().to_path_buf();
            let folder = root.join("sub");
            std::fs::create_dir_all(&folder).unwrap();
            let file = root.join("a.txt");
            std::fs::write(&file, b"hello").unwrap();
            let mut listing = vec![entry(0, folder.clone()), entry(1, file.clone())];
            listing[0].kind = cajonera_core::EntryKind::Dir;

            let mut state = drag_state(&root, listing.clone());
            let first = state.active_pane_id().unwrap();
            let second = state
                .workspace
                .split_active(
                    cajonera_core::SplitAxis::Horizontal,
                    0.5,
                    &root,
                    cajonera_core::ViewMode::Details,
                )
                .expect("second pane");
            let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            files.change_directory(root.clone(), listing);
            state.files.insert(second, files);
            keys::activate_pane(&mut state, first.0);
            state.sync_shell();
            let mut rt = runtime_with(state);

            // A toolbar button of the other pane works on the first press. Clicking
            // Layouts activates the pane and executes its default Split right action.
            rt.click(&format!("pane/{}/toolbar/layouts", second.0));
            let _ = rt.frame(0.016);
            assert!(rt.find("layouts-popover").is_none());
            assert_eq!(rt.state.visible_panes().len(), 3);
            let active_after_split = rt.state.active_pane_id().expect("active pane");
            assert_ne!(active_after_split, first);
            let _ = rt.frame(0.5);

            // A row drags straight out of the pane without the keyboard.
            // The rows of the unfocused pane are keyed by path under its box.
            let row = |rt: &Runtime<AppState>, target: &Path| {
                let pane = format!("pane%2F{}", first.0);
                let key = crate::views::files::row_key(target);
                let el = rt
                    .elements()
                    .into_iter()
                    .find(|el| el.path.contains(&pane) && el.path.ends_with(key.as_ref()))
                    .unwrap_or_else(|| panic!("missing row {}", target.display()));
                let [x, y, w, h] = el.target;
                (x + w * 0.5, y + h * 0.5)
            };
            let (x, y) = element_center(&rt, &format!("pane/{}/files/handle/1", first.0))
                .expect("the file's icon and name");
            rt.pointer_down(x, y);
            rt.pointer_move(x + 30.0, y);
            let _ = rt.frame(0.016);
            assert!(rt.is_app_dragging(), "the drag starts on the first press");
            assert!(rt.state.drag.dragging.contains(&file));
            assert_eq!(rt.state.active_pane_id(), Some(active_after_split));
            rt.pointer_up(2.0, 2.0);
            for _ in 0..4 {
                let _ = rt.frame(0.1);
            }
            assert!(!rt.state.drag.is_active());

            // A double click on a folder there opens it.
            let (x, y) = row(&rt, &folder);
            for _ in 0..2 {
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                let _ = rt.frame(0.016);
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
            }
            assert_eq!(rt.state.active_pane_id(), Some(first));
            assert_eq!(rt.state.pane(first).unwrap().nav.current, folder);
        });
    }
    #[test]
    fn layout_chords_work_from_the_window_and_from_the_popover() {
        on_big_stack(|| {
            let tree = TempTree::new("layout-chords");
            let mut state = AppState {
                home: Some(tree.path().to_path_buf()),
                ..AppState::default()
            };
            state
                .workspace
                .open_tab(tree.path(), cajonera_core::ViewMode::Details);
            state.sync_shell();
            let mut rt = runtime_with(state);
            let chord = rune::Mods::ALT | rune::Mods::SHIFT;

            for (key, panes) in [
                (Key::Right, 2),
                (Key::Down, 3),
                (Key::Text("W".into()), 2),
                (Key::Text("C".into()), 4),
                (Key::Text("T".into()), 3),
                (Key::Text("V".into()), 2),
                (Key::Text("U".into()), 1),
            ] {
                press(&mut rt, key.clone(), chord);
                assert_eq!(rt.state.visible_panes().len(), panes, "{key:?}");
            }

            hover_layouts_button(&mut rt, "toolbar/layouts");
            press(&mut rt, Key::Text("C".into()), chord);
            assert_eq!(rt.state.visible_panes().len(), 4);
            assert!(!rt.state.shell.overlays.layouts_open);
            assert!(!rt.state.layouts_hover.visible());
        });
    }

    /// Two Photos panes side by side, the first one active: a folder, a text file
    /// and `count` pictures in each.
    fn photo_panes(
        tree: &TempTree,
        count: u32,
    ) -> (Runtime<AppState>, [cajonera_core::PaneId; 2], [PathBuf; 2]) {
        use cajonera_core::ViewMode;
        let dirs = [tree.path().join("left"), tree.path().join("right")];
        let listing = |dir: &Path| {
            let mut all = vec![entry(0, dir.join("sub")), entry(1, dir.join("a.txt"))];
            all[0].kind = cajonera_core::EntryKind::Dir;
            all.extend((0..count).map(|i| entry(i + 2, dir.join(format!("p{i:03}.png")))));
            all
        };
        let mut state = drag_state(&dirs[0], listing(&dirs[0]));
        let first = state.active_pane_id().unwrap();
        let second = state
            .workspace
            .split_active(
                cajonera_core::SplitAxis::Horizontal,
                0.5,
                &dirs[1],
                ViewMode::Photos,
            )
            .expect("second pane");
        let mut files = files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(dirs[1].clone(), listing(&dirs[1]));
        state.files.insert(second, files);
        for pane in [first, second] {
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(ViewMode::Photos);
            let pane = state.pane_mut(pane).unwrap();
            pane.view = ViewMode::Photos;
            pane.dir.state = cajonera_core::ListingState::Complete;
        }
        keys::activate_pane(&mut state, first.0);
        state.sync_shell();
        let mut rt = runtime_with(state);
        for i in 1..4 {
            let _ = rt.frame(0.1 * f64::from(i));
        }
        (rt, [first, second], dirs)
    }

    fn click_with(rt: &mut Runtime<AppState>, key: &str, mods: rune::Mods) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.physical_input(rune::PhysicalInput::Modifiers(mods));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
        let _ = rt.frame(1.0);
    }

    #[test]
    fn photos_select_like_the_other_views() {
        on_big_stack(|| {
            let tree = TempTree::new("photos-selection");
            let (mut rt, _, [dir, _]) = photo_panes(&tree, 6);
            let photo = |i: usize| dir.join(format!("p{i:03}.png"));
            let key = |i: usize| format!("photo/{}", photo(i).display());
            let selected = |rt: &Runtime<AppState>| rt.state.selection_in_order();

            click_with(&mut rt, &key(1), rune::Mods::NONE);
            assert_eq!(selected(&rt), [photo(1)]);
            click_with(&mut rt, &key(3), rune::Mods::CTRL);
            assert_eq!(selected(&rt), [photo(1), photo(3)]);
            click_with(&mut rt, &key(5), rune::Mods::SHIFT);
            assert_eq!(selected(&rt), [photo(3), photo(4), photo(5)]);

            // The keyboard follows the click.
            press(&mut rt, Key::Command('a'), rune::Mods::CTRL);
            assert_eq!(
                selected(&rt),
                (0..6).map(photo).collect::<Vec<_>>(),
                "Ctrl+A takes the pictures, not the hidden folder and text file"
            );
            press(&mut rt, Key::Home, rune::Mods::NONE);
            press(&mut rt, Key::Right, rune::Mods::SHIFT);
            assert_eq!(selected(&rt), [photo(0), photo(1)]);
            press(&mut rt, Key::Down, rune::Mods::CTRL);
            assert_eq!(
                selected(&rt),
                [photo(0), photo(1)],
                "Ctrl+arrow only moves the cursor"
            );
            assert_eq!(
                rt.state.files_pane().unwrap().files().selection.cursor(),
                Some(photo(3).as_path())
            );
        });
    }

    #[test]
    fn icon_grid_marquee_selects_the_tiles_under_the_band() {
        on_big_stack(|| {
            let tree = TempTree::new("grid-marquee");
            let dir = tree.path().join("files");
            let path = |i: u32| dir.join(format!("f{i:03}.txt"));
            let listing = (0..60).map(|i| entry(i, path(i))).collect::<Vec<_>>();
            let mut state = drag_state(&dir, listing);
            let pane = state.active_pane_id().unwrap();
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(cajonera_core::ViewMode::Grid);
            let pane = state.pane_mut(pane).unwrap();
            pane.view = cajonera_core::ViewMode::Grid;
            pane.dir.state = cajonera_core::ListingState::Complete;
            state.sync_shell();
            let mut rt = runtime_with(state);
            for i in 1..4 {
                let _ = rt.frame(0.1 * f64::from(i));
            }
            let rect = |rt: &Runtime<AppState>, i: u32| {
                rt.presented(&crate::views::files::row_key(&path(i)))
                    .unwrap_or_else(|| panic!("tile {i} not presented"))
                    .0
            };
            let cols = (1..60)
                .find(|&i| rect(&rt, i)[1] > rect(&rt, 0)[1])
                .expect("more than one row");
            assert!(cols >= 4, "the band needs a few columns, got {cols}");

            // Starts in the gap before the last column but two and ends inside the
            // next one, two rows down: far enough right for any drift to show.
            let (a, b) = (cols - 3, 2 * cols - 2);
            let (from, to) = (rect(&rt, a), rect(&rt, b));
            let start = (from[0] - 1.0, from[1] + 5.0);
            let end = (to[0] + 5.0, to[1] + 5.0);
            rt.pointer_move(start.0, start.1);
            rt.pointer_down(start.0, start.1);
            rt.pointer_move(end.0, end.1);
            let _ = rt.frame(1.0);
            rt.pointer_up(end.0, end.1);
            let _ = rt.frame(1.1);
            assert_eq!(
                rt.state.selection_in_order(),
                [a, a + 1, b - 1, b].map(path),
                "{cols} columns"
            );
        });
    }

    #[test]
    fn a_scrolled_pane_keeps_its_place_when_a_click_or_a_band_activates_it() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for mode in [ViewMode::Details, ViewMode::List, ViewMode::Grid] {
                for band in [false, true] {
                    let tree = TempTree::new("inactive-scroll");
                    let dir = tree.path().join("files");
                    let listing = (0..400)
                        .map(|i| entry(i, dir.join(format!("f{i:03}.txt"))))
                        .collect::<Vec<_>>();
                    let mut state = drag_state(&dir, listing.clone());
                    let first = state.active_pane_id().unwrap();
                    let second = state
                        .workspace
                        .split_active(cajonera_core::SplitAxis::Horizontal, 0.5, &dir, mode)
                        .expect("second pane");
                    let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
                    files.change_directory(dir.clone(), listing);
                    files.set_mode(mode);
                    state.files.insert(second, files);
                    state.pane_mut(second).unwrap().dir.state =
                        cajonera_core::ListingState::Complete;
                    keys::activate_pane(&mut state, first.0);
                    state.sync_shell();
                    let mut rt = runtime_with(state);
                    let _ = rt.frame(0.1);
                    let _ = rt.frame(0.2);
                    let pane = rt.presented(&format!("pane/{}", second.0)).expect("pane").0;
                    let (x, y) = (pane[0] + pane[2] * 0.5, pane[1] + pane[3] * 0.5);
                    rt.pointer_move(x, y);
                    rt.wheel(x, y, -900.0);
                    for i in 0..20 {
                        let _ = rt.frame(1.0 + 0.1 * f64::from(i));
                    }
                    let offset = |rt: &Runtime<AppState>| {
                        let files = rt.state.files.get(&second).unwrap().files();
                        match mode {
                            ViewMode::Details => files.details.marquee.scroll().get(),
                            ViewMode::List => files.list.marquee.scroll().get(),
                            _ => files.grid.marquee.scroll().get(),
                        }
                    };
                    let before = offset(&rt);
                    assert!(before > 300.0, "{mode:?}: scrolled {before}");
                    rt.pointer_down(x, y);
                    let _ = rt.frame(4.0);
                    let end = if band { (x + 12.0, y + 40.0) } else { (x, y) };
                    rt.pointer_move(end.0, end.1);
                    let _ = rt.frame(4.1);
                    if rt.is_app_dragging() {
                        // The point fell on a tile: only the click applies.
                        assert_eq!(mode, ViewMode::Grid);
                        continue;
                    }
                    rt.pointer_up(end.0, end.1);
                    for i in 0..5 {
                        let _ = rt.frame(4.2 + 0.1 * f64::from(i));
                    }
                    assert_eq!(rt.state.active_pane_id(), Some(second), "{mode:?} {band}");
                    let after = offset(&rt);
                    assert!(
                        (after - before).abs() <= 1.0,
                        "{mode:?} {band}: {before} -> {after}"
                    );
                }
            }
        });
    }

    #[test]
    fn the_band_starts_in_a_pane_without_the_keyboard() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for (mode, kind) in [
                (ViewMode::Details, "files"),
                (ViewMode::List, "files/list"),
                (ViewMode::Grid, "files/grid"),
            ] {
                let tree = TempTree::new("inactive-band");
                let dir = tree.path().join("files");
                let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                let listing = (0..200).map(|i| entry(i, path(i))).collect::<Vec<_>>();
                let mut state = drag_state(&dir, listing.clone());
                let first = state.active_pane_id().unwrap();
                let second = state
                    .workspace
                    .split_active(cajonera_core::SplitAxis::Horizontal, 0.5, &dir, mode)
                    .expect("second pane");
                let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
                files.change_directory(dir.clone(), listing);
                files.set_mode(mode);
                state.files.insert(second, files);
                state.pane_mut(second).unwrap().dir.state = cajonera_core::ListingState::Complete;
                keys::activate_pane(&mut state, first.0);
                state.sync_shell();
                let mut rt = runtime_with(state);
                for i in 1..4 {
                    let _ = rt.frame(0.1 * f64::from(i));
                }
                let rect = |rt: &Runtime<AppState>, key: String| {
                    rt.elements()
                        .into_iter()
                        .find(|el| el.key.as_deref() == Some(key.as_str()))
                        .unwrap_or_else(|| panic!("missing {key}"))
                        .target
                };
                let (from, to, expected) = if mode == ViewMode::Grid {
                    let tile = |i: u32| {
                        let key = format!("p{}:{}", second.0, path(i).to_string_lossy());
                        rt.presented(&key).expect("tile").0
                    };
                    let (a, b) = (tile(0), tile(1));
                    // The gap between the first two tiles, then into the second.
                    let start = (a[0] + a[2] + 2.0, a[1] + 10.0);
                    (start, (b[0] + 20.0, b[1] + 30.0), vec![path(1)])
                } else {
                    let handle = rect(&rt, format!("pane/{}/files/handle/2", second.0));
                    let last = rect(&rt, format!("pane/{}/files/handle/4", second.0));
                    let x = handle[0] + handle[2] + 15.0;
                    (
                        (x, handle[1] + 10.0),
                        (x + 30.0, last[1] + 10.0),
                        vec![path(2), path(3), path(4)],
                    )
                };
                rt.pointer_move(from.0, from.1);
                rt.pointer_down(from.0, from.1);
                let _ = rt.frame(1.0);
                rt.pointer_move(to.0, to.1);
                let _ = rt.frame(1.1);
                assert!(!rt.is_app_dragging(), "{mode:?}: a band, not a move");
                assert_eq!(rt.state.active_pane_id(), Some(first), "not mid-gesture");
                let _ = rect(&rt, format!("pane/{}/{kind}/marquee", second.0));
                rt.pointer_up(to.0, to.1);
                let _ = rt.frame(1.2);
                assert_eq!(rt.state.active_pane_id(), Some(second), "{mode:?}");
                assert_eq!(rt.state.selection_in_order(), expected, "{mode:?}");
            }
        });
    }

    /// The folders above stay mounted while the "Files" header is pinned, in the pane with the
    /// keyboard and in the one without it.
    #[test]
    fn tiles_do_not_show_through_the_pinned_section_header() {
        on_big_stack(|| {
            use crate::views::files::grid::SECTION_HEADER_H;
            use cajonera_core::ViewMode;
            let tree = TempTree::new("pinned-header");
            let dir = tree.path().join("files");
            let listing = (0..6)
                .map(|i| dir_entry(i, dir.join(format!("d{i}"))))
                .chain((6..200).map(|i| entry(i, dir.join(format!("f{i:03}.txt")))))
                .collect::<Vec<_>>();
            let mut state = drag_state(&dir, listing.clone());
            let first = state.active_pane_id().unwrap();
            state
                .files
                .get_mut(&first)
                .unwrap()
                .set_mode(ViewMode::Grid);
            state.pane_mut(first).unwrap().view = ViewMode::Grid;
            let second = state
                .workspace
                .split_active(
                    cajonera_core::SplitAxis::Horizontal,
                    0.5,
                    &dir,
                    ViewMode::Grid,
                )
                .expect("second pane");
            let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            files.change_directory(dir.clone(), listing);
            files.set_mode(ViewMode::Grid);
            state.files.insert(second, files);
            state.pane_mut(second).unwrap().dir.state = cajonera_core::ListingState::Complete;
            keys::activate_pane(&mut state, first.0);
            state.sync_shell();
            let mut rt = runtime_with(state);
            for i in 1..4 {
                let _ = rt.frame(0.1 * f64::from(i));
            }

            for (viewport, header, folder) in [
                (
                    "files/grid/viewport".to_owned(),
                    "grid-header/1".to_owned(),
                    crate::views::files::row_key(&dir.join("d0")).into_owned(),
                ),
                (
                    format!("pane/{}/files/grid/viewport", second.0),
                    format!("p{}-h1", second.0),
                    format!("p{}:{}", second.0, dir.join("d0").to_string_lossy()),
                ),
            ] {
                let view = rt.presented(&viewport).expect("viewport").0;
                let start = rt.presented(&header).expect("files header").0;
                // The icons of the first row of files end up across the bottom of its header.
                let y = start[1] - view[1] + 26.0;
                let key = viewport.clone();
                rt.update(move |_, tx| tx.scroll_to_instant(&key, 0.0, y));
                for i in 0..3 {
                    let _ = rt.frame(1.0 + 0.1 * f64::from(i));
                }
                let pinned = rt.presented(&header).expect("pinned header").0;
                assert!((pinned[1] - view[1]).abs() < 1.0, "{viewport}: {pinned:?}");
                assert!(rt.find(&folder).is_some(), "{viewport}: folders mounted");

                let bottom = view[1] + SECTION_HEADER_H;
                let masked = |inst: &rune::render::Instance| {
                    rune::render::unpack_fade(inst.fade).0[1] != 0.0
                };
                let painted: Vec<_> = rt
                    .instances()
                    .iter()
                    .filter(|inst| {
                        let r = inst.rect;
                        // Layer contents have no clip: the layer is masked when composited.
                        inst.clip[1] >= view[1]
                            && r[0] >= view[0]
                            && r[0] + r[2] <= view[0] + view[2]
                            && r[1] > view[1]
                            && r[1] < bottom
                    })
                    .collect();
                let (crossing, inside): (Vec<_>, Vec<_>) = painted
                    .into_iter()
                    .partition(|inst| inst.rect[1] + inst.rect[3] > bottom);
                assert!(!crossing.is_empty(), "{viewport}: tiles under the header");
                assert!(crossing.into_iter().all(&masked), "{viewport}");
                assert!(
                    inside.iter().any(|inst| !masked(inst)),
                    "{viewport}: the header itself is not masked"
                );
            }
        });
    }

    /// A pane of `mode` filled past the window's bottom, so no row area is empty.
    fn full_rows(tree: &TempTree, mode: cajonera_core::ViewMode) -> (Runtime<AppState>, PathBuf) {
        let dir = tree.path().join("files");
        (full_rows_in(&dir, mode), dir)
    }

    fn full_rows_in(dir: &Path, mode: cajonera_core::ViewMode) -> Runtime<AppState> {
        let listing = (0..200)
            .map(|i| entry(i, dir.join(format!("f{i:03}.txt"))))
            .collect::<Vec<_>>();
        let mut state = drag_state(dir, listing);
        let pane = state.active_pane_id().unwrap();
        state.files.get_mut(&pane).unwrap().set_mode(mode);
        state.pane_mut(pane).unwrap().view = mode;
        state.sync_shell();
        let mut rt = runtime_with(state);
        for i in 1..4 {
            let _ = rt.frame(0.1 * f64::from(i));
        }
        rt
    }

    /// The same listing in a pane without the keyboard, beside an empty active one on `other`.
    fn full_rows_beside(
        other: &Path,
        dir: &Path,
        mode: cajonera_core::ViewMode,
    ) -> (Runtime<AppState>, cajonera_core::PaneId) {
        let listing = (0..200)
            .map(|i| entry(i, dir.join(format!("f{i:03}.txt"))))
            .collect::<Vec<_>>();
        let mut state = drag_state(other, Vec::new());
        let first = state.active_pane_id().unwrap();
        let second = state
            .workspace
            .split_active(cajonera_core::SplitAxis::Horizontal, 0.5, dir, mode)
            .expect("second pane");
        let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(dir.to_path_buf(), listing);
        files.set_mode(mode);
        state.files.insert(second, files);
        state.pane_mut(second).unwrap().dir.state = cajonera_core::ListingState::Complete;
        keys::activate_pane(&mut state, first.0);
        state.sync_shell();
        let mut rt = runtime_with(state);
        for i in 1..4 {
            let _ = rt.frame(0.1 * f64::from(i));
        }
        (rt, second)
    }

    fn row_and_handle(rt: &Runtime<AppState>, path: &Path) -> ([f32; 4], [f32; 4]) {
        let row = rt
            .presented(&crate::views::files::row_key(path))
            .expect("row")
            .0;
        let key = format!("handle/{}", path.display());
        let handle = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(key.as_str()))
            .expect("handle")
            .target;
        (row, handle)
    }

    #[test]
    fn a_drag_from_the_empty_part_of_a_row_selects_the_rows_under_the_band() {
        on_big_stack(|| {
            for mode in [
                cajonera_core::ViewMode::List,
                cajonera_core::ViewMode::Details,
            ] {
                let tree = TempTree::new("row-marquee");
                let (mut rt, dir) = full_rows(&tree, mode);
                let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                let (row, handle) = row_and_handle(&rt, &path(2));
                assert!(
                    handle[0] + handle[2] + 40.0 < row[0] + row[2],
                    "the name leaves room: row={row:?} handle={handle:?}"
                );
                let x = handle[0] + handle[2] + 20.0;
                let y = |i: f32| row[1] + row[3] * (i - 2.0) + row[3] * 0.5;
                let drag = |rt: &mut Runtime<AppState>, from: f32, to: f32, dx: f32| {
                    rt.pointer_move(x, y(from));
                    rt.pointer_down(x, y(from));
                    let _ = rt.frame(1.0);
                    rt.pointer_move(x + dx, y(to));
                    let _ = rt.frame(1.1);
                    assert!(!rt.is_app_dragging(), "{mode:?}: a band, not a move");
                    let band = rt.elements().into_iter().any(|el| {
                        el.key
                            .as_deref()
                            .is_some_and(|key| key.ends_with("/marquee"))
                    });
                    assert!(band, "{mode:?}: the band is drawn");
                    rt.pointer_up(x + dx, y(to));
                    let _ = rt.frame(1.2);
                };
                drag(&mut rt, 2.0, 5.0, 30.0);
                assert_eq!(
                    rt.state.selection_in_order(),
                    [2, 3, 4, 5].map(path),
                    "{mode:?}"
                );
                // Upwards, and level along a single row.
                drag(&mut rt, 9.0, 7.0, 10.0);
                assert_eq!(rt.state.selection_in_order(), [7, 8, 9].map(path));
                drag(&mut rt, 11.0, 11.0, 30.0);
                assert_eq!(rt.state.selection_in_order(), [path(11)]);

                // From a selected row, the same spot carries the selection.
                rt.pointer_down(x, y(11.0));
                rt.pointer_move(x + 30.0, y(11.0));
                let _ = rt.frame(1.3);
                assert!(rt.is_app_dragging(), "{mode:?}: a selected row moves");
                rt.pointer_up(2.0, 2.0);
                let _ = rt.frame(1.4);
            }
        });
    }

    #[test]
    fn clicks_and_name_drags_still_work_on_the_whole_row() {
        on_big_stack(|| {
            for mode in [
                cajonera_core::ViewMode::List,
                cajonera_core::ViewMode::Details,
            ] {
                let tree = TempTree::new("row-clicks");
                let (mut rt, dir) = full_rows(&tree, mode);
                let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                let click = |rt: &mut Runtime<AppState>, (x, y): (f32, f32)| {
                    rt.pointer_move(x, y);
                    rt.pointer_down(x, y);
                    let _ = rt.frame(1.0);
                    // A little hand shake is still a click.
                    rt.pointer_move(x + 2.0, y + 1.0);
                    rt.pointer_up(x + 2.0, y + 1.0);
                    let _ = rt.frame(1.1);
                };
                for (i, on_name) in [(1, true), (3, false), (4, true)] {
                    let (row, handle) = row_and_handle(&rt, &path(i));
                    let x = if on_name {
                        handle[0] + handle[2] * 0.5
                    } else {
                        handle[0] + handle[2] + 20.0
                    };
                    let at = (x, row[1] + row[3] * 0.5);
                    click(&mut rt, at);
                    assert_eq!(rt.state.selection_in_order(), [path(i)], "{mode:?}");
                    rt.secondary_down(at.0, at.1);
                    rt.secondary_up(at.0, at.1);
                    let _ = rt.frame(1.2);
                    assert!(rt.state.shell.overlays.menu.is_some(), "{mode:?} {on_name}");
                    // Through the runtime, so the view is rebuilt and the menu leaves the tree.
                    rt.update(|s, _| s.shell.overlays.menu = None);
                    let _ = rt.frame(1.3);
                }
                // The name of an unselected row drags that file.
                let (_, handle) = row_and_handle(&rt, &path(6));
                let (x, y) = (handle[0] + 30.0, handle[1] + handle[3] * 0.5);
                rt.pointer_down(x, y);
                rt.pointer_move(x + 30.0, y);
                let _ = rt.frame(1.4);
                assert!(rt.is_app_dragging(), "{mode:?}");
                assert!(rt.state.drag.dragging.contains(&path(6)));
            }
        });
    }

    /// Turns on the empty-space double click with a terminal that does not exist, so a test
    /// opens nothing.
    fn arm_background_double_click(state: &mut AppState, name: &str) {
        let path =
            std::env::temp_dir().join(format!("cajonera-{name}-{}.toml", std::process::id()));
        let mut file = cajonera_core::config::ConfigFile::load(&path);
        let mut config = file.config().clone();
        config.navigation.background_double_click =
            cajonera_core::config::BackgroundDoubleClick::OpenTerminal;
        config.navigation.terminal = "cajonera-test-no-such-terminal".into();
        file.set(config);
        state.config = Some(file);
    }

    /// Makes the first press of a pair recent, however long this machine took to get here.
    fn keep_first_press_fresh(rt: &mut Runtime<AppState>) {
        if let Some((_, _, at)) = &mut rt.state.bg_click {
            *at = std::time::Instant::now() + std::time::Duration::from_secs(60);
        }
    }

    fn shaky_click(rt: &mut Runtime<AppState>, (x, y): (f32, f32), t: f64) {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let _ = rt.frame(t);
        // A little hand shake is still a click.
        rt.pointer_move(x + 1.0, y + 1.0);
        rt.pointer_up(x + 1.0, y + 1.0);
        let _ = rt.frame(t + 0.05);
    }

    #[test]
    fn row_ends_count_as_empty_space_only_while_a_double_click_there_does_something() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for mode in [ViewMode::List, ViewMode::Details] {
                for active in [true, false] {
                    for armed in [true, false] {
                        let tree = TempTree::new("row-ends");
                        let dir = tree.path().join("files");
                        let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                        let (mut rt, pane) = if active {
                            (full_rows_in(&dir, mode), None)
                        } else {
                            let (rt, pane) = full_rows_beside(tree.path(), &dir, mode);
                            (rt, Some(pane))
                        };
                        if armed {
                            rt.update(|s, _| arm_background_double_click(s, "row-ends"));
                        }
                        let _ = rt.frame(0.9);
                        let row = rt
                            .presented(&listing_key(mode, pane, &path(2)))
                            .expect("row")
                            .0;
                        let y = row[1] + row[3] * 0.5;
                        for (x, end) in [
                            (row[0] + 4.0, true),
                            (row[0] + row[2] - 50.0, true),
                            // Beside the scroll bar, which keeps its own clicks.
                            (row[0] + row[2] - 20.0, true),
                            (row[0] + row[2] - 90.0, false),
                        ] {
                            let case = format!("{mode:?} active={active} armed={armed} x={x}");
                            let empty = armed && end;
                            let picked = if empty { Vec::new() } else { vec![path(2)] };
                            rt.update(|s, _| {
                                s.files_pane_mut().files_mut().selection.none();
                                s.bg_click = None;
                            });
                            rt.pointer_move(x, y);
                            let _ = rt.frame(0.95);
                            let lit = rt
                                .elements()
                                .iter()
                                .any(|el| el.rect == row && el.hover > 0.5);
                            assert_eq!(lit, !empty, "{case}: the row lights up");
                            shaky_click(&mut rt, (x, y), 1.0);
                            assert_eq!(rt.state.selection_in_order(), picked, "{case}");
                            assert_eq!(rt.state.bg_click.is_some(), empty, "{case}");
                            if empty {
                                keep_first_press_fresh(&mut rt);
                                shaky_click(&mut rt, (x, y), 1.2);
                                assert!(rt.state.bg_click.is_none(), "{case}: it ran");
                                assert!(rt.state.selection_in_order().is_empty(), "{case}");
                            }
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn name_clicks_leave_the_rest_of_the_row_as_empty_space() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for mode in [ViewMode::List, ViewMode::Details] {
                for active in [true, false] {
                    let case = format!("{mode:?} active={active}");
                    let tree = TempTree::new("name-clicks");
                    let dir = tree.path().join("files");
                    let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                    let (mut rt, pane) = if active {
                        (full_rows_in(&dir, mode), None)
                    } else {
                        let (rt, pane) = full_rows_beside(tree.path(), &dir, mode);
                        (rt, Some(pane))
                    };
                    rt.update(|s, _| {
                        arm_background_double_click(s, "name-clicks");
                        let file = s.config.as_mut().expect("config");
                        let mut config = file.config().clone();
                        config.navigation.click_area = cajonera_core::config::ClickArea::Name;
                        file.set(config);
                    });
                    let _ = rt.frame(0.9);
                    let handle = |rt: &Runtime<AppState>, i: u32| {
                        let keys = [
                            format!("handle/{}", path(i).display()),
                            format!("pane/{}/files/handle/{i}", pane.map_or(0, |pane| pane.0)),
                        ];
                        rt.elements()
                            .into_iter()
                            .find(|el| el.key.as_ref().is_some_and(|key| keys.contains(key)))
                            .expect("handle")
                            .target
                    };
                    let spots = |rt: &Runtime<AppState>, i: u32| {
                        let h = handle(rt, i);
                        let y = h[1] + h[3] * 0.5;
                        ((h[0] + h[2] * 0.5, y), (h[0] + h[2] + 20.0, y))
                    };

                    // Beside the name: nothing is selected, and the second press runs the action.
                    let (_, space) = spots(&rt, 2);
                    shaky_click(&mut rt, space, 1.0);
                    assert!(rt.state.selection_in_order().is_empty(), "{case}");
                    assert!(rt.state.bg_click.is_some(), "{case}: first press");
                    keep_first_press_fresh(&mut rt);
                    shaky_click(&mut rt, space, 1.2);
                    assert!(rt.state.bg_click.is_none(), "{case}: the action ran");

                    // On the name: the entry is selected, and a press beside it lets go of it.
                    let (name, space) = spots(&rt, 3);
                    shaky_click(&mut rt, name, 2.0);
                    assert_eq!(rt.state.selection_in_order(), [path(3)], "{case}");
                    let _ = rt.frame(2.5);
                    // A selected row still starts a band from its empty part.
                    let below = spots(&rt, 5).1;
                    rt.pointer_move(space.0, space.1);
                    rt.pointer_down(space.0, space.1);
                    let _ = rt.frame(2.6);
                    rt.pointer_move(below.0 + 10.0, below.1);
                    let _ = rt.frame(2.7);
                    assert!(!rt.is_app_dragging(), "{case}: a band, not a move");
                    rt.pointer_up(below.0 + 10.0, below.1);
                    let _ = rt.frame(2.8);
                    assert_eq!(rt.state.selection_in_order(), [3, 4, 5].map(path), "{case}");
                    shaky_click(&mut rt, space, 3.0);
                    assert!(rt.state.selection_in_order().is_empty(), "{case}");

                    // The right button: the entry's menu on the name, the folder's beside it.
                    for (at, picked) in [(name, vec![path(3)]), (space, Vec::new())] {
                        rt.pointer_move(at.0, at.1);
                        rt.secondary_down(at.0, at.1);
                        rt.secondary_up(at.0, at.1);
                        let _ = rt.frame(3.5);
                        assert!(rt.state.shell.overlays.menu.is_some(), "{case}");
                        assert_eq!(rt.state.selection_in_order(), picked, "{case}");
                        rt.update(|s, _| s.shell.overlays.menu = None);
                        let _ = rt.frame(3.6);
                    }
                }
            }
        });
    }

    #[test]
    fn a_row_band_survives_scrolling_its_first_row_away() {
        on_big_stack(|| {
            let tree = TempTree::new("row-marquee-scroll");
            let (mut rt, dir) = full_rows(&tree, cajonera_core::ViewMode::List);
            let path = |i: u32| dir.join(format!("f{i:03}.txt"));
            let (row, handle) = row_and_handle(&rt, &path(2));
            let (x, y) = (handle[0] + handle[2] + 20.0, row[1] + row[3] * 0.5);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + 10.0, y + row[3]);
            let _ = rt.frame(1.0);
            for i in 0..40 {
                rt.wheel(x, y, -row[3] * 2.0);
                let _ = rt.frame(1.1 + 0.1 * f64::from(i));
            }
            rt.pointer_move(x + 12.0, y + row[3]);
            let _ = rt.frame(6.0);
            rt.pointer_up(x + 12.0, y + row[3]);
            let _ = rt.frame(6.1);
            let picked = rt.state.selection_in_order();
            let under = rt
                .state
                .files_pane()
                .unwrap()
                .entries()
                .iter()
                .position(|entry| {
                    rt.presented(&crate::views::files::row_key(&entry.path()))
                        .is_some_and(|r| r.0[1] <= y + row[3] && y + row[3] < r.0[1] + r.0[3])
                });
            assert_eq!(picked.first(), Some(&path(2)));
            assert_eq!(picked.last(), Some(&path(under.unwrap() as u32)));
        });
    }

    /// The key of entry `path` in the listing of `mode`; `inactive` is the pane it is in when
    /// that pane is not the active one.
    fn listing_key(
        mode: cajonera_core::ViewMode,
        inactive: Option<cajonera_core::PaneId>,
        path: &Path,
    ) -> String {
        match inactive {
            Some(pane) if mode == cajonera_core::ViewMode::Grid => {
                format!("p{}:{}", pane.0, path.display())
            }
            _ => crate::views::files::row_key(path).into_owned(),
        }
    }

    #[test]
    fn a_band_follows_the_wheel_in_every_view() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for mode in [ViewMode::Details, ViewMode::List, ViewMode::Grid] {
                for active in [true, false] {
                    let tree = TempTree::new("band-wheel");
                    // Paths with `/` on every system; the files need not exist.
                    let dir = PathBuf::from("/cajonera-band-wheel/100% files");
                    let path = |i: u32| dir.join(format!("f{i:03}.txt"));
                    let (mut rt, pane) = if active {
                        (full_rows_in(&dir, mode), None)
                    } else {
                        let (rt, pane) = full_rows_beside(tree.path(), &dir, mode);
                        (rt, Some(pane))
                    };
                    let rect = |rt: &Runtime<AppState>, i: u32| {
                        rt.presented(&listing_key(mode, pane, &path(i)))
                            .map(|r| r.0)
                    };
                    let first = rect(&rt, 2).expect("mounted");
                    // A row's empty part, or the gap before a tile.
                    let (x, y) = if mode == ViewMode::Grid {
                        (first[0] - 1.0, first[1] + 5.0)
                    } else {
                        (first[0] + first[2] * 0.6, first[1] + first[3] * 0.5)
                    };
                    let end = (x + 30.0, y + 40.0);
                    rt.pointer_move(x, y);
                    rt.pointer_down(x, y);
                    rt.pointer_move(x + 10.0, y + 30.0);
                    let _ = rt.frame(1.0);
                    for i in 0..40 {
                        rt.wheel(x, y, -50.0);
                        let _ = rt.frame(1.1 + 0.1 * f64::from(i));
                    }
                    assert!(
                        rect(&rt, 2).is_none_or(|r| r[1] + r[3] < 0.0),
                        "{mode:?} {active}: the first entry is far off screen"
                    );
                    rt.pointer_move(end.0, end.1);
                    let _ = rt.frame(6.0);
                    let under = (0..200)
                        .find(|&i| {
                            rect(&rt, i).is_some_and(|r| {
                                (r[0]..r[0] + r[2]).contains(&end.0)
                                    && (r[1]..r[1] + r[3]).contains(&end.1)
                            })
                        })
                        .expect("an entry under the pointer");
                    rt.pointer_up(end.0, end.1);
                    let _ = rt.frame(6.1);
                    let picked = rt.state.selection_in_order();
                    assert_eq!(picked.first(), Some(&path(2)), "{mode:?} {active}");
                    assert_eq!(picked.last(), Some(&path(under)), "{mode:?} {active}");
                }
            }
        });
    }

    #[test]
    fn the_path_never_slides_under_the_search_field() {
        on_big_stack(|| {
            let tree = TempTree::new("toolbar-room");
            let dir = tree.path().join("Downloads").join("Programs");
            for width in [1600.0_f32, 1180.0, 1050.0, 1000.0, 900.0, 860.0] {
                for inspector in [false, true] {
                    let mut state = drag_state(&dir, vec![entry(0, dir.join("a.txt"))]);
                    state.shell.inspector_open = inspector;
                    state.sync_shell();
                    let mut rt = Runtime::new(state, app_view, (width, 760.0), Env::new(true, 1.0));
                    for i in 0..6 {
                        let _ = rt.frame(0.2 * f64::from(i));
                    }
                    let at = |key: &str| rt.presented(key).map(|r| r.0);
                    let elements = rt.elements();
                    let right = elements
                        .iter()
                        .filter(|el| {
                            el.key
                                .as_deref()
                                .is_some_and(|key| key.starts_with("crumb/"))
                        })
                        .map(|el| el.target[0] + el.target[2])
                        .fold(0.0, f32::max);
                    let current = elements
                        .iter()
                        .find(|el| {
                            el.key.as_deref().is_some_and(|key| {
                                key.starts_with("crumb/") && key.ends_with("Programs")
                            })
                        })
                        .expect("the current folder")
                        .target;
                    let search = at("toolbar/search/container").expect("search");
                    if at("toolbar/views").is_none() {
                        at("toolbar/overflow").expect("overflow");
                    }
                    assert!(
                        right <= search[0],
                        "{width}/{inspector}: {right} {search:?}"
                    );
                    assert!(current[2] >= 30.0, "{width}/{inspector}: {current:?}");
                }
            }
        });
    }

    #[test]
    fn grouping_keeps_its_slot_and_only_works_in_icons_view() {
        on_big_stack(|| {
            let tree = TempTree::new("group-slot");
            let mut rt = runtime_with(drag_state(tree.path(), Vec::new()));
            let _ = rt.frame(0.1);
            let key = "toolbar/group-by-kind";
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            assert!(!rt.state.files_pane().unwrap().group_by_kind());
            rt.update(|s, _| s.set_view_mode(toolbar::ViewMode::Icons));
            let _ = rt.frame(0.2);
            assert_eq!(rt.find(key), Some((x, y)));
            rt.click(key);
            assert!(rt.state.files_pane().unwrap().group_by_kind());
        });
    }

    #[test]
    fn folding_the_toolbar_keeps_the_search_field_focused() {
        on_big_stack(|| {
            let tree = TempTree::new("toolbar-focus");
            let mut rt = runtime_with(drag_state(tree.path(), Vec::new()));
            let _ = rt.frame(0.1);
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.2);
            assert!(rt.find("toolbar/views").is_some());
            rt.update(|s, _| {
                s.shell.inspector_open = true;
                s.sync_shell();
            });
            for i in 0..6 {
                let _ = rt.frame(0.3 + 0.2 * f64::from(i));
            }
            assert!(rt.find("toolbar/views").is_none(), "the switcher folded");
            let search = rt
                .elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some("toolbar/search"))
                .expect("search");
            assert!(search.focused);
        });
    }

    #[test]
    fn a_long_name_without_spaces_wraps_inside_its_tile() {
        let font = theme::TYPE_SMALL.rune();
        let name = "OpenWren_0.1.12_x64-setup.exe";
        on_big_stack(move || {
            assert!(rune::text::measure(name, &[], font, Some(96.0)).0 > 96.0);
            let tree = TempTree::new("grid-long-name");
            let dir = tree.path().join("files");
            // One word that needs two lines only if it may break inside.
            let long = "informe_final_version_2026";
            let mut state = drag_state(&dir, vec![entry(0, dir.join(long))]);
            let pane = state.active_pane_id().unwrap();
            state
                .files
                .get_mut(&pane)
                .unwrap()
                .set_mode(cajonera_core::ViewMode::Grid);
            state.pane_mut(pane).unwrap().view = cajonera_core::ViewMode::Grid;
            state.sync_shell();
            let mut rt = runtime_with(state);
            let _ = rt.frame(0.1);
            let label = text_rect(&rt, long);
            assert!(
                label[3] >= 2.0 * font.line_height - 1.0,
                "two lines: {label:?}"
            );
        });
    }

    #[test]
    fn menus_share_one_column_for_icons_and_checks() {
        on_big_stack(|| {
            let label_x = |checked: bool, icon: bool| {
                let (mut state, _, _) = state_with_files();
                let mut menu = super::keys::context_menu_model(&state);
                menu.items.truncate(1);
                menu.items[0].key = if icon { "copy" } else { "plain" }.into();
                menu.items[0].checked = checked;
                let label = menu.items[0].label.clone();
                state
                    .shell
                    .overlays
                    .open_menu(menu.clone(), Some((20.0, 20.0)), None);
                let mut rt = runtime_with(state);
                let _ = rt.frame(1.0);
                let rect = menu_rect(&rt);
                text_rect(&rt, &label)[0] - rect[0]
            };
            let plain = label_x(false, false);
            let marked = label_x(false, true);
            assert!(plain <= 15.5);
            assert!((marked - plain - 25.0).abs() < 1.0);
            assert_eq!(marked, label_x(true, false));
            assert_eq!(marked, label_x(true, true));
        });
    }

    #[test]
    fn photos_marquee_selects_in_either_pane() {
        on_big_stack(|| {
            let tree = TempTree::new("photos-marquee");
            let (mut rt, [first, second], dirs) = photo_panes(&tree, 6);
            for (pane, dir) in [(second, &dirs[1]), (first, &dirs[0])] {
                let rect = |rt: &Runtime<AppState>, i: usize| {
                    let key = format!("photo/{}", dir.join(format!("p{i:03}.png")).display());
                    rt.presented(&key).expect("tile").0
                };
                // From the side margin of the first tile across to the second.
                let (a, b) = (rect(&rt, 0), rect(&rt, 1));
                rt.pointer_move(a[0] - 6.0, a[1] + 10.0);
                rt.pointer_down(a[0] - 6.0, a[1] + 10.0);
                rt.pointer_move(b[0] + 20.0, b[1] + 30.0);
                let _ = rt.frame(1.0);
                rt.pointer_up(b[0] + 20.0, b[1] + 30.0);
                let _ = rt.frame(1.1);
                assert_eq!(rt.state.active_pane_id(), Some(pane));
                assert_eq!(
                    rt.state.selection_in_order(),
                    [dir.join("p000.png"), dir.join("p001.png")]
                );
            }
        });
    }

    #[test]
    fn photos_pane_survives_focus_moving_to_the_other_pane() {
        on_big_stack(|| {
            let tree = TempTree::new("photos-split");
            let (mut rt, [first, second], dirs) = photo_panes(&tree, 120);
            let key = |pane: usize, i: usize| {
                format!(
                    "photo/{}",
                    dirs[pane].join(format!("p{i:03}.png")).display()
                )
            };

            // Scroll the active wall to its end with the keyboard.
            click_with(&mut rt, &key(0, 0), rune::Mods::NONE);
            press(&mut rt, Key::End, rune::Mods::NONE);
            for i in 0..30 {
                let _ = rt.frame(2.0 + 0.1 * f64::from(i));
            }
            let last = rt.presented(&key(0, 119)).expect("End reveals the last").0;

            // First click in the other pane selects there.
            click_with(&mut rt, &key(1, 1), rune::Mods::NONE);
            for i in 0..10 {
                let _ = rt.frame(6.0 + 0.1 * f64::from(i));
            }
            assert_eq!(rt.state.active_pane_id(), Some(second));
            assert_eq!(rt.state.selection_in_order(), [dirs[1].join("p001.png")]);
            assert_eq!(
                rt.state.files[&first].mode(),
                cajonera_core::ViewMode::Photos
            );
            let after = rt
                .presented(&key(0, 119))
                .expect("the wall stays mounted")
                .0;
            assert!(
                (after[1] - last[1]).abs() < 1.0,
                "the scroll position is kept: {last:?} -> {after:?}"
            );
            assert!(
                rt.state.files[&first]
                    .files()
                    .selection
                    .is_selected(&dirs[0].join("p119.png")),
                "and so is its selection"
            );

            // Ctrl+click back in the first pane adds to that selection.
            click_with(&mut rt, &key(0, 118), rune::Mods::CTRL);
            assert_eq!(rt.state.active_pane_id(), Some(first));
            assert_eq!(rt.state.selection_in_order().len(), 2);

            // A picture drags straight out of the unfocused pane.
            let (x, y) = rt.find(&key(1, 0)).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + 30.0, y);
            let _ = rt.frame(8.0);
            assert!(rt.is_app_dragging());
            assert!(rt.state.drag.dragging.contains(&dirs[1].join("p000.png")));
            rt.pointer_up(2.0, 2.0);
        });
    }

    #[test]
    fn quick_preview_bounds_long_documents() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            let path = root.join("a.txt");
            state.window_size.set((1180., 760.));
            state.quick_preview = Some(path.clone());
            state.preview = crate::preview::Preview::with_text(
                path,
                (0..200).map(|i| format!("markup-{i}\n")).collect(),
            );
            let mut rt = runtime_with(state);
            let _ = rt.frame(0.);
            let first = text_rect(&rt, "markup-0");
            let footer = rt
                .elements()
                .into_iter()
                .find(|e| e.text.as_deref().is_some_and(|s| s.contains("  \u{b7}  ")))
                .unwrap()
                .target;
            assert!(first[1] < footer[1]);
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("markup-199"))
            );
            assert!(
                rt.elements()
                    .iter()
                    .filter(|e| e.text.as_deref().is_some_and(|s| s.starts_with("markup-")))
                    .all(|e| e.target[1] + e.target[3] <= footer[1])
            );
        });
    }

    #[test]
    fn quick_preview_zooms_text_with_the_keys_and_the_wheel() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            rt.state.window_size.set((1180., 760.));
            rt.state.preview =
                crate::preview::Preview::with_text(root.join("a.txt"), "first\nsecond".into());
            let icons = rt.state.icon_size;
            let space = Key::Text(" ".into());
            rt.update(|_, tx| tx.focus("files/details", true));
            let _ = rt.frame(0.0);
            press(&mut rt, space.clone(), rune::Mods::NONE);
            let line =
                |rt: &Runtime<AppState>| text_rect(rt, "second")[1] - text_rect(rt, "first")[1];
            assert_eq!(line(&rt), 16.0);
            press(&mut rt, Key::Command('+'), rune::Mods::CTRL);
            assert!((line(&rt) - 17.6).abs() < 0.6, "{}", line(&rt));
            press(&mut rt, Key::Command('0'), rune::Mods::CTRL);
            assert_eq!(line(&rt), 16.0);
            press(&mut rt, Key::Command('-'), rune::Mods::CTRL);
            assert!(line(&rt) < 16.0);

            rt.pointer_move(590.0, 380.0);
            let mut now = 1.0;
            let mut turn = |rt: &mut Runtime<AppState>, ticks: f32, mods: rune::Mods| {
                let event = rune::WheelEvent::new(0.0, ticks * 48.0)
                    .at(590.0, 380.0)
                    .ticks(Some(ticks))
                    .mods(mods);
                rt.wheel_event(event);
                now += 0.1;
                let _ = rt.frame(now);
            };
            turn(&mut rt, 1.0, rune::Mods::NONE);
            assert!(line(&rt) < 16.0, "a plain wheel does not zoom");
            turn(&mut rt, 30.0, rune::Mods::CTRL);
            assert_eq!(line(&rt), 48.0, "three times as large at most");
            assert_eq!(
                rt.state.icon_size, icons,
                "the files behind stay as they are"
            );

            press(&mut rt, space.clone(), rune::Mods::NONE);
            press(&mut rt, space, rune::Mods::NONE);
            assert_eq!(line(&rt), 16.0, "it opens at the normal size");
        });
    }

    /// The boxes painted behind selected text in the theme's colour.
    fn selection_marks(rt: &Runtime<AppState>) -> Vec<[f32; 4]> {
        let mark = rt.state.appearance().palette().text_selection();
        let alpha = f32::from(mark.a) / 255.0;
        let fill = [mark.r, mark.g, mark.b].map(|c| f32::from(c) / 255.0 * alpha);
        rt.instances()
            .iter()
            .filter(|inst| {
                let near = |a: f32, b: f32| (a - b).abs() < 0.01;
                near(inst.fill[3], alpha) && (0..3).all(|c| near(inst.fill[c], fill[c]))
            })
            .map(|inst| inst.rect)
            .filter(|rect| rect[2] > 0.0 && rect[3] > 0.0)
            .collect()
    }

    #[test]
    fn quick_preview_text_can_be_selected_and_copied() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            let long = "word ".repeat(60);
            let body: String = (0..300).map(|i| format!("\tline {i}\r\n")).collect();
            let text = format!("first line\r\n{long}\r\n{body}");
            state.window_size.set((1180., 760.));
            state.quick_preview = Some(root.join("a.txt"));
            state.preview = crate::preview::Preview::with_text(root.join("a.txt"), text.clone());
            let mut rt = runtime_with(state);
            let clipboard = rune::clipboard::memory();
            rt.use_clipboard(&clipboard);
            let copied = |rt: &mut Runtime<AppState>| {
                press(rt, Key::Command('c'), rune::Mods::CTRL);
                clipboard
                    .text()
                    .map(|text| text.to_string())
                    .unwrap_or_default()
            };

            // From the middle of the first line to the middle of a wrapped one.
            let from = text_rect(&rt, "first line");
            let mid = |r: [f32; 4]| r[1] + r[3] / 2.0;
            let advance = rune::text::measure("M", &[], theme::TYPE_MONO.rune().mono(), None).0;
            let start = (from[0] + advance * 6.0, mid(from));
            rt.pointer_move(start.0, start.1);
            rt.pointer_down(start.0, start.1);
            for step in 1..=4 {
                let _ = rt.frame(f64::from(step) / 60.0);
                rt.pointer_move(from[0] + advance * 3.0, start.1 + 8.0 * step as f32);
            }
            rt.pointer_up(from[0] + advance * 3.0, start.1 + 32.0);
            let _ = rt.frame(1.0);
            let marks = selection_marks(&rt);
            assert!(marks.len() >= 2, "both lines are marked: {marks:?}");
            assert_eq!(
                marks[0][0].round(),
                start.0.round(),
                "from the letter pressed"
            );
            let part = copied(&mut rt);
            assert!(part.starts_with("line\r\nword word"), "{part:?}");
            assert_eq!(
                part.matches('\n').count(),
                1,
                "wrapping adds no breaks: {part:?}"
            );
            assert!(text.contains(&part));
            assert!(
                rt.state.clipboard.sources.is_empty(),
                "the file is not copied"
            );
            assert!(rt.state.quick_preview.is_some());

            press(&mut rt, Key::Command('a'), rune::Mods::CTRL);
            let _ = rt.frame(2.0);
            assert_eq!(copied(&mut rt), text.trim_end(), "all of it, tabs included");

            rt.update(|_, tx| tx.clear_text_selection());
            let _ = rt.frame(3.0);
            press(&mut rt, Key::Command('c'), rune::Mods::CTRL);
            assert_eq!(clipboard.text().unwrap().as_str(), text.trim_end());
            assert!(rt.state.clipboard.sources.is_empty(), "nothing to copy");

            press(&mut rt, Key::Escape, rune::Mods::NONE);
            assert!(rt.state.quick_preview.is_none(), "Escape still closes it");
        });
    }

    #[test]
    fn quick_preview_copies_markdown_with_its_lists() {
        on_big_stack(|| {
            let (mut state, _, root) = state_with_files();
            let path = root.join("a.txt");
            let doc = cajonera_core::preview::parse_markdown(
                "# Title\n\nSome **bold** text\n\n- one\n- [x] two\n",
            );
            state.window_size.set((1180., 760.));
            state.quick_preview = Some(path.clone());
            state.preview = crate::preview::Preview::with_content(
                path,
                crate::preview::PreviewContent::Markdown(doc),
            );
            let mut rt = runtime_with(state);
            let clipboard = rune::clipboard::memory();
            rt.use_clipboard(&clipboard);
            assert!(selection_marks(&rt).is_empty());
            press(&mut rt, Key::Command('a'), rune::Mods::CTRL);
            let _ = rt.frame(1.0);
            assert!(selection_marks(&rt).len() >= 4, "every block is marked");
            press(&mut rt, Key::Command('c'), rune::Mods::CTRL);
            assert_eq!(
                clipboard.text().unwrap_or_default().as_str(),
                "Title\n\nSome bold text\n\n- one\n- [x] two"
            );
        });
    }

    #[test]
    fn quick_preview_zooms_a_picture_around_its_middle() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let path = root.join("a.png");
            state.window_size.set((1180., 760.));
            let files = state.files.get_mut(&pane).unwrap();
            files.change_directory(root, vec![entry(0, path.clone())]);
            files.files_mut().selection.select_only(&path);
            let generation = cajonera_core::Generation(1);
            files
                .files_mut()
                .note_thumb_request(generation, path.clone());
            assert!(files.files_mut().accept_thumb(
                generation,
                &path,
                cajonera_core::ThumbKey(1),
                200,
                100,
                vec![0; 200 * 100 * 4],
            ));
            state.quick_preview = Some(path);
            let mut rt = runtime_with(state);
            let rect = |rt: &Runtime<AppState>, key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} is mounted"))
                    .rect
            };
            let start = rect(&rt, "quick-preview/thumb");
            assert!((start[2] - 935.6).abs() < 1.5, "{start:?}");
            for step in 1..=7 {
                press(&mut rt, Key::Command('+'), rune::Mods::CTRL);
                let _ = rt.frame(f64::from(step));
                let picture = rect(&rt, "quick-preview/thumb");
                let room = rect(&rt, "quick-preview/picture");
                let dialog = rect(&rt, "quick-preview");
                assert!(dialog[2] <= 1132.5 && dialog[3] <= 712.5, "{dialog:?}");
                assert!((picture[2] / picture[3] - 2.0).abs() < 0.02, "{picture:?}");
                for (at, size) in [(0, 2), (1, 3)] {
                    let middle = picture[at] + picture[size] / 2.0;
                    let wanted = room[at] + room[size] / 2.0;
                    assert!(
                        (middle - wanted).abs() < 1.5,
                        "step {step}: {picture:?} in {room:?}"
                    );
                }
            }
            let end = rect(&rt, "quick-preview/thumb");
            assert!((end[2] - 2806.8).abs() < 3.0, "three times: {end:?}");

            // Dragging takes the picture along, up to its edges.
            let (x, y) = (590.0, 380.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            let mut now = 20.0;
            let mut drag = |rt: &mut Runtime<AppState>, dx: f32, dy: f32| {
                rt.pointer_move(x + dx, y + dy);
                now += 0.1;
                let _ = rt.frame(now);
                rect(rt, "quick-preview/thumb")
            };
            drag(&mut rt, 10.0, 5.0);
            let moved = drag(&mut rt, 100.0, 40.0);
            assert!((moved[0] - end[0] - 100.0).abs() < 1.5, "{end:?} {moved:?}");
            assert!((moved[1] - end[1] - 40.0).abs() < 1.5, "{end:?} {moved:?}");
            let edge = drag(&mut rt, 900.0, 900.0);
            let room = rect(&rt, "quick-preview/picture");
            assert!((edge[0] - room[0]).abs() < 1.5, "{edge:?} in {room:?}");
            assert!((edge[1] - room[1]).abs() < 1.5, "{edge:?} in {room:?}");
            rt.pointer_up(x + 900.0, y + 900.0);
            let _ = rt.frame(40.0);
            assert!(rt.state.quick_preview.is_some(), "a drag does not close it");
            assert!(rt.state.preview_pan.is_none());

            // The wheel zooms around the pointer.
            let (x, y) = (room[0] + 300.0, room[1] + 200.0);
            let under = |rt: &Runtime<AppState>| {
                let r = rect(rt, "quick-preview/thumb");
                ((x - r[0]) / r[2], (y - r[1]) / r[3])
            };
            rt.pointer_move(x, y);
            let before = under(&rt);
            let event = rune::WheelEvent::new(0.0, -48.0)
                .at(x, y)
                .ticks(Some(-1.0))
                .mods(rune::Mods::CTRL);
            rt.wheel_event(event);
            let _ = rt.frame(50.0);
            assert!(rect(&rt, "quick-preview/thumb")[2] < edge[2]);
            let after = under(&rt);
            // The edges of the picture stay at the edges of the room, so allow what that moves.
            assert!((before.0 - after.0).abs() < 0.05, "{before:?} {after:?}");
            assert!((before.1 - after.1).abs() < 0.08, "{before:?} {after:?}");

            // Ctrl+- still zooms Quick Look even after clicking the image (not the close button).
            let before_key = rect(&rt, "quick-preview/thumb")[2];
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(55.0);
            press(&mut rt, Key::Command('-'), rune::Mods::CTRL);
            let _ = rt.frame(60.0);
            assert!(
                rect(&rt, "quick-preview/thumb")[2] < before_key,
                "Ctrl+- after clicking the image should still zoom Quick Look"
            );
        });
    }

    #[test]
    fn quick_preview_preserves_selection_and_leaves_search_alone() {
        on_big_stack(|| {
            let (state, _, root) = state_with_files();
            let mut rt = runtime_with(state);
            let space = Key::Text(" ".into());
            rt.update(|_, tx| tx.focus("files/details", true));
            let _ = rt.frame(0.0);
            for close in [space.clone(), Key::Escape] {
                press(&mut rt, space.clone(), rune::Mods::NONE);
                assert!(rt.find("quick-preview").is_some());
                press(&mut rt, close, rune::Mods::NONE);
                assert!(rt.state.quick_preview.is_none());
                assert_eq!(
                    rt.state.selected_entry().unwrap().path(),
                    root.join("a.txt")
                );
            }
            press(&mut rt, Key::Command(' '), rune::Mods::CMD);
            assert!(rt.state.selected_entry().is_none());
            press(&mut rt, Key::Command(' '), rune::Mods::CMD);
            assert!(rt.state.selected_entry().is_some());
            rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = rt.frame(0.0);
            press(&mut rt, space, rune::Mods::NONE);
            assert!(rt.state.quick_preview.is_none());
        });
    }

    #[test]
    fn rich_previews_start_at_the_top_and_scroll_inside_the_dialog() {
        use cajonera_core::preview::{ArchiveListing, ArchiveTreeRow, parse_markdown};
        on_big_stack(|| {
            let source: String = (0..200).map(|i| format!("item-{i:03}\n\n")).collect();
            let rows = (0..200)
                .map(|i| ArchiveTreeRow {
                    name: format!("item-{i:03}"),
                    depth: 0,
                    is_dir: false,
                    size: 1,
                })
                .collect();
            let archive = ArchiveListing {
                format: "ZIP",
                file_count: 200,
                dir_count: 0,
                total_uncompressed_bytes: 200,
                truncated: false,
                rows,
            };
            for content in [
                crate::preview::PreviewContent::Markdown(parse_markdown(&source)),
                crate::preview::PreviewContent::Archive(archive),
            ] {
                let (mut state, _, root) = state_with_files();
                let path = root.join("a.txt");
                state.window_size.set((1180., 760.));
                state.quick_preview = Some(path.clone());
                state.preview = crate::preview::Preview::with_content(path, content);
                let mut rt = runtime_with(state);
                let _ = rt.frame(0.);
                // The dialog is 540 px high in the middle of the window.
                let top = 110.;
                let first = text_rect(&rt, "item-000");
                assert!(first[1] > top && first[1] < top + 110., "{first:?}");
                rt.wheel(590., 380., -200.);
                for i in 1..60 {
                    let _ = rt.frame(f64::from(i) / 60.);
                }
                let after = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.text.as_deref() == Some("item-000"))
                    .map(|e| e.rect[1]);
                assert!(after.is_none_or(|y| y < top), "{after:?}");
            }
        });
    }

    #[test]
    fn quick_preview_renders_markdown_toggle_and_archive_tree() {
        on_big_stack(|| {
            let (mut state, pane, root) = state_with_files();
            let md_path = root.join("notes.md");
            let zip_path = root.join("bundle.zip");
            let files = state.files.get_mut(&pane).unwrap();
            files.set_entries(vec![entry(0, md_path.clone()), entry(1, zip_path.clone())]);
            files.files_mut().selection.select_only(&md_path);
            state.window_size.set((1180., 760.));
            state.quick_preview = Some(md_path.clone());
            let doc = cajonera_core::preview::parse_markdown("# Heading\n\n- [x] Done\n");
            state.preview = crate::preview::Preview::with_content(
                md_path.clone(),
                crate::preview::PreviewContent::Markdown(doc),
            );
            let mut rt = runtime_with(state);
            let _ = rt.frame(0.0);
            assert!(rt.find("quick-preview/markdown").is_some());
            assert!(rt.find("quick-preview/source-toggle").is_some());

            // Toggle to plain text source by clicking the toggle button.
            let (tx, ty) = rt.find("quick-preview/source-toggle").unwrap();
            rt.pointer_down(tx, ty);
            rt.pointer_up(tx, ty);
            let _ = rt.frame(0.016);
            assert!(rt.find("quick-preview/text").is_some());

            // Step to the next file with Right arrow.
            press(&mut rt, Key::Right, rune::Mods::NONE);
            assert_eq!(rt.state.quick_preview.as_ref(), Some(&zip_path));
            assert_eq!(rt.state.selected_entry().unwrap().path(), zip_path);

            // Step back with Left arrow.
            press(&mut rt, Key::Left, rune::Mods::NONE);
            assert_eq!(rt.state.quick_preview.as_ref(), Some(&md_path));

            // Render archive tree in Quick Look.
            rt.update(|s, _| {
                s.quick_preview = Some(zip_path.clone());
                s.files
                    .get_mut(&pane)
                    .unwrap()
                    .files_mut()
                    .selection
                    .select_only(&zip_path);
                s.preview = crate::preview::Preview::with_content(
                    zip_path.clone(),
                    crate::preview::PreviewContent::Archive(
                        cajonera_core::preview::ArchiveListing {
                            format: "ZIP",
                            file_count: 1,
                            dir_count: 1,
                            total_uncompressed_bytes: 42,
                            truncated: false,
                            rows: vec![
                                cajonera_core::preview::ArchiveTreeRow {
                                    name: "src".into(),
                                    depth: 0,
                                    is_dir: true,
                                    size: 0,
                                },
                                cajonera_core::preview::ArchiveTreeRow {
                                    name: "main.rs".into(),
                                    depth: 1,
                                    is_dir: false,
                                    size: 42,
                                },
                            ],
                        },
                    ),
                );
            });
            let _ = rt.frame(0.032);
            assert!(rt.find("quick-preview/archive").is_some());
        });
    }

    #[test]
    fn keyboard_navigation_reveals_the_cursor_in_every_view() {
        on_big_stack(|| {
            use cajonera_core::ViewMode;
            for (mode, view) in [
                (ViewMode::Details, "files/details"),
                (ViewMode::List, "files/list"),
                (ViewMode::Columns, "files/list"),
                (ViewMode::Grid, "files/grid"),
            ] {
                let (mut state, pane, root) = state_with_files();
                let path = |i: u32| root.join(format!("f{i:03}.txt"));
                let files = state.files.get_mut(&pane).unwrap();
                files.set_entries((0..500).map(|i| entry(i, path(i))).collect());
                files.set_mode(mode);
                let mut rt = runtime_with(state);
                rt.update(|_, tx| tx.focus(view, true));
                let mut now = 0.0;
                let mut settle = |rt: &mut Runtime<AppState>| {
                    for _ in 0..20 {
                        now += 0.1;
                        let _ = rt.frame(now);
                    }
                };
                settle(&mut rt);
                for (key, i) in [(Key::End, 499), (Key::Home, 0)] {
                    press(&mut rt, key, rune::Mods::NONE);
                    settle(&mut rt);
                    let [_, y, _, h] = rt
                        .presented(&crate::views::files::row_key(&path(i)))
                        .unwrap_or_else(|| panic!("{mode:?}: entry {i} is mounted"))
                        .0;
                    let [_, top, _, height] = rt.presented(&format!("{view}/viewport")).unwrap().0;
                    assert!(
                        y >= top - 1.0 && y + h <= top + height + 1.0,
                        "{mode:?}: entry {i} at {y}+{h} shows inside {top}+{height}"
                    );
                }
            }
        });
    }

    // ---- Columns view ---------------------------------------------------------------

    /// `one/{two/{deep/, x.txt}, a.txt}` beside `other/`, open at `one` in Columns.
    fn columns_runtime(tree: &TempTree) -> (Runtime<AppState>, PathBuf) {
        let one = tree.path().join("one");
        std::fs::create_dir_all(one.join("two").join("deep")).unwrap();
        std::fs::create_dir_all(tree.path().join("other")).unwrap();
        std::fs::write(one.join("two").join("x.txt"), b"x").unwrap();
        std::fs::write(one.join("a.txt"), b"hello columns").unwrap();
        let mut state = drag_state(&one, Vec::new());
        state.startup = crate::state::Startup::Ready;
        state.set_view_mode(toolbar::ViewMode::Columns);
        let pane = state.active_pane_id().unwrap();
        state.start_listing(pane, one.clone());
        let mut rt = runtime_with(state);
        columns_until(&mut rt, "first listing", |rt| {
            rt.state.files_pane().unwrap().entries().len() == 2
                && sorted(rt)
                && side_ready(rt, tree.path())
        });
        (rt, one)
    }

    /// The order arrives after the entries: folders come first once it has.
    fn sorted(rt: &Runtime<AppState>) -> bool {
        let entries = rt.state.files_pane().unwrap().entries();
        entries.first().is_some_and(|entry| entry.kind.is_dir())
    }

    fn side_ready(rt: &Runtime<AppState>, dir: &Path) -> bool {
        rt.state
            .files_pane()
            .and_then(|files| files.files().columns.column(dir))
            .is_some_and(|column| column.listing == files::columns::SideListing::Ready)
    }

    fn columns_until(
        rt: &mut Runtime<AppState>,
        label: &str,
        mut done: impl FnMut(&Runtime<AppState>) -> bool,
    ) {
        wait_for(label, Duration::from_secs(10), || {
            rt.update(|s, tx| {
                crate::poll::poll(s, 0.0, tx);
            });
            let _ = rt.frame(0.1);
            done(rt)
        });
        let _ = rt.frame(1.0);
    }

    fn location(rt: &Runtime<AppState>) -> PathBuf {
        rt.state
            .workspace
            .active_pane()
            .unwrap()
            .nav
            .current
            .folder()
            .unwrap()
            .to_path_buf()
    }

    fn side_key(rt: &Runtime<AppState>, path: &Path) -> String {
        let pane = rt.state.active_pane_id().unwrap().0;
        format!(
            "{}/rows/{}",
            files::columns::column_key(pane, path.parent().unwrap()),
            files::row_key(path)
        )
    }

    /// Centre of the row of `path` in the side column that lists it.
    fn side_point(rt: &Runtime<AppState>, path: &Path) -> (f32, f32) {
        let key = side_key(rt, path);
        let row = files::row_key(path);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(&*row) && el.path.contains("columns%2F"))
            .unwrap_or_else(|| panic!("missing {key}"))
            .target;
        (x + w / 2.0, y + h / 2.0)
    }

    fn click_at(rt: &mut Runtime<AppState>, (x, y): (f32, f32)) {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        let _ = rt.frame(0.0);
    }

    #[test]
    fn columns_walk_in_and_out_with_the_keyboard() {
        on_big_stack(|| {
            let tree = TempTree::new("columns-keys");
            let (mut rt, one) = columns_runtime(&tree);
            let two = one.join("two");
            rt.update(|s, tx| focus_file_view(s, tx));
            let _ = rt.frame(0.0);
            press(&mut rt, Key::Down, rune::Mods::NONE);
            assert_eq!(rt.state.selection_in_order(), std::slice::from_ref(&two));
            columns_until(&mut rt, "contents of two", |rt| side_ready(rt, &two));
            side_point(&rt, &two.join("x.txt"));

            press(&mut rt, Key::Right, rune::Mods::NONE);
            assert_eq!(location(&rt), two);
            assert!(
                side_ready(&rt, &one),
                "the folder left is not read again to show it"
            );
            columns_until(&mut rt, "two is listed", |rt| {
                rt.state.selection_in_order() == [two.join("deep")] && sorted(rt)
            });
            press(&mut rt, Key::Down, rune::Mods::NONE);
            assert_eq!(rt.state.selection_in_order(), [two.join("x.txt")]);
            press(&mut rt, Key::Right, rune::Mods::NONE);
            assert_eq!(location(&rt), two, "a file has nothing to go into");

            press(&mut rt, Key::Left, rune::Mods::NONE);
            assert_eq!(location(&rt), one);
            columns_until(&mut rt, "one is listed", |rt| {
                rt.state.selection_in_order() == [two.clone()] && sorted(rt)
            });
            // The text preview reads the selected file with the side panel closed.
            // On Linux the app reads it in a copy of its own process, which in a unit
            // test is the test binary: only the answer can be checked here, and
            // `tests/preview_worker.rs` covers the text.
            press(&mut rt, Key::Down, rune::Mods::NONE);
            columns_until(&mut rt, "text preview", |rt| {
                rt.state
                    .selected_entry()
                    .and_then(|entry| rt.state.preview.text_for(entry))
                    .is_some_and(|text| {
                        if cfg!(target_os = "linux") {
                            text != crate::i18n::t("common.loading")
                        } else {
                            text == "hello columns"
                        }
                    })
            });
        });
    }

    #[test]
    fn clicks_in_the_other_columns_select_there_and_a_double_click_opens() {
        on_big_stack(|| {
            let tree = TempTree::new("columns-clicks");
            let (mut rt, one) = columns_runtime(&tree);
            let two = one.join("two");
            let other = tree.path().join("other");
            click_with(&mut rt, &files::row_key(&two), rune::Mods::NONE);
            columns_until(&mut rt, "contents of two", |rt| side_ready(rt, &two));

            let point = side_point(&rt, &two.join("deep"));
            click_at(&mut rt, point);
            assert_eq!(location(&rt), two);
            columns_until(&mut rt, "deep is selected", |rt| {
                rt.state.selection_in_order() == [two.join("deep")]
            });
            // The columns may have moved: the second press still belongs to `deep`.
            rt.state.files_pane_mut().files_mut().columns.renew_press();
            click_at(&mut rt, point);
            assert_eq!(location(&rt), two.join("deep"));

            rt.update(|s, _| s.navigate(two.display().to_string()));
            columns_until(&mut rt, "back to two", |rt| side_ready(rt, &one));
            std::thread::sleep(Duration::from_millis(550));
            let point = side_point(&rt, &one.join("a.txt"));
            rt.pointer_move(point.0, point.1);
            rt.secondary_down(point.0, point.1);
            rt.secondary_up(point.0, point.1);
            let _ = rt.frame(0.0);
            assert_eq!(location(&rt), one);
            columns_until(&mut rt, "the entry menu", |rt| {
                rt.state.shell.overlays.menu.is_some()
            });
            assert_eq!(rt.state.selection_in_order(), [one.join("a.txt")]);
            assert!(menu_item(rt.state.shell.overlays.menu.as_ref().unwrap(), "rename").enabled);
            press(&mut rt, Key::Escape, rune::Mods::NONE);

            // A folder above takes a drop.
            columns_until(&mut rt, "the parent column", |rt| {
                side_ready(rt, tree.path())
            });
            let from = rt
                .find(&format!("handle/{}", one.join("a.txt").display()))
                .unwrap();
            let to = side_point(&rt, &other);
            rt.pointer_move(from.0, from.1);
            rt.pointer_down(from.0, from.1);
            rt.pointer_move(from.0 - 20.0, from.1);
            let _ = rt.frame(0.1);
            assert!(rt.is_app_dragging());
            rt.pointer_move(to.0, to.1);
            let _ = rt.frame(0.1);
            assert_eq!(rt.state.drag.target.as_deref(), Some(&*other));
            rt.pointer_up(to.0, to.1);
            let _ = rt.frame(0.1);
            columns_until(&mut rt, "the move", |_| other.join("a.txt").exists());
        });
    }

    #[test]
    fn a_menu_asked_in_another_column_waits_for_its_entry() {
        on_big_stack(|| {
            let tree = TempTree::new("columns-menu-late");
            let (mut rt, one) = columns_runtime(&tree);
            let file = one.join("a.txt");
            rt.update(|s, tx| {
                let pane = s.active_pane_id().unwrap();
                s.reveal_in_columns(pane, &file, false, Some((300.0, 200.0)), tx);
                // The listing is complete, but its rows have not arrived yet.
                let files = s.files.get_mut(&pane).unwrap();
                let rows = files.entries().to_vec();
                files.set_entries(Vec::new());
                files.files_mut().selection.select_only(&file);
                crate::columns::poll(s, tx);
                assert!(s.shell.overlays.menu.is_none());
                let files = s.files.get_mut(&pane).unwrap();
                files.set_entries(rows);
                crate::columns::poll(s, tx);
                assert!(s.shell.overlays.menu.is_some());
            });
        });
    }

    #[test]
    fn columns_draw_in_a_pane_without_the_keyboard_and_take_it_on_click() {
        on_big_stack(|| {
            let tree = TempTree::new("columns-inactive");
            let (mut rt, one) = columns_runtime(&tree);
            let columns = rt.state.active_pane_id().unwrap();
            rt.update(|s, tx| {
                s.split_pane(cajonera_core::SplitAxis::Vertical);
                s.set_view_mode(toolbar::ViewMode::Details);
                tx.instant();
            });
            columns_until(&mut rt, "both panes", |rt| {
                rt.state.visible_panes().len() == 2
            });
            assert_ne!(rt.state.active_pane_id(), Some(columns));
            let row = files::row_key(&one).into_owned();
            let [x, y, w, h] = rt
                .elements()
                .into_iter()
                .find(|el| {
                    el.key.as_deref() == Some(&row)
                        && el.path.contains(&format!("columns%2F{}", columns.0))
                })
                .expect("the parent column of the inactive pane")
                .target;
            click_at(&mut rt, (x + w / 2.0, y + h / 2.0));
            assert_eq!(rt.state.active_pane_id(), Some(columns));
            assert_eq!(location(&rt), tree.path());
        });
    }

    // ---- tab reordering and file drags that wait on a tab ---------------------

    #[test]
    fn tab_drag_previews_then_commits_without_activating_or_closing_a_tab() {
        on_big_stack(|| {
            let tree = TempTree::new("tab-reorder");
            let (mut state, _, [here, other]) = two_tabs(tree.path(), &["a.txt"]);
            let pane = state.active_pane_id();
            state.session_dirty = false;
            let mut rt = runtime_with(state);
            let source = format!("tab/{other}");
            let target = format!("tab/{here}");
            let (x, y) = element_center(&rt, &target).unwrap();
            for cancel in [true, false] {
                start_drag_from(&mut rt, &source);
                rt.pointer_move(x - 20.0, y);
                let _ = rt.frame(0.016);
                assert_eq!(rt.state.shell.tabs.insertion, Some(0));
                assert!(has_key(&rt, "tabs/insertion"));
                assert!(rt.state.drag.pending_tab.is_none());
                assert_eq!(rt.state.shell.tabs.tabs[0].id, here);
                if cancel {
                    press(&mut rt, Key::Escape, rune::Mods::NONE);
                }
                rt.pointer_up(x - 20.0, y);
                let _ = rt.frame(0.016);
                assert!(rt.state.shell.tabs.insertion.is_none());
                assert_eq!(rt.state.session_dirty, !cancel);
                assert_eq!(active_tab(&rt), here);
                assert_eq!(rt.state.active_pane_id(), pane);
                assert_eq!(rt.state.files_pane().unwrap().entries().len(), 1);
                assert!(!rt.state.workspace.can_reopen_tab());
                assert_eq!(
                    rt.state.shell.tabs.tabs[0].id,
                    if cancel { &here } else { &other }.as_str()
                );
            }

            // Moving right uses the gap after the target, accounting for removal.
            start_drag_from(&mut rt, &source);
            let (x, y) = element_center(&rt, &target).unwrap();
            rt.pointer_move(x + 20.0, y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.shell.tabs.insertion, Some(2));
            rt.pointer_up(x + 20.0, y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.shell.tabs.tabs[1].id, other);
            assert_eq!(active_tab(&rt), here);
        });
    }

    #[test]
    fn tab_drag_scrolls_to_the_last_gap_and_preserves_the_active_tab() {
        on_big_stack(|| {
            let tree = TempTree::new("tab-scroll");
            let (mut state, _, [here, _]) = two_tabs(tree.path(), &[]);
            for i in 2..9 {
                state.workspace.open_tab(
                    tree.path().join(i.to_string()),
                    cajonera_core::ViewMode::Details,
                );
            }
            state.workspace.activate_tab(0);
            state.sync_shell();
            let mut rt = runtime_with(state);
            let [x, y, w, h] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("tab-scroll"))
                .unwrap()
                .target;
            start_drag_from(&mut rt, &format!("tab/{here}"));
            let (x, y) = (x + w - 3.0, y + h * 0.5);
            rt.pointer_move(x, y);
            for _ in 0..180 {
                let _ = rt.frame(1.0 / 60.0);
                if rt.state.shell.tabs.insertion == Some(9) {
                    break;
                }
            }
            assert_eq!(rt.state.shell.tabs.insertion, Some(9));
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.active_index(), 8);
            assert_eq!(active_tab(&rt), here);
        });
    }

    #[test]
    fn tab_drag_outside_cancels_and_spacer_appends() {
        on_big_stack(|| {
            let tree = TempTree::new("tab-spacer");
            let (state, _, [here, _]) = two_tabs(tree.path(), &[]);
            let mut rt = runtime_with(state);
            for outside in [true, false] {
                start_drag_from(&mut rt, &format!("tab/{here}"));
                let (x, y) = hover_row(&mut rt, "tabs/spacer");
                assert_eq!(rt.state.shell.tabs.insertion, Some(2));
                let y = if outside { y + 300.0 } else { y };
                rt.pointer_move(x, y);
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
                assert!(rt.state.shell.tabs.insertion.is_none());
                assert_eq!(rt.state.workspace.active_index(), usize::from(!outside));
                assert_eq!(active_tab(&rt), here);
            }
        });
    }

    #[test]
    fn tab_reorder_shortcuts_and_context_menu_act_on_the_active_panel() {
        on_big_stack(|| {
            use cajonera_core::config::{ResolvedKeymap, ShortcutAction};
            let tree = TempTree::new("tab-keys");
            let (state, _, [here, _other]) = two_tabs(tree.path(), &[]);
            let pane = state.active_pane_id();
            let mut rt = runtime_with(state);
            let key = format!("tab/{here}");
            let mods = rune::Mods::CMD | rune::Mods::SHIFT;
            press(&mut rt, Key::PageDown, mods);
            assert_eq!(rt.state.workspace.active_index(), 1);
            assert_eq!(rt.state.active_pane_id(), pane);
            rt.update(|s, tx| {
                assert!(tx.focus_within(&key));
                s.keymap = ResolvedKeymap::from_overrides(
                    &[("tabs.move_left".into(), "ctrl+f8".into())].into(),
                );
            });
            press(&mut rt, Key::PageUp, mods);
            assert_eq!(rt.state.workspace.active_index(), 1);
            press(&mut rt, Key::Function(10), rune::Mods::SHIFT);
            let menu = rt.state.shell.overlays.menu.as_ref().unwrap();
            assert!(!menu_item(menu, "move-right").enabled);
            assert_eq!(
                menu_item(menu, "move-left").shortcut,
                Some(rt.state.shortcut_label(ShortcutAction::MoveTabLeft))
            );
            rt.click("menu/move-left");
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.active_index(), 0);
            press(&mut rt, Key::PageDown, mods);
            assert_eq!(rt.state.workspace.active_index(), 1);
            press(&mut rt, Key::Function(8), rune::Mods::CMD);
            assert_eq!(rt.state.workspace.active_index(), 0);
            assert_eq!(active_tab(&rt), here);
            assert_eq!(rt.state.active_pane_id(), pane);
        });
    }

    #[test]
    fn split_panels_have_independent_tab_strips_and_cross_panel_drag() {
        on_big_stack(|| {
            let tree = TempTree::new("panel-tabs");
            let (mut state, _, [left_a, left_b]) = two_tabs(tree.path(), &["a.txt"]);
            let left_group = state.workspace.active_group_id().unwrap();
            assert!(state.split_pane(cajonera_core::SplitAxis::Horizontal));
            let right_group = state.workspace.active_group_id().unwrap();
            let right_first = state.workspace.active_tab().unwrap().id.0.to_string();
            let mut rt = runtime_with(state);

            // Split view replaces the shared top tab strip with a slim window titlebar
            // and gives each panel its own independent tab strip.
            assert!(has_key(&rt, "window-titlebar"));
            assert!(!has_key(&rt, "tab-strip"));
            assert!(has_key(&rt, &format!("pane/{}/tab-strip", left_group.0)));
            assert!(has_key(&rt, &format!("pane/{}/tab-strip", right_group.0)));

            // Clicking the right panel's `+` button opens a tab only in the right panel.
            rt.click(&format!("pane/{}/tabs/new", right_group.0));
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group(left_group).unwrap().tabs.len(), 2);
            assert_eq!(rt.state.workspace.group(right_group).unwrap().tabs.len(), 2);
            let right_second = rt.state.workspace.active_tab().unwrap().id.0.to_string();
            let right_pane = rt.state.active_pane_id().unwrap();
            let right_gen = rt.state.pane_generations.get(&right_pane).copied();

            // Switching tabs on the left panel leaves the right panel's active tab,
            // pane id, and listing generation untouched.
            rt.click(&format!("tab/{left_b}"));
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.active_group_id(), Some(left_group));
            assert_eq!(active_tab(&rt), left_b);
            assert_eq!(
                rt.state
                    .workspace
                    .group(right_group)
                    .unwrap()
                    .active_tab()
                    .unwrap()
                    .id
                    .0
                    .to_string(),
                right_second
            );
            assert_eq!(
                rt.state.pane_generations.get(&right_pane).copied(),
                right_gen
            );

            // Dragging a tab from the right panel onto the left panel's spacer moves it
            // across panels without recording it as closed.
            start_drag_from(&mut rt, &format!("tab/{right_second}"));
            let (x, y) = hover_row(&mut rt, &format!("pane/{}/tabs/spacer", left_group.0));
            assert_eq!(rt.state.shell.panes[0].tabs.insertion, Some(2));
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(!rt.state.workspace.can_reopen_tab());
            assert_eq!(rt.state.workspace.group(left_group).unwrap().tabs.len(), 3);
            assert_eq!(rt.state.workspace.group(right_group).unwrap().tabs.len(), 1);
            assert_eq!(rt.state.workspace.active_group_id(), Some(left_group));
            assert_eq!(active_tab(&rt), right_second);
            assert_eq!(
                rt.state.workspace.group(left_group).unwrap().tabs[0]
                    .id
                    .0
                    .to_string(),
                left_a
            );

            // Closing the sole remaining tab in the right panel collapses the split and
            // restores the integrated top tab strip.
            rt.click(&format!("tab/{right_first}/close"));
            let _ = rt.frame(0.016);
            let _ = rt.frame(0.5);
            assert_eq!(rt.state.workspace.group_count(), 1);
            assert!(has_key(&rt, "tab-strip"));
            assert!(!has_key(&rt, "window-titlebar"));
        });
    }

    #[test]
    fn tab_drag_docks_onto_panel_edges_shows_guides_and_supports_ctrl_copy() {
        on_big_stack(|| {
            use crate::views::tabs::TabDockZone;
            use cajonera_core::session::DockSide;

            let tree = TempTree::new("tab-dock");
            let (state, _, [here, other]) = two_tabs(tree.path(), &["a.txt"]);
            let group1 = state.workspace.active_group_id().unwrap();
            let mut rt = runtime_with(state);
            let [px, py, pw, ph] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("main"))
                .expect("main area")
                .target;

            // 1. Center of the same panel is neutral (shows guides, no shaded preview, no-op on release).
            start_drag_from(&mut rt, &format!("tab/{other}"));
            rt.pointer_move(px + pw * 0.5, py + ph * 0.5);
            let _ = rt.frame(0.016);
            assert!(has_key(&rt, "dock/guides"));
            assert!(!has_key(&rt, "dock/guide/center"));
            assert!(!has_key(&rt, "dock/preview"));
            assert_eq!(rt.state.tab_dock.zone, None);
            rt.pointer_up(px + pw * 0.5, py + ph * 0.5);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group_count(), 1);

            // 2. Right edge of the panel lights up the preview and splits on release.
            start_drag_from(&mut rt, &format!("tab/{other}"));
            let right_x = px + pw - 30.0;
            let mid_y = py + ph * 0.5;
            rt.pointer_move(right_x, mid_y);
            let _ = rt.frame(0.016);
            assert_eq!(
                rt.state.tab_dock.zone,
                Some(TabDockZone::PanelEdge {
                    group: group1,
                    side: DockSide::Right,
                })
            );
            assert!(has_key(&rt, "dock/preview"));
            rt.pointer_up(right_x, mid_y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group_count(), 2);
            assert!(!rt.state.workspace.can_reopen_tab());
            assert_eq!(active_tab(&rt), other);
            assert_eq!(
                rt.state.workspace.groups()[0]
                    .active_tab()
                    .unwrap()
                    .id
                    .0
                    .to_string(),
                here
            );

            // 3. Ctrl+drag onto the bottom edge copies the tab into a 3rd panel.
            let right_pane_id = rt.state.active_pane_id().unwrap().0;
            let [rx, ry, rw, rh] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(format!("pane/{right_pane_id}").as_str()))
                .expect("right pane")
                .target;
            start_drag_from(&mut rt, &format!("tab/{other}"));
            rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::CTRL));
            let drop_x = rx + rw * 0.5;
            let drop_y = ry + rh - 24.0;
            rt.pointer_move(drop_x, drop_y);
            let _ = rt.frame(0.016);
            assert!(rt.state.tab_dock.copy);
            assert!(has_key(&rt, "dock/preview"));
            rt.pointer_up(drop_x, drop_y);
            rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group_count(), 3);
            assert_eq!(rt.state.workspace.total_tab_count(), 3);

            // 4. Hovering the center of another panel shows the center merge guide and merges on drop.
            let [lx, ly, lw, lh] = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref()
                        == Some(format!("pane/{}", rt.state.visible_panes()[0].0).as_str())
                })
                .expect("left pane")
                .target;
            let third_tab = active_tab(&rt);
            start_drag_from(&mut rt, &format!("tab/{third_tab}"));
            let center_x = lx + lw * 0.5;
            let center_y = ly + metrics::PANE_TAB_STRIP + (lh - metrics::PANE_TAB_STRIP) * 0.5;
            rt.pointer_move(center_x, center_y);
            let _ = rt.frame(0.016);
            assert!(has_key(&rt, "dock/guide/center"));
            assert_eq!(
                rt.state.tab_dock.zone,
                Some(TabDockZone::PanelCenter { group: group1 })
            );
            rt.pointer_up(center_x, center_y);
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group_count(), 2);
            assert_eq!(rt.state.workspace.group(group1).unwrap().tabs.len(), 2);

            // 5. Context menu "Move to Right Split" splits the tab from the keyboard/menu.
            secondary_click(&mut rt, &format!("tab/{third_tab}"));
            let _ = rt.frame(0.016);
            rt.click("menu/dock-right");
            let _ = rt.frame(0.016);
            assert_eq!(rt.state.workspace.group_count(), 3);
        });
    }

    /// Two tabs, `here` (active, holding the files) and `other`; the drag tests start
    /// from the first one. Returns the ids of both tabs.
    fn two_tabs(root: &Path, names: &[&str]) -> (AppState, Vec<PathBuf>, [String; 2]) {
        let (here, other) = (root.join("here"), root.join("other"));
        std::fs::create_dir_all(other.join("sub")).unwrap();
        std::fs::create_dir_all(&here).unwrap();
        let paths: Vec<PathBuf> = names.iter().map(|name| here.join(name)).collect();
        for path in &paths {
            std::fs::write(path, b"x").unwrap();
        }
        let entries = (0..).zip(&paths).map(|(i, p)| entry(i, p.clone()));
        let mut state = drag_state(&here, entries.collect());
        state.startup = crate::state::Startup::Ready;
        state
            .workspace
            .open_tab(&other, cajonera_core::ViewMode::Details);
        state.workspace.activate_tab(0);
        state.sync_shell();
        let ids = [0, 1].map(|i| state.shell.tabs.tabs[i].id.clone());
        (state, paths, ids)
    }

    fn poll_app(rt: &mut Runtime<AppState>) {
        rt.update(|s, tx| {
            crate::poll::poll(s, 0.0, tx);
        });
        let _ = rt.frame(0.016);
    }

    /// Ends the wait on the hovered tab, if there is one, and polls.
    fn finish_tab_wait(rt: &mut Runtime<AppState>) {
        rt.update(|s, _| {
            if let Some(tab) = s.drag.pending_tab.as_mut() {
                tab.deadline = std::time::Instant::now();
            }
        });
        poll_app(rt);
    }

    fn active_tab(rt: &Runtime<AppState>) -> String {
        rt.state.shell.active_tab().expect("active tab").id.clone()
    }

    fn has_key(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some(key))
    }

    /// Polls until the row of `path` is listed.
    fn wait_row(rt: &mut Runtime<AppState>, path: &Path) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !has_key(rt, &format!("handle/{}", path.display())) {
            assert!(std::time::Instant::now() < until, "{path:?} is not listed");
            poll_app(rt);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn assert_drag_is_over(rt: &Runtime<AppState>) {
        assert!(!rt.is_app_dragging());
        assert!(!rt.state.drag.is_active(), "no drag state is left");
        assert!(rt.state.files.values().all(|files| {
            let drag = &files.files().drag;
            drag.hovered.is_none() && drag.dragging.is_empty()
        }));
    }

    #[test]
    fn waiting_on_a_tab_activates_it_and_the_drag_drops_in_its_pane_or_a_folder() {
        on_big_stack(|| {
            for folder in [false, true] {
                let tree = TempTree::new("tab-drop");
                let (state, paths, [here, other]) = two_tabs(tree.path(), &["a.txt", "b.txt"]);
                let mut rt = runtime_with(state);
                rt.update(|s, _| {
                    let all = s.files_pane().unwrap().source_entries().to_vec();
                    let selection = &mut s.files_pane_mut().files_mut().selection;
                    selection.set_paths(all.into_iter().map(|e| e.path()), false);
                });
                let _ = rt.frame(0.016);
                let source = format!("handle/{}", paths[0].display());
                start_drag_from(&mut rt, &source);

                let (x, y) = hover_row(&mut rt, &format!("tab/{other}"));
                let wait = rt.state.drag.pending_tab.as_ref().expect("the wait");
                let left = wait.deadline - std::time::Instant::now();
                assert_eq!(wait.id, other);
                assert!(left <= crate::files_drag::TAB_DELAY && left.as_millis() > 0);
                // More movement on the tab does not start the wait again.
                let deadline = wait.deadline;
                rt.pointer_move(x + 2.0, y);
                let _ = rt.frame(0.016);
                let wait = rt.state.drag.pending_tab.as_ref().expect("the wait");
                assert_eq!(wait.deadline, deadline);
                // Nor does a poll before its end activate the tab.
                rt.update(|s, _| {
                    let tab = s.drag.pending_tab.as_mut().unwrap();
                    tab.deadline = std::time::Instant::now() + Duration::from_secs(60);
                });
                poll_app(&mut rt);
                assert!(rt.state.drag.pending_tab.is_some());
                assert_eq!(active_tab(&rt), here);

                finish_tab_wait(&mut rt);
                assert_eq!(active_tab(&rt), other);
                assert!(rt.is_app_dragging(), "the drag outlives its row");
                assert!(rt.state.drag.pending_tab.is_none());
                assert_eq!(rt.state.drag.dragging.len(), 2);
                // The preview still stands for both files.
                let carried = rt.state.drag.carried.as_ref().expect("carried");
                assert_eq!(carried.entries.len(), 2);
                let payload = crate::views::files::FilesHost::file_drag_payload;
                assert_eq!(payload(&rt.state, &paths[0]).unwrap().sources, paths);

                let target = tree.path().join("other");
                let sub = target.join("sub");
                wait_row(&mut rt, &sub);
                for _ in 0..40 {
                    let _ = rt.frame(0.016);
                }
                assert!(!has_key(&rt, &source), "the row it started from is gone");
                assert!(rt.is_app_dragging());
                let row = element_center(&rt, &format!("details/{}", sub.display())).unwrap();
                let (at, target) = if folder {
                    (row, sub)
                } else {
                    ((row.0, row.1 + 150.0), target)
                };
                rt.pointer_move(at.0, at.1);
                let _ = rt.frame(0.016);
                assert_eq!(rt.state.drag.target.as_deref(), Some(target.as_path()));
                rt.pointer_up(at.0, at.1);
                let _ = rt.frame(0.016);
                assert_drag_is_over(&rt);
                wait_for("the files arrive", Duration::from_secs(10), || {
                    paths.iter().all(|path| {
                        !path.exists() && target.join(path.file_name().unwrap()).is_file()
                    })
                });
            }
        });
    }

    #[test]
    fn leaving_releasing_or_escape_cancels_the_wait_on_a_tab() {
        on_big_stack(|| {
            for end in ["leave", "release", "escape"] {
                let tree = TempTree::new("tab-cancel");
                let (state, paths, [here, other]) = two_tabs(tree.path(), &["a.txt"]);
                let mut rt = runtime_with(state);
                start_drag_from(&mut rt, &format!("handle/{}", paths[0].display()));
                let (x, y) = hover_row(&mut rt, &format!("tab/{other}"));
                assert!(rt.state.drag.pending_tab.is_some());
                match end {
                    "leave" => rt.pointer_move(x, y + 300.0),
                    "release" => {
                        // The wait ends with the button already up: a poll that comes
                        // before the end of the drag must not activate the tab.
                        rt.update(|s, _| {
                            let tab = s.drag.pending_tab.as_mut().unwrap();
                            tab.deadline = std::time::Instant::now();
                        });
                        rt.pointer_up(x, y);
                        poll_app(&mut rt);
                    }
                    _ => press(&mut rt, Key::Escape, rune::Mods::NONE),
                }
                let _ = rt.frame(0.016);
                assert!(rt.state.drag.pending_tab.is_none(), "{end}");
                finish_tab_wait(&mut rt);
                assert_eq!(active_tab(&rt), here, "{end}");
                assert_eq!(rt.is_app_dragging(), end == "leave");
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
                assert_drag_is_over(&rt);
                assert!(rt.state.ops.is_empty() && paths[0].is_file(), "{end}");
                assert_eq!(rt.state.files_pane().unwrap().entries().len(), 1);
            }
        });
    }

    #[test]
    fn a_drag_that_goes_back_to_its_tab_or_is_escaped_leaves_everything_as_it_was() {
        on_big_stack(|| {
            let tree = TempTree::new("tab-return");
            let (state, paths, [here, other]) = two_tabs(tree.path(), &["a.txt"]);
            let mut rt = runtime_with(state);
            let source = format!("handle/{}", paths[0].display());
            start_drag_from(&mut rt, &source);
            hover_row(&mut rt, &format!("tab/{other}"));
            finish_tab_wait(&mut rt);
            // The tab that is active already has nothing to wait for.
            hover_row(&mut rt, &format!("tab/{other}"));
            assert!(rt.state.drag.pending_tab.is_none());
            hover_row(&mut rt, &format!("tab/{here}"));
            finish_tab_wait(&mut rt);
            assert_eq!(active_tab(&rt), here);
            assert!(rt.is_app_dragging());

            press(&mut rt, Key::Escape, rune::Mods::NONE);
            let _ = rt.frame(0.016);
            assert_drag_is_over(&rt);
            wait_row(&mut rt, &paths[0]);
            assert!(rt.state.ops.is_empty() && paths[0].is_file());

            // The next drag is an ordinary one: its own pane does not take it.
            start_drag_from(&mut rt, &source);
            let (x, y) = element_center(&rt, "shell/work").unwrap();
            rt.pointer_move(x, y);
            let _ = rt.frame(0.016);
            assert!(rt.state.drag.target.is_none() && rt.state.drag.carried.is_none());
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert_drag_is_over(&rt);
        });
    }

    // ---- drags onto collapsed sidebar sections --------------------------------

    const FAVORITES: &str = "custom:favorites";
    const FAVORITES_HEADER: &str = "sidebar/section/custom:favorites/header";

    /// Two tabs and a saved Favorites section with the folder `pinned` in it.
    fn favorites_runtime(tree: &TempTree, collapsed: bool) -> (Runtime<AppState>, [String; 2]) {
        let root = tree.path();
        let (mut state, _, ids) = two_tabs(root, &["a.txt"]);
        let pinned = root.join("pinned");
        std::fs::create_dir_all(&pinned).unwrap();
        state.config = Some(cajonera_core::config::ConfigFile::load(
            root.join("config.toml"),
        ));
        sidebar_sections::ensure_defaults_and_rebuild(&mut state);
        sidebar_sections::add_folders(&mut state, "favorites", &[pinned]);
        if collapsed {
            state.toggle_section(FAVORITES);
        }
        assert_eq!(section_collapsed(&state, FAVORITES), collapsed);
        (runtime_with(state), ids)
    }

    fn section_collapsed(state: &AppState, id: &str) -> bool {
        let sections = &state.shell.sidebar.sections;
        sections.iter().find(|sec| sec.id == id).unwrap().collapsed
    }

    /// Ends the current wait of the section springs, if there is one, and polls.
    fn finish_section_wait(rt: &mut Runtime<AppState>) {
        rt.update(|s, _| {
            let now = std::time::Instant::now();
            let spring = &mut s.shell.sidebar.section_spring;
            if let Some((_, deadline)) = spring.pending.as_mut() {
                *deadline = now;
            }
            if let Some(closing) = spring.closing.as_mut() {
                *closing = now;
            }
        });
        poll_app(rt);
    }

    fn end_section_springs(rt: &mut Runtime<AppState>) {
        poll_app(rt);
        finish_section_wait(rt);
        let spring = &rt.state.shell.sidebar.section_spring;
        assert!(spring.pending.is_none() && spring.opened.is_empty());
    }

    #[test]
    fn dropping_a_tab_on_favorites_pins_its_folder_and_keeps_the_tab() {
        on_big_stack(|| {
            for (collapsed, wait) in [(false, false), (true, false), (true, true)] {
                let tree = TempTree::new("tab-favorite");
                let (mut rt, [here, other]) = favorites_runtime(&tree, collapsed);
                start_drag_from(&mut rt, &format!("tab/{other}"));
                let (x, y) = hover_row(&mut rt, FAVORITES_HEADER);
                if wait {
                    poll_app(&mut rt);
                    assert!(section_collapsed(&rt.state, FAVORITES), "not at once");
                    finish_section_wait(&mut rt);
                    assert!(!section_collapsed(&rt.state, FAVORITES));
                }
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
                end_section_springs(&mut rt);

                let folder = tree.path().join("other");
                assert!(
                    sidebar_sections::contains_path(&rt.state, "favorites", &folder),
                    "collapsed: {collapsed}, wait: {wait}"
                );
                // The new pin is on screen, and stays there after a restart.
                assert!(!section_collapsed(&rt.state, FAVORITES));
                assert!(!sidebar_sections::is_view_collapsed(&rt.state, FAVORITES));
                assert_eq!(rt.state.workspace.tab_count(), 2);
                assert_eq!(active_tab(&rt), here);
                assert!(rt.state.tab_dock.dragging.is_none());
            }
        });
    }

    /// Key of the visible path segment that stands for `folder`.
    fn segment_key(rt: &Runtime<AppState>, folder: &Path) -> String {
        let path = &rt.state.shell.active_toolbar().unwrap().path;
        let id = folder.display().to_string();
        let (_, _, tail) = path.visible_parts(false);
        let index = tail.iter().position(|segment| segment.id == id).unwrap();
        format!("crumb/{}/{id}", index + 1)
    }

    #[test]
    fn dropping_a_path_segment_on_favorites_pins_its_folder() {
        on_big_stack(|| {
            // The current folder, its parent and one that only the `…` menu shows.
            for (from, collapsed) in [(0, false), (0, true), (1, false), (2, false)] {
                let tree = TempTree::new("segment-favorite");
                let (mut rt, [here, _]) = favorites_runtime(&tree, collapsed);
                let current = tree.path().join("here").join("one").join("two");
                std::fs::create_dir_all(&current).unwrap();
                let target = current.clone();
                rt.update(move |s, _| s.navigate_to(target));
                let _ = rt.frame(0.5);
                let folder = current.ancestors().nth(from).unwrap().to_path_buf();
                if from == 2 {
                    rt.click("crumb/overflow");
                    let _ = rt.frame(0.5);
                    let path = &rt.state.shell.active_toolbar().unwrap().path;
                    let hidden = path.visible_parts(false).1.len();
                    start_drag_from(&mut rt, &format!("crumb/overflow/{}", hidden - 1));
                    let path = &rt.state.shell.active_toolbar().unwrap().path;
                    assert!(!path.overflow_open, "the menu leaves the way free");
                } else {
                    let key = segment_key(&rt, &folder);
                    start_drag_from(&mut rt, &key);
                }
                let (x, y) = hover_row(&mut rt, FAVORITES_HEADER);
                assert!(sidebar_sections::drop_section_title(&rt.state).is_some());
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
                end_section_springs(&mut rt);

                let case = format!("from: {from}, collapsed: {collapsed}");
                assert!(
                    sidebar_sections::contains_path(&rt.state, "favorites", &folder),
                    "{case}"
                );
                assert!(!section_collapsed(&rt.state, FAVORITES), "{case}");
                assert!(rt.state.shell.sidebar.pinned_drag_preview.is_none());
                // The drag is not a click, and the folder stays where it was.
                assert_eq!(active_tab(&rt), here);
                let place = &rt.state.workspace.active_tab().unwrap().pane.nav.current;
                assert_eq!(place.folder(), Some(current.as_path()), "{case}");
                assert!(current.is_dir(), "{case}");
            }
        });
    }

    #[test]
    fn a_path_segment_dropped_on_a_folder_moves_nothing() {
        on_big_stack(|| {
            let tree = TempTree::new("segment-pinned-row");
            let (mut rt, _) = favorites_runtime(&tree, false);
            let current = tree.path().join("here");
            let pinned = tree.path().join("pinned");

            // Over the files there is nothing to do with it.
            let key = segment_key(&rt, &current);
            start_drag_from(&mut rt, &key);
            let (x, y) = element_center(&rt, "shell/work").unwrap();
            rt.pointer_move(x, y);
            let _ = rt.frame(0.016);
            assert!(rt.state.drag.target.is_none());
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert_eq!(
                sidebar_sections::section_paths(&rt.state, "favorites").len(),
                1
            );

            // Escape over the section leaves no mark behind.
            start_drag_from(&mut rt, &key);
            let (x, y) = hover_row(&mut rt, FAVORITES_HEADER);
            press(&mut rt, Key::Escape, rune::Mods::NONE);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(rt.state.shell.sidebar.pinned_drag_preview.is_none());
            assert_eq!(
                sidebar_sections::section_paths(&rt.state, "favorites").len(),
                1
            );

            // A pinned row takes files into its folder, but this one is pinned next to it.
            start_drag_from(&mut rt, &key);
            let row = format!("sidebar/row/{FAVORITES}/{}", pinned.display());
            let (x, y) = hover_row(&mut rt, &row);
            assert!(rt.state.drag.target.is_none());
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert!(sidebar_sections::contains_path(
                &rt.state,
                "favorites",
                &current
            ));
            assert!(rt.state.ops.is_empty());
            assert!(current.join("a.txt").is_file() && !pinned.join("here").exists());
        });
    }

    #[test]
    fn a_home_tab_has_no_folder_to_pin() {
        on_big_stack(|| {
            let tree = TempTree::new("home-tab-favorite");
            let (mut rt, _) = favorites_runtime(&tree, true);
            rt.click("tabs/new");
            let _ = rt.frame(0.016);
            assert!(rt.state.on_home());
            let _ = rt.frame(0.5);
            let home = active_tab(&rt);
            start_drag_from(&mut rt, &format!("tab/{home}"));
            let (x, y) = hover_row(&mut rt, FAVORITES_HEADER);
            assert!(rt.state.shell.sidebar.section_spring.pending.is_none());
            assert!(rt.state.shell.sidebar.pinned_drag_preview.is_none());
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            assert_eq!(
                sidebar_sections::section_paths(&rt.state, "favorites").len(),
                1
            );
        });
    }

    #[test]
    fn a_collapsed_section_opens_for_a_file_drag_and_collapses_after_it() {
        on_big_stack(|| {
            for end in ["leave", "escape", "drop"] {
                let tree = TempTree::new("section-spring");
                let (mut rt, _) = favorites_runtime(&tree, true);
                let source = tree.path().join("here").join("a.txt");
                let pinned = tree.path().join("pinned");
                start_drag_from(&mut rt, &format!("handle/{}", source.display()));
                hover_row(&mut rt, FAVORITES_HEADER);
                let (x, y);
                assert!(rt.state.shell.sidebar.section_spring.pending.is_some());
                if end == "leave" {
                    // Crossing the sidebar opens nothing.
                    (x, y) = element_center(&rt, "shell/work").unwrap();
                    rt.pointer_move(x, y);
                    let _ = rt.frame(0.016);
                    finish_section_wait(&mut rt);
                    assert!(section_collapsed(&rt.state, FAVORITES));
                } else {
                    finish_section_wait(&mut rt);
                    assert!(!section_collapsed(&rt.state, FAVORITES));
                    let _ = rt.frame(0.5);
                    let row = format!("sidebar/row/{FAVORITES}/{}", pinned.display());
                    (x, y) = hover_row(&mut rt, &row);
                    assert_eq!(rt.state.drag.target.as_deref(), Some(pinned.as_path()));
                    // The section stays open while the drag goes on.
                    poll_app(&mut rt);
                    assert!(!section_collapsed(&rt.state, FAVORITES));
                }
                if end == "escape" {
                    press(&mut rt, Key::Escape, rune::Mods::NONE);
                }
                rt.pointer_up(x, y);
                let _ = rt.frame(0.016);
                end_section_springs(&mut rt);
                assert!(section_collapsed(&rt.state, FAVORITES), "{end}");
                assert!(sidebar_sections::is_view_collapsed(&rt.state, FAVORITES));
                if end == "drop" {
                    wait_for("the file moves", Duration::from_secs(10), || {
                        pinned.join("a.txt").is_file() && !source.exists()
                    });
                } else {
                    assert!(source.is_file(), "{end}");
                }
            }
        });
    }

    #[test]
    fn a_collapsed_section_opens_for_a_folder_dragged_from_another_application() {
        on_big_stack(|| {
            for drop in [false, true] {
                let tree = TempTree::new("external-spring");
                let (mut rt, _) = favorites_runtime(&tree, true);
                let folder = tree.path().join("other");
                let at = element_center(&rt, FAVORITES_HEADER).unwrap();
                rt.drag_files(vec![folder.clone()], Some(at));
                let _ = rt.frame(0.016);
                poll_app(&mut rt);
                assert!(section_collapsed(&rt.state, FAVORITES), "not at once");
                finish_section_wait(&mut rt);
                assert!(!section_collapsed(&rt.state, FAVORITES));
                // It stays open while the drag is anywhere over the sidebar.
                rt.drag_files_to(Some((at.0, at.1 + 400.0)));
                let _ = rt.frame(0.016);
                poll_app(&mut rt);
                assert!(rt.state.shell.sidebar.section_spring.closing.is_none());
                assert!(!section_collapsed(&rt.state, FAVORITES));
                if drop {
                    rt.drop_files(vec![folder.clone()], Some(at));
                } else {
                    rt.drag_files_leave();
                }
                let _ = rt.frame(0.016);
                end_section_springs(&mut rt);
                assert_eq!(section_collapsed(&rt.state, FAVORITES), !drop);
                assert_eq!(
                    sidebar_sections::contains_path(&rt.state, "favorites", &folder),
                    drop
                );
            }
        });
    }

    #[test]
    fn a_collapsed_tags_section_opens_for_a_file_drag_but_not_for_a_tab() {
        on_big_stack(|| {
            let tree = TempTree::new("tags-spring");
            let (mut rt, [_, other]) = favorites_runtime(&tree, false);
            let source = tree.path().join("here").join("a.txt");
            let tags_id = cajonera_core::config::sidebar::TAGS_SECTION_ID;
            rt.update(|s, _| {
                s.tags.library = cajonera_core::tags::TagLibrary::with_defaults();
                tags::rebuild_sections(s);
                sidebar_sections::set_view_hidden(s, tags_id, false);
                tags::rebuild_sections(s);
                s.toggle_section(tags_id);
            });
            let _ = rt.frame(0.5);
            let header = format!("sidebar/section/{tags_id}/header");

            start_drag_from(&mut rt, &format!("tab/{other}"));
            let (x, y) = hover_row(&mut rt, &header);
            assert!(rt.state.shell.sidebar.section_spring.pending.is_none());
            rt.pointer_up(x, y);
            let _ = rt.frame(0.5);

            start_drag_from(&mut rt, &format!("handle/{}", source.display()));
            hover_row(&mut rt, &header);
            finish_section_wait(&mut rt);
            assert!(!section_collapsed(&rt.state, tags_id));
            let _ = rt.frame(0.5);
            let (x, y) = hover_row(&mut rt, "sidebar/row/tags:red");
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
            end_section_springs(&mut rt);
            assert!(section_collapsed(&rt.state, tags_id));
            assert!(rt.state.tags.library.has_tag(&source, "red"));
        });
    }

    /// Without a core, asking for the retry fails at once: the error toast proves it was
    /// asked for, and nothing can ever reach `pkexec`.
    fn denied_summary(confirm: bool) -> (Runtime<AppState>, PathBuf) {
        use cajonera_core::fsops::admin::{AdminOp, AdminRequest, AdminRetryPlan};
        let (mut state, _, root) = state_with_files();
        assert!(state.core.is_none());
        let path = root.join("protected.conf");
        state.shell.overlays.op_error_summary = Some(OpErrorSummary {
            operation: t("ops.trash"),
            completed: 1,
            errors: vec![OpErrorEntry {
                path: path.clone(),
                message: "permission denied".to_owned(),
                note: None,
            }],
            retry_requests: Vec::new(),
            admin_plan: Some(AdminRetryPlan {
                request: AdminRequest::new(vec![AdminOp::Delete { path: path.clone() }]),
                requires_permanent_delete_confirm: confirm,
                affected_paths: vec![path.clone()],
            }),
            lookup: None,
        });
        (runtime_with(state), path)
    }

    #[test]
    fn deleting_as_administrator_always_asks_first() {
        on_big_stack(|| {
            for accept in [false, true] {
                let (mut rt, path) = denied_summary(true);
                assert!(rt.find("op-error-summary/retry-admin").is_none());
                assert!(rt.find("op-error-summary/retry").is_none());
                click_with(&mut rt, "op-error-summary/delete-admin", rune::Mods::NONE);
                assert!(rt.state.shell.overlays.op_error_summary.is_none());
                assert!(rt.state.shell.overlays.toasts.is_empty(), "nothing ran yet");
                let dialog = rt.state.shell.overlays.confirm.as_ref().unwrap();
                assert_eq!(dialog.action, ConfirmCmd::AdminPermanentDelete);
                assert!(dialog.message.contains(&path.display().to_string()));

                let button = if accept {
                    "confirm/ok"
                } else {
                    "confirm/cancel"
                };
                click_with(&mut rt, button, rune::Mods::NONE);
                assert!(rt.state.shell.overlays.confirm.is_none());
                assert_eq!(!rt.state.shell.overlays.toasts.is_empty(), accept);
                assert!(rt.state.admin_ops.is_empty());
            }
        });
    }

    #[test]
    fn retrying_as_administrator_runs_from_the_summary() {
        on_big_stack(|| {
            let (mut rt, _) = denied_summary(false);
            click_with(&mut rt, "op-error-summary/retry-admin", rune::Mods::NONE);
            assert!(rt.state.shell.overlays.op_error_summary.is_none());
            assert!(rt.state.shell.overlays.confirm.is_none());
            assert_eq!(rt.state.shell.overlays.toasts.len(), 1);
        });
    }

    #[test]
    fn photos_view_does_not_show_virtual_kind_breadcrumb_or_fake_back() {
        use cajonera_core::ViewMode;

        let root = if cfg!(windows) {
            PathBuf::from(r"C:\")
        } else {
            PathBuf::from("/")
        };
        let mut state = AppState::default();
        state.workspace.open_tab(root.clone(), ViewMode::Photos);
        let pane = state.active_pane_id().unwrap();
        let mut files = files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(root, Vec::new());
        files.set_mode(ViewMode::Photos);
        assert_eq!(files.drilled_kind(), None);
        state.files.insert(pane, files);
        state.sync_shell();

        let pane_view = state
            .shell
            .panes
            .iter()
            .find(|view| view.id == pane.0)
            .expect("pane view");
        assert_eq!(pane_view.toolbar.path.virtual_kind, None);
        assert!(!pane_view.toolbar.back);
        assert!(!pane_view.toolbar.up);

        // Drilling into a real Group-by-Kind category in Icons view still shows it.
        if let Some(p) = state.pane_mut(pane) {
            p.view = ViewMode::Grid;
        }
        let files = state.files.get_mut(&pane).unwrap();
        files.set_mode(ViewMode::Grid);
        files.set_group_by_kind(true);
        files.enter_kind(files::FileKind::Images);
        assert_eq!(files.drilled_kind(), Some(files::FileKind::Images));
        state.sync_shell();

        let pane_view = state
            .shell
            .panes
            .iter()
            .find(|view| view.id == pane.0)
            .expect("pane view");
        assert!(pane_view.toolbar.path.virtual_kind.is_some());
        assert!(pane_view.toolbar.back);
        assert!(pane_view.toolbar.up);
    }
}
