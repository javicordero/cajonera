//! Custom user actions (`.action` / `.nemo_action` compatible).
//!
//! Actions live in the user's data directory (`Paths::actions_dir()`:
//! `~/.local/share/cajonera/actions/` on Linux, `%APPDATA%\cajonera\actions\` on Windows,
//! `~/Library/Application Support/cajonera/actions/` on macOS) as `*.action` or
//! `*.nemo_action` INI files.
//!
//! Execution is shell-free by default: `Exec=` is tokenized into an `argv` vector and
//! launched directly with [`std::process::Command`], so `%F` expands to one argument per
//! selected path and filenames with spaces or shell metacharacters can never cause
//! injection. See [`exec`] for explicit shell invocations (`sh -c ...`).

pub mod exec;
pub mod kde;
pub mod matching;
pub mod parser;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::config::atomic_write;

pub use exec::{
    CommandPreview, ExecError, ExecutionOutcome, ExpandedCommand, StartError, display_name,
    expand_action, expand_exec, expand_name, path_to_file_uri, preview_command, run_action,
};
pub use kde::{
    KDE_ID_PREFIX, ServiceMenuDir, default_service_menu_dirs, is_desktop_file, is_kde_action_id,
    load_service_menus_from, parse_service_menu_str, system_locales,
};
pub use matching::{
    DependencyStatus, check_dependencies, check_dependencies_with_path, dependency_statuses,
    dependency_statuses_with_path, is_applicable, matches_extensions, matches_mimetypes,
    matches_selection,
};
pub use parser::{parse_action_str, serialize_action, update_action_text};

/// File name of the order persistence file inside the actions directory.
const ORDER_FILE: &str = "order.txt";
/// File name of disabled KDE Service Menu action IDs inside the actions directory.
const DISABLED_KDE_FILE: &str = "disabled-kde.txt";

/// Where a custom action definition came from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ActionSource {
    /// User-managed `.action` / `.nemo_action` file in Cajonera's actions directory.
    #[default]
    UserAction,
    /// Read-only KDE/KIO Service Menu (`.desktop` with `Type=Service`).
    KdeServiceMenu,
}

/// Selection cardinality rule (`Selection=`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SelectionRule {
    /// `s` or `single`: exactly 1 item selected.
    Single,
    /// `m` or `multiple`: 2 or more items selected.
    Multiple,
    /// `any` or `notnone`: 1 or more items selected.
    #[default]
    Any,
    /// `none`: 0 items selected (empty-area / background context menu).
    None,
    /// Exact item count (e.g. `Selection=2`).
    Exact(usize),
    /// Inclusive selection count bounds (used by KDE `X-KDE-MinNumberOfUrls` / `X-KDE-MaxNumberOfUrls`).
    Range {
        min: Option<usize>,
        max: Option<usize>,
    },
}

impl SelectionRule {
    /// Canonical INI representation.
    pub fn as_str(self) -> String {
        match self {
            Self::Single => "s".to_owned(),
            Self::Multiple => "m".to_owned(),
            Self::Any => "any".to_owned(),
            Self::None => "none".to_owned(),
            Self::Exact(n) => n.to_string(),
            Self::Range { .. } => "any".to_owned(),
        }
    }
}

/// One entry in `Extensions=`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExtensionToken {
    /// `dir`: directories only.
    Dir,
    /// `nodirs`: non-directories only.
    NoDirs,
    /// `none`: files without an extension.
    NoExtension,
    /// `any`: matches everything.
    Any,
    /// Lowercase extension without leading dot (e.g. `"png"`).
    Ext(String),
}

impl ExtensionToken {
    /// Canonical INI representation.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Dir => "dir",
            Self::NoDirs => "nodirs",
            Self::NoExtension => "none",
            Self::Any => "any",
            Self::Ext(ext) => ext.as_str(),
        }
    }
}

