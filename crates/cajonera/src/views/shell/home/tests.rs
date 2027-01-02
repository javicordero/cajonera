use std::time::Duration;

use cajonera_core::config::{ConfigFile, NewTab, Paths};
use cajonera_core::nav::Location;
use cajonera_core::session::Workspace;
use cajonera_core::{SplitAxis, ViewMode};
use rune::{Env, Mods, Runtime};

use super::*;

type Window = Runtime<AppState>;

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// A window on the home page over a temporary personal folder with `docs/`, `music/` and
/// `note.txt`. There is no core: nothing is listed, opened or moved.
fn window(dir: &Path) -> Window {
    for folder in ["docs", "music"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    std::fs::write(dir.join("note.txt"), b"hi").unwrap();
    let mut workspace = Workspace::new();
    workspace.open_tab(dir.join("docs"), ViewMode::Details);
    let paths = Paths::with_roots(dir.join("cfg"), dir.join("state"), dir.join("cache"));
    let mut state = AppState {
        workspace,
        home: Some(dir.to_path_buf()),
        config: Some(ConfigFile::load(paths.config_file())),
        paths: Some(paths),
        startup: crate::state::Startup::Ready,
        ..AppState::default()
    };
    state.shell.panes.clear();
    state.go_home_page();
    let mut rt = Runtime::new(
        state,
        |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell),
        (1180.0, 760.0),
        Env::new(true, 1.0),
    );
    frames(&mut rt);
    rt
}

fn frames(rt: &mut Window) {
    // The tests also change the state directly: draw it again.
    rt.update(|_, _| {});
    for _ in 0..3 {
        let _ = rt.frame(0.3);
    }
}

fn press(rt: &mut Window, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    frames(rt);
}

fn ctrl() -> Mods {
    Mods {
        cmd: true,
        ctrl: true,
        ..Mods::NONE
    }
}

fn write(rt: &mut Window, text: &str) {
    for c in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(c.to_string()),
            mods: Mods::NONE,
        });
    }
    frames(rt);
}

/// Take the workers' answers until `done`.
fn wait(rt: &mut Window, done: impl Fn(&AppState) -> bool) {
    for _ in 0..1000 {
        rt.update(|s, tx| {
            poll(s, tx);
        });
        if done(&rt.state) {
            frames(rt);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the worker did not answer");
}

fn pane(s: &AppState) -> u32 {
    s.active_pane_id().unwrap().0
}

fn at(s: &AppState) -> Location {
    s.workspace.active_pane().unwrap().nav.current.clone()
}

fn pins(s: &AppState) -> Vec<String> {
    s.home_config()
        .pins
        .iter()
        .map(|pin| pin.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn key_of(s: &AppState, block: HomeBlock, path: &Path) -> String {
    format!("home/{}/{}/{}", pane(s), block_id(block), path.display())
}

fn pin_folder(s: &mut AppState, path: PathBuf) {
    pin_known(s, vec![(path, true)], None);
}

fn command(rt: &mut Window, action: MenuCmd, target: Option<PathBuf>, arg: Option<&'static str>) {
    rt.update(move |s, tx| run_menu_cmd(s, action, target.as_deref(), arg, tx));
    frames(rt);
}

fn toasts(s: &AppState) -> usize {
    s.shell.overlays.toasts.len()
}

#[test]
fn a_pane_shows_the_page_beside_a_pane_with_a_folder() {
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = window(dir.path());
        let page = pane(&rt.state);
        let docs = dir.path().join("docs");
        rt.state
            .workspace
            .split_active(SplitAxis::Vertical, 0.5, &docs, ViewMode::Details)
            .unwrap();
        rt.state.sync_shell();
        rt.state.activate_visible_panes();
        frames(&mut rt);
        let folder = pane(&rt.state);
        assert_ne!(page, folder);
        assert!(rt.state.is_home_pane(PaneId(page)));
        assert!(!rt.state.is_home_pane(PaneId(folder)));
        assert_eq!(rt.state.active_folder(), Some(docs.as_path()));
        assert!(!showing(&rt.state), "the keyboard is on the folder");
        assert!(rt.find(&search_key(page)).is_some());
        assert!(rt.find(&search_key(folder)).is_none());
        assert!(
            rt.state.files.contains_key(&PaneId(folder))
                && !rt.state.files.contains_key(&PaneId(page)),
            "only the folder has a listing"
        );

        rt.click(&search_key(page));
        frames(&mut rt);
        assert_eq!(pane(&rt.state), page, "a press on the page activates it");
        assert!(showing(&rt.state));
        assert_eq!(rt.state.active_folder(), None);
    });
}

#[test]
fn back_and_forward_go_through_the_page() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let docs = dir.path().join("docs");
        let s = &mut rt.state;
        assert_eq!(at(s), Location::Home);
        s.back();
        assert_eq!(at(s), Location::from(&docs));
        s.forward();
        assert_eq!(at(s), Location::Home);
        s.up();
        assert_eq!(at(s), Location::Home, "nothing above the page");
        s.navigate_to(dir.path().join("music"));
        s.back();
        assert_eq!(at(s), Location::Home);
        assert!(s.shell.active_toolbar().unwrap().path.home_page);
        assert!(!s.files.contains_key(&s.active_pane_id().unwrap()));
    });
}

