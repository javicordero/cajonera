//! Network connections (SMB, WebDAV & SFTP), native authentication, discovery, and saved connections.
//!
//! - Address parsing (`SmbShare`, `WebDavShare`, `SftpTarget`, `NetworkTarget`) never
//!   performs I/O and rejects embedded passwords.
//! - Native backends delegate to Windows WNet/Credential Manager (`cajonera-winshare`)
//!   or Linux GIO/GVfs and Secret Service (`secret-tool`), never storing secrets in
//!   plaintext files, command arguments, or logs.
//! - Saved connections store only metadata (protocol, server/host, share/path, optional
//!   port/TLS, label, optional username, and whether credentials are stored in the OS
//!   keyring), never passwords.
//! - Discovery is explicit, user-initiated, cancellable, and never runs automatically
//!   or against the user's LAN in tests.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::config::{PersistError, atomic_write};

/// Supported remote filesystem protocols.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkProtocol {
    #[default]
    Smb,
    WebDav,
    Sftp,
    Rclone,
}

impl NetworkProtocol {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Smb => "SMB",
            Self::WebDav => "WebDAV",
            Self::Sftp => "SFTP",
            Self::Rclone => "Cloud (rclone)",
        }
    }
}

/// A server and share supplied explicitly by the user.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct SmbShare {
    server: String,
    share: String,
    folders: Vec<String>,
}

mod browse;
pub use browse::SmbServer;
pub mod rclone;
pub use rclone::{RcloneRemote, RcloneTarget};
mod sftp;
pub use sftp::SftpTarget;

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
            folders: Vec::new(),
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

/// A WebDAV endpoint (`http://`, `https://`, `dav://`, or `davs://`) supplied by the user.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct WebDavShare {
    tls: bool,
    host: String,
    port: Option<u16>,
    /// Normalized path without leading or trailing slashes (empty for root).
    path: String,
}

impl WebDavShare {
    /// Parse an explicit WebDAV URL (`https://`, `http://`, `davs://`, or `dav://`).
    /// Rejects embedded credentials, query strings, fragments, backslashes, control
    /// characters, empty hosts, and `.` / `..` path segments.
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        let (tls, rest) = if let Some(r) = strip_scheme_ci(input, "https://") {
            (true, r)
        } else if let Some(r) = strip_scheme_ci(input, "http://") {
            (false, r)
        } else if let Some(r) = strip_scheme_ci(input, "davs://") {
            (true, r)
        } else {
            let r = strip_scheme_ci(input, "dav://")?;
            (false, r)
        };

        if rest.is_empty() || rest.contains('\\') || rest.contains('?') || rest.contains('#') {
            return None;
        }

        let (authority, raw_path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx + 1..]),
            None => (rest, ""),
        };

        if authority.is_empty() || authority.contains('@') {
            return None;
        }

        let (host, port) = parse_host_port(authority, if tls { 443 } else { 80 })?;

        Some(Self {
            tls,
            host,
            port,
            path: decode_path(raw_path)?,
        })
    }

    /// Construct from already-validated parts.
    pub fn from_parts(tls: bool, host: &str, port: Option<u16>, path: &str) -> Option<Self> {
        let scheme = if tls { "https" } else { "http" };
        let encoded_path = encode_path(path.trim().trim_matches('/'));
        let url = match port {
            Some(p) => format!("{scheme}://{}:{p}{encoded_path}", host.trim()),
            None => format!("{scheme}://{}{encoded_path}", host.trim()),
        };
        Self::parse(&url)
    }

    pub fn tls(&self) -> bool {
        self.tls
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    fn format_url(&self, scheme: &str) -> String {
        match self.port {
            Some(p) => format!("{scheme}://{}:{p}{}", self.host, encode_path(&self.path)),
            None => format!("{scheme}://{}{}", self.host, encode_path(&self.path)),
        }
    }

    /// Canonical `https://...` or `http://...` URL.
    pub fn http_url(&self) -> String {
        self.format_url(if self.tls { "https" } else { "http" })
    }

    /// Canonical `davs://...` or `dav://...` URI for Linux GVfs (`gio mount`).
    pub fn dav_uri(&self) -> String {
        self.format_url(if self.tls { "davs" } else { "dav" })
    }

    /// Canonical Windows WebClient Mini-Redirector UNC path:
    /// - `https://host/path` -> `\\host@SSL\DavWWWRoot\path`
    /// - `https://host:8443/path` -> `\\host@SSL@8443\DavWWWRoot\path`
    /// - `http://host/path` -> `\\host\DavWWWRoot\path`
    /// - `http://host:8080/path` -> `\\host@8080\DavWWWRoot\path`
    pub fn windows_unc(&self) -> String {
        let mut authority = self.host.clone();
        if self.tls {
            authority.push_str("@SSL");
        }
        if let Some(port) = self.port {
            use std::fmt::Write;
            let _ = write!(authority, "@{port}");
        }
        if self.path.is_empty() {
            format!("\\\\{authority}\\DavWWWRoot")
        } else {
            let win_path = self.path.replace('/', "\\");
            format!("\\\\{authority}\\DavWWWRoot\\{win_path}")
        }
    }

    /// Stable, case-insensitive key for deduplication and credential lookup.
    pub fn key(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        let host = self.host.to_ascii_lowercase();
        let port = self.port.map_or(String::new(), |p| format!(":{p}"));
        let path = if self.path.is_empty() {
            String::new()
        } else {
            format!("/{}", self.path)
        };
        format!("webdav:{scheme}://{host}{port}{path}")
    }

    /// Target identifier used in the OS credential store.
    pub fn credential_target(&self) -> String {
        format!("cajonera:{}", self.key())
    }
}

/// Split `host[:port]`, leaving out a port that equals the protocol's default.
fn parse_host_port(authority: &str, default_port: u16) -> Option<(String, Option<u16>)> {
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
            (host, (port != default_port).then_some(port))
        }
        None => (authority, None),
    };
    if host.is_empty()
        || host == "."
        || host == ".."
        || host.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '@' | ':' | '%' | '*' | '?' | '#' | '"' | '<' | '>' | '|')
        })
    {
        return None;
    }
    Some((host.to_owned(), port))
}

/// Decode a URL path into `a/b`, without empty segments. Rejects `.`, `..` and names
/// that are not valid on every platform.
fn decode_path(raw_path: &str) -> Option<String> {
    let mut segments = Vec::new();
    for seg in raw_path.split('/').filter(|seg| !seg.is_empty()) {
        let decoded = decode_share(seg)?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' | ':')
            })
        {
            return None;
        }
        segments.push(decoded);
    }
    Some(segments.join("/"))
}

/// Encode `a/b` as `/a/b` for a URL; the root stays empty.
fn encode_path(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = path.split('/').map(encode_share).collect();
    format!("/{}", parts.join("/"))
}

