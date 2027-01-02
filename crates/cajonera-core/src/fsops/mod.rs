//! Filesystem operations engine: copy, move, duplicate, trash, restore, delete, rename and
//! create.
//!
//! The engine is synchronous and free of UI types. A worker calls [`run`] with an
//! [`OpContext`] that supplies cancellation, a conflict resolver, a progress sink and an
//! optional journal. Requests and results use the shared contracts in [`crate::events`].
//!
//! Rules implemented here (architecture §7, features §4):
//! - validate before touching the disk: sources exist, the destination is not inside a
//!   source, the destination directory is writable/creatable and names are valid;
//! - never overwrite without a decision or an explicit policy;
//! - files are copied into `.cajonera-<opid>-<rand>.tmp` in the destination directory and
//!   renamed into place, so a cancelled copy never leaves a truncated final file; a
//!   replaced directory is staged and swapped in, keeping the old tree until the new one
//!   is complete;
//! - symlinks are leaves unless `follow_symlinks` is set; directories keep a visited
//!   `(dev, ino)` set to break loops;
//! - per-file errors are aggregated, fatal errors (`ENOSPC`, destination vanished) abort;
//! - a copy or a move whose disk or share goes away waits for that same one, when the
//!   context supplies [`Devices`], and repeats only the step that failed (see [`wait`]);
//! - cancellation is cooperative: between entries and inside every 64 KiB copy chunk.

pub mod admin;
mod batch_rename;
pub mod bin;
mod conflict;
mod copy;
mod create;
mod delete;
mod journal;
mod move_op;
mod pace;
mod progress;
pub(crate) mod rename;
#[cfg(test)]
mod tests;
#[cfg(any(windows, target_os = "linux"))]
mod ticks;
mod trash;
#[cfg(target_os = "linux")]
mod unix_fast;
pub(crate) mod validate;
mod wait;
#[cfg(test)]
mod wait_tests;
#[cfg(windows)]
mod win_fast;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::events::{
    ConflictBatchDecision, ConflictDecision, ConflictMetadata, ConflictPolicy, Destination,
    FailedStep, FsError, FsOpRequest, OpConflict, OpError, OpKind, OpOptions, OpOutcome, OpPhase,
    OpProgress, OpStatus, Pace, StepAction,
};
use crate::ids::{CancelToken, OpId};
use crate::model::EntryKind;
use crate::undo::{ChangeLog, SystemTrash, TrashBin};

pub use crate::archive::password::{
    ArchivePassword, PasswordAnswer, PasswordAsk, PasswordAsker, ScriptedPasswords,
};
pub use batch_rename::{
    BatchRenameEntry, BatchRenameItem, BatchRenamePreview, BatchRenameSpec, BatchRenameStatus,
    CaseTransform, SiblingNames, preview_batch_rename,
};
pub use conflict::{
    ChannelResolver, ConflictAnswer, ConflictResolver, MAX_PRESCAN_CONFLICTS, NameStyle,
    PolicyResolver, ScriptedResolver, prescan_conflicts, unique_name,
};
pub use create::{NameError, save_clipboard_image, validate_name};
pub use journal::{Journal, JournalRecord, JournalRecovery, PendingRename, RecoveredOp};
pub use progress::{ProgressReporter, ProgressSink};
pub use trash::TrashError;
pub use validate::{canonicalize_lenient, validate};
pub use wait::{Devices, Touch, WaitEnd};
pub(crate) use wait::{untouched, uses, waits};

#[cfg(windows)]
pub(crate) use cajonera_winshare::fast_fs::Publish;

/// How a finished copy takes its final name.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Publish {
    /// Write under the final name from the start: only for a disk that cannot go away.
    Direct,
    /// Write under a temporary name and rename the complete file.
    Rename,
    /// The same, with the contents on the disk before the rename, so a final name always
    /// means a whole file even when the disk is unplugged.
    Durable,
}

/// Typed errors raised while validating or starting an operation.
#[derive(Debug, thiserror::Error)]
pub enum FsOpsError {
    #[error("source does not exist: {path}")]
    SourceMissing {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("destination {destination} is inside source {source_path}")]
    DestinationInsideSource {
        source_path: PathBuf,
        destination: PathBuf,
    },
    #[error("source and destination are the same file: {0}")]
    SameFile(PathBuf),
    #[error("not a directory: {0}")]
    NotADirectory(PathBuf),
    #[error("destination is read-only: {0}")]
    ReadOnlyDestination(PathBuf),
    #[error("Secret Folders are read-only: {0}")]
    SecretFolder(PathBuf),
    #[error("invalid name {name:?}: {reason}")]
    InvalidName { name: OsString, reason: String },
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("trash is not available for {path}")]
    TrashUnavailable {
        path: PathBuf,
        #[source]
        source: ::trash::Error,
    },
    #[error("restore from trash is not available on this platform")]
    RestoreUnavailable,
    #[error("no trash item for {0}")]
    TrashItemNotFound(PathBuf),
    #[error("i/o error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl FsOpsError {
    /// Contract error reported through [`OpOutcome::errors`].
    pub fn into_fs_error(self) -> FsError {
        match self {
            FsOpsError::SourceMissing { path, source } => map_io(&path, source),
            FsOpsError::DestinationInsideSource { destination, .. } => FsError::Io {
                path: destination,
                source: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a folder cannot be copied or moved into itself",
                ),
            },
            FsOpsError::SameFile(path) => FsError::Io {
                path,
                source: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "source and destination are the same file",
                ),
            },
            FsOpsError::NotADirectory(path) => FsError::NotADirectory { path },
            FsOpsError::ReadOnlyDestination(path) => FsError::ReadOnly { path },
            FsOpsError::SecretFolder(path) => FsError::SecretFolder { path },
            FsOpsError::InvalidName { name, reason } => FsError::Io {
                path: PathBuf::from(name),
                source: io::Error::new(io::ErrorKind::InvalidInput, reason),
            },
            FsOpsError::InvalidRequest(message) => FsError::Io {
                path: PathBuf::new(),
                source: io::Error::new(io::ErrorKind::InvalidInput, message),
            },
            FsOpsError::TrashUnavailable { path, source } => trash_error_to_fs(path, source),
            FsOpsError::RestoreUnavailable => FsError::Io {
                path: PathBuf::new(),
                source: io::Error::new(
                    io::ErrorKind::Unsupported,
                    "restore from trash is not available",
                ),
            },
            FsOpsError::TrashItemNotFound(path) => FsError::NotFound { path },
            FsOpsError::Io { path, source } => map_io(&path, source),
        }
    }
}

