//! Blocking launch work. The UI only installs a completed workspace.
use crate::state::{AppState, Startup, home_dir, restore_mode};
use cajonera_core::{
    CoreHandle,
    config::{ConfigFile, General, Issue, Paths, Renderer, SessionRestore, SessionStore, Severity},
    desktop::show_in_folder::{path_from_file_uri, take_option},
    fsops::{Journal, JournalRecovery},
    nav::Location,
    session::{self, RestoreOutcome, SessionRestoreMode},
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

pub struct Launch {
    pub core: Option<CoreHandle>,
    pub home: PathBuf,
    pub paths: Option<Paths>,
    pub config: Option<ConfigFile>,
    pub recovery: Option<JournalRecovery>,
    pub restored: bool,
    pub outcome: RestoreOutcome,
    /// The first tab is the home page with the disks first.
    pub devices: bool,
    pub windows: Vec<cajonera_core::WindowSnapshot>,
    pub notices: Vec<String>,
    pub places: crate::views::sidebar::SidebarView,
    pub bookmarks: cajonera_core::bookmarks::BookmarkLibrary,
    pub tags: cajonera_core::tags::TagLibrary,
    pub recents: cajonera_core::tags::RecentFolders,
    pub folder_views: cajonera_core::folder_views::LoadedFolderViews,
    pub recent_files: cajonera_core::tags::RecentFiles,
    pub recent_actions: cajonera_core::config::RecentActions,
    pub usage: cajonera_core::usage::UsageLog,
    pub custom_actions: cajonera_core::custom_actions::ActionLibrary,
    pub kdeconnect_available: bool,
    /// Where a `--pick` window starts.
    pub picker: Option<crate::picker::ResolvedInitial>,
}

/// Only the initial explorer reads the process session and recovers the journal.
pub(crate) enum SessionStart {
    Detach,
    Restore(Box<cajonera_core::WindowSnapshot>),
}

struct Prefetched {
    options: cajonera_core::Config,
    home: PathBuf,
    paths: Option<Paths>,
    config: Option<ConfigFile>,
    recovery: Option<JournalRecovery>,
    restored: bool,
    outcome: RestoreOutcome,
    devices: bool,
    windows: Vec<cajonera_core::WindowSnapshot>,
    notices: Vec<String>,
    places: crate::views::sidebar::SidebarView,
    bookmarks: cajonera_core::bookmarks::BookmarkLibrary,
    tags: cajonera_core::tags::TagLibrary,
    recents: cajonera_core::tags::RecentFolders,
    folder_views: cajonera_core::folder_views::LoadedFolderViews,
    recent_files: cajonera_core::tags::RecentFiles,
    recent_actions: cajonera_core::config::RecentActions,
    usage: cajonera_core::usage::UsageLog,
    custom_actions: cajonera_core::custom_actions::ActionLibrary,
    kdeconnect_available: bool,
    picker: Option<crate::picker::ResolvedInitial>,
}

static PREFETCH: OnceLock<Mutex<Option<JoinHandle<Prefetched>>>> = OnceLock::new();
static LAUNCH_RENDERER: OnceLock<rune::CpuFirst> = OnceLock::new();

/// Resolves the startup renderer policy once per process from `--renderer auto|gpu|cpu`
/// (taking precedence over `config.toml`'s `appearance.renderer`). `RUNE_CPU_FIRST`
/// continues to override this inside Rune itself.
pub fn launch_renderer() -> rune::CpuFirst {
    *LAUNCH_RENDERER.get_or_init(|| {
        let renderer = renderer_from_args(std::env::args_os())
            .or_else(renderer_from_config)
            .unwrap_or_default();
        renderer_to_cpu_first(renderer)
    })
}

fn renderer_to_cpu_first(renderer: Renderer) -> rune::CpuFirst {
    match renderer {
        Renderer::Auto => rune::CpuFirst::Auto,
        Renderer::Gpu => rune::CpuFirst::Gpu,
        Renderer::Cpu => rune::CpuFirst::Only,
    }
}

fn renderer_from_args(args: impl IntoIterator<Item = OsString>) -> Option<Renderer> {
    let mut found = None;
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        let Some(raw) = arg.to_str() else { continue };
        if raw == "--" {
            break;
        }
        if raw == "--renderer" {
            if let Some(val) = iter.next().and_then(|v| v.into_string().ok())
                && let Some(parsed) = Renderer::parse_str(&val)
            {
                found = Some(parsed);
            }
        } else if let Some(rest) = raw.strip_prefix("--renderer=")
            && let Some(parsed) = Renderer::parse_str(rest)
        {
            found = Some(parsed);
        }
    }
    found
}