/// One entry in `Dependencies=`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dependency {
    /// Binary name (looked up on `PATH`) or absolute path.
    pub target: String,
    /// When true (`!prog`), the dependency is satisfied only when `target` does NOT exist.
    pub negated: bool,
}

impl Dependency {
    /// Canonical INI representation.
    pub fn as_ini(&self) -> String {
        if self.negated {
            format!("!{}", self.target)
        } else {
            self.target.clone()
        }
    }
}

/// What is wrong with a `.action` file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IssueKind {
    MissingName,
    /// Neither a comment, a section nor `Key=Value`.
    InvalidLine(String),
    InvalidValue {
        key: &'static str,
        value: String,
    },
    Exec(ExecError),
    /// The file itself could not be read.
    Unreadable(String),
}

/// Syntax or semantic issue found while parsing/validating a `.action` file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionIssue {
    pub line: Option<usize>,
    pub kind: IssueKind,
}

/// One custom action definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomAction {
    /// Stable identifier derived from the file name (e.g. `open-vscode.action` or `kde:ark.desktop#extract`).
    pub id: String,
    /// Origin of the action (user-managed `.action` or read-only KDE Service Menu).
    pub source: ActionSource,
    /// Backing file path on disk (empty for unsaved drafts).
    pub path: PathBuf,
    /// Display label (`Name=`); supports placeholders.
    pub name: String,
    /// Command line (`Exec=`); supports placeholders.
    pub exec: String,
    /// Selection requirement (`Selection=`).
    pub selection: SelectionRule,
    /// Extension filter tokens (`Extensions=`). Empty means unrestricted.
    pub extensions: Vec<ExtensionToken>,
    /// MIME type patterns (`Mimetypes=`, e.g. `image/*`, `application/pdf`). Empty means unrestricted.
    pub mimetypes: Vec<String>,
    /// Required/forbidden binaries or paths (`Dependencies=`).
    pub dependencies: Vec<Dependency>,
    /// Run inside a terminal emulator (`Terminal=`).
    pub terminal: bool,
    /// Optional submenu group name (`Group=`).
    pub group: Option<String>,
    /// Optional icon name (`Icon=`).
    pub icon: Option<String>,
    /// Whether the action is enabled (`Active=`, default `true`).
    pub active: bool,
    /// Syntax or validation issues discovered during parsing.
    pub issues: Vec<ActionIssue>,
}

impl CustomAction {
    /// Construct a new empty draft action with sensible defaults.
    pub fn new_draft() -> Self {
        Self {
            id: String::new(),
            source: ActionSource::UserAction,
            path: PathBuf::new(),
            name: String::new(),
            exec: String::new(),
            selection: SelectionRule::Any,
            extensions: Vec::new(),
            mimetypes: Vec::new(),
            dependencies: Vec::new(),
            terminal: false,
            group: None,
            icon: None,
            active: true,
            issues: Vec::new(),
        }
    }

    /// Whether this action comes from a read-only KDE/KIO Service Menu.
    pub fn is_kde_service_menu(&self) -> bool {
        self.source == ActionSource::KdeServiceMenu
    }

    /// Whether nothing prevents running the action.
    pub fn is_valid(&self) -> bool {
        self.validate().is_empty()
    }

    /// The issues of the file plus those of the current fields. `Exec=` is expanded with
    /// a sample selection, so a placeholder a shell cannot receive is found here too.
    pub fn validate(&self) -> Vec<ActionIssue> {
        let mut issues = self.issues.clone();
        if issues
            .iter()
            .any(|issue| matches!(issue.kind, IssueKind::Unreadable(_)))
        {
            return issues;
        }
        if self.name.trim().is_empty() {
            issues.push(ActionIssue {
                line: None,
                kind: IssueKind::MissingName,
            });
        }
        if let Err(error) = preview_command(self).command {
            issues.push(ActionIssue {
                line: None,
                kind: IssueKind::Exec(error),
            });
        }
        issues
    }

