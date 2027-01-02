//! Keys and commands: window shortcuts, field keys and menu dispatch.

use super::*;
use crate::folder_views::FolderViewCmd;
use rune::PointerButton;

/// Root focus key of the active file view, so closing a transient hands focus back
/// to the listing instead of nowhere.
pub(crate) fn file_view_key(s: &AppState) -> String {
    if let Some(pane) = s.active_pane_id().filter(|pane| s.is_home_pane(*pane)) {
        return home::search_key(pane.0);
    }
    let key = match s.files_pane().map(|files| files.mode()) {
        // The current column is the List view.
        Some(cajonera_core::ViewMode::List | cajonera_core::ViewMode::Columns) => "files/list",
        Some(cajonera_core::ViewMode::Grid) => "files/grid",
        // Every visible pane mounts this view, so its key names the pane.
        Some(cajonera_core::ViewMode::Photos) => {
            return files::photos::root_key(files::FilesHost::pane_id(s));
        }
        _ => "files/details",
    };
    key.to_owned()
}

pub(crate) fn focus_file_view(s: &AppState, tx: &mut Tx) {
    // The next password prompt, if any, takes the keys first.
    if !s.archive_passwords.is_empty() {
        tx.focus_when_shown("archive-password/password", true);
        return;
    }
    tx.focus(file_view_key(s), true);
}

/// After a click that opened a folder, sends the keys to its listing instead of leaving them
/// on the control clicked. Someone moving with the keyboard stays where they are.
pub(crate) fn focus_listing_after_click(s: &AppState, tx: &mut Tx) {
    if !tx.focus_visible() && !home::showing(s) {
        tx.focus(file_view_key(s), false);
    }
}

/// Path under the selection cursor, if any.
pub(super) fn cursor_path(s: &AppState) -> Option<PathBuf> {
    s.files_pane()
        .and_then(|files| files.files().selection.cursor().map(Path::to_path_buf))
}

/// Whether a file-operation chord may act now: no text entry owns the keyboard and
/// no dialog is open. (Modals already stop key layers; this also covers the search
/// field and the path field, which are plain rows with on_key handlers.)
pub(super) fn ops_allowed(s: &AppState, tx: &Tx) -> bool {
    if s.shell.overlays.name_dialog.is_some()
        || s.shell.overlays.batch_rename.is_some()
        || s.shell.overlays.confirm.is_some()
        || s.shell.overlays.op_error_summary.is_some()
        || s.shell.overlays.network_connect.is_some()
        || s.shell.overlays.compress_dialog.is_some()
        || !s.archive_passwords.is_empty()
        || s.shell.overlays.sidebar_properties.is_some()
        || (s.shell.overlays.toolbar_editor.is_some() && !s.shell.overlays.toolbar_editor_window)
    {
        return false;
    }
    if tx.focus_within("toolbar/search")
        || tx.focus_within("path-field")
        || tx.focus_within(crate::picker::SAVE_NAME_KEY)
    {
        return false;
    }
    // The home page has no listing, selection or folder to act on.
    if home::showing(s) {
        return false;
    }
    match s.shell.active_toolbar() {
        Some(toolbar) => toolbar.path.editing.is_none(),
        None => true,
    }
}

