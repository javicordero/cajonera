//! Copy and duplicate: recursive, conflict-aware, cancellable, atomic per file.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::events::{FsError, StepAction};
use crate::model::EntryKind;

use super::{
    FlowError, Job, NameStyle, PlanPair, Stop, TargetAction, kind_of, map_io, unique_name,
};

/// Copy chunk size mandated by the architecture.
pub(crate) const CHUNK: usize = 64 * 1024;

impl Job<'_> {
    pub(crate) fn copy_pairs(&mut self, pairs: &[PlanPair]) {
        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.copy_one(&pair.source, &pair.target, false) {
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

    pub(crate) fn duplicate_pairs(&mut self, pairs: &[PlanPair]) {
        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.copy_one(&pair.source, &pair.target, true) {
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

    /// Copy one top-level entry. `auto_name` skips the conflict dialog and picks a
    /// `name (copy)` variant (Duplicate).
    fn copy_one(&mut self, source: &Path, target: &Path, auto_name: bool) -> Result<(), FlowError> {
        self.begin_step(source, target, StepAction::Create);
        let source_meta =
            fs::symlink_metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        let source_kind = kind_of(&source_meta);

        // Pasting a copy into the same directory (same inode) auto-suffixes instead of
        // showing a conflict dialog; Duplicate always auto-names.
        let target_exists = fs::symlink_metadata(target).is_ok();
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
                self.copy_symlink(source, target, overwrite)
            }
            EntryKind::Symlink => {
                // Follow the link: copy what it points at.
                match fs::metadata(source) {
                    Ok(meta) if meta.is_dir() => {
                        if overwrite && fs::symlink_metadata(target).is_ok() {
                            self.copy_dir_replacing(source, target)
                        } else {
                            self.copy_dir_new(source, target)
                        }
                    }
                    Ok(meta) => self.copy_file_with_meta(source, target, overwrite, &meta),
                    Err(error) => Err(FlowError::Io(map_io(source, error))),
                }
            }
            EntryKind::File => self.copy_file_with_meta(source, target, overwrite, source_meta),
            EntryKind::Other => Err(FlowError::Io(special_file_error(source))),
        }
    }

    /// Copy a directory that does not exist yet at the destination.
    pub(crate) fn copy_dir_new(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        #[cfg(target_os = "linux")]
        if !self.options.verify_after_copy && !self.options.follow_symlinks && !self.keep_owner {
            let base_files = self.progress.files_done;
            let base_bytes = self.progress.bytes_done;
            let preserve = self.options.preserve_metadata;
            let cancel = self.cancel.clone();
            let interval = self.progress.interval();
            let result = super::unix_fast::copy_dir_new_fast(
                source,
                target,
                preserve,
                &cancel,
                interval,
                |files, bytes| {
                    self.progress.files_done = base_files + files;
                    self.progress.bytes_done = base_bytes + bytes;
                    self.set_current(target);
                    self.emit(false);
                },
            );
            if let Some(res) = result {
                self.changes.folder_created(target);
                self.changes.folder_filled(target);
                self.progress.files_done = base_files + res.files_done;
                self.progress.bytes_done = base_bytes + res.bytes_done;
                self.set_current(target);
                self.emit(false);
                for (path, err) in res.errors {
                    self.record(map_io(&path, err));
                }
                if res.cancelled {
                    self.stop(Stop::Cancelled);
                    return Err(FlowError::Cancel);
                }
                return Ok(());
            }
            self.progress.files_done = base_files;
            self.progress.bytes_done = base_bytes;
        }
        #[cfg(windows)]
        if !self.options.verify_after_copy && !self.options.follow_symlinks {
            let base_files = self.progress.files_done;
            let base_bytes = self.progress.bytes_done;
            let preserve = self.options.preserve_metadata;
            let cancel = self.cancel.clone();
            let interval = self.progress.interval();
            let result = super::win_fast::copy_dir_new_fast(
                source,
                target,
                preserve,
                &cancel,
                interval,
                |files, bytes| {
                    self.progress.files_done = base_files + files;
                    self.progress.bytes_done = base_bytes + bytes;
                    self.set_current(target);
                    self.emit(false);
                },
            );
            if let Some(res) = result {
                self.changes.folder_created(target);
                self.changes.folder_filled(target);
                self.progress.files_done = base_files + res.files_done;
                self.progress.bytes_done = base_bytes + res.bytes_done;
                self.set_current(target);
                self.emit(false);
                for (path, err) in res.errors {
                    self.record(map_io(&path, err));
                }
                if res.cancelled {
                    self.stop(Stop::Cancelled);
                    return Err(FlowError::Cancel);
                }
                return Ok(());
            }
            self.progress.files_done = base_files;
            self.progress.bytes_done = base_bytes;
        }
        fs::create_dir(target).map_err(|error| FlowError::Io(map_io(target, error)))?;
        self.changes.folder_created(target);
        let filled = self.fill_dir(source, target);
        self.changes.folder_filled(target);
        filled
    }

    /// Copy the children of `source` into the directory just created for them.
    fn fill_dir(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.progress.files_done += 1;
        self.set_current(target);
        self.emit(false);
        // The folder exists from here on: repeating this step has to fill it.
        self.begin_step(source, target, StepAction::Fill);

        let entries = fs::read_dir(source).map_err(|error| FlowError::Io(map_io(source, error)))?;

        // Track only the current traversal path (insert/remove) so a loop is broken
        // without skipping a directory legitimately copied twice.
        let visited_id = file_id::get_file_id(source).ok();
        if let Some(id) = visited_id
            && !self.visited.insert(id)
        {
            return Ok(()); // already on this path: a loop, stop here
        }

        for entry in entries {
            self.check_cancel()?;
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.begin_step(source, target, StepAction::Fill);
                    self.record(map_io(source, error));
                    continue;
                }
            };
            let child_source = entry.path();
            let child_target = target.join(entry.file_name());
            match self.copy_one(&child_source, &child_target, false) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle(flow) {
                        if let Some(id) = visited_id {
                            self.visited.remove(&id);
                        }
                        return Err(FlowError::Cancel);
                    }
                }
            }
        }

        if let Some(id) = visited_id {
            self.visited.remove(&id);
        }
        self.apply_dir_metadata(source, target);
        Ok(())
    }

    /// Merge the contents of `source` into the existing directory `target`.
    fn copy_merge(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        self.check_cancel()?;
        let meta =
            fs::symlink_metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        if !meta.is_dir() {
            return Ok(());
        }
        let entries = fs::read_dir(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
        let visited_id = file_id::get_file_id(source).ok();
        if let Some(id) = visited_id
            && !self.visited.insert(id)
        {
            return Ok(());
        }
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
            match self.copy_one(&child_source, &child_target, false) {
                Ok(()) => {}
                Err(flow) => {
                    if !self.handle(flow) {
                        if let Some(id) = visited_id {
                            self.visited.remove(&id);
                        }
                        return Err(FlowError::Cancel);
                    }
                }
            }
        }
        if let Some(id) = visited_id {
            self.visited.remove(&id);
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
        let meta = fs::metadata(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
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
        let copied = self.copy_file_contents(source, target, overwrite, meta);
        if copied.is_err() {
            self.progress.settle(mark, 1, meta.len());
        }
        copied
    }

    fn copy_file_contents(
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

        #[cfg(target_os = "linux")]
        if !overwrite
            && !self.options.verify_after_copy
            && !self.keep_owner
            && meta.len() >= 8 * 1024 * 1024
        {
            let size = meta.len();
            let preserve = self.options.preserve_metadata;
            let base_bytes = self.progress.bytes_done;
            let cancel = self.cancel.clone();
            let copied = super::unix_fast::copy_file_fast(
                source,
                target,
                size,
                preserve,
                &cancel,
                |copied| {
                    self.progress.bytes_done = base_bytes.saturating_add(copied);
                    self.emit(false);
                },
            );
            match copied {
                Ok(copied) => {
                    self.record_copied(target, false);
                    self.progress.files_done += 1;
                    self.progress.bytes_done = base_bytes.saturating_add(copied);
                    self.emit(false);
                    return Ok(());
                }
                Err(_) if self.cancel.is_cancelled() => {
                    // The partial file is gone.
                    self.progress.bytes_done = base_bytes;
                    self.stop(Stop::Cancelled);
                    return Err(FlowError::Cancel);
                }
                Err(_) => {
                    // Fall through to the portable tempfile+stream path on any error.
                    self.progress.bytes_done = base_bytes;
                }
            }
        }

        #[cfg(windows)]
        if !overwrite && !self.options.verify_after_copy && meta.len() >= 8 * 1024 * 1024 {
            let size = meta.len();
            let dst_is_network = target.to_string_lossy().starts_with(r"\\")
                && !target.to_string_lossy().starts_with(r"\\?\");
            let cancel_flag = self.cancel.flag();
            let base_bytes = self.progress.bytes_done;
            let copied = std::sync::atomic::AtomicU64::new(0);
            let result = super::ticks::with_ticks(
                self.progress.interval(),
                || {
                    cajonera_winshare::fast_fs::copy_file2(
                        source,
                        target,
                        size,
                        dst_is_network,
                        &cancel_flag,
                        &copied,
                    )
                },
                || {
                    let copied = copied.load(std::sync::atomic::Ordering::Relaxed);
                    self.progress.bytes_done = base_bytes.saturating_add(copied);
                    self.emit(false);
                },
            );
            match result {
                Ok(()) => {
                    self.record_copied(target, false);
                    self.progress.files_done += 1;
                    self.progress.bytes_done = base_bytes.saturating_add(size);
                    self.emit(false);
                    return Ok(());
                }
                Err(_) if self.cancel.is_cancelled() => {
                    // The partial file is gone.
                    self.progress.bytes_done = base_bytes;
                    self.stop(Stop::Cancelled);
                    return Err(FlowError::Cancel);
                }
                Err(_) => {
                    // Fall through to the portable tempfile+stream path on any CopyFile2 error.
                    self.progress.bytes_done = base_bytes;
                }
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

        let mut reader =
            File::open(source).map_err(|error| FlowError::Io(map_io(source, error)))?;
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
            drop(temp);
            self.journal_temp_removed(&temp_path_recorded);
            return Err(flow);
        }
        if let Err(error) = temp.as_file().sync_all() {
            self.buffer = buffer;
            drop(temp);
            self.journal_temp_removed(&temp_path_recorded);
            return Err(fatal_io(target, error));
        }

        if let Some(hasher) = source_hasher {
            let expected = hasher.finalize();
            self.progress.begin_verify();
            let verified = self.verify_written_hash(temp.path(), target, &expected, &mut buffer);
            self.progress.end_verify();
            if let Err(flow) = verified {
                self.buffer = buffer;
                drop(temp);
                self.journal_temp_removed(&temp_path_recorded);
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
            writer
                .write_all(&buffer[..read])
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
        let staging = super::reserved_temp_path(parent, &prefix, ".tmp")
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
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
        match super::swap_into_place(&staging, target, &prefix, self.journal.as_deref_mut()) {
            Ok(backup) => {
                if let Some(backup) = backup {
                    super::remove_path_best_effort(&backup);
                    self.journal_temp_removed(&backup);
                }
                self.journal_temp_removed(&staging);
                self.changes.replaced_by_copy(target);
                Ok(())
            }
            Err(error) => {
                super::remove_path_best_effort(&staging);
                self.journal_temp_removed(&staging);
                Err(FlowError::Io(map_io(target, error)))
            }
        }
    }

    fn record_copied(&mut self, target: &Path, overwrote: bool) {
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
    let device_gone = is_device_gone(&error);
    let mapped = map_io(path, error);
    match mapped {
        FsError::NoSpace | FsError::NotFound { .. } => FlowError::Fatal(mapped),
        other if device_gone => FlowError::Fatal(other),
        other => FlowError::Io(other),
    }
}

/// The destination volume disappeared (USB unplugged, network share lost): abort instead
/// of reporting one error per remaining file.
fn is_device_gone(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(error.raw_os_error(), Some(6) | Some(19)) // ENXIO, ENODEV
    }
    #[cfg(windows)]
    {
        // ERROR_NOT_READY, ERROR_BAD_NETPATH, ERROR_DEVICE_NOT_CONNECTED.
        matches!(error.raw_os_error(), Some(21) | Some(53) | Some(1167))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = error;
        false
    }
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
