//! The drawer end to end: a live core, a headless window and temporary folders only.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use cajonera_core::session::Workspace;
use cajonera_core::{Config, ConflictDecision, CoreHandle, ListingState, ViewMode};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::*;
use crate::state::Startup;
use crate::theme::Appearance;
use crate::views::files::{FilesHost, FilesPane};

struct NoWake;

impl cajonera_core::Wake for NoWake {
    fn wake(&self) {}
}

/// A temporary tree that removes itself: `here` is the open folder, `a` and `b` are
/// the folders the items come from.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "cajonera-drawer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        for dir in ["here", "a", "b"] {
            std::fs::create_dir_all(root.join(dir)).expect("temp folder");
        }
        Self(root)
    }

    /// `name` below the root, with the separators the platform lists.
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name.split('/').collect::<PathBuf>())
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, name).expect("temp file");
        path
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(&path).expect("temp folder");
        path
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Window = Runtime<AppState>;

/// Runs `test` in a window that shows `folder`, on a stack big enough for debug layout.
fn in_window(folder: PathBuf, test: impl FnOnce(&mut Window) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || test(&mut window(&folder)))
        .expect("test thread")
        .join()
        .expect("test thread panicked");
}

fn window(folder: &Path) -> Window {
    let mut workspace = Workspace::new();
    workspace.open_tab(folder, ViewMode::Details);
    let pane = workspace.active_pane().expect("a pane").id;
    // Without a cache folder the core makes no thumbnails.
    let config = Config {
        thumb_cache: folder.parent().map(|root| root.join("cache")),
        ..Config::default()
    };
    let mut state = AppState {
        workspace,
        core: Some(CoreHandle::start(config, Arc::new(NoWake)).expect("core")),
        startup: Startup::Ready,
        ..AppState::default()
    };
    state.sync_shell();
    let mut listed: Vec<PathBuf> = std::fs::read_dir(folder)
        .expect("folder")
        .map(|entry| entry.expect("entry").path())
        .collect();
    listed.sort();
    let entries = look(listed)
        .into_iter()
        .filter_map(|(_, found)| match found {
            Found::Here(entry) => Some(*entry),
            _ => None,
        })
        .collect();
    let mut files = FilesPane::new(Appearance::Dark);
    files.change_directory(folder.to_path_buf(), entries);
    state.files.insert(pane, files);
    if let Some(pane) = state.pane_mut(pane) {
        pane.dir.state = ListingState::Complete;
    }
    state.refresh_pane_content(pane);
    let view = |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell);
    let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    rt
}

/// Runs the app's own poll until `done`.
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

/// Waits for every look and operation the drawer started.
fn settle(rt: &mut Window) {
    until(rt, "the drawer settles", |s| {
        s.drawer.job.is_none()
            && s.drawer.queue.is_empty()
            && s.drawer.moves.is_empty()
            && s.ops.is_empty()
    });
}

/// Lets the drawer finish sliding.
fn rest(rt: &mut Window) {
    for _ in 0..40 {
        let _ = rt.frame(0.016);
    }
}

fn put(rt: &mut Window, paths: &[&PathBuf]) -> usize {
    let paths: Vec<PathBuf> = paths.iter().map(|path| (*path).clone()).collect();
    let mut added = 0;
    rt.update(|s, tx| added = add(s, &paths, tx));
    settle(rt);
    rest(rt);
    added
}

fn bring(rt: &mut Window, kind: OpKind) {
    rt.update(|s, _| bring_here(s, kind));
    settle(rt);
}

fn press(rt: &mut Window, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(0.0);
}

fn focused(rt: &Window) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|el| el.focused)
        .and_then(|el| el.key)
}

fn center(rt: &Window, key: &str) -> (f32, f32) {
    let elements = rt.elements();
    let el = elements
        .iter()
        .find(|el| el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not mounted"));
    let [x, y, w, h] = el.target;
    (x + w * 0.5, y + h * 0.5)
}

fn row_key(path: &Path) -> String {
    crate::views::files::row_key(path).into_owned()
}

fn grab(rt: &mut Window, key: &str) {
    let (x, y) = center(rt, key);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 30.0, y);
    let _ = rt.frame(0.016);
    assert!(rt.is_app_dragging(), "{key} starts a drag");
}