/// Open a command-bar dropdown menu anchored at `point`, returning focus to `trigger`.
pub(super) fn open_command_menu(
    s: &mut AppState,
    menu: MenuView,
    point: Option<(f32, f32)>,
    trigger: String,
    tx: &mut Tx,
) {
    s.throw.source = None;
    if let Some(first) = menu.items.iter().find(|item| item.enabled) {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
    s.shell.overlays.open_menu(menu, point, Some(trigger));
}

/// Open the menu that saves the view of the open folder.
pub(crate) fn open_folder_view_menu(
    s: &mut AppState,
    point: Option<(f32, f32)>,
    trigger: String,
    tx: &mut Tx,
) {
    if let Some(menu) = crate::folder_views::menu_model(s) {
        open_command_menu(s, menu, point, trigger, tx);
    }
}

/// Open the context menu at a window point (None anchors it top right).
pub(crate) fn open_context_menu(s: &mut AppState, point: Option<(f32, f32)>, tx: &mut Tx) {
    s.throw.source = None;
    if home::showing(s) {
        home::context_menu(s, point, tx);
        return;
    }
    let menu = context_menu_model(s);
    let trigger = file_view_key(s);
    s.shell.overlays.open_menu(menu, point, Some(trigger));
    super::menu_search::attach(s, true, tx);
}

fn find_duplicates_entry() -> MenuItemView {
    MenuItemView::new("find-duplicates", t("ops.find_duplicates")).action(MenuCmd::FindDuplicates)
}

fn disk_usage_map_entry(s: &AppState) -> MenuItemView {
    let hint = s.shortcut_label(cajonera_core::config::ShortcutAction::DiskUsageMap);
    menu_entry(
        "disk-usage-map",
        t("ops.disk_usage_map"),
        Some(&hint),
        true,
        false,
        false,
        MenuCmd::DiskUsageMap,
    )
}

fn properties_entry(s: &AppState) -> MenuItemView {
    let hint = s.shortcut_label(cajonera_core::config::ShortcutAction::Properties);
    menu_entry(
        "properties",
        t("ops.properties"),
        Some(&hint),
        true,
        false,
        false,
        MenuCmd::Properties,
    )
}

/// One menu entry with every field spelled out.
pub(super) fn menu_entry(
    key: &str,
    label: String,
    shortcut: Option<&str>,
    enabled: bool,
    checked: bool,
    danger: bool,
    action: MenuCmd,
) -> MenuItemView {
    MenuItemView {
        shortcut: shortcut.map(str::to_owned),
        danger,
        enabled,
        checked,
        ..MenuItemView::new(key, label).action(action)
    }
}

/// The entries for the active pane's current selection and clipboard.
/// With no selection this is the background menu (pane actions only);
/// with a selection it is the element menu (selection actions first).
pub(crate) fn context_menu_model(s: &AppState) -> MenuView {
    let selection = s
        .files_pane()
        .map(|files| files.summary().count)
        .unwrap_or(0);
    let entries = s
        .files_pane()
        .map(|files| files.entries().len())
        .unwrap_or(0);
    let clipboard = s.clipboard.len();
    use cajonera_core::config::ShortcutAction as SA;
    let sc = |action: SA| s.shortcut_label(action);
    if selection == 0 {
        if s.active_secret().is_some() {
            return MenuView {
                title: None,
                items: vec![
                    menu_entry(
                        "secret-lock",
                        t("secret.lock"),
                        None,
                        true,
                        false,
                        false,
                        MenuCmd::SecretLock,
                    ),
                    MenuItemView::separator(),
                    menu_entry(
                        "refresh",
                        t("nav.reload"),
                        Some(&sc(SA::Reload)),
                        true,
                        false,
                        false,
                        MenuCmd::Refresh,
                    ),
                    menu_entry(
                        "hidden",
                        if s.show_hidden {
                            t("view.hide_hidden")
                        } else {
                            t("view.show_hidden")
                        },
                        Some(&sc(SA::ToggleHidden)),
                        true,
                        s.show_hidden,
                        false,
                        MenuCmd::ToggleHidden,
                    ),
                    menu_entry(
                        "select-all",
                        t("ops.select_all"),
                        Some(if cfg!(target_os = "macos") {
                            "⌘+A"
                        } else {
                            "Ctrl+A"
                        }),
                        entries > 0,
                        false,
                        false,
                        MenuCmd::SelectAll,
                    ),
                ],
            };
        }
        if s.active_archive().is_some() {
            return MenuView {
                title: None,
                items: vec![
                    menu_entry(
                        "extract-here",
                        t("archive.extract_here"),
                        None,
                        true,
                        false,
                        false,
                        MenuCmd::ExtractHere,
                    ),
                    menu_entry(
                        "extract-to",
                        t("archive.extract_to"),
                        None,
                        true,
                        false,
                        false,
                        MenuCmd::ExtractTo,
                    ),
                    MenuItemView::separator(),
                    menu_entry(
                        "refresh",
                        t("nav.reload"),
                        Some(&sc(SA::Reload)),
                        true,
                        false,
                        false,
                        MenuCmd::Refresh,
                    ),
                    menu_entry(
                        "hidden",
                        if s.show_hidden {
                            t("view.hide_hidden")
                        } else {
                            t("view.show_hidden")
                        },
                        Some(&sc(SA::ToggleHidden)),
                        true,
                        s.show_hidden,
                        false,
                        MenuCmd::ToggleHidden,
                    ),
                    menu_entry(
                        "select-all",
                        t("ops.select_all"),
                        Some(if cfg!(target_os = "macos") {
                            "⌘+A"
                        } else {
                            "Ctrl+A"
                        }),
                        entries > 0,
                        false,
                        false,
                        MenuCmd::SelectAll,
                    ),
                ],
            };
        }
        let mut menu = MenuView {
            title: None,
            items: vec![
                menu_entry(
                    "paste",
                    t("ops.paste"),
                    Some(&sc(SA::Paste)),
                    true,
                    false,
                    false,
                    MenuCmd::Paste,
                ),
                MenuItemView::separator(),
                menu_entry(
                    "new-folder",
                    t("ops.new_folder"),
                    Some(&sc(SA::NewFolder)),
                    true,
                    false,
                    false,
                    MenuCmd::NewFolder,
                ),
                menu_entry(
                    "new-file",
                    t("ops.new_file"),
                    Some(&sc(SA::NewFile)),
                    true,
                    false,
                    false,
                    MenuCmd::NewFile,
                ),
                MenuItemView::separator(),
                menu_entry(
                    "copy-path",
                    t("ops.copy_path"),
                    Some(&sc(SA::CopyPath)),
                    true,
                    false,
                    false,
                    MenuCmd::CopyPath,
                ),
                super::copy_as::entry(),
                menu_entry(
                    "terminal",
                    t("ops.open_terminal"),
                    Some(&sc(SA::OpenTerminal)),
                    true,
                    false,
                    false,
                    MenuCmd::OpenTerminal,
                ),
                find_duplicates_entry(),
                disk_usage_map_entry(s),
                menu_entry(
                    "refresh",
                    t("nav.reload"),
                    Some(&sc(SA::Reload)),
                    true,
                    false,
                    false,
                    MenuCmd::Refresh,
                ),
                menu_entry(
                    "hidden",
                    if s.show_hidden {
                        t("view.hide_hidden")
                    } else {
                        t("view.show_hidden")
                    },
                    Some(&sc(SA::ToggleHidden)),
                    true,
                    s.show_hidden,
                    false,
                    MenuCmd::ToggleHidden,
                ),
                menu_entry(
                    "folder-view",
                    t("folder_view.menu"),
                    Some(&sc(SA::FolderViewMenu)),
                    true,
                    false,
                    false,
                    MenuCmd::FolderView(FolderViewCmd::Menu),
                ),
                menu_entry(
                    "select-all",
                    t("ops.select_all"),
                    Some(if cfg!(target_os = "macos") {
                        "⌘+A"
                    } else {
                        "Ctrl+A"
                    }),
                    entries > 0,
                    false,
                    false,
                    MenuCmd::SelectAll,
                ),
                MenuItemView::separator(),
            ],
        };
        let custom = super::custom_actions::menu_entries(s);
        if !custom.is_empty() {
            menu.items.extend(custom);
            menu.items.push(MenuItemView::separator());
        }
        if let Some(folder) = s
            .active_folder()
            .filter(|p| super::icon_overrides::favorite_icon_key(p).is_some())
        {
            menu.items.push(
                menu_entry(
                    "customize-folder",
                    t("ops.customize_folder"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::CustomizeFolder,
                )
                .target(folder.to_path_buf()),
            );
        }
        menu.items.push(properties_entry(s));
        return menu;
    }
    let single = selection == 1;
    let cursor = cursor_path(s);
    if s.active_secret().is_some() {
        let mut items = vec![
            menu_entry(
                "open",
                t("ops.open"),
                Some("Enter"),
                selection > 0,
                false,
                false,
                MenuCmd::Open,
            ),
            menu_entry(
                "secret-lock",
                t("secret.lock"),
                None,
                true,
                false,
                false,
                MenuCmd::SecretLock,
            ),
        ];
        // Open With for single files (never directories): the chooser
        // machinery is the normal one; launching decrypts to the
        // protected cache first (see `launch_with_app`).
        let secret_file = single
            && cursor_path(s)
                .is_some_and(|path| s.entry_kind(&path) == Some(cajonera_core::EntryKind::File));
        if secret_file {
            items.insert(
                1,
                menu_entry(
                    "open-with",
                    t("ops.open_with"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::OpenWith,
                ),
            );
        }
        return MenuView { title: None, items };
    }
    if s.active_archive().is_some() {
        return MenuView {
            title: None,
            items: vec![
                menu_entry(
                    "open",
                    t("ops.open"),
                    Some("Enter"),
                    selection > 0,
                    false,
                    false,
                    MenuCmd::Open,
                ),
                MenuItemView::separator(),
                menu_entry(
                    "extract-here",
                    t("archive.extract_here"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::ExtractHere,
                ),
                menu_entry(
                    "extract-to",
                    t("archive.extract_to"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::ExtractTo,
                ),
                MenuItemView::separator(),
                menu_entry(
                    "copy-path",
                    t("ops.copy_path"),
                    Some(&sc(SA::CopyPath)),
                    selection > 0,
                    false,
                    false,
                    MenuCmd::CopyPath,
                ),
                super::copy_as::entry(),
            ],
        };
    }
    let cursor_kind = cursor.as_ref().and_then(|path| s.entry_kind(path));
    let cursor_dir = cursor_kind.is_some_and(cajonera_core::EntryKind::is_dir);
    // Presentation-only classification; actions re-confirm in the DB.
    let secret_class = if single && cursor_dir && !s.is_picker() {
        cursor.as_deref().map(cajonera_core::secret::classify_dir)
    } else {
        None
    };
    let cursor_file = matches!(cursor_kind, Some(cajonera_core::EntryKind::File));
    let cursor_icon_key = cursor
        .as_ref()
        .and_then(|path| super::icon_overrides::favorite_icon_key(path));
    let cursor_has_icon = cursor_icon_key
        .as_ref()
        .is_some_and(|key| super::icon_overrides::has_override(s, key));

    let mut items = vec![menu_entry(
        "open",
        t("ops.open"),
        Some("Enter"),
        selection > 0,
        false,
        false,
        MenuCmd::Open,
    )];
    if cursor_dir {
        items.push(menu_entry(
            "open-tab",
            t("ops.open_new_tab"),
            None,
            true,
            false,
            false,
            MenuCmd::OpenTab,
        ));
    }
    items.extend([
        MenuItemView::separator(),
        menu_entry(
            "open-with",
            t("ops.open_with"),
            None,
            single && cursor_file,
            false,
            false,
            MenuCmd::OpenWith,
        ),
        MenuItemView::separator(),
        menu_entry(
            "copy",
            t("ops.copy"),
            Some(&sc(SA::Copy)),
            selection > 0,
            false,
            false,
            MenuCmd::Copy,
        ),
        menu_entry(
            "cut",
            t("ops.cut"),
            Some(&sc(SA::Cut)),
            selection > 0,
            false,
            false,
            MenuCmd::Cut,
        ),
        menu_entry(
            "paste",
            t("ops.paste"),
            Some(&sc(SA::Paste)),
            true,
            false,
            false,
            MenuCmd::Paste,
        ),
        menu_entry(
            "copy-path",
            t("ops.copy_path"),
            Some(&sc(SA::CopyPath)),
            selection > 0,
            false,
            false,
            MenuCmd::CopyPath,
        ),
        super::copy_as::entry(),
        menu_entry(
            "drawer-add",
            t("drawer.add"),
            Some(&sc(SA::AddToDrawer)),
            selection > 0,
            false,
            false,
            MenuCmd::AddToDrawer,
        ),
        menu_entry(
            "duplicate",
            t("ops.duplicate"),
            Some(&sc(SA::Duplicate)),
            selection > 0,
            false,
            false,
            MenuCmd::Duplicate,
        ),
        MenuItemView::separator(),
        MenuItemView::new("compress-to", t("archive.compress_to")).action(MenuCmd::CompressMenu),
    ]);
    if secret_class.is_some_and(|class| class != cajonera_core::secret::SecretClass::Normal) {
        // After Open (and Open in New Tab on folders), before the first separator.
        let after_open = items
            .iter()
            .position(|item| item.separator)
            .unwrap_or(items.len());
        items.splice(
            after_open..after_open,
            [
                menu_entry(
                    "secret-open-now",
                    t("secret.open_now"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::SecretOpenNow,
                ),
                menu_entry(
                    "secret-decrypt",
                    t("secret.decrypt"),
                    None,
                    true,
                    false,
                    false,
                    MenuCmd::SecretDecrypt,
                ),
            ],
        );
    }
    // A half-encrypted folder offers both: encrypting again finishes it.
    if secret_class.is_some_and(|class| class != cajonera_core::secret::SecretClass::SecretLocked) {
        items.push(menu_entry(
            "secret-encrypt",
            t("secret.encrypt"),
            None,
            true,
            false,
            false,
            MenuCmd::SecretEncrypt,
        ));
    }
    if single
        && cursor_file
        && cursor
            .as_deref()
            .is_some_and(cajonera_core::archive::can_browse)
    {
        items.push(menu_entry(
            "extract-here",
            t("archive.extract_here"),
            None,
            true,
            false,
            false,
            MenuCmd::ExtractHere,
        ));
        items.push(menu_entry(
            "extract-to",
            t("archive.extract_to"),
            None,
            true,
            false,
            false,
            MenuCmd::ExtractTo,
        ));
    }
    items.extend([
        MenuItemView::separator(),
        menu_entry(
            "rename",
            t("ops.rename"),
            Some(&sc(SA::Rename)),
            selection > 0,
            false,
            false,
            MenuCmd::Rename,
        ),
    ]);
    if cfg!(windows) {
        items.push(menu_entry(
            "share",
            t("ops.share"),
            None,
            selection > 0,
            false,
            false,
            MenuCmd::Share,
        ));
    }
    if s.kdeconnect_available {
        let has_sendable_file = !super::kdeconnect::sendable_paths(s, None).is_empty();
        items.push(menu_entry(
            "kde-connect",
            t("ops.send_kde_connect"),
            None,
            selection > 0 && has_sendable_file,
            false,
            false,
            MenuCmd::SendViaKdeConnect,
        ));
    }
    items.extend([
        menu_entry(
            "trash",
            t("ops.trash"),
            Some(&sc(SA::Trash)),
            selection > 0,
            false,
            false,
            MenuCmd::Trash,
        ),
        menu_entry(
            "throw-trash",
            t("ops.throw_to_trash"),
            None,
            selection > 0,
            false,
            false,
            MenuCmd::ThrowToTrash,
        ),
        menu_entry(
            "delete",
            t("ops.delete"),
            Some(&sc(SA::Delete)),
            selection > 0,
            false,
            true,
            MenuCmd::Delete,
        ),
        MenuItemView::separator(),
    ]);
    if single && cursor_dir {
        items.push(find_duplicates_entry());
        items.push(disk_usage_map_entry(s));
    }
    items.push(home::pin_entry(home::all_pinned(
        s,
        &s.selection_in_order(),
    )));
    if cursor_dir {
        if let Some(cursor_path) = cursor.as_deref() {
            for section in super::sidebar_sections::sections_of(s) {
                let pinned = super::sidebar_sections::contains_path(s, &section.id, cursor_path);
                let label = if pinned {
                    t_args(
                        "sidebar.remove_from_section",
                        &[("name", section.name.clone())],
                    )
                } else {
                    t_args("sidebar.add_to_section", &[("name", section.name.clone())])
                };
                items.push(
                    menu_entry(
                        &format!("section-toggle-{}", section.id),
                        label,
                        None,
                        true,
                        pinned,
                        false,
                        MenuCmd::ToggleSectionFolder,
                    )
                    .arg(section.id),
                );
            }
        }
        items.push(menu_entry(
            "edit-folder",
            t("sidebar.edit_folder"),
            None,
            true,
            false,
            false,
            MenuCmd::EditFolder,
        ));
        items.push(menu_entry(
            "customize-folder",
            t("ops.customize_folder"),
            None,
            true,
            false,
            false,
            MenuCmd::CustomizeFolder,
        ));
        items.push(menu_entry(
            "change-icon",
            t("ops.change_icon"),
            None,
            true,
            false,
            false,
            MenuCmd::ChangeIcon,
        ));
        if cursor_has_icon {
            items.push(menu_entry(
                "reset-icon",
                t("ops.reset_icon"),
                None,
                true,
                false,
                false,
                MenuCmd::ResetIcon,
            ));
        }
    }
    items.extend([
        MenuItemView::separator(),
        menu_entry(
            "terminal",
            t("ops.open_terminal"),
            Some(&sc(SA::OpenTerminal)),
            true,
            false,
            false,
            MenuCmd::OpenTerminal,
        ),
    ]);
    let custom = super::custom_actions::menu_entries(s);
    if !custom.is_empty() {
        items.push(MenuItemView::separator());
        items.extend(custom);
    }
    items.push(properties_entry(s));
    if selection > 0 {
        items.push(menu_entry(
            "tags-menu",
            t("tags.menu"),
            None,
            true,
            false,
            false,
            MenuCmd::OpenTagsMenu,
        ));
    }
    items.extend([
        MenuItemView::separator(),
        menu_entry(
            "select-all",
            t("ops.select_all"),
            Some(if cfg!(target_os = "macos") {
                "⌘+A"
            } else {
                "Ctrl+A"
            }),
            entries > 0,
            false,
            false,
            MenuCmd::SelectAll,
        ),
        menu_entry(
            "deselect-all",
            t("ops.deselect_all"),
            Some(if cfg!(target_os = "macos") {
                "⌘+Shift+A"
            } else {
                "Ctrl+Shift+A"
            }),
            selection > 0,
            false,
            false,
            MenuCmd::DeselectAll,
        ),
        menu_entry(
            "hidden",
            if s.show_hidden {
                t("view.hide_hidden")
            } else {
                t("view.show_hidden")
            },
            Some(&sc(SA::ToggleHidden)),
            true,
            s.show_hidden,
            false,
            MenuCmd::ToggleHidden,
        ),
        menu_entry(
            "refresh",
            t("nav.reload"),
            Some(&sc(SA::Reload)),
            true,
            false,
            false,
            MenuCmd::Refresh,
        ),
        menu_entry(
            "clear-clipboard",
            t("search.clear"),
            None,
            clipboard > 0,
            false,
            false,
            MenuCmd::ClearClipboard,
        ),
    ]);
    MenuView { title: None, items }
}

/// Strip a Windows verbatim drive prefix (`\\?\C:\...` -> `C:\...`) so Rune's
/// `text/uri-list` encoder accepts the path instead of dropping it.
#[cfg(windows)]
pub(crate) fn clipboard_uri_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
pub(crate) fn clipboard_uri_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// The OS receives ordinary file URIs. Only a cut that a window of this app still
/// owns may move files.
fn publish_files(s: &mut AppState, tx: &mut Tx, cut: bool) {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let count = if cut {
        s.cut_selection()
    } else {
        s.copy_selection()
    };
    if count == 0 {
        return;
    }
    let owned = Arc::new(AtomicBool::new(true));
    s.clipboard_owner = Some(owned.clone());
    let signal = owned.clone();
    let wake = s.wake.clone();
    s.windows
        .offer_cut(cut.then(|| (s.clipboard.sources.clone(), owned.clone(), wake.clone())));
    let files: Vec<PathBuf> = s
        .clipboard
        .sources
        .iter()
        .map(|p| clipboard_uri_path(p))
        .collect();
    let offer = rune::ClipboardOffer::new().files(files).on_lost(move || {
        signal.store(false, Ordering::Release);
        if let Some(wake) = wake {
            wake();
        }
    });
    tx.copy_formats_then(offer, move |s: &mut AppState, result, _| {
        if let Err(error) = result
            && s.clipboard_owner
                .as_ref()
                .is_some_and(|o| Arc::ptr_eq(o, &owned))
        {
            s.clear_clipboard();
            s.set_status(error.to_string());
        }
    });
}

fn paste_files(s: &mut AppState, tx: &mut Tx) {
    let Some(id) = s.active_pane_id() else { return };
    let Some(dest) = s.current_folder_for_op() else {
        return;
    };
    let generation = s.clipboard_revision;
    tx.read_clipboard(move |s: &mut AppState, content, _| {
        if s.clipboard_revision != generation
            || s.active_pane_id() != Some(id)
            || s.pane(id).is_none_or(|p| p.nav.current != dest)
        {
            return;
        }
        let files = content.files();
        if !files.is_empty() {
            s.accept_files(files);
            s.paste();
            return;
        }
        if content.is_empty() && s.owns_clipboard() && !s.clipboard.is_empty() {
            s.paste();
            return;
        }
        if let Some(image) = content.image() {
            s.clear_clipboard();
            s.paste_image(image.png().to_vec());
            return;
        }
        s.accept_files(files);
        s.paste();
    });
}
/// Run one menu entry (and the matching keyboard shortcut).
pub(super) fn run_menu_cmd(s: &mut AppState, cmd: MenuCmd, tx: &mut Tx) {
    run_menu_cmd_on(s, cmd, None, None, tx);
}

/// Starts rename the same way `F2` does, including the archive read-only refusal.
pub(crate) fn rename_selection(s: &mut AppState, tx: &mut Tx) {
    run_menu_cmd(s, MenuCmd::Rename, tx);
}

/// Whether `cmd` writes to the folder shown or hands its files to something that needs them
/// on disk. Neither works inside an archive.
fn needs_disk(cmd: MenuCmd) -> bool {
    matches!(
        cmd,
        MenuCmd::Copy
            | MenuCmd::Cut
            | MenuCmd::Paste
            | MenuCmd::Duplicate
            | MenuCmd::Rename
            | MenuCmd::NewFolder
            | MenuCmd::NewFile
            | MenuCmd::Trash
            | MenuCmd::ThrowToTrash
            | MenuCmd::Delete
            | MenuCmd::Share
            | MenuCmd::SendViaKdeConnect
            | MenuCmd::AddToDrawer
            | MenuCmd::OpenTerminal
            | MenuCmd::OpenWith
            | MenuCmd::SetDefaultApp
            | MenuCmd::FindDuplicates
            | MenuCmd::EditFolder
            | MenuCmd::CustomizeFolder
            | MenuCmd::Properties
            | MenuCmd::CompressMenu
            | MenuCmd::CompressFormat(_)
            | MenuCmd::CompressCustom
    )
}

/// Run one menu entry bound to an explicit target path (a sidebar Favorites
/// row), or to the file view's cursor entry when the target is `None`.
pub(super) fn run_menu_cmd_on(
    s: &mut AppState,
    cmd: MenuCmd,
    target: Option<&Path>,
    arg: Option<&str>,
    tx: &mut Tx,
) {
    if target.is_none() && needs_disk(cmd) {
        // Open With inside a Secret Folder is not a write: the chosen
        // application launches on the verified cache copy (see
        // `launch_with_app`), so it must not hit the read-only refusal
        // that tells the user to decrypt permanently.
        let secret_allows = matches!(cmd, MenuCmd::OpenWith | MenuCmd::SetDefaultApp);
        if s.refuse_in_archive() || (!secret_allows && s.refuse_in_secret()) {
            return;
        }
    }
    match cmd {
        MenuCmd::Filter(command) => command.run(s, arg, tx),
        MenuCmd::Shortcut(action) => {
            run_shortcut_action(s, action, tx);
        }
        MenuCmd::None => {}
        MenuCmd::Open => {
            // Every selected entry opens: the first folder navigates the
            // active pane, further folders get new tabs, files launch.
            let paths = match target {
                Some(path) => vec![path.to_path_buf()],
                None => {
                    let selected = s.selection_in_order();
                    if selected.is_empty() {
                        cursor_path(s).into_iter().collect()
                    } else {
                        selected
                    }
                }
            };
            let Some(pane) = s.active_pane_id() else {
                return;
            };
            if s.is_picker() {
                // One step: enter a folder, or choose the selection.
                if let Some(path) = paths.into_iter().next() {
                    if s.entry_kind(&path) == Some(cajonera_core::EntryKind::Dir) {
                        s.open_path(pane, path, true);
                    } else {
                        crate::picker::activate_file(s, path);
                    }
                }
                return;
            }
            // Resolved first: opening one of them changes what the pane shows.
            let paths: Vec<_> = paths
                .into_iter()
                .map(|path| {
                    let is_dir = s.entry_kind(&path) == Some(cajonera_core::EntryKind::Dir);
                    let place = s.place_of(pane, &path, is_dir);
                    (path, is_dir, place)
                })
                .collect();
            let (places, files): (Vec<_>, Vec<_>) =
                paths.into_iter().partition(|(.., place)| place.is_some());
            for (path, is_dir, _) in files {
                s.open_item(pane, &path, is_dir);
            }
            for (index, (path, is_dir, place)) in places.into_iter().enumerate() {
                match place {
                    Some(place) if index > 0 => open_in_new_tab(s, place),
                    _ => {
                        s.open_item(pane, &path, is_dir);
                    }
                }
            }
        }
        MenuCmd::OpenTab => {
            if let (Some(pane), Some(path)) = (s.active_pane_id(), cursor_path(s)) {
                let is_dir = s.entry_kind(&path) == Some(cajonera_core::EntryKind::Dir);
                if let Some(place) = s.place_of(pane, &path, is_dir) {
                    open_in_new_tab(s, place);
                }
            }
        }
        MenuCmd::SecretEncrypt | MenuCmd::SecretDecrypt => {
            let Some(path) = target
                .map(std::path::Path::to_path_buf)
                .or_else(|| cursor_path(s))
            else {
                return;
            };
            if !super::secret::is_set_up() {
                super::preferences::open_at(s, true, super::preferences::SettingsTab::Security);
                s.push_toast(cajonera_core::ToastLevel::Info, t("secret.setup_required"));
                return;
            }
            let kind = if cmd == MenuCmd::SecretEncrypt {
                super::secret::SecretOpKind::Encrypt
            } else {
                super::secret::SecretOpKind::Decrypt
            };
            s.shell.overlays.secret_op = Some(super::secret::SecretOpDialog {
                kind,
                path,
                password: super::network_connect::secure_text_edit(),
                error: None,
                show_password: false,
            });
            tx.focus_when_shown("secret-op/password", true);
        }
        MenuCmd::SecretOpenNow => {
            let Some(path) = target
                .map(std::path::Path::to_path_buf)
                .or_else(|| cursor_path(s))
            else {
                return;
            };
            if !super::secret::is_set_up() {
                super::preferences::open_at(s, true, super::preferences::SettingsTab::Security);
                s.push_toast(cajonera_core::ToastLevel::Info, t("secret.setup_required"));
                return;
            }
            // Same window, new tab; the current tab is left unchanged.
            open_in_new_tab(s, cajonera_core::nav::Location::in_secret(path.clone(), ""));
            if let Some(pane) = s.active_pane_id() {
                s.secret_prompts
                    .insert(pane, super::secret::SecretPrompt::new(path));
                tx.focus_when_shown(format!("secret-unlock/password-{}", pane.0), true);
            }
        }
        MenuCmd::SecretLock => {
            let pane = arg
                .and_then(|arg| arg.parse::<u32>().ok())
                .and_then(|number| {
                    s.workspace
                        .find_tab(cajonera_core::TabId(number))
                        .map(|(_, _, tab)| tab.pane.id)
                })
                .or_else(|| s.active_pane_id());
            if let Some(pane) = pane {
                s.send(Command::SecretLock { pane });
            }
        }
        MenuCmd::Copy => {
            publish_files(s, tx, false);
        }
        MenuCmd::Duplicate => {
            s.duplicate_selection();
        }
        MenuCmd::CopyPath => {
            if let Some(text) = super::copy_as::plain(s) {
                tx.copy(text);
            }
        }
        MenuCmd::CopyPathMenu => {
            let menu = super::copy_as::menu(s, target, arg);
            if !menu.items.is_empty() {
                let overlays = &s.shell.overlays;
                let point = overlays.menu_point;
                let trigger = overlays.menu_trigger.clone();
                let trigger = trigger.unwrap_or_else(|| file_view_key(s));
                open_command_menu(s, menu, point, trigger, tx);
            }
        }
        MenuCmd::CopyAs(format) => {
            if let Some(text) = super::copy_as::text(s, format, target, arg) {
                tx.copy(text);
            }
        }
        MenuCmd::AddToDrawer => crate::drawer::add_selection(s, tx),
        MenuCmd::Cut => {
            publish_files(s, tx, true);
        }
        MenuCmd::Paste => {
            paste_files(s, tx);
        }
        MenuCmd::Rename => open_rename_dialog(s, tx),
        MenuCmd::Share => {
            #[cfg(windows)]
            {
                let paths = match target {
                    Some(path) => vec![path.to_path_buf()],
                    None => s.selection_in_order(),
                };
                if !paths.is_empty()
                    && let Err(error) = cajonera_winshare::share_paths(&paths)
                {
                    s.push_toast(
                        ToastLevel::Error,
                        t_args("ops.share_failed", &[("error", error.to_string())]),
                    );
                }
            }
            #[cfg(not(windows))]
            {
                s.push_toast(ToastLevel::Warning, t("ops.share_unavailable"));
            }
        }
        MenuCmd::SendViaKdeConnect => {
            let paths = super::kdeconnect::sendable_paths(s, target);
            super::kdeconnect::start_picker(s, paths);
        }
        MenuCmd::SendViaKdeConnectTo => {
            if let Some(device_id) = arg {
                super::kdeconnect::send_to(s, device_id);
            }
        }
        MenuCmd::KdeConnectOpenDevice => {
            if let Some(device_id) = arg {
                super::kdeconnect::activate_sidebar_row(s, device_id);
            }
        }
        MenuCmd::KdeConnectMountDevice => {
            if let Some(device_id) = arg {
                super::kdeconnect::mount_device(s, device_id, false);
            }
        }
        MenuCmd::KdeConnectUnmountDevice => {
            if let Some(device_id) = arg {
                super::kdeconnect::unmount_device(s, device_id);
            }
        }
        MenuCmd::Trash => {
            request_trash(s);
        }
        MenuCmd::ThrowToTrash => {
            let press = tx.press_point().map(|p| [p.window_x, p.window_y]);
            let selection = s.selection_in_order();
            let source = s
                .throw
                .source
                .take()
                .filter(|p| selection.contains(p))
                .or_else(|| cursor_path(s).filter(|p| selection.contains(p)))
                .or_else(|| selection.first().cloned());
            if let Some(path) = source {
                let key = files::throw_icon_key(&path);
                s.throw.source = Some(path);
                tx.read_layout(key, move |s: &mut AppState, rect, _| {
                    s.begin_throw_to_trash(press, rect)
                });
            }
        }
        MenuCmd::Delete => request_delete(s),
        MenuCmd::NewFolder => open_name_dialog(s, NameKind::NewFolder, tx),
        MenuCmd::NewFile => open_name_dialog(s, NameKind::NewFile, tx),
        MenuCmd::SelectAll => {
            let (files, entries) = s.split_mut();
            files.selection.select_all(entries);
        }
        MenuCmd::DeselectAll => {
            s.files_pane_mut().files_mut().selection.none();
        }
        MenuCmd::ToggleHidden => s.toggle_show_hidden(),
        MenuCmd::OpenTerminal => {
            let dir = target.map(Path::to_path_buf).or_else(|| cursor_path(s));
            open_terminal_at(s, dir.as_deref());
        }
        MenuCmd::RunCustomAction => {
            if let Some(id) = arg {
                super::custom_actions::run(s, id);
            }
        }
        MenuCmd::Refresh => s.reload(),
        MenuCmd::FindDuplicates => {
            let folder = match target {
                Some(path) => Some(path.to_path_buf()),
                None => s
                    .selection_in_order()
                    .into_iter()
                    .next()
                    .or_else(|| s.active_folder().map(Path::to_path_buf)),
            };
            if let Some(folder) = folder {
                super::clean::duplicates::open_in(s, folder);
            }
        }
        MenuCmd::DiskUsageMap => {
            // The command bar runs this with a file selected too: then it is the open folder.
            let selected = s
                .selection_in_order()
                .into_iter()
                .next()
                .filter(|path| s.entry_kind(path).is_some_and(|kind| kind.is_dir()));
            match target.map(Path::to_path_buf).or(selected) {
                Some(folder) => super::clean::disk_usage::open_in(s, folder),
                None => super::clean::disk_usage::open_for_active(s),
            }
        }
        MenuCmd::ClearClipboard => s.clear_clipboard(),
        MenuCmd::NewSidebarSection => {
            super::sidebar_sections::open_new_section_dialog(s, tx);
        }
        MenuCmd::RenameSidebarSection => {
            if let Some(raw) = arg {
                super::sidebar_sections::open_rename_section_dialog(s, raw.to_owned(), tx);
            }
        }
        MenuCmd::DeleteSidebarSection => {
            if let Some(raw) = arg {
                super::sidebar_sections::request_delete_section(s, raw);
            }
        }
        MenuCmd::MoveSidebarSectionUp => {
            if let Some(view_id) = arg {
                super::sidebar_sections::move_in_zone(s, view_id, -1);
            }
        }
        MenuCmd::MoveSidebarSectionDown => {
            if let Some(view_id) = arg {
                super::sidebar_sections::move_in_zone(s, view_id, 1);
            }
        }
        MenuCmd::MoveSectionToBottom => {
            if let Some(view_id) = arg {
                super::sidebar_sections::move_to_bottom(s, view_id);
            }
        }
        MenuCmd::MoveSectionToTop => {
            if let Some(view_id) = arg {
                super::sidebar_sections::move_to_top(s, view_id);
            }
        }
        MenuCmd::HideSidebarSection => {
            if let Some(view_id) = arg {
                super::sidebar_sections::set_view_hidden(s, view_id, true);
            }
        }
        MenuCmd::HideCapacityBar => {
            super::sidebar_sections::set_show_capacity(s, false);
        }
        MenuCmd::SidebarProperties => {
            super::sidebar_sections::open_sidebar_properties(s, arg.map(str::to_owned), tx);
        }
        MenuCmd::ToggleSectionFolder => {
            if let (Some(raw), Some(path)) = (
                arg,
                target.map(Path::to_path_buf).or_else(|| cursor_path(s)),
            ) {
                super::sidebar_sections::toggle_folder(s, raw, &path);
            }
        }
        MenuCmd::RemoveSectionFolder => {
            if let (Some(raw), Some(path)) = (arg, target) {
                super::sidebar_sections::remove_folder(s, raw, path);
            }
        }
        MenuCmd::RenameSidebarAlias => {
            if let Some(path) = target {
                super::sidebar_sections::open_rename_alias_dialog(s, path.to_path_buf(), tx);
            }
        }
        MenuCmd::EditFolder => {
            if let Some(path) = target.map(Path::to_path_buf).or_else(|| cursor_path(s)) {
                let edit_alias =
                    arg == Some("alias") || super::sidebar_sections::is_folder_pinned(s, &path);
                super::sidebar_sections::open_edit_folder_dialog(s, path, edit_alias, tx);
            }
        }
        MenuCmd::HideDevice => {
            if let Some(key) = arg {
                super::sidebar_sections::hide_device(s, key);
            }
        }
        MenuCmd::UnhideDevice => {
            if let Some(key) = arg {
                super::sidebar_sections::unhide_device(s, key);
            }
        }
        MenuCmd::OpenTarget => {
            if let Some(path) = target {
                s.navigate(path.display().to_string());
            }
        }
        MenuCmd::OpenWith => {
            if let Some(path) = target.map(Path::to_path_buf).or_else(|| cursor_path(s)) {
                // Windows has no candidate list of its own here: route
                // Secret Folder files straight to the cache launch.
                #[cfg(windows)]
                if super::secret::try_secret_open_with(s, &path, String::new(), false) {
                    return;
                }
                start_open_with(s, path, false);
            }
        }
        MenuCmd::SetDefaultApp => {
            if let Some(path) = target.map(Path::to_path_buf).or_else(|| cursor_path(s)) {
                #[cfg(windows)]
                if super::secret::try_secret_open_with(s, &path, String::new(), true) {
                    return;
                }
                start_open_with(s, path, true);
            }
        }
        MenuCmd::OpenWithApp | MenuCmd::SetDefaultAndOpen => {
            if let (Some(path), Some(desktop_id)) = (target, arg) {
                let set_default = cmd == MenuCmd::SetDefaultAndOpen;
                launch_with_app(s, path.to_path_buf(), desktop_id.to_owned(), set_default);
            }
        }
        MenuCmd::CustomizeFolder => {
            let path = target
                .map(Path::to_path_buf)
                .or_else(|| {
                    (!s.selection_in_order().is_empty())
                        .then(|| cursor_path(s))
                        .flatten()
                })
                .or_else(|| s.active_folder().map(Path::to_path_buf));
            if let Some(path) = path {
                super::properties::open_folder_appearance(s, path);
                tx.request_poll();
            }
        }
        MenuCmd::ChangeIcon => {
            let owned_path = target.map(Path::to_path_buf).or_else(|| cursor_path(s));
            let key = arg.map(str::to_owned).or_else(|| {
                owned_path
                    .as_deref()
                    .and_then(super::icon_overrides::favorite_icon_key)
            });
            match key {
                Some(key) => super::icon_overrides::open_change_icon(s, key),
                None => s.set_status(t("ops.icon_invalid")),
            }
        }
        MenuCmd::ResetIcon => {
            let owned_path = target.map(Path::to_path_buf).or_else(|| cursor_path(s));
            let key = arg.map(str::to_owned).or_else(|| {
                owned_path
                    .as_deref()
                    .and_then(super::icon_overrides::favorite_icon_key)
            });
            if let Some(key) = key {
                super::icon_overrides::reset_icon(s, &key);
            }
        }
        MenuCmd::VolumeProperties => {
            if let Some(path) = target {
                super::properties::open_volume(s, path);
            }
        }
        MenuCmd::Properties => {
            let targets = match target {
                Some(path) => vec![path.to_path_buf()],
                None => {
                    let mut paths = s.selection_in_order();
                    if paths.is_empty()
                        && let Some(folder) = s.active_folder()
                    {
                        paths.push(folder.to_path_buf());
                    }
                    paths
                }
            };
            super::properties::open_properties(s, targets);
            tx.request_poll();
        }
        MenuCmd::CopyTargetPath => {
            if let Some(path) = target {
                tx.copy(path.display().to_string());
            }
        }
        MenuCmd::OpenTargetInNewTab => {
            if let Some(path) = target {
                open_in_new_tab(s, path.to_path_buf());
            }
        }
        MenuCmd::CloseTab => {
            if let Some(id) = arg {
                s.close_tab(id.to_owned());
            }
        }
        MenuCmd::CloseOtherTabs => {
            if let Some(id) = arg {
                s.close_other_tabs(id);
            }
        }
        MenuCmd::CloseTabsRight => {
            if let Some(id) = arg {
                s.close_tabs_right(id);
            }
        }
        MenuCmd::DuplicateTab => {
            if let Some(id) = arg {
                s.duplicate_tab(id);
            }
        }
        MenuCmd::ReopenTab => {
            s.reopen_closed_tab();
        }
        MenuCmd::MoveTabLeft | MenuCmd::MoveTabRight => {
            if let Some(id) = arg {
                tabs::move_one(s, id, cmd == MenuCmd::MoveTabRight, tx);
            }
        }
        MenuCmd::DetachTab => {
            if let Some(id) = arg.and_then(|id| id.parse().ok()) {
                crate::windows::detach(s, cajonera_core::TabId(id));
            }
        }
        MenuCmd::DockTabRight | MenuCmd::DockTabDown => {
            if let Some(id) = arg {
                let side = if cmd == MenuCmd::DockTabRight {
                    cajonera_core::session::DockSide::Right
                } else {
                    cajonera_core::session::DockSide::Bottom
                };
                tabs::dock_tab_from_menu(s, id, side, tx);
            }
        }
        MenuCmd::MountDevice => {
            let source = target.and_then(|mount| {
                s.volumes
                    .iter()
                    .find(|volume| volume.mount_point == mount)
                    .and_then(|volume| volume.source.clone())
            });
            match source {
                Some(source) => super::devices::start_blocking_job(
                    s,
                    super::BlockingKind::MountAction,
                    move || {
                        cajonera_core::mounts::mount(&source.display().to_string())
                            .map_err(|error| error.to_string())
                    },
                ),
                None => s.set_status(t("ops.device_unavailable")),
            }
        }
        MenuCmd::UnmountDevice => {
            if let Some(mount) = target {
                super::devices::request_unmount(s, mount.to_path_buf());
            }
        }
        MenuCmd::DisconnectNetwork => {
            if let Some(mount) = target {
                super::network_connect::disconnect_mount(s, mount.to_path_buf());
            }
        }
        MenuCmd::EjectDevice => {
            if let (Some(mount), Some(source)) = (target, arg) {
                super::devices::request_eject(s, mount, PathBuf::from(source));
            }
        }
        MenuCmd::AddBookmark => {
            if let Some(col) = arg {
                s.bookmarks.selected_collection = Some(col.to_owned());
            }
            super::bookmarks::open_add_dialog(s);
        }
        MenuCmd::NewBookmarkCollection => {
            super::bookmarks::open_new_collection_dialog(s);
        }
        MenuCmd::RenameBookmarkCollection => {
            if let Some(name) = arg {
                super::bookmarks::open_rename_collection_dialog(s, name.to_owned());
            }
        }
        MenuCmd::DeleteBookmarkCollection => {
            if let Some(name) = arg {
                super::bookmarks::delete_collection(s, name);
            }
        }
        MenuCmd::TrashRestore => {
            if let Some(index) = arg.and_then(|v| v.parse::<usize>().ok()) {
                super::trash::restore(s, index);
            }
        }
        MenuCmd::TrashReveal => {
            if let Some(index) = arg.and_then(|v| v.parse::<usize>().ok()) {
                super::trash::reveal(s, index);
            }
        }
        MenuCmd::TrashOpenFinder => {
            super::trash::open_in_finder(s);
        }
        MenuCmd::TrashDelete => {
            if let Some(index) = match arg {
                Some(index) => index.parse::<usize>().ok(),
                None => super::trash::selected_index(s),
            } {
                super::trash::request_delete(s, index);
            }
        }
        MenuCmd::TrashEmpty => {
            super::trash::request_empty(s);
        }
        MenuCmd::TrashReload => {
            super::trash::reload(s);
        }
        MenuCmd::CompressMenu => {
            let point = s.shell.overlays.menu_point;
            let menu = super::archive::compress_menu();
            open_command_menu(s, menu, point, file_view_key(s), tx);
        }
        MenuCmd::CompressFormat(format) => {
            let sources = s.selection_in_order();
            super::archive::compress_quick(s, sources, format);
        }
        MenuCmd::CompressCustom => {
            let sources = s.selection_in_order();
            super::archive::open_compress_dialog(s, sources, tx);
        }
        MenuCmd::ExtractHere => {
            if let Some((archive, entries)) = super::archive::extraction_source(s, target) {
                super::archive::extract_here(s, archive, entries);
            }
        }
        MenuCmd::ExtractTo => {
            if let Some((archive, entries)) = super::archive::extraction_source(s, target) {
                super::archive::extract_to(s, archive, entries);
            }
        }
        MenuCmd::CommandMenu(menu) => super::command_bar::open_menu(s, menu, tx),
        MenuCmd::CustomizeToolbar => super::toolbar_editor::open(s, tx),
        MenuCmd::RemoveToolbarItem => {
            if let Some(id) = arg {
                super::command_bar::remove_item(s, id, tx);
            }
        }
        MenuCmd::ToggleToolbarLabel => {
            if let Some(id) = arg {
                super::command_bar::toggle_label(s, id);
            }
        }
        MenuCmd::ToggleTag => {
            if let Some(tag_id) = arg {
                let paths = match target {
                    Some(path) => vec![path.to_path_buf()],
                    None => {
                        let selected = s.selection_in_order();
                        if selected.is_empty() {
                            cursor_path(s).into_iter().collect()
                        } else {
                            selected
                        }
                    }
                };
                super::tags::toggle_tag_on_paths(s, &paths, tag_id);
            }
        }
        MenuCmd::OpenTagsMenu => {
            let point = s.shell.overlays.menu_point;
            super::tags::open_assign_menu(s, point, file_view_key(s), tx);
        }
        MenuCmd::ManageTags => {
            super::preferences::launch_tab(s, tx, super::preferences::SettingsTab::Tags);
        }
        MenuCmd::ViewTag => {
            if let Some(tag_id) = arg {
                super::tags::activate_tag_row(
                    s,
                    &format!("{}{tag_id}", super::tags::ROW_TAG_PREFIX),
                );
            }
        }
        MenuCmd::DeleteTag => {
            if let Some(tag_id) = arg {
                super::tags::delete_tag(s, tag_id);
            }
        }
        MenuCmd::RemoveRecent => {
            if let Some(path) = target {
                super::tags::remove_recent(s, path);
            }
        }
        MenuCmd::FolderView(FolderViewCmd::Menu) => {
            let point = s.shell.overlays.menu_point;
            open_folder_view_menu(s, point, file_view_key(s), tx);
        }
        MenuCmd::FolderView(cmd) => crate::folder_views::run(s, cmd),
        MenuCmd::TogglePin
        | MenuCmd::PinEarlier
        | MenuCmd::PinLater
        | MenuCmd::HomeBlockUp
        | MenuCmd::HomeBlockDown
        | MenuCmd::HomeToggleBlock
        | MenuCmd::ClearRecentFolders
        | MenuCmd::ClearRecentFiles
        | MenuCmd::RemoveRecentFile
        | MenuCmd::OpenTargetFile
        | MenuCmd::OpenLayout
        | MenuCmd::OpenLayoutInNewTab => home::run_menu_cmd(s, cmd, target, arg, tx),
        MenuCmd::ToggleCalculateFolderSizes => {
            if s.folder_sizes.calculating_all() {
                s.folder_sizes.cancel_all();
            } else if let Some(pane) = s.active_pane_id() {
                let paths: Vec<_> = s
                    .files
                    .get(&pane)
                    .into_iter()
                    .flat_map(|files| files.entries())
                    .filter(|entry| entry.kind.is_dir())
                    .map(|entry| entry.path())
                    .collect();
                s.folder_sizes.request_all(paths);
            }
        }
        MenuCmd::SortBy(by) => {
            if s.trash.open {
                super::trash::set_sort_by(s, by);
                return;
            }
            if let Some(pane) = s.active_pane_id() {
                let mut sort = s
                    .files
                    .get(&pane)
                    .map(|files| files.sort())
                    .unwrap_or_default();
                sort.by = by;
                s.request_sort(pane, sort);
            }
        }
        MenuCmd::SortReverse(reverse) => {
            if s.trash.open {
                super::trash::set_sort_reverse(s, reverse);
                return;
            }
            if let Some(pane) = s.active_pane_id() {
                let mut sort = s
                    .files
                    .get(&pane)
                    .map(|files| files.sort())
                    .unwrap_or_default();
                sort.reverse = reverse;
                s.request_sort(pane, sort);
            }
        }
    }
}

/// Load "Open with" candidates on a worker; `set_default` selects the
/// variant whose choice also records the chosen app as the default.
#[cfg(windows)]
fn start_open_with(s: &mut AppState, path: PathBuf, set_default: bool) {
    super::devices::start_blocking_job(s, super::BlockingKind::OpenWith, move || {
        cajonera_core::properties::windows_open_with(&path, set_default).map_err(|e| e.to_string())
    });
}

#[cfg(windows)]
fn launch_with_app(s: &mut AppState, path: PathBuf, id: String, set_default: bool) {
    if super::secret::try_secret_open_with(s, &path, id, set_default) {
        return;
    }
    start_open_with(s, path, set_default);
}

/// The applications that open the cursor file, for the menu's search. Windows has its
/// own dialog instead of a list.
#[cfg(windows)]
pub(super) fn load_open_with(_: &AppState) -> Option<(PathBuf, AppList)> {
    None
}

#[cfg(unix)]
pub(super) fn load_open_with(s: &AppState) -> Option<(PathBuf, AppList)> {
    let path = cursor_path(s)?;
    let list = spawn_open_with(s, mime_of(s, &path)).ok()?;
    Some((path, list))
}

/// Worker reply with the (desktop id, name) of each application.
pub(super) type AppList = rune::task::Reply<Vec<(String, String)>>;

#[cfg(unix)]
fn spawn_open_with(s: &AppState, mime: String) -> std::io::Result<AppList> {
    rune::task::spawn_reply("open-with-load", s.wake.clone(), move || {
        let apps = cajonera_core::desktop::DesktopApps::load();
        apps.open_with_candidates(&mime)
            .iter()
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect::<Vec<_>>()
    })
}

#[cfg(unix)]
fn start_open_with(s: &mut AppState, path: PathBuf, set_default: bool) {
    let mime = mime_of(s, &path);
    s.open_with_set_default = set_default;
    s.open_with_anchor = Some((
        s.shell.overlays.menu_point,
        s.shell.overlays.menu_trigger.take(),
    ));
    match spawn_open_with(s, mime.clone()) {
        Ok(task) => s.open_with_job = Some((path, mime, task)),
        Err(error) => {
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    }
}

/// MIME essence of `path` from the listing entry when known, else by extension.
#[cfg(unix)]
fn mime_of(s: &AppState, path: &Path) -> String {
    if let Some(files) = s.files_pane()
        && let Some(entry) = files.entries().iter().find(|entry| entry.path() == path)
        && let Some(mime) = &entry.mime
    {
        return mime.mime.to_string();
    }
    mime_guess::from_path(path)
        .first()
        .map(|mime| mime.essence_str().to_owned())
        .unwrap_or_else(|| "application/octet-stream".to_owned())
}

/// Open `path` with the application `desktop_id` on a worker, optionally
/// recording it as the default for its MIME type first (core `mimeapps`).
#[cfg(unix)]
fn launch_with_app(s: &mut AppState, path: PathBuf, desktop_id: String, set_default: bool) {
    // Secret Folder files launch their chosen application on the
    // verified cache copy, never on the encrypted source path.
    if super::secret::try_secret_open_with(s, &path, desktop_id.clone(), set_default) {
        return;
    }
    let mime = mime_of(s, &path);
    let config_home = s
        .paths
        .as_ref()
        .and_then(|paths| paths.config_dir().parent().map(Path::to_path_buf));
    let kind = if set_default {
        super::BlockingKind::SetDefault
    } else {
        super::BlockingKind::OpenWith
    };
    super::devices::start_blocking_job(s, kind, move || {
        let apps = cajonera_core::desktop::DesktopApps::load();
        let entry = apps
            .by_id(&desktop_id)
            .cloned()
            .ok_or_else(|| format!("{desktop_id}: not found"))?;
        if set_default && let Some(config_home) = &config_home {
            cajonera_core::desktop::mimeapps::set_default_application(
                &mime,
                entry.desktop_id(),
                config_home,
            )
            .map_err(|error| error.to_string())?;
        }
        let uri = file_uri(&path);
        let argv = apps
            .entry_argv(&entry, &[&uri])
            .map_err(|error| error.to_string())?;
        cajonera_core::desktop::launch_entry(&entry, &argv).map_err(|error| error.to_string())?;
        Ok(())
    });
}

/// Absolute `file://` URI with percent-encoding (same rule as core launch).
#[cfg(unix)]
fn file_uri(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.to_string_lossy();
    let mut uri = String::from("file://");
    for byte in text.bytes() {
        match byte {
            b'/' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(byte as char)
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}
/// Open a folder or an archive in a tab, mirroring AppState::new_tab for a given path.
pub(crate) fn open_in_new_tab(s: &mut AppState, place: impl Into<cajonera_core::nav::Location>) {
    let view = s.default_view();
    s.workspace.open_tab(place, view);
    s.mark_session_dirty();
    s.sync_shell();
    s.activate_visible_panes();
}

pub(super) fn open_rename_dialog(s: &mut AppState, tx: &mut Tx) {
    let selection = s.selection_in_order();
    if selection.len() > 1 {
        super::batch_rename::open(s, tx);
        return;
    }
    let Some(entry) = s.selected_entry() else {
        return;
    };
    let path = entry.path();
    let folder = entry.kind.is_dir();
    rename_path(s, path, folder, tx);
}
pub(super) fn rename_path(s: &mut AppState, path: PathBuf, folder: bool, tx: &mut Tx) {
    s.click_rename = None;
    let text = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let end = if folder {
        text.len()
    } else {
        Path::new(&text)
            .file_stem()
            .map_or(text.len(), |stem| stem.len())
    };
    let mut edit = rune::TextEdit::new(text);
    // Keep the viewport on the first line when selecting a wrapped grid name.
    if s.files_pane()
        .is_some_and(|p| p.mode() == cajonera_core::ViewMode::Grid)
    {
        edit.set_selection(end, 0);
        s.files_mut().grid.rename_height = 0.;
    } else {
        edit.set_selection(0, end);
    }
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::Rename(path),
        text: edit,
        ..NameDialog::default()
    });
    tx.focus_when_shown("name-dialog/field", true);
}

pub(super) fn open_name_dialog(s: &mut AppState, kind: NameKind, tx: &mut Tx) {
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind,
        ..NameDialog::default()
    });
    tx.focus_when_shown("name-dialog/field", true);
}

pub(super) fn commit_name_dialog(s: &mut AppState, tx: &mut Tx) {
    // Apply any already-finished dialog image normalization before reading the dialog state.
    super::icon_overrides::poll_icon_job(s);
    let Some(dialog) = s.shell.overlays.name_dialog.clone() else {
        return;
    };
    let name = dialog.text.text.trim().to_owned();
    if let NameKind::Filter(mode, ..) = dialog.kind {
        super::filter_dialog::commit(s, mode, &name, tx);
        return;
    }
    if let NameKind::RenameSidebarAlias(path) = dialog.kind {
        super::sidebar_sections::set_alias(s, &path, (!name.is_empty()).then_some(name.as_str()));
        s.shell.overlays.name_dialog = None;
        focus_file_view(s, tx);
        return;
    }
    if let NameKind::EditFolder { path, edit_alias } = dialog.kind {
        if edit_alias {
            super::sidebar_sections::set_alias(
                s,
                &path,
                (!name.is_empty()).then_some(name.as_str()),
            );
        }
        let style_changed = super::icon_overrides::folder::apply_style(
            s,
            &path,
            dialog.color.as_deref(),
            dialog.icon.as_deref(),
        );
        let image_changed = super::icon_overrides::favorite_icon_key(&path).is_some_and(|key| {
            super::icon_overrides::apply_file_or_reset(s, &key, dialog.custom_image_file.as_deref())
        });
        if style_changed && !image_changed {
            super::sidebar_sections::rebuild_sections(s);
        }
        super::icon_overrides::cancel_dialog_image_job(s);
        super::icon_overrides::cleanup_unreferenced_files(s, &dialog.staged_images);
        s.shell.overlays.name_dialog = None;
        focus_file_view(s, tx);
        return;
    }
    if matches!(
        dialog.kind,
        NameKind::NewSidebarSection | NameKind::RenameSidebarSection(_)
    ) {
        if name.is_empty() || name.contains('\0') {
            s.set_status(t_args("ops.invalid_name", &[("name", name)]));
            return;
        }
        match dialog.kind {
            NameKind::NewSidebarSection => {
                if let Some(id) = super::sidebar_sections::create_section_with_style(
                    s,
                    &name,
                    dialog.icon.as_deref(),
                    dialog.color.as_deref(),
                ) && dialog.custom_image_file.is_some()
                    && let Some(key) = super::icon_overrides::section_icon_key(
                        &super::sidebar_sections::view_id(&id),
                    )
                {
                    super::icon_overrides::apply_file_or_reset(
                        s,
                        &key,
                        dialog.custom_image_file.as_deref(),
                    );
                }
            }
            NameKind::RenameSidebarSection(id) => {
                super::sidebar_sections::update_section_with_color(
                    s,
                    &id,
                    &name,
                    dialog.icon.as_deref(),
                    dialog.color.as_deref(),
                );
                if let Some(key) =
                    super::icon_overrides::section_icon_key(&super::sidebar_sections::view_id(&id))
                {
                    super::icon_overrides::apply_file_or_reset(
                        s,
                        &key,
                        dialog.custom_image_file.as_deref(),
                    );
                }
            }
            _ => unreachable!(),
        }
        super::icon_overrides::cancel_dialog_image_job(s);
        super::icon_overrides::cleanup_unreferenced_files(s, &dialog.staged_images);
        s.shell.overlays.name_dialog = None;
        focus_file_view(s, tx);
        return;
    }
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0', '\n', '\r'])
    {
        s.set_status(t_args("ops.invalid_name", &[("name", name)]));
        return;
    }
    match dialog.kind {
        NameKind::Rename(path) => {
            if s.rename_entry(&path, &name).is_none()
                && path
                    .file_name()
                    .is_some_and(|current| current == name.as_str())
            {
                // Unchanged name: nothing to do, close silently.
            }
        }
        NameKind::NewFolder => {
            s.create_folder(&name);
        }
        NameKind::NewFile => {
            s.create_file(&name);
        }
        NameKind::NewSidebarSection
        | NameKind::RenameSidebarSection(_)
        | NameKind::Filter(..)
        | NameKind::RenameSidebarAlias(_)
        | NameKind::EditFolder { .. } => unreachable!(),
    }
    s.shell.overlays.name_dialog = None;
    focus_file_view(s, tx);
}

/// Move the selection to the Trash, asking first when `operations.confirm_trash` is enabled.
pub(super) fn request_trash(s: &mut AppState) {
    if !s.confirm_trash() {
        s.trash_selection();
        return;
    }
    let targets = s.selection_in_order();
    let count = targets.len();
    if count == 0 {
        return;
    }
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t("trash.confirm_title"),
        message: i18n::plural("trash.confirm_message", count as u64),
        confirm: t("ops.trash"),
        action: ConfirmCmd::TrashSelection,
        targets,
        arg: None,
        admin_request: None,
    });
}

/// Permanent delete always asks first; trash is the default Delete action.
pub(super) fn request_delete(s: &mut AppState) {
    let targets = s.selection_in_order();
    let count = targets.len();
    if count == 0 {
        return;
    }
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t("delete.title"),
        message: i18n::plural("delete.message", count as u64),
        confirm: t("delete.confirm"),
        action: ConfirmCmd::DeleteSelection,
        targets,
        arg: None,
        admin_request: None,
    });
}

/// Open a terminal in the active pane's directory through the core's real terminal
/// module (detect + spawn with the directory as cwd). No terminal is faked: when
/// none is installed a message says so and leads to the setting.
pub(crate) fn open_terminal(s: &mut AppState) {
    if s.refuse_in_archive() || s.refuse_in_secret() {
        return;
    }
    open_terminal_at(s, None);
}

/// Open a terminal in `dir` (a folder itself, or a file's parent), falling
/// back to the active pane's directory when `target` is `None`.
///
/// Detection (scanning `PATH`), optional target stat, and process spawning run
/// off the UI thread so the Rune thread never blocks on filesystem I/O.
pub(super) fn open_terminal_at(s: &mut AppState, target: Option<&Path>) {
    let pane_dir = s.active_folder().map(Path::to_path_buf);
    let resolved = match target {
        Some(path) => match s.entry_kind(path) {
            Some(kind) if kind.is_dir() => Some((path.to_path_buf(), false)),
            Some(_) => Some((
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| path.to_path_buf()),
                false,
            )),
            // Not in an in-memory listing (e.g. a sidebar entry): let the worker
            // check whether the target is a directory before spawning.
            None => Some((path.to_path_buf(), true)),
        },
        None => pane_dir.map(|dir| (dir, false)),
    };
    let Some((target_path, check_dir)) = resolved else {
        return;
    };
    let configured = s
        .config
        .as_ref()
        .and_then(|config| config.config().navigation.terminal_command())
        .map(str::to_owned);
    let terminal_env = std::env::var("TERMINAL").ok();
    let path_env = std::env::var("PATH").unwrap_or_default();
    match rune::task::spawn_reply("open-terminal", s.wake.clone(), move || {
        let dir = if check_dir && !target_path.is_dir() {
            target_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(target_path)
        } else {
            target_path
        };
        #[cfg(target_os = "macos")]
        if configured.is_none() && terminal_env.is_none() {
            use crate::state::TerminalOutcome;
            return match std::process::Command::new("/usr/bin/open")
                .args(["-b", "com.apple.Terminal"])
                .arg(&dir)
                .status()
            {
                Ok(status) if status.success() => TerminalOutcome::Launched,
                Ok(status) => TerminalOutcome::Failed(status.to_string()),
                Err(error) => TerminalOutcome::Failed(error.to_string()),
            };
        }
        let Some(terminal) = cajonera_core::terminal::detect(
            configured.as_deref(),
            terminal_env.as_deref(),
            &path_env,
        ) else {
            return crate::state::TerminalOutcome::Missing;
        };
        let argv = terminal.argv(&dir);
        match cajonera_core::terminal::spawn(&argv, &dir) {
            Ok(_) => crate::state::TerminalOutcome::Launched,
            Err(error) => crate::state::TerminalOutcome::Failed(error.to_string()),
        }
    }) {
        Ok(task) => s.terminal_job = Some(task),
        Err(error) => s.push_toast(
            ToastLevel::Error,
            format!("{}: {error}", t("ops.open_terminal")),
        ),
    }
}

