//! Blocking launch work. The UI only installs a completed workspace.
use crate::state::{AppState, Startup, home_dir, restore_mode};
use cajonera_core::{
    CoreHandle,
    config::{ConfigFile, Paths, SessionStore},
    fsops::{Journal, JournalRecovery},
    session::{self, RestoreOutcome, SessionRestoreMode},
};
use std::path::PathBuf;

pub struct Launch {
    pub core: Option<CoreHandle>,
    pub home: PathBuf,
    pub paths: Option<Paths>,
    pub config: Option<ConfigFile>,
    pub recovery: Option<JournalRecovery>,
    pub restored: bool,
    pub outcome: RestoreOutcome,
    pub notices: Vec<String>,
    pub places: crate::views::sidebar::SidebarView,
    pub bookmarks: cajonera_core::bookmarks::BookmarkLibrary,
    pub tags: cajonera_core::tags::TagLibrary,
    pub recents: cajonera_core::tags::RecentFolders,
    pub kdeconnect_available: bool,
}

fn load(
    home: Option<PathBuf>,
    paths: Option<Paths>,
    wake: Option<rune::Waker>,
    requested: Option<PathBuf>,
) -> Result<Launch, String> {
    let home = home
        .or_else(home_dir)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let paths = paths.or_else(|| Paths::discover().ok());
    let mut notices = Vec::new();
    let mut options = cajonera_core::Config::default();
    #[cfg(any(target_os = "linux", windows))]
    {
        options.thumbnail_renderer = crate::preview_worker::thumbnail;
    }
    let mut mode = SessionRestoreMode::Home;
    let mut config = None;
    let mut recovery = None;
    let mut snapshot = None;
    let mut bookmarks = cajonera_core::bookmarks::BookmarkLibrary::default();
    let mut tags = cajonera_core::tags::TagLibrary::with_defaults();
    let mut recents = cajonera_core::tags::RecentFolders::default();
    if let Some(paths) = &paths {
        if std::env::current_exe()
            .ok()
            .and_then(|exe| Paths::portable_for_exe(&exe))
            .as_ref()
            == Some(paths)
        {
            for dir in [paths.config_dir(), paths.state_dir(), paths.cache_dir()] {
                let result = std::fs::create_dir_all(dir).and_then(|()| {
                    let probe =
                        dir.join(format!(".cajonera-write-check-{:016x}", fastrand::u64(..)));
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&probe)
                        .and_then(|file| {
                            drop(file);
                            std::fs::remove_file(probe)
                        })
                });
                if let Err(error) = result {
                    notices.push(format!(
                        "Portable data directory {} is not writable: {error}",
                        dir.display()
                    ));
                    break;
                }
            }
        }
        options.thumb_cache = Some(paths.cache_dir().join("thumbnails"));
        options.state_dir = Some(paths.state_dir().to_path_buf());
        let file = ConfigFile::load(paths.config_file());
        notices.extend(file.issues().iter().take(4).map(ToString::to_string));
        mode = restore_mode(file.config());
        config = Some(file);
        bookmarks = if paths.bookmarks_file().exists() {
            cajonera_core::bookmarks::BookmarkStore::new(paths.bookmarks_file()).load_or_default()
        } else {
            cajonera_core::bookmarks::BookmarkLibrary::starter()
        };
        tags = cajonera_core::tags::TagStore::new(paths.tags_file()).load();
        recents = cajonera_core::tags::RecentsStore::new(paths.recents_file()).load();
        match Journal::recover(paths.state_dir()) {
            Ok(journal) => recovery = Some(journal),
            Err(error) => notices.push(format!("Could not read the operation journal: {error}")),
        }
        let loaded = SessionStore::new(paths.session_file()).load();
        if let Some(notice) = loaded.notice {
            notices.push(notice.to_string());
        }
        snapshot = loaded.snapshot;
    } else {
        notices.push("Configuration directory unavailable; using defaults".into());
    }
    let restored = snapshot.is_some() && matches!(mode, SessionRestoreMode::Last);
    let mut outcome = match snapshot {
        Some(snapshot) => session::restore(&snapshot, mode, &home),
        None => session::restore_from_toml(None, mode, &home),
    };
    // A command-line path is an explicit request to open the location.
    if let Some(path) = requested.as_ref().filter(|path| path.is_absolute()) {
        outcome.report.retain(|issue| {
            !matches!(issue,
            session::RestoreIssue::DeferredNetwork { original, .. } if original == path)
        });
    }
    open_requested_folder(&mut outcome.workspace, restored, requested);
    let places = crate::views::shell::discover_sidebar();
    let kdeconnect_available = cajonera_core::kdeconnect::available();
    let core = wake
        .map(|w| CoreHandle::start(options, std::sync::Arc::new(crate::app::RuneWake(w))))
        .transpose()
        .map_err(|e| e.to_string())?;
    Ok(Launch {
        core,
        home,
        paths,
        config,
        recovery,
        restored,
        outcome,
        notices,
        places,
        bookmarks,
        tags,
        recents,
        kdeconnect_available,
    })
}

pub fn start(s: &mut AppState) {
    s.startup = Startup::Running;
    let home = s.home.clone();
    let paths = s.paths.clone();
    let wake = s.wake.clone();
    match rune::task::spawn_reply("cajonera-start", wake.clone(), move || {
        load(
            home,
            paths,
            wake,
            std::env::args_os().nth(1).map(PathBuf::from),
        )
    }) {
        Ok(job) => s.launch = Some(job),
        Err(error) => failed(s, error.to_string()),
    }
}

fn failed(s: &mut AppState, error: String) {
    s.startup = Startup::Pending;
    s.set_status(error.clone());
    if let Some(pane) = s.shell.panes.first_mut() {
        pane.content.state = crate::views::shell::PaneLoadState::Failed;
        pane.content.error = Some(error);
    }
}

pub fn poll(s: &mut AppState) -> bool {
    let Some(reply) = s.launch.as_mut().and_then(|job| job.take()) else {
        return false;
    };
    s.launch = None;
    match reply.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(data) => crate::poll::install(s, data),
        Err(error) => failed(s, error),
    }
    true
}

#[cfg(test)]
pub fn load_fixture(s: &AppState) -> Launch {
    load(s.home.clone(), s.paths.clone(), None, None).unwrap()
}

// %f supplies one absolute local path. Leave Rune flags and the real home alone.
fn open_requested_folder(
    workspace: &mut session::Workspace,
    restored: bool,
    requested: Option<PathBuf>,
) {
    let Some(path) = requested.filter(|path| path.is_absolute()) else {
        return;
    };
    if workspace
        .active_pane()
        .is_some_and(|pane| pane.dir.path == path)
    {
        return;
    }
    if !restored {
        *workspace = session::Workspace::new();
    }
    workspace.open_tab(path, cajonera_core::ViewMode::Details);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn desktop_folder_replaces_only_the_default_tab() {
        for restored in [false, true] {
            let mut workspace = session::Workspace::new();
            workspace.open_tab("/home", cajonera_core::ViewMode::Details);
            for arg in [None, Some(PathBuf::from("--scene"))] {
                open_requested_folder(&mut workspace, restored, arg);
                assert_eq!(
                    workspace.active_pane().unwrap().dir.path,
                    PathBuf::from("/home")
                );
            }
            let target = PathBuf::from("/tmp/Música #100%");
            for _ in 0..2 {
                open_requested_folder(&mut workspace, restored, Some(target.clone()));
                assert_eq!(workspace.active_pane().unwrap().dir.path, target);
                assert_eq!(workspace.tabs().len(), if restored { 2 } else { 1 });
            }
        }
    }
}
