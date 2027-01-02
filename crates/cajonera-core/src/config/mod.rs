//! Configuration and persistence (architecture §11, features §9–§10).
//!
//! - [`Config`] + [`ConfigFile`]: `config.toml` schema, defaults, validation, atomic save
//!   that preserves hand-written unknown keys and skips unchanged writes.
//! - [`SessionStore`]: `session.toml` (schema-versioned, atomic, debounced via
//!   [`DebouncedSave`]); a file that cannot be interpreted is copied to a `.bak`
//!   sibling before a save replaces it.
//! - [`Favorites`]: the pinned sidebar folders (`[favorites]`; absolute paths,
//!   insertion order, deduplicated — see the `favorites` module).
//! - [`ToolbarConfig`]: the order and names of the command bar (`[toolbar]`).
//! - [`Paths`]: the XDG layout, plus the journal and cache directory helpers.
//!
//! Everything is UI-free and injectable: the store APIs take an explicit path, so tests
//! use tempfile roots and never touch the real home directory.

mod atomic;
pub mod context_menu;
pub mod favorites;
pub mod home;
pub mod icon_overrides;
mod issue;
pub mod keymap;
pub mod layouts;
mod recent_actions;
mod saver;
mod schema;
mod session;
pub mod sidebar;
mod store;
pub mod toolbar;

pub use atomic::{PersistError, atomic_write};
pub use context_menu::ContextMenu;
pub use favorites::Favorites;
pub use home::{HomeConfig, Pin};
pub use icon_overrides::IconOverrides;
pub use issue::{ErrorReport, Issue, Severity};
pub use keymap::{
    KeyChord, KeyCode, KeyMods, ResolvedKeymap, SHORTCUTS, ShortcutAction, ShortcutDef,
    ShortcutGroup,
};
pub use layouts::{SavedLayout, SavedLayoutNode};
pub use recent_actions::RecentActions;
pub use saver::StateSaver;
pub use schema::{
    Appearance, BackgroundDoubleClick, ClickArea, ClickMode, Config, DEFAULT_ICON_SIZE,
    DefaultLayoutAction, DefaultView, FileDensity, FolderSizes, General, HomeBlock, ICON_SIZE_MAX,
    ICON_SIZE_MIN, Keymap, Language, Navigation, NewTab, OPACITY_MAX, OPACITY_MIN, Operations,
    Renderer, Search, SecretConfig, SessionRestore, SortDirection, SortKey, TERMINAL_AUTO, Theme,
    Views,
};
pub use session::{DebouncedSave, SESSION_DEBOUNCE, SessionLoad, SessionNotice, SessionStore};
pub use sidebar::{SidebarConfig, SidebarSectionConfig};
pub use store::ConfigFile;
pub use toolbar::ToolbarConfig;

use std::path::{Path, PathBuf};

/// Directory name under each XDG/known-folder root.
pub const APP_DIR: &str = "cajonera";

/// Directory name used instead of [`APP_DIR`] by development builds, so a branch under
/// test never rewrites the settings or the session of the installed application.
pub const DEV_APP_DIR: &str = "cajonera-dev";

/// Why the per-user directories could not be resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "could not resolve the user's home directory; pass explicit directories with Paths::with_roots"
)]
pub struct PathsError;

/// The per-user directories Cajonera reads and writes.
///
/// On Linux these follow XDG: `$XDG_CONFIG_HOME/cajonera`,
/// `$XDG_STATE_HOME/cajonera` and `$XDG_CACHE_HOME/cajonera` (defaults
/// `~/.config`, `~/.local/state`, `~/.cache`). On Windows `directories` maps them to
/// `%APPDATA%\cajonera` for config and `%LOCALAPPDATA%\cajonera` for state/cache.
/// Development builds use `cajonera-dev` under the same roots ([`DEV_APP_DIR`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    config_dir: PathBuf,
    state_dir: PathBuf,
    cache_dir: PathBuf,
    data_dir: PathBuf,
}

impl Paths {
    /// Resolve the real per-user directories of this machine.
    ///
    /// Fails instead of guessing: a relative fallback would silently write into the
    /// working directory. Callers that cannot provide a home use [`Paths::with_roots`].
    pub fn discover() -> Result<Self, PathsError> {
        let exe = std::env::current_exe().ok();
        if let Some(paths) = exe.as_deref().and_then(Self::portable_for_exe) {
            return Ok(paths);
        }
        let app_dir = app_dir_for(exe.as_deref(), cfg!(debug_assertions));
        let base = directories::BaseDirs::new().ok_or(PathsError)?;
        let state_root = base
            .state_dir()
            .map_or_else(|| base.data_local_dir().to_path_buf(), Path::to_path_buf);
        Ok(Self {
            config_dir: base.config_dir().join(app_dir),
            state_dir: state_root.join(app_dir),
            cache_dir: base.cache_dir().join(app_dir),
            data_dir: base.data_dir().join(app_dir),
        })
    }

