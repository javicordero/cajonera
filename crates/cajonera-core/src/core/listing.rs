//! Listing pool: streamed directory listings and off-thread sorting.
//!
//! One shared slot per pane keeps the entries a listing has produced so far, so a
//! later sort can run on a worker without asking the UI for its model. A new listing
//! for the pane supersedes the previous generation through the slot's [`TaskGuard`]:
//! the old worker notices between entries and stops.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};
use parking_lot::Mutex;

use crate::events::UiEvent;
use crate::fs::cancel::TaskGuard;
use crate::fs::listing::{ListingEvent, ListingOptions, stream_directory};
use crate::fs::sort::{SortTable, sort_table_checked};
use crate::ids::{Generation, PaneId};
use crate::model::SortSpec;

use super::{Config, CoreError, Shared};

/// How long a producer waits for room in the job queue before re-checking shutdown.
const QUEUE_POLL: Duration = Duration::from_millis(50);

#[derive(Default)]
struct ListingSlot {
    guard: TaskGuard,
    generation: Generation,
    /// Compact arena-backed sort keys of the current generation, indexed by `EntryId`.
    entries: Arc<SortTable>,
}

enum ListingJob {
    List {
        pane: PaneId,
        path: PathBuf,
        generation: Generation,
    },
    ListArchive {
        pane: PaneId,
        archive: PathBuf,
        inner: PathBuf,
        generation: Generation,
    },
    ListSecret {
        pane: PaneId,
        root: PathBuf,
        inner: PathBuf,
        generation: Generation,
        session: Arc<Mutex<crate::secret::SecretInner>>,
    },
    Sort {
        pane: PaneId,
        generation: Generation,
        sort: SortSpec,
    },
}

/// Front-end of the listing workers. Cheap to keep next to the dispatcher.
pub(crate) struct ListingPool {
    slots: Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    queue: Sender<ListingJob>,
}

impl ListingPool {
    pub(crate) fn start(
        config: &Config,
        shared: Arc<Shared>,
    ) -> Result<(Self, Vec<JoinHandle<()>>), CoreError> {
        let slots: Arc<Mutex<HashMap<PaneId, ListingSlot>>> = Arc::new(Mutex::new(HashMap::new()));
        let (queue, jobs) = bounded::<ListingJob>(64);
        let threads = config.listing_threads.max(1);
        let mut workers = Vec::with_capacity(threads);
        for index in 0..threads {
            let jobs = jobs.clone();
            let slots = Arc::clone(&slots);
            let shared = Arc::clone(&shared);
            workers.push(
                std::thread::Builder::new()
                    .name(format!("cajonera-list-{index}"))
                    .spawn(move || listing_worker(jobs, slots, shared))?,
            );
        }
        Ok((Self { slots, queue }, workers))
    }

    /// Start a new listing generation for `pane`, superseding whatever ran before.
    pub(crate) fn list(
        &self,
        shared: &Shared,
        pane: PaneId,
        path: PathBuf,
        generation: Generation,
    ) {
        {
            let mut slots = self.slots.lock();
            let slot = slots.entry(pane).or_default();
            slot.generation = generation;
            slot.entries = Arc::default();
            let _ = slot.guard.begin(generation);
        }
        self.enqueue(
            shared,
            ListingJob::List {
                pane,
                path,
                generation,
            },
        );
    }

    /// Start a new virtual archive listing generation for `pane`.
    pub(crate) fn list_archive(
        &self,
        shared: &Shared,
        pane: PaneId,
        archive: PathBuf,
        inner: PathBuf,
        generation: Generation,
    ) {
        {
            let mut slots = self.slots.lock();
            let slot = slots.entry(pane).or_default();
            slot.generation = generation;
            slot.entries = Arc::default();
            let _ = slot.guard.begin(generation);
        }
        self.enqueue(
            shared,
            ListingJob::ListArchive {
                pane,
                archive,
                inner,
                generation,
            },
        );
    }

    /// Start a new virtual Secret Folder listing generation for `pane`.
    pub(crate) fn list_secret(
        &self,
        shared: &Shared,
        pane: PaneId,
        root: PathBuf,
        inner: PathBuf,
        generation: Generation,
        session: Arc<Mutex<crate::secret::SecretInner>>,
    ) {
        {
            let mut slots = self.slots.lock();
            let slot = slots.entry(pane).or_default();
            slot.generation = generation;
            slot.entries = Arc::default();
            let _ = slot.guard.begin(generation);
        }
        self.enqueue(
            shared,
            ListingJob::ListSecret {
                pane,
                root,
                inner,
                generation,
                session,
            },
        );
    }

    /// Drop a pane's listing state (its buffer and cancellation token). Queued jobs for
    /// the pane exit immediately because their generation no longer matches.
    pub(crate) fn release(&self, pane: PaneId) {
        if let Some(slot) = self.slots.lock().remove(&pane) {
            slot.guard.cancel();
        }
    }

