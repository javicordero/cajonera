//! What the user opens, for the order of the search across the PC.
//!
//! A file counts when it is opened. A folder counts once per visit, and only if the user
//! stayed in it, opened something from it or chose it in the search: the ones crossed on
//! the way to another do not count. Nothing runs to find that out; it is decided when the
//! pane goes somewhere else.
//!
//! Hiding the Recent block of the home page stops this too, and what is cleared from
//! Recent is forgotten here: nobody who asked not to keep what they open should find it in
//! another file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::config::{HomeBlock, StateSaver};
use cajonera_core::usage::{UsageLog, unix_now};
use cajonera_core::{PaneId, ToastLevel};

use crate::state::{AppState, Startup};

/// Time in a folder after which it was the destination and not a step.
const STAY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Usage {
    pub log: Arc<UsageLog>,
    /// Started with the first write.
    saver: Option<StateSaver<Arc<UsageLog>>>,
    /// The folder each pane shows.
    visits: HashMap<PaneId, Visit>,
}

struct Visit {
    folder: PathBuf,
    /// When its contents arrived. A folder that cannot be read is not visited.
    since: Option<Instant>,
    /// Chosen by name: it counts as soon as it opens.
    chosen: bool,
    /// Nothing more to count until the pane goes somewhere else.
    counted: bool,
}

impl Visit {
    fn stayed(&self) -> bool {
        !self.counted && self.since.is_some_and(|since| since.elapsed() >= STAY)
    }
}

impl Usage {
    /// Wait for the last write before the program ends.
    pub fn finish(&mut self) {
        self.saver = None;
    }
}

/// Whether the search learns: see [`allowed`]. Never in a `--pick` window.
pub fn enabled(s: &AppState) -> bool {
    !s.is_picker()
        && s.config
            .as_ref()
            .is_none_or(|file| allowed(file.config()) && file.config().search.learn_order)
}

/// Whether what is opened may be remembered at all.
pub fn allowed(config: &cajonera_core::config::Config) -> bool {
    !config.home.is_hidden(HomeBlock::Recent)
}

fn count(s: &mut AppState, path: &Path, folder: bool) {
    // Neither does a window that is only here to choose something.
    if !enabled(s) || s.windows.picker.is_some() || crate::drawer::is_trash_path(path) {
        return;
    }
    // A drive has no name to search for.
    if path.file_name().is_some() {
        change(s, |log| log.record(path, folder, unix_now()));
    }
}

/// Change the log, in every window, and save it.
fn change(s: &mut AppState, change: impl FnOnce(&mut UsageLog) -> bool) {
    if !change(Arc::make_mut(&mut s.usage.log)) {
        return;
    }
    s.windows
        .broadcast(&s.usage.log, |other, log| other.usage.log = log);
    let Some(file) = s.history_paths().map(|paths| paths.usage_file()) else {
        return;
    };
    if s.usage.saver.is_none() {
        let wake = s.wake.clone();
        s.usage.saver = StateSaver::start(
            "cajonera-usage",
            move |log: &Arc<UsageLog>| log.save(&file),
            move || {
                if let Some(wake) = &wake {
                    wake();
                }
            },
        );
    }
    if let Some(saver) = &s.usage.saver {
        saver.save(Arc::clone(&s.usage.log));
    }
}

/// Show the reason when the last save failed.
pub fn poll(s: &mut AppState) -> bool {
    let error = s.usage.saver.as_ref().and_then(StateSaver::take_error);
    error
        .map(|error| s.push_toast(ToastLevel::Error, error))
        .is_some()
}

// ---- what counts ----------------------------------------------------------------------

/// A file was opened, which also makes the folder it was opened from count.
pub fn opened(s: &mut AppState, path: &Path) {
    count(s, path, false);
    let from = |visit: &&mut Visit| {
        !visit.counted && visit.since.is_some() && path.parent() == Some(visit.folder.as_path())
    };
    if let Some(visit) = s.usage.visits.values_mut().find(from) {
        visit.counted = true;
        let folder = visit.folder.clone();
        count(s, &folder, true);
    }
}

/// `pane` shows `folder` from now on, or something that is not a folder.
pub fn show(s: &mut AppState, pane: PaneId, folder: Option<&Path>) {
    let visit = s.usage.visits.get(&pane);
    if visit.is_some_and(|visit| Some(visit.folder.as_path()) == folder) {
        return;
    }
    leave(s, pane);
    if let Some(folder) = folder {
        let visit = Visit {
            folder: folder.to_path_buf(),
            since: None,
            chosen: false,
            // The session came back to it, not the user.
            counted: s.startup != Startup::Ready,
        };
        s.usage.visits.insert(pane, visit);
    }
}

/// The user chose the folder `pane` shows in the search.
pub fn chosen(s: &mut AppState, pane: PaneId) {
    let Some(visit) = s.usage.visits.get_mut(&pane) else {
        return;
    };
    visit.chosen = true;
    if visit.since.is_some() {
        listed(s, pane);
    }
}

/// The contents of the folder `pane` shows arrived.
pub fn listed(s: &mut AppState, pane: PaneId) {
    let Some(visit) = s.usage.visits.get_mut(&pane) else {
        return;
    };
    visit.since.get_or_insert_with(Instant::now);
    if std::mem::take(&mut visit.chosen) {
        visit.counted = true;
        let folder = visit.folder.clone();
        count(s, &folder, true);
    }
}

/// `pane` closes or goes somewhere else.
pub fn leave(s: &mut AppState, pane: PaneId) {
    if let Some(visit) = s.usage.visits.remove(&pane)
        && visit.stayed()
    {
        count(s, &visit.folder, true);
    }
}

/// The tab of `pane` is no longer in front. Coming back to it is not another visit.
pub fn hide(s: &mut AppState, pane: PaneId) {
    let visit = s.usage.visits.remove(&pane);
    let Some(mut visit) = visit.filter(|visit| visit.counted || visit.stayed()) else {
        return;
    };
    if !visit.counted {
        count(s, &visit.folder, true);
        visit.counted = true;
    }
    s.usage.visits.insert(pane, visit);
}

/// The window closes.
pub fn leave_all(s: &mut AppState) {
    let panes: Vec<PaneId> = s.usage.visits.keys().copied().collect();
    for pane in panes {
        leave(s, pane);
    }
}

// ---- what is forgotten or followed ----------------------------------------------------

/// Follow what an operation, an undo or a redo renamed or moved.
pub fn moved(s: &mut AppState, moves: &[(PathBuf, PathBuf)]) {
    change(s, |log| log.relocate(moves));
}

pub fn forget(s: &mut AppState, path: &Path) {
    change(s, |log| log.forget(path));
}

/// Forget every folder, or every file.
pub fn forget_all(s: &mut AppState, folders: bool) {
    change(s, |log| log.forget_all(folders));
}

pub fn clear(s: &mut AppState) {
    change(s, UsageLog::clear);
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