    /// Resolve portable storage only when a marker file is next to the executable.
    pub fn portable_for_exe(exe: &Path) -> Option<Self> {
        let dir = exe.parent()?;
        if !dir.join("portable.txt").is_file() {
            return None;
        }
        let data = dir.join("data");
        Some(
            Self::with_roots(data.join("config"), data.join("state"), data.join("cache"))
                .with_data_dir(data),
        )
    }

    /// Explicit roots, for tests and embedders (never touches the environment).
    pub fn with_roots(
        config_dir: impl Into<PathBuf>,
        state_dir: impl Into<PathBuf>,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        let state_dir = state_dir.into();
        let data_dir = state_dir.clone();
        Self {
            config_dir: config_dir.into(),
            state_dir,
            cache_dir: cache_dir.into(),
            data_dir,
        }
    }

    /// Override the per-user data directory (used by tests).
    pub fn with_data_dir(mut self, data_dir: impl Into<PathBuf>) -> Self {
        self.data_dir = data_dir.into();
        self
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// `$XDG_DATA_HOME/cajonera/actions/` on Linux, `%APPDATA%\cajonera\actions\` on Windows,
    /// `~/Library/Application Support/cajonera/actions/` on macOS.
    pub fn actions_dir(&self) -> PathBuf {
        self.data_dir.join("actions")
    }

    /// `$XDG_CONFIG_HOME/cajonera/config.toml`
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// `$XDG_CONFIG_HOME/cajonera/network_connections.toml` (saved SMB connections, no secrets).
    pub fn network_connections_file(&self) -> PathBuf {
        self.config_dir.join("network_connections.toml")
    }

    /// `$XDG_STATE_HOME/cajonera/session.toml` (features §9; TOML, not JSON)
    pub fn session_file(&self) -> PathBuf {
        self.state_dir.join("session.toml")
    }

    /// `$XDG_STATE_HOME/cajonera/icons/`: normalized custom sidebar icon PNGs.
    pub fn icons_dir(&self) -> PathBuf {
        self.state_dir.join("icons")
    }

    /// `$XDG_STATE_HOME/cajonera/bookmarks.json`: saved web bookmarks and collections.
    pub fn bookmarks_file(&self) -> PathBuf {
        self.state_dir.join("bookmarks.json")
    }

    /// `$XDG_STATE_HOME/cajonera/tags.json`: color tags and path-to-tag assignments.
    pub fn tags_file(&self) -> PathBuf {
        self.state_dir.join("tags.json")
    }

    /// `$XDG_STATE_HOME/cajonera/folder-views.json`: folders that remember their view.
    pub fn folder_views_file(&self) -> PathBuf {
        self.state_dir.join("folder-views.json")
    }

    /// `$XDG_STATE_HOME/cajonera/recents.json`: recently visited folders.
    pub fn recents_file(&self) -> PathBuf {
        self.state_dir.join("recents.json")
    }

    /// `$XDG_STATE_HOME/cajonera/recent-files.json`: files opened from Cajonera. Never
    /// leaves this computer.
    pub fn recent_files_file(&self) -> PathBuf {
        self.state_dir.join("recent-files.json")
    }

    /// `$XDG_STATE_HOME/cajonera/recent-actions.json`: actions run lately from the
    /// command palette.
    pub fn recent_actions_file(&self) -> PathBuf {
        self.state_dir.join("recent-actions.json")
    }

    /// `$XDG_STATE_HOME/cajonera/usage.json`: how much each file and folder is opened.
    /// Never leaves this computer.
    pub fn usage_file(&self) -> PathBuf {
        self.state_dir.join("usage.json")
    }

    /// `$XDG_STATE_HOME/cajonera/picker-dirs.json`: last save directory per file extension.
    pub fn picker_dirs_file(&self) -> PathBuf {
        self.state_dir.join("picker-dirs.json")
    }

    /// `$XDG_CACHE_HOME/cajonera/bookmarks/`: bounded local cache of bookmark preview PNGs.
    pub fn bookmarks_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("bookmarks")
    }

