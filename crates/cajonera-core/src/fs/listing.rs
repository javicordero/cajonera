//! Streaming directory listing.
//!
//! The first pass walks `read_dir` and emits name-first [`FileEntry`] batches as soon as
//! they are full, so the UI can render before any `stat` happens. Metadata is then filled
//! in parallel; the pending queue is capped, so a huge directory flushes metadata chunks
//! during the walk instead of retaining one reference per entry. Every metadata update
//! refers to an entry already emitted in an earlier [`ListingEvent::Entries`] batch.
//! Per-entry errors are collected and never abort the listing.

#[cfg(not(windows))]
use std::fs;
use std::path::Path;

use crate::events::{FsError, MetaUpdate};
use crate::model::{DirStats, EntryId, EntryKind, FileEntry, MetaState};

use super::cancel::Task;
#[cfg(not(windows))]
use super::entry::kind_of;
use super::entry::{EntryError, io_error, is_hidden_name};
#[cfg(not(windows))]
use super::metadata::{MetaBatch, MetaRef, fill_batch};

/// Entries per name-first batch (architecture §6.2).
pub const ENTRY_BATCH: usize = 256;
/// Metadata updates per batch (architecture §6.2).
pub const META_BATCH: usize = 512;

/// Knobs for one listing pass.
#[derive(Clone, Debug)]
pub struct ListingOptions {
    /// When false, dot-names are skipped entirely and not counted in the stats.
    pub show_hidden: bool,
    /// Run the parallel metadata pass.
    pub fill_metadata: bool,
    pub entry_batch: usize,
    /// Metadata updates per batch; the pending queue flushes at four times this.
    pub meta_batch: usize,
}

impl Default for ListingOptions {
    fn default() -> Self {
        Self {
            show_hidden: false,
            fill_metadata: true,
            entry_batch: ENTRY_BATCH,
            meta_batch: META_BATCH,
        }
    }
}

/// Streamed results. Completion is the [`ListingOutcome`] returned by [`stream_directory`].
#[derive(Clone, Debug)]
pub enum ListingEvent {
    Entries(Vec<FileEntry>),
    Metadata(Vec<MetaUpdate>),
}

/// Final state of one listing pass.
#[derive(Clone, Debug, Default)]
pub struct ListingOutcome {
    /// This level only; `bytes` needs the metadata pass to be enabled.
    pub stats: DirStats,
    pub errors: Vec<EntryError>,
    /// The task was cancelled/superseded, or the sink asked to stop.
    pub cancelled: bool,
}

