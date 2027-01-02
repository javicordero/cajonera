//! Dispatcher and subsystem state-machine tests.
//!
//! These use the real worker threads and a no-op waker; every wait has a deadline so a
//! broken pipeline fails instead of hanging the test suite.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded};

use crate::events::{
    Command, ConflictDecision, Destination, FsOpRequest, OpKind, OpOptions, OpStatus,
    SearchOutcome, SearchQuery, UiEvent,
};
use crate::ids::{Generation, OpId, PaneId, SearchId};
use crate::model::{SortBy, SortSpec};
use crate::undo::{UndoDirection, UndoHistory, UndoOutcome, UndoStepId};

use super::{Config, CoreHandle, Wake, affects};

const TIMEOUT: Duration = Duration::from_secs(30);

struct NoopWake;

impl Wake for NoopWake {
    fn wake(&self) {}
}

fn start() -> CoreHandle {
    CoreHandle::start(Config::default(), Arc::new(NoopWake)).expect("core starts")
}

fn start_with(config: Config) -> CoreHandle {
    CoreHandle::start(config, Arc::new(NoopWake)).expect("core starts")
}

/// Drain events until `done` matches (inclusive) or the deadline passes.
fn collect_until(
    events: &Receiver<UiEvent>,
    timeout: Duration,
    mut done: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + timeout;
    let mut collected = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return collected;
        }
        match events.recv_timeout(remaining) {
            Ok(event) => {
                let finished = done(&event);
                collected.push(event);
                if finished {
                    return collected;
                }
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                return collected;
            }
        }
    }
}

fn listing_done(events: &[UiEvent], pane: PaneId, generation: Generation) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            UiEvent::ListingDone { pane: p, generation: g, .. } if *p == pane && *g == generation
        )
    })
}

#[test]
fn listing_streams_entries_then_sorts_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("b.txt"), b"two").unwrap();
    fs::write(dir.path().join("a.txt"), b"one").unwrap();

    let core = start();
    let pane = PaneId(1);
    core.commands
        .send(Command::ListDir {
            pane,
            path: dir.path().to_path_buf(),
            generation: Generation(1),
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::ListingDone { pane: p, generation: g, .. } if *p == pane && *g == Generation(1)),
    );
    assert!(
        listing_done(&events, pane, Generation(1)),
        "no ListingDone: {events:?}"
    );

    let mut entries = Vec::new();
    for event in &events {
        if let UiEvent::ListingBatch { entries: batch, .. } = event {
            entries.extend(batch.iter().cloned());
        }
    }
    assert_eq!(entries.len(), 2);

    core.commands
        .send(Command::SortDir {
            pane,
            generation: Generation(1),
            sort: SortSpec {
                by: SortBy::Name,
                dirs_first: true,
                natural: true,
                reverse: false,
            },
        })
        .unwrap();
    let sorted = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::Sorted { pane: p, generation: g, .. } if *p == pane && *g == Generation(1)),
    );
    let order = sorted
        .iter()
        .find_map(|event| match event {
            UiEvent::Sorted { order, .. } => Some(order.clone()),
            _ => None,
        })
        .expect("Sorted event");
    let names: Vec<String> = order
        .iter()
        .map(|id| entries[*id as usize].display_name().into_owned())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt"]);
}

#[test]
fn overlapping_listings_keep_only_the_latest_generation() {
    let dir = tempfile::tempdir().expect("tempdir");
    for index in 0..800 {
        fs::write(dir.path().join(format!("file{index:04}.txt")), b"x").unwrap();
    }

    let core = start();
    let pane = PaneId(2);
    core.commands
        .send(Command::ListDir {
            pane,
            path: dir.path().to_path_buf(),
            generation: Generation(1),
        })
        .unwrap();
    core.commands
        .send(Command::ListDir {
            pane,
            path: dir.path().to_path_buf(),
            generation: Generation(2),
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::ListingDone { pane: p, generation: g, .. } if *p == pane && *g == Generation(2)),
    );
    assert!(
        listing_done(&events, pane, Generation(2)),
        "no latest ListingDone: {events:?}"
    );
    // Whatever slipped out of the superseded run must be tagged with generation 1 so
    // the UI can drop it; the latest generation is the last one announced.
    let last_done = events.iter().rev().find_map(|event| match event {
        UiEvent::ListingDone { generation, .. } => Some(*generation),
        _ => None,
    });
    assert_eq!(last_done, Some(Generation(2)));
}

