//! Safe command tokenization, placeholder expansion, live preview and execution.
//!
//! By default, `Exec=` is tokenized into an `argv` vector and executed directly via
//! [`std::process::Command`] without invoking a shell. `%F` and `%U` expand into one
//! argument per selected item, so filenames containing spaces, quotes or shell
//! metacharacters can never cause injection.
//!
//! When an action explicitly invokes a shell, file names never become part of the code:
//!
//! - `sh -c` and PowerShell `-Command`: every value is assigned to a variable before the
//!   script, where its quoting context is known, and the placeholder becomes a reference
//!   to it. A shell does not parse the contents of a variable again, so nested quotes,
//!   command substitutions or comments in the script cannot turn a name into a command.
//! - `cmd /C`: it reads variables as code, but its quoting is a plain toggle that can be
//!   followed exactly. Values go inside double quotes, and a `%` in them comes from a
//!   variable of its own, because `cmd` expands the line only once.
//! - The code of another interpreter (`python -c`) is refused with a placeholder in it.
//! - Shells used in a way where neither holds are refused with [`ExecError::UnsafeShell`].

use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::terminal::shell_quote;

use super::{ActionContext, ActionItem, ActionSource, CustomAction, SelectionRule};

/// Longest error line kept from a failed command.
const STDERR_LINE_MAX: usize = 300;
/// Selected items spelled out when `%F` or `%U` is used in a label.
const LABEL_ITEMS_MAX: usize = 3;

/// Variable that holds a `%` for `cmd`.
const CMD_PERCENT: &str = "cajonera_percent";

/// Why an `Exec=` line cannot be turned into a command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExecError {
    Empty,
    UnclosedQuote,
    TrailingBackslash,
    /// A selected path or the folder is not valid Unicode.
    NotUnicode,
    /// `cmd` would interpret part of this value even inside quotes.
    UnsafeForCmd(String),
    /// This shell cannot receive file names safely the way it is used.
    UnsafeShell(String),
    /// A placeholder inside the code given to this interpreter (`python -c`).
    InterpreterCode(String),
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the command is empty"),
            Self::UnclosedQuote => f.write_str("unclosed quote"),
            Self::TrailingBackslash => f.write_str("trailing backslash"),
            Self::NotUnicode => f.write_str("a file name is not valid Unicode"),
            Self::UnsafeForCmd(value) => write!(f, "cmd cannot receive this name safely: {value}"),
            Self::UnsafeShell(shell) => {
                write!(f, "{shell} cannot receive file names safely in this form")
            }
            Self::InterpreterCode(program) => {
                write!(f, "a file name cannot be part of the code of {program}")
            }
        }
    }
}

impl std::error::Error for ExecError {}

/// Expanded command ready to be executed directly via [`Command`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExpandedCommand {
    pub program: String,
    pub args: Vec<String>,
    /// Index in `args` of the script given to an explicit shell.
    script: Option<usize>,
    /// The script is the last argument of `cmd /C`, which reads its command line raw.
    cmd_script: bool,
}

impl ExpandedCommand {
    /// Complete argv (`[program, args...]`).
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(self.program.clone())
            .chain(self.args.iter().cloned())
            .collect()
    }

    /// Whether the action runs a shell script (`sh -c ...`).
    pub fn uses_explicit_shell(&self) -> bool {
        self.script.is_some()
    }

    /// Human-readable command line. Scripts start on their own line, unquoted.
    pub fn display_line(&self) -> String {
        let mut out = shell_quote(&self.program);
        for (idx, arg) in self.args.iter().enumerate() {
            if self.script == Some(idx) {
                out.push('\n');
                out.push_str(arg);
            } else {
                out.push(' ');
                out.push_str(&shell_quote(arg));
            }
        }
        out
    }

    fn command(&self, cwd: &Path) -> Command {
        #[cfg(windows)]
        let program = resolve_program(&self.program, &std::env::var("PATH").unwrap_or_default())
            .unwrap_or_else(|| PathBuf::from(&self.program));
        #[cfg(not(windows))]
        let program = &self.program;
        let mut command = Command::new(program);
        command.current_dir(cwd);
        #[cfg(windows)]
        if self.cmd_script
            && let Some((script, args)) = self.args.split_last()
        {
            use std::os::windows::process::CommandExt;
            command.env(CMD_PERCENT, "%");
            // `cmd` removes the outer quotes and reads the rest as it was typed.
            command.args(args).raw_arg(format!("\"{script}\""));
            return command;
        }
        command.args(&self.args);
        command
    }
}

/// Live command preview generated for Settings → Actions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandPreview {
    /// Expanded display label (`Name=`).
    pub display_name: String,
    /// Tokenized command, or why it cannot be built.
    pub command: Result<ExpandedCommand, ExecError>,
}

/// Why an action did not start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartError {
    Exec(ExecError),
    /// `Terminal=true` and no terminal emulator is installed.
    NoTerminal,
    Io(String),
}

/// Outcome of executing a custom action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExecutionOutcome {
    /// Non-terminal command exited with status 0.
    Succeeded,
    /// Terminal action was spawned and handed off to the terminal emulator.
    LaunchedInTerminal,
    /// Process exited with a non-zero status code.
    Failed {
        exit_code: Option<i32>,
        stderr_line: Option<String>,
    },
    /// Process could not be started (e.g. executable not found, no terminal found).
    NotStarted(StartError),
}

