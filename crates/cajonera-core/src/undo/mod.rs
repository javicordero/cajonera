//! Undo and redo of file operations, for the current session.
//!
//! One operation is one [`UndoStep`], however many entries it touched. The engine records
//! what really happened in a [`ChangeLog`]; the operations worker owns the [`UndoStack`], so
//! every sender of a file operation is covered without doing anything itself.
//!
//! Replaying a step checks each entry first and refuses the ones whose state changed. Nothing
//! is overwritten or deleted permanently: what an undo removes goes to the Trash, and redo
//! brings it back from there.

mod change;
mod replay;
#[cfg(test)]
mod tests;
mod trash_bin;

use std::path::PathBuf;

use crate::events::{FsError, OpKind, OpStatus};
use crate::ids::OpId;

pub use change::ChangeLog;
pub(crate) use change::{
    Change, ChangeItem, Fixed, Stamp, Witness, digest, moved_files, moved_folders, net_paths,
};
pub use replay::{Replayed, replay};
pub use trash_bin::{SystemTrash, TrashBin, TrashToken};

/// How many steps the history keeps (features §4.14).
pub const UNDO_LIMIT: usize = 20;

/// Identifies one entry of the history. Never reused within a session.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct UndoStepId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UndoDirection {
    Undo,
    Redo,
}

/// Why one entry was not undone or redone.
#[derive(Clone, Debug)]
pub enum UndoRefusal {
    /// The entry is no longer where the operation left it.
    Missing,
    /// The entry was modified, or another one took its place.
    Changed,
    /// Its place is taken by another entry.
    Occupied,
    /// The folder it belongs to is gone.
    ParentMissing,
    /// It is no longer in the Trash.
    NotInTrash,
    /// The operation replaced an existing entry whose content is gone.
    Replaced,
    /// A move across disks could not remove all of the source folder.
    SourceLeft,
    /// The operation touched too many entries to remember them all.
    TooLarge,
    Failed(FsError),
}

#[derive(Clone, Debug)]
pub struct UndoProblem {
    pub path: PathBuf,
    pub reason: UndoRefusal,
}

/// Problems reported per replay; [`UndoOutcome::refused`] keeps the exact count.
pub(crate) const MAX_REPORTED_PROBLEMS: usize = 100;

/// One history entry as the UI shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UndoStepView {
    pub id: UndoStepId,
    /// The operation that created the step.
    pub op: OpId,
    pub kind: OpKind,
    pub items: usize,
    /// First entry, as it was before a rename or a move.
    pub path: PathBuf,
    /// Where that entry went, for renames and moves.
    pub target: Option<PathBuf>,
    /// Entries this operation replaced; undo cannot bring them back.
    pub replaced: usize,
}

/// Both lists start with the step that would run next.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UndoHistory {
    pub undo: Vec<UndoStepView>,
    pub redo: Vec<UndoStepView>,
}

/// The result of one undo or redo.
#[derive(Clone, Debug)]
pub struct UndoOutcome {
    pub id: OpId,
    pub direction: UndoDirection,
    /// `None` when the requested step was no longer the next one: nothing was touched.
    pub step: Option<UndoStepView>,
    pub status: OpStatus,
    pub done: usize,
    pub refused: usize,
    pub problems: Vec<UndoProblem>,
}

/// One operation that can be taken back.
#[derive(Clone, Debug)]
pub struct UndoStep {
    pub(crate) items: Vec<ChangeItem>,
    pub(crate) fixed: Vec<Fixed>,
    pub(crate) overwritten: usize,
    pub(crate) too_large: bool,
    view: UndoStepView,
}

impl UndoStep {
    pub fn new(id: UndoStepId, op: OpId, kind: OpKind, log: ChangeLog) -> Self {
        let mut step = Self {
            items: log.items,
            fixed: log.fixed,
            overwritten: log.overwritten,
            too_large: log.too_large,
            view: UndoStepView {
                id,
                op,
                kind,
                items: 0,
                path: PathBuf::new(),
                target: None,
                replaced: 0,
            },
        };
        step.refresh();
        step
    }

    pub fn view(&self) -> &UndoStepView {
        &self.view
    }

