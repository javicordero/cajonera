//! Filesystem watching for visible pane directories.
//!
//! Scope: one [`WatcherService`] owns one `notify` watcher set for the whole application
//! (the architecture's "one watcher set per app"), wrapped in `notify-debouncer-full`.
//! Several pane scopes can be watched at once: [`WatcherService::watch`] and
//! [`WatcherService::unwatch`] add and remove individual directories, while
//! [`WatcherService::replace_scope`] swaps the complete set when a single owner controls
//! it. Events carry paths, not pane ids, so the dispatcher routes each event to the pane
//! that shows its directory. The service filters self-caused events and forwards
//! normalized [`FsEvent`] values over a bounded channel.
//!
//! # Pipeline
//!
//! ```text
//! notify backend -> debouncer (quiet period, rename pairing)
//!     -> self-event filter (operation destination roots + time window)
//!     -> refresh throttle (Overflow/Rescan only)
//!     -> bounded channel of WatchEvent
//! ```
//!
//! # Debounce policy
//!
//! - `notify-debouncer-full` coalesces raw backend bursts for a quiet period of 300 ms by
//!   default (clamped to 250-500 ms) and pairs rename halves into one event.
//! - Small batches keep their paths. Larger batches request one throttled rescan
//!   before path revalidation; a reported overflow takes priority.
//! - Refresh-type events (`Overflow`, `Rescan`) pass through [`RefreshThrottle`]: the first
//!   refresh is delivered immediately, then at most one refresh per 500 ms, and the most
//!   recent buffered refresh is always delivered when the window elapses (Overflow wins over
//!   Rescan). A slow consumer therefore coalesces to one rescan instead of a queue of them,
//!   but never loses the final one.
//! - If the bounded output channel is full, fine-grained events collapse into one pending
//!   rescan that is retried until delivered; the watcher thread never blocks on the consumer.
//! - Self-caused events are dropped only while an operation registration is alive. If any
//!   were dropped, ending the registration (operation finished, or window expired) emits one
//!   `Rescan`, so external changes under the same root are reconciled instead of lost.
//!
//! # Fallbacks
//!
//! - Unwatchable paths, inotify watch limits and backend errors are reported as typed
//!   [`WatchError`] values; the affected path joins the polling fallback when one is
//!   configured. Nothing panics.
//! - Polling is off by default (manual [`WatcherService::refresh`] only). With
//!   [`WatchConfig::poll_interval`] set, fallback paths are refreshed on that interval,
//!   clamped to at least one second: never a tight loop.
//! - Polling is suspended while no pane is visible
//!   ([`WatcherService::pause_polling`]) and resumed with one immediate rescan to
//!   revalidate the hidden interval ([`WatcherService::resume_polling`]); the notify
//!   backend itself stays event-driven and needs no pause.

pub mod fallback;
pub mod filter;
pub mod normalize;
pub mod revalidate;
pub mod throttle;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TrySendError, after, bounded, select};
use notify::{ErrorKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};

use crate::events::FsEvent;
use crate::ids::{CancelToken, OpId};
use crate::nav::normalize_path;

use fallback::PollSchedule;
use filter::SuppressionTable;
use throttle::RefreshThrottle;

/// Quiet period bounds mandated by the architecture (default is the middle, 300 ms).
const MIN_DEBOUNCE: Duration = Duration::from_millis(250);
const MAX_DEBOUNCE: Duration = Duration::from_millis(500);
const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(300);
const DEFAULT_REFRESH_WINDOW: Duration = Duration::from_millis(500);
const DEFAULT_SUPPRESSION_WINDOW: Duration = Duration::from_secs(3);

/// Runtime parameters of a [`WatcherService`].
#[derive(Clone, Debug)]
pub struct WatchConfig {
    /// Debouncer quiet period; clamped to 250-500 ms.
    pub debounce: Duration,
    /// Minimum spacing between refresh (Overflow/Rescan) deliveries.
    pub refresh_window: Duration,
    /// How long an operation destination root keeps suppressing events after registration.
    pub suppression_window: Duration,
    /// Polling fallback interval; `None` means manual refresh only.
    pub poll_interval: Option<Duration>,
    /// Capacity of the internal debounced-event queue.
    pub queue_capacity: usize,
    /// Capacity of the command queue.
    pub command_capacity: usize,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            debounce: DEFAULT_DEBOUNCE,
            refresh_window: DEFAULT_REFRESH_WINDOW,
            suppression_window: DEFAULT_SUPPRESSION_WINDOW,
            poll_interval: None,
            queue_capacity: 256,
            command_capacity: 64,
        }
    }
}

impl WatchConfig {
    /// Clamp user-provided values into ranges that cannot produce a busy loop.
    pub fn sanitized(mut self) -> Self {
        self.debounce = self.debounce.clamp(MIN_DEBOUNCE, MAX_DEBOUNCE);
        self.refresh_window = self.refresh_window.max(Duration::from_millis(100));
        self.suppression_window = self.suppression_window.max(Duration::from_millis(100));
        self.queue_capacity = self.queue_capacity.max(1);
        self.command_capacity = self.command_capacity.max(1);
        self
    }
}

