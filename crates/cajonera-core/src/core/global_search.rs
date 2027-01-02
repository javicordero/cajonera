//! PC-wide global search controller: one worker that opens, updates and rebuilds the index
//! while the previous results stay on screen, and a latest-wins parallel query runner.
//!
//! Opening Quick Open shows the saved index at once and then brings it up to date: first
//! the changes Cajonera made or saw, then a check of the personal folders, and every
//! [`REST_AGE`] a check of the rest. The whole PC is only scanned again on request, when
//! the saved index is missing or damaged, or after [`BUILD_AGE`].
//!
//! Zero threads or memory are allocated at startup until `EnsureGlobalIndex` or
//! `GlobalSearch` is sent.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use parking_lot::Mutex;

use crate::events::UiEvent;
use crate::ids::{CancelToken, Generation};
use crate::search::{
    GlobalIndex, GlobalSearchQuery, IndexRoots, IndexStore, IndexTier, IndexUpdate,
};

use super::{Config, Shared};

/// How long personal folders are trusted after a check. Checking them takes milliseconds,
/// so this only avoids repeating it while Quick Open is opened and closed.
const HOT_AGE: Duration = Duration::from_secs(10);
/// The same for everything else on the PC, which means one system call per directory.
const REST_AGE: Duration = Duration::from_secs(15 * 60);
/// A full scan repairs what directory times cannot tell, such as a hidden attribute.
const BUILD_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Changes made while Quick Open shows results are gathered this long and applied together.
const CHANGE_DELAY: Duration = Duration::from_millis(750);
/// Keep mappings warm across a quick close/reopen without verifying every file again.
const INDEX_IDLE: Duration = Duration::from_secs(10);

struct QueryJob {
    generation: Generation,
    query: GlobalSearchQuery,
    cancel: CancelToken,
}

enum IndexJob {
    Open,
    Rebuild,
    Close,
}

/// Shared cancellation gate so `CoreHandle::shutdown` can stop indexing immediately.
#[derive(Default)]
pub(crate) struct GlobalSearchGate {
    /// Stops whatever the index worker is doing. A rebuild replaces it.
    index_cancel: Mutex<CancelToken>,
    query_cancel: Mutex<Option<CancelToken>>,
}

impl GlobalSearchGate {
    pub(crate) fn cancel_all(&self) {
        self.index_cancel.lock().cancel();
        if let Some(tok) = self.query_cancel.lock().take() {
            tok.cancel();
        }
    }

    /// Cancel the running index work. What starts from now on is not affected.
    fn restart_index(&self) {
        std::mem::take(&mut *self.index_cancel.lock()).cancel();
    }

    fn index_token(&self) -> CancelToken {
        self.index_cancel.lock().clone()
    }

    fn set_query(&self, tok: CancelToken) {
        if let Some(prev) = self.query_cancel.lock().replace(tok) {
            prev.cancel();
        }
    }

    fn cancel_query(&self) {
        if let Some(prev) = self.query_cancel.lock().take() {
            prev.cancel();
        }
    }
}

/// Owns the PC-wide `GlobalIndex` and its lazy background threads.
pub(crate) struct GlobalSearchController {
    context: Arc<Context>,
    query_thread: Option<JoinHandle<()>>,
    index_tx: Option<Sender<IndexJob>>,
    index_thread: Option<JoinHandle<()>>,
}

/// What the dispatcher, the index worker and the query worker share.
struct Context {
    shared: Arc<Shared>,
    index: GlobalIndex,
    store: Option<IndexStore>,
    roots: Option<IndexRoots>,
    gate: Arc<GlobalSearchGate>,
    active_query: Mutex<Option<(Generation, GlobalSearchQuery)>>,
    query_tx: Mutex<Option<Sender<QueryJob>>>,
}

impl GlobalSearchController {
    pub(crate) fn new(shared: Arc<Shared>, config: &Config) -> Self {
        Self {
            context: Arc::new(Context {
                shared,
                index: GlobalIndex::new(),
                store: config.global_index_cache.as_ref().map(IndexStore::new),
                roots: config.global_index_roots.clone(),
                gate: Arc::new(GlobalSearchGate::default()),
                active_query: Mutex::new(None),
                query_tx: Mutex::new(None),
            }),
            query_thread: None,
            index_tx: None,
            index_thread: None,
        }
    }

    pub(crate) fn gate(&self) -> Arc<GlobalSearchGate> {
        Arc::clone(&self.context.gate)
    }

