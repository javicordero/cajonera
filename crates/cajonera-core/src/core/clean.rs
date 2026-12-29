//! Free Up Space scan runners: latest-wins, streaming, cancellable.
//!
//! One worker thread scans the curated allowlist off the UI thread and streams
//! progress and discovered items through the bounded UI event channel, followed
//! by a terminal `CleanScanDone` event.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use parking_lot::Mutex;

use crate::clean::{
    CleanScanOutcome, DiskUsageOutcome, HeavyScanOptions, default_targets, scan_disk_usage,
    scan_heavy_items, scan_targets,
};
use crate::events::UiEvent;
use crate::ids::{CancelToken, CleanScanId, Generation};

use super::Shared;

struct ActiveCleanScan {
    id: CleanScanId,
    generation: Generation,
    cancel: CancelToken,
}

/// Cancellation slots of the running clean, heavy, and disk-usage scans, shared with [`super::CoreHandle`].
#[derive(Default)]
pub(crate) struct CleanGate {
    current: Mutex<Option<ActiveCleanScan>>,
    heavy: Mutex<Option<ActiveCleanScan>>,
    disk_usage: Mutex<Option<ActiveCleanScan>>,
}

impl CleanGate {
    pub(crate) fn cancel(&self) {
        if let Some(active) = self.current.lock().take() {
            active.cancel.cancel();
        }
        if let Some(active) = self.heavy.lock().take() {
            active.cancel.cancel();
        }
        if let Some(active) = self.disk_usage.lock().take() {
            active.cancel.cancel();
        }
    }

    pub(crate) fn cancel_id(&self, id: CleanScanId) {
        let mut current = self.current.lock();
        if current.as_ref().is_some_and(|scan| scan.id == id)
            && let Some(active) = current.take()
        {
            active.cancel.cancel();
        }
    }

    pub(crate) fn cancel_heavy(&self) {
        if let Some(active) = self.heavy.lock().take() {
            active.cancel.cancel();
        }
    }

    pub(crate) fn cancel_heavy_id(&self, id: CleanScanId) {
        let mut current = self.heavy.lock();
        if current.as_ref().is_some_and(|scan| scan.id == id)
            && let Some(active) = current.take()
        {
            active.cancel.cancel();
        }
    }

    pub(crate) fn cancel_disk_usage(&self) {
        if let Some(active) = self.disk_usage.lock().take() {
            active.cancel.cancel();
        }
    }

    pub(crate) fn cancel_disk_usage_id(&self, id: CleanScanId) {
        let mut current = self.disk_usage.lock();
        if current.as_ref().is_some_and(|scan| scan.id == id)
            && let Some(active) = current.take()
        {
            active.cancel.cancel();
        }
    }

    fn begin(&self, id: CleanScanId, generation: Generation, cancel: CancelToken) {
        *self.current.lock() = Some(ActiveCleanScan {
            id,
            generation,
            cancel,
        });
    }

    fn begin_heavy(&self, id: CleanScanId, generation: Generation, cancel: CancelToken) {
        *self.heavy.lock() = Some(ActiveCleanScan {
            id,
            generation,
            cancel,
        });
    }

    fn begin_disk_usage(&self, id: CleanScanId, generation: Generation, cancel: CancelToken) {
        *self.disk_usage.lock() = Some(ActiveCleanScan {
            id,
            generation,
            cancel,
        });
    }

    fn clear_if_current(&self, id: CleanScanId, generation: Generation) {
        let mut current = self.current.lock();
        if current
            .as_ref()
            .is_some_and(|scan| scan.id == id && scan.generation == generation)
        {
            *current = None;
        }
    }

    fn clear_heavy_if_current(&self, id: CleanScanId, generation: Generation) {
        let mut current = self.heavy.lock();
        if current
            .as_ref()
            .is_some_and(|scan| scan.id == id && scan.generation == generation)
        {
            *current = None;
        }
    }

    fn clear_disk_usage_if_current(&self, id: CleanScanId, generation: Generation) {
        let mut current = self.disk_usage.lock();
        if current
            .as_ref()
            .is_some_and(|scan| scan.id == id && scan.generation == generation)
        {
            *current = None;
        }
    }
}

/// Owns the clean-scan worker threads while the dispatcher is alive.
pub(crate) struct CleanController {
    shared: Arc<Shared>,
    gate: Arc<CleanGate>,
    threads: Vec<JoinHandle<()>>,
}

