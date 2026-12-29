//! Rename with conflict handling, case-only renames through a temporary name, and
//! all-or-nothing batches.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::events::StepAction;

use super::{FlowError, Job, PlanPair, TargetAction, map_io, same_path};

impl Job<'_> {
    pub(crate) fn rename_pairs(&mut self, pairs: &[PlanPair]) {
        match pairs {
            [] => {}
            [pair] => {
                if let Err(flow) = self.rename_one(&pair.source, &pair.target) {
                    self.handle(flow);
                }
            }
            many => {
                if let Err(flow) = self.rename_batch(many) {
                    self.handle(flow);
                }
            }
        }
    }

    /// Rename every pair or none, and record what was done as one undo step.
    fn rename_batch(&mut self, pairs: &[PlanPair]) -> Result<(), FlowError> {
        let moves: Vec<(PathBuf, PathBuf)> = pairs
            .iter()
            .filter(|pair| pair.source != pair.target)
            .map(|pair| (pair.source.clone(), pair.target.clone()))
            .collect();
        let leaving = vacated(&moves);
        let mut bytes = 0;
        for (source, target) in &moves {
            bytes += fs::symlink_metadata(source)
                .map_err(|error| FlowError::Fatal(map_io(source, error)))?
                .len();
            if fs::symlink_metadata(target).is_ok() && !leaving.contains(&folded(target)) {
                return Err(FlowError::Fatal(occupied(target)));
            }
        }
        self.move_all(&moves)
            .map_err(|failure| match failure.flow {
                // Nothing was renamed, so the batch as a whole failed.
                FlowError::Io(error) => FlowError::Fatal(error),
                flow => flow,
            })?;
        self.progress.bytes_done += bytes;
        Ok(())
    }

    /// Give every entry its new name, or leave all of them as they were.
    ///
    /// Entries whose name is also a target of the batch (swaps, chains, a change of case)
    /// first step aside to a journaled temporary name. On the first error, or when the job is
    /// cancelled, the renames already made are taken back in reverse order. An existing entry
    /// is never replaced. The steps really made go to `self.changes`, temporary names
    /// included, so that they read as a plain sequence of renames.
    pub(crate) fn move_all(&mut self, moves: &[(PathBuf, PathBuf)]) -> Result<(), BatchFailure> {
        let sources = vacated(moves);
        let targets: HashSet<PathBuf> = moves.iter().map(|(_, to)| folded(to)).collect();
        // `(move, from, to)` in the order they ran.
        let mut steps: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
        let mut staged: Vec<Option<PathBuf>> = vec![None; moves.len()];

        let mut failed = None;
        for (index, (from, to)) in moves.iter().enumerate() {
            if !targets.contains(&folded(from)) && !sources.contains(&folded(to)) {
                continue;
            }
            match self.step_aside(from, to) {
                Ok(temp) => {
                    steps.push((index, from.clone(), temp.clone()));
                    staged[index] = Some(temp);
                }
                Err(flow) => {
                    failed = Some((index, flow));
                    break;
                }
            }
        }
        if failed.is_none() {
            for (index, (from, to)) in moves.iter().enumerate() {
                let current = staged[index].as_ref().unwrap_or(from);
                self.set_current(to);
                let renamed = self.check_cancel().and_then(|()| {
                    rename_to_free(current, to).map_err(|error| FlowError::Io(map_io(to, error)))
                });
                match renamed {
                    Ok(()) => {
                        steps.push((index, current.clone(), to.clone()));
                        self.progress.files_done += 1;
                        self.emit(false);
                    }
                    Err(flow) => {
                        failed = Some((index, flow));
                        break;
                    }
                }
            }
        }

        if failed.is_some() {
            // In reverse every name is free again when its turn comes. What cannot go back
            // stays where it is and is recorded, so undo can still reach it.
            steps.reverse();
            steps.retain(|(_, from, to)| match rename_to_free(to, from) {
                Ok(()) => false,
                Err(error) => {
                    self.record(map_io(to, error));
                    true
                }
            });
            steps.reverse();
            self.progress.files_done = 0;
        }
        let mut last: HashMap<usize, PathBuf> = HashMap::new();
        for (index, _, to) in &steps {
            last.insert(*index, to.clone());
        }
        if failed.is_some() {
            self.progress.files_done = last.len() as u64;
        }
        for (index, from, to) in &steps {
            self.changes.stepped(from, to, &last[index]);
        }
        self.emit(true);
        match failed {
            Some((index, flow)) => Err(BatchFailure { index, flow }),
            None => Ok(()),
        }
    }

    /// Move `from` to a temporary name beside it, on its way to `to`.
    fn step_aside(&mut self, from: &Path, to: &Path) -> Result<PathBuf, FlowError> {
        self.check_cancel()?;
        self.set_current(from);
        let parent = from.parent().unwrap_or_else(|| Path::new("."));
        let temp = super::reserved_temp_path(parent, ".cajonera-rename-", ".tmp")
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.rename_temp(from, &temp, to);
        }
        fs::rename(from, &temp).map_err(|error| FlowError::Io(map_io(from, error)))?;
        Ok(temp)
    }

    fn rename_one(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        let source_meta =
            fs::symlink_metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        if same_path(source, target) {
            return Ok(());
        }
        self.set_current(source);

        let mut target = target.to_path_buf();
        let mut replace = false;
        if fs::symlink_metadata(&target).is_ok() {
            let same_file = same_file::is_same_file(source, &target).unwrap_or(false);
            if same_file && case_only(source, &target) {
                return self.case_only_rename(source, &target);
            }
            let action = self.resolve_target(source, &target)?;
            self.begin_decided_step(source, &action);
            match action {
                TargetAction::Skip | TargetAction::Merge(_) => return Ok(()),
                TargetAction::Create(new_target) => target = new_target,
                TargetAction::Overwrite(_) => {
                    if is_non_empty_dir(&target) {
                        // "Replace" is never offered for a non-empty directory.
                        return Ok(());
                    }
                    replace = true;
                }
            }
        }

        let renamed = match fs::rename(source, &target) {
            Ok(()) => Ok(()),
            Err(_) if replace => {
                // The target could not be replaced directly (a Windows read-only file,
                // a directory target): swap through a backup so a failure restores it
                // instead of deleting it first.
                let prefix = format!(".cajonera-{}-", self.id.0);
                match super::swap_into_place(source, &target, &prefix, self.journal.as_deref_mut())
                {
                    Ok(backup) => {
                        if let Some(backup) = backup {
                            super::remove_path_best_effort(&backup);
                            self.journal_temp_removed(&backup);
                        }
                        Ok(())
                    }
                    Err(error) => Err(FlowError::Io(map_io(&target, error))),
                }
            }
            Err(error) => Err(FlowError::Io(map_io(source, error))),
        };
        renamed?;
        self.changes.moved(source, &target, replace);
        self.progress.files_done += 1;
        self.progress.bytes_done += source_meta.len();
        self.set_current(&target);
        self.emit(true);
        Ok(())
    }

    /// `foo.txt` -> `FOO.txt` on a case-insensitive filesystem: go through a temp name.
    pub(crate) fn case_only_rename(
        &mut self,
        source: &Path,
        target: &Path,
    ) -> Result<(), FlowError> {
        let parent = source.parent().unwrap_or_else(|| Path::new("."));
        let temp_name = super::reserved_temp_path(parent, ".cajonera-rename-", ".tmp")
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        // If the process dies between the two renames the entry lives under the temp
        // name; the journal lets the next launch point the user at it. It is never
        // auto-deleted because it may be the only copy.
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.rename_temp(source, &temp_name, target);
        }

        fs::rename(source, &temp_name).map_err(|error| FlowError::Io(map_io(source, error)))?;
        match fs::rename(&temp_name, target) {
            Ok(()) => {
                self.changes.moved(source, target, false);
                self.progress.files_done += 1;
                self.set_current(target);
                self.emit(true);
                Ok(())
            }
            Err(error) => {
                let _ = fs::rename(&temp_name, source);
                Err(FlowError::Io(map_io(target, error)))
            }
        }
    }
}