fn release_at(rt: &mut Window, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    let _ = rt.frame(0.016);
    rt.pointer_up(x, y);
    let _ = rt.frame(0.016);
    assert!(!rt.is_app_dragging());
}

fn shown(rt: &Window) -> bool {
    rt.find("drawer").is_some()
}

#[test]
fn items_from_several_folders_are_kept_once_and_can_be_taken_out() {
    let tree = Tree::new();
    let (one, two) = (tree.file("a/one.txt"), tree.dir("b/two"));
    in_window(tree.0.join("here"), move |rt| {
        assert!(!shown(rt));
        assert_eq!(put(rt, &[&one, &two, &one]), 2);
        assert_eq!(put(rt, &[&two]), 0, "it is already there");
        assert_eq!(rt.state.drawer.paths(), [one.clone(), two.clone()]);
        assert!(rt.state.drawer.items[1].entry.kind.is_dir());
        assert!(shown(rt));

        rt.state.drawer.remove(&one);
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&two));
        rt.state.drawer.clear();
        assert!(rt.state.drawer.is_empty());
        assert!(one.is_file() && two.is_dir(), "the drawer touches no file");
    });
}

#[cfg(windows)]
#[test]
fn a_path_in_another_letter_case_is_the_same_item() {
    let mut drawer = Drawer::default();
    let entry = |path: &str| bare_entry(Path::new(path), EntryKind::File);
    assert_eq!(
        drawer.add(vec![entry(r"C:\Docs\A.txt"), entry(r"c:\docs\a.TXT")]),
        1
    );
}

#[test]
fn trash_items_stay_out() {
    for path in [
        r"/home/u/.local/share/Trash/files/a.txt",
        "/media/disk/.Trash-1000/files/a.txt",
        "/media/disk/.Trash/1000/files/a.txt",
        "/c/$Recycle.Bin/S-1-5/$RABC.txt",
    ] {
        assert!(is_trash_path(Path::new(path)), "{path}");
    }
    assert!(!is_trash_path(Path::new("/home/u/Trash/a.txt")));

    let tree = Tree::new();
    tree.dir(".Trash-1000");
    let (thrown, kept) = (tree.file(".Trash-1000/x.txt"), tree.file("a/kept.txt"));
    in_window(tree.0.join("here"), move |rt| {
        assert_eq!(put(rt, &[&thrown, &kept]), 1);
        assert_eq!(rt.state.drawer.paths(), [kept]);
        assert_eq!(rt.state.toasts, [t("drawer.no_trash")]);
        let drag = |sources: Vec<PathBuf>| {
            rune::DragPayload::new(FileDrag {
                lead: sources[0].clone(),
                sources,
                from_drawer: false,
            })
        };
        assert!(!accepts_payload(&drag(vec![thrown])));
    });
}

#[test]
fn copying_keeps_the_items_and_moving_empties_the_drawer() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (one, two) = (tree.file("a/one.txt"), tree.dir("b/two"));
    tree.file("b/two/inner.txt");
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        bring(rt, OpKind::Copy);
        assert!(here.join("one.txt").is_file() && here.join("two/inner.txt").is_file());
        assert!(one.is_file() && two.is_dir());
        assert_eq!(rt.state.drawer.len(), 2, "copied items stay");

        std::fs::remove_file(here.join("one.txt")).unwrap();
        std::fs::remove_dir_all(here.join("two")).unwrap();
        bring(rt, OpKind::Move);
        assert!(here.join("one.txt").is_file() && here.join("two/inner.txt").is_file());
        assert!(!one.exists() && !two.exists());
        assert!(rt.state.drawer.is_empty());
        rest(rt);
        assert!(!shown(rt), "an empty drawer closes");
    });
}

