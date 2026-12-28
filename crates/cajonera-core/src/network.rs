//! SMB network connections, native authentication, discovery, and saved connections.
//!
//! - Address parsing (`SmbShare`) never performs I/O and rejects embedded credentials.
//! - Native backends delegate to Windows WNet/Credential Manager (`cajonera-winshare`)
//!   or Linux GIO/GVfs and Secret Service (`secret-tool`), never storing secrets in
//!   plaintext files, command arguments, or logs.
//! - Saved connections store only metadata (server, share, label, optional username,
//!   and whether credentials are stored in the OS keyring), never passwords.
//! - Discovery is explicit, user-initiated, cancellable, and never runs automatically
//!   or against the user's LAN in tests.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::config::{PersistError, atomic_write};

/// A server and share supplied explicitly by the user.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct SmbShare {
    server: String,
    share: String,
}

impl SmbShare {
    /// Accept a UNC address or an SMB URL naming exactly one share.
    /// Credentials and additional path components are rejected. URL-encoded
    /// share names and a trailing separator are accepted.
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        let is_url = input
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("smb://"));
        let parts = if is_url {
            let rest = &input[6..];
            if rest.contains('\\') {
                return None;
            }
            rest.trim_end_matches('/').split('/').collect::<Vec<_>>()
        } else {
            let rest = input.strip_prefix("\\\\")?;
            if rest.contains('/') {
                return None;
            }
            rest.trim_end_matches('\\').split('\\').collect::<Vec<_>>()
        };
        if parts.len() != 2 {
            return None;
        }
        let server = parts[0];
        if server.is_empty()
            || server.chars().any(|c| {
                c.is_whitespace()
                    || c.is_control()
                    || matches!(c, '@' | ':' | '%' | '*' | '?' | '#' | '"' | '<' | '>' | '|')
            })
            || server == "."
            || server == ".."
        {
            return None;
        }
        let share = if is_url {
            decode_share(parts[1])?
        } else {
            parts[1].to_owned()
        };
        if share.is_empty()
            || share == "."
            || share == ".."
            || share.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' | ':')
            })
        {
            return None;
        }
        Some(Self {
            server: server.to_owned(),
            share,
        })
    }

    /// Construct from already-validated server and share parts.
    pub fn from_parts(server: &str, share: &str) -> Option<Self> {
        Self::parse(&format!("\\\\{}\\{}", server.trim(), share.trim()))
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn share(&self) -> &str {
        &self.share
    }

    /// Canonical Windows UNC path (`\\server\share`).
    pub fn unc_path(&self) -> String {
        format!("\\\\{}\\{}", self.server, self.share)
    }

    /// Canonical `smb://server/share` URI with percent-encoded share name.
    pub fn smb_uri(&self) -> String {
        format!("smb://{}/{}", self.server, encode_share(&self.share))
    }

    /// Stable, case-insensitive key for deduplication and credential lookup.
    pub fn key(&self) -> String {
        format!(
            "{}/{}",
            self.server.to_ascii_lowercase(),
            self.share.to_ascii_lowercase()
        )
    }

    /// Target identifier used in the OS credential store.
    pub fn credential_target(&self) -> String {
        format!("cajonera:smb:{}", self.key())
    }
}

fn encode_share(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn decode_share(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            if matches!(bytes[i], b'?' | b'#') {
                return None;
            }
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// Optional credentials supplied for an SMB connection.
///
/// `Debug` redacts the password so it cannot leak into logs or diagnostics.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Credentials {
    pub username: Option<String>,
    pub password: Option<String>,
    /// Explicit user consent to store credentials in the OS keyring.
    pub remember: bool,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("remember", &self.remember)
            .finish()
    }
}

