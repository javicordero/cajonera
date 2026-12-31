//! Terminal detection and argv construction.
//!
//! Resolution order (first one found on `PATH` wins):
//! configured command -> `$TERMINAL` -> `xdg-terminal-exec` -> `konsole` ->
//! `gnome-terminal` -> `kitty` -> `alacritty` -> `xterm`. On Windows the fixed list is
//! `alacritty` -> `wt` (Windows Terminal) -> `pwsh` -> `powershell` -> `cmd`.
//!
//! Each terminal gets its documented exec form. Terminals without a directory
//! option run `sh -c 'cd <dir> && exec $SHELL'` instead, with the directory
//! shell-quoted. Windows shells take no directory at all: they start in the working
//! directory of the new process. The argv is always spawned directly (never through a shell on our
//! side) with the pane directory as the child's working directory.

use std::io;
use std::path::Path;
use std::process::Command;

/// Which terminal was detected and which exec form it uses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalKind {
    /// User-configured template (`navigation.terminal`), `%d` expanded.
    Configured,
    /// `$TERMINAL` from the environment.
    Environment,
    /// `xdg-terminal-exec`, the freedesktop launcher.
    XdgTerminalExec,
    Konsole,
    GnomeTerminal,
    Kitty,
    Alacritty,
    Xterm,
    /// `wt`, the Windows Terminal launcher.
    WindowsTerminal,
    /// `pwsh`, `powershell` or `cmd`: opens its own console in the working directory.
    WindowsShell,
}

/// A detected terminal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Terminal {
    pub kind: TerminalKind,
    /// Executable name (or absolute path) that was found on `PATH`.
    pub program: String,
    /// Raw configured template, kept for `%d` expansion (only for `Configured`).
    pub template: Option<String>,
}

impl Terminal {
    fn from_program(program: String, kind: TerminalKind) -> Self {
        let kind = match kind {
            TerminalKind::Environment => known_kind(&program).unwrap_or(kind),
            other => other,
        };
        Self {
            kind,
            program,
            template: None,
        }
    }

    /// Build the full argv for opening a terminal in `dir`.
    ///
    /// The returned vector always has at least the program at index 0 and is meant to
    /// be passed to [`spawn`] (or inspected by the UI's preview of the command).
    pub fn argv(&self, dir: &Path) -> Vec<String> {
        let dir = dir.to_string_lossy();
        match &self.template {
            Some(template) => {
                let mut argv = split_command_line(template);
                if argv.is_empty() {
                    argv.push(self.program.clone());
                }
                if template.contains("%d") {
                    let dir = if known_kind(&self.program) == Some(TerminalKind::WindowsTerminal) {
                        escape_wt(&dir)
                    } else {
                        dir.into_owned()
                    };
                    for arg in &mut argv {
                        *arg = expand_dir(arg, &dir);
                    }
                    return argv;
                }
                // No placeholder: append the documented form for the program.
                self.append_known_form(argv, &dir)
            }
            None => {
                let argv = vec![self.program.clone()];
                self.append_known_form(argv, &dir)
            }
        }
    }

