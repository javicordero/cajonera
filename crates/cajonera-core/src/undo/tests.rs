//! Undo and redo through the real engine, inside temporary directories, with a fake Trash.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::events::{
    ConflictDecision, ConflictPolicy, Destination, FsOpRequest, OpOptions, OpOutcome, OpProgress,
};
use crate::fsops::{OpContext, ScriptedResolver, run};
use crate::ids::CancelToken;

/// A Trash that is a folder next to the test's files.
struct FakeBin {
    dir: PathBuf,
    next: u32,
    located: HashMap<PathBuf, TrashToken>,
    /// Discarding these paths fails, as a locked file would.
    refuse: Vec<PathBuf>,
}

impl FakeBin {
    fn stored(&self, token: &TrashToken) -> PathBuf {
        self.dir.join(&token.id)
    }

    fn count(&self) -> usize {
        fs::read_dir(&self.dir).unwrap().count()
    }
}

impl TrashBin for FakeBin {
    fn discard(&mut self, path: &Path) -> Result<(), FsError> {
        if self.refuse.iter().any(|refused| refused == path) {
            return Err(FsError::Busy {
                path: path.to_path_buf(),
            });
        }
        self.next += 1;
        let token = TrashToken {
            id: self.next.to_string().into(),
            name: path.file_name().unwrap().to_owned(),
            original_parent: path.parent().unwrap().to_path_buf(),
            time_deleted: i64::from(self.next),
        };
        fs::rename(path, self.stored(&token)).unwrap();
        self.located.insert(path.to_path_buf(), token);
        Ok(())
    }

    fn locate(&mut self, discarded: &[PathBuf]) -> Vec<Option<TrashToken>> {
        discarded
            .iter()
            .map(|path| self.located.get(path).cloned())
            .collect()
    }

    fn holds(&mut self, token: &TrashToken) -> bool {
        fs::symlink_metadata(self.stored(token)).is_ok()
    }

    fn restore(&mut self, token: &TrashToken) -> Result<(), FsError> {
        let target = token.original_parent.join(&token.name);
        assert!(
            fs::symlink_metadata(&target).is_err(),
            "restore must never be asked to overwrite {}",
            target.display()
        );
        fs::rename(self.stored(token), target).unwrap();
        Ok(())
    }
}

/// What to change in the context before a run.
#[derive(Clone, Default)]
struct Setup {
    cancel_after: Option<u64>,
    cross_device: bool,
    answers: Vec<ConflictDecision>,
}

struct Lab {
    root: TempDir,
    bin: FakeBin,
    stack: UndoStack,
    ops: u64,
    setup: Setup,
}

impl Lab {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("bin");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(root.path().join("home")).unwrap();
        Self {
            root,
            bin: FakeBin {
                dir,
                next: 0,
                located: HashMap::new(),
                refuse: Vec::new(),
            },
            stack: UndoStack::default(),
            ops: 0,
            setup: Setup::default(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        // Join per component: one separator style per platform.
        name.split('/')
            .fold(self.root.path().join("home"), |path, part| path.join(part))
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn mkdir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// Every file and folder under home with the content of the files.
    fn tree(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(root).unwrap().to_string_lossy();
                let name = name.replace('\\', "/");
                if path.is_dir() {
                    out.push(format!("{name}/"));
                    walk(root, &path, out);
                } else {
                    out.push(format!("{name}={}", fs::read_to_string(&path).unwrap()));
                }
            }
        }
        let home = self.root.path().join("home");
        let mut out = Vec::new();
        walk(&home, &home, &mut out);
        out.sort();
        out
    }

