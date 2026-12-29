//! The action catalog: one entry per user action with its stable id, name, icon,
//! shortcut and the situations where it can run.
//!
//! The command bar and its menus are built from it, so a name or a shortcut is written
//! once. Ids are the ones `docs/shortcuts.md` reserves for `[keymap.override]` and are
//! stored in `config.toml`: never rename or reuse one.

use super::command_bar::CommandMenu;
use super::keys::menu_entry;
use super::{MenuCmd, MenuItemView, icons};
use crate::i18n::t;
use crate::state::AppState;
use cajonera_core::{EntryKind, PaneId, SortBy, SortSpec};

/// What the pane shows, which decides the actions that make sense in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Place {
    #[default]
    Folder,
    Home,
    Trash,
    Bookmarks,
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
}

impl Context {
    pub(super) fn of_pane(s: &AppState, pane_id: u32) -> Self {
        let mut context = Self {
            show_hidden: s.show_hidden,
            kde_connect: s.kdeconnect_available,
            ..Self::default()
        };
        let pane_id = PaneId(pane_id);
        if s.is_home_pane(pane_id) {
            context.place = Place::Home;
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

/// When an action can run. Except for the ones that name another place, all of them
/// need a folder on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Folder,
    /// The folder is not empty.
    Entries,
    Selection,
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
        let here = match self.when {
            When::Folder => true,
            When::Entries => context.entries > 0,
            When::Selection => selection,
            When::SingleFile => context.single_file,
            When::SingleFolder => context.single_folder,
            When::Shareable => cfg!(windows) && selection,
            When::KdeConnect => context.kde_connect && selection,
            When::FolderSizes => context.folder_sizes_enabled && context.entries > 0,
            When::Sortable => return matches!(context.place, Place::Folder | Place::Trash),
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
        here && context.place == Place::Folder
    }

    /// Whether what it switches is on.
    pub(super) fn checked(&self, context: &Context) -> bool {
        match self.command {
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
    When::Selection,
)
.shortcut(primary_shortcut!("Shift+C"));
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

/// Every action, in the order the user is offered them.
pub(super) static CATALOG: &[&Action] = &[
    &NEW,
    &NEW_FOLDER,
    &NEW_FILE,
    &CUT,
    &COPY,
    &PASTE,
    &COPY_PATH,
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
        Place::Folder | Place::Home => &[],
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
        for action in CATALOG {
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
            (&COPY_PATH, [false, true, true, true]),
            (&RENAME, [false, true, true, true]),
            (&OPEN_WITH, [false, true, false, false]),
            (&OPEN_NEW_TAB, [false, false, true, false]),
            (&SEND_KDE_CONNECT, [false, false, false, false]),
        ] {
            let got = [&none, &one_file, &one_folder, &many].map(|c| action.enabled(c));
            assert_eq!(got, expected, "{}", action.id);
        }
        assert!(!SELECT_ALL.enabled(&Context::default()), "empty folder");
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