    /// Like [`Terminal::argv`], but runs `command` inside the terminal instead of a
    /// login shell. The command is wrapped in `sh -c 'cd <dir> && exec ...'` with every
    /// argument shell-quoted; the Exec argv itself is never flattened into a string.
    pub fn argv_for_command(&self, dir: &Path, command: &[String]) -> Vec<String> {
        let dir_str = dir.to_string_lossy();
        let script = if command.is_empty() {
            // Nothing to run: open a shell in the directory instead of `exec` alone.
            format!("cd {} && exec $SHELL", shell_quote(&dir_str))
        } else {
            format!(
                "cd {} && exec {}",
                shell_quote(&dir_str),
                shell_join(command)
            )
        };

        if self.kind == TerminalKind::Configured {
            let template = self.template.as_deref().unwrap_or_default();
            let mut argv = split_command_line(template);
            if argv.is_empty() {
                argv.push(self.program.clone());
            }
            if template.contains("%d") {
                for arg in &mut argv {
                    *arg = expand_dir(arg, &dir_str);
                }
                argv.extend_from_slice(command);
            } else {
                // Keep the configured options and run the command after `-e`.
                argv.push("-e".to_owned());
                argv.push("sh".to_owned());
                argv.push("-c".to_owned());
                argv.push(script);
            }
            return argv;
        }

        // Windows has no `sh` to wrap the command in; the directory is the option of
        // Windows Terminal or the working directory of the new console.
        match self.kind {
            TerminalKind::WindowsTerminal => {
                let mut argv = vec![self.program.clone(), "-d".to_owned(), escape_wt(&dir_str)];
                argv.extend(command.iter().map(|arg| escape_wt(arg)));
                return argv;
            }
            TerminalKind::WindowsShell if command.is_empty() => return vec![self.program.clone()],
            TerminalKind::WindowsShell => return command.to_vec(),
            _ => {}
        }

        let mut argv = match self.kind {
            TerminalKind::Konsole => vec![
                self.program.clone(),
                "--workdir".to_owned(),
                dir_str.into_owned(),
                "-e".to_owned(),
            ],
            TerminalKind::GnomeTerminal => vec![
                self.program.clone(),
                format!("--working-directory={dir_str}"),
                "--".to_owned(),
            ],
            TerminalKind::Kitty => {
                vec![
                    self.program.clone(),
                    "--directory".to_owned(),
                    dir_str.into_owned(),
                ]
            }
            TerminalKind::Alacritty => vec![
                self.program.clone(),
                "--working-directory".to_owned(),
                dir_str.into_owned(),
                "-e".to_owned(),
            ],
            TerminalKind::Xterm => vec![self.program.clone(), "-e".to_owned()],
            TerminalKind::XdgTerminalExec => vec![self.program.clone()],
            TerminalKind::Environment
            | TerminalKind::Configured
            | TerminalKind::WindowsTerminal
            | TerminalKind::WindowsShell => {
                vec![self.program.clone(), "-e".to_owned()]
            }
        };
        argv.push("sh".to_owned());
        argv.push("-c".to_owned());
        argv.push(script);
        argv
    }

    /// The argv to run `command` in a terminal that takes it as separate arguments, with
    /// no shell in between. `None` for the ones that do not.
    #[cfg(any(windows, test))]
    pub(crate) fn direct_argv(&self, dir: &Path, command: &[String]) -> Option<Vec<String>> {
        let kind = known_kind(&self.program)?;
        let windows_terminal = kind == TerminalKind::WindowsTerminal;
        if !windows_terminal && kind != TerminalKind::Alacritty {
            return None;
        }
        let dir = dir.to_str()?;
        let dir = if windows_terminal {
            escape_wt(dir)
        } else {
            dir.to_owned()
        };
        let template = self.template.as_deref().unwrap_or_default();
        let mut argv = split_command_line(template);
        if argv.is_empty() {
            argv.push(self.program.clone());
        }
        // The configured command already runs something of its own.
        if argv.iter().any(|arg| arg == "-e" || arg == "--command") {
            return None;
        }
        if template.contains("%d") {
            for arg in &mut argv {
                *arg = expand_dir(arg, &dir);
            }
        } else {
            argv.push(
                if windows_terminal {
                    "-d"
                } else {
                    "--working-directory"
                }
                .to_owned(),
            );
            argv.push(dir);
        }
        if windows_terminal {
            argv.extend(command.iter().map(|arg| escape_wt(arg)));
        } else {
            argv.push("-e".to_owned());
            argv.extend_from_slice(command);
        }
        Some(argv)
    }

