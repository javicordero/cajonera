//! Folders open in place, end to end: a live core, a headless window and temporary folders.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::session::Workspace;
use cajonera_core::{
    Config, CoreHandle, Destination, FsOpRequest, ListingState, OpKind, SortBy, ViewMode,
};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::state::{AppState, Startup};
use crate::views::files::FilesHost;

struct NoWake;

impl cajonera_core::Wake for NoWake {
    fn wake(&self) {}
}

type Window = Runtime<AppState>;

/// `alpha` holds `deep/x.txt`, `a.txt` and `b.txt`; next to it are `beta`, empty, and
/// `notes.txt`. The window shows the folder with the three of them.
fn in_window(test: impl FnOnce(&mut Window, &Path) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let tmp = tempfile::tempdir().unwrap();
            let work = tmp.path().join("work");
            std::fs::create_dir_all(work.join("alpha/deep")).unwrap();
            std::fs::create_dir_all(work.join("beta")).unwrap();
            for file in [
                "alpha/deep/x.txt",
                "alpha/a.txt",
                "alpha/b.txt",
                "notes.txt",
            ] {
                std::fs::write(work.join(file), file).unwrap();
            }
            let mut workspace = Workspace::new();
            workspace.open_tab(&work, ViewMode::Details);
            let config = Config {
                cache_dir: Some(tmp.path().join("cache")),
                ..Config::default()
            };
            let mut state = AppState {
                workspace,
                core: Some(CoreHandle::start(config, Arc::new(NoWake)).unwrap()),
                startup: Startup::Ready,
                ..AppState::default()
            };
            state.sync_shell();
            state.activate_visible_panes();
            let view =
                |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell);
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            rows_are(&mut rt, &["alpha", "beta", "notes.txt"]);
            test(&mut rt, &work);
        })
        .unwrap()
        .join()
        .expect("test thread panicked");
}

fn until(rt: &mut Window, what: &str, done: impl Fn(&AppState) -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done(&rt.state) {
        assert!(
            Instant::now() < limit,
            "timed out: {what}, rows: {:?}",
            rows(&rt.state)
        );
        rt.update(|s, tx| {
            crate::poll::poll(s, 0.0, tx);
        });
        let _ = rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = rt.frame(0.016);
}

/// The visible rows, with two spaces for each level.
fn rows(s: &AppState) -> Vec<String> {
    s.entries()
        .iter()
        .map(|entry| {
            let indent = "  ".repeat(s.open_in_place_level(&entry.path()));
            format!("{indent}{}", entry.display_name())
        })
        .collect()
}

fn rows_are(rt: &mut Window, expected: &[&str]) {
    until(rt, &format!("{expected:?}"), |s| {
        let pane = s.workspace.active_pane().unwrap();
        pane.dir.state == ListingState::Complete && rows(s) == expected
    });
}

fn arrow(path: &Path) -> String {
    format!("details/arrow/{}", path.display())
}

fn click_arrow(rt: &mut Window, path: &Path) {
    rt.click(&arrow(path));
    let _ = rt.frame(0.016);
}

fn press(rt: &mut Window, key: Key) {
    let mods = Mods::NONE;
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(0.016);
}

fn select(rt: &mut Window, paths: &[PathBuf]) {
    let paths = paths.to_vec();
    rt.update(move |s, tx| {
        let selection = &mut s.files_mut().selection;
        selection.select_only(&paths[0]);
        selection.set_paths(paths, false);
        crate::views::shell::focus_file_view(s, tx);
    });
    let _ = rt.frame(0.016);
}

const ALPHA_OPEN: [&str; 6] = ["alpha", "  deep", "  a.txt", "  b.txt", "beta", "notes.txt"];
const ALL_OPEN: [&str; 7] = [
    "alpha",
    "  deep",
    "    x.txt",
    "  a.txt",
    "  b.txt",
    "beta",
    "notes.txt",
];
const CLOSED: [&str; 3] = ["alpha", "beta", "notes.txt"];

#[test]
fn the_arrow_shows_and_hides_what_a_folder_holds() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        let current = |rt: &Window| rt.state.active_folder().map(Path::to_path_buf);
        assert!(rt.find(&arrow(&work.join("notes.txt"))).is_none());
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        // A press on the arrow is not one on the row.
        assert!(!rt.state.files().selection.is_selected(&alpha));

        // Each level starts further to the right.
        let _ = rt.frame(0.5);
        let x = |rt: &Window, path: &Path| {
            rt.presented(&format!("handle/{}", path.display()))
                .unwrap()
                .0[0]
        };
        assert!(x(rt, &alpha.join("a.txt")) > x(rt, &alpha));
        assert_eq!(x(rt, &work.join("notes.txt")), x(rt, &alpha));

        click_arrow(rt, &alpha.join("deep"));
        rows_are(rt, &ALL_OPEN);
        // An empty folder opens too.
        click_arrow(rt, &work.join("beta"));
        assert!(rt.state.is_open_in_place(&work.join("beta")));
        rows_are(rt, &ALL_OPEN);

        // Two quick clicks end where they started, and do not enter the folder.
        click_arrow(rt, &work.join("beta"));
        click_arrow(rt, &work.join("beta"));
        assert_eq!(current(rt).as_deref(), Some(work));

        // Closing it closes what it holds.
        click_arrow(rt, &alpha);
        rows_are(rt, &CLOSED);
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);

        // It is over when the pane shows another folder.
        let target = alpha.clone();
        rt.update(move |s, _| s.navigate_to(target));
        rows_are(rt, &["deep", "a.txt", "b.txt"]);
        rt.update(|s, _| s.back());
        rows_are(rt, &CLOSED);
    });
}

