use super::*;
use crate::app::view as app_view;
use cajonera_core::config::ConfigFile;
use rune::{Env, KeyEvent, Mods, Runtime};

const CTRL: Mods = Mods {
    ctrl: true,
    cmd: true,
    ..Mods::NONE
};
const ALT: Mods = Mods {
    alt: true,
    ..Mods::NONE
};

fn item(key: &str, label: &str) -> MenuItemView {
    MenuItemView::new(key, label)
}

fn sample() -> MenuView {
    MenuView {
        title: None,
        items: vec![
            item("open", "Abrir"),
            item("open-with", "Abrir con…").action(MenuCmd::OpenWith),
            MenuItemView::separator(),
            item("copy", "Copiar"),
            item("copy-path", "Copiar ruta"),
            MenuItemView {
                enabled: false,
                ..item("paste", "Pegar")
            },
            MenuItemView::separator(),
            item("add-bookmark", "Añadir a marcadores"),
            item("trash", "Mover a la papelera"),
            MenuItemView {
                danger: true,
                ..item("delete", "Eliminar permanentemente")
            },
        ],
    }
}

fn searching(menu: &MenuView, query: &str) -> MenuSearch {
    let mut search = MenuSearch::new(menu, Some(Vec::new()), true);
    search.query = rune::TextEdit::new(query);
    search.query_changed(menu);
    search
}

/// Keys of the lines shown, "-" for a separator.
fn shown(menu: &MenuView, search: &MenuSearch) -> Vec<String> {
    search
        .rows(menu)
        .iter()
        .map(|row| match row {
            Row::Separator => "-".to_owned(),
            Row::Entry { index, .. } => search.item(menu, *index).unwrap().key.clone(),
        })
        .collect()
}

fn found(query: &str) -> Vec<String> {
    let menu = sample();
    shown(&menu, &searching(&menu, query))
}

fn selected(menu: &MenuView, search: &MenuSearch) -> String {
    search.selected_key(menu).unwrap_or_default()
}

fn hear(search: &mut MenuSearch, menu: &MenuView, key: Key, mods: Mods) -> Action {
    search.key(menu, &KeyEvent { key, mods })
}

// ---- filter ---------------------------------------------------------------------

#[test]
fn the_filter_ignores_case_and_accents() {
    assert_eq!(found("ANADIR"), ["add-bookmark"]);
    assert_eq!(found("añadir"), ["add-bookmark"]);
    // The same letters with a combining tilde.
    assert_eq!(found("an\u{303}adir"), ["add-bookmark"]);
    assert_eq!(found("cópiar"), ["copy", "copy-path"]);
    assert!(found("zzz").is_empty());
}

#[test]
fn every_word_has_to_match_and_better_matches_come_first() {
    assert_eq!(found("copiar ruta"), ["copy-path"]);
    assert_eq!(found("ruta cop"), ["copy-path"]);
    assert!(found("copiar papelera").is_empty());
    // Whole label, then its start, then the start of a word, then anywhere.
    let menu = MenuView {
        title: None,
        items: ["Recopiar", "Volver a copiar", "Copiar ruta", "Copiar"]
            .into_iter()
            .map(|label| item(label, label))
            .collect(),
    };
    assert_eq!(
        shown(&menu, &searching(&menu, "copiar")),
        ["Copiar", "Copiar ruta", "Volver a copiar", "Recopiar"]
    );
}

#[test]
fn matched_letters_are_marked_in_the_original_text() {
    let menu = sample();
    let marked = |query| match &searching(&menu, query).rows(&menu)[0] {
        Row::Entry { index, matched } => matched
            .iter()
            .map(|(start, end)| menu.items[*index].label[*start..*end].to_owned())
            .collect::<Vec<_>>(),
        Row::Separator => panic!("a match first"),
    };
    assert_eq!(marked("ana"), ["Aña"]);
    assert_eq!(marked("ruta cop"), ["Cop", "ruta"]);
}