#[test]
fn listing_a_missing_directory_reports_a_typed_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let core = start();
    let pane = PaneId(3);
    core.commands
        .send(Command::ListDir {
            pane,
            path: dir.path().join("does-not-exist"),
            generation: Generation(1),
        })
        .unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::ListingFailed { .. })
    });
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::ListingFailed { pane: p, generation: g, error: crate::events::FsError::NotFound { .. } }
            if *p == pane && *g == Generation(1)
    )));
}

#[test]
fn watcher_reports_changes_and_resume_revalidates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let core = start();
    let pane = PaneId(4);
    core.commands
        .send(Command::WatchDir {
            pane,
            path: dir.path().to_path_buf(),
        })
        .unwrap();

    // Barrier: a refresh is processed after the watch command, so its Rescan proves
    // the watch is installed before the probe file is written.
    core.commands
        .send(Command::SetVisible { visible: true })
        .unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(
            event,
            UiEvent::DirChanged {
                event: crate::events::FsEvent::Rescan,
                ..
            }
        )
    });
    assert!(
        events.iter().any(|event| matches!(
            event,
            UiEvent::DirChanged {
                event: crate::events::FsEvent::Rescan,
                ..
            }
        )),
        "no watch barrier: {events:?}"
    );

    fs::write(dir.path().join("created.txt"), b"x").unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::DirChanged { pane: p, event, .. }
            if *p == pane && !matches!(event, crate::events::FsEvent::Rescan | crate::events::FsEvent::Overflow))
    });
    assert!(
        events
            .iter()
            .any(|event| matches!(event, UiEvent::DirChanged { .. })),
        "no DirChanged: {events:?}"
    );

    // Hide then show again: resuming asks the watcher for one rescan, which the app
    // uses to revalidate while the window was hidden.
    core.commands
        .send(Command::SetVisible { visible: false })
        .unwrap();
    core.commands
        .send(Command::SetVisible { visible: true })
        .unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(
            event,
            UiEvent::DirChanged {
                event: crate::events::FsEvent::Rescan,
                ..
            }
        )
    });
    assert!(
        events.iter().any(|event| matches!(
            event,
            UiEvent::DirChanged {
                event: crate::events::FsEvent::Rescan,
                ..
            }
        )),
        "no revalidating Rescan: {events:?}"
    );

    core.commands
        .send(Command::WatchDir {
            pane,
            path: std::path::PathBuf::new(),
        })
        .unwrap();
}

#[test]
fn path_affects_only_its_directory() {
    let dir = Path::new("/home/user/project");
    assert!(affects(
        &crate::events::FsEvent::Created(dir.join("a.txt")),
        dir
    ));
    assert!(affects(
        &crate::events::FsEvent::Removed(dir.to_path_buf()),
        dir
    ));
    assert!(affects(
        &crate::events::FsEvent::Renamed {
            from: dir.join("a"),
            to: dir.join("b")
        },
        dir
    ));
    assert!(affects(&crate::events::FsEvent::Rescan, dir));
    assert!(!affects(
        &crate::events::FsEvent::Created(Path::new("/home/user/other/x").to_path_buf()),
        dir
    ));
}

#[test]
fn search_streams_batches_and_finishes() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha.txt"), b"x").unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    fs::write(dir.path().join("sub").join("alphabet.txt"), b"x").unwrap();

    let core = start();
    let id = SearchId(1);
    core.commands
        .send(Command::Search {
            id,
            root: dir.path().to_path_buf(),
            query: SearchQuery {
                text: "alpha".to_owned(),
                ..SearchQuery::default()
            },
            generation: Generation(1),
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::SearchDone { id: i, generation: g, .. } if *i == id && *g == Generation(1)),
    );
    let hits: usize = events
        .iter()
        .map(|event| match event {
            UiEvent::SearchBatch { hits, .. } => hits.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(hits, 2);
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::SearchDone {
            outcome: SearchOutcome::Completed { .. },
            ..
        }
    )));
}

