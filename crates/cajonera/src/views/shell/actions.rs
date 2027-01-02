//! The action catalog: one entry per user action with its stable id, name, icon,
//! shortcut and the situations where it can run.
//!
//! The command bar, its menus and the command palette are built from it, so a name or a
//! shortcut is written once. Actions that only had a shortcut take their id, name and
//! chord from `cajonera_core::config::SHORTCUTS`. Ids are the ones `docs/shortcuts.md` reserves for `[keymap.override]` and are
//! stored in `config.toml`: never rename or reuse one.

use super::command_bar::CommandMenu;
use super::copy_as::Offer;
use super::keys::menu_entry;
use super::{MenuCmd, MenuItemView, icons};
use crate::i18n::t;
use crate::state::AppState;
use cajonera_core::config::{ResolvedKeymap, ShortcutAction, ShortcutGroup};
use cajonera_core::path_format::PathFormat;
use cajonera_core::session::{LayoutPreset, MAX_PANES_PER_TAB};
use cajonera_core::{EntryKind, PaneId, SortBy, SortSpec, ViewMode};

/// Between the name of a menu and the one of its entry.
pub(super) const PATH_SEPARATOR: &str = " › ";

/// What goes before the name of an entry shown away from the menu called `title`.
pub(super) fn submenu_path(title: &str) -> String {
    let title = title.trim_end_matches(['…', '.', ' ']);
    format!("{title}{PATH_SEPARATOR}")
}

/// What the pane shows, which decides the actions that make sense in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Place {
    #[default]
    Folder,
    Archive,
    Home,
    Trash,
    Bookmarks,
}

impl Place {
    /// Whether it shows files, on disk or inside an archive.
    pub(super) fn lists_files(self) -> bool {
        matches!(self, Self::Folder | Self::Archive)
    }
}

/// The formats of "Copy Path As…" that can be used now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Formats([bool; PathFormat::ALL.len()]);

impl Formats {
    pub(super) fn of(offers: &[Offer]) -> Self {
        Self(PathFormat::ALL.map(|format| offers.iter().any(|offer| offer.format == format)))
    }

    fn has(self, format: PathFormat) -> bool {
        self.0[format as usize]
    }
}

/// Everything an action needs to know to name itself and to tell whether it can run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Context {
    pub(super) place: Place,
    /// Selected entries.
    pub(super) count: u64,
    /// Listed entries.
    pub(super) entries: usize,
    /// The selection is exactly one file.
    pub(super) single_file: bool,
    /// The selection is exactly one folder.
    pub(super) single_folder: bool,
    pub(super) sort: SortSpec,
    pub(super) show_hidden: bool,
    pub(super) kde_connect: bool,
    pub(super) calculating_sizes: bool,
    pub(super) folder_sizes_enabled: bool,
    /// Active filters of the pane, and whether it has a listing to filter.
    pub(super) filters: usize,
    pub(super) filterable: bool,
    pub(super) trash_items: usize,
    pub(super) trash_selected: bool,
    pub(super) trash_loading: bool,
    /// The tag panel can open on the selection.
    pub(super) taggable: bool,
    /// Finding them out takes the whole selection, so only what lists them fills it in.
    pub(super) copy_as: Formats,
    /// The window and its panes, for the actions that do not need a folder.
    pub(super) window: Window,
}

/// What the actions on the window, its tabs and its panes need to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Window {
    /// The window only chooses files for another program.
    pub(super) picker: bool,
    pub(super) back: bool,
    pub(super) forward: bool,
    pub(super) up: bool,
    /// Tabs of the active pane, and which one is active.
    pub(super) tabs: usize,
    pub(super) tab: usize,
    pub(super) closed_tabs: bool,
    pub(super) panes: usize,
    pub(super) layout: Option<LayoutPreset>,
    pub(super) view: ViewMode,
    pub(super) sidebar: bool,
    pub(super) preview: bool,
    pub(super) subfolders: bool,
    pub(super) undo: bool,
    pub(super) redo: bool,
}

impl Window {
    fn of(s: &AppState) -> Self {
        let toolbar = s.shell.active_toolbar();
        Self {
            picker: s.is_picker(),
            back: toolbar.is_some_and(|toolbar| toolbar.back),
            forward: toolbar.is_some_and(|toolbar| toolbar.forward),
            up: toolbar.is_some_and(|toolbar| toolbar.up),
            tabs: s.workspace.tab_count(),
            tab: s.workspace.active_index(),
            closed_tabs: s.workspace.can_reopen_tab(),
            panes: s.workspace.group_count(),
            layout: s.workspace.root().and_then(LayoutPreset::detect),
            view: s
                .workspace
                .active_pane()
                .map(|pane| pane.view)
                .unwrap_or_default(),
            sidebar: !s.shell.sidebar_collapsed,
            preview: s.shell.inspector_open,
            subfolders: s.recursive_search,
            undo: !s.undo.history.undo.is_empty(),
            redo: !s.undo.history.redo.is_empty(),
        }
    }
}

impl Context {
    pub(super) fn of_pane(s: &AppState, pane_id: u32) -> Self {
        let mut context = Self {
            show_hidden: s.show_hidden,
            kde_connect: s.kdeconnect_available,
            window: Window::of(s),
            ..Self::default()
        };
        let pane_id = PaneId(pane_id);
        if s.is_home_pane(pane_id) {
            context.place = Place::Home;
        } else if s.is_archive_pane(pane_id) && s.tags.active_tag.is_none() {
            context.place = Place::Archive;
        }
        if s.trash.open {
            context.place = Place::Trash;
            context.trash_items = super::trash::item_count(s);
            context.trash_selected = super::trash::selected_index(s).is_some();
            context.trash_loading = super::trash::is_loading(s);
        }
        if s.bookmarks.active {
            context.place = Place::Bookmarks;
        }
        let Some(files) = s.files.get(&pane_id) else {
            return context;
        };
        context.taggable = super::tag_panel::ready(s);
        let summary = files.summary();
        let single = summary
            .single
            .and_then(|index| files.entries().get(index))
            .map(|entry| entry.kind);
        context.count = summary.count;
        context.entries = files.entries().len();
        context.single_file = matches!(single, Some(EntryKind::File));
        context.single_folder = single.is_some_and(EntryKind::is_dir);
        context.sort = files.sort();
        context.filterable = context.place == Place::Folder && s.tags.active_tag.is_none();
        if context.filterable {
            context.filters = files.filters().active_count();
        }
        context.calculating_sizes = s.folder_sizes.calculating_all();
        context.folder_sizes_enabled = context.place == Place::Folder
            && crate::folder_sizes::mode(s) != cajonera_core::config::FolderSizes::Off
            && s.search.is_none()
            && s.pane(pane_id).is_some_and(|pane| {
                pane.dir.state == cajonera_core::ListingState::Complete
                    && !matches!(
                        pane.view,
                        cajonera_core::ViewMode::Grid | cajonera_core::ViewMode::Columns
                    )
            });
        context
    }
}

