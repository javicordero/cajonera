//! SFTP addresses and the prompts `gio mount` prints while it opens one.

use super::{decode_path, encode_path, encode_share, parse_host_port, strip_scheme_ci};

const DEFAULT_PORT: u16 = 22;

/// An SFTP folder (`sftp://[user@]host[:port][/path]`) supplied by the user.
///
/// The user name is part of the target because the same server shows different files,
/// and has a different mount, for each account. The path starts at the server's root.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct SftpTarget {
    user: Option<String>,
    host: String,
    port: Option<u16>,
    /// Normalized path without leading or trailing slashes (empty for root).
    path: String,
}

/// User names reach `ssh` and Windows UNC paths, so separators and option-like names are
/// refused. A colon would mean an embedded password.
fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && !user.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(
                    c,
                    ':' | '/' | '\\' | '!' | '=' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
}

impl SftpTarget {
    /// Parse an explicit `sftp://` URL. Rejects passwords, query strings, fragments,
    /// backslashes, control characters, empty hosts, and `.` / `..` path segments.
    pub fn parse(input: &str) -> Option<Self> {
        let rest = strip_scheme_ci(input.trim(), "sftp://")?;
        if rest.contains(['\\', '?', '#']) {
            return None;
        }
        let (authority, raw_path) = rest.split_once('/').unwrap_or((rest, ""));
        let (user, address) = match authority.rsplit_once('@') {
            Some((user, address)) => (Some(super::decode_share(user)?), address),
            None => (None, authority),
        };
        let (host, port) = parse_host_port(address, DEFAULT_PORT)?;
        if host.starts_with('-') || user.as_deref().is_some_and(|user| !valid_user(user)) {
            return None;
        }
        Some(Self {
            user,
            host,
            port,
            path: decode_path(raw_path)?,
        })
    }

    /// Parse what people type for SSH too: `user@host`, `host:port/path`.
    pub fn parse_loose(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.contains("://") {
            Self::parse(input)
        } else {
            Self::parse(&format!("sftp://{input}"))
        }
    }

    pub fn from_parts(
        user: Option<&str>,
        host: &str,
        port: Option<u16>,
        path: &str,
    ) -> Option<Self> {
        let port = port.map_or(String::new(), |port| format!(":{port}"));
        let target = Self::parse(&format!(
            "sftp://{}{port}{}",
            host.trim(),
            encode_path(path.trim().trim_matches('/'))
        ))?;
        match user.map(str::trim).filter(|user| !user.is_empty()) {
            Some(user) => target.or_user(user),
            None => Some(target),
        }
    }

    /// Use `user` unless the address already names one. `None` if the name is not valid.
    pub fn or_user(mut self, user: &str) -> Option<Self> {
        if self.user.is_none() {
            if !valid_user(user) {
                return None;
            }
            self.user = Some(user.to_owned());
        }
        Some(self)
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port, unless it is the default one.
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    fn format_url(&self, user: Option<&str>, host: &str, path: &str) -> String {
        let user = user.map_or(String::new(), |user| format!("{}@", encode_share(user)));
        let port = self.port.map_or(String::new(), |port| format!(":{port}"));
        format!("sftp://{user}{host}{port}{}", encode_path(path))
    }

    /// Canonical `sftp://user@host:port/path` URL.
    pub fn url(&self) -> String {
        self.format_url(self.user(), &self.host, &self.path)
    }

    /// The URL without the user name, for a form that has its own field for it.
    pub fn url_without_user(&self) -> String {
        self.format_url(None, &self.host, &self.path)
    }

    /// The URL of the server's root folder, which is what GVfs mounts.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn root_url(&self) -> String {
        self.format_url(self.user(), &self.host, "")
    }

    /// SSHFS-Win path: `\\sshfs.r\user@host!port\path` signs in with a password and
    /// `\\sshfs.kr\…` with the user's SSH key. Both start at the server's root.
    #[cfg(any(windows, test))]
    pub(super) fn windows_unc(&self, with_key: bool) -> String {
        let class = if with_key { "sshfs.kr" } else { "sshfs.r" };
        let user = self
            .user
            .as_ref()
            .map_or(String::new(), |user| format!("{user}@"));
        let port = self.port.map_or(String::new(), |port| format!("!{port}"));
        let mut unc = format!(r"\\{class}\{user}{}{port}", self.host);
        for part in self.path.split('/').filter(|part| !part.is_empty()) {
            unc.push('\\');
            unc.push_str(part);
        }
        unc
    }

    /// Stable key for deduplication and credential lookup.
    pub fn key(&self) -> String {
        self.format_url(self.user(), &self.host.to_ascii_lowercase(), &self.path)
    }

