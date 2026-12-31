//! Executable and macOS application bundle updates for per-user Rune distributions. No Rune dependency.
#![forbid(unsafe_code)]
mod install;
#[cfg(target_os = "macos")]
mod macos;
mod release;

use release::{Release, Result};
use semver::Version;
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};

static CLIENT: OnceLock<Client> = OnceLock::new();
static INSTANCE: OnceLock<File> = OnceLock::new();
static READY: Mutex<Option<Version>> = Mutex::new(None);

struct Client {
    config: Config,
    send: mpsc::Sender<Action>,
    status: Mutex<Status>,
}

#[derive(Clone)]
struct Config {
    app: &'static str,
    version: Version,
    key: [u8; 32],
    base: String,
    exe: PathBuf,
    dir: PathBuf,
}
impl Config {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
    fn target(&self) -> String {
        format!("{}-{}-{}", self.app, env::consts::OS, env::consts::ARCH)
    }
    fn helper(&self) -> PathBuf {
        self.file(&format!("apply{}", env::consts::EXE_SUFFIX))
    }
    fn prepare_helper(&self) -> Result<()> {
        // Always run a copy of the trusted host, never the download.
        let temp = self.file("host.tmp");
        fs::copy(&self.exe, &temp)?;
        fs::rename(temp, self.helper())?;
        Ok(())
    }
    fn read_release(&self) -> Result<Release> {
        Release::parse(self, &fs::read(self.file("manifest"))?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Checking,
    Current,
    Ready,
    Error,
}
#[derive(Clone, Copy)]
pub struct Status {
    pub automatic: bool,
    pub on_quit: bool,
    pub phase: Phase,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Check,
    Automatic(bool),
    OnQuit(bool),
}

pub fn status() -> Option<Status> {
    Some(*CLIENT.get()?.status.lock().ok()?)
}
pub fn ready() -> Option<Version> {
    READY.lock().ok()?.clone()
}
pub fn request(action: Action) {
    if let Some(client) = CLIENT.get() {
        let _ = client.send.send(action);
    }
}

// The updater is enabled only by a distributor embedding both values. Source,
// repository-manager and development builds remain offline by default.
fn configuration(app: &'static str, version: &str) -> Option<Config> {
    let key = release::decode(option_env!("RUNE_UPDATE_KEY")?).ok()?;
    let base = option_env!("RUNE_UPDATE_FEED")?
        .trim_end_matches('/')
        .to_owned();
    if !base.starts_with("https://")
        || !cfg!(any(windows, target_os = "linux", target_os = "macos"))
    {
        return None;
    }
    let path = env::current_exe().ok()?.canonicalize().ok()?;
    let name = format!("{app}{}", env::consts::EXE_SUFFIX);
    let home = PathBuf::from(env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })?);
    let locations = if cfg!(target_os = "macos") {
        vec![home.join("Applications")]
    } else if cfg!(windows) {
        vec![home.join("Programs").join(app)]
    } else {
        vec![home.join(".local/bin"), home.join(".local/lib").join(app)]
    };
    for folder in locations {
        let Ok(folder) = folder.canonicalize() else {
            continue;
        };
        #[cfg(not(target_os = "macos"))]
        let exe = folder.join(&name);
        #[cfg(target_os = "macos")]
        let exe = macos::executable(&folder, &name)?;
        let dir = folder.join(format!(".{app}-updates"));
        if path != exe && path != dir.join(format!("apply{}", env::consts::EXE_SUFFIX)) {
            continue;
        }
        if fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
            return None;
        }
        fs::create_dir_all(&dir).ok()?;
        return Some(Config {
            app,
            version: Version::parse(version).ok()?,
            key,
            base,
            exe,
            dir,
        });
    }
    None
}

type Resident = (fn(), fn());
static ON_REPLACE: OnceLock<Resident> = OnceLock::new();

/// For an application that keeps a process running from its own program file: `pause` closes it
/// before the file is replaced and `resume` starts it again, also when the update fails.
/// Call before [`entry`].
pub fn on_replace(pause: fn(), resume: fn()) {
    let _ = ON_REPLACE.set((pause, resume));
}

