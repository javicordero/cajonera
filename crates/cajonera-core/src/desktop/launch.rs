//! Launching applications and files.
//!
//! Everything here spawns argv vectors directly - no `sh -c` with a filename - and
//! prefers the XDG desktop portal for "open" when the portal is actually present on
//! the session bus (checked with zbus, never assumed). `open` (the xdg-open chain)
//! is the fallback.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::entries::AppEntry;
use crate::terminal;

/// Why launching failed.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("the desktop entry could not be expanded: {0}")]
    Exec(#[from] freedesktop_desktop_entry::ExecError),
    #[error("no terminal application was found; set one in Settings")]
    NoTerminal,
    #[error("could not start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
}

/// Whether the XDG desktop portal is present on the session bus.
///
/// Only a real D-Bus name check counts; a missing bus or a missing portal is
/// reported as `false` so callers fall back to `open`.
#[cfg(target_os = "linux")]
pub fn portal_available() -> bool {
    zbus_name_has_owner("org.freedesktop.portal.Desktop")
}

/// Check a well-known name on the session bus with zbus.
///
/// The portal is spoken to directly over zbus (and only when it owns a name),
/// which keeps the dependency surface to one D-Bus crate.
#[cfg(target_os = "linux")]
fn zbus_name_has_owner(name: &str) -> bool {
    zbus::block_on(async {
        let connection = zbus::Connection::session().await.ok()?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(name,),
            )
            .await
            .ok()?;
        reply.body().deserialize::<bool>().ok()
    })
    .unwrap_or(false)
}

/// Open a file or folder with the desktop default.
///
/// This performs blocking D-Bus/process work: call it from a worker, never from the
/// UI thread.
pub fn open_path(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if portal_available() {
            return open_via_portal(path);
        }
    }
    open::that(path)
}

/// Ask the OpenURI portal to open a path (no fd passing: the path becomes a
/// `file://` URI, percent-encoded byte by byte).
#[cfg(target_os = "linux")]
fn open_via_portal(path: &Path) -> io::Result<()> {
    use std::collections::HashMap;

    use zbus::wire::Variant;

    // The portal wants an absolute file URI; a relative path would produce
    // `file://relative`, which no handler understands.
    let path = std::path::absolute(path)?;
    let uri = path_to_file_uri(&path);
    let options: HashMap<String, Variant<'static>> = HashMap::new();
    zbus::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(io::Error::other)?;
        connection
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.OpenURI"),
                "OpenURI",
                &("", uri.as_str(), options),
            )
            .await
            .map(|_| ())
            .map_err(io::Error::other)
    })
}

/// Build a `file://` URI from an absolute Unix path, percent-encoding everything
/// outside the URI unreserved set (and keeping `/`).
#[cfg(target_os = "linux")]
pub fn path_to_file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut uri = String::from("file://");
    uri.reserve(path.as_os_str().len());
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'/' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(byte as char);
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}
/// Spawn a desktop entry, expanding field codes into argv.
///
/// `Terminal=true` entries are wrapped in the detected terminal. The child is
/// detached from the caller's process group on Unix and reaped in the background.
pub fn launch_entry(entry: &AppEntry, argv: &[String]) -> Result<u32, LaunchError> {
    if argv.is_empty() {
        // Reject before wrapping: a terminal would happily open on `exec` with no
        // command and look like a successful launch.
        return Err(LaunchError::Spawn {
            program: String::new(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "empty command"),
        });
    }
    let mut argv = argv.to_vec();
    let cwd = entry_working_dir(entry);

    if entry.terminal {
        let path_env = std::env::var("PATH").unwrap_or_default();
        let terminal_env = std::env::var("TERMINAL").ok();
        let terminal = terminal::detect(None, terminal_env.as_deref(), &path_env)
            .ok_or(LaunchError::NoTerminal)?;
        argv = terminal.argv_for_command(&cwd, &argv);
    }

    spawn_detached(&argv, &cwd)
}