#[test]
fn folding_keeps_the_place_of_each_letter() {
    for text in ["Añadir", "Straße", "İstanbul", "e\u{301}xito", "日本語 ñ"] {
        for c in fold(text) {
            assert!(text.get(c.start..c.end).is_some(), "{text}: {c:?}");
        }
    }
    let plain: String = fold("Straße Œuvre").iter().map(|c| c.ch).collect();
    assert_eq!(plain, "strasse oeuvre");
}

#[test]
fn a_destructive_entry_is_never_first_when_something_safe_matches() {
    // "Eliminar permanentemente" starts with "e"; the others only contain it.
    let menu = sample();
    for query in ["e", "el", "p", "per", "a", "r"] {
        let search = searching(&menu, query);
        let rows = shown(&menu, &search);
        if rows.iter().any(|key| key == "delete") && rows.len() > 1 {
            assert_eq!(rows.last().unwrap(), "delete", "{query}");
        }
        let safe = rows.iter().any(|key| key != "delete" && key != "paste");
        assert_eq!(
            selected(&menu, &search) == "menu/delete",
            !safe && rows.contains(&"delete".to_owned()),
            "{query}: {rows:?}"
        );
    }
    // Alone, it can be reached.
    assert_eq!(found("eliminar"), ["delete"]);
    assert_eq!(
        selected(&menu, &searching(&menu, "eliminar")),
        "menu/delete"
    );
}

#[test]
fn a_disabled_match_is_shown_but_not_selected() {
    let menu = sample();
    let search = searching(&menu, "pegar");
    assert_eq!(shown(&menu, &search), ["paste"]);
    assert_eq!(selected(&menu, &search), "");
    let mut search = search;
    assert_eq!(
        hear(&mut search, &menu, Key::Enter, Mods::NONE),
        Action::Handled
    );
}

#[test]
fn applications_are_found_with_their_menu_in_front() {
    let menu = sample();
    let mut search = searching(&menu, "edi");
    assert_eq!(selected(&menu, &search), "");
    search.set_apps(
        &menu,
        vec![item("openwith-editor", "Editor"), item("openwith-x", "Cop")],
    );
    assert_eq!(shown(&menu, &search), ["openwith-editor"]);
    assert_eq!(selected(&menu, &search), "menu/openwith-editor");
    let index = search.selected.unwrap();
    assert!(search.label(&menu, index).0.ends_with(" › Editor"));
    assert!(!search.can_pin(&menu, index));
    // They come after the menu's own matches and do not take the selection.
    let mut search = searching(&menu, "cop");
    search.set_apps(&menu, vec![item("openwith-x", "Cop")]);
    assert_eq!(selected(&menu, &search), "menu/copy");
    // Without a query the menu is the usual one.
    let search = searching(&menu, "");
    assert!(!shown(&menu, &search).contains(&"openwith-x".to_owned()));
}

#[test]
fn formats_of_a_path_are_found_with_their_menu_in_front() {
    let menu = sample();
    let formats = vec![
        item("copy-as-name", "Solo el nombre"),
        item("copy-as-uri", "URI de archivo"),
    ];
    let mut search = MenuSearch::new(&menu, Some(Vec::new()), true).with_formats(formats);
    let mut look = |query: &str| {
        search.query = rune::TextEdit::new(query);
        search.query_changed(&menu);
        (shown(&menu, &search), selected(&menu, &search))
    };
    assert_eq!(
        look("uri"),
        (
            vec!["copy-as-uri".to_owned()],
            "menu/copy-as-uri".to_owned()
        )
    );
    assert!(!look("").0.contains(&"copy-as-uri".to_owned()));
    // The applications arrive later and take the places after them.
    look("nombre");
    let index = search.selected.unwrap();
    let label = search.label(&menu, index).0;
    assert!(label.ends_with(" › Solo el nombre"), "{label}");
    assert!(!label.contains('…') && !search.can_pin(&menu, index));
    search.set_apps(&menu, vec![item("openwith-x", "Nombre")]);
    assert_eq!(shown(&menu, &search), ["openwith-x", "copy-as-name"]);
    assert_eq!(selected(&menu, &search), "menu/copy-as-name");
    assert_eq!(search.label(&menu, index).0, label);
}

