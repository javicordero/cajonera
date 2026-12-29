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
use std::path::Path;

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
pub mod termfilechooser;
