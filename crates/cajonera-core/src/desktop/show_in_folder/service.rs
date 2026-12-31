//! `org.freedesktop.FileManager1` on the session bus, and the user file that starts it.
//!
//! The name is shared by every file manager, so Cajonera only claims it through a service
//! file in the user's own data folder, written after the user asked for it. The bus gives
//! that folder priority over the system ones and never starts it while another program owns
//! the name; the name itself is requested without queueing or replacing anyone.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use super::{ShowInFolder, ShowKind, path_from_file_uri};
use crate::config::atomic_write;
use crate::nav::normalize_path;

const NAME: &str = "org.freedesktop.FileManager1";
const OBJECT: &str = "/org/freedesktop/FileManager1";
const SERVICE_FLAG: &str = "--file-manager-service";
/// First line of the service file, which tells it from another program's.
const MARK: &str =
    "# Written by Cajonera (Settings -> General -> System integration); restore it there.";

/// How long the process stays for another call. Programs often send several in a row.
const IDLE: Duration = Duration::from_secs(5);
/// Calls that were already on their way when the name was released.
const LAST_CALLS: Duration = Duration::from_millis(200);
/// Limits for one call, which comes from any program of the session: paths to show, bytes
/// in them (they become arguments) and length of the activation token.
const MAX_PATHS: usize = 1000;
const MAX_BYTES: usize = 256 * 1024;
const MAX_TOKEN: usize = 1024;

/// Runs the service and returns the exit code when this process was started for it.
pub fn service_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != SERVICE_FLAG {
        return None;
    }
    if args.next().is_some() {
        return Some(2);
    }
    let served = super::super::termfilechooser::program()
        .map_err(|error| error.to_string())
        .and_then(|program| {
            zbus::block_on(async {
                let connection = zbus::Connection::session().await?;
                serve(&connection, program, IDLE).await
            })
            .map_err(|error| error.to_string())
        });
    match served {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("cajonera: could not serve {NAME}: {error}");
            Some(1)
        }
    }
}

/// Answers calls until none comes for `idle`. Leaves at once when another program owns the name.
async fn serve(
    connection: &zbus::Connection,
    program: PathBuf,
    idle: Duration,
) -> zbus::Result<()> {
    let (calls, called) = channel();
    connection
        .object_server()
        .at(OBJECT, FileManager { program, calls })
        .await?;
    match connection
        .request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::DO_NOT_QUEUE.into())
        .await
    {
        Err(zbus::Error::NameTaken) => return Ok(()),
        other => other?,
    };
    on_a_thread(move || while called.recv_timeout(idle).is_ok() {}).await;
    connection.release_name(NAME).await?;
    on_a_thread(|| std::thread::sleep(LAST_CALLS)).await;
    Ok(())
}

/// Waits for `work` without holding this thread, which is the one that answers the calls.
async fn on_a_thread(work: impl FnOnce() + Send + 'static) {
    let state = Arc::new(Mutex::new((false, None::<Waker>)));
    let shared = state.clone();
    std::thread::spawn(move || {
        work();
        let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = true;
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    });
    std::future::poll_fn(move |cx| {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.0 {
            return Poll::Ready(());
        }
        state.1 = Some(cx.waker().clone());
        Poll::Pending
    })
    .await;
}

struct FileManager {
    program: PathBuf,
    calls: Sender<()>,
}

impl FileManager {
    fn show(&self, kind: ShowKind, uris: &[String], token: &str) -> zbus::fdo::Result<()> {
        let _ = self.calls.send(());
        let paths = local_paths(uris);
        if paths.is_empty() {
            return Err(zbus::fdo::Error::InvalidArgs(
                "no URI of a local file".to_owned(),
            ));
        }
        launch(&self.program, kind, &paths, token)
            .spawn()
            .map(drop)
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.show(ShowKind::Folders, &uris, startup_id)
    }

    fn show_items(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.show(ShowKind::Items, &uris, startup_id)
    }