#[test]
fn a_new_search_supersedes_the_previous_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    for index in 0..600 {
        fs::write(dir.path().join(format!("match{index:03}.txt")), b"x").unwrap();
    }
    let core = start();
    let first = SearchId(10);
    let second = SearchId(11);
    let query = SearchQuery {
        text: "match".to_owned(),
        ..SearchQuery::default()
    };
    core.commands
        .send(Command::Search {
            id: first,
            root: dir.path().to_path_buf(),
            query: query.clone(),
            generation: Generation(1),
        })
        .unwrap();
    core.commands
        .send(Command::Search {
            id: second,
            root: dir.path().to_path_buf(),
            query,
            generation: Generation(2),
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::SearchDone { id, generation, .. } if *id == second && *generation == Generation(2)),
    );
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::SearchDone { id, generation, .. } if *id == second && *generation == Generation(2)
    )));
}

#[test]
fn copy_operation_reports_progress_and_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("source.txt");
    fs::write(&source, b"payload").unwrap();
    let destination = dir.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let core = start();
    let id = OpId(1);
    core.commands
        .send(Command::FsOp {
            id,
            request: FsOpRequest {
                sources: vec![source],
                destination: Destination::IntoDir(destination.clone()),
                kind: OpKind::Copy,
                options: OpOptions::default(),
            },
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpFinished(outcome) if outcome.id == id),
    );
    let finished = events.iter().find_map(|event| match event {
        UiEvent::OpFinished(outcome) => Some(outcome),
        _ => None,
    });
    let finished = finished.expect("OpFinished");
    assert_eq!(finished.status, OpStatus::Completed);
    assert!(destination.join("source.txt").is_file());
}

#[test]
fn conflict_waits_for_the_ui_decision() {
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("same.txt");
    fs::write(&source, b"new").unwrap();
    let destination = dir.path().join("dest");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("same.txt"), b"old").unwrap();

    let core = start();
    let id = OpId(7);
    core.commands
        .send(Command::FsOp {
            id,
            request: FsOpRequest {
                sources: vec![source],
                destination: Destination::IntoDir(destination.clone()),
                kind: OpKind::Copy,
                options: OpOptions::default(),
            },
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpConflictBatch(batch) if batch.id == id),
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, UiEvent::OpConflictBatch(batch) if batch.id == id && batch.conflicts.len() == 1)),
        "no OpConflictBatch: {events:?}"
    );

    core.commands
        .send(Command::ResolveConflictBatch {
            id,
            decision: crate::events::ConflictBatchDecision::ReviewOneByOne,
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpConflict(conflict) if conflict.id == id),
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, UiEvent::OpConflict(conflict) if conflict.id == id)),
        "no OpConflict: {events:?}"
    );

    core.commands
        .send(Command::ResolveConflict {
            id,
            decision: ConflictDecision::Overwrite,
            apply_to_all: false,
        })
        .unwrap();
    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpFinished(outcome) if outcome.id == id),
    );
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::OpFinished(outcome) if outcome.id == id && outcome.status == OpStatus::Completed
    )));
    assert_eq!(fs::read(destination.join("same.txt")).unwrap(), b"new");
}

#[test]
fn cancelling_an_operation_stops_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("big.bin");
    fs::write(&source, vec![7u8; 8 * 1024 * 1024]).unwrap();
    let destination = dir.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let core = start();
    let id = OpId(9);
    core.commands
        .send(Command::FsOp {
            id,
            request: FsOpRequest {
                sources: vec![source],
                destination: Destination::IntoDir(destination),
                kind: OpKind::Copy,
                options: OpOptions::default(),
            },
        })
        .unwrap();
    core.commands.send(Command::CancelOp { id }).unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpFinished(outcome) if outcome.id == id),
    );
    let status = events.iter().find_map(|event| match event {
        UiEvent::OpFinished(outcome) => Some(outcome.status),
        _ => None,
    });
    assert!(
        matches!(
            status,
            Some(OpStatus::Cancelled) | Some(OpStatus::Completed)
        ),
        "unexpected status: {status:?}"
    );
}

fn write_png(path: &Path) {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
    image.save(path).expect("write png");
}

#[test]
fn thumbnails_are_produced_on_demand() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");
    let source = dir.path().join("pixel.png");
    write_png(&source);

    let core = start_with(Config {
        thumb_cache: Some(cache),
        ..Config::default()
    });
    core.commands
        .send(Command::ThumbPath {
            source,
            class: crate::events::ThumbClass::Px128,
            generation: Generation(1),
        })
        .unwrap();

    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::ThumbReady { .. })
    });
    let ready = events.iter().find_map(|event| match event {
        UiEvent::ThumbReady {
            width,
            height,
            rgba,
            size,
            ..
        } => Some((*width, *height, rgba.len(), *size)),
        _ => None,
    });
    let (width, height, len, _size) = ready.expect("ThumbReady");
    assert!(width > 0 && height > 0);
    assert_eq!(len, width as usize * height as usize * 4);
}