#[test]
fn a_new_tab_opens_what_the_setting_says() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let docs = dir.path().join("docs");
        rt.state.navigate_to(docs.clone());
        frames(&mut rt);
        press(&mut rt, Key::Command('t'), ctrl());
        assert_eq!(at(&rt.state), Location::Home);
        assert_eq!(
            rt.presented_focus_key(),
            Some(search_key(pane(&rt.state)).as_str()),
            "ready to type"
        );

        let first = rt.state.workspace.tabs()[0].id.0.to_string();
        rt.state.duplicate_tab(&first);
        assert_eq!(at(&rt.state), Location::from(&docs), "a copy of the folder");

        let set = |s: &mut AppState, choice, folder| {
            let home = &mut s.config.as_mut().unwrap().config_mut().home;
            home.new_tab = choice;
            home.new_tab_folder = folder;
        };
        set(&mut rt.state, NewTab::Current, None);
        rt.click("tabs/new");
        assert_eq!(at(&rt.state), Location::from(&docs));
        let music = dir.path().join("music");
        set(&mut rt.state, NewTab::Folder, Some(music.clone()));
        rt.click("tabs/new");
        assert_eq!(at(&rt.state), Location::from(&music));
    });
}

#[test]
fn a_devices_page_starts_with_the_disks_even_when_hidden() {
    use crate::views::sidebar::{SidebarRowView, SidebarSectionView};
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let page = pane(&rt.state);
        let sections = &mut rt.state.shell.sidebar.sections;
        sections.retain(|section| section.id != "devices");
        sections.push(SidebarSectionView {
            id: "devices".into(),
            rows: vec![SidebarRowView {
                id: "disk".into(),
                label: "Disk".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        pin_folder(&mut rt.state, dir.path().join("docs"));
        let home = &mut rt.state.config.as_mut().unwrap().config_mut().home;
        home.set_hidden(HomeBlock::Disks, true);
        let saved = home.clone();
        let kinds = |s: &AppState| blocks(s, page).iter().map(|b| b.kind).collect::<Vec<_>>();
        assert!(!kinds(&rt.state).contains(&HomeBlock::Disks));

        show_disks_first(&mut rt.state, PaneId(page));
        frames(&mut rt);
        let shown = kinds(&rt.state);
        assert_eq!(shown[..2], [HomeBlock::Disks, HomeBlock::Pinned]);
        assert!(rt.find(&format!("home/{page}/disks")).is_some());
        assert!(rt.find(&format!("home/{page}/disks/options")).is_none());
        assert!(rt.find(&format!("home/{page}/pinned/options")).is_some());
        assert_eq!(*rt.state.home_config(), saved, "only this tab changes");
    });
}

#[test]
fn what_needs_a_folder_is_off_on_the_page() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let source = dir.path().join("note.txt");
        rt.state.clipboard.sources = vec![source];
        assert!(rt.state.paste().is_none());
        assert!(rt.state.create_folder("new").is_none());
        assert!(rt.state.create_file("new.txt").is_none());
        assert_eq!(toasts(&rt.state), 3, "each one says why");
        rt.state.start_search("note".into());
        assert!(rt.state.search.is_none());
        assert!(rt.state.selection_in_order().is_empty());
        frames(&mut rt);

        // Nothing of a listing in the bars.
        assert!(rt.find("toolbar/search").is_none());
        assert!(rt.find("toolbar/views").is_none());
        let elements = rt.elements();
        for key in ["new", "sort", "more", "paste"] {
            let button = elements
                .iter()
                .filter(|el| el.path.contains("command-bar"))
                .find(|el| {
                    el.key
                        .as_deref()
                        .is_some_and(|k| k.rsplit('/').next() == Some(key))
                });
            assert!(button.is_none_or(|el| el.disabled), "{key} is off");
        }

        // The page itself has the keyboard, not its text field.
        rt.update(|s, tx| tx.focus(format!("home/{}/customize", pane(s)), true));
        frames(&mut rt);
        rt.state.shell.overlays.toasts.clear();
        press(&mut rt, Key::Command('v'), ctrl());
        assert_eq!(toasts(&rt.state), 1);
        for (key, mods) in [
            (
                Key::Command('n'),
                Mods {
                    shift: true,
                    ..ctrl()
                },
            ),
            (Key::Function(4), Mods::NONE),
            (Key::Delete, Mods::NONE),
            (Key::Function(2), Mods::NONE),
        ] {
            press(&mut rt, key, mods);
        }
        assert!(rt.state.shell.overlays.name_dialog.is_none());
        assert!(rt.state.shell.overlays.confirm.is_none());

        // Search has a clear meaning: the page's own field.
        press(&mut rt, Key::Command('f'), ctrl());
        assert_eq!(
            rt.presented_focus_key(),
            Some(search_key(pane(&rt.state)).as_str())
        );
    });
}

