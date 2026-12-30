use super::{Credentials, NetworkError, SmbShare, decode_share, strip_scheme_ci};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// A server is a browse request, never a mount or keyring key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmbServer(String);

fn split_address(input: &str) -> Option<(&str, char)> {
    let input = input.trim();
    if let Some(rest) = strip_scheme_ci(input, "smb://") {
        Some((rest.trim_end_matches('/'), '/'))
    } else {
        Some((input.strip_prefix(r"\\")?.trim_end_matches('\\'), '\\'))
    }
}

impl SmbServer {
    pub fn parse(input: &str) -> Option<Self> {
        let host = split_address(input).map_or_else(|| input.trim(), |(host, _)| host);
        if host.is_empty()
            || host.starts_with('-')
            || !host
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
            || matches!(host, "." | "..")
        {
            return None;
        }
        Some(Self(host.to_owned()))
    }

    pub fn shares(
        &self,
        credentials: &Credentials,
        cancel: &AtomicBool,
    ) -> Result<Vec<SmbShare>, NetworkError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NetworkError::Cancelled);
        }
        let mut names = enumerate(&self.0, credentials, cancel)?;
        names.sort_by_cached_key(|n| n.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Ok(names
            .into_iter()
            .filter(|n| !n.ends_with('$') && n.trim() == n && !n.contains(['/', '\\']))
            .filter_map(|name| SmbShare::from_parts(&self.0, &name))
            .take(512)
            .collect())
    }
}

impl SmbShare {
    pub(super) fn location(input: &str) -> Option<Self> {
        let (rest, sep) = split_address(input)?;
        let mut parts = rest.split(sep);
        let host = parts.next()?;
        let name = parts.next()?;
        let mut root = if sep == '/' {
            Self::parse(&format!("smb://{host}/{name}"))?
        } else {
            Self::parse(&format!(r"\\{host}\{name}"))?
        };
        root.set_folders(
            parts
                .map(|p| {
                    if sep == '/' {
                        decode_share(p)
                    } else {
                        Some(p.to_owned())
                    }
                })
                .collect::<Option<_>>()?,
        )?;
        Some(root)
    }

    pub(super) fn set_folders(&mut self, folders: Vec<String>) -> Option<()> {
        for name in &folders {
            if name.is_empty()
                || name.ends_with(['.', ' '])
                || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
                || name.chars().any(char::is_control)
            {
                return None;
            }
        }
        self.folders = folders;
        Some(())
    }

    /// Keep connection ownership at the mount root even when opening a child.
    pub fn open_path(&self, root: &Path) -> std::path::PathBuf {
        self.folders
            .iter()
            .fold(root.to_owned(), |path, part| path.join(part))
    }
}

