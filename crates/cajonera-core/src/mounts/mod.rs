//! Volume snapshot and hotplug integration.
//!
//! On Linux the list comes from `/proc/self/mountinfo` (the truth about what is
//! mounted) and is enriched with `statvfs` for safely identified local mounts.
//! Network mounts and automounts are never probed for capacity. Pseudo
//! filesystems and system tmpfs are filtered out per features §1.1.
//!
//! udisks2 integration (signals, unmount, eject) lives in [`udisks2`] and is only
//! compiled on Linux; the stubs here return [`MountError::UdisksUnavailable`].

pub mod cloud;
pub mod mountinfo;
pub mod network;
mod place;
pub mod smart;

#[cfg(target_os = "linux")]
pub mod udisks2;

use std::path::{Path, PathBuf};

use crate::events::Volume;
use mountinfo::{MountRecord, USER_MEDIA_DIRS};
#[cfg(test)]
pub(crate) use place::simulated;
pub use place::{Place, Presence, volume_holds};

/// Errors from mount/volume actions.
#[derive(Debug, thiserror::Error)]
pub enum MountError {
    #[error("udisks2 is not available on this system")]
    UdisksUnavailable,
    #[error("not a block-device mount: {0}")]
    NotABlockDevice(PathBuf),
    #[error("udisks2/dbus error: {0}")]
    Dbus(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl MountError {
    /// Whether the disk stays mounted because something on it is open.
    pub fn is_busy(&self) -> bool {
        match self {
            // udisks2 has an error of its own for it, but ejecting reports a general one.
            Self::Dbus(message) => {
                message.contains("DeviceBusy") || message.contains("target is busy")
            }
            _ => false,
        }
    }
}

/// Capacity and removability for one mount point, from `sysinfo` or `statvfs`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskSpace {
    pub mount_point: PathBuf,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
    pub fs_type: Option<String>,
}

/// Whether `path` resides on a local filesystem safe for speculative scanning
/// or read-ahead (rejects network mounts on Linux and UNC shares on Windows).
///
/// Blocking on Linux (reads `/proc/self/mountinfo`): call from a worker thread.
#[cfg(target_os = "linux")]
pub fn is_local_filesystem(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    mountinfo::is_local_mount(path, &mounts)
}

/// Whether `path` resides on a local filesystem safe for speculative scanning
/// or read-ahead (rejects network mounts on Linux and UNC shares on Windows).
#[cfg(windows)]
pub fn is_local_filesystem(path: &Path) -> bool {
    path.is_absolute() && cajonera_winshare::volumes::is_fixed_drive(path)
}

/// Whether `path` resides on a local filesystem safe for speculative scanning
/// or read-ahead (rejects network mounts on Linux and UNC shares on Windows).
#[cfg(not(any(target_os = "linux", windows)))]
pub fn is_local_filesystem(path: &Path) -> bool {
    path.is_absolute()
}

/// Whether accessing a saved path could activate a network mount. This is a
/// metadata-only classification and never opens the path itself.
#[cfg(target_os = "linux")]
pub fn is_network_or_automount(path: &Path) -> bool {
    if !path.is_absolute() {
        return true;
    }
    let Ok(data) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return true;
    };
    mountinfo::is_network_or_automount(path, &data)
}

/// Network, UNC, disconnected and unknown roots are deferred on Windows.
#[cfg(windows)]
pub fn is_network_or_automount(path: &Path) -> bool {
    !path.is_absolute() || !cajonera_winshare::volumes::is_local_drive(path)
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn is_network_or_automount(_path: &Path) -> bool {
    false
}

/// Whether `path` is on a network filesystem, where change notifications are unreliable.
/// Local FUSE filesystems such as encrypted vaults are not.
///
/// Blocking on Linux (reads `/proc/self/mountinfo`): call from a worker thread.
#[cfg(target_os = "linux")]
pub fn is_network_filesystem(path: &Path) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .is_ok_and(|mounts| mountinfo::is_network_mount(path, &mounts))
}