/// Structured error for SMB connection, authentication, and discovery operations.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetworkError {
    #[error("invalid SMB address; use \\\\server\\share or smb://server/share")]
    InvalidAddress,
    #[error("authentication required or invalid credentials")]
    AuthRequired,
    #[error("access denied by the remote server")]
    AccessDenied,
    #[error("Windows session credential conflict with an existing connection to this server")]
    CredentialConflict,
    #[error("server or share is unreachable")]
    Unreachable,
    #[error("operation cancelled")]
    Cancelled,
    #[error("native network backend unavailable: {0}")]
    BackendUnavailable(String),
    #[error("mounted without a local filesystem path: {0}")]
    NoLocalPath(String),
    #[error("secure credential storage unavailable: {0}")]
    CredentialStoreUnavailable(String),
    #[error("cannot disconnect a pre-existing system connection not owned by Cajonera")]
    NotOwned,
    #[error("network operation failed: {0}")]
    Io(String),
}

/// Outcome of a successful SMB connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionOutcome {
    pub share: SmbShare,
    pub mount_path: PathBuf,
    /// True if Cajonera created this connection (and may disconnect it later).
    /// False if it was already connected in the OS session.
    pub owned: bool,
}

/// A device discovered on the local network via native discovery services.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub name: String,
    pub address: String,
    pub port: Option<u16>,
}

/// Abstraction over platform SMB connection and credential storage.
pub trait NetworkBackend: Send + Sync {
    fn connect(
        &self,
        share: &SmbShare,
        credentials: Option<&Credentials>,
        cancel: &AtomicBool,
    ) -> Result<ConnectionOutcome, NetworkError>;

    fn disconnect(&self, share: &SmbShare, mount_path: &Path) -> Result<(), NetworkError>;

    fn load_credentials(&self, share: &SmbShare) -> Result<Option<(String, String)>, NetworkError>;

    fn store_credentials(
        &self,
        share: &SmbShare,
        username: &str,
        password: &str,
    ) -> Result<(), NetworkError>;

    fn delete_credentials(&self, share: &SmbShare) -> Result<(), NetworkError>;
}

/// Abstraction over user-initiated, cancellable native SMB discovery.
pub trait DiscoveryProvider: Send + Sync {
    fn discover(&self, cancel: &AtomicBool) -> Result<Vec<DiscoveredDevice>, NetworkError>;
}

/// Native platform SMB backend (Windows WNet/Credential Manager, Linux GIO/GVfs/Secret Service).
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeNetworkBackend;

/// Native platform SMB discovery provider (Windows WNet, Linux Avahi DNS-SD).
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeDiscoveryProvider;

#[cfg(windows)]
mod platform {
    use super::*;
    use cajonera_winshare::network::{self as win_net, WinConnectOutcome, WinNetworkError};
    use std::sync::atomic::Ordering;

    fn map_err(err: WinNetworkError) -> NetworkError {
        match err {
            WinNetworkError::AuthRequired => NetworkError::AuthRequired,
            WinNetworkError::AccessDenied => NetworkError::AccessDenied,
            WinNetworkError::CredentialConflict => NetworkError::CredentialConflict,
            WinNetworkError::Unreachable => NetworkError::Unreachable,
            WinNetworkError::Cancelled => NetworkError::Cancelled,
            WinNetworkError::NotFound => NetworkError::Unreachable,
            WinNetworkError::Other(code) => {
                NetworkError::Io(format!("Windows network error code {code}"))
            }
        }
    }

    impl NetworkBackend for NativeNetworkBackend {
        fn connect(
            &self,
            share: &SmbShare,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let unc = share.unc_path();
            let user = credentials.and_then(|c| c.username.as_deref());
            let pass = credentials.and_then(|c| c.password.as_deref());
            let outcome = win_net::connect_smb(&unc, user, pass).map_err(map_err)?;
            if cancel.load(Ordering::Relaxed) {
                if matches!(outcome, WinConnectOutcome::Connected { .. }) {
                    let _ = win_net::disconnect_smb(&unc);
                }
                return Err(NetworkError::Cancelled);
            }
            match outcome {
                WinConnectOutcome::Connected { path } => Ok(ConnectionOutcome {
                    share: share.clone(),
                    mount_path: path,
                    owned: true,
                }),
                WinConnectOutcome::AlreadyConnected { path } => Ok(ConnectionOutcome {
                    share: share.clone(),
                    mount_path: path,
                    owned: false,
                }),
            }
        }

