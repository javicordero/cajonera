use super::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::config::{Paths, SessionStore};
use cajonera_core::session::{SessionRestoreMode, Workspace, snapshot_from_workspace};
use cajonera_core::{ListingState, SortBy, SortSpec, SplitAxis, ViewMode};

use crate::views::toolbar::ViewMode as Pick;

const NEWEST_FIRST: SortSpec = SortSpec {
    by: SortBy::Modified,
    dirs_first: true,
    natural: true,
    reverse: true,
};

fn at(path: &str) -> PathBuf {
    let home = if cfg!(windows) {
        r"C:\Users\ana"
    } else {
        "/home/ana"
    };
    path.split('/')
        .fold(PathBuf::from(home), |dir, name| dir.join(name))
}

/// A window at Documents, with no core: listings never complete.
fn window() -> AppState {
    let mut s = AppState {
        workspace: Workspace::new(),
        ..AppState::default()
    };
    s.workspace.open_tab(at("Documents"), ViewMode::Details);
    s.activate_visible_panes();
    s
}

fn go(s: &mut AppState, path: &str) {
    let pane = s.active_pane_id().unwrap();
    s.open_path(pane, at(path), true);
}

/// Mode, sort key and icon size on screen in the active pane.
fn shown(s: &AppState) -> (ViewMode, SortBy, u16) {
    let pane = s.workspace.active_pane().unwrap();
    let look = live(s, pane);
    let files = &s.files[&pane.id];
    assert_eq!(files.mode(), look.mode, "the file view follows the pane");
    assert_eq!(files.sort(), look.sort);
    (look.mode, look.sort.by, look.icon_size)
}

const NORMAL: (ViewMode, SortBy, u16) = (ViewMode::Details, SortBy::Name, 64);
const BIG_ICONS: (ViewMode, SortBy, u16) = (ViewMode::Grid, SortBy::Name, 128);

/// Photos in big icons, as the user would do it. Leaves the pane there.
fn save_photos(s: &mut AppState) {
    go(s, "Photos");
    s.set_view_mode(Pick::Icons);
    pick_icon_size(s, 128);
    run(s, FolderViewCmd::Save);
}

#[test]
fn sliders_follow_navigation_until_remember_here_and_restore_persisted_defaults() {
    use crate::views::sizing::{Details, Zoom, change};
    use cajonera_core::config::ConfigFile;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut s = window();
    s.config = Some(ConfigFile::load(&path));
    change(&mut s, Details, 42, true, Some(Pick::Details));
    change(&mut s, Zoom, 73, true, Some(Pick::Icons));
    go(&mut s, "Music");
    assert_eq!(shown(&s).2, 73);
    assert_eq!(s.files_pane().unwrap().files().density.details_row(), 42.);
    change(&mut s, Details, 20, false, Some(Pick::Details));
    change(&mut s, Details, 18, true, Some(Pick::Details));
    change(&mut s, Zoom, 28, true, Some(Pick::Icons));
    run(&mut s, FolderViewCmd::Save);
    assert_eq!(shown(&s).2, 28);
    let config = ConfigFile::load(&path);
    assert_eq!(config.config().appearance.sizes["details"], 42);
    assert_eq!(config.config().appearance.icon_size, 73);
    change(&mut s, Zoom, 35, true, Some(Pick::Icons));
    go(&mut s, "Downloads");
    assert_eq!(shown(&s).2, 73);
    assert_eq!(s.files_pane().unwrap().files().density.details_row(), 42.);
    change(&mut s, Details, 51, true, Some(Pick::Details));
    go(&mut s, "Music");
    assert_eq!(shown(&s).2, 35);
    assert_eq!(s.files_pane().unwrap().files().density.details_row(), 18.);
    run(&mut s, FolderViewCmd::UseNormal);
    assert_eq!(s.files_pane().unwrap().files().density.details_row(), 51.);
}