/// Whether `path` is on a network filesystem, where change notifications are unreliable.
#[cfg(not(target_os = "linux"))]
pub fn is_network_filesystem(path: &Path) -> bool {
    is_network_or_automount(path)
}

/// Snapshot of the user-facing mounted volumes, ready for `UiEvent::VolumesChanged`.
///
/// Blocking (reads the mount table and stats local disks): call it from a worker
/// and publish the result as an event.
pub fn snapshot() -> Vec<Volume> {
    #[cfg(not(any(target_os = "linux", windows)))]
    let disks = disk_spaces();
    #[cfg(target_os = "linux")]
    {
        let mounts = read_mountinfo();
        if mounts.is_empty() {
            // Without the mount table we cannot distinguish local paths from
            // automounts or unavailable network filesystems safely.
            vec![Volume {
                id: "/".to_owned(),
                label: "Filesystem".to_owned(),
                mount_point: PathBuf::from("/"),
                fs_type: None,
                total_bytes: None,
                free_bytes: None,
                removable: false,
                uuid: None,
                source: None,
                health: None,
            }]
        } else {
            let records = mountinfo::user_facing_mounts(&mounts);
            let mut volumes = volumes_from_mounts(&records, &[], label_for, uuid_for);
            for (volume, record) in volumes.iter_mut().zip(records.iter()) {
                volume.removable |= is_removable_device(&record.device);
            }
            fill_missing_capacity(&mut volumes, &mounts);
            volumes.extend(network::discover_linux(&mounts));
            cloud::append_cloud(&mut volumes, cloud::discover_linux(&mounts));
            cloud::append_cloud(&mut volumes, crate::network::rclone::active_mounts());
            volumes
        }
    }
    #[cfg(windows)]
    {
        let mut volumes = windows_local_snapshot();
        network::append_network(&mut volumes, &windows_network_snapshot());
        cloud::append_cloud(&mut volumes, cloud::discover_windows());
        cloud::append_cloud(&mut volumes, crate::network::rclone::active_mounts());
        volumes
    }
    #[cfg(target_os = "macos")]
    {
        let mut volumes = mac_volumes(&disks);
        cloud::append_cloud(&mut volumes, cloud::discover_macos());
        cloud::append_cloud(&mut volumes, crate::network::rclone::active_mounts());
        volumes
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        volumes_from_disks(&disks)
    }
}

#[cfg(any(test, target_os = "macos"))]
fn mac_volumes(disks: &[DiskSpace]) -> Vec<Volume> {
    // APFS exposes auxiliary mounts for Data, VM and Preboot. Show the startup
    // volume once and the user-visible volumes mounted directly below /Volumes.
    let mut volumes = volumes_from_disks(disks);
    volumes.retain(|v| {
        v.mount_point == Path::new("/") || v.mount_point.parent() == Some(Path::new("/Volumes"))
    });
    for volume in &mut volumes {
        if let Some(name) = volume.mount_point.file_name() {
            volume.label = name.to_string_lossy().into_owned();
        }
    }
    volumes
}

/// Merge already-filtered mount records with disk capacity information.
///
/// `label` lets the caller resolve a human-readable label (e.g. from
/// `/dev/disk/by-label`); returning `None` falls back to the device or mount point
/// name. Removable is true when sysinfo says so or the mount lives under a media
/// directory (`/mnt`, `/media`, `/run/media`).
pub fn volumes_from_mounts<F, G>(
    mounts: &[&MountRecord],
    disks: &[DiskSpace],
    mut label: F,
    mut uuid: G,
) -> Vec<Volume>
where
    F: FnMut(&MountRecord) -> Option<String>,
    G: FnMut(&MountRecord) -> Option<String>,
{
    mounts
        .iter()
        .map(|record| {
            let disk = disks
                .iter()
                .find(|disk| disk.mount_point == record.mount_point);
            let removable = disk.is_some_and(|disk| disk.removable)
                || mountinfo::under(&record.mount_point, USER_MEDIA_DIRS);
            Volume {
                id: record.mount_point.to_string_lossy().into_owned(),
                label: label(record).unwrap_or_else(|| default_label(record)),
                mount_point: record.mount_point.clone(),
                fs_type: Some(record.fs_type.clone()),
                total_bytes: disk.map(|disk| disk.total),
                free_bytes: disk.map(|disk| disk.available),
                removable,
                uuid: uuid(record),
                source: record
                    .source
                    .starts_with("/dev/")
                    .then(|| PathBuf::from(&record.source)),
                health: None,
            }
        })
        .collect()
}