    /// Open the saved index, build it if there is none, and bring it up to date in the
    /// background. `force_rebuild` scans everything again.
    pub(crate) fn ensure_index(&mut self, force_rebuild: bool) {
        self.ensure_query_worker();
        if force_rebuild {
            self.context.gate.restart_index();
        }
        let context = &self.context;
        let status = context.index.status();
        if status.indexing || status.complete {
            context
                .shared
                .try_send(UiEvent::GlobalIndexProgress(status));
        }
        if self.index_tx.is_none() {
            let (tx, jobs) = unbounded();
            let context = Arc::clone(context);
            match std::thread::Builder::new()
                .name("cajonera-global-index".to_owned())
                .spawn(move || context.index_worker(&jobs, INDEX_IDLE))
            {
                Ok(handle) => {
                    self.index_tx = Some(tx);
                    self.index_thread = Some(handle);
                }
                Err(error) => {
                    tracing::warn!(%error, "could not start the global search indexer");
                    return;
                }
            }
        }
        if let Some(tx) = &self.index_tx {
            let _ = tx.send(if force_rebuild {
                IndexJob::Rebuild
            } else {
                IndexJob::Open
            });
        }
    }

    /// Run a query against the current index snapshot (latest generation wins).
    pub(crate) fn query(&mut self, generation: Generation, mut query: GlobalSearchQuery) {
        query.show_hidden = self.context.shared.show_hidden();
        let previous = self
            .context
            .active_query
            .lock()
            .replace((generation, query));
        let status = self.context.index.status();
        // The index worker only follows changes from the first query on.
        if previous.is_none() || (!status.indexing && !status.complete) {
            self.ensure_index(false);
        }
        self.ensure_query_worker();
        self.context.run_active_query();
    }

    /// Cancel any in-flight query and stop live re-querying during indexing.
    pub(crate) fn cancel_query(&mut self) {
        *self.context.active_query.lock() = None;
        self.context.gate.cancel_query();
    }

    pub(crate) fn close(&mut self) {
        self.cancel_query();
        if let Some(tx) = &self.index_tx {
            let _ = tx.send(IndexJob::Close);
        }
    }

    fn ensure_query_worker(&mut self) {
        let mut query_tx = self.context.query_tx.lock();
        if query_tx.is_some() {
            return;
        }
        let (tx, rx) = bounded::<QueryJob>(16);
        let context = Arc::clone(&self.context);
        match std::thread::Builder::new()
            .name("cajonera-global-query".to_owned())
            .spawn(move || context.query_worker(&rx))
        {
            Ok(handle) => {
                *query_tx = Some(tx);
                self.query_thread = Some(handle);
            }
            Err(error) => {
                tracing::warn!(%error, "could not start the global search query worker");
            }
        }
    }

    pub(crate) fn shutdown(&mut self) {
        *self.context.active_query.lock() = None;
        self.context.gate.cancel_all();
        *self.context.query_tx.lock() = None;
        self.index_tx = None;
        let threads = [self.query_thread.take(), self.index_thread.take()];
        for handle in threads.into_iter().flatten() {
            let _ = handle.join();
        }
    }
}

impl Drop for GlobalSearchController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Context {
    fn query_worker(&self, jobs: &Receiver<QueryJob>) {
        while let Ok(mut job) = jobs.recv() {
            while let Ok(newer) = jobs.try_recv() {
                job.cancel.cancel();
                job = newer;
            }
            if self.shared.cancelled() || job.cancel.is_cancelled() {
                continue;
            }
            let result = self.index.query(&job.query, &job.cancel);
            if !self.shared.cancelled() && !job.cancel.is_cancelled() {
                self.shared.send(UiEvent::GlobalSearchResults {
                    generation: job.generation,
                    result,
                });
            }
        }
    }

    /// Run the query on screen, again if the index changed.
    fn run_active_query(&self) {
        if let Some((generation, query)) = self.active_query.lock().clone()
            && let Some(tx) = &*self.query_tx.lock()
        {
            let cancel = CancelToken::default();
            self.gate.set_query(cancel.clone());
            let _ = tx.try_send(QueryJob {
                generation,
                query,
                cancel,
            });
        }
    }

    /// Show the state of the index and the results it has now.
    fn announce(&self) {
        self.shared
            .send(UiEvent::GlobalIndexProgress(self.index.status()));
        self.run_active_query();
    }

