//! Custom user actions (`.action` / `.nemo_action`) UI integration:
//! context menu construction, background execution with error reporting, and the
//! Settings → Actions management & live-preview editor.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use cajonera_core::ToastLevel;
use cajonera_core::config::TERMINAL_AUTO;
use cajonera_core::custom_actions::{
    ActionContext, ActionIssue, ActionItem, ActionLibrary, ActionSource, ActionStore,
    ActionTemplate, CustomAction, Dependency, ExecError, ExecutionOutcome, IssueKind,
    SelectionRule, StartError, TEMPLATES, dependency_statuses, display_name, parser,
    preview_command, run_action,
};
use rune::{El, col, row};

use super::{MenuCmd, MenuItemView, MenuView, mono, txt};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_MONO, TYPE_SMALL};
use crate::views::Ink as _;
use crate::views::files::FilesHost as _;

/// Live UI state for custom actions.
#[derive(Default)]
pub struct CustomActionsUi {
    pub library: ActionLibrary,
    pub running: Vec<rune::task::Reply<(String, ExecutionOutcome)>>,
    pub reload_job: Option<rune::task::Reply<ActionLibrary>>,
    pub settings: CustomActionsSettingsState,
    /// Optional override for KDE Service Menu discovery directories (tests only).
    #[cfg(test)]
    pub(crate) service_menu_dirs: Option<Vec<std::path::PathBuf>>,
    checked: DependencyCache,
}

/// How long Settings trusts a dependency check. Menus always check again.
const DEPENDENCY_TTL: Duration = Duration::from_secs(3);

/// Recent dependency checks, so that drawing Settings does not search `PATH` each time.
#[derive(Default)]
struct DependencyCache(RefCell<HashMap<String, (Instant, bool)>>);

impl DependencyCache {
    /// The unsatisfied entries of `deps`, as written in the file.
    fn missing(&self, deps: &[Dependency]) -> Vec<String> {
        let now = Instant::now();
        let mut cache = self.0.borrow_mut();
        cache.retain(|_, (at, _)| now.duration_since(*at) < DEPENDENCY_TTL);
        deps.iter()
            .filter(|dep| {
                !cache
                    .entry(dep.as_ini())
                    .or_insert_with(|| {
                        let statuses = dependency_statuses(std::slice::from_ref(dep));
                        (now, statuses.iter().all(|status| status.satisfied))
                    })
                    .1
            })
            .map(Dependency::as_ini)
            .collect()
    }
}

/// What is wrong with an action, in the language of the interface.
fn issue_text(issue: &ActionIssue) -> String {
    match &issue.kind {
        IssueKind::MissingName => t("settings.actions.issue.missing_name"),
        IssueKind::InvalidLine(text) => t_args(
            "settings.actions.issue.bad_line",
            &[
                ("line", issue.line.unwrap_or_default().to_string()),
                ("text", text.clone()),
            ],
        ),
        IssueKind::InvalidValue { key, value } => t_args(
            "settings.actions.issue.bad_value",
            &[("key", (*key).to_owned()), ("value", value.clone())],
        ),
        IssueKind::Exec(error) => exec_error_text(error),
        IssueKind::Unreadable(error) => t_args(
            "settings.actions.issue.unreadable",
            &[("error", error.clone())],
        ),
    }
}

fn exec_error_text(error: &ExecError) -> String {
    match error {
        ExecError::Empty => t("settings.actions.issue.empty_exec"),
        ExecError::UnclosedQuote => t("settings.actions.issue.unclosed_quote"),
        ExecError::TrailingBackslash => t("settings.actions.issue.trailing_backslash"),
        ExecError::NotUnicode => t("settings.actions.issue.not_unicode"),
        ExecError::UnsafeForCmd(value) => t_args(
            "settings.actions.issue.cmd_unsafe",
            &[("value", value.clone())],
        ),
        ExecError::UnsafeShell(shell) => t_args(
            "settings.actions.issue.shell_unsafe",
            &[("shell", shell.clone())],
        ),
        ExecError::InterpreterCode(program) => t_args(
            "settings.actions.issue.interpreter_code",
            &[("program", program.clone())],
        ),
    }
}

fn template_name(template: &ActionTemplate) -> String {
    match template.id {
        "open-vscode" => t("settings.actions.template.open-vscode"),
        "convert-png" => t("settings.actions.template.convert-png"),
        "git-status" => t("settings.actions.template.git-status"),
        "archive-tar" => t("settings.actions.template.archive-tar"),
        other => other.to_owned(),
    }
}

/// Transient UI state inside Settings → Actions.
#[derive(Default)]
pub struct CustomActionsSettingsState {
    pub editing: Option<ActionEditorState>,
    pub confirm_delete: Option<String>,
    pub show_templates: bool,
    pub message: Option<(bool, String)>,
}

impl CustomActionsSettingsState {
    pub fn reset_transient(&mut self) {
        self.editing = None;
        self.confirm_delete = None;
        self.show_templates = false;
        self.message = None;
    }
}

/// Selection cardinality choice in the Settings editor.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SelectionChoice {
    #[default]
    Any,
    Single,
    Multiple,
    None,
    Exact,
}

impl SelectionChoice {
    pub const ALL: [Self; 5] = [
        Self::Any,
        Self::Single,
        Self::Multiple,
        Self::None,
        Self::Exact,
    ];

    fn from_rule(rule: SelectionRule) -> (Self, String) {
        match rule {
            SelectionRule::Any | SelectionRule::Range { .. } => (Self::Any, "2".to_owned()),
            SelectionRule::Single => (Self::Single, "1".to_owned()),
            SelectionRule::Multiple => (Self::Multiple, "2".to_owned()),
            SelectionRule::None => (Self::None, "0".to_owned()),
            SelectionRule::Exact(n) => (Self::Exact, n.to_string()),
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Any => "settings.actions.selection.any",
            Self::Single => "settings.actions.selection.single",
            Self::Multiple => "settings.actions.selection.multiple",
            Self::None => "settings.actions.selection.none",
            Self::Exact => "settings.actions.selection.exact",
        }
    }
}

