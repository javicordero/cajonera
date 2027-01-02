//! Recursive on-demand search: walk, match, rank, stream, cap, cancel.
//!
//! Symlink policy: links found below the root are never followed (so a loop is
//! impossible); the root itself is followed when it is a link, because the
//! caller explicitly chose it. Unreadable directories are skipped and counted,
//! never fatal. Hidden entries are visited only when the caller says hidden
//! files are visible, and `.gitignore`/`.ignore` files are respected only when
//! the caller opts in (a file manager should show what is on disk by default).
//! Trash folders and pseudo filesystems are pruned when identifiable, and the
//! caller may bound the walk by depth, batch size and total results.
//!
//! Results are streamed in ranked batches over a channel. The receiver is
//! expected to be the UI side; a dropped receiver stops the walk.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crossbeam_channel::Sender;
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;

use crate::events::{FsError, SearchHit, SearchOutcome, SearchQuery};
use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::matcher::NameMatcher;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// Default hard cap on streamed results (`search.max_results`).
pub const DEFAULT_MAX_RESULTS: usize = 10_000;

/// Default number of hits per streamed batch.
pub const BATCH_SIZE: usize = 256;

/// Hard upper bound on `SearchOptions::batch_size`.
///
/// The batch is the unit of memory the walk buffers before a send, so a
/// misconfigured (or hostile) value must not be able to make it unbounded.
pub const MAX_BATCH_SIZE: usize = 4096;

/// Everything one recursive search needs. Built from `Command::Search` by core.
#[derive(Clone, Debug)]
pub struct SearchOptions {
    pub root: PathBuf,
    pub text: String,
    pub smart_case: bool,
    pub show_hidden: bool,
    pub respect_gitignore: bool,
    /// 0 disables the cap; otherwise the walk stops at exactly this many hits.
    pub max_results: usize,
    /// Hits per streamed batch, clamped to `1..=MAX_BATCH_SIZE`.
    pub batch_size: usize,
    /// Maximum depth below the root; `None` walks the whole tree.
    ///
    /// The root is depth 0, so `Some(1)` only visits its direct children. A
    /// file root is always matched: the limit bounds a tree walk.
    pub max_depth: Option<usize>,
    /// Optional globset filters matched against paths relative to `root`.
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            text: String::new(),
            smart_case: true,
            show_hidden: false,
            respect_gitignore: false,
            max_results: DEFAULT_MAX_RESULTS,
            batch_size: BATCH_SIZE,
            max_depth: None,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
        }
    }
}

impl SearchOptions {
    pub fn new(root: impl Into<PathBuf>, text: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            text: text.into().trim().to_owned(),
            ..Self::default()
        }
    }

    /// Adapt the shared `Command::Search` query. `show_hidden` comes from the pane.
    pub fn from_query(root: PathBuf, query: &SearchQuery, show_hidden: bool) -> Self {
        Self {
            root,
            text: query.text.trim().to_owned(),
            smart_case: query.smart_case,
            show_hidden,
            respect_gitignore: query.respect_gitignore,
            max_results: query.max_results,
            ..Self::default()
        }
    }
}

/// One search result with the metadata known during the walk.
#[derive(Clone, Debug)]
pub struct SearchMatch {
    pub hidden: bool,
    /// Absent when the entry disappeared or metadata was inaccessible.
    pub readonly: Option<bool>,
    pub path: PathBuf,
    pub name: std::ffi::OsString,
    pub parent: PathBuf,
    pub kind: EntryKind,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    /// Matcher score; higher is better.
    pub score: u32,
}

impl From<SearchMatch> for SearchHit {
    fn from(hit: SearchMatch) -> Self {
        Self {
            hidden: hit.hidden,
            metadata: hit.readonly.map(|readonly| crate::events::MetaUpdate {
                id: 0,
                readonly,
                size: hit.size.filter(|_| hit.kind == EntryKind::File),
                modified: hit.modified,
                mime: None,
                icon: None,
                meta: crate::model::MetaState::Ready,
                extra: None,
            }),
            path: hit.path,
            name: hit.name,
            kind: hit.kind,
            score: hit.score,
        }
    }
}