/// Everything a running operation needs from its worker.
pub struct OpContext<'a> {
    pub id: OpId,
    pub cancel: CancelToken,
    pub resolver: &'a mut dyn ConflictResolver,
    pub progress: &'a mut dyn ProgressSink,
    pub journal: Option<&'a mut Journal>,
    /// Where trashed entries go. `None` uses the desktop's Trash.
    pub bin: Option<&'a mut dyn TrashBin>,
    /// How a copy or a move waits for a disk that goes away. Without it, a lost device is
    /// one more error.
    pub devices: Option<&'a mut dyn Devices>,
    /// Asks for an archive password. Without it, a protected archive fails.
    pub passwords: Option<&'a mut dyn crate::archive::password::PasswordAsker>,
    /// What the operation really changed; filled by [`run`] for the undo history.
    pub changes: ChangeLog,
    /// Running as root on behalf of a user: a copy never gives root the special mode bits
    /// or the security attributes of a file it did not own.
    pub privileged: bool,
    /// Minimum time between coalesced progress events.
    pub progress_interval: Duration,
    /// Test-only: force the cross-device move path on a single filesystem.
    #[cfg(test)]
    pub force_cross_device: bool,
    /// Test-only: fail after copying to exercise the cross-device rollback.
    #[cfg(test)]
    pub fail_verify: bool,
    /// Test-only: simulate a post-copy SHA-256 hash mismatch.
    #[cfg(test)]
    pub fail_hash_verify: bool,
    /// Test-only: called at every step that touches a device, to take it away there.
    #[cfg(test)]
    pub fault: Option<&'a mut Fault<'a>>,
}

/// Decides whether a step of a test finds its device.
#[cfg(test)]
pub type Fault<'a> = dyn FnMut(Touch, &Path) -> io::Result<()> + 'a;

impl<'a> OpContext<'a> {
    pub fn new(
        id: OpId,
        cancel: CancelToken,
        resolver: &'a mut dyn ConflictResolver,
        progress: &'a mut dyn ProgressSink,
    ) -> Self {
        Self {
            id,
            cancel,
            resolver,
            progress,
            journal: None,
            bin: None,
            devices: None,
            passwords: None,
            changes: ChangeLog::default(),
            privileged: false,
            progress_interval: Duration::from_millis(100),
            #[cfg(test)]
            force_cross_device: false,
            #[cfg(test)]
            fail_verify: false,
            #[cfg(test)]
            fail_hash_verify: false,
            #[cfg(test)]
            fault: None,
        }
    }

    pub fn with_journal(mut self, journal: &'a mut Journal) -> Self {
        self.journal = Some(journal);
        self
    }

    pub fn with_bin(mut self, bin: &'a mut dyn TrashBin) -> Self {
        self.bin = Some(bin);
        self
    }

    pub fn with_devices(mut self, devices: &'a mut dyn Devices) -> Self {
        self.devices = Some(devices);
        self
    }

    pub fn with_passwords(
        mut self,
        passwords: &'a mut dyn crate::archive::password::PasswordAsker,
    ) -> Self {
        self.passwords = Some(passwords);
        self
    }
}

/// A validated operation: one source/target pair per top-level entry plus its planned size.
#[derive(Clone, Debug)]
pub struct Plan {
    pub kind: OpKind,
    pub options: OpOptions,
    pub pairs: Vec<PlanPair>,
}

#[derive(Clone, Debug)]
pub struct PlanPair {
    pub source: PathBuf,
    pub target: PathBuf,
    /// Entries (files, dirs, links) under the source; 1 for a leaf.
    pub entries: u64,
    pub bytes: u64,
}

