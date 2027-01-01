//! Native Windows SMB connections (WNet), Credential Manager, and bounded WNet discovery.
//!
//! All `unsafe` Win32 interop for network connections is isolated here so
//! `cajonera-core` and `cajonera` remain `#![forbid(unsafe_code)]`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_NET_NAME, ERROR_BAD_NETPATH, ERROR_BAD_PROVIDER,
    ERROR_CANCELLED, ERROR_HOST_UNREACHABLE, ERROR_INVALID_PASSWORD, ERROR_LOGON_FAILURE,
    ERROR_MORE_DATA, ERROR_NETWORK_UNREACHABLE, ERROR_NO_MORE_ITEMS, ERROR_NO_NET_OR_BAD_PATH,
    ERROR_NO_NETWORK, ERROR_NOT_AUTHENTICATED, ERROR_NOT_FOUND, ERROR_SESSION_CREDENTIAL_CONFLICT,
    HANDLE, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    NET_CONNECT_FLAGS, NETRESOURCEW, RESOURCE_GLOBALNET, RESOURCETYPE_DISK,
    RESOURCEUSAGE_CONTAINER, WNetAddConnection2W, WNetCancelConnection2W, WNetCloseEnum,
    WNetEnumResourceW, WNetOpenEnumW,
};
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RegGetValueW,
};
use windows::core::{PCWSTR, PWSTR};

/// Result of attempting a Windows SMB connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WinConnectOutcome {
    /// Cajonera established a new session connection.
    Connected { path: PathBuf },
    /// The share was already connected in this Windows session; Cajonera does not own it.
    AlreadyConnected { path: PathBuf },
}

/// Structured Win32 network error without echoing credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WinNetworkError {
    AuthRequired,
    AccessDenied,
    CredentialConflict,
    Unreachable,
    Cancelled,
    NotFound,
    WebClientUnavailable,
    /// WinFsp or SSHFS-Win is not installed.
    SshfsUnavailable,
    Other(u32),
}

/// A server or container discovered via Windows WNet enumeration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinDiscoveredServer {
    pub name: String,
    pub address: String,
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn zeroize_wide(buf: &mut [u16]) {
    buf.fill(0);
}

fn map_win32_error(err: WIN32_ERROR) -> WinNetworkError {
    match err {
        ERROR_LOGON_FAILURE | ERROR_INVALID_PASSWORD | ERROR_NOT_AUTHENTICATED => {
            WinNetworkError::AuthRequired
        }
        ERROR_ACCESS_DENIED => WinNetworkError::AccessDenied,
        ERROR_SESSION_CREDENTIAL_CONFLICT => WinNetworkError::CredentialConflict,
        ERROR_BAD_NETPATH
        | ERROR_BAD_NET_NAME
        | ERROR_NETWORK_UNREACHABLE
        | ERROR_HOST_UNREACHABLE => WinNetworkError::Unreachable,
        ERROR_CANCELLED => WinNetworkError::Cancelled,
        ERROR_NOT_FOUND => WinNetworkError::NotFound,
        other => WinNetworkError::Other(other.0),
    }
}

/// Windows reports a stopped WebClient service as an unknown network name (67) or path
/// (1203), the same codes as a wrong address.
fn map_webdav_error(err: WIN32_ERROR) -> WinNetworkError {
    match err {
        ERROR_BAD_NET_NAME | ERROR_NO_NET_OR_BAD_PATH => WinNetworkError::WebClientUnavailable,
        other => map_win32_error(other),
    }
}

fn normalize_unc(unc: &str) -> String {
    unc.trim().trim_end_matches('\\').to_lowercase()
}

/// Windows lists `\\host\DavWWWRoot\path` as `\\host\path`, so both must compare equal.
fn normalize_webdav_unc(unc: &str) -> String {
    let unc = normalize_unc(unc);
    let mut parts: Vec<&str> = unc.split('\\').collect();
    // `\\host\share` splits into "", "", host, share.
    if parts.get(3) == Some(&"davwwwroot") {
        parts.remove(3);
    }
    parts.join("\\")
}

