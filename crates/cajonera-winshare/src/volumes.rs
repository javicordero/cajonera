//! Win32 drive and existing connection enumeration. Never opens a share.
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HANDLE};
use windows::Win32::NetworkManagement::WNet::{
    NET_RESOURCE_SCOPE, NETRESOURCEW, RESOURCE_CONNECTED, RESOURCE_REMEMBERED, RESOURCETYPE_DISK,
    RESOURCEUSAGE_NONE, WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, GetVolumePathNameW, OPEN_EXISTING,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{IOCTL_STORAGE_GET_HOTPLUG_INFO, STORAGE_HOTPLUG_INFO};
use windows::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;
use windows::core::PCWSTR;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub removable: bool,
    pub remote: bool,
    pub total: Option<u64>,
    pub available: Option<u64>,
}
#[derive(Clone, Debug)]
pub struct Connection {
    pub local: Option<String>,
    pub remote: String,
}

fn root_wide(letter: u8) -> [u16; 4] {
    [u16::from(letter), b':' as u16, b'\\' as u16, 0]
}

/// Returns only fixed, removable and network roots from the OS drive bitmap.
pub fn drives(include_local_space: bool) -> Vec<Drive> {
    // SAFETY: this API takes no arguments and returns a drive bitmap.
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter_map(|i| {
            if mask & (1 << i) == 0 {
                return None;
            }
            let letter = b'A' + i;
            let root = root_wide(letter);
            // SAFETY: the drive root is a NUL-terminated UTF-16 string.
            let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
            if !matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_REMOTE) {
                return None;
            }
            // Only a fixed local drive root is queried for space. Never probe a
            // mapped drive, disconnected device or network connection.
            let (mut available, mut total) = (0, 0);
            let has_space = include_local_space
                && kind == DRIVE_FIXED
                && unsafe {
                    GetDiskFreeSpaceExW(
                        PCWSTR(root.as_ptr()),
                        Some(&mut available),
                        Some(&mut total),
                        None,
                    )
                    .is_ok()
                };
            Some(Drive {
                root: PathBuf::from(format!("{}:\\", letter as char)),
                removable: kind == DRIVE_REMOVABLE,
                remote: kind == DRIVE_REMOTE,
                total: has_space.then_some(total),
                available: has_space.then_some(available),
            })
        })
        .collect()
}

/// Only known fixed disks are safe for automatic background scanning.
pub fn is_fixed_drive(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return false,
    };
    let root = root_wide(letter.to_ascii_uppercase());
    // SAFETY: `root` is NUL-terminated and is never dereferenced by Rust.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
}

/// Classify a drive root without opening its filesystem. Unknown drive types
/// are treated as non-local to avoid accessing a disconnected network mapping.
pub fn is_local_drive(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return false,
    };
    let root = root_wide(letter.to_ascii_uppercase());
    // SAFETY: root is a NUL-terminated drive root.
    matches!(
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    )
}

/// Query filesystem details for an explicitly requested local drive only.
pub fn local_volume_details(path: &Path) -> Option<(String, bool)> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return None,
    };
    let root = root_wide(letter.to_ascii_uppercase());
    // SAFETY: root is NUL-terminated; buffers and flags are writable.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    if !matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE) {
        return None;
    }
    let mut flags = 0;
    let mut fs = [0u16; 128];
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            None,
            None,
            Some(&mut flags),
            Some(&mut fs),
        )
    }
    .ok()?;
    let len = fs.iter().position(|c| *c == 0).unwrap_or(fs.len());
    Some((
        String::from_utf16_lossy(&fs[..len]),
        flags & FILE_READ_ONLY_VOLUME != 0,
    ))
}

/// What tells one volume apart from another that takes its letter or mount folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeStamp {
    /// Serial number the filesystem was formatted with.
    pub serial: u32,
    pub filesystem: String,
    /// The share behind a UNC path or a mapped letter.
    pub remote: Option<String>,
}