/// Run one filesystem operation and report its outcome. Never panics on IO errors.
pub fn run(request: FsOpRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
    let started = Instant::now();
    let id = ctx.id;
    let kind = request.kind;

    let mut plan = match validate(&request) {
        Ok(plan) => plan,
        Err(error) => {
            let path = match &error {
                FsOpsError::SourceMissing { path, .. }
                | FsOpsError::NotADirectory(path)
                | FsOpsError::ReadOnlyDestination(path)
                | FsOpsError::SecretFolder(path)
                | FsOpsError::TrashItemNotFound(path)
                | FsOpsError::Io { path, .. } => path.clone(),
                FsOpsError::DestinationInsideSource { destination, .. } => destination.clone(),
                FsOpsError::SameFile(path) => path.clone(),
                FsOpsError::InvalidName { name, .. } => PathBuf::from(name),
                FsOpsError::InvalidRequest(_)
                | FsOpsError::TrashUnavailable { .. }
                | FsOpsError::RestoreUnavailable => PathBuf::new(),
            };
            return failed_outcome(id, started, path, error.into_fs_error(), ctx.progress);
        }
    };

    // The destination directory is part of the operation contract: create it when the
    // request writes into a directory that does not exist yet.
    if matches!(kind, OpKind::Copy | OpKind::Move | OpKind::Duplicate)
        && let Destination::IntoDir(dir) = &request.destination
        && let Err(error) = fs::create_dir_all(dir)
    {
        let error = map_io(dir, error);
        return failed_outcome(id, started, dir.clone(), error, ctx.progress);
    }

    // Plan sizes for progress. Walk errors are ignored: the real operation reports them.
    // Only operations whose accounting consumes entries and bytes are walked; rename,
    // create and restore report single entries, so walking a whole tree for them would be
    // wasted IO (and for a trashed path, meaningless).
    // Trash is a single relocation per source: walking a huge tree just to report one
    // progress event would be wasted IO, so it is not counted.
    let account_totals = matches!(
        kind,
        OpKind::Copy | OpKind::Move | OpKind::Duplicate | OpKind::Delete
    );
    if account_totals {
        #[cfg(windows)]
        let batch_counted = count_same_parent_leaves(&mut plan.pairs, &ctx.cancel);
        #[cfg(not(windows))]
        let batch_counted = false;
        if !batch_counted {
            for pair in &mut plan.pairs {
                if ctx.cancel.is_cancelled() {
                    break;
                }
                let counts = count_tree(&pair.source, &ctx.cancel);
                pair.entries = counts.entries;
                pair.bytes = counts.bytes;
            }
        }
    }

    let mut system = SystemTrash::default();
    let mut bin = ctx.bin.take();
    let mut devices = ctx.devices.take().filter(|_| waits(kind));
    let mut job = Job::new(
        ctx,
        plan.options,
        match &mut bin {
            Some(bin) => &mut **bin,
            None => &mut system,
        },
    );
    job.devices = match &mut devices {
        Some(devices) => Some(&mut **devices),
        None => None,
    };
    job.note_places(&plan);

    if matches!(kind, OpKind::Copy | OpKind::Duplicate | OpKind::Move) {
        job.progress = job.progress.measuring(plan.options.verify_after_copy);
    } else if matches!(kind, OpKind::Delete | OpKind::Trash | OpKind::RestoreTrash) {
        job.progress = job.progress.measuring_entries();
    }
    job.progress.files_total = Some(plan.pairs.iter().map(|p| p.entries).sum());
    job.progress.bytes_total = Some(plan.pairs.iter().map(|p| p.bytes).sum());
    job.progress.phase = OpPhase::Planning;
    job.emit(true);

    // Pre-scan destination conflicts before transferring any files for Copy/Move when
    // the policy is Ask. Respects cancellation and allows applying one policy to all or
    // falling back to one-by-one prompts.
    let mut skip_execution = false;
    if matches!(kind, OpKind::Copy | OpKind::Move)
        && plan.options.conflict == ConflictPolicy::Ask
        // Its copies are at the target on purpose.
        && !plan.options.finish_move
        && !job.cancel.is_cancelled()
    {
        let batch = prescan_conflicts(id, kind, &plan.pairs, &job.cancel);
        if job.cancel.is_cancelled() {
            job.stop(Stop::Cancelled);
            skip_execution = true;
        } else if !batch.conflicts.is_empty() {
            job.progress.begin_wait(id, job.sink);
            let answer = job.resolver.decide_batch(&batch, &job.cancel);
            job.progress.end_wait();
            match answer {
                ConflictBatchDecision::Cancel
                | ConflictBatchDecision::ApplyAll(ConflictDecision::Cancel) => {
                    job.stop(Stop::Cancelled);
                    skip_execution = true;
                }
                ConflictBatchDecision::ApplyAll(decision) => {
                    job.apply_to_all = Some(decision);
                }
                ConflictBatchDecision::ReviewOneByOne => {}
            }
        }
    }

    job.progress.phase = OpPhase::Running;
    if matches!(kind, OpKind::Delete | OpKind::Trash | OpKind::RestoreTrash) {
        job.emit(true);
    }

    let files_total = job.progress.files_total;
    let bytes_total = job.progress.bytes_total;
    if let Some(journal) = job.journal.as_deref_mut() {
        journal.record(&JournalRecord::start(
            id,
            &kind,
            &request,
            files_total,
            bytes_total,
        ));
    }

    if !skip_execution {
        match kind {
            OpKind::Copy => job.copy_pairs(&plan.pairs),
            OpKind::Duplicate => job.duplicate_pairs(&plan.pairs),
            OpKind::Move if plan.options.finish_move => job.finish_moves(&plan.pairs),
            OpKind::Move => job.move_pairs(&plan.pairs),
            OpKind::Trash => job.trash_pairs(&plan.pairs),
            OpKind::Delete => job.delete_pairs(&plan.pairs),
            OpKind::RestoreTrash => job.restore_pairs(&plan.pairs),
            OpKind::Rename => job.rename_pairs(&plan.pairs),
            OpKind::CreateDir | OpKind::CreateFile => job.create_pair(&plan.pairs, kind),
            OpKind::ExtractArchive | OpKind::CompressArchive => {}
        }
    }

    job.discard_leftovers();
    job.progress.phase = OpPhase::Finalizing;
    job.emit(true);
    job.progress.phase = OpPhase::Done;
    job.emit(true);

    let status = match job.stopped {
        Some(Stop::Cancelled) => OpStatus::Cancelled,
        Some(Stop::Failed) => OpStatus::Failed,
        // The rest is reported as pending, which is how a retry finds it.
        Some(Stop::Skipped) => OpStatus::Completed,
        None if job.cancel.is_cancelled() => OpStatus::Cancelled,
        None => OpStatus::Completed,
    };
    let outcome = OpOutcome {
        id,
        status,
        files_done: job.progress.files_done,
        bytes_done: job.progress.bytes_done,
        errors: job.errors,
        elapsed: started.elapsed(),
    };
    if let Some(journal) = job.journal.as_deref_mut() {
        journal.record(&JournalRecord::end(&outcome));
    }
    ctx.changes = job.changes;
    ctx.bin = bin;
    outcome
}

