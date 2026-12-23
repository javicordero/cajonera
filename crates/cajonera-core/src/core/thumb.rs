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

use super::{Config, CoreError, Shared};

enum ThumbIntake {
    Key {
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    },
    Path {
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    },
    CancelBefore(Generation),
}

/// Front-end of the thumbnail subsystem. Dropping it stops the host thread and the
/// decode workers.
pub(crate) struct ThumbHost {
    intake: Option<Sender<ThumbIntake>>,
    thread: Option<JoinHandle<()>>,
}

impl ThumbHost {
    pub(crate) fn start(config: &Config, shared: Arc<Shared>) -> Result<Self, CoreError> {
        let (intake, requests) = bounded(256);
        let cache_root = config.thumb_cache.clone();
        let service_config = ThumbServiceConfig {
            workers: config.thumbnail_threads,
            renderer: config.thumbnail_renderer,
            ..ThumbServiceConfig::default()
        };
        let thread = std::thread::Builder::new()
            .name("cajonera-thumb-host".to_owned())
            .spawn(move || thumb_host(requests, shared, cache_root, service_config))?;
        Ok(Self {
            intake: Some(intake),
            thread: Some(thread),
        })
    }

    /// Request a thumbnail whose key the UI already computed.
    pub(crate) fn request_key(
        &self,
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    ) {
        if let Some(intake) = &self.intake {
            let _ = intake.try_send(ThumbIntake::Key {
                key,
                source,
                class,
                generation,
            });
        }
    }

    /// Request a thumbnail by path: the host stats the file off the UI thread and
    /// derives the cache key from its metadata.
    pub(crate) fn request_path(&self, source: PathBuf, class: ThumbClass, generation: Generation) {
        if let Some(intake) = &self.intake {
            let _ = intake.try_send(ThumbIntake::Path {
                source,
                class,
                generation,
            });
        }
    }

    /// Cancel every queued thumbnail request older than `generation`.
    pub(crate) fn cancel_before(&self, generation: Generation) {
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
    cache_root: Option<PathBuf>,
    config: ThumbServiceConfig,
) {
    let Some(cache_root) = cache_root else {
        // Thumbnails are disabled: drain requests until the dispatcher is gone.
        for _ in intake {}
        return;
    };

    let (results_tx, results_rx) = bounded(128);
    let mut results_sender = Some(results_tx);
    let mut service: Option<ThumbService> = None;
    let mut cancel_before: Option<Generation> = None;
    let mut intake_open = true;
    let mut results_open = true;

    while intake_open || results_open {
        enum Incoming {
            Intake(Option<ThumbIntake>),
            Result(Option<ThumbResult>),
        }
        let incoming = match (intake_open, results_open) {
            (true, true) => select! {
                recv(intake) -> message => Incoming::Intake(message.ok()),
                recv(results_rx) -> message => Incoming::Result(message.ok()),
            },
            (true, false) => Incoming::Intake(intake.recv().ok()),
            (false, true) => Incoming::Result(results_rx.recv().ok()),
            (false, false) => break,
        };
        match incoming {
            Incoming::Intake(Some(request)) => {
                if let ThumbIntake::CancelBefore(generation) = request {
                    cancel_before =
                        Some(cancel_before.map_or(generation, |current| current.max(generation)));
                    if let Some(service) = &service {
                        service.cancel_before(generation);
                    }
                    continue;
                }
                let req_generation = match &request {
                    ThumbIntake::Key { generation, .. } | ThumbIntake::Path { generation, .. } => {
                        *generation
                    }
                    ThumbIntake::CancelBefore(_) => unreachable!(),
                };
                if cancel_before.is_some_and(|floor| req_generation < floor) {
                    continue;
                }
                if service.is_none() {
                    let Some(results) = results_sender.take() else {
                        continue;
                    };
                    match ThumbService::start(&cache_root, config.clone(), results) {
                        Ok(started) => {
                            if let Some(floor) = cancel_before {
                                started.cancel_before(floor);
                            }
                            service = Some(started);
                        }
                        Err(error) => {
                            tracing::warn!(%error, "thumbnail workers unavailable");
                            for _ in intake {}
                            return;
                        }
                    }
                }
                let Some(service) = &service else {
                    continue;
                };
                match request {
                    ThumbIntake::Key {
                        key,
                        source,
                        class,
                        generation,
                    } => {
                        service.request(ThumbRequest::visible(key, source, class, generation));
                    }
                    ThumbIntake::Path {
                        source,
                        class,
                        generation,
                    } => {
                        // The stat happens here, never on the UI thread.
                        if let Ok(metadata) = std::fs::metadata(&source)
                            && metadata.is_file()
                        {
                            let key = ThumbKey::of(&source, &metadata, class);
                            service.request(ThumbRequest::visible(key, source, class, generation));
                        }
                    }
                    ThumbIntake::CancelBefore(_) => unreachable!(),
                }
            }
            Incoming::Intake(None) => {
                intake_open = false;
                // No more requests: stop the workers so the result channel closes.
                if let Some(mut service) = service.take() {
                    service.shutdown();
                }
                results_sender.take();
            }
            Incoming::Result(Some(result)) => forward_thumb(&shared, result),
            Incoming::Result(None) => results_open = false,
        }
    }

    if let Some(mut service) = service.take() {
        service.shutdown();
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