/// Connect to an explicit UNC share (`\\server\share`) without assigning a drive letter.
///
/// Respects pre-existing connections: if the share is already connected in this
/// session, returns [`WinConnectOutcome::AlreadyConnected`] without altering it.
pub fn connect_smb(
    unc: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<WinConnectOutcome, WinNetworkError> {
    connect_unc(unc, username, password).map_err(map_win32_error)
}

fn connect_unc(
    unc: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<WinConnectOutcome, WIN32_ERROR> {
    let target_norm = normalize_unc(unc);
    for existing in crate::volumes::connections() {
        if normalize_unc(&existing.remote) == target_norm {
            return Ok(WinConnectOutcome::AlreadyConnected {
                path: PathBuf::from(unc),
            });
        }
    }

    add_connection(unc, username, password, None)
}

/// Add the connection, asking only `provider` (a network provider name) when given.
fn add_connection(
    unc: &str,
    username: Option<&str>,
    password: Option<&str>,
    provider: Option<&str>,
) -> Result<WinConnectOutcome, WIN32_ERROR> {
    let mut remote_w = to_wide_nul(unc);
    let mut provider_w = provider.map(to_wide_nul);
    let user_w = username.filter(|u| !u.is_empty()).map(to_wide_nul);
    let mut pass_w = password.map(to_wide_nul);

    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpRemoteName: PWSTR(remote_w.as_mut_ptr()),
        lpProvider: provider_w
            .as_mut()
            .map_or(PWSTR::null(), |v| PWSTR(v.as_mut_ptr())),
        ..Default::default()
    };

    let user_ptr = user_w
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let pass_ptr = pass_w
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));

    // SAFETY: `resource`, `user_ptr`, and `pass_ptr` point to valid NUL-terminated UTF-16
    // buffers for the entire duration of `WNetAddConnection2W`.
    let status =
        unsafe { WNetAddConnection2W(&resource, pass_ptr, user_ptr, NET_CONNECT_FLAGS(0)) };

    if let Some(ref mut p) = pass_w {
        zeroize_wide(p);
    }

    if status.0 == 0 {
        Ok(WinConnectOutcome::Connected {
            path: PathBuf::from(unc),
        })
    } else {
        Err(status)
    }
}

/// Disconnect a UNC share previously connected by Cajonera (non-forced).
pub fn disconnect_smb(unc: &str) -> Result<(), WinNetworkError> {
    disconnect_unc(unc)
}