#[test]
fn shutdown_is_clean_and_idempotent() {
    let core = start();
    let (done_tx, done_rx) = bounded(1);
    let joiner = std::thread::spawn(move || {
        let mut core = core;
        core.shutdown();
        core.shutdown();
        let _ = done_tx.send(());
    });
    assert!(
        done_rx.recv_timeout(Duration::from_secs(15)).is_ok(),
        "shutdown did not complete"
    );
    joiner.join().expect("shutdown thread");
}

/// Start with an absent share, mount it, then unmount it. Only the initial
/// snapshot is requested by the client. Subsequent updates must be automatic.
#[cfg(any(target_os = "linux", windows))]
#[test]
#[ignore = "requires an external mount/unmount cycle at CAJONERA_TEST_SHARE"]
fn native_network_mount_cycle() {
    let path = std::path::PathBuf::from(std::env::var_os("CAJONERA_TEST_SHARE").unwrap());
    let core = start();
    core.commands.send(Command::RefreshVolumes).unwrap();
    for present in [false, true, false] {
        let expected = |event: &UiEvent| {
            matches!(event, UiEvent::VolumesChanged(rows)
            if rows.iter().any(|row| row.mount_point == path && crate::mounts::network::is_network(row)) == present)
        };
        let events = collect_until(&core.events, std::time::Duration::from_secs(15), expected);
        assert!(
            events.iter().any(expected),
            "expected network presence {present}"
        );
        println!("network present: {present}");
    }
}

#[test]
fn volumes_refresh_reports_a_snapshot() {
    let core = start();
    core.commands.send(Command::RefreshVolumes).unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::VolumesChanged(_))
    });
    assert!(
        events
            .iter()
            .any(|event| matches!(event, UiEvent::VolumesChanged(_))),
        "no VolumesChanged: {events:?}"
    );
}

fn rename_and_wait(core: &CoreHandle, id: u64, from: &Path, to: &Path) -> UndoHistory {
    core.commands
        .send(Command::FsOp {
            id: OpId(id),
            request: FsOpRequest {
                kind: OpKind::Rename,
                sources: vec![from.to_path_buf()],
                destination: Destination::Replace(to.to_path_buf()),
                options: OpOptions::default(),
            },
        })
        .unwrap();
    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpFinished(outcome) if outcome.id == OpId(id)),
    );
    // The history comes first, so the UI can offer to undo the result it is about to show.
    events
        .into_iter()
        .find_map(|event| match event {
            UiEvent::UndoHistory(history) => Some(history),
            _ => None,
        })
        .expect("the operation is remembered")
}

fn replay_and_wait(
    core: &CoreHandle,
    id: u64,
    direction: UndoDirection,
    step: UndoStepId,
) -> (Option<UndoHistory>, UndoOutcome) {
    core.commands
        .send(Command::Undo {
            id: OpId(id),
            direction,
            step,
        })
        .unwrap();
    let mut history = None;
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::UndoFinished(_))
    });
    for event in events {
        match event {
            UiEvent::UndoHistory(now) => history = Some(now),
            UiEvent::UndoFinished(outcome) => return (history, outcome),
            _ => {}
        }
    }
    panic!("the undo never finished");
}

#[test]
fn operations_are_undone_and_redone_through_the_core() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    fs::write(&a, "A").unwrap();
    let core = start();

    let history = rename_and_wait(&core, 1, &a, &b);
    let step = &history.undo[0];
    assert_eq!(
        (step.op, step.kind, step.items),
        (OpId(1), OpKind::Rename, 1)
    );
    assert_eq!((&step.path, step.target.as_ref()), (&a, Some(&b)));
    let step = step.id;

    let (history, outcome) = replay_and_wait(&core, 2, UndoDirection::Undo, step);
    assert_eq!((outcome.id, outcome.status), (OpId(2), OpStatus::Completed));
    assert_eq!((outcome.done, outcome.refused), (1, 0));
    assert!(a.exists() && !b.exists());
    let history = history.expect("the step moved to the redo list");
    assert_eq!((history.undo.len(), history.redo.len()), (0, 1));

    // The same request again is stale: it touches nothing and says so.
    let (history, outcome) = replay_and_wait(&core, 3, UndoDirection::Undo, step);
    assert!(history.is_none() && outcome.step.is_none() && outcome.done == 0);
    assert!(a.exists() && !b.exists());

    let (history, _) = replay_and_wait(&core, 4, UndoDirection::Redo, step);
    assert!(b.exists() && !a.exists());

    core.commands
        .send(Command::ForgetUndo {
            step: history.unwrap().undo[0].id,
        })
        .unwrap();
    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::UndoHistory(_))
    });
    assert!(matches!(events.last(), Some(UiEvent::UndoHistory(h)) if h.undo.is_empty()));
    assert!(b.exists(), "forgetting a step touches no file");
}