#[test]
fn a_toast_never_covers_the_drawer_and_can_be_closed() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let one = tree.file("a/one.txt");
    in_window(here, move |rt| {
        put(rt, &[&one]);
        bring(rt, OpKind::Copy);
        rt.update(|s, _| s.push_toast(ToastLevel::Info, "a long message ".repeat(20)));
        rest(rt);
        let click = |rt: &mut Window, key: &str| {
            let (x, y) = center(rt, key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
        };
        let rect = |rt: &Window, key: &str| {
            rt.elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some(key))
                .expect("mounted")
                .rect
        };
        let (toasts, drawer) = (rect(rt, "overlay/toasts"), rect(rt, "drawer"));
        assert!(toasts[1] + toasts[3] <= drawer[1], "{toasts:?} {drawer:?}");

        let before = rt.state.shell.overlays.toasts.len();
        let long = rect(rt, &format!("toast/{}", before - 1));
        assert!(long[2] <= 360.5 && long[3] > 60.0, "it wraps: {long:?}");
        assert!(before >= 2, "the copy and the long message");
        click(rt, "toast/close/0");
        assert_eq!(rt.state.shell.overlays.toasts.len(), before - 1);

        click(rt, "drawer/clear");
        assert!(rt.state.drawer.is_empty() && one.is_file());
        while !rt.state.shell.overlays.toasts.is_empty() {
            click(rt, "toast/close/0");
        }

        // A path is one long word: it breaks instead of running under the button.
        rt.update(|s, _| {
            s.push_toast(
                ToastLevel::Warning,
                format!("C:\\{}", "folder\\".repeat(20)),
            )
        });
        rest(rt);
        let (card, close) = (rect(rt, "toast/0"), rect(rt, "toast/close/0"));
        assert!(card[2] <= 360.5 && card[3] > 60.0, "it wraps: {card:?}");
        assert!(
            close[0] + close[2] <= card[0] + card[2],
            "{close:?} {card:?}"
        );
        click(rt, "toast/close/0");
        assert!(rt.state.shell.overlays.toasts.is_empty());

        // Each one leaves at its own time.
        rt.update(|s, _| {
            s.push_toast(ToastLevel::Success, "short");
            s.push_toast(ToastLevel::Error, "long");
            s.shell.overlays.toasts[0].until = Instant::now();
        });
        rt.update(|s, tx| {
            crate::poll::poll(s, 0.0, tx);
        });
        let left = &rt.state.shell.overlays.toasts;
        assert!(left.len() == 1 && left[0].message == "long");
        rest(rt);
        let short = rect(rt, "toast/0");
        assert!(
            short[2] < 200.0,
            "it takes the width of its text: {short:?}"
        );
    });
}

#[test]
fn a_second_press_does_not_repeat_the_transfer() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        let twice = |rt: &mut Window, kind: OpKind| {
            let next = rt.state.next_op;
            rt.update(|s, _| {
                bring_here(s, kind);
                bring_here(s, kind);
            });
            until(rt, "one operation and no dialog", |s| {
                assert!(s.conflict.is_none(), "the second press copies again");
                s.drawer.job.is_none() && s.drawer.queue.is_empty() && s.ops.is_empty()
            });
            settle(rt);
            assert_eq!(rt.state.next_op.max(1), next.max(1) + 1, "one operation");
        };
        twice(rt, OpKind::Copy);
        std::fs::remove_file(here.join("one.txt")).unwrap();
        std::fs::remove_file(here.join("two.txt")).unwrap();
        twice(rt, OpKind::Move);
        assert!(here.join("one.txt").is_file() && here.join("two.txt").is_file());
        assert!(rt.state.drawer.is_empty());
    });
}

