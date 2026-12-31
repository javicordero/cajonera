//! Move: same-filesystem rename, or copy-verify-remove across devices.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use crate::events::{FsError, StepAction};
use crate::model::EntryKind;

use super::wait::Seen;
use super::{
    FlowError, Job, PlanPair, TargetAction, Touch, is_cross_device, kind_of, map_io, same_device,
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
                    let rest = res.fallback_indices.iter().map(|&index| &pairs[index]);
                    self.move_each(&rest.collect::<Vec<_>>());
                    return;
                }
            }
        }
        self.move_each(&pairs.iter().collect::<Vec<_>>());
    }

    fn move_each(&mut self, pairs: &[&PlanPair]) {
        for (index, pair) in pairs.iter().enumerate() {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            let planned = Some((pair.entries, pair.bytes));
            if let Err(flow) = self.move_one(&pair.source, &pair.target, planned) {
                let rest = pairs[index + 1..]
                    .iter()
                    .map(|pair| (pair.source.clone(), pair.target.clone()));
                if !self.handle_with_rest(flow, rest) {
                    return;
                }
            }
            self.progress.settle(mark, pair.entries, pair.bytes);
        }
    }

    /// The copies of these sources are in place since an earlier move: remove the sources.
    pub(crate) fn finish_moves(&mut self, pairs: &[PlanPair]) {
        for (index, pair) in pairs.iter().enumerate() {
            if self.check_cancel().is_err() {
                return;
            }
            let (source, target) = (&pair.source, &pair.target);
            self.begin_step(source, target, StepAction::RemoveSource);
            let finished = self.look(source).and_then(|meta| {
                let Some(meta) = meta else {
                    // Already removed right before the earlier wait ended.
                    return Ok(());
                };
                if meta.is_dir() && self.look(target)?.is_some_and(|m| m.is_dir()) {
                    let pinned = std::mem::replace(&mut self.step_pinned, true);
                    self.changes.enter();
                    let res = self.finish_move_dir(source, target);
                    self.changes.leave();
                    self.step_pinned = pinned;
                    if is_gone(source) {
                        self.changes.moved(source, target, false);
                    } else {
                        self.changes.source_left(true, target, false);
                    }
                    return res;
                }
                self.verify_patiently(source, target)?;
                let verified = self.waits();
                self.remove_moved_source(source, target, meta.is_dir(), false, verified)?;
                self.count_moved(&meta, Some((pair.entries, pair.bytes)), target);
                Ok(())
            });
            if let Err(flow) = finished {
                // The rest is in the same state, not a move that never started.
                let device = match &flow {
                    FlowError::Skip(FsError::Disconnected { device, .. }) => Some(device.clone()),
                    _ => None,
                };
                if self.handle(flow) {
                    continue;
                }
                for pair in &pairs[index + 1..] {
                    if let Some(device) = &device {
                        self.begin_step(&pair.source, &pair.target, StepAction::RemoveSource);
                        self.pend(pair.source.clone(), device, self.step.clone());
                    }
                }
                return;
            }
        }
    }

    /// `planned` is the size of the entry, as it counts for the progress.
    fn move_one(
        &mut self,
        source: &Path,
        target: &Path,
        planned: Option<(u64, u64)>,
    ) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        self.guard_target()?;
        let source_meta = self.patiently(Touch::Look, source, || fs::symlink_metadata(source))?;
        if same_path(source, target) {
            return Ok(());
        }
        if self.look(target)?.is_some() && same_file::is_same_file(source, target).unwrap_or(false)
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
        let target_parent = target.parent().unwrap_or_else(|| Path::new("."));

        #[cfg(test)]
        let cross_device =
            self.force_cross_device || same_device(source, target_parent) == Some(false);
        #[cfg(not(test))]
        let cross_device = same_device(source, target_parent) == Some(false);

        if cross_device {
            return self.move_cross_device(source, source_meta, target, overwrite, planned);
        }

        let renamed = self
            .touch(Touch::Publish, target)
            .and_then(|()| fs::rename(source, target));
        match renamed {
            Ok(()) => {
                self.step_done();
                self.changes.moved(source, target, overwrite);
                self.count_moved(source_meta, planned, target);
                Ok(())
            }
            Err(error) if is_cross_device(&error) => {
                self.move_cross_device(source, source_meta, target, overwrite, planned)
            }
            Err(_) if overwrite && fs::symlink_metadata(target).is_ok() => {
                // The direct rename could not replace the target (a Windows read-only
                // file, a non-empty directory). Swap through a backup so a failure
                // restores the old target instead of deleting it first.
                let prefix = format!(".cajonera-{}-", self.id.0);
                let backup = self.swap_patiently(source, target, &prefix)?;
                super::remove_path_best_effort(&backup);
                self.journal_temp_removed(&backup);
                self.changes.moved(source, target, true);
                self.count_moved(source_meta, planned, target);
                Ok(())
            }
            Err(error) => {
                let error = map_io(source, error);
                if !self.wait_out(&error)? {
                    return Err(FlowError::Io(error));
                }
                // The rename may have worked and only its answer got lost.
                if self.look(source)?.is_none() && self.look(target)?.is_some() {
                    self.changes.moved(source, target, overwrite);
                    self.count_moved(source_meta, planned, target);
                    return Ok(());
                }
                self.move_again(source, target, planned)
            }
        }
    }

    /// Start an entry over because something changed while the job waited. A decision given
    /// for the whole job does not cover what is at the target now.
    fn move_again(
        &mut self,
        source: &Path,
        target: &Path,
        planned: Option<(u64, u64)>,
    ) -> Result<(), FlowError> {
        let earlier = self.apply_to_all.take();
        let moved = self.move_one(source, target, planned);
        self.apply_to_all = self.apply_to_all.or(earlier);
        moved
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
        source_meta: &fs::Metadata,
        target: &Path,
        overwrite: bool,
        planned: Option<(u64, u64)>,
    ) -> Result<(), FlowError> {
        let parent = target.parent().ok_or_else(|| {
            FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"),
            })
        })?;
        let replaced = self.look(target)?.as_ref().map(Seen::of);
        let waits = self.waits();
        let counted = (self.progress.files_done, self.progress.bytes_done);
        let prefix = format!(".cajonera-{}-", self.id.0);
        let staging = self.patiently(Touch::CreateDir, parent, || {
            super::reserved_temp_path(parent, &prefix, ".tmp")
        })?;
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&staging);
        }

        // The staged tree is not at its final name: only the finished move is recorded.
        self.changes.enter();
        // The move is one step: a failure inside the staged tree undoes all of it.
        let pinned = std::mem::replace(&mut self.step_pinned, true);
        self.keep_owner = self.privileged;
        let copied = match kind_of(source_meta) {
            EntryKind::Dir => self.copy_dir_new(source, &staging),
            // A move always moves the link itself, never what it points at.
            EntryKind::Symlink => self.copy_symlink(source, &staging, false, source_meta),
            _ => self.copy_file(source, &staging, false),
        };
        self.changes.leave();
        self.keep_owner = false;
        self.step_pinned = pinned;
        let installed = copied.and_then(|()| {
            #[cfg(test)]
            if self.fail_verify {
                return Err(FlowError::Io(FsError::Io {
                    path: target.to_path_buf(),
                    source: io::Error::other("injected verification failure"),
                }));
            }
            self.verify_patiently(source, &staging)?;
            let verified = self.waits();
            // What is at the target is what the user decided about, or it needs another
            // decision.
            if self.waits() != waits && self.look(target)?.as_ref().map(Seen::of) != replaced {
                return Ok(None);
            }
            self.install_staged(&staging, target, overwrite, &prefix)?;
            Ok(Some(verified))
        });
        if !matches!(installed, Ok(Some(_))) {
            super::remove_path_best_effort(&staging);
        }
        self.journal_temp_removed(&staging);
        let Some(verified) = installed? else {
            (self.progress.files_done, self.progress.bytes_done) = counted;
            return self.move_again(source, target, planned);
        };
        self.begin_step(source, target, StepAction::RemoveSource);
        self.remove_moved_source(source, target, source_meta.is_dir(), overwrite, verified)
    }

    /// Move a verified copy into place, keeping the old target until the new one is there.
    fn install_staged(
        &mut self,
        staging: &Path,
        target: &Path,
        overwrite: bool,
        prefix: &str,
    ) -> Result<(), FlowError> {
        if overwrite && self.look(target)?.is_some() {
            let backup = self.swap_patiently(staging, target, prefix)?;
            super::remove_path_best_effort(&backup);
            self.journal_temp_removed(&backup);
            Ok(())
        } else {
            self.rename_patiently(staging, target)
        }
    }

    /// Compare a copy with its source, waiting for the devices of both.
    fn verify_patiently(&mut self, source: &Path, copied: &Path) -> Result<(), FlowError> {
        loop {
            let verified = match self.touch(Touch::Install, copied) {
                Ok(()) => verify_copy(source, copied, self.options.preserve_metadata),
                Err(error) => Err(map_io(copied, error)),
            };
            match verified {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if !self.wait_out(&error)? {
                        return Err(FlowError::Io(error));
                    }
                }
            }
        }
    }

    /// Remove what the target already holds inside a directory whose move left locked files.
    fn finish_move_dir(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        let Some(meta) = self.look(source)? else {
            return Ok(());
        };
        if meta.is_dir() && self.look(target)?.is_some_and(|m| m.is_dir()) {
            let entries = self.patiently(Touch::Look, source, || fs::read_dir(source))?;
            for entry in entries {
                let entry = entry.map_err(|error| FlowError::Io(map_io(source, error)))?;
                if let Err(flow) =
                    self.finish_move_dir(&entry.path(), &target.join(entry.file_name()))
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
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
                Err(error) => Err(FlowError::Io(map_io(source, error))),
            };
        }
        if verify_copy(source, target, self.options.preserve_metadata).is_ok() {
            return self.remove_path_counting(source, true, 0);
        }
        self.move_one(source, target, None)
    }

    /// Remove the source of a move whose copy is in place and verified. A failure here is
    /// reported but the copy is kept. When a device goes away meanwhile, the copy is
    /// compared again before removing anything else.
    fn remove_moved_source(
        &mut self,
        source: &Path,
        target: &Path,
        folder: bool,
        overwrite: bool,
        verified: u64,
    ) -> Result<(), FlowError> {
        let removed = self.remove_verified(source, target, verified);
        if is_gone(source) {
            self.changes.moved(source, target, overwrite);
        } else {
            self.changes.source_left(folder, target, overwrite);
        }
        match removed {
            Err(FlowError::Io(error)) => {
                self.record(error);
                Ok(())
            }
            Err(FlowError::Fatal(error)) => {
                self.record(error);
                self.stop(super::Stop::Failed);
                Ok(())
            }
            Err(FlowError::Cancel) => {
                self.stop(super::Stop::Cancelled);
                Ok(())
            }
            other => other,
        }
    }

    /// `verified` is the count of waits when the copy was compared with its source.
    fn remove_verified(
        &mut self,
        source: &Path,
        target: &Path,
        mut verified: u64,
    ) -> Result<(), FlowError> {
        loop {
            if self.waits() != verified {
                if self.look(source)?.is_none() {
                    return Ok(());
                }
                self.verify_patiently(source, target)?;
                verified = self.waits();
            }
            // The copy has to answer right before its source goes.
            let mut ready = self
                .touch(Touch::RemoveSource, source)
                .map_err(|error| map_io(source, error));
            if ready.is_ok() && self.can_wait() {
                ready = fs::symlink_metadata(target)
                    .and_then(|_| self.flush_target(target))
                    .map_err(|error| map_io(target, error));
            }
            if let Err(error) = ready {
                if !self.wait_out(&error)? {
                    return Err(FlowError::Io(error));
                }
                continue;
            }
            let errors = self.progress.errors;
            match self.remove_path_counting(source, false, 0) {
                Ok(()) if !self.can_wait() || self.progress.errors != errors => return Ok(()),
                // A disk that left answers that a file does not exist, which is also what a
                // deleted one does: ask for its source once it is back.
                Ok(()) => {
                    if self.look(source)?.is_none() || self.waits() == verified {
                        return Ok(());
                    }
                }
                Err(flow) => self.wait_out_flow(flow)?,
            }
        }
    }

    /// Put on the disk what the system still holds of a copy whose source is about to go.
    fn flush_target(&self, target: &Path) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if self.detachable_target() {
            let folder = fs::File::open(target.parent().unwrap_or(target))?;
            rustix::fs::syncfs(&folder)?;
        }
        let _ = target;
        Ok(())
    }

    /// Merge-move for directories: each child is moved independently so a failure only
    /// affects that child.
    fn move_dir_merge(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        let names = self.list(source, target, StepAction::Merge)?;
        for (index, name) in names.iter().enumerate() {
            self.check_cancel()?;
            let (child_source, child_target) = (source.join(name), target.join(name));
            let counts = super::count_tree(&child_source, &self.cancel);
            match self.move_one(
                &child_source,
                &child_target,
                Some((counts.entries, counts.bytes)),
            ) {
                Ok(()) => {}
                Err(FlowError::Skip(error)) => {
                    let rest = names[index + 1..]
                        .iter()
                        .map(|name| (source.join(name), target.join(name)));
                    self.report_pending(error.clone(), rest);
                    return Err(FlowError::Skip(error));
                }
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
        let mut tried = false;
        let removed = self.patiently(Touch::Look, source, || match fs::remove_dir(source) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
            Err(_) if std::mem::replace(&mut tried, true) && is_gone(source) => Ok(true),
            Err(error) => Err(error),
        })?;
        if removed {
            self.changes.folder_removed(source, permissions);
            self.progress.files_done += 1;
        }
        Ok(())
    }
}

/// Whether an entry is really missing, and not only out of reach with its folder.
fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        && path.parent().is_none_or(|dir| fs::metadata(dir).is_ok())
}

/// The modification times of a file and its copy, which a coarse filesystem rounds.
pub(crate) fn same_time(source: &fs::Metadata, copied: &fs::Metadata) -> bool {
    let (Ok(source), Ok(copied)) = (source.modified(), copied.modified()) else {
        return false;
    };
    let difference = source
        .duration_since(copied)
        .or_else(|_| copied.duration_since(source))
        .unwrap_or_default();
    difference <= Duration::from_secs(2)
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
        && source_meta.modified().is_ok()
        && copied_meta.modified().is_ok()
        && !same_time(&source_meta, &copied_meta)
    {
        return Err(verification_error(copied, "modification time differs"));
    }
    Ok(())
}

fn verification_error(path: &Path, message: &str) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        source: io::Error::other(format!("copy verification failed: {message}")),
    }
}
