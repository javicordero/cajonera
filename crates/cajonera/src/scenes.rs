//! Deterministic headless scenes for `--list-scenes` / `--snap --scene <name>`.
//!
//! Every scene owns its shell, workspace and listing data and marks startup Ready.
//! `app::setup` therefore starts no core threads and `poll` runs no deferred startup:
//! a snapshot never reads the user's config, session or filesystem, and needs no
//! network. Fixtures live under the OS temp directory only.
//!
//! Scene names (also printed by `--list-scenes`):
//! - `empty`       one pane, empty folder;
//! - `files`       one pane with a generated temp fixture (files, a folder, a hidden file);
//! - `large`       10.000 synthetic entries (virtualized views);
//! - `error`       one pane whose listing failed;
//! - `files-light` the `files` scene in the light theme.
//! - `preferences-updates` the Updates section of a copy that does not update itself;
//! - `file-types`  every bundled file-type icon in Icons view (also `-light`);
//! - `columns` (and `-light`) the Columns view on a real temp tree with a text
//!   file selected; `columns-folder` with a folder selected;
//! - `drag-cascade` a real temp tree (`Clients/2025/Invoices` + a PDF at the
//!   root) with a live core, so a scripted headless drag can spring-load the
//!   cascade panels and drop the file three levels deep.
//! - `folder-view` a folder with its own view, `-menu` with its menu open,
//!   `-picker` with the options of the Icons view and `-inherited-light` a folder
//!   inside it, changed but not saved;
//! - `preferences-files` (and `-light`) the Files tab of Settings;
//! - `toasts` (and `-light`) a long warning, an error and a success with Undo;
//! - `transfer` (and `-light`) a copy under way with its speed and time left, in the status
//!   bar and in the task center;
//! - `in-use` (and `-light`) the summary of a move stopped by programs with files open;
//! - `conflict` and `conflict-batch` (and `-light`) the questions of a copy that finds one or
//!   several names taken; `close-running` closing the window during a copy; `tasks` the task
//!   panel with a waiting and an interrupted copy, `tasks-cleanup` its question;
//! - `trash-empty`, `network-connect` and `properties` those dialogs; `network-connect-sftp`
//!   an SFTP server seen for the first time;
//! - `home` (and `-light`, `-first-run`, `-search`, `-split`) the home page with sample
//!   pins, layouts, recent items, disks and tags. The page adapts to its pane:
//!   `--size 640x900` shows it in a narrow window;
//! - `drawer` (and `-light`) the `files` scene with seven items in the
//!   drawer, one of them missing, folded and unfolded;
//! - `toolbar-custom` (and `-light`) the `files` scene with a customized command bar;
//!   narrow windows show what goes to the More menu;
//! - `filter` (and `-light`) the `files` scene filtered by two tags and an extension;
//!   `filter-menu` and `filter-tags-light` with the menu and its Type or Tags submenu open;
//! - `quick-look-code`, `-csv` and `-json` (and `-light`), `-log` and `-json-invalid` a sample
//!   file in Quick Look; `preview-code`, `preview-csv` and `preview-json-light` in the panel;
//! - `tag-panel` (and `-light`) the `files` scene with two files selected and the tag panel
//!   of the status bar open; `tag-panel-create` after typing the name of a new tag;
//!   `tag-names`, `tag-names-list` and `tag-names-icons` with the names of the tags shown
//!   on the files, and `preferences-tags` the Tags page of Settings;
//! - `sidebar-devices` the `files` scene with five disks in the sidebar, one of them
//!   with an eject button;
//! - `toolbar-editor` (and `-light`) the editor of that bar, inside the main window;
//! - `command-palette` (and `-light`) the `files` scene with the command palette open and
//!   three recent actions; `command-palette-search` after typing "sort";
//! - `batch-rename` (and `-light`) the batch rename dialog with one name already taken;
//! - `context-menu` (and `-light`) the file menu with its search field and two
//!   pinned entries; `context-menu-search` (and `-light`) after typing "co", and
//!   `context-menu-empty` when nothing matches;
//! - `copy-path-as` (and `-light`) the formats of "Copy Path As…" for a file, with another
//!   folder in the second pane; `-network` the same on a mapped drive, `-search` and
//!   `-palette` how the menu search and the command palette find them;
//! - `archive` (and `-light`) inside an archive, `archive-menu` with the menu of a file and
//!   `archive-compress` (and `-light`) the custom compression dialog;
//!   `folder-picker` (and `-light`) a window opened to choose a folder; `image-picker` the
//!   same for an image.

use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, FsError, ListingState, MetaState, ViewMode};

use crate::state::{AppState, Startup};
use crate::theme::{Appearance, ThemeMode};
use crate::views::files::{FilesHost, FilesPane};
use crate::views::shell::ShellView;

/// A named scene: the CLI name and the function that builds its state.
pub type Scene = (&'static str, fn(&mut AppState));

/// Every scene, in `--list-scenes` order.
pub const ALL: &[Scene] = &[
    ("empty", empty),
    ("files", files),
    ("large", large),
    ("error", error),
    ("home", home),
    ("home-light", home_light),
    ("home-first-run", home_first_run),
    ("home-search", home_search),
    ("home-split", home_split),
    ("files-light", files_light),
    ("files-tree", |s| files_tree(s, Appearance::Dark)),
    ("files-tree-light", |s| files_tree(s, Appearance::Light)),
    ("search-categorized", search_categorized),
    ("search-categorized-light", search_categorized_light),
    ("quick-open", quick_open),
    ("quick-open-light", quick_open_light),
    ("quick-open-empty", quick_open_empty),
    ("command-palette", |s| {
        command_palette(s, Appearance::Dark, "")
    }),
    ("command-palette-light", |s| {
        command_palette(s, Appearance::Light, "")
    }),
    ("command-palette-search", |s| {
        command_palette(s, Appearance::Dark, "sort")
    }),
    ("preferences", preferences),
    ("preferences-updates", preferences_updates),
    ("drag-cascade", drag_cascade),
    ("drawer", drawer),
    ("drawer-light", drawer_light),
    ("multipane-quad", multipane_quad),
    ("multipane-popover", multipane_popover),
    ("multipane-light", multipane_light),
    ("kind-grouped", kind_grouped),
    ("kind-drill", kind_drill),
    ("kind-grouped-light", kind_grouped_light),
    ("clean", clean),
    ("clean-light", clean_light),
    ("clean-confirm", clean_confirm),
    ("clean-heavy", clean_heavy),
    ("clean-duplicates", clean_duplicates),
    ("clean-duplicates-light", clean_duplicates_light),
    ("clean-duplicates-start", clean_duplicates_start),
    ("clean-disk-usage", clean_disk_usage),
    ("clean-disk-usage-light", clean_disk_usage_light),
    ("clean-disk-usage-sunburst", clean_disk_usage_sunburst),
    (
        "clean-disk-usage-sunburst-light",
        clean_disk_usage_sunburst_light,
    ),
    ("toasts", toasts),
    ("toasts-light", toasts_light),
    ("transfer", |s| transfer(s, Appearance::Dark, false)),
    ("transfer-light", |s| transfer(s, Appearance::Light, false)),
    ("delete-progress", |s| transfer(s, Appearance::Dark, true)),
    ("delete-progress-light", |s| {
        transfer(s, Appearance::Light, true)
    }),
    ("in-use", |s| in_use(s, Appearance::Dark)),
    ("in-use-light", |s| in_use(s, Appearance::Light)),
    ("conflict", |s| conflict(s, Appearance::Dark)),
    ("conflict-light", |s| conflict(s, Appearance::Light)),
    ("conflict-batch", |s| conflict_batch(s, Appearance::Dark)),
    ("conflict-batch-light", |s| {
        conflict_batch(s, Appearance::Light)
    }),
    ("close-running", close_running),
    ("tasks", |s| tasks(s, false)),
    ("tasks-cleanup", |s| tasks(s, true)),
    ("trash-empty", trash_empty),
    ("network-connect", network_connect),
    ("network-connect-sftp", network_connect_sftp),
    ("properties", properties),
    ("properties-folder-appearance", properties_folder_appearance),
    ("folder-customize-menu", folder_customize_menu),
    ("undo-history", undo_history),
    ("undo-history-light", undo_history_light),
    ("bookmarks", bookmarks_dark),
    ("bookmarks-light", bookmarks_light),
    ("bookmarks-list", bookmarks_list),
    ("bookmarks-dialog", bookmarks_dialog),
    ("custom-sidebar", custom_sidebar),
    ("sidebar-devices", sidebar_devices),
    ("custom-sidebar-dialog", custom_sidebar_dialog),
    ("custom-sidebar-dialog-light", custom_sidebar_dialog_light),
    ("folder-highlights", folder_highlights),
    ("folder-highlights-light", folder_highlights_light),
    ("columns", columns_file),
    ("columns-folder", columns_folder),
    ("columns-light", columns_light),
    ("file-types", file_types),
    ("file-types-light", file_types_light),
    ("folder-view", folder_view),
    ("folder-view-menu", folder_view_menu),
    ("folder-view-picker", folder_view_picker),
    ("folder-view-inherited-light", folder_view_inherited_light),
    ("preferences-files", preferences_files),
    ("preferences-tags", preferences_tags),
    ("preferences-files-light", preferences_files_light),
    ("preferences-shortcuts", preferences_shortcuts),
    ("preferences-shortcuts-light", preferences_shortcuts_light),
    ("preferences-actions", |s| preferences_actions(s, false)),
    ("preferences-actions-editor", |s| {
        preferences_actions(s, true)
    }),
    ("context-menu-actions", context_menu_actions),
    ("filter", |s| filter(s, Appearance::Dark)),
    ("filter-light", |s| filter(s, Appearance::Light)),
    ("filter-menu", |s| filter_menu(s, Appearance::Dark, false)),
    ("filter-tags-light", |s| {
        filter_menu(s, Appearance::Light, true)
    }),
    ("tag-panel", |s| tag_panel(s, Appearance::Dark, "")),
    ("tag-panel-light", |s| tag_panel(s, Appearance::Light, "")),
    ("tag-panel-create", |s| {
        tag_panel(s, Appearance::Dark, "Invoices")
    }),
    ("tag-names", |s| {
        tag_names(s, crate::views::toolbar::ViewMode::Details)
    }),
    ("tag-names-list", |s| {
        tag_names(s, crate::views::toolbar::ViewMode::List)
    }),
    ("tag-names-icons", |s| {
        tag_names(s, crate::views::toolbar::ViewMode::Icons)
    }),
    ("toolbar-custom", toolbar_custom),
    ("toolbar-custom-light", toolbar_custom_light),
    ("toolbar-editor", toolbar_editor),
    ("toolbar-editor-light", toolbar_editor_light),
    ("batch-rename", |s| batch_rename(s, Appearance::Dark)),
    ("batch-rename-light", |s| batch_rename(s, Appearance::Light)),
    ("context-menu", |s| context_menu(s, Appearance::Dark, "")),
    ("context-menu-light", |s| {
        context_menu(s, Appearance::Light, "")
    }),
    ("archive", |s| archive(s, Appearance::Dark)),
    ("archive-light", |s| archive(s, Appearance::Light)),
    ("archive-menu", archive_menu),
    ("archive-compress", |s| {
        archive_compress(s, Appearance::Dark)
    }),
    ("archive-compress-light", |s| {
        archive_compress(s, Appearance::Light)
    }),
    ("folder-picker", |s| folder_picker(s, Appearance::Dark)),
    ("folder-picker-light", |s| {
        folder_picker(s, Appearance::Light)
    }),
    ("image-picker", image_picker),
    ("context-menu-search", |s| {
        context_menu(s, Appearance::Dark, "co")
    }),
    ("context-menu-search-light", |s| {
        context_menu(s, Appearance::Light, "co")
    }),
    ("context-menu-empty", |s| {
        context_menu(s, Appearance::Dark, "zzz")
    }),
    ("copy-path-as", |s| {
        copy_path_as(s, Appearance::Dark, false);
        crate::views::shell::copy_as::scene(s);
    }),
    ("copy-path-as-light", |s| {
        copy_path_as(s, Appearance::Light, false);
        crate::views::shell::copy_as::scene(s);
    }),
    ("copy-path-as-network", |s| {
        copy_path_as(s, Appearance::Dark, true);
        crate::views::shell::copy_as::scene(s);
    }),
    ("copy-path-as-search", |s| {
        copy_path_as(s, Appearance::Light, false);
        crate::views::shell::menu_search::scene(s, &[], &crate::i18n::t("ops.copy_path"));
    }),
    ("copy-path-as-palette", |s| {
        copy_path_as(s, Appearance::Dark, false);
        crate::views::shell::command_palette::scene(s, &[], &crate::i18n::t("ops.copy_path"));
    }),
    ("quick-look-markdown", |s| {
        quick_look_markdown(s, Appearance::Dark)
    }),
    ("quick-look-markdown-light", |s| {
        quick_look_markdown(s, Appearance::Light)
    }),
    ("quick-look-archive", quick_look_archive),
    ("quick-look-font", quick_look_font),
    ("quick-look-code", |s| {
        preview_of(s, Appearance::Dark, "report.rs", true)
    }),
    ("quick-look-code-light", |s| {
        preview_of(s, Appearance::Light, "report.rs", true)
    }),
    ("quick-look-log", |s| {
        preview_of(s, Appearance::Dark, "server.log", true)
    }),
    ("quick-look-csv", |s| {
        preview_of(s, Appearance::Dark, "orders.csv", true)
    }),
    ("quick-look-csv-light", |s| {
        preview_of(s, Appearance::Light, "orders.csv", true)
    }),
    ("quick-look-json", |s| {
        preview_of(s, Appearance::Dark, "trip.json", true)
    }),
    ("quick-look-json-light", |s| {
        preview_of(s, Appearance::Light, "trip.json", true)
    }),
    ("quick-look-json-invalid", |s| {
        preview_of(s, Appearance::Dark, "broken.json", true)
    }),
    ("preview-code", |s| {
        preview_of(s, Appearance::Dark, "report.rs", false)
    }),
    ("preview-csv", |s| {
        preview_of(s, Appearance::Dark, "orders.csv", false)
    }),
    ("preview-json-light", |s| {
        preview_of(s, Appearance::Light, "trip.json", false)
    }),
    ("op-waiting", op_waiting),
    ("op-waiting-pane", op_waiting_pane),
    ("op-resumed", op_resumed),
];

/// A fresh, deterministic single-pane shell rooted at `root`.
fn reset(state: &mut AppState, root: &Path, appearance: Appearance) {
    // Scenes run before app::setup; pin English first so every label the scene
    // builds is deterministic regardless of the machine's locale.
    crate::i18n::set_scene_language();
    state.workspace = Workspace::new();
    state.workspace.open_tab(root, ViewMode::Details);
    state.home = Some(root.to_path_buf());
    state.shell = ShellView::launch_at(Some(root));
    state.theme_mode = match appearance {
        Appearance::Light => ThemeMode::Light,
        Appearance::LightRose => ThemeMode::LightRose,
        Appearance::DarkGray => ThemeMode::DarkGray,
        Appearance::DarkLegacy => ThemeMode::DarkLegacy,
        Appearance::Dark => ThemeMode::Dark,
    };
    state.startup = Startup::Ready;
    state.visible = Some(true);
}

/// Install `entries` as the active pane's listing and mount its file view.
fn mount(
    state: &mut AppState,
    entries: Vec<FileEntry>,
    listing: ListingState,
    error: Option<FsError>,
) {
    let Some(pane) = state.workspace.active_pane().map(|pane| pane.id) else {
        return;
    };
    let path = state
        .active_folder()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    if let Some(pane_state) = state.pane_mut(pane) {
        pane_state.dir.state = listing;
        pane_state.dir.error = error;
    }
    let appearance = state.appearance();
    let mut files = FilesPane::new(appearance);
    files.change_directory(path, entries);
    files.set_focused(true);
    state.files.insert(pane, files);
    state.refresh_pane_content(pane);
    state.sync_shell();
}

/// One synthetic entry; hidden is derived from the name.
fn entry(id: u32, path: PathBuf, kind: EntryKind, size: Option<u64>) -> FileEntry {
    let name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    let hidden = name.to_string_lossy().starts_with('.');
    let mime = mime_guess::from_path(&path)
        .first_raw()
        .map(|mime| cajonera_core::MimeInfo {
            mime: mime.into(),
            source: cajonera_core::MimeSource::Extension,
        });
    FileEntry {
        readonly: false,
        id,
        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).0,
        name: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).1,
        kind,
        hidden,
        size,
        modified: None,
        mime,
        icon: Default::default(),
        meta: MetaState::Ready,
        extra: None,
    }
}

