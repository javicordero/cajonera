//! PC-wide global search controller: flat binary disk cache + zero-downtime
//! background indexer + latest-wins parallel query runner.
//!
//! Zero threads or memory are allocated at startup until `EnsureGlobalIndex` or
//! `GlobalSearch` is sent.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Sender, bounded};
use parking_lot::Mutex;

use crate::events::UiEvent;
use crate::ids::{CancelToken, Generation};
use crate::search::{GlobalIndex, GlobalSearchQuery};

use super::Shared;

/// Maximum age before a warm disk cache triggers a silent background refresh.
const CACHE_REFRESH_AGE: Duration = Duration::from_secs(180);

struct QueryJob {
    generation: Generation,
    query: GlobalSearchQuery,
    cancel: CancelToken,
}

/// Shared cancellation gate so `CoreHandle::shutdown` can stop indexing immediately.
#[derive(Default)]
pub(crate) struct GlobalSearchGate {
    index_cancel: Mutex<Option<CancelToken>>,
    query_cancel: Mutex<Option<CancelToken>>,
}

impl GlobalSearchGate {
    pub(crate) fn cancel_all(&self) {
        if let Some(tok) = self.index_cancel.lock().take() {
            tok.cancel();
        }
        if let Some(tok) = self.query_cancel.lock().take() {
            tok.cancel();
        }
    }

    fn set_index(&self, tok: CancelToken) {
        if let Some(prev) = self.index_cancel.lock().replace(tok) {
            prev.cancel();
        }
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
    shared: Arc<Shared>,
    index: Arc<GlobalIndex>,
    cache_path: Option<PathBuf>,
    gate: Arc<GlobalSearchGate>,
    active_query: Arc<Mutex<Option<(Generation, GlobalSearchQuery)>>>,
    query_tx: Option<Sender<QueryJob>>,
    query_thread: Option<JoinHandle<()>>,
    index_thread: Option<JoinHandle<()>>,
}

impl GlobalSearchController {
    pub(crate) fn new(shared: Arc<Shared>, cache_path: Option<PathBuf>) -> Self {
        Self {
            shared,
            index: Arc::new(GlobalIndex::new()),
            cache_path,
            gate: Arc::new(GlobalSearchGate::default()),
            active_query: Arc::new(Mutex::new(None)),
            query_tx: None,
            query_thread: None,
            index_thread: None,
        }
    }

    pub(crate) fn gate(&self) -> Arc<GlobalSearchGate> {
        Arc::clone(&self.gate)
    }

    /// Start building the PC-wide index if it is not already built or running
    /// (or restart it if `force_rebuild` is true).
    pub(crate) fn ensure_index(&mut self, force_rebuild: bool) {
        let status = self.index.status();
        if !force_rebuild && (status.indexing || status.complete) {
            self.shared.try_send(UiEvent::GlobalIndexProgress(status));
            return;
        }
        // Cancel any previous index run and join it before starting a rebuild.
        if let Some(prev) = self.gate.index_cancel.lock().take() {
            prev.cancel();
        }
        if let Some(handle) = self.index_thread.take() {
            let _ = handle.join();
        }

        let cancel = CancelToken::default();
        self.gate.set_index(cancel.clone());

        let index = Arc::clone(&self.index);
        let cache_path = self.cache_path.clone();
        let shared = Arc::clone(&self.shared);
        let active_query = Arc::clone(&self.active_query);
        let gate = Arc::clone(&self.gate);
        let query_tx = self.ensure_query_worker();

        match std::thread::Builder::new()
            .name("cajonera-global-index".to_owned())
            .spawn(move || {
                // Fast path: load warm binary cache from disk in ~40–60 ms so
                // searches are immediately instant!
                let mut had_warm_cache = false;
                if !force_rebuild
                    && index.status().indexed_entries == 0
                    && let Some(path) = &cache_path
                    && let Ok(loaded) = index.load_from_file(path)
                    && loaded > 0
                {
                    had_warm_cache = true;
                    let cache_is_fresh = cache_age(path).is_some_and(|age| age < CACHE_REFRESH_AGE);
                    shared.send(UiEvent::GlobalIndexProgress(index.status()));
                    trigger_requery(&active_query, &gate, &query_tx);
                    if cache_is_fresh {
                        return;
                    }
                }

                if shared.cancelled() || cancel.is_cancelled() {
                    return;
                }

                let already_warm = had_warm_cache || index.status().indexed_entries > 0;
                if already_warm {
                    // Double-buffered background refresh: keep serving the warm
                    // cached entries with zero flicker while building fresh shards.
                    index.set_indexing(true);
                    shared.try_send(UiEvent::GlobalIndexProgress(index.status()));
                    let staging = GlobalIndex::new();
                    staging.build_pc(&cancel, |_| {});
                    if !shared.cancelled() && !cancel.is_cancelled() {
                        index.replace_from(&staging);
                        if let Some(path) = &cache_path {
                            let _ = index.save_to_file(path);
                        }
                        shared.send(UiEvent::GlobalIndexProgress(index.status()));
                        trigger_requery(&active_query, &gate, &query_tx);
                    } else {
                        index.set_indexing(false);
                    }
                    return;
                }

                // Cold start (no cache on disk yet): stream shards live into `index`
                // so Tier 0 user files become searchable in milliseconds.
                let last_progress = Mutex::new(Instant::now() - Duration::from_secs(1));
                let last_requery = Mutex::new(Instant::now() - Duration::from_secs(1));
                shared.try_send(UiEvent::GlobalIndexProgress(index.status()));

                index.build_pc(&cancel, |_count| {
                    if shared.cancelled() || cancel.is_cancelled() {
                        return;
                    }
                    let now = Instant::now();
                    let emit_progress = {
                        let mut last = last_progress.lock();
                        if now.duration_since(*last) >= Duration::from_millis(80) {
                            *last = now;
                            true
                        } else {
                            false
                        }
                    };
                    if emit_progress {
                        shared.try_send(UiEvent::GlobalIndexProgress(index.status()));
                    }
                    let emit_requery = {
                        let mut last = last_requery.lock();
                        if now.duration_since(*last) >= Duration::from_millis(160) {
                            *last = now;
                            true
                        } else {
                            false
                        }
                    };
                    if emit_requery {
                        trigger_requery(&active_query, &gate, &query_tx);
                    }
                });

                if !shared.cancelled() && !cancel.is_cancelled() {
                    if let Some(path) = &cache_path {
                        let _ = index.save_to_file(path);
                    }
                    shared.send(UiEvent::GlobalIndexProgress(index.status()));
                    trigger_requery(&active_query, &gate, &query_tx);
                }
            }) {
            Ok(handle) => self.index_thread = Some(handle),
            Err(error) => {
                tracing::warn!(%error, "could not start the global search indexer");
            }
        }
    }

