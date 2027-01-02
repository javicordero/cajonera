//! Rclone remote parsing, discovery (`rclone listremotes`), and on-demand mounting.
//!
//! Delegating cloud remotes (Google Drive, OneDrive, Dropbox, Proton Drive, S3…) to the
//! user's installed `rclone` binary lets Cajonera browse online cloud storage as a regular
//! mounted folder on Linux, Windows (via WinFsp), and macOS without embedding OAuth
//! credentials or maintaining a separate virtual filesystem per provider.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::{
    ConnectionOutcome, NetworkError, NetworkTarget, decode_path, encode_path, strip_scheme_ci,
};
use crate::events::Volume;
use crate::mounts::cloud::CLOUD_MOUNT;

const RCLONE_UNAVAILABLE_HINT: &str = "rclone is not installed; install rclone and configure your cloud remote (e.g. `rclone config`)";

/// A validated rclone remote target (`rclone://<remote>[/<path>]` or `<remote>:[<path>]`).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct RcloneTarget {
    remote: String,
    /// Normalized subpath without leading or trailing slashes (empty for remote root).
    path: String,
}

fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    ':' | '/' | '\\' | '?' | '#' | '*' | '"' | '<' | '>' | '|' | '@'
                )
        })
}

/// Validate a plain (non-URL-encoded) rclone subpath such as `Work/100% Done`.
/// Rejects `.`, `..`, control characters, and cross-platform invalid path characters
/// without percent-decoding `%`.
fn validate_plain_path(raw_path: &str) -> Option<String> {
    let mut segments = Vec::new();
    for seg in raw_path.split('/').filter(|seg| !seg.is_empty()) {
        if seg == "."
            || seg == ".."
            || seg.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' | ':')
            })
        {
            return None;
        }
        segments.push(seg);
    }
    Some(segments.join("/"))
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

impl RcloneTarget {
    /// Parse an explicit `rclone://remote[/path]` URL or `remote:[path]` spec.
    /// Rejects flags (`-`), control characters, query strings, fragments, and `..` segments.
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() || trimmed.contains(['\\', '?', '#']) {
            return None;
        }
        if let Some(rest) = strip_scheme_ci(trimmed, "rclone://") {
            let (remote, raw_path) = rest.split_once('/').unwrap_or((rest, ""));
            if !valid_remote_name(remote) {
                return None;
            }
            let path = decode_path(raw_path)?;
            return Some(Self {
                remote: remote.to_owned(),
                path,
            });
        }
        // Reject other URL schemes like https:// or smb://.
        if trimmed.contains("://") {
            return None;
        }
        let (remote, raw_path) = trimmed.split_once(':')?;
        if !valid_remote_name(remote) {
            return None;
        }
        let path = validate_plain_path(raw_path.trim_start_matches('/'))?;
        Some(Self {
            remote: remote.to_owned(),
            path,
        })
    }

    /// Parse what users type when the Cloud (rclone) tab is selected: accepts `gdrive`,
    /// `gdrive:`, `gdrive:Work`, or `rclone://gdrive/Work`.
    pub fn parse_loose(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.contains(':') {
            Self::parse(trimmed)
        } else {
            Self::parse(&format!("{trimmed}:"))
        }
    }

    /// Construct from already-separated remote name and subpath.
    pub fn from_parts(remote: &str, path: &str) -> Option<Self> {
        let remote = remote.trim().trim_end_matches(':');
        let path = path.trim().trim_matches('/');
        if path.is_empty() {
            Self::parse(&format!("{remote}:"))
        } else {
            Self::parse(&format!("{remote}:{path}"))
        }
    }

    pub fn remote(&self) -> &str {
        &self.remote
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Rclone CLI spec (`remote:` or `remote:path/to/dir`).
    pub fn remote_spec(&self) -> String {
        if self.path.is_empty() {
            format!("{}:", self.remote)
        } else {
            format!("{}:{}", self.remote, self.path)
        }
    }

    /// Canonical `rclone://remote[/path]` URL.
    pub fn url(&self) -> String {
        format!("rclone://{}{}", self.remote, encode_path(&self.path))
    }

    /// Stable, case-insensitive key for deduplication and saved connections.
    pub fn key(&self) -> String {
        let remote = self.remote.to_ascii_lowercase();
        if self.path.is_empty() {
            format!("rclone:{remote}")
        } else {
            format!("rclone:{remote}/{}", self.path.to_ascii_lowercase())
        }
    }

    /// Safe, collision-free folder name under Cajonera's rclone mount base directory.
    pub fn mount_dir_name(&self) -> String {
        let raw = if self.path.is_empty() {
            self.remote.clone()
        } else {
            format!("{}__{}", self.remote, self.path.replace('/', "_"))
        };
        let sanitized: String = raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let prefix = if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
            "remote"
        } else {
            sanitized.as_str()
        };
        let hash = fnv1a_32(self.key().as_bytes());
        format!("{prefix}-{hash:08x}")
    }
}