/// Temp root used by scenes.
///
/// On Windows the user temp directory contains the account name, which must never
/// end up in a snapshot (paths are rendered in the breadcrumbs); the system temp
/// directory is neutral and equally disposable. Elsewhere `/tmp` is already neutral.
fn fixture_root() -> PathBuf {
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let temp = PathBuf::from(root).join("Temp");
        if temp.is_dir() {
            return temp;
        }
    }
    std::env::temp_dir()
}

/// Recreate a named fixture directory under the neutral temp root.
fn fixture(tag: &str) -> PathBuf {
    let root = fixture_root().join(format!("cajonera-scene-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::create_dir_all(&root);
    root
}

fn empty(state: &mut AppState) {
    let root = fixture("empty");
    reset(state, &root, Appearance::Dark);
    mount(state, Vec::new(), ListingState::Complete, None);
}

fn files(state: &mut AppState) {
    files_with(state, Appearance::Dark);
}

fn files_with(state: &mut AppState, appearance: Appearance) {
    let root = fixture("files");
    let mut entries = Vec::new();
    let mut id = 0u32;

    let projects = root.join("projects");
    let _ = std::fs::create_dir_all(&projects);
    let readme = projects.join("readme.md");
    let _ = std::fs::write(&readme, b"# projects\n");
    entries.push(entry(id, projects, EntryKind::Dir, None));
    id += 1;

    for (name, size) in [
        ("notes.txt", 128u64),
        ("photo.png", 2048),
        ("archive.zip", 4096),
        ("README.md", 512),
    ] {
        let path = root.join(name);
        let _ = std::fs::write(&path, vec![b'x'; size as usize]);
        entries.push(entry(id, path, EntryKind::File, Some(size)));
        id += 1;
    }

    let hidden = root.join(".env");
    let _ = std::fs::write(&hidden, b"CAJONERA=1\n");
    entries.push(entry(id, hidden, EntryKind::File, Some(11)));

    reset(state, &root, appearance);
    mount(state, entries, ListingState::Complete, None);
    crate::views::shell::bookmarks::install(
        state,
        cajonera_core::bookmarks::BookmarkLibrary::starter(),
    );
}

fn large(state: &mut AppState) {
    let root = fixture("large");
    let entries: Vec<FileEntry> = (0..10_000u32)
        .map(|i| {
            let is_dir = i % 100 == 0;
            let name = if is_dir {
                format!("folder-{i:05}")
            } else {
                format!("file-{i:05}.dat")
            };
            entry(
                i,
                root.join(name),
                if is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                if is_dir {
                    None
                } else {
                    Some(u64::from(i % 4096) * 4)
                },
            )
        })
        .collect();
    reset(state, &root, Appearance::Dark);
    mount(state, entries, ListingState::Complete, None);
}

fn error(state: &mut AppState) {
    let root = fixture_root().join("cajonera-scene-error").join("missing");
    reset(state, &root, Appearance::Dark);
    mount(
        state,
        Vec::new(),
        ListingState::Failed,
        Some(FsError::NotFound { path: root }),
    );
}

/// Show the home page in the active pane without asking the disk for anything.
fn show_home_page(state: &mut AppState) {
    let pane = state.workspace.active_pane().map(|pane| pane.id);
    let generation = state.generations.next();
    state
        .workspace
        .navigate_active_pane(cajonera_core::nav::Location::Home, generation);
    if let Some(pane) = pane {
        state.files.remove(&pane);
        state.refresh_pane_content(pane);
    }
    state.sync_shell();
}

fn home_places(state: &mut AppState, root: &Path) {
    use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};
    let disk = |id: &str, label: &str, free: u64, used: f32| SidebarRowView {
        id: id.into(),
        label: label.into(),
        glyph: SidebarGlyph::Drive,
        detail: Some(crate::i18n::size(free)),
        capacity_ratio: Some(used),
        ..Default::default()
    };
    let share = |label: &str, disabled: bool| SidebarRowView {
        id: root.join(label).display().to_string(),
        label: label.into(),
        glyph: SidebarGlyph::Network,
        disabled,
        detail: disabled.then(|| crate::i18n::t("nav.network.inactive")),
        ..Default::default()
    };
    for (id, title, rows) in [
        (
            "devices",
            "nav.sidebar.devices",
            vec![
                disk("/", "System", 128 << 30, 0.72),
                disk("/media/backup", "Backup", 41 << 30, 0.95),
            ],
        ),
        (
            "network",
            "nav.sidebar.network",
            vec![share("team", false), share("archive", true)],
        ),
    ] {
        state.shell.sidebar.sections.push(SidebarSectionView {
            id: id.into(),
            title: crate::i18n::t(title),
            rows,
            ..Default::default()
        });
    }
}

/// The home page after some use. Every item is made up and nothing is read from disk.
fn home_with(state: &mut AppState, appearance: Appearance) {
    use cajonera_core::config::{ConfigFile, SavedLayout, SavedLayoutNode};
    use cajonera_core::{SplitAxis, tags};

    let root = fixture("home");
    reset(state, &root, appearance);
    let mut file = ConfigFile::from_source(root.join("config.toml"), "");
    let config = file.config_mut();
    for (name, folder) in [
        ("Projects", true),
        ("Budget 2026.xlsx", false),
        ("Photos", true),
        ("Trip to the coast.pdf", false),
        ("Notes.md", false),
        ("Music", true),
    ] {
        config.home.pin(&root.join(name), folder, None);
    }
    config.sidebar.ensure_default_sections("Favorites");
    for name in ["Projects", "Photos"] {
        config.sidebar.add_path("favorites", &root.join(name));
    }
    let leaf = |name: &str| SavedLayoutNode::Leaf {
        path: root.join(name),
    };
    let split = |first, second| SavedLayoutNode::Split {
        axis: SplitAxis::Vertical,
        ratio: 0.5,
        first: Box::new(first),
        second: Box::new(second),
    };
    config.layouts = vec![
        SavedLayout {
            name: "Development".into(),
            root: split(leaf("src"), split(leaf("docs"), leaf("assets"))),
        },
        SavedLayout {
            name: "Sort photos".into(),
            root: split(leaf("Camera"), leaf("Photos")),
        },
    ];
    state.config = Some(file);
    let mut folders = tags::RecentFolders::default();
    for name in ["Invoices", "Downloads", "Projects/website", "Photos/2026"] {
        folders.record(&root.join(name));
    }
    let mut files = tags::RecentFiles::default();
    for name in ["Downloads/ticket.pdf", "Photos/2026/beach.jpg", "Notes.md"] {
        files.record(&root.join(name));
    }
    crate::views::shell::tags::install(state, tags::TagLibrary::with_defaults(), folders);
    crate::views::shell::home::install(state, files);
    home_places(state, &root);
    crate::views::shell::sidebar_sections::ensure_defaults_and_rebuild(state);
    crate::views::shell::bookmarks::install(
        state,
        cajonera_core::bookmarks::BookmarkLibrary::starter(),
    );
    show_home_page(state);
}

fn home(state: &mut AppState) {
    home_with(state, Appearance::Dark);
}

fn home_light(state: &mut AppState) {
    home_with(state, Appearance::Light);
}

/// The first launch: no pins, recent items or saved layouts yet.
fn home_first_run(state: &mut AppState) {
    use cajonera_core::tags;
    let root = fixture("home-first-run");
    reset(state, &root, Appearance::Dark);
    state.config = Some(cajonera_core::config::ConfigFile::from_source(
        root.join("config.toml"),
        "",
    ));
    crate::views::shell::tags::install(
        state,
        tags::TagLibrary::with_defaults(),
        tags::RecentFolders::default(),
    );
    home_places(state, &root);
    crate::views::shell::sidebar_sections::ensure_defaults_and_rebuild(state);
    show_home_page(state);
}

/// Results while typing in the page's field.
fn home_search(state: &mut AppState) {
    home_with(state, Appearance::Dark);
    if let Some(pane) = state.active_pane_id() {
        crate::views::shell::home::type_text(state, pane, "pho");
    }
}

/// The page beside a folder: each pane has its own location.
fn home_split(state: &mut AppState) {
    home_with(state, Appearance::Dark);
    let Some(root) = state.home.clone() else {
        return;
    };
    let folder = root.join("Projects");
    let _ = state.workspace.split_active(
        cajonera_core::SplitAxis::Vertical,
        0.5,
        &folder,
        ViewMode::Details,
    );
    let entries = ["website", "logo.svg", "plan.md"]
        .iter()
        .enumerate()
        .map(|(id, name)| {
            let folder = !name.contains('.');
            let kind = if folder {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            entry(
                id as u32,
                root.join("Projects").join(name),
                kind,
                Some(4096),
            )
        })
        .collect();
    state.sync_shell();
    mount(state, entries, ListingState::Complete, None);
}

fn preferences(state: &mut AppState) {
    files(state);
    crate::views::shell::preferences::open(state, true);
}

fn preferences_updates(state: &mut AppState) {
    use crate::views::shell::preferences::{SettingsTab, switch_tab};
    preferences(state);
    switch_tab(state, SettingsTab::Updates);
}

/// The `files` scene in large icons, saved for the folder and the ones inside.
fn folder_view_with(state: &mut AppState, appearance: Appearance) {
    use crate::folder_views::{FolderViewCmd, pick_icon_size, run};
    files_with(state, appearance);
    state.set_view_mode(crate::views::toolbar::ViewMode::Icons);
    pick_icon_size(state, 96);
    run(state, FolderViewCmd::ToggleBelow);
    state.shell.overlays.toasts.clear();
}

fn folder_view(state: &mut AppState) {
    folder_view_with(state, Appearance::Dark);
}

fn folder_view_menu(state: &mut AppState) {
    folder_view(state);
    if let Some(menu) = crate::folder_views::menu_model(state) {
        let trigger = "status-bar/status/right/folder-view".to_owned();
        state
            .shell
            .overlays
            .open_menu(menu, Some((880.0, 730.0)), Some(trigger));
    }
}

fn folder_view_picker(state: &mut AppState) {
    folder_view(state);
    state.view_hover.picker = Some(crate::views::toolbar::ViewMode::Icons);
}

fn folder_view_inherited_light(state: &mut AppState) {
    folder_view_with(state, Appearance::Light);
    let Some((pane, root)) = state
        .workspace
        .active_pane()
        .and_then(|pane| Some((pane.id, pane.nav.current.folder()?.to_path_buf())))
    else {
        return;
    };
    let projects = root.join("projects");
    state.open_path(pane, projects.clone(), true);
    if let Some(files) = state.files.get_mut(&pane) {
        let readme = projects.join("readme.md");
        files.change_directory(projects, vec![entry(0, readme, EntryKind::File, Some(11))]);
    }
    if let Some(pane) = state.pane_mut(pane) {
        pane.dir.state = ListingState::Complete;
    }
    state.refresh_pane_content(pane);
    state.set_view_mode(crate::views::toolbar::ViewMode::List);
}

fn preferences_files_with(state: &mut AppState, appearance: Appearance) {
    use crate::views::shell::preferences::{SettingsTab, open, switch_tab};
    folder_view_with(state, appearance);
    // Settings previews the theme of its own form, read from the config.
    let theme = match appearance {
        Appearance::Light => "light",
        _ => "dark",
    };
    state.config = Some(cajonera_core::config::ConfigFile::from_source(
        "config.toml",
        &format!("[appearance]\ntheme = \"{theme}\""),
    ));
    open(state, true);
    switch_tab(state, SettingsTab::Files);
}

fn preferences_tags(state: &mut AppState) {
    use crate::views::shell::preferences::{SettingsTab, open, switch_tab};
    tag_names(state, crate::views::toolbar::ViewMode::Details);
    open(state, true);
    switch_tab(state, SettingsTab::Tags);
}

fn preferences_files(state: &mut AppState) {
    preferences_files_with(state, Appearance::Dark);
}

fn preferences_files_light(state: &mut AppState) {
    preferences_files_with(state, Appearance::Light);
}

fn preferences_shortcuts_with(state: &mut AppState, appearance: Appearance) {
    use crate::views::shell::preferences::{SettingsTab, open, switch_tab};
    files_with(state, appearance);
    let theme = match appearance {
        Appearance::Light => "light",
        _ => "dark",
    };
    state.config = Some(cajonera_core::config::ConfigFile::from_source(
        "config.toml",
        &format!(
            "[appearance]\ntheme = \"{theme}\"\n[keymap.override]\n\"nav.reload\" = \"ctrl+shift+r\"\n\"ops.open_terminal\" = \"ctrl+alt+t\"\n"
        ),
    ));
    state.sync_keymap();
    open(state, true);
    switch_tab(state, SettingsTab::Shortcuts);
}

fn preferences_actions(state: &mut AppState, editing: bool) {
    use crate::views::shell::preferences::{SettingsTab, open, switch_tab};
    files(state);
    open(state, true);
    switch_tab(state, SettingsTab::Actions);
    crate::views::shell::custom_actions::scene(state, editing);
}

fn context_menu_actions(state: &mut AppState) {
    files(state);
    crate::views::shell::custom_actions::scene(state, false);
    let file = fixture("files").join("notes.txt");
    let files = state.files_pane_mut();
    files.files_mut().selection.select_only(&file);
    crate::views::shell::menu_search::scene(state, &[], "");
}

fn preferences_shortcuts(state: &mut AppState) {
    preferences_shortcuts_with(state, Appearance::Dark);
}

fn preferences_shortcuts_light(state: &mut AppState) {
    preferences_shortcuts_with(state, Appearance::Light);
}

/// Two folders open in place, one inside the other.
fn files_tree(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    let projects = fixture("files").join("projects");
    let website = projects.join("website");
    let _ = std::fs::create_dir_all(&website);
    let _ = std::fs::write(website.join("index.html"), b"<p>");
    let contents = [
        (
            projects.clone(),
            vec![
                entry(0, website.clone(), EntryKind::Dir, None),
                entry(1, projects.join("readme.md"), EntryKind::File, Some(11)),
            ],
        ),
        (
            website.clone(),
            vec![entry(
                0,
                website.join("index.html"),
                EntryKind::File,
                Some(3),
            )],
        ),
    ];
    let files = state.files_pane_mut();
    for (folder, entries) in contents {
        files.open_in_place(&folder);
        for (path, open) in files.open_folders() {
            if *path == folder {
                open.entries.clone_from(&entries);
            }
        }
    }
    files.refresh_tree();
}

fn files_light(state: &mut AppState) {
    files_with(state, Appearance::Light);
}

fn toolbar_custom_with(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    state.config = Some(cajonera_core::config::ConfigFile::from_source(
        fixture("files").join("config.toml"),
        r#"
[toolbar]
items = [
  "command_bar.new", "separator",
  "ops.copy", "ops.copy_path", "ops.paste", "ops.duplicate", "ops.rename", "separator",
  "ops.open_terminal", "view.show_hidden", "nav.reload", "future.action", "separator",
  "ops.trash", "command_bar.sort",
]
labels = ["command_bar.new", "ops.copy_path", "ops.open_terminal"]
"#,
    ));
}

fn toolbar_custom(state: &mut AppState) {
    toolbar_custom_with(state, Appearance::Dark);
}

fn toolbar_custom_light(state: &mut AppState) {
    toolbar_custom_with(state, Appearance::Light);
}

fn filter(state: &mut AppState, appearance: Appearance) {
    use crate::views::files::filter::FilterAction;
    files_with(state, appearance);
    let paths: Vec<PathBuf> = state
        .files_pane()
        .map(|files| files.entries().iter().map(|e| e.path()).collect())
        .unwrap_or_default();
    state.tags.library = cajonera_core::tags::TagLibrary::with_defaults();
    for (path, tag) in paths.iter().zip(["green", "red", "blue", "red", "blue"]) {
        state.tags.library.set_tag(path, tag, true);
    }
    for action in [
        FilterAction::ToggleTag("red".into()),
        FilterAction::ToggleTag("blue".into()),
        FilterAction::ToggleExtension("png".into()),
        FilterAction::ToggleExtension("txt".into()),
    ] {
        state.change_filter(action);
    }
}

fn filter_menu(state: &mut AppState, appearance: Appearance, tags: bool) {
    filter(state, appearance);
    let submenu = if tags {
        "nav.sidebar.tags"
    } else {
        "view.sort.type"
    };
    crate::views::shell::filter_menu_preview(state, (487.0, 131.0), submenu);
}

fn tag_panel(state: &mut AppState, appearance: Appearance, query: &str) {
    files_with(state, appearance);
    let selected: Vec<PathBuf> = state
        .files_pane()
        .into_iter()
        .flat_map(|files| files.entries())
        .filter(|entry| ["notes.txt", "photo.png"].contains(&&*entry.display_name()))
        .map(|entry| entry.path())
        .collect();
    let mut library = cajonera_core::tags::TagLibrary::with_defaults();
    library.add_tag("Work", library.next_color());
    for path in &selected {
        library.set_tag(path, "green", true);
    }
    library.set_tag(&selected[0], "work", true);
    state.tags.library = library;
    crate::views::shell::tag_panel::scene(state, selected, query);
}

fn tag_names(state: &mut AppState, view: crate::views::toolbar::ViewMode) {
    files_with(state, Appearance::Dark);
    state.config = Some(cajonera_core::config::ConfigFile::from_source(
        fixture("files").join("config.toml"),
        "[appearance]\ntag_names = true\n",
    ));
    state.set_view_mode(view);
    crate::folder_views::pick_icon_size(state, 96);
    let mut library = cajonera_core::tags::TagLibrary::with_defaults();
    for name in ["Work", "Waiting for an answer", "Invoices"] {
        library.add_tag(name, library.next_color());
    }
    let root = fixture("files");
    for (file, tags) in [
        ("projects", &["work"][..]),
        ("notes.txt", &["waiting-for-an-answer", "green"]),
        ("photo.png", &["invoices", "work", "red", "blue", "purple"]),
    ] {
        for tag in tags {
            library.set_tag(&root.join(file), tag, true);
        }
    }
    state.tags.library = library;
}

fn toolbar_editor(state: &mut AppState) {
    toolbar_custom(state);
    state.shell.overlays.toolbar_editor = Some(Default::default());
}

fn toolbar_editor_light(state: &mut AppState) {
    toolbar_custom_light(state);
    state.shell.overlays.toolbar_editor = Some(Default::default());
}

fn multipane_setup(
    state: &mut AppState,
    appearance: Appearance,
    preset: cajonera_core::session::LayoutPreset,
    popover_open: bool,
) {
    use cajonera_core::SplitAxis;
    use cajonera_core::config::{ConfigFile, SavedLayout, SavedLayoutNode};

    let root = fixture("multipane");
    let folders = [
        (
            "src",
            &[("main.rs", 2400u64), ("app.rs", 4120), ("state.rs", 9800)][..],
        ),
        (
            "docs",
            &[
                ("architecture.md", 6200),
                ("design.md", 5400),
                ("shortcuts.md", 1900),
            ][..],
        ),
        ("assets", &[("icon.png", 18432), ("logo.svg", 3100)][..]),
        (
            "releases",
            &[("cajonera-0.2.0.tar.gz", 8_420_000), ("SHA256SUMS", 256)][..],
        ),
    ];
    let mut dirs = Vec::new();
    for (name, items) in folders {
        let dir = root.join(name);
        let _ = std::fs::create_dir_all(&dir);
        let mut entries = Vec::new();
        for (i, (file, size)) in items.iter().enumerate() {
            let p = dir.join(file);
            let _ = std::fs::write(&p, b"sample");
            entries.push(entry(i as u32, p, EntryKind::File, Some(*size)));
        }
        dirs.push((dir, entries));
    }

    reset(state, &dirs[0].0, appearance);
    state.home = Some(root.clone());
    let mut cfg = ConfigFile::from_source(root.join("config.toml"), "");
    cfg.config_mut().layouts = vec![
        SavedLayout {
            name: "Dev Workspace".into(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.5,
                first: Box::new(SavedLayoutNode::Leaf {
                    path: dirs[0].0.clone(),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Vertical,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[1].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[2].0.clone(),
                    }),
                }),
            },
        },
        SavedLayout {
            name: "Release Grid".into(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                first: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[0].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[1].0.clone(),
                    }),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[2].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[3].0.clone(),
                    }),
                }),
            },
        },
    ];
    state.config = Some(cfg);
    state
        .workspace
        .apply_preset_active(preset, &root, ViewMode::Details);

    let leaves = state.visible_panes();
    for (idx, pane_id) in leaves.iter().enumerate() {
        let (ref dir, ref entries) = dirs[idx % dirs.len()];
        if let Some(pane) = state.pane_mut(*pane_id) {
            pane.nav.current = dir.into();
            pane.dir.state = ListingState::Complete;
        }
        let mut files = FilesPane::new(appearance);
        files.change_directory(dir.clone(), entries.clone());
        files.set_focused(idx == 0);
        state.files.insert(*pane_id, files);
        state.refresh_pane_content(*pane_id);
    }
    state.workspace.focus_pane_index(0);
    state.shell.overlays.layouts_open = popover_open;
    state.sync_shell();
}