#[test]
fn remembered_spacing_stays_with_its_folder() {
    let mut s = window();
    go(&mut s, "Photos");
    let local = crate::views::files::Density::custom([46, 28, 21, 17]);
    s.files_pane_mut().files_mut().density = local;
    run(&mut s, FolderViewCmd::Save);
    go(&mut s, "Downloads");
    assert_eq!(s.files_pane().unwrap().files().density, s.file_density);
    go(&mut s, "Photos");
    assert_eq!(s.files_pane().unwrap().files().density, local);
}

#[test]
fn each_folder_opens_with_its_view_and_the_rest_with_the_normal_one() {
    let mut s = window();
    save_photos(&mut s);
    assert_eq!(shown(&s), BIG_ICONS);

    go(&mut s, "Downloads");
    assert_eq!(shown(&s), NORMAL, "the view of Photos stays in Photos");
    let pane = s.active_pane_id().unwrap();
    s.set_view_mode(Pick::List);
    s.request_sort(pane, NEWEST_FIRST);
    run(&mut s, FolderViewCmd::Save);

    go(&mut s, "Documents");
    assert_eq!(shown(&s), NORMAL);
    go(&mut s, "Photos");
    assert_eq!(shown(&s), BIG_ICONS);
    go(&mut s, "Downloads");
    assert_eq!(shown(&s), (ViewMode::List, SortBy::Modified, 64));
    assert_eq!(s.pane(pane).unwrap().dir.sort, NEWEST_FIRST);

    s.back();
    assert_eq!(shown(&s), BIG_ICONS);
    s.back();
    assert_eq!(shown(&s), NORMAL);
    s.forward();
    assert_eq!(shown(&s), BIG_ICONS);
}

#[test]
fn trying_another_view_saves_nothing() {
    let mut s = window();
    s.set_view_mode(Pick::List);
    go(&mut s, "Music");
    assert!(s.folder_views.library.is_empty());
    assert_eq!(
        shown(&s).0,
        ViewMode::List,
        "the normal view follows the pane"
    );

    s.set_view_mode(Pick::Details);
    save_photos(&mut s);
    s.set_view_mode(Pick::List);
    step(&mut s, -1);
    assert!(hint(&s).unwrap().changed);
    assert_eq!(s.folder_views.library.len(), 1);
    go(&mut s, "Music");
    assert_eq!(shown(&s), NORMAL, "a change in Photos does not leave it");
    go(&mut s, "Photos");
    assert_eq!(shown(&s), BIG_ICONS, "nor does it touch what was saved");
    assert!(!hint(&s).unwrap().changed);
}

fn step(s: &mut AppState, steps: i32) {
    s.step_icon_size(s.active_pane_id().unwrap(), steps);
}

#[test]
fn folders_inside_follow_the_nearest_one_that_applies_its_view() {
    let mut s = window();
    save_photos(&mut s);
    go(&mut s, "Photos/Summer");
    assert_eq!(shown(&s), NORMAL);
    go(&mut s, "Photos");
    run(&mut s, FolderViewCmd::ToggleBelow);

    go(&mut s, "Photos/Summer/Day 1");
    assert_eq!(shown(&s), BIG_ICONS);
    let origin = &s.workspace.active_pane().unwrap().folder_view.origin;
    assert_eq!(*origin, ViewOrigin::Inherited(at("Photos")));

    // Its own view wins, and so does asking for the normal one.
    s.set_view_mode(Pick::List);
    run(&mut s, FolderViewCmd::Save);
    assert_eq!(shown(&s).0, ViewMode::List);
    run(&mut s, FolderViewCmd::UseNormal);
    assert_eq!(shown(&s), NORMAL);
    go(&mut s, "Photos/Summer");
    assert_eq!(shown(&s), BIG_ICONS);
    go(&mut s, "Photos/Summer/Day 1");
    assert_eq!(shown(&s), NORMAL);
    run(&mut s, FolderViewCmd::UseInherited);
    assert_eq!(shown(&s), BIG_ICONS);

    go(&mut s, "Photos");
    run(&mut s, FolderViewCmd::UseNormal);
    assert_eq!(shown(&s), NORMAL);
    assert!(s.folder_views.library.is_empty());
    assert!(hint(&s).is_none());
}