/// Poll the off-thread terminal launch worker and surface missing/failed feedback.
pub(crate) fn poll_terminal_job(s: &mut AppState) -> bool {
    let Some(mut task) = s.terminal_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.terminal_job = Some(task);
        return false;
    };
    match result {
        Ok(crate::state::TerminalOutcome::Launched) => {}
        Ok(crate::state::TerminalOutcome::Missing) => {
            s.push_toast(ToastLevel::Error, t("integration.terminal_missing"));
            if let Some(toast) = s.shell.overlays.toasts.last_mut() {
                toast.offer_action(super::ToastAction::TerminalSettings);
            }
        }
        Ok(crate::state::TerminalOutcome::Failed(error)) => {
            s.push_toast(
                ToastLevel::Error,
                format!("{}: {error}", t("ops.open_terminal")),
            );
        }
        Err(error) => {
            s.push_toast(
                ToastLevel::Error,
                format!("{}: {error}", t("ops.open_terminal")),
            );
        }
    }
    true
}

/// Whether a modal or transient owns input, so window-level navigation
/// (shortcuts and the extra mouse buttons) must stay out of the way.
fn shortcut_blocked(state: &AppState) -> bool {
    let overlays = &state.shell.overlays;
    state.quick_open.open
        || state.palette.open
        || state.undo.open
        || overlays.name_dialog.is_some()
        || overlays.batch_rename.is_some()
        || overlays.properties.is_some()
        || (overlays.preferences.is_some() && !overlays.window.visible)
        || overlays.confirm.is_some()
        || overlays.op_error_summary.is_some()
        || overlays.network_connect.is_some()
        || overlays.dialog.is_some()
        || overlays.menu.is_some()
        || overlays.layouts_open
        || state.tags.panel.open
        || state.conflict.is_some()
        || !state.archive_passwords.is_empty()
        || state.journal_cleanup_pending
}