fn multipane_quad(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Dark,
        cajonera_core::session::LayoutPreset::QuadGrid,
        false,
    );
}

fn multipane_popover(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Dark,
        cajonera_core::session::LayoutPreset::ThreePanes,
        true,
    );
}

fn multipane_light(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Light,
        cajonera_core::session::LayoutPreset::ThreePanes,
        true,
    );
}

fn kind_grouped(state: &mut AppState) {
    kind_scene(state, Appearance::Dark, None);
}

fn kind_drill(state: &mut AppState) {
    kind_scene(
        state,
        Appearance::Dark,
        Some(crate::views::files::FileKind::Images),
    );
}

fn kind_grouped_light(state: &mut AppState) {
    kind_scene(state, Appearance::Light, None);
}

fn kind_scene(
    state: &mut AppState,
    appearance: Appearance,
    drill: Option<crate::views::files::FileKind>,
) {
    let root = fixture("kind-grouped");
    let mut entries = Vec::new();
    let mut id = 0u32;

    for folder in ["Projects", "Downloads", "Wallpapers"] {
        let p = root.join(folder);
        let _ = std::fs::create_dir_all(&p);
        entries.push(entry(id, p, EntryKind::Dir, None));
        id += 1;
    }

    for (name, size) in [
        ("sunset.png", 4200u64),
        ("portrait.jpg", 3100),
        ("diagram.svg", 1400),
        ("banner.webp", 2800),
        ("demo.mp4", 9800),
        ("clip.webm", 6400),
        ("track.flac", 5200),
        ("podcast.mp3", 4100),
        ("voice.opus", 1900),
        ("report.pdf", 3500),
        ("notes.md", 800),
        ("budget.xlsx", 2200),
        ("backup.tar.gz", 7600),
        ("release.zip", 5100),
        ("main.rs", 1600),
        ("app.tsx", 1200),
        ("Cargo.toml", 600),
        ("firmware.bin", 8192),
    ] {
        let p = root.join(name);
        let _ = std::fs::write(&p, b"fixture");
        entries.push(entry(id, p, EntryKind::File, Some(size)));
        id += 1;
    }

    reset(state, &root, appearance);
    mount(state, entries, ListingState::Complete, None);
    state.set_view_mode(crate::views::toolbar::ViewMode::Icons);
    state.toggle_group_by_kind();
    if let Some(kind) = drill {
        state.enter_kind(kind);
    }
}