#[test]
fn empty_and_hidden_blocks_take_no_room_and_the_first_time_explains_itself() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        // The folder opened before is not recorded without a core: nothing here yet.
        assert!(rt.find("home/welcome").is_some());
        assert!(blocks(&rt.state, pane(&rt.state)).is_empty());
        assert!(
            rt.find(&format!("home/{}/customize", pane(&rt.state)))
                .is_some()
        );

        pin_folder(&mut rt.state, dir.path().join("docs"));
        crate::views::shell::tags::record_recent(&mut rt.state, &dir.path().join("music"));
        frames(&mut rt);
        assert!(rt.find("home/welcome").is_none());
        let kinds = |s: &AppState| -> Vec<HomeBlock> {
            blocks(s, pane(s)).iter().map(|block| block.kind).collect()
        };
        assert_eq!(kinds(&rt.state), [HomeBlock::Pinned, HomeBlock::Recent]);

        // Past the hidden blocks, not through the empty ones.
        for _ in 0..3 {
            command(&mut rt, MenuCmd::HomeBlockUp, None, Some("recent"));
        }
        assert_eq!(kinds(&rt.state), [HomeBlock::Recent, HomeBlock::Pinned]);
        command(&mut rt, MenuCmd::HomeToggleBlock, None, Some("pinned"));
        assert_eq!(kinds(&rt.state), [HomeBlock::Recent]);
        let saved = ConfigFile::load(rt.state.paths.as_ref().unwrap().config_file());
        assert_eq!(saved.config().home, *rt.state.home_config());
        assert_eq!(saved.config().home.hidden, [HomeBlock::Pinned]);
    });
}

