//! Win32 drive and existing connection enumeration. Never opens a share.
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HANDLE};
use windows::Win32::NetworkManagement::WNet::{
    NET_RESOURCE_SCOPE, NETRESOURCEW, RESOURCE_CONNECTED, RESOURCE_REMEMBERED, RESOURCETYPE_DISK,
    RESOURCEUSAGE_NONE, WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW,
};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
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