#[test]
fn left_and_right_walk_the_open_folders() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        let cursor = |rt: &Window| rt.state.files().selection.cursor().map(Path::to_path_buf);
        select(rt, std::slice::from_ref(&alpha));
        press(rt, Key::Right);
        rows_are(rt, &ALPHA_OPEN);
        assert_eq!(cursor(rt), Some(alpha.clone()));
        press(rt, Key::Right);
        assert_eq!(cursor(rt), Some(alpha.join("deep")));
        press(rt, Key::Down);
        assert_eq!(cursor(rt), Some(alpha.join("a.txt")));
        press(rt, Key::Left);
        assert_eq!(cursor(rt), Some(alpha.clone()));
        press(rt, Key::Left);
        rows_are(rt, &CLOSED);

        // A folder that closes around the cursor takes it.
        press(rt, Key::Right);
        rows_are(rt, &ALPHA_OPEN);
        select(rt, &[alpha.join("b.txt")]);
        click_arrow(rt, &alpha);
        rows_are(rt, &CLOSED);
        assert_eq!(cursor(rt), Some(alpha.clone()));
        assert_eq!(rt.state.selection_in_order(), [alpha]);
    });
}

#[test]
fn a_folder_and_its_contents_are_never_acted_on_twice() {
    in_window(|rt, work| {
        let (alpha, beta) = (work.join("alpha"), work.join("beta"));
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        let (a, notes) = (alpha.join("a.txt"), work.join("notes.txt"));
        select(rt, &[alpha.clone(), a.clone(), notes.clone()]);
        assert_eq!(rt.state.selection_in_order(), [alpha.clone(), notes]);
        let drag = rt.state.file_drag_payload(&a).unwrap();
        assert!(!drag.sources.contains(&a));

        // Alone, the file inside is moved, and the rows follow.
        select(rt, std::slice::from_ref(&a));
        let drag = rt.state.file_drag_payload(&a).unwrap();
        assert_eq!(drag.sources, std::slice::from_ref(&a));
        let request = FsOpRequest {
            sources: rt.state.selection_in_order(),
            destination: Destination::IntoDir(beta.clone()),
            kind: OpKind::Move,
            options: Default::default(),
        };
        rt.update(move |s, _| {
            s.run_op(request);
        });
        until(rt, "the move ends", |s| s.ops.is_empty());
        rows_are(rt, &["alpha", "  deep", "  b.txt", "beta", "notes.txt"]);
        assert!(beta.join("a.txt").is_file() && !a.exists());
        assert!(alpha.join("b.txt").is_file());
    });
}

#[test]
fn a_drag_hides_a_folder_with_its_contents() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        let hidden = alpha.clone();
        rt.update(move |s, _| s.files_pane_mut().set_omitted_paths(&[hidden]));
        rows_are(rt, &["beta", "notes.txt"]);
        // The drag still finds every row.
        assert_eq!(rt.state.source_entries().len(), ALPHA_OPEN.len());
        rt.update(|s, _| s.files_pane_mut().clear_omitted());
        rows_are(rt, &ALPHA_OPEN);
    });
}