/// When an action can run. Except for the ones that name another place or act on the
/// window, all of them need a folder on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// Whatever is on screen.
    Always,
    /// Not in a window that only chooses files.
    Explorer,
    Back,
    Forward,
    Up,
    /// There is another tab in the pane.
    OtherTab,
    TabBefore,
    TabAfter,
    ClosedTab,
    /// There is room for one more pane.
    SplitRoom,
    /// The window has at least this many panes.
    Panes(usize),
    Undo,
    Redo,
    /// A folder shown as icons or photos, whose size can change.
    Icons,
    Folder,
    /// The folder is not empty.
    Entries,
    Selection,
    /// Acts on the open folder when nothing is selected.
    SelectionOrFolder,
    /// The path can be written this way.
    CopyAs(PathFormat),
    /// A selection that takes tags.
    Taggable,
    SingleFile,
    SingleFolder,
    /// A selection, on a system with a share sheet.
    Shareable,
    /// A selection, with a reachable KDE Connect service.
    KdeConnect,
    FolderSizes,
    /// Any view with an order of its own.
    Sortable,
    Filterable,
    TrashIdle,
    TrashNotEmpty,
    TrashSelection,
    Bookmarks,
}

/// One user action.
#[derive(Clone, Copy, Debug)]
pub(super) struct Action {
    /// Stable id, stored in the configuration.
    pub(super) id: &'static str,
    /// Key of its button and of its menu rows.
    pub(super) key: &'static str,
    /// Catalog key of its name; the id unless both have to differ.
    label: &'static str,
    pub(super) icon: &'static rune::Icon,
    /// Default shortcut, as menus and tooltips spell it.
    pub(super) shortcut: Option<&'static str>,
    pub(super) command: MenuCmd,
    when: When,
    danger: bool,
    /// Whether the user can put it in the command bar.
    placeable: bool,
}

impl Action {
    const fn new(
        id: &'static str,
        key: &'static str,
        icon: &'static rune::Icon,
        command: MenuCmd,
        when: When,
    ) -> Self {
        Self {
            id,
            key,
            label: id,
            icon,
            shortcut: None,
            command,
            when,
            danger: false,
            placeable: true,
        }
    }

    /// An action whose id, name and chord are those of its configurable shortcut.
    const fn bound(shortcut: ShortcutAction, icon: &'static rune::Icon, when: When) -> Self {
        let id = shortcut.id();
        Self::new(id, id, icon, MenuCmd::Shortcut(shortcut), when).fixed()
    }