#[test]
fn icon_size_belongs_to_the_folder_that_saved_it() {
    let mut s = window();
    s.set_view_mode(Pick::Icons);
    save_photos(&mut s);
    assert_eq!(s.icon_size, 64, "the normal size comes back");
    step(&mut s, -2);
    assert_eq!(shown(&s).2, 112);
    assert_eq!(icon_size(&s), 112);
    assert_eq!(s.icon_size, 64);
    reset_icon_size(&mut s);
    assert_eq!(shown(&s).2, 128, "Ctrl+0 goes back to the saved size");

    // Changing the normal size leaves the saved one alone.
    s.set_icon_size(80);
    assert_eq!(shown(&s).2, 128);
    go(&mut s, "Documents");
    assert_eq!(shown(&s).2, 80);
    step(&mut s, 1);
    go(&mut s, "Music");
    assert_eq!(shown(&s).2, 88, "and the normal one still follows the pane");
}

#[test]
fn grouping_is_saved_with_the_folder() {
    let mut s = window();
    go(&mut s, "Downloads");
    s.set_view_mode(Pick::Icons);
    s.toggle_group_by_kind();
    run(&mut s, FolderViewCmd::Save);
    go(&mut s, "Photos");
    assert!(!s.files_pane().unwrap().group_by_kind());
    go(&mut s, "Downloads");
    assert!(s.files_pane().unwrap().group_by_kind());
}

#[test]
fn panes_on_the_same_folder_share_what_is_saved_and_nothing_else() {
    let mut s = window();
    go(&mut s, "Photos");
    let first = s.active_pane_id().unwrap();
    assert!(s.split_pane(SplitAxis::Horizontal));
    let second = s.active_pane_id().unwrap();
    assert_ne!(first, second);

    s.set_view_mode(Pick::List);
    assert_eq!(s.pane(first).unwrap().view, ViewMode::Details);
    run(&mut s, FolderViewCmd::Save);
    for pane in [first, second] {
        assert_eq!(s.pane(pane).unwrap().view, ViewMode::List);
        assert_eq!(s.files[&pane].mode(), ViewMode::List);
    }
    // Trying something in one pane stays in that pane.
    s.set_view_mode(Pick::Icons);
    assert_eq!(s.pane(first).unwrap().view, ViewMode::List);
    // The other pane leaves with the normal view it had.
    s.open_path(first, at("Music"), true);
    assert_eq!(s.pane(first).unwrap().view, ViewMode::Details);
}

#[test]
fn new_panes_and_tabs_take_the_normal_view_not_the_saved_one() {
    let open: [fn(&mut AppState); 5] = [
        |s| {
            let mut file = cajonera_core::config::ConfigFile::from_source(PathBuf::new(), "");
            file.config_mut().home.new_tab = cajonera_core::config::NewTab::Current;
            s.config = Some(file);
            s.new_tab();
        },
        |s| {
            let tab = s.workspace.active_tab().unwrap().id.0.to_string();
            s.duplicate_tab(&tab);
        },
        |s| assert!(s.split_pane(SplitAxis::Vertical)),
        AppState::toggle_split,
        |s| {
            s.apply_layout_preset(session::LayoutPreset::DualVertical);
            assert!(s.focus_pane_index(1));
        },
    ];
    for open in open {
        let mut s = window();
        save_photos(&mut s);
        let before = s.active_pane_id();
        open(&mut s);
        assert_ne!(s.active_pane_id(), before);
        assert_eq!(shown(&s), BIG_ICONS, "the folder opens with its view");
        go(&mut s, "Documents");
        assert_eq!(shown(&s), NORMAL);
    }

    // A default new tab opens Home, and navigating from it uses the normal view.
    let mut s = window();
    save_photos(&mut s);
    s.new_tab();
    assert!(s.on_home());
    go(&mut s, "Documents");
    assert_eq!(shown(&s), NORMAL);
}