/// A batch of hits, ranked best-first `within the batch`.
///
/// Batches arrive in walk order, so the stream as a whole is not globally
/// ranked: the UI appends batches in arrival order. Global ordering would require
/// buffering every hit before emitting anything and defeat streaming
/// (architecture §8.2); v1 accepts per-batch ranking.
#[derive(Clone, Debug)]
pub struct SearchBatch {
    pub hits: Vec<SearchMatch>,
}

impl SearchBatch {
    /// Convert to the shared UI contract type.
    pub fn into_events(self) -> Vec<SearchHit> {
        self.hits.into_iter().map(SearchHit::from).collect()
    }
}

/// How one search ended.
///
/// `found` counts matching entries; `delivered` counts hits that actually
/// reached the receiver, so a closed channel can leave `found > delivered`.
/// Outcome precedence is documented on [`SearchSummary::outcome`].
#[derive(Clone, Debug, Default)]
pub struct SearchSummary {
    pub found: u64,
    pub delivered: u64,
    pub scanned: u64,
    pub errors: u32,
    pub capped: bool,
    pub cancelled: bool,
    /// The receiving side dropped the channel and the walk stopped.
    pub receiver_closed: bool,
    /// Root could not be opened, or the glob filters were invalid.
    pub failure: Option<FsError>,
}

impl SearchSummary {
    /// Map onto the shared `UiEvent::SearchDone` contract.
    ///
    /// Precedence: `failure` > `capped` > `cancelled`/`receiver_closed` >
    /// completed. `capped` wins over `cancelled` on purpose: the result set is
    /// complete up to the cap, so the UI must keep the "results capped" banner
    /// instead of silently dropping it.
    pub fn outcome(&self) -> SearchOutcome {
        if let Some(error) = &self.failure {
            SearchOutcome::Failed(error.clone())
        } else if self.capped {
            SearchOutcome::Completed {
                errors: self.errors,
                capped: true,
            }
        } else if self.cancelled || self.receiver_closed {
            SearchOutcome::Cancelled
        } else {
            SearchOutcome::Completed {
                errors: self.errors,
                capped: false,
            }
        }
    }
}

/// Cancellation handle for a running search. Cheap to clone; the UI keeps one
/// to cancel on Esc, navigation or a new query.
#[derive(Clone, Default)]
pub struct SearchHandle {
    cancel: CancelToken,
}

impl SearchHandle {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// A prepared search: options, compiled glob filters and its cancellation token.
pub struct SearchJob {
    options: SearchOptions,
    filters: GlobFilters,
    cancel: CancelToken,
}

impl SearchJob {
    /// Compile the glob filters. Invalid patterns are a caller bug, reported early.
    pub fn new(options: SearchOptions) -> Result<Self, globset::Error> {
        Self::with_token(options, CancelToken::default())
    }

    pub fn with_token(options: SearchOptions, cancel: CancelToken) -> Result<Self, globset::Error> {
        let filters = GlobFilters::new(&options.include_globs, &options.exclude_globs)?;
        Ok(Self {
            options,
            filters,
            cancel,
        })
    }

    pub fn options(&self) -> &SearchOptions {
        &self.options
    }