    const fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    const fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self
    }

    const fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Only reachable from a menu or from the place it belongs to.
    const fn fixed(mut self) -> Self {
        self.placeable = false;
        self
    }

    /// Its name, regardless of the current state.
    pub(super) fn title(&self) -> String {
        t(self.label)
    }

    /// The menu or control it belongs to, for a name that says too little on its own.
    fn family(&self) -> Option<&'static str> {
        use ShortcutAction as SA;
        Some(match self.command {
            MenuCmd::SortBy(_) => "view.sort.menu",
            MenuCmd::SortReverse(_) => "command_bar.sort",
            MenuCmd::Shortcut(
                SA::ViewDetails | SA::ViewList | SA::ViewIcons | SA::ViewColumns | SA::ViewPhotos,
            ) => "view.mode.menu",
            MenuCmd::Shortcut(
                SA::PresetSingle
                | SA::PresetDualVertical
                | SA::PresetDualHorizontal
                | SA::PresetThree
                | SA::PresetQuad,
            ) => "layouts.title",
            MenuCmd::Shortcut(SA::SearchRecursive) => "search.open",
            MenuCmd::CopyAs(_) => "ops.copy_path_as",
            _ => return None,
        })
    }

    /// Its name away from its menu ("Sort By › Size"), and how many of its bytes come
    /// before its own.
    pub(super) fn full_name(&self, context: &Context) -> (String, usize) {
        self.in_family(self.name(context))
    }

    /// `name` after the menu of this action, and how many of its bytes come before it.
    pub(super) fn in_family(&self, name: String) -> (String, usize) {
        match self.family() {
            Some(family) => {
                let path = submenu_path(&t(family));
                (format!("{path}{name}"), path.len())
            }
            None => (name, 0),
        }
    }

    /// The configurable shortcut that does the same.
    pub(super) fn binding(&self) -> Option<ShortcutAction> {
        match self.command {
            MenuCmd::Shortcut(shortcut) => Some(shortcut),
            MenuCmd::CommandMenu(CommandMenu::Filter) => Some(ShortcutAction::FilterMenu),
            _ => ShortcutAction::from_id(self.id),
        }
    }

    /// Its chord as the user has it now.
    pub(super) fn chord(&self, keymap: &ResolvedKeymap) -> Option<String> {
        match self.binding() {
            Some(shortcut) => Some(keymap.display(shortcut)),
            // Selecting everything is not configurable.
            None => self.shortcut.map(str::to_owned),
        }
    }

    /// Where a list of every action puts it.
    pub(super) fn group(&self) -> ShortcutGroup {
        match (self.binding(), self.command) {
            (Some(shortcut), _) => shortcut.def().group,
            (
                None,
                MenuCmd::SortBy(_) | MenuCmd::SortReverse(_) | MenuCmd::ToggleCalculateFolderSizes,
            ) => ShortcutGroup::View,
            (None, _) => ShortcutGroup::Files,
        }
    }

    pub(super) fn is_danger(&self) -> bool {
        self.danger
    }

    /// Whether what it does depends on the folder or the files on screen.
    pub(super) fn needs_pane(&self) -> bool {
        !matches!(self.when, When::Always | When::Explorer)
    }

    /// Whether a list of every action offers it in `context`. It leaves out the menus
    /// whose rows are already in the catalog, what another place owns and what this
    /// system can never do; the rest is listed even while it cannot run.
    pub(super) fn listed(&self, context: &Context) -> bool {
        match self.when {
            When::Shareable => cfg!(windows),
            When::KdeConnect => context.kde_connect,
            When::TrashIdle | When::TrashNotEmpty | When::TrashSelection => {
                context.place == Place::Trash
            }
            When::Bookmarks => context.place == Place::Bookmarks,
            When::CopyAs(format) => context.copy_as.has(format),
            _ => !matches!(
                self.command,
                MenuCmd::CommandMenu(CommandMenu::New | CommandMenu::Sort)
            ),
        }
    }

    /// Its name right now: actions that switch something say what pressing them does.
    pub(super) fn name(&self, context: &Context) -> String {
        match self.command {
            MenuCmd::ToggleHidden if context.show_hidden => t("view.hide_hidden"),
            MenuCmd::ToggleCalculateFolderSizes if context.calculating_sizes => {
                t("sizes.cancel_all")
            }
            MenuCmd::CommandMenu(CommandMenu::Filter) if context.filters > 0 => {
                format!("{} ({})", self.title(), context.filters)
            }
            _ => self.title(),
        }
    }

    /// The tooltip of its button.
    pub(super) fn help(&self, context: &Context) -> String {
        if self.when == When::Shareable && !cfg!(windows) {
            return t("ops.share_unavailable");
        }
        let name = self.name(context);
        match self.shortcut {
            Some(shortcut) => format!("{name}  ·  {shortcut}"),
            None => name,
        }
    }

    pub(super) fn enabled(&self, context: &Context) -> bool {
        let selection = context.count > 0;
        let window = &context.window;
        let here = match self.when {
            When::Always => return true,
            When::Explorer => return !window.picker,
            When::Back => return window.back,
            When::Forward => return window.forward,
            When::Up => return window.up,
            When::OtherTab => return window.tabs > 1,
            When::TabBefore => return window.tab > 0,
            When::TabAfter => return window.tab + 1 < window.tabs,
            When::ClosedTab => return window.closed_tabs,
            When::SplitRoom => return window.panes < MAX_PANES_PER_TAB,
            When::Panes(panes) => return window.panes >= panes,
            When::Undo => return window.undo,
            When::Redo => return window.redo,
            When::Icons => crate::state::has_icon_size(window.view),
            When::Folder => true,
            When::Entries => context.entries > 0,
            When::Selection => selection,
            When::SelectionOrFolder => selection || context.place == Place::Folder,
            When::CopyAs(format) => return context.copy_as.has(format),
            When::Taggable => context.taggable,
            When::SingleFile => context.single_file,
            When::SingleFolder => context.single_folder,
            When::Shareable => cfg!(windows) && selection,
            When::KdeConnect => context.kde_connect && selection,
            When::FolderSizes => context.folder_sizes_enabled && context.entries > 0,
            When::Sortable => {
                return context.place.lists_files() || context.place == Place::Trash;
            }
            When::Filterable => context.filterable,
            When::Bookmarks => return context.place == Place::Bookmarks,
            When::TrashIdle => return context.place == Place::Trash && !context.trash_loading,
            When::TrashNotEmpty => {
                return context.place == Place::Trash
                    && !context.trash_loading
                    && context.trash_items > 0;
            }
            When::TrashSelection => {
                return context.place == Place::Trash && context.trash_selected;
            }
        };
        here && match context.place {
            Place::Folder => true,
            Place::Archive => self.reads_only(),
            Place::Home | Place::Trash | Place::Bookmarks => false,
        }
    }

    /// Whether it neither writes nor needs the files on disk, so that it also works inside
    /// an archive.
    fn reads_only(&self) -> bool {
        matches!(
            self.command,
            MenuCmd::OpenTab
                | MenuCmd::CopyPath
                | MenuCmd::SelectAll
                | MenuCmd::DeselectAll
                | MenuCmd::ToggleHidden
                | MenuCmd::Refresh
        )
    }

    /// Whether what it switches is on.
    pub(super) fn checked(&self, context: &Context) -> bool {
        use ShortcutAction as SA;
        let window = &context.window;
        let view = |mode| context.place == Place::Folder && window.view == mode;
        let layout = |preset| window.layout == Some(preset);
        match self.command {
            MenuCmd::Shortcut(shortcut) => match shortcut {
                SA::ToggleSidebar => window.sidebar,
                SA::TogglePreview => window.preview,
                SA::ToggleSplit => window.panes > 1,
                SA::SearchRecursive => window.subfolders,
                SA::ViewDetails => view(ViewMode::Details),
                SA::ViewList => view(ViewMode::List),
                SA::ViewIcons => view(ViewMode::Grid),
                SA::ViewColumns => view(ViewMode::Columns),
                SA::ViewPhotos => view(ViewMode::Photos),
                SA::PresetSingle => layout(LayoutPreset::Single),
                SA::PresetDualVertical => layout(LayoutPreset::DualVertical),
                SA::PresetDualHorizontal => layout(LayoutPreset::DualHorizontal),
                SA::PresetThree => layout(LayoutPreset::ThreePanes),
                SA::PresetQuad => layout(LayoutPreset::QuadGrid),
                _ => false,
            },
            MenuCmd::ToggleHidden => context.show_hidden,
            MenuCmd::CommandMenu(CommandMenu::Filter) => context.filters > 0,
            MenuCmd::SortBy(by) => context.sort.by == by,
            MenuCmd::SortReverse(reverse) => context.sort.reverse == reverse,
            _ => false,
        }
    }

    /// Whether pressing it opens one of the bar's own menus.
    pub(super) fn is_menu(&self) -> bool {
        matches!(self.command, MenuCmd::CommandMenu(_))
    }

    /// The row that offers it in a menu.
    pub(super) fn menu_item(&self, context: &Context) -> MenuItemView {
        menu_entry(
            self.key,
            self.name(context),
            if self.is_menu() {
                Some("›")
            } else {
                self.shortcut
            },
            self.enabled(context),
            self.checked(context),
            self.danger,
            self.command,
        )
    }

    /// The action that takes its button in `place`. Deleting and reloading mean
    /// something else in the Trash, and the button keeps its position there.
    pub(super) fn in_place(&'static self, place: Place) -> &'static Self {
        match (place, self.command) {
            (Place::Trash, MenuCmd::Trash | MenuCmd::Delete) => &TRASH_DELETE,
            (Place::Trash, MenuCmd::Refresh) => &TRASH_RELOAD,
            _ => self,
        }
    }
}

