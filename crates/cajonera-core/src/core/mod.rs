//! Worker runtime: channels, the command dispatcher and shutdown.
//!
//! The UI owns one [`CoreHandle`]: a bounded command channel in, a bounded event
//! channel out. Behind it, one thread per subsystem runs the work:
//!
//! - the **dispatcher** routes commands, owns the watcher scope and the watch-event
//!   registry, and is the only thread that mutates routing state;
//! - the **listing pool** streams directory listings and sorts entry snapshots;
//! - the **ops worker** runs one filesystem operation at a time;
//! - **search runners** walk the tree for the latest query only;
//! - the **thumbnail host** lazily starts the decode pool and converts its results
//!   into UI events.
//!
//! Workers block on channels or a bounded refresh interval, and every event send is
//! bounded and cancellation-aware so shutdown always completes.

mod clean;
mod duplicates;
mod event;
mod global_search;
mod listing;
mod ops;
mod search;
#[cfg(test)]
mod tests;
mod thumb;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, select};
use parking_lot::Mutex;

use crate::archive::password::{ArchivePassword, PasswordAnswer, PasswordAsk, PasswordAsker};
use crate::events::{Command, FsEvent, Toast, ToastLevel, UiEvent};
use crate::ids::CancelToken;
use crate::nav::normalize_path;
use crate::search::{IndexChanges, IndexRoots};
use crate::watch::{WatchConfig, WatchError, WatchEvent, WatcherService};

use clean::CleanController;
use duplicates::DuplicateController;
use global_search::{GlobalSearchController, GlobalSearchGate};
use listing::ListingPool;
use ops::OpsWorker;
use search::SearchController;
use thumb::ThumbHost;

/// Anything the core can wake after it enqueues events. The Rune shell implements it with
/// Rune's Waker.
pub trait Wake: Send + Sync + 'static {
    fn wake(&self);
}

/// Runtime parameters for the core workers. The user-facing config.toml lives in the config
/// module and maps into this snapshot at startup.
#[derive(Clone, Debug)]
pub struct Config {
    pub command_queue: usize,
    pub event_queue: usize,
    pub listing_threads: usize,
    pub thumbnail_threads: usize,
    /// The application may delegate cache misses to an isolated renderer.
    pub thumbnail_renderer: crate::thumb::Renderer,
    /// On-disk thumbnail cache root (`$XDG_CACHE_HOME/cajonera/thumbnails`). The
    /// thumbnail subsystem is disabled when this is `None`.
    pub thumb_cache: Option<PathBuf>,
    /// On-disk cache directory root (`$XDG_CACHE_HOME/cajonera`), used for archive
    /// single-entry extraction cache.
    pub cache_dir: Option<PathBuf>,
    /// Directory of the saved `Ctrl+P` PC-wide filename index.
    pub global_index_cache: Option<PathBuf>,
    /// What that index covers; the whole PC when `None`.
    pub global_index_roots: Option<IndexRoots>,
    /// Per-user state directory; filesystem operations write their JSONL journal
    /// under `<state_dir>/journal`. Journaling is disabled when `None`.
    pub state_dir: Option<PathBuf>,
    /// Cajonera Secret Folders RSA private key path. When `None`, the
    /// default under the user's home directory is derived at use time.
    pub secret_key_path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        let parallelism = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        Self {
            command_queue: 256,
            event_queue: 2048,
            listing_threads: parallelism.saturating_sub(1).clamp(2, 4),
            thumbnail_threads: if parallelism <= 2 {
                parallelism.max(1)
            } else {
                (parallelism / 2).clamp(2, crate::thumb::MAX_WORKERS)
            },
            thumbnail_renderer: crate::thumb::render_thumbnail,
            thumb_cache: None,
            cache_dir: None,
            global_index_cache: None,
            global_index_roots: None,
            state_dir: None,
            secret_key_path: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("failed to start a core worker: {0}")]
    Spawn(#[from] std::io::Error),
}

/// State shared by every worker: the event channel, the waker and the global
/// shutdown token.
pub(crate) struct Shared {
    events: Sender<UiEvent>,
    wake: Arc<dyn Wake>,
    cancel: CancelToken,
    show_hidden: AtomicBool,
    /// Changes that Cajonera made or saw since the PC index was last updated.
    index_changes: Mutex<IndexChanges>,
    /// Live Secret Folder sessions, one per pane that unlocked a vault.
    secret_sessions: Mutex<HashMap<crate::ids::PaneId, Arc<Mutex<crate::secret::SecretInner>>>>,
    /// The unlock each pane is waiting for. One whose pane closed has no entry.
    secret_unlocks: Mutex<HashMap<crate::ids::PaneId, Arc<()>>>,
    /// The running search of each unlocked pane, with its cancellation.
    secret_searches: Mutex<HashMap<crate::ids::PaneId, (crate::ids::SearchId, Arc<AtomicBool>)>>,
    /// Cancellation tokens for running Secret Folder encrypt/decrypt ops.
    secret_cancels: Mutex<HashMap<crate::ids::OpId, Arc<AtomicBool>>>,
    /// Password prompts waiting for the UI, and passwords remembered for this run.
    passwords: PasswordWaits,
}

/// Password prompts in flight, and the last password that opened each archive.
#[derive(Default)]
pub(crate) struct PasswordWaits {
    next: std::sync::atomic::AtomicU64,
    waits: Mutex<HashMap<u64, Sender<PasswordAnswer>>>,
    remembered: Mutex<HashMap<PathBuf, ArchivePassword>>,
}

impl PasswordWaits {
    pub(crate) fn remember(&self, archive: &Path, password: ArchivePassword) {
        self.remembered
            .lock()
            .insert(archive.to_path_buf(), password);
    }