    /// `$XDG_STATE_HOME/cajonera/journal/`: the directory where `fsops` writes one
    /// append-only JSONL journal per operation (`op-<id>.jsonl`, one record per line).
    /// Architecture §11.1's `journal.jsonl` names the aggregate format; the per-job
    /// files live inside this directory.
    pub fn journal_dir(&self) -> PathBuf {
        self.state_dir.join("journal")
    }
}

/// The application directory name for the running executable.
///
/// Debug builds are always development builds. An optimized build is one while it still
/// sits in Cargo's output directory, which Cargo marks with a `.cargo-lock` file;
/// installers and packages copy the executable elsewhere, without that file.
fn app_dir_for(exe: Option<&Path>, debug_build: bool) -> &'static str {
    let in_cargo_output = exe
        .and_then(Path::parent)
        .is_some_and(|dir| dir.join(".cargo-lock").is_file());
    if debug_build || in_cargo_output {
        DEV_APP_DIR
    } else {
        APP_DIR
    }
}

/// The default `config.toml` path on this machine.
pub fn config_path() -> Result<PathBuf, PathsError> {
    Ok(Paths::discover()?.config_file())
}

/// The default `session.toml` path on this machine.
pub fn session_path() -> Result<PathBuf, PathsError> {
    Ok(Paths::discover()?.session_file())
}

/// The default journal directory on this machine.
pub fn journal_dir() -> Result<PathBuf, PathsError> {
    Ok(Paths::discover()?.journal_dir())
}

/// The default cache directory on this machine.
pub fn cache_dir() -> Result<PathBuf, PathsError> {
    Ok(Paths::discover()?.cache_dir().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_marker_selects_executable_data_directory() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("cajonera.exe");
        assert!(Paths::portable_for_exe(&exe).is_none());
        std::fs::write(temp.path().join("portable.txt"), "portable").unwrap();
        let paths = Paths::portable_for_exe(&exe).unwrap();
        assert_eq!(paths.config_dir(), temp.path().join("data/config"));
        assert_eq!(paths.state_dir(), temp.path().join("data/state"));
        assert_eq!(paths.cache_dir(), temp.path().join("data/cache"));
    }

    #[test]
    fn paths_layout_uses_injected_roots() {
        // Tests pass roots explicitly instead of mutating XDG environment variables.
        let paths = Paths::with_roots("cfg", "state", "cache");
        assert_eq!(paths.config_file(), Path::new("cfg").join("config.toml"));
        assert_eq!(
            paths.session_file(),
            Path::new("state").join("session.toml")
        );
        assert_eq!(paths.journal_dir(), Path::new("state").join("journal"));
        assert_eq!(paths.cache_dir(), Path::new("cache"));
    }

    #[test]
    fn development_builds_keep_their_own_directory() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("cajonera");
        assert_eq!(app_dir_for(Some(&exe), false), APP_DIR, "installed");
        assert_eq!(app_dir_for(None, false), APP_DIR, "unknown executable");
        assert_eq!(app_dir_for(Some(&exe), true), DEV_APP_DIR, "debug");

        std::fs::write(temp.path().join(".cargo-lock"), "").unwrap();
        assert_eq!(
            app_dir_for(Some(&exe), false),
            DEV_APP_DIR,
            "optimized, still in Cargo's output directory"
        );
    }

    #[test]
    fn discover_lands_under_the_application_directory() {
        // The `directories` crate resolves XDG variables on Linux and known folders on
        // Windows; the exact root depends on the host, the suffix does not.
        let paths = Paths::discover().expect("this host resolves a home directory");
        let exe = std::env::current_exe().ok();
        let app_dir = app_dir_for(exe.as_deref(), cfg!(debug_assertions));
        assert!(paths.config_dir().ends_with(app_dir));
        assert!(paths.state_dir().ends_with(app_dir));
        assert!(paths.cache_dir().ends_with(app_dir));
        assert!(
            paths
                .config_file()
                .ends_with(Path::new(app_dir).join("config.toml"))
        );
        assert!(
            paths
                .session_file()
                .ends_with(Path::new(app_dir).join("session.toml"))
        );
        assert!(
            paths
                .journal_dir()
                .ends_with(Path::new(app_dir).join("journal"))
        );
    }

    #[test]
    fn paths_error_is_documented_and_displayable() {
        let message = PathsError.to_string();
        assert!(message.contains("home directory"));
        assert!(message.contains("with_roots"));
    }
}