/// From the file menu to the clipboard text, with the list and with the search.
#[test]
fn the_file_menu_opens_and_searches_the_formats() {
    on_big_stack(|| {
        let mut s = AppState::default();
        let folder = std::env::temp_dir().join("cajonera-formats");
        s.workspace
            .open_tab(folder.clone(), cajonera_core::ViewMode::Details);
        let tx = &mut Tx::default();
        super::super::keys::open_context_menu(&mut s, None, tx);
        let overlays = &s.shell.overlays;
        let (menu, search) = (
            overlays.menu.as_ref().unwrap(),
            overlays.menu_search.as_ref().unwrap(),
        );
        assert!(search.formats.iter().any(|item| item.key == "copy-as-uri"));
        let at = menu
            .items
            .iter()
            .position(|item| item.key == "copy-path-as")
            .expect("the entry of the open folder");
        let formats = search.formats.len();
        run(&mut s, at, tx);
        let overlays = &s.shell.overlays;
        assert_eq!(overlays.menu.as_ref().unwrap().items.len(), formats);
        assert!(overlays.menu_search.is_none());
    });
}

// ---- pinned -----------------------------------------------------------------------

#[test]
fn pinned_entries_go_first_once_and_only_when_they_apply() {
    let menu = sample();
    let pins = ["trash", "unknown", "paste", "copy"].map(str::to_owned);
    let search = MenuSearch::new(&menu, Some(pins.to_vec()), true);
    assert_eq!(
        shown(&menu, &search),
        [
            "trash",
            "copy",
            "-",
            "open",
            "open-with",
            "-",
            "copy-path",
            "paste",
            "-",
            "add-bookmark",
            "delete"
        ]
    );
    assert_eq!(selected(&menu, &search), "menu/trash");
}

#[test]
fn pinning_a_whole_group_leaves_no_double_separator() {
    let menu = sample();
    let pins = ["open", "open-with"].map(str::to_owned);
    let rows = shown(&menu, &MenuSearch::new(&menu, Some(pins.to_vec()), true));
    assert_eq!(rows[..4], ["open", "open-with", "-", "copy"]);
    assert!(!rows.windows(2).any(|two| two == ["-", "-"]));
}

#[test]
fn a_pinned_destructive_entry_is_not_what_enter_runs() {
    let menu = sample();
    let search = MenuSearch::new(&menu, Some(vec!["delete".into()]), true);
    assert_eq!(shown(&menu, &search)[0], "delete");
    assert_eq!(selected(&menu, &search), "menu/open");
}

#[test]
fn a_menu_opened_with_the_pointer_selects_nothing_until_a_key_moves() {
    let menu = sample();
    let mut search = MenuSearch::new(&menu, Some(Vec::new()), false);
    assert_eq!(selected(&menu, &search), "");
    assert_eq!(
        hear(&mut search, &menu, Key::Enter, Mods::NONE),
        Action::Handled
    );
    hear(&mut search, &menu, Key::Down, Mods::NONE);
    assert_eq!(selected(&menu, &search), "menu/open");
}

// ---- keyboard ---------------------------------------------------------------------

#[test]
fn arrows_home_end_and_tab_move_over_entries_that_can_run() {
    let menu = sample();
    let mut search = MenuSearch::new(&menu, Some(Vec::new()), true);
    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    for (key, mods, expected) in [
        (Key::Down, Mods::NONE, "menu/open-with"),
        (Key::Tab, Mods::NONE, "menu/copy"),
        (Key::Tab, shift, "menu/open-with"),
        (Key::End, Mods::NONE, "menu/delete"),
        (Key::Down, Mods::NONE, "menu/open"),
        (Key::Up, Mods::NONE, "menu/delete"),
        (Key::Home, Mods::NONE, "menu/open"),
        (Key::PageDown, Mods::NONE, "menu/delete"),
        (Key::PageUp, Mods::NONE, "menu/open"),
    ] {
        assert_eq!(hear(&mut search, &menu, key, mods), Action::Moved);
        assert_eq!(selected(&menu, &search), expected);
    }
    for _ in 0..3 {
        hear(&mut search, &menu, Key::Down, Mods::NONE);
    }
    // Copy path is followed by a disabled entry and a separator.
    hear(&mut search, &menu, Key::Down, Mods::NONE);
    assert_eq!(selected(&menu, &search), "menu/add-bookmark");
}

