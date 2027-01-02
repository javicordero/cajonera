//! Discovery of cloud storage providers and mounted cloud filesystems.
//!
//! - **Linux**: detects mounted `fuse.rclone` and `fuse.google-drive-ocamlfuse`
//!   filesystems from `/proc/self/mountinfo` without opening or statting files inside.
//! - **Windows**: reads registered Cloud Files API roots from `SyncRootManager`
//!   (OneDrive, Google Drive, Dropbox, iCloud, Box, Nextcloud…) and Google Drive for
//!   Desktop's configured mount point without hydrating online-only files.
//! - **macOS**: scans `~/Library/CloudStorage` for File Provider roots (Google Drive,
//!   OneDrive, Dropbox, etc.) without descending into them or triggering downloads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::mountinfo::MountRecord;
use crate::events::Volume;

/// Marker for a native OS cloud sync folder or File Provider root
/// (Windows `SyncRootManager` / `DriveFS`, macOS `~/Library/CloudStorage/*`).
pub const CLOUD_PROVIDER: &str = "cloud-provider";
/// Marker for a user-mounted cloud FUSE filesystem (such as `rclone mount`).
pub const CLOUD_MOUNT: &str = "cloud-mount";
/// Linux FUSE filesystem type for `rclone mount`.
pub const RCLONE_FS: &str = "fuse.rclone";
/// Linux FUSE filesystem type for `google-drive-ocamlfuse`.
pub const GDRIVE_OCAMLFUSE_FS: &str = "fuse.google-drive-ocamlfuse";

/// Whether `fs` is a known FUSE cloud filesystem type.
pub fn is_cloud_fs(fs: &str) -> bool {
    matches!(fs, RCLONE_FS | GDRIVE_OCAMLFUSE_FS)
}

/// Whether `volume` belongs in the sidebar's Cloud section.
pub fn is_cloud(volume: &Volume) -> bool {
    volume
        .fs_type
        .as_deref()
        .is_some_and(|fs| fs == CLOUD_PROVIDER || fs == CLOUD_MOUNT || is_cloud_fs(fs))
}

/// Whether the user can disconnect/unmount this cloud volume directly from the sidebar.
/// Native sync folders (OneDrive, Google Drive for Desktop, macOS CloudStorage) are
/// managed by their own desktop client; FUSE cloud mounts (`rclone`, `ocamlfuse`) can
/// be unmounted directly.
pub fn is_disconnectable(volume: &Volume) -> bool {
    volume
        .fs_type
        .as_deref()
        .is_some_and(|fs| fs == CLOUD_MOUNT || is_cloud_fs(fs))
}

/// Stable icon and visibility key for a cloud location.
pub fn preference_key(path: &Path) -> String {
    super::network::preference_key(path)
}

fn dedup_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['/', '\\']);
    let base = if trimmed.is_empty() { &*text } else { trimmed };
    #[cfg(windows)]
    {
        base.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        base.to_owned()
    }
}

fn cloud_volume(path: PathBuf, label: String, fs_type: &str, source: Option<PathBuf>) -> Volume {
    Volume {
        id: path.to_string_lossy().into_owned(),
        label,
        mount_point: path,
        fs_type: Some(fs_type.to_owned()),
        total_bytes: None,
        free_bytes: None,
        removable: false,
        uuid: None,
        source,
        health: None,
    }
}

/// Derive a readable label for a Linux FUSE cloud mount from its mountinfo record.
pub fn label_for_linux_cloud_mount(record: &MountRecord) -> String {
    if record.fs_type == RCLONE_FS {
        if let Some((remote, subpath)) = record.source.split_once(':') {
            let remote = remote.trim();
            let subpath = subpath.trim().trim_matches('/');
            if !remote.is_empty() {
                return if subpath.is_empty() {
                    remote.to_owned()
                } else {
                    format!("{remote} — {subpath}")
                };
            }
        }
    } else if record.fs_type == GDRIVE_OCAMLFUSE_FS {
        if let Some(name) = record
            .mount_point
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
        {
            return name;
        }
        return "Google Drive".to_owned();
    }
    record
        .mount_point
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| record.mount_point.display().to_string())
}