    fn with_ctx<T>(&mut self, work: impl FnOnce(&mut OpContext<'_>) -> T) -> T {
        self.ops += 1;
        let setup = std::mem::take(&mut self.setup);
        let cancel = CancelToken::default();
        let trigger = cancel.clone();
        let mut sink = move |progress: OpProgress| {
            if setup
                .cancel_after
                .is_some_and(|after| progress.files_done >= after)
            {
                trigger.cancel();
            }
        };
        let mut resolver = ScriptedResolver::new(setup.answers);
        let mut ctx = OpContext::new(OpId(self.ops), cancel, &mut resolver, &mut sink)
            .with_bin(&mut self.bin);
        ctx.progress_interval = Duration::ZERO;
        ctx.force_cross_device = setup.cross_device;
        work(&mut ctx)
    }

    fn op(&mut self, kind: OpKind, sources: &[&Path], destination: Destination) -> OpOutcome {
        let request = FsOpRequest {
            sources: sources.iter().map(|path| path.to_path_buf()).collect(),
            destination,
            kind,
            options: OpOptions {
                conflict: ConflictPolicy::Ask,
                ..OpOptions::default()
            },
        };
        let (outcome, changes) = self.with_ctx(|ctx| {
            let outcome = run(request, ctx);
            (outcome, std::mem::take(&mut ctx.changes))
        });
        self.stack
            .record(outcome.id, kind, changes, outcome.files_done > 0);
        outcome
    }

    fn rename(&mut self, from: &Path, to: &Path) -> OpOutcome {
        self.op(OpKind::Rename, &[from], Destination::Replace(to.into()))
    }

    fn replay(&mut self, direction: UndoDirection) -> UndoOutcome {
        let history = self.stack.view();
        let next = match direction {
            UndoDirection::Undo => &history.undo,
            UndoDirection::Redo => &history.redo,
        };
        let id = next.first().expect("a step to replay").id;
        let step = self.stack.take(direction, id).unwrap();
        let replayed = self.with_ctx(|ctx| replay(step, direction, ctx));
        let outcome = replayed.outcome.clone();
        self.stack.settle(direction, replayed);
        outcome
    }

    fn undo(&mut self) -> UndoOutcome {
        self.replay(UndoDirection::Undo)
    }

    fn redo(&mut self) -> UndoOutcome {
        self.replay(UndoDirection::Redo)
    }

    /// (undo, redo) lengths.
    fn depth(&self) -> (usize, usize) {
        let view = self.stack.view();
        (view.undo.len(), view.redo.len())
    }

    /// Undo gives `before`, redo gives the state after the operation, twice.
    fn assert_round_trip(&mut self, before: &[String]) {
        let after = self.tree();
        assert_ne!(before, after, "the operation changed something");
        for _ in 0..2 {
            let undone = self.undo();
            assert_eq!(undone.status, OpStatus::Completed, "{undone:?}");
            assert_eq!(self.tree(), before);
            let redone = self.redo();
            assert_eq!(redone.status, OpStatus::Completed, "{redone:?}");
            assert_eq!(self.tree(), after);
        }
    }
}

fn into(dir: &Path) -> Destination {
    Destination::IntoDir(dir.to_path_buf())
}

fn reasons(outcome: &UndoOutcome) -> Vec<String> {
    let name = |reason: &UndoRefusal| match reason {
        UndoRefusal::Failed(_) => "Failed".to_owned(),
        other => format!("{other:?}"),
    };
    outcome
        .problems
        .iter()
        .map(|problem| {
            let file = problem.path.file_name().unwrap_or_default();
            format!("{}: {}", file.to_string_lossy(), name(&problem.reason))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Every undoable kind, there and back
// ---------------------------------------------------------------------------------------

#[test]
fn rename_round_trips_even_after_an_edit() {
    let mut lab = Lab::new();
    let from = lab.write("a.txt", "A");
    let to = lab.path("b.txt");
    let before = lab.tree();
    lab.rename(&from, &to);
    let view = lab.stack.view().undo[0].clone();
    assert_eq!((view.kind, view.items), (OpKind::Rename, 1));
    assert_eq!((view.path, view.target), (from.clone(), Some(to.clone())));
    lab.assert_round_trip(&before);

    fs::write(&to, "edited in place").unwrap();
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert_eq!(fs::read_to_string(&from).unwrap(), "edited in place");
}

#[test]
fn case_only_rename_round_trips() {
    let mut lab = Lab::new();
    let from = lab.write("photo.jpg", "x");
    let before = lab.tree();
    let outcome = lab.rename(&from, &lab.path("Photo.JPG"));
    assert_eq!(outcome.status, OpStatus::Completed, "{:?}", outcome.errors);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    lab.assert_round_trip(&before);
}

#[test]
fn move_of_many_items_is_one_step() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "A");
    let b = lab.write("b.txt", "B");
    let folder = lab.write("folder/deep/c.txt", "C");
    let folder = folder.parent().unwrap().parent().unwrap().to_path_buf();
    let target = lab.mkdir("target");
    let before = lab.tree();
    lab.op(OpKind::Move, &[&a, &b, &folder], into(&target));
    assert_eq!(lab.depth(), (1, 0));
    assert_eq!(lab.stack.view().undo[0].items, 3);
    lab.assert_round_trip(&before);
}

#[test]
fn copy_and_duplicate_undo_into_the_trash() {
    for kind in [OpKind::Copy, OpKind::Duplicate] {
        let mut lab = Lab::new();
        lab.write("folder/deep/c.txt", "C");
        let folder = lab.path("folder");
        let file = lab.write("a.txt", "A");
        let target = lab.mkdir("target");
        let destination = if kind == OpKind::Copy {
            into(&target)
        } else {
            into(folder.parent().unwrap())
        };
        let before = lab.tree();
        let outcome = lab.op(kind, &[&folder, &file], destination);
        assert_eq!(
            outcome.status,
            OpStatus::Completed,
            "{kind:?}: {:?}",
            outcome.errors
        );
        assert_eq!(lab.stack.view().undo[0].items, 2, "one item per source");
        lab.assert_round_trip(&before);
        lab.undo();
        assert_eq!(lab.bin.count(), 2, "copies are in the Trash, not deleted");
    }
}

#[test]
fn trash_round_trips() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    lab.write("folder/b.txt", "B");
    let folder = lab.path("folder");
    let before = lab.tree();
    lab.op(OpKind::Trash, &[&file, &folder], into(&lab.path("")));
    lab.assert_round_trip(&before);
}

#[test]
fn created_file_and_folder_round_trip() {
    for kind in [OpKind::CreateDir, OpKind::CreateFile] {
        let mut lab = Lab::new();
        let before = lab.tree();
        let path = lab.path("new");
        lab.op(kind, &[], Destination::Replace(path));
        lab.assert_round_trip(&before);
    }
}

#[test]
fn a_folder_that_was_used_after_creating_it_is_not_taken_away() {
    let mut lab = Lab::new();
    let folder = lab.path("new");
    lab.op(OpKind::CreateDir, &[], Destination::Replace(folder));
    lab.write("new/work.txt", "work");
    assert_eq!(reasons(&lab.undo()), ["new: Changed"]);
    assert!(lab.path("new/work.txt").exists());
}

#[test]
fn move_across_disks_round_trips() {
    let mut lab = Lab::new();
    lab.write("folder/a.txt", "A");
    let folder = lab.path("folder");
    let target = lab.mkdir("target");
    let before = lab.tree();
    lab.setup.cross_device = true;
    lab.op(OpKind::Move, &[&folder], into(&target));
    assert_eq!(lab.stack.view().undo[0].items, 1, "staging is not recorded");
    let after = lab.tree();
    lab.setup.cross_device = true;
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert_eq!(lab.tree(), before);
    lab.setup.cross_device = true;
    lab.redo();
    assert_eq!(lab.tree(), after);
}

// ---------------------------------------------------------------------------------------
// What really happened, not what was asked for
// ---------------------------------------------------------------------------------------

#[test]
fn keep_both_undoes_the_name_that_was_really_used() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let mut lab = Lab::new();
        let source = lab.write("a.txt", "new");
        lab.write("target/a.txt", "old");
        let before = lab.tree();
        lab.setup.answers = vec![ConflictDecision::KeepBoth];
        lab.op(kind, &[&source], into(&lab.path("target")));
        lab.assert_round_trip(&before);
    }
}