/// Placeholder expansion flavor: Nemo `.action` vs Freedesktop/KDE `.desktop`.
#[derive(Clone, Copy)]
enum ExpandFlavor<'a> {
    UserAction,
    KdeServiceMenu {
        name: &'a str,
        path: &'a Path,
        icon: Option<&'a str>,
    },
}

/// Display label for `action` in `ctx`.
///
/// User `.action` labels support placeholders (`%f`, `%p`, etc.); KDE Service Menu
/// labels are already translated desktop entry names and are shown verbatim.
pub fn display_name(action: &CustomAction, ctx: &ActionContext) -> String {
    match action.source {
        ActionSource::UserAction => expand_name(&action.name, ctx),
        ActionSource::KdeServiceMenu => action.name.clone(),
    }
}

/// Expand placeholders in an action's display `Name=`.
pub fn expand_name(template: &str, ctx: &ActionContext) -> String {
    substitute(template, |code| {
        let mut values = placeholder_values(code, ctx, ExpandFlavor::UserAction)?;
        let shortened = values.len() > LABEL_ITEMS_MAX;
        values.truncate(LABEL_ITEMS_MAX);
        let mut label = values.join(", ");
        if shortened {
            label.push_str(", …");
        }
        Some(label)
    })
}

/// Tokenize `exec` and safely expand placeholders into an argv list (Nemo `.action` rules).
pub fn expand_exec(exec: &str, ctx: &ActionContext) -> Result<ExpandedCommand, ExecError> {
    expand_tokens(&tokenize_exec(exec, !cfg!(windows))?, ctx)
}

/// Expand the command of `action`.
///
/// For user `.action` files, `<script.sh %F>` runs a program from the folder of the
/// action file, as in Nemo. For KDE Service Menus, freedesktop/KDE placeholders
/// (`%f`, `%F`, `%u`, `%U`, `%d`, `%D`, `%n`, `%N`, `%i`, `%c`, `%k`) are expanded
/// with POSIX-style escaping.
pub fn expand_action(
    action: &CustomAction,
    ctx: &ActionContext,
) -> Result<ExpandedCommand, ExecError> {
    if action.source == ActionSource::KdeServiceMenu {
        let flavor = ExpandFlavor::KdeServiceMenu {
            name: &action.name,
            path: &action.path,
            icon: action.icon.as_deref(),
        };
        let effective = if ctx.selection.is_empty() && action.selection != SelectionRule::None {
            Some(ActionContext {
                current_dir: ctx.current_dir.clone(),
                selection: super::matching::effective_selection(action, ctx),
            })
        } else {
            None
        };
        let target_ctx = effective.as_ref().unwrap_or(ctx);
        return expand_tokens_with_flavor(&tokenize_exec(&action.exec, true)?, target_ctx, flavor);
    }

    let Some(line) = action
        .exec
        .trim()
        .strip_prefix('<')
        .and_then(|line| line.strip_suffix('>'))
    else {
        return expand_exec(&action.exec, ctx);
    };
    let mut tokens = tokenize_exec(line, !cfg!(windows))?;
    if let (Some(dir), Some(program)) = (action.path.parent(), tokens.first_mut()) {
        // The folder is not a template: its `%` are literal.
        let dir = dir
            .to_str()
            .ok_or(ExecError::NotUnicode)?
            .replace('%', "%%");
        *program = Path::new(&dir)
            .join(&*program)
            .to_string_lossy()
            .into_owned();
    }
    expand_tokens(&tokens, ctx)
}

pub(super) fn expand_tokens(
    tokens: &[String],
    ctx: &ActionContext,
) -> Result<ExpandedCommand, ExecError> {
    expand_tokens_with_flavor(tokens, ctx, ExpandFlavor::UserAction)
}

fn expand_tokens_with_flavor(
    tokens: &[String],
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
) -> Result<ExpandedCommand, ExecError> {
    let has_placeholders = tokens
        .iter()
        .any(|token| contains_placeholder(token, flavor));
    let paths = std::iter::once(&ctx.current_dir).chain(ctx.selection.iter().map(|i| &i.path));
    if has_placeholders && paths.into_iter().any(|path| path.to_str().is_none()) {
        return Err(ExecError::NotUnicode);
    }

    refuse_interpreter_code(tokens, flavor)?;
    let shell = tokens
        .iter()
        .enumerate()
        .filter_map(|(idx, token)| Some((idx, shell_kind(token)?)))
        // `wsl --exec` runs a program directly.
        .find(|(_, kind)| {
            *kind != ShellKind::Wsl || !tokens.iter().any(|t| matches!(t.as_str(), "-e" | "--exec"))
        });
    let mut argv = Vec::with_capacity(tokens.len() + ctx.selection.len());
    let mut script = None;
    let mut cmd_script = false;

    match shell {
        Some((idx, ShellKind::Posix { fish })) => {
            let script_idx = posix_script_index(tokens, idx, fish, flavor)?;
            for (i, token) in tokens.iter().enumerate() {
                if Some(i) == script_idx {
                    script = argv.len().checked_sub(1);
                    argv.push(expand_posix_script(token, ctx, fish, flavor)?);
                } else {
                    expand_argv_token(token, ctx, flavor, &mut argv);
                }
            }
        }
        Some((idx, kind)) if has_placeholders || kind == ShellKind::Cmd => {
            // `cmd` and PowerShell join everything after their command option again, so
            // the script is the rest of the line and not one argument.
            let parts = match kind {
                ShellKind::Cmd => split_cmd(tokens, flavor),
                ShellKind::PowerShell => split_powershell(tokens),
                _ => None,
            };
            match parts {
                Some(ShellParts::Script { mut args, code }) if idx == 0 => {
                    let code = if kind == ShellKind::Cmd {
                        cmd_script = true;
                        expand_cmd_script(&code, ctx, flavor)?
                    } else {
                        expand_powershell_script(&code, ctx, flavor)?
                    };
                    argv.append(&mut args);
                    script = argv.len().checked_sub(1);
                    argv.push(code);
                }
                Some(ShellParts::File) if idx == 0 => {
                    for token in tokens {
                        expand_argv_token(token, ctx, flavor, &mut argv);
                    }
                }
                _ if has_placeholders => return Err(ExecError::UnsafeShell(tokens[idx].clone())),
                _ => argv.extend(tokens.iter().map(|token| substitute(token, |_| None))),
            }
        }
        _ => {
            for token in tokens {
                expand_argv_token(token, ctx, flavor, &mut argv);
            }
        }
    }

    let (program, args) = argv.split_first().ok_or(ExecError::Empty)?;
    if program.is_empty() {
        return Err(ExecError::Empty);
    }
    Ok(ExpandedCommand {
        program: program.clone(),
        args: args.to_vec(),
        script,
        cmd_script,
    })
}