#[test]
fn escape_clears_the_query_and_then_closes() {
    let menu = sample();
    let mut search = searching(&menu, "cop");
    assert_eq!(
        hear(&mut search, &menu, Key::Escape, Mods::NONE),
        Action::Handled
    );
    assert_eq!(search.query.text, "");
    assert_eq!(selected(&menu, &search), "menu/open");
    assert_eq!(
        hear(&mut search, &menu, Key::Escape, Mods::NONE),
        Action::Close
    );
}

#[test]
fn a_space_does_not_start_a_query_but_goes_inside_one() {
    let menu = sample();
    let space = || Key::Text(" ".into());
    let mut search = searching(&menu, "");
    assert_eq!(
        hear(&mut search, &menu, space(), Mods::NONE),
        Action::Handled
    );
    let mut search = searching(&menu, "copiar");
    assert_eq!(
        hear(&mut search, &menu, space(), Mods::NONE),
        Action::Ignored
    );
}

// ---- in the window ------------------------------------------------------------------

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("spawn test thread")
        .join()
        .expect("test thread panicked");
}

fn state_with(menu: MenuView, dir: &Path) -> AppState {
    let mut state = AppState {
        config: Some(ConfigFile::load(dir.join("config.toml"))),
        ..AppState::default()
    };
    state.sync_shell();
    state
        .shell
        .overlays
        .open_menu(menu, Some((40.0, 40.0)), None);
    state
}

fn window(menu: MenuView, dir: &Path, height: f32) -> Runtime<AppState> {
    let mut rt = Runtime::new(
        state_with(menu, dir),
        app_view,
        (1180.0, height),
        Env::new(true, 1.0),
    );
    rt.update(|s, tx| attach(s, true, tx));
    settle(&mut rt);
    rt
}

fn settle<S: 'static>(rt: &mut Runtime<S>) {
    for _ in 0..3 {
        let _ = rt.frame(1.0);
    }
}

fn press<S: 'static>(rt: &mut Runtime<S>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn write<S: 'static>(rt: &mut Runtime<S>, text: &str) {
    for ch in text.chars() {
        press(rt, Key::Text(ch.to_string()), Mods::NONE);
    }
}

fn rect<S: 'static>(rt: &Runtime<S>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is mounted"))
        .target
}

fn window_search(rt: &Runtime<AppState>) -> &MenuSearch {
    rt.state.shell.overlays.menu_search.as_ref().expect("open")
}

#[test]
fn typing_filters_without_a_click_and_enter_runs_the_selected_entry() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut menu = sample();
        menu.items[7] = item("new-folder", "Añadir carpeta").action(MenuCmd::NewFolder);
        let mut rt = window(menu, dir.path(), 760.0);
        write(&mut rt, "añad");
        assert_eq!(window_search(&rt).query.text, "añad");
        assert!(rt.find("menu/new-folder").is_some());
        assert!(rt.find("menu/copy").is_none());
        press(&mut rt, Key::Enter, Mods::NONE);
        assert!(rt.state.shell.overlays.menu.is_none());
        assert!(rt.state.shell.overlays.menu_search.is_none());
        assert!(rt.state.shell.overlays.name_dialog.is_some());
    });
}