    fn show_item_properties(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.show(ShowKind::Properties, &uris, startup_id)
    }
}

/// The paths of the local files in `uris`, within the limits. The rest are left out.
fn local_paths(uris: &[String]) -> Vec<PathBuf> {
    let mut bytes = 0;
    uris.iter()
        .filter_map(|uri| path_from_file_uri(uri))
        .map(|path| normalize_path(&path))
        .take(MAX_PATHS)
        .take_while(|path| {
            bytes += path.as_os_str().len();
            bytes <= MAX_BYTES
        })
        .collect()
}

/// A launch of Cajonera for `paths`. Each path is one argument, never part of a shell line.
fn launch(program: &Path, kind: ShowKind, paths: &[PathBuf], token: &str) -> Command {
    let mut command = Command::new(program);
    for path in paths {
        command.arg(kind.flag()).arg(path);
    }
    command.stdin(Stdio::null()).stdout(Stdio::null());
    // What the caller got from its desktop to let another program take the focus.
    let usable = !token.is_empty() && token.len() <= MAX_TOKEN && !token.contains('\0');
    for variable in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        if usable {
            command.env(variable, token);
        } else {
            command.env_remove(variable);
        }
    }
    command
}

fn service_file(data_home: &Path) -> PathBuf {
    data_home
        .join("dbus-1/services")
        .join(format!("{NAME}.service"))
}

fn data_home() -> io::Result<PathBuf> {
    crate::platform::data_home().ok_or_else(|| io::Error::other("XDG data directory unavailable"))
}

pub fn enable() -> io::Result<()> {
    enable_at(&data_home()?, &super::super::termfilechooser::program()?)?;
    reload_bus();
    Ok(())
}

pub fn disable() -> io::Result<()> {
    if disable_at(&data_home()?)? {
        reload_bus();
    }
    Ok(())
}

pub fn status() -> ShowInFolder {
    match data_home() {
        Ok(home) if is_enabled_at(&home) => {
            if another_program_answers() {
                ShowInFolder::Waiting
            } else {
                ShowInFolder::On
            }
        }
        _ => ShowInFolder::Off,
    }
}

fn enable_at(data_home: &Path, program: &Path) -> io::Result<()> {
    let text = render(program)?;
    if let Some(other) = other_service(data_home)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already gives it to another program", other.display()),
        ));
    }
    atomic_write(&service_file(data_home), text.as_bytes())
}