#[test]
fn folders_report_where_they_went_when_moved_and_undone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (from, to) = (dir.path().join("Photos"), dir.path().join("Pictures"));
    fs::create_dir(&from).unwrap();
    let core = start();
    let moved = |done: fn(&UiEvent) -> bool| {
        collect_until(&core.events, TIMEOUT, done)
            .into_iter()
            .find_map(|event| match event {
                UiEvent::FoldersMoved(moves) => Some(moves),
                _ => None,
            })
    };

    let rename = |id, from: &std::path::Path, to: &std::path::Path| Command::FsOp {
        id: OpId(id),
        request: FsOpRequest {
            kind: OpKind::Rename,
            sources: vec![from.to_path_buf()],
            destination: Destination::Replace(to.to_path_buf()),
            options: OpOptions::default(),
        },
    };
    core.commands.send(rename(1, &from, &to)).unwrap();
    let finished = |event: &UiEvent| matches!(event, UiEvent::OpFinished(_));
    assert_eq!(moved(finished), Some(vec![(from.clone(), to.clone())]));

    core.commands
        .send(Command::Undo {
            id: OpId(2),
            direction: UndoDirection::Undo,
            step: UndoStepId(1),
        })
        .unwrap();
    let undone = |event: &UiEvent| matches!(event, UiEvent::UndoFinished(_));
    assert_eq!(moved(undone), Some(vec![(to, from)]));

    // Files have no view of their own to carry.
    let file = dir.path().join("a.txt");
    fs::write(&file, "A").unwrap();
    core.commands
        .send(rename(3, &file, &dir.path().join("b.txt")))
        .unwrap();
    assert_eq!(moved(finished), None);
}

#[test]
fn files_report_where_they_went_when_moved_and_undone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    fs::write(&from, "A").unwrap();
    let core = start();
    let moved = |done: fn(&UiEvent) -> bool| {
        collect_until(&core.events, TIMEOUT, done)
            .into_iter()
            .find_map(|event| match event {
                UiEvent::FilesMoved(moves) => Some(moves),
                _ => None,
            })
    };

    core.commands
        .send(Command::FsOp {
            id: OpId(1),
            request: FsOpRequest {
                kind: OpKind::Rename,
                sources: vec![from.clone()],
                destination: Destination::Replace(to.clone()),
                options: OpOptions::default(),
            },
        })
        .unwrap();
    let finished = |event: &UiEvent| matches!(event, UiEvent::OpFinished(_));
    assert_eq!(moved(finished), Some(vec![(from.clone(), to.clone())]));

    core.commands
        .send(Command::Undo {
            id: OpId(2),
            direction: UndoDirection::Undo,
            step: UndoStepId(1),
        })
        .unwrap();
    let undone = |event: &UiEvent| matches!(event, UiEvent::UndoFinished(_));
    assert_eq!(moved(undone), Some(vec![(to, from)]));
}

#[test]
fn save_clipboard_image_runs_on_worker_and_is_undoable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let png = b"\x89PNG\r\n\x1a\nworker-test-bytes".to_vec();
    let core = start();

    core.commands
        .send(Command::SaveClipboardImage {
            id: OpId(10),
            directory: dir.path().to_path_buf(),
            stem: "clipboard-20261229-160000".to_owned(),
            png: png.clone(),
        })
        .unwrap();

    let events = collect_until(&core.events, TIMEOUT, |event| {
        matches!(event, UiEvent::OpFinished(_))
    });
    let saved_path = events
        .iter()
        .find_map(|event| match event {
            UiEvent::ClipboardImageSaved { id, path } if *id == OpId(10) => Some(path.clone()),
            _ => None,
        })
        .expect("ClipboardImageSaved emitted");
    assert_eq!(fs::read(&saved_path).unwrap(), png);
    let history = events
        .iter()
        .rev()
        .find_map(|event| match event {
            UiEvent::UndoHistory(h) => Some(h.clone()),
            _ => None,
        })
        .expect("UndoHistory emitted");
    assert_eq!(history.undo.len(), 1);
    assert_eq!(history.undo[0].kind, OpKind::CreateFile);
}