        fn disconnect(&self, share: &SmbShare, _mount_path: &Path) -> Result<(), NetworkError> {
            win_net::disconnect_smb(&share.unc_path()).map_err(map_err)
        }

        fn load_credentials(
            &self,
            share: &SmbShare,
        ) -> Result<Option<(String, String)>, NetworkError> {
            win_net::load_credential(&share.credential_target())
                .map_err(|e| NetworkError::CredentialStoreUnavailable(format!("{e:?}")))
        }

        fn store_credentials(
            &self,
            share: &SmbShare,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            win_net::store_credential(&share.credential_target(), username, password)
                .map_err(|e| NetworkError::CredentialStoreUnavailable(format!("{e:?}")))
        }

        fn delete_credentials(&self, share: &SmbShare) -> Result<(), NetworkError> {
            win_net::delete_credential(&share.credential_target())
                .map_err(|e| NetworkError::CredentialStoreUnavailable(format!("{e:?}")))
        }
    }

    impl DiscoveryProvider for NativeDiscoveryProvider {
        fn discover(&self, cancel: &AtomicBool) -> Result<Vec<DiscoveredDevice>, NetworkError> {
            let servers = win_net::discover_smb(cancel).map_err(map_err)?;
            Ok(servers
                .into_iter()
                .map(|s| DiscoveredDevice {
                    name: s.name,
                    address: s.address,
                    port: Some(445),
                })
                .collect())
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    fn gio_local_path(uri: &str) -> Option<PathBuf> {
        let out = Command::new("gio")
            .args(["info", "--attributes=standard::*", uri])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("local path:") {
                let p = rest.trim();
                if !p.is_empty() {
                    return Some(PathBuf::from(p));
                }
            }
        }
        None
    }

