//! Runs one duplicate search or check at a time on its own thread; a new one cancels the
//! previous. Everything stops when the core shuts down.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::clean::{
    DuplicateCheck, DuplicateChoice, DuplicateOptions, DuplicateOutcome, DuplicateSummary,
    check_duplicates, scan_duplicates,
};
use crate::events::UiEvent;
use crate::ids::{CancelToken, CleanScanId, Generation};

use super::Shared;

pub(crate) struct DuplicateController {
    shared: Arc<Shared>,
    active: Option<(CleanScanId, CancelToken)>,
    threads: Vec<JoinHandle<()>>,
}

impl DuplicateController {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            active: None,
            threads: Vec::new(),
        }
    }

    pub(crate) fn scan(&mut self, id: CleanScanId, generation: Generation, root: PathBuf) {
        let failed = UiEvent::DuplicateScanDone {
            id,
            generation,
            summary: DuplicateSummary {
                outcome: DuplicateOutcome::Cancelled,
                ..DuplicateSummary::default()
            },
        };
        self.start(id, failed, move |shared, cancel| {
            let stop = || cancel.is_cancelled() || shared.cancelled();
            let summary = scan_duplicates(
                &root,
                &DuplicateOptions::default(),
                &stop,
                &|progress| {
                    shared.try_send(UiEvent::DuplicateProgress {
                        id,
                        generation,
                        progress,
                    });
                },
                &|set| {
                    let _ = super::event::send_event(
                        &shared.events,
                        shared.wake.as_ref(),
                        stop,
                        UiEvent::DuplicateSetFound {
                            id,
                            generation,
                            set,
                        },
                    );
                },
            );
            UiEvent::DuplicateScanDone {
                id,
                generation,
                summary,
            }
        });
    }

    pub(crate) fn check(
        &mut self,
        id: CleanScanId,
        generation: Generation,
        choices: Vec<DuplicateChoice>,
    ) {
        let failed = UiEvent::DuplicatesChecked {
            id,
            generation,
            check: DuplicateCheck::stopped(),
        };
        self.start(id, failed, move |shared, cancel| {
            let check = check_duplicates(
                &choices,
                &|| cancel.is_cancelled() || shared.cancelled(),
                &|progress| {
                    shared.try_send(UiEvent::DuplicateProgress {
                        id,
                        generation,
                        progress,
                    });
                },
            );
            UiEvent::DuplicatesChecked {
                id,
                generation,
                check,
            }
        });
    }

    pub(crate) fn cancel_id(&mut self, id: CleanScanId) {
        if let Some((_, cancel)) = self.active.take_if(|(active, _)| *active == id) {
            cancel.cancel();
        }
    }

    /// Run `work` on a thread and send the event it ends with, or `failed` when the
    /// thread cannot start.
    fn start(
        &mut self,
        id: CleanScanId,
        failed: UiEvent,
        work: impl FnOnce(&Shared, &CancelToken) -> UiEvent + Send + 'static,
    ) {
        if let Some((_, previous)) = self.active.take() {
            previous.cancel();
        }
        self.threads.retain(|thread| !thread.is_finished());
        let cancel = CancelToken::default();
        self.active = Some((id, cancel.clone()));
        let shared = Arc::clone(&self.shared);
        match std::thread::Builder::new()
            .name("cajonera-duplicates".to_owned())
            .spawn(move || {
                let done = work(&shared, &cancel);
                shared.send(done);
            }) {
            Ok(thread) => self.threads.push(thread),
            Err(error) => {
                tracing::warn!(%error, "could not start the duplicates worker");
                self.shared.send(failed);
            }
        }
    }

    /// The shared token is already set: every worker is on its way out.
    pub(crate) fn shutdown(&mut self) {
        if let Some((_, cancel)) = self.active.take() {
            cancel.cancel();
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for DuplicateController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::time::Duration;

    use super::super::{Config, CoreHandle, Wake};
    use super::*;
    use crate::clean::DuplicateSet;
    use crate::events::Command;

    struct NoopWake;

    impl Wake for NoopWake {
        fn wake(&self) {}
    }

    /// Events until the search or check `id` ends.
    fn finish(core: &CoreHandle, id: CleanScanId) -> (Vec<DuplicateSet>, UiEvent) {
        let mut sets = Vec::new();
        loop {
            let event = core.events.recv_timeout(Duration::from_secs(30)).unwrap();
            match event {
                UiEvent::DuplicateSetFound { id: of, set, .. } if of == id => sets.push(set),
                UiEvent::DuplicateScanDone { id: of, .. }
                | UiEvent::DuplicatesChecked { id: of, .. }
                    if of == id =>
                {
                    return (sets, event);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_search_and_a_check_answer_through_the_core_and_a_new_search_wins() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            fs::write(dir.path().join(name), b"same content").unwrap();
        }
        let core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).unwrap();
        let generation = Generation(1);
        for id in [1, 2] {
            core.commands
                .send(Command::StartDuplicateScan {
                    id: CleanScanId(id),
                    generation,
                    root: dir.path().to_path_buf(),
                })
                .unwrap();
        }
        let (sets, done) = finish(&core, CleanScanId(2));
        let UiEvent::DuplicateScanDone { summary, .. } = done else {
            panic!("unexpected {done:?}");
        };
        assert_eq!(summary.outcome, DuplicateOutcome::Completed);
        assert_eq!(sets.len(), 1);

        let chosen = dir.path().join("a");
        core.commands
            .send(Command::CheckDuplicates {
                id: CleanScanId(3),
                generation,
                choices: vec![DuplicateChoice {
                    set: sets[0].clone(),
                    chosen: HashSet::from([chosen.clone()]),
                }],
            })
            .unwrap();
        let (_, done) = finish(&core, CleanScanId(3));
        let UiEvent::DuplicatesChecked { check, .. } = done else {
            panic!("unexpected {done:?}");
        };
        assert_eq!(check.trash_request().unwrap().sources, [chosen]);
    }
}