/// List one directory level.
///
/// `sink` receives batches and returns `false` to stop (for example when the UI channel is
/// gone). Errors from individual entries are collected in the outcome; only a failure to
/// open the directory itself is returned as `Err`.
pub fn stream_directory(
    path: &Path,
    options: &ListingOptions,
    task: &Task,
    sink: &mut dyn FnMut(ListingEvent) -> bool,
) -> Result<ListingOutcome, FsError> {
    let mut outcome = ListingOutcome::default();
    if !task.is_current() {
        outcome.cancelled = true;
        return Ok(outcome);
    }

    #[cfg(windows)]
    {
        stream_directory_windows(path, options, task, sink)
    }

    #[cfg(not(windows))]
    {
        let read_dir = fs::read_dir(path).map_err(|error| io_error(path, error))?;
        let entry_batch = options.entry_batch.max(1);
        let meta_batch = options.meta_batch.max(1);
        // Bounded pending queue: a few metadata batches. Flushing mid-walk keeps memory flat
        // on very large directories and delivers sizes sooner.
        let meta_queue = meta_batch.saturating_mul(4);
        let mut meta_refs: Vec<MetaRef> = Vec::new();
        let shared_parent = crate::model::SharedPath::new(path);
        let mut next_id: EntryId = 0;
        let mut batch: Vec<FileEntry> = Vec::with_capacity(entry_batch);
        let mut stopped = false;
        let mut filtered = false;

        for item in read_dir {
            if !task.is_current() {
                outcome.cancelled = true;
                stopped = true;
                break;
            }
            let dir_entry = match item {
                Ok(dir_entry) => dir_entry,
                Err(error) => {
                    // The iterator error carries no path; the parent is the best information.
                    outcome.errors.push(EntryError {
                        path: path.to_path_buf(),
                        error: io_error(path, error),
                    });
                    continue;
                }
            };

            let name = dir_entry.file_name();
            let hidden = is_hidden_name(&name);
            #[cfg(windows)]
            let hidden = hidden
                || dir_entry
                    .metadata()
                    .is_ok_and(|m| super::entry::hidden_attribute(&m));
            if hidden && !options.show_hidden {
                filtered = true;
                continue;
            }

            let entry_path = dir_entry.path();
            let kind = match dir_entry.file_type() {
                Ok(file_type) => kind_of(file_type),
                Err(error) => {
                    outcome.errors.push(EntryError {
                        path: entry_path.clone(),
                        error: io_error(&entry_path, error),
                    });
                    EntryKind::Other
                }
            };

            let entry = FileEntry {
                id: next_id,
                parent: Some(shared_parent.clone()),
                name: name.into_boxed_os_str(),
                kind,
                hidden,
                readonly: false,
                size: None,
                modified: None,
                mime: None,
                icon: crate::model::SharedStr::default(),
                meta: MetaState::Pending,
                extra: None,
            };
            next_id += 1;

            outcome.stats.entries += 1;
            match kind {
                EntryKind::Dir => outcome.stats.dirs += 1,
                EntryKind::File => outcome.stats.files += 1,
                _ => {}
            }

            if options.fill_metadata {
                meta_refs.push(MetaRef {
                    id: entry.id,
                    path: entry.path(),
                    kind,
                });
            }
            batch.push(entry);
            if batch.len() >= entry_batch {
                if !sink(ListingEvent::Entries(std::mem::take(&mut batch))) {
                    stopped = true;
                    break;
                }
                batch = Vec::with_capacity(entry_batch);
                // Only flush after the entries were sent: metadata must never arrive for an
                // id the sink has not seen yet.
                if options.fill_metadata
                    && meta_refs.len() >= meta_queue
                    && !flush_metadata(&mut meta_refs, meta_batch, task, sink, &mut outcome)
                {
                    stopped = true;
                    break;
                }
            }
        }

        if !stopped && !batch.is_empty() && !sink(ListingEvent::Entries(std::mem::take(&mut batch)))
        {
            stopped = true;
        }
        if stopped {
            outcome.cancelled = true;
            return Ok(outcome);
        }

        if options.fill_metadata {
            flush_metadata(&mut meta_refs, meta_batch, task, sink, &mut outcome);
        }

        outcome.stats.complete_bytes =
            !filtered && options.fill_metadata && !outcome.cancelled && outcome.errors.is_empty();
        Ok(outcome)
    }
}