/// Volume list from sysinfo disks on platforms other than Linux.
pub fn volumes_from_disks(disks: &[DiskSpace]) -> Vec<Volume> {
    disks
        .iter()
        .map(|disk| {
            let is_net = disk
                .fs_type
                .as_deref()
                .is_some_and(network::is_network_type);
            Volume {
                id: disk.mount_point.to_string_lossy().into_owned(),
                label: disk.mount_point.to_string_lossy().into_owned(),
                mount_point: disk.mount_point.clone(),
                fs_type: disk.fs_type.clone(),
                total_bytes: (!is_net).then_some(disk.total),
                free_bytes: (!is_net).then_some(disk.available),
                removable: !is_net && disk.removable,
                uuid: None,
                source: None,
                health: None,
            }
        })
        .collect()
}

fn default_label(record: &MountRecord) -> String {
    if record.mount_point == Path::new("/") {
        return "Filesystem".to_owned();
    }
    if record.source.starts_with("/dev/")
        && let Some(name) = Path::new(&record.source).file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    record
        .mount_point
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| record.mount_point.to_string_lossy().into_owned())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn disk_spaces() -> Vec<DiskSpace> {
    let disks = match sysinfo::Disks::new_with_refreshed_list() {
        Ok(disks) => disks,
        Err(error) => {
            tracing::warn!(%error, "could not enumerate disks");
            return Vec::new();
        }
    };
    disks
        .iter()
        .map(|disk| {
            let fs = disk.file_system().to_string_lossy().into_owned();
            DiskSpace {
                mount_point: disk.mount_point().to_path_buf(),
                total: disk.total_space(),
                available: disk.available_space(),
                removable: disk.is_removable(),
                fs_type: (!fs.is_empty()).then_some(fs),
            }
        })
        .collect()
}

#[cfg(windows)]
pub fn windows_local_snapshot() -> Vec<Volume> {
    cajonera_winshare::volumes::drives(true)
        .into_iter()
        .filter(|d| !d.remote)
        .map(|d| Volume {
            id: d.root.to_string_lossy().into_owned(),
            label: d.root.to_string_lossy().into_owned(),
            mount_point: d.root,
            fs_type: None,
            total_bytes: d.total,
            free_bytes: d.available,
            removable: d.removable,
            uuid: None,
            source: None,
            health: None,
        })
        .collect()
}

#[cfg(windows)]
pub fn windows_network_snapshot() -> Vec<Volume> {
    let drives = cajonera_winshare::volumes::drives(false)
        .into_iter()
        .filter(|d| d.remote)
        .map(|d| d.root.to_string_lossy().into_owned())
        .collect();
    let connections = cajonera_winshare::volumes::connections()
        .into_iter()
        .map(|c| (c.local, c.remote))
        .collect();
    network::windows_locations(drives, connections)
}

#[cfg(target_os = "linux")]
fn read_mountinfo() -> Vec<MountRecord> {
    match std::fs::read("/proc/self/mountinfo") {
        // Lossy on purpose: one non-UTF-8 mount point must not hide every volume.
        Ok(bytes) => mountinfo::parse(&String::from_utf8_lossy(&bytes)),
        Err(error) => {
            tracing::warn!(%error, "could not read /proc/self/mountinfo");
            Vec::new()
        }
    }
}