    pub fn handle(&self) -> SearchHandle {
        SearchHandle {
            cancel: self.cancel.clone(),
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Run to completion (or cancellation) on the calling thread.
    pub fn run(&self, tx: Sender<SearchBatch>) -> SearchSummary {
        run_search(self, tx)
    }
}

/// Walk `job`'s root and stream ranked batches into `tx`. Runs on whatever
/// thread the caller provides: the dedicated search thread is core's business.
pub fn run_search(job: &SearchJob, tx: Sender<SearchBatch>) -> SearchSummary {
    run(job, Sink::Detailed(tx, Vec::new()))
}

impl SearchJob {
    /// Stream just the fields displayed by the shell, without per-hit stat calls.
    pub(crate) fn run_ui(&self, mut send: impl FnMut(Vec<SearchHit>) -> bool) -> SearchSummary {
        run(self, Sink::Ui(&mut send, Vec::new()))
    }
}

fn run<'a>(job: &'a SearchJob, mut sink: Sink<'a>) -> SearchSummary {
    let options = job.options();
    let mut summary = SearchSummary::default();
    if job.is_cancelled() {
        summary.cancelled = true;
        return summary;
    }
    let root = options.root.as_path();
    let root_meta = match std::fs::metadata(root) {
        Ok(meta) => meta,
        Err(error) => {
            summary.failure = Some(fs_error(root, &error));
            return summary;
        }
    };
    let mut matcher = NameMatcher::new(&options.text, options.smart_case);
    if matcher.is_empty() {
        return summary;
    }
    let batch_size = options.batch_size.clamp(1, MAX_BATCH_SIZE);
    let max_results = if options.max_results == 0 {
        usize::MAX
    } else {
        options.max_results
    };

    if !root_meta.is_dir() {
        // Degenerate root: a single file.
        if let Some(name) = root.file_name() {
            let relative = Path::new(name);
            if (options.show_hidden || !hidden_hit(Some(&root_meta), name))
                && job.filters.includes(relative)
                && !job.filters.excludes(relative)
                && let Some(score) = matcher.score_os(name)
            {
                summary.found = 1;
                let hit = SearchMatch {
                    hidden: hidden_hit(Some(&root_meta), name),
                    readonly: Some(root_meta.permissions().readonly()),
                    path: root.to_path_buf(),
                    name: name.to_os_string(),
                    parent: root.parent().map(Path::to_path_buf).unwrap_or_default(),
                    kind: kind_of(Some(root_meta.file_type())),
                    size: Some(root_meta.len()),
                    modified: root_meta.modified().ok(),
                    score,
                };
                let result = match &mut sink {
                    Sink::Detailed(tx, batch) => {
                        batch.push(hit);
                        flush(tx, batch, &job.cancel)
                    }
                    Sink::Ui(send, _) => {
                        if send(vec![hit.into()]) {
                            FlushOutcome::Delivered(1)
                        } else {
                            FlushOutcome::Disconnected
                        }
                    }
                };
                match result {
                    FlushOutcome::Delivered(count) => summary.delivered = count as u64,
                    FlushOutcome::Cancelled => summary.cancelled = true,
                    FlushOutcome::Disconnected => summary.receiver_closed = true,
                }
            }
        }
        return summary;
    }

    let mut scan = Scan {
        job,
        matcher,
        summary,
        sink,
        batch_size,
        max_results,
    };
    #[cfg(target_os = "linux")]
    if !options.respect_gitignore && job.filters.include.is_none() && job.filters.exclude.is_none()
    {
        linux::walk(&mut scan, root);
        scan.flush();
        return scan.summary;
    }
    #[cfg(windows)]
    if !options.respect_gitignore && job.filters.include.is_none() && job.filters.exclude.is_none()
    {
        windows::walk(&mut scan, root);
        scan.flush();
        return scan.summary;
    }
    scan.portable(root, 0);
    scan.flush();
    scan.summary
}

const FIRST_BATCH_SCAN_LIMIT: u64 = 2048;

enum Sink<'a> {
    Detailed(Sender<SearchBatch>, Vec<SearchMatch>),
    Ui(&'a mut dyn FnMut(Vec<SearchHit>) -> bool, Vec<SearchHit>),
}

struct Scan<'a> {
    job: &'a SearchJob,
    matcher: NameMatcher,
    summary: SearchSummary,
    sink: Sink<'a>,
    batch_size: usize,
    max_results: usize,
}

impl Scan<'_> {
    fn cancelled(&mut self) -> bool {
        self.summary.cancelled |= self.job.is_cancelled();
        self.summary.cancelled
    }

    // Flush even a solitary early hit when the rest of the tree is large.
    fn scanned_entry(&mut self) -> bool {
        self.summary.scanned += 1;
        if self.summary.scanned == FIRST_BATCH_SCAN_LIMIT
            && matches!(self.sink, Sink::Ui(..))
            && self.summary.delivered == 0
        {
            return self.flush() && !self.cancelled();
        }
        true
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.summary.errors += 1;
        tracing::debug!(%error, "search skipped an unreadable entry");
    }