#[test]
fn pins_come_from_the_menu_and_from_drags() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let (docs, music, note) = (
            dir.path().join("docs"),
            dir.path().join("music"),
            dir.path().join("note.txt"),
        );
        // Nobody knows what these are: a worker looks.
        command(&mut rt, MenuCmd::TogglePin, Some(docs.clone()), None);
        wait(&mut rt, |s| s.home_page.pinning.is_empty());
        command(&mut rt, MenuCmd::TogglePin, Some(note.clone()), None);
        wait(&mut rt, |s| s.home_page.pinning.is_empty());
        assert_eq!(pins(&rt.state), ["docs", "note.txt"]);
        let folders: Vec<bool> = rt
            .state
            .home_config()
            .pins
            .iter()
            .map(|p| p.folder)
            .collect();
        assert_eq!(folders, [true, false]);

        // A dragged file goes to the gap under the pointer, and stays where it was.
        let payload = rune::DragPayload::new(crate::files_drag::FileDrag {
            sources: vec![music.clone()],
            lead: music.clone(),
            from_drawer: false,
        });
        assert!(accepts(&payload));
        let page = pane(&rt.state);
        dropped(&mut rt.state, page, &payload, Some(1));
        wait(&mut rt, |s| s.home_page.pinning.is_empty());
        assert_eq!(pins(&rt.state), ["docs", "music", "note.txt"]);
        assert!(music.is_dir() && note.is_file(), "a drop only pins");

        // Dropping it again changes nothing and says so.
        dropped(&mut rt.state, page, &payload, None);
        wait(&mut rt, |s| s.home_page.pinning.is_empty());
        assert_eq!(pins(&rt.state).len(), 3);

        command(&mut rt, MenuCmd::TogglePin, Some(docs.clone()), None);
        assert_eq!(pins(&rt.state), ["music", "note.txt"]);

        // A folder of the path bar is pinned like any other.
        let payload = rune::DragPayload::new(breadcrumbs::SegmentDrag(docs.clone()));
        assert!(accepts(&payload));
        dropped(&mut rt.state, page, &payload, Some(0));
        wait(&mut rt, |s| s.home_page.pinning.is_empty());
        assert_eq!(pins(&rt.state), ["docs", "music", "note.txt"]);
        assert!(docs.is_dir());
    });
}

#[test]
fn a_pin_moves_with_the_pointer_and_with_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let paths = ["a", "b", "c"].map(|name| dir.path().join(name));
        for path in &paths {
            pin_folder(&mut rt.state, path.clone());
        }
        frames(&mut rt);
        let keys = paths
            .clone()
            .map(|path| key_of(&rt.state, HomeBlock::Pinned, &path));
        let rect = |rt: &Window, key: &str| {
            let elements = rt.elements();
            let found = elements.iter().find(|el| el.key.as_deref() == Some(key));
            found.unwrap().target
        };
        let from = rect(&rt, &keys[0]);
        let to = rect(&rt, &keys[2]);
        let (x, y) = (from[0] + from[2] / 2.0, from[1] + from[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 20.0, y);
        let _ = rt.frame(0.016);
        // The first half of "c": the gap before it.
        let over = (to[0] + to[2] * 0.25, to[1] + to[3] / 2.0);
        rt.pointer_move(over.0, over.1);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.home_page.drop, Some((pane(&rt.state), Some(2))));
        rt.pointer_up(over.0, over.1);
        frames(&mut rt);
        assert_eq!(pins(&rt.state), ["b", "a", "c"]);
        assert_eq!(rt.state.home_page.drop, None);

        let focused = keys[0].clone();
        rt.update(move |_, tx| tx.focus(focused, true));
        frames(&mut rt);
        press(&mut rt, Key::Right, ctrl());
        assert_eq!(pins(&rt.state), ["b", "c", "a"]);
        assert_eq!(rt.presented_focus_key(), Some(keys[0].as_str()));
        press(&mut rt, Key::Delete, Mods::NONE);
        assert_eq!(pins(&rt.state), ["b", "c"]);
        assert_eq!(rt.presented_focus_key(), Some(keys[2].as_str()));
    });
}

