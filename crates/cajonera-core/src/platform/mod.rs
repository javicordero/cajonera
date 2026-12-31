//! The only OS-specific boundary of the core.
//!
//! Portable helpers live here; directory conventions, hidden attributes and
//! long-path display are `cfg`-selected in [`unix`] / [`windows`]. No product
//! policy lives in this module - it answers questions, it does not decide what
//! the UI does with the answers.

use std::fs::Metadata;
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

/// Whether the content is not on this computer, so reading it would download it.
///
/// Sync clients built on the Windows Cloud Files API leave a placeholder that carries
/// these attributes. Metadata is free to read; anything automatic (thumbnails, type
/// sniffing, previews) must check this before it opens the file.
#[cfg(windows)]
pub fn is_online_only(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    recalls(metadata.file_attributes())
}

#[cfg(not(windows))]
pub fn is_online_only(_: &Metadata) -> bool {
    false
}

/// Whether the user has a WSL distribution.
#[cfg(not(windows))]
pub fn has_wsl() -> bool {
    false
}

/// `FILE_ATTRIBUTE_OFFLINE`, `_RECALL_ON_OPEN` or `_RECALL_ON_DATA_ACCESS`.
#[cfg(any(windows, test))]
fn recalls(attributes: u32) -> bool {
    attributes & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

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
    crate::mounts::windows_local_snapshot()
}

#[cfg(not(windows))]
fn drive_letter_fallback() -> Vec<Volume> {
    Vec::new()
}

/// Open a path with the platform default (portal-aware on Linux).
pub fn open_with_default(path: &Path) -> std::io::Result<()> {
    crate::desktop::open_path(path)
}

/// Tune the process allocator and THP policy at startup on Linux.
///
/// No-op on other targets.
pub fn configure_process_heap() {
    #[cfg(target_os = "linux")]
    cajonera_mmap::configure_process_heap();
}

/// Ask the platform allocator to return unused heap pages back to the OS.
///
/// Uses `HeapOptimizeResources` + `HeapCompact` on Windows and glibc
/// `malloc_trim(0)` on Linux; no-op on other targets.
pub fn trim_process_heap() {
    #[cfg(windows)]
    cajonera_winshare::fast_fs::trim_process_heap();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    cajonera_mmap::trim_process_heap();
}

/// Open a validated `http://` or `https://` URL in the user's default browser.
///
/// Blocking: call from a background worker, not from the UI thread.
pub fn open_url(url: &str) -> std::io::Result<()> {
    let validated = crate::bookmarks::validate_url(url)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string()))?;
    crate::desktop::open_url(&validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_attributes_are_recognised() {
        assert!(recalls(0x1000), "offline");
        assert!(recalls(0x4_0000 | 0x20), "recall on open");
        assert!(recalls(0x40_0000 | 0x400), "recall on data access");
        // kDrive placeholder: archive, sparse, reparse point, offline, recall on data access.
        assert!(recalls(0x40_1620), "kDrive");
        // Archive, reparse point and pinned: a cloud file that is on this computer.
        assert!(!recalls(0x20 | 0x400 | 0x8_0000));
    }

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