    fn index_worker(&self, jobs: &Receiver<IndexJob>, idle: Duration) {
        let mut release_pending = false;
        loop {
            // Changes only matter while results are on screen. The rest of the time they
            // wait for the next opening, so a closed Quick Open costs nothing.
            let job = if release_pending {
                jobs.recv_timeout(idle)
            } else if self.active_query.lock().is_some() {
                jobs.recv_timeout(CHANGE_DELAY)
            } else {
                jobs.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            // Taken before looking at the shutdown flag: a later one cancels this token.
            let cancel = self.gate.index_token();
            if self.shared.cancelled() {
                return;
            }
            match job {
                Ok(first) => {
                    // The last panel state wins. An explicit rebuild still runs
                    // even if the user closes the panel before we get to it.
                    let mut rebuild = false;
                    for job in std::iter::once(first).chain(jobs.try_iter()) {
                        rebuild |= matches!(job, IndexJob::Rebuild);
                        release_pending = matches!(job, IndexJob::Close);
                    }
                    if release_pending && !rebuild {
                        continue;
                    }
                    if rebuild || !self.open_saved(&cancel) {
                        self.rebuild(&cancel);
                    } else {
                        self.look_for_missing(&cancel);
                        self.update(&cancel);
                    }
                }
                Err(RecvTimeoutError::Timeout) if release_pending => {
                    // This worker is the sole writer. Never unmap in the middle of
                    // a refresh or discard changes queued for the next opening.
                    self.index.release_saved();
                    release_pending = false;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.index.status().complete && !self.shared.index_changes.lock().is_empty()
                    {
                        self.update(&cancel);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Serve the saved index, unless this process already has its latest generation.
    /// Returns `false` if there is nothing usable, so it has to be built.
    fn open_saved(&self, cancel: &CancelToken) -> bool {
        let complete = self.index.status().complete;
        let Some(store) = &self.store else {
            return complete;
        };
        if complete && self.index.is_current(store) {
            return true;
        }
        if !self.index.load(store).is_ok_and(|entries| entries > 0) {
            return false;
        }
        self.announce();
        if self.index.verify(store, cancel) {
            return true;
        }
        tracing::warn!("the saved global index is damaged; rebuilding it");
        self.index.clear();
        false
    }

    /// Note which of the files and folders opened most are gone: they come first, so they
    /// do not wait for the check of the directory they were in.
    fn look_for_missing(&self, cancel: &CancelToken) {
        let query = self.active_query.lock().clone();
        let Some((_, query)) = query.filter(|(_, query)| !query.usage.is_empty()) else {
            return;
        };
        for path in self.index.used_paths(&query.usage) {
            if cancel.is_cancelled() {
                return;
            }
            // A server that does not answer would hold every other check.
            if crate::mounts::is_network_or_automount(&path) {
                continue;
            }
            let found = path.symlink_metadata();
            if found.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
                self.shared.entries_changed([path.as_path()]);
            }
        }
    }

    /// Apply what Cajonera knows, then check the directories that were not checked lately.
    fn update(&self, cancel: &CancelToken) {
        let changes = std::mem::take(&mut *self.shared.index_changes.lock());
        if self.index.build_age() > BUILD_AGE {
            self.rebuild(cancel);
            return;
        }
        let due = [
            (IndexTier::Hot, HOT_AGE),
            (IndexTier::Normal, REST_AGE),
            (IndexTier::Cold, REST_AGE),
        ]
        .into_iter()
        .filter(|(tier, age)| changes.overflowed() || self.index.age(*tier) > *age)
        .map(|(tier, _)| tier);
        let due: Vec<IndexTier> = due.collect();
        if changes.is_empty() && due.is_empty() {
            return;
        }

        let update = self.store.as_ref().and_then(IndexStore::begin_update);
        if let Some(store) = &self.store {
            // Another Cajonera is saving the index: its result is loaded next time.
            if update.is_none() {
                self.shared.index_changes.lock().restore(changes);
                return;
            }
            // It may also have finished since this one was opened. Never save over that.
            if !self.index.is_current(store) && self.index.load(store).is_err() {
                self.shared.index_changes.lock().restore(changes);
                return;
            }
        }
        let roots = self.roots.clone().unwrap_or_else(IndexRoots::discover);
        let update = update.as_ref();
        let finish = |result: std::io::Result<bool>, save_times: bool| match result {
            Ok(changed) => {
                if changed || save_times {
                    self.save(&self.index, update);
                }
                if changed {
                    self.announce();
                }
                true
            }
            Err(error) => {
                if !cancel.is_cancelled() {
                    tracing::warn!(%error, "could not refresh the global index");
                }
                false
            }
        };

        if !changes.is_empty()
            && !finish(
                self.index.apply_changes(&changes, &roots, update, cancel),
                false,
            )
        {
            self.shared.index_changes.lock().restore(changes);
            return;
        }
        for tier in due {
            let is_long = tier != IndexTier::Hot;
            if is_long && !self.index.status().indexing {
                self.index.set_indexing(true);
                self.shared
                    .try_send(UiEvent::GlobalIndexProgress(self.index.status()));
            }
            // Times of the quick check are not worth a write: it is repeated anyway.
            if !finish(
                self.index.refresh_tier(tier, &roots, update, cancel),
                is_long,
            ) {
                break;
            }
        }
        self.index.set_indexing(false);
        self.shared
            .send(UiEvent::GlobalIndexProgress(self.index.status()));
    }

    fn save(&self, index: &GlobalIndex, update: Option<&IndexUpdate>) {
        if let Some(update) = update
            && let Err(error) = index.save(update)
        {
            tracing::warn!(%error, "could not save the global index");
        }
    }

    /// Scan the whole PC. Existing results stay until the new ones are complete.
    fn rebuild(&self, cancel: &CancelToken) {
        if cancel.is_cancelled() {
            return;
        }
        // The scan sees everything that happened until now.
        std::mem::take(&mut *self.shared.index_changes.lock());
        let roots = self.roots.clone().unwrap_or_else(IndexRoots::discover);
        // Without the lock, another Cajonera is saving its own index right now, so this one
        // stays in memory.
        let update = self.store.as_ref().and_then(IndexStore::begin_update);
        let update = update.as_ref();

        if self.index.status().indexed_entries > 0 {
            self.index.set_indexing(true);
            self.shared
                .try_send(UiEvent::GlobalIndexProgress(self.index.status()));
            let staging = GlobalIndex::new();
            staging.build(&roots, update, cancel, |_| {});
            if cancel.is_cancelled() {
                self.index.set_indexing(false);
                return;
            }
            self.save(&staging, update);
            self.index.replace_from(&staging);
            self.announce();
            return;
        }

        // Nothing to show yet: stream segments live so personal files become searchable in
        // milliseconds.
        self.shared
            .try_send(UiEvent::GlobalIndexProgress(self.index.status()));
        let last_progress = Mutex::new(None);
        let last_requery = Mutex::new(None);
        let due = |last: &Mutex<Option<Instant>>, every: Duration| {
            let mut last = last.lock();
            let now = Instant::now();
            let due = last.is_none_or(|last| now.duration_since(last) >= every);
            if due {
                *last = Some(now);
            }
            due
        };
        self.index.build(&roots, update, cancel, |_count| {
            if cancel.is_cancelled() {
                return;
            }
            if due(&last_progress, Duration::from_millis(80)) {
                self.shared
                    .try_send(UiEvent::GlobalIndexProgress(self.index.status()));
            }
            if due(&last_requery, Duration::from_millis(160)) {
                self.run_active_query();
            }
        });
        if !cancel.is_cancelled() {
            self.save(&self.index, update);
            self.announce();
        }
    }
}

#[test]
fn idle_close_unmaps_the_index_and_reopen_applies_pending_changes() {
    struct NoopWake;
    impl super::Wake for NoopWake {
        fn wake(&self) {}
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("files");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("first.txt"), b"").unwrap();
    let shared = Arc::new(Shared {
        events: bounded(8).0,
        wake: Arc::new(NoopWake),
        cancel: CancelToken::default(),
        show_hidden: Default::default(),
        index_changes: Mutex::default(),
        secret_sessions: Default::default(),
        secret_unlocks: Default::default(),
        secret_searches: Default::default(),
        secret_cancels: Default::default(),
        passwords: Default::default(),
    });
    let config = Config {
        global_index_cache: Some(dir.path().join("index")),
        global_index_roots: Some(IndexRoots {
            hot: vec![root.clone()],
            ..Default::default()
        }),
        ..Config::default()
    };
    let mut search = GlobalSearchController::new(shared, &config);
    let context = Arc::clone(&search.context);
    search.close();
    assert!(search.index_thread.is_none() && search.query_thread.is_none());
    context.rebuild(&CancelToken::default());
    assert_eq!(context.index.status().indexed_entries, 1);
    search.cancel_query();
    assert!(context.index.status().complete);

    let second = root.join("second.txt");
    std::fs::write(&second, b"").unwrap();
    context.shared.index_changes.lock().entry(&second);
    let (tx, jobs) = unbounded();
    search.index_tx = Some(tx);
    search.close();
    let worker = Arc::clone(&context);
    search.index_thread = Some(std::thread::spawn(move || {
        worker.index_worker(&jobs, Duration::ZERO)
    }));
    let wait = |count| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while context.index.status().indexed_entries != count {
            assert!(Instant::now() < deadline, "expected {count} entries");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(0);
    assert!(!context.shared.index_changes.lock().is_empty());
    search.ensure_index(false);
    wait(2);
}