/// Discover mounted cloud FUSE filesystems from parsed `/proc/self/mountinfo` records.
pub fn discover_linux(mounts: &[MountRecord]) -> Vec<Volume> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for record in mounts {
        if !is_cloud_fs(&record.fs_type) {
            continue;
        }
        let key = dedup_key(&record.mount_point);
        if !seen.insert(key) {
            continue;
        }
        let label = label_for_linux_cloud_mount(record);
        let source = (!record.source.is_empty()).then(|| PathBuf::from(&record.source));
        out.push(cloud_volume(
            record.mount_point.clone(),
            label,
            &record.fs_type,
            source,
        ));
    }
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    out
}

/// Format a clean display label from a macOS `~/Library/CloudStorage/<dir>` entry name.
pub fn friendly_macos_cloud_label(dir_name: &str) -> String {
    let trimmed = dir_name.trim();
    if let Some(account) = trimmed.strip_prefix("GoogleDrive-") {
        let account = account.trim();
        return if account.is_empty() {
            "Google Drive".to_owned()
        } else {
            format!("Google Drive ({account})")
        };
    }
    if trimmed == "GoogleDrive" {
        return "Google Drive".to_owned();
    }
    if let Some(account) = trimmed.strip_prefix("OneDrive-") {
        let account = account.trim();
        return if account.is_empty() {
            "OneDrive".to_owned()
        } else {
            format!("OneDrive ({account})")
        };
    }
    if trimmed == "iCloudDrive" {
        return "iCloud Drive".to_owned();
    }
    if trimmed == "Box-Box" {
        return "Box".to_owned();
    }
    if let Some(account) = trimmed.strip_prefix("Dropbox-") {
        let account = account.trim();
        return if account.is_empty() {
            "Dropbox".to_owned()
        } else {
            format!("Dropbox ({account})")
        };
    }
    trimmed.to_owned()
}

/// Enumerate cloud File Provider roots under a `CloudStorage` directory without
/// descending into any provider folder or hydrating files.
pub fn discover_cloud_storage_dir(cloud_storage: &Path) -> Vec<Volume> {
    let Ok(entries) = std::fs::read_dir(cloud_storage) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if !entry
            .file_type()
            .is_ok_and(|ft| ft.is_dir() || ft.is_symlink())
        {
            continue;
        }
        let label = friendly_macos_cloud_label(&name);
        out.push(cloud_volume(path, label, CLOUD_PROVIDER, None));
    }
    out.sort_by_key(|a| a.label.to_lowercase());
    out
}

/// Discover macOS File Provider roots under `~/Library/CloudStorage`.
#[cfg(target_os = "macos")]
pub fn discover_macos() -> Vec<Volume> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    discover_cloud_storage_dir(&home.join("Library/CloudStorage"))
}

/// Format a human-readable label for a Windows `SyncRootManager` subkey name
/// (e.g. `OneDrive!S-1-5-21-...!Personal`, `GoogleDrive!...`, `Dropbox!...`)
/// and optional `DisplayNameResource` string.
pub fn friendly_windows_provider_label(
    subkey_name: &str,
    display_name: Option<&str>,
    path: &Path,
) -> String {
    if let Some(name) = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('@'))
    {
        return name.to_owned();
    }
    let parts: Vec<&str> = subkey_name.split('!').collect();
    let provider_raw = parts.first().copied().unwrap_or("").trim();
    let account = parts
        .get(2)
        .copied()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let provider_lower = provider_raw.to_ascii_lowercase();
    let provider = if provider_lower.contains("googledrive") || provider_lower.contains("drivefs") {
        "Google Drive"
    } else if provider_lower.contains("onedrive") || provider_lower.contains("skydrive") {
        "OneDrive"
    } else if provider_lower.contains("dropbox") {
        "Dropbox"
    } else if provider_lower.contains("icloud") {
        "iCloud Drive"
    } else if provider_lower.contains("nextcloud") {
        "Nextcloud"
    } else if provider_lower.contains("owncloud") {
        "ownCloud"
    } else if provider_lower.contains("box") {
        "Box"
    } else if provider_lower.contains("proton") {
        "Proton Drive"
    } else if provider_lower.contains("mega") {
        "MEGA"
    } else if provider_lower.contains("pcloud") {
        "pCloud"
    } else {
        return path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| path.display().to_string());
    };

    match account {
        Some(acc) if !acc.eq_ignore_ascii_case(provider) => format!("{provider} ({acc})"),
        _ => provider.to_owned(),
    }
}