pub(super) static NEW: Action = Action::new(
    "command_bar.new",
    "new",
    &icons::PLUS_CIRCLE,
    MenuCmd::CommandMenu(CommandMenu::New),
    When::Folder,
);
pub(super) static SORT: Action = Action::new(
    "command_bar.sort",
    "sort",
    &icons::SORT,
    MenuCmd::CommandMenu(CommandMenu::Sort),
    When::Sortable,
);

macro_rules! primary_shortcut {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("⌘+", $keys)
        } else {
            concat!("Ctrl+", $keys)
        }
    };
}

pub(super) static FILTER: Action = Action::new(
    "command_bar.filter",
    "filter",
    &icons::FILTER,
    MenuCmd::CommandMenu(CommandMenu::Filter),
    When::Filterable,
)
.label("filter_menu.title")
.shortcut(primary_shortcut!("Shift+L"));
pub(super) static NEW_FOLDER: Action = Action::new(
    "ops.new_folder",
    "new-folder",
    &icons::FOLDER,
    MenuCmd::NewFolder,
    When::Folder,
)
.shortcut(primary_shortcut!("Shift+N"));
pub(super) static NEW_FILE: Action = Action::new(
    "ops.new_file",
    "new-file",
    &icons::DOCUMENT,
    MenuCmd::NewFile,
    When::Folder,
)
.shortcut(primary_shortcut!("Alt+N"));
pub(super) static CUT: Action =
    Action::new("ops.cut", "cut", &icons::CUT, MenuCmd::Cut, When::Selection)
        .shortcut(primary_shortcut!("X"));
pub(super) static COPY: Action = Action::new(
    "ops.copy",
    "copy",
    &icons::COPY,
    MenuCmd::Copy,
    When::Selection,
)
.shortcut(primary_shortcut!("C"));
pub(super) static PASTE: Action = Action::new(
    "ops.paste",
    "paste",
    &icons::PASTE,
    MenuCmd::Paste,
    When::Folder,
)
.shortcut(primary_shortcut!("V"));
pub(super) static RENAME: Action = Action::new(
    "ops.rename",
    "rename",
    &icons::RENAME,
    MenuCmd::Rename,
    When::Selection,
)
.shortcut("F2");
pub(super) static SHARE: Action = Action::new(
    "ops.share",
    "share",
    &icons::SHARE,
    MenuCmd::Share,
    When::Shareable,
);
pub(super) static TRASH: Action = Action::new(
    "ops.trash",
    "trash",
    &icons::TRASH,
    MenuCmd::Trash,
    When::Selection,
)
.shortcut("Del");
pub(super) static DELETE: Action = Action::new(
    "ops.delete",
    "delete",
    &icons::DELETE,
    MenuCmd::Delete,
    When::Selection,
)
.shortcut("Shift+Del")
.danger();
pub(super) static COPY_PATH: Action = Action::new(
    "ops.copy_path",
    "copy-path",
    &icons::COPY_PATH,
    MenuCmd::CopyPath,
    When::SelectionOrFolder,
)
.shortcut(primary_shortcut!("Shift+C"));
static COPY_AS_NAME: Action = copy_as("ops.copy_as.name", "copy-as-name", PathFormat::Name);
static COPY_AS_STEM: Action = copy_as("ops.copy_as.stem", "copy-as-stem", PathFormat::Stem);
static COPY_AS_QUOTED: Action = copy_as("ops.copy_as.quoted", "copy-as-quoted", PathFormat::Quoted);
static COPY_AS_RELATIVE: Action = copy_as(
    "ops.copy_as.relative",
    "copy-as-relative",
    PathFormat::Relative,
);
static COPY_AS_URI: Action = copy_as("ops.copy_as.uri", "copy-as-uri", PathFormat::Uri);
static COPY_AS_NETWORK: Action = copy_as(
    "ops.copy_as.network",
    "copy-as-network",
    PathFormat::Network,
);
static COPY_AS_WSL: Action = copy_as("ops.copy_as.wsl", "copy-as-wsl", PathFormat::Wsl);
pub(super) static DUPLICATE: Action = Action::new(
    "ops.duplicate",
    "duplicate",
    &icons::DUPLICATE,
    MenuCmd::Duplicate,
    When::Selection,
)
.shortcut(primary_shortcut!("D"));
pub(super) static ADD_TO_DRAWER: Action = Action::new(
    "drawer.add",
    "drawer-add",
    &icons::DRAWER,
    MenuCmd::AddToDrawer,
    When::Selection,
)
.shortcut(primary_shortcut!("Alt+B"));
pub(super) static OPEN_NEW_TAB: Action = Action::new(
    "ops.open_new_tab",
    "open-tab",
    &icons::NEW_TAB,
    MenuCmd::OpenTab,
    When::SingleFolder,
);
pub(super) static OPEN_WITH: Action = Action::new(
    "ops.open_with",
    "open-with",
    &icons::OPEN_WITH,
    MenuCmd::OpenWith,
    When::SingleFile,
);
pub(super) static OPEN_TERMINAL: Action = Action::new(
    "ops.open_terminal",
    "terminal",
    &icons::TERMINAL,
    MenuCmd::OpenTerminal,
    When::Folder,
)
.shortcut("F4");
pub(super) static SELECT_ALL: Action = Action::new(
    "ops.select_all",
    "select-all",
    &icons::SELECT_ALL,
    MenuCmd::SelectAll,
    When::Entries,
)
.shortcut(primary_shortcut!("A"));
pub(super) static DESELECT_ALL: Action = Action::new(
    "ops.deselect_all",
    "deselect-all",
    &icons::DESELECT_ALL,
    MenuCmd::DeselectAll,
    When::Selection,
)
.shortcut(primary_shortcut!("Shift+A"));
pub(super) static TOGGLE_HIDDEN: Action = Action::new(
    "view.show_hidden",
    "hidden",
    &icons::EYE,
    MenuCmd::ToggleHidden,
    When::Folder,
)
.shortcut(if cfg!(target_os = "macos") {
    "⌘+Shift+."
} else {
    "Ctrl+H"
});
pub(super) static RELOAD: Action = Action::new(
    "nav.reload",
    "refresh",
    &icons::RELOAD,
    MenuCmd::Refresh,
    When::Folder,
)
.shortcut("F5");
pub(super) static FIND_DUPLICATES: Action = Action::new(
    "ops.find_duplicates",
    "find-duplicates",
    &icons::LAYERS,
    MenuCmd::FindDuplicates,
    When::Folder,
);
pub(super) static DISK_USAGE_MAP: Action = Action::new(
    "ops.disk_usage_map",
    "disk-usage-map",
    &icons::CLEAN,
    MenuCmd::DiskUsageMap,
    When::Folder,
)
.shortcut("Ctrl+Shift+U");
pub(super) static SEND_KDE_CONNECT: Action = Action::new(
    "ops.send_kde_connect",
    "kde-connect",
    &icons::DEVICE,
    MenuCmd::SendViaKdeConnect,
    When::KdeConnect,
);
pub(super) static PROPERTIES: Action = Action::new(
    "ops.properties",
    "properties",
    &icons::STATUS_INFO,
    MenuCmd::Properties,
    When::Folder,
)
.shortcut("Alt+Enter");