/// Editable draft of one custom action in Settings → Actions.
#[derive(Clone, Debug)]
pub struct ActionEditorState {
    pub original_id: Option<String>,
    pub name: rune::TextEdit,
    pub exec: rune::TextEdit,
    pub selection_choice: SelectionChoice,
    pub exact_count: rune::TextEdit,
    pub extensions: rune::TextEdit,
    pub mimetypes: rune::TextEdit,
    pub dependencies: rune::TextEdit,
    pub group: rune::TextEdit,
    pub icon: rune::TextEdit,
    pub terminal: bool,
    pub active: bool,
}

impl ActionEditorState {
    pub fn new_empty() -> Self {
        Self::from_action(&CustomAction::new_draft(), false)
    }

    pub fn from_template(template: &ActionTemplate) -> Self {
        Self::from_action(&template.to_action(template_name(template)), false)
    }

    pub fn from_action(action: &CustomAction, existing: bool) -> Self {
        let (selection_choice, exact) = SelectionChoice::from_rule(action.selection);
        Self {
            original_id: existing.then(|| action.id.clone()),
            name: rune::TextEdit::new(action.name.clone()),
            exec: rune::TextEdit::new(action.exec.clone()),
            selection_choice,
            exact_count: rune::TextEdit::new(exact),
            extensions: rune::TextEdit::new(action.extensions_text()),
            mimetypes: rune::TextEdit::new(action.mimetypes_text()),
            dependencies: rune::TextEdit::new(action.dependencies_text()),
            group: rune::TextEdit::new(action.group.clone().unwrap_or_default()),
            icon: rune::TextEdit::new(action.icon.clone().unwrap_or_default()),
            terminal: action.terminal,
            active: action.active,
        }
    }

    pub fn to_action(&self) -> CustomAction {
        let selection = match self.selection_choice {
            SelectionChoice::Any => SelectionRule::Any,
            SelectionChoice::Single => SelectionRule::Single,
            SelectionChoice::Multiple => SelectionRule::Multiple,
            SelectionChoice::None => SelectionRule::None,
            SelectionChoice::Exact => {
                let n = self.exact_count.text.trim().parse::<usize>().unwrap_or(1);
                if n == 0 {
                    SelectionRule::None
                } else {
                    SelectionRule::Exact(n)
                }
            }
        };
        let group = self.group.text.trim();
        let icon = self.icon.text.trim();
        CustomAction {
            id: self.original_id.clone().unwrap_or_default(),
            source: ActionSource::UserAction,
            path: Default::default(),
            name: self.name.text.trim().to_owned(),
            exec: self.exec.text.trim().to_owned(),
            selection,
            extensions: parser::parse_extensions(&self.extensions.text),
            mimetypes: parser::parse_list(&self.mimetypes.text)
                .into_iter()
                .map(|m| m.to_ascii_lowercase())
                .collect(),
            dependencies: parser::parse_dependencies(&self.dependencies.text),
            terminal: self.terminal,
            group: (!group.is_empty()).then(|| group.to_owned()),
            icon: (!icon.is_empty()).then(|| icon.to_owned()),
            active: self.active,
            issues: Vec::new(),
        }
    }
}

/// Build the local [`ActionContext`] for the active pane, or `None` when in Trash,
/// Home, Bookmarks, Tags, or any virtual location not backed by a local directory.
pub(super) fn action_context(s: &AppState) -> Option<ActionContext> {
    if s.trash.open || s.bookmarks.active || s.tags.active_tag.is_some() {
        return None;
    }
    if s.active_pane_id().is_some_and(|pane| s.is_home_pane(pane)) {
        return None;
    }
    let current_dir = s.active_folder()?.to_path_buf();
    if !current_dir.is_absolute() {
        return None;
    }

    let selection = s.files_pane().map_or_else(Vec::new, |pane| {
        let selected = &pane.files().selection;
        pane.entries()
            .iter()
            .filter(|entry| selected.is_selected(&entry.path()))
            .map(|entry| ActionItem {
                path: entry.path(),
                is_dir: entry.kind.is_dir(),
                mime: entry.mime.as_ref().map(|m| m.mime.as_str().to_owned()),
            })
            .collect()
    });

    Some(ActionContext {
        current_dir,
        selection,
    })
}

/// Build context-menu entries (and `Group=` submenus) for all applicable custom actions.
///
/// Returns an empty list when in virtual locations (Trash, Home, Bookmarks) or when no
/// custom action matches the current selection/environment.
pub(super) fn menu_entries(s: &AppState) -> Vec<MenuItemView> {
    let Some(ctx) = action_context(s) else {
        return Vec::new();
    };
    let applicable = s.custom_actions.library.applicable(&ctx);
    if applicable.is_empty() {
        return Vec::new();
    }

    // Preserve display order while grouping actions that share a `Group=` name into
    // a single submenu anchored at the position of the group's first action.
    enum Slot {
        Single(Box<MenuItemView>),
        Group {
            name: String,
            items: Vec<MenuItemView>,
        },
    }

    let mut slots: Vec<Slot> = Vec::new();
    let mut group_indices: HashMap<String, usize> = HashMap::new();

    for action in applicable {
        let label = display_name(action, &ctx);
        let item = MenuItemView::new(&format!("custom-action/{}", action.id), label)
            .action(MenuCmd::RunCustomAction)
            .arg(action.id.clone());
        let item = MenuItemView {
            icon: action.icon.clone(),
            ..item
        };

        if let Some(group_name) = action
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
        {
            let key = group_name.to_ascii_lowercase();
            if let Some(&idx) = group_indices.get(&key) {
                if let Some(Slot::Group { items, .. }) = slots.get_mut(idx) {
                    items.push(item);
                }
            } else {
                let idx = slots.len();
                group_indices.insert(key, idx);
                slots.push(Slot::Group {
                    name: group_name.to_owned(),
                    items: vec![item],
                });
            }
        } else {
            slots.push(Slot::Single(Box::new(item)));
        }
    }

    slots
        .into_iter()
        .enumerate()
        .map(|(idx, slot)| match slot {
            Slot::Single(item) => *item,
            Slot::Group { name, items } => MenuItemView {
                submenu: Some(Box::new(MenuView { title: None, items })),
                ..MenuItemView::new(&format!("custom-action-group/{idx}"), name)
            },
        })
        .collect()
}