    fn hit(&mut self, path: PathBuf, name: &OsStr, kind: EntryKind, score: u32) -> bool {
        let meta = path.symlink_metadata().ok();
        let hidden = hidden_hit(meta.as_ref(), name);
        let readonly = meta.as_ref().map(|m| m.permissions().readonly());
        let size = meta.as_ref().filter(|m| !m.is_dir()).map(|m| m.len());
        let modified = meta.and_then(|m| m.modified().ok());
        let hit = SearchMatch {
            parent: match self.sink {
                Sink::Detailed(..) => path.parent().unwrap_or(Path::new("")).to_owned(),
                Sink::Ui(..) => PathBuf::new(),
            },
            path,
            hidden,
            readonly,
            name: name.to_owned(),
            kind,
            score,
            size,
            modified,
        };
        self.push_match(hit)
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn push_match(&mut self, hit: SearchMatch) -> bool {
        self.summary.found += 1;
        let len = match &mut self.sink {
            Sink::Detailed(_, batch) => {
                batch.push(hit);
                batch.len()
            }
            Sink::Ui(_, batch) => {
                batch.push(hit.into());
                batch.len()
            }
        };
        if self.summary.found >= self.max_results as u64 {
            self.summary.capped = true;
            return false;
        }
        // Sparse UI searches should not wait for 256 hits or end-of-tree.
        let early = matches!(self.sink, Sink::Ui(..))
            && self.summary.delivered == 0
            && self.summary.scanned >= FIRST_BATCH_SCAN_LIMIT;
        (len < self.batch_size && !early) || self.flush()
    }

    fn flush(&mut self) -> bool {
        let outcome = match &mut self.sink {
            Sink::Detailed(tx, batch) => flush(tx, batch, &self.job.cancel),
            Sink::Ui(send, hits) => {
                if hits.is_empty() {
                    return true;
                }
                hits.sort_unstable_by(|a, b| {
                    b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path))
                });
                let count = hits.len();
                if send(std::mem::take(hits)) {
                    FlushOutcome::Delivered(count)
                } else {
                    FlushOutcome::Disconnected
                }
            }
        };
        match outcome {
            FlushOutcome::Delivered(n) => {
                self.summary.delivered += n as u64;
                return true;
            }
            FlushOutcome::Cancelled => self.summary.cancelled = true,
            FlushOutcome::Disconnected => {
                // A caller can cancel and drop its receiver while a batch
                // is blocked. Preserve both facts even if send wakes first.
                self.summary.receiver_closed = true;
                self.summary.cancelled |= self.job.is_cancelled();
            }
        }
        false
    }

    fn portable(&mut self, root: &Path, depth: usize) -> bool {
        let job = self.job;
        let options = job.options();
        let walk_root = root.to_path_buf();
        let filter_root = walk_root.clone();
        let exclude = job.filters.exclude.clone();
        let walker = WalkBuilder::new(&walk_root)
            .follow_links(false)
            .hidden(!options.show_hidden)
            .ignore(options.respect_gitignore)
            .git_ignore(options.respect_gitignore)
            .git_global(options.respect_gitignore)
            .git_exclude(options.respect_gitignore)
            .parents(options.respect_gitignore)
            .require_git(false)
            .max_depth(options.max_depth.map(|max| max - depth))
            .filter_entry(move |entry| {
                if entry.depth() == 0 {
                    return true;
                }
                let path = entry.path();
                let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
                if is_dir && is_skipped_dir(path) {
                    return false;
                }
                match &exclude {
                    Some(globs) => !globs.is_match(path.strip_prefix(&filter_root).unwrap_or(path)),
                    None => true,
                }
            })
            .build();

        for result in walker {
            if self.cancelled() {
                return false;
            }
            let entry = match result {
                Ok(entry) => entry,
                Err(error) => {
                    self.error(error);
                    continue;
                }
            };
            if (depth == 0 || entry.depth() != 0) && !self.scanned_entry() {
                return false;
            }
            if entry.depth() == 0 {
                continue;
            }
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap_or(path);
            if !job.filters.includes(relative) {
                continue;
            }
            let name = entry.file_name();
            let Some(score) = self.matcher.score_os(name) else {
                continue;
            };
            if !self.hit(path.to_owned(), name, kind_of(entry.file_type()), score) {
                return false;
            }
        }
        true
    }
}

/// How one batch delivery ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FlushOutcome {
    Delivered(usize),
    Cancelled,
    Disconnected,
}