    /// Recompute the description after the items changed.
    pub(crate) fn refresh(&mut self) {
        let net = net_paths(&self.items);
        self.view.items = net.len() + self.fixed.len();
        let first = net.into_iter().next().or_else(|| {
            self.fixed
                .first()
                .map(|fixed| match fixed {
                    Fixed::Replaced(path) | Fixed::SourceLeft(path) => path.clone(),
                })
                .or_else(|| self.items.first().map(|item| item.path().to_path_buf()))
                .map(|path| (path, None))
        });
        if self.view.items == 0 {
            self.view.items = self.items.len();
        }
        if let Some((path, target)) = first {
            self.view.path = path;
            self.view.target = target;
        }
        self.view.replaced = self.overwritten
            + self
                .fixed
                .iter()
                .filter(|fixed| matches!(fixed, Fixed::Replaced(_)))
                .count();
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty() && self.fixed.is_empty() && !self.too_large
    }
}

/// The session's undo and redo steps. Owned by the operations worker.
#[derive(Default)]
pub struct UndoStack {
    /// Oldest first; the next step to undo is the last one.
    undo: Vec<UndoStep>,
    redo: Vec<UndoStep>,
    last_id: u64,
}

impl UndoStack {
    fn next_id(&mut self) -> UndoStepId {
        self.last_id += 1;
        UndoStepId(self.last_id)
    }

    /// Remember a finished operation. `touched` says it changed something even when nothing
    /// of it can be undone (a permanent delete), which still ends the redo list. Returns
    /// whether the history changed.
    pub fn record(&mut self, op: OpId, kind: OpKind, log: ChangeLog, touched: bool) -> bool {
        if log.is_empty() {
            let clears = touched && !self.redo.is_empty();
            if clears {
                self.redo.clear();
            }
            return clears;
        }
        self.redo.clear();
        let id = self.next_id();
        self.undo.push(UndoStep::new(id, op, kind, log));
        trim(&mut self.undo);
        true
    }

    /// Take the next step of `direction`, only if it is still `expected`: the caller acts on
    /// what it showed the user, never on something newer.
    pub fn take(&mut self, direction: UndoDirection, expected: UndoStepId) -> Option<UndoStep> {
        let list = self.list(direction);
        if list.last().is_some_and(|step| step.view.id == expected) {
            list.pop()
        } else {
            None
        }
    }

    /// Put back what a replay did and did not do.
    pub fn settle(&mut self, direction: UndoDirection, replayed: Replayed) {
        let (mut done, left) = (replayed.done, replayed.left);
        if left.is_some()
            && let Some(done) = &mut done
        {
            // The step was split in two, and ids are unique.
            done.view.id = self.next_id();
        }
        let opposite = match direction {
            UndoDirection::Undo => UndoDirection::Redo,
            UndoDirection::Redo => UndoDirection::Undo,
        };
        for (direction, step) in [(direction, left), (opposite, done)] {
            if let Some(step) = step.filter(|step| !step.is_empty()) {
                let list = self.list(direction);
                list.push(step);
                trim(list);
            }
        }
    }

    /// Drop one step, so a step that can no longer be undone does not block older ones. No
    /// file is touched.
    pub fn forget(&mut self, id: UndoStepId) -> bool {
        let before = self.undo.len() + self.redo.len();
        self.undo.retain(|step| step.view.id != id);
        self.redo.retain(|step| step.view.id != id);
        before != self.undo.len() + self.redo.len()
    }

    pub fn view(&self) -> UndoHistory {
        let list = |steps: &[UndoStep]| steps.iter().rev().map(|step| step.view.clone()).collect();
        UndoHistory {
            undo: list(&self.undo),
            redo: list(&self.redo),
        }
    }

    fn list(&mut self, direction: UndoDirection) -> &mut Vec<UndoStep> {
        match direction {
            UndoDirection::Undo => &mut self.undo,
            UndoDirection::Redo => &mut self.redo,
        }
    }
}

fn trim(list: &mut Vec<UndoStep>) {
    let extra = list.len().saturating_sub(UNDO_LIMIT);
    list.drain(..extra);
}
