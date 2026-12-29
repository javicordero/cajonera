use std::time::{Duration, SystemTime};

use cajonera_core::CoreHandle;
use cajonera_core::clean::DuplicateCopy;
use rune::{El, Env, Runtime};

use super::super::{on_op_finished, set_tab};
use super::*;
use crate::views::shell::ShellView;

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("rune-headless-duplicates".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("spawn test thread")
        .join()
        .expect("test thread panicked");
}

fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
    crate::views::shell::view(state, &state.shell)
}

fn runtime(state: AppState) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    let _ = rt.frame(0.1);
    rt
}

/// A set of `count` copies named `<name>/0`, `<name>/1`…, older first.
fn set(name: &str, size: u64, count: usize) -> DuplicateSet {
    let copies = (0..count)
        .map(|index| DuplicateCopy {
            path: Path::new("/demo").join(name).join(format!("{index:04}")),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(index as u64)),
            other_names: 0,
        })
        .collect();
    let mut digest = [0; 32];
    digest[..name.len()].copy_from_slice(name.as_bytes());
    DuplicateSet::new(size, digest, copies)
}

fn state_with(sets: Vec<DuplicateSet>) -> AppState {
    let mut state = AppState {
        shell: ShellView::sample(),
        ..AppState::default()
    };
    state.clean.open = true;
    state.clean.tab = CleanTab::Duplicates;
    state
        .clean
        .duplicates
        .install(PathBuf::from("/demo"), sets, DuplicateSummary::default());
    state
}

fn path(name: &str, index: usize) -> PathBuf {
    Path::new("/demo").join(name).join(format!("{index:04}"))
}

#[test]
fn the_tab_lists_every_path_and_chooses_nothing() {
    on_big_stack(|| {
        let state = state_with(vec![set("small", 10, 2), set("large", 1_000, 2)]);
        let mut rt = runtime(state);
        assert!(rt.find("clean/tab/duplicates").is_some());
        for name in ["small", "large"] {
            for index in 0..2 {
                let path = path(name, index).display().to_string();
                assert!(rt.find(&format!("dup/check/{path}")).is_some(), "{path}");
                assert!(rt.find(&format!("dup/reveal/{path}")).is_some(), "{path}");
            }
        }
        assert!(!rt.state.clean.duplicates.has_selection());
        assert!(rt.find("dup/trash").is_none());
        assert_eq!(rt.state.clean.duplicates.sets[0].size, 1_000);

        // The caches view, with its permanent-deletion switch, is not involved.
        assert!(rt.find("clean/mode-toggle").is_none());
        rt.update(|s, _| keep(s, None, &KeepRule::Oldest));
        let _ = rt.frame(0.2);
        let _ = rt.frame(0.3);
        assert!(rt.find("dup/trash").is_some());
    });
}

#[test]
fn the_last_copy_cannot_be_chosen() {
    let mut state = state_with(vec![set("a", 10, 3)]);
    let id = state.clean.duplicates.sets[0].id.clone();
    for index in 0..3 {
        toggle(&mut state, &id, &path("a", index));
    }
    let ui = &state.clean.duplicates;
    assert_eq!(ui.chosen, HashSet::from([path("a", 0), path("a", 1)]));
    assert!(ui.is_last_copy(&ui.sets[0], &path("a", 2)));
    assert_eq!(ui.selected_totals(), (20, 2));

    toggle(&mut state, &id, &path("a", 0));
    toggle(&mut state, &id, &path("a", 2));
    toggle(&mut state, &id, Path::new("/demo/elsewhere"));
    assert_eq!(
        state.clean.duplicates.chosen,
        HashSet::from([path("a", 1), path("a", 2)])
    );
}

#[test]
fn the_last_copy_can_still_be_shown_in_its_folder() {
    on_big_stack(|| {
        let mut rt = runtime(state_with(vec![set("a", 10, 2)]));
        let click = |rt: &mut Runtime<AppState>, key: String, at: f64| {
            let (x, y) = rt.find(&key).expect("the control is on screen");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let _ = rt.frame(at);
            let _ = rt.frame(at + 0.1);
        };
        let copies = [0, 1].map(|index| path("a", index).display().to_string());
        click(&mut rt, format!("dup/check/{}", copies[0]), 0.2);
        click(&mut rt, format!("dup/check/{}", copies[1]), 0.4);
        assert_eq!(
            rt.state.clean.duplicates.chosen,
            HashSet::from([path("a", 0)])
        );
        click(&mut rt, format!("dup/reveal/{}", copies[1]), 0.6);
        assert!(!rt.state.clean.open);
        assert_eq!(rt.state.clean.duplicates.sets.len(), 1, "kept for later");
    });
}