// ---------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------

/// Upper bound on the per-file errors kept in an outcome (progress still counts all).
const MAX_RECORDED_ERRORS: usize = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stop {
    Cancelled,
    Failed,
    /// The user chose to finish instead of waiting for a device.
    Skipped,
}

/// Internal control flow: recoverable IO error, cancellation, or a fatal IO error.
pub(crate) enum FlowError {
    Io(FsError),
    Cancel,
    Fatal(FsError),
    /// The user chose to finish instead of waiting for the device of this step.
    Skip(FsError),
}

/// What the conflict step decided for one destination path.
#[derive(Clone, Debug)]
pub(crate) enum TargetAction {
    Create(PathBuf),
    Overwrite(PathBuf),
    Merge(PathBuf),
    Skip,
}

pub(crate) struct Job<'a> {
    pub id: OpId,
    pub cancel: CancelToken,
    pub options: OpOptions,
    pub resolver: &'a mut dyn ConflictResolver,
    pub sink: &'a mut dyn ProgressSink,
    pub progress: ProgressReporter,
    pub journal: Option<&'a mut Journal>,
    pub bin: &'a mut dyn TrashBin,
    pub changes: ChangeLog,
    pub errors: Vec<OpError>,
    pub apply_to_all: Option<ConflictDecision>,
    pub stopped: Option<Stop>,
    pub visited: std::collections::HashSet<file_id::FileId>,
    /// The step running now, attached to the errors it records.
    pub step: Option<FailedStep>,
    /// The step covers a whole tree: its entries do not become steps of their own.
    pub step_pinned: bool,
    /// Staging folder being filled and the name it will take.
    pub staged: Option<(PathBuf, PathBuf)>,
    pub privileged: bool,
    /// Give copied entries the owner of their source (a privileged move across devices).
    pub keep_owner: bool,
    /// Copy chunk buffer reused across files so a many-small-files job does not allocate
    /// 64 KiB per file.
    pub buffer: Vec<u8>,
    pub devices: Option<&'a mut dyn Devices>,
    pub wait: wait::WaitState,
    #[cfg(test)]
    pub fault: Option<&'a mut Fault<'a>>,
    #[cfg(test)]
    pub force_cross_device: bool,
    #[cfg(test)]
    pub fail_verify: bool,
    #[cfg(test)]
    pub fail_hash_verify: bool,
}

impl<'a> Job<'a> {
    pub(crate) fn new(
        ctx: &'a mut OpContext<'_>,
        options: OpOptions,
        bin: &'a mut dyn TrashBin,
    ) -> Self {
        Self {
            id: ctx.id,
            cancel: ctx.cancel.clone(),
            options,
            resolver: &mut *ctx.resolver,
            sink: &mut *ctx.progress,
            progress: ProgressReporter::new(ctx.progress_interval),
            journal: ctx.journal.as_deref_mut(),
            bin,
            changes: ChangeLog::default(),
            errors: Vec::new(),
            apply_to_all: None,
            stopped: None,
            visited: std::collections::HashSet::new(),
            step: None,
            step_pinned: false,
            staged: None,
            privileged: ctx.privileged,
            keep_owner: false,
            buffer: Vec::new(),
            devices: None,
            wait: wait::WaitState::default(),
            #[cfg(test)]
            fault: match &mut ctx.fault {
                Some(fault) => Some(&mut **fault),
                None => None,
            },
            #[cfg(test)]
            force_cross_device: ctx.force_cross_device,
            #[cfg(test)]
            fail_verify: ctx.fail_verify,
            #[cfg(test)]
            fail_hash_verify: ctx.fail_hash_verify,
        }
    }
}