/// Normalize a Google Drive for Desktop `DefaultMountPoint` registry value
/// (`"G"`, `"G:"`, `"G:\\"`, or an absolute folder path).
pub fn parse_drivefs_mount_point(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        return Some(PathBuf::from(format!(
            "{}:\\",
            (bytes[0] as char).to_ascii_uppercase()
        )));
    }
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(PathBuf::from(format!(
            "{}:\\",
            (bytes[0] as char).to_ascii_uppercase()
        )));
    }
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        return Some(PathBuf::from(trimmed));
    }
    let path = PathBuf::from(trimmed);
    path.is_absolute().then_some(path)
}

/// Discover registered Windows Cloud Files API providers (`SyncRootManager`)
/// and Google Drive for Desktop mount points without opening any cloud files.
#[cfg(windows)]
pub fn discover_windows() -> Vec<Volume> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    if let Ok(root) = windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager")
        && let Ok(subkeys) = root.keys()
    {
        for subkey_name in subkeys {
            let Ok(provider_key) = root.open(&subkey_name) else {
                continue;
            };
            let display_name = provider_key.get_string("DisplayNameResource").ok();
            let Ok(user_roots) = provider_key.open("UserSyncRoots") else {
                continue;
            };
            let Ok(values) = user_roots.values() else {
                continue;
            };
            for (_sid, value) in values {
                let Ok(raw_path) = String::try_from(value) else {
                    continue;
                };
                let trimmed = raw_path.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let path = PathBuf::from(trimmed);
                if !path.is_absolute() || !path.is_dir() {
                    continue;
                }
                let key = dedup_key(&path);
                if !seen.insert(key) {
                    continue;
                }
                let label =
                    friendly_windows_provider_label(&subkey_name, display_name.as_deref(), &path);
                out.push(cloud_volume(path, label, CLOUD_PROVIDER, None));
            }
        }
    }

    // Google Drive for Desktop (Stream mode) often mounts a virtual drive letter
    // configured under HKCU/HKLM\Software\Google\DriveFS without a SyncRootManager entry.
    for hive in [
        windows_registry::CURRENT_USER,
        windows_registry::LOCAL_MACHINE,
    ] {
        let Ok(key) = hive.open(r"Software\Google\DriveFS") else {
            continue;
        };
        let Ok(raw) = key.get_string("DefaultMountPoint") else {
            continue;
        };
        let Some(path) = parse_drivefs_mount_point(&raw) else {
            continue;
        };
        if !path.is_dir() {
            continue;
        }
        let dk = dedup_key(&path);
        if seen.insert(dk) {
            out.push(cloud_volume(
                path,
                "Google Drive".to_owned(),
                CLOUD_PROVIDER,
                None,
            ));
        }
    }

    out.sort_by_key(|a| a.label.to_lowercase());
    out
}