    fn append_known_form(&self, mut argv: Vec<String>, dir: &str) -> Vec<String> {
        match self.kind {
            TerminalKind::Konsole => {
                argv.push("--workdir".to_owned());
                argv.push(dir.to_owned());
            }
            TerminalKind::GnomeTerminal => {
                argv.push(format!("--working-directory={dir}"));
            }
            TerminalKind::Kitty => {
                argv.push("--directory".to_owned());
                argv.push(dir.to_owned());
            }
            TerminalKind::Alacritty => {
                argv.push("--working-directory".to_owned());
                argv.push(dir.to_owned());
            }
            TerminalKind::Xterm | TerminalKind::Environment => {
                argv.push("-e".to_owned());
                argv.push("sh".to_owned());
                argv.push("-c".to_owned());
                argv.push(format!("cd {} && exec $SHELL", shell_quote(dir)));
            }
            TerminalKind::XdgTerminalExec => {
                // xdg-terminal-exec takes the command to run, not a -e flag.
                argv.push("sh".to_owned());
                argv.push("-c".to_owned());
                argv.push(format!("cd {} && exec $SHELL", shell_quote(dir)));
            }
            TerminalKind::WindowsTerminal => {
                argv.push("-d".to_owned());
                argv.push(escape_wt(dir));
            }
            // `spawn` already starts it in the directory.
            TerminalKind::WindowsShell => {}
            TerminalKind::Configured => {
                // A configured command with no %d is used verbatim; if it happens to
                // be a known terminal, append its directory option instead.
                if let Some(known) = known_kind(&self.program) {
                    let mut terminal = self.clone();
                    terminal.kind = known;
                    terminal.template = None;
                    return terminal.append_known_form(argv, dir);
                }
                argv.push(dir.to_owned());
            }
        }
        argv
    }
}

/// Windows Terminal separates its own commands with `;`, also inside an argument.
fn escape_wt(value: &str) -> String {
    value.replace(';', "\\;")
}

fn known_kind(program: &str) -> Option<TerminalKind> {
    let name = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "konsole" => Some(TerminalKind::Konsole),
        "gnome-terminal" => Some(TerminalKind::GnomeTerminal),
        "kitty" => Some(TerminalKind::Kitty),
        "alacritty" => Some(TerminalKind::Alacritty),
        "xterm" => Some(TerminalKind::Xterm),
        "xdg-terminal-exec" => Some(TerminalKind::XdgTerminalExec),
        "wt" => Some(TerminalKind::WindowsTerminal),
        "pwsh" | "powershell" | "cmd" => Some(TerminalKind::WindowsShell),
        _ => None,
    }
}

/// Terminals tried in order when nothing is configured.
#[cfg(not(windows))]
const CANDIDATES: &[&str] = &[
    "xdg-terminal-exec",
    "konsole",
    "gnome-terminal",
    "kitty",
    "alacritty",
    "xterm",
];
/// Terminals tried in order when nothing is configured. Alacritty is only there when the
/// user installed it, so it goes before the ones that come with the system.
#[cfg(windows)]
const CANDIDATES: &[&str] = &["alacritty", "wt", "pwsh", "powershell", "cmd"];

/// Detect the terminal to use.
///
/// `configured` is the `navigation.terminal` setting, `terminal_env` is `$TERMINAL`
/// and `path_env` is the `PATH` value to search (injectable for tests).
pub fn detect(
    configured: Option<&str>,
    terminal_env: Option<&str>,
    path_env: &str,
) -> Option<Terminal> {
    if let Some(template) = configured.map(str::trim).filter(|t| !t.is_empty()) {
        // The path of a program, typed without quotes although it has spaces.
        if template.contains(char::is_whitespace)
            && template.contains(['/', '\\'])
            && find_in_path(template, path_env).is_some()
        {
            return Some(Terminal {
                kind: TerminalKind::Configured,
                program: template.to_owned(),
                template: Some(quote_word(template)),
            });
        }
        let argv = split_command_line(template);
        if let Some(program) = argv.first()
            && find_in_path(program, path_env).is_some()
        {
            return Some(Terminal {
                kind: TerminalKind::Configured,
                program: program.clone(),
                template: Some(template.to_owned()),
            });
        }
    }

    if let Some(value) = terminal_env.map(str::trim).filter(|t| !t.is_empty()) {
        let argv = split_command_line(value);
        if let Some(program) = argv.first()
            && find_in_path(program, path_env).is_some()
        {
            return Some(Terminal::from_program(
                program.clone(),
                TerminalKind::Environment,
            ));
        }
    }

    CANDIDATES
        .iter()
        .find(|candidate| find_in_path(candidate, path_env).is_some())
        .map(|&candidate| Terminal {
            kind: known_kind(candidate).unwrap_or(TerminalKind::Environment),
            program: candidate.to_owned(),
            template: None,
        })
}