fn renderer_from_config() -> Option<Renderer> {
    let paths = Paths::discover().ok()?;
    let file = ConfigFile::load(paths.config_file());
    Some(file.config().appearance.renderer)
}

/// The folder a command line asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Requested {
    pub folder: PathBuf,
    /// Go to a tab of the restored session that already shows it.
    pub reuse_tab: bool,
}

impl Requested {
    fn from_args(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let args: Vec<OsString> = args.into_iter().collect();
        if let Some(folder) = crate::show::first_folder(&args) {
            return Some(Self {
                folder,
                reuse_tab: true,
            });
        }
        requested_folder_from_args(args).map(|folder| Self {
            folder,
            reuse_tab: false,
        })
    }
}

/// Starts loading config, session, stores and sidebar on a background thread
/// before Rune initializes the window, so `on_ready` receives a ready launch.
pub fn prefetch(args: impl IntoIterator<Item = OsString>) {
    let requested = Requested::from_args(args);
    let slot = PREFETCH.get_or_init(|| Mutex::new(None));
    if let Ok(handle) = std::thread::Builder::new()
        .name("cajonera-prefetch".into())
        .spawn(move || load_prefetched(None, None, requested, None, None))
    {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }
}

fn take_prefetched() -> Option<Prefetched> {
    let handle = PREFETCH
        .get()?
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()?;
    handle.join().ok()
}

fn load(
    home: Option<PathBuf>,
    paths: Option<Paths>,
    wake: Option<rune::Waker>,
    requested: Option<Requested>,
    initial: Option<SessionStart>,
    picker: Option<crate::picker::PickerRequest>,
) -> Result<Launch, String> {
    let pre = if home.is_none() && paths.is_none() && initial.is_none() && picker.is_none() {
        take_prefetched().unwrap_or_else(|| load_prefetched(None, None, requested, None, None))
    } else {
        load_prefetched(home, paths, requested, initial, picker)
    };
    let core = wake
        .map(|w| CoreHandle::start(pre.options, std::sync::Arc::new(crate::app::RuneWake(w))))
        .transpose()
        .map_err(|e| e.to_string())?;
    Ok(Launch {
        core,
        home: pre.home,
        paths: pre.paths,
        config: pre.config,
        recovery: pre.recovery,
        restored: pre.restored,
        outcome: pre.outcome,
        devices: pre.devices,
        windows: pre.windows,
        notices: pre.notices,
        places: pre.places,
        bookmarks: pre.bookmarks,
        tags: pre.tags,
        recents: pre.recents,
        folder_views: pre.folder_views,
        recent_files: pre.recent_files,
        recent_actions: pre.recent_actions,
        usage: pre.usage,
        custom_actions: pre.custom_actions,
        kdeconnect_available: pre.kdeconnect_available,
        picker: pre.picker,
    })
}