#[cfg(target_os = "linux")]
fn label_for(record: &MountRecord) -> Option<String> {
    disk_link_name(record, "/dev/disk/by-label")
}

#[cfg(target_os = "linux")]
fn uuid_for(record: &MountRecord) -> Option<String> {
    disk_link_name(record, "/dev/disk/by-uuid")
}

/// The `/dev/disk/by-*` symlink name pointing at `record`'s source device.
#[cfg(target_os = "linux")]
fn disk_link_name(record: &MountRecord, dir: &str) -> Option<String> {
    if !record.source.starts_with("/dev/") {
        return None;
    }
    let source = std::fs::canonicalize(&record.source).ok()?;
    let links = std::fs::read_dir(dir).ok()?;
    for entry in links.flatten() {
        if std::fs::canonicalize(entry.path()).ok().as_deref() == Some(source.as_path()) {
            return entry.file_name().to_str().map(str::to_owned);
        }
    }
    None
}

/// Consult sysfs only; never resolve or open a mounted filesystem for this.
#[cfg(target_os = "linux")]
fn is_removable_device(device: &str) -> bool {
    if !device.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return false;
    }
    std::fs::canonicalize(Path::new("/sys/dev/block").join(device))
        .is_ok_and(|path| sysfs_says(&path, "removable", "1"))
}

/// Whether a disk or anything it hangs from has this value in its sysfs file `name`.
#[cfg(target_os = "linux")]
fn sysfs_says(device: &Path, name: &str, wanted: &str) -> bool {
    device
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with("/sys/devices"))
        .any(|ancestor| {
            std::fs::read_to_string(ancestor.join(name)).is_ok_and(|value| value.trim() == wanted)
        })
}

/// Whether the disk behind a sysfs entry can be unplugged: removable media, a memory card, or
/// a USB or FireWire disk, which does not call itself removable.
#[cfg(target_os = "linux")]
fn is_external_device(device: &Path) -> bool {
    std::fs::canonicalize(device).is_ok_and(|path| {
        sysfs_says(&path, "removable", "1")
            // An eMMC chip is soldered; a card says SD.
            || sysfs_says(&path, "type", "SD")
            || path.components().any(|part| {
                let part = part.as_os_str().to_string_lossy();
                part.starts_with("usb") || part.starts_with("fw")
            })
    })
}

#[cfg(target_os = "linux")]
fn may_probe_capacity(path: &Path, mounts: &[MountRecord]) -> bool {
    !mounts.iter().any(|record| {
        path.starts_with(&record.mount_point)
            && (record.fs_type == "autofs"
                || mountinfo::classify(record) == mountinfo::MountClass::NetworkShare)
    })
}

#[cfg(target_os = "linux")]
fn fill_missing_capacity(volumes: &mut [Volume], mounts: &[MountRecord]) {
    for volume in volumes {
        // Never traverse a network mount or an autofs ancestor during discovery.
        if volume.total_bytes.is_some() || !may_probe_capacity(&volume.mount_point, mounts) {
            continue;
        }
        if let Ok(stat) = rustix::fs::statvfs(volume.mount_point.as_path()) {
            let unit = if stat.f_frsize > 0 {
                stat.f_frsize
            } else {
                stat.f_bsize
            };
            volume.total_bytes = Some(stat.f_blocks.saturating_mul(unit));
            volume.free_bytes = Some(stat.f_bavail.saturating_mul(unit));
        }
    }
}
// --- udisks2 boundary -------------------------------------------------------

/// Whether udisks2 is reachable on the system bus (never assumed).
#[cfg(target_os = "linux")]
pub use udisks2::{
    Listener as Udisks2Listener, available as udisks2_available, eject,
    enrich_volumes_health as enrich_health, mount, spawn_listener, unmount,
};

