//! Launches handed to an open window: a live core, a headless window and temporary folders.

use std::sync::Arc;

use cajonera_core::session::Workspace;
use cajonera_core::{Config, CoreHandle};
use rune::{Env, Runtime};

use super::*;

struct NoWake;

impl cajonera_core::Wake for NoWake {
    fn wake(&self) {}
}

type Window = Runtime<AppState>;

/// `open/` is the folder on screen and `other/` holds enough files to need scrolling.
fn in_window(test: impl FnOnce(&mut Window, &Path) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let root = cajonera_core::nav::normalize_path(dir.path());
            for folder in ["open", "other"] {
                std::fs::create_dir(root.join(folder)).unwrap();
            }
            std::fs::write(root.join("open").join("first.txt"), "x").unwrap();
            for n in 0..200 {
                std::fs::write(root.join("other").join(format!("f{n:03}.txt")), "x").unwrap();
            }
            test(&mut window(&root), &root);
        })
        .unwrap()
        .join()
        .expect("test thread panicked");
}

fn window(root: &Path) -> Window {
    let mut workspace = Workspace::new();
    workspace.open_tab(root.join("open"), ViewMode::Details);
    let config = Config {
        thumb_cache: Some(root.join("cache")),
        ..Config::default()
    };
    let mut state = AppState {
        workspace,
        core: Some(CoreHandle::start(config, Arc::new(NoWake)).unwrap()),
        wake: Some(Arc::new(|| {})),
        startup: Startup::Ready,
        ..AppState::default()
    };
    state.activate_visible_panes();
    state.sync_shell();
    let view = |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell);
    let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    rt
}

fn launch(rt: &mut Window, cwd: &Path, args: &[&str]) {
    let launch = LaunchArgs::new(
        args.iter().map(OsString::from).collect(),
        Some(cwd.to_path_buf()),
    );
    rt.update(|s, tx| on_launch(s, launch, tx));
}