static SORT_NAME: Action = sort_by("view.sort.name", "sort-name", SortBy::Name);
static SORT_SIZE: Action = sort_by("view.sort.size", "sort-size", SortBy::Size);
static SORT_TYPE: Action = sort_by("view.sort.type", "sort-type", SortBy::Type);
static SORT_MODIFIED: Action = sort_by("view.sort.modified", "sort-modified", SortBy::Modified);
static SORT_EXTENSION: Action = sort_by("view.sort.extension", "sort-extension", SortBy::Extension);
static SORT_CREATED: Action = sort_by("view.sort.created", "sort-created", SortBy::Created);
static SORT_ACCESSED: Action = sort_by("view.sort.accessed", "sort-accessed", SortBy::Accessed);
#[cfg(unix)]
static SORT_PERMISSIONS: Action = sort_by(
    "view.sort.permissions",
    "sort-permissions",
    SortBy::Permissions,
);
#[cfg(unix)]
static SORT_OWNER: Action = sort_by("view.sort.owner", "sort-owner", SortBy::Owner);
#[cfg(unix)]
static SORT_GROUP: Action = sort_by("view.sort.group", "sort-group", SortBy::Group);
static SORT_ASCENDING: Action = sort_reverse("view.sort.ascending", "sort-asc", false);
static SORT_DESCENDING: Action = sort_reverse("view.sort.descending", "sort-desc", true);
static CALCULATE_SIZES: Action = Action::new(
    "sizes.calculate_all",
    "calculate-folder-sizes",
    &icons::SORT,
    MenuCmd::ToggleCalculateFolderSizes,
    When::FolderSizes,
)
.fixed();

pub(super) static TRASH_DELETE: Action = Action::new(
    "trash.delete",
    "trash",
    &icons::TRASH,
    MenuCmd::TrashDelete,
    When::TrashSelection,
)
.label("ops.delete")
.fixed();
pub(super) static TRASH_RELOAD: Action = Action::new(
    "trash.reload",
    "trash-reload",
    &icons::RELOAD,
    MenuCmd::TrashReload,
    When::TrashIdle,
)
.label("nav.reload")
.fixed();
pub(super) static TRASH_EMPTY: Action = Action::new(
    "trash.empty",
    "trash-empty",
    &icons::TRASH,
    MenuCmd::TrashEmpty,
    When::TrashNotEmpty,
)
.fixed();
pub(super) static NEW_COLLECTION: Action = Action::new(
    "bookmarks.new_collection",
    "bookmarks/new-collection",
    &icons::FOLDER,
    MenuCmd::NewBookmarkCollection,
    When::Bookmarks,
)
.fixed();
pub(super) static ADD_BOOKMARK: Action = Action::new(
    "bookmarks.add",
    "bookmarks/add",
    &icons::PLUS_CIRCLE,
    MenuCmd::AddBookmark,
    When::Bookmarks,
)
.fixed();

const fn sort_by(id: &'static str, key: &'static str, by: SortBy) -> Action {
    Action::new(id, key, &icons::SORT, MenuCmd::SortBy(by), When::Sortable).fixed()
}

const fn copy_as(id: &'static str, key: &'static str, format: PathFormat) -> Action {
    Action::new(
        id,
        key,
        &icons::COPY_PATH,
        MenuCmd::CopyAs(format),
        When::CopyAs(format),
    )
    .fixed()
}

const fn sort_reverse(id: &'static str, key: &'static str, reverse: bool) -> Action {
    Action::new(
        id,
        key,
        &icons::SORT,
        MenuCmd::SortReverse(reverse),
        When::Sortable,
    )
    .fixed()
}