/// Why a batch did not happen.
pub(crate) struct BatchFailure {
    /// The move that failed.
    pub index: usize,
    pub flow: FlowError,
}

/// The names a batch leaves, to compare with [`folded`] targets.
pub(crate) fn vacated(moves: &[(PathBuf, PathBuf)]) -> HashSet<PathBuf> {
    moves.iter().map(|(from, _)| folded(from)).collect()
}

/// One spelling per entry, ignoring case: any platform can mount a volume that does. Two
/// names that only look equal cost a needless temporary name, never a wrong result, because
/// every rename checks that its target is free.
pub(crate) fn folded(path: &Path) -> PathBuf {
    match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => path.with_file_name(name.to_lowercase()),
        None => path.to_path_buf(),
    }
}

/// Rename without replacing: `fs::rename` overwrites silently on every platform.
fn rename_to_free(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

fn occupied(path: &Path) -> crate::events::FsError {
    map_io(path, io::ErrorKind::AlreadyExists.into())
}

fn case_only(a: &Path, b: &Path) -> bool {
    match (a.file_name(), b.file_name()) {
        (Some(a_name), Some(b_name)) => {
            a_name != b_name
                && a_name.to_string_lossy().to_lowercase()
                    == b_name.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

fn is_non_empty_dir(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}