/// Extra mouse buttons 8/9 (Back/Forward) pressed anywhere in the window:
/// Back goes back and Forward goes forward in the active pane, like
/// Alt+Left / Alt+Right. Returns true when the button was consumed.
pub(super) fn mouse_nav(state: &mut AppState, button: PointerButton) -> bool {
    let back = match button {
        PointerButton::Back => true,
        PointerButton::Forward => false,
        _ => return false,
    };
    if shortcut_blocked(state) {
        return false;
    }
    if back {
        state.back();
    } else {
        state.forward();
    }
    true
}

/// Mouse Back/Forward pressed inside one pane: the press activates that pane
/// first (like any other press there), then navigates its own history.
pub(super) fn mouse_nav_pane(state: &mut AppState, id: u32, button: PointerButton) -> bool {
    if !matches!(button, PointerButton::Back | PointerButton::Forward) {
        return false;
    }
    activate_pane(state, id);
    mouse_nav(state, button)
}

/// Convert a Rune `KeyEvent` into a platform-independent `KeyChord`, if bindable.
pub(crate) fn chord_from_event(ev: &KeyEvent) -> Option<cajonera_core::config::KeyChord> {
    use cajonera_core::config::{KeyChord, KeyCode, KeyMods};
    let mods = KeyMods {
        ctrl: ev.mods.ctrl || ev.mods.cmd,
        alt: ev.mods.alt,
        shift: ev.mods.shift,
        super_key: ev.mods.logo,
    };
    let key = match &ev.key {
        Key::Command(' ') => KeyCode::Space,
        Key::Command(c) if !c.is_control() => KeyCode::Char(c.to_ascii_lowercase()),
        Key::Text(text) if text == " " => KeyCode::Space,
        Key::Text(text) => {
            let mut chars = text.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || ch.is_control() {
                return None;
            }
            KeyCode::Char(ch.to_ascii_lowercase())
        }
        Key::Function(n) if (1..=24).contains(n) => KeyCode::Function(*n),
        Key::Enter => KeyCode::Enter,
        Key::Backspace => KeyCode::Backspace,
        Key::Delete => KeyCode::Delete,
        Key::Insert => KeyCode::Insert,
        Key::Tab => KeyCode::Tab,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        _ => return None,
    };
    let chord = KeyChord::new(mods, key);
    chord.is_valid_shortcut().then_some(chord)
}