fn strip_scheme_ci<'a>(input: &'a str, scheme: &str) -> Option<&'a str> {
    let prefix = input.get(..scheme.len())?;
    prefix
        .eq_ignore_ascii_case(scheme)
        .then(|| &input[scheme.len()..])
}

/// A validated remote network or cloud target (SMB, WebDAV, SFTP or rclone).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum NetworkTarget {
    Smb(SmbShare),
    WebDav(WebDavShare),
    Sftp(SftpTarget),
    Rclone(RcloneTarget),
}

impl NetworkTarget {
    /// Parse an SMB address (`\\server\share`, `smb://...`), a WebDAV URL (`https://...`,
    /// `http://...`, `davs://...`, `dav://...`), an `sftp://...` URL, or an `rclone://...`
    /// URL (`rclone://remote/path`).
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if strip_scheme_ci(trimmed, "https://").is_some()
            || strip_scheme_ci(trimmed, "http://").is_some()
            || strip_scheme_ci(trimmed, "davs://").is_some()
            || strip_scheme_ci(trimmed, "dav://").is_some()
        {
            WebDavShare::parse(trimmed).map(Self::WebDav)
        } else if strip_scheme_ci(trimmed, "sftp://").is_some() {
            SftpTarget::parse(trimmed).map(Self::Sftp)
        } else if strip_scheme_ci(trimmed, "rclone://").is_some() {
            RcloneTarget::parse(trimmed).map(Self::Rclone)
        } else {
            SmbShare::location(trimmed).map(Self::Smb)
        }
    }

    pub fn protocol(&self) -> NetworkProtocol {
        match self {
            Self::Smb(_) => NetworkProtocol::Smb,
            Self::WebDav(_) => NetworkProtocol::WebDav,
            Self::Sftp(_) => NetworkProtocol::Sftp,
            Self::Rclone(_) => NetworkProtocol::Rclone,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::Smb(s) => s.key(),
            Self::WebDav(d) => d.key(),
            Self::Sftp(s) => s.key(),
            Self::Rclone(r) => r.key(),
        }
    }

    pub fn credential_target(&self) -> String {
        match self {
            Self::Smb(s) => s.credential_target(),
            Self::WebDav(d) => d.credential_target(),
            Self::Sftp(s) => s.credential_target(),
            Self::Rclone(r) => format!("cajonera:{}", r.key()),
        }
    }

    /// Human-readable address suitable for the input field or toast notifications.
    pub fn display_address(&self) -> String {
        match self {
            Self::Smb(s) => {
                #[cfg(windows)]
                {
                    s.unc_path()
                        + &s.folders
                            .iter()
                            .map(|f| format!("\\{f}"))
                            .collect::<String>()
                }
                #[cfg(not(windows))]
                {
                    s.smb_uri()
                        + &s.folders
                            .iter()
                            .map(|f| format!("/{}", encode_share(f)))
                            .collect::<String>()
                }
            }
            Self::WebDav(d) => d.http_url(),
            Self::Sftp(s) => s.url(),
            Self::Rclone(r) => r.remote_spec(),
        }
    }

    pub fn default_label(&self) -> String {
        match self {
            Self::Smb(s) => format!("{} ({})", s.share(), s.server()),
            Self::WebDav(d) => folder_label(d.path(), d.host()),
            Self::Sftp(s) => folder_label(s.path(), s.host()),
            Self::Rclone(r) => folder_label(r.path(), r.remote()),
        }
    }
}

fn folder_label(path: &str, host: &str) -> String {
    match path.rsplit('/').next().filter(|name| !name.is_empty()) {
        Some(name) => format!("{name} ({host})"),
        None => host.to_owned(),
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

/// Optional credentials supplied for a connection.
///
/// `Debug` redacts the password so it cannot leak into logs or diagnostics.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Credentials {
    pub username: Option<String>,
    pub password: Option<String>,
    /// Explicit user consent to store credentials in the OS keyring.
    pub remember: bool,
    /// The [`NetworkError::UnknownHost`] text the user accepted. A server that shows another
    /// key is asked about again.
    pub trusted_host: Option<String>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("remember", &self.remember)
            .field("trusted_host", &self.trusted_host)
            .finish()
    }
}

/// Structured error for network connection, authentication, and discovery operations.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetworkError {
    #[error(
        "invalid address; use \\\\server\\share, smb://server/share, https://host/path, or sftp://host/path"
    )]
    InvalidAddress,
    #[error("authentication required or invalid credentials")]
    AuthRequired,
    #[error("access denied by the remote server")]
    AccessDenied,
    #[error("Windows session credential conflict with an existing connection to this server")]
    CredentialConflict,
    #[error("server or share is unreachable")]
    Unreachable,
    /// First connection to this SSH server. The text is its address and key fingerprint.
    #[error("unknown server: {0}")]
    UnknownHost(String),
    #[error("the server's key does not match the one in known_hosts")]
    HostKeyChanged,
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

/// Outcome of a successful network connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionOutcome {
    pub target: NetworkTarget,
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

/// Abstraction over platform network connection (SMB / WebDAV / SFTP) and credential storage.
pub trait NetworkBackend: Send + Sync {
    fn connect(
        &self,
        target: &NetworkTarget,
        credentials: Option<&Credentials>,
        cancel: &AtomicBool,
    ) -> Result<ConnectionOutcome, NetworkError>;

    fn disconnect(&self, target: &NetworkTarget, mount_path: &Path) -> Result<(), NetworkError>;

    fn load_credentials(
        &self,
        target: &NetworkTarget,
    ) -> Result<Option<(String, String)>, NetworkError>;

    fn store_credentials(
        &self,
        target: &NetworkTarget,
        username: &str,
        password: &str,
    ) -> Result<(), NetworkError>;

    fn delete_credentials(&self, target: &NetworkTarget) -> Result<(), NetworkError>;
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

    pub(super) fn map_err(err: WinNetworkError) -> NetworkError {
        match err {
            WinNetworkError::AuthRequired => NetworkError::AuthRequired,
            WinNetworkError::AccessDenied => NetworkError::AccessDenied,
            WinNetworkError::CredentialConflict => NetworkError::CredentialConflict,
            WinNetworkError::Unreachable => NetworkError::Unreachable,
            WinNetworkError::Cancelled => NetworkError::Cancelled,
            WinNetworkError::NotFound => NetworkError::Unreachable,
            WinNetworkError::WebClientUnavailable => NetworkError::BackendUnavailable(
                "Windows could not open the WebDAV address (check the URL, that the WebClient service is running, and use HTTPS)".to_owned(),
            ),
            WinNetworkError::SshfsUnavailable => NetworkError::BackendUnavailable(
                "install WinFsp and SSHFS-Win to open SFTP servers".to_owned(),
            ),
            WinNetworkError::Other(code) => {
                NetworkError::Io(format!("Windows network error code {code}"))
            }
        }
    }