    /// Sort the entries listed so far for `pane` on a worker.
    pub(crate) fn sort(
        &self,
        shared: &Shared,
        pane: PaneId,
        generation: Generation,
        sort: SortSpec,
    ) {
        self.enqueue(
            shared,
            ListingJob::Sort {
                pane,
                generation,
                sort,
            },
        );
    }

    fn enqueue(&self, shared: &Shared, job: ListingJob) {
        let mut job = job;
        loop {
            match self.queue.send_timeout(job, QUEUE_POLL) {
                Ok(()) => return,
                Err(crossbeam_channel::SendTimeoutError::Timeout(returned)) => {
                    if shared.cancelled() {
                        return;
                    }
                    job = returned;
                }
                Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => return,
            }
        }
    }
}

fn listing_worker(
    jobs: Receiver<ListingJob>,
    slots: Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    shared: Arc<Shared>,
) {
    while let Ok(job) = jobs.recv() {
        if shared.cancelled() {
            break;
        }
        match job {
            ListingJob::List {
                pane,
                path,
                generation,
            } => run_listing(&shared, &slots, pane, path, generation),
            ListingJob::ListArchive {
                pane,
                archive,
                inner,
                generation,
            } => run_archive_listing(&shared, &slots, pane, archive, inner, generation),
            ListingJob::ListSecret {
                pane,
                root,
                inner,
                generation,
                session,
            } => run_secret_listing(&shared, &slots, pane, root, inner, generation, session),
            ListingJob::Sort {
                pane,
                generation,
                sort,
            } => run_sort(&shared, &slots, pane, generation, sort),
        }
    }
}

fn run_listing(
    shared: &Arc<Shared>,
    slots: &Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    pane: PaneId,
    path: PathBuf,
    generation: Generation,
) {
    let task = {
        let mut slots = slots.lock();
        let Some(slot) = slots.get_mut(&pane) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        slot.guard.begin(generation)
    };
    if !task.is_current() {
        return;
    }

    let options = ListingOptions {
        show_hidden: shared.show_hidden(),
        ..ListingOptions::default()
    };
    let mut sink = |event: ListingEvent| -> bool {
        if !task.is_current() || shared.cancelled() {
            return false;
        }
        match event {
            ListingEvent::Entries(batch) => {
                {
                    let mut slots = slots.lock();
                    let Some(slot) = slots.get_mut(&pane) else {
                        return false;
                    };
                    if slot.generation != generation {
                        return false;
                    }
                    Arc::make_mut(&mut slot.entries).extend_entries(&batch);
                }
                shared.send(UiEvent::ListingBatch {
                    pane,
                    generation,
                    entries: batch,
                })
            }
            ListingEvent::Metadata(updates) => {
                {
                    let mut slots = slots.lock();
                    let Some(slot) = slots.get_mut(&pane) else {
                        return false;
                    };
                    if slot.generation != generation {
                        return false;
                    }
                    let entries = Arc::make_mut(&mut slot.entries);
                    for update in &updates {
                        entries.apply_meta(update);
                    }
                }
                shared.send(UiEvent::MetadataBatch {
                    pane,
                    generation,
                    updates,
                })
            }
        }
    };

    match stream_directory(&path, &options, &task, &mut sink) {
        Ok(outcome) => {
            if outcome.cancelled || !task.is_current() || shared.cancelled() {
                return;
            }
            {
                let mut slots = slots.lock();
                if let Some(slot) = slots.get_mut(&pane)
                    && slot.generation == generation
                    && let Some(entries) = Arc::get_mut(&mut slot.entries)
                    && entries.capacity() > entries.len() + 1024
                {
                    entries.shrink_to_fit();
                }
            }
            if outcome.stats.entries >= 4096 {
                crate::platform::trim_process_heap();
            }
            if let Some(first) = outcome.errors.first() {
                shared.try_send(UiEvent::Toast(crate::events::Toast {
                    level: crate::events::ToastLevel::Warning,
                    message: format!(
                        "{} entries could not be read (first: {})",
                        outcome.errors.len(),
                        first.error
                    ),
                }));
            }
            shared.send(UiEvent::ListingDone {
                pane,
                generation,
                stats: outcome.stats,
            });
        }
        Err(error) => {
            if task.is_current() && !shared.cancelled() {
                shared.send(UiEvent::ListingFailed {
                    pane,
                    generation,
                    error,
                });
            }
        }
    }
}