/// Enrich volumes with SMART disk health (no-op on platforms without udisks2).
#[cfg(not(target_os = "linux"))]
pub fn enrich_health(_volumes: &mut [Volume]) -> bool {
    false
}

/// Handle of a running udisks2 signal listener (non-Linux stub).
#[cfg(not(target_os = "linux"))]
pub struct Udisks2Listener;

#[cfg(not(target_os = "linux"))]
impl Udisks2Listener {
    /// Ask the listener thread to stop.
    pub fn stop(&self) {}
}

/// udisks2 is a Linux daemon.
#[cfg(not(target_os = "linux"))]
pub fn udisks2_available() -> bool {
    false
}

/// Spawn the udisks2 listener (no-op without udisks2).
#[cfg(not(target_os = "linux"))]
pub fn spawn_listener(_tx: crossbeam_channel::Sender<()>) -> Option<Udisks2Listener> {
    None
}

/// Ask udisks2 to mount `device` (requires caller confirmation in the UI).
#[cfg(not(target_os = "linux"))]
pub fn mount(_device: &str) -> Result<(), MountError> {
    Err(MountError::UdisksUnavailable)
}

/// Ask udisks2 to unmount `mount_point` (requires caller confirmation in the UI).
#[cfg(not(target_os = "linux"))]
pub fn unmount(_mount_point: &Path) -> Result<(), MountError> {
    Err(MountError::UdisksUnavailable)
}

