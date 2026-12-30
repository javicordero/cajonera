//! Launching applications and files.
//!
//! Everything here spawns argv vectors directly - no `sh -c` with a filename - and
//! prefers the XDG desktop portal for "open" when the portal is actually present on
//! the session bus (checked with zbus, never assumed). `open` (the xdg-open chain)
//! is the fallback, also when the portal is there but cannot open the file.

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
/// The portal is tried first. When it is missing or cannot open the file, the
/// `open` (xdg-open) chain gets its turn.
///
/// This performs blocking D-Bus/process work and can last as long as the desktop's
/// application chooser stays open: give it a thread of its own.
pub fn open_path(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if portal_available() {
            // A missing or unreadable file fails here, with the real reason.
            let file = open_for_portal(path)?;
            let writable = rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok();
            let answer = zbus::block_on(async {
                let connection = zbus::Connection::session().await?;
                open_via_portal(&connection, &file, writable).await
            });
            match answer {
                Ok(PortalAnswer::Opened | PortalAnswer::Cancelled) => return Ok(()),
                Ok(PortalAnswer::Failed) => {
                    tracing::warn!("the portal could not open the file; trying xdg-open");
                }
                Err(error) => {
                    tracing::warn!(%error, "the portal call failed; trying xdg-open");
                }
            }
        }
    }
    open::that(path)
}

/// How long the portal may take to accept a link before `open` (xdg-open) gets its turn.
#[cfg(target_os = "linux")]
const PORTAL_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// How long to wait for the portal's answer about a link. It is longer than
/// [`PORTAL_CALL_TIMEOUT`], so a portal that never took the request fails first.
#[cfg(target_os = "linux")]
const PORTAL_ANSWER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a launcher may take to fail before the link counts as handed over.
#[cfg(target_os = "linux")]
const LAUNCHER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Open a web link with the default browser.
///
/// The portal is tried first, then the `open` (xdg-open) chain, as in [`open_path`].
/// Neither is waited for until the end: `xdg-open` can last as long as the browser it
/// starts, and the portal as long as its application chooser.
///
/// Blocking for a few seconds at most on Linux: call it from a worker.
pub fn open_url(url: &str) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if portal_available() {
            let target = url.to_owned();
            // The thread outlives a slow answer: closing its connection would also close
            // the application chooser.
            let answer = wait_at_most("portal-open-url", PORTAL_ANSWER_TIMEOUT, move || {
                zbus::block_on(async {
                    let connection = zbus::connection::Builder::session()
                        .method_timeout(PORTAL_CALL_TIMEOUT)
                        .build()
                        .await?;
                    open_url_via_portal(&connection, &target).await
                })
            })?;
            match answer {
                // No answer yet: the portal has the link and may be asking which browser to use.
                None | Some(Ok(PortalAnswer::Opened | PortalAnswer::Cancelled)) => return Ok(()),
                Some(Ok(PortalAnswer::Failed)) => {
                    tracing::warn!("the portal could not open the link; trying xdg-open");
                }
                Some(Err(error)) => {
                    tracing::warn!(%error, "the portal call failed; trying xdg-open");
                }
            }
        }
        open::that_detached_with_timeout(url, LAUNCHER_TIMEOUT)
    }
    #[cfg(not(target_os = "linux"))]
    {
        open::that(url)
    }
}

/// Run `job` on a thread of its own and return its result, or `None` when it is still
/// running after `timeout`. The thread is left to finish.
#[cfg(target_os = "linux")]
fn wait_at_most<T: Send + 'static>(
    name: &str,
    timeout: std::time::Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> io::Result<Option<T>> {
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};

    let (sender, receiver) = sync_channel(1);
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = sender.send(job());
        })?;
    match receiver.recv_timeout(timeout) {
        Ok(result) => Ok(Some(result)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("the worker stopped")),
    }
}

/// Open the descriptor handed to the portal. `NONBLOCK` keeps a FIFO without a
/// writer from blocking forever.
#[cfg(target_os = "linux")]
fn open_for_portal(path: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags};

    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    Ok(rustix::fs::open(path, flags, Mode::empty())?)
}

