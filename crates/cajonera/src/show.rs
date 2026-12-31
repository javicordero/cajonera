//! "Show in folder": opens the folder of a file another program names, with the file
//! selected and in view. The request is always a launch of Cajonera
//! ([`requests_from_args`]); on Linux the session bus makes it for other programs
//! (`cajonera_core::desktop::show_in_folder`).
//!
//! One running process listens for these launches. It holds a lock file next to the
//! session, so the rest keep opening windows of their own as they always did, and one of
//! them takes over when it ends.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::desktop::show_in_folder::{ShowKind, ShowRequest, requests_from_args};
use cajonera_core::nav::Location;
use cajonera_core::session::Workspace;
use cajonera_core::{ListingState, PaneId, TabId, ToastLevel, ViewMode};
use rune::{LaunchArgs, Tx};

use crate::i18n::t_args;
use crate::state::{AppState, Startup};
use crate::views::files::filter::FilterAction;
use crate::views::files::{FilesHost, photos, row_key};
use crate::views::shell::keys;

/// How long the view follows the selection after its folder is listed, for the sort that
/// comes after.
const FOLLOW: Duration = Duration::from_secs(1);
/// Folders one request may open. Each one is a tab.
const MAX_FOLDERS: usize = 16;

/// Requests of one window that are not finished.
#[derive(Default)]
pub struct Show {
    /// They came before the window had its tabs.
    waiting: Vec<ShowRequest>,
    selecting: HashMap<PaneId, Selecting>,
}

/// Files to select once the folder of a pane is listed.
struct Selecting {
    paths: Vec<PathBuf>,
    /// Whether some of the paths that are not listed are hidden files. `None` once known.
    hidden: Option<rune::task::Reply<bool>>,
    asked_hidden: bool,
    /// The entry in view, the version of the rows it was scrolled to and when to stop.
    shown: Option<(PathBuf, Option<u64>, Instant)>,
}

impl Show {
    pub fn from_command_line() -> Self {
        let cwd = std::env::current_dir().ok();
        Self {
            waiting: requests_from_args(std::env::args_os().skip(1), cwd.as_deref()),
            ..Self::default()
        }
    }
}

/// The first folder `args` (with the program name) ask to show.
pub(crate) fn first_folder(args: &[OsString]) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok();
    let requests = requests_from_args(args.iter().skip(1).cloned(), cwd.as_deref());
    targets(&requests)
        .into_iter()
        .next()
        .map(|target| target.folder)
}

/// Decides whether this process opens a window. A launch that asks for files goes to the
/// process that listens, if there is one; any launch that stays may become that process.
pub fn keep_launch(show: &Show) -> bool {
    // Headless runs of `rune/tooling` open no window.
    let headless = ["--snap", "--tree", "--script", "--list-scenes"];
    if std::env::args_os().any(|arg| headless.iter().any(|flag| arg == *flag)) {
        return true;
    }
    let Some((lock, id)) = instance() else {
        return true;
    };
    if show.waiting.is_empty() {
        listen_when_free(lock, id);
        return true;
    }
    match lock.try_lock() {
        Ok(()) => {
            // Released by the system when the process ends.
            std::mem::forget(lock);
            claim(&id)
        }
        // Still true when the other process does not answer.
        Err(TryLockError::WouldBlock) => claim(&id),
        Err(TryLockError::Error(_)) => true,
    }
}

/// The lock of the process that listens and the name it listens at. Both depend on the data
/// folder: portable and development copies do not mix with the installed one.
fn instance() -> Option<(File, String)> {
    let paths = cajonera_core::config::Paths::discover().ok()?;
    let dir = paths.state_dir();
    let mut hasher = DefaultHasher::new();
    dir.hash(&mut hasher);
    let id = format!("cajonera-{:016x}", hasher.finish());
    std::fs::create_dir_all(dir).ok()?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
        .ok()?;
    Some((lock, id))
}

/// False when the launch went to the process that listens.
fn claim(id: &str) -> bool {
    // Launch Services keeps a macOS bundle to one process, but not the ones started by path.
    let options = rune::SingleInstanceOptions::new().macos_bundled(true);
    rune::single_instance_with(id, options)
}

/// Listens from now on, or from the moment the process that does ends.
fn listen_when_free(lock: File, id: String) {
    let _ = std::thread::Builder::new()
        .name("cajonera-instance".into())
        .spawn(move || {
            if lock.lock().is_ok() {
                std::mem::forget(lock);
                claim(&id);
            }
        });
}

/// A later launch of Cajonera, handed to this process.
pub fn on_launch(s: &mut AppState, launch: LaunchArgs, tx: &mut Tx) {
    let mut requests = requests_from_args(launch.args.iter().cloned(), launch.cwd.as_deref());
    if requests.is_empty() {
        let args = std::iter::once(OsString::new()).chain(launch.args);
        if let Some(folder) = crate::startup::requested_folder_from_args(args) {
            requests.push(ShowRequest {
                kind: ShowKind::Folders,
                paths: vec![folder],
            });
        }
    }
    let window = if s.startup == Startup::Ready {
        route(s, &requests, tx)
    } else {
        s.show.waiting.extend(requests);
        s.windows.id
    };
    // On Linux it takes the activation token that came with the launch.
    s.windows.raise(window);
}

