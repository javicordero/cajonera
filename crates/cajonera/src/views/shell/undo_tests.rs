use std::path::PathBuf;
use std::sync::Arc;

use cajonera_core::{CoreHandle, Destination, FsOpRequest, OpOptions, UiEvent, Wake};
use rune::{Env, Mods, Runtime};

use super::*;
use crate::poll::apply_event;

struct NoWake;

impl Wake for NoWake {
    fn wake(&self) {}
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// A shell over the real core. The tests only rename files in a temporary folder, so the
/// Trash is never used.
struct Lab {
    root: PathBuf,
    rt: Runtime<AppState>,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Lab {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("cajonera-undo-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let core = CoreHandle::start(cajonera_core::Config::default(), Arc::new(NoWake)).unwrap();
        let state = AppState {
            core: Some(core),
            shell: ShellView::sample(),
            ..AppState::default()
        };
        let rt = Runtime::new(
            state,
            |s: &AppState, _: &mut rune::Cx<AppState>| super::super::view(s, &s.shell),
            (1180.0, 760.0),
            Env::new(true, 1.0),
        );
        let mut lab = Self { root, rt };
        lab.frame();
        lab
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn frame(&mut self) {
        let _ = self.rt.frame(0.0);
        let _ = self.rt.frame(0.0);
    }

    fn press(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.frame();
    }

    fn apply(&mut self, event: UiEvent) {
        self.rt.update(|s, _| {
            apply_event(s, event);
        });
    }

    /// Apply core events until no operation is running.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.rt.state.ops.is_empty() {
            assert!(Instant::now() < deadline, "the operation never finished");
            let events = self.rt.state.core.as_ref().unwrap().events.clone();
            if let Ok(event) = events.recv_timeout(Duration::from_secs(1)) {
                self.apply(event);
            }
        }
        self.frame();
    }

    fn rename(&mut self, from: &str, to: &str) {
        let request = FsOpRequest {
            kind: OpKind::Rename,
            sources: vec![self.path(from)],
            destination: Destination::Replace(self.path(to)),
            options: OpOptions::default(),
        };
        self.rt.state.run_op(request).expect("the core runs");
        self.settle();
    }

    /// Let the drawer look at its only item until it is `missing` or not.
    fn drawer_item_is_missing(&mut self, missing: bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.rt.update(|s, tx| {
                crate::drawer::poll(s, tx);
            });
            if self.rt.state.drawer.items[0].missing == missing {
                return;
            }
            assert!(Instant::now() < deadline, "the drawer never noticed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn undo_offers(&self) -> usize {
        let toasts = &self.rt.state.shell.overlays.toasts;
        toasts.iter().filter(|toast| toast.undo.is_some()).count()
    }
}

fn cmd_shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::CMD
    }
}

fn cmd_alt() -> Mods {
    Mods {
        alt: true,
        ..Mods::CMD
    }
}

fn z() -> Key {
    Key::Command('z')
}

#[test]
fn shortcuts_undo_and_redo_the_last_operation() {
    on_big_stack(|| {
        let mut lab = Lab::new("keys");
        std::fs::write(lab.path("a.txt"), "A").unwrap();
        lab.press(z(), Mods::CMD);
        assert!(lab.rt.state.ops.is_empty(), "nothing to undo yet");
        assert!(
            lab.rt.state.shell.status.message.is_some(),
            "and it says so"
        );

        lab.rename("a.txt", "b.txt");
        lab.press(z(), Mods::CMD);
        let id = *lab.rt.state.ops.keys().next().expect("the undo runs");
        assert_eq!(running_label(&lab.rt.state, id), Some(t("ops.undo")));
        // A second press while it runs is not queued behind it.
        lab.press(z(), Mods::CMD);
        assert_eq!(lab.rt.state.ops.len(), 1);
        lab.settle();
        assert!(lab.path("a.txt").exists() && !lab.path("b.txt").exists());
        assert!(lab.rt.state.shell.status.operation.is_none());
        assert_eq!(lab.rt.state.shell.status.tasks, 0);

        lab.press(z(), cmd_shift());
        lab.settle();
        assert!(lab.path("b.txt").exists() && !lab.path("a.txt").exists());
    });
}