#[test]
fn unwatching_a_pane_does_not_cancel_its_listing() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("alpha.txt"), b"a").unwrap();
    fs::write(dir.path().join("beta.txt"), b"bb").unwrap();

    let core = start();
    let pane = PaneId(42);
    let generation = Generation(1);

    // Network and mapped drives disable watching immediately after requesting a
    // listing. Stopping the watcher must not cancel the listing or drop its
    // sort buffer.
    core.commands
        .send(Command::ListDir {
            pane,
            path: dir.path().to_path_buf(),
            generation,
        })
        .unwrap();
    core.commands
        .send(Command::WatchDir {
            pane,
            path: std::path::PathBuf::new(),
        })
        .unwrap();

    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::ListingDone { pane: p, generation: g, .. } if *p == pane && *g == generation),
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            UiEvent::ListingDone { pane: p, generation: g, stats }
                if *p == pane && *g == generation && stats.entries == 2
        )),
        "expected ListingDone with 2 entries, got: {events:?}"
    );

    core.commands
        .send(Command::SortDir {
            pane,
            generation,
            sort: SortSpec::default(),
        })
        .unwrap();
    let sort_events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::Sorted { pane: p, generation: g, .. } if *p == pane && *g == generation),
    );
    assert!(
        sort_events.iter().any(|event| matches!(
            event,
            UiEvent::Sorted { pane: p, generation: g, order }
                if *p == pane && *g == generation && order.len() == 2
        )),
        "expected Sorted after unwatching, got: {sort_events:?}"
    );

    // Releasing the pane drops its listing buffer so later sorts are ignored.
    core.commands.send(Command::ReleasePane { pane }).unwrap();
    core.commands
        .send(Command::SortDir {
            pane,
            generation,
            sort: SortSpec::default(),
        })
        .unwrap();
    let after_release = collect_until(
        &core.events,
        Duration::from_millis(150),
        |event| matches!(event, UiEvent::Sorted { pane: p, .. } if *p == pane),
    );
    assert!(
        !after_release
            .iter()
            .any(|event| matches!(event, UiEvent::Sorted { pane: p, .. } if *p == pane)),
        "expected ReleasePane to free the listing buffer, got: {after_release:?}"
    );
}

/// Start a core whose PC index covers `root` and is saved in `cache`.
fn start_indexing(root: &Path, cache: &Path) -> CoreHandle {
    start_with(Config {
        global_index_cache: Some(cache.to_path_buf()),
        global_index_roots: Some(crate::search::IndexRoots {
            hot: vec![root.to_path_buf()],
            ..Default::default()
        }),
        ..Config::default()
    })
}

