//! Windows implementations of the platform boundary.
//!
//! This is the dev-host implementation: drive letters instead of mounts, the
//! hidden file attribute, and `dunce` for `\\?\` long-path display. The final
//! Windows product code is a later milestone (architecture §12.2).

use std::path::{Path, PathBuf};

use directories::BaseDirs;

/// The user's home directory.
pub fn home_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// Roaming configuration directory (`%APPDATA%`).
pub fn config_home() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.config_dir().to_path_buf())
}

/// Local application data directory (`%LOCALAPPDATA%`).
pub fn data_home() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.data_dir().to_path_buf())
}

/// Cache directory (`%LOCALAPPDATA%\\cache` conventions are the caller's choice).
pub fn cache_home() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.cache_dir().to_path_buf())
}

/// State directory (no XDG equivalent: reuse local app data).
pub fn state_home() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.data_local_dir().to_path_buf())
}

/// Hidden means the `FILE_ATTRIBUTE_HIDDEN` bit, not a leading dot.
pub fn is_hidden(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    std::fs::metadata(path)
        .map(|meta| meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
        .unwrap_or(false)
}

/// The Recycle Bin is available whenever the shell is; the trash crate decides
/// per volume at operation time.
pub fn trash_available() -> bool {
    home_dir().is_some()
}

/// Strip the `\\?\` verbatim prefix for display.
pub fn display_path(path: &Path) -> PathBuf {
    dunce::simplified(path).to_path_buf()
}

/// Whether the user has a WSL distribution. Asked once: it is part of drawing a menu.
pub fn has_wsl() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        // Each distribution is a key named with a GUID.
        windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Lxss")
            .and_then(|lxss| Ok(lxss.keys()?.any(|name| name.starts_with('{'))))
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_strips_verbatim_prefix() {
        let long = Path::new(r"\\?\C:\temp\a");
        assert_eq!(display_path(long), Path::new(r"C:\temp\a"));
    }

    #[test]
    fn hidden_attribute_is_read() {
        // A file we create is not hidden.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(!is_hidden(&file));
    }
}
