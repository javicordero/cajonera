use std::fs;

use cajonera_core::clean::scan_disk_usage;
use cajonera_core::{CancelToken, OpError};
use rune::{El, Env, Runtime};
use tempfile::TempDir;

use super::super::{on_op_finished, view as clean_view};
use super::*;
use crate::theme::ThemeMode;
use crate::views::shell::ShellView;

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("rune-headless-disk-usage".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("spawn test thread")
        .join()
        .expect("test thread panicked");
}

fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
    crate::views::shell::view(state, &state.shell)
}

/// `media` (6 000 in `film` and 2 000 in `clip`), `notes` (1 500) and two tiny files.
fn folder() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("media")).unwrap();
    for (name, size) in [
        ("media/film", 6_000),
        ("media/clip", 2_000),
        ("notes", 1_500),
        ("tiny-1", 20),
        ("tiny-2", 10),
    ] {
        fs::write(root.path().join(name), vec![0u8; size]).unwrap();
    }
    root
}

/// The tab open on `root`, with its scan finished.
fn state_with(root: &Path) -> AppState {
    let mut state = AppState {
        shell: ShellView::sample(),
        ..AppState::default()
    };
    open_in(&mut state, root.to_path_buf());
    let (id, generation) = state.clean.disk_usage.scan.expect("the scan starts");
    let outcome = scan_disk_usage(root, &CancelToken::default(), |_| {});
    assert!(on_done(&mut state, id, generation, outcome));
    state
}

fn runtime_sized(mut state: AppState, size: (f32, f32)) -> Runtime<AppState> {
    state.window_size.set(size);
    state.theme_mode = ThemeMode::Dark;
    let mut rt = Runtime::new(state, app_view, size, Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

fn runtime(state: AppState) -> Runtime<AppState> {
    runtime_sized(state, (1180.0, 760.0))
}

fn settle(rt: &mut Runtime<AppState>) {
    for step in 0..4 {
        let _ = rt.frame(f64::from(step) * 0.1);
    }
}

fn press_key(rt: &mut Runtime<AppState>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    settle(rt);
}

fn id_of(state: &AppState, root: &Path, name: &str) -> DiskUsageNodeId {
    let tree = state.clean.disk_usage.tree.as_ref().unwrap();
    tree.find_by_path(&root.join(name)).unwrap()
}

fn outcome(state: &AppState, status: OpStatus, errors: Vec<OpError>) -> OpOutcome {
    OpOutcome {
        id: state.clean.active_op.unwrap(),
        status,
        files_done: 1,
        bytes_done: 0,
        errors,
        elapsed: std::time::Duration::from_millis(1),
    }
}

#[test]
fn both_charts_and_the_list_draw_in_both_themes() {
    on_big_stack(|| {
        let root = folder();
        let mut rt = runtime(state_with(root.path()));
        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            rt.state.theme_mode = theme;
            set_mode(&mut rt.state, DiskUsageChartMode::Treemap);
            rt.update(|_, _| {});
            settle(&mut rt);
            assert!(rt.find("du/treemap").is_some());
            // The folder, the file, and one entry for the two tiny ones.
            assert!(rt.find("du/list/2").is_some());
            assert!(rt.find("du/list/3").is_none());
            assert!(rt.find("du/action/trash").is_none());

            rt.click("du/mode/sunburst");
            settle(&mut rt);
            assert!(rt.find("du/sunburst/wheel").is_some());
            assert!(rt.find("du/treemap").is_none());
        }
    });
}

#[test]
fn the_keyboard_moves_opens_and_goes_up() {
    on_big_stack(|| {
        let root = folder();
        let mut rt = runtime(state_with(root.path()));
        let media = id_of(&rt.state, root.path(), "media");
        let notes = id_of(&rt.state, root.path(), "notes");

        // Nothing chosen: Enter must not press Close, nor Delete reach the panes behind.
        press_key(&mut rt, Key::Enter);
        press_key(&mut rt, Key::Delete);
        press_key(&mut rt, Key::Backspace);
        assert!(rt.state.clean.open);
        assert!(rt.state.ops.is_empty());
        assert!(rt.state.shell.overlays.confirm.is_none());

        press_key(&mut rt, Key::Down);
        assert_eq!(rt.state.clean.disk_usage.selected, Some(media));
        press_key(&mut rt, Key::Down);
        press_key(&mut rt, Key::Down);
        assert_eq!(rt.state.clean.disk_usage.selected, Some(notes));
        // A file is not opened.
        press_key(&mut rt, Key::Enter);
        assert!(!rt.state.clean.disk_usage.can_go_up());

        press_key(&mut rt, Key::Up);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.state.clean.disk_usage.focus, Some(media));
        assert_eq!(rt.state.clean.disk_usage.focused_bytes(), 8_000);
        press_key(&mut rt, Key::Backspace);
        assert!(!rt.state.clean.disk_usage.can_go_up());
        assert_eq!(rt.state.clean.disk_usage.selected, Some(media));
    });
}

/// `[x, y, width, height]` of an element, in window points.
fn rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .0
}

fn click_at(rt: &mut Runtime<AppState>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let _ = rt.frame(0.5);
}

