//! Taking one step back, or doing it again.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::events::{Destination, FsError, FsOpRequest, OpKind, OpOptions, OpPhase, OpStatus};
use crate::fsops::rename::{folded, vacated};
use crate::fsops::{FlowError, Job, JournalRecord, OpContext, Stop, map_io};

use super::{
    Change, ChangeItem, Fixed, MAX_REPORTED_PROBLEMS, Stamp, SystemTrash, UndoDirection,
    UndoOutcome, UndoProblem, UndoRefusal, UndoStep, Witness, digest, net_paths,
};

/// What a replay did, split so each half goes to the right list.
pub struct Replayed {
    /// The part that ran, ready to be replayed in the other direction.
    pub done: Option<UndoStep>,
    /// The part that was refused or not reached; its entries were not touched.
    pub left: Option<UndoStep>,
    pub outcome: UndoOutcome,
}

/// Undo or redo one step. Entries whose state changed are refused one by one; the others are
/// still replayed. Never asks, never overwrites, never deletes permanently.
pub fn replay(step: UndoStep, direction: UndoDirection, ctx: &mut OpContext<'_>) -> Replayed {
    let mut system = SystemTrash::default();
    let mut bin = ctx.bin.take();
    let mut job = Job::new(
        ctx,
        OpOptions::default(),
        match &mut bin {
            Some(bin) => &mut **bin,
            None => &mut system,
        },
    );
    let replayed = job.replay_step(step, direction);
    drop(job);
    ctx.bin = bin;
    replayed
}

type Refused = Result<(), Stopped>;

/// Why an entry was not replayed.
enum Stopped {
    Refused(UndoRefusal),
    Flow(FlowError),
}

impl From<UndoRefusal> for Stopped {
    fn from(reason: UndoRefusal) -> Self {
        Self::Refused(reason)
    }
}

impl From<FlowError> for Stopped {
    fn from(flow: FlowError) -> Self {
        Self::Flow(flow)
    }
}

impl From<FsError> for Stopped {
    fn from(error: FsError) -> Self {
        Self::Refused(UndoRefusal::Failed(error))
    }
}

struct Problems {
    listed: Vec<UndoProblem>,
    count: usize,
}

impl Problems {
    fn add(&mut self, path: &Path, reason: UndoRefusal) {
        self.count += 1;
        if self.listed.len() < MAX_REPORTED_PROBLEMS {
            self.listed.push(UndoProblem {
                path: path.to_path_buf(),
                reason,
            });
        }
    }
}