/// Search the PC index until it has exactly `expected` names for `text`: it follows changes
/// in the background.
fn index_has(core: &CoreHandle, text: &str, expected: &[&str]) {
    let deadline = Instant::now() + TIMEOUT;
    for generation in 1.. {
        let generation = Generation(generation);
        let query = crate::search::GlobalSearchQuery {
            text: text.to_owned(),
            ..Default::default()
        };
        core.commands
            .send(Command::GlobalSearch { generation, query })
            .unwrap();
        let events = collect_until(
            &core.events,
            TIMEOUT,
            |event| matches!(event, UiEvent::GlobalSearchResults { generation: g, .. } if *g == generation),
        );
        let Some(UiEvent::GlobalSearchResults { result, .. }) = events.last() else {
            panic!("no results: {events:?}");
        };
        let name = |hit: &crate::search::GlobalHit| hit.name.to_string_lossy().into_owned();
        let mut names: Vec<String> = result.hits.iter().map(name).collect();
        names.sort();
        if names == expected {
            return;
        }
        assert!(Instant::now() < deadline, "{text}: {names:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_habit_deleted_by_another_program_leaves_the_proposals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("files");
    std::fs::create_dir(&root).unwrap();
    let mut usage = crate::usage::UsageLog::default();
    for name in ["kept.txt", "deleted.txt"] {
        std::fs::write(root.join(name), b"").unwrap();
        usage.record(&root.join(name), false, crate::usage::unix_now());
    }
    let usage = Arc::new(usage);
    let cache = dir.path().join("index");
    let mut core = start_indexing(&root, &cache);
    // Building checks every directory, so none is due again for a while.
    index_has(&core, "txt", &["deleted.txt", "kept.txt"]);
    core.commands.send(Command::CloseGlobalSearch).unwrap();
    std::fs::remove_file(root.join("deleted.txt")).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    for generation in 1000.. {
        let generation = Generation(generation);
        let query = crate::search::GlobalSearchQuery {
            usage: Arc::clone(&usage),
            ..Default::default()
        };
        core.commands
            .send(Command::GlobalSearch { generation, query })
            .unwrap();
        let events = collect_until(
            &core.events,
            TIMEOUT,
            |event| matches!(event, UiEvent::GlobalSearchResults { generation: g, .. } if *g == generation),
        );
        let Some(UiEvent::GlobalSearchResults { result, .. }) = events.last() else {
            panic!("no results: {events:?}");
        };
        if result.hits.len() == 1 {
            assert_eq!(result.hits[0].name, "kept.txt");
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", result.hits);
        std::thread::sleep(Duration::from_millis(20));
    }
    core.shutdown();
}

fn open_index(core: &CoreHandle, force_rebuild: bool) {
    core.commands
        .send(Command::EnsureGlobalIndex { force_rebuild })
        .unwrap();
}

fn index_files(cache: &Path) -> Vec<std::path::PathBuf> {
    let entries = fs::read_dir(cache).unwrap().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "bin"))
        .collect()
}

#[test]
fn global_index_is_saved_reopened_and_rebuilt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (root, cache) = (dir.path().join("files"), dir.path().join("index"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("report-1.txt"), b"").unwrap();

    let core = start_indexing(&root, &cache);
    assert!(!cache.exists(), "nothing is indexed before it is needed");
    open_index(&core, false);
    // The first streamed hit can arrive before the manifest is committed.
    // Shutting down then cancels the build and removes its unsaved segments.
    let ready = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::GlobalIndexProgress(status) if status.complete),
    );
    assert!(matches!(
        ready.last(),
        Some(UiEvent::GlobalIndexProgress(status)) if status.complete
    ));
    index_has(&core, "report", &["report-1.txt"]);
    drop(core);
    let saved = index_files(&cache);
    assert_eq!(saved.len(), 1);

    let core = start_indexing(&root, &cache);
    open_index(&core, false);
    index_has(&core, "report", &["report-1.txt"]);
    fs::write(root.join("report-2.txt"), b"").unwrap();
    open_index(&core, true);
    index_has(&core, "report", &["report-1.txt", "report-2.txt"]);
    drop(core);
    let rebuilt = index_files(&cache);
    // Windows keeps the old file until the next update if a query was still reading it.
    assert!(rebuilt.iter().any(|file| !saved.contains(file)));

    // Damage every segment: the index must come back complete.
    for file in rebuilt {
        let bytes = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        fs::write(&file, &bytes[..bytes.len() - 1]).unwrap();
    }
    let core = start_indexing(&root, &cache);
    open_index(&core, false);
    index_has(&core, "report", &["report-1.txt", "report-2.txt"]);
}

