//! PC-wide global search controller: saved index, background indexer that keeps
//! serving the previous results, and latest-wins parallel query runner.
//!
//! Zero threads or memory are allocated at startup until `EnsureGlobalIndex` or
//! `GlobalSearch` is sent.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, bounded};
use parking_lot::Mutex;

use crate::events::UiEvent;
use crate::ids::{CancelToken, Generation};
use crate::search::{GlobalIndex, GlobalSearchQuery, IndexRoots, IndexStore};

use super::{Config, Shared};

/// Maximum age before a saved index triggers a silent background refresh.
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
    store: Option<Arc<IndexStore>>,
    roots: Option<IndexRoots>,
    gate: Arc<GlobalSearchGate>,
    active_query: Arc<Mutex<Option<(Generation, GlobalSearchQuery)>>>,
    query_tx: Option<Sender<QueryJob>>,
    query_thread: Option<JoinHandle<()>>,
    index_thread: Option<JoinHandle<()>>,
}

impl GlobalSearchController {
    pub(crate) fn new(shared: Arc<Shared>, config: &Config) -> Self {
        Self {
            shared,
            index: Arc::new(GlobalIndex::new()),
            store: config
                .global_index_cache
                .as_ref()
                .map(|dir| Arc::new(IndexStore::new(dir))),
            roots: config.global_index_roots.clone(),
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
        let store = self.store.clone();
        let roots = self.roots.clone();
        let shared = Arc::clone(&self.shared);
        let active_query = Arc::clone(&self.active_query);
        let gate = Arc::clone(&self.gate);
        let query_tx = self.ensure_query_worker();

        match std::thread::Builder::new()
            .name("cajonera-global-index".to_owned())
            .spawn(move || {
                let store = store.as_deref();
                // Fast path: open the saved index so searches work at once.
                if !force_rebuild
                    && !index.status().complete
                    && let Some(store) = store
                    && index.load(store).is_ok_and(|entries| entries > 0)
                {
                    shared.send(UiEvent::GlobalIndexProgress(index.status()));
                    trigger_requery(&active_query, &gate, &query_tx);
                    let is_fresh = store.age().is_some_and(|age| age < CACHE_REFRESH_AGE);
                    if index.verify(store, &cancel) {
                        if is_fresh {
                            return;
                        }
                    } else {
                        tracing::warn!("the saved global index is damaged; rebuilding it");
                        index.clear();
                    }
                }

                if shared.cancelled() || cancel.is_cancelled() {
                    return;
                }
                // Without the lock, another Cajonera is saving its own index right now:
                // keep serving the saved one, or build one in memory if there is none.
                let roots = roots.unwrap_or_else(IndexRoots::discover);
                let update = store.and_then(IndexStore::begin_update);
                let save = |index: &GlobalIndex| {
                    if let Some(update) = &update
                        && let Err(error) = index.save(update)
                    {
                        tracing::warn!(%error, "could not save the global index");
                    }
                };

                if index.status().indexed_entries > 0 {
                    if update.is_none() && store.is_some() && !force_rebuild {
                        return;
                    }
                    // Keep serving the previous results while building the new ones.
                    index.set_indexing(true);
                    shared.try_send(UiEvent::GlobalIndexProgress(index.status()));
                    let staging = GlobalIndex::new();
                    staging.build(roots, update.as_ref(), &cancel, |_| {});
                    if !shared.cancelled() && !cancel.is_cancelled() {
                        save(&staging);
                        index.replace_from(&staging);
                        shared.send(UiEvent::GlobalIndexProgress(index.status()));
                        trigger_requery(&active_query, &gate, &query_tx);
                    } else {
                        index.set_indexing(false);
                    }
                    return;
                }

                // Cold start (nothing saved yet): stream segments live into `index`
                // so Tier 0 user files become searchable in milliseconds.
                let last_progress = Mutex::new(Instant::now() - Duration::from_secs(1));
                let last_requery = Mutex::new(Instant::now() - Duration::from_secs(1));
                shared.try_send(UiEvent::GlobalIndexProgress(index.status()));

                index.build(roots, update.as_ref(), &cancel, |_count| {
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
                    save(&index);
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