    fn windows_unc(target: &NetworkTarget, with_key: bool) -> String {
        match target {
            NetworkTarget::Smb(s) => s.unc_path(),
            NetworkTarget::WebDav(d) => d.windows_unc(),
            NetworkTarget::Sftp(s) => s.windows_unc(with_key),
            NetworkTarget::Rclone(r) => r.remote_spec(),
        }
    }

    impl NetworkBackend for NativeNetworkBackend {
        fn connect(
            &self,
            target: &NetworkTarget,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            if let NetworkTarget::Rclone(r) = target {
                return rclone::mount(r, cancel);
            }
            let user = credentials.and_then(|c| c.username.as_deref());
            let pass = credentials.and_then(|c| c.password.as_deref());
            let unc = windows_unc(target, pass.is_none());
            let outcome = match target {
                NetworkTarget::Smb(_) => win_net::connect_smb(&unc, user, pass),
                NetworkTarget::WebDav(_) => win_net::connect_webdav(&unc, user, pass),
                NetworkTarget::Sftp(_) => win_net::connect_sftp(&unc, pass),
                NetworkTarget::Rclone(_) => unreachable!(),
            }
            .map_err(map_err)?;
            if cancel.load(Ordering::Relaxed) {
                if matches!(outcome, WinConnectOutcome::Connected { .. }) {
                    let _ = match target {
                        NetworkTarget::Smb(_) => win_net::disconnect_smb(&unc),
                        NetworkTarget::WebDav(_) => win_net::disconnect_webdav(&unc),
                        NetworkTarget::Sftp(_) => win_net::disconnect_sftp(&unc),
                        NetworkTarget::Rclone(_) => unreachable!(),
                    };
                }
                return Err(NetworkError::Cancelled);
            }
            match outcome {
                WinConnectOutcome::Connected { path } => Ok(ConnectionOutcome {
                    target: target.clone(),
                    mount_path: path,
                    owned: true,
                }),
                WinConnectOutcome::AlreadyConnected { path } => Ok(ConnectionOutcome {
                    target: target.clone(),
                    mount_path: path,
                    owned: false,
                }),
            }
        }

        fn disconnect(
            &self,
            target: &NetworkTarget,
            mount_path: &Path,
        ) -> Result<(), NetworkError> {
            if let NetworkTarget::Rclone(_) = target {
                return rclone::unmount(mount_path);
            }
            let unc = windows_unc(target, false);
            match target {
                NetworkTarget::Smb(_) => win_net::disconnect_smb(&unc),
                NetworkTarget::WebDav(_) => win_net::disconnect_webdav(&unc),
                // The path tells whether it was opened with a password or a key.
                NetworkTarget::Sftp(_) => win_net::disconnect_sftp(&mount_path.to_string_lossy()),
                NetworkTarget::Rclone(_) => unreachable!(),
            }
            .map_err(map_err)
        }

        fn load_credentials(
            &self,
            target: &NetworkTarget,
        ) -> Result<Option<(String, String)>, NetworkError> {
            win_net::load_credential(&target.credential_target())
                .map_err(|e| NetworkError::CredentialStoreUnavailable(format!("{e:?}")))
        }

        fn store_credentials(
            &self,
            target: &NetworkTarget,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            win_net::store_credential(&target.credential_target(), username, password)
                .map_err(|e| NetworkError::CredentialStoreUnavailable(format!("{e:?}")))
        }

