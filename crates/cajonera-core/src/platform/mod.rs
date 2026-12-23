//! The only OS-specific boundary of the core.
//!
//! Portable helpers live here; directory conventions, hidden attributes and
//! long-path display are `cfg`-selected in [`unix`] / [`windows`]. No product
//! policy lives in this module - it answers questions, it does not decide what
//! the UI does with the answers.

use std::path::{Path, PathBuf};

use crate::events::Volume;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// The user's well-known directories (from XDG user dirs on Linux).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserDirs {
    pub home: Option<PathBuf>,
    pub desktop: Option<PathBuf>,
    pub documents: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    pub pictures: Option<PathBuf>,
    pub videos: Option<PathBuf>,
    pub music: Option<PathBuf>,
}

impl UserDirs {
    /// Read the platform user directories.
    pub fn discover() -> Self {
        let Some(dirs) = directories::UserDirs::new() else {
            return Self::default();
        };
        let owned = |dir: Option<&Path>| dir.map(Path::to_path_buf);
        Self {
            home: Some(dirs.home_dir().to_path_buf()),
            desktop: owned(dirs.desktop_dir()),
            documents: owned(dirs.document_dir()),
            downloads: owned(dirs.download_dir()),
            pictures: owned(dirs.picture_dir()),
            videos: owned(dirs.video_dir()),
            music: owned(dirs.audio_dir()),
        }
    }
}

/// User-facing volumes: mounts on Linux, drive letters elsewhere.
///
/// Falls back to enumerating existing drive roots when the platform disk list is
/// empty (e.g. a Windows service session with no mapped drives).
pub fn volumes() -> Vec<Volume> {
    let volumes = crate::mounts::snapshot();
    if !volumes.is_empty() {
        return volumes;
    }
    drive_letter_fallback()
}

#[cfg(windows)]
fn drive_letter_fallback() -> Vec<Volume> {
    ('A'..='Z')
        .map(|letter| format!("{letter}:\\"))
        .filter(|root| Path::new(root).exists())
        .map(|root| Volume {
            id: root.trim_end_matches('\\').to_owned(),
            label: root.clone(),
            mount_point: PathBuf::from(&root),
            fs_type: None,
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: None,
        })
        .collect()
}

#[cfg(not(windows))]
fn drive_letter_fallback() -> Vec<Volume> {
    Vec::new()
}

/// Open a path with the platform default (portal-aware on Linux).
pub fn open_with_default(path: &Path) -> std::io::Result<()> {
    crate::desktop::open_path(path)
}

/// Open a validated `http://` or `https://` URL in the user's default browser.
///
/// Blocking: call from a background worker, not from the UI thread.
pub fn open_url(url: &str) -> std::io::Result<()> {
    let validated = crate::bookmarks::validate_url(url)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string()))?;
    open::that(validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs_always_know_home() {
        let dirs = UserDirs::discover();
        assert!(dirs.home.is_some(), "home directory must be discoverable");
    }

    #[test]
    fn volumes_never_panics_and_has_unique_ids() {
        let volumes = volumes();
        let mut ids: Vec<&str> = volumes.iter().map(|volume| volume.id.as_str()).collect();
        ids.sort_unstable();
        let len = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), len, "volume ids must be unique");
    }
}