fn load_prefetched(
    home: Option<PathBuf>,
    paths: Option<Paths>,
    requested: Option<Requested>,
    initial: Option<SessionStart>,
    picker: Option<crate::picker::PickerRequest>,
) -> Prefetched {
    let home = home
        .or_else(home_dir)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let paths = paths.or_else(|| Paths::discover().ok());
    let mut notices = Vec::new();
    let mut options = cajonera_core::Config {
        thumbnail_renderer: crate::preview_worker::thumbnail,
        ..Default::default()
    };
    let mut mode = SessionRestoreMode::Home;
    let mut config = None;
    let mut recovery = None;
    let mut snapshot = None;
    let mut bookmarks = cajonera_core::bookmarks::BookmarkLibrary::default();
    let mut tags = cajonera_core::tags::TagLibrary::with_defaults();
    let mut recents = cajonera_core::tags::RecentFolders::default();
    let mut folder_views = cajonera_core::folder_views::LoadedFolderViews::default();
    let mut recent_files = cajonera_core::tags::RecentFiles::default();
    let mut recent_actions = cajonera_core::config::RecentActions::default();
    let mut usage = cajonera_core::usage::UsageLog::default();
    let mut picker_dirs = cajonera_core::picker::PickerDirs::default();
    let mut picker_start = None;
    let mut custom_actions = cajonera_core::custom_actions::ActionLibrary::default();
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
        options.cache_dir = Some(paths.cache_dir().to_path_buf());
        options.global_index_cache = Some(paths.cache_dir().join("global-index.v2"));
        options.state_dir = Some(paths.state_dir().to_path_buf());
        options.secret_key_path = cajonera_core::secret::default_key_path();
        let mut file = ConfigFile::load(paths.config_file());
        if picker.is_some() {
            file.set_read_only();
        }
        notices.extend(config_notices(file.issues()));
        mode = restore_mode(file.config());
        config = Some(file);
        bookmarks = if paths.bookmarks_file().exists() {
            cajonera_core::bookmarks::BookmarkStore::new(paths.bookmarks_file()).load_or_default()
        } else {
            cajonera_core::bookmarks::BookmarkLibrary::starter()
        };
        tags = cajonera_core::tags::TagStore::new(paths.tags_file()).load();
        recents = cajonera_core::tags::RecentsStore::new(paths.recents_file()).load();
        folder_views =
            cajonera_core::folder_views::FolderViewStore::new(paths.folder_views_file()).load();
        recent_files = cajonera_core::tags::RecentsStore::new(paths.recent_files_file()).load();
        recent_actions = cajonera_core::config::RecentActions::load(&paths.recent_actions_file());
        custom_actions = cajonera_core::custom_actions::ActionStore::with_system_service_menus(
            paths.actions_dir(),
        )
        .load();
        if picker.is_some() {
            picker_dirs =
                cajonera_core::picker::PickerDirsStore::new(paths.picker_dirs_file()).load();
        } else {
            usage = cajonera_core::usage::UsageLog::load(&paths.usage_file());
        }
        if picker.is_none() && initial.is_none() {
            match Journal::recover(paths.state_dir()) {
                Ok(journal) => recovery = Some(journal),
                Err(error) => {
                    notices.push(format!("Could not read the operation journal: {error}"))
                }
            }
            let loaded = SessionStore::new(paths.session_file()).load();
            if let Some(notice) = loaded.notice {
                notices.push(notice.to_string());
            }
            snapshot = loaded.snapshot;
        }
    } else {
        notices.push("Configuration directory unavailable; using defaults".into());
    }
    // A window the user opens or detaches brings its own tab, and so does a path in the
    // command line.
    let start_page = initial.is_none()
        && picker.is_none()
        && !requested
            .as_ref()
            .is_some_and(|requested| requested.folder.is_absolute());
    match initial {
        Some(SessionStart::Restore(window)) => {
            mode = SessionRestoreMode::Last;
            snapshot = Some((*window).into());
        }
        Some(SessionStart::Detach) => mode = SessionRestoreMode::Home,
        None => {}
    }
    let restored =
        picker.is_none() && snapshot.is_some() && matches!(mode, SessionRestoreMode::Last);
    let windows = snapshot
        .as_mut()
        .filter(|_| restored)
        .map(|session| std::mem::take(&mut session.windows))
        .unwrap_or_default();
    let mut outcome = if let Some(ref request) = picker {
        let cwd = std::env::current_dir().unwrap_or_else(|_| home.clone());
        let resolved = crate::picker::resolve_initial(request, &picker_dirs, &home, &cwd);
        let mut outcome = session::restore_from_toml(None, SessionRestoreMode::Home, &home);
        outcome.workspace = session::Workspace::new();
        outcome
            .workspace
            .open_tab(&resolved.dir, cajonera_core::ViewMode::Details);
        picker_start = Some(resolved);
        outcome
    } else {
        match snapshot {
            Some(snapshot) => session::restore(&snapshot, mode, &home),
            None => session::restore_from_toml(None, mode, &home),
        }
    };
    let general = config.as_ref().map(|file| &file.config().general);
    let devices =
        start_page && general.is_some_and(|general| open_start_page(&mut outcome, general, &home));
    if picker.is_none() {
        // A command-line path is an explicit request to open the location.
        if let Some(Requested { folder, .. }) = requested
            .as_ref()
            .filter(|requested| requested.folder.is_absolute())
        {
            outcome.report.retain(|issue| {
                !matches!(issue,
                session::RestoreIssue::DeferredNetwork { original, .. } if original == folder)
            });
        }
        open_requested_folder(&mut outcome.workspace, restored, requested);
    }
    let places = crate::views::shell::discover_sidebar();
    let kdeconnect_available = cajonera_core::kdeconnect::available();
    Prefetched {
        options,
        home,
        paths,
        config,
        recovery,
        restored,
        outcome,
        devices,
        windows,
        notices,
        places,
        bookmarks,
        tags,
        recents,
        folder_views,
        recent_files,
        recent_actions,
        usage,
        custom_actions,
        kdeconnect_available,
        picker: picker_start,
    }
}