#[test]
fn the_page_works_with_the_keyboard_alone() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let paths = ["docs", "music"].map(|name| dir.path().join(name));
        for path in &paths {
            pin_folder(&mut rt.state, path.clone());
        }
        let keys = paths
            .clone()
            .map(|path| key_of(&rt.state, HomeBlock::Pinned, &path));
        let field = search_key(pane(&rt.state));
        rt.update(|s, tx| focus_file_view(s, tx));
        frames(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
        press(&mut rt, Key::Down, Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some(keys[0].as_str()));
        press(&mut rt, Key::Right, Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some(keys[1].as_str()));

        // The menu key opens the item's menu, and Escape comes back to it.
        press(&mut rt, Key::ContextMenu, Mods::NONE);
        let menu = rt
            .state
            .shell
            .overlays
            .menu
            .clone()
            .expect("the item's menu");
        assert!(
            menu.items
                .iter()
                .any(|item| item.action == MenuCmd::PinEarlier)
        );
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(rt.state.shell.overlays.menu.is_none());
        assert_eq!(rt.presented_focus_key(), Some(keys[1].as_str()));

        press(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(at(&rt.state), Location::from(&paths[1]));
    });
}

#[test]
fn everything_on_the_page_has_a_role_and_a_name() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        pin_folder(&mut rt.state, dir.path().join("docs"));
        crate::views::shell::tags::record_recent(&mut rt.state, &dir.path().join("music"));
        record_file(&mut rt.state, &dir.path().join("note.txt"));
        crate::views::shell::tags::install(
            &mut rt.state,
            cajonera_core::tags::TagLibrary::with_defaults(),
            Default::default(),
        );
        frames(&mut rt);
        let check = |rt: &Window| {
            let elements = rt.elements();
            let ours: Vec<_> = elements
                .iter()
                .filter(|el| {
                    el.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("home/"))
                })
                .filter(|el| el.focusable || el.role == "option")
                .collect();
            assert!(ours.len() > 3, "{}", ours.len());
            for el in ours {
                assert!(!el.role.is_empty(), "{:?} has a role", el.key);
                assert!(
                    el.label
                        .as_deref()
                        .is_some_and(|label| !label.trim().is_empty()),
                    "{:?} has a name",
                    el.key
                );
            }
        };
        check(&rt);
        rt.click(&search_key(pane(&rt.state)));
        write(&mut rt, "o");
        check(&rt);
    });
}

#[test]
fn typing_finds_what_is_known_and_the_folders_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        pin_folder(&mut rt.state, dir.path().join("Música"));
        let page = pane(&rt.state);
        rt.click(&search_key(page));
        write(&mut rt, "mus");
        wait(&mut rt, |s| {
            s.home_page.completion.is_none() && !s.home_page.boxes[&page].folders.is_empty()
        });
        let found = results(&rt.state, page);
        let targets: Vec<&Target> = found.iter().map(|item| &item.target).collect();
        assert_eq!(
            targets,
            [
                &Target::Folder(dir.path().join("Música")),
                &Target::Folder(dir.path().join("music")),
                &Target::Search("mus".into()),
            ]
        );

        press(&mut rt, Key::Down, Mods::NONE);
        assert_eq!(rt.state.home_page.boxes[&page].selected, 1);
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(
            results(&rt.state, page).is_empty(),
            "Escape empties the field"
        );

        write(&mut rt, "mus");
        press(&mut rt, Key::Up, Mods::NONE);
        press(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(
            at(&rt.state),
            Location::from(dir.path()),
            "the last result searches the personal folder"
        );
        assert_eq!(
            rt.state.shell.active_toolbar().unwrap().search.query.text,
            "mus"
        );
    });
}