impl Job<'_> {
    pub(crate) fn emit(&mut self, force: bool) {
        self.progress.maybe_emit(self.id, self.sink, force);
    }

    pub(crate) fn set_current(&mut self, path: &Path) {
        self.progress.current = path.to_path_buf();
    }

    /// Journal that a temporary path is gone, but only if it really is: a leftover that
    /// could not be deleted must stay visible to recovery. Without its folder nothing can be
    /// said about it: the device went away and may bring it back.
    pub(crate) fn journal_temp_removed(&mut self, path: &Path) {
        let known = self.touch(Touch::Discard, path).is_ok()
            && match fs::symlink_metadata(path) {
                Ok(_) => false,
                Err(error) => {
                    error.kind() == io::ErrorKind::NotFound
                        && path.parent().is_none_or(|dir| fs::metadata(dir).is_ok())
                }
            };
        if !known {
            self.left_behind(path.to_path_buf());
            return;
        }
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.temp_removed(path);
        }
    }

    /// Remember the step about to run, under the name its target will finally have.
    pub(crate) fn begin_step(&mut self, source: &Path, target: &Path, action: StepAction) {
        if self.step_pinned {
            return;
        }
        let target = match &self.staged {
            Some((staging, target_root)) => match target.strip_prefix(staging) {
                Ok(rest) if rest.as_os_str().is_empty() => target_root.clone(),
                Ok(rest) => target_root.join(rest),
                Err(_) => target.to_path_buf(),
            },
            None => target.to_path_buf(),
        };
        self.step = Some(FailedStep {
            source: source.to_path_buf(),
            target,
            action,
        });
    }

    /// Remember the step once the conflict on its target was decided.
    pub(crate) fn begin_decided_step(&mut self, source: &Path, action: &TargetAction) {
        match action {
            TargetAction::Create(target) => self.begin_step(source, target, StepAction::Create),
            TargetAction::Overwrite(target) => self.begin_step(source, target, StepAction::Replace),
            TargetAction::Merge(target) => self.begin_step(source, target, StepAction::Merge),
            TargetAction::Skip => {}
        }
    }

    pub(crate) fn stop(&mut self, stop: Stop) {
        if self.stopped.is_none() {
            self.stopped = Some(stop);
        }
    }

    /// Check cancellation; on cancel records the stop state and returns `Cancel`.
    pub(crate) fn check_cancel(&mut self) -> Result<(), FlowError> {
        if self.cancel.is_cancelled() {
            self.stop(Stop::Cancelled);
            Err(FlowError::Cancel)
        } else {
            Ok(())
        }
    }

    pub(crate) fn record(&mut self, error: FsError) {
        let path = error_path(&error).unwrap_or_else(|| self.progress.current.clone());
        if matches!(error, FsError::NoSpace) {
            self.stop(Stop::Failed);
        }
        // Keep memory bounded on a tree where every file fails: the progress error
        // count stays exact, the detailed list keeps the first entries.
        if self.errors.len() < MAX_RECORDED_ERRORS {
            self.errors.push(OpError {
                path,
                error,
                step: self.step.clone(),
            });
        }
        self.progress.errors += 1;
        self.emit(true);
    }

    /// Handle a flow error: recoverable errors are recorded and the job continues.
    /// Returns false when the job must stop.
    pub(crate) fn handle(&mut self, flow: FlowError) -> bool {
        match flow {
            FlowError::Io(error) => {
                self.record(error);
                self.stopped != Some(Stop::Failed)
            }
            FlowError::Fatal(error) => {
                self.record(error);
                self.stop(Stop::Failed);
                false
            }
            FlowError::Cancel => {
                self.stop(Stop::Cancelled);
                false
            }
            FlowError::Skip(error) => {
                self.report_pending(error, []);
                false
            }
        }
    }

    /// The same for one entry of a list. When the user chose to finish, `rest` is what the
    /// list still had to do, as `(source, target)`.
    pub(crate) fn handle_with_rest(
        &mut self,
        flow: FlowError,
        rest: impl IntoIterator<Item = (PathBuf, PathBuf)>,
    ) -> bool {
        match flow {
            FlowError::Skip(error) => {
                self.report_pending(error, rest);
                false
            }
            flow => self.handle(flow),
        }
    }

    /// Record an error that ends a single-entry operation (create, rename).
    pub(crate) fn fail(&mut self, error: FsError) {
        self.record(error);
        self.stop(Stop::Failed);
    }

    /// Resolve what to do when `target` already exists.
    pub(crate) fn resolve_target(
        &mut self,
        source: &Path,
        target: &Path,
    ) -> Result<TargetAction, FlowError> {
        if self.look(target)?.is_none() {
            return Ok(TargetAction::Create(target.to_path_buf()));
        }

        let decision = if let Some(decision) = self.apply_to_all {
            decision
        } else {
            let policy = match self.options.conflict {
                ConflictPolicy::Ask => None,
                ConflictPolicy::Overwrite => Some(ConflictDecision::Overwrite),
                ConflictPolicy::Skip => Some(ConflictDecision::Skip),
                ConflictPolicy::Rename => Some(ConflictDecision::Rename),
                ConflictPolicy::KeepBoth => Some(ConflictDecision::KeepBoth),
                ConflictPolicy::Merge => Some(ConflictDecision::Merge),
                ConflictPolicy::NewerOnly => Some(ConflictDecision::NewerOnly),
                ConflictPolicy::RenameExisting => Some(ConflictDecision::RenameExisting),
            };
            match policy {
                Some(decision) => decision,
                None => {
                    let conflict = self.build_conflict(source, target);
                    self.progress.begin_wait(self.id, self.sink);
                    let answer = self.resolver.decide(&conflict, &self.cancel);
                    self.progress.end_wait();
                    if answer.apply_to_all {
                        self.apply_to_all = Some(answer.decision);
                    }
                    answer.decision
                }
            }
        };

        let source_kind = kind_of_path(source);
        let destination_kind = kind_of_path(target);
        let decision = normalize_decision(source_kind, destination_kind, decision);
        // A conflict may redirect a copy or move into an existing vault,
        // including a nested directory below the validated destination.
        if destination_kind == EntryKind::Dir
            && matches!(
                decision,
                ConflictDecision::Merge | ConflictDecision::NewerOnly | ConflictDecision::Overwrite
            )
            && crate::secret::is_locked_dir(target)
        {
            return Err(FlowError::Fatal(FsError::SecretFolder {
                path: target.to_owned(),
            }));
        }

        match decision {
            ConflictDecision::Overwrite => Ok(TargetAction::Overwrite(target.to_path_buf())),
            ConflictDecision::Skip => Ok(TargetAction::Skip),
            ConflictDecision::Merge => Ok(TargetAction::Merge(target.to_path_buf())),
            ConflictDecision::NewerOnly => {
                if source_kind == EntryKind::Dir && destination_kind == EntryKind::Dir {
                    Ok(TargetAction::Merge(target.to_path_buf()))
                } else {
                    let src_mtime = fs::symlink_metadata(source)
                        .ok()
                        .and_then(|meta| meta.modified().ok());
                    let dst_mtime = fs::symlink_metadata(target)
                        .ok()
                        .and_then(|meta| meta.modified().ok());
                    match (src_mtime, dst_mtime) {
                        (Some(src), Some(dst)) if src > dst => {
                            Ok(TargetAction::Overwrite(target.to_path_buf()))
                        }
                        _ => Ok(TargetAction::Skip),
                    }
                }
            }
            ConflictDecision::RenameExisting => {
                let parent = target.parent().unwrap_or_else(|| Path::new("."));
                let name = target.file_name().unwrap_or_default();
                let relocated = unique_name(
                    parent,
                    name,
                    NameStyle::Numbered,
                    destination_kind == EntryKind::Dir,
                );
                self.patiently(Touch::Look, target, || fs::rename(target, &relocated))?;
                self.changes.moved(target, &relocated, false);
                Ok(TargetAction::Create(target.to_path_buf()))
            }
            ConflictDecision::Rename | ConflictDecision::KeepBoth => {
                let style = if decision == ConflictDecision::Rename {
                    NameStyle::Numbered
                } else {
                    NameStyle::Copy
                };
                let parent = target.parent().unwrap_or_else(|| Path::new("."));
                let name = target.file_name().unwrap_or_default();
                // The new entry has the source kind, so extension splitting follows the
                // source, not whatever already sits at the destination.
                Ok(TargetAction::Create(unique_name(
                    parent,
                    name,
                    style,
                    source_kind == EntryKind::Dir,
                )))
            }
            ConflictDecision::Cancel => {
                self.stop(Stop::Cancelled);
                Err(FlowError::Cancel)
            }
        }
    }

    fn build_conflict(&self, source: &Path, target: &Path) -> OpConflict {
        let source_meta = fs::symlink_metadata(source).ok();
        let target_meta = fs::symlink_metadata(target).ok();
        OpConflict {
            id: self.id,
            source: source.to_path_buf(),
            destination: target.to_path_buf(),
            kind: source_meta
                .as_ref()
                .map(kind_of)
                .unwrap_or(EntryKind::Other),
            metadata: ConflictMetadata {
                source_kind: source_meta.as_ref().map(kind_of),
                source_size: source_meta.as_ref().map(|meta| meta.len()),
                source_modified: source_meta.as_ref().and_then(|meta| meta.modified().ok()),
                destination_kind: target_meta.as_ref().map(kind_of),
                destination_size: target_meta.as_ref().map(|meta| meta.len()),
                destination_modified: target_meta.as_ref().and_then(|meta| meta.modified().ok()),
            },
        }
    }
}