    pub(crate) fn remembered(&self, archive: &Path) -> Option<ArchivePassword> {
        self.remembered.lock().get(archive).cloned()
    }

    pub(crate) fn forget(&self, archive: &Path) {
        self.remembered.lock().remove(archive);
    }

    pub(crate) fn resolve(&self, wait: u64, password: Option<ArchivePassword>) -> bool {
        let sender = self.waits.lock().remove(&wait);
        match sender {
            Some(sender) => sender
                .try_send(match password {
                    Some(password) => PasswordAnswer::Password(password),
                    None => PasswordAnswer::Cancel,
                })
                .is_ok(),
            None => false,
        }
    }
}

/// Asks the UI for a password and waits, cancellably.
pub(crate) struct UiPasswordAsker<'a> {
    pub shared: &'a Shared,
    pub alive: &'a dyn Fn() -> bool,
}

impl PasswordAsker for UiPasswordAsker<'_> {
    fn ask(&mut self, archive: &Path, wrong: bool, cancel: &CancelToken) -> PasswordAnswer {
        if wrong {
            self.shared.passwords.forget(archive);
        } else if let Some(password) = self.shared.passwords.remembered(archive) {
            return PasswordAnswer::Password(password);
        }
        if cancel.is_cancelled() || self.shared.cancelled() || !(self.alive)() {
            return PasswordAnswer::Cancel;
        }
        let wait = self
            .shared
            .passwords
            .next
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let (tx, rx) = bounded(1);
        self.shared.passwords.waits.lock().insert(wait, tx);
        if !self.shared.send(UiEvent::ArchivePassword(PasswordAsk {
            wait,
            archive: archive.to_path_buf(),
            wrong,
        })) {
            self.shared.passwords.waits.lock().remove(&wait);
            return PasswordAnswer::Cancel;
        }
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(PasswordAnswer::Password(password)) => {
                    self.shared.passwords.remember(archive, password.clone());
                    return PasswordAnswer::Password(password);
                }
                Ok(PasswordAnswer::Cancel) => return PasswordAnswer::Cancel,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() || self.shared.cancelled() || !(self.alive)() {
                        self.shared.passwords.waits.lock().remove(&wait);
                        self.shared.send(UiEvent::ArchivePasswordClosed { wait });
                        return PasswordAnswer::Cancel;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    return PasswordAnswer::Cancel;
                }
            }
        }
    }
}

impl Shared {
    /// Deliver an event, waiting for room while the UI catches up. Returns `false`
    /// when the event was dropped because the core is shutting down or the UI is gone.
    pub(crate) fn send(&self, event: UiEvent) -> bool {
        event::send_event(&self.events, self.wake.as_ref(), || self.cancelled(), event)
    }

    /// Deliver an event only if there is room right now (coalesced progress, thumbnails).
    pub(crate) fn try_send(&self, event: UiEvent) -> bool {
        event::try_event(&self.events, self.wake.as_ref(), event)
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Remember that the entries at `paths` appeared, vanished or changed, for the PC index.
    pub(crate) fn entries_changed<'a>(&self, paths: impl IntoIterator<Item = &'a Path>) {
        let mut changes = self.index_changes.lock();
        paths.into_iter().for_each(|path| changes.entry(path));
    }

