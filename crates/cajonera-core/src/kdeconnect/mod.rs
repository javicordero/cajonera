//! Optional KDE Connect integration (device discovery, file sharing, and SFTP browsing).
//!
//! On Linux this talks directly to `org.kde.kdeconnect` on the session D-Bus
//! using `zbus`, without any Qt/KDE runtime or build dependencies. Availability
//! is always probed at runtime, never assumed. Non-Linux targets compile clean
//! stubs reporting [`KdeConnectError::Unavailable`].

#[cfg(target_os = "linux")]
mod linux;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// A paired, currently reachable KDE Connect device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdeConnectDevice {
    /// Stable KDE Connect device identifier (used in D-Bus object paths).
    pub id: String,
    /// Human-readable device name reported by KDE Connect.
    pub name: String,
    /// Device form factor reported by KDE Connect (e.g. `phone`, `tablet`, `desktop`).
    pub device_type: String,
    /// Whether the device currently has the `kdeconnect_share` plugin enabled.
    pub has_share: bool,
    /// Whether the device currently has the `kdeconnect_sftp` plugin enabled.
    pub has_sftp: bool,
    /// Local POSIX mount point when the device's SFTP storage is currently mounted.
    pub sftp_mount_point: Option<PathBuf>,
}

/// Errors returned by KDE Connect operations.
#[derive(Debug, thiserror::Error)]
pub enum KdeConnectError {
    #[error("KDE Connect is not available on this system")]
    Unavailable,
    #[error("no files selected to send")]
    NoFiles,
    #[error("cannot send a folder via KDE Connect: {0}")]
    DirectoryNotSupported(PathBuf),
    #[error("path must be absolute: {0}")]
    RelativePath(PathBuf),
    #[error("invalid KDE Connect device id: {0}")]
    InvalidDeviceId(String),
    #[error("could not mount KDE Connect device storage (check sshfs and phone permissions)")]
    MountFailed,
    #[error("KDE Connect D-Bus error: {0}")]
    Dbus(String),
}

/// Whether `org.kde.kdeconnect` currently owns a name on the session bus.
///
/// Blocking on Linux (queries the session bus): call from a worker thread.
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::available()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// List paired, currently reachable KDE Connect devices, sorted by display name.
///
/// Blocking on Linux: call from a worker thread.
pub fn reachable_devices() -> Result<Vec<KdeConnectDevice>, KdeConnectError> {
    #[cfg(target_os = "linux")]
    {
        linux::reachable_devices()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(KdeConnectError::Unavailable)
    }
}

/// Send `paths` to the KDE Connect device identified by `device_id`.
///
/// Rejects empty lists, relative paths, and directories (the KDE Connect Share
/// plugin transfers individual files). Blocking on Linux: call from a worker thread.
pub fn share_files(device_id: &str, paths: &[PathBuf]) -> Result<(), KdeConnectError> {
    let uris = prepare_share_uris(paths)?;
    #[cfg(target_os = "linux")]
    {
        linux::share_uris(device_id, &uris)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (device_id, uris);
        Err(KdeConnectError::Unavailable)
    }
}

