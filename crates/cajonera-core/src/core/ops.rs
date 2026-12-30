//! Filesystem operations worker: one operation at a time, cancellable, with
//! progress and conflict events routed to the UI.
//!
//! The engine in [`crate::fsops`] is synchronous. This module owns its thread, the
//! per-operation control block (cancel token + conflict answer channel) and the
//! progress sink that coalesces events into the UI channel.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use parking_lot::Mutex;

use crate::clean::CleanMode;
use crate::events::{
    ConflictBatchDecision, ConflictDecision, Destination, FsOpRequest, OpConflict, OpConflictBatch,
    OpKind, OpOutcome, OpProgress, OpStatus, UiEvent,
};
use crate::fsops::{ConflictAnswer, ConflictResolver, Journal, OpContext, ProgressSink, run};
use crate::ids::{CancelToken, OpId, PaneId};
use crate::undo::{
    ChangeLog, SystemTrash, UndoDirection, UndoOutcome, UndoStack, UndoStepId, replay,
};

use super::{Config, CoreError, Shared};

/// How long a producer waits for room in the ops queue before re-checking shutdown.
const QUEUE_POLL: Duration = Duration::from_millis(50);
/// How often a waiting conflict re-checks cancellation.
const CONFLICT_POLL: Duration = Duration::from_millis(50);

struct OpControl {
    cancel: CancelToken,
    decisions: Sender<ConflictAnswer>,
    batch_decisions: Sender<ConflictBatchDecision>,
}

/// The control blocks of the running (and queued) operations. Shared with the
/// dispatcher so CancelOp and ResolveConflict never wait behind the running job.
#[derive(Clone, Default)]
pub(crate) struct OpRegistry {
    controls: Arc<Mutex<HashMap<OpId, OpControl>>>,
}