fn columns_file(state: &mut AppState) {
    columns_with(state, Appearance::Dark, "Proposal.md");
}

fn columns_folder(state: &mut AppState) {
    columns_with(state, Appearance::Dark, "Invoices");
}

fn columns_light(state: &mut AppState) {
    columns_with(state, Appearance::Light, "Proposal.md");
}

/// The Columns view three folders deep. The folders beside the current one are read from
/// disk by the view's own worker.
fn columns_with(state: &mut AppState, appearance: Appearance, selected: &str) {
    let root = fixture("columns");
    let year = root.join("Clients").join("2025");
    for dir in [
        root.join("Archive"),
        root.join("Pictures"),
        root.join("Clients").join("2024"),
        year.join("Contracts"),
        year.join("Invoices"),
    ] {
        let _ = std::fs::create_dir_all(dir);
    }
    for (path, text) in [
        (root.join("Read me.txt"), "Demo files"),
        (year.join("Invoices").join("January.pdf"), "demo"),
        (year.join("Invoices").join("February.pdf"), "demo"),
        (year.join("Budget.xlsx"), "demo"),
        (
            year.join("Proposal.md"),
            "# Proposal\n\nThree columns: where you come from,\nwhere you are and what you picked.\n",
        ),
    ] {
        let _ = std::fs::write(path, text);
    }
    reset(state, &year, appearance);
    state.home = Some(root);
    let entries = [
        ("Contracts", EntryKind::Dir, None),
        ("Invoices", EntryKind::Dir, None),
        ("Budget.xlsx", EntryKind::File, Some(18_432)),
        ("Proposal.md", EntryKind::File, Some(83)),
    ];
    let entries = (0u32..)
        .zip(entries)
        .map(|(id, (name, kind, size))| entry(id, year.join(name), kind, size))
        .collect();
    mount(state, entries, ListingState::Complete, None);
    state.set_view_mode(crate::views::toolbar::ViewMode::Columns);
    state
        .files_pane_mut()
        .files_mut()
        .selection
        .select_only(&year.join(selected));
}

fn file_types(state: &mut AppState) {
    file_types_with(state, Appearance::Dark);
}

fn file_types_light(state: &mut AppState) {
    file_types_with(state, Appearance::Light);
}

/// Every bundled file-type icon next to a folder, in Icons view.
fn file_types_with(state: &mut AppState, appearance: Appearance) {
    let root = fixture("file-types");
    let mut entries = vec![entry(0, root.join("Work"), EntryKind::Dir, None)];
    for (id, name) in (1u32..).zip([
        "Letter.docx",
        "Budget.xlsx",
        "Proposal.pptx",
        "Notes.txt",
        "main.rs",
        "Delivery.zip",
        "Reading.ttf",
        "Editor.exe",
        "Contract.pdf",
        "Tide.mp3",
        "Trip.mp4",
        "Lighthouse.epub",
        "Beach.heic",
        "Data.xyz",
        "LICENSE",
    ]) {
        entries.push(entry(id, root.join(name), EntryKind::File, Some(2048)));
    }
    reset(state, &root, appearance);
    mount(state, entries, ListingState::Complete, None);
    state.set_view_mode(crate::views::toolbar::ViewMode::Icons);
}

fn search_categorized(state: &mut AppState) {
    search_categorized_with(state, Appearance::Dark);
}

fn search_categorized_light(state: &mut AppState) {
    search_categorized_with(state, Appearance::Light);
}

fn search_categorized_with(state: &mut AppState, appearance: Appearance) {
    use crate::state::SearchUi;
    use cajonera_core::{Generation, SearchHit, SearchId, SearchOutcome};

    files_with(state, appearance);
    let root = state
        .active_folder()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| fixture("files"));
    state.recursive_search = true;
    if let Some(bar) = state.shell.active_toolbar_mut() {
        bar.search.query = rune::TextEdit::new("project".to_owned());
    }

    let make_hit = |rel: &str, kind: EntryKind, score: u32| {
        let path = root.join(rel);
        let name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        SearchHit {
            metadata: None,
            hidden: false,
            path,
            name,
            kind,
            score,
        }
    };

    let hits = vec![
        make_hit("project-alpha", EntryKind::Dir, 95),
        make_hit("Clients/project-assets", EntryKind::Dir, 80),
        make_hit("Media/project-hero.png", EntryKind::File, 92),
        make_hit("Media/project-mockup.webp", EntryKind::File, 84),
        make_hit("Docs/project-plan.pdf", EntryKind::File, 90),
        make_hit("Docs/project-notes.md", EntryKind::File, 85),
        make_hit("project-spec.docx", EntryKind::File, 78),
        make_hit("Exports/project-demo.mp4", EntryKind::File, 88),
        make_hit("Audio/project-theme.flac", EntryKind::File, 76),
        make_hit("Backups/project-2026.tar.zst", EntryKind::File, 82),
        make_hit("Build/project.bin", EntryKind::File, 60),
    ];

    let mut search = SearchUi::new(SearchId(1), Generation(1), "project".into(), root.clone());
    search.has_nested_hits = true;
    search.hits = hits;
    search.rebuild_rows(|_| None);
    // Highlight the first Image hit so the keyboard cursor state is visible.
    let hero_path = root.join("Media/project-hero.png");
    let mockup_path = root.join("Media/project-mockup.webp");
    search.cursor_path = Some(hero_path.clone());
    search.done = true;
    search.outcome = Some(SearchOutcome::Completed {
        errors: 0,
        capped: false,
    });
    // Seed decoded thumbnails for the image hits so headless snapshots show real previews.
    if let Some(pane) = state.active_pane_id()
        && let Some(files) = state.files.get_mut(&pane)
    {
        let thumb_bytes = include_bytes!("../../../assets/icons/png/cajonera-64.png");
        for (i, path) in [hero_path, mockup_path].into_iter().enumerate() {
            let generation = Generation(900 + i as u64);
            files
                .files_mut()
                .note_thumb_request(generation, path.clone());
            files.files_mut().accept_thumb_png(
                generation,
                &path,
                cajonera_core::ThumbKey(900 + i as u64),
                thumb_bytes,
            );
        }
    }
    state.shell.status.search_results = Some(search.hits.len() as u64);
    state.search = Some(search);
}

fn undo_with(state: &mut AppState, appearance: Appearance) {
    use cajonera_core::{OpId, OpKind, UndoHistory, UndoStepId, UndoStepView};

    files_with(state, appearance);
    let step = |id, kind, items, path: &str, target: Option<&str>, replaced| UndoStepView {
        id: UndoStepId(id),
        op: OpId(id),
        kind,
        items,
        path: PathBuf::from(path),
        target: target.map(PathBuf::from),
        replaced,
    };
    let demo = "/home/demo/Documents";
    let invoice = format!("{demo}/invoice.pdf");
    let filed = format!("{demo}/Clients/invoice.pdf");
    state.undo.history = UndoHistory {
        undo: vec![
            step(4, OpKind::Move, 1, &invoice, Some(&filed), 1),
            step(
                3,
                OpKind::Trash,
                12,
                "/home/demo/Downloads/setup.exe",
                None,
                0,
            ),
            step(2, OpKind::CreateDir, 1, &format!("{demo}/Clients"), None, 0),
            step(
                1,
                OpKind::Duplicate,
                1,
                &format!("{demo}/notes (copy).txt"),
                None,
                0,
            ),
        ],
        redo: vec![step(
            5,
            OpKind::Rename,
            1,
            &format!("{demo}/draft.txt"),
            Some(&format!("{demo}/final.txt")),
            0,
        )],
    };
    state.undo.open = true;
    state.push_toast(
        ToastLevel::Success,
        crate::i18n::t_args(
            "ops.progress.done",
            &[("completed", "1".into()), ("failed", "0".into())],
        ),
    );
    if let Some(toast) = state.shell.overlays.toasts.last_mut() {
        toast.offer_undo(UndoStepId(4));
    }
}

fn toasts_with(state: &mut AppState, appearance: Appearance) {
    use crate::i18n::{t, t_args};

    files_with(state, appearance);
    let path = [("path", "/home/demo/.local/state/cajonera/journal".into())];
    state.push_toast(ToastLevel::Warning, t_args("session.interrupted", &path));
    state.push_toast(ToastLevel::Error, t("settings.unavailable"));
    state.push_toast(ToastLevel::Success, t("settings.saved"));
    if let Some(toast) = state.shell.overlays.toasts.last_mut() {
        toast.offer_undo(cajonera_core::UndoStepId(4));
    }
}

fn transfer(state: &mut AppState, appearance: Appearance, deleting: bool) {
    use cajonera_core::{OpId, OpKind, OpPhase, OpProgress, Pace, UiEvent};
    use std::time::Duration;

    const MIB: u64 = 1024 * 1024;
    files_with(state, appearance);
    state.ops.insert(
        1,
        if deleting {
            OpKind::Delete
        } else {
            OpKind::Copy
        },
    );
    crate::poll::apply_event(
        state,
        UiEvent::OpProgress(OpProgress {
            id: OpId(1),
            phase: OpPhase::Running,
            files_done: if deleting { 28000 } else { 212 },
            files_total: Some(if deleting { 70000 } else { 640 }),
            bytes_done: 9_800 * MIB,
            bytes_total: Some(24_500 * MIB),
            current: PathBuf::from("/home/demo/Videos/holidays.mp4"),
            errors: 0,
            pace: Pace {
                bytes_per_second: (!deleting).then_some(118 * MIB),
                files_per_second: deleting.then_some(350),
                remaining: Some(Duration::from_secs(120)),
            },
        }),
    );
    state.shell.overlays.task_center = true;
}

fn op_waiting(state: &mut AppState) {
    files_with(state, Appearance::Dark);
    let device = if std::env::var("CAJONERA_LANG").as_deref() == Ok("es") {
        "Disco USB"
    } else {
        "USB Drive"
    };
    let view = crate::views::status::OpProgressView {
        id: 1,
        operation: crate::i18n::t("ops.copy"),
        done: 3,
        total: Some(8),
        percent: Some(37),
        current: Some("IMG_0412.jpg".into()),
        cancellable: true,
        waiting: Some(crate::views::status::OpWaitingView {
            device: device.into(),
            root: PathBuf::from("/media/usb"),
            another: false,
        }),
        ..Default::default()
    };
    state.ops.insert(1, cajonera_core::OpKind::Copy);
    state.waiting_ops.insert(1, view.clone());
    state.shell.status.operation = Some(view);
    state.shell.status.tasks = 1;
    state.shell.status.waiting_tasks = 1;
    state.shell.overlays.task_center = true;
}

/// The pane shows a folder of the disk that the copy waits for.
fn op_waiting_pane(state: &mut AppState) {
    op_waiting(state);
    state.shell.overlays.task_center = false;
    let Some(pane) = state.active_pane_id() else {
        return;
    };
    let root = fixture("files");
    if let Some(waiting) = state
        .waiting_ops
        .get_mut(&1)
        .and_then(|op| op.waiting.as_mut())
    {
        waiting.root = root;
    }
    if let Some(pane) = state.pane_mut(pane) {
        pane.dir.state = ListingState::Failed;
    }
    state.refresh_pane_content(pane);
}