/// Type mismatches (file vs directory) never Replace, Merge, or NewerOnly.
pub(crate) fn normalize_decision(
    source: EntryKind,
    destination: EntryKind,
    decision: ConflictDecision,
) -> ConflictDecision {
    let source_dir = source == EntryKind::Dir;
    let destination_dir = destination == EntryKind::Dir;
    if source_dir != destination_dir {
        // Replacing or merging across kinds is never safe; renaming aside is.
        return match decision {
            ConflictDecision::Overwrite | ConflictDecision::Merge | ConflictDecision::NewerOnly => {
                ConflictDecision::Skip
            }
            other => other,
        };
    }
    if decision == ConflictDecision::Merge && !source_dir {
        return ConflictDecision::Skip;
    }
    decision
}

pub(crate) fn kind_of(meta: &fs::Metadata) -> EntryKind {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

pub(crate) fn kind_of_path(path: &Path) -> EntryKind {
    fs::symlink_metadata(path)
        .map(|meta| kind_of(&meta))
        .unwrap_or(EntryKind::Other)
}

fn error_path(error: &FsError) -> Option<PathBuf> {
    match error {
        FsError::PermissionDenied { path }
        | FsError::NotFound { path }
        | FsError::NotADirectory { path }
        | FsError::ReadOnly { path }
        | FsError::Busy { path }
        | FsError::NameTooLong { path }
        | FsError::Disconnected { path, .. }
        | FsError::PasswordRequired { path }
        | FsError::SecretFolder { path }
        | FsError::Io { path, .. } => Some(path.clone()),
        FsError::NoSpace => None,
    }
}

/// Map an IO error to the shared typed error without losing the path.
pub(crate) fn map_io(path: &Path, error: io::Error) -> FsError {
    use io::ErrorKind;
    let mapped = match error.kind() {
        ErrorKind::PermissionDenied => Some(FsError::PermissionDenied {
            path: path.to_path_buf(),
        }),
        ErrorKind::NotFound => Some(FsError::NotFound {
            path: path.to_path_buf(),
        }),
        ErrorKind::NotADirectory => Some(FsError::NotADirectory {
            path: path.to_path_buf(),
        }),
        _ => None,
    };
    if let Some(mapped) = mapped {
        return mapped;
    }

    #[cfg(unix)]
    {
        match error.raw_os_error() {
            Some(28) => return FsError::NoSpace, // ENOSPC
            Some(30) => {
                return FsError::ReadOnly {
                    path: path.to_path_buf(),
                };
            } // EROFS
            Some(36) => {
                return FsError::NameTooLong {
                    path: path.to_path_buf(),
                };
            } // ENAMETOOLONG
            Some(16) | Some(26) => {
                return FsError::Busy {
                    path: path.to_path_buf(),
                };
            } // EBUSY, ETXTBSY
            _ => {}
        }
    }
    #[cfg(windows)]
    {
        match error.raw_os_error() {
            Some(112) | Some(39) => return FsError::NoSpace, // ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL
            Some(19) => {
                return FsError::ReadOnly {
                    path: path.to_path_buf(),
                };
            } // ERROR_WRITE_PROTECT
            Some(206) => {
                return FsError::NameTooLong {
                    path: path.to_path_buf(),
                };
            } // ERROR_FILENAME_EXCED_RANGE
            Some(32) | Some(33) | Some(1224) => {
                return FsError::Busy {
                    path: path.to_path_buf(),
                };
            } // sharing/lock violation, ERROR_USER_MAPPED_FILE
            _ => {}
        }
    }

    FsError::Io {
        path: path.to_path_buf(),
        source: error,
    }
}

/// The system error behind a failure of the Windows shell, for those about access.
#[cfg(windows)]
fn shell_code(code: i32) -> Option<io::Error> {
    let code = match code as u32 {
        // COPYENGINE_E_ACCESS_DENIED_SRC, ERROR_ACCESS_DENIED
        0x8027_0021 | 0x8007_0005 => 5,
        // COPYENGINE_E_SHARING_VIOLATION_SRC, ERROR_SHARING_VIOLATION
        0x8027_0027 | 0x8007_0020 => 32,
        _ => return None,
    };
    Some(io::Error::from_raw_os_error(code))
}

pub(crate) fn trash_error_to_fs(path: PathBuf, error: ::trash::Error) -> FsError {
    match &error {
        ::trash::Error::CouldNotAccess { .. } => FsError::PermissionDenied { path },
        #[cfg(target_os = "linux")]
        ::trash::Error::FileSystem { source, .. } => {
            map_io(&path, io::Error::new(source.kind(), source.to_string()))
        }
        #[cfg(windows)]
        ::trash::Error::Os { code, .. } if shell_code(*code).is_some() => map_io(
            &path,
            shell_code(*code).unwrap_or_else(|| io::ErrorKind::Other.into()),
        ),
        _ => FsError::Io {
            path,
            source: io::Error::other(format!("trash is not available: {error}")),
        },
    }
}

// ---------------------------------------------------------------------------------------
// Helpers shared by the operation modules
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TreeCounts {
    pub entries: u64,
    pub bytes: u64,
}

/// Count entries and bytes below `path` without following symlinks and without looping.
pub(crate) fn count_tree(path: &Path, cancel: &CancelToken) -> TreeCounts {
    #[cfg(windows)]
    {
        win_fast::count_tree_fast(path, cancel)
    }
    #[cfg(not(windows))]
    {
        let mut counts = TreeCounts::default();
        let mut visited = std::collections::HashSet::new();
        count_tree_inner(path, cancel, &mut counts, &mut visited);
        counts
    }
}

#[cfg(windows)]
fn count_same_parent_leaves(pairs: &mut [PlanPair], cancel: &CancelToken) -> bool {
    if pairs.len() <= 16 {
        return false;
    }
    let Some(parent) = pairs[0].source.parent() else {
        return false;
    };
    if !pairs.iter().all(|p| p.source.parent() == Some(parent)) {
        return false;
    }
    let Ok(entries) = cajonera_winshare::fast_fs::read_dir(parent) else {
        return false;
    };
    let mut map: std::collections::HashMap<std::ffi::OsString, (bool, bool, u64)> =
        std::collections::HashMap::with_capacity(entries.len());
    for entry in entries {
        let info = (entry.is_dir(), entry.is_reparse(), entry.size);
        map.insert(entry.name, info);
    }
    for pair in pairs {
        if cancel.is_cancelled() {
            break;
        }
        if let Some(name) = pair.source.file_name()
            && let Some(&(is_dir, is_reparse, size)) = map.get(name)
            && (!is_dir || is_reparse)
        {
            pair.entries = 1;
            pair.bytes = if is_dir { 0 } else { size };
            continue;
        }
        let counts = count_tree(&pair.source, cancel);
        pair.entries = counts.entries;
        pair.bytes = counts.bytes;
    }
    true
}

#[cfg(not(windows))]
fn count_tree_inner(
    path: &Path,
    cancel: &CancelToken,
    counts: &mut TreeCounts,
    visited: &mut std::collections::HashSet<file_id::FileId>,
) {
    if cancel.is_cancelled() {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    counts.entries += 1;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        if let Ok(id) = file_id::get_file_id(path)
            && !visited.insert(id)
        {
            return;
        }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                count_tree_inner(&entry.path(), cancel, counts, visited);
            }
        }
    } else {
        counts.bytes += meta.len();
    }
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a == b
}