/// The configuration problems worth a toast. The rest only go to the log.
fn config_notices(issues: &[Issue]) -> Vec<String> {
    let (logged, shown): (Vec<_>, Vec<_>) = issues
        .iter()
        .partition(|issue| issue.severity == Severity::Info);
    for issue in logged {
        tracing::warn!("{issue}");
    }
    shown.into_iter().take(4).map(ToString::to_string).collect()
}

pub fn start(s: &mut AppState) {
    s.startup = Startup::Running;
    let home = s.home.clone();
    let paths = s.paths.clone();
    let wake = s.wake.clone();
    let initial = s.windows.start.take();
    let picker = s.picker.as_ref().map(|p| p.request.clone());
    match rune::task::spawn_reply("cajonera-start", wake.clone(), move || {
        load(
            home,
            paths,
            wake,
            if initial.is_none() && picker.is_none() {
                Requested::from_args(std::env::args_os())
            } else {
                None
            },
            initial,
            picker,
        )
    }) {
        Ok(job) => s.launch = Some(job),
        Err(error) => failed(s, error.to_string()),
    }
}

fn failed(s: &mut AppState, error: String) {
    s.startup = Startup::Pending;
    if !s.windows.primary()
        && let Some(window) = &s.window
    {
        window.close();
    }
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
        Ok(data) => crate::windows::loaded(s, data),
        Err(error) => failed(s, error),
    }
    true
}

#[cfg(test)]
pub fn load_fixture(s: &AppState) -> Launch {
    load(s.home.clone(), s.paths.clone(), None, None, None, None).unwrap()
}

// %f / %1 supplies one absolute local path (or a file:// URI). Skip macOS
// LaunchServices -psn_* arguments and known value-taking flags like `--renderer`.
pub(crate) fn requested_folder_from_args(
    args: impl IntoIterator<Item = OsString>,
) -> Option<PathBuf> {
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        if let Some(raw) = arg.to_str() {
            if raw.starts_with("-psn_") || raw.starts_with("--renderer=") {
                continue;
            }
            if raw == "--renderer" {
                let _ = iter.next();
                continue;
            }
        }
        if take_option(&arg, &mut iter).is_some() {
            continue;
        }
        return parse_requested_folder(arg);
    }
    None
}