/// Call before parsing application arguments. Returns true for helper/CLI runs.
pub fn entry(app: &'static str, version: &str) -> bool {
    let arg = env::args_os().nth(1);
    let arg = arg.as_deref().and_then(|s| s.to_str()).unwrap_or("");
    let Some(c) = configuration(app, version) else {
        if arg == "--rune-update" {
            eprintln!("Updates require a managed installation.");
            return true;
        }
        return false;
    };
    if env::current_exe().and_then(fs::canonicalize).ok().as_ref() == Some(&c.helper()) {
        if matches!(arg, "--restart" | "--install")
            && let Err(e) = install::apply(&c, arg == "--restart")
        {
            eprintln!("Update: {e}");
            let _ = fs::write(c.file("error"), e.to_string());
            std::process::exit(1);
        }
        return true;
    }
    if arg == "--rune-update" {
        if let Err(e) = cli(&c) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return true;
    }
    if let Ok(file) = lockfile(&c.file("instances"))
        && file.try_lock_shared().is_ok()
    {
        let _ = INSTANCE.set(file);
        let _ = CONFIG.set(c);
    }
    false
}

static CONFIG: OnceLock<Config> = OnceLock::new();
fn lockfile(path: &Path) -> Result<File> {
    Ok(File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?)
}

fn cli(c: &Config) -> Result<()> {
    match env::args().nth(2).as_deref() {
        Some("check") => match release::check(c)? {
            Some(v) => println!("Ready: {v}"),
            None => println!("Current: {}", c.version),
        },
        Some("auto") => flag(c, "manual", false)?,
        Some("manual") => flag(c, "manual", true)?,
        Some("on-quit") => flag(c, "on-quit", true)?,
        Some("no-on-quit") => flag(c, "on-quit", false)?,
        _ => return Err("--rune-update check|auto|manual|on-quit|no-on-quit".into()),
    }
    Ok(())
}

fn flag(c: &Config, name: &str, value: bool) -> Result<()> {
    let p = c.file(name);
    if value {
        fs::write(p, [])?;
    } else if p.exists() {
        fs::remove_file(p)?;
    }
    Ok(())
}

/// Attach after the first frame; notify pushes a redraw through the host handle.
pub fn start(notify: impl Fn() + Send + 'static) {
    let Some(c) = CONFIG.get() else { return };
    let (send, receive) = mpsc::channel();
    let status = Status {
        automatic: !c.file("manual").exists(),
        on_quit: c.file("on-quit").exists(),
        phase: Phase::Idle,
    };
    if CLIENT
        .set(Client {
            config: c.clone(),
            send,
            status: Mutex::new(status),
        })
        .is_err()
    {
        return;
    }
    thread::spawn(move || {
        let client = CLIENT.get().unwrap();
        let mut state = status;
        let publish = |s| {
            *client.status.lock().unwrap() = s;
            notify();
        };
        if let Ok(r) = c.read_release()
            && r.version > c.version
            && r.verify(&c.file("payload")).is_ok()
            && let Ok(lock) = lockfile(&c.file("worker"))
            && lock.try_lock().is_ok()
            && c.prepare_helper().is_ok()
        {
            *READY.lock().unwrap() = Some(r.version);
            state.phase = Phase::Ready;
        }
        if fs::remove_file(c.file("error")).is_ok() {
            state.phase = Phase::Error;
        }
        publish(state);
        const RETRY_DELAYS: [u64; 3] = [5 * 60, 15 * 60, 60 * 60];
        let mut delay = Duration::from_secs(3);
        let mut failures: usize = 0;
        loop {
            let action = match receive.recv_timeout(delay) {
                Ok(a) => a,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {
                    delay = Duration::from_secs(6 * 3600);
                    if c.file("manual").exists() || ready().is_some() {
                        continue;
                    }
                    Action::Check
                }
            };
            let result = match action {
                Action::Automatic(v) => flag(c, "manual", !v).map(|_| {
                    state.automatic = v;
                    if v && ready().is_none() {
                        let _ = client.send.send(Action::Check);
                    }
                }),
                Action::OnQuit(v) => flag(c, "on-quit", v).map(|_| state.on_quit = v),
                Action::Check => {
                    state.phase = Phase::Checking;
                    publish(state);
                    release::check(c).map(|version| {
                        failures = 0;
                        delay = Duration::from_secs(6 * 3600);
                        if let Some(v) = version {
                            *READY.lock().unwrap() = Some(v);
                        }
                        state.phase = if ready().is_some() {
                            Phase::Ready
                        } else {
                            Phase::Current
                        };
                    })
                }
            };
            if let Err(e) = result {
                eprintln!("Update: {e}");
                state.phase = Phase::Error;
                if action == Action::Check {
                    let secs = RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)];
                    failures = failures.saturating_add(1);
                    delay = Duration::from_secs(secs);
                }
            }
            publish(state);
        }
    });
}