fn op_resumed(state: &mut AppState) {
    files_with(state, Appearance::Dark);
    let view = crate::views::status::OpProgressView {
        id: 1,
        operation: crate::i18n::t("ops.copy"),
        done: 6,
        total: Some(8),
        percent: Some(75),
        current: Some("IMG_0415.jpg".into()),
        cancellable: true,
        waiting: None,
        ..Default::default()
    };
    state.ops.insert(1, cajonera_core::OpKind::Copy);
    state.shell.status.operation = Some(view);
    state.shell.status.tasks = 1;
    state.shell.status.waiting_tasks = 0;
    state.shell.overlays.task_center = true;
}

fn batch_rename(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    let root = fixture_root().join("cajonera-scene-files");
    let names = ["notes.txt", "photo.png", "archive.zip"];
    let selected = names.map(|name| root.join(name));
    let selection = &mut state.files_pane_mut().files_mut().selection;
    selection.set_paths(selected, false);
    let mut dialog = crate::views::shell::batch_rename::dialog(state).expect("a selection");
    dialog.template = rune::TextEdit::new("{name}.{ext}");
    dialog.find = rune::TextEdit::new("notes.txt");
    dialog.replace = rune::TextEdit::new("README.md");
    dialog.include_extension = true;
    state.shell.overlays.batch_rename = Some(dialog);
}

fn context_menu(state: &mut AppState, appearance: Appearance, query: &str) {
    files_with(state, appearance);
    let file = fixture("files").join("notes.txt");
    let files = state.files_pane_mut();
    files.files_mut().selection.select_only(&file);
    crate::views::shell::menu_search::scene(state, &["copy-path", "rename"], query);
}

/// Two panes on made-up folders, on the disk or on a mapped drive, with a file selected.
fn copy_path_as(state: &mut AppState, appearance: Appearance, network: bool) {
    let root = PathBuf::from(match (cfg!(windows), network) {
        (true, false) => r"C:\Demo",
        (true, true) => r"N:\",
        (false, _) => "/srv/demo",
    });
    let folder = root.join("Projects");
    reset(state, &folder, appearance);
    // The address bar shows the path of both panes.
    state.home = None;
    state.volumes = cajonera_core::mounts::network::windows_locations(
        Vec::new(),
        vec![(Some("N:".to_owned()), r"\\nas\Shared".to_owned())],
    );
    let mut disk = state.volumes[0].clone();
    disk.mount_point = PathBuf::from(r"C:\");
    (disk.fs_type, disk.source) = (None, None);
    state.volumes.push(disk);
    let list = |folder: &Path, names: &[&str]| {
        names
            .iter()
            .zip(0..)
            .map(|(name, id)| {
                let (kind, size) = if name.contains('.') {
                    (EntryKind::File, Some(4_096))
                } else {
                    (EntryKind::Dir, None)
                };
                entry(id, folder.join(name), kind, size)
            })
            .collect::<Vec<_>>()
    };
    let files = list(&folder, &["website", "logo.svg", "Ana's budget 100%.xlsx"]);
    mount(state, files, ListingState::Complete, None);
    let first = state.active_pane_id();
    let photos = root.join("Photos");
    let _ = state.workspace.split_active(
        cajonera_core::SplitAxis::Vertical,
        0.5,
        &photos,
        ViewMode::Details,
    );
    let pictures = list(&photos, &["Summer", "beach.jpg"]);
    mount(state, pictures, ListingState::Complete, None);
    if let Some(first) = first {
        state.workspace.focus_pane_id(first);
    }
    state.sync_shell();
    let file = folder.join("Ana's budget 100%.xlsx");
    let files = state.files_pane_mut();
    files.files_mut().selection.select_only(&file);
}

/// The root of an archive. Nothing is read: the entries are made up.
fn archive(state: &mut AppState, appearance: Appearance) {
    use cajonera_core::nav::Location;

    files_with(state, appearance);
    let archive = fixture("files").join("project-assets.tar.zst");
    let entries = [
        ("fonts", None),
        ("screenshots", None),
        ("changelog.md", Some(2_310)),
        ("logo.svg", Some(5_480)),
        ("mockup.png", Some(1_840_000)),
        ("palette.json", Some(912)),
    ]
    .into_iter()
    .zip(0..)
    .map(|((name, size), id)| {
        let kind = if size.is_some() {
            EntryKind::File
        } else {
            EntryKind::Dir
        };
        entry(id, archive.join(name), kind, size)
    })
    .collect();
    let generation = state.generations.next();
    state
        .workspace
        .navigate_active_pane(Location::in_archive(&archive, ""), generation);
    mount(state, entries, ListingState::Complete, None);
}

fn archive_menu(state: &mut AppState) {
    archive(state, Appearance::Dark);
    let file = fixture("files")
        .join("project-assets.tar.zst")
        .join("changelog.md");
    let files = state.files_pane_mut();
    files.files_mut().selection.select_only(&file);
    crate::views::shell::menu_search::scene(state, &[], "");
}

fn archive_compress(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    let root = fixture("files");
    state.shell.overlays.compress_dialog = Some(crate::views::shell::archive::CompressDialog {
        sources: vec![root.join("projects")],
        folder: root,
        name: rune::TextEdit::new("projects"),
        format: cajonera_core::archive::CompressFormat::TarZst,
        level: cajonera_core::archive::CompressionLevel::Normal,
        error: None,
    });
}

fn folder_picker(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    state.windows.picker = Some(crate::views::shell::folder_picker::FolderPicker {
        owner: 0,
        settings: None,
        wanted: crate::views::shell::folder_picker::Wanted::Folder,
        title: crate::i18n::t_args(
            "archive.extract.title",
            &[("name", "project-assets.zip".to_owned())],
        ),
        button: crate::i18n::t("ops.extract"),
        accept: None,
    });
}

fn image_picker(state: &mut AppState) {
    use crate::views::shell::folder_picker::Wanted;

    folder_picker(state, Appearance::Dark);
    if let Some(picker) = &mut state.windows.picker {
        picker.wanted = Wanted::IMAGE;
        picker.title = crate::i18n::t("settings.colors.background_image");
        picker.button = crate::i18n::t("picker.action.choose");
    }
    let offered = state.windows.offered();
    state.files_pane_mut().offer_only(offered);
    state.change_filter(crate::views::files::filter::FilterAction::Clear);
}

fn toasts(state: &mut AppState) {
    toasts_with(state, Appearance::Dark);
}

fn toasts_light(state: &mut AppState) {
    toasts_with(state, Appearance::Light);
}

fn in_use(state: &mut AppState, appearance: Appearance) {
    use crate::views::shell::{OpErrorSummary, in_use};
    use cajonera_core::in_use::{Holder, HolderKind, InUse, Unknown};

    files_with(state, appearance);
    let holder = |name: &str, kind| Holder {
        name: name.to_owned(),
        kind,
    };
    let by = |path: &str, holders| InUse::By {
        path: path.into(),
        holders,
    };
    let failed = [
        (
            "/home/demo/Reports/budget.xlsx",
            by(
                "/home/demo/Reports/budget.xlsx",
                vec![holder("LibreOffice Calc", HolderKind::App)],
            ),
        ),
        (
            "/home/demo/Photos",
            by(
                "/home/demo/Photos/2026/lake.tif",
                vec![
                    holder("GIMP", HolderKind::App),
                    holder("backup", HolderKind::Service),
                ],
            ),
        ),
        ("/mnt/office/plan.odt", InUse::Unknown(Unknown::Network)),
    ];
    let errors = failed
        .into_iter()
        .map(|(path, answer)| in_use::sample(path.into(), answer))
        .collect();
    state.shell.overlays.op_error_summary = Some(OpErrorSummary {
        operation: crate::i18n::t("ops.cut"),
        completed: 12,
        errors,
        retry_requests: vec![cajonera_core::FsOpRequest {
            sources: Vec::new(),
            destination: cajonera_core::Destination::IntoDir(PathBuf::new()),
            kind: cajonera_core::OpKind::Move,
            options: Default::default(),
        }],
        admin_plan: None,
        lookup: None,
    });
}

/// A document that is already in the destination, older than the one that arrives.
fn sample_conflict(name: &str, kind: EntryKind) -> cajonera_core::OpConflict {
    let day = |days: u64| {
        std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_secs(1_790_000_000 + days * 86_400)
    };
    cajonera_core::OpConflict {
        id: cajonera_core::OpId(1),
        source: PathBuf::from("/home/demo/Documents").join(name),
        destination: PathBuf::from("/mnt/backup/Documents").join(name),
        kind,
        metadata: cajonera_core::ConflictMetadata {
            source_kind: Some(kind),
            source_size: Some(48_200),
            source_modified: Some(day(9)),
            destination_kind: Some(kind),
            destination_size: Some(41_700),
            destination_modified: Some(day(2)),
        },
    }
}

fn conflict(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    let conflict = sample_conflict("Clients", EntryKind::Dir);
    state.conflict = Some(crate::state::ConflictUi {
        id: conflict.id,
        source: conflict.source,
        destination: conflict.destination,
        source_kind: conflict.metadata.source_kind,
        destination_kind: conflict.metadata.destination_kind,
        metadata: conflict.metadata,
        multiple: true,
        from_batch: false,
    });
}

fn conflict_batch(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    state.conflict_batch = Some(crate::state::ConflictBatchUi {
        id: cajonera_core::OpId(1),
        conflicts: vec![
            sample_conflict("Clients", EntryKind::Dir),
            sample_conflict("budget.xlsx", EntryKind::File),
            sample_conflict("report.pdf", EntryKind::File),
        ],
        truncated: false,
    });
}

/// The question of a window that closes while a copy waits for its disk.
fn close_running(state: &mut AppState) {
    op_waiting(state);
    state.shell.overlays.task_center = false;
    crate::windows::request_close(state, &mut rune::Tx::default());
}

/// The task panel with a copy that waits and one an earlier run left halfway.
fn tasks(state: &mut AppState, confirm: bool) {
    op_waiting(state);
    // Its own folder per scene, so two of them rendered at once do not delete it.
    let leftover = fixture(if confirm {
        "leftovers-confirm"
    } else {
        "leftovers"
    })
    .join(".cajonera-7-demo.tmp");
    let _ = std::fs::write(&leftover, b"partial");
    state.install_journal_recovery(cajonera_core::fsops::JournalRecovery {
        ops: vec![cajonera_core::fsops::RecoveredOp {
            id: cajonera_core::OpId(7),
            finished: false,
            kind: "Copy".into(),
            sources: Vec::new(),
            destination: None,
            files_total: None,
            bytes_total: None,
            started_at_unix_ms: 0,
            leftover_temps: vec![leftover],
            pending_renames: Vec::new(),
        }],
        max_op_id: 7,
    });
    if confirm {
        state.request_journal_cleanup();
    }
}

fn trash_empty(state: &mut AppState) {
    files(state);
    crate::views::shell::trash::sample_confirm(state);
}

fn network_connect(state: &mut AppState) {
    files(state);
    crate::views::shell::network_connect::open(state, &mut rune::Tx::default());
}

fn network_connect_sftp(state: &mut AppState) {
    network_connect(state);
    crate::views::shell::network_connect::sample_unknown_host(state);
}

fn properties(state: &mut AppState) {
    files(state);
    let target = std::env::temp_dir().join("cajonera-scene-files/README.md");
    crate::views::shell::properties::open_properties(state, vec![target]);
}

fn properties_folder_appearance(state: &mut AppState) {
    files(state);
    let target = std::env::temp_dir().join("cajonera-scene-files/projects");
    let _ = std::fs::create_dir_all(&target);
    crate::views::shell::properties::open_folder_appearance(state, target);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while state.properties_job.is_some() && std::time::Instant::now() < deadline {
        crate::views::shell::properties::poll(state);
        std::thread::yield_now();
    }
}

fn folder_customize_menu(state: &mut AppState) {
    files(state);
    let view = state.files_pane_mut();
    view.set_mode(cajonera_core::ViewMode::List);
    let folder = view
        .entries()
        .iter()
        .find(|entry| entry.kind.is_dir())
        .map(|entry| entry.path());
    if let Some(target) = folder {
        view.files_mut().selection.select_only(&target);
    }
    let menu = crate::views::shell::keys::context_menu_model(state);
    state
        .shell
        .overlays
        .open_menu(menu, Some((420.0, 96.0)), None);
}

fn undo_history(state: &mut AppState) {
    undo_with(state, Appearance::Dark);
}

fn undo_history_light(state: &mut AppState) {
    undo_with(state, Appearance::Light);
}

fn clean_with(state: &mut AppState, appearance: Appearance, confirm: bool) {
    use cajonera_core::clean::{CleanCategory, CleanItem, CleanPolicy, CleanTargetKind};

    files_with(state, appearance);
    state.clean.open = true;
    state.clean.scanning = false;
    state.clean.items = vec![
        CleanItem {
            id: "cargo-registry-cache".into(),
            category: CleanCategory::DeveloperCaches,
            kind: CleanTargetKind::CargoRegistryCache,
            path: PathBuf::from("/home/demo/.cargo/registry/cache"),
            bytes: 612 * 1024 * 1024,
            item_count: 1_284,
            policy: CleanPolicy::MoveToTrash,
            partial: false,
        },
        CleanItem {
            id: "firefox-cache".into(),
            category: CleanCategory::AppCaches,
            kind: CleanTargetKind::FirefoxCache,
            path: PathBuf::from("/home/demo/.cache/mozilla/firefox"),
            bytes: 284 * 1024 * 1024,
            item_count: 3_410,
            policy: CleanPolicy::MoveToTrash,
            partial: false,
        },
        CleanItem {
            id: "cajonera-thumbnails".into(),
            category: CleanCategory::Thumbnails,
            kind: CleanTargetKind::CajoneraThumbnails,
            path: PathBuf::from("/home/demo/.cache/cajonera/thumbnails"),
            bytes: 96 * 1024 * 1024,
            item_count: 642,
            policy: CleanPolicy::MoveToTrash,
            partial: false,
        },
        CleanItem {
            id: "trash".into(),
            category: CleanCategory::Trash,
            kind: CleanTargetKind::Trash,
            path: PathBuf::from("/home/demo/.local/share/Trash/files"),
            bytes: 418 * 1024 * 1024,
            item_count: 19,
            policy: CleanPolicy::EmptyTrash,
            partial: false,
        },
    ];
    state.clean.selected.clear();
    state.clean.selected.insert("cargo-registry-cache".into());
    state.clean.selected.insert("firefox-cache".into());
    state.clean.selected.insert("cajonera-thumbnails".into());
    if confirm {
        state.clean.selected.insert("trash".into());
        state.clean.confirm_open = true;
    }
}

fn clean(state: &mut AppState) {
    clean_with(state, Appearance::Dark, false);
}

fn clean_light(state: &mut AppState) {
    clean_with(state, Appearance::Light, false);
}

fn clean_confirm(state: &mut AppState) {
    clean_with(state, Appearance::Dark, true);
}

fn clean_heavy(state: &mut AppState) {
    use crate::views::shell::clean::CleanTab;
    use cajonera_core::clean::{HeavyItem, HeavyItemKind};

    files_with(state, Appearance::Dark);
    state.clean.open = true;
    state.clean.tab = CleanTab::Heavy;
    state.clean.heavy_scanned = true;
    state.clean.heavy_scanning = false;
    state.clean.heavy_items = vec![
        HeavyItem {
            id: "heavy:rust-target".into(),
            kind: HeavyItemKind::RustTarget,
            name: "old-engine/target".into(),
            path: PathBuf::from("/home/demo/Projects/old-engine/target"),
            bytes: 4_850_000_000,
            item_count: 6_412,
            age_days: 74,
        },
        HeavyItem {
            id: "heavy:iso".into(),
            kind: HeavyItemKind::LargeDownload,
            name: "archlinux-2026.10.01-x86_64.iso".into(),
            path: PathBuf::from("/home/demo/Downloads/archlinux-2026.10.01-x86_64.iso"),
            bytes: 1_240_000_000,
            item_count: 1,
            age_days: 52,
        },
        HeavyItem {
            id: "heavy:node-modules".into(),
            kind: HeavyItemKind::NodeModules,
            name: "landing-v1/node_modules".into(),
            path: PathBuf::from("/home/demo/Projects/landing-v1/node_modules"),
            bytes: 685_000_000,
            item_count: 18_920,
            age_days: 41,
        },
    ];
    state.clean.heavy_selected.clear();
}

fn clean_duplicates_with(state: &mut AppState, appearance: Appearance) {
    use cajonera_core::clean::{DuplicateCopy, DuplicateSet, DuplicateSummary, KeepRule};
    use std::time::{Duration, SystemTime};

    files_with(state, appearance);
    state.clean.open = true;
    state.clean.tab = crate::views::shell::clean::CleanTab::Duplicates;
    let root = PathBuf::from("/home/demo/Pictures");
    let set = |seed: u8, size: u64, copies: &[(&str, u64, u64)]| {
        let copies = copies
            .iter()
            .map(|&(path, day, other_names)| DuplicateCopy {
                path: PathBuf::from(format!("/home/demo/Pictures/{path}")),
                modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400)),
                other_names,
            })
            .collect();
        DuplicateSet::new(size, [seed; 32], copies)
    };
    let photo = set(
        1,
        24_800_000,
        &[
            ("2026/Lisbon/DSC_0412.jpg", 20_580, 0),
            (
                "Backup of the old laptop/Desktop/To sort some day/Lisbon trip originals/DSC_0412.jpg",
                20_611,
                0,
            ),
            ("Shared/DSC_0412 (1).jpg", 20_640, 0),
        ],
    );
    let video = set(
        2,
        18_300_000,
        &[
            ("2026/Lisbon/tram.mp4", 20_581, 1),
            ("Shared/tram.mp4", 20_640, 0),
        ],
    );
    let invoice = set(
        3,
        412_000,
        &[
            ("Scans/invoice-2026-03.pdf", 20_530, 0),
            ("Shared/invoice.pdf", 20_641, 0),
        ],
    );
    let duplicates = &mut state.clean.duplicates;
    let thumb = photo.id.clone();
    let chosen = photo.choose(&KeepRule::Oldest);
    duplicates.install(
        root,
        vec![photo, video, invoice],
        DuplicateSummary {
            files: 4_218,
            cloud_only: 36,
            unreadable: 1,
            ..DuplicateSummary::default()
        },
    );
    duplicates.install_choice(chosen);
    let mut rgba = Vec::with_capacity(96 * 64 * 4);
    for y in 0..64u8 {
        for x in 0..96u8 {
            rgba.extend_from_slice(&if y > 38 {
                [40, 96 + x / 2, 150, 255]
            } else {
                [240 - y * 2, 170, 110 + x / 2, 255]
            });
        }
    }
    duplicates.install_thumb(&thumb, rune::Pixels::from_rgba(96, 64, rgba));
}