#[test]
fn text_fields_keep_their_own_undo() {
    on_big_stack(|| {
        let mut lab = Lab::new("text");
        std::fs::write(lab.path("a.txt"), "A").unwrap();
        lab.rename("a.txt", "b.txt");
        lab.press(Key::Command('f'), Mods::CMD);
        assert_eq!(lab.rt.presented_focus_key(), Some("toolbar/search"));
        // The first undoes nothing in the field, which has no edits; no file moves either.
        lab.press(z(), Mods::CMD);
        lab.press(z(), cmd_shift());
        lab.press(z(), cmd_alt());
        assert!(lab.rt.state.ops.is_empty() && !lab.rt.state.undo.open);
        assert!(lab.path("b.txt").exists());
    });
}

#[test]
fn the_toast_offers_undo_for_seven_seconds() {
    on_big_stack(|| {
        let mut lab = Lab::new("toast");
        std::fs::write(lab.path("a.txt"), "A").unwrap();
        lab.rename("a.txt", "b.txt");
        assert_eq!(lab.undo_offers(), 1);
        let left = |lab: &Lab, index: usize| {
            lab.rt.state.shell.overlays.toasts[index].until - Instant::now()
        };
        let offer = left(&lab, 0);
        assert!(offer > Duration::from_secs(5) && offer <= Duration::from_secs(7));
        // Another message keeps its own, shorter time.
        lab.rt
            .update(|s, _| s.push_toast(ToastLevel::Info, "hello"));
        assert!(left(&lab, 0) > Duration::from_secs(4));
        assert!(left(&lab, 1) <= Duration::from_millis(3500));
        lab.frame();

        // A newer operation takes the offer from the older toast.
        lab.rename("b.txt", "c.txt");
        assert_eq!(lab.undo_offers(), 1);

        lab.rt.click("toast/undo");
        lab.settle();
        assert!(lab.path("b.txt").exists() && !lab.path("c.txt").exists());
        assert_eq!(lab.undo_offers(), 0, "the offer was used");
        assert!(lab.rt.find("toast/undo").is_none());
    });
}

#[test]
fn the_drawer_notices_what_undo_brings_back() {
    on_big_stack(|| {
        let mut lab = Lab::new("drawer");
        std::fs::write(lab.path("a.txt"), "a").unwrap();
        let item = lab.path("a.txt");
        lab.rt.update(|s, tx| {
            crate::drawer::add(s, &[item], tx);
        });
        lab.rename("a.txt", "b.txt");
        lab.drawer_item_is_missing(true);

        lab.press(z(), Mods::CMD);
        lab.settle();
        assert!(lab.path("a.txt").exists());
        lab.drawer_item_is_missing(false);

        lab.press(z(), cmd_shift());
        lab.settle();
        lab.drawer_item_is_missing(true);
    });
}

#[test]
fn the_panel_lists_and_runs_the_history() {
    on_big_stack(|| {
        let mut lab = Lab::new("panel");
        std::fs::write(lab.path("a.txt"), "A").unwrap();
        lab.rename("a.txt", "b.txt");
        lab.rename("b.txt", "c.txt");

        lab.press(z(), cmd_alt());
        assert!(lab.rt.find("overlay/undo").is_some());
        assert_eq!(lab.rt.presented_focus_key(), Some(UNDO_BUTTON));
        assert!(lab.rt.find(REDO_BUTTON).is_none(), "nothing to redo");

        // The button, then the shortcut, which the modal would otherwise silence.
        lab.rt.click(UNDO_BUTTON);
        lab.settle();
        assert!(lab.path("b.txt").exists());
        lab.press(z(), Mods::CMD);
        lab.settle();
        assert!(lab.path("a.txt").exists());
        assert!(lab.rt.find(UNDO_BUTTON).is_none());

        // Newest first: both are undone, and the older one is the next to redo.
        let redo = lab.rt.state.undo.history.redo.clone();
        let y = |lab: &Lab, id: u64| lab.rt.find(&format!("undo/step/{id}")).unwrap().1;
        assert!(y(&lab, redo[1].id.0) < y(&lab, redo[0].id.0));
        lab.rt.click(REDO_BUTTON);
        lab.settle();
        assert!(lab.path("b.txt").exists());

        lab.press(Key::Escape, Mods::NONE);
        assert!(!lab.rt.state.undo.open);
    });
}