#[test]
fn the_sunburst_follows_the_pointer() {
    on_big_stack(|| {
        let root = folder();
        let mut rt = runtime(state_with(root.path()));
        let media = id_of(&rt.state, root.path(), "media");
        rt.click("du/mode/sunburst");
        settle(&mut rt);

        // `media` is the first part clockwise and takes most of the turn: three o'clock.
        let [left, top, size, _] = rect(&rt, "du/sunburst/wheel");
        let (x, y) = (left + size * 0.5, top + size * 0.5);
        let part = (x + size * 0.5 * 0.4, y);
        rt.pointer_move(part.0, part.1);
        let _ = rt.frame(0.5);
        let hovered = rt.state.clean.disk_usage.hovered.clone().unwrap();
        assert_eq!(hovered.node_id, Some(media));

        click_at(&mut rt, part);
        assert_eq!(rt.state.clean.disk_usage.selected, Some(media));
        assert!(!rt.state.clean.disk_usage.can_go_up());
        click_at(&mut rt, part);
        assert_eq!(rt.state.clean.disk_usage.focus, Some(media));

        // Pressing the centre twice goes up and does not come back.
        settle(&mut rt);
        click_at(&mut rt, (x, y));
        click_at(&mut rt, (x, y));
        assert!(!rt.state.clean.disk_usage.can_go_up());
    });
}

#[test]
fn a_trashed_item_leaves_the_map_without_a_new_scan() {
    let root = folder();
    let mut state = state_with(root.path());
    let film = id_of(&state, root.path(), "media/film");
    let media = id_of(&state, root.path(), "media");
    drill_into(&mut state, media);
    select(&mut state, Some(film));

    request_trash(&mut state);
    // A failure keeps the item.
    let failed = outcome(
        &state,
        OpStatus::Failed,
        vec![OpError {
            path: root.path().join("media/film"),
            error: cajonera_core::FsError::NoSpace,
        }],
    );
    assert!(on_op_finished(&mut state, &failed));
    assert_eq!(state.clean.disk_usage.selected, Some(film));
    assert_eq!(state.clean.disk_usage.focused_bytes(), 8_000);

    request_trash(&mut state);
    let done = outcome(&state, OpStatus::Completed, Vec::new());
    assert!(on_op_finished(&mut state, &done));
    let ui = &state.clean.disk_usage;
    assert!(!ui.is_scanning());
    assert_eq!(ui.selected, None);
    assert_eq!(ui.focused_bytes(), 2_000);
    assert_eq!(ui.tree.as_ref().unwrap().total_bytes, 3_530);
}

#[test]
fn trash_asks_first_when_the_setting_says_so() {
    on_big_stack(|| {
        let config = tempfile::tempdir().unwrap();
        let root = folder();
        let mut state = state_with(root.path());
        let mut file = cajonera_core::config::ConfigFile::load(config.path().join("config.toml"));
        let mut values = file.config().clone();
        values.operations.confirm_trash = true;
        file.set(values);
        state.config = Some(file);
        let mut rt = runtime(state);
        press_key(&mut rt, Key::Down);
        press_key(&mut rt, Key::Delete);
        assert!(rt.state.clean.active_op.is_none());
        assert!(rt.find("confirm-dialog").is_some());

        rt.click("confirm/ok");
        settle(&mut rt);
        assert!(rt.state.clean.active_op.is_some());
        assert_eq!(
            rt.state.clean.disk_usage.trashing,
            Some(root.path().join("media"))
        );
    });
}

#[test]
fn the_map_fits_small_and_large_windows() {
    on_big_stack(|| {
        let root = folder();
        for size in [(620.0, 560.0), (900.0, 640.0), (1920.0, 1080.0)] {
            for mode in [DiskUsageChartMode::Treemap, DiskUsageChartMode::Sunburst] {
                let mut state = state_with(root.path());
                set_mode(&mut state, mode);
                let media = id_of(&state, root.path(), "media");
                select(&mut state, Some(media));
                let rt = runtime_sized(state, size);
                let [x, y, w, h] = rect(&rt, "clean");
                assert!(x >= 0.0 && x + w <= size.0, "{size:?}: {x} {w}");
                assert!(y >= 0.0 && y + h <= size.1, "{size:?}: {y} {h}");
                for key in [
                    "du/list",
                    "du/close",
                    "du/mode",
                    "du/hover",
                    "du/action/properties",
                ] {
                    let [ix, _, iw, _] = rect(&rt, key);
                    assert!(ix >= x && ix + iw <= x + w, "{size:?}: {key} {ix} {iw}");
                }
            }
        }
    });
}

#[test]
fn results_of_an_older_scan_are_ignored() {
    let root = folder();
    let mut state = state_with(root.path());
    start(&mut state);
    let (old, generation) = state.clean.disk_usage.scan.unwrap();
    start(&mut state);
    assert!(!on_done(
        &mut state,
        old,
        generation,
        DiskUsageOutcome::Unreadable
    ));
    assert!(state.clean.disk_usage.is_scanning());
    cancel(&mut state);
    assert!(state.clean.disk_usage.stopped);
    let _ = clean_view(&state, crate::theme::Appearance::Dark);
}
