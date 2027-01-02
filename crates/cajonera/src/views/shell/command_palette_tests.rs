use super::*;
use crate::app::view as app_view;
use crate::picker::{PickerMode, PickerRequest, PickerState};
use cajonera_core::config::{ConfigFile, Paths, ResolvedKeymap};
use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};
use rune::{Env, Mods, Runtime};

const CTRL: Mods = Mods {
    ctrl: true,
    cmd: true,
    ..Mods::NONE
};
const SHIFT: Mods = Mods {
    shift: true,
    ..Mods::NONE
};

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

fn root() -> PathBuf {
    std::env::temp_dir().join("cajonera-palette-tests")
}

fn file(id: u32, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        id,
        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(root().join(name)))).0,
        name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(root().join(name)))).1,
        kind,
        hidden: false,
        readonly: false,
        size: Some(1),
        modified: None,
        mime: None,
        icon: Default::default(),
        meta: MetaState::Ready,
        extra: None,
    }
}

/// One pane on a folder with `a.txt`, `b.txt` and `docs`, and `selected` selected.
fn state(selected: &[&str]) -> AppState {
    let mut workspace = Workspace::new();
    workspace.open_tab(root(), ViewMode::Details);
    let pane = workspace.active_pane().unwrap().id;
    let mut state = AppState {
        workspace,
        startup: crate::state::Startup::Ready,
        ..AppState::default()
    };
    let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
    files.change_directory(
        root(),
        vec![
            file(0, "a.txt", EntryKind::File),
            file(1, "b.txt", EntryKind::File),
            file(2, "docs", EntryKind::Dir),
        ],
    );
    files
        .files_mut()
        .selection
        .set_paths(selected.iter().map(|name| root().join(name)), false);
    state.files.insert(pane, files);
    state.sync_shell();
    state
}

fn opened(selected: &[&str]) -> AppState {
    let mut s = state(selected);
    open(&mut s, &mut Tx::default());
    s
}

fn runtime(state: AppState) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    rt
}

fn press(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(0.0);
    let _ = rt.frame(0.0);
}

