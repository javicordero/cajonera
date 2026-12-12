//! Unix (Linux/macOS) implementations of the platform boundary.

use std::path::{Path, PathBuf};

use xdg::BaseDirectories;

/// The user's home directory.
pub fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// XDG config home (`$XDG_CONFIG_HOME` or `~/.config`).
pub fn config_home() -> Option<PathBuf> {
    BaseDirectories::new().get_config_home()
}

/// XDG data home (`$XDG_DATA_HOME` or `~/.local/share`).
pub fn data_home() -> Option<PathBuf> {
    BaseDirectories::new().get_data_home()
}

/// XDG cache home (`$XDG_CACHE_HOME` or `~/.cache`).
pub fn cache_home() -> Option<PathBuf> {
    BaseDirectories::new().get_cache_home()
}

/// XDG state home (`$XDG_STATE_HOME` or `~/.local/state`).
pub fn state_home() -> Option<PathBuf> {
    BaseDirectories::new().get_state_home()
}

/// Hidden on Unix means a leading dot.
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

/// Trash is usable when the home directory is writable (per-mount trash dirs can
/// still refuse at operation time, which the trash worker reports).
pub fn trash_available() -> bool {
    home_dir().is_some_and(|home| {
        std::fs::metadata(home)
            .map(|meta| !meta.permissions().readonly())
            .unwrap_or(false)
    })
}

/// Unix paths have no long-path prefix to strip.
pub fn display_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotfiles_are_hidden() {
        assert!(is_hidden(Path::new("/home/me/.config")));
        assert!(is_hidden(Path::new(".gitignore")));
        assert!(!is_hidden(Path::new("/home/me/Documents")));
        assert!(!is_hidden(Path::new("/")));
    }

    #[test]
    fn xdg_homes_are_defined() {
        assert!(config_home().is_some());
        assert!(data_home().is_some());
        assert!(cache_home().is_some());
        assert!(state_home().is_some());
    }

    #[test]
    fn display_path_is_identity() {
        assert_eq!(display_path(Path::new("/tmp/x")), Path::new("/tmp/x"));
    }
}