/// Launch the custom action identified by `action_id` on a background thread.
pub(super) fn run(s: &mut AppState, action_id: &str) {
    let Some(action) = s.custom_actions.library.find(action_id).cloned() else {
        return;
    };
    let Some(ctx) = action_context(s) else {
        return;
    };
    let display = display_name(&action, &ctx);
    let fallback_name = action.name.clone();
    let configured_terminal = s
        .config
        .as_ref()
        .map(|f| f.config().navigation.terminal.trim().to_owned())
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case(TERMINAL_AUTO));

    match rune::task::spawn_reply("custom-action", s.wake.clone(), move || {
        let outcome = run_action(&action, &ctx, configured_terminal.as_deref());
        (display, outcome)
    }) {
        Ok(job) => s.custom_actions.running.push(job),
        Err(error) => s.push_toast(
            ToastLevel::Error,
            t_args(
                "actions.error_spawn",
                &[("name", fallback_name), ("error", error.to_string())],
            ),
        ),
    }
}

/// Poll finished custom-action runs and background library reloads.
pub(crate) fn poll(s: &mut AppState) -> bool {
    let mut changed = false;

    if let Some(reply) = s
        .custom_actions
        .reload_job
        .as_mut()
        .and_then(|job| job.take())
    {
        s.custom_actions.reload_job = None;
        if let Ok(library) = reply {
            s.custom_actions.library = library;
            changed = true;
        }
    }

    let mut still_running = Vec::with_capacity(s.custom_actions.running.len());
    for mut job in std::mem::take(&mut s.custom_actions.running) {
        if let Some(result) = job.take() {
            changed = true;
            match result {
                Ok((_name, ExecutionOutcome::Succeeded | ExecutionOutcome::LaunchedInTerminal)) => {
                }
                Ok((
                    name,
                    ExecutionOutcome::Failed {
                        exit_code,
                        stderr_line,
                    },
                )) => {
                    let code = exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "?".to_owned());
                    let msg = match stderr_line {
                        Some(detail) => t_args(
                            "actions.error_failed_detail",
                            &[("name", name), ("code", code), ("detail", detail)],
                        ),
                        None => t_args("actions.error_failed", &[("name", name), ("code", code)]),
                    };
                    s.push_toast(ToastLevel::Error, msg);
                }
                Ok((name, ExecutionOutcome::NotStarted(error))) => {
                    let error = match error {
                        StartError::Exec(error) => exec_error_text(&error),
                        StartError::NoTerminal => t("integration.terminal_missing"),
                        StartError::Io(error) => error,
                    };
                    s.push_toast(
                        ToastLevel::Error,
                        t_args("actions.error_spawn", &[("name", name), ("error", error)]),
                    );
                }
                Err(error) => {
                    s.push_toast(ToastLevel::Error, error.to_string());
                }
            }
        } else {
            still_running.push(job);
        }
    }
    s.custom_actions.running = still_running;

    changed
}

fn store_for(s: &AppState) -> Option<ActionStore> {
    let dir = s.paths.as_ref()?.actions_dir();
    #[cfg(test)]
    if let Some(dirs) = &s.custom_actions.service_menu_dirs {
        return Some(ActionStore::with_service_menu_dirs(
            dir,
            dirs.clone(),
            cajonera_core::custom_actions::system_locales(),
        ));
    }
    Some(ActionStore::with_system_service_menus(dir))
}

pub(super) fn reload_async(s: &mut AppState) {
    let Some(store) = store_for(s) else { return };
    if let Ok(job) = rune::task::spawn_reply("reload-custom-actions", s.wake.clone(), move || {
        store.load()
    }) {
        s.custom_actions.reload_job = Some(job);
    }
}

/// Write the order of the list. Also drops a reload that started before this change.
fn persist_order(s: &mut AppState, store: &ActionStore) {
    s.custom_actions.reload_job = None;
    let ids: Vec<String> = s
        .custom_actions
        .library
        .actions
        .iter()
        .map(|a| a.id.clone())
        .collect();
    if let Err(error) = store.save_order(&ids) {
        s.custom_actions.settings.message = Some((false, error.to_string()));
    }
}

fn toggle_active(s: &mut AppState, id: &str) {
    let Some(store) = store_for(s) else { return };
    let ui = &mut s.custom_actions;
    let Some(action) = ui.library.actions.iter_mut().find(|a| a.id == id) else {
        return;
    };
    ui.settings.message = match store.set_active(id, !action.active) {
        Ok(saved) => {
            *action = saved;
            ui.reload_job = None;
            None
        }
        Err(error) => Some((false, error.to_string())),
    };
}

fn move_action(s: &mut AppState, id: &str, delta: isize) {
    if !s.custom_actions.library.move_action(id, delta) {
        return;
    }
    if let Some(store) = store_for(s) {
        persist_order(s, &store);
    }
}

fn delete_action(s: &mut AppState, id: &str) {
    let Some(store) = store_for(s) else { return };
    match store.delete_action(id) {
        Ok(()) => {
            s.custom_actions.library.actions.retain(|a| a.id != id);
            s.custom_actions.settings.confirm_delete = None;
            s.custom_actions.settings.message = None;
            // Saving the open editor would bring the file back.
            let settings = &mut s.custom_actions.settings;
            if settings
                .editing
                .as_ref()
                .and_then(|e| e.original_id.as_deref())
                == Some(id)
            {
                settings.editing = None;
            }
            persist_order(s, &store);
        }
        Err(error) => {
            s.custom_actions.settings.message = Some((false, error.to_string()));
        }
    }
}