/// What the palette offers, by id.
fn entry(s: &AppState, id: &str) -> Entry {
    entries(s)
        .into_iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

/// Ids found by `query`, best first.
fn found(s: &AppState, query: &str) -> Vec<String> {
    let entries = entries(s);
    rows(&entries, query, &s.palette.recent)
        .into_iter()
        .filter_map(|row| match row {
            Row::Entry { index, .. } => Some(entries[index].id.clone()),
            Row::Heading(_) => None,
        })
        .collect()
}

fn selection(s: &AppState) -> Vec<String> {
    let mut names: Vec<String> = s
        .selection_in_order()
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// An entry with a name of its own, for the order of the results.
fn named(name: &str) -> Entry {
    Entry {
        id: name.to_owned(),
        section: Section::Group(ShortcutGroup::Files),
        name: name.to_owned(),
        path: 0,
        icon: None,
        shortcut: None,
        preview: None,
        enabled: true,
        checked: false,
        danger: false,
        needs_pane: true,
        command: MenuCmd::None,
        arg: None,
    }
}

fn order(entries: &[Entry], query: &str, recent: &[&str]) -> Vec<String> {
    let mut known = RecentActions::default();
    for id in recent.iter().rev() {
        known.record(id);
    }
    rows(entries, query, &known)
        .into_iter()
        .map(|row| match row {
            Row::Heading(section) => format!("# {section:?}"),
            Row::Entry { index, .. } => entries[index].id.clone(),
        })
        .collect()
}

// ---- search -------------------------------------------------------------------------

#[test]
fn the_search_ignores_case_and_accents_and_takes_loose_or_partial_words() {
    let entries = ["Añadir al cajón", "Nueva carpeta", "Nuevo archivo"].map(named);
    for (query, expected) in [
        ("ANADIR", &["Añadir al cajón"][..]),
        ("cajon", &["Añadir al cajón"]),
        ("carp nue", &["Nueva carpeta"]),
        ("nuev", &["Nueva carpeta", "Nuevo archivo"]),
        ("nueva pestaña", &[]),
    ] {
        assert_eq!(order(&entries, query, &[]), expected, "{query}");
    }
}

#[test]
fn better_matches_go_first_and_what_cannot_run_goes_last() {
    let mut entries = ["Recopiar", "Volver a copiar", "Copiar ruta", "Copiar"].map(named);
    assert_eq!(
        order(&entries, "copiar", &[]),
        ["Copiar", "Copiar ruta", "Volver a copiar", "Recopiar"]
    );
    // Recent use only settles a draw.
    assert_eq!(order(&entries, "copiar", &["Recopiar"])[0], "Copiar");
    entries[3].enabled = false;
    assert_eq!(order(&entries, "copiar", &[])[3], "Copiar");

    let mut alike = ["Borrar uno", "Borrar dos", "Borrar tres"].map(named);
    alike[0].danger = true;
    assert_eq!(
        order(&alike, "borrar", &["Borrar tres"]),
        ["Borrar tres", "Borrar dos", "Borrar uno"]
    );
}

#[test]
fn actions_are_found_by_the_words_of_the_menu_they_belong_to() {
    let s = opened(&[]);
    assert_eq!(found(&s, "new folder")[0], "ops.new_folder");
    assert_eq!(found(&s, "split right")[0], "layouts.split_right");
    assert_eq!(found(&s, "sort by size"), ["view.sort.size"]);
    assert_eq!(found(&s, "view list")[0], "view.mode.list");
    assert_eq!(entry(&s, "view.sort.size").name, "Sort By › Size");
}

#[test]
fn with_nothing_typed_recent_actions_go_first_and_only_once() {
    let mut entries = ["a", "b", "c", "d"].map(named);
    entries[3].section = Section::Group(ShortcutGroup::View);
    entries[1].enabled = false;
    assert_eq!(
        order(&entries, " ", &["d", "b", "gone", "a"]),
        [
            "# Recent",
            "d",
            "a",
            // `b` cannot run now, so it waits in its group.
            "# Group(Files)",
            "b",
            "c",
        ]
    );
    assert_eq!(
        order(&entries, "", &[]),
        ["# Group(Files)", "a", "b", "c", "# Group(View)", "d"]
    );
}

#[test]
fn enter_never_starts_on_a_recent_destructive_action() {
    let mut s = state(&["a.txt"]);
    s.palette.recent.record("ops.copy");
    s.palette.recent.record("ops.delete");
    open(&mut s, &mut Tx::default());
    assert_eq!(found(&s, "")[..2], ["ops.delete", "ops.copy"]);
    assert_eq!(s.palette.selected.as_deref(), Some("ops.copy"));
}

// ---- entries ------------------------------------------------------------------------

#[test]
fn every_entry_is_listed_once_with_a_translated_name() {
    let s = opened(&["a.txt"]);
    let entries = entries(&s);
    let mut names = std::collections::HashSet::new();
    for entry in &entries {
        assert!(names.insert(entry.name.clone()), "repeated {}", entry.name);
        assert_ne!(entry.name, entry.id);
        assert!(entry.icon.is_some(), "{}", entry.id);
    }
    assert!(entries.len() > 60, "{}", entries.len());
    let listed = |id: &str| entries.iter().any(|entry| entry.id == id);
    assert!(!listed("command_palette.title"), "it is already open");
    assert!(!listed("command_bar.new") && !listed("command_bar.sort"));
    assert!(!listed("trash.empty") && !listed("bookmarks.add"));
    assert_eq!(listed("ops.share"), cfg!(windows));
    assert!(!listed("ops.send_kde_connect"), "no service to send with");
}

#[test]
fn entries_show_the_users_shortcut_and_what_is_on() {
    let mut s = opened(&[]);
    s.keymap = ResolvedKeymap::from_overrides(
        &[("ops.new_folder".to_owned(), "ctrl+alt+k".to_owned())].into(),
    );
    let primary = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    assert_eq!(
        entry(&s, "ops.new_folder").shortcut,
        Some(format!("{primary}+Alt+K"))
    );
    assert_eq!(
        entry(&s, "ops.select_all").shortcut,
        Some(format!("{primary}+A"))
    );
    assert_eq!(entry(&s, "ops.find_duplicates").shortcut, None);
    assert!(entry(&s, "view.mode.details").checked);
    assert!(!entry(&s, "view.mode.list").checked);
    assert!(!entry(&s, "view.show_hidden").checked);
    s.show_hidden = true;
    assert!(entry(&s, "view.show_hidden").checked);
}

#[test]
fn what_can_run_follows_the_selection_and_the_place() {
    let enabled = |s: &AppState, id: &str| entry(s, id).enabled;
    let none = opened(&[]);
    let one = opened(&["a.txt"]);
    let folder = opened(&["docs"]);
    for (id, expected) in [
        ("ops.copy", [false, true, true]),
        ("ops.copy_path", [true, true, true]),
        ("ops.delete", [false, true, true]),
        ("ops.open_with", [false, true, false]),
        ("ops.open_new_tab", [false, false, true]),
        ("ops.new_folder", [true, true, true]),
        ("layouts.split_right", [true, true, true]),
        ("layouts.close_pane", [false, false, false]),
    ] {
        assert_eq!(
            [&none, &one, &folder].map(|s| enabled(s, id)),
            expected,
            "{id}"
        );
    }

    let mut trash = state(&["a.txt"]);
    trash.trash.open = true;
    assert!(!enabled(&trash, "ops.copy") && !enabled(&trash, "ops.new_folder"));
    assert!(enabled(&trash, "app.settings"));
    // Deleting there is the Trash's own action, listed once.
    assert!(!enabled(&trash, "trash.delete"), "nothing selected in it");
    assert!(!entries(&trash).iter().any(|entry| entry.id == "ops.delete"));

    // The files of a tag hide the folder and its selection.
    let mut tag = state(&["a.txt"]);
    tag.tags.active_tag = Some("red".to_owned());
    assert!(!enabled(&tag, "ops.delete"));
}

#[test]
fn the_formats_of_a_path_show_what_they_copy() {
    let s = opened(&["a.txt"]);
    let name = entry(&s, "ops.copy_as.name");
    assert_eq!(name.preview.as_deref(), Some("a.txt"));
    assert!(name.enabled && name.name.ends_with(&t("ops.copy_as.name")));
    assert!(name.path > 0 && !name.name.contains('…'), "{}", name.name);
    assert_eq!(found(&s, &t("ops.copy_as.uri"))[0], "ops.copy_as.uri");
    // Only the ones that apply, for the folder when nothing is selected.
    let listed = |s: &AppState, id: &str| entries(s).iter().any(|entry| entry.id == id);
    assert!(listed(&s, "ops.copy_as.stem") && !listed(&s, "ops.copy_as.network"));
    let none = opened(&[]);
    assert!(!listed(&none, "ops.copy_as.stem"));
    assert_eq!(
        entry(&none, "ops.copy_as.name").preview.as_deref(),
        Some("cajonera-palette-tests")
    );
    let mut trash = state(&["a.txt"]);
    trash.trash.open = true;
    open(&mut trash, &mut Tx::default());
    assert!(!listed(&trash, "ops.copy_as.name"));
}

#[test]
fn what_cannot_run_is_skipped_by_the_arrows_and_does_nothing() {
    let mut s = opened(&[]);
    s.palette.query = rune::TextEdit::new("rename");
    select_best(&mut s);
    assert!(
        found(&s, "rename").contains(&"ops.rename".to_owned()),
        "listed"
    );
    assert_eq!(s.palette.selected, None);
    run(&mut s, "ops.rename", &mut Tx::default());
    assert!(s.palette.open && s.clipboard.is_empty());
    assert!(s.palette.recent.ids().is_empty());

    s.palette.query = rune::TextEdit::default();
    select_best(&mut s);
    for _ in 0..200 {
        move_selection(&mut s, Step::By(1), &mut Tx::default());
        let id = s.palette.selected.clone().unwrap();
        assert!(entry(&s, &id).enabled, "{id}");
    }
}

// ---- running ------------------------------------------------------------------------

#[test]
fn destructive_actions_still_ask_first() {
    let mut s = opened(&["a.txt", "b.txt"]);
    run(&mut s, "ops.delete", &mut Tx::default());
    assert!(!s.palette.open);
    let confirm = s.shell.overlays.confirm.as_ref().expect("asks first");
    assert_eq!(confirm.action, ConfirmCmd::DeleteSelection);
    assert_eq!(confirm.targets.len(), 2);
    assert!(s.ops.is_empty(), "nothing is deleted yet");

    // Moving to the Trash asks when the user wants it to.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[operations]\nconfirm_trash = true\n").unwrap();
    let mut s = opened(&["a.txt"]);
    s.config = Some(ConfigFile::load(path));
    run(&mut s, "ops.trash", &mut Tx::default());
    let confirm = s.shell.overlays.confirm.as_ref().expect("asks first");
    assert_eq!(confirm.action, ConfirmCmd::TrashSelection);
    assert!(s.ops.is_empty());
}

#[test]
fn an_action_gets_the_pane_and_selection_the_palette_opened_on() {
    let mut s = opened(&["a.txt", "docs"]);
    let pane = s.active_pane_id().unwrap();
    // Something that was running ends and selects its result.
    s.files
        .get_mut(&pane)
        .unwrap()
        .files_mut()
        .selection
        .select_only(&root().join("b.txt"));
    run(&mut s, "ops.delete", &mut Tx::default());
    assert_eq!(selection(&s), ["a.txt", "docs"]);
    let confirm = s.shell.overlays.confirm.as_ref().unwrap();
    assert_eq!(confirm.targets.len(), 2);

    // What no longer exists is left out, and with nothing left the action does not run.
    let mut s = opened(&["a.txt"]);
    let files = s.files.get_mut(&pane).unwrap();
    files.change_directory(root(), vec![file(1, "b.txt", EntryKind::File)]);
    files
        .files_mut()
        .selection
        .select_only(&root().join("b.txt"));
    run(&mut s, "ops.delete", &mut Tx::default());
    assert!(s.shell.overlays.confirm.is_none());
    assert!(selection(&s).is_empty());
}

#[test]
fn another_folder_on_screen_stops_the_actions_on_files_but_not_the_others() {
    for (id, runs) in [("ops.new_folder", false), ("nav.sidebar.toggle", true)] {
        let mut s = opened(&[]);
        let pane = s.active_pane_id().unwrap();
        s.pane_mut(pane).unwrap().nav.current = std::env::temp_dir().into();
        let sidebar = s.shell.sidebar_collapsed;
        run(&mut s, id, &mut Tx::default());
        assert!(s.shell.overlays.name_dialog.is_none());
        assert_eq!(s.shell.sidebar_collapsed != sidebar, runs, "{id}");
        assert_eq!(s.palette.recent.ids().len(), usize::from(runs));
    }
}

#[test]
fn recent_actions_are_saved_but_not_by_a_file_picker() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_roots(
        dir.path().join("config"),
        dir.path().join("state"),
        dir.path().join("cache"),
    );
    let saved = paths.recent_actions_file();
    let mut s = opened(&["a.txt"]);
    s.paths = Some(paths.clone());
    run(&mut s, "ops.select_all", &mut Tx::default());
    assert_eq!(selection(&s).len(), 3);
    assert_eq!(RecentActions::load(&saved).ids(), ["ops.select_all"]);

    let mut picker = opened(&["a.txt"]);
    picker.paths = Some(paths);
    picker.picker = Some(PickerState::new(PickerRequest {
        mode: PickerMode::Files,
        out: dir.path().join("out"),
        initial: None,
    }));
    run(&mut picker, "ops.copy", &mut Tx::default());
    assert!(!picker.clipboard.is_empty(), "it does run");
    assert_eq!(RecentActions::load(&saved).ids(), ["ops.select_all"]);
}

// ---- window -------------------------------------------------------------------------

/// The keyboard is on the file list, and the palette's own chord opens it.
fn from_the_files(selected: &'static [&'static str]) -> Runtime<AppState> {
    let mut rt = runtime(state(selected));
    rt.update(|_, tx| tx.focus("files/details", true));
    let _ = rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some("files/details"));
    press(&mut rt, Key::Command('j'), CTRL);
    assert!(rt.state.palette.open);
    assert_eq!(rt.presented_focus_key(), Some(FIELD));
    rt
}