#[test]
fn skipped_items_are_not_part_of_the_step() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "A");
    let b = lab.write("b.txt", "B");
    lab.write("target/a.txt", "old");
    let before = lab.tree();
    lab.setup.answers = vec![ConflictDecision::Skip];
    lab.op(OpKind::Copy, &[&a, &b], into(&lab.path("target")));
    assert_eq!(lab.stack.view().undo[0].items, 1);
    lab.assert_round_trip(&before);

    // Everything skipped: nothing to undo.
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "A");
    lab.write("target/a.txt", "old");
    lab.setup.answers = vec![ConflictDecision::Skip];
    lab.op(OpKind::Move, &[&a], into(&lab.path("target")));
    assert_eq!(lab.depth(), (0, 0));
}

#[test]
fn merged_folders_are_separated_again() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let mut lab = Lab::new();
        lab.write("docs/new.txt", "new");
        lab.write("docs/sub/inner.txt", "inner");
        lab.write("target/docs/old.txt", "old");
        let before = lab.tree();
        lab.setup.answers = vec![ConflictDecision::Merge];
        lab.op(kind, &[&lab.path("docs")], into(&lab.path("target")));
        assert_eq!(lab.stack.view().undo[0].items, 2);
        lab.assert_round_trip(&before);
        lab.undo();
        assert_eq!(
            fs::read_to_string(lab.path("target/docs/old.txt")).unwrap(),
            "old"
        );
    }
}

#[test]
fn a_copy_that_replaced_a_file_stays_and_says_why() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "new");
    let b = lab.write("b.txt", "B");
    let replaced = lab.write("target/a.txt", "old");
    lab.setup.answers = vec![ConflictDecision::Overwrite];
    lab.op(OpKind::Copy, &[&a, &b], into(&lab.path("target")));
    let step = lab.stack.view().undo[0].clone();
    assert_eq!((step.items, step.replaced), (2, 1));

    let outcome = lab.undo();
    assert_eq!((outcome.done, outcome.refused), (1, 1));
    assert_eq!(reasons(&outcome), ["a.txt: Replaced"]);
    assert_eq!(fs::read_to_string(&replaced).unwrap(), "new");
    assert!(!lab.path("target/b.txt").exists());
    assert_eq!(lab.depth(), (0, 1));
}