/// Generate a live preview of `action` using a representative sample context.
pub fn preview_command(action: &CustomAction) -> CommandPreview {
    let ctx = sample_context(action);
    CommandPreview {
        display_name: display_name(action, &ctx),
        command: expand_action(action, &ctx),
    }
}

/// Execute `action` against `ctx`.
///
/// Blocking: always invoke from a background worker thread, never on the UI thread.
pub fn run_action(
    action: &CustomAction,
    ctx: &ActionContext,
    configured_terminal: Option<&str>,
) -> ExecutionOutcome {
    let expanded = match expand_action(action, ctx) {
        Ok(command) => command,
        Err(error) => return ExecutionOutcome::NotStarted(StartError::Exec(error)),
    };
    if action.terminal {
        return match run_in_terminal(&expanded, &ctx.current_dir, configured_terminal) {
            Ok(()) => ExecutionOutcome::LaunchedInTerminal,
            Err(error) => ExecutionOutcome::NotStarted(error),
        };
    }

    let mut command = expanded.command(&ctx.current_dir);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return ExecutionOutcome::NotStarted(StartError::Io(error.to_string())),
    };
    let first_line = drain_stderr(&mut child);
    match child.wait() {
        Ok(status) if status.success() => ExecutionOutcome::Succeeded,
        Ok(status) => ExecutionOutcome::Failed {
            exit_code: status.code(),
            // A program left in the background may keep the pipe open: do not wait for it.
            stderr_line: first_line.recv_timeout(Duration::from_secs(1)).ok(),
        },
        Err(error) => ExecutionOutcome::NotStarted(StartError::Io(error.to_string())),
    }
}

/// Read the whole error output, so the program never blocks on it, and send only its
/// first line with text.
fn drain_stderr(child: &mut Child) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        let drain = move || {
            let mut reader = BufReader::new(stderr);
            loop {
                let mut line = Vec::new();
                match reader.by_ref().take(8192).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if !text.is_empty() {
                    let _ = tx.send(text.chars().take(STDERR_LINE_MAX).collect());
                    break;
                }
            }
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        };
        if let Err(error) = std::thread::Builder::new()
            .name("custom-action-stderr".to_owned())
            .spawn(drain)
        {
            tracing::warn!(%error, "could not read the error output of an action");
        }
    }
    rx
}

/// Convert a local filesystem path into a percent-encoded `file://` URI.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    // A backslash is an ordinary character of a name outside Windows.
    let normalized = if cfg!(windows) {
        raw.replace('\\', "/")
    } else {
        raw.into_owned()
    };
    let scheme = match normalized.as_str() {
        // `\\server\share` names its own host.
        path if cfg!(windows) && path.starts_with("//") => "file:",
        path if path.starts_with('/') => "file://",
        _ => "file:///",
    };
    let path = crate::path_format::percent_encode(normalized.as_bytes());
    format!("{scheme}{path}")
}

#[cfg(windows)]
fn run_in_terminal(
    expanded: &ExpandedCommand,
    cwd: &Path,
    configured_terminal: Option<&str>,
) -> Result<(), StartError> {
    use std::os::windows::process::CommandExt;

    if let Some(argv) = windows_terminal_argv(expanded, cwd, configured_terminal)
        && crate::terminal::spawn(&argv, cwd).is_ok()
    {
        return Ok(());
    }
    // A console of its own, which Windows shows in the default terminal.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    expanded
        .command(cwd)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(drop)
        .map_err(|error| StartError::Io(error.to_string()))
}