#[cfg(windows)]
fn enumerate(
    host: &str,
    _: &Credentials,
    cancel: &AtomicBool,
) -> Result<Vec<String>, NetworkError> {
    cajonera_winshare::network::disk_shares(host, cancel).map_err(super::platform::map_err)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn enumerate(
    host: &str,
    credentials: &Credentials,
    cancel: &AtomicBool,
) -> Result<Vec<String>, NetworkError> {
    use std::process::Command;
    let mut cmd;
    #[cfg(target_os = "linux")]
    let mut password: Option<&str> = None;
    #[cfg(target_os = "macos")]
    let password: Option<&str> = None;
    #[cfg(target_os = "linux")]
    {
        cmd = Command::new("smbclient");
        cmd.args(["-g", "-L", host, "-t", "12"]);
        if let Some(user) = credentials.username.as_deref() {
            if user.contains(['%', '\n', '\r']) {
                return Err(NetworkError::AuthRequired);
            }
            cmd.args(["-U", user]);
            if let Some(pass) = credentials.password.as_deref() {
                if pass.contains(['\n', '\r']) || pass.len() > 1024 {
                    return Err(NetworkError::AuthRequired);
                }
                cmd.env("PASSWD_FD", "0");
                password = Some(pass);
            }
        }
        if password.is_none() {
            cmd.arg("-N");
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = credentials;
        cmd = Command::new("/usr/bin/smbutil");
        cmd.args(["view", "-N", &format!("//{host}")]);
    }
    let result = run(&mut cmd, password, cancel);
    #[cfg(target_os = "linux")]
    if matches!(result, Err(NetworkError::BackendUnavailable(_))) {
        // GNOME installations may have only GVfs. Browse its virtual server mount.
        let uri = format!("smb://{host}/");
        let list = || run(Command::new("gio").args(["list", &uri]), None, cancel);
        let text = match list() {
            Ok(text) => text,
            Err(NetworkError::Unreachable) => {
                let input = credentials
                    .username
                    .as_deref()
                    .map(|user| format!("{user}\n\n{}", password.unwrap_or_default()));
                run(
                    Command::new("gio").args(["mount", &uri]),
                    input.as_deref(),
                    cancel,
                )?;
                list()?
            }
            Err(err) => return Err(err),
        };
        return Ok(text.lines().map(str::to_owned).collect());
    }
    result.map(|text| parse_list(&text, cfg!(target_os = "macos")))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run(
    cmd: &mut std::process::Command,
    input: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, NetworkError> {
    use std::{
        io::{Read, Write},
        process::Stdio,
        time::{Duration, Instant},
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(NetworkError::Cancelled);
    }
    let mut child = cmd
        .env("LC_MESSAGES", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| NetworkError::BackendUnavailable("SMB".into()))?;
    if let Some(mut pipe) = child.stdin.take()
        && let Some(pass) = input
    {
        let _ = writeln!(pipe, "{pass}");
    }
    let stdout = child.stdout.take().expect("piped stdout");
    // Drain while waiting so large browse lists cannot fill the pipe and deadlock.
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        stdout
            .take(1024 * 1024)
            .read_to_end(&mut data)
            .map(|_| data)
    });
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancel.load(Ordering::Relaxed) {
                NetworkError::Cancelled
            } else {
                NetworkError::Unreachable
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader
                    .join()
                    .ok()
                    .and_then(Result::ok)
                    .ok_or(NetworkError::Unreachable)?;
                let text = String::from_utf8_lossy(&bytes);
                if !status.success() {
                    return Err(
                        if text.contains("LOGON_FAILURE") || text.contains("ACCESS_DENIED") {
                            NetworkError::AuthRequired
                        } else {
                            NetworkError::Unreachable
                        },
                    );
                }
                return Ok(text.into_owned());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => return Err(NetworkError::Unreachable),
        }
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn parse_list(text: &str, mac: bool) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            if mac {
                let (name, rest) = line.rsplit_once(" Disk")?;
                if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                    return None;
                }
                Some(name.trim_end().to_owned())
            } else {
                let (name, _) = line.strip_prefix("Disk|")?.split_once('|')?;
                Some(name.to_owned())
            }
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn enumerate(_: &str, _: &Credentials, _: &AtomicBool) -> Result<Vec<String>, NetworkError> {
    Err(NetworkError::BackendUnavailable("SMB".into()))
}

/// Let macOS handle the volume and any interactive authentication. Never claim
/// ownership: Standard Additions can return an already mounted system volume.
#[cfg(target_os = "macos")]
pub(super) fn mount_macos(
    share: &SmbShare,
    creds: Option<&Credentials>,
    cancel: &AtomicBool,
) -> Result<super::ConnectionOutcome, NetworkError> {
    const SCRIPT: &str = r#"
ObjC.import('Foundation')
const app = Application.currentApplication()
app.includeStandardAdditions = true
const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile
const request = JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding)))
const options = {}
if (request.user) options.asUserName = request.user
if (request.password) options.withPassword = request.password
app.mountVolume(request.uri, options).toString()
"#;
    let input=serde_json::json!({"uri":share.smb_uri(),"user":creds.and_then(|c|c.username.as_deref()),"password":creds.and_then(|c|c.password.as_deref())}).to_string();
    let path = run(
        std::process::Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", SCRIPT]),
        Some(&input),
        cancel,
    )?;
    let mount_path = std::path::PathBuf::from(path.trim_end_matches('\n'));
    if !mount_path.is_absolute() || !mount_path.is_dir() {
        return Err(NetworkError::NoLocalPath("SMB".into()));
    }
    Ok(super::ConnectionOutcome {
        target: super::NetworkTarget::Smb(share.clone()),
        mount_path,
        owned: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{NetworkTarget, SavedConnection};

    #[test]
    fn both_discovery_forms_browse_without_creating_a_mount() {
        for input in [
            "192.0.2.1",
            "smb://192.0.2.1",
            "SMB://192.0.2.1/",
            r"\\192.0.2.1\",
            r"\\192.0.2.1",
        ] {
            let server = SmbServer::parse(input).unwrap();
            assert_eq!(server.0, "192.0.2.1");
            assert!(NetworkTarget::parse(input).is_none());
            assert_eq!(
                server.shares(&Credentials::default(), &AtomicBool::new(true)),
                Err(NetworkError::Cancelled)
            );
        }
        for bad in [
            "smb://",
            "smb://-L",
            "smb://u:p@nas",
            "smb://nas/share",
            "smb://nas?x",
            "smb://..",
        ] {
            assert!(SmbServer::parse(bad).is_none());
        }
    }

    #[test]
    fn saved_folder_opens_below_the_same_mount() {
        let target = NetworkTarget::parse("smb://nas/Photos/Family%20Albums/June/").unwrap();
        assert_eq!(
            Some(target.clone()),
            NetworkTarget::parse(r"\\nas\Photos\Family Albums\June")
        );
        assert_eq!(
            Some(target.clone()),
            NetworkTarget::parse(&target.display_address())
        );
        let mut saved = SavedConnection::from_target(&target, None, None, false);
        assert_eq!(saved.to_target(), Some(target.clone()));
        let NetworkTarget::Smb(share) = target else {
            panic!()
        };
        assert_eq!(share.smb_uri(), "smb://nas/Photos");
        assert_eq!(
            share.open_path(Path::new("root")),
            Path::new("root").join("Family Albums").join("June")
        );
        saved.folders = vec!["..".into()];
        assert!(saved.to_target().is_none());
    }

    #[test]
    fn rejects_traversal_and_separators_after_decoding() {
        for part in [
            "..",
            ".",
            "%2e%2e",
            "%2fother",
            "x%5cy",
            "C%3A",
            "%00",
            "x//y",
            "../escape",
            "%ff",
        ] {
            assert!(
                NetworkTarget::parse(&format!("smb://nas/share/{part}")).is_none(),
                "{part}"
            );
        }
    }

    #[test]
    fn lists_only_disk_records() {
        assert_eq!(
            parse_list(
                "Disk|Family Photos|comment\nIPC|IPC$|\nPrinter|p|\nSMB1 disabled",
                false
            ),
            ["Family Photos"]
        );
        assert_eq!(
            parse_list(
                "Share Type Comment\nFamily Photos    Disk    Documents\nLaser    Printer   \n",
                true
            ),
            ["Family Photos"]
        );
    }
}
