//! Copy and duplicate: recursive, conflict-aware, cancellable, atomic per file.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::events::{FsError, StepAction};
use crate::model::EntryKind;

use super::wait::Seen;
use super::{
    FlowError, Job, NameStyle, PlanPair, Stop, TargetAction, Touch, kind_of, map_io, unique_name,
};

/// Copy chunk size mandated by the architecture.
pub(crate) const CHUNK: usize = 64 * 1024;

impl Job<'_> {
    pub(crate) fn copy_pairs(&mut self, pairs: &[PlanPair]) {
        for (index, pair) in pairs.iter().enumerate() {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.copy_one(&pair.source, &pair.target, false) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle_with_rest(flow, untouched(&pairs[index + 1..])) {
                        return;
                    }
                }
            }
            self.progress.settle(mark, pair.entries, pair.bytes);
        }
    }

    pub(crate) fn duplicate_pairs(&mut self, pairs: &[PlanPair]) {
        for (index, pair) in pairs.iter().enumerate() {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.copy_one(&pair.source, &pair.target, true) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle_with_rest(flow, untouched(&pairs[index + 1..])) {
                        return;
                    }
                }
            }
            self.progress.settle(mark, pair.entries, pair.bytes);
        }
    }

    /// Copy one top-level entry. `auto_name` skips the conflict dialog and picks a
    /// `name (copy)` variant (Duplicate).
    fn copy_one(&mut self, source: &Path, target: &Path, auto_name: bool) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        let source_meta = self.patiently(Touch::Look, source, || fs::symlink_metadata(source))?;
        let source_kind = kind_of(&source_meta);

        // Pasting a copy into the same directory (same inode) auto-suffixes instead of
        // showing a conflict dialog; Duplicate always auto-names.
        let target_exists = self.look(target)?.is_some();
        let same_inode = target_exists && same_file::is_same_file(source, target).unwrap_or(false);
        let action = if target_exists && (auto_name || same_inode) {
            let parent = target.parent().unwrap_or_else(|| Path::new("."));
            let name = target.file_name().unwrap_or_default();
            TargetAction::Create(unique_name(
                parent,
                name,
                NameStyle::Copy,
                source_kind == EntryKind::Dir,
            ))
        } else {
            self.resolve_target(source, target)?
        };
        self.begin_decided_step(source, &action);

        match action {
            TargetAction::Skip => {
                // The size of a skipped folder is settled with the item that holds it.
                if source_kind != EntryKind::Dir {
                    self.progress.leave_out(1, source_meta.len());
                }
                Ok(())
            }
            TargetAction::Merge(target) => self.copy_merge(source, &target),
            TargetAction::Create(target) => {
                self.copy_into(source, &source_meta, source_kind, &target, false)
            }
            TargetAction::Overwrite(target) => {
                self.copy_into(source, &source_meta, source_kind, &target, true)
            }
        }
    }

    fn copy_into(
        &mut self,
        source: &Path,
        source_meta: &fs::Metadata,
        source_kind: EntryKind,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), FlowError> {
        match source_kind {
            EntryKind::Dir => {
                if overwrite && fs::symlink_metadata(target).is_ok() {
                    self.copy_dir_replacing(source, target)
                } else {
                    self.copy_dir_new(source, target)
                }
            }
            EntryKind::Symlink if !self.options.follow_symlinks => {
                self.copy_symlink(source, target, overwrite, source_meta)
            }
            EntryKind::Symlink => {
                // Follow the link: copy what it points at.
                match self.patiently(Touch::Look, source, || fs::metadata(source)) {
                    Ok(meta) if meta.is_dir() => {
                        if overwrite && fs::symlink_metadata(target).is_ok() {
                            self.copy_dir_replacing(source, target)
                        } else {
                            self.copy_dir_new(source, target)
                        }
                    }
                    Ok(meta) => self.copy_file_with_meta(source, target, overwrite, &meta),
                    Err(flow) => Err(flow),
                }
            }
            EntryKind::File => self.copy_file_with_meta(source, target, overwrite, source_meta),
            EntryKind::Other => Err(FlowError::Io(special_file_error(source))),
        }
    }

    /// Copy a directory that does not exist yet at the destination.
    pub(crate) fn copy_dir_new(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        self.guard_target()?;
        #[cfg(any(windows, target_os = "linux"))]
        {
            #[cfg(target_os = "linux")]
            let allowed = !self.keep_owner;
            #[cfg(windows)]
            let allowed = true;
            if allowed && !self.options.verify_after_copy && !self.options.follow_symlinks {
                let mut created = false;
                let copied = self.copy_dir_in_parallel(source, target, &mut created);
                let copied = match copied {
                    // The walk gave up after making some of the folders.
                    Ok(false) if created || self.look(target)?.is_some() => {
                        if !created {
                            self.changes.folder_created(target);
                            created = true;
                        }
                        self.fill_dir(source, target, true).map(|()| true)
                    }
                    copied => copied,
                };
                if created {
                    self.changes.folder_filled(target);
                }
                if copied? {
                    return Ok(());
                }
            }
        }
        self.create_dir(target)?;
        self.changes.folder_created(target);
        let filled = self.fill_dir(source, target, false);
        self.changes.folder_filled(target);
        filled
    }

    /// Create a folder that was free. When its device went away in between, an empty one
    /// is the folder this same call made.
    fn create_dir(&mut self, target: &Path) -> Result<(), FlowError> {
        let mut tried = false;
        self.patiently(Touch::CreateDir, target, || {
            let created = fs::create_dir(target);
            let repeated = std::mem::replace(&mut tried, true);
            match created {
                Err(error)
                    if repeated
                        && error.kind() == io::ErrorKind::AlreadyExists
                        && fs::read_dir(target).is_ok_and(|mut dir| dir.next().is_none()) =>
                {
                    Ok(())
                }
                created => created,
            }
        })
    }

    /// Copy a new folder with the parallel copier of the platform, going on where it was
    /// each time its device comes back. `Ok(false)` leaves the folder to the sequential
    /// copier: it holds something only that one handles.
    #[cfg(any(windows, target_os = "linux"))]
    fn copy_dir_in_parallel(
        &mut self,
        source: &Path,
        target: &Path,
        created: &mut bool,
    ) -> Result<bool, FlowError> {
        #[cfg(target_os = "linux")]
        use super::unix_fast as fast;
        #[cfg(windows)]
        use super::win_fast as fast;

        let (base_files, base_bytes) = (self.progress.files_done, self.progress.bytes_done);
        let cancel = self.cancel.clone();
        let publish = self.publish();
        let interval = self.progress.interval();
        let mut pass = 0u32;
        loop {
            let options = fast::DirCopy {
                preserve_metadata: self.options.preserve_metadata,
                publish,
                temp_prefix: &format!(".cajonera-{}-{pass}-", self.id.0),
                resume: pass > 0,
                cancel: &cancel,
                interval,
            };
            let result = fast::copy_dir_new_fast(source, target, &options, |files, bytes| {
                self.progress.files_done = base_files + files;
                self.progress.bytes_done = base_bytes + bytes;
                self.set_current(target);
                self.emit(false);
            });
            let Some(res) = result else {
                return Ok(false);
            };
            if !std::mem::replace(created, true) {
                self.changes.folder_created(target);
            }
            self.progress.files_done = base_files + res.files_done;
            self.progress.bytes_done = base_bytes + res.bytes_done;
            self.set_current(target);
            self.emit(false);
            for temp in res.leftovers {
                if let Some(journal) = self.journal.as_deref_mut() {
                    journal.temp_file(&temp);
                }
                self.left_behind(temp);
            }
            let cancelled = self.cancel.is_cancelled();
            if let Some((path, error)) = res.interrupted
                && !cancelled
            {
                // Its other errors are left for the next pass, which tries those files too.
                self.begin_step(source, target, StepAction::Fill);
                let error = map_io(&path, error);
                if !self.wait_out(&error)? {
                    // It answers and still fails: go on one entry at a time.
                    (self.progress.files_done, self.progress.bytes_done) = (base_files, base_bytes);
                    return Ok(false);
                }
                pass += 1;
                continue;
            }
            for (path, error) in res.errors {
                self.record(map_io(&path, error));
            }
            if cancelled {
                self.stop(Stop::Cancelled);
                return Err(FlowError::Cancel);
            }
            self.fill_entries(source, target, res.differing, true)?;
            return Ok(true);
        }
    }

    /// How finished files take their name at the destination of this job.
    #[cfg(any(windows, target_os = "linux"))]
    fn publish(&self) -> super::Publish {
        match &self.wait.target {
            Some(place) if place.system => super::Publish::Direct,
            Some(place) if place.detachable => super::Publish::Durable,
            Some(_) => super::Publish::Rename,
            None => super::Publish::Direct,
        }
    }

    /// A folder this job is filling has an entry that is not the copy of its source: one of
    /// the two changed while the job waited. In a staging folder it can only be the source.
    fn copy_differing(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        let meta = self.patiently(Touch::Look, source, || fs::symlink_metadata(source))?;
        let action = if self.in_staging() && !meta.is_dir() {
            TargetAction::Overwrite(target.to_path_buf())
        } else {
            self.decide_again(source, target)?
        };
        match action {
            TargetAction::Skip => Ok(()),
            TargetAction::Merge(target) => self.copy_merge(source, &target),
            TargetAction::Create(target) => {
                self.copy_into(source, &meta, kind_of(&meta), &target, false)
            }
            TargetAction::Overwrite(target) => {
                self.copy_into(source, &meta, kind_of(&meta), &target, true)
            }
        }
    }

    /// The names inside a folder, waiting for its device as often as it goes away. An entry
    /// that cannot be read is recorded and left out.
    pub(super) fn list(
        &mut self,
        source: &Path,
        target: &Path,
        action: StepAction,
    ) -> Result<Vec<OsString>, FlowError> {
        'again: loop {
            let (names, errors) = self.patiently(Touch::Look, source, || {
                let (mut names, mut errors) = (Vec::new(), Vec::new());
                for entry in fs::read_dir(source)? {
                    match entry {
                        Ok(entry) => names.push(entry.file_name()),
                        Err(error) => errors.push(error),
                    }
                }
                Ok((names, errors))
            })?;
            let mut failed = Vec::with_capacity(errors.len());
            for error in errors {
                let error = map_io(source, error);
                if self.wait_out(&error)? {
                    continue 'again;
                }
                failed.push(error);
            }
            for error in failed {
                self.begin_step(source, target, action);
                self.record(error);
            }
            return Ok(names);
        }
    }

    /// Copy the children of `source` into the directory just created for them. With
    /// `resume`, part of them may already be there from an interrupted copy.
    fn fill_dir(&mut self, source: &Path, target: &Path, resume: bool) -> Result<(), FlowError> {
        self.progress.files_done += 1;
        self.set_current(target);
        self.emit(false);
        // The folder exists from here on: repeating this step has to fill it.
        self.begin_step(source, target, StepAction::Fill);

        let names = self.list(source, target, StepAction::Fill)?;

        // Track only the current traversal path (insert/remove) so a loop is broken
        // without skipping a directory legitimately copied twice.
        let visited_id = file_id::get_file_id(source).ok();
        if let Some(id) = visited_id
            && !self.visited.insert(id)
        {
            return Ok(()); // already on this path: a loop, stop here
        }

        let children = names
            .iter()
            .map(|name| (source.join(name), target.join(name)));
        let filled = self.fill_entries(source, target, children, resume);
        if let Some(id) = visited_id {
            self.visited.remove(&id);
        }
        filled?;
        self.apply_dir_metadata(source, target);
        Ok(())
    }

    /// Copy entries from anywhere below `source`, whose folder `target` this job made.
    fn fill_entries(
        &mut self,
        source: &Path,
        target: &Path,
        entries: impl IntoIterator<Item = (PathBuf, PathBuf)>,
        resume: bool,
    ) -> Result<(), FlowError> {
        for (child_source, child_target) in entries {
            self.check_cancel()?;
            let copied = match resume {
                true => self.copy_missing(&child_source, &child_target),
                false => self.copy_one(&child_source, &child_target, false),
            };
            match copied {
                Ok(()) => {}
                Err(flow @ FlowError::Skip(_)) => {
                    // This job made the folder, so filling it covers all that is pending.
                    self.begin_step(source, target, StepAction::Fill);
                    return Err(flow);
                }
                Err(flow) => {
                    if !self.handle(flow) {
                        return Err(FlowError::Cancel);
                    }
                }
            }
        }
        Ok(())
    }

    /// Copy one entry of a folder whose copy was interrupted, unless it is already there.
    fn copy_missing(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        let Some(found) = self.look(target)? else {
            return self.copy_one(source, target, false);
        };
        self.begin_step(source, target, StepAction::Create);
        let follow = self.options.follow_symlinks;
        let meta = self.patiently(Touch::Look, source, || match follow {
            true => fs::metadata(source),
            false => fs::symlink_metadata(source),
        })?;
        if meta.is_dir() && found.is_dir() {
            return self.fill_dir(source, target, true);
        }
        if self.is_copied(source, &meta, target, &found)? {
            self.progress.files_done += 1;
            self.progress.bytes_done += meta.len();
            self.emit(false);
            return Ok(());
        }
        self.copy_differing(source, target)
    }

    /// Merge the contents of `source` into the existing directory `target`.
    fn copy_merge(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        let meta = self.patiently(Touch::Look, source, || fs::symlink_metadata(source))?;
        if !meta.is_dir() {
            return Ok(());
        }
        let names = self.list(source, target, StepAction::Merge)?;
        let visited_id = file_id::get_file_id(source).ok();
        if let Some(id) = visited_id
            && !self.visited.insert(id)
        {
            return Ok(());
        }
        let merged = self.merge_children(source, target, &names);
        if let Some(id) = visited_id {
            self.visited.remove(&id);
        }
        merged
    }

    fn merge_children(
        &mut self,
        source: &Path,
        target: &Path,
        names: &[OsString],
    ) -> Result<(), FlowError> {
        for (index, name) in names.iter().enumerate() {
            self.check_cancel()?;
            match self.copy_one(&source.join(name), &target.join(name), false) {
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
        Ok(())
    }

    /// Copy one regular file through a temporary file in the destination directory.
    pub(crate) fn copy_file(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), FlowError> {
        let meta = self.patiently(Touch::Look, source, || fs::metadata(source))?;
        self.copy_file_with_meta(source, target, overwrite, &meta)
    }

    fn copy_file_with_meta(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
        meta: &fs::Metadata,
    ) -> Result<(), FlowError> {
        let mark = self.progress.accounted();
        self.progress.begin_file();
        let copied = self.copy_leaf(source, target, overwrite, meta, Self::copy_file_once);
        if copied.is_err() {
            self.progress.settle(mark, 1, meta.len());
        }
        copied
    }

    fn copy_file_once(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
        meta: &fs::Metadata,
    ) -> Result<(), FlowError> {
        if !meta.is_file() {
            return Err(FlowError::Io(special_file_error(source)));
        }
        let parent = target.parent().ok_or_else(|| {
            FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"),
            })
        })?;
        self.set_current(source);

        self.touch(Touch::Open, target)
            .map_err(|error| FlowError::Io(map_io(target, error)))?;
        #[cfg(any(windows, target_os = "linux"))]
        {
            #[cfg(target_os = "linux")]
            let allowed = !self.keep_owner;
            #[cfg(windows)]
            let allowed = true;
            if allowed
                && !overwrite
                && !self.options.verify_after_copy
                && meta.len() >= 8 * 1024 * 1024
                && self.copy_big_file(source, target, parent, meta.len())?
            {
                return Ok(());
            }
        }

        let temp = tempfile::Builder::new()
            .prefix(&format!(".cajonera-{}-", self.id.0))
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        let temp_path_recorded = temp.path().to_path_buf();
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&temp_path_recorded);
        }

        let mut reader = match File::open(source) {
            Ok(reader) => reader,
            Err(error) => {
                self.drop_temp(temp);
                return Err(FlowError::Io(map_io(source, error)));
            }
        };
        // Reuse the job buffer: a job with 100k small files should not allocate 64 KiB
        // per file. It is put back even when the stream fails.
        let mut buffer = std::mem::take(&mut self.buffer);
        if buffer.len() < CHUNK {
            buffer.resize(CHUNK, 0);
        }
        let mut source_hasher = self.options.verify_after_copy.then(Sha256::new);
        let streamed = {
            let mut writer = temp.as_file();
            self.copy_stream(
                &mut reader,
                &mut writer,
                source,
                target,
                &mut buffer,
                source_hasher.as_mut(),
            )
        };
        if let Err(flow) = streamed {
            self.buffer = buffer;
            self.drop_temp(temp);
            return Err(flow);
        }
        if let Err(error) = temp.as_file().sync_all() {
            self.buffer = buffer;
            self.drop_temp(temp);
            return Err(fatal_io(target, error));
        }

        if let Some(hasher) = source_hasher {
            let expected = hasher.finalize();
            self.progress.begin_verify();
            let verified = self.verify_written_hash(temp.path(), target, &expected, &mut buffer);
            self.progress.end_verify();
            if let Err(flow) = verified {
                self.buffer = buffer;
                self.drop_temp(temp);
                return Err(flow);
            }
        }
        self.buffer = buffer;

        let trusted = self.keep_owner(temp.path(), meta);
        if self.options.preserve_metadata {
            let _ = fs::set_permissions(temp.path(), copied_permissions(meta, trusted));
            if let Ok(modified) = meta.modified() {
                let _ = std::fs::set_times(
                    temp.path(),
                    std::fs::FileTimes::new().set_modified(modified),
                );
            }
            #[cfg(unix)]
            copy_xattrs(source, temp.path(), trusted);
        }

        if let Err(error) = self.touch(Touch::Publish, target) {
            self.drop_temp(temp);
            return Err(fatal_io(target, error));
        }
        let temp_path = temp.into_temp_path();
        let renamed = if overwrite {
            super::atomic_replace_file(&temp_path, target)
        } else {
            fs::rename(&temp_path, target)
        };
        match renamed {
            Ok(()) => {
                let _ = temp_path.keep();
                self.journal_temp_removed(&temp_path_recorded);
                super::fsync_parent(parent);
                self.record_copied(target, overwrite);
                self.progress.files_done += 1;
                self.emit(false);
                Ok(())
            }
            Err(error) => {
                drop(temp_path);
                self.journal_temp_removed(&temp_path_recorded);
                Err(fatal_io(target, error))
            }
        }
    }

    /// Copy a big file with the copier of the platform, under a temporary name until it is
    /// complete. `Ok(false)` leaves it to the portable copier.
    #[cfg(any(windows, target_os = "linux"))]
    fn copy_big_file(
        &mut self,
        source: &Path,
        target: &Path,
        parent: &Path,
        size: u64,
    ) -> Result<bool, FlowError> {
        let prefix = format!(".cajonera-{}-", self.id.0);
        let Ok(temp) = super::reserved_temp_path(parent, &prefix, ".tmp") else {
            return Ok(false);
        };
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&temp);
        }
        let durable = self.detachable_target();
        let base_bytes = self.progress.bytes_done;
        #[cfg(target_os = "linux")]
        let copied = {
            let preserve = self.options.preserve_metadata;
            let cancel = self.cancel.clone();
            super::unix_fast::copy_file_fast(source, &temp, size, preserve, &cancel, |copied| {
                self.progress.bytes_done = base_bytes.saturating_add(copied);
                self.emit(false);
            })
        };
        #[cfg(target_os = "linux")]
        let copied = copied
            .and_then(|copied| self.touch(Touch::Publish, target).map(|()| copied))
            .and_then(|copied| {
                if durable {
                    File::open(&temp)?.sync_all()?;
                }
                fs::rename(&temp, target)?;
                Ok(copied)
            });
        #[cfg(windows)]
        let copied = {
            use cajonera_winshare::fast_fs;
            let how = match durable {
                true => fast_fs::Publish::Durable,
                false => fast_fs::Publish::Rename,
            };
            let network = super::win_fast::is_unc_path(target);
            let cancel_flag = self.cancel.flag();
            let copied_bytes = std::sync::atomic::AtomicU64::new(0);
            super::ticks::with_ticks(
                self.progress.interval(),
                || fast_fs::copy_file2(source, &temp, size, network, &cancel_flag, &copied_bytes),
                || {
                    let copied = copied_bytes.load(std::sync::atomic::Ordering::Relaxed);
                    self.progress.bytes_done = base_bytes.saturating_add(copied);
                    self.emit(false);
                },
            )
            .and_then(|()| self.touch(Touch::Publish, target))
            .and_then(|()| fast_fs::publish_file(&temp, target, how))
            .map(|()| size)
        };
        if copied.is_err() {
            self.progress.bytes_done = base_bytes;
            super::remove_path_best_effort(&temp);
        }
        self.journal_temp_removed(&temp);
        match copied {
            Ok(copied) => {
                self.record_copied(target, false);
                self.progress.files_done += 1;
                self.progress.bytes_done = base_bytes.saturating_add(copied);
                self.emit(false);
                Ok(true)
            }
            Err(_) if self.cancel.is_cancelled() => {
                self.stop(Stop::Cancelled);
                Err(FlowError::Cancel)
            }
            Err(error) if super::wait::device_gone(&error) => Err(fatal_io(source, error)),
            // Any other error: the portable copier tries, and says what is wrong.
            Err(_) => Ok(false),
        }
    }

    /// Delete a temporary file, or leave it for later when its device went away.
    fn drop_temp(&mut self, temp: tempfile::NamedTempFile) {
        let path = temp.path().to_path_buf();
        if self.touch(Touch::Discard, &path).is_ok() {
            drop(temp);
        } else {
            let _ = temp.keep();
        }
        self.journal_temp_removed(&path);
    }

    /// Stream one file into `writer` in cancel-checked chunks, reporting progress.
    fn copy_stream(
        &mut self,
        reader: &mut File,
        writer: &mut dyn Write,
        source: &Path,
        target: &Path,
        buffer: &mut [u8],
        mut hasher: Option<&mut Sha256>,
    ) -> Result<(), FlowError> {
        loop {
            if self.cancel.is_cancelled() {
                self.stop(Stop::Cancelled);
                return Err(FlowError::Cancel);
            }
            let read = reader
                .read(buffer)
                .map_err(|error| FlowError::Io(map_io(source, error)))?;
            if read == 0 {
                return Ok(());
            }
            if let Some(hasher) = hasher.as_deref_mut() {
                hasher.update(&buffer[..read]);
            }
            self.touch(Touch::Block, target)
                .and_then(|()| writer.write_all(&buffer[..read]))
                .map_err(|error| fatal_io(target, error))?;
            self.progress.bytes_done += read as u64;
            self.emit(false);
        }
    }

    /// Re-read the flushed destination file from disk and compare its SHA-256 digest
    /// against `expected`.
    fn verify_written_hash(
        &mut self,
        written_path: &Path,
        target: &Path,
        expected: &[u8],
        buffer: &mut [u8],
    ) -> Result<(), FlowError> {
        #[cfg(test)]
        if self.fail_hash_verify {
            return Err(FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::other("post-copy hash verification failed: digest mismatch"),
            }));
        }

        let mut reader =
            File::open(written_path).map_err(|error| FlowError::Io(map_io(target, error)))?;
        let mut hasher = Sha256::new();
        loop {
            if self.cancel.is_cancelled() {
                self.stop(Stop::Cancelled);
                return Err(FlowError::Cancel);
            }
            let read = reader
                .read(buffer)
                .map_err(|error| FlowError::Io(map_io(target, error)))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            self.progress.add_verified(read as u64);
            self.emit(false);
        }
        let actual = hasher.finalize();
        if actual.as_slice() != expected {
            return Err(FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::other("post-copy hash verification failed: digest mismatch"),
            }));
        }
        Ok(())
    }

    /// Copy a symlink as a symlink (never traversed by default).
    pub(crate) fn copy_symlink(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
        meta: &fs::Metadata,
    ) -> Result<(), FlowError> {
        self.copy_leaf(source, target, overwrite, meta, Self::copy_symlink_once)
    }

    fn copy_symlink_once(
        &mut self,
        source: &Path,
        target: &Path,
        overwrite: bool,
        _meta: &fs::Metadata,
    ) -> Result<(), FlowError> {
        let link_target =
            fs::read_link(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        let parent = target.parent().ok_or_else(|| {
            FlowError::Io(FsError::Io {
                path: target.to_path_buf(),
                source: io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"),
            })
        })?;
        self.set_current(source);

        let reservation = tempfile::Builder::new()
            .prefix(&format!(".cajonera-{}-", self.id.0))
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        let temp_path = reservation.into_temp_path();
        fs::remove_file(&temp_path).map_err(|error| FlowError::Io(map_io(&temp_path, error)))?;
        let temp_recorded = temp_path.to_path_buf();
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&temp_recorded);
        }
        // From here on a drop removes the temporary link, never the target.
        create_symlink(&link_target, &temp_path, source)?;
        if self.keep_owner
            && let Ok(meta) = fs::symlink_metadata(source)
        {
            self.keep_owner(&temp_path, &meta);
        }

        let renamed = if overwrite {
            super::atomic_replace_file(&temp_path, target)
        } else {
            fs::rename(&temp_path, target)
        };
        match renamed {
            Ok(()) => {
                let _ = temp_path.keep();
                self.journal_temp_removed(&temp_recorded);
                self.record_copied(target, overwrite);
                self.progress.files_done += 1;
                self.emit(false);
                Ok(())
            }
            Err(error) => {
                drop(temp_path);
                self.journal_temp_removed(&temp_recorded);
                Err(FlowError::Io(map_io(target, error)))
            }
        }
    }

    /// Replace an existing directory with a copy of `source` without touching the
    /// destination until the new tree is complete. The copy is staged beside the target
    /// and swapped in, keeping the old tree until the swap succeeds, so a cancel or a
    /// failure mid-copy never loses the destination.
    fn copy_dir_replacing(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        let prefix = format!(".cajonera-{}-", self.id.0);
        let replaced = self.look(target)?.as_ref().map(Seen::of);
        let waits = self.waits();
        let staging = self.patiently(Touch::CreateDir, parent, || {
            super::reserved_temp_path(parent, &prefix, ".tmp")
        })?;
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_file(&staging);
        }
        self.changes.enter();
        self.staged = Some((staging.clone(), target.to_path_buf()));
        let staged = self.copy_dir_new(source, &staging);
        self.staged = None;
        self.changes.leave();
        self.begin_step(source, target, StepAction::Replace);
        if let Err(flow) = staged {
            super::remove_path_best_effort(&staging);
            self.journal_temp_removed(&staging);
            return Err(flow);
        }
        // What the user accepted to replace may have changed while the job waited.
        if self.waits() != waits && self.look(target)?.as_ref().map(Seen::of) != replaced {
            super::remove_path_best_effort(&staging);
            self.journal_temp_removed(&staging);
            return self.copy_differing(source, target);
        }
        match self.swap_patiently(&staging, target, &prefix) {
            Ok(backup) => {
                super::remove_path_best_effort(&backup);
                self.journal_temp_removed(&backup);
                self.journal_temp_removed(&staging);
                self.changes.replaced_by_copy(target);
                Ok(())
            }
            Err(flow) => {
                super::remove_path_best_effort(&staging);
                self.journal_temp_removed(&staging);
                Err(flow)
            }
        }
    }

    pub(super) fn record_copied(&mut self, target: &Path, overwrote: bool) {
        if overwrote {
            self.changes.replaced_by_copy(target);
        } else {
            self.changes.created(target);
        }
    }

    /// Whether the copy may keep the special mode bits and security attributes of its
    /// source: always as the user, and as root only once it has the same owner.
    fn keep_owner(&self, path: &Path, meta: &fs::Metadata) -> bool {
        #[cfg(unix)]
        if self.privileged {
            use std::os::unix::fs::MetadataExt;
            return self.keep_owner
                && std::os::unix::fs::lchown(path, Some(meta.uid()), Some(meta.gid())).is_ok();
        }
        let _ = (path, meta);
        true
    }

    fn apply_dir_metadata(&mut self, source: &Path, target: &Path) {
        let Ok(meta) = fs::metadata(source) else {
            return;
        };
        let trusted = self.keep_owner(target, &meta);
        if self.options.preserve_metadata {
            copy_dir_metadata(source, target, &meta, trusted);
        }
    }
}

