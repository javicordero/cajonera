//! Filesystem operations worker: one operation at a time, cancellable, with
//! progress and conflict events routed to the UI.
//!
//! The engine in [`crate::fsops`] is synchronous. This module owns its thread, the
//! per-operation control block (cancel token + conflict answer channel) and the
//! progress sink that coalesces events into the UI channel.
//!
//! An operation that waits for an unplugged disk steps aside: it gives its turn back and a
//! new thread serves the queue, so the operations behind it go on. When the disk returns it
//! asks for a turn again, before anything queued later, so there is never more than one
//! operation at work. Those that need the same disk wait as well instead of failing.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, after, bounded, never, select};
use parking_lot::{Condvar, Mutex};

use crate::clean::CleanMode;
use crate::events::{
    ConflictBatchDecision, ConflictDecision, Destination, FsOpRequest, OpConflict, OpConflictBatch,
    OpKind, OpOutcome, OpProgress, OpStatus, OpWaiting, UiEvent,
};
use crate::fsops::{
    ConflictAnswer, ConflictResolver, Devices, Journal, OpContext, ProgressSink, WaitEnd, run,
};
use crate::ids::{CancelToken, OpId, PaneId};
use crate::mounts::{Place, Presence};
use crate::undo::{
    ChangeLog, SystemTrash, UndoDirection, UndoOutcome, UndoStack, UndoStepId, replay,
};

use super::{Config, CoreError, Shared};

/// How long a producer waits for room in the ops queue before re-checking shutdown.
const QUEUE_POLL: Duration = Duration::from_millis(50);
/// How often a waiting conflict re-checks cancellation.
const CONFLICT_POLL: Duration = Duration::from_millis(50);
/// How often a waiting operation asks whether its disk is back, and its share.
const DISK_CHECK: Duration = Duration::from_millis(if cfg!(test) { 40 } else { 2000 });
const SHARE_CHECK: Duration = Duration::from_secs(5);
/// How long a volume has to answer before it counts as away.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long closing waits for the operations it cancelled. One stuck inside the system, on
/// a share that does not answer, cannot be interrupted and must not hold the application.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

struct OpControl {
    cancel: CancelToken,
    decisions: Sender<ConflictAnswer>,
    batch_decisions: Sender<ConflictBatchDecision>,
    /// Ends a wait for a device. Never `Back`.
    wait_ends: Sender<WaitEnd>,
}

impl OpControl {
    fn cancel(&self) {
        self.cancel.cancel();
        let _ = self.wait_ends.try_send(WaitEnd::Cancel);
    }
}

/// The control blocks of the running (and queued) operations. Shared with the
/// dispatcher so CancelOp and ResolveConflict never wait behind the running job.
#[derive(Clone, Default)]
pub(crate) struct OpRegistry {
    controls: Arc<Mutex<HashMap<OpId, OpControl>>>,
    /// The operations waiting for a volume, and which one.
    away: Arc<Mutex<HashMap<OpId, Place>>>,
}

impl OpRegistry {
    /// Cancel one operation; returns whether it was known.
    pub(crate) fn cancel(&self, id: OpId) -> bool {
        match self.controls.lock().get(&id) {
            Some(op) => {
                op.cancel();
                true
            }
            None => false,
        }
    }

    /// Finish an operation that waits for a device, leaving the rest pending; returns
    /// whether it was waiting.
    pub(crate) fn finish_waiting(&self, id: OpId) -> bool {
        self.away.lock().contains_key(&id)
            && self
                .controls
                .lock()
                .get(&id)
                .is_some_and(|op| op.wait_ends.try_send(WaitEnd::Skip).is_ok())
    }

    /// A volume this request needs and that another operation is waiting for.
    fn away_for(&self, request: &FsOpRequest) -> Option<Place> {
        if !crate::fsops::waits(request.kind) {
            return None;
        }
        let away = self.away.lock();
        away.values()
            .find(|place| crate::fsops::uses(request, place))
            .cloned()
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
        self.controls.lock().values().for_each(OpControl::cancel);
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
    lines: Lines,
}

impl OpsWorker {
    pub(crate) fn start(config: &Config, shared: Arc<Shared>) -> Result<Self, CoreError> {
        let (queue, jobs) = bounded::<OpsJob>(16);
        let registry = OpRegistry::default();
        let lines = Lines::default();
        spawn_line(Arc::new(Queue {
            jobs,
            shared,
            registry: registry.clone(),
            state_dir: config.state_dir.clone(),
            history: Mutex::default(),
            bin: Mutex::default(),
            turn: Turn::default(),
            lines: lines.clone(),
        }))?;
        Ok(Self {
            queue,
            registry,
            lines,
        })
    }