fn save_editor(s: &mut AppState) {
    let Some(editor) = s.custom_actions.settings.editing.as_ref() else {
        return;
    };
    let draft = editor.to_action();
    let issues = draft.validate();
    if !issues.is_empty() {
        s.custom_actions.settings.message = Some((false, issue_text(&issues[0])));
        return;
    }
    let Some(store) = store_for(s) else {
        s.custom_actions.settings.message = Some((false, t("settings.unavailable")));
        return;
    };
    match store.save_action(&draft) {
        Ok(saved) => {
            if let Some(existing) = s
                .custom_actions
                .library
                .actions
                .iter_mut()
                .find(|a| a.id == saved.id)
            {
                *existing = saved;
            } else {
                s.custom_actions.library.actions.push(saved);
            }
            s.custom_actions.settings.editing = None;
            s.custom_actions.settings.show_templates = false;
            s.custom_actions.settings.message = Some((true, t("settings.actions.saved")));
            persist_order(s, &store);
        }
        Err(error) => {
            s.custom_actions.settings.message = Some((false, error.to_string()));
        }
    }
}

// ---- Settings → Actions UI -----------------------------------------------------------

/// Build the Settings → Actions tab body.
pub(super) fn settings_body(s: &AppState, look: rune_settings::Look, p: &theme::Palette) -> El {
    let mut root = col().key("preferences/actions").w_full().gap(14.0);

    // Header / toolbar card: actions directory, Reload, New Action, From Template.
    let dir_text = s
        .paths
        .as_ref()
        .map(|paths| paths.actions_dir().display().to_string())
        .unwrap_or_else(|| t("settings.unavailable"));

    let mut header_card = look
        .group(&t("settings.tab.actions"))
        .key("actions-settings/header")
        .py(4.0);

    header_card = header_card.child(
        rune_settings::field()
            .key("actions-settings/intro")
            .py(4.0)
            .child(
                txt(t("settings.actions.description"), TYPE_SMALL, look.muted)
                    .wrap()
                    .min_w(0.0)
                    .grow(1.0),
            ),
    );

    header_card = header_card
        .child(rune_settings::divider(look.border))
        .child(
            rune_settings::field()
                .key("actions-settings/toolbar")
                .py(6.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(txt(t("settings.actions.folder"), TYPE_SMALL, look.muted))
                        .child(mono(dir_text, TYPE_MONO, look.text).truncate()),
                )
                .child(
                    look.small(&t("settings.actions.reload"), rune_settings::Tone::Soft)
                        .key("actions-settings/reload")
                        .on_press(|s: &mut AppState| reload_async(s)),
                )
                .child(
                    look.small(
                        &t("settings.actions.from_template"),
                        rune_settings::Tone::Soft,
                    )
                    .key("actions-settings/templates-toggle")
                    .on_press(|s: &mut AppState| {
                        s.custom_actions.settings.show_templates =
                            !s.custom_actions.settings.show_templates;
                        s.custom_actions.settings.confirm_delete = None;
                    }),
                )
                .child(
                    look.small(&t("settings.actions.new"), rune_settings::Tone::Soft)
                        .key("actions-settings/new")
                        .on_press(|s: &mut AppState| {
                            s.custom_actions.settings.editing =
                                Some(ActionEditorState::new_empty());
                            s.custom_actions.settings.show_templates = false;
                            s.custom_actions.settings.confirm_delete = None;
                            s.custom_actions.settings.message = None;
                        }),
                ),
        );

    if let Some((ok, message)) = &s.custom_actions.settings.message {
        let color = if *ok { p.success.ink() } else { p.danger.ink() };
        header_card = header_card
            .child(rune_settings::divider(look.border))
            .child(
                rune_settings::field()
                    .key("actions-settings/message")
                    .py(4.0)
                    .child(
                        txt(message.clone(), TYPE_SMALL, color)
                            .wrap()
                            .min_w(0.0)
                            .grow(1.0),
                    ),
            );
    }

    root = root.child(header_card);

    // Optional template picker card.
    if s.custom_actions.settings.show_templates {
        let mut tpl_card = look
            .group(&t("settings.actions.templates_title"))
            .key("actions-settings/templates")
            .py(4.0);
        for (idx, tpl) in TEMPLATES.iter().enumerate() {
            if idx > 0 {
                tpl_card = tpl_card.child(rune_settings::divider(look.border));
            }
            tpl_card = tpl_card.child(
                rune_settings::field()
                    .key(format!("actions-settings/tpl/{}", tpl.id))
                    .py(6.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(txt(template_name(tpl), TYPE_BODY_MEDIUM, look.text).truncate())
                            .child(mono(tpl.exec.to_owned(), TYPE_MONO, look.muted).truncate()),
                    )
                    .child(
                        look.small(
                            &t("settings.actions.use_template"),
                            rune_settings::Tone::Soft,
                        )
                        .key(format!("actions-settings/use-tpl/{}", tpl.id))
                        .on_press(move |s: &mut AppState| {
                            s.custom_actions.settings.editing =
                                Some(ActionEditorState::from_template(tpl));
                            s.custom_actions.settings.show_templates = false;
                            s.custom_actions.settings.message = None;
                        }),
                    ),
            );
        }
        root = root.child(tpl_card);
    }

    // Active editor card (create or edit) with live preview & validation.
    if let Some(editor) = &s.custom_actions.settings.editing {
        root = root.child(action_editor_card(
            editor,
            &s.custom_actions.checked,
            look,
            p,
        ));
    }

    // Action list card.
    root = root.child(action_list_card(s, look, p));
    root
}