/// The command inside the terminal of the user, or `None` when it could read the command
/// in another way than Windows would: scripts, which carry their own quotes, batch files,
/// whose arguments only the standard library escapes, and what a terminal expands.
#[cfg(windows)]
pub(super) fn windows_terminal_argv(
    expanded: &ExpandedCommand,
    cwd: &Path,
    configured_terminal: Option<&str>,
) -> Option<Vec<String>> {
    let path_env = std::env::var("PATH").unwrap_or_default();
    let program = resolve_program(&expanded.program, &path_env)?;
    let native = program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"));
    let mut argv = expanded.argv();
    argv[0] = program.to_str()?.to_owned();
    let plain = |arg: &str| !arg.is_empty() && !arg.contains(['%', '"']) && !arg.ends_with('\\');
    if expanded.uses_explicit_shell()
        || !native
        || !cwd.to_str().is_some_and(plain)
        || !argv.iter().all(|arg| plain(arg))
    {
        return None;
    }
    let term_env = std::env::var("TERMINAL").ok();
    crate::terminal::detect(configured_terminal, term_env.as_deref(), &path_env)?
        .direct_argv(cwd, &argv)
}

#[cfg(not(windows))]
fn run_in_terminal(
    expanded: &ExpandedCommand,
    cwd: &Path,
    configured_terminal: Option<&str>,
) -> Result<(), StartError> {
    use crate::terminal;

    let path_env = std::env::var("PATH").unwrap_or_default();
    let term_env = std::env::var("TERMINAL").ok();
    let argv = match terminal::detect(configured_terminal, term_env.as_deref(), &path_env) {
        Some(term) => term.argv_for_command(cwd, &expanded.argv()),
        #[cfg(target_os = "macos")]
        None => {
            let line = format!(
                "cd {} && {}",
                shell_quote(&cwd.to_string_lossy()),
                terminal::shell_join(&expanded.argv())
            );
            let line = line.replace('\\', "\\\\").replace('"', "\\\"");
            vec![
                "osascript".to_owned(),
                "-e".to_owned(),
                format!("tell application \"Terminal\" to do script \"{line}\""),
                "-e".to_owned(),
                "tell application \"Terminal\" to activate".to_owned(),
            ]
        }
        #[cfg(not(target_os = "macos"))]
        None => return Err(StartError::NoTerminal),
    };
    terminal::spawn(&argv, cwd)
        .map(drop)
        .map_err(|error| StartError::Io(error.to_string()))
}

/// Find the file Windows runs for `program`, with the extensions a shell would try.
/// [`Command`] alone only looks for `.exe`, and tools such as `code` are `.cmd` files.
#[cfg(any(windows, test))]
pub(super) fn resolve_program(program: &str, path_env: &str) -> Option<PathBuf> {
    const EXTENSIONS: [&str; 4] = ["com", "exe", "bat", "cmd"];
    let find = |base: PathBuf| {
        let known = base
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)));
        if known && base.is_file() {
            return Some(base);
        }
        EXTENSIONS.iter().find_map(|ext| {
            let mut name = base.clone().into_os_string();
            name.push(".");
            name.push(ext);
            let candidate = PathBuf::from(name);
            candidate.is_file().then_some(candidate)
        })
    };
    if program.contains(['/', '\\']) {
        return find(PathBuf::from(program));
    }
    std::env::split_paths(path_env)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| find(dir.join(program)))
}

/// Tokenize an `Exec=` string into argv words, rejecting unclosed quotes.
///
/// On Windows backslashes separate folders and are literal, as in the terminal setting.
pub(super) fn tokenize_exec(line: &str, backslash_escapes: bool) -> Result<Vec<String>, ExecError> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => word.push(inner),
                        None => return Err(ExecError::UnclosedQuote),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if backslash_escapes => {
                            let escaped = chars.next().ok_or(ExecError::UnclosedQuote)?;
                            if !matches!(escaped, '"' | '\\' | '$' | '`') {
                                word.push('\\');
                            }
                            word.push(escaped);
                        }
                        Some(inner) => word.push(inner),
                        None => return Err(ExecError::UnclosedQuote),
                    }
                }
            }
            '\\' if backslash_escapes => {
                in_word = true;
                word.push(chars.next().ok_or(ExecError::TrailingBackslash)?);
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
    if words.is_empty() {
        return Err(ExecError::Empty);
    }
    Ok(words)
}

/// Replace `%x` with what `value` returns, `%%` with `%`, and leave the rest alone.
fn substitute(template: &str, mut value: impl FnMut(char) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let expanded = match chars.peek() {
            Some('%') => Some("%".to_owned()),
            Some(&code) => value(code),
            None => None,
        };
        match expanded {
            Some(text) => {
                chars.next();
                out.push_str(&text);
            }
            None => out.push('%'),
        }
    }
    out
}

/// The values of a placeholder, or `None` when `code` is not one.
fn placeholder_values(
    code: char,
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
) -> Option<Vec<String>> {
    let items = |value: fn(&ActionItem) -> String| ctx.selection.iter().map(value).collect();
    match flavor {
        ExpandFlavor::UserAction => Some(match code {
            'F' => items(|item| item.path.to_string_lossy().into_owned()),
            'U' => items(|item| path_to_file_uri(&item.path)),
            'f' => vec![first_file_name(ctx)],
            'e' => vec![first_file_stem(ctx)],
            'P' => vec![ctx.current_dir.to_string_lossy().into_owned()],
            'p' => vec![current_dir_name(ctx)],
            _ => return None,
        }),
        ExpandFlavor::KdeServiceMenu { name, path, icon } => Some(match code {
            'F' => items(|item| item.path.to_string_lossy().into_owned()),
            'U' => items(|item| path_to_file_uri(&item.path)),
            'D' => ctx
                .selection
                .iter()
                .map(|item| item_parent_dir(item, &ctx.current_dir))
                .collect(),
            'N' => items(|item| {
                item.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }),
            'f' => vec![first_full_path(ctx)],
            'u' => vec![first_file_uri(ctx)],
            'd' => vec![first_parent_dir(ctx)],
            'n' => vec![first_file_name(ctx)],
            'c' => vec![name.to_owned()],
            'k' => vec![path.to_string_lossy().into_owned()],
            'i' => match icon.filter(|s| !s.is_empty()) {
                Some(icon_name) => vec!["--icon".to_owned(), icon_name.to_owned()],
                None => Vec::new(),
            },
            _ => return None,
        }),
    }
}