fn until(rt: &mut Window, what: &str, done: impl Fn(&AppState) -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done(&rt.state) {
        assert!(Instant::now() < limit, "timed out: {what}");
        rt.update(|s, tx| {
            crate::poll::poll(s, 0.0, tx);
        });
        let _ = rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn settle(rt: &mut Window) {
    until(rt, "the files are selected", |s| {
        s.show.waiting.is_empty() && s.show.selecting.is_empty()
    });
}

fn folder(s: &AppState) -> PathBuf {
    let pane = s.workspace.active_pane().unwrap();
    pane.nav.current.folder().unwrap().to_path_buf()
}

fn selected(s: &AppState) -> Vec<PathBuf> {
    let files = s.files_pane().unwrap();
    let mut paths: Vec<PathBuf> = files
        .entries()
        .iter()
        .map(cajonera_core::FileEntry::path)
        .filter(|path| files.files().selection.is_selected(path))
        .collect();
    paths.sort();
    paths
}

#[test]
fn files_of_one_folder_share_its_tab_and_the_tabs_are_limited() {
    let dir = std::env::temp_dir();
    let items = |paths: Vec<PathBuf>| ShowRequest {
        kind: ShowKind::Items,
        paths,
    };
    let (a, b) = (dir.join("a"), dir.join("b"));
    assert_eq!(
        targets(&[
            items(vec![a.join("1"), b.join("2"), a.join("3")]),
            ShowRequest {
                kind: ShowKind::Folders,
                paths: vec![b.clone()],
            },
            ShowRequest {
                kind: ShowKind::Properties,
                paths: vec![dir.join("c")],
            },
        ]),
        [
            Target {
                folder: a.clone(),
                select: vec![a.join("1"), a.join("3")],
            },
            Target {
                folder: b.clone(),
                select: vec![b.join("2")],
            },
        ]
    );

    let many = (0..50).map(|n| dir.join(n.to_string()).join("x")).collect();
    assert_eq!(targets(&[items(many)]).len(), MAX_FOLDERS);

    let root = dir.ancestors().last().unwrap().to_path_buf();
    assert_eq!(
        targets(&[items(vec![root.clone()])]),
        [Target {
            folder: root,
            select: Vec::new(),
        }]
    );
}

#[test]
fn a_launch_opens_a_tab_with_the_file_selected_and_in_view() {
    in_window(|rt, root| {
        let file = root.join("other").join("f150.txt");
        launch(rt, &root.join("other"), &["--select", "f150.txt"]);
        settle(rt);
        for step in 1..20 {
            let _ = rt.frame(f64::from(step));
        }
        assert_eq!(rt.state.workspace.tabs().len(), 2);
        assert_eq!(folder(&rt.state), root.join("other"));
        assert_eq!(selected(&rt.state), std::slice::from_ref(&file));
        let [_, y, _, height] = rt.presented(&row_key(&file)).expect("the row is mounted").0;
        let [_, top, _, room] = rt.presented("files/details/viewport").unwrap().0;
        assert!(
            y >= top - 1.0 && y + height <= top + room + 1.0,
            "row at {y}+{height} inside {top}+{room}"
        );
    });
}

#[test]
fn a_folder_that_is_open_keeps_its_tab_and_lists_new_files() {
    in_window(|rt, root| {
        let open = root.join("open");
        until(rt, "the first listing", |s| {
            s.files_pane()
                .is_some_and(|files| files.entries().len() == 1)
        });
        launch(rt, root, &["--show-folder", "other"]);
        assert_eq!(folder(&rt.state), root.join("other"));

        let files = [open.join("new 1.txt"), open.join("new 2.txt")];
        for file in &files {
            std::fs::write(file, "x").unwrap();
        }
        let args = files.each_ref().map(|file| file.to_str().unwrap());
        launch(rt, root, &["--select", args[0], "--select", args[1]]);
        settle(rt);
        assert_eq!(rt.state.workspace.tabs().len(), 2);
        assert_eq!(folder(&rt.state), open);
        assert_eq!(selected(&rt.state), files);
    });
}

#[test]
fn a_filter_never_keeps_the_file_out_of_sight() {
    in_window(|rt, root| {
        rt.update(|s, _| s.change_filter(FilterAction::ToggleExtension("png".into())));
        launch(rt, root, &["--select", "open/first.txt"]);
        settle(rt);
        assert!(rt.state.files_pane().unwrap().filters().is_empty());
        assert_eq!(selected(&rt.state), [root.join("open").join("first.txt")]);
    });
}

#[cfg(unix)]
#[test]
fn a_hidden_file_turns_hidden_files_on() {
    in_window(|rt, root| {
        let file = root.join("other").join(".hidden");
        std::fs::write(&file, "x").unwrap();
        launch(rt, root, &["--select", "other/f000.txt"]);
        settle(rt);
        assert!(!rt.state.show_hidden, "a normal file changes nothing");
        launch(rt, root, &["--select", "other/.hidden"]);
        settle(rt);
        assert!(rt.state.show_hidden);
        assert_eq!(selected(&rt.state), [file]);
    });
}

#[test]
fn a_file_that_is_gone_still_shows_its_folder_and_says_so() {
    in_window(|rt, root| {
        launch(rt, root, &["--select", "other/gone.txt"]);
        settle(rt);
        assert_eq!(folder(&rt.state), root.join("other"));
        assert!(selected(&rt.state).is_empty());
        let toast = rt.state.toasts.last().expect("a message");
        assert!(toast.contains("gone.txt"), "{toast}");
    });
}

#[test]
fn a_launch_during_startup_waits_for_the_tabs() {
    in_window(|rt, root| {
        rt.state.startup = Startup::Running;
        launch(rt, root, &["--select", "other/f001.txt"]);
        assert_eq!(folder(&rt.state), root.join("open"));
        rt.state.startup = Startup::Ready;
        settle(rt);
        assert_eq!(selected(&rt.state), [root.join("other").join("f001.txt")]);
    });
}