        fn delete_credentials(&self, target: &NetworkTarget) -> Result<(), NetworkError> {
            win_net::delete_credential(&target.credential_target())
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
    use super::sftp::{GioPrompt, fingerprints, first_known_hosts, gio_prompt};
    use super::*;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    /// The package that ships GVfs' WebDAV module differs between distributions.
    const WEBDAV_BACKEND_HINT: &str = "GVfs or its WebDAV module is not installed; install gvfs and gvfs-dnssd (Arch) or gvfs-backends (Debian, Ubuntu)";

    fn gio_local_path(uri: &str) -> Option<PathBuf> {
        let out = Command::new("gio")
            .env("LC_ALL", "C.UTF-8")
            .env("LANGUAGE", "C")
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

    const SFTP_BACKEND_HINT: &str = "GVfs or its SFTP module is not installed; install gvfs and openssh (Arch) or gvfs-backends and openssh-client (Debian, Ubuntu)";

    /// `gio` reads answers into a 256-byte buffer, line break and terminator included.
    const GIO_MAX_ANSWER: usize = 254;

    /// Mount the server and return the local path of the target's folder.
    fn connect_sftp(
        target: &SftpTarget,
        credentials: Option<&Credentials>,
        cancel: &AtomicBool,
    ) -> Result<PathBuf, NetworkError> {
        let root = target.root_url();
        // Another folder of the same server may be open already.
        let mounted_here = gio_local_path(&root).is_none();
        if mounted_here {
            if let Some(trusted) = credentials.and_then(|c| c.trusted_host.as_deref()) {
                let key = host_key::read(target, cancel)?;
                if key.description != trusted {
                    return Err(NetworkError::UnknownHost(key.description));
                }
                host_key::remember(target, &key)?;
            }
            gio_mount_sftp(target, credentials, cancel)?;
        }
        let uri = target.url();
        let result = if cancel.load(Ordering::Relaxed) {
            Err(NetworkError::Cancelled)
        } else if let Some(path) = gio_local_path(&uri) {
            return Ok(path);
        } else if gio_local_path(&root).is_some() {
            Err(NetworkError::Io(
                "the folder does not exist on the server or cannot be opened".to_owned(),
            ))
        } else {
            Err(NetworkError::NoLocalPath(
                "GVfs mounted the server without a local FUSE path; install/enable gvfs-fuse (gvfsd-fuse) to browse it in Cajonera".to_owned(),
            ))
        };
        if mounted_here {
            let _ = Command::new("gio")
                .args(["mount", "-u", &root])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        result
    }

    /// Run `gio mount`, answering its prompts one by one: which ones appear depends on the
    /// server's key being known and on the SSH keys of the user.
    fn gio_mount_sftp(
        target: &SftpTarget,
        credentials: Option<&Credentials>,
        cancel: &AtomicBool,
    ) -> Result<(), NetworkError> {
        let mut password = credentials.and_then(|c| c.password.as_deref());
        if password.is_some_and(|p| p.contains(['\n', '\r', '\0']) || p.len() > GIO_MAX_ANSWER) {
            return Err(NetworkError::AuthRequired);
        }
        let mut child = Command::new("gio")
            .env("LC_ALL", "C.UTF-8")
            .env("LANGUAGE", "C")
            .args(["mount", &target.root_url()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    NetworkError::BackendUnavailable(SFTP_BACKEND_HINT.to_owned())
                } else {
                    NetworkError::Io(e.to_string())
                }
            })?;
        let mut stdin = child.stdin.take();
        let (sender, chunks) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            forward(out, sender.clone(), false);
        }
        if let Some(err) = child.stderr.take() {
            forward(err, sender, true);
        }

        let (mut output, mut errors) = (Vec::new(), Vec::new());
        // Why the attempt was given up. Closing `stdin` makes `gio` cancel the mount.
        let mut refused = None;
        let mut unknown_host = false;
        let mut default_user = String::new();
        let mut exit = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NetworkError::Cancelled);
            }
            match chunks.recv_timeout(Duration::from_millis(50)) {
                Ok((true, chunk)) => errors.extend(chunk),
                Ok((false, chunk)) => {
                    output.extend(chunk);
                    let text = String::from_utf8_lossy(&output);
                    let Some(prompt) = gio_prompt(&text) else {
                        continue;
                    };
                    let answer = match prompt {
                        // Asked only if the address has no user: give the one SSH would use.
                        GioPrompt::User => host_key::setting(target, "user").map(|user| {
                            default_user = user.unwrap_or_default();
                            default_user.as_str()
                        }),
                        // A second request means that the first answer was wrong.
                        GioPrompt::Password => password.take().ok_or(NetworkError::AuthRequired),
                        // The server is not in `known_hosts`. GVfs cannot always read the
                        // fingerprint, so its question is never accepted: see `host_key`.
                        GioPrompt::Choice => {
                            unknown_host = true;
                            Err(NetworkError::Cancelled)
                        }
                    };
                    match answer {
                        Ok(answer) => {
                            if let Some(pipe) = stdin.as_mut() {
                                let _ = writeln!(pipe, "{answer}");
                            }
                        }
                        Err(err) => {
                            refused.get_or_insert(err);
                            stdin = None;
                        }
                    }
                    output.clear();
                }
                // `gio` may have started a daemon that keeps the pipes open, so its exit
                // counts as the end once nothing else arrives.
                Err(_) if exit.is_some() => break,
                Err(err) => {
                    exit = child
                        .try_wait()
                        .map_err(|e| NetworkError::Io(e.to_string()))?;
                    if exit.is_none() && err == mpsc::RecvTimeoutError::Disconnected {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        if unknown_host {
            return Err(if credentials.is_some_and(|c| c.trusted_host.is_some()) {
                // Only reachable if SSH is set up to ignore the saved key.
                NetworkError::Io("SSH does not use the saved key of the server".to_owned())
            } else {
                NetworkError::UnknownHost(host_key::read(target, cancel)?.description)
            });
        }
        if let Some(err) = refused {
            return Err(err);
        }
        if exit.is_some_and(|status| status.success()) {
            return Ok(());
        }
        let errors = String::from_utf8_lossy(&errors).to_lowercase();
        Err(if errors.contains("host key verification failed") {
            NetworkError::HostKeyChanged
        } else if errors.contains("permission denied") {
            NetworkError::AuthRequired
        } else if errors.contains("not mountable") || errors.contains("not supported") {
            NetworkError::BackendUnavailable(SFTP_BACKEND_HINT.to_owned())
        } else {
            NetworkError::Unreachable
        })
    }

    /// The identity of a server that is not in `known_hosts` yet.
    mod host_key {
        use super::*;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

        pub(super) struct HostKey {
            /// Address and fingerprint, as shown to the user.
            pub(super) description: String,
            /// The `known_hosts` lines that SSH would write for it.
            lines: Vec<u8>,
        }

        fn ssh(target: &SftpTarget) -> Command {
            let mut cmd = Command::new("ssh");
            if let Some(port) = target.port() {
                cmd.args(["-p", &port.to_string()]);
            }
            if let Some(user) = target.user() {
                cmd.args(["-l", user]);
            }
            cmd.stdin(Stdio::null()).stderr(Stdio::null());
            cmd
        }

        fn spawn_error(err: std::io::Error) -> NetworkError {
            if err.kind() == std::io::ErrorKind::NotFound {
                NetworkError::BackendUnavailable(SFTP_BACKEND_HINT.to_owned())
            } else {
                NetworkError::Io(err.to_string())
            }
        }

        /// Ask the server for its key without signing in. `ssh` itself writes it to a
        /// scratch file, so aliases, jump hosts and key preferences apply as usual.
        pub(super) fn read(
            target: &SftpTarget,
            cancel: &AtomicBool,
        ) -> Result<HostKey, NetworkError> {
            let scratch = tempfile::tempdir().map_err(|e| NetworkError::Io(e.to_string()))?;
            let file = scratch.path().join("known_hosts");
            let mut child = ssh(target)
                .arg(format!("-oUserKnownHostsFile={}", file.display()))
                .args([
                    "-oGlobalKnownHostsFile=/dev/null",
                    "-oStrictHostKeyChecking=accept-new",
                    "-oUpdateHostKeys=no",
                    "-oPreferredAuthentications=none",
                    "-oBatchMode=yes",
                    "-oConnectTimeout=15",
                    "-oControlMaster=no",
                    "-oControlPath=none",
                    "-oClearAllForwardings=yes",
                    "-oPermitLocalCommand=no",
                    "-oRemoteCommand=none",
                    "--",
                    target.host(),
                    "true",
                ])
                .stdout(Stdio::null())
                .spawn()
                .map_err(spawn_error)?;
            // It normally fails, because no way to sign in is offered.
            wait_cancellable(&mut child, cancel)?;
            let lines = std::fs::read(&file).map_err(|_| NetworkError::Unreachable)?;
            let listing = Command::new("ssh-keygen")
                .arg("-lf")
                .arg(&file)
                .stdin(Stdio::null())
                .output()
                .map_err(spawn_error)?;
            let fingerprint = fingerprints(&String::from_utf8_lossy(&listing.stdout))
                .ok_or(NetworkError::Unreachable)?;
            let port = target.port().map_or(String::new(), |p| format!(":{p}"));
            Ok(HostKey {
                description: format!("{}{port}\n{fingerprint}", target.host()),
                lines,
            })
        }

        /// The value SSH uses for `name` with this server, after reading its configuration.
        pub(super) fn setting(
            target: &SftpTarget,
            name: &str,
        ) -> Result<Option<String>, NetworkError> {
            let config = ssh(target)
                .args(["-G", "--", target.host()])
                .output()
                .map_err(spawn_error)?;
            Ok(String::from_utf8_lossy(&config.stdout)
                .lines()
                .filter_map(|line| line.split_once(' '))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_owned()))
        }

        /// Add the key to the user's `known_hosts`, where SSH checks it from now on.
        pub(super) fn remember(target: &SftpTarget, key: &HostKey) -> Result<(), NetworkError> {
            let file = setting(target, "userknownhostsfile")?
                .as_deref()
                .and_then(|files| first_known_hosts(files, Path::is_file))
                .ok_or_else(|| NetworkError::Io("SSH has no known_hosts file".to_owned()))?;
            append(&file, &key.lines)
                .map_err(|e| NetworkError::Io(format!("could not save the server's key: {e}")))
        }

        fn append(file: &Path, lines: &[u8]) -> std::io::Result<()> {
            if let Some(dir) = file.parent().filter(|dir| !dir.exists()) {
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)?;
            }
            let mut data = Vec::new();
            match std::fs::read(file) {
                Ok(current) if current.last().is_some_and(|byte| *byte != b'\n') => {
                    data.push(b'\n');
                }
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            data.extend_from_slice(lines);
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(file)?
                .write_all(&data)
        }
    }

    /// Send what `pipe` prints as it arrives: prompts do not end with a line break.
    fn forward(
        mut pipe: impl Read + Send + 'static,
        sender: mpsc::Sender<(bool, Vec<u8>)>,
        is_error: bool,
    ) {
        std::thread::spawn(move || {
            let mut buffer = [0; 1024];
            while let Ok(read @ 1..) = pipe.read(&mut buffer) {
                if sender.send((is_error, buffer[..read].to_vec())).is_err() {
                    break;
                }
            }
        });
    }

    fn gio_uri(target: &NetworkTarget) -> String {
        match target {
            NetworkTarget::Smb(s) => s.smb_uri(),
            NetworkTarget::WebDav(d) => d.dav_uri(),
            NetworkTarget::Sftp(s) => s.url(),
            NetworkTarget::Rclone(r) => r.url(),
        }
    }

    fn secret_service_name(target: &NetworkTarget) -> &'static str {
        match target {
            NetworkTarget::Smb(_) => "cajonera-smb",
            NetworkTarget::WebDav(_) => "cajonera-webdav",
            NetworkTarget::Sftp(_) => "cajonera-sftp",
            NetworkTarget::Rclone(_) => "cajonera-rclone",
        }
    }