    pub(crate) fn registry(&self) -> OpRegistry {
        self.registry.clone()
    }

    /// The threads of the operations, to wait for them when closing.
    pub(crate) fn lines(&self) -> Lines {
        self.lines.clone()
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
            let cancel = || worker_shared.cancelled();
            let mut asker = super::UiPasswordAsker {
                shared: &worker_shared,
                alive: &|| !worker_shared.cancelled(),
            };
            let opened = crate::archive::password::with_password(
                &mut asker,
                &archive,
                worker_shared.passwords.remembered(&archive),
                |password| {
                    crate::archive::extract_entry_to_cache_with(
                        &archive,
                        &inner,
                        &cache_root,
                        password,
                        &cancel,
                    )
                },
            );
            match opened {
                Ok(extracted) => {
                    if let Err(error) = crate::desktop::open_path(&extracted) {
                        open_failed(&worker_shared, &thread_label, &error);
                    }
                }
                Err(crate::FsError::PasswordRequired { .. }) => {}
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

/// Unlock a Secret Folder into `pane`'s session on its own thread
/// (PBKDF2 must not stall the dispatcher), confirm the vault root in
/// the metadata database, and register the session.
pub(crate) fn secret_unlock(
    shared: &Arc<Shared>,
    pane: PaneId,
    key_path: std::path::PathBuf,
    root: PathBuf,
    password: crate::events::SecretPassword,
) {
    let worker_shared = Arc::clone(shared);
    let request = Arc::new(());
    shared
        .secret_unlocks
        .lock()
        .insert(pane, Arc::clone(&request));
    let spawned = std::thread::Builder::new()
        .name("cajonera-secret-unlock".to_owned())
        .spawn(move || {
            let outcome =
                crate::secret::unlock_session(&key_path, &password.0).and_then(|session| {
                    let db = session.database().ok_or_else(|| {
                        crate::secret::SecretError("metadata unavailable".to_owned())
                    })?;
                    let fp = session.key_fingerprint().ok_or_else(|| {
                        crate::secret::SecretError("metadata unavailable".to_owned())
                    })?;
                    match crate::secret::locate_vault(&db, &fp, &root)? {
                        Some(_) => Ok(session),
                        None => Err(crate::secret::SecretError(
                            "This folder is not a Secret Folder.".to_owned(),
                        )),
                    }
                });
            match outcome {
                Ok(session) => {
                    let inner = Arc::new(Mutex::new(crate::secret::SecretInner::new(
                        session,
                        root.clone(),
                    )));
                    // The tab may have closed during the key derivation. Holding the
                    // lock until the session is in makes closing it see one or the other.
                    let mut unlocks = worker_shared.secret_unlocks.lock();
                    if !unlocks
                        .get(&pane)
                        .is_some_and(|current| Arc::ptr_eq(current, &request))
                    {
                        drop(unlocks);
                        inner.lock().lock_and_clean();
                        return;
                    }
                    unlocks.remove(&pane);
                    let old = worker_shared
                        .secret_sessions
                        .lock()
                        .insert(pane, Arc::clone(&inner));
                    drop(unlocks);
                    if let Some(old) = old {
                        old.lock().lock_and_clean();
                    }
                    worker_shared.send(UiEvent::SecretUnlocked { pane });
                }
                Err(error) => {
                    worker_shared.send(UiEvent::SecretUnlockFailed {
                        pane,
                        message: error.to_string(),
                    });
                }
            }
        });
    if let Err(error) = spawned {
        shared.send(UiEvent::SecretUnlockFailed {
            pane,
            message: format!("could not start unlock: {error}"),
        });
    }
}

/// First-time Cajonera encryption setup on its own thread.
pub(crate) fn secret_setup(
    shared: &Arc<Shared>,
    key_path: std::path::PathBuf,
    password: crate::events::SecretPassword,
) {
    let worker_shared = Arc::clone(shared);
    let spawned = std::thread::Builder::new()
        .name("cajonera-secret-setup".to_owned())
        .spawn(move || {
            let (ok, message) = match crate::secret::set_up(&key_path, &password.0) {
                Ok(_) => (true, "Cajonera encryption is ready.".to_string()),
                Err(error) => (false, error.to_string()),
            };
            worker_shared.send(UiEvent::SecretSetupDone { ok, message });
        });
    if let Err(error) = spawned {
        shared.send(UiEvent::SecretSetupDone {
            ok: false,
            message: format!("could not start setup: {error}"),
        });
    }
}

/// Decrypt one vault file into the pane session's protected cache on
/// its own thread; unless `preview`, also open it with the desktop
/// default application (the archive-entry precedent).
#[allow(clippy::too_many_arguments)]
pub(crate) fn secret_open_entry(
    shared: &Arc<Shared>,
    pane: PaneId,
    session: Arc<Mutex<crate::secret::SecretInner>>,
    cache_root: PathBuf,
    original: PathBuf,
    preview: bool,
    app: Option<crate::events::SecretAppChoice>,
    config_home: Option<PathBuf>,
) {
    let worker_shared = Arc::clone(shared);
    let label = original.display().to_string();
    let thread_label = label.clone();
    let spawned = std::thread::Builder::new()
        .name("cajonera-open-secret".to_owned())
        .spawn(move || {
            let result = {
                let mut inner = session.lock();
                crate::secret::open_entry(&mut inner, &cache_root, &original)
            };
            match result {
                Ok(path) => {
                    worker_shared.send(UiEvent::SecretEntryReady {
                        pane,
                        path: path.clone(),
                        original: original.clone(),
                        preview,
                    });
                    if preview {
                        // Preview consumes the cache path itself.
                    } else if let Some(choice) = &app {
                        // Open With: launch the chosen application with
                        // the verified cache file only — never the
                        // encrypted source path.
                        if let Err(error) = launch_secret_app(&path, choice, config_home.as_deref())
                        {
                            worker_shared.send(UiEvent::SecretEntryFailed {
                                pane,
                                message: format!("could not open {thread_label}: {error}"),
                            });
                        }
                    } else if let Err(error) = crate::desktop::open_path(&path) {
                        worker_shared.send(UiEvent::SecretEntryFailed {
                            pane,
                            message: format!("could not open {thread_label}: {error}"),
                        });
                    }
                }
                Err(error) => {
                    worker_shared.send(UiEvent::SecretEntryFailed {
                        pane,
                        message: format!("could not open {thread_label}: {error}"),
                    });
                }
            }
        });
    if let Err(error) = spawned {
        shared.send(UiEvent::SecretEntryFailed {
            pane,
            message: format!("could not open {label}: {error}"),
        });
    }
}

/// Launch the application chosen in a Secret Folder's Open With
/// chooser on an already-verified cache file. On Unix this is the
/// same discovery/launch path normal files use
/// (`DesktopApps` + `launch_entry`, `mimeapps` for a remembered
/// default); on Windows the system Open With dialog runs on the
/// cache file (the platform's chosen application included).
fn launch_secret_app(
    cache_path: &std::path::Path,
    choice: &crate::events::SecretAppChoice,
    config_home: Option<&std::path::Path>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = config_home;
        crate::properties::windows_open_with(cache_path, choice.set_default)
            .map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let apps = crate::desktop::DesktopApps::load();
        let entry = apps
            .by_id(&choice.desktop_id)
            .cloned()
            .ok_or_else(|| format!("{}: application is no longer installed", choice.desktop_id))?;
        if choice.set_default
            && let Some(config_home) = config_home
        {
            crate::desktop::mimeapps::set_default_application(
                &choice.mime,
                entry.desktop_id(),
                config_home,
            )
            .map_err(|error| error.to_string())?;
        }
        let uri = secret_file_uri(cache_path);
        let argv = apps
            .entry_argv(&entry, &[&uri])
            .map_err(|error| error.to_string())?;
        crate::desktop::launch_entry(&entry, &argv).map_err(|error| error.to_string())?;
        Ok(())
    }
}

/// Absolute `file://` URI with percent-encoding (same rule as the
/// shell's Open With launcher).
#[cfg(not(windows))]
fn secret_file_uri(path: &std::path::Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.to_string_lossy();
    let mut uri = String::from("file://");
    for byte in text.bytes() {
        match byte {
            b'/' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(byte as char)
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

/// Permanent in-place encrypt/decrypt of one folder on its own
/// thread, with progress events and the dispatcher's cancel token.
#[allow(clippy::too_many_arguments)]
pub(crate) fn secret_folder_op(
    shared: &Arc<Shared>,
    op: OpId,
    encrypt: bool,
    key_path: std::path::PathBuf,
    path: PathBuf,
    password: crate::events::SecretPassword,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) {
    let worker_shared = Arc::clone(shared);
    let thread_path = path.clone();
    let spawned = std::thread::Builder::new()
        .name("cajonera-secret-op".to_owned())
        .spawn(move || {
            let progress_shared = Arc::clone(&worker_shared);
            let progress = move |current: u64, total: u64, p: &std::path::Path| {
                progress_shared.try_send(UiEvent::SecretOpProgress {
                    op,
                    current,
                    total,
                    path: p.to_path_buf(),
                });
            };
            let cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
            let result = if encrypt {
                crate::secret::encrypt_folder_with_key(
                    &key_path,
                    &password.0,
                    &thread_path,
                    progress,
                    Arc::clone(&cancel),
                )
            } else {
                crate::secret::decrypt_folder_with_key(
                    &key_path,
                    &password.0,
                    &thread_path,
                    progress,
                    Arc::clone(&cancel),
                )
            };
            worker_shared.secret_cancels.lock().remove(&op);
            let (success, message) = match &result {
                Ok(res) if res.failed_files.is_empty() && !cancelled() => (
                    true,
                    format!(
                        "{} {} file(s).",
                        if encrypt { "Encrypted" } else { "Decrypted" },
                        res.processed_files
                    ),
                ),
                Ok(res) => (
                    false,
                    format!(
                        "{} of {} file(s) were not processed ({} failed). \
                         The folder is left in a recoverable partial state; \
                         run the operation again to finish.",
                        res.processed_files,
                        res.total_files,
                        res.failed_files.len()
                    ),
                ),
                Err(error) => (false, error.to_string()),
            };
            if success {
                worker_shared.entries_changed([thread_path.as_path()]);
            }
            worker_shared.send(UiEvent::SecretOpFinished {
                op,
                path: thread_path.clone(),
                encrypt,
                success,
                message,
            });
            if !encrypt && success {
                worker_shared.send(UiEvent::SecretVaultDecrypted { root: thread_path });
            }
        });
    if let Err(error) = spawned {
        shared.secret_cancels.lock().remove(&op);
        shared.send(UiEvent::SecretOpFinished {
            op,
            path,
            encrypt,
            success: false,
            message: format!("could not start operation: {error}"),
        });
    }
}

/// The same limit as an ordinary recursive search.
const MAX_SECRET_HITS: usize = 10_000;

/// Recursive original-name search inside an unlocked Secret Folder,
/// streamed as ordinary search batches over synthetic vault paths.
#[allow(clippy::too_many_arguments)]
pub(crate) fn secret_search(
    shared: &Arc<Shared>,
    pane: PaneId,
    session: Arc<Mutex<crate::secret::SecretInner>>,
    id: crate::ids::SearchId,
    generation: crate::ids::Generation,
    root: PathBuf,
    query: String,
) {
    let cancel = Arc::new(AtomicBool::new(false));
    let previous = shared
        .secret_searches
        .lock()
        .insert(pane, (id, Arc::clone(&cancel)));
    if let Some((_, previous)) = previous {
        previous.store(true, Ordering::Relaxed);
    }
    let worker_shared = Arc::clone(shared);
    let thread_root = root.clone();
    let spawned = std::thread::Builder::new()
        .name("cajonera-secret-search".to_owned())
        .spawn(move || {
            let done = |outcome| {
                worker_shared.send(UiEvent::SearchDone {
                    id,
                    generation,
                    outcome,
                });
            };
            let (db, fingerprint) = {
                let inner = session.lock();
                match (inner.database(), inner.fingerprint()) {
                    (Ok(db), Ok(fp)) => (db, fp),
                    (Err(e), _) | (_, Err(e)) => {
                        done(crate::events::SearchOutcome::Failed(
                            crate::events::FsError::Io {
                                path: thread_root.clone(),
                                source: std::io::Error::other(e.to_string()),
                            },
                        ));
                        return;
                    }
                }
            };
            let sensitive = query.chars().any(|c| c.is_uppercase());
            let needle = if sensitive {
                query.clone()
            } else {
                query.to_lowercase()
            };
            let cancelled = || cancel.load(Ordering::Relaxed) || worker_shared.cancelled();
            let (mut found, mut capped) = (0usize, false);
            let mut hits: Vec<crate::events::SearchHit> = Vec::new();
            let walked = crate::secret::walk(
                &db,
                &fingerprint,
                &thread_root,
                std::path::Path::new(""),
                worker_shared.show_hidden(),
                &cancelled,
                &mut |inner, entries| {
                    for entry in entries {
                        let name = entry.display_name().to_string();
                        let haystack = if sensitive { name } else { name.to_lowercase() };
                        let Some(score) = (haystack == needle)
                            .then_some(100)
                            .or_else(|| haystack.starts_with(&needle).then_some(50))
                            .or_else(|| haystack.contains(&needle).then_some(10))
                        else {
                            continue;
                        };
                        if found == MAX_SECRET_HITS {
                            capped = true;
                            return false;
                        }
                        found += 1;
                        hits.push(crate::events::SearchHit {
                            hidden: entry.hidden,
                            metadata: Some(crate::events::MetaUpdate {
                                readonly: entry.readonly,
                                id: entry.id,
                                size: entry.size,
                                modified: entry.modified,
                                mime: entry.mime.clone(),
                                icon: Some(entry.icon.clone()),
                                meta: entry.meta,
                                extra: entry.extra.clone(),
                            }),
                            path: thread_root.join(inner).join(&*entry.name),
                            name: entry.name.clone().into(),
                            kind: entry.kind,
                            score,
                        });
                        if hits.len() == 256
                            && !worker_shared.send(UiEvent::SearchBatch {
                                id,
                                generation,
                                hits: std::mem::take(&mut hits),
                            })
                        {
                            return false;
                        }
                    }
                    true
                },
            );
            {
                let mut searches = worker_shared.secret_searches.lock();
                if searches
                    .get(&pane)
                    .is_some_and(|(current, _)| *current == id)
                {
                    searches.remove(&pane);
                }
            }
            if cancelled() {
                done(crate::events::SearchOutcome::Cancelled);
                return;
            }
            let errors = match walked {
                Ok(errors) => errors,
                Err(e) => {
                    done(crate::events::SearchOutcome::Failed(
                        crate::events::FsError::Io {
                            path: thread_root.clone(),
                            source: std::io::Error::other(e.to_string()),
                        },
                    ));
                    return;
                }
            };
            if !hits.is_empty() {
                worker_shared.send(UiEvent::SearchBatch {
                    id,
                    generation,
                    hits,
                });
            }
            done(crate::events::SearchOutcome::Completed { errors, capped });
        });
    if let Err(error) = spawned {
        shared.send(UiEvent::SearchDone {
            id,
            generation,
            outcome: crate::events::SearchOutcome::Failed(crate::events::FsError::Io {
                path: root,
                source: error,
            }),
        });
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

/// The threads that run operations. More than one exists only while an operation waits for
/// its disk.
#[derive(Clone, Default)]
pub(crate) struct Lines(Arc<(Mutex<usize>, Condvar)>);

impl Lines {
    /// Wait until every thread is over, or give up on the ones stuck inside the system.
    pub(crate) fn join(&self) {
        let (count, ended) = &*self.0;
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        let mut running = count.lock();
        while *running > 0 {
            if ended.wait_until(&mut running, deadline).timed_out() {
                tracing::warn!(
                    running = *running,
                    "an operation does not answer; closing without waiting for it"
                );
                return;
            }
        }
    }

    fn enter(&self) -> LineGuard {
        *self.0.0.lock() += 1;
        LineGuard(self.clone())
    }
}

struct LineGuard(Lines);

impl Drop for LineGuard {
    fn drop(&mut self) {
        let (count, ended) = &*self.0.0;
        *count.lock() -= 1;
        ended.notify_all();
    }
}

/// The right to work on the disk. One operation has it at a time, and among those asking
/// for it the oldest is first.
#[derive(Default)]
struct Turn {
    state: Mutex<TurnState>,
    free: Condvar,
}

#[derive(Default)]
struct TurnState {
    taken: bool,
    asking: BTreeSet<u64>,
}

impl Turn {
    /// Returns whether the turn was given before `give_up` said so.
    fn take(&self, id: OpId, give_up: impl Fn() -> bool) -> bool {
        let mut state = self.state.lock();
        state.asking.insert(id.0);
        loop {
            let given = !state.taken && state.asking.first() == Some(&id.0);
            if given || give_up() {
                state.asking.remove(&id.0);
                state.taken |= given;
                self.free.notify_all();
                return given;
            }
            self.free.wait_for(&mut state, CONFLICT_POLL);
        }
    }

    fn give_back(&self) {
        self.state.lock().taken = false;
        self.free.notify_all();
    }
}

/// What the threads of the operations share.
struct Queue {
    jobs: Receiver<OpsJob>,
    shared: Arc<Shared>,
    registry: OpRegistry,
    state_dir: Option<PathBuf>,
    /// The undo history and the Trash it restores from live as long as the queue.
    history: Mutex<UndoStack>,
    bin: Mutex<SystemTrash>,
    turn: Turn,
    lines: Lines,
}

impl Queue {
    /// Remember what an operation changed, before its OpFinished is sent.
    fn record(&self, kind: OpKind, outcome: &OpOutcome, changes: ChangeLog) {
        let mut history = self.history.lock();
        if history.record(outcome.id, kind, changes, outcome.files_done > 0) {
            self.shared.send(UiEvent::UndoHistory(history.view()));
        }
    }
}

fn spawn_line(queue: Arc<Queue>) -> std::io::Result<()> {
    let guard = queue.lines.enter();
    std::thread::Builder::new()
        .name("cajonera-ops".to_owned())
        .spawn(move || {
            let _guard = guard;
            #[cfg(windows)]
            cajonera_winshare::volumes::quiet_device_errors();
            Line {
                queue,
                replaced: Cell::new(false),
                holds_turn: Cell::new(false),
            }
            .serve();
        })
        .map(|_| ())
}

/// One thread serving the queue.
struct Line {
    queue: Arc<Queue>,
    /// Another thread serves the queue since the operation of this one had to wait.
    replaced: Cell<bool>,
    holds_turn: Cell<bool>,
}

impl Line {
    fn serve(&self) {
        while !self.replaced.get()
            && let Ok(job) = self.queue.jobs.recv()
        {
            let id = match &job {
                OpsJob::Run { id, .. }
                | OpsJob::SaveClipboardImage { id, .. }
                | OpsJob::ExtractArchive { id, .. }
                | OpsJob::CompressArchive { id, .. }
                | OpsJob::Clean { id, .. }
                | OpsJob::Undo { id, .. } => *id,
                OpsJob::ForgetUndo(step) => {
                    let mut history = self.queue.history.lock();
                    if history.forget(*step) {
                        self.queue.shared.send(UiEvent::UndoHistory(history.view()));
                    }
                    continue;
                }
            };
            if !self.take_turn(id, || false) || self.queue.shared.cancelled() {
                break;
            }
            self.serve_one(job);
            self.give_turn();
        }
        self.give_turn();
    }

    fn take_turn(&self, id: OpId, give_up: impl Fn() -> bool) -> bool {
        let shared = &self.queue.shared;
        let given = self.queue.turn.take(id, || shared.cancelled() || give_up());
        self.holds_turn.set(given);
        given
    }

    fn give_turn(&self) {
        if self.holds_turn.replace(false) {
            self.queue.turn.give_back();
        }
    }

    /// Let the operations behind this one go on while it waits.
    fn step_aside(&self) {
        if !self.replaced.get() {
            match spawn_line(Arc::clone(&self.queue)) {
                Ok(()) => self.replaced.set(true),
                Err(error) => {
                    tracing::warn!(%error, "the queue waits for the device as well");
                }
            }
        }
        self.give_turn();
    }

    fn serve_one(&self, job: OpsJob) {
        let shared = &self.queue.shared;
        match job {
            OpsJob::Run { id, request } => {
                let kind = request.kind;
                let paths = requested_paths(&request);
                self.run_op(id, kind, |ctx| self.run_when_ready(request, ctx));
                shared.entries_changed(paths.iter().map(PathBuf::as_path));
            }
            OpsJob::SaveClipboardImage {
                id,
                directory,
                stem,
                png,
            } => {
                let (outcome, saved, changes) = self.with_context(id, None, |ctx| {
                    let (outcome, saved) =
                        crate::fsops::save_clipboard_image(&directory, &stem, &png, ctx);
                    (outcome, saved, std::mem::take(&mut ctx.changes))
                });
                self.queue.record(OpKind::CreateFile, &outcome, changes);
                if let Some(path) = saved {
                    shared.entries_changed([path.as_path()]);
                    shared.send(UiEvent::ClipboardImageSaved { id, path });
                }
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::ExtractArchive { id, request } => {
                let outcome =
                    self.with_context(id, None, |ctx| crate::archive::extract(request, ctx));
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::CompressArchive { id, request } => {
                let outcome =
                    self.with_context(id, None, |ctx| crate::archive::compress(request, ctx));
                shared.send(UiEvent::OpFinished(outcome));
            }
            OpsJob::Clean { id, targets, mode } => {
                let kind = match mode {
                    CleanMode::MoveToTrash => OpKind::Trash,
                    CleanMode::PermanentDelete => OpKind::Delete,
                };
                self.run_op(id, kind, |ctx| run_clean(&targets, mode, ctx));
                shared.entries_changed(targets.iter().map(PathBuf::as_path));
            }
            OpsJob::Undo {
                id,
                direction,
                step,
            } => self.run_undo(id, direction, step),
            OpsJob::ForgetUndo(_) => {}
        }
    }

    /// Run a request, first waiting for a device that an earlier operation is waiting for:
    /// without it, this one would fail before starting.
    fn run_when_ready(&self, request: FsOpRequest, ctx: &mut OpContext<'_>) -> OpOutcome {
        while let Some(place) = self.queue.registry.away_for(&request) {
            let Some(devices) = ctx.devices.as_deref_mut() else {
                break;
            };
            let end = match devices.presence(&place) {
                Presence::Here => break,
                presence => devices.wait(&place, presence, &ctx.cancel),
            };
            let (status, errors) = match end {
                WaitEnd::Back => continue,
                WaitEnd::Skip => (
                    OpStatus::Completed,
                    crate::fsops::untouched(&request, &place),
                ),
                WaitEnd::Cancel => (OpStatus::Cancelled, Vec::new()),
            };
            return OpOutcome {
                id: ctx.id,
                status,
                files_done: 0,
                bytes_done: 0,
                errors,
                elapsed: Duration::ZERO,
            };
        }
        run(request, ctx)
    }

    /// Run one operation and remember it for undo. Every operation goes through here, so no
    /// sender has to do anything for its work to be undoable.
    fn run_op(&self, id: OpId, kind: OpKind, work: impl FnOnce(&mut OpContext<'_>) -> OpOutcome) {
        let shared = &self.queue.shared;
        // A copy may wait for hours, and it does not use the Trash.
        let mut bin = (!crate::fsops::waits(kind)).then(|| self.queue.bin.lock());
        let (outcome, changes) = self.with_context(id, bin.as_deref_mut(), |ctx| {
            let outcome = work(ctx);
            (outcome, std::mem::take(&mut ctx.changes))
        });
        drop(bin);
        items_moved(shared, &changes.items, false);
        items_changed(shared, &changes.items);
        self.queue.record(kind, &outcome, changes);
        shared.send(UiEvent::OpFinished(outcome));
    }

    fn run_undo(&self, id: OpId, direction: UndoDirection, step: UndoStepId) {
        let shared = &self.queue.shared;
        let taken = self.queue.history.lock().take(direction, step);
        let Some(step) = taken else {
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
        let replayed = {
            let mut bin = self.queue.bin.lock();
            self.with_context(id, Some(&mut bin), |ctx| replay(step, direction, ctx))
        };
        let outcome = replayed.outcome.clone();
        if let Some(done) = &replayed.done {
            items_moved(shared, &done.items, direction == UndoDirection::Undo);
            items_changed(shared, &done.items);
        }
        let mut history = self.queue.history.lock();
        history.settle(direction, replayed);
        shared.send(UiEvent::UndoHistory(history.view()));
        drop(history);
        shared.send(UiEvent::UndoFinished(outcome));
    }

    /// Give `work` the control block, journal, conflict bridge, progress and devices of one
    /// operation.
    fn with_context<T>(
        &self,
        id: OpId,
        bin: Option<&mut SystemTrash>,
        work: impl FnOnce(&mut OpContext<'_>) -> T,
    ) -> T {
        let Queue {
            shared, registry, ..
        } = &*self.queue;
        let cancel = CancelToken::default();
        let (decisions_tx, decisions_rx) = bounded(4);
        let (batch_decisions_tx, batch_decisions_rx) = bounded(2);
        let (wait_ends_tx, wait_ends_rx) = bounded(4);
        registry.controls.lock().insert(
            id,
            OpControl {
                cancel: cancel.clone(),
                decisions: decisions_tx,
                batch_decisions: batch_decisions_tx,
                wait_ends: wait_ends_tx,
            },
        );

        let mut resolver = UiResolver {
            shared,
            decisions: decisions_rx,
            batch_decisions: batch_decisions_rx,
        };
        let mut passwords = super::UiPasswordAsker {
            shared,
            alive: &|| true,
        };
        let mut progress = UiProgress { shared };
        let mut devices = UiDevices {
            line: self,
            id,
            ends: wait_ends_rx,
            unanswered: None,
        };
        // Journaling is best effort: an unwritable state directory must never block the
        // operation the user asked for.
        let mut journal = self.queue.state_dir.as_deref().and_then(|dir| {
            match Journal::open(dir, id) {
                Ok(journal) => Some(journal),
                Err(error) => {
                    tracing::warn!(
                        %error,
                        state_dir = %dir.display(),
                        "could not open the operation journal; the operation continues without one"
                    );
                    None
                }
            }
        });

        let result = {
            let mut ctx = OpContext::new(id, cancel, &mut resolver, &mut progress)
                .with_devices(&mut devices)
                .with_passwords(&mut passwords);
            if let Some(bin) = bin {
                ctx = ctx.with_bin(bin);
            }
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

/// Asks about the volumes of one operation and waits for the one that left.
struct UiDevices<'a> {
    line: &'a Line,
    id: OpId,
    ends: Receiver<WaitEnd>,
    /// A question the system has not answered yet. Asking the same volume again would only
    /// add another stuck thread.
    unanswered: Option<(PathBuf, Receiver<Presence>)>,
}

impl UiDevices<'_> {
    /// Ask on a thread of its own: a share that does not answer can take minutes, and
    /// nothing can interrupt it.
    fn ask(&mut self, place: &Place) -> Receiver<Presence> {
        if let Some((root, answer)) = &self.unanswered
            && *root == place.root
        {
            return answer.clone();
        }
        let (tx, answer) = bounded(1);
        let asked = place.clone();
        let spawned = std::thread::Builder::new()
            .name("cajonera-device".to_owned())
            .spawn(move || {
                #[cfg(windows)]
                cajonera_winshare::volumes::quiet_device_errors();
                let _ = tx.send(asked.presence());
            });
        if let Err(error) = spawned {
            // Its channel is closed, which counts as away.
            tracing::warn!(%error, "could not ask for a device");
        }
        self.unanswered = Some((place.root.clone(), answer.clone()));
        answer
    }

    fn tell(&self, place: &Place, presence: Presence) {
        self.line.queue.shared.send(UiEvent::OpWaiting(OpWaiting {
            id: self.id,
            device: place.label.clone(),
            root: place.root.clone(),
            another: presence == Presence::Another,
        }));
    }

    /// Sleeps between questions; an answer of the user wakes it up at once.
    fn wait_for(&mut self, place: &Place, mut presence: Presence, cancel: &CancelToken) -> WaitEnd {
        let pause = match place.remote {
            true => SHARE_CHECK,
            false => DISK_CHECK,
        };
        let ends = self.ends.clone();
        let mut question = after(pause);
        let mut answer = never();
        loop {
            if cancel.is_cancelled() || self.line.queue.shared.cancelled() {
                return WaitEnd::Cancel;
            }
            select! {
                recv(ends) -> end => return end.unwrap_or(WaitEnd::Cancel),
                recv(question) -> _ => {
                    question = never();
                    answer = self.ask(place);
                }
                recv(answer) -> now => {
                    self.unanswered = None;
                    let now = now.unwrap_or(Presence::Away);
                    if now == Presence::Here {
                        return WaitEnd::Back;
                    }
                    if std::mem::replace(&mut presence, now) != now {
                        self.tell(place, now);
                    }
                    answer = never();
                    question = after(pause);
                }
            }
        }
    }
}

impl Devices for UiDevices<'_> {
    fn presence(&mut self, place: &Place) -> Presence {
        match self.ask(place).recv_timeout(ANSWER_TIMEOUT) {
            Err(RecvTimeoutError::Timeout) => Presence::Away,
            answered => {
                self.unanswered = None;
                answered.unwrap_or(Presence::Away)
            }
        }
    }

    fn wait(&mut self, place: &Place, presence: Presence, cancel: &CancelToken) -> WaitEnd {
        // An answer to an earlier wait is not one to this.
        while self.ends.try_recv().is_ok() {}
        let queue = &self.line.queue;
        queue.registry.away.lock().insert(self.id, place.clone());
        self.tell(place, presence);
        self.line.step_aside();
        let mut end = self.wait_for(place, presence, cancel);
        let queue = &self.line.queue;
        queue.registry.away.lock().remove(&self.id);
        // Finishing does not need the turn: only going on does.
        if end == WaitEnd::Back && !self.line.take_turn(self.id, || cancel.is_cancelled()) {
            end = WaitEnd::Cancel;
        }
        if end == WaitEnd::Back {
            queue.shared.send(UiEvent::OpResumed(self.id));
        }
        end
    }
}