/// The actions of the window, its tabs and its panes, in the order of
/// [`cajonera_core::config::SHORTCUTS`]. Together with the ones above they cover every
/// configurable shortcut except the palette's own.
static WINDOW_ACTIONS: &[Action] = {
    use ShortcutAction as SA;
    &[
        Action::bound(SA::Back, &icons::ARROW_LEFT, When::Back),
        Action::bound(SA::Forward, &icons::ARROW_RIGHT, When::Forward),
        Action::bound(SA::Up, &icons::ARROW_UP, When::Up),
        Action::bound(SA::Home, &icons::FOLDER, When::Always),
        Action::bound(SA::HomePage, &icons::HOME, When::Always),
        Action::bound(SA::EditLocation, &icons::EDIT, When::Always),
        Action::bound(SA::Search, &icons::SEARCH, When::Folder),
        Action::bound(SA::SearchRecursive, &icons::SEARCH, When::Folder),
        Action::bound(SA::QuickOpen, &icons::SEARCH, When::Always),
        Action::bound(SA::TagPanel, &icons::TAG, When::Taggable),
        Action::bound(SA::Undo, &icons::UNDO, When::Undo),
        Action::bound(SA::Redo, &icons::REDO, When::Redo),
        Action::bound(SA::UndoHistory, &icons::CLOCK, When::Always),
        Action::bound(SA::OpenTrash, &icons::TRASH, When::Always),
        Action::bound(SA::ToggleSidebar, &icons::SIDEBAR, When::Always),
        Action::bound(SA::TogglePreview, &icons::PHOTO, When::Always),
        Action::bound(SA::FolderViewMenu, &icons::FOLDER_VIEW, When::Folder),
        Action::bound(SA::ViewDetails, &icons::DETAILS, When::Folder),
        Action::bound(SA::ViewList, &icons::LIST, When::Folder),
        Action::bound(SA::ViewIcons, &icons::GRID, When::Folder),
        Action::bound(SA::ViewColumns, &icons::COLUMNS, When::Folder),
        Action::bound(SA::ViewPhotos, &icons::PHOTOS, When::Folder),
        Action::bound(SA::ZoomIn, &icons::GRID, When::Icons),
        Action::bound(SA::ZoomOut, &icons::GRID, When::Icons),
        Action::bound(SA::ZoomReset, &icons::GRID, When::Icons),
        Action::bound(SA::Settings, &rune_settings::GEAR, When::Explorer),
        Action::bound(SA::Shortcuts, &icons::DETAILS, When::Always),
        Action::bound(SA::NewWindow, &icons::NEW_WINDOW, When::Explorer),
        Action::bound(SA::NewTab, &icons::NEW_TAB, When::Always),
        Action::bound(SA::CloseTab, &icons::CLOSE, When::Always),
        Action::bound(SA::ReopenTab, &icons::NEW_TAB, When::ClosedTab),
        Action::bound(SA::MoveTabLeft, &icons::ARROW_LEFT, When::TabBefore),
        Action::bound(SA::MoveTabRight, &icons::ARROW_RIGHT, When::TabAfter),
        Action::bound(SA::NextTab, &icons::ARROW_RIGHT, When::OtherTab),
        Action::bound(SA::PrevTab, &icons::ARROW_LEFT, When::OtherTab),
        Action::bound(SA::ToggleSplit, &icons::LAYOUT_DUAL_V, When::Always),
        Action::bound(
            SA::ToggleSplitOrientation,
            &icons::LAYOUT_DUAL_H,
            When::Panes(2),
        ),
        Action::bound(SA::SplitRight, &icons::DOCK_RIGHT, When::SplitRoom),
        Action::bound(SA::SplitDown, &icons::DOCK_BOTTOM, When::SplitRoom),
        Action::bound(SA::ClosePane, &icons::CLOSE, When::Panes(2)),
        Action::bound(SA::PresetSingle, &icons::LAYOUT_SINGLE, When::Always),
        Action::bound(SA::PresetDualVertical, &icons::LAYOUT_DUAL_V, When::Always),
        Action::bound(
            SA::PresetDualHorizontal,
            &icons::LAYOUT_DUAL_H,
            When::Always,
        ),
        Action::bound(SA::PresetThree, &icons::LAYOUT_THREE, When::Always),
        Action::bound(SA::PresetQuad, &icons::LAYOUT_QUAD, When::Always),
        Action::bound(SA::FocusPane1, &icons::DOCK_CENTER, When::Panes(2)),
        Action::bound(SA::FocusPane2, &icons::DOCK_CENTER, When::Panes(2)),
        Action::bound(SA::FocusPane3, &icons::DOCK_CENTER, When::Panes(3)),
        Action::bound(SA::FocusPane4, &icons::DOCK_CENTER, When::Panes(4)),
    ]
};

/// Every action of the catalog, the window's included.
pub(super) fn all() -> impl Iterator<Item = &'static Action> {
    CATALOG.iter().copied().chain(WINDOW_ACTIONS)
}

/// The actions on files, folders and listings, in the order the user is offered them.
pub(super) static CATALOG: &[&Action] = &[
    &NEW,
    &NEW_FOLDER,
    &NEW_FILE,
    &CUT,
    &COPY,
    &PASTE,
    &COPY_PATH,
    &COPY_AS_NAME,
    &COPY_AS_STEM,
    &COPY_AS_QUOTED,
    &COPY_AS_RELATIVE,
    &COPY_AS_URI,
    &COPY_AS_NETWORK,
    &COPY_AS_WSL,
    &DUPLICATE,
    &RENAME,
    &SHARE,
    &SEND_KDE_CONNECT,
    &TRASH,
    &DELETE,
    &ADD_TO_DRAWER,
    &OPEN_NEW_TAB,
    &OPEN_WITH,
    &OPEN_TERMINAL,
    &SELECT_ALL,
    &DESELECT_ALL,
    &SORT,
    &FILTER,
    &TOGGLE_HIDDEN,
    &RELOAD,
    &FIND_DUPLICATES,
    &DISK_USAGE_MAP,
    &PROPERTIES,
    &SORT_NAME,
    &SORT_SIZE,
    &SORT_TYPE,
    &SORT_MODIFIED,
    &SORT_EXTENSION,
    &SORT_CREATED,
    &SORT_ACCESSED,
    #[cfg(unix)]
    &SORT_PERMISSIONS,
    #[cfg(unix)]
    &SORT_OWNER,
    #[cfg(unix)]
    &SORT_GROUP,
    &CALCULATE_SIZES,
    &SORT_ASCENDING,
    &SORT_DESCENDING,
    &TRASH_DELETE,
    &TRASH_RELOAD,
    &TRASH_EMPTY,
    &NEW_COLLECTION,
    &ADD_BOOKMARK,
];