#[cfg(windows)]
fn stream_directory_windows(
    path: &Path,
    options: &ListingOptions,
    task: &Task,
    sink: &mut dyn FnMut(ListingEvent) -> bool,
) -> Result<ListingOutcome, FsError> {
    use rayon::prelude::*;
    use std::ffi::OsString;

    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

    let filetime_to_system_time = |ticks: u64| {
        (ticks >= UNIX_EPOCH_TICKS).then(|| {
            let since = ticks - UNIX_EPOCH_TICKS;
            std::time::UNIX_EPOCH
                + std::time::Duration::new(since / 10_000_000, ((since % 10_000_000) * 100) as u32)
        })
    };

    let mut outcome = ListingOutcome::default();
    let mut raw_entries =
        cajonera_winshare::fast_fs::read_dir(path).map_err(|error| io_error(path, error))?;
    if !task.is_current() {
        outcome.cancelled = true;
        return Ok(outcome);
    }

    let entry_batch = options.entry_batch.max(1);
    let meta_batch = options.meta_batch.max(1);
    let meta_queue = meta_batch.saturating_mul(4);

    let shared_parent = crate::model::SharedPath::new(path);
    // Pre-build parent prefix with trailing separator once for the small-dir metadata path.
    let mut parent_prefix = path.as_os_str().to_os_string();
    let prefix_str = parent_prefix.to_string_lossy();
    if !prefix_str.ends_with('\\') && !prefix_str.ends_with('/') {
        parent_prefix.push("\\");
    }

    // Fast wave-streamed parallel conversion for large directories (>= 4,096 entries):
    // - Processes `raw_entries` in 8,192-entry waves so peak memory stays flat (~3 MiB transient
    //   instead of materializing all 100k+ FileEntrys simultaneously before streaming).
    // - Moves `raw.name` out (zero OsString clones) and caches extension -> MimeInfo per chunk.
    if raw_entries.len() >= 4096 {
        let show_hidden = options.show_hidden;
        let fill_metadata = options.fill_metadata;
        const WAVE_SIZE: usize = 8192;
        let chunk_size = entry_batch.max(1024);

        struct ChunkOut {
            entry_batches: Vec<Vec<FileEntry>>,
            count: usize,
            dirs: u64,
            files: u64,
            bytes: u64,
            filtered: bool,
        }

        let mut running = 0u64;
        let mut any_filtered = false;

        for wave in raw_entries.chunks_mut(WAVE_SIZE) {
            if !task.is_current() {
                outcome.cancelled = true;
                return Ok(outcome);
            }

            let mut map_wave = || {
                wave.par_chunks_mut(chunk_size)
                    .map(|slice| {
                        let mut entry_batches: Vec<Vec<FileEntry>> =
                            Vec::with_capacity(slice.len().div_ceil(entry_batch));
                        let mut cur_entries = Vec::with_capacity(entry_batch.min(slice.len()));
                        let mut count = 0usize;
                        let mut dirs = 0u64;
                        let mut files = 0u64;
                        let mut bytes = 0u64;
                        let mut filtered = false;
                        let mut last_ext: Option<OsString> = None;
                        let mut last_mime: Option<crate::model::MimeInfo> = None;

                        for raw in slice.iter_mut() {
                            let hidden = is_hidden_name(&raw.name) || raw.is_hidden();
                            if hidden && !show_hidden {
                                filtered = true;
                                continue;
                            }
                            let id = count as EntryId; // rebased after parallel pass
                            count += 1;
                            let is_symlink = raw.is_reparse()
                                && (raw.reparse_tag == IO_REPARSE_TAG_SYMLINK
                                    || raw.reparse_tag == IO_REPARSE_TAG_MOUNT_POINT);
                            let kind = if is_symlink {
                                EntryKind::Symlink
                            } else if raw.is_dir() {
                                dirs += 1;
                                EntryKind::Dir
                            } else {
                                files += 1;
                                EntryKind::File
                            };
                            let name = std::mem::take(&mut raw.name);

                            let (readonly, size, modified, mime, meta, extra) = if fill_metadata {
                                let size = (kind == EntryKind::File).then_some(raw.size);
                                if let Some(b) = size {
                                    bytes += b;
                                }
                                let modified = filetime_to_system_time(raw.mtime_100ns);
                                let created = filetime_to_system_time(raw.ctime_100ns);
                                let accessed = filetime_to_system_time(raw.atime_100ns);
                                let extra = (created.is_some() || accessed.is_some()).then(|| {
                                    Box::new(crate::model::EntryExtra {
                                        created,
                                        accessed,
                                        permissions: None,
                                        owner: None,
                                        group: None,
                                    })
                                });
                                let mime = if kind == EntryKind::File {
                                    let ext = Path::new(&name).extension();
                                    let cacheable = ext.and_then(|e| e.to_str()).is_none_or(|s| {
                                        !s.eq_ignore_ascii_case("ts")
                                            && !s.eq_ignore_ascii_case("mts")
                                            && !s.eq_ignore_ascii_case("cts")
                                            && !s.eq_ignore_ascii_case("key")
                                    });
                                    if cacheable && ext == last_ext.as_deref() {
                                        last_mime.clone()
                                    } else {
                                        let m = super::metadata::sized_mime(
                                            Path::new(&name),
                                            kind,
                                            raw.size,
                                        );
                                        if cacheable {
                                            last_ext = ext.map(ToOwned::to_owned);
                                            last_mime = m.clone();
                                        }
                                        m
                                    }
                                } else {
                                    super::metadata::sized_mime(Path::new(&name), kind, raw.size)
                                };
                                (
                                    raw.is_readonly(),
                                    size,
                                    modified,
                                    mime,
                                    MetaState::Ready,
                                    extra,
                                )
                            } else {
                                (false, None, None, None, MetaState::Pending, None)
                            };

                            cur_entries.push(FileEntry {
                                id,
                                parent: Some(shared_parent.clone()),
                                name: name.into_boxed_os_str(),
                                kind,
                                hidden,
                                readonly,
                                size,
                                modified,
                                mime,
                                icon: crate::model::SharedStr::default(),
                                meta,
                                extra,
                            });
                            if cur_entries.len() >= entry_batch {
                                entry_batches.push(std::mem::replace(
                                    &mut cur_entries,
                                    Vec::with_capacity(entry_batch),
                                ));
                            }
                        }

                        if !cur_entries.is_empty() {
                            entry_batches.push(cur_entries);
                        }

                        ChunkOut {
                            entry_batches,
                            count,
                            dirs,
                            files,
                            bytes,
                            filtered,
                        }
                    })
                    .collect()
            };
            let mut chunks: Vec<ChunkOut> = if let Some(pool) = crate::batch::pool() {
                pool.install(map_wave)
            } else {
                map_wave()
            };

            // Prefix-sum base IDs for this wave and rebase in parallel.
            let mut base_ids = Vec::with_capacity(chunks.len());
            for c in &chunks {
                base_ids.push(running as EntryId);
                running += c.count as u64;
                any_filtered |= c.filtered;
                outcome.stats.entries += c.count as u64;
                outcome.stats.dirs += c.dirs;
                outcome.stats.files += c.files;
                outcome.stats.bytes += c.bytes;
            }
            for (c, &base) in chunks.iter_mut().zip(base_ids.iter()) {
                if base == 0 {
                    continue;
                }
                for batch in &mut c.entry_batches {
                    for e in batch {
                        e.id += base;
                    }
                }
            }

            for c in chunks {
                for batch in c.entry_batches {
                    if !task.is_current() || !sink(ListingEvent::Entries(batch)) {
                        outcome.cancelled = true;
                        return Ok(outcome);
                    }
                }
            }
        }
        drop(raw_entries);

        outcome.stats.complete_bytes = !any_filtered
            && options.fill_metadata
            && !outcome.cancelled
            && outcome.errors.is_empty();
        return Ok(outcome);
    }

    let mut next_id: EntryId = 0;
    let mut batch: Vec<FileEntry> = Vec::with_capacity(entry_batch);
    let mut metas: Vec<MetaUpdate> = if options.fill_metadata {
        Vec::with_capacity(meta_queue)
    } else {
        Vec::new()
    };
    let mut stopped = false;
    let mut filtered = false;

    for raw in raw_entries {
        if !task.is_current() {
            outcome.cancelled = true;
            stopped = true;
            break;
        }
        let hidden = is_hidden_name(&raw.name) || raw.is_hidden();
        if hidden && !options.show_hidden {
            filtered = true;
            continue;
        }
        let is_symlink = raw.is_reparse()
            && (raw.reparse_tag == IO_REPARSE_TAG_SYMLINK
                || raw.reparse_tag == IO_REPARSE_TAG_MOUNT_POINT);
        let kind = if is_symlink {
            EntryKind::Symlink
        } else if raw.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::File
        };
        let mut full = OsString::with_capacity(parent_prefix.len() + raw.name.len());
        full.push(&parent_prefix);
        full.push(&raw.name);
        let entry_path = std::path::PathBuf::from(full);
        let id = next_id;
        next_id += 1;

        outcome.stats.entries += 1;
        match kind {
            EntryKind::Dir => outcome.stats.dirs += 1,
            EntryKind::File => outcome.stats.files += 1,
            _ => {}
        }

        if options.fill_metadata {
            let size = (kind == EntryKind::File).then_some(raw.size);
            if let Some(bytes) = size {
                outcome.stats.bytes += bytes;
            }
            let modified = filetime_to_system_time(raw.mtime_100ns);
            let created = filetime_to_system_time(raw.ctime_100ns);
            let accessed = filetime_to_system_time(raw.atime_100ns);
            let extra = (created.is_some() || accessed.is_some()).then(|| {
                Box::new(crate::model::EntryExtra {
                    created,
                    accessed,
                    permissions: None,
                    owner: None,
                    group: None,
                })
            });
            let mime = super::metadata::sized_mime(&entry_path, kind, raw.size);
            let icon = super::metadata::icon_name(&entry_path, &mime);
            metas.push(MetaUpdate {
                id,
                size,
                modified,
                mime,
                icon,
                readonly: raw.is_readonly(),
                meta: MetaState::Ready,
                extra,
            });
        }

        batch.push(FileEntry {
            id,
            parent: Some(shared_parent.clone()),
            name: raw.name.into_boxed_os_str(),
            kind,
            hidden,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: crate::model::SharedStr::default(),
            meta: MetaState::Pending,
            extra: None,
        });

        if batch.len() >= entry_batch {
            if !sink(ListingEvent::Entries(std::mem::take(&mut batch))) {
                stopped = true;
                break;
            }
            batch = Vec::with_capacity(entry_batch);
            if options.fill_metadata && metas.len() >= meta_queue {
                while !metas.is_empty() {
                    let take = metas.len().min(meta_batch);
                    let chunk: Vec<MetaUpdate> = metas.drain(..take).collect();
                    if !task.is_current() || !sink(ListingEvent::Metadata(chunk)) {
                        stopped = true;
                        break;
                    }
                }
                if stopped {
                    break;
                }
            }
        }
    }

    if !stopped && !batch.is_empty() && !sink(ListingEvent::Entries(std::mem::take(&mut batch))) {
        stopped = true;
    }
    if stopped {
        outcome.cancelled = true;
        return Ok(outcome);
    }
    if options.fill_metadata && !metas.is_empty() {
        while !metas.is_empty() {
            let take = metas.len().min(meta_batch);
            let chunk: Vec<MetaUpdate> = metas.drain(..take).collect();
            if !task.is_current() || !sink(ListingEvent::Metadata(chunk)) {
                outcome.cancelled = true;
                return Ok(outcome);
            }
        }
    }

    outcome.stats.complete_bytes =
        !filtered && options.fill_metadata && !outcome.cancelled && outcome.errors.is_empty();
    Ok(outcome)
}