/// Mount a paired device's storage via KDE Connect's SFTP plugin and return its mount point.
///
/// Blocking on Linux (`mountAndWait` over D-Bus): call from a worker thread.
pub fn sftp_mount(device_id: &str) -> Result<PathBuf, KdeConnectError> {
    let _ = device_object_path(device_id)?;
    #[cfg(target_os = "linux")]
    {
        linux::sftp_mount(device_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = device_id;
        Err(KdeConnectError::Unavailable)
    }
}

/// Unmount a paired device's SFTP storage via KDE Connect.
///
/// Blocking on Linux: call from a worker thread.
pub fn sftp_unmount(device_id: &str) -> Result<(), KdeConnectError> {
    let _ = device_object_path(device_id)?;
    #[cfg(target_os = "linux")]
    {
        linux::sftp_unmount(device_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = device_id;
        Err(KdeConnectError::Unavailable)
    }
}

/// Handle to the KDE Connect D-Bus signal listener thread.
///
/// Dropping it asks the thread to stop and wakes it immediately; it never blocks
/// the caller.
#[cfg(target_os = "linux")]
pub use linux::Listener as KdeConnectListener;

/// Handle of a running KDE Connect signal listener (non-Linux stub).
#[cfg(not(target_os = "linux"))]
pub struct KdeConnectListener;

#[cfg(not(target_os = "linux"))]
impl KdeConnectListener {
    /// Ask the listener thread to stop.
    pub fn stop(&self) {}
}

/// Spawn the KDE Connect signal listener when `org.kde.kdeconnect` is available.
///
/// Every device or SFTP mount signal invokes `on_change`; the consumer should
/// coalesce notifications and re-query [`reachable_devices`] off the UI thread.
pub fn spawn_listener(on_change: impl Fn() + Send + 'static) -> Option<KdeConnectListener> {
    #[cfg(target_os = "linux")]
    {
        linux::spawn_listener(on_change)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = on_change;
        None
    }
}

/// Validate `paths` and convert them to `file://` URIs suitable for `shareUrls`.
pub fn prepare_share_uris(paths: &[PathBuf]) -> Result<Vec<String>, KdeConnectError> {
    if paths.is_empty() {
        return Err(KdeConnectError::NoFiles);
    }
    let mut uris = Vec::with_capacity(paths.len());
    for path in paths {
        if !path.is_absolute() {
            return Err(KdeConnectError::RelativePath(path.clone()));
        }
        if std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()) {
            return Err(KdeConnectError::DirectoryNotSupported(path.clone()));
        }
        uris.push(path_to_file_uri(path)?);
    }
    Ok(uris)
}

/// Encode an absolute filesystem path as a `file://` URI with RFC 3986 percent-encoding.
pub fn path_to_file_uri(path: &Path) -> Result<String, KdeConnectError> {
    if !path.is_absolute() {
        return Err(KdeConnectError::RelativePath(path.to_path_buf()));
    }
    let raw = path.as_os_str().as_encoded_bytes();
    let mut uri = String::with_capacity(7 + raw.len());
    uri.push_str("file://");
    // Ensure a leading slash (Windows paths start with a drive letter like `C:\...`).
    if !raw.starts_with(b"/") {
        uri.push('/');
    }
    for &byte in raw {
        if byte == b'\\' && cfg!(windows) {
            uri.push('/');
        } else if is_uri_path_unreserved(byte) {
            uri.push(byte as char);
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    Ok(uri)
}

fn is_uri_path_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~')
}

/// Build the D-Bus object path for a device, rejecting ids that could escape the namespace.
pub fn device_object_path(device_id: &str) -> Result<String, KdeConnectError> {
    if device_id.is_empty()
        || !device_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(KdeConnectError::InvalidDeviceId(device_id.to_owned()));
    }
    Ok(format!("/modules/kdeconnect/devices/{device_id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_unix_paths_as_file_uris() {
        #[cfg(unix)]
        {
            assert_eq!(
                path_to_file_uri(Path::new("/home/user/plain.txt")).unwrap(),
                "file:///home/user/plain.txt"
            );
            assert_eq!(
                path_to_file_uri(Path::new("/home/user/My File #1 (ñ).pdf")).unwrap(),
                "file:///home/user/My%20File%20%231%20%28%C3%B1%29.pdf"
            );
        }
        #[cfg(windows)]
        {
            assert_eq!(
                path_to_file_uri(Path::new(r"C:\Users\me\My File #1.txt")).unwrap(),
                "file:///C%3A/Users/me/My%20File%20%231.txt"
            );
        }
    }

    #[test]
    fn rejects_relative_paths_and_empty_lists() {
        assert!(matches!(
            prepare_share_uris(&[]),
            Err(KdeConnectError::NoFiles)
        ));
        assert!(matches!(
            path_to_file_uri(Path::new("relative/file.txt")),
            Err(KdeConnectError::RelativePath(_))
        ));
    }

    #[test]
    fn rejects_directories() {
        let dir = tempfile::tempdir().unwrap();
        let err = prepare_share_uris(&[dir.path().to_path_buf()]).unwrap_err();
        assert!(matches!(err, KdeConnectError::DirectoryNotSupported(_)));
    }

    #[test]
    fn accepts_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report final.pdf");
        std::fs::write(&file, b"pdf").unwrap();
        let uris = prepare_share_uris(&[file]).unwrap();
        assert_eq!(uris.len(), 1);
        assert!(uris[0].starts_with("file:///"));
        assert!(uris[0].ends_with("/report%20final.pdf"));
    }

    #[test]
    fn validates_device_object_paths() {
        assert_eq!(
            device_object_path("abc123_def").unwrap(),
            "/modules/kdeconnect/devices/abc123_def"
        );
        assert!(device_object_path("").is_err());
        assert!(device_object_path("../other").is_err());
        assert!(device_object_path("a/b").is_err());
    }

    #[test]
    fn sftp_rejects_invalid_device_id_before_dbus() {
        assert!(matches!(
            sftp_mount("../bad"),
            Err(KdeConnectError::InvalidDeviceId(_))
        ));
        assert!(matches!(
            sftp_unmount(""),
            Err(KdeConnectError::InvalidDeviceId(_))
        ));
    }

    #[test]
    fn availability_does_not_panic() {
        let _ = available();
    }
}