#[test]
fn keep_rules_replace_the_choice_of_the_sets_they_touch() {
    let mut state = state_with(vec![set("a", 10, 3), set("b", 5, 2)]);
    keep(&mut state, None, &KeepRule::Newest);
    assert_eq!(
        state.clean.duplicates.chosen,
        HashSet::from([path("a", 0), path("a", 1), path("b", 0)])
    );
    let id = state.clean.duplicates.sets[0].id.clone();
    keep(&mut state, Some(&id), &KeepRule::Only(path("a", 1)));
    assert_eq!(
        state.clean.duplicates.chosen,
        HashSet::from([path("a", 0), path("a", 2), path("b", 0)])
    );
    keep(&mut state, None, &KeepRule::InFolder("/nowhere".into()));
    assert!(state.clean.duplicates.chosen.is_empty());
    assert!(state.clean.duplicates.notice.is_some());
}

#[test]
fn long_sets_list_more_copies_on_request() {
    let mut state = state_with(vec![set("a", 10, 50)]);
    let id = state.clean.duplicates.sets[0].id.clone();
    // The heading, the copies and the "show more" row.
    assert_eq!(state.clean.duplicates.rows.len(), 1 + 20 + 1);
    show_more(&mut state, &id);
    assert_eq!(state.clean.duplicates.rows.len(), 1 + 40 + 1);
    show_more(&mut state, &id);
    assert_eq!(state.clean.duplicates.rows.len(), 1 + 50);
}

#[test]
fn stale_answers_are_ignored_and_stopping_keeps_what_was_found() {
    let mut state = state_with(Vec::new());
    start(&mut state);
    let (id, generation) = state.clean.duplicates.scan.unwrap();
    let stale = Generation(generation.0 + 1);
    assert!(!on_set(&mut state, id, stale, set("a", 10, 2)));
    assert!(on_set(&mut state, id, generation, set("b", 10, 2)));
    cancel(&mut state);
    assert!(!on_set(&mut state, id, generation, set("c", 10, 2)));
    assert!(!on_done(
        &mut state,
        id,
        generation,
        DuplicateSummary::default()
    ));
    let ui = &state.clean.duplicates;
    assert_eq!(ui.sets.len(), 1);
    assert!(ui.stopped && !ui.is_scanning());
}

#[test]
fn the_tab_waits_for_the_user_and_another_folder_drops_the_results() {
    let mut state = state_with(vec![set("a", 10, 2)]);
    state.clean.tab = CleanTab::Caches;
    state.clean.scan_id = Some(CleanScanId(1));
    set_tab(&mut state, CleanTab::Duplicates);
    assert!(!state.clean.duplicates.is_scanning());

    set_folder(&mut state, PathBuf::from("/demo"));
    assert_eq!(state.clean.duplicates.sets.len(), 1, "same folder");
    set_folder(&mut state, PathBuf::from("/other"));
    assert!(state.clean.duplicates.sets.is_empty());
    assert!(!state.clean.duplicates.is_scanning());

    open_in(&mut state, PathBuf::from("/menu"));
    assert!(state.clean.duplicates.is_scanning(), "asked from the menu");
    assert_eq!(state.clean.duplicates.root, Some(PathBuf::from("/menu")));
}

fn outcome(op: u64, status: OpStatus, files_done: u64, failed: &[PathBuf]) -> OpOutcome {
    OpOutcome {
        id: OpId(op),
        status,
        files_done,
        bytes_done: 0,
        errors: failed
            .iter()
            .map(|path| {
                cajonera_core::OpError::new(
                    path.clone(),
                    cajonera_core::FsError::Busy { path: path.clone() },
                )
            })
            .collect(),
        elapsed: Duration::ZERO,
    }
}

#[test]
fn only_copies_that_reached_the_trash_leave_the_list() {
    let cases = [
        (OpStatus::Completed, 3, vec![], vec![]),
        (
            OpStatus::Completed,
            2,
            vec![path("a", 1)],
            vec![path("a", 1)],
        ),
        (
            OpStatus::Cancelled,
            1,
            vec![],
            vec![path("a", 1), path("a", 2)],
        ),
        (
            OpStatus::Failed,
            1,
            vec![path("a", 0)],
            vec![path("a", 0), path("a", 2)],
        ),
    ];
    for (status, done, failed, left) in cases {
        let mut state = state_with(vec![set("a", 10, 4)]);
        state.clean.duplicates.trashing = (0..3).map(|index| path("a", index)).collect();
        state.clean.active_op = Some(OpId(7));
        assert!(on_op_finished(
            &mut state,
            &outcome(7, status, done, &failed)
        ));
        assert!(!state.clean.duplicates.is_scanning(), "no new search");
        let mut expected = left.clone();
        expected.push(path("a", 3));
        let listed: Vec<PathBuf> = state
            .clean
            .duplicates
            .sets
            .iter()
            .flat_map(|set| set.copies.iter().map(|copy| copy.path.clone()))
            .collect();
        if left.is_empty() {
            assert!(listed.is_empty(), "a single copy is no longer a set");
        } else {
            assert_eq!(listed, expected, "{status:?}");
        }
    }
}