/// Mode, mtime and attributes of a folder, for the copy that just received its contents.
pub(super) fn copy_dir_metadata(source: &Path, target: &Path, meta: &fs::Metadata, trusted: bool) {
    let _ = fs::set_permissions(target, copied_permissions(meta, trusted));
    if let Ok(modified) = meta.modified() {
        let _ = std::fs::set_times(target, std::fs::FileTimes::new().set_modified(modified));
    }
    #[cfg(unix)]
    copy_xattrs(source, target, trusted);
    #[cfg(not(unix))]
    let _ = source;
}

/// An IO failure while writing the destination: disk full, a vanished destination or a
/// disconnected device aborts the job; everything else is a per-file error.
fn fatal_io(path: &Path, error: io::Error) -> FlowError {
    let device_gone = super::wait::device_gone(&error);
    let mapped = map_io(path, error);
    match mapped {
        FsError::NoSpace | FsError::NotFound { .. } => FlowError::Fatal(mapped),
        other if device_gone => FlowError::Fatal(other),
        other => FlowError::Io(other),
    }
}

/// The entries of a list that a job had not started, as `(source, target)`.
pub(super) fn untouched(pairs: &[PlanPair]) -> impl Iterator<Item = (PathBuf, PathBuf)> + '_ {
    pairs
        .iter()
        .map(|pair| (pair.source.clone(), pair.target.clone()))
}