/// A folder to open and what to select in it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Target {
    folder: PathBuf,
    select: Vec<PathBuf>,
}

/// One target per folder, in the order they were asked for.
fn targets(requests: &[ShowRequest]) -> Vec<Target> {
    let mut targets: Vec<Target> = Vec::new();
    for request in requests {
        for path in &request.paths {
            let (folder, select) = match (request.kind, path.parent()) {
                (ShowKind::Properties, _) => continue,
                (ShowKind::Items, Some(parent)) => (parent, Some(path)),
                // The root is in no folder.
                (ShowKind::Items, None) | (ShowKind::Folders, _) => (path.as_path(), None),
            };
            let at = match targets.iter().position(|target| target.folder == folder) {
                Some(at) => at,
                None if targets.len() == MAX_FOLDERS => continue,
                None => {
                    targets.push(Target {
                        folder: folder.to_path_buf(),
                        select: Vec::new(),
                    });
                    targets.len() - 1
                }
            };
            targets[at].select.extend(select.cloned());
        }
    }
    targets
}

/// The tab that shows `folder`, the current one first.
pub(crate) fn tab_showing(workspace: &Workspace, folder: &Path) -> Option<TabId> {
    let shows = |tab: &&cajonera_core::TabState| tab.pane.nav.current == *folder;
    workspace
        .active_tab()
        .filter(|tab| shows(tab))
        .or_else(|| {
            workspace
                .groups()
                .into_iter()
                .flat_map(|group| &group.tabs)
                .find(shows)
        })
        .map(|tab| tab.id)
}

/// Sends each folder to the window that already shows it, or to the one used last. Returns
/// the window to look at.
fn route(s: &mut AppState, requests: &[ShowRequest], tx: &mut Tx) -> u64 {
    let front = s.windows.front();
    let mut window = front;
    for target in targets(requests) {
        let here =
            s.windows.picker.is_none() && tab_showing(&s.workspace, &target.folder).is_some();
        window = if here {
            s.windows.id
        } else {
            s.windows.window_showing(&target.folder).unwrap_or(front)
        };
        in_window(s, window, tx, move |s, tx| open(s, target, tx));
    }
    let properties: Vec<PathBuf> = requests
        .iter()
        .filter(|request| request.kind == ShowKind::Properties)
        .flat_map(|request| request.paths.iter().cloned())
        .collect();
    if !properties.is_empty() {
        in_window(s, window, tx, move |s, _| {
            crate::views::shell::properties::open_properties(s, properties);
        });
    }
    window
}

fn in_window(
    s: &mut AppState,
    window: u64,
    tx: &mut Tx,
    run: impl FnOnce(&mut AppState, &mut Tx) + Send + 'static,
) {
    if window == s.windows.id {
        run(s, tx);
    } else if let Some(host) = s.windows.host(window) {
        host.update(run);
    }
}

fn open(s: &mut AppState, target: Target, tx: &mut Tx) {
    if s.startup != Startup::Ready {
        let (kind, paths) = if target.select.is_empty() {
            (ShowKind::Folders, vec![target.folder])
        } else {
            (ShowKind::Items, target.select)
        };
        s.show.waiting.push(ShowRequest { kind, paths });
        return;
    }
    let shown = tab_showing(&s.workspace, &target.folder);
    if let Some(tab) = shown {
        s.select_tab(tab.0.to_string());
    } else {
        s.exit_virtual_views();
        let view = s.default_view();
        s.workspace.open_tab(&target.folder, view);
        s.mark_session_dirty();
        s.activate_visible_panes();
        s.sync_shell();
    }
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    if !target.select.is_empty() {
        // Nothing the user filtered out may keep the files from showing.
        s.clear_search();
        if s.files
            .get(&pane)
            .is_some_and(|files| !files.filters().is_empty())
        {
            s.change_filter(FilterAction::Clear);
        }
        if let Some(files) = s.files.get_mut(&pane) {
            files.exit_kind();
        }
        if shown.is_some() {
            // The files can be newer than the listing.
            s.start_listing(pane, target.folder);
        }
        s.show.selecting.insert(
            pane,
            Selecting {
                paths: target.select,
                hidden: None,
                asked_hidden: false,
                shown: None,
            },
        );
    }
    keys::focus_file_view(s, tx);
    tx.request_poll();
}