impl Job<'_> {
    fn replay_step(&mut self, mut step: UndoStep, direction: UndoDirection) -> Replayed {
        if step.view().kind == OpKind::Rename && step.items.len() > 1 {
            return self.replay_batch(step, direction);
        }

        let journaled = self.start_replay(&step, direction);
        let total = step.items.len();
        let mut done = vec![false; total];
        let mut discarded: Vec<(usize, PathBuf)> = Vec::new();
        let mut problems = Problems {
            listed: Vec::new(),
            count: 0,
        };

        // Undo runs backwards: a later change may build on an earlier one.
        let order: Box<dyn Iterator<Item = usize>> = match direction {
            UndoDirection::Undo => Box::new((0..total).rev()),
            UndoDirection::Redo => Box::new(0..total),
        };
        for index in order {
            if self.check_cancel().is_err() {
                break;
            }
            let item = &mut step.items[index];
            let path = item.path().to_path_buf();
            self.set_current(&path);
            match self.replay_item(item, direction) {
                Ok(()) => {
                    done[index] = true;
                    if matches!(item.witness, Witness::Bin(None)) {
                        discarded.push((index, path));
                    }
                    self.progress.files_done += 1;
                    self.emit(false);
                }
                Err(Stopped::Refused(reason)) => {
                    self.progress.errors += 1;
                    problems.add(problem_path(item, direction, &reason), reason);
                }
                Err(Stopped::Flow(FlowError::Io(error))) => {
                    self.progress.errors += 1;
                    let reason = UndoRefusal::Failed(error);
                    problems.add(problem_path(item, direction, &reason), reason);
                }
                Err(Stopped::Flow(FlowError::Fatal(error))) => {
                    self.progress.errors += 1;
                    let reason = UndoRefusal::Failed(error);
                    problems.add(problem_path(item, direction, &reason), reason);
                    self.stop(Stop::Failed);
                    break;
                }
                // An undo does not wait for devices, so there is nothing to finish early.
                Err(Stopped::Flow(FlowError::Cancel | FlowError::Skip(_))) => break,
            }
        }

        // One listing for the whole step, after the entries are in the Trash.
        let paths: Vec<PathBuf> = discarded.iter().map(|(_, path)| path.clone()).collect();
        for ((index, _), token) in discarded.iter().zip(self.bin.locate(&paths)) {
            step.items[*index].witness = Witness::Bin(token);
        }

        // Folders alone are not an undo: if nothing went back, take the empty ones away again.
        let real = |done: &[bool], items: &[ChangeItem]| {
            items
                .iter()
                .zip(done)
                .any(|(item, done)| *done && !item.is_folder_removal())
        };
        if direction == UndoDirection::Undo
            && !real(&done, &step.items)
            && !step.items.iter().all(ChangeItem::is_folder_removal)
        {
            for (item, done) in step.items.iter().zip(&mut done) {
                if *done && fs::remove_dir(item.path()).is_ok() {
                    *done = false;
                }
            }
        }

        let ran: Vec<ChangeItem> = step
            .items
            .iter()
            .zip(&done)
            .filter(|(_, done)| **done)
            .map(|(item, _)| item.clone())
            .collect();
        let done_count = net_paths(&ran).len().max(usize::from(!ran.is_empty()));
        if step.too_large {
            problems.add(&step.view().path, UndoRefusal::TooLarge);
        }
        if direction == UndoDirection::Undo {
            for fixed in &step.fixed {
                match fixed {
                    Fixed::Replaced(path) => problems.add(path, UndoRefusal::Replaced),
                    Fixed::SourceLeft(path) => problems.add(path, UndoRefusal::SourceLeft),
                }
            }
        }

        let status = match self.stopped {
            Some(Stop::Cancelled) => OpStatus::Cancelled,
            Some(Stop::Failed | Stop::Skipped) => OpStatus::Failed,
            None if done_count == 0 && problems.count > 0 => OpStatus::Failed,
            None => OpStatus::Completed,
        };
        let outcome = UndoOutcome {
            id: self.id,
            direction,
            step: Some(step.view().clone()),
            status,
            done: done_count,
            refused: problems.count,
            problems: problems.listed,
        };
        self.finish_replay(&outcome, journaled);
        let (done, left) = split(step, &done);
        Replayed {
            done,
            left,
            outcome,
        }
    }

    /// Take back or redo a batch rename: all of it, or nothing. Every entry is checked before
    /// the first one moves, because undoing half of a swap would mix up the names.
    fn replay_batch(&mut self, mut step: UndoStep, direction: UndoDirection) -> Replayed {
        let journaled = self.start_replay(&step, direction);
        let moves: Vec<(PathBuf, PathBuf)> = net_paths(&step.items)
            .into_iter()
            .filter_map(|(from, to)| Some((from, to?)))
            .map(|(from, to)| match direction {
                UndoDirection::Undo => (to, from),
                UndoDirection::Redo => (from, to),
            })
            .collect();
        // Every rename of an entry holds the same witness, whatever name it had then.
        let witnesses: HashMap<&Path, &Witness> = step
            .items
            .iter()
            .filter_map(|item| match (&item.change, direction) {
                (Change::Moved { to, .. }, UndoDirection::Undo) => Some((to, &item.witness)),
                (Change::Moved { from, .. }, UndoDirection::Redo) => Some((from, &item.witness)),
                _ => None,
            })
            .map(|(path, witness)| (path.as_path(), witness))
            .collect();
        let mut problems = Problems {
            listed: Vec::new(),
            count: 0,
        };
        let leaving = vacated(&moves);
        for (current, target) in &moves {
            let witness = witnesses.get(current.as_path());
            if let Err(reason) = require_unchanged(current, witness.unwrap_or(&&Witness::Nothing)) {
                problems.add(current, reason);
            } else if let Err(reason) = require_parent(target) {
                problems.add(target, reason);
            } else if fs::symlink_metadata(target).is_ok() && !leaving.contains(&folded(target)) {
                problems.add(target, UndoRefusal::Occupied);
            }
        }

        let mut all = problems.count == 0;
        if all && let Err(failure) = self.move_all(&moves) {
            all = false;
            match failure.flow {
                FlowError::Io(error) | FlowError::Fatal(error) => {
                    problems.add(&moves[failure.index].0, UndoRefusal::Failed(error));
                }
                FlowError::Cancel | FlowError::Skip(_) => {}
            }
            // What could not go back to its place is reported with the reason.
            for error in std::mem::take(&mut self.errors) {
                problems.add(&error.path, UndoRefusal::Failed(error.error));
            }
        }
        self.progress.errors = problems.count as u32;
        if all {
            let now: HashMap<PathBuf, Option<Stamp>> = moves
                .iter()
                .map(|(_, target)| (target.clone(), Stamp::of(target)))
                .collect();
            for (item, target) in last_names(&step.items, direction) {
                step.items[item].witness = Witness::Item(now.get(&target).cloned().flatten());
            }
        }

        let status = match self.stopped {
            Some(Stop::Cancelled) => OpStatus::Cancelled,
            _ if all => OpStatus::Completed,
            _ => OpStatus::Failed,
        };
        let outcome = UndoOutcome {
            id: self.id,
            direction,
            step: Some(step.view().clone()),
            status,
            done: if all { moves.len() } else { 0 },
            refused: problems.count,
            problems: problems.listed,
        };
        self.finish_replay(&outcome, journaled);
        let (done, left) = if all {
            (Some(step), None)
        } else {
            (None, Some(step))
        };
        Replayed {
            done,
            left,
            outcome,
        }
    }

    /// Returns whether a journal record was started.
    fn start_replay(&mut self, step: &UndoStep, direction: UndoDirection) -> bool {
        self.progress.files_total = Some(step.items.len() as u64);
        self.progress.phase = OpPhase::Running;
        self.emit(true);
        let Some(journal) = self.journal.as_deref_mut() else {
            return false;
        };
        // Only a move across disks leaves temporary files, so describe the step as one for
        // crash recovery, with the paths in the direction it runs.
        let mut sources = Vec::new();
        let mut destination = PathBuf::new();
        for item in &step.items {
            let (source, target) = match (&item.change, direction) {
                (Change::Moved { from, to }, UndoDirection::Undo) => (to, from),
                (Change::Moved { from, to }, UndoDirection::Redo) => (from, to),
                _ => continue,
            };
            if sources.is_empty() {
                destination = target.parent().unwrap_or(target).to_path_buf();
            }
            sources.push(source.clone());
        }
        if sources.is_empty() {
            return false;
        }
        let request = FsOpRequest {
            sources,
            destination: Destination::IntoDir(destination),
            kind: OpKind::Move,
            options: self.options,
        };
        let total = Some(step.items.len() as u64);
        journal.record(&JournalRecord::start(
            self.id,
            &OpKind::Move,
            &request,
            total,
            None,
        ));
        true
    }

    fn finish_replay(&mut self, outcome: &UndoOutcome, journaled: bool) {
        self.progress.phase = OpPhase::Done;
        self.emit(true);
        if journaled && let Some(journal) = self.journal.as_deref_mut() {
            journal.record(&JournalRecord::End {
                status: format!("{:?}", outcome.status),
                files_done: outcome.done as u64,
                bytes_done: self.progress.bytes_done,
                errors: outcome.refused as u32,
                elapsed_ms: 0,
            });
        }
    }

    /// Replay one item and update how to recognise it next time.
    fn replay_item(&mut self, item: &mut ChangeItem, direction: UndoDirection) -> Refused {
        match (&item.change, direction) {
            (Change::Moved { from, to }, UndoDirection::Undo) => {
                self.relocate(to, from, &item.witness)?;
                item.witness = Witness::Item(Stamp::of(from));
            }
            (Change::Moved { from, to }, UndoDirection::Redo) => {
                self.relocate(from, to, &item.witness)?;
                item.witness = Witness::Item(Stamp::of(to));
            }
            (Change::Created { path }, UndoDirection::Undo)
            | (Change::Trashed { path }, UndoDirection::Redo) => {
                self.discard(path, &item.witness)?;
                item.witness = Witness::Bin(None);
            }
            (Change::Created { path }, UndoDirection::Redo) => {
                self.bring_back(path, &item.witness)?;
                item.witness = Witness::Unmodified(digest(path));
            }
            (Change::Trashed { path }, UndoDirection::Undo) => {
                self.bring_back(path, &item.witness)?;
                item.witness = Witness::Item(Stamp::of(path));
            }
            (Change::FolderRemoved { path, permissions }, UndoDirection::Undo) => {
                match fs::symlink_metadata(path) {
                    Ok(meta) if meta.is_dir() => {}
                    Ok(_) => return Err(UndoRefusal::Occupied.into()),
                    Err(_) => {
                        require_parent(path)?;
                        fs::create_dir(path).map_err(|error| map_io(path, error))?;
                        if let Some(permissions) = permissions {
                            let _ = fs::set_permissions(path, permissions.clone());
                        }
                    }
                }
            }
            (Change::FolderRemoved { path, .. }, UndoDirection::Redo) => {
                // Only when empty: `remove_dir` refuses anything else, and what is inside is
                // not ours to remove.
                let _ = fs::remove_dir(path);
            }
        }
        Ok(())
    }

    fn relocate(&mut self, current: &Path, target: &Path, witness: &Witness) -> Refused {
        require_unchanged(current, witness)?;
        let renames_case = case_only(current, target);
        if is_taken(target, renames_case) {
            return Err(UndoRefusal::Occupied.into());
        }
        require_parent(target)?;
        if renames_case && fs::symlink_metadata(target).is_ok() {
            return Ok(self.case_only_rename(current, target)?);
        }
        let meta = fs::symlink_metadata(current).map_err(|error| map_io(current, error))?;
        self.move_to(current, &meta, target, false, Some((0, 0)))?;
        if !renames_case && fs::symlink_metadata(current).is_ok() {
            // A move across disks completed the copy but could not remove the original.
            let error = self.errors.pop().map(|error| error.error);
            let error = error.unwrap_or_else(|| {
                map_io(
                    current,
                    io::Error::other("the original could not be removed"),
                )
            });
            return Err(error.into());
        }
        Ok(())
    }

    fn discard(&mut self, path: &Path, witness: &Witness) -> Refused {
        require_unchanged(path, witness)?;
        self.bin.discard(path)?;
        if fs::symlink_metadata(path).is_ok() {
            let error = io::Error::other("the item could not be moved to the Trash");
            return Err(map_io(path, error).into());
        }
        Ok(())
    }

    fn bring_back(&mut self, path: &Path, witness: &Witness) -> Refused {
        let Witness::Bin(Some(token)) = witness else {
            return Err(UndoRefusal::NotInTrash.into());
        };
        if is_taken(path, false) {
            return Err(UndoRefusal::Occupied.into());
        }
        require_parent(path)?;
        if !self.bin.holds(token) {
            return Err(UndoRefusal::NotInTrash.into());
        }
        self.bin.restore(token)?;
        if fs::symlink_metadata(path).is_err() {
            let error = io::Error::other("the item could not be restored from the Trash");
            return Err(map_io(path, error).into());
        }
        Ok(())
    }
}