/// What the Layouts popover offers, each with its direct chord.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LayoutChord {
    SplitRight,
    SplitDown,
    ClosePane,
    Preset(cajonera_core::session::LayoutPreset),
}

impl LayoutChord {
    pub(crate) fn action(self) -> cajonera_core::config::ShortcutAction {
        use cajonera_core::config::ShortcutAction as SA;
        use cajonera_core::session::LayoutPreset;
        match self {
            Self::SplitRight => SA::SplitRight,
            Self::SplitDown => SA::SplitDown,
            Self::ClosePane => SA::ClosePane,
            Self::Preset(LayoutPreset::Single) => SA::PresetSingle,
            Self::Preset(LayoutPreset::DualVertical) => SA::PresetDualVertical,
            Self::Preset(LayoutPreset::DualHorizontal) => SA::PresetDualHorizontal,
            Self::Preset(LayoutPreset::ThreePanes) => SA::PresetThree,
            Self::Preset(LayoutPreset::QuadGrid) => SA::PresetQuad,
        }
    }

    fn from_action(action: cajonera_core::config::ShortcutAction) -> Option<Self> {
        use cajonera_core::config::ShortcutAction as SA;
        use cajonera_core::session::LayoutPreset;
        Some(match action {
            SA::SplitRight => Self::SplitRight,
            SA::SplitDown => Self::SplitDown,
            SA::ClosePane => Self::ClosePane,
            SA::PresetSingle => Self::Preset(LayoutPreset::Single),
            SA::PresetDualVertical => Self::Preset(LayoutPreset::DualVertical),
            SA::PresetDualHorizontal => Self::Preset(LayoutPreset::DualHorizontal),
            SA::PresetThree => Self::Preset(LayoutPreset::ThreePanes),
            SA::PresetQuad => Self::Preset(LayoutPreset::QuadGrid),
            _ => return None,
        })
    }