/// Typed, non-fatal watcher problem delivered alongside filesystem events.
#[derive(Clone, Debug, thiserror::Error)]
pub enum WatchError {
    #[error("watcher backend failed: {message}")]
    Backend { message: String },
    #[error("watch limit reached while watching {path}")]
    WatchLimit { path: PathBuf },
    #[error("path cannot be watched: {path}: {message}")]
    Unwatchable { path: PathBuf, message: String },
    #[error("watch worker is busy; retry the command")]
    Busy,
    #[error("watch worker is not running")]
    WorkerStopped,
    #[error("watch worker could not start: {message}")]
    Spawn { message: String },
}

/// What a [`WatcherService`] sends to its consumer.
#[derive(Clone, Debug)]
pub enum WatchEvent {
    Fs(FsEvent),
    Error(WatchError),
}

impl WatchEvent {
    pub fn fs_event(&self) -> Option<&FsEvent> {
        match self {
            WatchEvent::Fs(event) => Some(event),
            WatchEvent::Error(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
enum WatchCommand {
    Watch(PathBuf),
    Unwatch(PathBuf),
    ReplaceScope(Vec<PathBuf>),
    RegisterOp { op: OpId, roots: Vec<PathBuf> },
    UnregisterOp(OpId),
    SetPollingActive(bool),
    Refresh,
    Shutdown,
}

/// Handle to the watcher thread. Dropping it shuts the service down and joins the thread.
pub struct WatcherService {
    commands: Sender<WatchCommand>,
    cancel: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl WatcherService {
    /// Start the watcher thread. `events` is the bounded output channel.
    ///
    /// The service owns its cancellation token: [`Self::cancel_token`] exposes a clone for
    /// cooperative cancellation, and [`Self::shutdown`] cancels only this service's token.
    pub fn start(config: WatchConfig, events: Sender<WatchEvent>) -> Result<Self, WatchError> {
        let config = config.sanitized();
        let (command_tx, command_rx) = bounded(config.command_capacity);
        let (debounce_tx, debounce_rx) = bounded(config.queue_capacity);
        let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
        let cancel = CancelToken::default();
        let thread_cancel = cancel.clone();
        let dropped = Arc::new(AtomicBool::new(false));
        let handler_dropped = Arc::clone(&dropped);

        let thread = std::thread::Builder::new()
            .name("cajonera-watch".to_owned())
            .spawn(move || {
                let handler = move |result: DebounceEventResult| {
                    hand_off(&debounce_tx, &handler_dropped, result);
                };
                let debouncer = match new_debouncer(config.debounce, None, handler) {
                    Ok(debouncer) => {
                        let _ = ready_tx.send(Ok(()));
                        debouncer
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let worker = Worker {
                    debouncer,
                    watched: BTreeSet::new(),
                    suppression: SuppressionTable::new(config.suppression_window),
                    throttle: RefreshThrottle::new(config.refresh_window),
                    poll: PollSchedule::new(config.poll_interval),
                    events,
                    pending: None,
                    dropped,
                    cancel: thread_cancel,
                };
                worker.run(command_rx, debounce_rx);
            })
            .map_err(|error| WatchError::Spawn {
                message: error.to_string(),
            })?;

        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self {
                commands: command_tx,
                cancel,
                thread: Some(thread),
            }),
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(WatchError::Backend { message })
            }
            Err(_) => {
                let _ = thread.join();
                Err(WatchError::Backend {
                    message: "watcher thread did not become ready in time".to_owned(),
                })
            }
        }
    }

    /// Watch one visible directory (non-recursive). The path is lexically normalized.
    pub fn watch(&self, path: impl Into<PathBuf>) -> Result<(), WatchError> {
        self.send(WatchCommand::Watch(normalize_path(&path.into())))
    }

    /// Stop watching one directory. The path is lexically normalized.
    pub fn unwatch(&self, path: impl Into<PathBuf>) -> Result<(), WatchError> {
        self.send(WatchCommand::Unwatch(normalize_path(&path.into())))
    }

    /// Replace the whole watch scope. Paths are lexically normalized and deduplicated.
    pub fn replace_scope(
        &self,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(), WatchError> {
        self.send(WatchCommand::ReplaceScope(
            paths
                .into_iter()
                .map(|path| normalize_path(&path))
                .collect(),
        ))
    }

    /// Register operation destination roots so their events are suppressed. Roots are
    /// lexically normalized to match the normalized watch paths.
    pub fn register_op(
        &self,
        op: OpId,
        roots: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(), WatchError> {
        self.send(WatchCommand::RegisterOp {
            op,
            roots: roots
                .into_iter()
                .map(|root| normalize_path(&root))
                .collect(),
        })
    }

    /// Stop suppressing events for an operation.
    pub fn unregister_op(&self, op: OpId) -> Result<(), WatchError> {
        self.send(WatchCommand::UnregisterOp(op))
    }

    /// Suspend the polling fallback (no visible pane). Watches and event delivery stay
    /// active: the notify backend is event-driven, so hiding the window costs nothing.
    pub fn pause_polling(&self) -> Result<(), WatchError> {
        self.send(WatchCommand::SetPollingActive(false))
    }

    /// Resume the polling fallback. When fallback paths exist this also requests one
    /// immediate rescan, so changes made while polling was paused are revalidated.
    pub fn resume_polling(&self) -> Result<(), WatchError> {
        self.send(WatchCommand::SetPollingActive(true))
    }

    /// Ask for an immediate rescan (manual refresh; throttled like any refresh).
    pub fn refresh(&self) -> Result<(), WatchError> {
        self.send(WatchCommand::Refresh)
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// Ask the thread to stop and join it. Idempotent.
    ///
    /// The stop command is queued behind any command already sent, so a final refresh is
    /// still coalesced and flushed instead of being discarded by a racing cancellation.
    /// Cancellation is only used as the fallback signal when the command queue is full.
    pub fn shutdown(&mut self) {
        if let Some(thread) = self.thread.take() {
            if self.commands.try_send(WatchCommand::Shutdown).is_err() {
                self.cancel.cancel();
            }
            let _ = thread.join();
        }
        self.cancel.cancel();
    }

    fn send(&self, command: WatchCommand) -> Result<(), WatchError> {
        try_send_command(&self.commands, command)
    }
}

impl Drop for WatcherService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Worker {
    debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
    watched: BTreeSet<PathBuf>,
    suppression: SuppressionTable,
    throttle: RefreshThrottle,
    poll: PollSchedule,
    events: Sender<WatchEvent>,
    pending: Option<FsEvent>,
    /// Set by the debouncer thread when a batch could not be queued.
    dropped: Arc<AtomicBool>,
    cancel: CancelToken,
}

impl Worker {
    fn run(mut self, commands: Receiver<WatchCommand>, debounced: Receiver<DebounceEventResult>) {
        loop {
            if self.cancel.is_cancelled() {
                break;
            }
            if self.take_dropped() {
                // A debounced batch was lost on a full queue: one rescan restores the model.
                self.request_refresh(FsEvent::Rescan);
            }
            let tick = self.tick_duration(Instant::now());
            select! {
                recv(commands) -> message => match message {
                    Ok(WatchCommand::Shutdown) | Err(_) => break,
                    Ok(command) => {
                        if !self.handle_command(command) {
                            break;
                        }
                    }
                },
                recv(debounced) -> message => match message {
                    Ok(Ok(events)) => {
                        if !self.handle_debounced(events) {
                            break;
                        }
                    }
                    Ok(Err(errors)) => {
                        if !self.handle_errors(errors) {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                recv(after(tick)) -> _ => {
                    self.on_tick(Instant::now());
                }
            }
        }

        // Best effort: do not lose a coalesced refresh on a clean shutdown.
        if let Some(event) = self.throttle.flush(Instant::now()) {
            self.deliver_fs(event);
        }
        flush_coalesced(&self.events, &mut self.pending);
        self.debouncer.stop();
    }

    fn take_dropped(&self) -> bool {
        self.dropped.swap(false, Ordering::Relaxed)
    }

    fn tick_duration(&self, now: Instant) -> Duration {
        // Idle cap keeps external cancellation responsive without a busy loop.
        let mut tick = Duration::from_secs(1);
        if self.pending.is_some() || self.dropped.load(Ordering::Relaxed) {
            tick = tick.min(Duration::from_millis(100));
        }
        if let Some(deadline) = self.throttle.next_deadline() {
            tick = tick.min(
                deadline
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(10)),
            );
        }
        if let Some(deadline) = self.poll.next_deadline() {
            tick = tick.min(
                deadline
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(10)),
            );
        }
        tick
    }

    fn on_tick(&mut self, now: Instant) {
        if let Some(event) = self.throttle.poll(now) {
            self.deliver_fs(event);
        }
        flush_coalesced(&self.events, &mut self.pending);
        if self.poll.is_due(now) && self.poll.poll(now).is_some() {
            self.request_refresh(FsEvent::Rescan);
        }
    }

    fn handle_command(&mut self, command: WatchCommand) -> bool {
        match command {
            WatchCommand::Watch(path) => self.watch_path(path),
            WatchCommand::Unwatch(path) => self.unwatch_path(&path),
            WatchCommand::ReplaceScope(paths) => self.replace_scope(paths),
            WatchCommand::RegisterOp { op, roots } => {
                let now = Instant::now();
                let mut reconcile = false;
                for root in roots {
                    reconcile |= self.suppression.register(op, root, now);
                }
                if reconcile {
                    self.request_refresh(FsEvent::Rescan);
                }
                true
            }
            WatchCommand::UnregisterOp(op) => {
                if self.suppression.unregister(op) {
                    // Some events under this operation's roots were dropped; one rescan
                    // reconciles both its own writes and external changes.
                    self.request_refresh(FsEvent::Rescan);
                }
                true
            }
            WatchCommand::SetPollingActive(active) => {
                if active {
                    if self.poll.resume(Instant::now()) {
                        // Revalidate the interval nobody was watching.
                        self.request_refresh(FsEvent::Rescan);
                    }
                } else {
                    self.poll.pause();
                }
                true
            }
            WatchCommand::Refresh => {
                self.request_refresh(FsEvent::Rescan);
                true
            }
            WatchCommand::Shutdown => false,
        }
    }

    fn watch_path(&mut self, path: PathBuf) -> bool {
        if self.watched.contains(&path) {
            return true;
        }
        match self.debouncer.watch(&path, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.poll.remove(&path);
                self.watched.insert(path);
                true
            }
            Err(error) => {
                let limit = matches!(&error.kind, ErrorKind::MaxFilesWatch);
                self.poll.add(path.clone(), Instant::now());
                let alive = self.deliver(WatchEvent::Error(classify_watch_error(&path, &error)));
                if !limit {
                    // The path may still be listable even if it cannot be watched.
                    self.request_refresh(FsEvent::Rescan);
                }
                alive
            }
        }
    }

    fn unwatch_path(&mut self, path: &Path) -> bool {
        self.poll.remove(path);
        if !self.watched.remove(path) {
            return true;
        }
        match self.debouncer.unwatch(path) {
            Ok(()) => true,
            Err(error) if matches!(&error.kind, ErrorKind::WatchNotFound) => true,
            Err(error) => self.deliver(WatchEvent::Error(classify_watch_error(path, &error))),
        }
    }

    fn replace_scope(&mut self, paths: Vec<PathBuf>) -> bool {
        let desired: BTreeSet<PathBuf> = paths.into_iter().collect();
        let stale: Vec<PathBuf> = self.watched.difference(&desired).cloned().collect();
        for path in stale {
            if !self.unwatch_path(&path) {
                return false;
            }
        }
        let keep = desired.clone();
        self.poll.retain(|path| keep.contains(path));
        for path in desired {
            if !self.watch_path(path) {
                return false;
            }
        }
        true
    }

    fn handle_debounced(&mut self, events: Vec<DebouncedEvent>) -> bool {
        let now = Instant::now();
        if self.suppression.prune(now) {
            // A registration expired after dropping events: reconcile them.
            self.request_refresh(FsEvent::Rescan);
        }
        let events = events
            .into_iter()
            .flat_map(|e| normalize::normalize_notify_event(&e.event))
            .filter(|event| !self.suppression.should_drop(event, now));
        for change in compact_batch(events) {
            for event in revalidate::revalidate(change) {
                match event {
                    FsEvent::Overflow | FsEvent::Rescan => self.request_refresh(event),
                    fine_grained => {
                        if !self.deliver_fs(fine_grained) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    fn handle_errors(&mut self, errors: Vec<notify::Error>) -> bool {
        let now = Instant::now();
        for error in errors {
            let limit = matches!(&error.kind, ErrorKind::MaxFilesWatch);
            let path = error.paths.first().cloned();
            if let Some(path) = &path
                && invalidate_watch(&mut self.watched, &mut self.poll, path, now)
            {
                // The backend invalidated this watch: drop the bookkeeping so the next
                // ReplaceScope retries it instead of early-returning on `watched`.
                let _ = self.debouncer.unwatch(path);
            }
            let watch_error = match &path {
                Some(path) => classify_watch_error(path, &error),
                None => WatchError::Backend {
                    message: error.to_string(),
                },
            };
            if !self.deliver(WatchEvent::Error(watch_error)) {
                return false;
            }
            if !limit {
                self.request_refresh(FsEvent::Overflow);
            }
        }
        true
    }

    fn request_refresh(&mut self, event: FsEvent) {
        if let Some(due) = self.throttle.push(Instant::now(), event) {
            self.deliver_fs(due);
        }
    }

    fn deliver_fs(&mut self, event: FsEvent) -> bool {
        self.deliver(WatchEvent::Fs(event))
    }

    fn deliver(&mut self, event: WatchEvent) -> bool {
        send_or_coalesce(&self.events, event, &mut self.pending)
    }
}

/// Hand a debounced batch to the worker queue. A full queue records the loss instead of
/// silently dropping it; the worker turns the flag into one `Rescan`.
fn hand_off(
    debounce_tx: &Sender<DebounceEventResult>,
    dropped: &AtomicBool,
    result: DebounceEventResult,
) {
    if debounce_tx.try_send(result).is_err() {
        dropped.store(true, Ordering::Relaxed);
    }
}

fn try_send_command(
    commands: &Sender<WatchCommand>,
    command: WatchCommand,
) -> Result<(), WatchError> {
    commands.try_send(command).map_err(|error| match error {
        TrySendError::Full(_) => WatchError::Busy,
        TrySendError::Disconnected(_) => WatchError::WorkerStopped,
    })
}

/// Mark a watch invalid after a backend error: it joins the polling fallback (when enabled)
/// and leaves `watched` so a later scope replacement retries it. Returns whether it was
/// actually being watched.
fn invalidate_watch(
    watched: &mut BTreeSet<PathBuf>,
    poll: &mut PollSchedule,
    path: &Path,
    now: Instant,
) -> bool {
    poll.add(path.to_path_buf(), now);
    watched.remove(path)
}

fn classify_watch_error(path: &Path, error: &notify::Error) -> WatchError {
    match &error.kind {
        ErrorKind::MaxFilesWatch => WatchError::WatchLimit {
            path: path.to_path_buf(),
        },
        ErrorKind::PathNotFound => WatchError::Unwatchable {
            path: path.to_path_buf(),
            message: "path does not exist".to_owned(),
        },
        _ => WatchError::Unwatchable {
            path: path.to_path_buf(),
            message: error.to_string(),
        },
    }
}

/// Try to deliver an event without blocking. On a full channel a fine-grained event is
/// replaced by a pending rescan (losing it silently would desynchronize the model); a lost
/// error is also followed by a rescan.
fn send_or_coalesce(
    events: &Sender<WatchEvent>,
    event: WatchEvent,
    pending: &mut Option<FsEvent>,
) -> bool {
    match events.try_send(event) {
        Ok(()) => true,
        Err(TrySendError::Full(WatchEvent::Fs(event))) => {
            coalesce(pending, event);
            true
        }
        Err(TrySendError::Full(WatchEvent::Error(_))) => {
            coalesce(pending, FsEvent::Rescan);
            true
        }
        Err(TrySendError::Disconnected(_)) => false,
    }
}

fn flush_coalesced(events: &Sender<WatchEvent>, pending: &mut Option<FsEvent>) -> bool {
    let Some(event) = pending.take() else {
        return true;
    };
    match events.try_send(WatchEvent::Fs(event)) {
        Ok(()) => true,
        Err(TrySendError::Full(WatchEvent::Fs(event))) => {
            *pending = Some(event);
            true
        }
        Err(TrySendError::Full(WatchEvent::Error(_))) => true,
        Err(TrySendError::Disconnected(_)) => false,
    }
}

/// One queue's worth of mutations is cheaper to reconcile with a single
/// authoritative scan. Keep consuming the iterator so suppression bookkeeping
/// sees the tail and a late overflow still takes precedence.
const MAX_FINE_EVENTS: usize = 64;

fn compact_batch(events: impl Iterator<Item = FsEvent>) -> Vec<FsEvent> {
    let mut batch = Vec::new();
    let mut refresh = None;
    for event in events {
        if matches!(event, FsEvent::Overflow | FsEvent::Rescan) || batch.len() == MAX_FINE_EVENTS {
            coalesce(&mut refresh, event);
        } else if refresh.is_none() {
            batch.push(event);
        }
    }
    if let Some(event) = refresh {
        vec![event]
    } else {
        batch
    }
}

fn coalesce(pending: &mut Option<FsEvent>, next: FsEvent) {
    *pending = Some(match (pending.take(), next) {
        (Some(FsEvent::Overflow), _) | (_, FsEvent::Overflow) => FsEvent::Overflow,
        _ => FsEvent::Rescan,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant as StdInstant};

    use crossbeam_channel::{RecvTimeoutError, bounded};
    use tempfile::tempdir;

    #[test]
    fn large_batches_skip_path_revalidation_and_preserve_overflow() {
        let changes = |n| (0..n).map(|i| FsEvent::Modified(PathBuf::from(i.to_string())));
        assert_eq!(
            compact_batch(changes(MAX_FINE_EVENTS)).len(),
            MAX_FINE_EVENTS
        );
        assert!(matches!(
            compact_batch(changes(10_000)).as_slice(),
            [FsEvent::Rescan]
        ));
        assert!(matches!(
            compact_batch(changes(1000).chain([FsEvent::Overflow, FsEvent::Rescan])).as_slice(),
            [FsEvent::Overflow]
        ));
        assert!(compact_batch(changes(0)).is_empty());
    }

    fn start_service(poll: Option<Duration>) -> (WatcherService, Receiver<WatchEvent>) {
        let (tx, rx) = bounded(512);
        let service = WatcherService::start(
            WatchConfig {
                debounce: Duration::from_millis(250),
                poll_interval: poll,
                ..WatchConfig::default()
            },
            tx,
        )
        .expect("watcher service starts");
        (service, rx)
    }

    fn wait_for(
        rx: &Receiver<WatchEvent>,
        timeout: Duration,
        mut predicate: impl FnMut(&WatchEvent) -> bool,
    ) -> Option<WatchEvent> {
        let deadline = StdInstant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(StdInstant::now());
            if remaining.is_zero() {
                return None;
            }
            match rx.recv_timeout(remaining) {
                Ok(event) => {
                    if predicate(&event) {
                        return Some(event);
                    }
                }
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                    return None;
                }
            }
        }
    }

    fn mentions_path(event: &WatchEvent, path: &Path) -> bool {
        match event {
            WatchEvent::Fs(FsEvent::Created(p) | FsEvent::Removed(p) | FsEvent::Modified(p)) => {
                p == path
            }
            WatchEvent::Fs(FsEvent::Renamed { from, to }) => from == path || to == path,
            _ => false,
        }
    }

    /// Command-channel ordering barrier: a refresh is processed after every command sent
    /// before it, and its Rescan is never suppressed.
    fn barrier(service: &WatcherService, rx: &Receiver<WatchEvent>) {
        service.refresh().expect("refresh command");
        let seen = wait_for(rx, Duration::from_secs(5), |event| {
            matches!(event, WatchEvent::Fs(FsEvent::Rescan))
        });
        assert!(seen.is_some(), "refresh barrier timed out");
    }

    #[test]
    fn real_watcher_reports_create_modify_rename_delete() {
        let dir = tempdir().expect("tempdir");
        let existing = dir.path().join("existing.txt");
        fs::write(&existing, b"one").expect("seed file");

        let (mut service, rx) = start_service(None);
        service.watch(dir.path()).expect("watch command");
        barrier(&service, &rx);

        // Confirm the watch is active before testing the operations.
        let probe = dir.path().join("probe.txt");
        fs::write(&probe, b"x").expect("probe");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &probe
            ))
            .is_some(),
            "watcher never became active"
        );

        fs::write(&existing, b"two").expect("modify");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                mentions_path(event, &existing)
            })
            .is_some(),
            "no modify event"
        );

        let created = dir.path().join("created.txt");
        fs::write(&created, b"x").expect("create");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                mentions_path(event, &created)
            })
            .is_some(),
            "no create event"
        );

        let renamed = dir.path().join("renamed.txt");
        fs::rename(&created, &renamed).expect("rename");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                mentions_path(event, &renamed) || mentions_path(event, &created)
            })
            .is_some(),
            "no rename event"
        );