pub fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    if s.startup != Startup::Ready {
        return false;
    }
    let mut changed = false;
    let waiting = std::mem::take(&mut s.show.waiting);
    if !waiting.is_empty() {
        route(s, &waiting, tx);
        changed = true;
    }
    for pane in s.show.selecting.keys().copied().collect::<Vec<_>>() {
        if let Some(mut selecting) = s.show.selecting.remove(&pane) {
            let step = advance(s, pane, &mut selecting, tx);
            changed |= step.changed;
            if !step.done {
                s.show.selecting.insert(pane, selecting);
            }
        }
    }
    changed
}

#[derive(Default)]
struct Step {
    changed: bool,
    done: bool,
}

fn advance(s: &mut AppState, pane: PaneId, selecting: &mut Selecting, tx: &mut Tx) -> Step {
    let done = |changed| Step {
        changed,
        done: true,
    };
    let folder = selecting.paths.first().and_then(|path| path.parent());
    let Some(state) = s
        .pane(pane)
        .filter(|state| state.nav.current.folder() == folder)
    else {
        return done(false);
    };
    match state.dir.state {
        ListingState::Complete => {}
        ListingState::Failed => return done(false),
        _ => return Step::default(),
    }
    let Some(files) = s.files.get_mut(&pane) else {
        return done(false);
    };
    if files.is_refreshing() {
        return Step::default();
    }
    if let Some((path, version, until)) = &mut selecting.shown {
        // The user moved on, or the listing had time to settle.
        if files.files().selection.cursor() != Some(path) || Instant::now() >= *until {
            return done(false);
        }
        let now = files.files().rows_version;
        if *version == now {
            return Step::default();
        }
        *version = now;
        let path = path.clone();
        return Step {
            changed: scroll_to(s, pane, &path, tx),
            done: false,
        };
    }

    if let Some(job) = &mut selecting.hidden {
        let Some(found) = job.take() else {
            return Step::default();
        };
        selecting.hidden = None;
        if found.unwrap_or(false) {
            // Lists the folder again.
            s.set_show_hidden(true);
            return Step {
                changed: true,
                done: false,
            };
        }
    }
    let wanted: HashSet<&Path> = selecting.paths.iter().map(PathBuf::as_path).collect();
    let listed: Vec<PathBuf> = files
        .entries()
        .iter()
        .map(cajonera_core::FileEntry::path)
        .filter(|path| wanted.contains(path.as_path()))
        .collect();
    if listed.len() < wanted.len() && !s.show_hidden && !selecting.asked_hidden {
        selecting.asked_hidden = true;
        let missing: Vec<PathBuf> = selecting
            .paths
            .iter()
            .filter(|path| !listed.contains(path))
            .cloned()
            .collect();
        // It can read the disk.
        selecting.hidden = rune::task::spawn_reply("show-hidden", s.wake.clone(), move || {
            missing.iter().any(|path| {
                cajonera_core::platform::is_hidden(path) && path.symlink_metadata().is_ok()
            })
        })
        .ok();
        if selecting.hidden.is_some() {
            return Step::default();
        }
    }
    let Some(first) = listed.first().cloned() else {
        if let Some(name) = selecting.paths[0].file_name() {
            let name = name.to_string_lossy();
            s.push_toast(
                ToastLevel::Warning,
                t_args("undo.reason.missing", &[("name", name.to_string())]),
            );
        }
        return done(true);
    };
    let selection = &mut files.files_mut().selection;
    selection.select_only(&first);
    selection.set_paths(listed, true);
    let version = files.files().rows_version;
    selecting.shown = Some((first.clone(), version, Instant::now() + FOLLOW));
    s.refresh_pane_content(pane);
    scroll_to(s, pane, &first, tx);
    Step {
        changed: true,
        done: false,
    }
}

/// Brings `path` into view when its pane is the one on screen.
fn scroll_to(s: &mut AppState, pane: PaneId, path: &Path, tx: &mut Tx) -> bool {
    if s.active_pane_id() != Some(pane) {
        return false;
    }
    let key = keys::file_view_key(s);
    let Some(files) = s.files.get_mut(&pane) else {
        return false;
    };
    if files.mode() == ViewMode::Photos {
        if let Some(index) = files
            .entries()
            .iter()
            .position(|entry| entry.path() == path)
        {
            photos::reveal(files, pane.0, index, tx);
        }
    } else {
        tx.scroll_into_view_in(key, row_key(path));
    }
    true
}

/// Whether a saved window has a tab in `folder`.
pub(crate) fn snapshot_shows(node: &cajonera_core::GroupSnapshot, folder: &Path) -> bool {
    match node {
        cajonera_core::GroupSnapshot::Leaf(group) => group
            .tabs
            .iter()
            .any(|tab| !tab.pane.home && Location::Folder(tab.pane.path.clone()) == *folder),
        cajonera_core::GroupSnapshot::Split { first, second, .. } => {
            snapshot_shows(first, folder) || snapshot_shows(second, folder)
        }
    }
}

#[cfg(test)]
#[path = "show_tests.rs"]
mod tests;