fn clean_duplicates(state: &mut AppState) {
    clean_duplicates_with(state, Appearance::Dark);
}

fn clean_duplicates_light(state: &mut AppState) {
    clean_duplicates_with(state, Appearance::Light);
}

/// The tab before any search: the folder is proposed and nothing has been read.
fn clean_duplicates_start(state: &mut AppState) {
    files_with(state, Appearance::Dark);
    state.clean.open = true;
    state.clean.tab = crate::views::shell::clean::CleanTab::Duplicates;
    state.clean.duplicates.root = Some(PathBuf::from("/home/demo/Downloads"));
}

fn clean_disk_usage_with(state: &mut AppState, appearance: Appearance, sunburst: bool) {
    use crate::views::shell::clean::{CleanTab, disk_usage::DiskUsageChartMode};
    use cajonera_core::clean::DiskUsageTree;

    files_with(state, appearance);
    state.clean.open = true;
    state.clean.tab = CleanTab::DiskUsage;
    const MB: u64 = 1_000_000;
    let mut tree = DiskUsageTree::from_files(
        "/home/demo",
        [
            ("Videos/2026/Lisbon.mov", 21_400 * MB),
            ("Videos/2026/Concert.mkv", 9_800 * MB),
            ("Videos/Family/Birthday.mp4", 7_300 * MB),
            ("Videos/Family/Beach.mp4", 3_100 * MB),
            ("Virtual machines/windows-11.qcow2", 26_500 * MB),
            ("Virtual machines/fedora.qcow2", 8_900 * MB),
            ("Pictures/2026/raw.zip", 6_200 * MB),
            ("Pictures/2025/raw.zip", 5_700 * MB),
            ("Pictures/Wallpapers/set.zip", 1_600 * MB),
            ("Projects/cajonera/target.tar", 7_900 * MB),
            ("Projects/website/node_modules.tar", 2_400 * MB),
            ("Downloads/archlinux.iso", 4_300 * MB),
            (
                "Downloads/Backup of the old laptop, to sort some day.zip",
                3_800 * MB,
            ),
            ("Music/library.flac", 4_900 * MB),
            ("Documents/scans.pdf", 1_900 * MB),
            ("Games/save.dat", 640 * MB),
            ("notes.txt", 120 * MB),
            ("todo.md", 80 * MB),
        ],
    );
    tree.cloud_only_skipped = 36;
    tree.unreadable = 2;
    let ui = &mut state.clean.disk_usage;
    ui.root = Some(PathBuf::from("/home/demo"));
    ui.selected = tree.find_by_path(Path::new("/home/demo/Pictures"));
    ui.tree = Some(tree);
    if sunburst {
        ui.mode = DiskUsageChartMode::Sunburst;
    }
}

fn clean_disk_usage(state: &mut AppState) {
    clean_disk_usage_with(state, Appearance::Dark, false);
}

fn clean_disk_usage_light(state: &mut AppState) {
    clean_disk_usage_with(state, Appearance::Light, false);
}

fn clean_disk_usage_sunburst(state: &mut AppState) {
    clean_disk_usage_with(state, Appearance::Dark, true);
}

fn clean_disk_usage_sunburst_light(state: &mut AppState) {
    clean_disk_usage_with(state, Appearance::Light, true);
}

fn custom_sidebar_with(state: &mut AppState, appearance: Appearance, open_dialog: bool) {
    use crate::views::shell::{NameDialog, NameKind};
    use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};

    files_with(state, appearance);
    let root = state.home.clone().unwrap_or_default();
    let row = |name: &str| SidebarRowView {
        id: root.join(name).display().to_string(),
        label: name.to_owned(),
        glyph: SidebarGlyph::Folder,
        ..SidebarRowView::default()
    };
    let custom = vec![
        SidebarSectionView {
            id: "custom:favorites".into(),
            title: "Favorites".into(),
            icon: Some("star".into()),
            ..SidebarSectionView::default()
        },
        SidebarSectionView {
            id: "custom:s1".into(),
            title: "Work".into(),
            icon: Some("briefcase".into()),
            rows: vec![row("Clients"), row("Invoices")],
            ..SidebarSectionView::default()
        },
        SidebarSectionView {
            id: "custom:s2".into(),
            title: "Code".into(),
            icon: Some("code".into()),
            rows: vec![row("cajonera"), row("rune")],
            ..SidebarSectionView::default()
        },
        SidebarSectionView {
            id: "custom:s3".into(),
            title: "Media".into(),
            icon: Some("photo".into()),
            collapsed: true,
            rows: vec![row("Photos")],
            ..SidebarSectionView::default()
        },
    ];
    let sections = &mut state.shell.sidebar.sections;
    sections.retain(|sec| !sec.id.starts_with("custom:") && sec.id != "favorites");
    let insert_at = sections
        .iter()
        .position(|sec| sec.id == "devices")
        .unwrap_or(sections.len());
    let tail = sections.split_off(insert_at);
    sections.extend(custom);
    sections.extend(tail);

    if open_dialog {
        state.shell.overlays.name_dialog = Some(NameDialog {
            kind: NameKind::NewSidebarSection,
            text: rune::TextEdit::new("Projects"),
            icon: Some("star".into()),
            ..NameDialog::default()
        });
    }
}

/// Disks with sizes of different widths, one of them with an eject button.
fn sidebar_devices(state: &mut AppState) {
    use crate::views::sidebar::{SidebarGlyph, SidebarRowView, SidebarSectionView};

    files_with(state, Appearance::Dark);
    let disk = |label: &str, free: u64, used: f32, ejectable: bool| SidebarRowView {
        id: format!("/media/{label}"),
        label: label.into(),
        glyph: SidebarGlyph::Drive,
        detail: Some(crate::i18n::size(free)),
        capacity_ratio: Some(used),
        ejectable,
        ..SidebarRowView::default()
    };
    let sections = &mut state.shell.sidebar.sections;
    sections.retain(|section| section.id != "devices");
    sections.push(SidebarSectionView {
        id: "devices".into(),
        title: crate::i18n::t("nav.sidebar.devices"),
        rows: vec![
            disk("System", 46_064_000_000, 0.7, false),
            disk("Boot", 800_902_000, 0.25, false),
            disk("Home", 14_496_000_000, 0.92, false),
            disk("Games", 168 << 30, 0.7, false),
            disk("Backup", 1_539_316_000_000, 0.22, true),
        ],
        ..SidebarSectionView::default()
    });
}

fn custom_sidebar(state: &mut AppState) {
    custom_sidebar_with(state, Appearance::Dark, false);
}

fn custom_sidebar_dialog(state: &mut AppState) {
    custom_sidebar_with(state, Appearance::Dark, true);
}

fn custom_sidebar_dialog_light(state: &mut AppState) {
    custom_sidebar_with(state, Appearance::Light, true);
}

fn folder_highlights(state: &mut AppState) {
    folder_highlights_with(state, Appearance::Dark);
}

fn folder_highlights_light(state: &mut AppState) {
    folder_highlights_with(state, Appearance::Light);
}