#[test]
fn saved_layouts_open_each_folder_with_its_view() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("Photos");
    std::fs::create_dir(&photos).unwrap();
    let mut s = window();
    let look = FolderLook {
        spacing: None,
        mode: ViewMode::Grid,
        sort: NEWEST_FIRST,
        icon_size: 96,
        group_by_kind: false,
    };
    s.folder_views.library.set(&photos, Some(look), false);
    let mut file = cajonera_core::config::ConfigFile::from_source("config.toml", "");
    file.config_mut().layouts = vec![cajonera_core::config::SavedLayout {
        name: "work".into(),
        root: cajonera_core::config::SavedLayoutNode::Leaf { path: photos },
    }];
    s.config = Some(file);
    assert!(s.apply_saved_layout(0, true));
    assert_eq!(shown(&s), (ViewMode::Grid, SortBy::Modified, 96));
}

#[test]
fn a_reopened_tab_follows_the_folder_and_keeps_its_normal_view() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("Photos");
    std::fs::create_dir(&photos).unwrap();
    let mut s = window();
    s.new_tab();
    let pane = s.active_pane_id().unwrap();
    s.open_path(pane, photos, true);
    s.set_view_mode(Pick::Icons);
    pick_icon_size(&mut s, 128);
    run(&mut s, FolderViewCmd::Save);
    let tab = s.workspace.active_tab().unwrap().id.0.to_string();
    s.close_tab(tab);
    assert!(s.reopen_closed_tab());
    assert_eq!(shown(&s), BIG_ICONS);
    go(&mut s, "Documents");
    assert_eq!(shown(&s), NORMAL);
}

#[test]
fn the_session_keeps_the_normal_view_and_the_folder_wins_on_restore() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("Photos");
    std::fs::create_dir(&photos).unwrap();
    let mut s = window();
    let pane = s.active_pane_id().unwrap();
    s.request_sort(pane, NEWEST_FIRST);
    s.open_path(pane, photos.clone(), true);
    s.set_view_mode(Pick::Icons);
    s.request_sort(pane, SortSpec::default());
    pick_icon_size(&mut s, 128);
    run(&mut s, FolderViewCmd::Save);

    let snapshot = snapshot_from_workspace(&s.workspace, Default::default(), Default::default());
    let restore = |library: FolderViewLibrary| {
        let outcome = session::restore(&snapshot, SessionRestoreMode::Last, dir.path());
        let mut s = AppState {
            workspace: outcome.workspace,
            ..AppState::default()
        };
        s.folder_views.library = library;
        s.activate_visible_panes();
        s
    };
    let mut restored = restore(s.folder_views.library.clone());
    assert_eq!(shown(&restored), BIG_ICONS);
    go(&mut restored, "Documents");
    assert_eq!(shown(&restored), (ViewMode::Details, SortBy::Modified, 64));

    // Without the saved folder, the session has a sensible view left.
    let restored = restore(FolderViewLibrary::default());
    assert_eq!(shown(&restored), (ViewMode::Details, SortBy::Modified, 64));
}

#[test]
fn a_renamed_folder_keeps_its_view() {
    let mut s = window();
    save_photos(&mut s);
    run(&mut s, FolderViewCmd::ToggleBelow);
    go(&mut s, "Pictures/Summer");
    assert_eq!(shown(&s), NORMAL);
    let moved = cajonera_core::UiEvent::FoldersMoved(vec![(at("Photos"), at("Pictures"))]);
    assert!(crate::poll::apply_event(&mut s, moved));
    assert_eq!(shown(&s), BIG_ICONS, "open panes notice it");
    go(&mut s, "Photos");
    assert_eq!(shown(&s), NORMAL);
}