    /// The chord as the popover and the shortcut list spell it.
    pub(crate) fn hint(self, keymap: &cajonera_core::config::ResolvedKeymap) -> String {
        keymap.display(self.action())
    }
}

/// Runs a layout chord, from the window or from the open Layouts popover.
pub(crate) fn layout_chord(state: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(chord) = chord_from_event(ev) else {
        return false;
    };
    let Some(action) = state.keymap.resolve(chord) else {
        return false;
    };
    let Some(layout) = LayoutChord::from_action(action) else {
        return false;
    };
    run_layout_chord(state, layout, tx);
    true
}

fn run_layout_chord(state: &mut AppState, chord: LayoutChord, tx: &mut Tx) {
    use cajonera_core::SplitAxis;
    tx.animated();
    match chord {
        LayoutChord::SplitRight => {
            state.split_pane(SplitAxis::Horizontal);
        }
        LayoutChord::SplitDown => {
            state.split_pane(SplitAxis::Vertical);
        }
        LayoutChord::ClosePane => {
            state.close_active_pane();
        }
        LayoutChord::Preset(preset) => state.apply_layout_preset(preset),
    }
    state.close_layouts();
    focus_file_view(state, tx);
}

/// Window shortcuts handled by the shell key layer.
///
/// Configurable bindings resolve through `state.keymap` (`[keymap.override]`);
/// platform, hardware, home-page, and numeric tab bindings stay fixed.
pub(super) fn shortcut(state: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use cajonera_core::config::ShortcutAction as SA;
    if shortcut_blocked(state) {
        return false;
    }
    #[cfg(target_os = "macos")]
    if ev.mods.cmd
        && ev.mods.shift
        && !ev.mods.ctrl
        && !ev.mods.alt
        && matches!(&ev.key, Key::Command('.' | '>'))
        && (ops_allowed(state, tx)
            || (state.is_picker() && tx.focus_within(crate::picker::SAVE_NAME_KEY)))
    {
        state.toggle_show_hidden();
        return true;
    }
    #[cfg(target_os = "macos")]
    if ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ops_allowed(state, tx) {
        match (&ev.key, ev.mods.shift) {
            (Key::Backspace, false) => {
                run_menu_cmd(state, MenuCmd::Trash, tx);
                return true;
            }
            (Key::Up, false) => {
                state.up();
                return true;
            }
            (Key::Down | Key::Command('o'), false) => {
                run_menu_cmd(state, MenuCmd::Open, tx);
                return true;
            }
            (Key::Command('i'), false) => {
                run_menu_cmd(state, MenuCmd::Properties, tx);
                return true;
            }
            (Key::Command('r'), false) => {
                if let Some(path) = cursor_path(state) {
                    return state.send(cajonera_core::Command::Finder { reveal: Some(path) });
                }
            }
            _ => {}
        }
    }
    if home::shortcut(state, ev, tx) {
        return true;
    }

    // Configurable shortcuts resolved via the active keymap.
    if let Some(chord) = chord_from_event(ev)
        && let Some(action) = state.keymap.resolve(chord)
    {
        let allow_picker_hidden = action == SA::ToggleHidden
            && state.is_picker()
            && tx.focus_within(crate::picker::SAVE_NAME_KEY);
        if action.def().requires_ops && !ops_allowed(state, tx) && !allow_picker_hidden {
            return false;
        }
        if matches!(action, SA::Undo | SA::Redo | SA::UndoHistory) && tx.text_focused() {
            return false;
        }
        return run_shortcut_action(state, action, tx);
    }

    // Fixed hardware, context-menu, and numeric tab bindings.
    let mods = ev.mods;
    match &ev.key {
        Key::Command(c @ '1'..='8') if mods.cmd && !mods.shift && !mods.alt => {
            activate_tab_index(state, *c as usize - '1' as usize, tx);
            true
        }
        Key::Command('9') if mods.cmd && !mods.shift && !mods.alt => {
            activate_tab_index(state, usize::MAX, tx);
            true
        }
        // Some mice (and browser keys on keyboards) send Back/Forward as
        // keys instead of extra mouse buttons, notably under Windows.
        Key::BrowserBack => {
            state.back();
            true
        }
        Key::BrowserForward => {
            state.forward();
            true
        }
        // Let Rune dispatch the focused button's or tab's own secondary press.
        Key::ContextMenu if tx.focus_within("command-bar") || tx.focus_within("tabs") => false,
        Key::Function(10)
            if mods.shift && (tx.focus_within("command-bar") || tx.focus_within("tabs")) =>
        {
            false
        }
        Key::ContextMenu => {
            open_context_menu(state, None, tx);
            true
        }
        Key::Function(10) if mods.shift => {
            open_context_menu(state, None, tx);
            true
        }
        _ => false,
    }
}