#[test]
fn a_copy_asked_during_a_move_leaves_the_moving_items_alone() {
    let tree = Tree::new();
    let (here, target) = (tree.0.join("here"), tree.dir("target"));
    let one = tree.file("a/one.txt");
    std::fs::write(here.join("one.txt"), "another file").unwrap();
    in_window(here, move |rt| {
        put(rt, &[&one]);
        // Both wait for a look: the conflict holds the move when the copy's turn comes.
        rt.update(|s, _| {
            bring_here(s, OpKind::Move);
            transfer(s, &target, OpKind::Copy);
        });
        until(rt, "the conflict", |s| {
            s.conflict.is_some() && s.drawer.job.is_none() && s.drawer.queue.is_empty()
        });
        rt.state.resolve_conflict(ConflictDecision::Skip);
        settle(rt);
        assert!(!target.join("one.txt").exists());
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&one));
    });
}

#[test]
fn two_items_with_the_same_name_ask_before_replacing() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (one, two) = (tree.file("a/same.txt"), tree.file("b/same.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        rt.update(|s, _| bring_here(s, OpKind::Move));
        until(rt, "the conflict between them", |s| s.conflict.is_some());
        rt.state.resolve_conflict(ConflictDecision::Skip);
        settle(rt);
        let arrived = std::fs::read_to_string(here.join("same.txt")).unwrap();
        assert_eq!(arrived, "a/same.txt");
        assert!(two.is_file(), "the second one is not lost");
        assert_eq!(rt.state.drawer.paths(), [two]);
    });
}

#[test]
fn a_partial_move_keeps_what_was_skipped() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    std::fs::write(here.join("one.txt"), "another file").unwrap();
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        rt.update(|s, _| bring_here(s, OpKind::Move));
        until(rt, "the usual conflict dialog", |s| s.conflict.is_some());
        assert!(!rt.state.drawer.can_transfer(), "the move owns the items");
        assert!(rt.state.drawer.drag().is_none());
        rt.state.resolve_conflict(ConflictDecision::Skip);
        settle(rt);

        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&one));
        assert!(!rt.state.drawer.items[0].missing);
        assert!(one.is_file() && !two.exists());
        assert!(here.join("two.txt").is_file());
        let kept = std::fs::read_to_string(here.join("one.txt")).unwrap();
        assert_eq!(kept, "another file");
    });
}

#[test]
fn a_cancelled_move_keeps_the_items() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let one = tree.file("a/one.txt");
    std::fs::write(here.join("one.txt"), "another file").unwrap();
    in_window(here, move |rt| {
        put(rt, &[&one]);
        rt.update(|s, _| bring_here(s, OpKind::Move));
        until(rt, "the conflict", |s| s.conflict.is_some());
        rt.state.cancel_conflict();
        settle(rt);
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&one));
        assert!(one.is_file() && rt.state.drawer.can_transfer());
    });
}

#[test]
fn a_reported_error_keeps_its_item_even_when_the_path_is_gone() {
    let tree = Tree::new();
    let (failed, moved) = (tree.file("a/failed.txt"), tree.file("a/moved.txt"));
    in_window(tree.0.join("here"), move |rt| {
        put(rt, &[&failed, &moved]);
        rt.state
            .drawer
            .moves
            .insert(77, vec![failed.clone(), moved.clone()]);
        std::fs::remove_file(&failed).unwrap();
        std::fs::remove_file(&moved).unwrap();
        let outcome = OpOutcome {
            id: cajonera_core::OpId(77),
            status: cajonera_core::OpStatus::Failed,
            files_done: 1,
            bytes_done: 0,
            errors: vec![cajonera_core::OpError {
                path: failed.clone(),
                error: cajonera_core::FsError::PermissionDenied {
                    path: failed.clone(),
                },
            }],
            elapsed: Duration::ZERO,
        };
        on_op_finished(&mut rt.state, &outcome);
        settle(rt);
        assert_eq!(rt.state.drawer.paths(), [failed]);
        assert!(rt.state.drawer.items[0].missing);
    });
}

#[test]
fn missing_items_are_marked_and_do_not_stop_the_others() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (gone, one) = (tree.file("a/gone.txt"), tree.file("a/one.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&gone, &one]);
        std::fs::remove_file(&gone).unwrap();
        bring(rt, OpKind::Copy);
        assert!(here.join("one.txt").is_file());
        assert!(rt.state.drawer.items[0].missing);
        assert!(!rt.state.drawer.items[1].missing);
        assert!(rt.state.toasts.contains(&i18n::plural("drawer.skipped", 1)));

        // It is found again when it comes back.
        std::fs::write(&gone, "back").unwrap();
        rt.update(|s, _| refresh(s));
        settle(rt);
        assert!(!rt.state.drawer.items[0].missing);
    });
}

