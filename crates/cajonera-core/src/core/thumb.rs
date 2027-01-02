//! Thumbnail host: one thread that lazily starts the decode pool, turns visible-row
//! requests into keyed queue entries and forwards ready thumbnails as UI events.
//!
//! Requests are bounded and coalesced by the thumbnail queue itself: a full channel
//! drops the request, and the row asks again when it becomes visible.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, bounded, select};

use crate::events::{ThumbClass, ThumbKey, UiEvent};
use crate::ids::Generation;
use crate::thumb::{ThumbOutcome, ThumbRequest, ThumbResult, ThumbService, ThumbServiceConfig};

use super::{Config, Shared};

enum ThumbIntake {
    Request(ThumbRequest),
    CancelBefore(Generation),
}

/// Front-end of the thumbnail subsystem. Dropping it stops the host thread and the
/// decode workers.
pub(crate) struct ThumbHost {
    intake: Option<Sender<ThumbIntake>>,
    thread: Option<JoinHandle<()>>,
    cache_root: Option<PathBuf>,
    config: ThumbServiceConfig,
    shared: Arc<Shared>,
    floor: Option<Generation>,
}

impl ThumbHost {
    pub(crate) fn new(config: &Config, shared: Arc<Shared>) -> Self {
        Self {
            intake: None,
            thread: None,
            cache_root: config.thumb_cache.clone(),
            config: ThumbServiceConfig {
                workers: config.thumbnail_threads,
                renderer: config.thumbnail_renderer,
                ..ThumbServiceConfig::default()
            },
            shared,
            floor: None,
        }
    }

    fn sender(&mut self, generation: Generation) -> Option<&Sender<ThumbIntake>> {
        if self.floor.is_some_and(|floor| generation < floor) {
            return None;
        }
        if self.intake.is_none() {
            let cache_root = self.cache_root.take()?;
            let shared = self.shared.clone();
            let config = self.config.clone();
            let (intake, requests) = bounded(256);
            match std::thread::Builder::new()
                .name("cajonera-thumb-host".to_owned())
                .spawn(move || thumb_host(requests, shared, cache_root, config))
            {
                Ok(thread) => {
                    self.thread = Some(thread);
                    self.intake = Some(intake);
                }
                Err(error) => tracing::warn!(%error, "thumbnail host unavailable"),
            }
        }
        self.intake.as_ref()
    }

    /// Request a thumbnail whose key the UI already computed.
    pub(crate) fn request_key(
        &mut self,
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    ) {
        if let Some(intake) = self.sender(generation) {
            let _ = intake.try_send(ThumbIntake::Request(ThumbRequest::visible(
                key, source, class, generation,
            )));
        }
    }

    /// Request a thumbnail by path: the worker pool stats the file off both the UI
    /// thread and the host forwarding loop, then derives the cache key from metadata.
    pub(crate) fn request_path(
        &mut self,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    ) {
        if let Some(intake) = self.sender(generation) {
            let _ = intake.try_send(ThumbIntake::Request(ThumbRequest::visible_path(
                source, class, generation,
            )));
        }
    }

    /// Cancel every queued thumbnail request older than `generation`.
    pub(crate) fn cancel_before(&mut self, generation: Generation) {
        self.floor = Some(self.floor.map_or(generation, |floor| floor.max(generation)));
        if let Some(intake) = &self.intake {
            let _ = intake.try_send(ThumbIntake::CancelBefore(generation));
        }
    }

    pub(crate) fn shutdown(&mut self) {
        self.intake.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ThumbHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn thumb_host(
    intake: Receiver<ThumbIntake>,
    shared: Arc<Shared>,
    cache_root: PathBuf,
    config: ThumbServiceConfig,
) {
    let (results_tx, results_rx) = bounded(128);
    let mut service = match ThumbService::start(cache_root, config, results_tx) {
        Ok(service) => service,
        Err(error) => {
            tracing::warn!(%error, "thumbnail service unavailable");
            return;
        }
    };
    loop {
        select! {
            recv(intake) -> message => match message {
                Ok(ThumbIntake::Request(request)) => { service.request(request); }
                Ok(ThumbIntake::CancelBefore(generation)) => service.cancel_before(generation),
                Err(_) => break,
            },
            recv(results_rx) -> result => match result {
                Ok(result) => forward_thumb(&shared, result),
                Err(_) => break,
            },
        }
    }
    service.shutdown();
    for result in results_rx {
        forward_thumb(&shared, result);
    }
}

fn forward_thumb(shared: &Shared, result: ThumbResult) {
    if let ThumbOutcome::Ready {
        width,
        height,
        rgba,
        size,
        ..
    } = result.outcome
    {
        shared.try_send(UiEvent::ThumbReady {
            generation: result.generation,
            key: result.key,
            width,
            height,
            rgba,
            size,
        });
    }
}

#[test]
fn disabled_and_stale_requests_do_not_start_the_host() {
    struct NoopWake;
    impl super::Wake for NoopWake {
        fn wake(&self) {}
    }
    let shared = Arc::new(Shared {
        events: bounded(1).0,
        wake: Arc::new(NoopWake),
        cancel: Default::default(),
        show_hidden: Default::default(),
        index_changes: Default::default(),
        secret_sessions: Default::default(),
        secret_unlocks: Default::default(),
        secret_searches: Default::default(),
        secret_cancels: Default::default(),
        passwords: Default::default(),
    });
    let mut host = ThumbHost::new(&Config::default(), shared);
    assert!(host.sender(Generation(1)).is_none());
    let dir = tempfile::tempdir().unwrap();
    host.cache_root = Some(dir.path().to_owned());
    host.cancel_before(Generation(3));
    host.cancel_before(Generation(2));
    assert!(host.sender(Generation(2)).is_none());
    assert!(host.thread.is_none());
    assert!(host.sender(Generation(3)).is_some());
    host.shutdown();
    assert!(host.thread.is_none());
}