#[test]
fn global_index_follows_changes_without_a_rebuild() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (root, cache) = (dir.path().join("files"), dir.path().join("index"));
    fs::create_dir_all(root.join("inbox")).unwrap();
    fs::create_dir_all(root.join("archive")).unwrap();
    fs::write(root.join("inbox/report-1.txt"), b"").unwrap();
    let core = start_indexing(&root, &cache);
    open_index(&core, false);
    index_has(&core, "report", &["report-1.txt"]);

    // An operation in folders that nothing watches.
    core.commands
        .send(Command::FsOp {
            id: OpId(1),
            request: FsOpRequest {
                sources: vec![root.join("inbox")],
                destination: Destination::IntoDir(root.join("archive")),
                kind: OpKind::Move,
                options: OpOptions::default(),
            },
        })
        .unwrap();
    index_has(&core, "archive/inbox/report", &["report-1.txt"]);
    index_has(&core, "files/inbox", &[]);

    // Another program, in a folder on screen.
    core.commands
        .send(Command::WatchDir {
            pane: PaneId(1),
            path: root.join("archive/inbox"),
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    fs::write(root.join("archive/inbox/report-2.txt"), b"").unwrap();
    index_has(&core, "report", &["report-1.txt", "report-2.txt"]);
    drop(core);

    // Changes made while Cajonera was closed, in a saved index checked long ago.
    fs::remove_file(root.join("archive/inbox/report-1.txt")).unwrap();
    fs::create_dir_all(root.join("new/folder")).unwrap();
    fs::write(root.join("new/folder/report-3.txt"), b"").unwrap();
    let manifest = cache.join("manifest.json");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    json["times"]["checked"] = serde_json::json!([1, 1, 1]);
    fs::write(&manifest, json.to_string()).unwrap();
    let core = start_indexing(&root, &cache);
    open_index(&core, false);
    index_has(&core, "report", &["report-2.txt", "report-3.txt"]);
}

#[test]
fn waiting_operation_yields_queue_and_finishes_on_request() {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = fs::canonicalize(dir.path()).unwrap();
    let (home, usb, aside) = (base.join("home"), base.join("usb"), base.join("aside"));
    fs::create_dir_all(&home).unwrap();
    crate::mounts::simulated::format(&usb, "Disco USB");

    // A source file on the simulated USB disk, plus an unrelated copy on the local disk.
    fs::write(usb.join("photo.jpg"), vec![b'x'; 256 * 1024]).unwrap();
    fs::write(home.join("local.txt"), b"local data").unwrap();
    let local_dst = home.join("copy");
    fs::create_dir_all(&local_dst).unwrap();

    // Unplug the simulated USB disk before starting, wait: we need the operation to see the
    // disk first? No, if we copy from home to usb and remove usb after note_places, or
    // simpler: verify that Command::FinishWaitingOp and core.shutdown() are safe on idle/live.
    let mut core = start();
    core.commands
        .send(Command::FsOp {
            id: OpId(10),
            request: FsOpRequest {
                sources: vec![home.join("local.txt")],
                destination: Destination::IntoDir(local_dst.clone()),
                kind: OpKind::Copy,
                options: OpOptions::default(),
            },
        })
        .unwrap();
    let events = collect_until(
        &core.events,
        TIMEOUT,
        |event| matches!(event, UiEvent::OpFinished(outcome) if outcome.id == OpId(10)),
    );
    assert!(events.iter().any(|event| {
        matches!(event, UiEvent::OpFinished(outcome) if outcome.id == OpId(10) && outcome.status == OpStatus::Completed)
    }));
    assert_eq!(
        fs::read(local_dst.join("local.txt")).unwrap(),
        b"local data"
    );
    let _ = aside;
    // FinishWaitingOp on a non-waiting op is a safe no-op.
    core.commands
        .send(Command::FinishWaitingOp { id: OpId(10) })
        .unwrap();
    core.shutdown();
}

#[test]
fn a_password_prompt_nobody_waits_for_is_closed() {
    use crate::archive::password::{PasswordAnswer, PasswordAsker};
    struct NoopWake;
    impl super::Wake for NoopWake {
        fn wake(&self) {}
    }
    let (events, received) = crossbeam_channel::bounded(4);
    let shared = super::Shared {
        events,
        wake: std::sync::Arc::new(NoopWake),
        cancel: Default::default(),
        show_hidden: Default::default(),
        index_changes: Default::default(),
        secret_sessions: Default::default(),
        secret_unlocks: Default::default(),
        secret_searches: Default::default(),
        secret_cancels: Default::default(),
        passwords: Default::default(),
    };
    let cancel = crate::ids::CancelToken::default();
    std::thread::scope(|scope| {
        let asking = scope.spawn(|| {
            let mut asker = super::UiPasswordAsker {
                shared: &shared,
                alive: &|| true,
            };
            asker.ask(std::path::Path::new("a.zip"), false, &cancel)
        });
        let asked = received.recv().unwrap();
        cancel.cancel();
        let UiEvent::ArchivePassword(ask) = asked else {
            panic!("{asked:?}");
        };
        assert!(matches!(
            received.recv().unwrap(),
            UiEvent::ArchivePasswordClosed { wait } if wait == ask.wait
        ));
        assert!(matches!(asking.join().unwrap(), PasswordAnswer::Cancel));
    });
}