#[test]
fn a_folder_and_a_file_inside_it_move_as_one() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (dir, inner) = (tree.dir("a/box"), tree.file("a/box/inner.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&inner, &dir]);
        bring(rt, OpKind::Move);
        assert!(here.join("box/inner.txt").is_file());
        assert!(!here.join("inner.txt").exists());
        assert!(rt.state.drawer.is_empty());
    });
}

#[test]
fn a_folder_never_goes_inside_itself_nor_an_item_where_it_already_is() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (local, other) = (tree.file("here/local.txt"), tree.file("a/other.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&here]);
        bring(rt, OpKind::Move);
        assert_eq!(rt.state.toasts.last(), Some(&t("ops.error.inside_itself")));

        rt.state.drawer.clear();
        put(rt, &[&local]);
        bring(rt, OpKind::Copy);
        assert_eq!(rt.state.toasts.last(), Some(&t("ops.already_here")));

        // The item that is already there does not hold the other one back.
        put(rt, &[&other]);
        bring(rt, OpKind::Move);
        assert!(here.join("other.txt").is_file() && local.is_file());
        assert_eq!(rt.state.drawer.paths(), [local]);
    });
}

#[test]
fn a_drag_opens_the_drawer_below_the_files_and_drops_into_it() {
    let tree = Tree::new();
    let (one, _two) = (tree.file("here/one.txt"), tree.file("here/two.txt"));
    in_window(tree.0.join("here"), move |rt| {
        let sidebar = rt.find("sidebar");
        grab(rt, &format!("handle/{}", one.display()));
        rest(rt);
        let rect = |key: &str| {
            let elements = rt.elements();
            let el = elements.iter().find(|el| el.key.as_deref() == Some(key));
            el.unwrap_or_else(|| panic!("{key}")).target
        };
        let (drawer, work) = (rect("drawer"), rect("shell/work"));
        assert!(
            work[1] + work[3] <= drawer[1] + 0.5,
            "the panes end where the drawer starts: {work:?} {drawer:?}"
        );
        assert_eq!(rt.find("sidebar"), sidebar, "the sidebar stays put");

        let over = center(rt, "drawer");
        rt.pointer_move(over.0, over.1);
        let _ = rt.frame(0.016);
        assert!(rt.state.drawer.hovered);
        release_at(rt, over);
        settle(rt);
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&one));
        assert!(!rt.state.drawer.hovered && !rt.state.drag.is_active());
        assert!(one.is_file(), "gathering moves nothing");
        let listed = rt.state.files_pane().expect("files").entries();
        assert_eq!(listed.len(), 2, "the row is back in its list");
    });
}

#[test]
fn an_abandoned_drag_closes_the_empty_drawer() {
    let tree = Tree::new();
    let one = tree.file("here/one.txt");
    in_window(tree.0.join("here"), move |rt| {
        grab(rt, &format!("handle/{}", one.display()));
        assert!(shown(rt));
        release_at(rt, (2.0, 2.0));
        rest(rt);
        assert!(!shown(rt));
        assert!(rt.state.drawer.is_empty() && one.is_file());
    });
}

#[test]
fn the_whole_set_drags_out_onto_a_folder_or_the_open_one() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let target = tree.dir("here/target");
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    let (three, four) = (tree.file("a/three.txt"), tree.file("b/four.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        grab(rt, "drawer/summary");
        let folder = center(rt, &row_key(&target));
        release_at(rt, folder);
        settle(rt);
        assert!(target.join("one.txt").is_file() && target.join("two.txt").is_file());
        assert!(!one.exists() && !two.exists());
        assert!(rt.state.drawer.is_empty());

        put(rt, &[&three, &four]);
        grab(rt, "drawer/summary");
        let empty_space = center(rt, "shell/work");
        rt.pointer_move(empty_space.0, empty_space.1);
        let _ = rt.frame(0.016);
        assert_eq!(rt.state.drag.target.as_deref(), Some(here.as_path()));
        release_at(rt, empty_space);
        settle(rt);
        assert!(here.join("three.txt").is_file() && here.join("four.txt").is_file());
        assert!(rt.state.drawer.is_empty());
    });
}