#[test]
fn a_step_that_only_replaced_files_is_refused_until_it_is_forgotten() {
    let mut lab = Lab::new();
    let first = lab.write("first.txt", "1");
    lab.rename(&first, &lab.path("second.txt"));
    let a = lab.write("a.txt", "new");
    lab.write("target/a.txt", "old");
    lab.setup.answers = vec![ConflictDecision::Overwrite];
    lab.op(OpKind::Copy, &[&a], into(&lab.path("target")));
    let before = lab.tree();

    let outcome = lab.undo();
    assert_eq!((outcome.status, outcome.done), (OpStatus::Failed, 0));
    assert_eq!(lab.tree(), before);
    assert_eq!(lab.depth(), (2, 0), "an older step is not undone instead");

    let id = lab.stack.view().undo[0].id;
    assert!(lab.stack.forget(id));
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert!(first.exists());
}

#[test]
fn a_move_that_replaced_a_file_goes_back_and_reports_the_loss() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "new");
    lab.write("b.txt", "old");
    lab.setup.answers = vec![ConflictDecision::Overwrite];
    lab.rename(&a, &lab.path("b.txt"));
    let outcome = lab.undo();
    assert_eq!(outcome.done, 1);
    assert_eq!(outcome.step.unwrap().replaced, 1);
    assert_eq!(lab.tree(), ["a.txt=new"]);
}

#[test]
fn a_cancelled_copy_undoes_exactly_what_it_left() {
    let mut lab = Lab::new();
    for index in 0..6 {
        lab.write(&format!("folder/{index}.txt"), "x");
    }
    let target = lab.mkdir("target");
    let before = lab.tree();
    lab.setup.cancel_after = Some(3);
    let outcome = lab.op(OpKind::Copy, &[&lab.path("folder")], into(&target));
    assert_eq!(outcome.status, OpStatus::Cancelled);
    assert!(lab.path("target/folder").exists(), "a partial folder stays");
    lab.assert_round_trip(&before);
}

#[test]
fn a_failed_item_does_not_hide_the_ones_that_worked() {
    let mut lab = Lab::new();
    let locked = lab.write("locked.txt", "L");
    let free = lab.write("free.txt", "F");
    lab.bin.refuse = vec![locked.clone()];
    let outcome = lab.op(OpKind::Trash, &[&locked, &free], into(&lab.path("")));
    assert_eq!(outcome.errors.len(), 1);
    assert_eq!(lab.stack.view().undo[0].items, 1);
    lab.undo();
    assert_eq!(lab.tree(), ["free.txt=F", "locked.txt=L"]);
}

// ---------------------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------------------

/// Undo must refuse with `reason`, change nothing and keep the step.
fn assert_refused(lab: &mut Lab, reason: &str) {
    let before = lab.tree();
    let depth = lab.depth();
    let outcome = lab.undo();
    assert_eq!(outcome.status, OpStatus::Failed);
    assert_eq!(outcome.done, 0);
    assert_eq!(reasons(&outcome), [reason]);
    assert_eq!(lab.tree(), before);
    assert_eq!(lab.depth(), depth);
}

#[test]
fn rename_is_refused_when_either_name_changed_hands() {
    let mut lab = Lab::new();
    let from = lab.write("a.txt", "A");
    let to = lab.path("b.txt");
    lab.rename(&from, &to);
    lab.write("a.txt", "someone else");
    assert_refused(&mut lab, "a.txt: Occupied");
    fs::remove_file(&from).unwrap();

    // The new name now belongs to another item.
    fs::remove_file(&to).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    lab.write("b.txt", "another item");
    assert_refused(&mut lab, "b.txt: Changed");

    fs::remove_file(&to).unwrap();
    assert_refused(&mut lab, "b.txt: Missing");
}

#[test]
fn undo_works_again_once_the_obstacle_is_gone() {
    let mut lab = Lab::new();
    let from = lab.write("a.txt", "A");
    lab.rename(&from, &lab.path("b.txt"));
    lab.write("a.txt", "obstacle");
    assert_refused(&mut lab, "a.txt: Occupied");
    fs::remove_file(&from).unwrap();
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert_eq!(lab.tree(), ["a.txt=A"]);
}

#[test]
fn a_modified_copy_is_not_taken_away() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    lab.write("folder/b.txt", "B");
    let target = lab.mkdir("target");
    lab.op(OpKind::Copy, &[&file], into(&target));
    fs::write(lab.path("target/a.txt"), "edited").unwrap();
    assert_refused(&mut lab, "a.txt: Changed");

    // A file added deep inside a copied folder counts too.
    lab.op(OpKind::Copy, &[&lab.path("folder")], into(&target));
    lab.write("target/folder/added.txt", "mine");
    assert_refused(&mut lab, "folder: Changed");
}