#[test]
fn the_window_menu_keeps_its_place_and_width_while_typing() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        for height in [760.0, 320.0] {
            let mut rt = window(sample(), dir.path(), height);
            let before = (rect(&rt, "overlay/menu"), rect(&rt, FIELD));
            assert!(before.0[1] + before.0[3] <= height, "{before:?}");
            for letter in ["c", "o", "z"] {
                write(&mut rt, letter);
                let now = (rect(&rt, "overlay/menu"), rect(&rt, FIELD));
                assert_eq!(now.0[..3], before.0[..3], "after {letter}");
                assert_eq!(now.1, before.1, "after {letter}");
            }
            assert!(rt.find("menu/empty").is_some(), "says nothing matches");
        }
    });
}

#[test]
fn escape_in_the_window_clears_then_closes() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = window(sample(), dir.path(), 760.0);
        write(&mut rt, "co");
        press(&mut rt, Key::Escape, Mods::NONE);
        assert_eq!(window_search(&rt).query.text, "");
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(rt.state.shell.overlays.menu.is_none());
    });
}

fn saved_pins(dir: &Path) -> Vec<String> {
    ConfigFile::load(dir.join("config.toml"))
        .config()
        .context_menu
        .pinned
        .clone()
}

#[test]
fn pins_are_saved_from_the_keyboard_and_the_mouse() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "[context-menu]\npinned = [\"not-here\"]\n",
        )
        .unwrap();
        let mut rt = window(sample(), dir.path(), 760.0);
        write(&mut rt, "ruta");
        press(&mut rt, Key::Command('p'), CTRL);
        assert_eq!(saved_pins(dir.path()), ["not-here", "copy-path"]);
        press(&mut rt, Key::Escape, Mods::NONE);
        rt.click("menu/trash/pin");
        settle(&mut rt);
        assert_eq!(saved_pins(dir.path()), ["not-here", "copy-path", "trash"]);
        assert!(
            rt.state.shell.overlays.menu.is_some(),
            "the menu stays open"
        );
        let menu = sample();
        assert_eq!(
            shown(&menu, window_search(&rt))[..2],
            ["copy-path", "trash"]
        );
        // Alt+Down swaps the selected one with the next.
        press(&mut rt, Key::Home, Mods::NONE);
        press(&mut rt, Key::Down, ALT);
        assert_eq!(saved_pins(dir.path()), ["not-here", "trash", "copy-path"]);
        rt.click("menu/trash/pin");
        settle(&mut rt);
        assert_eq!(saved_pins(dir.path()), ["not-here", "copy-path"]);
    });
}

#[test]
fn the_field_names_the_selected_option() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = window(sample(), dir.path(), 760.0);
        write(&mut rt, "co");
        let roles: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| ["listbox", "option", "dialog"].contains(&e.role))
            .map(|e| e.role.to_string())
            .collect();
        assert!(roles.iter().any(|role| role == "dialog"), "{roles:?}");
        assert!(roles.iter().any(|role| role == "listbox"), "{roles:?}");
        assert!(roles.iter().any(|role| role == "option"), "{roles:?}");
        assert_eq!(
            window_search(&rt).spoken(&sample()),
            t_args(
                "menu.search.selected",
                &[
                    ("name", "Copiar".into()),
                    ("position", "1".into()),
                    ("total", "3".into())
                ]
            )
        );
    });
}

#[test]
fn a_loaded_application_list_only_reaches_the_menu_that_asked() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = window(sample(), dir.path(), 760.0);
        write(&mut rt, "edi");
        let list = || {
            let list = vec![("editor".to_owned(), "Editor".to_owned())];
            let task = rune::task::spawn_reply("test-apps", None, move || list).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            task
        };
        let serial = rt.state.shell.overlays.menu_serial;
        let file = dir.path().join("a.txt");
        rt.state.menu_apps_job = Some((serial.wrapping_sub(1), file.clone(), list()));
        assert!(!poll_apps(&mut rt.state));
        assert!(rt.state.menu_apps_job.is_none(), "an old list is dropped");
        assert!(shown(&sample(), window_search(&rt)).is_empty());

        rt.state.menu_apps_job = Some((serial, file.clone(), list()));
        assert!(poll_apps(&mut rt.state));
        let menu = sample();
        let search = window_search(&rt);
        assert_eq!(selected(&menu, search), "menu/openwith-editor");
        let app = search.item(&menu, search.selected.unwrap()).unwrap();
        assert_eq!(app.action, MenuCmd::OpenWithApp);
        assert_eq!(app.target.as_ref(), Some(&file));
        assert_eq!(app.arg.as_deref(), Some("editor"));
    });
}