/// The whole path from the search to the operation, with the real core. It ends before
/// the Trash: the copies chosen are changed first, so the check refuses them.
#[test]
fn a_changed_set_is_left_alone_and_the_user_is_told() {
    struct NoopWake;
    impl cajonera_core::Wake for NoopWake {
        fn wake(&self) {}
    }

    let dir = tempfile::tempdir().unwrap();
    let files = ["a", "b"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, b"same content").unwrap();
        path
    });
    let mut state = state_with(Vec::new());
    state.core = Some(
        CoreHandle::start(
            cajonera_core::Config::default(),
            std::sync::Arc::new(NoopWake),
        )
        .unwrap(),
    );
    let settle = |state: &mut AppState| {
        while state.clean.duplicates.is_scanning() || state.clean.duplicates.is_checking() {
            let event = state
                .core
                .as_ref()
                .unwrap()
                .events
                .recv_timeout(Duration::from_secs(30))
                .unwrap();
            crate::poll::apply_event(state, event);
        }
    };

    open_in(&mut state, dir.path().to_path_buf());
    settle(&mut state);
    assert_eq!(state.clean.duplicates.sets.len(), 1);
    keep(&mut state, None, &KeepRule::Only(files[0].clone()));
    std::fs::write(&files[1], b"SAME content").unwrap();
    request_trash(&mut state);
    assert!(state.clean.duplicates.is_checking());
    settle(&mut state);

    let ui = &state.clean.duplicates;
    assert!(ui.notice.is_some() && ui.chosen.is_empty());
    assert!(state.clean.active_op.is_none() && state.ops.is_empty());
    assert!(files.iter().all(|path| path.exists()));
}

#[test]
fn the_choice_cannot_change_while_it_is_checked() {
    let mut state = state_with(vec![set("a", 10, 3)]);
    let id = state.clean.duplicates.sets[0].id.clone();
    toggle(&mut state, &id, &path("a", 0));
    request_trash(&mut state);
    assert!(state.clean.duplicates.is_checking());

    toggle(&mut state, &id, &path("a", 0));
    toggle(&mut state, &id, &path("a", 1));
    keep(&mut state, Some(&id), &KeepRule::Only(path("a", 0)));
    keep(&mut state, None, &KeepRule::Newest);
    assert_eq!(state.clean.duplicates.chosen, HashSet::from([path("a", 0)]));
}

#[test]
fn nothing_is_checked_while_another_operation_runs() {
    let mut state = state_with(vec![set("a", 10, 2)]);
    keep(&mut state, None, &KeepRule::Oldest);
    state.ops.insert(1, cajonera_core::OpKind::Copy);
    request_trash(&mut state);
    assert!(!state.clean.duplicates.is_checking());
    assert!(state.clean.duplicates.notice.is_some());
}

#[test]
fn previews_are_asked_once_for_image_sets_on_screen() {
    let mut photo = set("photo", 10, 2);
    for copy in &mut photo.copies {
        copy.path.set_extension("png");
    }
    let mut state = state_with(vec![photo, set("text", 5, 2)]);
    state.clean.duplicates.visible = 0..6;
    request_thumbs(&mut state);
    request_thumbs(&mut state);
    let requests = state.clean.duplicates.thumb_requests.clone();
    assert_eq!(requests.len(), 1);

    // Scrolling a pane cancels every queued thumbnail: this one is asked again.
    state.clean.duplicates.thumbs_cancelled();
    assert!(!wants_thumb(&state, *requests.keys().next().unwrap()));
    poll(&mut state);
    let requests = state.clean.duplicates.thumb_requests.clone();
    assert_eq!(requests.len(), 1);
    let generation = *requests.keys().next().unwrap();
    assert!(wants_thumb(&state, generation));
    assert!(accept_thumb(&mut state, generation, 1, 1, vec![0; 4]));
    assert!(!wants_thumb(&state, generation));
    assert_eq!(state.clean.duplicates.thumbs.len(), 1);
    poll(&mut state);
    assert!(state.clean.duplicates.thumb_requests.is_empty());
}