#[test]
fn trash_is_refused_when_it_cannot_go_back() {
    let mut lab = Lab::new();
    let file = lab.write("folder/a.txt", "A");
    lab.op(OpKind::Trash, &[&file], into(&lab.path("folder")));
    lab.write("folder/a.txt", "newer");
    assert_refused(&mut lab, "a.txt: Occupied");

    fs::remove_dir_all(lab.path("folder")).unwrap();
    assert_refused(&mut lab, "a.txt: ParentMissing");

    lab.mkdir("folder");
    for entry in fs::read_dir(&lab.bin.dir).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    assert_refused(&mut lab, "a.txt: NotInTrash");
}

#[test]
fn an_item_the_trash_does_not_list_is_refused() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    lab.op(OpKind::Trash, &[&file], into(&lab.path("")));
    let log = {
        let mut log = ChangeLog::default();
        log.trashed(&file, None);
        log
    };
    lab.stack.record(OpId(99), OpKind::Trash, log, true);
    assert_refused(&mut lab, "a.txt: NotInTrash");
}

#[test]
fn redo_is_refused_too_when_something_changed() {
    let mut lab = Lab::new();
    let from = lab.write("a.txt", "A");
    lab.rename(&from, &lab.path("b.txt"));
    lab.undo();
    lab.write("b.txt", "someone else");
    let outcome = lab.redo();
    assert_eq!(reasons(&outcome), ["b.txt: Occupied"]);
    assert_eq!(lab.depth(), (0, 1), "the step can be retried");
    assert_eq!(lab.tree(), ["a.txt=A", "b.txt=someone else"]);
}

#[test]
fn a_partial_undo_splits_the_step() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "A");
    let b = lab.write("b.txt", "B");
    let c = lab.write("c.txt", "C");
    let target = lab.mkdir("target");
    let before = lab.tree();
    lab.op(OpKind::Move, &[&a, &b, &c], into(&target));
    let after = lab.tree();
    lab.write("b.txt", "obstacle");

    let outcome = lab.undo();
    assert_eq!((outcome.done, outcome.refused), (2, 1));
    assert_eq!(reasons(&outcome), ["b.txt: Occupied"]);
    let view = lab.stack.view();
    assert_eq!((view.undo[0].items, view.redo[0].items), (1, 2));
    assert_ne!(view.undo[0].id, view.redo[0].id);
    assert_eq!(view.undo[0].path, b);

    fs::remove_file(&b).unwrap();
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert_eq!(lab.tree(), before);
    lab.redo();
    lab.redo();
    assert_eq!(lab.tree(), after);
}

#[test]
fn a_merge_that_cannot_go_back_leaves_no_empty_folder() {
    let mut lab = Lab::new();
    lab.write("docs/new.txt", "new");
    lab.write("target/docs/old.txt", "old");
    lab.setup.answers = vec![ConflictDecision::Merge];
    lab.op(
        OpKind::Move,
        &[&lab.path("docs")],
        into(&lab.path("target")),
    );
    fs::remove_file(lab.path("target/docs/new.txt")).unwrap();
    assert_refused(&mut lab, "new.txt: Missing");
}

#[test]
fn a_cancelled_undo_keeps_the_rest_of_the_step() {
    let mut lab = Lab::new();
    let files: Vec<PathBuf> = (0..4)
        .map(|index| lab.write(&format!("{index}.txt"), "x"))
        .collect();
    let sources: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
    let target = lab.mkdir("target");
    let before = lab.tree();
    lab.op(OpKind::Move, &sources, into(&target));
    lab.setup.cancel_after = Some(2);
    let outcome = lab.undo();
    assert_eq!(outcome.status, OpStatus::Cancelled);
    assert_eq!(outcome.done, 2);
    assert_eq!(lab.depth(), (1, 1));
    lab.undo();
    assert_eq!(lab.tree(), before);
}

// ---------------------------------------------------------------------------------------
// The history
// ---------------------------------------------------------------------------------------

#[test]
fn the_history_keeps_the_newest_twenty_steps() {
    let mut lab = Lab::new();
    for index in 0..UNDO_LIMIT + 5 {
        let path = lab.path(&format!("{index:02}"));
        lab.op(OpKind::CreateDir, &[], Destination::Replace(path));
    }
    let view = lab.stack.view();
    assert_eq!(view.undo.len(), UNDO_LIMIT);
    assert_eq!(view.undo[0].path, lab.path("24"), "newest first");
    assert_eq!(view.undo[UNDO_LIMIT - 1].path, lab.path("05"));
    for _ in 0..UNDO_LIMIT {
        assert_eq!(lab.undo().status, OpStatus::Completed);
    }
    assert_eq!(lab.depth(), (0, UNDO_LIMIT));
    assert_eq!(lab.tree(), ["00/", "01/", "02/", "03/", "04/"]);
}

