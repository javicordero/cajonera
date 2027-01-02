//! Listings and navigation behind the Columns view ([`crate::views::files::columns`]).
//!
//! The folders beside the current one are read on workers and never watched. They are checked
//! again whenever the pane lists its own folder (navigation, refresh, a finished operation or a
//! change on disk), and read only if their modification time moved.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use cajonera_core::fs::{ListingEvent, ListingOptions, TaskGuard, sort_order, stream_directory};
use cajonera_core::{CancelToken, FileEntry, Generation, ListingState, PaneId, SortSpec, ViewMode};
use rune::{Tx, Waker};

use crate::state::AppState;
use crate::views::files::columns::{Follow, SideColumn, SideListing, column_key, same_entry};
use crate::views::files::{FilesHost, row_key};

/// Rest on a folder before it is read, so holding an arrow key does not read every one.
const REST: Duration = Duration::from_millis(60);
/// A read shorter than this shows nothing instead of flashing a message.
const SLOW: Duration = Duration::from_millis(200);
/// How long the view follows an entry after its folder is listed, for the sort that comes after.
const FOLLOW: Duration = Duration::from_secs(1);

/// What a listing answers. A new generation of the pane asks again.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Request {
    generation: Generation,
    sort: SortSpec,
    show_hidden: bool,
}

impl Request {
    pub(crate) fn of(state: &AppState, pane: PaneId) -> Option<Self> {
        let shown = state.pane(pane)?;
        Some(Self {
            generation: shown.dir.generation,
            sort: shown.dir.sort,
            show_hidden: state.show_hidden,
        })
    }
}

pub(crate) struct Listing {
    pub(crate) entries: Vec<FileEntry>,
    stamp: Option<SystemTime>,
}

pub(crate) struct Job {
    pub(crate) request: Request,
    /// `None` when the folder did not change.
    pub(crate) reply: rune::task::Reply<Result<Option<Listing>, String>>,
    cancel: CancelToken,
    started: Instant,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Loading state of one side column.
pub struct Load {
    due: Instant,
    loaded: Option<Request>,
    stamp: Option<SystemTime>,
    job: Option<Job>,
}

impl Load {
    pub fn new(due: Instant) -> Self {
        Self {
            due,
            loaded: None,
            stamp: None,
            job: None,
        }
    }
}

/// Starts reading `dir` on a worker, unless it still has the `known` time.
pub(crate) fn read(
    dir: &Path,
    request: Request,
    known: Option<SystemTime>,
    wake: &Option<Waker>,
    now: Instant,
) -> std::io::Result<Job> {
    let cancel = CancelToken::default();
    let dir = dir.to_path_buf();
    let token = cancel.clone();
    let reply = rune::task::spawn_reply("side-column", wake.clone(), move || {
        list(&dir, request.sort, request.show_hidden, known, token)
    })?;
    Ok(Job {
        request,
        reply,
        cancel,
        started: now,
    })
}

/// Collects and starts reads for one column. Returns whether it changed.
fn advance(
    column: &mut SideColumn,
    request: Request,
    wake: &Option<Waker>,
    now: Instant,
    tx: &mut Tx,
) -> bool {
    let mut changed = false;
    if let Some(job) = &mut column.load.job
        && let Some(result) = job.reply.take()
    {
        column.load.loaded = Some(job.request);
        column.load.job = None;
        match result.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(None) => {}
            Ok(Some(listing)) => {
                column.load.stamp = listing.stamp;
                column.set_entries(listing.entries);
                changed = true;
            }
            Err(error) => {
                column.load.stamp = None;
                column.listing = SideListing::Failed(error);
                changed = true;
            }
        }
    }
    // A read in progress finishes even if it is already out of date: in a folder that keeps
    // changing, restarting it would never show anything.
    if column.load.job.is_none() && column.load.loaded != Some(request) {
        if now < column.load.due {
            tx.wake_after(column.load.due - now);
            return changed;
        }
        let known = column.load.stamp.filter(|_| {
            column.load.loaded.is_some_and(|loaded| {
                loaded.sort == request.sort && loaded.show_hidden == request.show_hidden
            })
        });
        match read(&column.dir, request, known, wake, now) {
            Ok(job) => column.load.job = Some(job),
            Err(error) => {
                column.load.loaded = Some(request);
                column.listing = SideListing::Failed(error.to_string());
                changed = true;
            }
        }
    }
    if let Some(job) = &column.load.job
        && column.listing == SideListing::Loading(false)
    {
        let waited = now.saturating_duration_since(job.started);
        if waited >= SLOW {
            column.listing = SideListing::Loading(true);
            changed = true;
        } else {
            tx.wake_after(SLOW - waited);
        }
    }
    changed
}