#[test]
fn a_typed_path_opens_once_a_worker_finds_it() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let page = pane(&rt.state);
        rt.click(&search_key(page));
        write(&mut rt, "~/nowhere");
        press(&mut rt, Key::Enter, Mods::NONE);
        wait(&mut rt, |s| s.home_page.check.is_none());
        assert_eq!(at(&rt.state), Location::Home, "still on the page");
        assert!(rt.find(&format!("home/{page}/search-error")).is_some());

        press(&mut rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some(search_key(page).as_str()));
        write(&mut rt, "~/doc");
        wait(&mut rt, |s| !s.home_page.boxes[&page].folders.is_empty());
        // Right continues into the highlighted folder.
        press(&mut rt, Key::Down, Mods::NONE);
        press(&mut rt, Key::Right, Mods::NONE);
        let text = rt.state.home_page.boxes[&page].text.text.clone();
        assert_eq!(text, format!("~{0}docs{0}", std::path::MAIN_SEPARATOR));
        assert!(rt.find(&format!("home/{page}/search-error")).is_none());
        press(&mut rt, Key::Enter, Mods::NONE);
        wait(&mut rt, |s| s.home_page.check.is_none());
        assert_eq!(at(&rt.state), Location::from(dir.path().join("docs")));
    });
}

#[test]
fn items_that_are_gone_do_not_stop_the_page() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        wait(&mut rt, |s| s.home_page.look.is_none());
        let gone = dir.path().join("gone");
        pin_folder(&mut rt.state, gone.clone());
        pin_folder(&mut rt.state, dir.path().join("docs"));
        record_file(&mut rt.state, &dir.path().join("gone.txt"));
        record_file(&mut rt.state, &dir.path().join("note.txt"));
        rt.state.reload();
        frames(&mut rt);
        let page = pane(&rt.state);
        assert!(
            rt.find(&key_of(&rt.state, HomeBlock::Pinned, &gone))
                .is_some(),
            "drawn before anyone looks at the disk"
        );
        wait(&mut rt, |s| s.home_page.look.is_none());
        let shown = pinned_items(&rt.state, "x");
        assert_eq!(
            shown.iter().map(|item| item.missing).collect::<Vec<_>>(),
            [true, false]
        );
        let recent = recent_items(&rt.state, "x", false);
        assert_eq!(recent.len(), 1, "a file that is gone is not offered");
        assert_eq!(rt.state.home_page.recent_files.paths().len(), 2);
        assert!(rt.find(&search_key(page)).is_some());
    });
}

#[test]
fn recent_files_are_bounded_local_and_clearable() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        let s = &mut rt.state;
        for i in 0..40 {
            record_file(s, &dir.path().join(format!("file-{i}.txt")));
        }
        let kept = s.home_page.recent_files.paths();
        assert_eq!(kept.len(), cajonera_core::tags::MAX_RECENTS);
        assert_eq!(
            kept[0],
            dir.path().join("file-39.txt"),
            "the last one first"
        );
        let store = RecentsStore::new(s.paths.as_ref().unwrap().recent_files_file());
        assert_eq!(store.load().paths(), kept);

        // Without the block nothing is remembered.
        change_home(s, |home| {
            home.set_hidden(HomeBlock::Recent, true);
            true
        });
        record_file(s, &dir.path().join("private.txt"));
        assert_eq!(
            s.home_page.recent_files.paths()[0],
            dir.path().join("file-39.txt")
        );

        command(&mut rt, MenuCmd::ClearRecentFiles, None, None);
        assert!(!has_recent_files(&rt.state));
        assert!(store.load().paths().is_empty());
    });
}

#[test]
fn saving_the_settings_keeps_what_changed_on_the_page_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    on_big_stack(move || {
        let mut rt = window(dir.path());
        preferences::open(&mut rt.state, true);
        if let Some(preferences::Panel::Settings { config, .. }) =
            &mut rt.state.shell.overlays.preferences
        {
            config.home.new_tab = NewTab::Current;
        }
        pin_folder(&mut rt.state, dir.path().join("docs"));
        rt.update(preferences::save_for_tests);
        for _ in 0..1000 {
            if preferences::settle(&mut rt.state) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rt.state.saving.is_none());
        assert_eq!(rt.state.home_config().new_tab, NewTab::Current);
        assert_eq!(pins(&rt.state), ["docs"]);
    });
}