    /// Target identifier used in the OS credential store.
    pub fn credential_target(&self) -> String {
        format!("cajonera:{}", self.key())
    }
}

/// A question `gio mount` is waiting on.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum GioPrompt {
    User,
    Password,
    /// GVfs asks whether to accept an unknown server.
    Choice,
}

/// Find the prompt at the end of `output`. Prompts stay on an unfinished last line.
#[cfg(any(target_os = "linux", test))]
pub(super) fn gio_prompt(output: &str) -> Option<GioPrompt> {
    let line = output.rsplit('\n').next()?;
    match line {
        "Password: " => Some(GioPrompt::Password),
        "Choice: " => Some(GioPrompt::Choice),
        _ if line.starts_with("User") && line.ends_with(": ") => Some(GioPrompt::User),
        _ => None,
    }
}

/// Keep the fingerprint and the key type of each line that `ssh-keygen -l` prints
/// (`256 SHA256:… host (ED25519)`).
#[cfg(any(target_os = "linux", test))]
pub(super) fn fingerprints(listing: &str) -> Option<String> {
    let keys: Vec<String> = listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let fingerprint = fields.nth(1).filter(|f| f.starts_with("SHA256:"))?;
            Some(format!("{fingerprint} {}", fields.next_back()?))
        })
        .collect();
    (!keys.is_empty()).then(|| keys.join("\n"))
}

/// The first file in the `userknownhostsfile` value of `ssh -G`, which separates files with
/// spaces but does not quote the spaces inside a path. The longest path that exists settles it;
/// otherwise the next file is taken to start at the next absolute path.
#[cfg(any(target_os = "linux", test))]
pub(super) fn first_known_hosts(
    files: &str,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    if !files.starts_with('/') {
        return None;
    }
    let first = files
        .match_indices(' ')
        .map(|(end, _)| &files[..end])
        .chain([files])
        .filter(|path| exists(path.as_ref()))
        .last()
        .or_else(|| files.split(" /").next())?;
    Some(first.into())
}

#[cfg(test)]
mod tests {
    use super::super::{NetworkTarget, SavedConnection, matches_gvfs_mount_path};
    use super::*;
    use std::path::Path;

    #[test]
    fn parses_addresses_and_formats_platform_paths() {
        let full = SftpTarget::parse("SFTP://alice@Box.local:2222/srv/My%20Files/").unwrap();
        assert_eq!(full.user(), Some("alice"));
        assert_eq!((full.host(), full.port()), ("Box.local", Some(2222)));
        assert_eq!(full.path(), "srv/My Files");
        assert_eq!(full.url(), "sftp://alice@Box.local:2222/srv/My%20Files");
        assert_eq!(
            full.url_without_user(),
            "sftp://Box.local:2222/srv/My%20Files"
        );
        assert_eq!(full.root_url(), "sftp://alice@Box.local:2222");
        assert_eq!(full.key(), "sftp://alice@box.local:2222/srv/My%20Files");
        assert_eq!(
            full.windows_unc(false),
            r"\\sshfs.r\alice@Box.local!2222\srv\My Files"
        );
        assert_eq!(
            full.windows_unc(true),
            r"\\sshfs.kr\alice@Box.local!2222\srv\My Files"
        );

        let plain = SftpTarget::parse("sftp://box.local:22").unwrap();
        assert_eq!((plain.user(), plain.port()), (None, None));
        assert_eq!(plain.windows_unc(true), r"\\sshfs.kr\box.local");
        assert_eq!(SftpTarget::parse_loose(" box.local:22/ "), Some(plain));
        assert_eq!(
            SftpTarget::parse_loose("alice@box.local").unwrap().user(),
            Some("alice")
        );
        // Hosting accounts often use an email address as the user name.
        let mail = SftpTarget::parse("sftp://me%40example.com@box.local").unwrap();
        assert_eq!(mail.user(), Some("me@example.com"));
        assert_eq!(SftpTarget::parse(&mail.url()), Some(mail));
    }

    #[test]
    fn rejects_passwords_options_and_traversal() {
        for value in [
            "sftp://",
            "sftp:///srv",
            "sftp://alice:secret@box.local",
            "sftp://alice%3Asecret@box.local",
            "sftp://@box.local",
            "sftp://-oProxyCommand=x@box.local",
            "sftp://alice@-oProxyCommand",
            "sftp://box.local:0",
            "sftp://box.local:",
            "sftp://box.local/../etc",
            "sftp://box.local/%2e%2e/etc",
            "sftp://box.local/a?b",
            r"sftp://box.local\srv",
            "ssh://box.local",
        ] {
            assert!(SftpTarget::parse(value).is_none(), "{value:?}");
        }
        let target = SftpTarget::parse("sftp://box.local").unwrap();
        for user in ["", "-oProxyCommand=x", "alice:secret", "a b", r"HOME\alice"] {
            assert!(target.clone().or_user(user).is_none(), "{user:?}");
        }
    }

