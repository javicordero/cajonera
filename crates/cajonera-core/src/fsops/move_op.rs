//! Move: same-filesystem rename, or copy-verify-remove across devices.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use crate::events::{FsError, StepAction};
use crate::model::EntryKind;

use super::{
    FlowError, Job, PlanPair, TargetAction, is_cross_device, kind_of, map_io, same_device,
    same_path,
};

impl Job<'_> {
    pub(crate) fn move_pairs(&mut self, pairs: &[PlanPair]) {
        if self.options.finish_move {
            self.finish_moves(pairs);
            return;
        }
        #[cfg(windows)]
        {
            #[cfg(test)]
            let allow_fast = !self.force_cross_device;
            #[cfg(not(test))]
            let allow_fast = true;
            if allow_fast && pairs.len() > 16 {
                let (mut files_moved, mut bytes_moved) = (0, 0);
                let cancel = self.cancel.clone();
                if let Some(res) =
                    super::win_fast::move_same_volume_fast(pairs, &cancel, |files, bytes| {
                        self.progress
                            .add_renamed(files - files_moved, bytes - bytes_moved);
                        (files_moved, bytes_moved) = (files, bytes);
                        self.emit(false);
                    })
                {
                    for (from, to, stamp) in res.moved {
                        self.changes.moved_with_stamp(&from, &to, stamp, false);
                    }
                    if res.cancelled {
                        self.stop(super::Stop::Cancelled);
                        return;
                    }
                    for idx in res.fallback_indices {
                        if self.check_cancel().is_err() {
                            return;
                        }
                        let pair = &pairs[idx];
                        let mark = self.progress.accounted();
                        match self.move_one(
                            &pair.source,
                            &pair.target,
                            Some((pair.entries, pair.bytes)),
                        ) {
                            Ok(()) => {}
                            Err(flow) => {
                                if !self.handle(flow) {
                                    return;
                                }
                            }
                        }
                        self.progress.settle(mark, pair.entries, pair.bytes);
                    }
                    return;
                }
            }
        }
        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.move_one(&pair.source, &pair.target, Some((pair.entries, pair.bytes))) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle(flow) {
                        return;
                    }
                }
            }
            self.progress.settle(mark, pair.entries, pair.bytes);
        }
    }

    fn move_one(
        &mut self,
        source: &Path,
        target: &Path,
        planned: Option<(u64, u64)>,
    ) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        let source_meta =
            fs::symlink_metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        if same_path(source, target) {
            return Ok(());
        }
        if fs::symlink_metadata(target).is_ok()
            && same_file::is_same_file(source, target).unwrap_or(false)
        {
            return Ok(()); // already in place (e.g. cut/paste into the same folder)
        }

        let action = self.resolve_target(source, target)?;
        self.begin_decided_step(source, &action);
        match action {
            TargetAction::Skip => {
                let (entries, bytes) = planned.unwrap_or((1, source_meta.len()));
                self.progress.leave_out(entries, bytes);
                Ok(())
            }
            TargetAction::Merge(target) => {
                if source_meta.is_dir()
                    && fs::metadata(&target)
                        .map(|meta| meta.is_dir())
                        .unwrap_or(false)
                {
                    self.move_dir_merge(source, &target)
                } else {
                    Ok(())
                }
            }
            TargetAction::Create(target) => {
                self.move_to(source, &source_meta, &target, false, planned)
            }
            TargetAction::Overwrite(target) => {
                self.move_to(source, &source_meta, &target, true, planned)
            }
        }
    }

    pub(crate) fn move_to(
        &mut self,
        source: &Path,
        source_meta: &fs::Metadata,
        target: &Path,
        overwrite: bool,
        planned: Option<(u64, u64)>,
    ) -> Result<(), FlowError> {
        let kind = kind_of(source_meta);
        let target_parent = target.parent().unwrap_or_else(|| Path::new("."));

        #[cfg(test)]
        let cross_device =
            self.force_cross_device || same_device(source, target_parent) == Some(false);
        #[cfg(not(test))]
        let cross_device = same_device(source, target_parent) == Some(false);

        if cross_device {
            return self.move_cross_device(source, target, kind, overwrite);
        }

        match fs::rename(source, target) {
            Ok(()) => {
                self.changes.moved(source, target, overwrite);
                self.count_moved(source_meta, planned, target);
                Ok(())
            }
            Err(error) if is_cross_device(&error) => {
                self.move_cross_device(source, target, kind, overwrite)
            }
            Err(_) if overwrite && fs::symlink_metadata(target).is_ok() => {
                // The direct rename could not replace the target (a Windows read-only
                // file, a non-empty directory). Swap through a backup so a failure
                // restores the old target instead of deleting it first.
                let prefix = format!(".cajonera-{}-", self.id.0);
                match super::swap_into_place(source, target, &prefix, self.journal.as_deref_mut()) {
                    Ok(backup) => {
                        if let Some(backup) = backup {
                            super::remove_path_best_effort(&backup);
                            self.journal_temp_removed(&backup);
                        }
                        self.changes.moved(source, target, true);
                        self.count_moved(source_meta, planned, target);
                        Ok(())
                    }
                    Err(error) => Err(FlowError::Io(map_io(source, error))),
                }
            }
            Err(error) => Err(FlowError::Io(map_io(source, error))),
        }
    }

    fn count_moved(
        &mut self,
        source_meta: &fs::Metadata,
        planned: Option<(u64, u64)>,
        target: &Path,
    ) {
        let (entries, bytes) = planned.unwrap_or((1, source_meta.len()));
        self.progress.add_renamed(entries, bytes);
        self.set_current(target);
        self.emit(false);
    }

    /// Cross-device move: copy to a staging name beside the target, verify it, install
    /// it (replacing the target only after verification) and then remove the source.
    /// Any failure before the install leaves both the source and the old target intact.
    fn move_cross_device(
        &mut self,
        source: &Path,
        target: &Path,
        kind: EntryKind,
        overwrite: bool,
    ) -> Result<(), FlowError> {
        let parent = target.parent().ok_or_else(|| {
            FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"),
            })
        })?;
        let prefix = format!(".cajonera-{}-", self.id.0);
        let staging = super::reserved_temp_path(parent, &prefix, ".tmp")
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&staging);
        }

        // The staged tree is not at its final name: only the finished move is recorded.
        self.changes.enter();
        // The move is one step: a failure inside the staged tree undoes all of it.
        let pinned = std::mem::replace(&mut self.step_pinned, true);
        self.keep_owner = self.privileged;
        let copied = match kind {
            EntryKind::Dir => self.copy_dir_new(source, &staging),
            // A move always moves the link itself, never what it points at.
            EntryKind::Symlink => self.copy_symlink(source, &staging, false),
            _ => self.copy_file(source, &staging, false),
        };
        self.changes.leave();
        self.keep_owner = false;
        self.step_pinned = pinned;
        let installed = match copied {
            Ok(()) => self.install_staged(source, &staging, target, overwrite, &prefix),
            Err(flow) => Err(flow),
        };
        if installed.is_err() {
            super::remove_path_best_effort(&staging);
        }
        self.journal_temp_removed(&staging);
        installed
    }

    /// Verify a staged copy, move it into place (keeping the old target until the new
    /// one is in place) and only then remove the source.
    fn install_staged(
        &mut self,
        source: &Path,
        staging: &Path,
        target: &Path,
        overwrite: bool,
        prefix: &str,
    ) -> Result<(), FlowError> {
        #[cfg(test)]
        if self.fail_verify {
            return Err(FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::other("injected verification failure"),
            }));
        }
        if let Err(error) = verify_copy(source, staging, self.options.preserve_metadata) {
            return Err(FlowError::Io(error));
        }
        let installed = if overwrite && fs::symlink_metadata(target).is_ok() {
            match super::swap_into_place(staging, target, prefix, self.journal.as_deref_mut()) {
                Ok(backup) => {
                    if let Some(backup) = backup {
                        super::remove_path_best_effort(&backup);
                        self.journal_temp_removed(&backup);
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else {
            fs::rename(staging, target)
        };
        match installed {
            Ok(()) => {
                self.begin_step(source, target, StepAction::RemoveSource);
                self.remove_source_after_copy(source);
                if fs::symlink_metadata(source).is_err() {
                    self.changes.moved(source, target, overwrite);
                } else {
                    self.changes.source_left(source, target, overwrite);
                }
                Ok(())
            }
            Err(error) => Err(FlowError::Io(map_io(target, error))),
        }
    }

    fn remove_source_after_copy(&mut self, source: &Path) {
        // The destination is complete and verified: a failure here is reported but the
        // copy is kept.
        if let Err(flow) = self.remove_path_counting(source, false, 0) {
            match flow {
                FlowError::Io(error) => self.record(error),
                FlowError::Fatal(error) => {
                    self.record(error);
                    self.stop(super::Stop::Failed);
                }
                FlowError::Cancel => self.stop(super::Stop::Cancelled),
            }
        }
    }

    /// Finish moves whose copies are in place but whose sources could not be removed.
    fn finish_moves(&mut self, pairs: &[PlanPair]) {
        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            // One step for the whole source: a new retry has to look at all of it again.
            self.begin_step(&pair.source, &pair.target, StepAction::RemoveSource);
            let pinned = std::mem::replace(&mut self.step_pinned, true);
            self.changes.enter();
            let finished = self.finish_move(&pair.source, &pair.target);
            self.changes.leave();
            self.step_pinned = pinned;
            match fs::symlink_metadata(&pair.source) {
                Err(_) => self.changes.moved(&pair.source, &pair.target, false),
                Ok(meta) if meta.is_dir() => {
                    self.changes.source_left(&pair.source, &pair.target, false);
                }
                // The first attempt already recorded the copy.
                Ok(_) => {}
            }
            if let Err(flow) = finished
                && !self.handle(flow)
            {
                return;
            }
        }
    }

    /// Remove what the target already holds. What changed since it was copied, or was not
    /// there, is moved like anything else, with the usual conflict if the target is taken.
    fn finish_move(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        let meta =
            fs::symlink_metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        if meta.is_dir() && fs::symlink_metadata(target).is_ok_and(|meta| meta.is_dir()) {
            let entries =
                fs::read_dir(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
            for entry in entries {
                let entry = entry.map_err(|error| FlowError::Io(map_io(source, error)))?;
                if let Err(flow) = self.finish_move(&entry.path(), &target.join(entry.file_name()))
                    && !self.handle(flow)
                {
                    return Err(FlowError::Cancel);
                }
            }
            return match fs::remove_dir(source) {
                Ok(()) => {
                    self.progress.files_done += 1;
                    Ok(())
                }
                // Something stayed, and its own error says why.
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
                Err(error) => Err(FlowError::Io(map_io(source, error))),
            };
        }
        if verify_copy(source, target, true).is_ok() {
            return self.remove_path_counting(source, true, 0);
        }
        self.move_one(source, target, None)
    }

    /// Merge-move for directories: each child is moved independently so a failure only
    /// affects that child.
    fn move_dir_merge(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        let entries = fs::read_dir(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        for entry in entries {
            self.check_cancel()?;
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.begin_step(source, target, StepAction::Merge);
                    self.record(map_io(source, error));
                    continue;
                }
            };
            let child_source = entry.path();
            let child_target = target.join(entry.file_name());
            let counts = super::count_tree(&child_source, &self.cancel);
            match self.move_one(
                &child_source,
                &child_target,
                Some((counts.entries, counts.bytes)),
            ) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle(flow) {
                        return Err(FlowError::Cancel);
                    }
                }
            }
        }
        self.begin_step(source, target, StepAction::Merge);
        let permissions = fs::symlink_metadata(source)
            .map(|meta| meta.permissions())
            .ok();
        match fs::remove_dir(source) {
            Ok(()) => {
                self.changes.folder_removed(source, permissions);
                self.progress.files_done += 1;
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(error) => Err(FlowError::Io(map_io(source, error))),
        }
    }
}