/// Connect to a WebDAV endpoint via Windows WebClient Mini-Redirector UNC path
/// (e.g. `\\host@SSL\DavWWWRoot\path`) without assigning a drive letter.
///
/// Respects pre-existing connections: if the endpoint is already connected in this
/// session, returns [`WinConnectOutcome::AlreadyConnected`] without altering it.
pub fn connect_webdav(
    unc: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<WinConnectOutcome, WinNetworkError> {
    let target = normalize_webdav_unc(unc);
    if crate::volumes::active_connections()
        .iter()
        .any(|existing| normalize_webdav_unc(&existing.remote) == target)
    {
        return Ok(WinConnectOutcome::AlreadyConnected {
            path: PathBuf::from(unc),
        });
    }
    connect_unc(unc, username, password).map_err(map_webdav_error)
}

/// Disconnect a WebDAV UNC connection previously created by Cajonera (non-forced).
pub fn disconnect_webdav(unc: &str) -> Result<(), WinNetworkError> {
    disconnect_unc(unc)
}

/// Read a text value below `HKEY_LOCAL_MACHINE`.
fn machine_text(key: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> Option<String> {
    let (key, name) = (to_wide_nul(key), to_wide_nul(name));
    let mut buffer = [0u16; 512];
    let mut bytes = size_of_val(&buffer) as u32;
    // SAFETY: both names are NUL-terminated UTF-16 and `bytes` is the size of `buffer`.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ | flags,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..bytes as usize / 2]);
    let text = text.trim_end_matches('\0');
    (!text.is_empty()).then(|| text.to_owned())
}

/// The name Windows gives to WinFsp's network provider, if SSHFS-Win registered the
/// service behind `class` (such as `sshfs.r`).
fn sshfs_provider(class: &str) -> Option<String> {
    machine_text(
        &format!(r"SOFTWARE\WinFsp\Services\{class}"),
        "Executable",
        RRF_SUBKEY_WOW6432KEY,
    )?;
    machine_text(
        r"SYSTEM\CurrentControlSet\Services\WinFsp.Np\NetworkProvider",
        "Name",
        REG_ROUTINE_FLAGS(0),
    )
}

/// Mount an SSHFS-Win path (`\\sshfs.r\user@host` or `\\sshfs.kr\user@host`) without a
/// drive letter.
///
/// Only WinFsp is asked: on a PC without it, Windows would look for an SMB server called
/// `sshfs.r` and could send it the password.
pub fn connect_sftp(
    unc: &str,
    password: Option<&str>,
) -> Result<WinConnectOutcome, WinNetworkError> {
    let class = unc.trim_start_matches('\\').split('\\').next();
    let provider = class
        .and_then(sshfs_provider)
        .ok_or(WinNetworkError::SshfsUnavailable)?;
    let target = normalize_unc(unc);
    if crate::volumes::active_connections()
        .iter()
        .any(|existing| normalize_unc(&existing.remote) == target)
    {
        return Ok(WinConnectOutcome::AlreadyConnected {
            path: PathBuf::from(unc),
        });
    }
    add_connection(unc, None, password, Some(&provider)).map_err(|err| match err {
        ERROR_BAD_PROVIDER => WinNetworkError::SshfsUnavailable,
        // WinFsp reports any failed mount this way.
        ERROR_NO_NETWORK => WinNetworkError::Unreachable,
        other => map_win32_error(other),
    })
}

/// Disconnect an SSHFS-Win path previously mounted by Cajonera (non-forced).
pub fn disconnect_sftp(unc: &str) -> Result<(), WinNetworkError> {
    disconnect_unc(unc.trim_end_matches('\\'))
}

fn disconnect_unc(unc: &str) -> Result<(), WinNetworkError> {
    let remote_w = to_wide_nul(unc);
    // SAFETY: `remote_w` is NUL-terminated UTF-16.
    let status =
        unsafe { WNetCancelConnection2W(PCWSTR(remote_w.as_ptr()), NET_CONNECT_FLAGS(0), false) };
    if status.0 == 0 {
        Ok(())
    } else {
        Err(map_win32_error(status))
    }
}

/// Store SMB credentials in Windows Credential Manager under `target`.
pub fn store_credential(
    target: &str,
    username: &str,
    password: &str,
) -> Result<(), WinNetworkError> {
    let mut target_w = to_wide_nul(target);
    let mut user_w = to_wide_nul(username);
    let mut pass_bytes: Vec<u8> = password.as_bytes().to_vec();

    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        CredentialBlobSize: pass_bytes.len() as u32,
        CredentialBlob: pass_bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user_w.as_mut_ptr()),
        ..Default::default()
    };

    // SAFETY: all pointers in `cred` remain valid for the duration of `CredWriteW`.
    let res = unsafe { CredWriteW(&cred, 0) };
    pass_bytes.fill(0);
    res.map_err(|e| map_win32_error(WIN32_ERROR(e.code().0 as u32)))
}

/// Read SMB credentials from Windows Credential Manager for `target`.
pub fn load_credential(target: &str) -> Result<Option<(String, String)>, WinNetworkError> {
    let target_w = to_wide_nul(target);
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `target_w` is NUL-terminated; `cred_ptr` is a valid out-pointer.
    let res = unsafe {
        CredReadW(
            PCWSTR(target_w.as_ptr()),
            CRED_TYPE_GENERIC,
            Some(0),
            &mut cred_ptr,
        )
    };
    if let Err(err) = res {
        let code = WIN32_ERROR((err.code().0 as u32) & 0xFFFF);
        if code == ERROR_NOT_FOUND {
            return Ok(None);
        }
        return Err(map_win32_error(code));
    }
    if cred_ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: `CredReadW` succeeded and returned a valid `CREDENTIALW` allocated by Windows.
    let result = unsafe {
        let cred = &*cred_ptr;
        let user = if cred.UserName.is_null() {
            String::new()
        } else {
            cred.UserName.to_string().unwrap_or_default()
        };
        let pass = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            String::new()
        } else {
            let slice =
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            String::from_utf8_lossy(slice).into_owned()
        };
        CredFree(cred_ptr.cast());
        (user, pass)
    };
    Ok(Some(result))
}