/// Fill and emit every pending metadata ref in `batch_size` chunks.
///
/// Returns `false` when the task went stale or the sink asked to stop; both end the pass
/// and leave `outcome.cancelled` set. The queue is always cleared, so its capacity stays
/// bounded by the flush threshold.
#[cfg(not(windows))]
fn flush_metadata(
    refs: &mut Vec<MetaRef>,
    batch_size: usize,
    task: &Task,
    sink: &mut dyn FnMut(ListingEvent) -> bool,
    outcome: &mut ListingOutcome,
) -> bool {
    let mut completed = true;
    for chunk in refs.chunks(batch_size) {
        let Some(MetaBatch { updates, errors }) = fill_batch(chunk, task) else {
            outcome.cancelled = true;
            completed = false;
            break;
        };
        for update in &updates {
            outcome.stats.bytes += update.size.unwrap_or(0);
        }
        outcome.errors.extend(errors);
        if !sink(ListingEvent::Metadata(updates)) {
            outcome.cancelled = true;
            completed = false;
            break;
        }
    }
    refs.clear();
    completed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::cancel::TaskGuard;
    use crate::ids::Generation;
    use std::ffi::OsString;
    use std::fs;

    fn task() -> Task {
        TaskGuard::new().begin(Generation(1))
    }

    fn collect(path: &Path, options: &ListingOptions) -> (ListingOutcome, Vec<ListingEvent>) {
        let task = task();
        let mut events = Vec::new();
        let outcome = stream_directory(path, options, &task, &mut |event| {
            events.push(event);
            true
        })
        .unwrap();
        (outcome, events)
    }

    fn entry_names(events: &[ListingEvent]) -> Vec<OsString> {
        let mut names = Vec::new();
        for event in events {
            if let ListingEvent::Entries(batch) = event {
                names.extend(batch.iter().map(|entry| entry.name().to_os_string()));
            }
        }
        names
    }

    #[test]
    fn empty_directory_streams_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (outcome, events) = collect(dir.path(), &ListingOptions::default());
        assert!(events.is_empty());
        assert_eq!(outcome.stats.entries, 0);
        assert_eq!(outcome.stats.files, 0);
        assert_eq!(outcome.stats.dirs, 0);
        assert_eq!(outcome.stats.bytes, 0);
        assert!(outcome.errors.is_empty());
        assert!(!outcome.cancelled);
    }

    #[test]
    fn unicode_and_space_names_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let names = ["ñandú final.txt", "hello world", "日本語.md"];
        for name in names {
            fs::write(dir.path().join(name), b"x").unwrap();
        }

        let (outcome, events) = collect(dir.path(), &ListingOptions::default());
        let mut got: Vec<String> = entry_names(&events)
            .iter()
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        got.sort();
        let mut expected: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        expected.sort();
        assert_eq!(got, expected);
        assert_eq!(outcome.stats.entries, 3);
        assert_eq!(outcome.stats.bytes, 3);
    }

    #[test]
    fn hidden_entries_are_flagged_and_filtered() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".secret"), b"x").unwrap();
        fs::write(dir.path().join("visible.txt"), b"x").unwrap();

        let (outcome, events) = collect(dir.path(), &ListingOptions::default());
        assert!(!outcome.stats.complete_bytes);
        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(entry_names(&events), vec![OsString::from("visible.txt")]);

        let options = ListingOptions {
            show_hidden: true,
            ..ListingOptions::default()
        };
        let (outcome, events) = collect(dir.path(), &options);
        assert_eq!(outcome.stats.entries, 2);
        assert!(outcome.stats.complete_bytes);
        let mut hidden_flags: Vec<(String, bool)> = Vec::new();
        for event in &events {
            if let ListingEvent::Entries(batch) = event {
                hidden_flags.extend(
                    batch
                        .iter()
                        .map(|entry| (entry.display_name().into_owned(), entry.hidden)),
                );
            }
        }
        hidden_flags.sort();
        assert_eq!(
            hidden_flags,
            vec![
                (".secret".to_owned(), true),
                ("visible.txt".to_owned(), false),
            ]
        );
    }

    #[test]
    fn many_entries_stream_in_batches() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..5000 {
            fs::write(dir.path().join(format!("file{index:04}.txt")), []).unwrap();
        }

        let task = task();
        let mut entry_batches = 0usize;
        let mut meta_batches = 0usize;
        let mut entries = 0usize;
        let mut inline_ready = 0usize;
        let mut updates = 0usize;
        let outcome = stream_directory(
            dir.path(),
            &ListingOptions::default(),
            &task,
            &mut |event| {
                match event {
                    ListingEvent::Entries(batch) => {
                        entry_batches += 1;
                        entries += batch.len();
                        inline_ready += batch.iter().filter(|e| e.meta == MetaState::Ready).count();
                        assert!(batch.len() <= ENTRY_BATCH);
                    }
                    ListingEvent::Metadata(batch) => {
                        meta_batches += 1;
                        updates += batch.len();
                        assert!(batch.len() <= META_BATCH);
                    }
                }
                true
            },
        )
        .unwrap();

        assert_eq!(entries, 5000);
        assert_eq!(inline_ready + updates, 5000);
        assert_eq!(outcome.stats.entries, 5000);
        assert_eq!(outcome.stats.files, 5000);
        assert_eq!(outcome.stats.dirs, 0);
        assert!(entry_batches >= 5000 / ENTRY_BATCH);
        if updates > 0 {
            assert!(meta_batches >= updates / META_BATCH);
        }
        assert!(!outcome.cancelled);
    }

    #[test]
    fn metadata_flushes_mid_walk_once_the_queue_is_full() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..10 {
            fs::write(dir.path().join(format!("file{index}.txt")), b"x").unwrap();
        }
        let options = ListingOptions {
            entry_batch: 2,
            // Flush threshold is 4 pending refs; with 10 files it must flush mid-walk.
            meta_batch: 1,
            ..ListingOptions::default()
        };

        let task = task();
        let mut sent = std::collections::HashSet::new();
        let mut entries_seen = 0usize;
        let mut metadata_before_last_entries = false;
        let outcome = stream_directory(dir.path(), &options, &task, &mut |event| {
            match event {
                ListingEvent::Entries(batch) => {
                    entries_seen += batch.len();
                    sent.extend(batch.iter().map(|entry| entry.id));
                }
                ListingEvent::Metadata(batch) => {
                    // Metadata never arrives for an id the sink has not seen.
                    assert!(batch.iter().all(|update| sent.contains(&update.id)));
                    if entries_seen < 10 {
                        metadata_before_last_entries = true;
                    }
                }
            }
            true
        })
        .unwrap();

        assert!(metadata_before_last_entries);
        assert_eq!(outcome.stats.entries, 10);
        assert_eq!(outcome.stats.files, 10);
        assert_eq!(outcome.stats.bytes, 10);
        assert!(!outcome.cancelled);
    }

    #[test]
    fn sink_stop_during_metadata_flush_ends_the_pass() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..10 {
            fs::write(dir.path().join(format!("file{index}.txt")), b"x").unwrap();
        }
        let options = ListingOptions {
            entry_batch: 2,
            meta_batch: 1,
            ..ListingOptions::default()
        };

        let task = task();
        let mut entries_seen = 0usize;
        let outcome = stream_directory(dir.path(), &options, &task, &mut |event| match event {
            ListingEvent::Entries(batch) => {
                entries_seen += batch.len();
                true
            }
            ListingEvent::Metadata(_) => false,
        })
        .unwrap();

        assert!(outcome.cancelled);
        // Two entry batches were sent before the first metadata flush stopped the pass.
        assert_eq!(entries_seen, 4);
    }

    #[test]
    fn zero_batch_sizes_are_clamped_to_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"x").unwrap();
        let options = ListingOptions {
            entry_batch: 0,
            meta_batch: 0,
            ..ListingOptions::default()
        };
        let (outcome, events) = collect(dir.path(), &options);
        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(outcome.stats.bytes, 1);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ListingEvent::Entries(batch) if batch.len() == 1))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ListingEvent::Metadata(batch) if batch.len() == 1))
        );
    }

    #[test]
    fn cancellation_stops_the_listing() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..600 {
            fs::write(dir.path().join(format!("file{index:04}.txt")), []).unwrap();
        }

        let guard = TaskGuard::new();
        let task = guard.begin(Generation(1));
        let mut emitted = 0usize;
        let mut metadata_seen = false;
        let outcome = stream_directory(
            dir.path(),
            &ListingOptions::default(),
            &task,
            &mut |event| match event {
                ListingEvent::Entries(batch) => {
                    emitted += batch.len();
                    guard.cancel();
                    true
                }
                ListingEvent::Metadata(_) => {
                    metadata_seen = true;
                    true
                }
            },
        )
        .unwrap();

        assert!(outcome.cancelled);
        assert_eq!(emitted, ENTRY_BATCH);
        assert!(!metadata_seen);
    }

    #[test]
    fn missing_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let task = task();
        let error = stream_directory(
            &dir.path().join("does-not-exist"),
            &ListingOptions::default(),
            &task,
            &mut |_| true,
        )
        .unwrap_err();
        assert!(matches!(error, FsError::NotFound { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn permission_denied_is_reported() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        // Root ignores permission bits, so there is nothing to assert in that case.
        if fs::metadata(dir.path()).unwrap().uid() == 0 {
            return;
        }
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let task = task();
        let error = stream_directory(&locked, &ListingOptions::default(), &task, &mut |_| true)
            .unwrap_err();
        assert!(matches!(error, FsError::PermissionDenied { .. }));

        // Restore so the TempDir can be cleaned up.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn broken_symlinks_are_listed_as_links() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path().join("missing"), dir.path().join("dangling"))
            .unwrap();

        let (outcome, events) = collect(dir.path(), &ListingOptions::default());
        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(outcome.stats.files, 0);
        assert_eq!(outcome.stats.dirs, 0);
        let mut kinds = Vec::new();
        for event in &events {
            if let ListingEvent::Entries(batch) = event {
                kinds.extend(batch.iter().map(|entry| entry.kind));
            }
        }
        assert_eq!(kinds, vec![EntryKind::Symlink]);
    }

    #[test]
    fn sink_stop_ends_the_pass_without_metadata() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..600 {
            fs::write(dir.path().join(format!("file{index:04}.txt")), []).unwrap();
        }

        let task = task();
        let mut emitted = 0usize;
        let mut metadata_seen = false;
        let outcome = stream_directory(
            dir.path(),
            &ListingOptions::default(),
            &task,
            &mut |event| match event {
                ListingEvent::Entries(batch) => {
                    emitted += batch.len();
                    false
                }
                ListingEvent::Metadata(_) => {
                    metadata_seen = true;
                    true
                }
            },
        )
        .unwrap();

        assert!(outcome.cancelled);
        assert_eq!(emitted, ENTRY_BATCH);
        assert!(!metadata_seen);
    }

    #[test]
    fn metadata_can_be_disabled() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"hello").unwrap();

        let options = ListingOptions {
            fill_metadata: false,
            ..ListingOptions::default()
        };
        let (outcome, events) = collect(dir.path(), &options);

        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ListingEvent::Metadata(_)))
        );
        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(outcome.stats.bytes, 0);
    }

    // On Windows, `NtQueryDirectoryFile` delivers name and metadata atomically in a single
    // pass, so deleting a file after enumeration cannot fail a second-pass `stat`.
    #[cfg(not(windows))]
    #[test]
    fn metadata_errors_are_collected() {
        let dir = tempfile::tempdir().unwrap();
        let doomed = dir.path().join("doomed.txt");
        fs::write(&doomed, b"x").unwrap();
        fs::write(dir.path().join("kept.txt"), b"y").unwrap();

        let task = task();
        let mut removed = false;
        let mut failed_updates = 0usize;
        let outcome = stream_directory(
            dir.path(),
            &ListingOptions::default(),
            &task,
            &mut |event| {
                match event {
                    // Delete between the name-first pass and the metadata pass.
                    ListingEvent::Entries(_) if !removed => {
                        fs::remove_file(&doomed).unwrap();
                        removed = true;
                    }
                    ListingEvent::Metadata(batch) => {
                        failed_updates += batch
                            .iter()
                            .filter(|update| update.meta == MetaState::Failed)
                            .count();
                    }
                    _ => {}
                }
                true
            },
        )
        .unwrap();

        assert!(removed);
        assert_eq!(outcome.stats.entries, 2);
        assert_eq!(outcome.errors.len(), 1);
        assert_eq!(outcome.errors[0].path, doomed);
        assert!(matches!(outcome.errors[0].error, FsError::NotFound { .. }));
        assert_eq!(failed_updates, 1);
        assert!(!outcome.cancelled);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_round_trip() {
        use std::ffi::OsStr;
        #[cfg(not(target_os = "macos"))]
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        #[cfg(not(target_os = "macos"))]
        let name = OsStr::from_bytes(b"bad\xFFname.txt");
        // APFS rejects invalid UTF-8. Exercise a literal replacement character there.
        #[cfg(target_os = "macos")]
        let name = OsStr::new("bad\u{fffd}name.txt");
        fs::write(dir.path().join(name), b"x").unwrap();

        let (outcome, events) = collect(dir.path(), &ListingOptions::default());
        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(entry_names(&events), vec![name.to_os_string()]);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_entries_are_collected_not_fatal() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        if fs::metadata(dir.path()).unwrap().uid() == 0 {
            return;
        }
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("inside.txt"), b"x").unwrap();
        // Readable but not searchable: read_dir yields the name, lstat fails.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();

        let (outcome, events) = collect(&locked, &ListingOptions::default());

        assert_eq!(outcome.stats.entries, 1);
        assert_eq!(outcome.errors.len(), 1);
        assert!(matches!(
            outcome.errors[0].error,
            FsError::PermissionDenied { .. }
        ));
        assert!(!outcome.cancelled);
        assert!(events.iter().any(|event| matches!(
            event,
            ListingEvent::Metadata(batch)
                if batch.iter().any(|update| update.meta == MetaState::Failed)
        )));

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