#[test]
fn closing_gives_the_focus_back() {
    on_big_stack(|| {
        // Escape, the same chord, and a press outside.
        let mut rt = from_the_files(&["a.txt"]);
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(!rt.state.palette.open);
        assert_eq!(rt.presented_focus_key(), Some("files/details"));

        press(&mut rt, Key::Command('j'), CTRL);
        press(&mut rt, Key::Command('j'), CTRL);
        assert!(!rt.state.palette.open);
        assert_eq!(rt.presented_focus_key(), Some("files/details"));

        press(&mut rt, Key::Command('j'), CTRL);
        rt.pointer_down(20.0, 700.0);
        rt.pointer_up(20.0, 700.0);
        let _ = rt.frame(0.0);
        let _ = rt.frame(0.0);
        assert!(!rt.state.palette.open);
        assert_eq!(rt.presented_focus_key(), Some("files/details"));
        assert_eq!(selection(&rt.state), ["a.txt"], "the press only closed it");
    });
}

#[test]
fn typing_and_enter_run_the_best_match() {
    on_big_stack(|| {
        let mut rt = from_the_files(&["a.txt"]);
        for letter in "new fol".chars() {
            press(&mut rt, Key::Text(letter.to_string()), Mods::NONE);
        }
        assert_eq!(rt.state.palette.query.text, "new fol");
        assert_eq!(rt.state.palette.selected.as_deref(), Some("ops.new_folder"));
        assert!(rt.find("command-palette/entry/ops.new_folder").is_some());
        press(&mut rt, Key::Enter, Mods::NONE);
        assert!(!rt.state.palette.open);
        assert!(rt.state.shell.overlays.name_dialog.is_some());
        assert_eq!(rt.presented_focus_key(), Some("name-dialog/field"));
        assert_eq!(rt.state.palette.recent.ids(), ["ops.new_folder"]);
    });
}