fn action_editor_card(
    editor: &ActionEditorState,
    checked: &DependencyCache,
    look: rune_settings::Look,
    p: &theme::Palette,
) -> El {
    let is_edit = editor.original_id.is_some();
    let title = t(if is_edit {
        "settings.actions.edit_title"
    } else {
        "settings.actions.new_title"
    });

    let draft = editor.to_action();
    let issues = draft.validate();
    let missing_deps = checked.missing(&draft.dependencies);
    let preview = preview_command(&draft);

    let mut card = look.group(&title).key("actions-settings/editor").py(6.0);

    // Name
    card = card.child(
        look.row(
            &t("settings.actions.field.name"),
            look.input(
                rune::text_input(&editor.name, TYPE_BODY.rune())
                    .key("actions-editor/name")
                    .placeholder(t("settings.actions.template.convert-png"), look.muted)
                    .label(t("settings.actions.field.name"))
                    .on_edit(|s: &mut AppState| {
                        &mut s.custom_actions.settings.editing.as_mut().unwrap().name
                    }),
            )
            .w(320.0),
        ),
    );

    // Exec
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.exec"),
            look.input(
                rune::text_input(&editor.exec, TYPE_MONO.rune())
                    .key("actions-editor/exec")
                    .placeholder("magick %F %P/%e.png", look.muted)
                    .label(t("settings.actions.field.exec"))
                    .on_edit(|s: &mut AppState| {
                        &mut s.custom_actions.settings.editing.as_mut().unwrap().exec
                    }),
            )
            .w(320.0),
        ),
    );

    // Placeholder hint
    card = card.child(
        rune_settings::field()
            .key("actions-editor/placeholders")
            .py(2.0)
            .child(
                txt(
                    t("settings.actions.placeholders_hint"),
                    TYPE_SMALL,
                    look.muted,
                )
                .wrap()
                .min_w(0.0)
                .grow(1.0),
            ),
    );

    // Selection choice pills + optional exact count
    let mut sel_row = row().gap(4.0).center_y();
    for choice in SelectionChoice::ALL {
        let active = editor.selection_choice == choice;
        sel_row = sel_row.child(
            look.choice(&t(choice.label_key()), active)
                .key(format!("actions-editor/sel/{choice:?}"))
                .on_press(move |s: &mut AppState| {
                    if let Some(ed) = s.custom_actions.settings.editing.as_mut() {
                        ed.selection_choice = choice;
                    }
                }),
        );
    }
    if editor.selection_choice == SelectionChoice::Exact {
        sel_row = sel_row.child(
            look.input(
                rune::text_input(&editor.exact_count, TYPE_MONO.rune())
                    .key("actions-editor/exact")
                    .placeholder("2", look.muted)
                    .label(t("settings.actions.selection.exact"))
                    .on_edit(|s: &mut AppState| {
                        &mut s
                            .custom_actions
                            .settings
                            .editing
                            .as_mut()
                            .unwrap()
                            .exact_count
                    }),
            )
            .w(52.0),
        );
    }
    card = card
        .child(rune_settings::divider(look.border))
        .child(look.row(&t("settings.actions.field.selection"), sel_row));

    // Extensions
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.extensions"),
            look.input(
                rune::text_input(&editor.extensions, TYPE_MONO.rune())
                    .key("actions-editor/extensions")
                    .placeholder("png;jpg;dir;nodirs;any", look.muted)
                    .label(t("settings.actions.field.extensions"))
                    .on_edit(|s: &mut AppState| {
                        &mut s
                            .custom_actions
                            .settings
                            .editing
                            .as_mut()
                            .unwrap()
                            .extensions
                    }),
            )
            .w(320.0),
        ),
    );

    // Mimetypes
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.mimetypes"),
            look.input(
                rune::text_input(&editor.mimetypes, TYPE_MONO.rune())
                    .key("actions-editor/mimetypes")
                    .placeholder("image/*;application/pdf", look.muted)
                    .label(t("settings.actions.field.mimetypes"))
                    .on_edit(|s: &mut AppState| {
                        &mut s
                            .custom_actions
                            .settings
                            .editing
                            .as_mut()
                            .unwrap()
                            .mimetypes
                    }),
            )
            .w(320.0),
        ),
    );

    // Dependencies
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.dependencies"),
            look.input(
                rune::text_input(&editor.dependencies, TYPE_MONO.rune())
                    .key("actions-editor/dependencies")
                    .placeholder("ffmpeg;git;!other", look.muted)
                    .label(t("settings.actions.field.dependencies"))
                    .on_edit(|s: &mut AppState| {
                        &mut s
                            .custom_actions
                            .settings
                            .editing
                            .as_mut()
                            .unwrap()
                            .dependencies
                    }),
            )
            .w(320.0),
        ),
    );

    // Group & Icon
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.group"),
            look.input(
                rune::text_input(&editor.group, TYPE_BODY.rune())
                    .key("actions-editor/group")
                    .placeholder("Git", look.muted)
                    .label(t("settings.actions.field.group"))
                    .on_edit(|s: &mut AppState| {
                        &mut s.custom_actions.settings.editing.as_mut().unwrap().group
                    }),
            )
            .w(240.0),
        ),
    );

    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.actions.field.icon"),
            look.input(
                rune::text_input(&editor.icon, TYPE_BODY.rune())
                    .key("actions-editor/icon")
                    .placeholder("terminal", look.muted)
                    .label(t("settings.actions.field.icon"))
                    .on_edit(|s: &mut AppState| {
                        &mut s.custom_actions.settings.editing.as_mut().unwrap().icon
                    }),
            )
            .w(240.0),
        ),
    );

    // Terminal & Active toggles
    let term_title = t("settings.actions.field.terminal");
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &term_title,
            rune_settings::toggle(&term_title, editor.terminal, look)
                .key("actions-editor/terminal")
                .on_press(|s: &mut AppState| {
                    if let Some(ed) = s.custom_actions.settings.editing.as_mut() {
                        ed.terminal = !ed.terminal;
                    }
                }),
        ),
    );

    let active_title = t("settings.actions.field.active");
    card = card.child(rune_settings::divider(look.border)).child(
        look.row(
            &active_title,
            rune_settings::toggle(&active_title, editor.active, look)
                .key("actions-editor/active")
                .on_press(|s: &mut AppState| {
                    if let Some(ed) = s.custom_actions.settings.editing.as_mut() {
                        ed.active = !ed.active;
                    }
                }),
        ),
    );

    // Live preview box
    let mut preview_box = col()
        .key("actions-editor/preview")
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(6.0);
    preview_box = preview_box.child(txt(t("settings.actions.preview"), TYPE_SMALL, look.muted));

    // The reason a command cannot be shown is listed below with the other issues.
    let preview_line = match &preview.command {
        Ok(command) => command.display_line(),
        Err(_) => draft.exec.clone(),
    };
    preview_box = preview_box.child(
        col()
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(4.0)
            .radius(theme::RADIUS_SM)
            .fill(p.surface_inset.ink())
            .border(1.0, p.border_subtle.ink())
            .child(txt(preview.display_name, TYPE_SMALL, look.muted).truncate())
            .child(mono(preview_line, TYPE_MONO, look.text).wrap()),
    );

    for issue in &issues {
        preview_box = preview_box.child(txt(issue_text(issue), TYPE_SMALL, p.danger.ink()).wrap());
    }
    if !missing_deps.is_empty() {
        preview_box = preview_box.child(
            txt(
                t_args(
                    "settings.actions.missing_deps",
                    &[("deps", missing_deps.join(", "))],
                ),
                TYPE_SMALL,
                p.warning.ink(),
            )
            .wrap(),
        );
    }

    card = card
        .child(rune_settings::divider(look.border))
        .child(preview_box);

    // Save / Cancel buttons
    let can_save = issues.is_empty();
    let mut save_btn = look
        .small(&t("layouts.save"), rune_settings::Tone::Soft)
        .key("actions-editor/save")
        .on_press(|s: &mut AppState| save_editor(s));
    if !can_save {
        save_btn = save_btn
            .disabled(true)
            .focusable(false)
            .opacity(theme::OPACITY_MUTED);
    }

    card = card.child(rune_settings::divider(look.border)).child(
        rune_settings::field()
            .key("actions-editor/buttons")
            .py(6.0)
            .justify_end()
            .child(
                row()
                    .gap(8.0)
                    .child(
                        look.small(&t("common.cancel"), rune_settings::Tone::Quiet)
                            .key("actions-editor/cancel")
                            .on_press(|s: &mut AppState| {
                                s.custom_actions.settings.editing = None;
                                s.custom_actions.settings.message = None;
                            }),
                    )
                    .child(save_btn),
            ),
    );

    card
}