    #[test]
    fn the_address_user_wins_over_the_form() {
        let named = SftpTarget::parse("sftp://root@box.local").unwrap();
        assert_eq!(named.or_user("alice").unwrap().user(), Some("root"));
        let open = SftpTarget::parse("sftp://box.local").unwrap();
        assert_eq!(open.or_user("alice").unwrap().user(), Some("alice"));
    }

    #[test]
    fn saved_connections_keep_the_user_port_and_folder() {
        let target = NetworkTarget::parse("sftp://alice@box.local:2222/srv/media").unwrap();
        let saved = SavedConnection::from_target(&target, None, None, false);
        assert_eq!(saved.username.as_deref(), Some("alice"));
        assert_eq!(saved.label, "media (box.local)");
        assert_eq!(saved.to_target(), Some(target));
    }

    #[test]
    fn mount_paths_match_the_same_account_port_and_folder() {
        let target = NetworkTarget::parse("sftp://alice@box.local:2222/srv/media").unwrap();
        let matches = |path: &str| matches_gvfs_mount_path(&target, Path::new(path));
        let root = "/run/user/1000/gvfs/sftp:host=box.local,port=2222,user=alice";
        assert!(matches(&format!("{root}/srv/media")));
        assert!(!matches(root));
        assert!(!matches(&format!("{root}/srv/media/films")));
        assert!(!matches(
            "/run/user/1000/gvfs/sftp:host=box.local,port=2222,user=bob/srv/media"
        ));
        assert!(!matches(
            "/run/user/1000/gvfs/sftp:host=box.local,user=alice/srv/media"
        ));
    }

    #[test]
    fn recognizes_gio_prompts() {
        assert_eq!(
            gio_prompt("Authentication Required\nEnter password for “a” on “b”:\nPassword: "),
            Some(GioPrompt::Password)
        );
        assert_eq!(gio_prompt("Enter user\nUser [me]: "), Some(GioPrompt::User));
        assert_eq!(
            gio_prompt(
                "Identity Verification Failed\nIt sent “SHA256:x”.\n[1] Log In Anyway\n[2] Cancel Login\nChoice: "
            ),
            Some(GioPrompt::Choice)
        );
        assert_eq!(gio_prompt("Enter password for “a” on “b”:\n"), None);
        assert_eq!(gio_prompt("Pass"), None);
    }

    #[test]
    fn finds_the_first_known_hosts_file() {
        for (files, first) in [
            (
                "/home/a/.ssh/known_hosts /home/a/.ssh/known_hosts2",
                Some("/home/a/.ssh/known_hosts"),
            ),
            (
                "/home/my user/known_hosts /etc/more",
                Some("/home/my user/known_hosts"),
            ),
            (
                "/home/my user/known_hosts",
                Some("/home/my user/known_hosts"),
            ),
            ("none", None),
        ] {
            assert_eq!(
                first_known_hosts(files, |_| false).as_deref(),
                first.map(Path::new)
            );
        }
        // `/home/my` is an unrelated file.
        let exists = |path: &Path| {
            [
                Path::new("/home/my"),
                Path::new("/home/my user/known_hosts"),
            ]
            .contains(&path)
        };
        assert_eq!(
            first_known_hosts("/home/my user/known_hosts more/hosts", exists).as_deref(),
            Some(Path::new("/home/my user/known_hosts"))
        );
    }

    #[test]
    fn keeps_only_fingerprints_and_key_types() {
        assert_eq!(
            fingerprints("256 SHA256:abc [box.local]:2222 (ED25519)\n").as_deref(),
            Some("SHA256:abc (ED25519)")
        );
        assert_eq!(
            fingerprints("known_hosts is not a public key file.\n"),
            None
        );
        assert_eq!(fingerprints(""), None);
    }