/// The volume that holds a path, as it was when it was read.
#[derive(Clone, Debug)]
pub struct VolumeInfo {
    /// Drive root, mount folder or share root, always ending in a separator.
    pub root: PathBuf,
    pub label: String,
    pub stamp: VolumeStamp,
    /// It can go away while the computer runs: hot-pluggable, removable or remote.
    pub detachable: bool,
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn from_wide(text: &[u16]) -> String {
    let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..len])
}

/// Root of the volume that holds `path`. It resolves names only, so it works for a share
/// that does not answer.
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    let path = wide(path);
    let mut root = vec![0u16; path.len().max(260) + 1];
    // SAFETY: `path` is NUL-terminated and `root` is writable for its whole length.
    unsafe { GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root) }.ok()?;
    let root = from_wide(&root);
    (!root.is_empty()).then(|| PathBuf::from(root))
}

/// The share behind `root`, when it is a UNC path or a mapped letter.
fn remote_name(root: &Path) -> Option<String> {
    let text = root.to_string_lossy();
    let text = text.trim_end_matches('\\');
    if text.starts_with(r"\\") && !text.starts_with(r"\\?\") && !text.starts_with(r"\\.\") {
        return Some(text.to_lowercase());
    }
    active_connections().into_iter().find_map(|connection| {
        connection
            .local
            .is_some_and(|local| local.eq_ignore_ascii_case(text))
            .then(|| connection.remote.to_lowercase())
    })
}

/// Read the volume mounted at `root`. It opens the volume, so it fails when it is gone and
/// can take long on a share that does not answer: call it from a worker thread.
pub fn volume_info(root: &Path) -> Option<VolumeInfo> {
    let root_w = wide(root);
    let (mut serial, mut label, mut filesystem) = (0u32, [0u16; 261], [0u16; 261]);
    // SAFETY: the root is NUL-terminated; every output is writable.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root_w.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            Some(&mut filesystem),
        )
    }
    .ok()?;
    // SAFETY: the root is NUL-terminated.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
    let remote = if kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE {
        None
    } else {
        remote_name(root)
    };
    Some(VolumeInfo {
        root: root.to_path_buf(),
        label: from_wide(&label),
        detachable: kind != DRIVE_FIXED || remote.is_some() || is_hotplug(root),
        stamp: VolumeStamp {
            serial,
            filesystem: from_wide(&filesystem),
            remote,
        },
    })
}

