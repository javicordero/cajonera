//! "Show in folder" requests: which files another program wants to see, as command-line
//! arguments, and on Linux the `org.freedesktop.FileManager1` service that takes them.
//!
//! The service is not a daemon. The session bus starts `cajonera --file-manager-service`
//! for a call, and that process only turns the call into a normal launch of Cajonera
//! (`--select <path>`), which reuses an open window, and leaves. It never opens, runs or
//! even reads the files it is told about.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::nav::normalize_path;

/// What to do with the paths of a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShowKind {
    /// Open the folder that holds each path, with the path selected.
    Items,
    /// Open each path as a folder.
    Folders,
    /// Open the properties of the paths.
    Properties,
}

impl ShowKind {
    const ALL: [Self; 3] = [Self::Items, Self::Folders, Self::Properties];

    /// The command-line option that carries one path of this kind.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Items => "--select",
            Self::Folders => "--show-folder",
            Self::Properties => "--show-properties",
        }
    }
}

/// Paths another program asked to see. They are absolute and normalized, and may not exist.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShowRequest {
    pub kind: ShowKind,
    pub paths: Vec<PathBuf>,
}

/// One option of a [`ShowRequest`] in a command line, with its path when it has one.
///
/// `rest` gives the argument that follows; it is only taken when `arg` needs it.
pub fn take_option(
    arg: &std::ffi::OsStr,
    rest: &mut impl Iterator<Item = OsString>,
) -> Option<(ShowKind, Option<OsString>)> {
    ShowKind::ALL.into_iter().find_map(|kind| {
        if arg == kind.flag() {
            return Some((kind, rest.next()));
        }
        // A path that is not Unicode goes in an argument of its own.
        let value = arg.to_str()?.strip_prefix(kind.flag())?.strip_prefix('=')?;
        Some((kind, Some(value.into())))
    })
}

/// The requests in a command line, without the program name. Relative paths start at `cwd`.
///
/// Paths of the same kind go together, so several files in one folder share its tab.
pub fn requests_from_args(
    args: impl IntoIterator<Item = OsString>,
    cwd: Option<&Path>,
) -> Vec<ShowRequest> {
    let mut requests: Vec<ShowRequest> = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        let Some((kind, value)) = take_option(&arg, &mut args) else {
            continue;
        };
        let Some(path) = value.and_then(|value| argument_path(value, cwd)) else {
            tracing::warn!("{} needs the path of a local file", kind.flag());
            continue;
        };
        match requests.iter_mut().find(|request| request.kind == kind) {
            Some(request) if request.paths.contains(&path) => {}
            Some(request) => request.paths.push(path),
            None => requests.push(ShowRequest {
                kind,
                paths: vec![path],
            }),
        }
    }
    requests
}

fn argument_path(value: OsString, cwd: Option<&Path>) -> Option<PathBuf> {
    if value.is_empty() {
        return None;
    }
    let path = match value.to_str().and_then(path_from_file_uri) {
        Some(path) => path,
        None => PathBuf::from(value),
    };
    let path = match cwd {
        Some(cwd) => cwd.join(path),
        None => path,
    };
    path.is_absolute().then(|| normalize_path(&path))
}