/// Delete SMB credentials from Windows Credential Manager for `target`.
pub fn delete_credential(target: &str) -> Result<(), WinNetworkError> {
    let target_w = to_wide_nul(target);
    // SAFETY: `target_w` is NUL-terminated.
    let res = unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, Some(0)) };
    match res {
        Ok(()) => Ok(()),
        Err(err) => {
            let code = WIN32_ERROR((err.code().0 as u32) & 0xFFFF);
            if code == ERROR_NOT_FOUND {
                Ok(())
            } else {
                Err(map_win32_error(code))
            }
        }
    }
}

struct EnumGuard(HANDLE);
impl Drop for EnumGuard {
    fn drop(&mut self) {
        // SAFETY: closes handle opened by `WNetOpenEnumW`.
        unsafe {
            let _ = WNetCloseEnum(self.0);
        }
    }
}

/// Bounded, cancellable Windows WNet container enumeration for SMB servers.
///
/// Never performs IP sweeps. Stops immediately if `cancel` is set.
pub fn discover_smb(cancel: &AtomicBool) -> Result<Vec<WinDiscoveredServer>, WinNetworkError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(WinNetworkError::Cancelled);
    }
    let mut seen = BTreeSet::new();
    let mut results = Vec::new();
    enum_containers(None, 0, cancel, &mut seen, &mut results)?;
    Ok(results)
}

fn enum_containers(
    parent: Option<&NETRESOURCEW>,
    depth: u8,
    cancel: &AtomicBool,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<WinDiscoveredServer>,
) -> Result<(), WinNetworkError> {
    if depth > 2 || out.len() >= 64 {
        return Ok(());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(WinNetworkError::Cancelled);
    }
    let mut handle = HANDLE::default();
    let parent_ptr = parent.map(|p| p as *const NETRESOURCEW);
    // SAFETY: `parent_ptr` is either null or points to a valid `NETRESOURCEW` for this call.
    let status = unsafe {
        WNetOpenEnumW(
            RESOURCE_GLOBALNET,
            RESOURCETYPE_DISK,
            RESOURCEUSAGE_CONTAINER,
            parent_ptr,
            &mut handle,
        )
    };
    if status.0 != 0 {
        return Ok(());
    }
    let _guard = EnumGuard(handle);
    let mut buffer = vec![0usize; 16 * 1024 / size_of::<usize>()];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(WinNetworkError::Cancelled);
        }
        let mut count = u32::MAX;
        let mut bytes = (buffer.len() * size_of::<usize>()) as u32;
        // SAFETY: buffer is aligned and writable for `bytes`.
        let st = unsafe {
            WNetEnumResourceW(handle, &mut count, buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if st == ERROR_NO_MORE_ITEMS {
            break;
        }
        if st == ERROR_MORE_DATA {
            let needed = (bytes as usize).max(buffer.len() * size_of::<usize>() * 2);
            if needed > 512 * 1024 {
                break;
            }
            buffer.resize(needed.div_ceil(size_of::<usize>()), 0);
            continue;
        }
        if st.0 != 0 || count == 0 {
            break;
        }
        if count as usize > buffer.len() * size_of::<usize>() / size_of::<NETRESOURCEW>() {
            break;
        }
        // SAFETY: `count` valid `NETRESOURCEW` entries were written into `buffer`.
        let entries = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(WinNetworkError::Cancelled);
            }
            if !entry.lpRemoteName.is_null()
                && let Ok(remote) = unsafe { entry.lpRemoteName.to_string() }
                && let Some(host) = remote.strip_prefix("\\\\")
                && !host.is_empty()
                && !host.contains('\\')
            {
                let key = host.to_lowercase();
                if seen.insert(key) {
                    out.push(WinDiscoveredServer {
                        name: host.to_owned(),
                        address: host.to_owned(),
                    });
                }
                continue;
            }
            if depth < 2 && (entry.dwUsage & RESOURCEUSAGE_CONTAINER.0) != 0 {
                enum_containers(Some(entry), depth + 1, cancel, seen, out)?;
            }
        }
    }
    Ok(())
}