    pub(crate) fn show_hidden(&self) -> bool {
        self.show_hidden.load(Ordering::Relaxed)
    }
}

/// The UI-side handle to the core: one bounded command channel in, one bounded event channel
/// out, plus the worker join handles owned privately.
pub struct CoreHandle {
    pub commands: Sender<Command>,
    pub events: Receiver<UiEvent>,
    shared: Arc<Shared>,
    ops: ops::OpRegistry,
    op_lines: ops::Lines,
    search: Arc<search::SearchGate>,
    global_search: Arc<GlobalSearchGate>,
    clean: Arc<clean::CleanGate>,
    dispatcher: Option<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
}

impl CoreHandle {
    /// Start the dispatcher and every subsystem worker.
    pub fn start(config: Config, wake: Arc<dyn Wake>) -> Result<Self, CoreError> {
        let (commands, command_rx) = bounded(config.command_queue.max(1));
        let (event_tx, events) = bounded(config.event_queue.max(1));
        // Abandoned Secret Folder plaintext cache never survives a restart.
        crate::secret::sweep_cache(config.cache_dir.as_deref());
        let shared = Arc::new(Shared {
            events: event_tx,
            wake,
            cancel: CancelToken::default(),
            show_hidden: AtomicBool::new(false),
            index_changes: Mutex::default(),
            secret_sessions: Mutex::default(),
            secret_unlocks: Mutex::default(),
            secret_searches: Mutex::default(),
            secret_cancels: Mutex::default(),
            passwords: PasswordWaits::default(),
        });

        let (listing, workers) = ListingPool::start(&config, Arc::clone(&shared))?;
        let ops = OpsWorker::start(&config, Arc::clone(&shared))?;
        let ops_registry = ops.registry();
        let op_lines = ops.lines();
        let search = SearchController::new(Arc::clone(&shared));
        let search_gate = search.gate();
        let global_search = GlobalSearchController::new(Arc::clone(&shared), &config);
        let global_search_gate = global_search.gate();
        let clean = CleanController::new(Arc::clone(&shared));
        let clean_gate = clean.gate();
        let duplicates = DuplicateController::new(Arc::clone(&shared));
        let thumb = ThumbHost::new(&config, Arc::clone(&shared));
        let (watch_tx, watch_rx) = bounded(64);
        let (volume_tx, volume_rx) = bounded(1);
        let volume_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("cajonera-volumes".to_owned())
            .spawn(move || {
                volume_monitor(volume_shared, volume_rx);
            })?;

        let cache_dir = config.cache_dir.clone();
        let secret_key_path = config.secret_key_path.clone();
        let dispatcher_shared = Arc::clone(&shared);
        let dispatcher = std::thread::Builder::new()
            .name("cajonera-dispatch".to_owned())
            .spawn(move || {
                Dispatcher {
                    shared: dispatcher_shared,
                    listing,
                    ops,
                    search,
                    global_search,
                    clean,
                    duplicates,
                    thumb,
                    cache_dir,
                    secret_key_path,
                    watcher: None,
                    watch_tx,
                    watch_rx,
                    volume_tx,
                    watch_connected: true,
                    watch_paths: HashMap::new(),
                    watcher_failed: false,
                    visible: true,
                }
                .run(command_rx)
            })?;

        Ok(Self {
            commands,
            events,
            shared,
            ops: ops_registry,
            op_lines,
            search: search_gate,
            global_search: global_search_gate,
            clean: clean_gate,
            dispatcher: Some(dispatcher),
            workers,
        })
    }

    /// Cancel everything, drop the command stream and join the workers.
    ///
    /// Joins are unbounded on purpose: every worker checks the shutdown token between
    /// chunks and entries, so they return quickly; a slow filesystem call is the only
    /// thing that can delay the join, and killing a thread would leak its resources. The
    /// operations are the exception: one of them may be stuck on a share that will never
    /// answer, so waiting for them has a limit.
    pub fn shutdown(&mut self) {
        if self.dispatcher.is_none() && self.workers.is_empty() {
            return;
        }
        self.shared.cancel.cancel();
        self.ops.cancel_all();
        self.search.cancel();
        self.global_search.cancel_all();
        self.clean.cancel();
        // The dispatcher drains this send even under backpressure; the token above makes
        // its own event sends return instead of blocking.
        match self.commands.try_send(Command::Shutdown) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                let _ = self
                    .commands
                    .send_timeout(Command::Shutdown, Duration::from_secs(5));
            }
        }
        if let Some(dispatcher) = self.dispatcher.take() {
            let _ = dispatcher.join();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        self.op_lines.join();
    }
}