#[test]
fn clearing_everything_takes_every_pane_back_to_the_normal_view() {
    let mut s = window();
    save_photos(&mut s);
    s.new_tab();
    go(&mut s, "Documents");
    clear(&mut s);
    assert!(s.folder_views.library.is_empty());
    let first = s.workspace.tabs()[0].id.0.to_string();
    s.select_tab(first);
    assert_eq!(shown(&s), NORMAL);
}

#[test]
fn the_menu_offers_only_what_applies() {
    let mut s = window();
    crate::i18n::set_language(crate::i18n::Locale::En);
    let state = |s: &AppState| -> Vec<(String, bool, bool)> {
        let menu = menu_model(s).unwrap();
        menu.items
            .iter()
            .filter(|item| !item.separator)
            .map(|item| (item.key.clone(), item.enabled, item.checked))
            .collect()
    };
    let item = |key: &str, enabled, checked| (format!("folder-view-{key}"), enabled, checked);
    go(&mut s, "Photos");
    assert_eq!(
        state(&s),
        [
            item("save", true, false),
            item("below", true, false),
            item("normal", false, false)
        ]
    );
    run(&mut s, FolderViewCmd::ToggleBelow);
    assert_eq!(
        state(&s),
        [
            item("save", false, true),
            item("below", true, true),
            item("normal", true, false)
        ]
    );
    go(&mut s, "Photos/Summer");
    run(&mut s, FolderViewCmd::UseNormal);
    assert_eq!(
        state(&s),
        [
            item("save", true, false),
            item("below", true, false),
            item("normal", false, false),
            item("inherit", true, false)
        ]
    );
    s.bookmarks.active = true;
    assert!(menu_model(&s).is_none() && hint(&s).is_none());
}

struct NoWake;
impl cajonera_core::Wake for NoWake {
    fn wake(&self) {}
}

/// A launched window whose state lives in `root`.
fn launched(root: &Path) -> AppState {
    let core = cajonera_core::CoreHandle::start(cajonera_core::Config::default(), Arc::new(NoWake));
    let mut s = AppState {
        core: Some(core.unwrap()),
        paths: Some(Paths::with_roots(
            root.join("config"),
            root.join("state"),
            root.join("cache"),
        )),
        home: Some(root.to_path_buf()),
        shell: crate::views::shell::ShellView::launch(),
        ..AppState::default()
    };
    let launch = crate::startup::load_fixture(&s);
    crate::poll::install(&mut s, launch);
    s
}

/// Apply core events until the listing is on screen, checking what is drawn after each.
fn settle(s: &mut AppState, mut check: impl FnMut(&AppState)) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let pane = s.workspace.active_pane().unwrap();
        let done = pane.dir.state == ListingState::Complete;
        if done && !s.files[&pane.id].is_refreshing() {
            return;
        }
        assert!(Instant::now() < deadline, "the listing never finished");
        let events = s.core.as_ref().unwrap().events.clone();
        if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
            crate::poll::apply_event(s, event);
            check(s);
        }
    }
}

#[test]
fn a_saved_folder_is_never_drawn_out_of_order() {
    let dir = tempfile::tempdir().unwrap();
    let downloads = dir.path().join("Downloads");
    std::fs::create_dir(&downloads).unwrap();
    let start = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let count = 600;
    for n in 0..count {
        let file = std::fs::File::create(downloads.join(format!("{n:03}.txt"))).unwrap();
        // Neither the names nor the order on disk match the dates.
        let age = Duration::from_secs((n * 7919 % count) as u64 * 60);
        file.set_modified(start + age).unwrap();
    }
    let mut s = launched(dir.path());
    settle(&mut s, |_| {});
    let look = FolderLook {
        spacing: None,
        mode: ViewMode::List,
        sort: NEWEST_FIRST,
        icon_size: 64,
        group_by_kind: false,
    };
    s.folder_views.library.set(&downloads, Some(look), false);

    let pane = s.active_pane_id().unwrap();
    s.open_path(pane, downloads, true);
    assert_eq!(shown(&s).0, ViewMode::List, "from the first frame");
    let sorted = |s: &AppState| {
        let rows = s.files_pane().unwrap().entries();
        assert!(
            rows.windows(2)
                .all(|pair| pair[0].modified >= pair[1].modified),
            "rows out of order were on screen"
        );
    };
    settle(&mut s, sorted);
    assert_eq!(s.files_pane().unwrap().entries().len(), count);
}