fn parse_requested_folder(arg: OsString) -> Option<PathBuf> {
    let path = if let Some(raw) = arg.to_str() {
        if raw.starts_with('-') {
            return None;
        }
        if let Some(uri_path) = path_from_file_uri(raw) {
            uri_path
        } else {
            normalize_shell_path(raw)
        }
    } else {
        PathBuf::from(arg)
    };
    let path = if path.is_file() {
        path.parent()?.to_path_buf()
    } else {
        path
    };
    path.is_absolute().then_some(path)
}

fn normalize_shell_path(raw: &str) -> PathBuf {
    #[cfg(windows)]
    {
        // Windows expands `"%1"` on drive roots like `C:\` into `"C:\"`, which
        // CommandLineToArgvW parses as `C:"` because `\"` escapes the quote.
        // Quotes are illegal in Windows paths, so a trailing `"` is always a
        // trailing backslash.
        if let Some(stripped) = raw.strip_suffix('"') {
            let mut fixed = String::with_capacity(stripped.len() + 1);
            fixed.push_str(stripped);
            fixed.push('\\');
            return PathBuf::from(fixed);
        }
        let bytes = raw.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(format!("{raw}\\"));
        }
    }
    PathBuf::from(raw)
}

/// Open what `general.session_restore` says when it is not the previous session or the
/// home folder, which are already there. Returns whether it is the devices.
fn open_start_page(
    outcome: &mut RestoreOutcome,
    general: &General,
    home: &std::path::Path,
) -> bool {
    let location = match general.session_restore {
        SessionRestore::Last | SessionRestore::Home => return false,
        SessionRestore::HomePage | SessionRestore::Devices => Location::Home,
        SessionRestore::Folder => match &general.startup_folder {
            Some(folder) => Location::Folder(folder.clone()),
            None => return false,
        },
    };
    outcome.start_at(location, home);
    general.session_restore == SessionRestore::Devices
}

