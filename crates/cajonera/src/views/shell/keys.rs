//! Keys and commands: window shortcuts, field keys and menu dispatch.

use super::*;

/// Root focus key of the active file view, so closing a transient hands focus back
/// to the listing instead of nowhere.
pub(super) fn file_view_key(s: &AppState) -> &'static str {
    match s.files_pane().map(|files| files.mode()) {
        Some(cajonera_core::ViewMode::List) => "files/list",
        Some(cajonera_core::ViewMode::Grid) => "files/grid",
        _ => "files/details",
    }
}

pub(crate) fn focus_file_view(s: &AppState, tx: &mut Tx) {
    tx.focus(file_view_key(s), true);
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
    if s.shell.overlays.name_dialog.is_some() || s.shell.overlays.confirm.is_some() {
        return false;
    }
    if tx.focus_within("toolbar/search") || tx.focus_within("path-field") {
        return false;
    }
    match s.shell.active_toolbar() {
        Some(toolbar) => toolbar.path.editing.is_none(),
        None => true,
    }
}

/// Open the context menu at a window point (None anchors it top right).
pub(super) fn open_context_menu(s: &mut AppState, point: Option<(f32, f32)>, tx: &mut Tx) {
    let menu = context_menu_model(s);
    if let Some(first) = menu.items.iter().find(|item| item.enabled) {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
    s.shell.overlays.menu = Some(menu);
    s.shell.overlays.menu_point = point;
    s.shell.overlays.menu_trigger = Some(file_view_key(s).to_owned());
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
pub(super) fn context_menu_model(s: &AppState) -> MenuView {
    let selection = s
        .files_pane()
        .map(|files| files.summary().count)
        .unwrap_or(0);
    let entries = s
        .files_pane()
        .map(|files| files.entries().len())
        .unwrap_or(0);
    let clipboard = s.clipboard.len();
    let single = selection == 1;
    let cursor_dir = cursor_path(s)
        .and_then(|path| s.entry_kind(&path))
        .is_some_and(cajonera_core::EntryKind::is_dir);

    let items = vec![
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
            "open-tab",
            t("ops.open_new_tab"),
            None,
            cursor_dir,
            false,
            false,
            MenuCmd::OpenTab,
        ),
        menu_entry(
            "copy",
            t("ops.copy"),
            Some("Ctrl+C"),
            selection > 0,
            false,
            false,
            MenuCmd::Copy,
        ),
        menu_entry(
            "duplicate",
            t("ops.duplicate"),
            Some("Ctrl+D"),
            selection > 0,
            false,
            false,
            MenuCmd::Duplicate,
        ),
        menu_entry(
            "copy-path",
            t("ops.copy_path"),
            Some("Ctrl+Shift+C"),
            selection > 0,
            false,
            false,
            MenuCmd::CopyPath,
        ),
        menu_entry(
            "cut",
            t("ops.cut"),
            Some("Ctrl+X"),
            selection > 0,
            false,
            false,
            MenuCmd::Cut,
        ),
        menu_entry(
            "paste",
            t("ops.paste"),
            Some("Ctrl+V"),
            true, // External file offers are resolved asynchronously on paste.
            false,
            false,
            MenuCmd::Paste,
        ),
        menu_entry(
            "rename",
            t("ops.rename"),
            Some("F2"),
            single,
            false,
            false,
            MenuCmd::Rename,
        ),
        menu_entry(
            "trash",
            t("ops.trash"),
            Some("Del"),
            selection > 0,
            false,
            false,
            MenuCmd::Trash,
        ),
        menu_entry(
            "delete",
            t("ops.delete"),
            Some("Shift+Del"),
            selection > 0,
            false,
            true,
            MenuCmd::Delete,
        ),
        menu_entry(
            "new-folder",
            t("ops.new_folder"),
            Some("Ctrl+Shift+N"),
            true,
            false,
            false,
            MenuCmd::NewFolder,
        ),
        menu_entry(
            "new-file",
            t("ops.new_file"),
            Some("Ctrl+Alt+N"),
            true,
            false,
            false,
            MenuCmd::NewFile,
        ),
        menu_entry(
            "select-all",
            t("ops.select_all"),
            Some("Ctrl+A"),
            entries > 0,
            false,
            false,
            MenuCmd::SelectAll,
        ),
        menu_entry(
            "deselect-all",
            t("ops.deselect_all"),
            Some("Ctrl+Shift+A"),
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
            Some("Ctrl+H"),
            true,
            s.show_hidden,
            false,
            MenuCmd::ToggleHidden,
        ),
        menu_entry(
            "terminal",
            t("ops.open_terminal"),
            Some("F4"),
            true,
            false,
            false,
            MenuCmd::OpenTerminal,
        ),
        menu_entry(
            "refresh",
            t("nav.reload"),
            Some("F5"),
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
    ];
    MenuView { title: None, items }
}

/// The OS receives ordinary file URIs. Only the still-owned local cut may move files.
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
    let offer = rune::ClipboardOffer::new()
        .files(s.clipboard.sources.clone())
        .on_lost(move || {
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
    let Some(dest) = s.pane(id).map(|p| p.nav.current.clone()) else {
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
        s.accept_files(content.files());
        s.paste();
    });
}
/// Run one menu entry (and the matching keyboard shortcut).
pub(super) fn run_menu_cmd(s: &mut AppState, cmd: MenuCmd, tx: &mut Tx) {
    match cmd {
        MenuCmd::None => {}
        MenuCmd::Open => {
            if let Some(path) = cursor_path(s) {
                if s.entry_kind(&path) == Some(cajonera_core::EntryKind::Dir) {
                    if let Some(pane) = s.active_pane_id() {
                        s.open_path(pane, path, true);
                    }
                } else {
                    s.open_external(&path);
                }
            }
        }
        MenuCmd::OpenTab => {
            if let Some(path) = cursor_path(s) {
                open_in_new_tab(s, path);
            }
        }
        MenuCmd::Copy => {
            publish_files(s, tx, false);
        }
        MenuCmd::Duplicate => {
            s.duplicate_selection();
        }
        MenuCmd::CopyPath => {
            let paths = s.selection_in_order();
            if !paths.is_empty() {
                tx.copy(
                    paths
                        .iter()
                        .map(|p| p.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
        MenuCmd::Cut => {
            publish_files(s, tx, true);
        }
        MenuCmd::Paste => {
            paste_files(s, tx);
        }
        MenuCmd::Rename => open_rename_dialog(s, tx),
        MenuCmd::Trash => {
            s.trash_selection();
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
        MenuCmd::OpenTerminal => open_terminal(s),
        MenuCmd::Refresh => s.reload(),
        MenuCmd::ClearClipboard => s.clear_clipboard(),
    }
}

/// Open a folder in a background tab, mirroring AppState::new_tab for a given path.
pub(super) fn open_in_new_tab(s: &mut AppState, path: PathBuf) {
    let view = s
        .active_pane_id()
        .and_then(|pane| s.pane(pane))
        .map(|pane| pane.view)
        .unwrap_or_default();
    s.workspace.open_tab(&path, view);
    s.mark_session_dirty();
    s.sync_shell();
    s.activate_visible_panes();
}

pub(super) fn open_rename_dialog(s: &mut AppState, tx: &mut Tx) {
    let Some(entry) = s.selected_entry() else {
        s.set_status(t("ops.rename_multi"));
        return;
    };
    let path = entry.path.clone();
    let folder = entry.kind.is_dir();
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
    edit.set_selection(0, end);
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind: NameKind::Rename(path),
        text: edit,
    });
    tx.focus_when_shown("name-dialog/field", true);
}

pub(super) fn open_name_dialog(s: &mut AppState, kind: NameKind, tx: &mut Tx) {
    s.shell.overlays.name_dialog = Some(NameDialog {
        kind,
        text: rune::TextEdit::default(),
    });
    tx.focus_when_shown("name-dialog/field", true);
}

pub(super) fn commit_name_dialog(s: &mut AppState, tx: &mut Tx) {
    let Some(dialog) = s.shell.overlays.name_dialog.clone() else {
        return;
    };
    let name = dialog.text.text.trim().to_owned();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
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
    }
    s.shell.overlays.name_dialog = None;
    focus_file_view(s, tx);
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
    });
}

/// Open a terminal in the active pane's directory through the core's real terminal
/// module (detect + spawn with the directory as cwd). No terminal is faked: when
/// none is installed the status line says so.
pub(super) fn open_terminal(s: &mut AppState) {
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    let Some(dir) = s.pane(pane).map(|pane| pane.nav.current.clone()) else {
        return;
    };
    let configured = s
        .config
        .as_ref()
        .and_then(|config| config.config().navigation.terminal_command())
        .map(str::to_owned);
    let terminal_env = std::env::var("TERMINAL").ok();
    let path_env = std::env::var("PATH").unwrap_or_default();
    let Some(terminal) =
        cajonera_core::terminal::detect(configured.as_deref(), terminal_env.as_deref(), &path_env)
    else {
        s.set_status(t("integration.terminal_missing"));
        return;
    };
    let argv = terminal.argv(&dir);
    if let Err(error) = cajonera_core::terminal::spawn(&argv, &dir) {
        s.push_toast(format!("{}: {error}", t("ops.open_terminal")));
    }
}

/// Window shortcuts handled by the shell key layer.
///
/// These are the bindings in docs/shortcuts.md that the chrome can serve today; the
/// state methods own the behaviour, this only maps keys to them.
pub(super) fn shortcut(state: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    #[cfg(any(windows, target_os = "linux"))]
    if state.trash.open {
        return false;
    }
    let overlays = &state.shell.overlays;
    if overlays.name_dialog.is_some()
        || overlays.preferences.is_some()
        || overlays.confirm.is_some()
        || overlays.dialog.is_some()
        || overlays.menu.is_some()
        || state.conflict.is_some()
        || state.journal_cleanup_pending
    {
        return false;
    }
    let mods = ev.mods;
    match &ev.key {
        Key::Function(1) => {
            preferences::open(state, false);
            true
        }
        Key::Command(',') if mods.cmd => {
            preferences::open(state, true);
            true
        }
        Key::Function(3) => {
            if mods.shift {
                if state.workspace.toggle_orientation_active().is_some() {
                    state.mark_session_dirty();
                }
            } else {
                state.toggle_split();
            }
            focus_file_view(state, tx);
            true
        }
        Key::Function(11) => {
            state.shell.inspector_open = !state.shell.inspector_open;
            true
        }
        Key::Command('c') if mods.cmd && mods.shift && ops_allowed(state, tx) => {
            run_menu_cmd(state, MenuCmd::CopyPath, tx);
            true
        }
        Key::Command('d') if mods.cmd && !mods.shift && ops_allowed(state, tx) => {
            state.duplicate_selection();
            true
        }
        Key::Command('r') if mods.cmd => {
            state.reload();
            true
        }
        Key::Home if mods.alt => {
            if let (Some(pane), Some(home)) = (state.active_pane_id(), state.home.clone()) {
                state.open_path(pane, home, true);
            }
            true
        }
        Key::Command(c @ '1'..='3') if mods.cmd && mods.shift => {
            state.set_view_mode(toolbar::ViewMode::ALL[*c as usize - '1' as usize]);
            focus_file_view(state, tx);
            true
        }
        Key::Command(c @ ('+' | '=' | '-' | '0')) if mods.cmd && ops_allowed(state, tx) => {
            let default = state
                .config
                .as_ref()
                .map_or(48, |f| f.config().appearance.icon_size);
            let current = if state.icon_size == 0 {
                default
            } else {
                state.icon_size
            };
            state.set_icon_size(
                match c {
                    '0' => default,
                    '-' => current.saturating_sub(8),
                    _ => current.saturating_add(8),
                }
                .clamp(16, 256),
            );
            true
        }
        Key::Command('b') if mods.cmd && !mods.shift && !mods.alt => {
            state.toggle_sidebar();
            true
        }
        Key::Command('t') if mods.cmd && !mods.shift => {
            state.new_tab();
            focus_active_tab(state, tx);
            true
        }
        Key::Command('w') if mods.cmd && !mods.shift => {
            if let Some(id) = state.shell.active_tab().map(|tab| tab.id.clone()) {
                state.close_tab(id);
                focus_active_tab(state, tx);
            }
            true
        }
        Key::Command('l') if mods.cmd => {
            if state
                .shell
                .active_toolbar()
                .is_some_and(|b| b.path.editing.is_none())
            {
                state.toggle_path_edit();
            }
            tx.focus_when_shown("path-field", true);
            true
        }
        Key::Command('f') if mods.cmd && !mods.shift => {
            tx.focus("toolbar/search", true);
            true
        }
        Key::Tab if mods.cmd => {
            cycle_tab(state, !mods.shift);
            focus_active_tab(state, tx);
            true
        }
        Key::Command(c @ '1'..='8') if mods.cmd => {
            activate_tab_index(state, *c as usize - '1' as usize, tx);
            true
        }
        Key::Command('9') if mods.cmd => {
            activate_tab_index(state, usize::MAX, tx);
            true
        }
        Key::Left if mods.alt => {
            state.back();
            true
        }
        Key::Right if mods.alt => {
            state.forward();
            true
        }
        Key::Up if mods.alt => {
            state.up();
            true
        }
        Key::Function(5) => {
            state.reload();
            true
        }
        Key::Command('c') if mods.cmd && !mods.shift && !mods.alt && ops_allowed(state, tx) => {
            publish_files(state, tx, false);
            true
        }
        Key::Command('x') if mods.cmd && !mods.shift && !mods.alt && ops_allowed(state, tx) => {
            publish_files(state, tx, true);
            true
        }
        Key::Command('v') if mods.cmd && !mods.shift && !mods.alt && ops_allowed(state, tx) => {
            paste_files(state, tx);
            true
        }
        Key::Command('h') if mods.cmd && !mods.shift && ops_allowed(state, tx) => {
            state.toggle_show_hidden();
            true
        }
        Key::Command('f') if mods.cmd && mods.shift => {
            // Same scope flag the toolbar checkbox shows; the core search always walks.
            state.recursive_search = true;
            state.query_changed();
            tx.focus("toolbar/search", true);
            true
        }
        Key::Command('n') if mods.cmd && mods.shift => {
            open_name_dialog(state, NameKind::NewFolder, tx);
            true
        }
        Key::Command('n') if mods.cmd && mods.alt => {
            open_name_dialog(state, NameKind::NewFile, tx);
            true
        }
        Key::Function(2) if ops_allowed(state, tx) => {
            open_rename_dialog(state, tx);
            true
        }
        Key::Function(4) => {
            open_terminal(state);
            true
        }
        #[cfg(any(windows, target_os = "linux"))]
        Key::Delete if mods.cmd && mods.shift && ops_allowed(state, tx) => {
            trash::open(state);
            true
        }
        Key::Delete if mods.shift && !mods.cmd && ops_allowed(state, tx) => {
            request_delete(state);
            true
        }
        Key::Delete if ops_allowed(state, tx) => {
            state.trash_selection();
            true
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
        state.activate_visible_panes();
        state.sync_shell();
        if let Some(id) = state.shell.tabs.tabs.get(index).map(|tab| tab.id.clone()) {
            tx.focus(format!("tab/{id}"), true);
        }
    }
}

/// Focus the tab that is active now.
pub(super) fn focus_active_tab(state: &AppState, tx: &mut Tx) {
    if let Some(id) = state.shell.active_tab().map(|tab| tab.id.clone()) {
        tx.focus(format!("tab/{id}"), true);
    }
}

/// Close the topmost transient chrome surface; returns whether something closed.
///
/// Focus is handed back explicitly for surfaces that are keyed by state rather than
/// by an element trigger (dialogs, the search panel), so Escape never drops it.
pub(super) fn dismiss_transients(state: &mut AppState, tx: &mut Tx) -> bool {
    if state.shell.overlays.preferences.take().is_some() {
        return true;
    }
    if state.conflict.is_some() {
        // Closing the conflict dialog means cancelling the blocked operation.
        state.cancel_conflict();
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
    if state.shell.overlays.name_dialog.is_some() {
        state.shell.overlays.name_dialog = None;
        focus_file_view(state, tx);
        return true;
    }
    if state.shell.overlays.task_center {
        state.shell.overlays.task_center = false;
        tx.focus_when_shown("status/tasks", true);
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
    false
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
pub(super) fn activate_pane(state: &mut AppState, id: u32) {
    let pane = cajonera_core::PaneId(id);
    if state.active_pane_id() == Some(pane) {
        return;
    }
    {
        let Some(tab) = state.workspace.active_tab_mut() else {
            return;
        };
        tab.active_pane = pane;
    }
    state.cancel_results();
    for (id, files) in &mut state.files {
        files.set_focused(*id == pane);
    }
    state.mark_session_dirty();
    state.sync_shell();
}