    fn wait_cancellable(
        child: &mut std::process::Child,
        cancel: &AtomicBool,
    ) -> Result<std::process::ExitStatus, NetworkError> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NetworkError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(NetworkError::Io(e.to_string())),
            }
        }
    }

    impl NetworkBackend for NativeNetworkBackend {
        fn connect(
            &self,
            share: &SmbShare,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let uri = share.smb_uri();
            if let Some(path) = gio_local_path(&uri) {
                return Ok(ConnectionOutcome {
                    share: share.clone(),
                    mount_path: path,
                    owned: false,
                });
            }

            let mut cmd = Command::new("gio");
            cmd.arg("mount").arg(&uri);
            if credentials
                .and_then(|c| c.username.as_deref())
                .filter(|u| !u.is_empty())
                .is_none()
            {
                cmd.arg("--anonymous");
            }
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = cmd.spawn().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    NetworkError::BackendUnavailable(
                        "gio (GVfs) is not installed; install gvfs and gvfs-smb".to_owned(),
                    )
                } else {
                    NetworkError::Io(e.to_string())
                }
            })?;

            if let Some(creds) = credentials
                && let Some(mut stdin) = child.stdin.take()
            {
                if let Some(user) = creds.username.as_deref().filter(|u| !u.is_empty()) {
                    // GIO prompts: User, Domain (empty = default), Password
                    let _ = writeln!(stdin, "{user}");
                    let _ = writeln!(stdin);
                    if let Some(pass) = creds.password.as_deref() {
                        let _ = writeln!(stdin, "{pass}");
                    }
                }
            }

            let status = wait_cancellable(&mut child, cancel)?;
            let output = child.wait_with_output().ok();
            if !status.success() {
                let stderr = output
                    .as_ref()
                    .map(|o| String::from_utf8_lossy(&o.stderr).to_lowercase())
                    .unwrap_or_default();
                if stderr.contains("permission denied") || stderr.contains("access denied") {
                    return Err(NetworkError::AccessDenied);
                }
                if stderr.contains("authentication")
                    || stderr.contains("logon")
                    || stderr.contains("password")
                {
                    return Err(NetworkError::AuthRequired);
                }
                if stderr.contains("host")
                    || stderr.contains("unreachable")
                    || stderr.contains("failed to mount")
                {
                    return Err(NetworkError::Unreachable);
                }
                return Err(NetworkError::Io("gio mount failed".to_owned()));
            }

            let Some(path) = gio_local_path(&uri) else {
                return Err(NetworkError::NoLocalPath(
                    "GVfs mounted the share without a local FUSE path; install/enable gvfs-fuse (gvfsd-fuse) to browse it in Cajonera".to_owned(),
                ));
            };
            Ok(ConnectionOutcome {
                share: share.clone(),
                mount_path: path,
                owned: true,
            })
        }

        fn disconnect(&self, share: &SmbShare, _mount_path: &Path) -> Result<(), NetworkError> {
            let status = Command::new("gio")
                .args(["mount", "-u", &share.smb_uri()])
                .stdin(Stdio::null())
                .status()
                .map_err(|e| NetworkError::Io(e.to_string()))?;
            if status.success() {
                Ok(())
            } else {
                Err(NetworkError::Io("gio mount -u failed".to_owned()))
            }
        }

        fn load_credentials(
            &self,
            share: &SmbShare,
        ) -> Result<Option<(String, String)>, NetworkError> {
            let out = Command::new("secret-tool")
                .args([
                    "lookup",
                    "service",
                    "cajonera-smb",
                    "target",
                    &share.credential_target(),
                ])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| {
                    NetworkError::CredentialStoreUnavailable(format!(
                        "secret-tool unavailable: {e}"
                    ))
                })?;
            if !out.status.success() {
                return Ok(None);
            }
            let raw = String::from_utf8_lossy(&out.stdout);
            let trimmed = raw.trim_end_matches(['\r', '\n']);
            if let Some((u, p)) = trimmed.split_once('\n') {
                Ok(Some((u.to_owned(), p.to_owned())))
            } else {
                Ok(None)
            }
        }

        fn store_credentials(
            &self,
            share: &SmbShare,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            let label = format!("Cajonera SMB {}", share.key());
            let mut child = Command::new("secret-tool")
                .args([
                    "store",
                    &format!("--label={label}"),
                    "service",
                    "cajonera-smb",
                    "target",
                    &share.credential_target(),
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    NetworkError::CredentialStoreUnavailable(format!(
                        "secret-tool unavailable: {e}"
                    ))
                })?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = write!(stdin, "{username}\n{password}");
            }
            let status = child
                .wait()
                .map_err(|e| NetworkError::CredentialStoreUnavailable(e.to_string()))?;
            if status.success() {
                Ok(())
            } else {
                Err(NetworkError::CredentialStoreUnavailable(
                    "Secret Service rejected credential storage".to_owned(),
                ))
            }
        }

        fn delete_credentials(&self, share: &SmbShare) -> Result<(), NetworkError> {
            let _ = Command::new("secret-tool")
                .args([
                    "clear",
                    "service",
                    "cajonera-smb",
                    "target",
                    &share.credential_target(),
                ])
                .stdin(Stdio::null())
                .status();
            Ok(())
        }
    }

    impl DiscoveryProvider for NativeDiscoveryProvider {
        fn discover(&self, cancel: &AtomicBool) -> Result<Vec<DiscoveredDevice>, NetworkError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let mut child = Command::new("avahi-browse")
                .args(["-t", "-r", "-p", "_smb._tcp"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        NetworkError::BackendUnavailable(
                            "avahi-browse is not installed; enter the server address manually"
                                .to_owned(),
                        )
                    } else {
                        NetworkError::Io(e.to_string())
                    }
                })?;
            let status = wait_cancellable(&mut child, cancel)?;
            let output = child
                .wait_with_output()
                .map_err(|e| NetworkError::Io(e.to_string()))?;
            if !status.success() {
                return Err(NetworkError::BackendUnavailable(
                    "Avahi daemon is not running; enter the server address manually".to_owned(),
                ));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            Ok(parse_avahi_browse_output(&stdout))
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::*;

    impl NetworkBackend for NativeNetworkBackend {
        fn connect(
            &self,
            _share: &SmbShare,
            _credentials: Option<&Credentials>,
            _cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            Err(NetworkError::BackendUnavailable(
                "unsupported platform".to_owned(),
            ))
        }

        fn disconnect(&self, _share: &SmbShare, _mount_path: &Path) -> Result<(), NetworkError> {
            Err(NetworkError::BackendUnavailable(
                "unsupported platform".to_owned(),
            ))
        }

        fn load_credentials(
            &self,
            _share: &SmbShare,
        ) -> Result<Option<(String, String)>, NetworkError> {
            Ok(None)
        }

        fn store_credentials(
            &self,
            _share: &SmbShare,
            _username: &str,
            _password: &str,
        ) -> Result<(), NetworkError> {
            Err(NetworkError::CredentialStoreUnavailable(
                "unsupported platform".to_owned(),
            ))
        }

        fn delete_credentials(&self, _share: &SmbShare) -> Result<(), NetworkError> {
            Ok(())
        }
    }

    impl DiscoveryProvider for NativeDiscoveryProvider {
        fn discover(&self, _cancel: &AtomicBool) -> Result<Vec<DiscoveredDevice>, NetworkError> {
            Err(NetworkError::BackendUnavailable(
                "unsupported platform".to_owned(),
            ))
        }
    }
}