/// The local path in a `file://` URI, or `None` for anything else, a remote host included.
///
/// Percent escapes are decoded as bytes: a Unix name does not have to be Unicode. A `%`
/// that starts no escape stays as it is.
pub fn path_from_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
        .map(|_| &uri[7..])?;
    let path = match rest.get(..9) {
        Some(host) if host.eq_ignore_ascii_case("localhost") => &rest[9..],
        _ => rest,
    };
    if !path.starts_with('/') {
        return None;
    }
    let bytes = percent_decode(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;
        Some(PathBuf::from(OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    {
        let decoded = String::from_utf8(bytes).ok()?;
        let drive = decoded.strip_prefix('/').unwrap_or(&decoded);
        let bytes = drive.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let mut path = drive.replace('/', "\\");
            if path.len() == 2 {
                path.push('\\');
            }
            return Some(PathBuf::from(path));
        }
        Some(PathBuf::from(decoded))
    }
}

/// `None` when an escape stands for a byte that no file name can hold.
fn percent_decode(input: &str) -> Option<Vec<u8>> {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(high) = bytes.get(i + 1).copied().and_then(hex)
            && let Some(low) = bytes.get(i + 2).copied().and_then(hex)
        {
            let byte = (high << 4) | low;
            if matches!(byte, 0 | b'/') {
                return None;
            }
            out.push(byte);
            i += 3;
        } else {
            if bytes[i] == 0 {
                return None;
            }
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

/// Who answers `org.freedesktop.FileManager1` for this account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShowInFolder {
    /// Another file manager, or nobody.
    Off,
    /// Cajonera.
    On,
    /// Cajonera, once the program that answers now closes.
    Waiting,
}

/// Whether Cajonera answers other programs here; `None` where the system has no such service.
///
/// Blocking on Linux, like [`enable`] and [`disable`]: call it from a worker.
pub fn status() -> Option<ShowInFolder> {
    #[cfg(target_os = "linux")]
    {
        Some(service::status())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Answer other programs from now on. Only after the user asked for it. Does nothing outside
/// Linux.
pub fn enable() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    service::enable()?;
    Ok(())
}

/// Leave the answer to the other file managers again. Does nothing outside Linux.
pub fn disable() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    service::disable()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub use service::service_entry;

#[cfg(target_os = "linux")]
#[path = "show_in_folder/service.rs"]
mod service;

#[cfg(test)]
mod tests {
    use super::*;

    fn requests(args: &[&str], cwd: &Path) -> Vec<ShowRequest> {
        requests_from_args(args.iter().map(OsString::from), Some(cwd))
    }

    #[test]
    fn options_are_grouped_by_kind_and_start_at_the_callers_folder() {
        let cwd = std::env::temp_dir();
        let at = |name: &str| normalize_path(&cwd.join(name));
        assert_eq!(
            requests(
                &[
                    "--renderer",
                    "cpu",
                    "--select",
                    "a b.txt",
                    "--select=sub/../c.txt",
                    "--show-folder",
                    "sub",
                    "--select",
                    "a b.txt",
                    "--show-properties",
                    "-dash",
                    "--",
                    "--select",
                    "ignored",
                ],
                &cwd,
            ),
            [
                ShowRequest {
                    kind: ShowKind::Items,
                    paths: vec![at("a b.txt"), at("c.txt")],
                },
                ShowRequest {
                    kind: ShowKind::Folders,
                    paths: vec![at("sub")],
                },
                ShowRequest {
                    kind: ShowKind::Properties,
                    paths: vec![at("-dash")],
                },
            ]
        );
    }

    #[test]
    fn an_option_without_a_usable_path_is_left_out() {
        let cwd = std::env::temp_dir();
        for args in [
            &["--select"][..],
            &["--select", ""],
            &["--select="],
            &["--selected", "a"],
            &["a.txt"],
        ] {
            assert_eq!(requests(args, &cwd), [], "{args:?}");
        }
        assert_eq!(
            requests_from_args(["--select".into(), "relative".into()], None),
            [],
            "nothing says where it starts"
        );
    }

    #[test]
    fn only_local_file_uris_have_a_path() {
        for uri in [
            "",
            "file:",
            "file://",
            "file:/tmp/a",
            "/tmp/a",
            "https://example.com/a",
            "smb://server/share/a",
            "file://server/share/a",
            "file://localhost.example.com/a",
            "file:///tmp/a%00b",
            "file:///tmp/a%2Fb",
        ] {
            assert_eq!(path_from_file_uri(uri), None, "{uri}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn uris_decode_to_the_exact_name() {
        use std::os::unix::ffi::OsStrExt as _;
        for (uri, path) in [
            (
                "file:///tmp/M%C3%BAsica%20%23100%25",
                "/tmp/Música #100%".as_bytes(),
            ),
            ("FILE://LocalHost/tmp/docs", b"/tmp/docs"),
            ("file:///tmp/50%", b"/tmp/50%"),
            ("file:///tmp/a%zzb", b"/tmp/a%zzb"),
            ("file:///tmp/caf%E9", b"/tmp/caf\xe9"),
            ("file:///tmp/a;rm%20-rf%20$HOME", b"/tmp/a;rm -rf $HOME"),
        ] {
            assert_eq!(
                path_from_file_uri(uri).unwrap().as_os_str().as_bytes(),
                path,
                "{uri}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn uris_with_a_drive_become_windows_paths() {
        assert_eq!(
            path_from_file_uri("file:///C:/Users/Mi%20Carpeta"),
            Some(PathBuf::from(r"C:\Users\Mi Carpeta"))
        );
        assert_eq!(
            path_from_file_uri("file:///D:"),
            Some(PathBuf::from(r"D:\"))
        );
    }
}