#[test]
fn steps_that_build_on_each_other_undo_in_order() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    let before = lab.tree();
    let folder = lab.path("new");
    lab.op(OpKind::CreateDir, &[], Destination::Replace(folder.clone()));
    lab.op(OpKind::Move, &[&file], into(&folder));
    lab.rename(&folder, &lab.path("renamed"));
    let after = lab.tree();
    for _ in 0..3 {
        assert_eq!(lab.undo().status, OpStatus::Completed);
    }
    assert_eq!(lab.tree(), before);
    for _ in 0..3 {
        assert_eq!(lab.redo().status, OpStatus::Completed);
    }
    assert_eq!(lab.tree(), after);
}

#[test]
fn a_new_operation_clears_redo() {
    for permanent_delete in [false, true] {
        let mut lab = Lab::new();
        let file = lab.write("a.txt", "A");
        let other = lab.write("other.txt", "O");
        lab.rename(&file, &lab.path("b.txt"));
        lab.undo();
        assert_eq!(lab.depth(), (0, 1));
        if permanent_delete {
            lab.op(OpKind::Delete, &[&other], into(&lab.path("")));
            assert_eq!(lab.depth(), (0, 0), "not undoable, but still a change");
        } else {
            lab.rename(&other, &lab.path("c.txt"));
            assert_eq!(lab.depth(), (1, 0));
        }
    }
}

#[test]
fn an_operation_that_did_nothing_keeps_redo() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    lab.rename(&file, &lab.path("b.txt"));
    lab.undo();
    let outcome = lab.rename(&lab.path("gone.txt"), &lab.path("x.txt"));
    assert_eq!(outcome.status, OpStatus::Failed);
    assert_eq!(lab.depth(), (0, 1));
}

#[test]
fn only_the_step_the_user_saw_is_taken() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    lab.rename(&file, &lab.path("b.txt"));
    let shown = lab.stack.view().undo[0].id;
    lab.rename(&lab.path("b.txt"), &lab.path("c.txt"));
    assert!(lab.stack.take(UndoDirection::Undo, shown).is_none());
    assert_eq!(lab.depth(), (2, 0));
}

/// What a bulk rename will record: many pairs in one step, with a swap through a temporary
/// name. Undo and redo must replay it as a whole, and the history must show the net result.
#[test]
fn many_renames_in_one_step_undo_and_redo_together() {
    let mut lab = Lab::new();
    for name in ["a", "b", "c", "d"] {
        lab.write(name, name);
    }
    let before = lab.tree();
    let mut log = ChangeLog::default();
    for (from, to) in [
        ("a", "tmp"),
        ("b", "a"),
        ("tmp", "b"),
        ("c", "e"),
        ("d", "c"),
    ] {
        fs::rename(lab.path(from), lab.path(to)).unwrap();
        log.moved(&lab.path(from), &lab.path(to), false);
    }
    lab.stack.record(OpId(1), OpKind::Rename, log, true);
    let step = lab.stack.view().undo[0].clone();
    assert_eq!(step.items, 4, "the temporary name is not an item");
    assert_eq!(
        (step.path, step.target),
        (lab.path("a"), Some(lab.path("b")))
    );
    lab.assert_round_trip(&before);
    let outcome = lab.undo();
    assert_eq!(outcome.done, 4);
}

#[test]
fn batch_rename_swap_chain_and_case_only_undo_redo_atomically() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "alpha");
    let b = lab.write("b.txt", "beta");
    let c = lab.write("c.txt", "gamma");
    let d = lab.write("d.txt", "delta");
    let before = lab.tree();

    // Swap a <-> b, chain c -> e, d -> c
    let targets = vec![
        lab.path("b.txt"),
        lab.path("a.txt"),
        lab.path("e.txt"),
        lab.path("c.txt"),
    ];
    let outcome = lab.op(
        OpKind::Rename,
        &[&a, &b, &c, &d],
        Destination::Targets(targets),
    );
    assert_eq!(outcome.status, OpStatus::Completed);
    assert_eq!(outcome.files_done, 4);
    assert!(outcome.errors.is_empty());

    assert_eq!(fs::read_to_string(lab.path("b.txt")).unwrap(), "alpha");
    assert_eq!(fs::read_to_string(lab.path("a.txt")).unwrap(), "beta");
    assert_eq!(fs::read_to_string(lab.path("e.txt")).unwrap(), "gamma");
    assert_eq!(fs::read_to_string(lab.path("c.txt")).unwrap(), "delta");
    assert!(!lab.path("d.txt").exists());

    // Recorded as one atomic undo step with 4 items.
    let step = lab.stack.view().undo[0].clone();
    assert_eq!((step.kind, step.items), (OpKind::Rename, 4));

    // Full round-trip undo -> redo -> undo.
    lab.assert_round_trip(&before);
    let undone = lab.undo();
    assert_eq!(undone.status, OpStatus::Completed);
    assert_eq!(undone.done, 4);
    assert_eq!(lab.tree(), before);
}