#[test]
fn the_set_waits_on_a_tab_and_drops_in_its_folder() {
    let tree = Tree::new();
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    let target = tree.dir("target");
    in_window(tree.0.join("here"), move |rt| {
        rt.update(|s, _| {
            s.workspace.open_tab(&target, ViewMode::Details);
            s.workspace.activate_tab(0);
            s.sync_shell();
        });
        put(rt, &[&one, &two]);
        grab(rt, "drawer/summary");
        let id = rt.state.shell.tabs.tabs[1].id.clone();
        let tab = center(rt, &format!("tab/{id}"));
        rt.pointer_move(tab.0, tab.1);
        let _ = rt.frame(0.016);
        rt.update(|s, _| {
            let wait = s.drag.pending_tab.as_mut().expect("the wait");
            wait.deadline = Instant::now();
        });
        until(rt, "the tab is active", |s| s.shell.tabs.active == 1);
        assert!(rt.is_app_dragging());
        let empty_space = center(rt, "shell/work");
        release_at(rt, empty_space);
        settle(rt);
        assert!(!rt.state.drag.is_active() && rt.state.drawer.is_empty());
        assert!(target.join("one.txt").is_file() && target.join("two.txt").is_file());
        assert!(!one.exists() && !two.exists());
    });
}

#[test]
fn the_handle_pulls_everything_out() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    in_window(here.clone(), move |rt| {
        put(rt, &[&one, &two]);
        grab(rt, "drawer/handle");
        let empty_space = center(rt, "shell/work");
        release_at(rt, empty_space);
        settle(rt);
        assert!(here.join("one.txt").is_file() && here.join("two.txt").is_file());
        assert!(rt.state.drawer.is_empty());
    });
}

#[test]
fn the_cross_on_a_card_takes_only_that_item_out() {
    let tree = Tree::new();
    let files: Vec<PathBuf> = (0..30)
        .map(|n| tree.file(&format!("a/{n:02}.txt")))
        .collect();
    in_window(tree.0.join("here"), move |rt| {
        put(rt, &files[..29].iter().collect::<Vec<_>>());
        put(rt, &[&files[29]]);
        let last = files.last().expect("a file");
        let cross = format!("drawer/remove/{}", last.display());
        // Thirty do not fit: the row moved to the one just added.
        // `rect` counts the scroll; the `target` of `center` does not.
        let elements = rt.elements();
        let button = elements
            .iter()
            .find(|el| el.key.as_deref() == Some(cross.as_str()))
            .expect("a cross on the last item");
        let [x, y, w, h] = button.rect;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        assert!(x < 1180.0, "the last item is in sight, not at {x}");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rest(rt);
        assert_eq!(rt.state.drawer.len(), 29);
        assert!(!rt.state.drawer.paths().contains(last) && last.is_file());
    });
}