/// The path a refusal is about: for a move, the name it would take when that is the obstacle,
/// and otherwise the name the item has now.
fn problem_path<'a>(
    item: &'a ChangeItem,
    direction: UndoDirection,
    reason: &UndoRefusal,
) -> &'a Path {
    let Change::Moved { from, to } = &item.change else {
        return item.path();
    };
    let (current, target) = match direction {
        UndoDirection::Undo => (to, from),
        UndoDirection::Redo => (from, to),
    };
    match reason {
        UndoRefusal::Occupied | UndoRefusal::ParentMissing => target,
        _ => current,
    }
}

fn require_unchanged(path: &Path, witness: &Witness) -> Result<(), UndoRefusal> {
    let Some(now) = Stamp::of(path) else {
        return Err(UndoRefusal::Missing);
    };
    let unchanged = match witness {
        Witness::Item(Some(then)) => then.same_item(&now),
        Witness::Unmodified(Some(then)) => digest(path) == Some(*then),
        _ => false,
    };
    if unchanged {
        Ok(())
    } else {
        Err(UndoRefusal::Changed)
    }
}

fn require_parent(path: &Path) -> Result<(), UndoRefusal> {
    let there = path
        .parent()
        .is_some_and(|parent| fs::metadata(parent).is_ok_and(|meta| meta.is_dir()));
    if there {
        Ok(())
    } else {
        Err(UndoRefusal::ParentMissing)
    }
}