fn contains_code(token: &str, wanted: &[char]) -> bool {
    let mut found = false;
    substitute(token, |code| {
        found |= wanted.contains(&code);
        // Consume it, so that `%F` is not read again as a literal.
        Some(String::new())
    });
    found
}

fn contains_placeholder(token: &str, flavor: ExpandFlavor<'_>) -> bool {
    match flavor {
        ExpandFlavor::UserAction => contains_code(token, &['F', 'U', 'f', 'e', 'P', 'p']),
        ExpandFlavor::KdeServiceMenu { .. } => contains_code(
            token,
            &['F', 'U', 'D', 'N', 'f', 'u', 'd', 'n', 'c', 'k', 'i'],
        ),
    }
}

fn multi_codes(flavor: ExpandFlavor<'_>) -> &'static [char] {
    match flavor {
        ExpandFlavor::UserAction => &['F', 'U'],
        ExpandFlavor::KdeServiceMenu { .. } => &['F', 'U', 'D', 'N'],
    }
}

/// Expand one direct-argv token. Multi-item placeholders (`%F`, `%U`, and `%D`/`%N` for
/// KDE Service Menus) expand into one argument per selected item; `%i` expands to
/// `["--icon", name]` or nothing.
fn expand_argv_token(
    token: &str,
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
    out: &mut Vec<String>,
) {
    if matches!(flavor, ExpandFlavor::KdeServiceMenu { .. }) && token == "%i" {
        if let Some(values) = placeholder_values('i', ctx, flavor) {
            out.extend(values);
        }
        return;
    }
    let multi = multi_codes(flavor);
    if !contains_code(token, multi) {
        out.push(substitute(token, |code| {
            placeholder_values(code, ctx, flavor).map(|values| values.join(" "))
        }));
        return;
    }
    if ctx.selection.is_empty() && !matches!(token, "%F" | "%U" | "%D" | "%N") {
        out.push(substitute(token, |code| {
            placeholder_values(code, ctx, flavor).map(|values| values.join(" "))
        }));
    }
    for item in &ctx.selection {
        out.push(substitute(token, |code| match code {
            'F' => Some(item.path.to_string_lossy().into_owned()),
            'U' => Some(path_to_file_uri(&item.path)),
            'D' if matches!(flavor, ExpandFlavor::KdeServiceMenu { .. }) => {
                Some(item_parent_dir(item, &ctx.current_dir))
            }
            'N' if matches!(flavor, ExpandFlavor::KdeServiceMenu { .. }) => Some(
                item.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            _ => placeholder_values(code, ctx, flavor).map(|values| values.join(" ")),
        }));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShellKind {
    Posix {
        fish: bool,
    },
    Cmd,
    PowerShell,
    /// `wsl` hands its arguments to the shell of the distribution.
    Wsl,
}

/// The shell a token names. Any token counts, so that `env sh -c` or `xterm -e sh -c`
/// are covered too.
fn shell_kind(token: &str) -> Option<ShellKind> {
    let name = token.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "mksh" | "ash" => {
            Some(ShellKind::Posix { fish: false })
        }
        "fish" => Some(ShellKind::Posix { fish: true }),
        "cmd" => Some(ShellKind::Cmd),
        "powershell" | "pwsh" => Some(ShellKind::PowerShell),
        "wsl" => Some(ShellKind::Wsl),
        _ => None,
    }
}

/// Index of the script of `sh -c`: the first operand, when an option before it has a `c`.
fn posix_script_index(
    tokens: &[String],
    shell: usize,
    fish: bool,
    flavor: ExpandFlavor<'_>,
) -> Result<Option<usize>, ExecError> {
    let mut command = false;
    let mut takes_value = false;
    for (idx, arg) in tokens.iter().enumerate().skip(shell + 1) {
        if std::mem::take(&mut takes_value) {
            continue;
        }
        if arg == "--" {
            return Ok(Some(idx + 1).filter(|&i| command && i < tokens.len()));
        }
        if arg.len() < 2 || !arg.starts_with(['-', '+']) {
            return Ok(command.then_some(idx));
        }
        // `fish --command=...` and the like hold code in the option itself.
        if contains_placeholder(arg, flavor) {
            return Err(ExecError::UnsafeShell(tokens[shell].clone()));
        }
        if arg.starts_with("--") {
            command |= arg == "--command" || arg == "--init-command";
            takes_value = matches!(arg.as_str(), "--rcfile" | "--init-file");
        } else {
            command |= arg.starts_with('-') && (arg.contains('c') || fish && arg.contains('C'));
            takes_value = arg.ends_with(['o', 'O']);
        }
    }
    Ok(None)
}

/// How an interpreter takes code in its command line.
struct Interpreter {
    /// Letters of the options followed by code.
    code: &'static str,
    /// Letters of the options followed by another value.
    value: &'static str,
}

fn interpreter(token: &str) -> Option<Interpreter> {
    let name = token.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // `python3.13`
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let (code, value) = match name {
        "python" | "pythonw" | "pypy" | "py" => ("c", "WX"),
        "perl" => ("eE", "I"),
        "ruby" => ("e", "rIC"),
        "node" | "nodejs" | "bun" => ("ep", "rC"),
        "php" => ("rBRE", "dc"),
        "lua" | "luajit" => ("e", "l"),
        "osascript" => ("e", "l"),
        _ => return None,
    };
    Some(Interpreter { code, value })
}

/// Refuse a placeholder inside the code of an interpreter: a name would become part of
/// it. Arguments after the code are fine.
fn refuse_interpreter_code(tokens: &[String], flavor: ExpandFlavor<'_>) -> Result<(), ExecError> {
    for (idx, token) in tokens.iter().enumerate() {
        let Some(interpreter) = interpreter(token) else {
            continue;
        };
        let refused = || Err(ExecError::InterpreterCode(token.clone()));
        let mut code = false;
        let mut value = false;
        for arg in &tokens[idx + 1..] {
            let is_code = std::mem::take(&mut code);
            let is_value = std::mem::take(&mut value);
            if is_code && contains_placeholder(arg, flavor) {
                return refused();
            }
            if arg.len() < 2 || !arg.starts_with('-') {
                if is_code || is_value {
                    continue;
                }
                // The first operand is a script or data, and so is the rest.
                break;
            }
            if let Some(long) = arg.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or_default();
                let is_code = matches!(name, "eval" | "print");
                if is_code && contains_placeholder(arg, flavor) {
                    return refused();
                }
                code = is_code && !long.contains('=');
                value = !is_code && !long.contains('=');
                continue;
            }
            if let Some(at) = arg.find(|c| interpreter.code.contains(c)) {
                if contains_placeholder(&arg[at + 1..], flavor) {
                    return refused();
                }
                code = at + 1 == arg.len();
            }
            value = arg.ends_with(|c| interpreter.value.contains(c));
        }
    }
    Ok(())
}

enum ShellParts {
    /// Arguments up to the command option, and the code after it.
    Script { args: Vec<String>, code: String },
    /// Runs a script file: its arguments are not parsed as code.
    File,
}

fn split_cmd(tokens: &[String], flavor: ExpandFlavor<'_>) -> Option<ShellParts> {
    for (idx, arg) in tokens.iter().enumerate().skip(1) {
        if !arg.starts_with('/') {
            return None;
        }
        // Options can be glued together and to the command: `/d/cecho`.
        let lower = arg.to_ascii_lowercase();
        let Some(at) = ["/c", "/k", "/r"]
            .iter()
            .filter_map(|o| lower.find(o))
            .min()
        else {
            continue;
        };
        let mut args = tokens[..idx].to_vec();
        args.push(arg[..at + 2].to_owned());
        let mut code = arg[at + 2..].to_owned();
        let mut first = code.is_empty();
        for token in &tokens[idx + 1..] {
            if !code.is_empty() {
                code.push(' ');
            }
            // The first word is the script as written. The next ones lost their quotes.
            let quote = !first
                && !contains_code(token, multi_codes(flavor))
                && (token.is_empty()
                    || token.contains(char::is_whitespace)
                    || contains_placeholder(token, flavor));
            if quote {
                code.push_str(&format!("\"{token}\""));
            } else {
                code.push_str(token);
            }
            first = false;
        }
        return Some(ShellParts::Script { args, code });
    }
    None
}

fn split_powershell(tokens: &[String]) -> Option<ShellParts> {
    for (idx, arg) in tokens.iter().enumerate().skip(1) {
        // Any prefix of an option selects it: `-c`, `-comm`, `/Command`.
        let Some(option) = arg.strip_prefix(['-', '/']) else {
            continue;
        };
        let option = option.to_ascii_lowercase();
        if option.is_empty() {
            continue;
        }
        if "command".starts_with(&option) {
            return Some(ShellParts::Script {
                args: tokens[..=idx].to_vec(),
                code: tokens[idx + 1..].join(" "),
            });
        }
        if "file".starts_with(&option) {
            return Some(ShellParts::File);
        }
    }
    None
}

/// Values moved out of a script into variables set before it.
#[derive(Default)]
struct ScriptVars(Vec<String>);

impl ScriptVars {
    fn name(&mut self, value: String) -> String {
        let idx = self.0.iter().position(|v| *v == value).unwrap_or_else(|| {
            self.0.push(value);
            self.0.len() - 1
        });
        format!("cajonera_{}", idx + 1)
    }

    /// The assignments, one per line, followed by the script.
    fn into_script(self, script: &str, assign: impl Fn(&str, &str) -> String) -> String {
        let mut out = String::new();
        for (idx, value) in self.0.iter().enumerate() {
            out.push_str(&assign(&format!("cajonera_{}", idx + 1), value));
            out.push('\n');
        }
        out.push_str(script);
        out
    }
}

/// Where in a script a placeholder is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Quoting {
    Plain,
    Single,
    Double,
}

/// Follows the quotes of a script to write each reference in the right form. A mistake
/// here can only give a wrong word, never run part of a name: see the module docs.
struct ScriptScanner {
    /// Open double quotes and substitutions, by the character that closes them.
    open: Vec<char>,
    single: bool,
    comment: bool,
    escaped: bool,
    previous: char,
    escape: char,
    /// PowerShell also accepts typographic quotes.
    smart_quotes: bool,
}

impl ScriptScanner {
    fn new(escape: char, smart_quotes: bool) -> Self {
        Self {
            open: Vec::new(),
            single: false,
            comment: false,
            escaped: false,
            previous: '\n',
            escape,
            smart_quotes,
        }
    }

    fn quoting(&self) -> Quoting {
        if self.single {
            Quoting::Single
        } else if self.open.last() == Some(&'"') {
            Quoting::Double
        } else {
            Quoting::Plain
        }
    }

    fn feed(&mut self, c: char) {
        let c = match c {
            '\u{2018}'..='\u{201B}' if self.smart_quotes => '\'',
            '\u{201C}'..='\u{201E}' if self.smart_quotes => '"',
            other => other,
        };
        let previous = std::mem::replace(&mut self.previous, c);
        if std::mem::take(&mut self.escaped) {
            self.previous = '\0';
            return;
        }
        if self.comment {
            self.comment = c != '\n';
            return;
        }
        if self.single {
            self.single = c != '\'';
            return;
        }
        if c == self.escape {
            self.escaped = true;
            return;
        }
        let double = self.open.last() == Some(&'"');
        match c {
            '"' if double => {
                self.open.pop();
            }
            '"' => self.open.push('"'),
            '(' if !double || previous == '$' => self.open.push(')'),
            '`' if self.open.last() == Some(&'`') => {
                self.open.pop();
            }
            '`' => self.open.push('`'),
            _ if double => {}
            ')' if self.open.last() == Some(&')') => {
                self.open.pop();
            }
            '\'' => self.single = true,
            '#' if previous.is_whitespace() || previous == ';' => self.comment = true,
            _ => {}
        }
    }
}

/// Write `script` with each placeholder replaced by what `reference` gives for its values.
fn rewrite_script(
    script: &str,
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
    mut scanner: ScriptScanner,
    mut reference: impl FnMut(Vec<String>, Quoting) -> Result<String, ExecError>,
) -> Result<String, ExecError> {
    let mut out = String::with_capacity(script.len() + 32);
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%'
            && let Some(&code) = chars.peek()
        {
            if code == '%' {
                chars.next();
                scanner.feed('%');
                out.push('%');
                continue;
            }
            if let Some(values) = placeholder_values(code, ctx, flavor) {
                chars.next();
                scanner.feed('_');
                out.push_str(&reference(values, scanner.quoting())?);
                continue;
            }
        }
        scanner.feed(c);
        out.push(c);
    }
    Ok(out)
}