/// Reads and sorts one folder, or returns `None` if it still has the `known` time.
fn list(
    dir: &Path,
    sort: SortSpec,
    show_hidden: bool,
    known: Option<SystemTime>,
    cancel: CancelToken,
) -> Result<Option<Listing>, String> {
    // Taken before reading: a change during the read is then found by the next check.
    let stamp = std::fs::metadata(dir).and_then(|meta| meta.modified()).ok();
    if known.is_some() && known == stamp {
        return Ok(None);
    }
    let options = ListingOptions {
        show_hidden,
        ..ListingOptions::default()
    };
    let task = TaskGuard::with_cancel_token(cancel).begin(Generation(1));
    let mut entries: Vec<FileEntry> = Vec::new();
    stream_directory(dir, &options, &task, &mut |event| {
        match event {
            ListingEvent::Entries(batch) => entries.extend(batch),
            ListingEvent::Metadata(updates) => {
                for update in updates {
                    if let Some(entry) = entries.get_mut(update.id as usize) {
                        entry.size = update.size;
                        entry.modified = update.modified;
                        entry.mime = update.mime;
                        entry.meta = update.meta;
                        entry.extra = update.extra;
                        if let Some(icon) = update.icon {
                            entry.icon = icon;
                        }
                    }
                }
            }
        }
        true
    })
    .map_err(|error| error.to_string())?;
    let order = sort_order(&entries, sort);
    let mut slots: Vec<Option<FileEntry>> = entries.into_iter().map(Some).collect();
    let entries = order
        .into_iter()
        .filter_map(|id| slots.get_mut(id as usize)?.take())
        .collect();
    Ok(Some(Listing { entries, stamp }))
}

/// Keeps the side columns of every visible pane up to date.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    if !tx.window_visible() {
        return false;
    }
    let now = Instant::now();
    let mut changed = false;
    for pane in state.visible_panes() {
        let Some(request) = Request::of(state, pane) else {
            continue;
        };
        let complete = state
            .pane(pane)
            .is_some_and(|shown| shown.dir.state == ListingState::Complete);
        let wake = state.wake.clone();
        let Some(files) = state
            .files
            .get_mut(&pane)
            .filter(|files| files.mode() == ViewMode::Columns)
        else {
            continue;
        };
        let child = files.selected_dir();
        let columns = &mut files.files_mut().columns;
        columns.settle();
        let shown = columns.shown();
        let child = child.filter(|_| columns.has_preview());

        let before = columns.side.len();
        columns.side.retain(|column| {
            child.as_deref() == Some(&*column.dir)
                || shown.iter().any(|(dir, _)| *dir == column.dir)
        });
        changed |= columns.side.len() != before;
        let wanted = shown
            .iter()
            .map(|(dir, _)| (dir, now))
            .chain(child.iter().map(|dir| (dir, now + REST)));
        for (dir, due) in wanted {
            if columns.column(dir).is_none() {
                columns.side.push(SideColumn::new(dir.clone(), due));
                changed = true;
            }
        }
        for column in &mut columns.side {
            changed |= advance(column, request, &wake, now, tx);
            // Bring the folder that leads to the current one into view.
            if column.reveal
                && column.listing == SideListing::Ready
                && let Some((_, next)) = shown.iter().find(|(dir, _)| *dir == column.dir)
            {
                column.reveal = false;
                if let Some(entry) = column.entries.iter().find(|e| same_entry(&e.path(), next)) {
                    tx.scroll_into_view_in(column_key(pane.0, &column.dir), row_key(&entry.path()));
                    changed = true;
                }
            }
        }
        changed |= follow(state, pane, complete, now, tx);
    }
    changed
}