fn action_list_card(s: &AppState, look: rune_settings::Look, p: &theme::Palette) -> El {
    let actions = &s.custom_actions.library.actions;
    let mut card = look
        .group(&t("settings.actions.list_title"))
        .key("actions-settings/list")
        .py(4.0);

    if actions.is_empty() {
        return card.child(
            rune_settings::field()
                .key("actions-settings/empty")
                .py(10.0)
                .child(
                    txt(t("settings.actions.empty"), TYPE_BODY, look.muted)
                        .wrap()
                        .min_w(0.0)
                        .grow(1.0),
                ),
        );
    }

    let len = actions.len();
    for (idx, action) in actions.iter().enumerate() {
        if idx > 0 {
            card = card.child(rune_settings::divider(look.border));
        }
        let id = action.id.clone();
        let issues = action.validate();
        let missing_deps = s.custom_actions.checked.missing(&action.dependencies);

        let title_text = if action.name.trim().is_empty() {
            action.id.clone()
        } else {
            action.name.clone()
        };

        let mut meta = col().grow(1.0).min_w(0.0).gap(2.0);
        let mut top_line = row()
            .gap(6.0)
            .center_y()
            .child(txt(title_text.clone(), TYPE_BODY_MEDIUM, look.text).truncate());
        if action.is_kde_service_menu() {
            top_line =
                top_line.child(rune_settings::chip().fill(p.surface_hover.ink()).child(txt(
                    t("settings.actions.badge_kde"),
                    TYPE_SMALL,
                    look.muted,
                )));
        }
        if let Some(group) = action.group.as_deref().filter(|g| !g.is_empty()) {
            top_line =
                top_line.child(rune_settings::chip().fill(p.surface_hover.ink()).child(txt(
                    group.to_owned(),
                    TYPE_SMALL,
                    look.muted,
                )));
        }
        if action.terminal {
            top_line = top_line.child(rune_settings::chip().fill(p.surface_hover.ink()).child(
                txt(t("settings.actions.badge_terminal"), TYPE_SMALL, look.muted),
            ));
        }
        meta = meta.child(top_line);
        meta = meta.child(mono(action.exec.clone(), TYPE_MONO, look.muted).truncate());

        if let Some(issue) = issues.first() {
            meta = meta.child(txt(issue_text(issue), TYPE_SMALL, p.danger.ink()).truncate());
        } else if !missing_deps.is_empty() {
            meta = meta.child(
                txt(
                    t_args(
                        "settings.actions.missing_deps",
                        &[("deps", missing_deps.join(", "))],
                    ),
                    TYPE_SMALL,
                    p.warning.ink(),
                )
                .truncate(),
            );
        }

        let toggle_id = id.clone();
        let up_id = id.clone();
        let down_id = id.clone();
        let edit_action = action.clone();
        let delete_id = id.clone();
        let confirming = s.custom_actions.settings.confirm_delete.as_deref() == Some(id.as_str());
        let delete_label = t(if confirming {
            "settings.actions.delete_confirm"
        } else {
            "settings.actions.delete"
        });

        let mut up_btn = look
            .row_action(
                &t("settings.actions.move_up"),
                &crate::views::icons::CHEVRON_UP,
            )
            .key(format!("actions-settings/up/{id}"))
            .on_press(move |s: &mut AppState| move_action(s, &up_id, -1));
        if idx == 0 {
            up_btn = up_btn
                .disabled(true)
                .focusable(false)
                .opacity(theme::OPACITY_MUTED);
        }
        let mut down_btn = look
            .row_action(
                &t("settings.actions.move_down"),
                &crate::views::icons::CHEVRON_DOWN,
            )
            .key(format!("actions-settings/down/{id}"))
            .on_press(move |s: &mut AppState| move_action(s, &down_id, 1));
        if idx + 1 >= len {
            down_btn = down_btn
                .disabled(true)
                .focusable(false)
                .opacity(theme::OPACITY_MUTED);
        }

        let active_toggle = rune_settings::toggle(&title_text, action.active, look)
            .key(format!("actions-settings/toggle/{id}"))
            .on_press(move |s: &mut AppState| toggle_active(s, &toggle_id));

        let mut row_field = rune_settings::field()
            .key(format!("actions-settings/row/{id}"))
            .py(6.0)
            .child(active_toggle)
            .child(meta)
            .child(up_btn)
            .child(down_btn);
        if !action.is_kde_service_menu() {
            row_field = row_field
                .child(
                    look.row_action(&t("settings.actions.edit"), &crate::views::icons::RENAME)
                        .key(format!("actions-settings/edit/{id}"))
                        .on_press(move |s: &mut AppState| {
                            s.custom_actions.settings.editing =
                                Some(ActionEditorState::from_action(&edit_action, true));
                            s.custom_actions.settings.show_templates = false;
                            s.custom_actions.settings.confirm_delete = None;
                            s.custom_actions.settings.message = None;
                        }),
                )
                .child(
                    (if confirming {
                        look.small(&delete_label, rune_settings::Tone::Destroy)
                    } else {
                        look.row_action(&delete_label, &crate::views::icons::TRASH)
                    })
                    .key(format!("actions-settings/delete/{id}"))
                    .on_press(move |s: &mut AppState| {
                        if s.custom_actions.settings.confirm_delete.as_deref()
                            == Some(delete_id.as_str())
                        {
                            delete_action(s, &delete_id);
                        } else {
                            s.custom_actions.settings.confirm_delete = Some(delete_id.clone());
                        }
                    }),
                );
        }
        card = card.child(row_field);
    }

    card
}

