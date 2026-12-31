//! `Win+E` on Windows: which program it opens for this account.
//!
//! Windows looks the shortcut up in the registry, where a user can name another program.
//! Newer versions open File Explorer directly instead. There, Cajonera also keeps a listener
//! that starts with the session: this program with [`FLAG`]` listen`, which opens no window
//! and only waits for the shortcut (`cajonera_winshare::win_e`).
//!
//! Nothing changes until the user asks for it, and turning it off leaves the registry as it
//! was.

use std::io;

/// Runs one action of this module instead of the application: `listen`, `enable`, `disable`,
/// `stop` or `resume`. The installer uses all but the first.
pub const FLAG: &str = "--win-e";

/// What `Win+E` does for this account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WinE {
    /// It opens this copy of Cajonera.
    pub on: bool,
    /// This Windows needs the listener.
    pub background: bool,
}

/// `None` where the system has no such shortcut.
///
/// Blocking, like the rest of this module: call it from a worker.
pub fn status() -> Option<WinE> {
    #[cfg(windows)]
    {
        Some(platform::status())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Open this copy of Cajonera with the shortcut. Only after the user asked for it. Does
/// nothing outside Windows, like the functions below.
pub fn enable() -> io::Result<()> {
    #[cfg(windows)]
    platform::enable()?;
    Ok(())
}

/// Give the shortcut back to the program that had it.
pub fn disable() -> io::Result<()> {
    #[cfg(windows)]
    platform::disable()?;
    Ok(())
}

/// Start the listener if the shortcut is on and it is missing, as after a Windows update that
/// makes it necessary.
pub fn refresh() -> io::Result<()> {
    #[cfg(windows)]
    platform::refresh()?;
    Ok(())
}

/// Close the listener, so the program file can be replaced. [`resume`] starts it again.
pub fn stop() -> io::Result<()> {
    #[cfg(windows)]
    cajonera_winshare::win_e::stop()?;
    Ok(())
}

/// Start the listener again after [`stop`], from the file that is registered now.
pub fn resume() -> io::Result<()> {
    #[cfg(windows)]
    platform::resume()?;
    Ok(())
}

/// Dispatch before the updater, logging or the window: the exit code when this process was
/// started for one of the actions of [`FLAG`].
#[cfg(windows)]
pub fn entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    let action = args.next();
    let result = match action.as_deref().and_then(|action| action.to_str()) {
        Some("listen") => platform::listen(),
        Some("enable") => enable(),
        Some("disable") => disable(),
        Some("stop") => stop(),
        Some("resume") => resume(),
        _ => return Some(2),
    };
    Some(i32::from(result.is_err()))
}

#[cfg(windows)]
mod platform {
    use super::{FLAG, WinE};
    use cajonera_winshare::win_e as listener;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use windows_registry::{CURRENT_USER, Key};

    /// The folder Explorer opens with the shortcut, and its verb.
    const HOME: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
    const COMMAND: &str = r"\shell\opennewwindow\command";
    /// Windows' own handler. An empty one makes it run the command.
    const DELEGATE: &str = "DelegateExecute";

    const BACKUP: &str = r"Software\Cajonera\Installer";
    const HAD: &str = "PrevWinEHadValue";
    const PREVIOUS: &str = "PrevWinECommand";
    const PREVIOUS_DELEGATE: &str = "PrevWinEDelegate";

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "Cajonera Win+E";

    /// Explorer lists here, for each session, the programs it opens without the registry.
    const SESSIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";
    const DIRECT: &str = "DirectLaunchHandlers";
    const EXPLORER: &str = "microsoft.windows.explorer";

    fn err(e: windows::core::Error) -> io::Error {
        io::Error::other(e.to_string())
    }

    fn missing(e: &windows::core::Error) -> bool {
        e.code().0 as u32 == 0x80070002
    }

    /// `None` for a key or a value that does not exist.
    fn known<T>(result: windows::core::Result<T>) -> io::Result<Option<T>> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    fn command_key() -> String {
        format!("{HOME}{COMMAND}")
    }

    fn command_for(program: &Path) -> io::Result<String> {
        let program = program
            .to_str()
            .ok_or_else(|| io::Error::other("executable path is not valid Unicode"))?;
        Ok(format!("\"{program}\""))
    }

    /// The program of a command written by [`take`], from any copy of Cajonera.
    fn cajonera_in(command: &str) -> Option<PathBuf> {
        let program = PathBuf::from(command.strip_prefix('"')?.strip_suffix('"')?);
        program
            .file_name()?
            .eq_ignore_ascii_case("cajonera.exe")
            .then_some(program)
    }

    fn registered(root: &Key) -> io::Result<Option<String>> {
        match known(root.open(command_key()))? {
            Some(key) => known(key.get_string("")),
            None => Ok(None),
        }
    }

    fn is_on(root: &Key, program: &Path) -> bool {
        let Ok(command) = command_for(program) else {
            return false;
        };
        registered(root)
            .ok()
            .flatten()
            .is_some_and(|current| current.eq_ignore_ascii_case(&command))
    }

    /// Point the shortcut at `program` and keep what another program had there.
    fn take(root: &Key, program: &Path) -> io::Result<()> {
        let command = command_for(program)?;
        let current = registered(root)?;
        let key = root.create(command_key()).map_err(err)?;
        if current.as_deref().and_then(cajonera_in).is_none() {
            forget_backup(root)?;
            let backup = root.create(BACKUP).map_err(err)?;
            if let Some(current) = &current {
                backup.set_string(PREVIOUS, current).map_err(err)?;
            }
            if let Some(delegate) = known(key.get_string(DELEGATE))? {
                backup
                    .set_string(PREVIOUS_DELEGATE, delegate)
                    .map_err(err)?;
            }
            backup
                .set_u32(HAD, u32::from(current.is_some()))
                .map_err(err)?;
        }
        // In this order the shortcut never has an empty handler and no command.
        key.set_string("", command).map_err(err)?;
        key.set_string(DELEGATE, "").map_err(err)
    }

    /// Undo [`take`], unless another program took the shortcut later.
    fn give_back(root: &Key) -> io::Result<()> {
        if registered(root)?.as_deref().and_then(cajonera_in).is_some() {
            let key = root.create(command_key()).map_err(err)?;
            let backup = known(root.open(BACKUP))?;
            let saved = |name| match &backup {
                Some(backup) => known(backup.get_string(name)),
                None => Ok(None),
            };
            for (name, value) in [
                (DELEGATE, saved(PREVIOUS_DELEGATE)?),
                ("", saved(PREVIOUS)?),
            ] {
                match value {
                    Some(value) => key.set_string(name, value).map_err(err)?,
                    None => {
                        known(key.remove_value(name))?;
                    }
                }
            }
            drop(key);
            remove_empty(root)?;
        }
        forget_backup(root)
    }

    /// Remove the keys that [`take`] made, from the inside out, while they hold nothing.
    fn remove_empty(root: &Key) -> io::Result<()> {
        let mut path = command_key();
        while path.len() >= HOME.len() {
            if let Some(key) = known(root.open(&path))? {
                let used = key.keys().map_err(err)?.next().is_some()
                    || key.values().map_err(err)?.next().is_some();
                drop(key);
                if used {
                    break;
                }
                root.remove_tree(&path).map_err(err)?;
            }
            let Some(end) = path.rfind('\\') else { break };
            path.truncate(end);
        }
        Ok(())
    }

    fn forget_backup(root: &Key) -> io::Result<()> {
        if known(root.open(BACKUP))?.is_some() {
            let backup = root.create(BACKUP).map_err(err)?;
            for name in [HAD, PREVIOUS, PREVIOUS_DELEGATE] {
                known(backup.remove_value(name))?;
            }
        }
        Ok(())
    }

    /// Whether Explorer said that it opens itself without the registry.
    fn skips_registry(root: &Key) -> bool {
        let Ok(sessions) = root.open(SESSIONS) else {
            return false;
        };
        let Ok(names) = sessions.keys() else {
            return false;
        };
        names.into_iter().any(|session| {
            sessions
                .open(format!(r"{session}\{DIRECT}"))
                .is_ok_and(|key| key.get_type(EXPLORER).is_ok())
        })
    }

    fn starts_with_session() -> bool {
        CURRENT_USER
            .open(RUN)
            .is_ok_and(|run| run.get_type(RUN_VALUE).is_ok())
    }

    fn start(program: &Path) -> io::Result<()> {
        // From an administrator, it would open Cajonera as administrator. It starts with the
        // next session.
        if listener::is_running() || listener::is_elevated() {
            return Ok(());
        }
        listener::start_listener(program, &format!("{FLAG} listen"))?;
        if listener::wait_until_running(Duration::from_secs(5)) {
            Ok(())
        } else {
            Err(io::Error::other("the shortcut listener did not start"))
        }
    }

    fn start_with_session(program: &Path) -> io::Result<()> {
        let command = format!("{} {FLAG} listen", command_for(program)?);
        let run = CURRENT_USER.create(RUN).map_err(err)?;
        run.set_string(RUN_VALUE, command).map_err(err)?;
        start(program)
    }

    pub fn status() -> WinE {
        WinE {
            on: std::env::current_exe().is_ok_and(|program| is_on(CURRENT_USER, &program)),
            background: skips_registry(CURRENT_USER),
        }
    }

    pub fn enable() -> io::Result<()> {
        let program = std::env::current_exe()?;
        // Another copy of Cajonera may be listening.
        listener::stop()?;
        take(CURRENT_USER, &program)?;
        cajonera_winshare::notify_associations_changed();
        if skips_registry(CURRENT_USER) || starts_with_session() {
            start_with_session(&program)?;
        }
        Ok(())
    }

    pub fn disable() -> io::Result<()> {
        let stopped = listener::stop();
        if let Some(run) = known(CURRENT_USER.open(RUN))?
            && run.get_type(RUN_VALUE).is_ok()
        {
            let run = CURRENT_USER.create(RUN).map_err(err)?;
            run.remove_value(RUN_VALUE).map_err(err)?;
        }
        give_back(CURRENT_USER)?;
        cajonera_winshare::notify_associations_changed();
        stopped
    }

    pub fn refresh() -> io::Result<()> {
        let program = std::env::current_exe()?;
        if !is_on(CURRENT_USER, &program) {
            return Ok(());
        }
        if starts_with_session() {
            start(&program)
        } else if skips_registry(CURRENT_USER) {
            start_with_session(&program)
        } else {
            Ok(())
        }
    }

    pub fn resume() -> io::Result<()> {
        if !starts_with_session() {
            return Ok(());
        }
        match registered(CURRENT_USER)?.as_deref().and_then(cajonera_in) {
            Some(program) => start(&program),
            None => Ok(()),
        }
    }

    pub fn listen() -> io::Result<()> {
        let program = std::env::current_exe()?;
        // Another program, or another copy, has the shortcut now.
        if !is_on(CURRENT_USER, &program) {
            return Ok(());
        }
        listener::listen(&program)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A private registry root, removed at the end.
        struct Root(Key, String);

        impl Root {
            fn new(name: &str) -> Self {
                let path = format!(r"Software\CajoneraTests-{name}-{}", std::process::id());
                Self(CURRENT_USER.create(&path).unwrap(), path)
            }
        }

        impl Drop for Root {
            fn drop(&mut self) {
                let _ = CURRENT_USER.remove_tree(&self.1);
            }
        }

        fn exe(folder: &str) -> PathBuf {
            PathBuf::from(format!(r"C:\{folder}\cajonera.exe"))
        }

        #[test]
        fn turning_it_off_leaves_no_key_behind() {
            let root = Root::new("win-e-clean");
            let program = exe("A b");
            assert!(!is_on(&root.0, &program));
            take(&root.0, &program).unwrap();
            assert!(is_on(&root.0, &program));
            assert!(!is_on(&root.0, &exe("other")));
            let key = root.0.open(command_key()).unwrap();
            assert_eq!(key.get_string("").unwrap(), r#""C:\A b\cajonera.exe""#);
            assert_eq!(key.get_string(DELEGATE).unwrap(), "");
            drop(key);
            give_back(&root.0).unwrap();
            assert!(root.0.open(HOME).is_err());
            assert_eq!(
                root.0.open(BACKUP).unwrap().values().unwrap().count(),
                0,
                "no backup is left"
            );
            give_back(&root.0).unwrap();
        }

        #[test]
        fn the_previous_program_comes_back() {
            let root = Root::new("win-e-previous");
            let key = root.0.create(command_key()).unwrap();
            key.set_string("", "other.exe").unwrap();
            key.set_string(DELEGATE, "{x}").unwrap();
            take(&root.0, &exe("a")).unwrap();
            // Another copy of Cajonera is not a previous program.
            take(&root.0, &exe("b")).unwrap();
            assert!(is_on(&root.0, &exe("b")));
            give_back(&root.0).unwrap();
            assert_eq!(key.get_string("").unwrap(), "other.exe");
            assert_eq!(key.get_string(DELEGATE).unwrap(), "{x}");
        }

        #[test]
        fn a_later_program_keeps_the_shortcut() {
            let root = Root::new("win-e-later");
            take(&root.0, &exe("a")).unwrap();
            let key = root.0.create(command_key()).unwrap();
            key.set_string("", "later.exe").unwrap();
            give_back(&root.0).unwrap();
            assert_eq!(key.get_string("").unwrap(), "later.exe");
            assert_eq!(key.get_string(DELEGATE).unwrap(), "");
        }

        #[test]
        fn knows_when_explorer_skips_the_registry() {
            let root = Root::new("win-e-direct");
            assert!(!skips_registry(&root.0));
            let key = root.0.create(format!(r"{SESSIONS}\1\{DIRECT}")).unwrap();
            assert!(!skips_registry(&root.0));
            key.set_u32(EXPLORER, 1).unwrap();
            assert!(skips_registry(&root.0));
        }
    }
}