#[test]
fn the_wheel_moves_the_items_from_anywhere_on_the_drawer() {
    let tree = Tree::new();
    let files: Vec<PathBuf> = (0..14)
        .map(|n| tree.file(&format!("a/{n:02}.txt")))
        .collect();
    in_window(tree.0.join("here"), move |rt| {
        put(rt, &files.iter().collect::<Vec<_>>());
        let left = |rt: &Window| {
            let elements = rt.elements();
            let cards = elements
                .iter()
                .find(|el| el.key.as_deref() == Some("drawer/cards"));
            cards.expect("the items").rect[0]
        };
        let [x, y, w, h] = {
            let elements = rt.elements();
            let drawer = elements
                .iter()
                .find(|el| el.key.as_deref() == Some("drawer"));
            drawer.expect("the drawer").rect
        };
        let cross = center(rt, &format!("drawer/remove/{}", files[1].display()));
        let start = left(rt);
        let mut stuck = Vec::new();
        for (place, (px, py)) in [
            ("a card", center(rt, "drawer/viewport")),
            ("a cross", cross),
            ("the top edge", (x + w * 0.5, y + 3.0)),
            ("the left wall", (x + 6.0, y + 40.0)),
            ("the right wall", (x + w - 6.0, y + 40.0)),
            ("the handle", center(rt, "drawer/handle")),
            ("the name", center(rt, "drawer/summary")),
            ("a button", center(rt, "drawer/copy")),
            ("the bottom edge", (x + w * 0.5, y + h - 3.0)),
        ] {
            rt.wheel_event(rune::WheelEvent::new(0.0, -100.0).at(px, py));
            rest(rt);
            if left(rt) >= start - 50.0 {
                stuck.push(place);
            }
            rt.update(|_, tx| tx.scroll_to_x(VIEWPORT, 0.0));
            rest(rt);
            assert_eq!(left(rt), start);
        }
        assert!(stuck.is_empty(), "the wheel does nothing over {stuck:?}");
    });
}

#[test]
fn images_from_other_folders_show_their_thumbnail() {
    let tree = Tree::new();
    let (picture, note) = (tree.path("a/picture.png"), tree.file("b/note.txt"));
    let png = include_bytes!("../../../assets/icons/png/cajonera-64.png");
    std::fs::write(&picture, png).unwrap();
    in_window(tree.0.join("here"), move |rt| {
        put(rt, &[&note, &picture]);
        let shows = |s: &AppState, path: &Path| {
            let item = s.drawer.items.iter().find(|item| item.entry.path == path);
            s.thumbnail(&item.expect("an item").entry).is_some()
        };
        until(rt, "the thumbnail", |s| shows(s, &picture));
        assert!(!shows(&rt.state, &note));
        assert!(rt.state.drawer.thumbs.is_empty());
        let label = "picture.png";
        rt.find_by_role("listitem", label).expect("a named card");
    });
}

#[test]
fn a_cancelled_thumbnail_is_asked_again() {
    let path = PathBuf::from("/a/picture.png");
    let mut drawer = Drawer::default();
    drawer.add(vec![bare_entry(&path, EntryKind::File)]);
    drawer.items[0].thumb.asked = true;
    drawer.thumbs.insert(Generation(5), path.clone());
    drawer.thumbs_cancelled();
    assert!(!drawer.items[0].thumb.asked && !drawer.expects_thumb(Generation(5)));

    // A broken answer shows nothing, and a late one for a removed item is dropped.
    drawer.thumbs.insert(Generation(6), path.clone());
    assert!(!drawer.accept_thumb(Generation(6), 2, 2, vec![0; 3]));
    assert!(drawer.thumbnail(&path).is_none());
    drawer.thumbs.insert(Generation(7), path.clone());
    drawer.clear();
    assert!(!drawer.accept_thumb(Generation(7), 1, 1, vec![0; 4]));
}

#[test]
fn the_shortcut_and_the_menu_add_the_selection() {
    let tree = Tree::new();
    let (one, two) = (tree.file("here/one.txt"), tree.file("here/two.txt"));
    let shortcut = Mods {
        ctrl: true,
        cmd: true,
        alt: true,
        ..Mods::NONE
    };
    in_window(tree.0.join("here"), move |rt| {
        press(rt, Key::Command('b'), shortcut);
        assert_eq!(rt.state.toasts, [t("drawer.nothing_selected")]);

        let select = |rt: &mut Window, path: &Path| {
            let (x, y) = center(rt, &row_key(path));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(0.016);
        };
        select(rt, &one);
        press(rt, Key::Command('b'), shortcut);
        settle(rt);
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&one));

        select(rt, &two);
        rt.update(|s, tx| crate::views::shell::open_context_menu(s, None, tx));
        let _ = rt.frame(0.016);
        rt.click_by_role("option", &t("drawer.add"));
        let _ = rt.frame(0.016);
        settle(rt);
        assert_eq!(rt.state.drawer.paths(), [one.clone(), two.clone()]);
    });
}