/// How the portal finished an open request.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortalAnswer {
    Opened,
    /// The user closed the application chooser.
    Cancelled,
    Failed,
}

/// Ask the OpenURI portal to open a file and wait for its answer.
///
/// `OpenFile` takes a descriptor because `OpenURI` rejects `file://` URIs.
#[cfg(target_os = "linux")]
async fn open_via_portal(
    connection: &zbus::Connection,
    file: &std::os::fd::OwnedFd,
    writable: bool,
) -> zbus::Result<PortalAnswer> {
    use zbus::wire::{Fd, Variant};

    // Lets a sandboxed application save the file; the portal opens it read-only otherwise.
    let options = std::collections::HashMap::from([("writable", Variant::from(writable))]);
    portal_request(connection, "OpenFile", &("", Fd::from(file), options)).await
}

/// Ask the OpenURI portal to open a web link and wait for its answer.
#[cfg(target_os = "linux")]
async fn open_url_via_portal(
    connection: &zbus::Connection,
    url: &str,
) -> zbus::Result<PortalAnswer> {
    let options = std::collections::HashMap::<&str, zbus::wire::Variant<'_>>::new();
    portal_request(connection, "OpenURI", &("", url, options)).await
}

/// Call a method of the OpenURI portal and wait for its answer.
///
/// The method reply only says that the request was accepted: the result arrives later in
/// the `Response` signal, so the subscription has to exist before the call.
#[cfg(target_os = "linux")]
async fn portal_request<B>(
    connection: &zbus::Connection,
    method: &str,
    body: &B,
) -> zbus::Result<PortalAnswer>
where
    B: serde::Serialize + zbus::wire::DynamicType,
{
    use std::collections::HashMap;
    use std::pin::Pin;

    use zbus::export::futures_core::Stream;
    use zbus::wire::{OwnedObjectPath, OwnedVariant};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(PORTAL)
        .interface("org.freedesktop.portal.Request")
        .member("Response")
        .build()?;
    let mut responses = zbus::MessageStream::for_match_rule(rule, connection, None).await?;

    let reply = connection
        .call_method(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.OpenURI"),
            method,
            body,
        )
        .await?;
    let request: OwnedObjectPath = reply.body().deserialize()?;

    while let Some(message) =
        std::future::poll_fn(|cx| Pin::new(&mut responses).poll_next(cx)).await
    {
        let message = message?;
        if message.header().path().map(|path| path.as_str()) != Some(request.as_str()) {
            continue;
        }
        let body = message.body();
        let (code, _results): (u32, HashMap<String, OwnedVariant>) = body.deserialize()?;
        return Ok(match code {
            0 => PortalAnswer::Opened,
            1 => PortalAnswer::Cancelled,
            _ => PortalAnswer::Failed,
        });
    }
    // The bus went away before answering.
    Ok(PortalAnswer::Failed)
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

    /// Talks to a stand-in portal on a private bus, never to the user's session.
    #[cfg(target_os = "linux")]
    mod portal {
        use std::collections::HashMap;
        use std::io::{BufRead, BufReader, Read};
        use std::process::{Child, Command, Stdio};

        use zbus::wire::{OwnedFd, OwnedObjectPath, OwnedVariant, Variant};

        use super::super::*;

        const REQUEST: &str = "/org/freedesktop/portal/desktop/request/1_1/t";

        const LINK: &str = "https://example.com/a?b=c#d";

        struct Bus {
            daemon: Child,
            address: String,
        }

        impl Bus {
            /// `None` on machines without `dbus-daemon`.
            fn start() -> Option<Self> {
                let mut daemon = Command::new("dbus-daemon")
                    .args(["--session", "--nofork", "--print-address"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                let mut address = String::new();
                BufReader::new(daemon.stdout.take()?)
                    .read_line(&mut address)
                    .ok()?;
                Some(Self {
                    daemon,
                    address: address.trim().to_owned(),
                })
            }
        }

        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.daemon.kill();
                let _ = self.daemon.wait();
            }
        }

        struct FakePortal {
            code: u32,
        }

        #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
        impl FakePortal {
            async fn open_file(
                &self,
                _parent: &str,
                file: OwnedFd,
                options: HashMap<String, OwnedVariant>,
                #[zbus(connection)] connection: &zbus::Connection,
            ) -> zbus::fdo::Result<OwnedObjectPath> {
                let mut content = String::new();
                std::fs::File::from(std::os::fd::OwnedFd::from(file))
                    .read_to_string(&mut content)
                    .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
                let writable = options
                    .get("writable")
                    .is_some_and(|value| **value == Variant::from(true));
                if content != "drawer" || !writable {
                    return Err(zbus::fdo::Error::InvalidArgs("unexpected call".to_owned()));
                }
                self.answer(connection).await
            }

            #[zbus(name = "OpenURI")]
            async fn open_uri(
                &self,
                _parent: &str,
                uri: &str,
                _options: HashMap<String, OwnedVariant>,
                #[zbus(connection)] connection: &zbus::Connection,
            ) -> zbus::fdo::Result<OwnedObjectPath> {
                if uri != LINK {
                    return Err(zbus::fdo::Error::InvalidArgs("unexpected call".to_owned()));
                }
                self.answer(connection).await
            }
        }

        impl FakePortal {
            async fn answer(
                &self,
                connection: &zbus::Connection,
            ) -> zbus::fdo::Result<OwnedObjectPath> {
                // Another request ends first, and ours before its method reply: both
                // orders are allowed.
                for (path, code) in [("/other/request", 0), (REQUEST, self.code)] {
                    let results: HashMap<String, OwnedVariant> = HashMap::new();
                    connection
                        .emit_signal(
                            None::<&str>,
                            path,
                            "org.freedesktop.portal.Request",
                            "Response",
                            &(code, results),
                        )
                        .await?;
                }
                Ok(OwnedObjectPath::try_from(REQUEST).unwrap())
            }
        }

        #[test]
        fn the_answer_comes_from_the_response_signal() {
            let Some(bus) = Bus::start() else {
                eprintln!("skipped: dbus-daemon is not installed");
                return;
            };
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a b#ñ.txt");
            std::fs::write(&path, "drawer").unwrap();

            for (code, expected) in [
                (0, PortalAnswer::Opened),
                (1, PortalAnswer::Cancelled),
                (2, PortalAnswer::Failed),
            ] {
                let answer = zbus::block_on(async {
                    let _portal = zbus::connection::Builder::address(bus.address.as_str())
                        .serve_at("/org/freedesktop/portal/desktop", FakePortal { code })
                        .name("org.freedesktop.portal.Desktop")
                        .build()
                        .await?;
                    let client = zbus::connection::Builder::address(bus.address.as_str())
                        .build()
                        .await?;
                    let file = open_for_portal(&path).unwrap();
                    let file = open_via_portal(&client, &file, true).await?;
                    let link = open_url_via_portal(&client, LINK).await?;
                    zbus::Result::Ok((file, link))
                });
                assert_eq!(
                    answer.unwrap(),
                    (expected, expected),
                    "response code {code}"
                );
            }
        }

        #[test]
        fn a_slow_answer_does_not_hold_the_caller() {
            use std::sync::mpsc::channel;
            use std::time::Duration;

            let quick = wait_at_most("quick", Duration::from_secs(30), || 7).unwrap();
            assert_eq!(quick, Some(7));

            // The job cannot end until the caller is back.
            let (release, released) = channel::<()>();
            let (done, finished) = channel();
            let slow = wait_at_most("slow", Duration::from_millis(20), move || {
                released.recv().unwrap();
                done.send(()).unwrap();
            })
            .unwrap();
            assert_eq!(slow, None);
            release.send(()).unwrap();
            finished.recv_timeout(Duration::from_secs(30)).unwrap();
        }

        #[test]
        fn a_missing_file_keeps_its_reason() {
            let error = open_for_portal(Path::new("/definitely/not/here")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
    }
}