#[test]
fn the_keyboard_and_the_mouse_reach_every_entry() {
    on_big_stack(|| {
        let mut rt = from_the_files(&["a.txt"]);
        let selected = |rt: &Runtime<AppState>| rt.state.palette.selected.clone().unwrap();
        let all: Vec<String> = found(&rt.state, "")
            .into_iter()
            .filter(|id| entry(&rt.state, id).enabled)
            .collect();
        assert_eq!(selected(&rt), all[0]);
        for (key, mods, expected) in [
            (Key::Down, Mods::NONE, 1),
            (Key::Tab, Mods::NONE, 2),
            (Key::Tab, SHIFT, 1),
            (Key::PageDown, Mods::NONE, 1 + PAGE),
            (Key::PageUp, Mods::NONE, 1),
            (Key::Home, Mods::NONE, 0),
            (Key::Up, Mods::NONE, all.len() - 1),
            (Key::Down, Mods::NONE, 0),
            (Key::End, Mods::NONE, all.len() - 1),
        ] {
            press(&mut rt, key.clone(), mods);
            assert_eq!(selected(&rt), all[expected], "{key:?}");
            assert_eq!(rt.presented_focus_key(), Some(FIELD));
        }
        for step in 1..40 {
            let _ = rt.frame(f64::from(step) / 60.0);
        }
        let (_, y) = rt.find(&row_key(&all[all.len() - 1])).unwrap();
        assert!((0.0..760.0).contains(&y), "End scrolls to the last: {y}");

        rt.update(|s, _| {
            s.palette.query = rune::TextEdit::new("select all");
            select_best(s);
        });
        let _ = rt.frame(1.0);
        let (x, y) = rt.find("command-palette/entry/ops.select_all").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        let _ = rt.frame(1.1);
        assert!(!rt.state.palette.open);
        assert_eq!(selection(&rt.state).len(), 3);
    });
}

#[test]
fn assistive_technology_gets_a_dialog_with_a_list_of_options() {
    on_big_stack(|| {
        let mut rt = from_the_files(&[]);
        rt.update(|s, _| {
            s.palette.query = rune::TextEdit::new("copy");
            select_best(s);
        });
        let _ = rt.frame(0.1);
        let elements = rt.elements();
        let roles = |role: &str| elements.iter().filter(|el| el.role == role).count();
        assert_eq!(roles("dialog"), 1);
        assert_eq!(roles("listbox"), 1);
        assert_eq!(roles("option"), found(&rt.state, "copy").len());
    });
}