/// Deterministic Icons-view showcase of Folder Hover Highlights (Phase 1) and
/// the open-flap drop target (Phase 2) using procedural landscape thumbnails.
fn folder_highlights_with(state: &mut AppState, appearance: Appearance) {
    use crate::folder_highlights::{HighlightKey, HoverTarget};
    use crate::views::files::FilesHost;

    let root = fixture("folder-highlights");
    let photos = root.join("Photos");
    let design = root.join("Design");
    let archive = root.join("Archive");
    let notes_dir = root.join("Notes");
    let entries = vec![
        entry(0, photos.clone(), EntryKind::Dir, None),
        entry(1, design, EntryKind::Dir, None),
        entry(2, archive.clone(), EntryKind::Dir, None),
        entry(3, notes_dir, EntryKind::Dir, None),
        entry(4, root.join("sunset.png"), EntryKind::File, Some(204_800)),
        entry(5, root.join("sketch.webp"), EntryKind::File, Some(81_920)),
        entry(6, root.join("notes.txt"), EntryKind::File, Some(1_024)),
        entry(7, root.join("backup.zip"), EntryKind::File, Some(524_288)),
    ];

    reset(state, &root, appearance);
    if let Some(pane) = state.workspace.active_pane().map(|p| p.id)
        && let Some(pane_state) = state.pane_mut(pane)
    {
        pane_state.view = ViewMode::Grid;
    }
    mount(state, entries, ListingState::Complete, None);
    state.set_icon_size(96);

    if let Some(pane) = state.active_pane_id() {
        let key = HighlightKey {
            dir: photos.clone(),
            mtime: None,
            show_hidden: state.show_hidden,
        };
        state.folder_highlights.insert_scene_pixels(
            pane,
            key.clone(),
            vec![
                (photos.join("01-sunset.png"), scene_photo_pixels(0)),
                (photos.join("02-ocean.png"), scene_photo_pixels(1)),
                (photos.join("03-forest.png"), scene_photo_pixels(2)),
            ],
        );
        state
            .folder_highlights
            .open_for_scene(HoverTarget { pane, key });
        // Show Phase 2 open-flap drop target on `Archive` simultaneously.
        if let Some(files) = state.files.get_mut(&pane) {
            files.files_mut().drag.hovered = Some(archive);
        }
    }
}

/// Procedural 96x72 landscape thumbnails so scene snapshots never depend on external files.
fn scene_photo_pixels(variant: u8) -> rune::Pixels {
    let (w, h) = (96u32, 72u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let fy = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let fx = x as f32 / (w - 1) as f32;
            let (r, g, b) = match variant {
                // Warm sunset over purple mountains.
                0 => {
                    let ridge = 0.56 + 0.14 * (fx * 6.0).sin() + 0.06 * (fx * 13.0).cos();
                    let dx = fx - 0.68;
                    let dy = (fy - 0.34) * 0.75;
                    if fy > ridge {
                        (44.0 + 18.0 * fy, 28.0 + 16.0 * fy, 68.0 + 25.0 * fy)
                    } else if dx * dx + dy * dy < 0.018 {
                        (255.0, 232.0, 150.0)
                    } else {
                        (
                            245.0 - 55.0 * fy,
                            120.0 + 70.0 * (1.0 - fy),
                            110.0 + 80.0 * fy,
                        )
                    }
                }
                // Bright coastal ocean & sky.
                1 => {
                    let horizon = 0.52;
                    if fy < horizon {
                        (90.0 + 110.0 * fy, 175.0 + 55.0 * fy, 245.0)
                    } else {
                        let wave = ((fx * 18.0 + fy * 10.0).sin() * 0.5 + 0.5) * 24.0;
                        (
                            22.0 + wave,
                            115.0 + 55.0 * (1.0 - fy) + wave,
                            185.0 + 40.0 * (1.0 - fy),
                        )
                    }
                }
                // Emerald alpine hills & golden sky.
                _ => {
                    let hill = 0.48 + 0.12 * (fx * 5.0 + 1.2).cos();
                    if fy < hill {
                        (185.0 + 50.0 * fy, 220.0 + 20.0 * fy, 235.0 - 20.0 * fy)
                    } else {
                        (
                            38.0 + 35.0 * (1.0 - fx),
                            138.0 - 42.0 * (fy - hill),
                            96.0 - 20.0 * (fy - hill),
                        )
                    }
                }
            };
            rgba.extend_from_slice(&[
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }
    rune::Pixels::from_rgba(w, h, rgba)
}

/// The tree from the reference video: `Clients/2025/Invoices` on disk (so the
/// cascade panels list real folders) plus `Invoice December.pdf` at the root.
/// A live core runs the drop's move; unlike the other scenes this one touches
/// only its own temp fixture.
fn drag_cascade(state: &mut AppState) {
    struct NoopWake;
    impl cajonera_core::Wake for NoopWake {
        fn wake(&self) {}
    }

    let root = fixture("drag-cascade");
    let invoices = root.join("Clients").join("2025").join("Invoices");
    let _ = std::fs::create_dir_all(&invoices);
    let _ = std::fs::write(invoices.join("Invoice November.pdf"), b"november");
    let _ = std::fs::write(invoices.join("Invoice October.pdf"), b"october");
    let source = root.join("Invoice December.pdf");
    let _ = std::fs::write(&source, b"december");

    reset(state, &root, Appearance::Dark);
    mount(
        state,
        vec![
            entry(0, root.join("Clients"), EntryKind::Dir, None),
            entry(1, source, EntryKind::File, Some(8)),
        ],
        ListingState::Complete,
        None,
    );
    state.core = cajonera_core::CoreHandle::start(
        cajonera_core::Config::default(),
        std::sync::Arc::new(NoopWake),
    )
    .ok();
}

/// The file scene with items from other folders waiting in the drawer. One of them
/// no longer exists.
fn drawer_with(state: &mut AppState, appearance: Appearance) {
    files_with(state, appearance);
    let root = fixture("drawer");
    let items = [
        ("Clients", EntryKind::Dir),
        ("Invoice December.pdf", EntryKind::File),
        ("Old draft.docx", EntryKind::File),
        (
            "Beach at sunset, first day of the holidays.jpg",
            EntryKind::File,
        ),
        ("Budget.xlsx", EntryKind::File),
        ("Contract.pdf", EntryKind::File),
        ("Mountain hike.jpg", EntryKind::File),
    ];
    let mut entries = Vec::new();
    for (id, (name, kind)) in items.into_iter().enumerate() {
        let path = root.join(name);
        let _ = match kind {
            EntryKind::Dir => std::fs::create_dir_all(&path),
            _ => std::fs::write(&path, b"demo"),
        };
        entries.push(entry(id as u32, path, kind, Some(4)));
    }
    state.drawer.add(entries);
    state.drawer.items[2].missing = true;
    state.drawer.set_thumb(3, scene_photo_pixels(0));
    state.drawer.set_thumb(6, scene_photo_pixels(2));
}

fn drawer(state: &mut AppState) {
    drawer_with(state, Appearance::Dark);
}

fn drawer_light(state: &mut AppState) {
    drawer_with(state, Appearance::Light);
}

fn populate_bookmarks(state: &mut AppState, appearance: Appearance) {
    use cajonera_core::bookmarks::{BookmarkDraft, BookmarkLibrary};

    files_with(state, appearance);
    let mut lib = BookmarkLibrary::default();
    let samples = [
        (
            "https://www.rust-lang.org",
            "Rust Programming Language",
            "Development",
            Some("Empowering everyone to build reliable and efficient software."),
            vec!["rust", "systems"],
        ),
        (
            "https://github.com/anomalyco/rune",
            "Rune UI Framework",
            "Development",
            Some("Native GPU-accelerated Rust UI framework."),
            vec!["ui", "gpu"],
        ),
        (
            "https://wiki.archlinux.org",
            "ArchWiki",
            "Linux",
            Some("Comprehensive Arch Linux documentation and guides."),
            vec!["arch", "docs"],
        ),
        (
            "https://kde.org/plasma-desktop/",
            "KDE Plasma Desktop",
            "Linux",
            Some("Simple by default, powerful when needed."),
            vec!["wayland", "kde"],
        ),
        (
            "https://docs.rs",
            "Docs.rs — Rust Crate Docs",
            "Development",
            Some("API documentation for every crate on crates.io."),
            vec!["crates", "reference"],
        ),
        (
            "https://fonts.google.com",
            "Google Fonts",
            "Design",
            Some("Open-source typography and icon families."),
            vec!["typography"],
        ),
    ];

    for (url, title, collection, note, tags) in samples {
        let _ = lib.add_bookmark(BookmarkDraft {
            url: url.into(),
            title: title.into(),
            collection: collection.into(),
            note: note.map(str::to_owned),
            tags: tags.into_iter().map(str::to_owned).collect(),
        });
    }

    // Attach a synthetic gradient preview image to the first bookmark so
    // screenshots show both cached preview images and offline fallback cards.
    if let Some(first) = lib.items.first().cloned() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
        let (w, h) = (240u32, 120u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let r = (36.0 + fx * 110.0) as u8;
                let g = (42.0 + fy * 70.0) as u8;
                let b = (118.0 + (1.0 - fx) * 115.0) as u8;
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        state
            .bookmarks
            .previews
            .insert(hash.clone(), rune::Pixels::from_rgba(w, h, rgba));
        lib.set_preview_hash(&first.id, Some(hash));
    }

    crate::views::shell::bookmarks::install(state, lib);
    crate::views::shell::bookmarks::activate_sidebar_row(
        state,
        crate::views::shell::bookmarks::ROW_ALL,
    );
}

fn bookmarks_dark(state: &mut AppState) {
    populate_bookmarks(state, Appearance::Dark);
}

fn bookmarks_light(state: &mut AppState) {
    populate_bookmarks(state, Appearance::Light);
}

fn bookmarks_list(state: &mut AppState) {
    populate_bookmarks(state, Appearance::Dark);
    state.bookmarks.layout = crate::views::shell::bookmarks::BookmarkLayout::List;
}

fn bookmarks_dialog(state: &mut AppState) {
    populate_bookmarks(state, Appearance::Dark);
    crate::views::shell::bookmarks::open_add_dialog(state);
}

fn quick_open_with(state: &mut AppState, appearance: Appearance, with_results: bool) {
    use cajonera_core::{GlobalFilter, GlobalHit, GlobalIndexStatus};
    files_with(state, appearance);
    let root = state
        .home
        .clone()
        .unwrap_or_else(|| PathBuf::from("/home/demo"));
    state.quick_open.open = true;
    state.quick_open.filter = GlobalFilter::All;
    state.quick_open.index_status = GlobalIndexStatus {
        indexed_entries: 412_840,
        indexing: false,
        complete: true,
    };
    if with_results {
        state.quick_open.query.text = "budget 2026".to_owned();
        let end = state.quick_open.query.text.len();
        state.quick_open.query.anchor = end;
        state.quick_open.query.focus = end;
        state.quick_open.last_query_text = state.quick_open.query.text.clone();
        state.quick_open.total_matches = 28;
        state.quick_open.elapsed_us = 640;
        state.quick_open.selected = 1;
        state.quick_open.hits = vec![
            GlobalHit {
                path: root.join("Documents").join("Finance").join("Budget 2026"),
                name: "Budget 2026".into(),
                kind: EntryKind::Dir,
                score: 99_000,
            },
            GlobalHit {
                path: root
                    .join("Documents")
                    .join("Finance")
                    .join("Budget 2026")
                    .join("budget-2026-final.pdf"),
                name: "budget-2026-final.pdf".into(),
                kind: EntryKind::File,
                score: 96_500,
            },
            GlobalHit {
                path: root
                    .join("Documents")
                    .join("Finance")
                    .join("budget_2026_forecast.xlsx"),
                name: "budget_2026_forecast.xlsx".into(),
                kind: EntryKind::File,
                score: 92_100,
            },
            GlobalHit {
                path: root
                    .join("Projects")
                    .join("cajonera")
                    .join("docs")
                    .join("budget-2026-notes.md"),
                name: "budget-2026-notes.md".into(),
                kind: EntryKind::File,
                score: 88_400,
            },
            GlobalHit {
                path: root
                    .join("Pictures")
                    .join("Presentations")
                    .join("q1-budget-2026-chart.png"),
                name: "q1-budget-2026-chart.png".into(),
                kind: EntryKind::File,
                score: 84_200,
            },
            GlobalHit {
                path: root
                    .join("Downloads")
                    .join("Archives")
                    .join("budget-2026-backup.zip"),
                name: "budget-2026-backup.zip".into(),
                kind: EntryKind::File,
                score: 81_000,
            },
            GlobalHit {
                path: root
                    .join("Videos")
                    .join("Meetings")
                    .join("budget-2026-review.mp4"),
                name: "budget-2026-review.mp4".into(),
                kind: EntryKind::File,
                score: 78_900,
            },
        ];
        state.quick_open.results_version = 1;
    } else {
        state.quick_open.query.text.clear();
        state.quick_open.last_query_text.clear();
        state.quick_open.hits.clear();
    }
}

fn quick_open(state: &mut AppState) {
    quick_open_with(state, Appearance::Dark, true);
}

fn quick_open_light(state: &mut AppState) {
    quick_open_with(state, Appearance::Light, true);
}

fn quick_open_empty(state: &mut AppState) {
    quick_open_with(state, Appearance::Dark, false);
}

fn command_palette(state: &mut AppState, appearance: Appearance, query: &str) {
    files_with(state, appearance);
    let recent = ["ops.new_folder", "layouts.split_right", "view.sort.size"];
    crate::views::shell::command_palette::scene(state, &recent, query);
}

fn quick_look_markdown(state: &mut AppState, appearance: Appearance) {
    let root = fixture("quick-look-md");
    reset(state, &root, appearance);
    let md_path = root.join("release-notes.md");
    let zip_path = root.join("cajonera-0.8.0.zip");
    let font_path = root.join("Inter-Regular.ttf");
    mount(
        state,
        vec![
            entry(1, md_path.clone(), EntryKind::File, Some(2_480)),
            entry(2, zip_path, EntryKind::File, Some(1_842_000)),
            entry(3, font_path, EntryKind::File, Some(312_400)),
        ],
        ListingState::Complete,
        None,
    );
    state
        .files_pane_mut()
        .files_mut()
        .selection
        .select_only(&md_path);
    let generation = state
        .workspace
        .active_pane()
        .map(|p| p.dir.generation)
        .unwrap_or(cajonera_core::Generation(0));
    let doc = cajonera_core::preview::parse_markdown(
        "# Cajonera 0.8 — Rich Quick Look\n\n\
         Preview **Markdown**, *archive trees*, and `font specimens` right inside Quick Look.\n\n\
         ## Checklist\n\n\
         - [x] Headings, bold, italic, and `inline code`\n\
         - [x] Virtualized archive tree for `.zip`, `.tar.gz`, `.7z`\n\
         - [ ] Next: custom syntax themes\n\n\
         > Every preview runs off the UI thread and cancels immediately when switching files.\n\n\
         | Format | Extensions | Limit |\n\
         | :--- | :---: | ---: |\n\
         | Markdown | `.md`, `.markdown` | 1 MiB |\n\
         | Archives | `.zip`, `.tar.*`, `.7z` | 5,000 entries |\n\
         | Fonts | `.ttf`, `.otf`, `.woff` | 64 MiB |\n\n\
         ```rust\n\
         let doc = parse_markdown(\"# Hello Cajonera\");\n\
         ```\n",
    );
    state.quick_preview = Some(md_path.clone());
    state.preview = crate::preview::Preview::seed_rich(
        generation,
        md_path,
        None,
        crate::preview::PreviewContent::Markdown(doc),
    );
}

fn quick_look_archive(state: &mut AppState) {
    let root = fixture("quick-look-archive");
    reset(state, &root, Appearance::Dark);
    let zip_path = root.join("cajonera-0.8.0-src.zip");
    mount(
        state,
        vec![
            entry(1, root.join("README.md"), EntryKind::File, Some(4_120)),
            entry(2, zip_path.clone(), EntryKind::File, Some(1_842_000)),
        ],
        ListingState::Complete,
        None,
    );
    state
        .files_pane_mut()
        .files_mut()
        .selection
        .select_only(&zip_path);
    let generation = state
        .workspace
        .active_pane()
        .map(|p| p.dir.generation)
        .unwrap_or(cajonera_core::Generation(0));
    let listing = cajonera_core::preview::ArchiveListing {
        format: "ZIP",
        file_count: 8,
        dir_count: 4,
        total_uncompressed_bytes: 284_910,
        truncated: false,
        rows: vec![
            cajonera_core::preview::ArchiveTreeRow {
                name: "crates".into(),
                depth: 0,
                is_dir: true,
                size: 0,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "cajonera".into(),
                depth: 1,
                is_dir: true,
                size: 0,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "Cargo.toml".into(),
                depth: 2,
                is_dir: false,
                size: 2_310,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "src".into(),
                depth: 2,
                is_dir: true,
                size: 0,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "main.rs".into(),
                depth: 3,
                is_dir: false,
                size: 11_420,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "preview.rs".into(),
                depth: 3,
                is_dir: false,
                size: 9_840,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "cajonera-core".into(),
                depth: 1,
                is_dir: true,
                size: 0,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "lib.rs".into(),
                depth: 2,
                is_dir: false,
                size: 1_540,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "markdown.rs".into(),
                depth: 2,
                is_dir: false,
                size: 14_200,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "archive.rs".into(),
                depth: 2,
                is_dir: false,
                size: 16_800,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "Cargo.toml".into(),
                depth: 0,
                is_dir: false,
                size: 3_900,
            },
            cajonera_core::preview::ArchiveTreeRow {
                name: "README.md".into(),
                depth: 0,
                is_dir: false,
                size: 224_900,
            },
        ],
    };
    state.quick_preview = Some(zip_path.clone());
    state.preview = crate::preview::Preview::seed_rich(
        generation,
        zip_path,
        None,
        crate::preview::PreviewContent::Archive(listing),
    );
}

fn quick_look_font(state: &mut AppState) {
    let root = fixture("quick-look-font");
    reset(state, &root, Appearance::Dark);
    let font_path = root.join("SegoeUI.ttf");
    mount(
        state,
        vec![entry(1, font_path.clone(), EntryKind::File, Some(945_200))],
        ListingState::Complete,
        None,
    );
    state
        .files_pane_mut()
        .files_mut()
        .selection
        .select_only(&font_path);
    let generation = state
        .workspace
        .active_pane()
        .map(|p| p.dir.generation)
        .unwrap_or(cajonera_core::Generation(0));
    state.quick_preview = Some(font_path.clone());
    let look = crate::preview::FontLook::of(state, 1.0);
    let options = look.options();
    let system_font = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file());
    if let Some(src) = system_font
        && let Ok(spec) = cajonera_core::preview::render_font_specimen(
            &src,
            options.font_width,
            options.font_scale,
            options.font_colors,
            &cajonera_core::CancelToken::default(),
        )
    {
        state.preview = crate::preview::Preview::seed_rich(
            generation,
            font_path,
            Some(look),
            crate::preview::PreviewContent::Font(spec.into()),
        );
    }
}

/// Sample files for the previews of code and data.
fn sample_text(name: &str) -> String {
    match name {
        "report.rs" => r#"//! Monthly report of the orders.
use std::collections::BTreeMap;

/// Orders over this amount need a review.
const REVIEW_OVER: f64 = 1_500.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub city: String,
    pub total: f64,
    pub paid: bool,
}

pub fn by_city(orders: &[Order]) -> BTreeMap<&str, f64> {
    let mut totals = BTreeMap::new();
    for order in orders.iter().filter(|order| order.paid) {
        *totals.entry(order.city.as_str()).or_insert(0.0) += order.total;
    }
    totals
}

fn main() {
    let orders = [
        Order { city: "Málaga".into(), total: 1_820.5, paid: true },
        Order { city: "Oporto".into(), total: 312.0, paid: false },
    ];
    // Only what has been paid counts.
    for (city, total) in by_city(&orders) {
        let mark = if total > REVIEW_OVER { '!' } else { ' ' };
        println!("{mark} {city:<12} {total:>10.2} €");
    }
}
"#
        .to_owned(),
        "server.log" => (0..40)
            .map(|i| {
                let (level, message) = [
                    ("INFO", "listening on 127.0.0.1:8080"),
                    ("DEBUG", "cache: 128 entries, 4 evicted"),
                    ("INFO", "GET /orders 200 in 12 ms"),
                    ("WARN", "slow query: 840 ms"),
                    ("ERROR", "could not reach the mail server, retrying in 30 s"),
                ][i % 5];
                format!("2026-12-31T09:{:02}:{:02}Z {level:<5} {message}\n", i / 6, i * 10 % 60)
            })
            .collect(),
        "orders.csv" => {
            let mut text = "Order;Date;Customer;City;Product;Units;Total;Paid;Notes\n".to_owned();
            for i in 0..240 {
                let city = ["Málaga", "Oporto", "Lyon", "Turín", "Gante"][i % 5];
                let customer = ["Ana Díaz", "João Reis", "Chloé Martin", "Luca Conti"][i % 4];
                let product = ["Desk lamp", "Oak shelf", "Drawer unit"][i % 3];
                let notes = ["", "\"Fragile; call first\"", "Gift"][i % 3];
                text += &format!(
                    "A-{:04};2026-{:02}-{:02};{customer};{city};{product};{};{},{:02};{};{notes}\n",
                    1001 + i,
                    1 + i / 20,
                    1 + i % 28,
                    1 + i % 7,
                    24 + i * 37 % 1900,
                    i * 13 % 100,
                    if i % 6 == 4 { "no" } else { "yes" },
                );
            }
            text
        }
        "trip.json" => r#"{
  "name": "Ruta de otoño",
  "days": 4,
  "budget": 1250.75,
  "confirmed": true,
  "guide": null,
  "travellers": ["Ana", "Luca", "Chloé"],
  "stops": [
    { "city": "Málaga", "nights": 2, "position": { "lat": 36.7213, "lon": -4.4214 } },
    { "city": "Ronda", "nights": 1, "position": { "lat": 36.7462, "lon": -5.1612 } }
  ],
  "tags": []
}
"#
        .to_owned(),
        _ => "{\n  \"name\": \"Ruta de otoño\",\n  \"days\": 4,\n  \"stops\": [\n    \"Málaga\",\n                  \"Ronda\",\n  ],\n  \"confirmed\": true\n}\n"
            .to_owned(),
    }
}

