//! Search runners: latest-wins, streaming, cancellable.
//!
//! One worker streams directly to the bounded UI queue, then sends its
//! own terminal event. This keeps completion ordered after the last batch.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use parking_lot::Mutex;

use crate::events::{FsError, SearchOutcome, SearchQuery, UiEvent};
use crate::ids::{Generation, SearchId};
use crate::search::{SearchHandle, SearchJob, SearchOptions};

use super::Shared;

struct ActiveSearch {
    id: SearchId,
    generation: Generation,
    handle: SearchHandle,
}

/// Cancellation slot of the running search, shared with the handle owner.
#[derive(Default)]
pub(crate) struct SearchGate {
    current: Mutex<Option<ActiveSearch>>,
}

impl SearchGate {
    /// Cancel the running search, if any.
    pub(crate) fn cancel(&self) {
        if let Some(search) = self.current.lock().take() {
            search.handle.cancel();
        }
    }

    /// Cancel the running search only when it is `id`.
    pub(crate) fn cancel_id(&self, id: SearchId) {
        let mut current = self.current.lock();
        if current.as_ref().is_some_and(|search| search.id == id)
            && let Some(search) = current.take()
        {
            search.handle.cancel();
        }
    }

    fn begin(&self, id: SearchId, generation: Generation, handle: SearchHandle) {
        *self.current.lock() = Some(ActiveSearch {
            id,
            generation,
            handle,
        });
    }

    fn clear_if_current(&self, id: SearchId, generation: Generation) {
        let mut current = self.current.lock();
        if current
            .as_ref()
            .is_some_and(|search| search.id == id && search.generation == generation)
        {
            *current = None;
        }
    }
}

/// Owns the search threads while the dispatcher is alive.
pub(crate) struct SearchController {
    shared: Arc<Shared>,
    gate: Arc<SearchGate>,
    threads: Vec<JoinHandle<()>>,
}

impl SearchController {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            gate: Arc::new(SearchGate::default()),
            threads: Vec::new(),
        }
    }

    pub(crate) fn gate(&self) -> Arc<SearchGate> {
        Arc::clone(&self.gate)
    }

    /// Cancel the running search only when it is `id`.
    pub(crate) fn cancel_id(&self, id: SearchId) {
        self.gate.cancel_id(id);
    }

    /// Start the search for `id`, cancelling the previous one first.
    pub(crate) fn start(
        &mut self,
        id: SearchId,
        root: PathBuf,
        query: SearchQuery,
        generation: Generation,
    ) {
        self.gate.cancel();
        self.prune();

        let options = SearchOptions::from_query(root, &query, self.shared.show_hidden());
        let job = match SearchJob::new(options) {
            Ok(job) => job,
            Err(error) => {
                self.shared.send(UiEvent::SearchDone {
                    id,
                    generation,
                    outcome: SearchOutcome::Failed(FsError::Io {
                        path: PathBuf::new(),
                        source: io::Error::new(io::ErrorKind::InvalidInput, error.to_string()),
                    }),
                });
                return;
            }
        };
        self.gate.begin(id, generation, job.handle());

        let shared = Arc::clone(&self.shared);
        let gate = Arc::clone(&self.gate);
        match std::thread::Builder::new()
            .name("cajonera-search".to_owned())
            .spawn(move || {
                let summary = job.run_ui(|hits| {
                    super::event::send_event(
                        &shared.events,
                        shared.wake.as_ref(),
                        || shared.cancelled() || job.is_cancelled(),
                        UiEvent::SearchBatch {
                            id,
                            generation,
                            hits,
                        },
                    )
                });
                gate.clear_if_current(id, generation);
                shared.send(UiEvent::SearchDone {
                    id,
                    generation,
                    outcome: summary.outcome(),
                });
            }) {
            Ok(thread) => self.threads.push(thread),
            Err(error) => {
                tracing::warn!(%error, "could not start the search runner");
                self.gate.clear_if_current(id, generation);
                self.shared.send(UiEvent::SearchDone {
                    id,
                    generation,
                    outcome: SearchOutcome::Cancelled,
                });
            }
        }
    }

    fn prune(&mut self) {
        let mut running = Vec::new();
        for thread in self.threads.drain(..) {
            if thread.is_finished() {
                let _ = thread.join();
            } else {
                running.push(thread);
            }
        }
        self.threads = running;
    }

    /// Cancel the running search and join every search thread.
    pub(crate) fn shutdown(&mut self) {
        self.gate.cancel();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for SearchController {
    fn drop(&mut self) {
        self.shutdown();
    }
}