fn run_shortcut_action(
    state: &mut AppState,
    action: cajonera_core::config::ShortcutAction,
    tx: &mut Tx,
) -> bool {
    use cajonera_core::UndoDirection;
    use cajonera_core::config::ShortcutAction as SA;

    if let Some(layout) = LayoutChord::from_action(action) {
        run_layout_chord(state, layout, tx);
        return true;
    }

    match action {
        SA::Back => state.back(),
        SA::Forward => state.forward(),
        SA::Up => state.up(),
        SA::Home => {
            if let (Some(pane), Some(home)) = (state.active_pane_id(), state.home.clone()) {
                state.open_path(pane, home, true);
            }
        }
        SA::HomePage => {
            state.go_home_page();
            focus_file_view(state, tx);
        }
        SA::Reload => state.reload(),
        SA::EditLocation => {
            if state
                .shell
                .active_toolbar()
                .is_some_and(|b| b.path.editing.is_none())
            {
                state.toggle_path_edit();
            }
            tx.focus_when_shown("path-field", true);
        }
        SA::Search => {
            tx.focus("toolbar/search", true);
        }
        SA::QuickOpen => super::quick_open::toggle(state, tx),
        SA::CommandPalette => super::command_palette::open(state, tx),
        SA::SearchRecursive => {
            state.recursive_search = true;
            let query = state
                .shell
                .active_toolbar()
                .map(|bar| bar.search.query.text.clone())
                .unwrap_or_default();
            if query.trim().is_empty() {
                state.query_changed();
            } else {
                state.start_search(query);
            }
            tx.focus("toolbar/search", true);
        }
        SA::Copy => run_menu_cmd(state, MenuCmd::Copy, tx),
        SA::Cut => run_menu_cmd(state, MenuCmd::Cut, tx),
        SA::Paste => run_menu_cmd(state, MenuCmd::Paste, tx),
        SA::Duplicate => run_menu_cmd(state, MenuCmd::Duplicate, tx),
        SA::CopyPath => run_menu_cmd(state, MenuCmd::CopyPath, tx),
        SA::Rename => run_menu_cmd(state, MenuCmd::Rename, tx),
        SA::NewFolder => run_menu_cmd(state, MenuCmd::NewFolder, tx),
        SA::NewFile => run_menu_cmd(state, MenuCmd::NewFile, tx),
        SA::Trash => run_menu_cmd(state, MenuCmd::Trash, tx),
        SA::Delete => run_menu_cmd(state, MenuCmd::Delete, tx),
        SA::Properties => run_menu_cmd(state, MenuCmd::Properties, tx),
        SA::OpenTerminal => open_terminal(state),
        SA::AddToDrawer => run_menu_cmd(state, MenuCmd::AddToDrawer, tx),
        SA::TagPanel => super::tag_panel::open_or_explain(state, tx),
        SA::Undo => undo::run(state, UndoDirection::Undo),
        SA::Redo => undo::run(state, UndoDirection::Redo),
        SA::UndoHistory => undo::open(state, tx),
        SA::OpenTrash => trash::open(state),
        SA::DiskUsageMap => super::clean::disk_usage::open_for_active(state),
        SA::FilterMenu => super::command_bar::open_filter_menu(state, tx),
        SA::ToggleHidden => state.toggle_show_hidden(),
        SA::ToggleSidebar => state.toggle_sidebar(),
        SA::TogglePreview => {
            state.shell.inspector_open = !state.shell.inspector_open;
        }
        SA::FolderViewMenu => {
            let trigger = file_view_key(state);
            open_folder_view_menu(state, None, trigger, tx);
        }
        SA::ViewDetails => {
            state.set_view_mode(toolbar::ViewMode::Details);
            focus_file_view(state, tx);
        }
        SA::ViewList => {
            state.set_view_mode(toolbar::ViewMode::List);
            focus_file_view(state, tx);
        }
        SA::ViewIcons => {
            state.set_view_mode(toolbar::ViewMode::Icons);
            focus_file_view(state, tx);
        }
        SA::ViewColumns => {
            state.set_view_mode(toolbar::ViewMode::Columns);
            focus_file_view(state, tx);
        }
        SA::ViewPhotos => {
            state.set_view_mode(toolbar::ViewMode::Photos);
            focus_file_view(state, tx);
        }
        SA::ZoomIn | SA::ZoomOut | SA::ZoomReset => {
            if state.quick_preview.is_some() {
                let zoom = match action {
                    SA::ZoomIn => state.preview_zoom.step(1),
                    SA::ZoomOut => state.preview_zoom.step(-1),
                    _ => Default::default(),
                };
                super::layout::zoom_quick_preview(state, zoom, None, tx);
                return true;
            }
            let Some(pane) = state.active_pane_id() else {
                return true;
            };
            state.resize_icons(pane, tx, |s| match action {
                SA::ZoomIn => s.step_icon_size(pane, 1),
                SA::ZoomOut => s.step_icon_size(pane, -1),
                _ => crate::folder_views::reset_icon_size(s),
            });
        }
        SA::Settings => preferences::launch(state, tx, true),
        SA::Shortcuts => preferences::launch(state, tx, false),
        SA::NewWindow => crate::windows::new_window(state),
        SA::NewTab => {
            state.new_tab();
            focus_new_tab(state, tx);
        }
        SA::CloseTab => {
            if let Some(id) = state.shell.active_tab().map(|tab| tab.id.clone()) {
                state.close_tab(id);
                focus_active_tab(state, tx);
            }
        }
        SA::ReopenTab => {
            if state.reopen_closed_tab() {
                focus_active_tab(state, tx);
            }
        }
        SA::MoveTabLeft | SA::MoveTabRight => {
            if let Some(id) = state.shell.active_tab().map(|tab| tab.id.clone()) {
                tabs::move_one(state, &id, action == SA::MoveTabRight, tx);
            }
        }
        SA::NextTab => {
            cycle_tab(state, true);
            focus_active_tab(state, tx);
        }
        SA::PrevTab => {
            cycle_tab(state, false);
            focus_active_tab(state, tx);
        }
        SA::ToggleSplit => {
            tx.animated();
            state.toggle_split();
            focus_file_view(state, tx);
        }
        SA::ToggleSplitOrientation => {
            tx.animated();
            if state.workspace.toggle_orientation_active().is_some() {
                state.mark_session_dirty();
            }
            focus_file_view(state, tx);
        }
        SA::FocusPane1 | SA::FocusPane2 | SA::FocusPane3 | SA::FocusPane4 => {
            let index = match action {
                SA::FocusPane1 => 0,
                SA::FocusPane2 => 1,
                SA::FocusPane3 => 2,
                SA::FocusPane4 => 3,
                _ => unreachable!(),
            };
            if state.focus_pane_index(index) {
                tx.animated();
                focus_file_view(state, tx);
            }
        }
        SA::SplitRight
        | SA::SplitDown
        | SA::ClosePane
        | SA::PresetSingle
        | SA::PresetDualVertical
        | SA::PresetDualHorizontal
        | SA::PresetThree
        | SA::PresetQuad => unreachable!("handled above"),
    }
    true
}