/// One remote reported by `rclone listremotes --long`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RcloneRemote {
    pub name: String,
    pub kind: String,
}

impl RcloneRemote {
    /// Friendly provider name for common rclone backends.
    pub fn display_kind(&self) -> &str {
        match self.kind.as_str() {
            "drive" => "Google Drive",
            "onedrive" => "OneDrive",
            "dropbox" => "Dropbox",
            "protondrive" => "Proton Drive",
            "mega" => "MEGA",
            "pcloud" => "pCloud",
            "box" => "Box",
            "icloud" | "iclouddrive" => "iCloud Drive",
            "s3" => "S3",
            "webdav" => "WebDAV",
            "sftp" => "SFTP",
            "ftp" => "FTP",
            "smb" => "SMB",
            other => other,
        }
    }
}

/// Parse the stdout of `rclone listremotes --long` (lines such as `gdrive:   drive`).
pub fn parse_listremotes_long(stdout: &str) -> Vec<RcloneRemote> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((name, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !valid_remote_name(name) {
            continue;
        }
        let kind = rest.split_whitespace().next().unwrap_or("").trim();
        out.push(RcloneRemote {
            name: name.to_owned(),
            kind: kind.to_owned(),
        });
    }
    out
}

/// List configured rclone remotes by running `rclone listremotes --long`.
pub fn discover_remotes(cancel: &AtomicBool) -> Result<Vec<RcloneRemote>, NetworkError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(NetworkError::Cancelled);
    }
    let mut child = Command::new("rclone")
        .args(["listremotes", "--long"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                NetworkError::BackendUnavailable(RCLONE_UNAVAILABLE_HINT.to_owned())
            } else {
                NetworkError::Io(e.to_string())
            }
        })?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(NetworkError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => return Err(NetworkError::Io(e.to_string())),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| NetworkError::Io(e.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(NetworkError::Io(if stderr.is_empty() {
            "rclone listremotes failed".to_owned()
        } else {
            stderr
        }));
    }
    Ok(parse_listremotes_long(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

struct ActiveRcloneMount {
    child: Child,
    label: String,
    remote_spec: String,
}

static ACTIVE_MOUNTS: LazyLock<Mutex<HashMap<PathBuf, ActiveRcloneMount>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Base directory where Cajonera creates mount points for on-demand `rclone mount` sessions.
pub fn mount_base_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
            && !runtime.is_empty()
        {
            return PathBuf::from(runtime).join("cajonera").join("rclone");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME")
            && !home.is_empty()
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join("cajonera")
                .join("rclone");
        }
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA")
            && !local.is_empty()
        {
            return PathBuf::from(local).join("cajonera").join("rclone");
        }
    }
    std::env::temp_dir().join("cajonera-rclone")
}

/// Deterministic mount point path for a given [`RcloneTarget`].
pub fn mount_path_for(target: &RcloneTarget) -> PathBuf {
    mount_base_dir().join(target.mount_dir_name())
}

/// Currently active Cajonera-owned rclone mounts, ready for inclusion in the volume snapshot.
pub fn active_mounts() -> Vec<Volume> {
    let Ok(mut map) = ACTIVE_MOUNTS.lock() else {
        return Vec::new();
    };
    map.retain(|_, entry| entry.child.try_wait().ok().flatten().is_none());
    map.iter()
        .map(|(path, entry)| Volume {
            id: path.to_string_lossy().into_owned(),
            label: entry.label.clone(),
            mount_point: path.clone(),
            fs_type: Some(CLOUD_MOUNT.to_owned()),
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: Some(PathBuf::from(&entry.remote_spec)),
            health: None,
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn existing_linux_rclone_mount(remote_spec: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let target = remote_spec.trim_end_matches('/');
    crate::mounts::mountinfo::parse(&text)
        .into_iter()
        .find(|m| {
            m.fs_type == crate::mounts::cloud::RCLONE_FS && m.source.trim_end_matches('/') == target
        })
        .map(|m| m.mount_point)
}

#[cfg(target_os = "linux")]
fn is_mounted_linux(mount_point: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    crate::mounts::mountinfo::parse(&text)
        .into_iter()
        .any(|m| m.mount_point == mount_point && m.fs_type == crate::mounts::cloud::RCLONE_FS)
}

#[cfg(target_os = "macos")]
fn is_mounted_macos(mount_point: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = mount_point.parent() else {
        return false;
    };
    let (Ok(mp_meta), Ok(parent_meta)) =
        (std::fs::metadata(mount_point), std::fs::metadata(parent))
    else {
        return false;
    };
    mp_meta.dev() != parent_meta.dev()
}

/// Mount an [`RcloneTarget`] via `rclone mount` and wait (cancellably) until ready.
pub fn mount(
    target: &RcloneTarget,
    cancel: &AtomicBool,
) -> Result<ConnectionOutcome, NetworkError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(NetworkError::Cancelled);
    }

    let remote_spec = target.remote_spec();
    let mount_path = mount_path_for(target);

    // Reuse an already-live mount owned by this Cajonera process.
    if let Ok(mut map) = ACTIVE_MOUNTS.lock()
        && let Some(entry) = map.get_mut(&mount_path)
    {
        if entry.child.try_wait().ok().flatten().is_none() {
            return Ok(ConnectionOutcome {
                target: NetworkTarget::Rclone(target.clone()),
                mount_path,
                owned: false,
            });
        }
        map.remove(&mount_path);
    }

    // On Linux, reuse any pre-existing `fuse.rclone` mount of the same remote.
    #[cfg(target_os = "linux")]
    if let Some(existing) = existing_linux_rclone_mount(&remote_spec) {
        return Ok(ConnectionOutcome {
            target: NetworkTarget::Rclone(target.clone()),
            mount_path: existing,
            owned: false,
        });
    }

    let base = mount_base_dir();
    std::fs::create_dir_all(&base).map_err(|e| NetworkError::Io(e.to_string()))?;

    // WinFsp requires the mount folder NOT to exist before `rclone mount` creates it.
    // Linux/macOS FUSE requires the mount folder to exist.
    #[cfg(windows)]
    {
        if mount_path.exists() {
            std::fs::remove_dir(&mount_path).map_err(|e| {
                NetworkError::Io(format!(
                    "mount point {} already exists and could not be cleared: {e}",
                    mount_path.display()
                ))
            })?;
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::create_dir_all(&mount_path).map_err(|e| NetworkError::Io(e.to_string()))?;
    }

    let mut child = Command::new("rclone")
        .args(["mount", &remote_spec])
        .arg(&mount_path)
        .args(["--vfs-cache-mode", "writes", "--dir-cache-time", "2m"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                NetworkError::BackendUnavailable(RCLONE_UNAVAILABLE_HINT.to_owned())
            } else {
                NetworkError::Io(e.to_string())
            }
        })?;

    // Continuously drain stderr on a background thread so rclone can never stall
    // on a full pipe buffer while mounted, keeping up to 16 KiB for error diagnostics.
    let stderr_buf = std::sync::Arc::new(Mutex::new(Vec::<u8>::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let buf = std::sync::Arc::clone(&stderr_buf);
        let _ = std::thread::Builder::new()
            .name("cajonera-rclone-stderr".into())
            .spawn(move || {
                use std::io::Read;
                let mut chunk = [0u8; 4096];
                while let Ok(n @ 1..) = stderr.read(&mut chunk) {
                    if let Ok(mut guard) = buf.lock()
                        && guard.len() < 16 * 1024
                    {
                        let take = n.min(16 * 1024 - guard.len());
                        guard.extend_from_slice(&chunk[..take]);
                    }
                }
            });
    }

    let deadline = Instant::now() + Duration::from_secs(12);
    let mut ready = false;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(NetworkError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(_status)) => {
                // Give the stderr drainer a moment to capture the final error line.
                std::thread::sleep(Duration::from_millis(30));
                let stderr = stderr_buf
                    .lock()
                    .map(|g| String::from_utf8_lossy(&g).trim().to_owned())
                    .unwrap_or_default();
                let lower = stderr.to_ascii_lowercase();
                if lower.contains("winfsp")
                    || lower.contains("fusermount")
                    || lower.contains("macfuse")
                {
                    return Err(NetworkError::BackendUnavailable(stderr));
                }
                return Err(NetworkError::Io(if stderr.is_empty() {
                    "rclone mount exited unexpectedly".to_owned()
                } else {
                    stderr
                }));
            }
            Ok(None) => {}
            Err(e) => return Err(NetworkError::Io(e.to_string())),
        }

        #[cfg(target_os = "linux")]
        if is_mounted_linux(&mount_path) {
            ready = true;
            break;
        }
        #[cfg(windows)]
        if mount_path.is_dir() && std::fs::read_dir(&mount_path).is_ok() {
            ready = true;
            break;
        }
        #[cfg(target_os = "macos")]
        if is_mounted_macos(&mount_path) {
            ready = true;
            break;
        }

        std::thread::sleep(Duration::from_millis(100));
    }

    if !ready {
        let _ = child.kill();
        let _ = child.wait();
        return Err(NetworkError::Io(
            "timed out waiting for rclone mount to become ready".to_owned(),
        ));
    }

    let label = if target.path().is_empty() {
        target.remote().to_owned()
    } else {
        format!("{} ({})", target.path(), target.remote())
    };
    if let Ok(mut map) = ACTIVE_MOUNTS.lock() {
        map.insert(
            mount_path.clone(),
            ActiveRcloneMount {
                child,
                label,
                remote_spec,
            },
        );
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = unmount(&mount_path);
        return Err(NetworkError::Cancelled);
    }

    Ok(ConnectionOutcome {
        target: NetworkTarget::Rclone(target.clone()),
        mount_path,
        owned: true,
    })
}

/// Unmount a cloud FUSE mount point (Cajonera-owned or user-mounted `rclone`/`ocamlfuse`).
pub fn unmount(mount_path: &Path) -> Result<(), NetworkError> {
    let tracked = ACTIVE_MOUNTS
        .lock()
        .ok()
        .and_then(|mut map| map.remove(mount_path));

    #[cfg(target_os = "linux")]
    {
        let unmounted = run_first_ok(
            &[
                ("fusermount3", &["-u"][..]),
                ("fusermount", &["-u"][..]),
                ("umount", &[][..]),
            ],
            mount_path,
        );
        if let Some(mut entry) = tracked {
            let _ = entry.child.kill();
            let _ = entry.child.wait();
        }
        if !unmounted {
            return Err(NetworkError::Io(
                "could not unmount cloud mount (it may be busy)".to_owned(),
            ));
        }
        if mount_path.starts_with(mount_base_dir()) {
            let _ = std::fs::remove_dir(mount_path);
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let unmounted = run_first_ok(
            &[
                ("/usr/sbin/diskutil", &["unmount"][..]),
                ("umount", &[][..]),
            ],
            mount_path,
        );
        if let Some(mut entry) = tracked {
            let _ = entry.child.kill();
            let _ = entry.child.wait();
        }
        if !unmounted {
            return Err(NetworkError::Io("could not unmount cloud mount".to_owned()));
        }
        if mount_path.starts_with(mount_base_dir()) {
            let _ = std::fs::remove_dir(mount_path);
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        if let Some(mut entry) = tracked {
            let _ = entry.child.kill();
            let _ = entry.child.wait();
            Ok(())
        } else {
            Err(NetworkError::NotOwned)
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (mount_path, tracked);
        Err(NetworkError::BackendUnavailable(
            "unsupported platform".to_owned(),
        ))
    }
}

/// Unmount and stop every Cajonera-owned rclone mount (called on process exit).
pub fn shutdown_all() {
    let paths: Vec<PathBuf> = ACTIVE_MOUNTS
        .lock()
        .ok()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default();
    for path in paths {
        let _ = unmount(&path);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run_first_ok(commands: &[(&str, &[&str])], mount_path: &Path) -> bool {
    for (bin, args) in commands {
        let ok = Command::new(bin)
            .args(*args)
            .arg(mount_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rclone_urls_and_specs() {
        let a = RcloneTarget::parse("rclone://gdrive/Work/2027").unwrap();
        assert_eq!(a.remote(), "gdrive");
        assert_eq!(a.path(), "Work/2027");
        assert_eq!(a.remote_spec(), "gdrive:Work/2027");
        assert_eq!(a.url(), "rclone://gdrive/Work/2027");
        assert_eq!(a.key(), "rclone:gdrive/work/2027");

        let b = RcloneTarget::parse("gdrive:").unwrap();
        assert_eq!(b.remote(), "gdrive");
        assert_eq!(b.path(), "");
        assert_eq!(b.remote_spec(), "gdrive:");
        assert_eq!(b.url(), "rclone://gdrive");

        let c = RcloneTarget::parse_loose("gdrive").unwrap();
        assert_eq!(c, b);

        let d = RcloneTarget::parse("my-drive:Photos/Summer").unwrap();
        assert_eq!(d.remote(), "my-drive");
        assert_eq!(d.path(), "Photos/Summer");

        // Plain `remote:path` specs keep `%` literally without URL percent-decoding.
        let e = RcloneTarget::parse("gdrive:Reports/100% Done").unwrap();
        assert_eq!(e.path(), "Reports/100% Done");

        // Distinct remotes/paths that sanitize to the same characters still get unique mount dirs.
        let f1 = RcloneTarget::parse("gdrive:a/b").unwrap();
        let f2 = RcloneTarget::parse("gdrive:a_b").unwrap();
        assert_ne!(f1.mount_dir_name(), f2.mount_dir_name());
    }

    #[test]
    fn rejects_unsafe_rclone_inputs() {
        assert!(RcloneTarget::parse("").is_none());
        assert!(RcloneTarget::parse("-flag:").is_none());
        assert!(RcloneTarget::parse("rclone://-flag").is_none());
        assert!(RcloneTarget::parse("gdrive:../secret").is_none());
        assert!(RcloneTarget::parse("https://example.com").is_none());
        assert!(RcloneTarget::parse("smb://server/share").is_none());
        assert!(RcloneTarget::parse("gdrive:foo?bar=1").is_none());
        assert!(RcloneTarget::parse("user@gdrive:").is_none());
    }

    #[test]
    fn parses_listremotes_long_output() {
        let sample = "\
gdrive:              drive
work-onedrive:       onedrive
personal-dropbox:    dropbox
-invalid:            drive
";
        let remotes = parse_listremotes_long(sample);
        assert_eq!(remotes.len(), 3);
        assert_eq!(remotes[0].name, "gdrive");
        assert_eq!(remotes[0].display_kind(), "Google Drive");
        assert_eq!(remotes[1].name, "work-onedrive");
        assert_eq!(remotes[1].display_kind(), "OneDrive");
        assert_eq!(remotes[2].name, "personal-dropbox");
        assert_eq!(remotes[2].display_kind(), "Dropbox");
    }
}