/// Append cloud volumes to `volumes`, replacing any duplicate local drive entry
/// that points to the same mount point (e.g. Google Drive for Desktop's virtual
/// drive letter on Windows) and skipping duplicates already present.
pub fn append_cloud(volumes: &mut Vec<Volume>, cloud: Vec<Volume>) {
    let mut existing: HashSet<String> = volumes
        .iter()
        .filter(|v| is_cloud(v))
        .map(|v| dedup_key(&v.mount_point))
        .collect();
    for item in cloud {
        let key = dedup_key(&item.mount_point);
        if !existing.insert(key.clone()) {
            continue;
        }
        // If Windows enumerated Google Drive's virtual drive letter as a regular
        // fixed/remote drive, promote it cleanly into the Cloud section instead of
        // showing it twice.
        volumes.retain(|v| is_cloud(v) || dedup_key(&v.mount_point) != key);
        volumes.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::mountinfo;

    #[test]
    fn linux_discovers_rclone_and_ocamlfuse_mounts() {
        let text = "\
25 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw
90 25 0:55 / /home/alice/GoogleDrive rw,nosuid,nodev - fuse.rclone gdrive: rw,user_id=1000
91 25 0:56 / /home/alice/Photos rw,nosuid,nodev - fuse.rclone gdrive:Photos rw,user_id=1000
92 25 0:57 / /home/alice/DriveFuse rw,nosuid,nodev - fuse.google-drive-ocamlfuse google-drive-ocamlfuse rw
";
        let records = mountinfo::parse(text);
        let found = discover_linux(&records);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].mount_point, PathBuf::from("/home/alice/DriveFuse"));
        assert_eq!(found[0].label, "DriveFuse");
        assert!(is_cloud(&found[0]));
        assert!(is_disconnectable(&found[0]));

        assert_eq!(
            found[1].mount_point,
            PathBuf::from("/home/alice/GoogleDrive")
        );
        assert_eq!(found[1].label, "gdrive");
        assert_eq!(found[1].fs_type.as_deref(), Some(RCLONE_FS));

        assert_eq!(found[2].mount_point, PathBuf::from("/home/alice/Photos"));
        assert_eq!(found[2].label, "gdrive — Photos");
    }

    #[test]
    fn macos_cloud_storage_labels_are_friendly() {
        assert_eq!(
            friendly_macos_cloud_label("GoogleDrive-alice@gmail.com"),
            "Google Drive (alice@gmail.com)"
        );
        assert_eq!(friendly_macos_cloud_label("GoogleDrive"), "Google Drive");
        assert_eq!(
            friendly_macos_cloud_label("OneDrive-Personal"),
            "OneDrive (Personal)"
        );
        assert_eq!(friendly_macos_cloud_label("iCloudDrive"), "iCloud Drive");
        assert_eq!(friendly_macos_cloud_label("Box-Box"), "Box");
        assert_eq!(friendly_macos_cloud_label("Dropbox"), "Dropbox");
    }

    #[test]
    fn macos_discovers_cloud_storage_entries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("GoogleDrive-alice@gmail.com")).unwrap();
        std::fs::create_dir(dir.path().join("OneDrive-Personal")).unwrap();
        std::fs::create_dir(dir.path().join(".hidden")).unwrap();
        std::fs::write(dir.path().join("plain.txt"), b"x").unwrap();

        let found = discover_cloud_storage_dir(dir.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label, "Google Drive (alice@gmail.com)");
        assert_eq!(found[1].label, "OneDrive (Personal)");
        assert!(found.iter().all(is_cloud));
        assert!(found.iter().all(|v| !is_disconnectable(v)));
    }

    #[test]
    fn windows_provider_labels_and_drivefs_mount_point() {
        assert_eq!(
            friendly_windows_provider_label(
                "OneDrive!S-1-5-21-123!Personal",
                None,
                Path::new(r"C:\Users\Alice\OneDrive")
            ),
            "OneDrive (Personal)"
        );
        assert_eq!(
            friendly_windows_provider_label(
                "GoogleDrive!S-1-5-21-123!alice@gmail.com",
                Some("Google Drive"),
                Path::new(r"G:\")
            ),
            "Google Drive"
        );
        // Indirect resource strings (`@dll,-100`) fall back to provider parsing.
        assert_eq!(
            friendly_windows_provider_label(
                "Dropbox!S-1-5-21-123!Personal",
                Some("@C:\\Program Files\\Dropbox\\res.dll,-101"),
                Path::new(r"C:\Users\Alice\Dropbox")
            ),
            "Dropbox (Personal)"
        );
        assert_eq!(parse_drivefs_mount_point("g"), Some(PathBuf::from("G:\\")));
        assert_eq!(parse_drivefs_mount_point("G:"), Some(PathBuf::from("G:\\")));
        assert_eq!(
            parse_drivefs_mount_point(r"G:\"),
            Some(PathBuf::from(r"G:\"))
        );
        assert_eq!(parse_drivefs_mount_point(""), None);
    }

    #[test]
    fn append_cloud_promotes_duplicate_drive_letter() {
        let mut volumes = vec![Volume {
            id: "G:\\".to_owned(),
            label: "G:\\".to_owned(),
            mount_point: PathBuf::from("G:\\"),
            fs_type: None,
            total_bytes: Some(100),
            free_bytes: Some(50),
            removable: false,
            uuid: None,
            source: None,
            health: None,
        }];
        let cloud = vec![cloud_volume(
            PathBuf::from("G:\\"),
            "Google Drive".to_owned(),
            CLOUD_PROVIDER,
            None,
        )];
        append_cloud(&mut volumes, cloud);
        assert_eq!(volumes.len(), 1);
        assert!(is_cloud(&volumes[0]));
        assert_eq!(volumes[0].label, "Google Drive");
    }
}