#[test]
fn saved_views_survive_a_restart_and_a_damaged_file_does_not_stop_the_launch() {
    crate::i18n::set_language(crate::i18n::Locale::En);
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("Photos");
    std::fs::create_dir(&photos).unwrap();
    let mut s = launched(dir.path());
    let pane = s.active_pane_id().unwrap();
    s.open_path(pane, photos.clone(), true);
    s.set_view_mode(Pick::Icons);
    pick_icon_size(&mut s, 96);
    run(&mut s, FolderViewCmd::Save);
    s.schedule_session_save();
    let paths = s.paths.clone().unwrap();
    // Closing waits for both writers.
    drop(s);
    assert!(
        SessionStore::new(paths.session_file())
            .load()
            .snapshot
            .is_some()
    );
    assert_eq!(std::fs::read_dir(&photos).unwrap().count(), 0);

    let s = launched(dir.path());
    assert_eq!(s.workspace.active_pane().unwrap().nav.current, photos);
    assert_eq!(shown(&s), (ViewMode::Grid, SortBy::Name, 96));
    drop(s);

    std::fs::write(paths.folder_views_file(), b"{ broken").unwrap();
    let s = launched(dir.path());
    assert_eq!(shown(&s).0, ViewMode::Details);
    let warned = |s: &AppState| {
        let toasts = &s.shell.overlays.toasts;
        toasts
            .iter()
            .any(|toast| toast.message == t("folder_view.damaged"))
    };
    assert!(warned(&s));
    drop(s);
    assert!(!warned(&launched(dir.path())), "it is reported once");
}

/// Draw a scene and drive it. Windows debug builds overflow the default stack.
fn in_scene(name: &'static str, test: fn(&mut rune::Runtime<AppState>)) {
    let run = move || {
        crate::i18n::set_language(crate::i18n::Locale::En);
        let mut s = AppState::default();
        let scene = crate::scenes::ALL.iter().find(|scene| scene.0 == name);
        scene.unwrap().1(&mut s);
        let env = rune::Env::new(true, 1.0);
        let mut rt = rune::Runtime::new(s, crate::app::view, (1180.0, 760.0), env);
        let _ = rt.frame(0.0);
        test(&mut rt);
    };
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn keyboard_and_screen_reader_reach_the_menu() {
    in_scene("folder-view", |rt| {
        let hint = t("folder_view.hint.own");
        assert!(rt.find_by_role("button", &hint).is_ok());

        rt.key(rune::KeyEvent {
            key: rune::Key::Command('s'),
            mods: rune::Mods {
                cmd: true,
                ctrl: true,
                shift: true,
                ..Default::default()
            },
        });
        for frame in 1..4 {
            let _ = rt.frame(frame as f64 / 60.0);
        }
        assert!(rt.state.shell.overlays.menu.is_some());
        let roles: Vec<_> = rt.elements().iter().map(|e| e.role).collect();
        assert!(roles.contains(&"menu"), "{roles:?}");
    });
}

#[test]
fn settings_ask_twice_before_clearing() {
    in_scene("preferences-files", |rt| {
        let title = t("settings.folder_views");
        let mut press = |label: &str| {
            let button = format!("{title}: {}", t(label));
            assert!(rt.find_by_role("button", &button).is_ok(), "{button}");
            rt.click("settings.folder_views.clear");
            let _ = rt.frame(1.0);
            rt.state.folder_views.library.len()
        };
        assert_eq!(press("settings.folder_views.clear"), 1);
        assert_eq!(press("settings.folder_views.confirm"), 0);
    });
}
