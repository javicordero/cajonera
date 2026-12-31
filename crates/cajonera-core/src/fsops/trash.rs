//! Trash, restore from trash, and the typed errors those operations can raise.

use std::io;
use std::path::PathBuf;

use crate::events::FsError;

use super::{FlowError, Job, PlanPair};

/// Typed trash failures, converted to [`FsError`] at the operation boundary.
#[derive(Debug, thiserror::Error)]
pub enum TrashError {
    #[error("trash is not available for {path}")]
    Unavailable {
        path: PathBuf,
        #[source]
        source: ::trash::Error,
    },
    #[error("restore from trash is not available on this platform")]
    RestoreUnavailable,
    #[error("no trash item found for {0}")]
    ItemNotFound(PathBuf),
    #[error("restoring {path} failed: {message}")]
    RestoreFailed { path: PathBuf, message: String },
}

impl TrashError {
    pub fn into_fs_error(self) -> FsError {
        match self {
            TrashError::Unavailable { path, source } => super::trash_error_to_fs(path, source),
            TrashError::RestoreUnavailable => FsError::Io {
                path: PathBuf::new(),
                source: io::Error::new(
                    io::ErrorKind::Unsupported,
                    "restore from trash is not available",
                ),
            },
            TrashError::ItemNotFound(path) => FsError::NotFound { path },
            TrashError::RestoreFailed { path, message } => FsError::Io {
                path,
                source: io::Error::other(message),
            },
        }
    }
}

impl Job<'_> {
    pub(crate) fn trash_pairs(&mut self, pairs: &[PlanPair]) {
        let mut trashed: Vec<PathBuf> = Vec::new();
        for pair in pairs {
            if self.check_cancel().is_err() {
                break;
            }
            self.set_current(&pair.source);
            match self.bin.discard(&pair.source) {
                Ok(()) => {
                    self.progress.files_done += pair.entries;
                    self.progress.bytes_done += pair.bytes;
                    trashed.push(pair.source.clone());
                    self.emit(false);
                }
                Err(error) => {
                    // A failed trash never falls back to deleting: the entry stays
                    // where it is and the error is reported.
                    self.progress.leave_out(1, 0);
                    if !self.handle(FlowError::Io(error)) {
                        break;
                    }
                }
            }
        }
        self.record_trashed(&trashed);
    }

    /// Find the trash items created for `trashed`, for the undo history and the journal. The
    /// trash is listed once per operation and after the deletes: an earlier list cannot
    /// contain the new items (and may hold older ones with the same original path).
    fn record_trashed(&mut self, trashed: &[PathBuf]) {
        let tokens = self.bin.locate(trashed);
        for (original, token) in trashed.iter().zip(tokens) {
            if let Some(token) = &token
                && let Some(journal) = self.journal.as_deref_mut()
            {
                journal.trash_pointer(original, &token.id, token.time_deleted);
            }
            self.changes.trashed(original, token);
        }
    }

    pub(crate) fn restore_pairs(&mut self, pairs: &[PlanPair]) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.restore_pairs_supported(pairs);
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = pairs;
            self.fail(TrashError::RestoreUnavailable.into_fs_error());
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn restore_pairs_supported(&mut self, pairs: &[PlanPair]) {
        let items = match ::trash::os_limited::list() {
            Ok(items) => items,
            Err(error) => {
                self.fail(
                    TrashError::Unavailable {
                        path: PathBuf::new(),
                        source: error,
                    }
                    .into_fs_error(),
                );
                return;
            }
        };

        for pair in pairs {
            if self.check_cancel().is_err() {
                return;
            }
            let matching: Vec<_> = items
                .iter()
                .filter(|item| item.original_path() == pair.source)
                .cloned()
                .collect();
            if matching.is_empty() {
                self.progress.leave_out(1, 0);
                self.record(TrashError::ItemNotFound(pair.source.clone()).into_fs_error());
                continue;
            }
            match ::trash::os_limited::restore_all(matching) {
                Ok(()) => {
                    self.progress.files_done += 1;
                    if let Some(journal) = self.journal.as_deref_mut() {
                        journal.restore_pointer(&pair.source);
                    }
                    self.emit(false);
                }
                Err(error) => {
                    self.progress.leave_out(1, 0);
                    self.record(map_restore_error(pair, error));
                }
            }
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn map_restore_error(pair: &PlanPair, error: ::trash::Error) -> FsError {
    match error {
        ::trash::Error::RestoreCollision { path, .. } => FsError::Io {
            path,
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "an entry with that name already exists",
            ),
        },
        ::trash::Error::RestoreTwins { path, .. } => FsError::Io {
            path,
            source: io::Error::new(
                io::ErrorKind::InvalidInput,
                "several trash items share the same original path",
            ),
        },
        other => TrashError::Unavailable {
            path: pair.source.clone(),
            source: other,
        }
        .into_fs_error(),
    }
}
