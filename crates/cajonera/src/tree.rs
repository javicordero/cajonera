//! Reads the folders opened in place in the Details view ([`crate::views::files::tree`]).
//!
//! Like the side columns, they are read on workers and never watched. They are read again
//! whenever the pane lists its own folder: a refresh, a finished operation or a change on disk.

use std::path::PathBuf;
use std::time::Instant;

use cajonera_core::ToastLevel;
use rune::Tx;

use crate::columns::{Job, Request, read};
use crate::state::AppState;

/// Loading state of one open folder.
#[derive(Default)]
pub struct Load {
    loaded: Option<Request>,
    job: Option<Job>,
}

/// Keeps the open folders of every visible pane up to date.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    if !tx.window_visible() {
        return false;
    }
    let now = Instant::now();
    let mut changed = false;
    let mut failed: Vec<(PathBuf, String)> = Vec::new();
    for pane in state.visible_panes() {
        let Some(request) = Request::of(state, pane) else {
            continue;
        };
        let wake = state.wake.clone();
        let Some(files) = state.files.get_mut(&pane).filter(|files| files.has_tree()) else {
            continue;
        };
        let mut moved = false;
        let mut gone = Vec::new();
        for (dir, folder) in files.open_folders() {
            if let Some(job) = &mut folder.load.job
                && let Some(result) = job.reply.take()
            {
                // Once shown, a folder that cannot be read was most likely deleted or renamed.
                let first = folder.load.loaded.is_none();
                folder.load.loaded = Some(job.request);
                folder.load.job = None;
                match result.unwrap_or_else(|error| Err(error.to_string())) {
                    Ok(None) => {}
                    Ok(Some(listing)) => {
                        folder.entries = listing.entries;
                        moved = true;
                    }
                    Err(error) => {
                        gone.push(dir.clone());
                        if first {
                            failed.push((dir.clone(), error));
                        }
                        continue;
                    }
                }
            }
            // As in the side columns, a read that is already out of date still finishes.
            if folder.load.job.is_none() && folder.load.loaded != Some(request) {
                match read(dir, request, None, &wake, now) {
                    Ok(job) => folder.load.job = Some(job),
                    Err(error) => {
                        gone.push(dir.clone());
                        failed.push((dir.clone(), error.to_string()));
                    }
                }
            }
        }
        for dir in &gone {
            files.close_in_place(dir);
        }
        if moved {
            files.refresh_tree();
        }
        changed |= moved || !gone.is_empty();
    }
    for (_, error) in failed {
        let message = crate::i18n::t_args("view.error.read", &[("error", error)]);
        state.push_toast(ToastLevel::Error, message);
    }
    changed
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