/// Verify a copied tree against its source: same names, sizes, symlink targets and,
/// when metadata was preserved, mtimes (2 s tolerance for coarse filesystems).
pub(crate) fn verify_copy(source: &Path, copied: &Path, check_mtime: bool) -> Result<(), FsError> {
    let source_meta = fs::symlink_metadata(source).map_err(|error| map_io(source, error))?;
    let copied_meta = fs::symlink_metadata(copied).map_err(|error| map_io(copied, error))?;

    if source_meta.file_type().is_symlink() {
        let source_target = fs::read_link(source).map_err(|error| map_io(source, error))?;
        let copied_target = fs::read_link(copied).map_err(|error| map_io(copied, error))?;
        if source_target != copied_target {
            return Err(verification_error(copied, "symlink target differs"));
        }
        return Ok(());
    }

    if source_meta.is_dir() {
        if !copied_meta.is_dir() {
            return Err(verification_error(copied, "expected a directory"));
        }
        let entries = fs::read_dir(source).map_err(|error| map_io(source, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| map_io(source, error))?;
            verify_copy(&entry.path(), &copied.join(entry.file_name()), check_mtime)?;
        }
        return Ok(());
    }

    if source_meta.len() != copied_meta.len() {
        return Err(verification_error(copied, "size differs"));
    }
    if check_mtime
        && let (Ok(source_time), Ok(copied_time)) = (source_meta.modified(), copied_meta.modified())
    {
        let difference = source_time
            .duration_since(copied_time)
            .or_else(|_| copied_time.duration_since(source_time))
            .unwrap_or_default();
        if difference > Duration::from_secs(2) {
            return Err(verification_error(copied, "modification time differs"));
        }
    }
    Ok(())
}

fn verification_error(path: &Path, message: &str) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        source: io::Error::other(format!("copy verification failed: {message}")),
    }
}