/// Whether the disk behind a drive letter can be unplugged while it runs. External disks
/// report themselves as fixed drives, so their type is not enough.
fn is_hotplug(root: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = root.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let device = wide(Path::new(&format!(r"\\.\{}:", letter as char)));
    // SAFETY: the name is NUL-terminated. No access is requested, only the device handle.
    let Ok(handle) = (unsafe {
        CreateFileW(
            PCWSTR(device.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }) else {
        return false;
    };
    let mut info = STORAGE_HOTPLUG_INFO::default();
    let mut read = 0u32;
    // SAFETY: `info` is writable for the size given and `handle` was just opened.
    let asked = unsafe {
        let asked = DeviceIoControl(
            handle,
            IOCTL_STORAGE_GET_HOTPLUG_INFO,
            None,
            0,
            Some((&raw mut info).cast()),
            size_of::<STORAGE_HOTPLUG_INFO>() as u32,
            Some(&mut read),
            None,
        );
        let _ = CloseHandle(handle);
        asked
    };
    asked.is_ok() && (info.MediaRemovable || info.MediaHotplug || info.DeviceHotplug)
}

/// Volume that holds Windows itself: it cannot go away while Cajonera runs.
pub fn is_system_volume(root: &Path) -> bool {
    let strip = |path: &Path| {
        let text = path.to_string_lossy();
        text.strip_prefix(r"\\?\")
            .unwrap_or(&text)
            .to_ascii_lowercase()
    };
    std::env::var_os("SystemRoot")
        .and_then(|windows| volume_root(Path::new(&windows)))
        .is_some_and(|system| strip(&system) == strip(root))
}

/// Answer an absent disk with an error instead of a system dialog, on this thread.
pub fn quiet_device_errors() {
    // SAFETY: it only changes the error mode of the calling thread.
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
    }
}

struct Enumeration(HANDLE);
impl Drop for Enumeration {
    fn drop(&mut self) {
        unsafe {
            let _ = WNetCloseEnum(self.0);
        }
    }
}

fn enumerate(scope: NET_RESOURCE_SCOPE) -> Vec<Connection> {
    let mut handle = HANDLE::default();
    // SAFETY: output handle is writable; null container requests the specified existing scope.
    if unsafe {
        WNetOpenEnumW(
            scope,
            RESOURCETYPE_DISK,
            RESOURCEUSAGE_NONE,
            None,
            &mut handle,
        )
    }
    .0 != 0
    {
        return Vec::new();
    }
    let _guard = Enumeration(handle);
    // usize alignment is sufficient for NETRESOURCEW. Buffer size is capped.
    let mut buffer = vec![0usize; 16 * 1024 / size_of::<usize>()];
    let mut out = Vec::new();
    loop {
        let mut count = u32::MAX;
        let mut bytes = (buffer.len() * size_of::<usize>()) as u32;
        // SAFETY: the buffer is aligned and writable for `bytes`; Windows fills `count` entries.
        let status = unsafe {
            WNetEnumResourceW(handle, &mut count, buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_MORE_DATA {
            let needed = (bytes as usize).max(buffer.len() * size_of::<usize>() * 2);
            if needed > 1024 * 1024 {
                break;
            }
            buffer.resize(needed.div_ceil(size_of::<usize>()), 0);
            continue;
        }
        if status.0 != 0 {
            break;
        }
        if count as usize > buffer.len() * size_of::<usize>() / size_of::<NETRESOURCEW>() {
            break;
        }
        // SAFETY: successful enumeration provides `count` NETRESOURCEW records in the buffer;
        // embedded strings remain valid until the next enumeration call.
        let entries = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
        };
        for entry in entries {
            if entry.lpRemoteName.is_null() {
                continue;
            }
            // SAFETY: the provider returns NUL-terminated strings within its live buffer.
            let Ok(remote) = (unsafe { entry.lpRemoteName.to_string() }) else {
                continue;
            };
            let local = if entry.lpLocalName.is_null() {
                None
            } else {
                unsafe { entry.lpLocalName.to_string() }.ok()
            };
            if !remote.is_empty() {
                out.push(Connection { local, remote });
            }
        }
        if count == 0 {
            break;
        }
    }
    out
}

/// Connections active in this session, without the remembered ones that are offline.
pub(crate) fn active_connections() -> Vec<Connection> {
    enumerate(RESOURCE_CONNECTED)
}

/// Existing active and remembered connections; no discovery or reconnection.
pub fn connections() -> Vec<Connection> {
    let mut result = active_connections();
    result.extend(enumerate(RESOURCE_REMEMBERED));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_volume_is_identified_and_cannot_be_unplugged() {
        let folder = std::env::temp_dir();
        let root = volume_root(&folder).expect("volume root");
        let info = volume_info(&root).expect("volume information");
        assert_eq!(volume_info(&root).unwrap().stamp, info.stamp);
        assert!(!info.stamp.filesystem.is_empty());
        let system = std::env::var_os("SystemRoot").unwrap();
        assert!(is_system_volume(&volume_root(Path::new(&system)).unwrap()));
        assert!(
            volume_info(Path::new(
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\"
            ))
            .is_none()
        );
    }

    #[test]
    fn native_drive_enumeration_keeps_local_system_drive_and_skips_remote_space() {
        let system_root = std::env::var_os("SystemRoot").expect("Windows system root");
        let system_root = Path::new(&system_root);
        assert!(is_local_drive(system_root));
        assert!(!is_local_drive(Path::new(r"\\server\share\folder")));
        let found = drives(true);
        assert!(
            found
                .iter()
                .any(|drive| system_root.starts_with(&drive.root))
        );
        assert!(
            found
                .iter()
                .filter(|drive| drive.remote)
                .all(|drive| { drive.total.is_none() && drive.available.is_none() })
        );
        // Exercise both native enumeration scopes even on a machine without shares.
        let _ = connections();
    }
}