/// A sample file in Quick Look or in the docked panel.
fn preview_of(state: &mut AppState, appearance: Appearance, name: &str, quick: bool) {
    let root = fixture("preview-samples");
    reset(state, &root, appearance);
    let names = [
        "broken.json",
        "orders.csv",
        "report.rs",
        "server.log",
        "trip.json",
    ];
    let entries = names.iter().zip(1..).map(|(name, i)| {
        let size = sample_text(name).len() as u64;
        entry(i, root.join(name), EntryKind::File, Some(size))
    });
    mount(state, entries.collect(), ListingState::Complete, None);
    let path = root.join(name);
    state
        .files_pane_mut()
        .files_mut()
        .selection
        .select_only(&path);
    let generation = state
        .workspace
        .active_pane()
        .map(|p| p.dir.generation)
        .unwrap_or(cajonera_core::Generation(0));
    if quick {
        state.quick_preview = Some(path.clone());
    } else {
        state.shell.inspector_open = true;
        state.shell.inspector_width = 420.0;
    }
    if let Some(content) = crate::preview::PreviewContent::of_text(&path, &sample_text(name)) {
        state.preview = crate::preview::Preview::seed_rich(generation, path, None, content);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `large` scene (10.000 entries) must stay virtualized and reach rest:
    /// one frame mounts a bounded window, `poll` has nothing to do, and Rune stops
    /// requesting frames within a few passes. This is the guard for `--snap --settle`
    /// on `large`: unbounded per-frame row building or a poll that always reports a
    /// change would show up here as a row-count explosion or a never-idle runtime.
    #[test]
    fn large_scene_is_virtualized_and_reaches_rest() {
        use crate::views::files::FilesHost;
        use rune::{Env, Runtime, Tx};

        fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> rune::El {
            crate::views::shell::view(state, &state.shell)
        }

        fn on_big_stack(f: impl FnOnce() + Send + 'static) {
            // Windows debug builds overflow the 1 MiB main-thread stack during
            // headless layout (every scene, not just large).
            std::thread::Builder::new()
                .name("scene-large".into())
                .stack_size(16 * 1024 * 1024)
                .spawn(f)
                .expect("spawn scene thread")
                .join()
                .expect("scene thread panicked");
        }

        on_big_stack(|| {
            let mut state = AppState::default();
            large(&mut state);
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let mut tx = Tx::default();
            let mut frames = 0;
            for i in 0..30 {
                assert!(
                    !crate::poll::poll(&mut rt.state, i as f64 / 60.0, &mut tx),
                    "poll must have no work in a scene frame {i}"
                );
                let animating = rt.frame(0.0);
                let files = rt
                    .state
                    .files_pane()
                    .expect("the scene mounts its file view");
                assert!(
                    files.files().visible.end <= 100,
                    "only the visible window is mounted, got {:?}",
                    files.files().visible
                );
                let rows = rt.elements().iter().filter(|e| e.role == "row").count();
                assert!(
                    rows < 200,
                    "10.000 entries must not build every row ({rows} rows)"
                );
                frames += 1;
                if !animating {
                    break;
                }
            }
            assert!(
                frames < 30,
                "the scene still requests frames after {frames}"
            );
        });
    }

    #[test]
    fn scene_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, _) in ALL {
            assert!(seen.insert(*name), "duplicate scene {name}");
        }
        assert_eq!(ALL.first().map(|(name, _)| *name), Some("empty"));
    }
}