impl OpRegistry {
    /// Cancel one operation; returns whether it was known.
    pub(crate) fn cancel(&self, id: OpId) -> bool {
        let token = self.controls.lock().get(&id).map(|op| op.cancel.clone());
        match token {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// Answer one pending conflict; returns whether the operation is waiting.
    pub(crate) fn resolve(&self, id: OpId, decision: ConflictDecision, apply_to_all: bool) -> bool {
        let sender = self.controls.lock().get(&id).map(|op| op.decisions.clone());
        match sender {
            Some(sender) => sender
                .try_send(ConflictAnswer {
                    decision,
                    apply_to_all,
                })
                .is_ok(),
            None => false,
        }
    }

    /// Answer one pending pre-scan conflict batch; returns whether the operation is waiting.
    pub(crate) fn resolve_batch(&self, id: OpId, decision: ConflictBatchDecision) -> bool {
        let sender = self
            .controls
            .lock()
            .get(&id)
            .map(|op| op.batch_decisions.clone());
        match sender {
            Some(sender) => sender.try_send(decision).is_ok(),
            None => false,
        }
    }

    /// Cancel every operation (shutdown).
    pub(crate) fn cancel_all(&self) {
        let tokens: Vec<CancelToken> = self
            .controls
            .lock()
            .values()
            .map(|op| op.cancel.clone())
            .collect();
        for token in tokens {
            token.cancel();
        }
    }
}

enum OpsJob {
    Run {
        id: OpId,
        request: FsOpRequest,
    },
    SaveClipboardImage {
        id: OpId,
        directory: PathBuf,
        stem: String,
        png: Vec<u8>,
    },
    ExtractArchive {
        id: OpId,
        request: crate::archive::ExtractRequest,
    },
    CompressArchive {
        id: OpId,
        request: crate::archive::CompressRequest,
    },
    Clean {
        id: OpId,
        targets: Vec<PathBuf>,
        mode: CleanMode,
    },
    Undo {
        id: OpId,
        direction: UndoDirection,
        step: UndoStepId,
    },
    ForgetUndo(UndoStepId),
}

/// Front-end of the operations worker.
pub(crate) struct OpsWorker {
    queue: Sender<OpsJob>,
    registry: OpRegistry,
}

impl OpsWorker {
    pub(crate) fn start(
        config: &Config,
        shared: Arc<Shared>,
    ) -> Result<(Self, JoinHandle<()>), CoreError> {
        let (queue, jobs) = bounded::<OpsJob>(16);
        let registry = OpRegistry::default();
        let worker_registry = registry.clone();
        let state_dir = config.state_dir.clone();
        let handle = std::thread::Builder::new()
            .name("cajonera-ops".to_owned())
            .spawn(move || ops_worker(jobs, shared, worker_registry, state_dir))?;
        Ok((Self { queue, registry }, handle))
    }

    pub(crate) fn registry(&self) -> OpRegistry {
        self.registry.clone()
    }

    /// Queue one operation. A full queue applies backpressure to the dispatcher, not
    /// to the UI thread.
    pub(crate) fn run(&self, shared: &Shared, id: OpId, request: FsOpRequest) {
        self.enqueue(shared, OpsJob::Run { id, request });
    }

    /// Queue saving clipboard PNG bytes into `directory` under a collision-free name.
    pub(crate) fn save_clipboard_image(
        &self,
        shared: &Shared,
        id: OpId,
        directory: PathBuf,
        stem: String,
        png: Vec<u8>,
    ) {
        self.enqueue(
            shared,
            OpsJob::SaveClipboardImage {
                id,
                directory,
                stem,
                png,
            },
        );
    }

    pub(crate) fn extract_archive(
        &self,
        shared: &Shared,
        id: OpId,
        request: crate::archive::ExtractRequest,
    ) {
        self.enqueue(shared, OpsJob::ExtractArchive { id, request });
    }

    pub(crate) fn compress_archive(
        &self,
        shared: &Shared,
        id: OpId,
        request: crate::archive::CompressRequest,
    ) {
        self.enqueue(shared, OpsJob::CompressArchive { id, request });
    }

    /// Queue a Smart Clean operation that collects non-symlink children off the UI
    /// thread and executes cleanup through `fsops`.
    pub(crate) fn clean(&self, shared: &Shared, id: OpId, targets: Vec<PathBuf>, mode: CleanMode) {
        self.enqueue(shared, OpsJob::Clean { id, targets, mode });
    }

    /// Queue one undo or redo. It waits its turn like any operation, so it never runs while
    /// another one is changing the same entries.
    pub(crate) fn undo(
        &self,
        shared: &Shared,
        id: OpId,
        direction: UndoDirection,
        step: UndoStepId,
    ) {
        self.enqueue(
            shared,
            OpsJob::Undo {
                id,
                direction,
                step,
            },
        );
    }

    pub(crate) fn forget_undo(&self, shared: &Shared, step: UndoStepId) {
        self.enqueue(shared, OpsJob::ForgetUndo(step));
    }

    fn enqueue(&self, shared: &Shared, mut job: OpsJob) {
        loop {
            match self.queue.send_timeout(job, QUEUE_POLL) {
                Ok(()) => return,
                Err(crossbeam_channel::SendTimeoutError::Timeout(returned)) => {
                    if shared.cancelled() {
                        return;
                    }
                    job = returned;
                }
                Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => return,
            }
        }
    }
}

/// Open a file with the desktop default application, on a thread of its own: the desktop
/// may ask the user to pick an application, and that wait must not hold the operations
/// queue. The thread is detached, so closing Cajonera does not wait for it either.
///
/// What leads to a folder goes back to `pane` instead of to the system's file manager.
pub(crate) fn open_with_default(
    shared: &Arc<Shared>,
    pane: PaneId,
    path: PathBuf,
    folders_only: bool,
) {
    let answer = Arc::clone(shared);
    launch(shared, path, move |path| {
        if let Some(path) = crate::desktop::folder_behind(path) {
            answer.send(UiEvent::OpenFolder { pane, path });
            Ok(())
        } else if folders_only {
            Ok(())
        } else {
            crate::desktop::open_path(path)
        }
    })
}

/// Run a punctual elevated retry via `pkexec` on its own thread so waiting on the polkit
/// prompt never blocks the UI or the normal operations queue.
pub(crate) fn run_admin(
    shared: &Arc<Shared>,
    id: OpId,
    request: crate::fsops::admin::AdminRequest,
) {
    let worker_shared = Arc::clone(shared);
    let spawned = std::thread::Builder::new()
        .name("cajonera-admin".to_owned())
        .spawn(move || {
            let result = crate::fsops::admin::invoke_pkexec(&request);
            worker_shared.entries_changed(request.items.iter().flat_map(|op| op.paths()));
            worker_shared.send(UiEvent::AdminOpFinished { id, result });
        });
    if let Err(error) = spawned {
        shared.send(UiEvent::AdminOpFinished {
            id,
            result: Err(crate::fsops::admin::AdminInvokeError::Spawn(
                error.to_string(),
            )),
        });
    }
}

/// Extract a single file from an archive into the managed cache and open it with the OS
/// default application on a detached thread (never blocking the UI or ops queue).
pub(crate) fn open_archive_entry(
    shared: &Arc<Shared>,
    archive: PathBuf,
    inner: PathBuf,
    cache_dir: Option<PathBuf>,
) {
    let worker_shared = Arc::clone(shared);
    let label = inner.display().to_string();
    let thread_label = label.clone();
    let spawned = std::thread::Builder::new()
        .name("cajonera-open-archive".to_owned())
        .spawn(move || {
            let cache_root =
                cache_dir.unwrap_or_else(|| std::env::temp_dir().join("cajonera-cache"));
            match crate::archive::extract_entry_to_cache(&archive, &inner, &cache_root, &|| {
                worker_shared.cancelled()
            }) {
                Ok(extracted) => {
                    if let Err(error) = crate::desktop::open_path(&extracted) {
                        open_failed(&worker_shared, &thread_label, &error);
                    }
                }
                Err(error) => {
                    worker_shared.try_send(UiEvent::Toast(crate::events::Toast {
                        level: crate::events::ToastLevel::Error,
                        message: format!("could not open {thread_label}: {error}"),
                    }));
                }
            }
        });
    if let Err(error) = spawned {
        open_failed(shared, &label, &error);
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn finder(shared: &Arc<Shared>, reveal: Option<PathBuf>) {
    if let Some(path) = reveal {
        launch(shared, path, |path| {
            if !path.is_absolute() {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            run_finder(
                std::process::Command::new("/usr/bin/open")
                    .arg("-R")
                    .arg(path),
            )
        });
    } else {
        launch(shared, "Trash".into(), |_| {
            let home = crate::platform::home_dir();
            open_mac_trash(home.as_deref(), run_finder)
        });
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn open_full_disk_access_settings(shared: &Arc<Shared>) {
    const URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";
    launch(shared, "System Settings".into(), |_| {
        run_finder(std::process::Command::new("/usr/bin/open").arg(URL))
    });
}

#[cfg(target_os = "macos")]
fn run_finder(command: &mut std::process::Command) -> std::io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(std::io::Error::other(format!(
        "Finder ({}): {}",
        output.status,
        reason.trim()
    )))
}

#[cfg(any(target_os = "macos", test))]
fn open_mac_trash(
    home: Option<&std::path::Path>,
    mut run: impl FnMut(&mut std::process::Command) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::process::Command;
    // Launch Services does not always have a handler for trash://.
    if let Some(home) = home.filter(|p| p.is_absolute())
        && run(Command::new("/usr/bin/open")
            .args(["-b", "com.apple.finder"])
            .arg(home.join(".Trash")))
        .is_ok()
    {
        return Ok(());
    }
    // Ask Finder for its logical Trash even if the user's folder is absent.
    // The script is constant. No user path is interpreted as AppleScript.
    run(Command::new("/usr/bin/osascript").args([
        "-e",
        r#"tell application "Finder" to open trash"#,
        "-e",
        r#"tell application "Finder" to activate"#,
    ]))
}

#[test]
fn mac_trash_uses_a_single_path_argument_and_only_falls_back_on_failure() {
    use std::{ffi::OsStr, io, path::Path};
    let home = Path::new(if cfg!(windows) {
        "C:/Users/Test Name"
    } else {
        "/Users/Test Name"
    });
    let mut calls = 0;
    open_mac_trash(Some(home), |cmd| {
        calls += 1;
        assert_eq!(cmd.get_program(), OsStr::new("/usr/bin/open"));
        assert_eq!(cmd.get_args().last(), Some(home.join(".Trash").as_os_str()));
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
    let mut programs = Vec::new();
    let error = open_mac_trash(Some(home), |cmd| {
        programs.push(cmd.get_program().to_owned());
        Err(io::Error::other("denied"))
    })
    .unwrap_err();
    assert_eq!(
        programs,
        [
            OsStr::new("/usr/bin/open"),
            OsStr::new("/usr/bin/osascript")
        ]
    );
    assert_eq!(error.to_string(), "denied");
}

fn launch(
    shared: &Arc<Shared>,
    path: PathBuf,
    open: impl FnOnce(&std::path::Path) -> std::io::Result<()> + Send + 'static,
) {
    let worker_shared = Arc::clone(shared);
    let name = path.display().to_string();
    let spawned = std::thread::Builder::new()
        .name("cajonera-open".to_owned())
        .spawn(move || {
            if let Err(error) = open(&path) {
                open_failed(&worker_shared, &path.display().to_string(), &error);
            }
        });
    if let Err(error) = spawned {
        open_failed(shared, &name, &error);
    }
}

fn open_failed(shared: &Shared, name: &str, error: &std::io::Error) {
    shared.try_send(UiEvent::Toast(crate::events::Toast {
        level: crate::events::ToastLevel::Error,
        message: format!("could not open {name}: {error}"),
    }));
}

/// The undo history and the Trash it restores from. They live as long as the worker.
#[derive(Default)]
struct UndoState {
    stack: UndoStack,
    bin: SystemTrash,
}

impl UndoState {
    /// Remember what an operation changed, before its OpFinished is sent.
    fn record(&mut self, shared: &Shared, kind: OpKind, outcome: &OpOutcome, changes: ChangeLog) {
        if self
            .stack
            .record(outcome.id, kind, changes, outcome.files_done > 0)
        {
            shared.send(UiEvent::UndoHistory(self.stack.view()));
        }
    }
}

fn ops_worker(
    jobs: Receiver<OpsJob>,
    shared: Arc<Shared>,
    registry: OpRegistry,
    state_dir: Option<PathBuf>,
) {
    let mut undo = UndoState::default();
    let state_dir = state_dir.as_deref();
    while let Ok(job) = jobs.recv() {
        if shared.cancelled() {
            break;
        }
        match job {
            OpsJob::Run { id, request } => {
                let kind = request.kind;
                let paths = requested_paths(&request);
                run_op(&shared, &registry, state_dir, &mut undo, id, kind, |ctx| {
                    run(request, ctx)
                });
                shared.entries_changed(paths.iter().map(PathBuf::as_path));
            }
            OpsJob::SaveClipboardImage {
                id,
                directory,
                stem,
                png,
            } => {
                let bin = &mut undo.bin;
                let (outcome, saved, changes) =
                    with_context(&shared, &registry, state_dir, id, bin, |ctx| {
                        let (outcome, saved) =
                            crate::fsops::save_clipboard_image(&directory, &stem, &png, ctx);
                        (outcome, saved, std::mem::take(&mut ctx.changes))
                    });
                undo.record(&shared, OpKind::CreateFile, &outcome, changes);
                if let Some(path) = saved {
                    shared.entries_changed([path.as_path()]);
                    shared.send(UiEvent::ClipboardImageSaved { id, path });
                }
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::ExtractArchive { id, request } => {
                let outcome =
                    with_context(&shared, &registry, state_dir, id, &mut undo.bin, |ctx| {
                        crate::archive::extract(request, ctx)
                    });
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::CompressArchive { id, request } => {
                let outcome =
                    with_context(&shared, &registry, state_dir, id, &mut undo.bin, |ctx| {
                        crate::archive::compress(request, ctx)
                    });
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::Clean { id, targets, mode } => {
                let kind = match mode {
                    CleanMode::MoveToTrash => OpKind::Trash,
                    CleanMode::PermanentDelete => OpKind::Delete,
                };
                run_op(&shared, &registry, state_dir, &mut undo, id, kind, |ctx| {
                    run_clean(&targets, mode, ctx)
                });
                shared.entries_changed(targets.iter().map(PathBuf::as_path));
            }
            OpsJob::Undo {
                id,
                direction,
                step,
            } => run_undo(
                &shared, &registry, state_dir, &mut undo, id, direction, step,
            ),
            OpsJob::ForgetUndo(step) => {
                if undo.stack.forget(step) {
                    shared.send(UiEvent::UndoHistory(undo.stack.view()));
                }
            }
        }
    }
}

/// Run one operation and remember it for undo. Every operation goes through here, so no
/// sender has to do anything for its work to be undoable.
fn run_op(
    shared: &Arc<Shared>,
    registry: &OpRegistry,
    state_dir: Option<&Path>,
    undo: &mut UndoState,
    id: OpId,
    kind: OpKind,
    work: impl FnOnce(&mut OpContext<'_>) -> OpOutcome,
) {
    let bin = &mut undo.bin;
    let (outcome, changes) = with_context(shared, registry, state_dir, id, bin, |ctx| {
        let outcome = work(ctx);
        (outcome, std::mem::take(&mut ctx.changes))
    });
    items_moved(shared, &changes.items, false);
    items_changed(shared, &changes.items);
    undo.record(shared, kind, &outcome, changes);
    shared.send(UiEvent::OpFinished(outcome));
}

/// The entries a request names, as sources and as targets. The change log holds what
/// really happened, but not everything: a merge or a permanent delete can leave no trace.
fn requested_paths(request: &FsOpRequest) -> Vec<PathBuf> {
    let mut paths = request.sources.clone();
    match &request.destination {
        Destination::IntoDir(dir) => paths.extend(
            request
                .sources
                .iter()
                .filter_map(|source| Some(dir.join(source.file_name()?))),
        ),
        Destination::Replace(path) => paths.push(path.clone()),
        Destination::Targets(targets) => paths.extend(targets.iter().cloned()),
    }
    paths
}

/// Tell the PC index what an operation, an undo or a redo did.
fn items_changed(shared: &Shared, items: &[crate::undo::ChangeItem]) {
    shared.entries_changed(items.iter().flat_map(crate::undo::ChangeItem::paths));
}

/// Tell the UI where the renamed or moved `items` went, or came back to when `undone`.
fn items_moved(shared: &Shared, items: &[crate::undo::ChangeItem], undone: bool) {
    let send = |mut moves: Vec<(PathBuf, PathBuf)>, event: fn(_) -> UiEvent| {
        if undone {
            for (from, to) in &mut moves {
                std::mem::swap(from, to);
            }
        }
        if !moves.is_empty() {
            shared.send(event(moves));
        }
    };
    send(crate::undo::moved_folders(items), UiEvent::FoldersMoved);
    send(crate::undo::moved_files(items), UiEvent::FilesMoved);
}

fn run_clean(targets: &[PathBuf], mode: CleanMode, ctx: &mut OpContext<'_>) -> OpOutcome {
    crate::clean::run_clean_op(targets, mode, ctx).unwrap_or_else(|| OpOutcome {
        id: ctx.id,
        status: if ctx.cancel.is_cancelled() {
            OpStatus::Cancelled
        } else {
            OpStatus::Completed
        },
        files_done: 0,
        bytes_done: 0,
        errors: Vec::new(),
        elapsed: Duration::ZERO,
    })
}

fn run_undo(
    shared: &Arc<Shared>,
    registry: &OpRegistry,
    state_dir: Option<&Path>,
    undo: &mut UndoState,
    id: OpId,
    direction: UndoDirection,
    step: UndoStepId,
) {
    let Some(step) = undo.stack.take(direction, step) else {
        shared.send(UiEvent::UndoFinished(UndoOutcome {
            id,
            direction,
            step: None,
            status: OpStatus::Failed,
            done: 0,
            refused: 0,
            problems: Vec::new(),
        }));
        return;
    };
    let replayed = with_context(shared, registry, state_dir, id, &mut undo.bin, |ctx| {
        replay(step, direction, ctx)
    });
    let outcome = replayed.outcome.clone();
    if let Some(done) = &replayed.done {
        items_moved(shared, &done.items, direction == UndoDirection::Undo);
        items_changed(shared, &done.items);
    }
    undo.stack.settle(direction, replayed);
    shared.send(UiEvent::UndoHistory(undo.stack.view()));
    shared.send(UiEvent::UndoFinished(outcome));
}

/// Give `work` the control block, journal, conflict bridge and progress of one operation.
fn with_context<T>(
    shared: &Arc<Shared>,
    registry: &OpRegistry,
    state_dir: Option<&Path>,
    id: OpId,
    bin: &mut SystemTrash,
    work: impl FnOnce(&mut OpContext<'_>) -> T,
) -> T {
    let cancel = CancelToken::default();
    let (decisions_tx, decisions_rx) = bounded(4);
    let (batch_decisions_tx, batch_decisions_rx) = bounded(2);
    registry.controls.lock().insert(
        id,
        OpControl {
            cancel: cancel.clone(),
            decisions: decisions_tx,
            batch_decisions: batch_decisions_tx,
        },
    );

    let mut resolver = UiResolver {
        shared,
        decisions: decisions_rx,
        batch_decisions: batch_decisions_rx,
    };
    let mut progress = UiProgress { shared };
    // Journaling is best effort: an unwritable state directory must never block the
    // operation the user asked for.
    let mut journal = state_dir.and_then(|dir| match Journal::open(dir, id) {
        Ok(journal) => Some(journal),
        Err(error) => {
            tracing::warn!(
                %error,
                state_dir = %dir.display(),
                "could not open the operation journal; the operation continues without one"
            );
            None
        }
    });

    let result = {
        let mut ctx = OpContext::new(id, cancel, &mut resolver, &mut progress).with_bin(bin);
        if let Some(journal) = journal.as_mut() {
            ctx = ctx.with_journal(journal);
        }
        work(&mut ctx)
    };

    registry.controls.lock().remove(&id);
    // A finished operation with nothing left to recover should not leave a journal
    // behind; an interrupted one (or one whose temps survived) keeps it for recovery.
    if let Some(journal) = journal
        && let Err(error) = journal.discard_if_settled()
    {
        tracing::debug!(%error, "could not prune the operation journal");
    }
    result
}

/// Shows the conflict dialog and waits for the answer, cancellably.
struct UiResolver<'a> {
    shared: &'a Arc<Shared>,
    decisions: Receiver<ConflictAnswer>,
    batch_decisions: Receiver<ConflictBatchDecision>,
}

impl ConflictResolver for UiResolver<'_> {
    fn decide(&mut self, conflict: &OpConflict, cancel: &CancelToken) -> ConflictAnswer {
        let give_up = || ConflictAnswer {
            decision: ConflictDecision::Cancel,
            apply_to_all: false,
        };
        if cancel.is_cancelled() || self.shared.cancelled() {
            return give_up();
        }
        if !self.shared.send(UiEvent::OpConflict(conflict.clone())) {
            return give_up();
        }
        loop {
            match self.decisions.recv_timeout(CONFLICT_POLL) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() || self.shared.cancelled() {
                        return give_up();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return give_up(),
            }
        }
    }

    fn decide_batch(
        &mut self,
        batch: &OpConflictBatch,
        cancel: &CancelToken,
    ) -> ConflictBatchDecision {
        if cancel.is_cancelled() || self.shared.cancelled() {
            return ConflictBatchDecision::Cancel;
        }
        if !self.shared.send(UiEvent::OpConflictBatch(batch.clone())) {
            return ConflictBatchDecision::Cancel;
        }
        loop {
            match self.batch_decisions.recv_timeout(CONFLICT_POLL) {
                Ok(decision) => return decision,
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() || self.shared.cancelled() {
                        return ConflictBatchDecision::Cancel;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return ConflictBatchDecision::Cancel,
            }
        }
    }
}

/// Coalesced progress: dropped when the UI channel is full instead of slowing the op.
struct UiProgress<'a> {
    shared: &'a Arc<Shared>,
}

impl ProgressSink for UiProgress<'_> {
    fn progress(&mut self, progress: OpProgress) {
        self.shared.try_send(UiEvent::OpProgress(progress));
    }
}