/// Spawn the terminal argv with `dir` as its working directory and return its pid.
///
/// The child is detached from the caller's process group on Unix so closing
/// Cajonera does not take the terminal down with it, and it is reaped in the
/// background so no zombie is left behind.
pub fn spawn(argv: &[String], dir: &Path) -> io::Result<u32> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty terminal command"))?;
    let mut command = Command::new(program);
    command.args(args).current_dir(dir);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A shell needs a console of its own; programs with a window ignore this.
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    let child = command.spawn()?;
    let pid = child.id();
    #[cfg(unix)]
    {
        let mut child = child;
        if let Err(error) = std::thread::Builder::new()
            .name(format!("reap-{pid}"))
            .spawn(move || {
                let _ = child.wait();
            })
        {
            tracing::warn!(pid, %error, "could not start the child reaper thread");
        }
    }
    #[cfg(not(unix))]
    {
        // Windows has no zombie state: dropping the Child closes its handle.
        drop(child);
    }
    Ok(pid)
}

/// Replace `%d` in a configured template argument with the pane directory.
pub fn expand_dir(template: &str, dir: &str) -> String {
    template.replace("%d", dir)
}

/// Quote one value for POSIX `sh`.
pub fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '@' | '+' | ',')
        })
    {
        return value.to_owned();
    }
    posix_quote(value)
}