#[test]
fn batch_rename_undo_refuses_atomically_when_target_changed() {
    let mut lab = Lab::new();
    let a = lab.write("a.txt", "alpha");
    let b = lab.write("b.txt", "beta");

    // Swap a <-> b
    let outcome = lab.op(
        OpKind::Rename,
        &[&a, &b],
        Destination::Targets(vec![lab.path("b.txt"), lab.path("a.txt")]),
    );
    assert_eq!(outcome.status, OpStatus::Completed);

    // Externally delete one of the renamed targets before undo.
    fs::remove_file(lab.path("a.txt")).unwrap();
    let snapshot_after_delete = lab.tree();

    let undone = lab.undo();
    assert_eq!(undone.status, OpStatus::Failed);
    assert_eq!(undone.done, 0);
    assert_eq!(undone.refused, 1);
    assert!(matches!(undone.problems[0].reason, UndoRefusal::Missing));
    // Nothing was moved and no temp files were left behind.
    assert_eq!(lab.tree(), snapshot_after_delete);
}

#[test]
fn a_batch_that_fails_or_is_cancelled_changes_nothing() {
    use crate::fsops::Job;

    let mut lab = Lab::new();
    for name in ["a", "b", "c", "taken"] {
        lab.write(name, name);
    }
    let before = lab.tree();
    let moves = |lab: &Lab, last: &str| {
        [("a", "b"), ("b", "a"), ("c", last)].map(|(from, to)| (lab.path(from), lab.path(to)))
    };

    // The last rename fails, by itself or because another entry took the name.
    for last in ["missing/c", "taken"] {
        let moves = moves(&lab, last);
        let (failed_at, recorded) = lab.with_ctx(|ctx| {
            let mut bin = SystemTrash::default();
            let mut job = Job::new(ctx, OpOptions::default(), &mut bin);
            let failure = job.move_all(&moves).expect_err("the batch fails");
            (failure.index, !job.changes.is_empty())
        });
        assert_eq!(failed_at, 2, "{last}");
        assert!(!recorded, "nothing to undo");
        assert_eq!(lab.tree(), before, "{last}");
    }

    let moves = moves(&lab, "d");
    let sources = moves.each_ref().map(|(from, _)| from.as_path());
    let targets = moves.iter().map(|(_, to)| to.clone()).collect();
    lab.setup.cancel_after = Some(1);
    let outcome = lab.op(OpKind::Rename, &sources, Destination::Targets(targets));
    assert_eq!(
        (outcome.status, outcome.files_done),
        (OpStatus::Cancelled, 0)
    );
    assert_eq!(lab.tree(), before);
    assert_eq!(lab.depth(), (0, 0));
}

#[test]
fn a_batch_never_replaces_an_entry_outside_it() {
    let mut lab = Lab::new();
    let a = lab.write("a", "a");
    let b = lab.write("b", "b");
    lab.write("taken", "taken");
    let before = lab.tree();
    let targets = vec![lab.path("c"), lab.path("taken")];
    let outcome = lab.op(OpKind::Rename, &[&a, &b], Destination::Targets(targets));
    assert_eq!(
        (outcome.status, outcome.errors.len()),
        (OpStatus::Failed, 1)
    );
    assert_eq!(lab.tree(), before);
}

#[test]
fn undoing_a_batch_is_refused_whole_when_an_old_name_is_taken() {
    let mut lab = Lab::new();
    let a = lab.write("a", "a");
    let b = lab.write("b", "b");
    let targets = vec![lab.path("x"), lab.path("y")];
    lab.op(OpKind::Rename, &[&a, &b], Destination::Targets(targets));
    lab.write("b", "newer");
    let now = lab.tree();
    let undone = lab.undo();
    assert_eq!((undone.status, undone.done), (OpStatus::Failed, 0));
    assert_eq!(reasons(&undone), ["b: Occupied"]);
    assert_eq!(lab.tree(), now);

    // Once the name is free the same step works.
    fs::remove_file(&b).unwrap();
    assert_eq!(lab.undo().status, OpStatus::Completed);
    assert_eq!(fs::read_to_string(&b).unwrap(), "b");
}