/// Best-effort same-filesystem check using the file id (device / volume serial).
pub(crate) fn same_device(a: &Path, b: &Path) -> Option<bool> {
    let a = file_id::get_file_id(a).ok()?;
    let b = file_id::get_file_id(b).ok()?;
    Some(match (a, b) {
        (
            file_id::FileId::Inode { device_id: x, .. },
            file_id::FileId::Inode { device_id: y, .. },
        ) => x == y,
        (
            file_id::FileId::LowRes {
                volume_serial_number: x,
                ..
            },
            file_id::FileId::LowRes {
                volume_serial_number: y,
                ..
            },
        ) => x == y,
        (
            file_id::FileId::HighRes {
                volume_serial_number: x,
                ..
            },
            file_id::FileId::HighRes {
                volume_serial_number: y,
                ..
            },
        ) => x == y,
        _ => return None,
    })
}

fn failed_outcome(
    id: OpId,
    started: Instant,
    path: PathBuf,
    error: FsError,
    progress: &mut dyn ProgressSink,
) -> OpOutcome {
    progress.progress(OpProgress {
        id,
        phase: OpPhase::Done,
        files_done: 0,
        files_total: None,
        bytes_done: 0,
        bytes_total: None,
        current: path.clone(),
        errors: 1,
        pace: Pace::default(),
    });
    OpOutcome {
        id,
        status: OpStatus::Failed,
        files_done: 0,
        bytes_done: 0,
        errors: vec![OpError::new(path, error)],
        elapsed: started.elapsed(),
    }
}