#[test]
fn open_folders_follow_the_order_and_the_disk() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        rt.update(|s, _| FilesHost::sort_requested(s, SortBy::Name, true));
        rows_are(
            rt,
            &["beta", "alpha", "  deep", "  b.txt", "  a.txt", "notes.txt"],
        );
        rt.update(|s, _| FilesHost::sort_requested(s, SortBy::Name, false));
        rows_are(rt, &ALPHA_OPEN);

        select(rt, &[alpha.join("b.txt")]);
        std::fs::write(alpha.join("c.txt"), "c").unwrap();
        std::fs::remove_file(alpha.join("a.txt")).unwrap();
        rt.update(|s, _| s.reload());
        rows_are(
            rt,
            &["alpha", "  deep", "  b.txt", "  c.txt", "beta", "notes.txt"],
        );
        // A refresh keeps the selection, also inside an open folder.
        assert_eq!(rt.state.selection_in_order(), [alpha.join("b.txt")]);

        std::fs::remove_dir_all(&alpha).unwrap();
        rt.update(|s, _| s.reload());
        rows_are(rt, &["beta", "notes.txt"]);
        until(rt, "the folder is forgotten", |s| {
            !s.is_open_in_place(&alpha)
        });
        assert!(rt.state.selection_in_order().is_empty());
    });
}

#[test]
fn a_filter_and_the_other_views_show_the_plain_folder() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        rt.update(|s, _| s.files_pane_mut().set_filter("a"));
        rows_are(rt, &["alpha", "beta"]);
        assert!(rt.find(&arrow(&alpha)).is_none());
        rt.update(|s, _| s.files_pane_mut().set_filter(""));
        rows_are(rt, &ALPHA_OPEN);
        for mode in [ViewMode::List, ViewMode::Grid, ViewMode::Columns] {
            rt.update(move |s, _| s.files_pane_mut().set_mode(mode));
            assert_eq!(rows(&rt.state), CLOSED, "{mode:?}");
            rt.update(|s, _| s.files_pane_mut().set_mode(ViewMode::Details));
            rows_are(rt, &ALPHA_OPEN);
        }
    });
}

#[test]
fn a_folder_that_cannot_be_read_closes_and_says_why() {
    in_window(|rt, work| {
        let beta = work.join("beta");
        // Opened from a row that is already out of date.
        std::fs::remove_dir(&beta).unwrap();
        rt.update({
            let beta = beta.clone();
            move |s, tx| s.toggle_in_place(&beta, tx)
        });
        until(rt, "the folder closes", |s| !s.is_open_in_place(&beta));
        assert!(!rt.state.shell.overlays.toasts.is_empty());
    });
}

#[test]
fn the_arrows_of_the_other_panel_work_too() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        let left = rt.state.active_pane_id().unwrap();
        rt.update(|s, _| {
            assert!(s.split_pane(cajonera_core::SplitAxis::Horizontal));
        });
        rows_are(rt, &CLOSED);
        let _ = rt.frame(1.0);
        assert_ne!(rt.state.active_pane_id(), Some(left));
        rt.click(&format!("pane/{}/files/arrow/0", left.0));
        let _ = rt.frame(0.016);
        assert_eq!(rt.state.active_pane_id(), Some(left));
        rows_are(rt, &ALPHA_OPEN);
        let other = rt
            .state
            .files
            .iter()
            .find(|(id, _)| **id != left)
            .unwrap()
            .1;
        assert!(!other.is_open_in_place(&alpha), "each panel has its own");
    });
}

#[test]
fn the_rows_below_a_folder_do_not_wait_when_it_closes() {
    in_window(|rt, work| {
        let alpha = work.join("alpha");
        let notes = format!("handle/{}", work.join("notes.txt").display());
        let y = |rt: &Window| rt.presented(&notes).unwrap().0[1];
        let _ = rt.frame(1.0);
        let closed = y(rt);
        click_arrow(rt, &alpha);
        rows_are(rt, &ALPHA_OPEN);
        let _ = rt.frame(1.0);
        assert!(y(rt) > closed);
        click_arrow(rt, &alpha);
        assert_eq!(y(rt), closed);
    });
}