/// The action the user can put in the bar under `id`.
pub(super) fn placeable(id: &str) -> Option<&'static Action> {
    CATALOG
        .iter()
        .copied()
        .find(|action| action.placeable && action.id == id)
}

/// The actions the toolbar editor offers. Sending to a device needs a service that not
/// every system has.
pub(super) fn offered(kde_connect: bool) -> impl Iterator<Item = &'static Action> {
    CATALOG
        .iter()
        .copied()
        .filter(move |action| action.placeable && (kde_connect || action.id != SEND_KDE_CONNECT.id))
}

type Rows = &'static [Option<&'static Action>];

static NEW_ROWS: Rows = &[Some(&NEW_FOLDER), Some(&NEW_FILE)];
static SORT_ROWS: Rows = &[
    Some(&SORT_NAME),
    Some(&SORT_SIZE),
    Some(&SORT_TYPE),
    Some(&SORT_MODIFIED),
    Some(&SORT_EXTENSION),
    Some(&SORT_CREATED),
    Some(&SORT_ACCESSED),
    #[cfg(unix)]
    Some(&SORT_PERMISSIONS),
    #[cfg(unix)]
    Some(&SORT_OWNER),
    #[cfg(unix)]
    Some(&SORT_GROUP),
    None,
    Some(&CALCULATE_SIZES),
    None,
    Some(&SORT_ASCENDING),
    Some(&SORT_DESCENDING),
];
static MORE_ROWS: Rows = &[
    Some(&COPY_PATH),
    Some(&DUPLICATE),
    Some(&DELETE),
    None,
    Some(&OPEN_WITH),
    Some(&OPEN_TERMINAL),
    None,
    Some(&SELECT_ALL),
    Some(&DESELECT_ALL),
    None,
    Some(&PROPERTIES),
];

/// Rows of the bar's own menus; `None` separates groups.
pub(super) fn menu_actions(menu: CommandMenu) -> Rows {
    match menu {
        CommandMenu::New => NEW_ROWS,
        CommandMenu::Sort => SORT_ROWS,
        CommandMenu::More => MORE_ROWS,
        // Built with the listing in view (`filter_menu.rs`).
        CommandMenu::Filter => &[],
    }
}

static TRASH_BUTTONS: &[&Action] = &[&TRASH_RELOAD, &TRASH_EMPTY];
static BOOKMARK_BUTTONS: &[&Action] = &[&NEW_COLLECTION, &ADD_BOOKMARK];