/// Shows the entry selected from another column once its own folder is listed.
fn follow(state: &mut AppState, pane: PaneId, complete: bool, now: Instant, tx: &mut Tx) -> bool {
    let active = state.active_pane_id() == Some(pane);
    let Some(files) = state.files.get_mut(&pane) else {
        return false;
    };
    let version = files.files().rows_version;
    let state_ref = files.files();
    let Some(target) = &state_ref.columns.follow else {
        return false;
    };
    let stale = !active
        || state_ref.selection.cursor() != Some(target.path.as_path())
        || target.until.is_some_and(|until| now >= until);
    let columns = &mut files.files_mut().columns;
    if stale {
        columns.follow = None;
        return false;
    }
    let Some(target) = columns.follow.as_mut().filter(|_| complete) else {
        return false;
    };
    target.until.get_or_insert(now + FOLLOW);
    let moved = target.shown != Some(version);
    let menu = target.menu;
    if !moved && menu.is_none() {
        return false;
    }
    target.shown = Some(version);
    let path = target.path.clone();
    if moved {
        tx.scroll_into_view_in("files/list", row_key(&path));
    }
    // The rows can arrive after the listing completes: the menu waits for its entry.
    if let Some(point) = menu
        && state
            .selected_entry()
            .is_some_and(|entry| entry.path() == path)
    {
        if let Some(target) = state
            .files
            .get_mut(&pane)
            .and_then(|files| files.files_mut().columns.follow.as_mut())
        {
            target.menu = None;
        }
        state.entry_context_menu(&path, point, tx);
        return true;
    }
    moved
}

/// Width of the file details the active pane shows in its last column, if it does.
pub fn preview_width(state: &AppState) -> Option<f32> {
    let files = state.files_pane()?;
    (files.mode() == ViewMode::Columns && state.search.is_none())
        .then(|| files.files().columns.preview_width())
        .flatten()
}

impl AppState {
    /// Makes the folder holding `path` the current one of `pane`, with `path` selected.
    pub fn reveal_in_columns(
        &mut self,
        pane: PaneId,
        path: &Path,
        is_dir: bool,
        menu: Option<(f32, f32)>,
        tx: &mut Tx,
    ) {
        let Some(dir) = path.parent() else {
            return;
        };
        self.focus_pane(pane.0, tx);
        if self
            .pane(pane)
            .is_some_and(|shown| shown.nav.current != *dir)
        {
            AppState::open_path(self, pane, dir.to_path_buf(), true);
        }
        if let Some(files) = self.files.get_mut(&pane) {
            let files = files.files_mut();
            files.selection.select_only(path);
            files.columns.follow = Some(Follow {
                path: path.to_path_buf(),
                is_dir,
                menu,
                shown: None,
                until: None,
            });
        }
        crate::views::shell::focus_file_view(self, tx);
    }

    /// Goes up one folder, leaving the one it came from selected.
    pub fn leave_column(&mut self, tx: &mut Tx) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        if let Some(current) = self.active_folder().map(Path::to_path_buf) {
            self.reveal_in_columns(pane, &current, true, None, tx);
        }
    }

    /// Enters the selected folder and selects its first entry when it is already known.
    pub fn enter_column(&mut self, tx: &mut Tx) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        let Some(dir) = self
            .selected_entry()
            .filter(|entry| entry.kind.is_dir())
            .map(|entry| entry.path())
        else {
            return;
        };
        let first: Option<(PathBuf, bool)> = self
            .files()
            .columns
            .column(&dir)
            .and_then(|column| column.entries.first())
            .map(|entry| (entry.path(), entry.kind.is_dir()));
        match first {
            Some((path, is_dir)) => self.reveal_in_columns(pane, &path, is_dir, None, tx),
            None => AppState::open_path(self, pane, dir, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_read_sorted_and_only_again_if_it_changed() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["file10.txt", "file2.txt", ".hidden"] {
            std::fs::write(tmp.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(tmp.path().join("zeta")).unwrap();
        let read = |hidden, known| {
            list(
                tmp.path(),
                SortSpec::default(),
                hidden,
                known,
                CancelToken::default(),
            )
        };
        let names = |listing: &Listing| {
            listing
                .entries
                .iter()
                .map(|entry| entry.display_name().into_owned())
                .collect::<Vec<_>>()
        };
        let listing = read(false, None).unwrap().unwrap();
        assert_eq!(names(&listing), ["zeta", "file2.txt", "file10.txt"]);
        assert_eq!(listing.entries[1].size, Some(1));
        assert!(read(false, listing.stamp).unwrap().is_none(), "unchanged");
        assert_eq!(read(true, None).unwrap().unwrap().entries.len(), 4);
        let old = listing.stamp.map(|stamp| stamp - Duration::from_secs(5));
        assert!(read(false, old).unwrap().is_some(), "changed");
    }

    #[test]
    fn an_unreadable_folder_reports_why() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("gone");
        assert!(
            list(
                &gone,
                SortSpec::default(),
                false,
                None,
                CancelToken::default()
            )
            .is_err()
        );
    }
}
