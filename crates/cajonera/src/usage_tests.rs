use cajonera_core::config::{ConfigFile, Paths};
use cajonera_core::{EntryKind, GlobalHit, UiEvent, ViewMode, session::Workspace};
use rune::Tx;

use super::*;
use crate::picker::{PickerMode, PickerRequest, PickerState};
use crate::views::shell::{home, quick_open, tags};

/// A window on `dir/start`, with its files in `dir`.
fn window(dir: &Path) -> (AppState, PaneId) {
    let mut workspace = Workspace::new();
    workspace.open_tab(dir.join("start"), ViewMode::Details);
    let pane = workspace.active_pane().unwrap().id;
    let paths = Paths::with_roots(dir.join("cfg"), dir.join("state"), dir.join("cache"));
    let state = AppState {
        workspace,
        config: Some(ConfigFile::load(paths.config_file())),
        paths: Some(paths),
        startup: Startup::Ready,
        ..AppState::default()
    };
    (state, pane)
}

/// Enter `folder` as a click does, and let it list.
fn enter(s: &mut AppState, pane: PaneId, folder: &Path) {
    s.open_path(pane, folder, true);
    let generation = s.pane_generations[&pane];
    let stats = Default::default();
    let done = UiEvent::ListingDone {
        pane,
        generation,
        stats,
    };
    crate::poll::apply_event(s, done);
}

fn stay(s: &mut AppState, pane: PaneId) {
    let visit = s.usage.visits.get_mut(&pane).unwrap();
    visit.since = Instant::now().checked_sub(STAY);
    assert!(visit.since.is_some());
}

/// The names in the log and how many times each was used, sorted.
fn used(s: &AppState) -> Vec<(String, u32)> {
    let mut used: Vec<_> = s
        .usage
        .log
        .weights(unix_now())
        .map(|(path, weight)| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, weight.round() as u32)
        })
        .collect();
    used.sort();
    used
}

fn is(expected: &[(&str, u32)]) -> Vec<(String, u32)> {
    let own = |(name, times): &(&str, u32)| ((*name).to_owned(), *times);
    expected.iter().map(own).collect()
}

#[test]
fn only_the_folders_where_the_user_stays_or_opens_something_count() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (mut s, pane) = window(dir.path());
    // Passing through two folders to reach a third.
    enter(&mut s, pane, &at("a"));
    enter(&mut s, pane, &at("a/b"));
    enter(&mut s, pane, &at("a/b/c"));
    assert!(used(&s).is_empty());
    stay(&mut s, pane);
    // Listing it again is not leaving it, nor another visit.
    enter(&mut s, pane, &at("a/b/c"));
    assert!(used(&s).is_empty());
    enter(&mut s, pane, &at("d"));
    assert_eq!(used(&s), is(&[("c", 1)]));

    // Opening two files at once counts the folder once.
    home::record_file(&mut s, &at("d/one.txt"));
    home::record_file(&mut s, &at("d/two.txt"));
    let expected = [("c", 1), ("d", 1), ("one.txt", 1), ("two.txt", 1)];
    assert_eq!(used(&s), is(&expected));
    stay(&mut s, pane);
    // A file from elsewhere, as the search opens it, says nothing about this folder.
    home::record_file(&mut s, &at("e/one.txt"));
    leave_all(&mut s);
    assert_eq!(used(&s).len(), 5);
    assert_eq!(used(&s)[1], ("d".to_owned(), 1));

    // One that never lists was not visited.
    s.open_path(pane, at("gone"), true);
    leave_all(&mut s);
    assert_eq!(used(&s).len(), 5);
}

#[test]
fn a_restored_folder_or_a_tab_seen_again_is_not_a_visit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, pane) = window(dir.path());
    s.startup = Startup::Pending;
    enter(&mut s, pane, &dir.path().join("restored"));
    s.startup = Startup::Ready;
    stay(&mut s, pane);
    leave(&mut s, pane);
    assert!(used(&s).is_empty());

    let work = dir.path().join("work");
    enter(&mut s, pane, &work);
    stay(&mut s, pane);
    for _ in 0..3 {
        hide(&mut s, pane);
        show(&mut s, pane, Some(&work));
        stay(&mut s, pane);
    }
    leave(&mut s, pane);
    assert_eq!(used(&s), is(&[("work", 1)]));
}