fn special_file_error(path: &Path) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidInput, "special file skipped"),
    }
}

fn create_symlink(target: &Path, link: &Path, original: &Path) -> Result<(), FlowError> {
    #[cfg(unix)]
    {
        let _ = original;
        std::os::unix::fs::symlink(target, link).map_err(|error| FlowError::Io(map_io(link, error)))
    }
    #[cfg(windows)]
    {
        let is_dir = fs::metadata(original)
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        let result = if is_dir {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        result.map_err(|error| FlowError::Io(map_io(link, error)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link, original);
        Ok(())
    }
}

/// The mode a copy takes. A file copied by root now belongs to root: keeping `setuid` or
/// `setgid` would turn any user's file into a privileged program.
fn copied_permissions(meta: &fs::Metadata, trusted: bool) -> fs::Permissions {
    let permissions = meta.permissions();
    #[cfg(unix)]
    if !trusted {
        use std::os::unix::fs::PermissionsExt;
        return fs::Permissions::from_mode(permissions.mode() & 0o1777);
    }
    let _ = trusted;
    permissions
}

#[cfg(unix)]
fn copy_xattrs(source: &Path, target: &Path, trusted: bool) {
    let Ok(names) = xattr::list(source) else {
        return;
    };
    for name in names {
        if !trusted {
            let name = name.to_string_lossy();
            if name.starts_with("security.") || name.starts_with("trusted.") {
                continue;
            }
        }
        if let Ok(Some(value)) = xattr::get(source, &name) {
            let _ = xattr::set(target, &name, &value);
        }
    }
}
