//! Permanent delete: recursive, cancellable, never follows symlinks.

use std::fs;
use std::io;
use std::path::Path;

use super::{FlowError, Job, PlanPair, map_io};

impl Job<'_> {
    pub(crate) fn delete_pairs(&mut self, pairs: &[PlanPair]) {
        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            let mark = self.progress.accounted();
            match self.remove_path_counting(&pair.source, true, pair.entries) {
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

    /// Remove one entry recursively. `count` controls progress accounting so a move can
    /// clean the source after the copy already reported the entries.
    pub(crate) fn remove_path_counting(
        &mut self,
        path: &Path,
        count: bool,
        _planned: u64,
    ) -> Result<(), FlowError> {
        self.check_cancel()?;
        let meta =
            fs::symlink_metadata(path).map_err(|error| FlowError::Io(map_io(path, error)))?;

        if meta.is_dir() && !meta.file_type().is_symlink() {
            #[cfg(windows)]
            {
                let base_files = self.progress.files_done;
                let base_bytes = self.progress.bytes_done;
                let cancel = self.cancel.clone();
                if let Some(res) = super::win_fast::delete_dir_fast(
                    path,
                    &cancel,
                    (count && _planned >= 32).then(|| self.progress.interval()),
                    |files, bytes| {
                        if count {
                            self.progress.files_done = base_files + files;
                            self.progress.bytes_done = base_bytes + bytes;
                            self.set_current(path);
                            self.emit(false);
                        }
                    },
                ) {
                    if count {
                        self.progress.files_done = base_files + res.files_done;
                        self.progress.bytes_done = base_bytes + res.bytes_done;
                        self.set_current(path);
                        self.emit(false);
                    }
                    // Files first: they explain why their folders are left.
                    let (folders, files): (Vec<_>, Vec<_>) =
                        res.errors.into_iter().partition(|(_, err)| not_empty(err));
                    let mapped: Vec<_> = files
                        .iter()
                        .chain(folders.iter())
                        .map(|(err_path, err)| map_io(err_path, std::io::Error::from(err.kind())))
                        .collect();
                    // Without its device every file would fail one by one.
                    if !res.cancelled && self.lost_device(&mapped) {
                        return Err(FlowError::Io(mapped.into_iter().next().unwrap_or(
                            crate::events::FsError::NotFound {
                                path: path.to_path_buf(),
                            },
                        )));
                    }
                    for (err_path, err) in files.into_iter().chain(folders) {
                        if !(not_empty(&err) && self.failed_inside(&err_path)) {
                            self.record(map_io(&err_path, err));
                        }
                    }
                    if res.cancelled {
                        return Err(FlowError::Cancel);
                    }
                    return Ok(());
                }
            }
            let entries = fs::read_dir(path).map_err(|error| FlowError::Io(map_io(path, error)))?;
            for entry in entries {
                self.check_cancel()?;
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        let error = map_io(path, error);
                        if self.lost_device(std::slice::from_ref(&error)) {
                            return Err(FlowError::Io(error));
                        }
                        self.record(error);
                        continue;
                    }
                };
                match self.remove_path_counting(&entry.path(), count, 0) {
                    Ok(()) => {}
                    Err(FlowError::Cancel) => return Err(FlowError::Cancel),
                    Err(FlowError::Io(error)) if self.lost_device(std::slice::from_ref(&error)) => {
                        return Err(FlowError::Io(error));
                    }
                    Err(flow) => {
                        if !self.handle(flow) {
                            return Err(FlowError::Cancel);
                        }
                    }
                }
            }
            clear_readonly(path);
            match fs::remove_dir(path) {
                Err(error) if not_empty(&error) && self.failed_inside(path) => return Ok(()),
                removed => removed.map_err(|error| FlowError::Io(map_io(path, error)))?,
            }
        } else {
            super::remove_file_force(path).map_err(|error| FlowError::Io(map_io(path, error)))?;
        }

        if count {
            self.progress.files_done += 1;
            // count_tree only adds bytes for non-directories; match it so the reported
            // totals can actually be reached.
            if !meta.is_dir() {
                self.progress.bytes_done += meta.len();
            }
        }
        self.set_current(path);
        self.emit(false);
        Ok(())
    }

    /// Whether something inside `folder` already has an error of its own.
    fn failed_inside(&self, folder: &Path) -> bool {
        self.errors
            .iter()
            .any(|error| error.path != folder && error.path.starts_with(folder))
    }
}

fn not_empty(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::DirectoryNotEmpty
}

/// Read-only attributes block deletion on Windows; clear them best effort.
fn clear_readonly(path: &Path) {
    #[cfg(windows)]
    {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let mut permissions = meta.permissions();
            if permissions.readonly() {
                // Windows-only: clears FILE_ATTRIBUTE_READONLY. The Unix caveat of
                // `set_readonly(false)` (making the file world-writable) cannot apply.
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = fs::set_permissions(path, permissions);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}