fn expand_posix_script(
    script: &str,
    ctx: &ActionContext,
    fish: bool,
    flavor: ExpandFlavor<'_>,
) -> Result<String, ExecError> {
    let mut vars = ScriptVars::default();
    let body = rewrite_script(
        script,
        ctx,
        flavor,
        ScriptScanner::new('\\', false),
        |values, q| {
            let names: Vec<String> = values.into_iter().map(|v| vars.name(v)).collect();
            let join = |form: &dyn Fn(&String) -> String| {
                names.iter().map(form).collect::<Vec<_>>().join(" ")
            };
            Ok(match q {
                Quoting::Plain => join(&|name| format!("\"${name}\"")),
                Quoting::Single => format!("'\"{}\"'", join(&|name| format!("${name}"))),
                // fish has no `${name}`: close the quotes around the reference instead.
                Quoting::Double if fish => format!("\"\"{}\"\"", join(&|name| format!("${name}"))),
                Quoting::Double => join(&|name| format!("${{{name}}}")),
            })
        },
    )?;
    Ok(vars.into_script(&body, |name, value| {
        if fish {
            let value = value.replace('\\', "\\\\").replace('\'', "\\'");
            format!("set {name} '{value}'")
        } else {
            format!("{name}={}", shell_quote(value))
        }
    }))
}