#[test]
fn a_batch_reports_where_each_entry_went() {
    let mut lab = Lab::new();
    let (a, b) = (lab.write("a", "a"), lab.write("b", "b"));
    let request = FsOpRequest {
        sources: vec![a.clone(), b.clone()],
        destination: Destination::Targets(vec![b.clone(), a.clone()]),
        kind: OpKind::Rename,
        options: OpOptions::default(),
    };
    let changes = lab.with_ctx(|ctx| {
        run(request, ctx);
        std::mem::take(&mut ctx.changes)
    });
    assert_eq!(
        moved_files(&changes.items),
        [(a.clone(), b.clone()), (b, a)]
    );
}

#[test]
fn batch_requests_that_make_no_sense_are_refused() {
    let mut lab = Lab::new();
    let folder = lab.mkdir("folder");
    let inside = lab.write("folder/a", "a");
    let b = lab.write("b", "b");
    let before = lab.tree();
    let refused: [(&[&Path], &[&str]); 5] = [
        (&[&folder, &inside], &["other", "folder/x"]),
        (&[&inside, &b], &["folder/x", "folder/b"]),
        (&[&inside, &b], &["folder/x"]),
        (&[&b, &b], &["x", "y"]),
        (&[&folder, &b], &["same", "same"]),
    ];
    for (sources, targets) in refused {
        let targets = targets.iter().map(|name| lab.path(name)).collect();
        let outcome = lab.op(OpKind::Rename, sources, Destination::Targets(targets));
        assert_eq!(outcome.status, OpStatus::Failed);
        assert_eq!(lab.tree(), before);
    }
}

#[test]
fn batch_rename_case_only_round_trips() {
    let mut lab = Lab::new();
    let a = lab.write("alpha.txt", "one");
    let b = lab.write("beta.txt", "two");
    let before = lab.tree();

    let outcome = lab.op(
        OpKind::Rename,
        &[&a, &b],
        Destination::Targets(vec![lab.path("ALPHA.txt"), lab.path("BETA.txt")]),
    );
    assert_eq!(outcome.status, OpStatus::Completed);
    assert_eq!(outcome.files_done, 2);

    lab.assert_round_trip(&before);
}

#[test]
fn a_step_past_the_item_limit_is_refused_as_a_whole() {
    let mut log = ChangeLog::default();
    let path = Path::new("missing");
    for _ in 0..=change::MAX_STEP_ITEMS {
        log.trashed(path, None);
    }
    assert!(log.too_large && log.items.is_empty());
    let mut lab = Lab::new();
    lab.stack.record(OpId(1), OpKind::Trash, log, true);
    let outcome = lab.undo();
    assert!(matches!(outcome.problems[0].reason, UndoRefusal::TooLarge));
    assert_eq!(lab.depth(), (1, 0));
}

#[cfg(unix)]
#[test]
fn links_are_undone_as_links() {
    let mut lab = Lab::new();
    let file = lab.write("a.txt", "A");
    let link = lab.path("link");
    std::os::unix::fs::symlink("nowhere", &link).unwrap();
    let target = lab.mkdir("target");
    lab.op(OpKind::Copy, &[&link], into(&target));
    lab.op(OpKind::Move, &[&link, &file], into(&lab.path("target")));
    assert_eq!(lab.undo().done, 1, "the copied link holds the name");
}

/// The desktop's own Trash. Ignored by default because it leaves the test folder's items in
/// the user's Trash if it fails half way; run it by hand on each platform.
#[cfg(any(windows, target_os = "linux"))]
#[test]
#[ignore = "uses the real Trash with its own temporary files"]
fn the_real_trash_round_trips() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("cajonera undo ñ.txt");
    let folder = root.path().join("Cajonera undo folder");
    fs::write(&file, "one").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inner.txt"), "inner").unwrap();
    let mut bin = SystemTrash::default();
    let paths = [file.clone(), folder.clone()];
    for path in &paths {
        bin.discard(path).unwrap();
    }
    let first = bin.locate(&paths);
    assert!(first.iter().all(Option::is_some), "{first:?}");
    assert!(!file.exists() && !folder.exists());

    // A second version of the same path, deleted within the same second.
    fs::write(&file, "two").unwrap();
    bin.discard(&file).unwrap();
    let second = bin.locate(std::slice::from_ref(&file))[0].clone().unwrap();
    let first_file = first[0].clone().unwrap();
    assert_ne!(second, first_file);

    bin.restore(&first_file).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "one");
    assert!(!bin.holds(&first_file));
    assert!(bin.restore(&second).is_err(), "never overwrites");
    fs::remove_file(&file).unwrap();
    bin.restore(&second).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "two");
    bin.restore(first[1].as_ref().unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("inner.txt")).unwrap(),
        "inner"
    );
}