/// Enumerate visible disk shares using the current Windows session.
pub fn disk_shares(host: &str, cancel: &AtomicBool) -> Result<Vec<String>, WinNetworkError> {
    use windows::Win32::{
        NetworkManagement::NetManagement::NetApiBufferFree,
        Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE},
    };
    let server = to_wide_nul(&format!(r"\\{host}"));
    let mut resume = 0;
    let mut shares = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(WinNetworkError::Cancelled);
        }
        let mut ptr = std::ptr::null_mut();
        let (mut count, mut total) = (0, 0);
        // SAFETY: NUL-terminated server and valid out parameters. Level 1 returns SHARE_INFO_1.
        let status = WIN32_ERROR(unsafe {
            NetShareEnum(
                PCWSTR(server.as_ptr()),
                1,
                &mut ptr,
                65536,
                &mut count,
                &mut total,
                Some(&mut resume),
            )
        });
        if !ptr.is_null() {
            if status.0 == 0 || status == ERROR_MORE_DATA {
                // SAFETY: Windows owns count initialized records until NetApiBufferFree.
                for entry in unsafe {
                    std::slice::from_raw_parts(ptr.cast::<SHARE_INFO_1>(), count as usize)
                } {
                    if entry.shi1_type == STYPE_DISKTREE && !entry.shi1_netname.is_null()
                        // SAFETY: the name is NUL-terminated and the buffer is still live.
                        && let Ok(name) = unsafe { entry.shi1_netname.to_string() }
                    {
                        shares.push(name);
                    }
                }
            }
            // SAFETY: release exactly once, including partial pages.
            unsafe {
                NetApiBufferFree(Some(ptr.cast()));
            }
        }
        if status.0 == 0 || shares.len() >= 512 {
            return Ok(shares);
        }
        if status != ERROR_MORE_DATA || count == 0 {
            return Err(map_win32_error(status));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_round_trip_and_cleanup() {
        let target = format!("cajonera:test:smb:{}/share", std::process::id());
        store_credential(&target, "testuser", "s3cr3t-pass").expect("store credential");
        let loaded = load_credential(&target)
            .expect("load credential")
            .expect("credential must exist");
        assert_eq!(loaded, ("testuser".to_owned(), "s3cr3t-pass".to_owned()));
        delete_credential(&target).expect("delete credential");
        assert!(
            load_credential(&target)
                .expect("load after delete")
                .is_none()
        );
    }

    #[test]
    fn unknown_name_points_to_webclient_only_for_webdav() {
        for code in [ERROR_BAD_NET_NAME, ERROR_NO_NET_OR_BAD_PATH] {
            assert_eq!(
                map_webdav_error(code),
                WinNetworkError::WebClientUnavailable
            );
        }
        assert_eq!(
            map_win32_error(ERROR_BAD_NET_NAME),
            WinNetworkError::Unreachable
        );
        assert_eq!(
            map_webdav_error(ERROR_NOT_AUTHENTICATED),
            WinNetworkError::AuthRequired
        );
    }

    #[test]
    fn webdav_paths_match_the_names_windows_lists() {
        for (ours, listed) in [
            (
                r"\\nas@8080\DavWWWRoot\dav\My Files",
                r"\\nas@8080\dav\My Files",
            ),
            (r"\\nas@SSL\DavWWWRoot", r"\\nas@SSL\DavWWWRoot\"),
        ] {
            assert_eq!(normalize_webdav_unc(ours), normalize_webdav_unc(listed));
        }
        for other in [
            r"\\nas@8080\dav",
            r"\\nas\dav\files",
            r"\\nas@8080\dav\DavWWWRoot\files",
        ] {
            assert_ne!(
                normalize_webdav_unc(r"\\nas@8080\DavWWWRoot\dav\files"),
                normalize_webdav_unc(other)
            );
        }
    }

    #[test]
    fn discover_respects_immediate_cancellation() {
        let cancel = AtomicBool::new(true);
        assert_eq!(discover_smb(&cancel), Err(WinNetworkError::Cancelled));
    }

    #[test]
    fn machine_text_reads_only_existing_text_values() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let none = REG_ROUTINE_FLAGS(0);
        assert!(machine_text(key, "ProductName", none).is_some_and(|v| v.contains("Windows")));
        assert_eq!(machine_text(key, "CajoneraMissing", none), None);
        assert_eq!(sshfs_provider("cajonera-missing"), None);
    }
}