/// `value` between single quotes, whatever it holds, for POSIX `sh`.
pub(crate) fn posix_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for c in value.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// Quote every argument and join them for a POSIX shell.
pub fn shell_join(args: &[String]) -> String {
    args.iter()
        .map(|arg| shell_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quote one word so that [`split_command_line`] gives it back unchanged.
fn quote_word(word: &str) -> String {
    if cfg!(windows) {
        // Paths cannot contain double quotes there, and backslashes are literal.
        format!("\"{word}\"")
    } else {
        shell_quote(word)
    }
}

/// Split a command line into words, honoring single/double quotes and, except on
/// Windows, where they separate folders, backslash escapes.
///
/// This is deliberately *not* a shell: no variables, no globbing, no command
/// substitution. It only exists to turn a configured terminal template into argv.
pub fn split_command_line(line: &str) -> Vec<String> {
    split_words(line, !cfg!(windows))
}

fn split_words(line: &str, backslash_escapes: bool) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    word.push(inner);
                }
            }
            '"' => {
                in_word = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' if backslash_escapes => {
                            if let Some(escaped) = chars.next() {
                                word.push(escaped);
                            }
                        }
                        other => word.push(other),
                    }
                }
            }
            '\\' if backslash_escapes => {
                in_word = true;
                if let Some(escaped) = chars.next() {
                    word.push(escaped);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

/// Whether `program` is an executable found in `path_env`.
pub fn find_in_path(program: &str, path_env: &str) -> Option<std::path::PathBuf> {
    if program.contains('/') || program.contains('\\') {
        let path = Path::new(program);
        if is_executable(path) {
            return Some(path.to_path_buf());
        }
        #[cfg(windows)]
        {
            let exe = std::path::PathBuf::from(format!("{program}.exe"));
            if is_executable(&exe) {
                return Some(exe);
            }
        }
        return None;
    }
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(program);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{program}.exe"));
            if is_executable(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_env(dirs: &[&Path]) -> String {
        std::env::join_paths(dirs.iter().map(|d| d.to_path_buf()))
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    fn make_executable(dir: &Path, name: &str) {
        let path = dir.join(name);
        std::fs::write(&path, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn spawn_reports_a_pid_and_rejects_an_empty_command() {
        let dir = tempfile::tempdir().unwrap();
        assert!(spawn(&[], dir.path()).is_err());
        #[cfg(unix)]
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()];
        #[cfg(windows)]
        let argv = vec!["cmd".to_owned(), "/C".to_owned(), "exit 0".to_owned()];
        let pid = spawn(&argv, dir.path()).unwrap();
        assert!(pid > 0);
    }

    #[test]
    fn splits_quoted_command_lines() {
        assert_eq!(
            split_command_line("konsole --workdir /tmp"),
            ["konsole", "--workdir", "/tmp"]
        );
        assert_eq!(
            split_command_line(r#"alacritty --config "/home/me/my config.toml" -e sh"#),
            [
                "alacritty",
                "--config",
                "/home/me/my config.toml",
                "-e",
                "sh"
            ]
        );
        assert_eq!(
            split_command_line("foo 'a b' \"c d\""),
            ["foo", "a b", "c d"]
        );
        assert_eq!(split_words("foo\\ bar", true), ["foo bar"]);
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn windows_paths_keep_their_backslashes() {
        assert_eq!(
            split_words(r"C:\Windows\System32\cmd.exe /k", false),
            [r"C:\Windows\System32\cmd.exe", "/k"]
        );
        assert_eq!(
            split_words(r#""C:\Program Files\Git\git-bash.exe" "--cd=%d""#, false),
            [r"C:\Program Files\Git\git-bash.exe", "--cd=%d"]
        );
    }

    #[test]
    fn windows_terminal_gets_the_directory_and_escapes_its_separator() {
        let mut terminal = Terminal {
            kind: TerminalKind::WindowsTerminal,
            program: "wt".into(),
            template: None,
        };
        let dir = Path::new(r"C:\My files\a;b");
        assert_eq!(terminal.argv(dir), ["wt", "-d", r"C:\My files\a\;b"]);

        terminal.kind = TerminalKind::Configured;
        for template in ["wt -d %d", "wt"] {
            terminal.template = Some(template.into());
            assert_eq!(terminal.argv(dir), ["wt", "-d", r"C:\My files\a\;b"]);
        }
    }

    #[test]
    fn windows_shells_rely_on_the_working_directory() {
        let shell = |program: &str, template: Option<&str>| Terminal {
            kind: if template.is_some() {
                TerminalKind::Configured
            } else {
                TerminalKind::WindowsShell
            },
            program: program.into(),
            template: template.map(str::to_owned),
        };
        let dir = Path::new(r"C:\My files");
        assert_eq!(shell("cmd", None).argv(dir), ["cmd"]);
        assert_eq!(
            shell("PowerShell.exe", Some("PowerShell.exe -NoLogo")).argv(dir),
            ["PowerShell.exe", "-NoLogo"]
        );
        assert_eq!(
            shell("cmd", None).argv_for_command(dir, &["tool".into(), "a b".into()]),
            ["tool", "a b"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_detection_prefers_windows_terminal_then_the_shells() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_env(&[dir.path()]);
        for (program, kind) in [
            ("cmd", TerminalKind::WindowsShell),
            ("powershell", TerminalKind::WindowsShell),
            ("pwsh", TerminalKind::WindowsShell),
            ("wt", TerminalKind::WindowsTerminal),
            ("alacritty", TerminalKind::Alacritty),
        ] {
            make_executable(dir.path(), &format!("{program}.exe"));
            let detected = detect(None, None, &path).unwrap();
            assert_eq!((detected.program.as_str(), detected.kind), (program, kind));
        }
    }

    #[test]
    fn a_configured_path_with_spaces_needs_no_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("my terminal");
        std::fs::create_dir(&folder).unwrap();
        make_executable(&folder, "kitty");
        let program = folder.join("kitty").to_string_lossy().into_owned();
        let terminal = detect(Some(&program), None, "").unwrap();
        assert_eq!(
            terminal.argv(Path::new("/srv")),
            [program.as_str(), "--directory", "/srv"]
        );
    }

    #[test]
    fn expands_the_directory_placeholder() {
        assert_eq!(expand_dir("--workdir=%d", "/home/me"), "--workdir=/home/me");
        assert_eq!(expand_dir("%d/%d", "/x"), "/x//x");
    }

    #[test]
    fn quotes_for_the_inner_shell() {
        assert_eq!(shell_quote("/home/me/files"), "/home/me/files");
        assert_eq!(shell_quote("/home/me/my files"), "'/home/me/my files'");
        assert_eq!(shell_quote("/tmp/it's"), "'/tmp/it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn konsole_uses_workdir() {
        let terminal = Terminal {
            kind: TerminalKind::Konsole,
            program: "konsole".into(),
            template: None,
        };
        assert_eq!(
            terminal.argv(Path::new("/home/me/project")),
            ["konsole", "--workdir", "/home/me/project"]
        );
    }

    #[test]
    fn gnome_terminal_uses_working_directory_option() {
        let terminal = Terminal {
            kind: TerminalKind::GnomeTerminal,
            program: "gnome-terminal".into(),
            template: None,
        };
        assert_eq!(
            terminal.argv(Path::new("/home/me")),
            ["gnome-terminal", "--working-directory=/home/me"]
        );
    }

    #[test]
    fn generic_terminal_runs_a_shell_with_the_directory() {
        let terminal = Terminal {
            kind: TerminalKind::Xterm,
            program: "xterm".into(),
            template: None,
        };
        assert_eq!(
            terminal.argv(Path::new("/home/my files")),
            [
                "xterm",
                "-e",
                "sh",
                "-c",
                "cd '/home/my files' && exec $SHELL"
            ]
        );
    }

    #[test]
    fn configured_template_is_expanded_verbatim() {
        let terminal = Terminal {
            kind: TerminalKind::Configured,
            program: "wezterm".into(),
            template: Some("wezterm start --cwd %d".into()),
        };
        assert_eq!(
            terminal.argv(Path::new("/srv/data")),
            ["wezterm", "start", "--cwd", "/srv/data"]
        );
    }

    #[test]
    fn configured_known_terminal_without_placeholder_gets_its_option() {
        let terminal = Terminal {
            kind: TerminalKind::Configured,
            program: "konsole".into(),
            template: Some("konsole --hold".into()),
        };
        assert_eq!(
            terminal.argv(Path::new("/srv")),
            ["konsole", "--hold", "--workdir", "/srv"]
        );
    }

    #[test]
    fn a_command_is_passed_word_by_word_to_the_terminals_that_allow_it() {
        let terminal = |template: &str| {
            let program = split_command_line(template).remove(0);
            Terminal {
                kind: TerminalKind::Configured,
                program,
                template: Some(template.to_owned()),
            }
        };
        let command = ["tar".to_owned(), "a; b".to_owned()];
        let argv = |template| terminal(template).direct_argv(Path::new("x;y"), &command);
        assert_eq!(
            argv("wt -p Arch").unwrap(),
            ["wt", "-p", "Arch", "-d", "x\\;y", "tar", "a\\; b"]
        );
        assert_eq!(
            argv("alacritty --working-directory %d").unwrap(),
            [
                "alacritty",
                "--working-directory",
                "x;y",
                "-e",
                "tar",
                "a; b"
            ]
        );
        assert_eq!(argv("alacritty -e nu"), None);
        assert_eq!(argv("pwsh -NoExit"), None);
    }

    #[test]
    fn detection_prefers_configured_then_environment_then_the_fixed_order() {
        let dir = tempfile::tempdir().unwrap();
        for program in ["konsole", "kitty", "xterm", "myterm"] {
            make_executable(dir.path(), program);
        }
        let path = path_env(&[dir.path()]);

        let detected = detect(Some("konsole --workdir %d"), Some("kitty"), &path).unwrap();
        assert_eq!(detected.kind, TerminalKind::Configured);
        assert_eq!(detected.program, "konsole");

        let detected = detect(None, Some("myterm"), &path).unwrap();
        assert_eq!(detected.kind, TerminalKind::Environment);
        assert_eq!(detected.program, "myterm");

        let first = if cfg!(windows) {
            make_executable(dir.path(), "wt");
            TerminalKind::WindowsTerminal
        } else {
            TerminalKind::Konsole
        };
        let detected = detect(None, None, &path).unwrap();
        assert_eq!(detected.kind, first);

        // A configured program that is not installed falls through.
        let detected = detect(Some("not-installed --x"), None, &path).unwrap();
        assert_eq!(detected.kind, first);
    }

    #[test]
    fn detection_returns_none_without_any_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_env(&[dir.path()]);
        assert!(detect(None, None, &path).is_none());
    }

    #[test]
    fn environment_terminal_that_is_known_gets_its_own_form() {
        let dir = tempfile::tempdir().unwrap();
        make_executable(dir.path(), "kitty");
        let path = path_env(&[dir.path()]);
        let terminal = detect(None, Some("kitty"), &path).unwrap();
        assert_eq!(terminal.kind, TerminalKind::Kitty);
        assert_eq!(
            terminal.argv(Path::new("/srv")),
            ["kitty", "--directory", "/srv"]
        );
    }
    #[test]
    fn empty_command_opens_a_shell() {
        let terminal = Terminal {
            kind: TerminalKind::Xterm,
            program: "xterm".into(),
            template: None,
        };
        let argv = terminal.argv_for_command(Path::new("/srv"), &[]);
        assert_eq!(argv[..4], ["xterm", "-e", "sh", "-c"]);
        assert_eq!(argv[4], "cd /srv && exec $SHELL");
    }

    #[test]
    fn configured_command_keeps_template_options() {
        let terminal = Terminal {
            kind: TerminalKind::Configured,
            program: "wezterm".into(),
            template: Some("wezterm start --always-new-process".into()),
        };
        let argv = terminal.argv_for_command(Path::new("/srv"), &["htop".into()]);
        assert_eq!(
            argv[..5],
            ["wezterm", "start", "--always-new-process", "-e", "sh"]
        );
        assert_eq!(argv[6], "cd /srv && exec htop");
    }

    #[test]
    fn command_forms_run_the_command_inside_the_terminal() {
        let konsole = Terminal {
            kind: TerminalKind::Konsole,
            program: "konsole".into(),
            template: None,
        };
        let argv = konsole.argv_for_command(Path::new("/srv/data"), &["htop".into(), "--x".into()]);
        assert_eq!(argv[..5], ["konsole", "--workdir", "/srv/data", "-e", "sh"]);
        assert_eq!(argv[5], "-c");
        assert_eq!(argv[6], "cd /srv/data && exec htop --x");

        let kitty = Terminal {
            kind: TerminalKind::Kitty,
            program: "kitty".into(),
            template: None,
        };
        let argv = kitty.argv_for_command(Path::new("/srv/my data"), &["app".into()]);
        assert_eq!(argv[..4], ["kitty", "--directory", "/srv/my data", "sh"]);
        assert_eq!(argv[5], "cd '/srv/my data' && exec app");

        let generic = Terminal {
            kind: TerminalKind::Environment,
            program: "some-term".into(),
            template: None,
        };
        let argv = generic.argv_for_command(Path::new("/srv"), &["less".into(), "a b".into()]);
        assert_eq!(argv[..4], ["some-term", "-e", "sh", "-c"]);
        assert_eq!(argv[4], "cd /srv && exec less 'a b'");
    }
}