pub(crate) fn is_cross_device(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(18) // EXDEV
    }
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(17) // ERROR_NOT_SAME_DEVICE
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Rename over an existing file where the platform supports it. On Windows a read-only
/// destination blocks the replace, so the attribute is cleared and the rename retried;
/// the destination is never deleted first.
pub(crate) fn atomic_replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::rename(from, to)
    }
    #[cfg(windows)]
    {
        // MoveFileEx replaces an existing file, but a read-only destination blocks it.
        // Clear the attribute and retry instead of deleting the destination first: if
        // the rename still fails, the old destination must survive.
        match fs::rename(from, to) {
            Ok(()) => Ok(()),
            Err(first) => {
                if let Ok(meta) = fs::symlink_metadata(to) {
                    let mut permissions = meta.permissions();
                    if permissions.readonly() {
                        // Windows-only: clears FILE_ATTRIBUTE_READONLY; see delete.rs.
                        #[allow(clippy::permissions_set_readonly_false)]
                        permissions.set_readonly(false);
                        fs::set_permissions(to, permissions)?;
                        return fs::rename(from, to);
                    }
                }
                Err(first)
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        if fs::symlink_metadata(to).is_ok() {
            fs::remove_file(to)?;
        }
        fs::rename(from, to)
    }
}

pub(crate) fn remove_file_force(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let mut permissions = meta.permissions();
            if permissions.readonly() {
                // Windows-only: clears FILE_ATTRIBUTE_READONLY; see delete.rs.
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                fs::set_permissions(path, permissions)?;
            }
        }
    }
    fs::remove_file(path)
}

/// Reserve a unique, non-existent path in `dir` for a temporary file or directory.
pub(crate) fn reserved_temp_path(dir: &Path, prefix: &str, suffix: &str) -> io::Result<PathBuf> {
    let file = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .tempfile_in(dir)?;
    let temp = file.into_temp_path();
    let path = temp.to_path_buf();
    fs::remove_file(&path)?;
    let _ = temp.keep();
    Ok(path)
}

/// Replace `target` with `source` without losing the old target if the swap fails.
///
/// The previous target is renamed to a reserved backup beside it first; on any failure
/// it is restored. On success the backup path is returned so the caller can delete it.
pub(crate) fn swap_into_place(
    source: &Path,
    target: &Path,
    prefix: &str,
    mut journal: Option<&mut Journal>,
) -> io::Result<Option<PathBuf>> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let backup = reserved_temp_path(parent, prefix, ".bak")?;
    // Record the backup before the target moves into it: a crash between the two
    // renames must not lose track of the only copy of the old target. Recovery reports
    // it but never deletes a `.bak` automatically.
    if let Some(journal) = journal.as_deref_mut() {
        journal.temp_file(&backup);
    }
    fs::rename(target, &backup)?;
    match fs::rename(source, target) {
        Ok(()) => Ok(Some(backup)),
        Err(error) => {
            if fs::rename(&backup, target).is_ok()
                && let Some(journal) = journal
            {
                journal.temp_removed(&backup);
            }
            Err(error)
        }
    }
}

/// Remove a leftover staging/backup path best effort, never following symlinks.
pub(crate) fn remove_path_best_effort(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = remove_file_force(path);
        }
        Err(_) => {}
    }
}

#[cfg(unix)]
pub(crate) fn fsync_parent(path: &Path) {
    if let Ok(dir) = fs::File::open(path) {
        let _ = dir.sync_all();
    }
}

#[cfg(not(unix))]
pub(crate) fn fsync_parent(_path: &Path) {}