/// Sample actions for the headless scenes: usual ones, one with a missing dependency and
/// one with an error, plus the editor open on a shell script.
pub(crate) fn scene(s: &mut AppState, editing: bool) {
    let sample = |text: &str, id: &str| parser::parse_action_str(text, id.into(), id.into());
    s.custom_actions.library.actions = vec![
        sample(
            "[Nemo Action]\nName=Count lines of %f\nExec=sh -c 'wc -l %F; read -r _'\nSelection=any\nTerminal=true\nIcon=terminal\n",
            "count.action",
        ),
        sample(
            "[Nemo Action]\nName=Publish %f\nExec=publish %U\nGroup=Web\nIcon=web\n",
            "publish.action",
        ),
        sample(
            "[Nemo Action]\nName=Convert\nExec=convert %F\nDependencies=no-such-program;\n",
            "convert.nemo_action",
        ),
        sample(
            "[Nemo Action]\nName=Broken\nExec=echo '%f\n",
            "broken.nemo_action",
        ),
    ];
    if editing {
        let action = &s.custom_actions.library.actions[0];
        s.custom_actions.settings.editing = Some(ActionEditorState::from_action(action, true));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::views::shell::keys::context_menu_model;
    use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};

    fn make_entry(id: u32, path: PathBuf, kind: EntryKind) -> FileEntry {
        FileEntry {
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&path)).1,
            kind,
            size: Some(128),
            modified: None,
            mime: None,
            icon: Default::default(),
            hidden: false,
            readonly: false,
            meta: MetaState::Ready,
            extra: None,
        }
    }

    fn state_with_dir(dir: &std::path::Path) -> AppState {
        let mut s = AppState::default();
        s.workspace.open_tab(dir, ViewMode::Details);
        s.sync_shell();
        s
    }

    /// List `path` in the active pane and select it.
    fn select(s: &mut AppState, path: PathBuf) {
        let entry = make_entry(1, path, EntryKind::File);
        s.files_pane_mut().set_entries(vec![entry]);
        let (files, entries) = s.split_mut();
        files.selection.select_all(entries);
    }

    #[test]
    fn context_menu_places_custom_actions_and_groups_above_properties() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.png");
        std::fs::write(&file, b"png").unwrap();

        let mut s = state_with_dir(dir.path());
        let mut bg = CustomAction::new_draft();
        bg.id = "bg.action".into();
        bg.name = "Bg in %p".into();
        bg.exec = "echo %P".into();
        bg.selection = SelectionRule::None;

        let mut single = CustomAction::new_draft();
        single.id = "single.action".into();
        single.name = "Inspect %f".into();
        single.exec = "echo %F".into();
        single.selection = SelectionRule::Single;
        single.group = Some("Tools".into());

        s.custom_actions.library.actions = vec![bg, single];

        // Empty selection (background menu): bg action appears right above Properties.
        let bg_menu = context_menu_model(&s);
        let prop_idx = bg_menu
            .items
            .iter()
            .position(|i| i.key == "properties")
            .expect("properties entry");
        let bg_idx = bg_menu
            .items
            .iter()
            .position(|i| i.key == "custom-action/bg.action")
            .expect("background custom action");
        assert!(bg_idx < prop_idx);
        assert!(
            !bg_menu
                .items
                .iter()
                .any(|i| i.key.starts_with("custom-action-group"))
        );

        // With one file selected: grouped submenu appears above Properties.
        select(&mut s, file);

        let file_menu = context_menu_model(&s);
        let prop_idx = file_menu
            .items
            .iter()
            .position(|i| i.key == "properties")
            .expect("properties entry");
        let grp_idx = file_menu
            .items
            .iter()
            .position(|i| i.label == "Tools")
            .expect("Tools submenu");
        assert!(grp_idx < prop_idx);
        let submenu = file_menu.items[grp_idx]
            .submenu
            .as_ref()
            .expect("group submenu");
        assert_eq!(submenu.items.len(), 1);
        assert_eq!(submenu.items[0].label, "Inspect photo.png");
    }

    #[test]
    fn custom_actions_are_hidden_in_trash_and_virtual_views() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state_with_dir(dir.path());
        let mut bg = CustomAction::new_draft();
        bg.id = "bg.action".into();
        bg.name = "Bg".into();
        bg.exec = "echo %P".into();
        bg.selection = SelectionRule::None;
        s.custom_actions.library.actions = vec![bg];

        assert!(!menu_entries(&s).is_empty());

        s.trash.open = true;
        assert!(menu_entries(&s).is_empty());
        s.trash.open = false;

        s.bookmarks.active = true;
        assert!(menu_entries(&s).is_empty());
        s.bookmarks.active = false;
    }

    fn state_with_paths(dir: &std::path::Path) -> AppState {
        let mut s = state_with_dir(dir);
        let paths = cajonera_core::config::Paths::with_roots(dir, dir, dir);
        s.paths = Some(paths.with_data_dir(dir.join("data")));
        s.custom_actions.service_menu_dirs = Some(Vec::new());
        s
    }

    #[test]
    fn settings_create_toggle_reorder_edit_and_delete_actions() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state_with_paths(dir.path());
        let store = store_for(&s).unwrap();

        for template in &TEMPLATES[..2] {
            s.custom_actions.settings.editing = Some(ActionEditorState::from_template(template));
            save_editor(&mut s);
            assert!(s.custom_actions.settings.editing.is_none());
        }
        let ids = |library: &ActionLibrary| -> Vec<String> {
            library.actions.iter().map(|a| a.id.clone()).collect()
        };
        let created = ids(&s.custom_actions.library);
        assert_eq!(created.len(), 2);

        move_action(&mut s, &created[1], -1);
        assert_eq!(ids(&store.load()), [created[1].clone(), created[0].clone()]);

        toggle_active(&mut s, &created[0]);
        assert!(!store.load().find(&created[0]).unwrap().active);

        // An action with an unclosed quote is not saved.
        let action = s.custom_actions.library.find(&created[0]).cloned().unwrap();
        let mut editor = ActionEditorState::from_action(&action, true);
        editor.exec = rune::TextEdit::new("echo 'open");
        s.custom_actions.settings.editing = Some(editor);
        save_editor(&mut s);
        assert!(s.custom_actions.settings.editing.is_some());
        assert_eq!(store.load().find(&created[0]).unwrap().exec, action.exec);

        // Deleting it closes its editor.
        delete_action(&mut s, &created[0]);
        assert!(s.custom_actions.settings.editing.is_none());
        assert_eq!(ids(&store.load()), [created[1].clone()]);
    }

    #[test]
    fn a_failed_action_shows_its_exit_code_and_first_error_line() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state_with_paths(dir.path());
        let mut action = CustomAction::new_draft();
        action.id = "fail.action".into();
        action.name = "Fail".into();
        action.selection = SelectionRule::None;
        action.exec = if cfg!(windows) {
            r#"cmd /C "echo first line 1>&2 & exit 7""#.into()
        } else {
            "sh -c 'echo first line >&2; exit 7'".into()
        };
        s.custom_actions.library.actions = vec![action];
        run(&mut s, "fail.action");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !s.custom_actions.running.is_empty() && Instant::now() < deadline {
            poll(&mut s);
            std::thread::sleep(Duration::from_millis(20));
        }
        let shown = s.toasts.join("\n");
        assert!(
            shown.contains('7') && shown.contains("first line"),
            "{shown}"
        );
    }

    #[test]
    fn every_template_has_a_name_and_a_valid_command() {
        for template in TEMPLATES {
            assert_ne!(template_name(template), template.id);
            let action = ActionEditorState::from_template(template).to_action();
            assert_eq!(action.validate(), [], "{}", template.id);
        }
    }

    #[test]
    fn kde_service_menu_appears_in_context_menu_and_toggles_without_editing_desktop_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("archive.zip");
        std::fs::write(&file, b"zip").unwrap();
        let kde_dir = dir.path().join("kio-servicemenus");
        std::fs::create_dir_all(&kde_dir).unwrap();
        let desktop_path = kde_dir.join("extract.desktop");
        let desktop_text = "[Desktop Entry]\nType=Service\nX-KDE-ServiceTypes=KonqPopupMenu/Plugin\nMimeType=application/zip;\nX-KDE-Submenu=Archive\nActions=here;\n\n[Desktop Action here]\nName=Extract here\nExec=echo %f\n";
        std::fs::write(&desktop_path, desktop_text).unwrap();

        let mut s = state_with_paths(dir.path());
        s.custom_actions.service_menu_dirs = Some(vec![kde_dir.clone()]);
        s.custom_actions.library = store_for(&s).unwrap().load();
        select(&mut s, file);

        let menu = context_menu_model(&s);
        let grp_idx = menu
            .items
            .iter()
            .position(|i| i.label == "Archive")
            .expect("KDE submenu");
        let submenu = menu.items[grp_idx].submenu.as_ref().expect("submenu");
        assert_eq!(submenu.items.len(), 1);
        assert_eq!(submenu.items[0].label, "Extract here");
        assert_eq!(
            submenu.items[0].arg.as_deref(),
            Some("kde:extract.desktop#here")
        );

        toggle_active(&mut s, "kde:extract.desktop#here");
        assert!(
            !s.custom_actions
                .library
                .find("kde:extract.desktop#here")
                .unwrap()
                .active
        );
        assert_eq!(
            std::fs::read_to_string(&desktop_path).unwrap(),
            desktop_text
        );
        assert!(menu_entries(&s).is_empty());

        // Folder KDE service menus appear on empty-folder background context menus.
        let dir_desktop = kde_dir.join("open-folder.desktop");
        std::fs::write(
            &dir_desktop,
            "[Desktop Entry]\nType=Service\nMimeType=inode/directory;\nActions=open;\n\n[Desktop Action open]\nName=Inspect folder\nExec=echo %f\n",
        )
        .unwrap();
        s.custom_actions.library = store_for(&s).unwrap().load();
        s.files_pane_mut().files_mut().selection.clear();
        let bg_entries = menu_entries(&s);
        assert!(
            bg_entries.iter().any(|item| item.label == "Inspect folder"),
            "expected folder KDE menu on empty background, got: {bg_entries:?}"
        );
    }
}