/// Ask udisks2 to eject `device` (requires caller confirmation in the UI).
#[cfg(not(target_os = "linux"))]
pub fn eject(_device: &str) -> Result<(), MountError> {
    Err(MountError::UdisksUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(text: &str) -> Vec<MountRecord> {
        mountinfo::parse(text)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn capacity_probe_rejects_network_and_automount_ancestors() {
        let mounts = records(
            "1 1 8:1 / / rw - ext4 /dev/sda1 rw\n\
             2 1 0:2 / /mnt/auto rw - autofs systemd rw\n\
             3 2 0:3 / /mnt/auto/share rw - cifs //server/share rw\n",
        );
        assert!(may_probe_capacity(Path::new("/"), &mounts));
        assert!(!may_probe_capacity(Path::new("/mnt/auto"), &mounts));
        assert!(!may_probe_capacity(Path::new("/mnt/auto/share"), &mounts));
    }

    #[test]
    fn merges_capacity_and_labels() {
        let mounts = records(
            "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
             30 22 8:17 / /run/media/me/USB rw - vfat /dev/sdb1 rw\n\
             29 22 0:10 / /run/media/me/TMP rw - tmpfs tmpfs rw\n",
        );
        let refs = mountinfo::user_facing_mounts(&mounts);
        let disks = vec![
            DiskSpace {
                mount_point: "/".into(),
                total: 500,
                available: 100,
                removable: false,
                fs_type: None,
            },
            DiskSpace {
                mount_point: "/run/media/me/USB".into(),
                total: 64,
                available: 32,
                removable: true,
                fs_type: None,
            },
        ];
        let volumes = volumes_from_mounts(
            &refs,
            &disks,
            |record| (record.source == "/dev/sdb1").then(|| "KINGSTON".to_owned()),
            |record| (record.source == "/dev/sdb1").then(|| "AB12-CD34".to_owned()),
        );

        assert_eq!(volumes.len(), 3);
        let root = &volumes[0];
        assert_eq!(root.mount_point, Path::new("/"));
        assert_eq!(root.label, "Filesystem");
        assert_eq!(root.fs_type.as_deref(), Some("ext4"));
        assert_eq!((root.total_bytes, root.free_bytes), (Some(500), Some(100)));
        assert!(!root.removable);

        let usb = volumes
            .iter()
            .find(|v| v.mount_point == Path::new("/run/media/me/USB"))
            .unwrap();
        assert_eq!(usb.label, "KINGSTON");
        assert_eq!(usb.uuid.as_deref(), Some("AB12-CD34"));
        assert_eq!(usb.source.as_deref(), Some(Path::new("/dev/sdb1")));
        assert_eq!(root.uuid, None);
        assert_eq!((usb.total_bytes, usb.free_bytes), (Some(64), Some(32)));
        assert!(usb.removable);

        // No sysinfo entry: capacity unknown, but the media path still marks it removable.
        let tmp = volumes
            .iter()
            .find(|v| v.mount_point == Path::new("/run/media/me/TMP"))
            .unwrap();
        assert_eq!(tmp.total_bytes, None);
        assert!(tmp.removable);
        assert_eq!(tmp.uuid, None);
        assert_eq!(tmp.fs_type.as_deref(), Some("tmpfs"));
    }

    #[test]
    fn default_labels_use_device_then_mount_point() {
        let mounts = records(
            "1 1 8:1 / /mnt/data rw - ext4 /dev/sdc1 rw\n\
             2 1 0:2 / /mnt/plain rw - tmpfs tmpfs rw\n",
        );
        let refs = mountinfo::user_facing_mounts(&mounts);
        let volumes = volumes_from_mounts(&refs, &[], |_| None, |_| None);
        assert_eq!(volumes[0].label, "sdc1");
        assert_eq!(volumes[1].label, "plain");
    }

    #[test]
    fn mac_sidebar_excludes_auxiliary_mounts() {
        let disks = [
            "/",
            "/System/Volumes/Data",
            "/Volumes/My Drive",
            "/Volumes/My Drive/nested",
        ]
        .map(|path| DiskSpace {
            mount_point: path.into(),
            ..Default::default()
        });
        let volumes = mac_volumes(&disks);
        assert_eq!(volumes.len(), 2);
        assert_eq!(volumes[0].mount_point, Path::new("/"));
        assert_eq!(volumes[1].label, "My Drive");
        assert_eq!(volumes[1].id, "/Volumes/My Drive");
    }

    #[test]
    fn mac_sidebar_classifies_network_volumes() {
        let disks = [
            DiskSpace {
                mount_point: "/".into(),
                total: 500,
                available: 200,
                removable: false,
                fs_type: Some("apfs".into()),
            },
            DiskSpace {
                mount_point: "/Volumes/Shared".into(),
                total: 1000,
                available: 500,
                removable: true,
                fs_type: Some("smbfs".into()),
            },
        ];
        let volumes = mac_volumes(&disks);
        assert_eq!(volumes.len(), 2);
        assert!(!network::is_network(&volumes[0]));
        assert!(network::is_network(&volumes[1]));
        assert_eq!(volumes[1].label, "Shared");
        assert_eq!(
            (volumes[1].total_bytes, volumes[1].free_bytes),
            (None, None)
        );
        assert!(!volumes[1].removable);
    }

    #[test]
    fn windows_style_drive_list_from_disks() {
        let disks = vec![
            DiskSpace {
                mount_point: "C:\\".into(),
                total: 1000,
                available: 400,
                removable: false,
                fs_type: None,
            },
            DiskSpace {
                mount_point: "D:\\".into(),
                total: 2000,
                available: 1500,
                removable: true,
                fs_type: None,
            },
        ];
        let volumes = volumes_from_disks(&disks);
        assert_eq!(volumes.len(), 2);
        assert_eq!(volumes[0].mount_point, Path::new("C:\\"));
        assert_eq!(volumes[1].total_bytes, Some(2000));
        assert!(volumes[1].removable);
    }

    #[cfg(windows)]
    #[test]
    fn unc_network_paths_are_rejected_on_windows() {
        assert!(!is_local_filesystem(Path::new(r"\\server\share\photos")));
        assert!(!is_local_filesystem(Path::new("relative\\path")));
        assert!(is_local_filesystem(Path::new(r"C:\Users\test\Pictures")));
    }
}