/// Parse `avahi-browse -t -r -p _smb._tcp` resolved (`=`) lines into unique devices.
pub fn parse_avahi_browse_output(stdout: &str) -> Vec<DiscoveredDevice> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for line in stdout.lines() {
        let fields: Vec<&str> = line.split(';').collect();
        // Format: =;iface;proto;name;type;domain;hostname;address;port;txt
        if fields.len() < 9 || fields[0] != "=" {
            continue;
        }
        let name = fields[3].replace("\\032", " ").trim().to_owned();
        let host = fields[6].trim().trim_end_matches('.');
        let addr = fields[7].trim();
        let target = if !host.is_empty() { host } else { addr };
        if target.is_empty() {
            continue;
        }
        let port = fields[8].trim().parse::<u16>().ok();
        let key = target.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(DiscoveredDevice {
                name: if name.is_empty() {
                    target.to_owned()
                } else {
                    name
                },
                address: target.to_owned(),
                port,
            });
        }
    }
    out
}

/// Current schema version for `network_connections.toml`.
pub const SAVED_CONNECTIONS_VERSION: u32 = 1;

/// A saved SMB connection definition. Never stores passwords or secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnection {
    pub id: String,
    pub label: String,
    pub server: String,
    pub share: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default)]
    pub remember_credentials: bool,
}

impl SavedConnection {
    /// Validate and convert to an [`SmbShare`].
    pub fn to_share(&self) -> Option<SmbShare> {
        SmbShare::from_parts(&self.server, &self.share)
    }

    /// Build a new saved connection from a validated [`SmbShare`].
    pub fn from_share(
        share: &SmbShare,
        label: Option<String>,
        username: Option<String>,
        remember_credentials: bool,
    ) -> Self {
        let clean_label = label
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| format!("{} ({})", share.share(), share.server()));
        Self {
            id: share.key(),
            label: clean_label,
            server: share.server().to_owned(),
            share: share.share().to_owned(),
            username: username
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty()),
            remember_credentials,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedConnectionsFile {
    version: u32,
    #[serde(default)]
    connections: Vec<SavedConnection>,
}

/// Atomic, schema-versioned store for saved SMB connections (no secrets).
#[derive(Clone, Debug)]
pub struct SavedConnectionsStore {
    path: PathBuf,
}

impl SavedConnectionsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load saved connections. Missing file returns empty list.
    /// Corrupt files are backed up to `.bak` and return an empty list.
    pub fn load(&self) -> Vec<SavedConnection> {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        match toml::from_str::<SavedConnectionsFile>(&raw) {
            Ok(parsed) if parsed.version <= SAVED_CONNECTIONS_VERSION => parsed
                .connections
                .into_iter()
                .filter(|c| c.to_share().is_some())
                .collect(),
            _ => {
                let mut bak = self.path.clone().into_os_string();
                bak.push(".bak");
                let _ = std::fs::copy(&self.path, PathBuf::from(bak));
                Vec::new()
            }
        }
    }