    /// Extensions formatted as a semicolon-separated string for editing.
    pub fn extensions_text(&self) -> String {
        self.extensions
            .iter()
            .map(ExtensionToken::as_str)
            .collect::<Vec<_>>()
            .join(";")
    }

    /// Mimetypes formatted as a semicolon-separated string for editing.
    pub fn mimetypes_text(&self) -> String {
        self.mimetypes.join(";")
    }

    /// Dependencies formatted as a semicolon-separated string for editing.
    pub fn dependencies_text(&self) -> String {
        self.dependencies
            .iter()
            .map(Dependency::as_ini)
            .collect::<Vec<_>>()
            .join(";")
    }
}

/// One selected item passed to matching and placeholder expansion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionItem {
    pub path: PathBuf,
    pub is_dir: bool,
    pub mime: Option<String>,
}

/// Context of the active pane when evaluating or executing an action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionContext {
    /// Current local directory path.
    pub current_dir: PathBuf,
    /// Selected items (empty for background / empty-area context menu).
    pub selection: Vec<ActionItem>,
}

/// A built-in starter template for creating new actions in Settings.
#[derive(Clone, Debug)]
pub struct ActionTemplate {
    /// Also the end of the key of its translated name.
    pub id: &'static str,
    pub exec: &'static str,
    pub selection: SelectionRule,
    pub extensions: &'static str,
    pub mimetypes: &'static str,
    pub dependencies: &'static str,
    pub terminal: bool,
    pub icon: Option<&'static str>,
}

impl ActionTemplate {
    /// Convert this template into an editable [`CustomAction`] draft.
    pub fn to_action(&self, name: String) -> CustomAction {
        CustomAction {
            id: String::new(),
            source: ActionSource::UserAction,
            path: PathBuf::new(),
            name,
            exec: self.exec.to_owned(),
            selection: self.selection,
            extensions: parser::parse_extensions(self.extensions),
            mimetypes: parser::parse_list(self.mimetypes),
            dependencies: parser::parse_dependencies(self.dependencies),
            terminal: self.terminal,
            group: None,
            icon: self.icon.map(str::to_owned),
            active: true,
            issues: Vec::new(),
        }
    }
}

/// Starter templates offered by Settings → Actions.
pub const TEMPLATES: &[ActionTemplate] = &[
    ActionTemplate {
        id: "open-vscode",
        exec: "code %P",
        selection: SelectionRule::None,
        extensions: "",
        mimetypes: "",
        dependencies: "code",
        terminal: false,
        icon: Some("code"),
    },
    ActionTemplate {
        id: "convert-png",
        exec: "magick %F %P/%e.png",
        selection: SelectionRule::Single,
        extensions: "jpg;jpeg;webp;bmp;tiff",
        mimetypes: "image/*",
        dependencies: "magick",
        terminal: false,
        icon: Some("image"),
    },
    ActionTemplate {
        id: "git-status",
        exec: "sh -c 'git status; echo; read -r _'",
        selection: SelectionRule::None,
        extensions: "",
        mimetypes: "",
        dependencies: "git;sh",
        terminal: true,
        icon: Some("terminal"),
    },
    ActionTemplate {
        id: "archive-tar",
        exec: "tar -czf %P/%e.tar.gz %F",
        selection: SelectionRule::Any,
        extensions: "",
        mimetypes: "",
        dependencies: "tar",
        terminal: false,
        icon: Some("archive"),
    },
];

/// In-memory collection of custom actions in display order.
#[derive(Clone, Debug, Default)]
pub struct ActionLibrary {
    pub actions: Vec<CustomAction>,
}

impl ActionLibrary {
    /// Find an action by its stable id.
    pub fn find(&self, id: &str) -> Option<&CustomAction> {
        self.actions.iter().find(|action| action.id == id)
    }