/// Rewrite the single-quoted strings with a placeholder in double quotes, the only ones
/// where PowerShell reads variables, escaping what would change meaning.
fn open_powershell_strings(script: &str, flavor: ExpandFlavor<'_>) -> Result<String, ExecError> {
    let is_quote = |c: char| matches!(c, '\'' | '\u{2018}'..='\u{201B}');
    let mut scanner = ScriptScanner::new('`', true);
    let mut out = String::with_capacity(script.len() + 8);
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        let opens = is_quote(c)
            && scanner.quoting() == Quoting::Plain
            && !scanner.escaped
            && !scanner.comment;
        if !opens {
            scanner.feed(c);
            out.push(c);
            continue;
        }
        let mut raw = String::from(c);
        let mut text = String::new();
        loop {
            let c = chars.next().ok_or(ExecError::UnclosedQuote)?;
            raw.push(c);
            if is_quote(c) {
                // Doubled, it is a quote of the text.
                match chars.next_if(|&next| is_quote(next)) {
                    Some(next) => raw.push(next),
                    None => break,
                }
            }
            text.push(c);
        }
        scanner.feed('_');
        if !contains_placeholder(&text, flavor) {
            out.push_str(&raw);
            continue;
        }
        out.push('"');
        for c in text.chars() {
            if matches!(c, '$' | '`' | '"' | '\u{201C}'..='\u{201E}') {
                out.push('`');
            }
            out.push(c);
        }
        out.push('"');
    }
    Ok(out)
}