#[test]
fn the_keyboard_takes_items_out_and_leaves() {
    let tree = Tree::new();
    let selected = tree.file("here/selected.txt");
    let (one, two) = (tree.file("a/one.txt"), tree.file("b/two.txt"));
    in_window(tree.0.join("here"), move |rt| {
        put(rt, &[&one, &two]);
        let pane = rt.state.active_pane_id().expect("pane");
        let files = rt.state.files.get_mut(&pane).expect("files");
        files.files_mut().selection.select_only(&selected);
        rt.update(|_, tx| tx.focus("drawer/copy", true));
        let _ = rt.frame(0.0);
        // Delete in the drawer never reaches the selected file.
        press(rt, Key::Delete, Mods::NONE);
        assert!(rt.state.ops.is_empty() && rt.state.drawer.len() == 2);

        for name in ["one.txt", "two.txt"] {
            let label = i18n::t_args("drawer.remove", &[("name", name.to_owned())]);
            rt.find_by_role("button", &label).expect("a named button");
        }
        // With nothing to add, the shortcut comes here.
        rt.update(|s, tx| {
            let pane = s.active_pane_id().expect("pane");
            let files = s.files.get_mut(&pane).expect("files");
            files.files_mut().selection.clear();
            add_selection(s, tx);
        });
        let _ = rt.frame(0.0);
        press(rt, Key::Delete, Mods::NONE);
        assert_eq!(rt.state.drawer.paths(), std::slice::from_ref(&two));
        assert_eq!(
            focused(rt),
            Some(format!("drawer/remove/{}", two.display())),
            "the keyboard stays on the next item"
        );
        press(rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.state.drawer.len(), 1);
        assert_eq!(focused(rt).as_deref(), Some("files/details"));

        rt.update(|_, tx| tx.focus("drawer/clear", true));
        let _ = rt.frame(0.0);
        press(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.drawer.is_empty());
        assert_eq!(focused(rt).as_deref(), Some("files/details"));
        assert!(one.is_file() && two.is_file() && selected.is_file());
        assert!(rt.state.ops.is_empty());
    });
}

#[test]
fn the_buttons_copy_and_move_into_the_open_folder() {
    let tree = Tree::new();
    let here = tree.0.join("here");
    let one = tree.file("a/one.txt");
    in_window(here.clone(), move |rt| {
        put(rt, &[&one]);
        rt.find_by_role("list", &count_label(1))
            .expect("it says how many items it holds");
        rt.click_by_role("button", &t("drawer.copy_here"));
        settle(rt);
        assert!(here.join("one.txt").is_file() && one.is_file());
        std::fs::remove_file(here.join("one.txt")).unwrap();
        rt.click_by_role("button", &t("drawer.move_here"));
        settle(rt);
        assert!(here.join("one.txt").is_file() && !one.exists());
    });
}

#[test]
fn the_entrance_slides_unless_the_system_reduces_motion() {
    let tree = Tree::new();
    let one = tree.file("here/one.txt");
    in_window(tree.0.join("here"), move |rt| {
        // Distance between where the drawer is painted and where it will rest.
        let travel = |rt: &mut Window| {
            grab(rt, &format!("handle/{}", one.display()));
            let _ = rt.frame(0.03);
            let elements = rt.elements();
            let drawer = elements
                .iter()
                .find(|el| el.key.as_deref() == Some("drawer"))
                .expect("drawer");
            let travel = drawer.rect[1] - drawer.target[1];
            release_at(rt, (2.0, 2.0));
            rest(rt);
            travel
        };
        assert!(travel(rt) > 1.0, "it comes from below");
        rt.set_system_reduced_motion(true);
        let _ = rt.frame(0.016);
        assert!(travel(rt).abs() < 0.5, "it appears in place");
    });
}