/// Buttons that belong to `place` itself and follow the bar only there.
pub(super) fn place_actions(place: Place) -> &'static [&'static Action] {
    match place {
        Place::Folder | Place::Archive | Place::Home => &[],
        Place::Trash => TRASH_BUTTONS,
        Place::Bookmarks => BOOKMARK_BUTTONS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn folder(count: u64) -> Context {
        Context {
            count,
            entries: 3,
            ..Context::default()
        }
    }

    #[test]
    fn ids_are_unique_and_every_name_is_translated() {
        let mut ids = HashSet::new();
        for action in all() {
            assert!(ids.insert(action.id), "repeated id {}", action.id);
            assert_ne!(
                action.title(),
                action.label,
                "{} has no translation",
                action.id
            );
        }
    }

    #[test]
    fn the_default_bar_only_names_placeable_actions() {
        use cajonera_core::config::toolbar::{DEFAULT_ITEMS, DEFAULT_LABELS, TOOLBAR_SEPARATOR};
        for id in DEFAULT_ITEMS.iter().chain(DEFAULT_LABELS) {
            assert!(*id == TOOLBAR_SEPARATOR || placeable(id).is_some(), "{id}");
        }
        assert!(CATALOG.iter().all(|action| action.id != TOOLBAR_SEPARATOR));
        assert!(placeable("trash.empty").is_none(), "only the Trash has it");
        assert!(placeable("future.action").is_none());
    }

    #[test]
    fn the_editor_offers_devices_only_where_they_can_be_reached() {
        let offers = |kde| offered(kde).any(|action| action.id == SEND_KDE_CONNECT.id);
        assert!(offers(true) && !offers(false));
        assert!(offered(true).all(|action| action.placeable));
    }

    /// A shortcut added without its action would be missing from the palette.
    #[test]
    fn every_configurable_shortcut_has_one_action() {
        for def in cajonera_core::config::SHORTCUTS {
            let actions = all()
                .filter(|action| action.binding() == Some(def.action))
                .count();
            let expected = usize::from(def.action != ShortcutAction::CommandPalette);
            assert_eq!(actions, expected, "{}", def.id);
        }
    }

    /// The bar writes default chords by hand; they must be the configurable ones.
    #[test]
    fn written_shortcuts_are_the_default_ones() {
        let keymap = ResolvedKeymap::default();
        for action in all() {
            if let (Some(written), Some(shortcut)) = (action.shortcut, action.binding()) {
                // This one never changes its text to `⌘`.
                if cfg!(target_os = "macos") && shortcut == ShortcutAction::DiskUsageMap {
                    continue;
                }
                assert_eq!(written, keymap.display(shortcut), "{}", action.id);
            }
        }
    }

    #[test]
    fn window_actions_follow_the_tabs_and_panes() {
        let context = |window| Context {
            window,
            ..Context::default()
        };
        let enabled = |shortcut, window| {
            all()
                .find(|action| action.binding() == Some(shortcut))
                .unwrap()
                .enabled(&context(window))
        };
        use ShortcutAction as SA;
        let one = Window {
            tabs: 1,
            panes: 1,
            ..Window::default()
        };
        let many = Window {
            tabs: 3,
            tab: 2,
            panes: MAX_PANES_PER_TAB,
            closed_tabs: true,
            ..Window::default()
        };
        for (shortcut, alone, crowded) in [
            (SA::NextTab, false, true),
            (SA::MoveTabLeft, false, true),
            (SA::MoveTabRight, false, false),
            (SA::ReopenTab, false, true),
            (SA::SplitRight, true, false),
            (SA::ClosePane, false, true),
            (SA::FocusPane4, false, true),
            (SA::NewTab, true, true),
            (SA::ZoomIn, false, false),
        ] {
            assert_eq!(enabled(shortcut, one), alone, "{shortcut:?}");
            assert_eq!(enabled(shortcut, many), crowded, "{shortcut:?}");
        }
        let picker = Window {
            picker: true,
            ..one
        };
        assert!(enabled(SA::Settings, one) && !enabled(SA::Settings, picker));
        for view in [ViewMode::Grid, ViewMode::Photos] {
            assert!(enabled(SA::ZoomIn, Window { view, ..one }), "{view:?}");
        }
    }

    /// Two icon-only buttons side by side must not look the same.
    #[test]
    fn placeable_actions_have_their_own_key_and_icon() {
        let mut keys = HashSet::new();
        let mut icons = HashSet::new();
        for action in CATALOG.iter().filter(|action| action.placeable) {
            assert!(keys.insert(action.key), "repeated key {}", action.key);
            assert!(
                icons.insert(action.icon.name),
                "repeated icon {}",
                action.id
            );
        }
        assert!(!keys.contains("more"), "the More button owns that key");
    }

    #[test]
    fn availability_follows_the_selection() {
        let none = folder(0);
        let one_file = Context {
            single_file: true,
            ..folder(1)
        };
        let one_folder = Context {
            single_folder: true,
            ..folder(1)
        };
        let many = folder(2);
        for (action, expected) in [
            (&PASTE, [true, true, true, true]),
            (&PROPERTIES, [true, true, true, true]),
            (&SELECT_ALL, [true, true, true, true]),
            (&COPY, [false, true, true, true]),
            (&COPY_PATH, [true, true, true, true]),
            (&RENAME, [false, true, true, true]),
            (&OPEN_WITH, [false, true, false, false]),
            (&OPEN_NEW_TAB, [false, false, true, false]),
            (&SEND_KDE_CONNECT, [false, false, false, false]),
        ] {
            let got = [&none, &one_file, &one_folder, &many].map(|c| action.enabled(c));
            assert_eq!(got, expected, "{}", action.id);
        }
        assert!(!SELECT_ALL.enabled(&Context::default()), "empty folder");
        let archive = |count| Context {
            place: Place::Archive,
            ..folder(count)
        };
        assert!(!COPY_PATH.enabled(&archive(0)) && COPY_PATH.enabled(&archive(1)));
        assert_eq!(SHARE.enabled(&many), cfg!(windows));
        assert!(SEND_KDE_CONNECT.enabled(&Context {
            kde_connect: true,
            ..many
        }));
    }

    #[test]
    fn folder_actions_are_off_in_the_trash_and_in_bookmarks() {
        for place in [Place::Trash, Place::Bookmarks, Place::Home] {
            let context = Context {
                place,
                single_file: true,
                kde_connect: true,
                folder_sizes_enabled: true,
                ..folder(1)
            };
            for action in CATALOG.iter().filter(|action| action.placeable) {
                let sortable = action.id == SORT.id && place == Place::Trash;
                assert_eq!(action.enabled(&context), sortable, "{}", action.id);
            }
        }
    }

    #[test]
    fn trash_actions_run_only_in_the_trash() {
        let idle = Context {
            place: Place::Trash,
            trash_items: 2,
            trash_selected: true,
            ..Context::default()
        };
        for action in [&TRASH_DELETE, &TRASH_RELOAD, &TRASH_EMPTY] {
            assert!(action.enabled(&idle), "{}", action.id);
            assert!(!action.enabled(&folder(1)), "{}", action.id);
        }
        let loading = Context {
            trash_loading: true,
            ..idle
        };
        assert!(!TRASH_EMPTY.enabled(&loading) && !TRASH_RELOAD.enabled(&loading));
        assert!(!TRASH_EMPTY.enabled(&Context {
            trash_items: 0,
            ..idle
        }));
        assert_eq!(TRASH.in_place(Place::Trash).id, TRASH_DELETE.id);
        assert_eq!(DELETE.in_place(Place::Trash).id, TRASH_DELETE.id);
        assert_eq!(RELOAD.in_place(Place::Trash).id, TRASH_RELOAD.id);
        assert_eq!(TRASH.in_place(Place::Folder).id, TRASH.id);
    }

    #[test]
    fn switches_name_what_pressing_them_does() {
        let shown = Context {
            show_hidden: true,
            ..Context::default()
        };
        assert_eq!(
            TOGGLE_HIDDEN.name(&Context::default()),
            t("view.show_hidden")
        );
        assert_eq!(TOGGLE_HIDDEN.name(&shown), t("view.hide_hidden"));
        assert!(TOGGLE_HIDDEN.checked(&shown));
        let (hidden, filter) = if cfg!(target_os = "macos") {
            ("⌘+Shift+.", "⌘+Shift+L")
        } else {
            ("Ctrl+H", "Ctrl+Shift+L")
        };
        assert!(TOGGLE_HIDDEN.help(&shown).ends_with(hidden));
        assert!(FILTER.help(&shown).ends_with(filter));
        assert_eq!(
            TOGGLE_HIDDEN.menu_item(&shown).shortcut.as_deref(),
            Some(hidden)
        );
    }
}