/// Removes the service file when Cajonera wrote it. Returns whether it did.
fn disable_at(data_home: &Path) -> io::Result<bool> {
    let path = service_file(data_home);
    match std::fs::read_to_string(&path) {
        Ok(text) if is_ours(&text) => std::fs::remove_file(path).map(|()| true),
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether the bus would start a Cajonera that is still there.
fn is_enabled_at(data_home: &Path) -> bool {
    std::fs::read_to_string(service_file(data_home)).is_ok_and(|text| {
        is_ours(&text)
            && value(&text, "Exec")
                .and_then(|exec| exec.strip_prefix('\'')?.split_once('\''))
                .is_some_and(|(program, _)| Path::new(program).is_file())
    })
}

/// A file of the user's that already gives the name to another program. They chose it.
fn other_service(data_home: &Path) -> io::Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(data_home.join("dbus-1/services")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension() == Some(OsStr::new("service"))
            && let Ok(text) = std::fs::read_to_string(&path)
            && value(&text, "Name") == Some(NAME)
            && !is_ours(&text)
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn is_ours(text: &str) -> bool {
    text.lines().next() == Some(MARK)
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

fn render(program: &Path) -> io::Result<String> {
    // Bus daemons do not agree on how to read an escape inside a quoted path.
    let program = program
        .to_str()
        .filter(|path| {
            path.starts_with('/')
                && !path.contains(|c: char| c.is_control() || matches!(c, '\'' | '\\'))
        })
        .ok_or_else(|| {
            io::Error::other(format!(
                "the session bus cannot start a program at {}",
                program.display()
            ))
        })?;
    Ok(format!(
        "{MARK}\n[D-BUS Service]\nName={NAME}\nExec='{program}' {SERVICE_FLAG}\n"
    ))
}

async fn call_bus<B, T>(connection: &zbus::Connection, method: &str, body: &B) -> Option<T>
where
    B: serde::Serialize + zbus::wire::DynamicType,
    T: serde::de::DeserializeOwned + zbus::wire::Type,
{
    let bus = "org.freedesktop.DBus";
    let reply = connection
        .call_method(Some(bus), "/org/freedesktop/DBus", Some(bus), method, body)
        .await
        .ok()?;
    reply.body().deserialize::<T>().ok()
}

/// The bus only looks for new service files by itself in the folders that existed when it
/// started.
fn reload_bus() {
    zbus::block_on(async {
        let connection = zbus::Connection::session().await.ok()?;
        call_bus::<_, ()>(&connection, "ReloadConfig", &()).await
    });
}

/// Whether the name belongs now to a program that is not Cajonera.
fn another_program_answers() -> bool {
    let owner = zbus::block_on(async {
        let connection = zbus::Connection::session().await.ok()?;
        call_bus::<_, u32>(&connection, "GetConnectionUnixProcessID", &(NAME,)).await
    });
    let Some(pid) = owner else {
        return false;
    };
    let ours = std::fs::read_link("/proc/self/exe").ok();
    let theirs = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    ours.is_none() || ours != theirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::Child;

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

        async fn connect(&self) -> zbus::Connection {
            zbus::connection::Builder::address(self.address.as_str())
                .build()
                .await
                .unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// Stands for Cajonera: writes the token and then its arguments, one per line.
    fn recorder(dir: &Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let (program, log) = (dir.join("record"), dir.join("log"));
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$XDG_ACTIVATION_TOKEN\" \"$@\" > '{0}.new'\nmv '{0}.new' '{0}'\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (program, log)
    }

    fn recorded(log: &Path) -> Vec<String> {
        for _ in 0..500 {
            if let Ok(text) = std::fs::read_to_string(log) {
                std::fs::remove_file(log).unwrap();
                return text.lines().map(str::to_owned).collect();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the call started nothing");
    }

    #[test]
    fn calls_become_launches_and_the_name_is_given_back() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: dbus-daemon is not installed");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let (program, log) = recorder(dir.path());
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                zbus::block_on(async {
                    let connection = bus.connect().await;
                    serve(&connection, program.clone(), Duration::from_secs(1)).await
                })
            });
            zbus::block_on(async {
                let client = bus.connect().await;
                for _ in 0..500 {
                    if call_bus::<_, bool>(&client, "NameHasOwner", &(NAME,)).await == Some(true) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let call = async |method: &str, uris: &[&str], token: &str| {
                    client
                        .call_method(Some(NAME), OBJECT, Some(NAME), method, &(uris, token))
                        .await
                };
                call(
                    "ShowItems",
                    &[
                        "file:///tmp/a%20b%23%C3%B1.txt",
                        "https://example.com/x",
                        "file:///tmp/$(touch x)",
                    ],
                    "token-1",
                )
                .await
                .unwrap();
                assert_eq!(
                    recorded(&log),
                    [
                        "token-1",
                        "--select",
                        "/tmp/a b#ñ.txt",
                        "--select",
                        "/tmp/$(touch x)"
                    ]
                );
                call("ShowFolders", &["file:///tmp"], "").await.unwrap();
                assert_eq!(recorded(&log), ["", "--show-folder", "/tmp"]);
                call("ShowItemProperties", &["file:///tmp/a"], "")
                    .await
                    .unwrap();
                assert_eq!(recorded(&log), ["", "--show-properties", "/tmp/a"]);
                for uris in [&[][..], &["https://example.com/x"], &["file://server/a"]] {
                    let error = call("ShowItems", uris, "").await.unwrap_err();
                    assert!(error.to_string().contains("InvalidArgs"), "{error}");
                }
            });
            server.join().unwrap().unwrap();
        });
        assert!(!log.exists(), "a refused call starts nothing");
        let owned = zbus::block_on(async {
            call_bus::<_, bool>(&bus.connect().await, "NameHasOwner", &(NAME,)).await
        });
        assert_eq!(owned, Some(false));
    }

    #[test]
    fn a_name_with_an_owner_is_left_alone() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: dbus-daemon is not installed");
            return;
        };
        zbus::block_on(async {
            let other = bus.connect().await;
            // Even an owner that would let itself be replaced.
            other
                .request_name_with_flags(
                    NAME,
                    zbus::fdo::RequestNameFlags::ALLOW_REPLACEMENT.into(),
                )
                .await
                .unwrap();
            let connection = bus.connect().await;
            serve(&connection, "/nonexistent".into(), Duration::from_secs(60))
                .await
                .unwrap();
            let owner: Option<String> = call_bus(&connection, "GetNameOwner", &(NAME,)).await;
            assert_eq!(
                owner.as_deref(),
                other.unique_name().map(|name| name.as_str())
            );
        });
    }

    #[test]
    fn a_call_is_limited_in_paths_bytes_and_token() {
        let many: Vec<String> = (0..MAX_PATHS + 5)
            .map(|n| format!("file:///tmp/{n}"))
            .collect();
        assert_eq!(local_paths(&many).len(), MAX_PATHS);
        let long: Vec<String> = (0..200)
            .map(|n| format!("file:///tmp/{n}{}", "x".repeat(4000)))
            .collect();
        let kept = local_paths(&long);
        assert!(!kept.is_empty() && kept.len() < long.len());

        let token = |token: &str| {
            launch(Path::new("/bin/true"), ShowKind::Items, &[], token)
                .get_envs()
                .find(|(name, _)| *name == "XDG_ACTIVATION_TOKEN")
                .and_then(|(_, value)| value.map(OsStr::to_os_string))
        };
        assert_eq!(token("abc"), Some("abc".into()));
        for unusable in ["", "a\0b", &"x".repeat(MAX_TOKEN + 1)] {
            assert_eq!(token(unusable), None);
        }
    }

    #[test]
    fn the_service_file_comes_and_goes_with_the_users_choice() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("my apps").join("cajonera");
        assert!(!is_enabled_at(dir.path()));
        assert!(!disable_at(dir.path()).unwrap());

        enable_at(dir.path(), &program).unwrap();
        let text = std::fs::read_to_string(service_file(dir.path())).unwrap();
        assert!(text.contains("[D-BUS Service]\nName=org.freedesktop.FileManager1\n"));
        assert!(text.contains(&format!(
            "Exec='{}' --file-manager-service\n",
            program.display()
        )));
        assert!(!is_enabled_at(dir.path()), "that program does not exist");
        std::fs::create_dir(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        assert!(is_enabled_at(dir.path()));

        enable_at(dir.path(), &program).unwrap();
        assert!(disable_at(dir.path()).unwrap());
        assert!(!service_file(dir.path()).exists());
    }

    #[test]
    fn another_programs_service_file_is_never_touched() {
        let dir = tempfile::tempdir().unwrap();
        let services = dir.path().join("dbus-1/services");
        std::fs::create_dir_all(&services).unwrap();
        let text = "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/bin/other\n";
        for name in ["org.freedesktop.FileManager1.service", "other.service"] {
            let path = services.join(name);
            std::fs::write(&path, text).unwrap();
            let error = enable_at(dir.path(), Path::new("/usr/bin/cajonera")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert!(error.to_string().contains(name), "{error}");
            assert!(!disable_at(dir.path()).unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn a_path_the_bus_could_misread_is_refused() {
        for program in ["cajonera", "/opt/it's/cajonera", "/opt/a\\b", "/opt/a\nb"] {
            assert!(render(Path::new(program)).is_err(), "{program:?}");
        }
    }
}