impl Drop for CoreHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A single bounded worker refreshes Linux and other local snapshots.
#[cfg(not(windows))]
fn volume_monitor(shared: Arc<Shared>, requests: Receiver<()>) {
    #[cfg(target_os = "linux")]
    let mountinfo = std::fs::File::open("/proc/self/mountinfo").ok();
    #[cfg(target_os = "linux")]
    let mut refreshed = std::time::Instant::now();
    let mut started = false;
    let mut previous: Option<Vec<crate::events::Volume>> = None;
    loop {
        let requested = match requests.recv_timeout(Duration::from_secs(5)) {
            Ok(()) => {
                started = true;
                true
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => false,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        if shared.cancelled() {
            break;
        }
        if !started {
            continue;
        }
        // Poll the open proc descriptor without rereading the table. The periodic
        // fallback also picks up changes to configuration and local free space.
        #[cfg(target_os = "linux")]
        {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            if !requested
                && refreshed.elapsed() < Duration::from_secs(60)
                && let Some(file) = &mountinfo
                && matches!(
                    poll(
                        &mut [PollFd::new(file, PollFlags::PRI)],
                        Some(&Timespec::default())
                    ),
                    Ok(0)
                )
            {
                continue;
            }
            refreshed = std::time::Instant::now();
        }
        let mut next = crate::mounts::snapshot();
        // Preserve previously known SMART health across fast mount snapshots so the
        // sidebar never flickers while D-Bus is queried asynchronously below.
        if let Some(prev) = &previous {
            for volume in &mut next {
                if volume.health.is_none()
                    && let Some(old) = prev
                        .iter()
                        .find(|p| p.id == volume.id && p.source == volume.source)
                {
                    volume.health = old.health.clone();
                }
            }
        }
        if previous.as_ref() != Some(&next) || requested {
            if !shared.send(UiEvent::VolumesChanged(next.clone())) {
                break;
            }
            previous = Some(next.clone());
        }
        #[cfg(target_os = "linux")]
        if crate::mounts::enrich_health(&mut next) && previous.as_ref() != Some(&next) {
            if !shared.send(UiEvent::VolumesChanged(next.clone())) {
                break;
            }
            previous = Some(next);
        }
    }
}

/// Network provider calls run on a separate, bounded worker. Even if one
/// blocks indefinitely, local drives continue to refresh and shutdown is free
/// to finish; refresh requests never create more provider threads.
#[cfg(windows)]
fn volume_monitor(shared: Arc<Shared>, requests: Receiver<()>) {
    let (network_requests, network_jobs) = bounded::<()>(1);
    let (network_sender, network_results) = bounded(1);
    let result_sender = network_sender.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("cajonera-network".to_owned())
        .spawn(move || {
            while network_jobs.recv().is_ok() {
                if result_sender
                    .send(crate::mounts::windows_network_snapshot())
                    .is_err()
                {
                    break;
                }
            }
        })
    {
        tracing::warn!(%error, "could not start network volume worker");
    }
    let timer = crossbeam_channel::tick(Duration::from_secs(5));
    let mut started = false;
    let mut local = Vec::new();
    let mut network = Vec::new();
    let mut previous: Option<Vec<crate::events::Volume>> = None;
    loop {
        let mut requested = false;
        let mut refresh_local = false;
        select! {
            recv(requests) -> message => {
                if message.is_err() { break; }
                started = true;
                requested = true;
                refresh_local = true;
            },
            recv(timer) -> _ => { refresh_local = started; },
            recv(network_results) -> result => {
                if let Ok(value) = result { network = value; }
            },
        }
        if shared.cancelled() {
            break;
        }
        if !started {
            continue;
        }
        if refresh_local {
            local = crate::mounts::windows_local_snapshot();
            let _ = network_requests.try_send(());
        }
        let mut next = local.clone();
        crate::mounts::network::append_network(&mut next, &network);
        if previous.as_ref() != Some(&next) || requested {
            if !shared.send(UiEvent::VolumesChanged(next.clone())) {
                break;
            }
            previous = Some(next);
        }
    }
    drop(network_sender);
}

/// The dispatcher: routing state plus the subsystem front-ends it owns.
struct Dispatcher {
    shared: Arc<Shared>,
    listing: ListingPool,
    ops: OpsWorker,
    search: SearchController,
    global_search: GlobalSearchController,
    clean: CleanController,
    duplicates: DuplicateController,
    thumb: ThumbHost,
    cache_dir: Option<PathBuf>,
    secret_key_path: Option<PathBuf>,
    watcher: Option<WatcherService>,
    watch_tx: Sender<WatchEvent>,
    watch_rx: Receiver<WatchEvent>,
    volume_tx: Sender<()>,
    watch_connected: bool,
    /// Pane -> directory currently watched for it. Empty paths are removed.
    watch_paths: HashMap<crate::ids::PaneId, PathBuf>,
    watcher_failed: bool,
    visible: bool,
}

/// Two paths name the same folder, lexically or after resolving symlinks.
fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}

impl Dispatcher {
    fn secret_key_path(&self) -> PathBuf {
        self.secret_key_path
            .clone()
            .or_else(crate::secret::default_key_path)
            .unwrap_or_else(|| PathBuf::from("cajonera_rsa_key"))
    }

    fn secret_cache_root(&self) -> PathBuf {
        self.cache_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("cajonera-cache"))
    }

    /// End one pane's Secret Folder session: drop the engine session
    /// and delete its plaintext cache. Other panes are unaffected.
    fn end_secret_session(&self, pane: crate::ids::PaneId, notify: bool) {
        self.shared.secret_unlocks.lock().remove(&pane);
        if let Some((_, search)) = self.shared.secret_searches.lock().remove(&pane) {
            search.store(true, Ordering::Relaxed);
        }
        let removed = self.shared.secret_sessions.lock().remove(&pane);
        if let Some(session) = removed {
            let root = {
                let mut inner = session.lock();
                let root = inner.root.clone();
                inner.lock_and_clean();
                root
            };
            if notify {
                self.shared.send(UiEvent::SecretLocked { pane, root });
            }
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        loop {
            enum Incoming {
                Command(Option<Command>),
                Watch(Option<WatchEvent>),
            }
            let incoming = if self.watch_connected {
                let watch_rx = &self.watch_rx;
                select! {
                    recv(commands) -> message => Incoming::Command(message.ok()),
                    recv(watch_rx) -> message => Incoming::Watch(message.ok()),
                }
            } else {
                Incoming::Command(commands.recv().ok())
            };
            match incoming {
                Incoming::Command(Some(command)) => {
                    if !self.on_command(command) {
                        break;
                    }
                }
                Incoming::Command(None) => break,
                Incoming::Watch(Some(event)) => self.on_watch(event),
                Incoming::Watch(None) => self.watch_connected = false,
            }
        }
        self.shutdown();
    }

    fn on_command(&mut self, command: Command) -> bool {
        match command {
            Command::ListDir {
                pane,
                path,
                generation,
            } => self.listing.list(&self.shared, pane, path, generation),
            Command::ListArchive {
                pane,
                archive,
                inner,
                generation,
            } => self
                .listing
                .list_archive(&self.shared, pane, archive, inner, generation),
            Command::ListSecret {
                pane,
                root,
                inner,
                generation,
            } => {
                let session = self.shared.secret_sessions.lock().get(&pane).cloned();
                match session {
                    Some(session) => self.listing.list_secret(
                        &self.shared,
                        pane,
                        root,
                        inner,
                        generation,
                        session,
                    ),
                    None => {
                        self.shared.send(UiEvent::ListingFailed {
                            pane,
                            generation,
                            error: crate::events::FsError::NotFound { path: root },
                        });
                    }
                }
            }
            Command::SecretUnlock {
                pane,
                root,
                password,
            } => ops::secret_unlock(&self.shared, pane, self.secret_key_path(), root, password),
            Command::SecretLock { pane } => self.end_secret_session(pane, true),
            Command::SecretSearch {
                id,
                pane,
                root,
                query,
                generation,
            } => {
                let session = self.shared.secret_sessions.lock().get(&pane).cloned();
                match session {
                    Some(session) => {
                        ops::secret_search(&self.shared, pane, session, id, generation, root, query)
                    }
                    None => {
                        self.shared.send(UiEvent::SearchDone {
                            id,
                            generation,
                            outcome: crate::events::SearchOutcome::Failed(
                                crate::events::FsError::NotFound { path: root },
                            ),
                        });
                    }
                }
            }
            Command::SecretSetup { password } => {
                ops::secret_setup(&self.shared, self.secret_key_path(), password)
            }
            Command::SecretOpenEntry {
                pane,
                root,
                original,
                preview,
                app,
                config_home,
            } => {
                let session = self.shared.secret_sessions.lock().get(&pane).cloned();
                match session {
                    Some(session) => ops::secret_open_entry(
                        &self.shared,
                        pane,
                        session,
                        self.secret_cache_root(),
                        original,
                        preview,
                        app,
                        config_home,
                    ),
                    None => {
                        self.shared.send(UiEvent::SecretEntryFailed {
                            pane,
                            message: format!(
                                "could not open {}: the Secret Folder session is locked",
                                root.display()
                            ),
                        });
                    }
                }
            }
            Command::SecretEncrypt { op, path, password } => {
                let cancel = Arc::new(AtomicBool::new(false));
                self.shared
                    .secret_cancels
                    .lock()
                    .insert(op, Arc::clone(&cancel));
                ops::secret_folder_op(
                    &self.shared,
                    op,
                    true,
                    self.secret_key_path(),
                    path,
                    password,
                    cancel,
                );
            }
            Command::SecretDecrypt { op, path, password } => {
                // Every tab browsing this vault locks (and drops its
                // cache) before the permanent decryption starts.
                let sessions: Vec<_> = self
                    .shared
                    .secret_sessions
                    .lock()
                    .iter()
                    .map(|(pane, session)| (*pane, Arc::clone(session)))
                    .collect();
                for (pane, session) in sessions {
                    let same = {
                        let inner = session.lock();
                        same_path(&inner.root, &path)
                    };
                    if same {
                        self.end_secret_session(pane, true);
                    }
                }
                let cancel = Arc::new(AtomicBool::new(false));
                self.shared
                    .secret_cancels
                    .lock()
                    .insert(op, Arc::clone(&cancel));
                ops::secret_folder_op(
                    &self.shared,
                    op,
                    false,
                    self.secret_key_path(),
                    path,
                    password,
                    cancel,
                );
            }
            Command::WatchDir { pane, path } => {
                if path.as_os_str().is_empty() || crate::mounts::is_network_filesystem(&path) {
                    self.watch_paths.remove(&pane);
                } else {
                    self.watch_paths.insert(pane, normalize_path(&path));
                }
                self.sync_watch_scope();
            }
            Command::ReleasePane { pane } => {
                self.watch_paths.remove(&pane);
                self.listing.release(pane);
                self.end_secret_session(pane, false);
                self.sync_watch_scope();
            }
            Command::SortDir {
                pane,
                generation,
                sort,
            } => self.listing.sort(&self.shared, pane, generation, sort),
            Command::FsOp { id, request } => self.ops.run(&self.shared, id, request),
            Command::SaveClipboardImage {
                id,
                directory,
                stem,
                png,
            } => self
                .ops
                .save_clipboard_image(&self.shared, id, directory, stem, png),
            Command::AdminFsOp { id, request } => ops::run_admin(&self.shared, id, request),
            Command::ExtractArchive { id, request } => {
                self.ops.extract_archive(&self.shared, id, request)
            }
            Command::CompressArchive { id, request } => {
                self.ops.compress_archive(&self.shared, id, request)
            }
            Command::OpenArchiveEntry { archive, inner } => {
                ops::open_archive_entry(&self.shared, archive, inner, self.cache_dir.clone())
            }
            Command::Undo {
                id,
                direction,
                step,
            } => self.ops.undo(&self.shared, id, direction, step),
            Command::ForgetUndo { step } => self.ops.forget_undo(&self.shared, step),
            Command::OpenPath {
                pane,
                path,
                folders_only,
            } => ops::open_with_default(&self.shared, pane, path, folders_only),
            #[cfg(target_os = "macos")]
            Command::Finder { reveal } => ops::finder(&self.shared, reveal),
            #[cfg(target_os = "macos")]
            Command::OpenFullDiskAccessSettings => {
                ops::open_full_disk_access_settings(&self.shared)
            }
            Command::RegisterOpRoots { id, roots } => {
                if let Some(watcher) = &self.watcher {
                    // Best effort: a full watcher queue retries on the next progress
                    // refresh, and the suppression window is only an optimization.
                    let _ = watcher.register_op(id, roots);
                }
            }
            Command::UnregisterOpRoots { id } => {
                if let Some(watcher) = &self.watcher {
                    let _ = watcher.unregister_op(id);
                }
            }
            Command::ResolveConflict {
                id,
                decision,
                apply_to_all,
            } => {
                if !self.ops.registry().resolve(id, decision, apply_to_all) {
                    self.shared.try_send(UiEvent::Toast(Toast {
                        level: ToastLevel::Warning,
                        message: "the operation is no longer waiting for a decision".to_owned(),
                    }));
                }
            }
            Command::ResolveArchivePassword { wait, password } => {
                if !self.shared.passwords.resolve(wait, password) {
                    self.shared.try_send(UiEvent::Toast(Toast {
                        level: ToastLevel::Warning,
                        message: "the archive is no longer waiting for a password".to_owned(),
                    }));
                }
            }
            Command::ResolveConflictBatch { id, decision } => {
                if !self.ops.registry().resolve_batch(id, decision) {
                    self.shared.try_send(UiEvent::Toast(Toast {
                        level: ToastLevel::Warning,
                        message: "the operation is no longer waiting for a decision".to_owned(),
                    }));
                }
            }
            Command::CancelOp { id } => {
                self.ops.registry().cancel(id);
                if let Some(token) = self.shared.secret_cancels.lock().get(&id) {
                    token.store(true, Ordering::Relaxed);
                }
            }
            Command::FinishWaitingOp { id } => {
                self.ops.registry().finish_waiting(id);
            }
            Command::Search {
                id,
                root,
                query,
                generation,
            } => self.search.start(id, root, query, generation),
            Command::CancelSearch { id } => {
                self.search.cancel_id(id);
                for (search, cancel) in self.shared.secret_searches.lock().values() {
                    if *search == id {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
            Command::EnsureGlobalIndex { force_rebuild } => {
                self.global_search.ensure_index(force_rebuild);
            }
            Command::GlobalSearch { generation, query } => {
                self.global_search.query(generation, query);
            }
            Command::CancelGlobalSearch => self.global_search.cancel_query(),
            Command::CloseGlobalSearch => self.global_search.close(),
            Command::StartCleanScan { id, generation } => self.clean.start(id, generation),
            Command::CancelCleanScan { id } => self.clean.cancel_id(id),
            Command::StartHeavyScan { id, generation } => self.clean.start_heavy(id, generation),
            Command::CancelHeavyScan { id } => self.clean.cancel_heavy_id(id),
            Command::StartDuplicateScan {
                id,
                generation,
                root,
            } => self.duplicates.scan(id, generation, root),
            Command::CheckDuplicates {
                id,
                generation,
                choices,
            } => self.duplicates.check(id, generation, choices),
            Command::CancelDuplicates { id } => self.duplicates.cancel_id(id),
            Command::StartDiskUsageScan {
                id,
                generation,
                root,
            } => self.clean.start_disk_usage(id, generation, root),
            Command::CancelDiskUsageScan { id } => self.clean.cancel_disk_usage_id(id),
            Command::CleanTargets { id, targets, mode } => {
                self.ops.clean(&self.shared, id, targets, mode)
            }
            Command::Thumb {
                key,
                source,
                class,
                generation,
            } => self.thumb.request_key(key, source, class, generation),
            Command::ThumbPath {
                source,
                class,
                generation,
            } => self.thumb.request_path(source, class, generation),
            Command::CancelThumbsBefore { generation } => self.thumb.cancel_before(generation),
            Command::RefreshVolumes => self.refresh_volumes(),
            Command::SetVisible { visible } => {
                self.visible = visible;
                if let Some(watcher) = &self.watcher {
                    if visible {
                        // Resuming revalidates the hidden interval: one rescan.
                        let _ = watcher.resume_polling();
                        let _ = watcher.refresh();
                    } else {
                        let _ = watcher.pause_polling();
                    }
                }
            }
            Command::SetShowHidden { show_hidden } => {
                self.shared
                    .show_hidden
                    .store(show_hidden, Ordering::Relaxed);
            }
            Command::Shutdown => return false,
        }
        true
    }

    fn on_watch(&mut self, event: WatchEvent) {
        match event {
            WatchEvent::Fs(event) => self.route_fs_event(event),
            WatchEvent::Error(error) => {
                self.shared.try_send(UiEvent::Toast(Toast {
                    level: ToastLevel::Warning,
                    message: format!("filesystem watcher: {error}"),
                }));
            }
        }
    }

    /// Route one filesystem event to every pane whose directory it can affect.
    fn route_fs_event(&mut self, event: FsEvent) {
        if self.watch_paths.is_empty() {
            return;
        }
        self.note_index_change(&event);
        let panes: Vec<(crate::ids::PaneId, PathBuf)> = self
            .watch_paths
            .iter()
            .filter(|(_, directory)| affects(&event, directory))
            .map(|(pane, directory)| (*pane, directory.clone()))
            .collect();
        for (pane, path) in panes {
            self.shared.send(UiEvent::DirChanged {
                pane,
                path,
                event: event.clone(),
            });
        }
    }

    /// Keep what the watcher saw for the PC index, which only holds names.
    fn note_index_change(&self, event: &FsEvent) {
        let mut changes = self.shared.index_changes.lock();
        let mut parent_of = |path: &Path| {
            if let Some(parent) = path.parent() {
                changes.directory(parent);
            }
        };
        match event {
            FsEvent::Created(path) | FsEvent::Removed(path) => parent_of(path),
            FsEvent::Renamed { from, to } => {
                parent_of(from);
                parent_of(to);
            }
            FsEvent::Modified(_) => {}
            FsEvent::Overflow | FsEvent::Rescan => {
                for directory in self.watch_paths.values() {
                    changes.directory(directory);
                }
            }
        }
    }

    fn sync_watch_scope(&mut self) {
        if self.watch_paths.is_empty() && self.watcher.is_none() {
            return;
        }
        if self.watcher.is_none() {
            if self.watcher_failed {
                return;
            }
            match WatcherService::start(WatchConfig::default(), self.watch_tx.clone()) {
                Ok(service) => self.watcher = Some(service),
                Err(error) => {
                    self.watcher_failed = true;
                    self.shared.try_send(UiEvent::Toast(Toast {
                        level: ToastLevel::Warning,
                        message: format!("filesystem watcher unavailable: {error}"),
                    }));
                    return;
                }
            }
        }
        let Some(watcher) = &self.watcher else {
            return;
        };
        let paths: Vec<PathBuf> = self.watch_paths.values().cloned().collect();
        match watcher.replace_scope(paths) {
            Ok(()) => {
                if !self.visible {
                    let _ = watcher.pause_polling();
                }
            }
            Err(WatchError::Busy) => {
                // The watcher queue is full; the next scope change retries.
            }
            Err(error) => {
                self.shared.try_send(UiEvent::Toast(Toast {
                    level: ToastLevel::Warning,
                    message: format!("filesystem watcher: {error}"),
                }));
            }
        }
    }

    /// Coalesce refresh requests into the single volume worker.
    fn refresh_volumes(&self) {
        let _ = self.volume_tx.try_send(());
    }

    fn shutdown(&mut self) {
        self.shared.cancel.cancel();
        self.ops.registry().cancel_all();
        // Every Secret Folder session ends and its plaintext cache goes.
        self.shared.secret_unlocks.lock().clear();
        let sessions: Vec<_> = std::mem::take(&mut *self.shared.secret_sessions.lock())
            .into_values()
            .collect();
        for session in sessions {
            session.lock().lock_and_clean();
        }
        if let Some(mut watcher) = self.watcher.take() {
            watcher.shutdown();
        }
        self.thumb.shutdown();
        self.search.shutdown();
        self.global_search.shutdown();
        self.clean.shutdown();
        self.duplicates.shutdown();
    }
}

/// Whether an event can affect `directory`: the path is under it (a child changed),
/// it is the path itself, or the path is an ancestor (the directory disappeared).
fn affects(event: &FsEvent, directory: &std::path::Path) -> bool {
    let touches = |path: &std::path::Path| {
        path == directory || path.starts_with(directory) || directory.starts_with(path)
    };
    match event {
        FsEvent::Overflow | FsEvent::Rescan => true,
        FsEvent::Created(path) | FsEvent::Removed(path) | FsEvent::Modified(path) => touches(path),
        FsEvent::Renamed { from, to } => touches(from) || touches(to),
    }
}