fn expand_powershell_script(
    script: &str,
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
) -> Result<String, ExecError> {
    let script = open_powershell_strings(script, flavor)?;
    let mut vars = ScriptVars::default();
    let body = rewrite_script(
        &script,
        ctx,
        flavor,
        ScriptScanner::new('`', true),
        |values, q| {
            let names = values.into_iter().map(|v| format!("${{{}}}", vars.name(v)));
            let separator = if q == Quoting::Plain { "," } else { " " };
            Ok(names.collect::<Vec<_>>().join(separator))
        },
    )?;
    Ok(vars.into_script(&body, |name, value| {
        let mut quoted = String::with_capacity(value.len() + 2);
        for c in value.chars() {
            quoted.push(c);
            // Typographic quotes close a string too. Doubled, each one is itself.
            if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
                quoted.push(c);
            }
        }
        format!("${name} = '{quoted}'")
    }))
}

fn expand_cmd_script(
    script: &str,
    ctx: &ActionContext,
    flavor: ExpandFlavor<'_>,
) -> Result<String, ExecError> {
    // A `%` of the script could pair with the ones written for a name.
    let own_percent = substitute(script, |code| {
        placeholder_values(code, ctx, flavor).map(|_| String::new())
    })
    .contains('%');
    let mut in_quotes = false;
    let mut out = String::with_capacity(script.len() + 32);
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            '^' if !in_quotes => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '%' => {
                if chars.peek() == Some(&'%') {
                    chars.next();
                } else if let Some(values) = chars
                    .peek()
                    .and_then(|&code| placeholder_values(code, ctx, flavor))
                {
                    chars.next();
                    let unsafe_char =
                        |c: char| c.is_control() || c == '"' || (c == '%' && own_percent);
                    if let Some(value) = values.iter().find(|v| v.contains(unsafe_char)) {
                        return Err(ExecError::UnsafeForCmd(value.clone()));
                    }
                    let values: Vec<String> = values
                        .iter()
                        .map(|value| value.replace('%', &format!("%{CMD_PERCENT}%")))
                        .collect();
                    if in_quotes {
                        out.push_str(&values.join(" "));
                    } else {
                        let quoted: Vec<_> = values.iter().map(|v| format!("\"{v}\"")).collect();
                        out.push_str(&quoted.join(" "));
                    }
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
    }
    Ok(out)
}

fn first_full_path(ctx: &ActionContext) -> String {
    ctx.selection
        .first()
        .map(|item| item.path.to_string_lossy().into_owned())
        .unwrap_or_else(|| ctx.current_dir.to_string_lossy().into_owned())
}

fn first_file_uri(ctx: &ActionContext) -> String {
    ctx.selection
        .first()
        .map(|item| path_to_file_uri(&item.path))
        .unwrap_or_else(|| path_to_file_uri(&ctx.current_dir))
}

fn item_parent_dir(item: &ActionItem, fallback: &Path) -> String {
    item.path
        .parent()
        .unwrap_or(fallback)
        .to_string_lossy()
        .into_owned()
}

fn first_parent_dir(ctx: &ActionContext) -> String {
    ctx.selection
        .first()
        .map(|item| item_parent_dir(item, &ctx.current_dir))
        .unwrap_or_else(|| ctx.current_dir.to_string_lossy().into_owned())
}

fn first_file_name(ctx: &ActionContext) -> String {
    ctx.selection
        .first()
        .and_then(|item| item.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn first_file_stem(ctx: &ActionContext) -> String {
    let Some(item) = ctx.selection.first() else {
        return String::new();
    };
    if item.is_dir {
        return item
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    item.path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn current_dir_name(ctx: &ActionContext) -> String {
    ctx.current_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| ctx.current_dir.to_string_lossy().into_owned())
}

fn sample_context(action: &CustomAction) -> ActionContext {
    let dir = PathBuf::from(if cfg!(windows) {
        r"C:\Users\user\Documents"
    } else {
        "/home/user/Documents"
    });
    let sample_ext = action
        .extensions
        .iter()
        .find_map(|tok| match tok {
            super::ExtensionToken::Ext(ext) => Some(ext.as_str()),
            _ => None,
        })
        .unwrap_or("txt");
    let is_dir_only = action.extensions == [super::ExtensionToken::Dir]
        || action.mimetypes == ["inode/directory"];
    let make_item = |name: &str| {
        if is_dir_only {
            ActionItem {
                path: dir.join(name),
                is_dir: true,
                mime: Some("inode/directory".to_owned()),
            }
        } else {
            let file_name = format!("{name}.{sample_ext}");
            ActionItem {
                path: dir.join(file_name),
                is_dir: false,
                mime: None,
            }
        }
    };

    let selection = match action.selection {
        SelectionRule::None => Vec::new(),
        SelectionRule::Single | SelectionRule::Any => vec![make_item("example")],
        SelectionRule::Multiple => vec![make_item("first"), make_item("second")],
        SelectionRule::Exact(n) => (1..=n.min(4))
            .map(|i| make_item(&format!("item-{i}")))
            .collect(),
        SelectionRule::Range { min, max } => {
            let count = min.unwrap_or(1).max(1).min(max.unwrap_or(4)).min(4);
            (1..=count)
                .map(|i| make_item(&format!("item-{i}")))
                .collect()
        }
    };

    ActionContext {
        current_dir: dir,
        selection,
    }
}