        fs::remove_file(&renamed).expect("delete");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                mentions_path(event, &renamed)
            })
            .is_some(),
            "no delete event"
        );

        service.shutdown();
        assert!(!service.is_running());
    }

    #[test]
    fn replace_scope_moves_the_watch() {
        let first = tempdir().expect("tempdir a");
        let second = tempdir().expect("tempdir b");
        let (mut service, rx) = start_service(None);

        service
            .replace_scope(vec![first.path().to_path_buf()])
            .expect("scope a");
        barrier(&service, &rx);
        let probe_a = first.path().join("probe-a.txt");
        fs::write(&probe_a, b"x").expect("probe a");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &probe_a
            ))
            .is_some(),
            "first directory not watched"
        );

        service
            .replace_scope(vec![second.path().to_path_buf()])
            .expect("scope b");
        barrier(&service, &rx);
        while rx.try_recv().is_ok() {}

        let late_a = first.path().join("late-a.txt");
        fs::write(&late_a, b"x").expect("late a");
        std::thread::sleep(Duration::from_millis(800));
        let leaked: Vec<WatchEvent> = rx
            .try_iter()
            .filter(|event| mentions_path(event, &late_a))
            .collect();
        assert!(
            leaked.is_empty(),
            "first directory still watched: {leaked:?}"
        );

        let probe_b = second.path().join("probe-b.txt");
        fs::write(&probe_b, b"x").expect("probe b");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &probe_b
            ))
            .is_some(),
            "second directory not watched"
        );

        service.shutdown();
    }

    #[test]
    fn suppression_drops_self_events_until_unregistered() {
        let dir = tempdir().expect("tempdir");
        let (mut service, rx) = start_service(None);
        service.watch(dir.path()).expect("watch");
        barrier(&service, &rx);

        let probe = dir.path().join("probe.txt");
        fs::write(&probe, b"x").expect("probe");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &probe
            ))
            .is_some(),
            "watcher never became active"
        );

        service
            .register_op(OpId(42), [dir.path().to_path_buf()])
            .expect("register op");
        barrier(&service, &rx);

        let hidden = dir.path().join("hidden.txt");
        fs::write(&hidden, b"x").expect("hidden write");
        std::thread::sleep(Duration::from_millis(800));
        let leaked: Vec<WatchEvent> = rx
            .try_iter()
            .filter(|event| mentions_path(event, &hidden))
            .collect();
        assert!(leaked.is_empty(), "self event leaked: {leaked:?}");

        service.unregister_op(OpId(42)).expect("unregister op");
        barrier(&service, &rx);
        let visible = dir.path().join("visible.txt");
        fs::write(&visible, b"x").expect("visible write");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &visible
            ))
            .is_some(),
            "events not restored after unregister"
        );

        service.shutdown();
    }

    #[test]
    fn shutdown_stops_the_worker_and_closes_the_channel() {
        let dir = tempdir().expect("tempdir");
        let (mut service, rx) = start_service(None);
        service.watch(dir.path()).expect("watch");
        service.shutdown();
        assert!(!service.is_running());

        fs::write(dir.path().join("after.txt"), b"x").expect("write");
        match rx.recv_timeout(Duration::from_millis(500)) {
            Err(RecvTimeoutError::Disconnected) | Err(RecvTimeoutError::Timeout) => {}
            Ok(event) => panic!("event after shutdown: {event:?}"),
        }
    }

    #[test]
    fn full_channel_turns_lost_events_into_one_rescan() {
        let (tx, rx) = bounded(1);
        tx.try_send(WatchEvent::Fs(FsEvent::Created(PathBuf::from("filler"))))
            .expect("fill queue");
        let mut pending = None;

        assert!(send_or_coalesce(
            &tx,
            WatchEvent::Fs(FsEvent::Created(PathBuf::from("lost"))),
            &mut pending
        ));
        assert!(matches!(pending, Some(FsEvent::Rescan)));

        assert!(send_or_coalesce(
            &tx,
            WatchEvent::Fs(FsEvent::Overflow),
            &mut pending
        ));
        assert!(matches!(pending, Some(FsEvent::Overflow)));

        let _ = rx.recv().expect("drain filler");
        assert!(flush_coalesced(&tx, &mut pending));
        assert!(matches!(
            rx.recv().expect("coalesced rescan"),
            WatchEvent::Fs(FsEvent::Overflow)
        ));
        assert!(pending.is_none());
    }

    #[test]
    fn poll_fallback_refreshes_unwatchable_paths() {
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("missing");
        let (mut service, rx) = start_service(Some(Duration::from_secs(1)));

        service.replace_scope(vec![missing]).expect("scope");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                matches!(event, WatchEvent::Error(WatchError::Unwatchable { .. }))
            })
            .is_some(),
            "no typed error for unwatchable path"
        );
        // First refresh comes from the failed watch itself.
        assert!(
            wait_for(&rx, Duration::from_secs(5), |event| {
                matches!(event, WatchEvent::Fs(FsEvent::Rescan))
            })
            .is_some(),
            "no initial rescan"
        );
        // The polling fallback keeps refreshing on its interval, never in a tight loop.
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| {
                matches!(event, WatchEvent::Fs(FsEvent::Rescan))
            })
            .is_some(),
            "no periodic fallback rescan"
        );
        service.shutdown();
    }

    #[test]
    fn dropped_debounce_batch_is_recorded() {
        let (tx, _rx) = bounded::<DebounceEventResult>(1);
        tx.try_send(Ok(Vec::new())).expect("fill debounce queue");
        let dropped = AtomicBool::new(false);

        hand_off(&tx, &dropped, Ok(Vec::new()));
        assert!(dropped.swap(false, Ordering::Relaxed));
        // The flag is consumed exactly once, so the worker emits one Rescan.
        assert!(!dropped.swap(false, Ordering::Relaxed));
    }

    #[test]
    fn backend_error_invalidates_watch_for_retry() {
        let now = StdInstant::now();
        let mut watched = BTreeSet::new();
        watched.insert(PathBuf::from("a"));
        let mut poll = PollSchedule::new(None);

        assert!(invalidate_watch(
            &mut watched,
            &mut poll,
            Path::new("a"),
            now
        ));
        assert!(watched.is_empty(), "path must leave watched to be retried");
        assert!(!invalidate_watch(
            &mut watched,
            &mut poll,
            Path::new("a"),
            now
        ));
    }

    #[test]
    fn control_commands_report_busy_instead_of_blocking() {
        let (tx, _rx) = bounded(1);
        tx.try_send(WatchCommand::Refresh)
            .expect("fill command queue");
        assert!(matches!(
            try_send_command(&tx, WatchCommand::Refresh),
            Err(WatchError::Busy)
        ));

        let (dead_tx, dead_rx) = bounded(1);
        drop(dead_rx);
        assert!(matches!(
            try_send_command(&dead_tx, WatchCommand::Refresh),
            Err(WatchError::WorkerStopped)
        ));
    }

    #[test]
    fn watch_paths_are_normalized_at_the_api_boundary() {
        let dir = tempdir().expect("tempdir");
        let nested = dir.path().join("sub");
        fs::create_dir(&nested).expect("nested dir");

        let (mut service, rx) = start_service(None);
        service
            .watch(nested.join(".."))
            .expect("watch normalized path");
        barrier(&service, &rx);

        let probe = dir.path().join("probe.txt");
        fs::write(&probe, b"x").expect("probe");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| mentions_path(
                event, &probe
            ))
            .is_some(),
            "normalized watch path did not watch the parent"
        );
        service.shutdown();
    }

    #[test]
    fn shutdown_completes_while_output_channel_is_full() {
        let dir = tempdir().expect("tempdir");
        let (tx, rx) = bounded(1);
        tx.try_send(WatchEvent::Fs(FsEvent::Rescan))
            .expect("fill output channel");

        let mut service = WatcherService::start(WatchConfig::default(), tx).expect("start");
        service.watch(dir.path()).expect("watch");
        // Must not deadlock: the worker never blocks on the full output channel.
        service.shutdown();
        assert!(!service.is_running());
        assert!(matches!(rx.try_recv(), Ok(WatchEvent::Fs(FsEvent::Rescan))));
    }

    #[test]
    fn burst_of_creates_is_not_lost() {
        let dir = tempdir().expect("tempdir");
        let (mut service, rx) = start_service(None);
        service.watch(dir.path()).expect("watch");
        barrier(&service, &rx);

        let expected: Vec<PathBuf> = (0..12)
            .map(|index| dir.path().join(format!("burst-{index}.txt")))
            .collect();
        for path in &expected {
            fs::write(path, b"x").expect("burst write");
        }

        let mut seen = BTreeSet::new();
        let deadline = StdInstant::now() + Duration::from_secs(15);
        while seen.len() < expected.len() && StdInstant::now() < deadline {
            let remaining = deadline.saturating_duration_since(StdInstant::now());
            match rx.recv_timeout(remaining) {
                Ok(WatchEvent::Fs(FsEvent::Created(path) | FsEvent::Modified(path))) => {
                    // FSEvents can also report the parent directory.
                    if expected.contains(&path) {
                        seen.insert(path);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let missing: Vec<&PathBuf> = expected
            .iter()
            .filter(|path| !seen.contains(*path))
            .collect();
        assert!(missing.is_empty(), "lost burst events: {missing:?}");
        service.shutdown();
    }

    #[test]
    fn pause_suspends_poll_fallback_until_resumed() {
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("missing");
        let (mut service, rx) = start_service(Some(Duration::from_secs(1)));

        service.pause_polling().expect("pause");
        service.replace_scope(vec![missing]).expect("scope");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| matches!(
                event,
                WatchEvent::Error(WatchError::Unwatchable { .. })
            ))
            .is_some(),
            "no typed error for unwatchable path"
        );
        // The failed watch itself requests one rescan, even while polling is paused.
        assert!(
            wait_for(&rx, Duration::from_secs(5), |event| matches!(
                event,
                WatchEvent::Fs(FsEvent::Rescan)
            ))
            .is_some(),
            "no initial rescan"
        );

        while rx.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_millis(2_200));
        let leaked: Vec<WatchEvent> = rx
            .try_iter()
            .filter(|event| matches!(event, WatchEvent::Fs(FsEvent::Rescan | FsEvent::Overflow)))
            .collect();
        assert!(leaked.is_empty(), "polled while paused: {leaked:?}");

        service.resume_polling().expect("resume");
        assert!(
            wait_for(&rx, Duration::from_secs(5), |event| matches!(
                event,
                WatchEvent::Fs(FsEvent::Rescan)
            ))
            .is_some(),
            "resume did not revalidate the paused interval"
        );
        service.shutdown();
    }

    #[test]
    fn unregister_reconciles_events_dropped_during_suppression() {
        let dir = tempdir().expect("tempdir");
        let (mut service, rx) = start_service(None);
        service.watch(dir.path()).expect("watch");
        barrier(&service, &rx);

        service
            .register_op(OpId(7), [dir.path().to_path_buf()])
            .expect("register op");
        barrier(&service, &rx);

        let hidden = dir.path().join("hidden.txt");
        fs::write(&hidden, b"x").expect("write");
        // Let the debouncer deliver the batch so the event is actually suppressed.
        std::thread::sleep(Duration::from_millis(1_200));

        service.unregister_op(OpId(7)).expect("unregister op");
        assert!(
            wait_for(&rx, Duration::from_secs(10), |event| matches!(
                event,
                WatchEvent::Fs(FsEvent::Rescan)
            ))
            .is_some(),
            "no reconciling rescan after suppressed events"
        );
        service.shutdown();
    }

    #[test]
    fn shutdown_flushes_a_throttled_refresh() {
        let (tx, rx) = bounded(8);
        let mut service = WatcherService::start(
            WatchConfig {
                refresh_window: Duration::from_secs(10),
                ..WatchConfig::default()
            },
            tx,
        )
        .expect("start");

        service.refresh().expect("first refresh");
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(WatchEvent::Fs(FsEvent::Rescan))
        ));

        service.refresh().expect("second refresh");
        // Still inside the throttle window: shutdown must flush it, not lose it.
        service.shutdown();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(WatchEvent::Fs(FsEvent::Rescan))
        ));
    }
}
