//! Rename with conflict handling and case-only renames through a temporary name.

use std::fs;
use std::path::Path;

use super::{FlowError, Job, PlanPair, TargetAction, map_io, same_path};

impl Job<'_> {
    pub(crate) fn rename_pair(&mut self, pairs: &[PlanPair]) {
        let Some(pair) = pairs.first() else {
            return;
        };
        if let Err(flow) = self.rename_one(&pair.source, &pair.target) {
            self.handle(flow);
        }
    }

    fn rename_one(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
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
            match self.resolve_target(source, &target)? {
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
        self.progress.files_done += 1;
        self.progress.bytes_done += source_meta.len();
        self.set_current(&target);
        self.emit(true);
        Ok(())
    }

    /// `foo.txt` -> `FOO.txt` on a case-insensitive filesystem: go through a temp name.
    fn case_only_rename(&mut self, source: &Path, target: &Path) -> Result<(), FlowError> {
        let parent = source.parent().unwrap_or_else(|| Path::new("."));
        let reservation = tempfile::Builder::new()
            .prefix(".cajonera-rename-")
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|error| FlowError::Io(map_io(parent, error)))?;
        let temp_path = reservation.into_temp_path();
        fs::remove_file(&temp_path).map_err(|error| FlowError::Io(map_io(&temp_path, error)))?;
        let temp_name = temp_path
            .keep()
            .map_err(|error| FlowError::Io(map_io(parent, error.error)))?;
        // If the process dies between the two renames the entry lives under the temp
        // name; the journal lets the next launch point the user at it. It is never
        // auto-deleted because it may be the only copy.
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.rename_temp(source, &temp_name, target);
        }

        fs::rename(source, &temp_name).map_err(|error| FlowError::Io(map_io(source, error)))?;
        match fs::rename(&temp_name, target) {
            Ok(()) => {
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