/// Whether another entry holds `target`. With `renames_case` the entry being renamed answers
/// to `target` too on a case-insensitive filesystem, so only an exact name counts.
fn is_taken(target: &Path, renames_case: bool) -> bool {
    if fs::symlink_metadata(target).is_err() {
        return false;
    }
    if !renames_case {
        return true;
    }
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return true;
    };
    match fs::read_dir(parent) {
        Ok(entries) => entries.flatten().any(|entry| entry.file_name() == name),
        Err(_) => true,
    }
}

/// For every rename of a batch, the name its entry has once the batch ran in `direction`.
fn last_names(items: &[ChangeItem], direction: UndoDirection) -> Vec<(usize, PathBuf)> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    if direction == UndoDirection::Redo {
        order.reverse();
    }
    // Walk against the direction it ran in: the last rename of an entry comes first.
    let mut names: HashMap<&Path, PathBuf> = HashMap::new();
    let mut last = Vec::with_capacity(items.len());
    for index in order {
        let Change::Moved { from, to } = &items[index].change else {
            continue;
        };
        let (current, target) = match direction {
            UndoDirection::Undo => (to, from),
            UndoDirection::Redo => (from, to),
        };
        let name = names
            .remove(target.as_path())
            .unwrap_or_else(|| target.clone());
        names.insert(current, name.clone());
        last.push((index, name));
    }
    last
}

fn case_only(a: &Path, b: &Path) -> bool {
    let (Some(a_name), Some(b_name)) = (a.file_name(), b.file_name()) else {
        return false;
    };
    a.parent() == b.parent()
        && a_name != b_name
        && a_name.to_string_lossy().to_lowercase() == b_name.to_string_lossy().to_lowercase()
}

/// Split a step into the items that ran and the ones that did not. What cannot be taken back
/// stays with the part that ran, or with the whole step when nothing did.
fn split(step: UndoStep, done: &[bool]) -> (Option<UndoStep>, Option<UndoStep>) {
    if done.iter().all(|done| *done) && !done.is_empty() {
        return (Some(step), None);
    }
    if !done.contains(&true) {
        return (None, Some(step));
    }
    let mut ran = step.clone();
    let mut left = step;
    let mut keep = done.iter();
    ran.items.retain(|_| *keep.next().unwrap_or(&false));
    let mut keep = done.iter();
    left.items.retain(|_| !*keep.next().unwrap_or(&false));
    left.fixed.clear();
    left.overwritten = 0;
    ran.refresh();
    left.refresh();
    (Some(ran), Some(left))
}