/// Only request quit if the helper was actually launched.
pub fn restart() -> bool {
    launch(true)
}
pub fn on_quit() {
    if status().is_some_and(|s| s.on_quit) {
        launch(false);
    }
}
fn launch(restart: bool) -> bool {
    let Some(client) = CLIENT.get() else {
        return false;
    };
    let c = &client.config;
    let Ok(mut ready) = READY.lock() else {
        return false;
    };
    if ready.is_none() {
        return false;
    }
    if Command::new(c.helper())
        .arg(if restart { "--restart" } else { "--install" })
        .spawn()
        .is_err()
    {
        return false;
    }
    *ready = None;
    true
}

/// `on_ready` may also fire for skipped frames. Confirm a supervised launch only
/// after Rune has actually drawn the new window.
pub fn supervised() -> bool {
    CONFIG.get().is_some() && env::var_os("RUNE_UPDATE_BOOT").is_some()
}
pub fn confirm_frame() {
    if let Some(c) = CONFIG.get()
        && supervised()
    {
        let _ = fs::write(c.file("booted"), std::process::id().to_string());
    }
}

#[macro_export]
macro_rules! watch_boot {
    ($app:expr) => {{
        let app = $app;
        if $crate::supervised() {
            let mut first = true;
            app.on_frame_drawn(move |_| {
                if first {
                    first = false;
                    $crate::confirm_frame();
                }
            })
        } else {
            app
        }
    }};
}
/// Shared Rune binding. The host retains its pinned Rune revision and lifecycle.
#[macro_export]
macro_rules! attach {
    ($app:expr) => {{
        let app = $crate::watch_boot!($app);
        let handle = app.handle();
        app.on_ready(move |_| {
            let handle = handle.clone();
            $crate::start(move || handle.update(|_, _| {}));
        })
        .on_quit(|_, _| $crate::on_quit())
    }};
}

/// Attach to an existing container without reserving any space while idle.
#[macro_export]
macro_rules! pill {
    ($handler:ident, $parent:expr, $es:expr, $accent:expr, $enabled:expr, $press:expr) => {{
        $crate::pill!(@label $handler, $parent, if $es { "Actualizar" } else { "Update" }, $accent, $enabled, $press)
    }};
    (@label $handler:ident, $parent:expr, $title:expr, $accent:expr, $enabled:expr, $press:expr) => {{
        let parent = $parent;
        if let Some(version) = $crate::ready() {
            let title = $title;
            let enabled = $enabled;
            let accent = $accent;
            let label = format!("{title} · {version}");
            let button = rune::el()
                .key("rune-update")
                .h(23.0)
                .px(8.0)
                .center()
                .radius(10.0)
                .fill(accent.alpha(0.12))
                .role("button")
                .label(label.clone())
                .help(label)
                .disabled(!enabled)
                .focusable(enabled)
                .child(
                    rune::text(title)
                        .font(rune::TextStyle::new(12.0, 600.0))
                        .color(accent),
                );
            parent.child(if enabled {
                button.hover_fill(accent.alpha(0.22)).$handler($press)
            } else {
                button
            })
        } else {
            parent
        }
    }};
}