/// How long a blocked send waits before re-checking cancellation.
const FLUSH_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Send one ranked batch without ever blocking cancellation: a full channel is
/// retried with `send_timeout` while the token stays clear, so Esc or a new
/// query unblocks the search thread even when the UI is not draining.
fn flush(
    tx: &Sender<SearchBatch>,
    batch: &mut Vec<SearchMatch>,
    cancel: &CancelToken,
) -> FlushOutcome {
    if batch.is_empty() {
        return FlushOutcome::Delivered(0);
    }
    batch.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    let count = batch.len();
    let mut message = SearchBatch {
        hits: std::mem::take(batch),
    };
    loop {
        match tx.send_timeout(message, FLUSH_POLL) {
            Ok(()) => return FlushOutcome::Delivered(count),
            Err(crossbeam_channel::SendTimeoutError::Timeout(returned)) => {
                if cancel.is_cancelled() {
                    // Last chance: deliver if a slot opened in the meantime.
                    return match tx.try_send(returned) {
                        Ok(()) => FlushOutcome::Delivered(count),
                        Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                            FlushOutcome::Disconnected
                        }
                        Err(crossbeam_channel::TrySendError::Full(_)) => FlushOutcome::Cancelled,
                    };
                }
                message = returned;
            }
            Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => {
                return FlushOutcome::Disconnected;
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct GlobFilters {
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl GlobFilters {
    fn new(include: &[String], exclude: &[String]) -> Result<Self, globset::Error> {
        Ok(Self {
            include: build_globset(include)?,
            exclude: build_globset(exclude)?,
        })
    }

    fn includes(&self, relative: &Path) -> bool {
        self.include
            .as_ref()
            .is_none_or(|globs| globs.is_match(relative))
    }

    fn excludes(&self, relative: &Path) -> bool {
        self.exclude
            .as_ref()
            .is_some_and(|globs| globs.is_match(relative))
    }
}

fn build_globset(patterns: &[String]) -> Result<Option<GlobSet>, globset::Error> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        builder.add(Glob::new(pattern)?);
    }
    Ok(Some(builder.build()?))
}

fn kind_of(file_type: Option<std::fs::FileType>) -> EntryKind {
    match file_type {
        Some(kind) if kind.is_symlink() => EntryKind::Symlink,
        Some(kind) if kind.is_dir() => EntryKind::Dir,
        Some(kind) if kind.is_file() => EntryKind::File,
        _ => EntryKind::Other,
    }
}

fn hidden_hit(_meta: Option<&std::fs::Metadata>, name: &OsStr) -> bool {
    #[cfg(windows)]
    if _meta.is_some_and(crate::fs::entry::hidden_attribute) {
        return true;
    }
    is_hidden_name(name)
}

fn is_hidden_name(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// Trash and pseudo filesystems are never worth walking.
fn is_skipped_dir(path: &Path) -> bool {
    if is_pseudo_fs_path(path) {
        return true;
    }
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    if name == "$Recycle.Bin" || name == "System Volume Information" {
        return true;
    }
    if name == ".Trash" || name.starts_with(".Trash-") {
        return true;
    }
    name == "Trash"
        && path
            .parent()
            .and_then(Path::file_name)
            .and_then(OsStr::to_str)
            == Some("share")
}

/// Pseudo filesystems whose contents are kernel/virtual state.
///
/// `/proc`, `/sys` and `/dev` are always pruned. `/run` is tmpfs but hosts real
/// data: udisks2 mounts removable media at `/run/media/<user>/<device>` and the
/// per-user runtime directory is `/run/user/<uid>`, so those subtrees stay
/// searchable while the rest of `/run` (locks, systemd state) is pruned. The
/// paths are Unix-style; on Windows nothing matches them.
fn is_pseudo_fs_path(path: &Path) -> bool {
    for pseudo in ["/proc", "/sys", "/dev"] {
        if path.starts_with(pseudo) {
            return true;
        }
    }
    if path.starts_with("/run") {
        let searchable = path.starts_with("/run/media") || path.starts_with("/run/user");
        return !searchable && path != Path::new("/run");
    }
    false
}

fn fs_error(path: &Path, error: &io::Error) -> FsError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => FsError::PermissionDenied {
            path: path.to_path_buf(),
        },
        io::ErrorKind::NotFound => FsError::NotFound {
            path: path.to_path_buf(),
        },
        _ => FsError::Io {
            path: path.to_path_buf(),
            source: io::Error::new(error.kind(), error.to_string()),
        },
    }
}

#[cfg(test)]
mod tests;