    /// Run against a disposable server whose key is not in `known_hosts` yet. It cannot
    /// listen on a loopback address: GVfs does not check the identity of those.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires CAJONERA_TEST_SFTP (folder URL with user) and CAJONERA_TEST_PASSWORD"]
    fn native_sftp_connection() {
        use super::super::{Credentials, NativeNetworkBackend, NetworkBackend, NetworkError};
        use std::sync::atomic::AtomicBool;

        let target = NetworkTarget::parse(&std::env::var("CAJONERA_TEST_SFTP").unwrap()).unwrap();
        let connect = |target: &NetworkTarget, password: Option<String>, trust: Option<String>| {
            let credentials = Credentials {
                password,
                trusted_host: trust,
                ..Default::default()
            };
            NativeNetworkBackend.connect(target, Some(&credentials), &AtomicBool::new(false))
        };
        let password = std::env::var("CAJONERA_TEST_PASSWORD").ok();

        let question = match connect(&target, password.clone(), None) {
            Err(NetworkError::UnknownHost(question)) => question,
            other => panic!("expected a question about the key, got {other:?}"),
        };
        assert!(question.contains("SHA256:"), "{question}");
        // Accepting another key must not let this one in.
        assert_eq!(
            connect(&target, password.clone(), Some("SHA256:other".into())),
            Err(NetworkError::UnknownHost(question.clone()))
        );
        assert_eq!(
            connect(&target, Some("wrong".into()), Some(question)),
            Err(NetworkError::AuthRequired)
        );
        assert_eq!(
            connect(&target, None, None),
            Err(NetworkError::AuthRequired)
        );

        let outcome = connect(&target, password.clone(), None).unwrap();
        assert!(outcome.owned);
        assert!(matches_gvfs_mount_path(&target, &outcome.mount_path));
        assert!(std::fs::read_dir(&outcome.mount_path).unwrap().count() > 0);
        assert!(!connect(&target, password.clone(), None).unwrap().owned);
        NativeNetworkBackend
            .disconnect(&target, &outcome.mount_path)
            .unwrap();
        assert!(!outcome.mount_path.exists());

        let missing =
            NetworkTarget::parse(&format!("{}/cajonera-missing", target.display_address()))
                .unwrap();
        assert!(matches!(
            connect(&missing, password, None),
            Err(NetworkError::Io(_))
        ));
        assert!(
            !outcome.mount_path.exists(),
            "the failed attempt stayed mounted"
        );
    }

    /// Run with an SSH key that the server accepts and its identity already known.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires CAJONERA_TEST_SFTP (folder URL with user) and an accepted SSH key"]
    fn native_sftp_key_sign_in() {
        use super::super::{NativeNetworkBackend, NetworkBackend};
        use std::sync::atomic::AtomicBool;

        let target = NetworkTarget::parse(&std::env::var("CAJONERA_TEST_SFTP").unwrap()).unwrap();
        let outcome = NativeNetworkBackend
            .connect(&target, None, &AtomicBool::new(false))
            .unwrap();
        assert!(std::fs::read_dir(&outcome.mount_path).unwrap().count() > 0);
        NativeNetworkBackend
            .disconnect(&target, &outcome.mount_path)
            .unwrap();
    }

    /// Run with another key for this server in `known_hosts`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires CAJONERA_TEST_SFTP (folder URL with user) and a wrong known_hosts entry"]
    fn native_sftp_changed_identity() {
        use super::super::{Credentials, NativeNetworkBackend, NetworkBackend, NetworkError};
        use std::sync::atomic::AtomicBool;

        let target = NetworkTarget::parse(&std::env::var("CAJONERA_TEST_SFTP").unwrap()).unwrap();
        let credentials = Credentials {
            password: Some("secret".into()),
            ..Default::default()
        };
        assert_eq!(
            NativeNetworkBackend.connect(&target, Some(&credentials), &AtomicBool::new(false)),
            Err(NetworkError::HostKeyChanged)
        );
    }

    /// Run with the account set in the SSH configuration, not in the address.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires CAJONERA_TEST_SFTP_NO_USER (folder URL) and CAJONERA_TEST_PASSWORD"]
    fn native_sftp_default_user() {
        use super::super::{Credentials, NativeNetworkBackend, NetworkBackend};
        use std::sync::atomic::AtomicBool;

        let url = std::env::var("CAJONERA_TEST_SFTP_NO_USER").unwrap();
        let target = NetworkTarget::parse(&url).unwrap();
        let credentials = Credentials {
            password: std::env::var("CAJONERA_TEST_PASSWORD").ok(),
            ..Default::default()
        };
        let outcome = NativeNetworkBackend
            .connect(&target, Some(&credentials), &AtomicBool::new(false))
            .unwrap();
        assert!(std::fs::read_dir(&outcome.mount_path).unwrap().count() > 0);
        assert!(matches_gvfs_mount_path(&target, &outcome.mount_path));
        NativeNetworkBackend
            .disconnect(&target, &outcome.mount_path)
            .unwrap();
    }
}