/// Move to the next or previous tab in the workspace.
pub(super) fn cycle_tab(state: &mut AppState, forward: bool) {
    let changed = if forward {
        state.workspace.next_tab().is_some()
    } else {
        state.workspace.prev_tab().is_some()
    };
    if changed {
        state.activate_visible_panes();
        state.sync_shell();
    }
}

/// Activate the tab at index (the last tab for usize::MAX) and focus it.
pub(super) fn activate_tab_index(state: &mut AppState, index: usize, tx: &mut Tx) {
    let count = state.workspace.tab_count();
    if count == 0 {
        return;
    }
    let index = index.min(count - 1);
    if state.workspace.activate_tab(index) {
        state.exit_virtual_views();
        state.activate_visible_panes();
        state.sync_shell();
        if let Some(id) = state.shell.tabs.tabs.get(index).map(|tab| tab.id.clone()) {
            tx.focus(format!("tab/{id}"), false);
        }
    }
}

/// Focus a tab that was just opened: the search field on the home page, else the tab.
pub(crate) fn focus_new_tab(state: &AppState, tx: &mut Tx) {
    if state.on_home() {
        tx.focus_when_shown(file_view_key(state), true);
    } else {
        focus_active_tab(state, tx);
    }
}

/// Focus the tab that is active now.
pub(super) fn focus_active_tab(state: &AppState, tx: &mut Tx) {
    if let Some(id) = state.shell.active_tab().map(|tab| tab.id.clone()) {
        tx.focus(format!("tab/{id}"), false);
    }
}

/// Close the topmost transient chrome surface; returns whether something closed.
///
/// Focus is handed back explicitly for surfaces that are keyed by state rather than
/// by an element trigger (dialogs, the search panel), so Escape never drops it.
pub(super) fn dismiss_transients(state: &mut AppState, tx: &mut Tx) -> bool {
    if state.quick_open.open {
        super::quick_open::close(state, tx);
        return true;
    }
    if state.palette.open {
        super::command_palette::close(state);
        return true;
    }
    if state.bookmarks.dismiss_dialog() {
        return true;
    }
    if trash::dismiss(state) {
        return true;
    }
    if !state.shell.overlays.window.visible && state.shell.overlays.preferences.take().is_some() {
        return true;
    }
    if state.conflict.is_some() {
        // Closing the conflict dialog means cancelling the blocked operation.
        state.cancel_conflict();
        return true;
    }
    if !state.archive_passwords.is_empty() {
        state.cancel_archive_password();
        focus_file_view(state, tx);
        return true;
    }
    if state.journal_cleanup_pending {
        state.cancel_journal_cleanup();
        tx.focus_when_shown("tasks/journal/clean", true);
        return true;
    }
    if state.shell.overlays.confirm.is_some() {
        state.shell.overlays.confirm = None;
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.op_error_summary.is_some() {
        state.shell.overlays.op_error_summary = None;
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.batch_rename.is_some() {
        super::batch_rename::close(state, tx);
        return true;
    }
    if state.shell.overlays.name_dialog.is_some() {
        state.shell.overlays.name_dialog = None;
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.network_connect.is_some() {
        super::network_connect::close(state);
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.compress_dialog.is_some() {
        state.shell.overlays.compress_dialog = None;
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.task_center {
        state.shell.overlays.task_center = false;
        tx.focus_when_shown("status/tasks", true);
        return true;
    }
    if state.tags.panel.open {
        super::tag_panel::close(state);
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.layouts_open {
        tx.animated();
        state.close_layouts();
        tx.focus_when_shown("toolbar/layouts", true);
        return true;
    }
    if state.layouts_hover.visible() {
        tx.animated();
        state.close_layouts();
        return true;
    }
    if state.shell.overlays.menu.is_some() {
        state.shell.overlays.menu = None;
        return true;
    }
    if state.shell.overlays.dialog.is_some() {
        state.shell.overlays.dialog = None;
        return true;
    }
    let Some(toolbar) = state.shell.active_toolbar_mut() else {
        return false;
    };
    if toolbar.overflow_open {
        toolbar.overflow_open = false;
        return true;
    }
    if toolbar.path.overflow_open {
        toolbar.path.overflow_open = false;
        return true;
    }
    if toolbar.path.editing.is_some() {
        toolbar.path.editing = None;
        return true;
    }
    let search_open = state.search.is_some()
        || state
            .shell
            .active_toolbar()
            .is_some_and(|toolbar| !toolbar.search.query.text.is_empty());
    if search_open {
        state.clear_search();
        tx.focus("toolbar/search", true);
        return true;
    }
    if state.exit_kind() {
        focus_file_view(state, tx);
        return true;
    }
    false
}

/// Escape in a picker window: close whatever is open, and only then cancel the picker.
pub fn picker_escape(state: &mut AppState, tx: &mut Tx) {
    if !dismiss_transients(state, tx) {
        crate::picker::cancel(state);
    }
}

/// Close the active pane's overflow menu.
pub fn close_overflow(state: &mut AppState) {
    if let Some(toolbar) = state.shell.active_toolbar_mut() {
        toolbar.overflow_open = false;
    }
}

/// Close the active pane's breadcrumb overflow menu.
pub fn close_breadcrumb_overflow(state: &mut AppState) {
    if let Some(toolbar) = state.shell.active_toolbar_mut() {
        toolbar.path.overflow_open = false;
    }
}

/// Make a pane the active one: the workspace's focus follows and the shell reprojects.
pub(crate) fn activate_pane(state: &mut AppState, id: u32) {
    let pane = cajonera_core::PaneId(id);
    if state.active_pane_id() == Some(pane) {
        return;
    }
    if !state.workspace.focus_pane_id(pane) {
        return;
    }
    state.cancel_results();
    for (id, files) in &mut state.files {
        files.set_focused(*id == pane);
    }
    state.mark_session_dirty();
    state.sync_shell();
}