impl CleanController {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            gate: Arc::new(CleanGate::default()),
            threads: Vec::new(),
        }
    }

    pub(crate) fn gate(&self) -> Arc<CleanGate> {
        Arc::clone(&self.gate)
    }

    pub(crate) fn cancel_id(&self, id: CleanScanId) {
        self.gate.cancel_id(id);
    }

    pub(crate) fn cancel_heavy_id(&self, id: CleanScanId) {
        self.gate.cancel_heavy_id(id);
    }

    pub(crate) fn cancel_disk_usage_id(&self, id: CleanScanId) {
        self.gate.cancel_disk_usage_id(id);
    }

    /// Start a new recursive disk usage scan rooted at `root`, cancelling any prior one.
    pub(crate) fn start_disk_usage(
        &mut self,
        id: CleanScanId,
        generation: Generation,
        root: PathBuf,
    ) {
        self.gate.cancel_disk_usage();
        self.prune();

        let cancel = CancelToken::default();
        self.gate.begin_disk_usage(id, generation, cancel.clone());

        let shared = Arc::clone(&self.shared);
        let gate = Arc::clone(&self.gate);
        match std::thread::Builder::new()
            .name("cajonera-disk-usage".to_owned())
            .spawn(move || {
                let outcome = scan_disk_usage(&root, &cancel, |progress| {
                    shared.try_send(UiEvent::DiskUsageProgress {
                        id,
                        generation,
                        progress,
                    });
                });
                gate.clear_disk_usage_if_current(id, generation);
                shared.send(UiEvent::DiskUsageDone {
                    id,
                    generation,
                    outcome,
                });
            }) {
            Ok(thread) => self.threads.push(thread),
            Err(error) => {
                tracing::warn!(%error, "could not start the disk usage scan worker");
                self.gate.clear_disk_usage_if_current(id, generation);
                self.shared.send(UiEvent::DiskUsageDone {
                    id,
                    generation,
                    outcome: DiskUsageOutcome::Cancelled,
                });
            }
        }
    }

    /// Start a new heavy-items review scan, cancelling any previous heavy scan first.
    pub(crate) fn start_heavy(&mut self, id: CleanScanId, generation: Generation) {
        self.gate.cancel_heavy();
        self.prune();

        let cancel = CancelToken::default();
        self.gate.begin_heavy(id, generation, cancel.clone());

        let shared = Arc::clone(&self.shared);
        let gate = Arc::clone(&self.gate);
        match std::thread::Builder::new()
            .name("cajonera-heavy-scan".to_owned())
            .spawn(move || {
                let options = HeavyScanOptions::discover();
                let outcome = scan_heavy_items(&options, &cancel, |item| {
                    let _ = super::event::send_event(
                        &shared.events,
                        shared.wake.as_ref(),
                        || shared.cancelled() || cancel.is_cancelled(),
                        UiEvent::HeavyScanItem {
                            id,
                            generation,
                            item,
                        },
                    );
                });
                gate.clear_heavy_if_current(id, generation);
                shared.send(UiEvent::HeavyScanDone {
                    id,
                    generation,
                    outcome,
                });
            }) {
            Ok(thread) => self.threads.push(thread),
            Err(error) => {
                tracing::warn!(%error, "could not start the heavy scan worker");
                self.gate.clear_heavy_if_current(id, generation);
                self.shared.send(UiEvent::HeavyScanDone {
                    id,
                    generation,
                    outcome: CleanScanOutcome::Cancelled,
                });
            }
        }
    }

    /// Start a new scan, cancelling any previous scan first.
    pub(crate) fn start(&mut self, id: CleanScanId, generation: Generation) {
        self.gate.cancel();
        self.prune();

        let cancel = CancelToken::default();
        self.gate.begin(id, generation, cancel.clone());

        let shared = Arc::clone(&self.shared);
        let gate = Arc::clone(&self.gate);
        match std::thread::Builder::new()
            .name("cajonera-clean".to_owned())
            .spawn(move || {
                let targets = default_targets();
                let outcome = scan_targets(
                    &targets,
                    &cancel,
                    |progress| {
                        shared.try_send(UiEvent::CleanScanProgress {
                            id,
                            generation,
                            progress,
                        });
                    },
                    |item| {
                        let _ = super::event::send_event(
                            &shared.events,
                            shared.wake.as_ref(),
                            || shared.cancelled() || cancel.is_cancelled(),
                            UiEvent::CleanScanItem {
                                id,
                                generation,
                                item,
                            },
                        );
                    },
                );
                gate.clear_if_current(id, generation);
                shared.send(UiEvent::CleanScanDone {
                    id,
                    generation,
                    outcome,
                });
            }) {
            Ok(thread) => self.threads.push(thread),
            Err(error) => {
                tracing::warn!(%error, "could not start the clean scan worker");
                self.gate.clear_if_current(id, generation);
                self.shared.send(UiEvent::CleanScanDone {
                    id,
                    generation,
                    outcome: CleanScanOutcome::Cancelled,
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

    pub(crate) fn shutdown(&mut self) {
        self.gate.cancel();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for CleanController {
    fn drop(&mut self) {
        self.shutdown();
    }
}