#[test]
fn a_folder_chosen_in_the_search_counts_once_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, pane) = window(dir.path());
    let hit = GlobalHit {
        path: dir.path().join("work"),
        name: "work".into(),
        kind: EntryKind::Dir,
        score: 1,
    };
    s.quick_open.open = true;
    s.quick_open.hits = vec![hit.clone()];
    quick_open::activate_hit(&mut s, 0, &mut Tx::default());
    assert!(used(&s).is_empty(), "it may not open");
    listed(&mut s, pane);
    assert_eq!(used(&s), is(&[("work", 1)]));
    leave_all(&mut s);
    assert_eq!(used(&s), is(&[("work", 1)]));

    s.quick_open.open = true;
    s.quick_open.hits = vec![hit];
    quick_open::open_hit_new_tab(&mut s, 0, &mut Tx::default());
    let tab = s.active_pane_id().unwrap();
    assert_ne!(tab, pane);
    listed(&mut s, tab);
    assert_eq!(used(&s), is(&[("work", 2)]));
}

#[test]
fn nothing_is_kept_when_turned_off_with_recent_hidden_or_in_a_picker() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("private.txt");
    let (mut s, _) = window(dir.path());
    home::record_file(&mut s, &dir.path().join("before.txt"));
    let learn = |s: &mut AppState, on| {
        s.config.as_mut().unwrap().config_mut().search.learn_order = on;
    };
    assert!(enabled(&s));
    learn(&mut s, false);
    assert!(!enabled(&s));
    home::record_file(&mut s, &file);
    learn(&mut s, true);
    let hide = |s: &mut AppState, hidden| {
        let config = s.config.as_mut().unwrap().config_mut();
        config.home.set_hidden(HomeBlock::Recent, hidden);
    };
    hide(&mut s, true);
    assert!(!enabled(&s));
    home::record_file(&mut s, &file);
    hide(&mut s, false);
    assert_eq!(
        used(&s),
        is(&[("before.txt", 1)]),
        "and what was there stays"
    );

    s.usage.finish();
    let saved = dir.path().join("state").join("usage.json");
    let before = std::fs::read(&saved).unwrap();
    s.picker = Some(PickerState::new(PickerRequest {
        mode: PickerMode::File,
        out: dir.path().join("out"),
        initial: None,
    }));
    home::record_file(&mut s, &file);
    clear(&mut s);
    s.usage.finish();
    assert_eq!(std::fs::read(&saved).unwrap(), before);
    assert!(s.usage.saver.is_none(), "a picker does not write");
}

#[test]
fn clearing_recent_or_the_history_itself_forgets_on_disk_too() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (mut s, pane) = window(dir.path());
    let saved = |s: &mut AppState| {
        s.usage.finish();
        UsageLog::load(&s.paths.as_ref().unwrap().usage_file())
    };
    for name in ["one.txt", "two.txt"] {
        home::record_file(&mut s, &at(name));
    }
    enter(&mut s, pane, &at("work"));
    chosen(&mut s, pane);
    tags::record_recent(&mut s, &at("work"));
    assert_eq!(saved(&mut s), *s.usage.log);
    assert_eq!(used(&s).len(), 3);

    home::clear_recent_files(&mut s);
    assert_eq!(used(&s), is(&[("work", 1)]));
    tags::remove_recent(&mut s, &at("work"));
    assert!(saved(&mut s).is_empty());

    home::record_file(&mut s, &at("one.txt"));
    clear(&mut s);
    assert!(saved(&mut s).is_empty());
}

#[test]
fn a_rename_or_a_move_keeps_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (mut s, _) = window(dir.path());
    home::record_file(&mut s, &at("work/plan.md"));
    let files = vec![(at("work/plan.md"), at("work/final.md"))];
    crate::poll::apply_event(&mut s, UiEvent::FilesMoved(files));
    assert_eq!(used(&s), is(&[("final.md", 1)]));
    let folders = vec![(at("work"), at("done"))];
    crate::poll::apply_event(&mut s, UiEvent::FoldersMoved(folders));
    let paths: Vec<PathBuf> = s.usage.log.weights(0).map(|(p, _)| p.into()).collect();
    assert_eq!(paths, [at("done/final.md")]);
}