    impl NetworkBackend for NativeNetworkBackend {
        fn connect(
            &self,
            target: &NetworkTarget,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            if let NetworkTarget::Rclone(r) = target {
                return rclone::mount(r, cancel);
            }
            let uri = gio_uri(target);
            if let Some(path) = gio_local_path(&uri) {
                return Ok(ConnectionOutcome {
                    target: target.clone(),
                    mount_path: path,
                    owned: false,
                });
            }
            if let NetworkTarget::Sftp(sftp) = target {
                let mount_path = connect_sftp(sftp, credentials, cancel)?;
                return Ok(ConnectionOutcome {
                    target: target.clone(),
                    mount_path,
                    owned: true,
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
                    NetworkError::BackendUnavailable(match target {
                        NetworkTarget::Smb(_) => {
                            "gio (GVfs) is not installed; install gvfs and gvfs-smb".to_owned()
                        }
                        NetworkTarget::WebDav(_) => WEBDAV_BACKEND_HINT.to_owned(),
                        NetworkTarget::Sftp(_) => SFTP_BACKEND_HINT.to_owned(),
                        NetworkTarget::Rclone(_) => unreachable!(),
                    })
                } else {
                    NetworkError::Io(e.to_string())
                }
            })?;

            // Take `stdin` first so it closes even without credentials: `gio` ignores
            // `--anonymous` for WebDAV, and would wait forever at its prompt on an open pipe.
            if let Some(mut stdin) = child.stdin.take()
                && let Some(creds) = credentials
                && let Some(user) = creds.username.as_deref().filter(|u| !u.is_empty())
            {
                match target {
                    NetworkTarget::Smb(_) => {
                        // GIO SMB prompts: User, Domain (empty = default), Password
                        let _ = writeln!(stdin, "{user}");
                        let _ = writeln!(stdin);
                        if let Some(pass) = creds.password.as_deref() {
                            let _ = writeln!(stdin, "{pass}");
                        }
                    }
                    // SFTP answers each prompt in `connect_sftp`; rclone returns early above.
                    NetworkTarget::Sftp(_) | NetworkTarget::Rclone(_) => {}
                    NetworkTarget::WebDav(_) => {
                        // GIO WebDAV prompts: User, Password
                        let _ = writeln!(stdin, "{user}");
                        if let Some(pass) = creds.password.as_deref() {
                            let _ = writeln!(stdin, "{pass}");
                        }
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
                    || stderr.contains("unauthorized")
                {
                    return Err(NetworkError::AuthRequired);
                }
                // `gio` is there, but no GVfs module handles `dav://`.
                if matches!(target, NetworkTarget::WebDav(_))
                    && (stderr.contains("not mountable") || stderr.contains("not supported"))
                {
                    return Err(NetworkError::BackendUnavailable(
                        WEBDAV_BACKEND_HINT.to_owned(),
                    ));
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
                target: target.clone(),
                mount_path: path,
                owned: true,
            })
        }

        fn disconnect(
            &self,
            target: &NetworkTarget,
            mount_path: &Path,
        ) -> Result<(), NetworkError> {
            if let NetworkTarget::Rclone(_) = target {
                return rclone::unmount(mount_path);
            }
            let status = Command::new("gio")
                .args(["mount", "-u", &gio_uri(target)])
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
            target: &NetworkTarget,
        ) -> Result<Option<(String, String)>, NetworkError> {
            let out = Command::new("secret-tool")
                .args([
                    "lookup",
                    "service",
                    secret_service_name(target),
                    "target",
                    &target.credential_target(),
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
            target: &NetworkTarget,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            let label = format!(
                "Cajonera {} {}",
                target.protocol().display_name(),
                target.key()
            );
            let mut child = Command::new("secret-tool")
                .args([
                    "store",
                    &format!("--label={label}"),
                    "service",
                    secret_service_name(target),
                    "target",
                    &target.credential_target(),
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

        fn delete_credentials(&self, target: &NetworkTarget) -> Result<(), NetworkError> {
            let _ = Command::new("secret-tool")
                .args([
                    "clear",
                    "service",
                    secret_service_name(target),
                    "target",
                    &target.credential_target(),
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
            target: &NetworkTarget,
            _credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if let NetworkTarget::Rclone(r) = target {
                return rclone::mount(r, cancel);
            }
            #[cfg(target_os = "macos")]
            if let NetworkTarget::Smb(share) = target {
                return browse::mount_macos(share, _credentials, cancel);
            }
            if let NetworkTarget::Sftp(_) = target {
                return Err(NetworkError::BackendUnavailable(
                    "SFTP connections work on Linux and Windows only".to_owned(),
                ));
            }
            Err(NetworkError::BackendUnavailable(
                "unsupported platform".to_owned(),
            ))
        }

        fn disconnect(
            &self,
            target: &NetworkTarget,
            mount_path: &Path,
        ) -> Result<(), NetworkError> {
            if let NetworkTarget::Rclone(_) = target {
                return rclone::unmount(mount_path);
            }
            #[cfg(target_os = "macos")]
            {
                return unmount_macos(mount_path);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = mount_path;
                Err(NetworkError::BackendUnavailable(
                    "unsupported platform".to_owned(),
                ))
            }
        }

        fn load_credentials(
            &self,
            _target: &NetworkTarget,
        ) -> Result<Option<(String, String)>, NetworkError> {
            Ok(None)
        }

        fn store_credentials(
            &self,
            _target: &NetworkTarget,
            _username: &str,
            _password: &str,
        ) -> Result<(), NetworkError> {
            Err(NetworkError::CredentialStoreUnavailable(
                "unsupported platform".to_owned(),
            ))
        }

        fn delete_credentials(&self, _target: &NetworkTarget) -> Result<(), NetworkError> {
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

#[cfg(target_os = "macos")]
fn unmount_macos(mount_path: &Path) -> Result<(), NetworkError> {
    let status = std::process::Command::new("/usr/sbin/diskutil")
        .arg("unmount")
        .arg(mount_path)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| NetworkError::Io(e.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(NetworkError::Io("diskutil unmount failed".to_owned()))
    }
}

/// Disconnect a mounted network location by its local mount path, using `target`
/// when available (e.g. from Cajonera's saved/owned connections) or falling back
/// to the platform's native unmount for the mount path itself.
pub fn disconnect_mount(
    mount_path: &Path,
    target: Option<&NetworkTarget>,
) -> Result<(), NetworkError> {
    if let Some(target) = target {
        return NativeNetworkBackend.disconnect(target, mount_path);
    }
    if mount_path.starts_with(rclone::mount_base_dir()) {
        return rclone::unmount(mount_path);
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(mounts) = std::fs::read_to_string("/proc/self/mountinfo")
            && crate::mounts::mountinfo::parse(&mounts).iter().any(|m| {
                m.mount_point == mount_path && crate::mounts::cloud::is_cloud_fs(&m.fs_type)
            })
        {
            return rclone::unmount(mount_path);
        }
        let status = std::process::Command::new("gio")
            .args(["mount", "-u"])
            .arg(mount_path)
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    NetworkError::BackendUnavailable(
                        "gio (GVfs) is not installed; cannot unmount network share".to_owned(),
                    )
                } else {
                    NetworkError::Io(e.to_string())
                }
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(NetworkError::Io("gio mount -u failed".to_owned()))
        }
    }
    #[cfg(windows)]
    {
        let raw = mount_path.to_string_lossy();
        let trimmed = raw.trim_end_matches(['\\', '/']);
        if trimmed.is_empty() {
            return Err(NetworkError::InvalidAddress);
        }
        cajonera_winshare::network::disconnect_smb(trimmed).map_err(platform::map_err)
    }
    #[cfg(target_os = "macos")]
    {
        unmount_macos(mount_path)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = mount_path;
        Err(NetworkError::BackendUnavailable(
            "unsupported platform".to_owned(),
        ))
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

/// A saved network connection definition (SMB, WebDAV or SFTP). Never stores passwords or secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnection {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub protocol: NetworkProtocol,
    pub server: String,
    #[serde(default)]
    pub share: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub tls: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default)]
    pub remember_credentials: bool,
}

impl SavedConnection {
    /// Validate and convert to a [`NetworkTarget`].
    pub fn to_target(&self) -> Option<NetworkTarget> {
        match self.protocol {
            NetworkProtocol::Smb => {
                let mut root = SmbShare::from_parts(&self.server, &self.share)?;
                root.set_folders(self.folders.clone())?;
                Some(NetworkTarget::Smb(root))
            }
            NetworkProtocol::WebDav => {
                WebDavShare::from_parts(self.tls, &self.server, self.port, &self.share)
                    .map(NetworkTarget::WebDav)
            }
            NetworkProtocol::Sftp => SftpTarget::from_parts(
                self.username.as_deref(),
                &self.server,
                self.port,
                &self.share,
            )
            .map(NetworkTarget::Sftp),
            NetworkProtocol::Rclone => {
                RcloneTarget::from_parts(&self.server, &self.share).map(NetworkTarget::Rclone)
            }
        }
    }

    /// Validate and convert to an [`SmbShare`] if this is an SMB connection.
    pub fn to_share(&self) -> Option<SmbShare> {
        match self.to_target()? {
            NetworkTarget::Smb(share) => Some(share),
            NetworkTarget::WebDav(_) | NetworkTarget::Sftp(_) | NetworkTarget::Rclone(_) => None,
        }
    }

    /// Build a new saved connection from a validated [`NetworkTarget`].
    pub fn from_target(
        target: &NetworkTarget,
        label: Option<String>,
        username: Option<String>,
        remember_credentials: bool,
    ) -> Self {
        let clean_label = label
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| target.default_label());
        let clean_user = username
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        match target {
            NetworkTarget::Smb(share) => Self {
                id: share.key(),
                label: clean_label,
                protocol: NetworkProtocol::Smb,
                server: share.server().to_owned(),
                share: share.share().to_owned(),
                folders: share.folders.clone(),
                port: None,
                tls: false,
                username: clean_user,
                remember_credentials,
            },
            NetworkTarget::WebDav(dav) => Self {
                id: dav.key(),
                label: clean_label,
                protocol: NetworkProtocol::WebDav,
                server: dav.host().to_owned(),
                share: dav.path().to_owned(),
                folders: Vec::new(),
                port: dav.port(),
                tls: dav.tls(),
                username: clean_user,
                remember_credentials,
            },
            NetworkTarget::Sftp(sftp) => Self {
                id: sftp.key(),
                label: clean_label,
                protocol: NetworkProtocol::Sftp,
                server: sftp.host().to_owned(),
                share: sftp.path().to_owned(),
                folders: Vec::new(),
                port: sftp.port(),
                tls: false,
                username: sftp.user().map(str::to_owned).or(clean_user),
                remember_credentials,
            },
            NetworkTarget::Rclone(r) => Self {
                id: r.key(),
                label: clean_label,
                protocol: NetworkProtocol::Rclone,
                server: r.remote().to_owned(),
                share: r.path().to_owned(),
                folders: Vec::new(),
                port: None,
                tls: false,
                username: None,
                remember_credentials: false,
            },
        }
    }

    /// Build a new saved connection from a validated [`SmbShare`].
    pub fn from_share(
        share: &SmbShare,
        label: Option<String>,
        username: Option<String>,
        remember_credentials: bool,
    ) -> Self {
        Self::from_target(
            &NetworkTarget::Smb(share.clone()),
            label,
            username,
            remember_credentials,
        )
    }

    /// Human-readable address for list rows.
    pub fn display_address(&self) -> String {
        self.to_target()
            .map(|t| t.display_address())
            .unwrap_or_else(|| format!("\\\\{}\\{}", self.server, self.share))
    }

    /// Whether `mount_path` corresponds to this saved connection's OS mount point.
    pub fn matches_mount_path(&self, mount_path: &Path) -> bool {
        let Some(target) = self.to_target() else {
            return false;
        };
        if let NetworkTarget::Rclone(r) = &target {
            let expected = rclone::mount_path_for(r);
            #[cfg(windows)]
            {
                return expected
                    .to_string_lossy()
                    .trim_end_matches(['\\', '/'])
                    .eq_ignore_ascii_case(
                        mount_path.to_string_lossy().trim_end_matches(['\\', '/']),
                    );
            }
            #[cfg(not(windows))]
            {
                return expected == mount_path;
            }
        }
        #[cfg(windows)]
        {
            let expected = match target {
                NetworkTarget::Smb(s) => vec![s.unc_path()],
                NetworkTarget::WebDav(d) => vec![d.windows_unc()],
                NetworkTarget::Sftp(s) => vec![s.windows_unc(false), s.windows_unc(true)],
                NetworkTarget::Rclone(_) => unreachable!(),
            };
            let mount = mount_path.to_string_lossy();
            let mount = mount.trim_end_matches(['\\', '/']);
            expected.iter().any(|path| {
                path.trim_end_matches(['\\', '/'])
                    .eq_ignore_ascii_case(mount)
            })
        }
        #[cfg(not(windows))]
        {
            matches_gvfs_mount_path(&target, mount_path)
        }
    }
}

/// Match a path under a Linux GVfs FUSE mount directory (e.g.
/// `smb-share:server=nas,share=media` or `dav:host=webdav.yandex.ru,ssl=true`) against a
/// [`NetworkTarget`].
///
/// GVfs mounts the topmost WebDAV collection it can read, so the target may be a folder
/// below the mount directory: its path is the mount's `prefix` plus the folders after it.
#[cfg(any(not(windows), test))]
fn matches_gvfs_mount_path(target: &NetworkTarget, mount_path: &Path) -> bool {
    let mut components = mount_path.iter().map(|part| part.to_str());
    let Some((scheme, rest)) = components.by_ref().flatten().find_map(|name| {
        name.split_once(':')
            .filter(|(scheme, _)| matches!(*scheme, "smb-share" | "dav" | "sftp"))
    }) else {
        return false;
    };
    let Some(below) = components.collect::<Option<Vec<_>>>() else {
        return false;
    };
    let params: std::collections::BTreeMap<&str, &str> = rest
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .collect();
    match target {
        NetworkTarget::Smb(smb) => {
            scheme == "smb-share"
                && below.is_empty()
                && params
                    .get("server")
                    .is_some_and(|s| s.eq_ignore_ascii_case(smb.server()))
                && params
                    .get("share")
                    .is_some_and(|s| s.eq_ignore_ascii_case(smb.share()))
        }
        NetworkTarget::WebDav(dav) => {
            if scheme != "dav" {
                return false;
            }
            let host_ok = params
                .get("host")
                .is_some_and(|h| h.eq_ignore_ascii_case(dav.host()));
            let ssl_ok = params
                .get("ssl")
                .is_some_and(|s| s.eq_ignore_ascii_case("true"))
                == dav.tls();
            let port_ok = match dav.port() {
                Some(port) => params.get("port").and_then(|p| p.parse::<u16>().ok()) == Some(port),
                None => !params.contains_key("port"),
            };
            let prefix = params.get("prefix").map_or_else(String::new, |prefix| {
                decode_share(prefix).unwrap_or_else(|| (*prefix).to_owned())
            });
            let path_ok = prefix
                .split('/')
                .filter(|part| !part.is_empty())
                .chain(below)
                .eq(dav.path().split('/').filter(|part| !part.is_empty()));
            host_ok && ssl_ok && port_ok && path_ok
        }
        NetworkTarget::Sftp(sftp) => {
            let user = params.get("user").and_then(|user| decode_share(user));
            scheme == "sftp"
                && params
                    .get("host")
                    .is_some_and(|h| h.eq_ignore_ascii_case(sftp.host()))
                && user.as_deref() == sftp.user()
                && params.get("port").and_then(|p| p.parse::<u16>().ok()) == sftp.port()
                && below
                    .into_iter()
                    .eq(sftp.path().split('/').filter(|part| !part.is_empty()))
        }
        NetworkTarget::Rclone(_) => false,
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
                .filter(|c| c.to_target().is_some())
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
            target: &NetworkTarget,
            credentials: Option<&Credentials>,
            cancel: &AtomicBool,
        ) -> Result<ConnectionOutcome, NetworkError> {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let key = target.key();
            let mount_path = match target {
                NetworkTarget::Smb(s) => PathBuf::from(s.unc_path()),
                NetworkTarget::WebDav(d) => PathBuf::from(d.windows_unc()),
                NetworkTarget::Sftp(s) => PathBuf::from(s.windows_unc(false)),
                NetworkTarget::Rclone(r) => rclone::mount_path_for(r),
            };
            let mut list = self.connected.lock().unwrap();
            if list.contains(&key) {
                return Ok(ConnectionOutcome {
                    target: target.clone(),
                    mount_path,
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
                target: target.clone(),
                mount_path,
                owned: true,
            })
        }

        fn disconnect(
            &self,
            target: &NetworkTarget,
            _mount_path: &Path,
        ) -> Result<(), NetworkError> {
            let key = target.key();
            self.connected.lock().unwrap().retain(|k| k != &key);
            Ok(())
        }

        fn load_credentials(
            &self,
            target: &NetworkTarget,
        ) -> Result<Option<(String, String)>, NetworkError> {
            Ok(self
                .creds
                .lock()
                .unwrap()
                .get(&target.credential_target())
                .cloned())
        }

        fn store_credentials(
            &self,
            target: &NetworkTarget,
            username: &str,
            password: &str,
        ) -> Result<(), NetworkError> {
            self.creds.lock().unwrap().insert(
                target.credential_target(),
                (username.to_owned(), password.to_owned()),
            );
            Ok(())
        }

        fn delete_credentials(&self, target: &NetworkTarget) -> Result<(), NetworkError> {
            self.creds
                .lock()
                .unwrap()
                .remove(&target.credential_target());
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
            ..Default::default()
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
        let target = NetworkTarget::parse(r"\\nas.local\Public").unwrap();
        let cancel = AtomicBool::new(false);

        let first = backend.connect(&target, None, &cancel).unwrap();
        assert!(first.owned);

        // Second connect sees it as already connected -> owned = false
        let second = backend.connect(&target, None, &cancel).unwrap();
        assert!(!second.owned);

        // Disconnect removes it
        backend.disconnect(&target, &first.mount_path).unwrap();

        // Cancelled connect returns Cancelled
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            backend.connect(&target, None, &cancelled),
            Err(NetworkError::Cancelled)
        );
    }

    #[test]
    fn webdav_parses_urls_and_formats_platform_paths() {
        let https = WebDavShare::parse("https://cloud.example.com/remote.php/dav/files/alice/")
            .expect("valid https webdav");
        assert!(https.tls());
        assert_eq!(https.host(), "cloud.example.com");
        assert_eq!(https.port(), None);
        assert_eq!(https.path(), "remote.php/dav/files/alice");
        assert_eq!(
            https.http_url(),
            "https://cloud.example.com/remote.php/dav/files/alice"
        );
        assert_eq!(
            https.dav_uri(),
            "davs://cloud.example.com/remote.php/dav/files/alice"
        );
        assert_eq!(
            https.windows_unc(),
            r"\\cloud.example.com@SSL\DavWWWRoot\remote.php\dav\files\alice"
        );

        // Default port 443 normalizes away, matching davs://
        let davs_default =
            WebDavShare::parse("DAVS://cloud.example.com:443/remote.php/dav/files/alice").unwrap();
        assert_eq!(https, davs_default);

        // Custom port + percent-encoded space
        let custom = WebDavShare::parse("http://nas.local:8080/My%20Files/").unwrap();
        assert!(!custom.tls());
        assert_eq!(custom.port(), Some(8080));
        assert_eq!(custom.path(), "My Files");
        assert_eq!(custom.http_url(), "http://nas.local:8080/My%20Files");
        assert_eq!(custom.dav_uri(), "dav://nas.local:8080/My%20Files");
        assert_eq!(
            custom.windows_unc(),
            r"\\nas.local@8080\DavWWWRoot\My Files"
        );

        // Root path
        let root = WebDavShare::parse("https://webdav.example.com:8443/").unwrap();
        assert_eq!(root.path(), "");
        assert_eq!(root.http_url(), "https://webdav.example.com:8443");
        assert_eq!(
            root.windows_unc(),
            r"\\webdav.example.com@SSL@8443\DavWWWRoot"
        );
    }

    #[test]
    fn webdav_rejects_credentials_traversal_and_invalid_urls() {
        for value in [
            "https://user:pass@cloud.example.com/dav",
            "https://cloud.example.com/dav?token=1",
            "https://cloud.example.com/dav#frag",
            "https://cloud.example.com/../etc",
            "https://cloud.example.com/dav/%2e%2e/secret",
            "https://cloud.example.com:0/dav",
            "https://cloud.example.com:99999/dav",
            "https://cloud.example.com:/dav",
            "https:///dav",
            "https://cloud.example.com\\dav",
            "ftp://cloud.example.com/dav",
        ] {
            assert!(WebDavShare::parse(value).is_none(), "{value:?}");
        }
    }

    #[test]
    fn saved_connections_support_webdav_and_legacy_smb_v1() {
        let dir = tempfile::tempdir().unwrap();
        let store = SavedConnectionsStore::new(dir.path().join("network_connections.toml"));

        // Legacy v1 SMB entry without `protocol`, `port`, or `tls` fields.
        std::fs::write(
            store.path(),
            r#"
version = 1

[[connections]]
id = "nas.local/media"
label = "Home NAS"
server = "nas.local"
share = "Media"
username = "alice"
remember_credentials = true
"#,
        )
        .unwrap();

        let loaded = store.load();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].protocol, NetworkProtocol::Smb);
        assert!(matches!(loaded[0].to_target(), Some(NetworkTarget::Smb(_))));

        // Add a WebDAV connection alongside it.
        let dav = NetworkTarget::parse("https://cloud.example.com:8443/dav/docs").unwrap();
        let dav_conn = SavedConnection::from_target(
            &dav,
            Some("Nextcloud".to_owned()),
            Some("bob".to_owned()),
            true,
        );
        let list = store.upsert(dav_conn.clone()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1], dav_conn);
        assert_eq!(list[1].protocol, NetworkProtocol::WebDav);
        assert_eq!(list[1].to_target(), Some(dav));
    }

    #[test]
    fn gvfs_mount_path_matches_smb_and_webdav_targets() {
        let smb = NetworkTarget::parse("smb://nas.local/Media").unwrap();
        assert!(matches_gvfs_mount_path(
            &smb,
            Path::new("/run/user/1000/gvfs/smb-share:server=nas.local,share=media")
        ));
        assert!(!matches_gvfs_mount_path(
            &smb,
            Path::new("/run/user/1000/gvfs/smb-share:server=nas.local,share=other")
        ));

        let dav = NetworkTarget::parse("https://webdav.yandex.ru").unwrap();
        assert!(matches_gvfs_mount_path(
            &dav,
            Path::new("/run/user/1000/gvfs/dav:host=webdav.yandex.ru,ssl=true")
        ));
        assert!(!matches_gvfs_mount_path(
            &dav,
            Path::new("/run/user/1000/gvfs/dav:host=webdav.yandex.ru,ssl=false")
        ));

        let dav_sub =
            NetworkTarget::parse("https://cloud.example.com:8443/remote.php/dav/files/alice")
                .unwrap();
        assert!(matches_gvfs_mount_path(
            &dav_sub,
            Path::new(
                "/run/user/1000/gvfs/dav:host=cloud.example.com,port=8443,ssl=true,prefix=%2Fremote.php%2Fdav%2Ffiles%2Falice"
            )
        ));

        // GVfs mounted a parent collection: only the saved folder itself matches.
        let parent = Path::new(
            "/run/user/1000/gvfs/dav:host=cloud.example.com,port=8443,ssl=true,prefix=%2Fremote.php%2Fdav",
        );
        assert!(matches_gvfs_mount_path(
            &dav_sub,
            &parent.join("files/alice")
        ));
        assert!(!matches_gvfs_mount_path(&dav_sub, parent));
        assert!(!matches_gvfs_mount_path(&dav_sub, &parent.join("files")));
        assert!(!matches_gvfs_mount_path(
            &dav_sub,
            &parent.join("files/alice/docs")
        ));
        assert!(!matches_gvfs_mount_path(
            &smb,
            Path::new("/run/user/1000/gvfs/smb-share:server=nas.local,share=media/photos")
        ));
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