fn run_archive_listing(
    shared: &Arc<Shared>,
    slots: &Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    pane: PaneId,
    archive: PathBuf,
    inner: PathBuf,
    generation: Generation,
) {
    let task = {
        let mut slots = slots.lock();
        let Some(slot) = slots.get_mut(&pane) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        slot.guard.begin(generation)
    };
    if !task.is_current() {
        return;
    }

    let cancel = || !task.is_current() || shared.cancelled();
    let token = crate::ids::CancelToken::default();
    let mut asker = super::UiPasswordAsker {
        shared,
        alive: &|| task.is_current() && !shared.cancelled(),
    };
    let mut password = shared.passwords.remembered(&archive);
    let listed = loop {
        match crate::archive::list_dir_with(
            &archive,
            &inner,
            shared.show_hidden(),
            password.as_ref(),
            &cancel,
        ) {
            Ok(entries) => break Ok(entries),
            Err(error) if matches!(error, crate::FsError::PasswordRequired { .. }) => {
                match crate::archive::password::PasswordAsker::ask(
                    &mut asker,
                    &archive,
                    password.is_some(),
                    &token,
                ) {
                    crate::archive::password::PasswordAnswer::Password(given) => {
                        password = Some(given);
                    }
                    crate::archive::password::PasswordAnswer::Cancel => break Err(error),
                }
            }
            Err(error) => break Err(error),
        }
    };
    match listed {
        Ok(entries) => {
            if !task.is_current() || shared.cancelled() {
                return;
            }
            let mut stats = crate::model::DirStats {
                complete_bytes: true,
                entries: entries.len() as u64,
                files: 0,
                dirs: 0,
                bytes: 0,
            };
            for entry in &entries {
                if entry.kind.is_dir() {
                    stats.dirs += 1;
                } else {
                    stats.files += 1;
                    stats.bytes = stats.bytes.saturating_add(entry.size.unwrap_or(0));
                }
            }
            {
                let mut slots = slots.lock();
                let Some(slot) = slots.get_mut(&pane) else {
                    return;
                };
                if slot.generation != generation {
                    return;
                }
                let mut table = SortTable::default();
                table.extend_entries(&entries);
                table.shrink_to_fit();
                slot.entries = Arc::new(table);
            }
            if !entries.is_empty()
                && !shared.send(UiEvent::ListingBatch {
                    pane,
                    generation,
                    entries,
                })
            {
                return;
            }
            shared.send(UiEvent::ListingDone {
                pane,
                generation,
                stats,
            });
        }
        Err(error) => {
            if task.is_current() && !shared.cancelled() {
                shared.send(UiEvent::ListingFailed {
                    pane,
                    generation,
                    error,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_secret_listing(
    shared: &Arc<Shared>,
    slots: &Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    pane: PaneId,
    root: PathBuf,
    inner: PathBuf,
    generation: Generation,
    session: Arc<Mutex<crate::secret::SecretInner>>,
) {
    let task = {
        let mut slots = slots.lock();
        let Some(slot) = slots.get_mut(&pane) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        slot.guard.begin(generation)
    };
    if !task.is_current() {
        return;
    }
    let fail = |shared: &Arc<Shared>, message: String| {
        if task.is_current() && !shared.cancelled() {
            shared.send(UiEvent::ListingFailed {
                pane,
                generation,
                error: crate::events::FsError::Io {
                    path: root.clone(),
                    source: std::io::Error::other(message),
                },
            });
        }
    };
    let (db, fingerprint) = {
        let inner = session.lock();
        match (inner.database(), inner.fingerprint()) {
            (Ok(db), Ok(fp)) => (db, fp),
            (Err(e), _) => return fail(shared, e.to_string()),
            (_, Err(e)) => return fail(shared, e.to_string()),
        }
    };
    let listed = crate::secret::list_dir(
        &db,
        &fingerprint,
        &root,
        &inner,
        shared.show_hidden(),
        &|| !task.is_current() || shared.cancelled(),
    );
    let entries = match listed {
        Ok(entries) => entries,
        Err(e) => return fail(shared, e.to_string()),
    };
    if !task.is_current() || shared.cancelled() {
        return;
    }
    let mut stats = crate::model::DirStats {
        complete_bytes: true,
        entries: entries.len() as u64,
        files: 0,
        dirs: 0,
        bytes: 0,
    };
    for entry in &entries {
        if entry.kind.is_dir() {
            stats.dirs += 1;
        } else {
            stats.files += 1;
            stats.bytes = stats.bytes.saturating_add(entry.size.unwrap_or(0));
        }
    }
    {
        let mut slots = slots.lock();
        let Some(slot) = slots.get_mut(&pane) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        let mut table = SortTable::default();
        table.extend_entries(&entries);
        table.shrink_to_fit();
        slot.entries = Arc::new(table);
    }
    if !entries.is_empty()
        && !shared.send(UiEvent::ListingBatch {
            pane,
            generation,
            entries,
        })
    {
        return;
    }
    shared.send(UiEvent::ListingDone {
        pane,
        generation,
        stats,
    });
}

fn run_sort(
    shared: &Shared,
    slots: &Arc<Mutex<HashMap<PaneId, ListingSlot>>>,
    pane: PaneId,
    generation: Generation,
    sort: SortSpec,
) {
    let (entries, task) = {
        let mut slots = slots.lock();
        let Some(slot) = slots.get_mut(&pane) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        // Same generation as the running listing: this does not supersede it.
        let task = slot.guard.begin(generation);
        (Arc::clone(&slot.entries), task)
    };
    if !task.is_current() {
        return;
    }
    if let Some(order) = sort_table_checked(&entries, sort, &task)
        && !shared.cancelled()
    {
        shared.send(UiEvent::Sorted {
            pane,
            generation,
            order,
        });
    }
}