/// The working directory for a desktop entry: its `Path=` key when that is a real
/// directory, then `$HOME`, then `/`. A stale `Path=` must not make the launch fail.
fn entry_working_dir(entry: &AppEntry) -> PathBuf {
    let configured = entry.raw().path().map(Path::new);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    pick_working_dir(configured, home.as_deref())
}

fn pick_working_dir(configured: Option<&Path>, home: Option<&Path>) -> PathBuf {
    configured
        .filter(|path| path.is_dir())
        .or_else(|| home.filter(|path| path.is_dir()))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Spawn an argv vector detached from this process and return its pid.
///
/// The child is reaped by a background thread, so callers do not have to keep the
/// `Child` alive and no zombie accumulates.
pub fn spawn_detached(argv: &[String], cwd: &Path) -> Result<u32, LaunchError> {
    let (program, args) = argv.split_first().ok_or_else(|| LaunchError::Spawn {
        program: String::new(),
        source: io::Error::new(io::ErrorKind::InvalidInput, "empty command"),
    })?;
    let mut command = Command::new(program);
    command.args(args).current_dir(cwd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|source| LaunchError::Spawn {
        program: program.clone(),
        source,
    })?;
    let pid = child.id();
    if let Err(error) = std::thread::Builder::new()
        .name(format!("reap-{pid}"))
        .spawn(move || {
            let _ = child.wait();
        })
    {
        // The application is already running: report the launch as successful but
        // leave a trace, since without a reaper it may become a zombie on exit.
        tracing::warn!(pid, %error, "could not start the child reaper thread");
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_argv_is_an_error() {
        let err = spawn_detached(&[], Path::new("/")).unwrap_err();
        assert!(matches!(err, LaunchError::Spawn { .. }));
    }

    #[test]
    fn empty_argv_is_rejected_before_wrapping_in_a_terminal() {
        let mut raw = freedesktop_desktop_entry::DesktopEntry::from_appid("x.desktop".to_owned());
        raw.add_desktop_entry("Type".into(), "Application".into());
        raw.add_desktop_entry("Terminal".into(), "true".into());
        let entry = AppEntry::from_desktop_entry(raw, &[], &[], "").unwrap();
        let error = launch_entry(&entry, &[]).unwrap_err();
        assert!(matches!(error, LaunchError::Spawn { .. }));
    }

    #[test]
    fn working_directory_falls_back_when_path_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(pick_working_dir(Some(dir.path()), None), dir.path());
        let missing = dir.path().join("gone");
        assert_eq!(
            pick_working_dir(Some(&missing), Some(dir.path())),
            dir.path()
        );
        assert_eq!(pick_working_dir(None, None), PathBuf::from("/"));
    }

    #[test]
    fn spawned_children_are_reaped() {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()];
        let pid = spawn_detached(&argv, Path::new("/")).unwrap();
        assert!(pid > 0);
        #[cfg(target_os = "linux")]
        {
            // The reaper thread waits on the child: its /proc entry must disappear.
            for _ in 0..100 {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("child {pid} was not reaped");
        }
    }

    #[test]
    fn a_missing_program_is_reported_with_its_name() {
        let argv = vec!["definitely-not-a-real-program-w8".to_owned()];
        let err = spawn_detached(&argv, Path::new(".")).unwrap_err();
        match err {
            LaunchError::Spawn { program, .. } => {
                assert_eq!(program, "definitely-not-a-real-program-w8");
            }
            other => panic!("unexpected error: {other}"),
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn file_uris_are_percent_encoded() {
        assert_eq!(
            path_to_file_uri(Path::new("/tmp/a b#c")),
            "file:///tmp/a%20b%23c"
        );
        assert_eq!(
            path_to_file_uri(Path::new("/home/me/ñandú")),
            "file:///home/me/%C3%B1and%C3%BA"
        );
        assert_eq!(path_to_file_uri(Path::new("/")), "file:///");
    }
}
