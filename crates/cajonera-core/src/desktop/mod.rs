//! Desktop integration entry point.
//!
//! Linux pieces (desktop entries, icons, launching) are compiled on Unix only;
//! `mimeapps.list` handling is portable so it can be tested everywhere. On other
//! platforms "open" goes straight to the `open` crate and no desktop database is
//! consulted.

pub mod mimeapps;

#[cfg(unix)]
mod entries;
#[cfg(unix)]
mod icons;
#[cfg(unix)]
mod launch;

#[cfg(unix)]
pub use entries::{AppEntry, DesktopApps, expand_exec, load_entry, try_exec_available, visible_in};
#[cfg(unix)]
pub use freedesktop_desktop_entry::ExecError;
#[cfg(unix)]
pub use icons::{
    active_icon_theme, clear_icon_cache, icon_name_candidates, icon_theme_from_config_dir,
    resolve_icon,
};
#[cfg(unix)]
pub use launch::{LaunchError, launch_entry, spawn_detached};

use std::io;
use std::path::{Path, PathBuf};

/// Open a file or directory with the desktop default application.
///
/// On Linux the XDG portal is used when it is present on the session bus, and the
/// `open` (xdg-open) chain when it is missing or fails. The file is never executed by
/// Cajonera.
///
/// Blocking, for as long as the desktop's application chooser stays open on Linux:
/// give it a thread of its own, never the UI thread or a shared worker.
pub fn open_path(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        launch::open_path(path)
    }
    #[cfg(not(unix))]
    {
        open::that(path)
    }
}

/// Open a web link with the default browser, without waiting for the browser to close.
///
/// Takes a URL that was already validated. Blocking: call it from a worker.
pub(crate) fn open_url(url: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        launch::open_url(url)
    }
    #[cfg(not(unix))]
    {
        open::that(url)
    }
}

/// The folder that opening `path` leads to: `path` itself for a folder or a link to one,
/// and the target of a Windows shortcut. `None` for everything else.
///
/// A macOS application is a folder on disk, but it is opened as a file.
///
/// Blocking: call it from a worker.
pub fn folder_behind(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        let app = cfg!(target_os = "macos")
            && std::fs::canonicalize(path)
                .is_ok_and(|real| real.extension().is_some_and(|ext| ext == "app"));
        return (!app).then(|| path.to_path_buf());
    }
    #[cfg(windows)]
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        return cajonera_winshare::shortcut_target(path)
            .ok()
            .filter(|target| target.is_dir());
    }
    None
}

/// Whether the XDG desktop portal is present on the session bus.
///
/// Always `false` outside Linux: availability is detected, never assumed.
/// Blocking on Linux (one D-Bus round trip): call it from a worker.
pub fn portal_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        launch::portal_available()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub mod default_file_manager;
pub mod show_in_folder;
pub mod termfilechooser;
pub mod win_e;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_a_folder_stay_in_the_application() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        let file = dir.path().join("file.txt");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(folder_behind(&folder), Some(folder.clone()));
        assert_eq!(folder_behind(&file), None);
        assert_eq!(folder_behind(&dir.path().join("missing")), None);

        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&folder, &link).unwrap();
            assert_eq!(folder_behind(&link), Some(link.clone()));
        }
        #[cfg(windows)]
        {
            let link = dir.path().join("link");
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(&folder)
                .output();
            // Junction creation may be unavailable in a restricted environment.
            if made.is_ok_and(|made| made.status.success()) {
                assert_eq!(folder_behind(&link), Some(link));
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_link_to_an_application_is_launched() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Editor.app");
        std::fs::create_dir(&app).unwrap();
        let link = dir.path().join("Editor");
        std::os::unix::fs::symlink(&app, &link).unwrap();
        assert_eq!(folder_behind(&link), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_shortcut_leads_to_its_folder_and_not_to_its_file() {
        // The temporary directory can be a short path (`RUNNER~1`) while the shell
        // answers with the long one, so compare the folders behind both spellings.
        let real = |path: PathBuf| std::fs::canonicalize(path).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("my folder");
        let file = dir.path().join("file.txt");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"x").unwrap();
        for (target, wanted) in [(&folder, Some(folder.clone())), (&file, None)] {
            let link = dir.path().join("shortcut.lnk");
            let made = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command"])
                .arg(
                    "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:LINK); \
                     $s.TargetPath = $env:TARGET; $s.Save()",
                )
                .env("LINK", &link)
                .env("TARGET", target)
                .status()
                .unwrap();
            assert!(made.success());
            assert_eq!(folder_behind(&link).map(real), wanted.map(real));
        }
        let broken = dir.path().join("broken.lnk");
        std::fs::write(&broken, b"not a shortcut").unwrap();
        assert_eq!(folder_behind(&broken), None);
    }
}