fn open_requested_folder(
    workspace: &mut session::Workspace,
    restored: bool,
    requested: Option<Requested>,
) {
    let Some(Requested { folder, reuse_tab }) =
        requested.filter(|requested| requested.folder.is_absolute())
    else {
        return;
    };
    let path = folder;
    if workspace
        .active_pane()
        .is_some_and(|pane| pane.nav.current == path)
    {
        return;
    }
    if restored
        && reuse_tab
        && let Some(tab) = crate::show::tab_showing(workspace, &path)
    {
        workspace.activate_tab_id(tab);
        return;
    }
    if !restored {
        *workspace = session::Workspace::new();
    }
    workspace.open_tab(path, cajonera_core::ViewMode::Details);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn asked(folder: &Path, reuse_tab: bool) -> Requested {
        Requested {
            folder: folder.to_path_buf(),
            reuse_tab,
        }
    }

    #[test]
    fn a_selected_file_asks_for_its_folder_and_goes_to_the_tab_that_shows_it() {
        let dir = std::env::temp_dir();
        let args = |args: &[&str]| -> Vec<OsString> {
            std::iter::once("cajonera")
                .chain(args.iter().copied())
                .map(OsString::from)
                .collect()
        };
        let file = dir.join("a file.txt");
        let folder = cajonera_core::nav::normalize_path(&dir);
        assert_eq!(
            Requested::from_args(args(&["--select", file.to_str().unwrap()])),
            Some(asked(&folder, true))
        );
        assert_eq!(
            requested_folder_from_args(args(&["--select", file.to_str().unwrap()])),
            None,
            "it is not the folder to open"
        );
        assert_eq!(Requested::from_args(args(&["--select"])), None);

        let other = folder.join("other");
        let mut workspace = session::Workspace::new();
        workspace.open_tab(&folder, cajonera_core::ViewMode::Details);
        workspace.open_tab(&other, cajonera_core::ViewMode::Details);
        let shown = |workspace: &session::Workspace| {
            (
                workspace.active_pane().unwrap().nav.current.clone(),
                workspace.tabs().len(),
            )
        };
        open_requested_folder(&mut workspace, true, Some(asked(&folder, true)));
        assert_eq!(shown(&workspace), (Location::Folder(folder.clone()), 2));
        open_requested_folder(&mut workspace, true, Some(asked(&other, false)));
        assert_eq!(
            shown(&workspace),
            (Location::Folder(other), 3),
            "a plain folder opens its own tab"
        );
    }

    #[test]
    fn keys_from_another_version_never_become_toasts() {
        let mut issues: Vec<_> = (0..6)
            .map(|n| Issue::info(format!("future.key{n}"), "unknown key"))
            .collect();
        issues.push(Issue::warning("appearance.icon_size", "out of range"));
        assert_eq!(
            config_notices(&issues),
            ["[appearance.icon_size] out of range"],
            "a real problem is not crowded out"
        );
    }

    #[test]
    fn a_launch_opens_what_the_setting_says() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let [home, work, last] = ["home", "work", "last"].map(|name| root.join(name));
        for folder in [&home, &work, &last] {
            std::fs::create_dir(folder).unwrap();
        }
        let paths = Paths::with_roots(root.join("cfg"), root.join("state"), root.join("cache"));
        let mut workspace = session::Workspace::new();
        workspace.open_tab(&last, cajonera_core::ViewMode::Details);
        let snapshot =
            session::snapshot_from_workspace(&workspace, Default::default(), Default::default());
        SessionStore::new(paths.session_file())
            .save(&snapshot)
            .unwrap();

        let launch = |choice, folder: Option<&PathBuf>, requested: Option<&PathBuf>, start| {
            let mut file = ConfigFile::load(paths.config_file());
            file.config_mut().general.session_restore = choice;
            file.config_mut().general.startup_folder = folder.cloned();
            file.save().unwrap();
            let launch = load(
                Some(home.clone()),
                Some(paths.clone()),
                None,
                requested.map(|folder| asked(folder, false)),
                start,
                None,
            )
            .unwrap();
            let shown = launch.outcome.workspace.active_pane().unwrap();
            (shown.nav.current.clone(), launch.restored, launch.devices)
        };
        let at = |path: &PathBuf| Location::Folder(path.clone());
        use SessionRestore::*;
        assert_eq!(launch(Last, None, None, None), (at(&last), true, false));
        assert_eq!(launch(Home, None, None, None), (at(&home), false, false));
        assert_eq!(
            launch(HomePage, None, None, None),
            (Location::Home, false, false)
        );
        assert_eq!(
            launch(Devices, None, None, None),
            (Location::Home, false, true)
        );
        assert_eq!(
            launch(Folder, Some(&work), None, None),
            (at(&work), false, false)
        );
        assert_eq!(
            launch(Folder, None, None, None),
            (at(&home), false, false),
            "no folder chosen yet"
        );
        assert_eq!(
            launch(Devices, None, Some(&work), None),
            (at(&work), false, false),
            "a path in the command line wins"
        );
        let mut window = snapshot.clone();
        let window = Box::new(cajonera_core::WindowSnapshot {
            window: window.window,
            sidebar: window.sidebar,
            layout: window.layout.take().unwrap(),
            active_group: 0,
        });
        assert_eq!(
            launch(Devices, None, None, Some(SessionStart::Restore(window))),
            (at(&last), true, false),
            "another window keeps its own tabs"
        );
    }

    #[test]
    fn flags_and_relative_paths_are_ignored() {
        assert_eq!(parse_requested_folder(OsString::from("--scene")), None);
        assert_eq!(parse_requested_folder(OsString::from("relative/dir")), None);
    }

    #[cfg(unix)]
    #[test]
    fn file_uri_decodes_on_unix() {
        assert_eq!(
            parse_requested_folder(OsString::from("file:///tmp/M%C3%BAsica%20%23100%25")),
            Some(PathBuf::from("/tmp/Música #100%"))
        );
        assert_eq!(
            parse_requested_folder(OsString::from("file://localhost/tmp/docs")),
            Some(PathBuf::from("/tmp/docs"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_drive_quote_and_file_uri_are_normalized() {
        assert_eq!(
            parse_requested_folder(OsString::from(r#"C:""#)),
            Some(PathBuf::from(r"C:\"))
        );
        assert_eq!(
            parse_requested_folder(OsString::from("D:")),
            Some(PathBuf::from(r"D:\"))
        );
        assert_eq!(
            parse_requested_folder(OsString::from(r#"C:\Users\Demo""#)),
            Some(PathBuf::from(r"C:\Users\Demo\"))
        );
        assert_eq!(
            parse_requested_folder(OsString::from("file:///C:/Users/Mi%20Carpeta")),
            Some(PathBuf::from(r"C:\Users\Mi Carpeta"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn desktop_folder_replaces_only_the_default_tab() {
        for restored in [false, true] {
            let mut workspace = session::Workspace::new();
            workspace.open_tab("/home", cajonera_core::ViewMode::Details);
            for arg in [None, Some(asked(Path::new("--scene"), false))] {
                open_requested_folder(&mut workspace, restored, arg);
                assert_eq!(
                    workspace.active_pane().unwrap().nav.current,
                    PathBuf::from("/home")
                );
            }
            let target = PathBuf::from("/tmp/Música #100%");
            for _ in 0..2 {
                open_requested_folder(&mut workspace, restored, Some(asked(&target, false)));
                assert_eq!(workspace.active_pane().unwrap().nav.current, target);
                assert_eq!(workspace.tabs().len(), if restored { 2 } else { 1 });
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn requested_folder_decodes_file_uri_and_skips_macos_psn() {
        assert_eq!(
            requested_folder_from_args([
                OsString::from("cajonera"),
                OsString::from("-psn_0_123456"),
                OsString::from("file:///Users/demo/M%C3%BAsica%202026"),
            ]),
            Some(PathBuf::from("/Users/demo/Música 2026"))
        );
        assert_eq!(
            requested_folder_from_args([
                OsString::from("cajonera"),
                OsString::from("file://localhost/tmp/Folder%20A"),
            ]),
            Some(PathBuf::from("/tmp/Folder A"))
        );
        assert_eq!(
            requested_folder_from_args([
                OsString::from("cajonera"),
                OsString::from("--scene"),
                OsString::from("/tmp/ignored"),
            ]),
            None
        );
    }

    #[test]
    fn renderer_flag_parses_and_does_not_shadow_folder_arg() {
        assert_eq!(
            renderer_from_args([
                OsString::from("cajonera"),
                OsString::from("--renderer"),
                OsString::from("cpu"),
            ]),
            Some(Renderer::Cpu)
        );
        assert_eq!(
            renderer_from_args([
                OsString::from("cajonera"),
                OsString::from("--renderer=gpu"),
                OsString::from("--renderer=auto"),
            ]),
            Some(Renderer::Auto)
        );
        assert_eq!(
            renderer_from_args([
                OsString::from("cajonera"),
                OsString::from("--"),
                OsString::from("--renderer=cpu"),
            ]),
            None
        );
        assert_eq!(renderer_to_cpu_first(Renderer::Cpu), rune::CpuFirst::Only);
        let dir = std::env::temp_dir();
        assert_eq!(
            requested_folder_from_args([
                OsString::from("cajonera"),
                OsString::from("--renderer"),
                OsString::from("cpu"),
                dir.clone().into_os_string(),
            ]),
            Some(dir.clone())
        );
        assert_eq!(
            requested_folder_from_args([
                OsString::from("cajonera"),
                OsString::from("--renderer=cpu"),
                dir.clone().into_os_string(),
            ]),
            Some(dir)
        );
    }
}