    /// Run a query against the current index snapshot (latest generation wins).
    pub(crate) fn query(&mut self, generation: Generation, mut query: GlobalSearchQuery) {
        query.show_hidden = self.shared.show_hidden();
        *self.active_query.lock() = Some((generation, query.clone()));

        let status = self.index.status();
        if !status.indexing && !status.complete {
            self.ensure_index(false);
        }

        let cancel = CancelToken::default();
        self.gate.set_query(cancel.clone());

        if let Some(tx) = self.ensure_query_worker() {
            let _ = tx.try_send(QueryJob {
                generation,
                query,
                cancel,
            });
        }
    }

    /// Cancel any in-flight query and stop live re-querying during indexing.
    pub(crate) fn cancel_query(&mut self) {
        *self.active_query.lock() = None;
        self.gate.cancel_query();
    }

    fn ensure_query_worker(&mut self) -> Option<Sender<QueryJob>> {
        if let Some(tx) = &self.query_tx {
            return Some(tx.clone());
        }
        let (tx, rx) = bounded::<QueryJob>(16);
        let index = Arc::clone(&self.index);
        let shared = Arc::clone(&self.shared);
        match std::thread::Builder::new()
            .name("cajonera-global-query".to_owned())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        job.cancel.cancel();
                        job = newer;
                    }
                    if shared.cancelled() || job.cancel.is_cancelled() {
                        continue;
                    }
                    let result = index.query(&job.query, &job.cancel);
                    if !shared.cancelled() && !job.cancel.is_cancelled() {
                        shared.send(UiEvent::GlobalSearchResults {
                            generation: job.generation,
                            result,
                        });
                    }
                }
            }) {
            Ok(handle) => {
                self.query_tx = Some(tx.clone());
                self.query_thread = Some(handle);
                Some(tx)
            }
            Err(error) => {
                tracing::warn!(%error, "could not start the global search query worker");
                None
            }
        }
    }

    pub(crate) fn shutdown(&mut self) {
        *self.active_query.lock() = None;
        self.gate.cancel_all();
        self.query_tx = None;
        if let Some(handle) = self.query_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.index_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GlobalSearchController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn trigger_requery(
    active_query: &Mutex<Option<(Generation, GlobalSearchQuery)>>,
    gate: &GlobalSearchGate,
    query_tx: &Option<Sender<QueryJob>>,
) {
    if let Some((generation, query)) = active_query.lock().clone()
        && let Some(tx) = query_tx
    {
        let q_cancel = CancelToken::default();
        gate.set_query(q_cancel.clone());
        let _ = tx.try_send(QueryJob {
            generation,
            query,
            cancel: q_cancel,
        });
    }
}

fn cache_age(path: &Path) -> Option<Duration> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}