/// Where "Open with" is a list, it starts loading with the first letter and not before.
#[cfg(unix)]
#[test]
fn applications_start_loading_with_the_first_letter() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_with(sample(), dir.path());
        let root = dir.path().to_path_buf();
        state
            .workspace
            .open_tab(&root, cajonera_core::ViewMode::Details);
        let path = root.join("a.txt");
        let entry = cajonera_core::FileEntry {
            id: 0,
            parent: Some(cajonera_core::SharedPath::new(&root)),
            name: std::ffi::OsStr::new("a.txt").into(),
            kind: cajonera_core::EntryKind::File,
            hidden: false,
            readonly: false,
            size: Some(1),
            modified: None,
            mime: None,
            icon: cajonera_core::SharedStr::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        };
        let files = state.files_pane_mut();
        files.change_directory(root, vec![entry]);
        files.files_mut().selection.select_only(&path);
        state.shell.overlays.menu_search = Some(MenuSearch::new(&sample(), Some(Vec::new()), true));
        request_apps(&mut state);
        assert!(
            state.menu_apps_job.is_none(),
            "opening the menu loads nothing"
        );
        let search = state.shell.overlays.menu_search.as_mut().unwrap();
        search.query = rune::TextEdit::new("e");
        request_apps(&mut state);
        let (_, asked, _) = state.menu_apps_job.as_ref().expect("loading");
        assert_eq!(asked, &path);
        let search = state.shell.overlays.menu_search.as_ref().unwrap();
        assert_eq!(search.apps_state, Apps::Loading);
    });
}

/// What a native popup does not hear (on Windows, every letter) reaches the field the
/// window keeps for it.
#[test]
fn the_window_hears_the_letters_of_a_menu_in_a_popup() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = Runtime::new(
            state_with(sample(), dir.path()),
            app_view,
            (1180.0, 760.0),
            Env::new(true, 1.0),
        );
        rt.update(|s, tx| {
            attach(s, true, tx);
            let serial = s.shell.overlays.menu_serial;
            s.floating_menu.pretend_native(serial);
        });
        settle(&mut rt);
        assert!(rt.find("overlay/menu").is_none(), "drawn by the popup");
        write(&mut rt, "rut");
        assert_eq!(window_search(&rt).query.text, "rut");
        assert_eq!(selected(&sample(), window_search(&rt)), "menu/copy-path");
        press(&mut rt, Key::Command('p'), CTRL);
        assert_eq!(saved_pins(dir.path()), ["copy-path"]);
        press(&mut rt, Key::Escape, Mods::NONE);
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(rt.state.shell.overlays.menu.is_none());
    });
}

#[test]
fn the_widest_entry_fits_with_its_shortcut_and_pin() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let label = "Una acción con un nombre bastante largo";
        let mut menu = sample();
        menu.items[3] = MenuItemView {
            shortcut: Some("Ctrl+Shift+C".into()),
            ..item("copy", label)
        };
        let rt = window(menu, dir.path(), 760.0);
        let shown = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(label))
            .expect("label")
            .target;
        let natural = rune::text::measure(label, &[], TYPE_BODY.rune(), None).0;
        assert!(shown[2] >= natural, "{shown:?} cuts {natural}");
        let (pin, frame) = (rect(&rt, "menu/copy/pin"), rect(&rt, "overlay/menu"));
        assert!(pin[0] + pin[2] <= frame[0] + frame[2]);
    });
}