    /// Atomically persist `connections` to disk.
    pub fn save(&self, connections: &[SavedConnection]) -> Result<(), PersistError> {
        let payload = SavedConnectionsFile {
            version: SAVED_CONNECTIONS_VERSION,
            connections: connections.to_vec(),
        };
        let text = toml::to_string_pretty(&payload).map_err(|e| PersistError::Io {
            path: self.path.clone(),
            source: std::io::Error::other(e.to_string()),
        })?;
        atomic_write(&self.path, text.as_bytes()).map_err(|source| PersistError::Io {
            path: self.path.clone(),
            source,
        })
    }

    /// Insert or update a saved connection by `id`.
    pub fn upsert(&self, conn: SavedConnection) -> Result<Vec<SavedConnection>, PersistError> {
        let mut list = self.load();
        if let Some(existing) = list.iter_mut().find(|c| c.id == conn.id) {
            *existing = conn;
        } else {
            list.push(conn);
        }
        self.save(&list)?;
        Ok(list)
    }

    /// Remove a saved connection by `id`.
    pub fn remove(&self, id: &str) -> Result<Vec<SavedConnection>, PersistError> {
        let mut list = self.load();
        list.retain(|c| c.id != id);
        self.save(&list)?;
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeBackend {
        connected: Mutex<Vec<String>>,
        creds: Mutex<std::collections::HashMap<String, (String, String)>>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                connected: Mutex::new(Vec::new()),
                creds: Mutex::new(std::collections::HashMap::new()),
            }
        }
    }

    impl NetworkBackend for FakeBackend {
        fn connect(
            &self,
            share: &SmbShare,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let key = share.key();
            let mut list = self.connected.lock().unwrap();
            if list.contains(&key) {
                return Ok(ConnectionOutcome {
                    share: share.clone(),
                    mount_path: PathBuf::from(share.unc_path()),
                    owned: false,
                });
            }
            if let Some(c) = credentials
                && c.password.as_deref() == Some("wrong")
            {
                return Err(NetworkError::AuthRequired);
            }
            list.push(key);
            Ok(ConnectionOutcome {
                share: share.clone(),
                mount_path: PathBuf::from(share.unc_path()),
                owned: true,
            })
        }

        fn disconnect(&self, share: &SmbShare, _mount_path: &Path) -> Result<(), NetworkError> {
            let key = share.key();
            self.connected.lock().unwrap().retain(|k| k != &key);
            Ok(())
        }

        fn load_credentials(
            &self,
            share: &SmbShare,
        ) -> Result<Option<(String, String)>, NetworkError> {
            Ok(self
                .creds
                .lock()
                .unwrap()
                .get(&share.credential_target())
                .cloned())
        }

        fn store_credentials(
            &self,
            share: &SmbShare,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            self.creds.lock().unwrap().insert(
                share.credential_target(),
                (username.to_owned(), password.to_owned()),
            );
            Ok(())
        }

        fn delete_credentials(&self, share: &SmbShare) -> Result<(), NetworkError> {
            self.creds
                .lock()
                .unwrap()
                .remove(&share.credential_target());
            Ok(())
        }
    }

    struct FakeDiscovery(Vec<DiscoveredDevice>);
    impl DiscoveryProvider for FakeDiscovery {
        fn discover(&self, cancel: &AtomicBool) -> Result<Vec<DiscoveredDevice>, NetworkError> {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            Ok(self.0.clone())
        }
    }

    #[test]
    fn accepts_explicit_share_in_either_form() {
        let a = SmbShare::parse("smb://nas.local/Photos").unwrap();
        assert_eq!(a, SmbShare::parse(r"\\nas.local\Photos").unwrap());
        assert_eq!((a.server(), a.share()), ("nas.local", "Photos"));
        assert_eq!(a.unc_path(), r"\\nas.local\Photos");
        assert_eq!(a.smb_uri(), "smb://nas.local/Photos");
        let b = SmbShare::parse("SMB://192.0.2.1/Family%20Photos/").unwrap();
        assert_eq!(b.share(), "Family Photos");
        assert_eq!(b.smb_uri(), "smb://192.0.2.1/Family%20Photos");
        assert!(SmbShare::parse(r"\\nas\Photos\").is_some());
    }

    #[test]
    fn rejects_credentials_and_ambiguous_addresses() {
        for value in [
            "smb://user:secret@nas/share",
            "smb://nas",
            "smb://nas/",
            "smb://nas/share/dir",
            "smb://nas/%2f",
            "smb://nas/../",
            "smb://nas/share?x",
            "\\\\nas\\share/dir",
            "smb://nas/sh\nare",
            "smb://   /share",
            "smb://nas*/share",
            "smb://nas/share%2fother",
            "smb://nas/%00",
        ] {
            assert!(SmbShare::parse(value).is_none(), "{value:?}");
        }
    }

    #[test]
    fn credentials_debug_redacts_password() {
        let creds = Credentials {
            username: Some("alice".to_owned()),
            password: Some("super-secret-password".to_owned()),
            remember: false,
        };
        let dbg = format!("{creds:?}");
        assert!(dbg.contains("alice"));
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("super-secret-password"));
    }

    #[test]
    fn saved_connections_round_trip_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let store = SavedConnectionsStore::new(dir.path().join("network_connections.toml"));
        assert!(store.load().is_empty());

        let share = SmbShare::parse("smb://nas.local/Media").unwrap();
        let conn = SavedConnection::from_share(
            &share,
            Some("Home NAS".to_owned()),
            Some("alice".to_owned()),
            true,
        );
        let list = store.upsert(conn.clone()).unwrap();
        assert_eq!(list, vec![conn.clone()]);

        let raw = std::fs::read_to_string(store.path()).unwrap();
        assert!(!raw.contains("password"));

        let mut edited = conn;
        edited.label = "Living Room NAS".to_owned();
        let list = store.upsert(edited.clone()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].label, "Living Room NAS");

        let list = store.remove(&edited.id).unwrap();
        assert!(list.is_empty());
    }

    #[test]
    fn fake_backend_respects_preexisting_connections_and_cancellation() {
        let backend = FakeBackend::new();
        let share = SmbShare::parse(r"\\nas.local\Public").unwrap();
        let cancel = AtomicBool::new(false);

        let first = backend.connect(&share, None, &cancel).unwrap();
        assert!(first.owned);

        // Second connect sees it as already connected -> owned = false
        let second = backend.connect(&share, None, &cancel).unwrap();
        assert!(!second.owned);

        // Disconnect removes it
        backend.disconnect(&share, &first.mount_path).unwrap();

        // Cancelled connect returns Cancelled
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            backend.connect(&share, None, &cancelled),
            Err(NetworkError::Cancelled)
        );
    }

    #[test]
    fn avahi_browse_parser_extracts_unique_smb_devices() {
        let sample = "\
+;eth0;IPv4;Home\\032NAS;_smb._tcp;local
=;eth0;IPv4;Home\\032NAS;_smb._tcp;local;nas.local;192.0.2.10;445;
=;eth0;IPv6;Home\\032NAS;_smb._tcp;local;nas.local;fe80::1;445;
=;eth0;IPv4;Backup;_smb._tcp;local;backup.local;192.0.2.20;445;
";
        let devices = parse_avahi_browse_output(sample);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "Home NAS");
        assert_eq!(devices[0].address, "nas.local");
        assert_eq!(devices[0].port, Some(445));
        assert_eq!(devices[1].name, "Backup");
        assert_eq!(devices[1].address, "backup.local");
    }

    #[test]
    fn fake_discovery_is_cancellable() {
        let provider = FakeDiscovery(vec![DiscoveredDevice {
            name: "Test NAS".to_owned(),
            address: "192.0.2.50".to_owned(),
            port: Some(445),
        }]);
        let cancel = AtomicBool::new(false);
        assert_eq!(provider.discover(&cancel).unwrap().len(), 1);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(provider.discover(&cancel), Err(NetworkError::Cancelled));
    }
}