    /// Return all active, valid actions that apply to `ctx` and whose live dependencies pass.
    pub fn applicable<'a>(&'a self, ctx: &ActionContext) -> Vec<&'a CustomAction> {
        self.actions
            .iter()
            .filter(|action| is_applicable(action, ctx))
            .collect()
    }

    /// Move an action one slot up (`delta < 0`) or down (`delta > 0`).
    pub fn move_action(&mut self, id: &str, delta: isize) -> bool {
        let Some(index) = self.actions.iter().position(|a| a.id == id) else {
            return false;
        };
        let target = index as isize + delta;
        if target < 0 || target as usize >= self.actions.len() {
            return false;
        }
        self.actions.swap(index, target as usize);
        true
    }
}

/// Disk-backed store for `*.action` / `*.nemo_action` files, optional KDE/KIO Service
/// Menus, their active state, and their display order.
#[derive(Clone, Debug)]
pub struct ActionStore {
    dir: PathBuf,
    service_menu_dirs: Vec<ServiceMenuDir>,
    locales: Vec<String>,
}

impl ActionStore {
    /// Store for user `.action` / `.nemo_action` files only (no system KDE Service Menus).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            service_menu_dirs: Vec::new(),
            locales: Vec::new(),
        }
    }

    /// Store for user actions plus the platform's KDE/KIO Service Menus (Linux only).
    pub fn with_system_service_menus(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            service_menu_dirs: default_service_menu_dirs(),
            locales: system_locales(),
        }
    }

    /// Store with explicit KDE Service Menu search directories and locales (useful for tests).
    pub fn with_service_menu_dirs(
        dir: impl Into<PathBuf>,
        service_menu_dirs: Vec<PathBuf>,
        locales: Vec<String>,
    ) -> Self {
        Self::with_service_menu_sources(
            dir,
            service_menu_dirs
                .into_iter()
                .map(|path| ServiceMenuDir {
                    path,
                    require_executable: false,
                })
                .collect(),
            locales,
        )
    }

    /// Store with explicit KDE Service Menu sources (including per-directory executable
    /// authorization requirements).
    pub fn with_service_menu_sources(
        dir: impl Into<PathBuf>,
        service_menu_dirs: Vec<ServiceMenuDir>,
        locales: Vec<String>,
    ) -> Self {
        Self {
            dir: dir.into(),
            service_menu_dirs,
            locales,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Load all `*.action` / `*.nemo_action` files and configured KDE Service Menus,
    /// applying persisted active states and display order from `order.txt`.
    pub fn load(&self) -> ActionLibrary {
        let mut loaded = Vec::new();

        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() || !is_action_file(&path) {
                    continue;
                }
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let id = file_name.to_owned();
                match std::fs::read_to_string(&path) {
                    Ok(content) => {
                        loaded.push(parse_action_str(&content, id, path));
                    }
                    Err(error) => {
                        let mut action = CustomAction::new_draft();
                        action.id = id;
                        action.path = path;
                        action.active = false;
                        action.issues.push(ActionIssue {
                            line: None,
                            kind: IssueKind::Unreadable(error.to_string()),
                        });
                        loaded.push(action);
                    }
                }
            }
        }

        if !self.service_menu_dirs.is_empty() {
            let disabled = self.read_disabled_kde();
            for mut action in load_service_menus_from(&self.service_menu_dirs, &self.locales) {
                action.active = !disabled.contains(&action.id);
                loaded.push(action);
            }
        }

        let order = self.read_order();
        sort_by_order(&mut loaded, &order);
        ActionLibrary { actions: loaded }
    }

    /// Save (create or update) an action file atomically and return it as it was written.
    pub fn save_action(&self, action: &CustomAction) -> std::io::Result<CustomAction> {
        if action.is_kde_service_menu() || is_kde_action_id(&action.id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "KDE Service Menus are read-only",
            ));
        }
        let mut saved = action.clone();
        if saved.id.is_empty() {
            saved.id = self.unique_filename(&saved.name);
        }
        let path = self.dir.join(&saved.id);
        let content = match std::fs::read_to_string(&path) {
            Ok(original) => update_action_text(&original, &saved, true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => serialize_action(&saved),
            Err(error) => return Err(error),
        };
        atomic_write(&path, content.as_bytes())?;
        Ok(parse_action_str(&content, saved.id, path))
    }

    /// Turn an action on or off, changing nothing else in its file.
    ///
    /// For read-only KDE Service Menu actions, persists the toggle in `disabled-kde.txt`
    /// without touching the `.desktop` file on disk.
    pub fn set_active(&self, id: &str, active: bool) -> std::io::Result<CustomAction> {
        if is_kde_action_id(id) {
            let mut disabled = self.read_disabled_kde();
            if active {
                disabled.remove(id);
            } else {
                disabled.insert(id.to_owned());
            }
            self.write_disabled_kde(&disabled)?;
            let mut action = self
                .load()
                .find(id)
                .cloned()
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, id))?;
            action.active = active;
            return Ok(action);
        }
        let path = self.dir.join(id);
        let original = std::fs::read_to_string(&path)?;
        let mut action = parse_action_str(&original, id.to_owned(), path.clone());
        action.active = active;
        let content = update_action_text(&original, &action, false);
        atomic_write(&path, content.as_bytes())?;
        Ok(parse_action_str(&content, id.to_owned(), path))
    }

    /// Delete a user action file from disk. Refuses to delete read-only KDE Service Menus.
    pub fn delete_action(&self, id: &str) -> std::io::Result<()> {
        if is_kde_action_id(id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "KDE Service Menus are read-only",
            ));
        }
        let path = self.dir.join(id);
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    /// Persist the display order of actions in `order.txt`.
    pub fn save_order(&self, ids: &[String]) -> std::io::Result<()> {
        let mut content = String::new();
        for id in ids {
            if !id.trim().is_empty() {
                content.push_str(id.trim());
                content.push('\n');
            }
        }
        atomic_write(&self.dir.join(ORDER_FILE), content.as_bytes())
    }

    fn read_disabled_kde(&self) -> HashSet<String> {
        let Ok(text) = std::fs::read_to_string(self.dir.join(DISABLED_KDE_FILE)) else {
            return HashSet::new();
        };
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn write_disabled_kde(&self, disabled: &HashSet<String>) -> std::io::Result<()> {
        let mut ids: Vec<&str> = disabled.iter().map(String::as_str).collect();
        ids.sort_unstable();
        let mut content = String::new();
        for id in ids {
            content.push_str(id);
            content.push('\n');
        }
        atomic_write(&self.dir.join(DISABLED_KDE_FILE), content.as_bytes())
    }

    fn read_order(&self) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(self.dir.join(ORDER_FILE)) else {
            return Vec::new();
        };
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn unique_filename(&self, name: &str) -> String {
        let stem = slugify(name);
        let mut candidate = format!("{stem}.action");
        let mut counter = 2usize;
        while self.dir.join(&candidate).exists() {
            candidate = format!("{stem}-{counter}.action");
            counter += 1;
        }
        candidate
    }
}

/// Whether `path` has a `.action` or `.nemo_action` extension.
pub fn is_action_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("action") || ext.eq_ignore_ascii_case("nemo_action")
        })
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "action".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sort_by_order(actions: &mut [CustomAction], order: &[String]) {
    let mut positions = std::collections::HashMap::new();
    let mut seen = HashSet::new();
    for (idx, id) in order.iter().enumerate() {
        if seen.insert(id.as_str()) {
            positions.insert(id.as_str(), idx);
        }
    }
    actions.sort_by(|a, b| {
        let pos_a = positions.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
        let pos_b = positions.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
        pos_a
            .cmp(&pos_b)
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });
}