#[test]
fn a_refused_undo_explains_itself_and_can_be_removed() {
    on_big_stack(|| {
        let mut lab = Lab::new("refused");
        std::fs::write(lab.path("a.txt"), "A").unwrap();
        lab.rename("a.txt", "b.txt");
        std::fs::write(lab.path("a.txt"), "new").unwrap();
        lab.press(z(), cmd_alt());
        lab.press(z(), Mods::CMD);
        lab.settle();
        assert_eq!(std::fs::read_to_string(lab.path("a.txt")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(lab.path("b.txt")).unwrap(), "A");
        assert!(lab.rt.find("undo/report").is_some());
        let toast = &lab.rt.state.shell.overlays.toasts.last().unwrap().message;
        assert!(toast.contains("a.txt"), "{toast}");
        assert!(toast.contains(&reason(&UndoProblem {
            path: lab.path("a.txt"),
            reason: UndoRefusal::Occupied,
        })));

        lab.rt.click("undo/run-undo/forget");
        let events = lab.rt.state.core.as_ref().unwrap().events.clone();
        while !lab.rt.state.undo.history.undo.is_empty() {
            let event = events.recv_timeout(Duration::from_secs(30)).unwrap();
            lab.apply(event);
        }
        lab.frame();
        assert!(lab.rt.find(UNDO_BUTTON).is_none() && lab.rt.find("undo/report").is_none());
        assert!(lab.path("a.txt").exists() && lab.path("b.txt").exists());
    });
}

fn step(id: u64, kind: OpKind, items: usize, path: &str, target: Option<&str>) -> UndoStepView {
    UndoStepView {
        id: UndoStepId(id),
        op: OpId(id),
        kind,
        items,
        path: PathBuf::from(path),
        target: target.map(PathBuf::from),
        replaced: 0,
    }
}

#[test]
fn a_long_history_opens_on_the_next_step() {
    on_big_stack(|| {
        let mut lab = Lab::new("long");
        let steps = |first: u64| {
            (first..first + 20)
                .map(|id| step(id, OpKind::Copy, 1, "/demo/a.txt", None))
                .collect()
        };
        let history = UndoHistory {
            undo: steps(1),
            redo: steps(100),
        };
        lab.apply(UiEvent::UndoHistory(history));
        lab.press(z(), cmd_alt());
        for _ in 0..30 {
            let _ = lab.rt.frame(0.05);
        }
        let view = lab.rt.presented("undo/viewport").unwrap().0;
        let button = lab.rt.presented(UNDO_BUTTON).unwrap().0;
        assert!(
            button[1] >= view[1] && button[1] + button[3] <= view[1] + view[3],
            "button {button:?} is inside {view:?}"
        );
    });
}

#[test]
fn every_kind_and_reason_has_a_text() {
    for kind in [
        OpKind::Copy,
        OpKind::Move,
        OpKind::Duplicate,
        OpKind::Trash,
        OpKind::Rename,
        OpKind::CreateDir,
        OpKind::CreateFile,
    ] {
        for items in [1, 3] {
            let text = describe(&step(1, kind, items, "/demo/a.txt", Some("/other/b.txt")));
            assert!(!text.contains("undo.") && !text.contains("{{"), "{text}");
            assert_eq!(text.contains("a.txt"), items == 1, "{text}");
        }
    }
    let moved = describe(&step(
        1,
        OpKind::Move,
        1,
        "/demo/a.txt",
        Some("/other/a.txt"),
    ));
    assert!(moved.contains("other"), "{moved}");
    for reason_kind in [
        UndoRefusal::Missing,
        UndoRefusal::Changed,
        UndoRefusal::Occupied,
        UndoRefusal::ParentMissing,
        UndoRefusal::NotInTrash,
        UndoRefusal::Replaced,
        UndoRefusal::SourceLeft,
        UndoRefusal::TooLarge,
    ] {
        let text = reason(&UndoProblem {
            path: "/demo/a.txt".into(),
            reason: reason_kind,
        });
        assert!(!text.contains("undo.") && !text.contains("{{"), "{text}");
    }
}

#[test]
fn a_replaced_file_is_mentioned_once() {
    let mut moved = step(1, OpKind::Move, 2, "/demo/a.txt", Some("/other/a.txt"));
    moved.replaced = 1;
    let mut outcome = UndoOutcome {
        id: OpId(2),
        direction: UndoDirection::Undo,
        step: Some(moved),
        status: OpStatus::Completed,
        done: 2,
        refused: 0,
        problems: Vec::new(),
    };
    let lost = i18n::plural("undo.replaced", 1);
    assert!(summary(&outcome).contains(&lost));
    outcome.done = 1;
    outcome.refused = 1;
    outcome.problems = vec![UndoProblem {
        path: "/demo/a.txt".into(),
        reason: UndoRefusal::Replaced,
    }];
    assert!(!summary(&outcome).contains(&lost));
    assert!(report(&outcome, 1).is_some());
}
