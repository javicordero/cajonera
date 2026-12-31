//! File-picker mode (`--pick file|files|dir|save --out <path> [initial]`).
//!
//! Runs a dedicated Cajonera window without reading or writing the user's saved session
//! or configuration. On confirm, writes the chosen path(s) one per line to `--out` and
//! exits cleanly; on cancel (Escape, Cancel button, or window close), leaves `--out`
//! empty and exits cleanly.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use cajonera_core::EntryKind;
use cajonera_core::picker::{PickerDirs, PickerDirsStore};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, row};

use crate::i18n::{t, t_args};
use crate::state::{AppState, Startup};
use crate::theme::{self, TYPE_BODY, TYPE_SMALL};
use crate::views::files::FilesHost as _;
use crate::views::{Ink as _, txt};

pub const SAVE_NAME_KEY: &str = "picker/save-name";

/// Which kind of selection the picker window is asking the user for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerMode {
    File,
    Files,
    Dir,
    Save,
}

impl PickerMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "file" => Some(Self::File),
            "files" => Some(Self::Files),
            "dir" => Some(Self::Dir),
            "save" => Some(Self::Save),
            _ => None,
        }
    }

    pub fn action_label(self) -> String {
        match self {
            Self::File | Self::Files => t("picker.action.open"),
            Self::Dir => t("picker.action.choose"),
            Self::Save => t("picker.action.save"),
        }
    }

    pub fn window_title(self) -> String {
        match self {
            Self::File => t("picker.title.file"),
            Self::Files => t("picker.title.files"),
            Self::Dir => t("picker.title.dir"),
            Self::Save => t("picker.title.save"),
        }
    }
}

/// Parsed CLI request for `--pick` mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub out: PathBuf,
    pub initial: Option<PathBuf>,
}

/// Resolved starting location, with the suggested save name or the file to select.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedInitial {
    pub dir: PathBuf,
    pub save_name: String,
    pub select: Option<PathBuf>,
}

/// Parse `--pick file|files|dir|save --out <path> [initial]` from process arguments.
///
/// Returns `Ok(None)` when neither `--pick` nor `--out` is present so normal explorer
/// launch proceeds unchanged.
pub fn parse_args(
    args: impl IntoIterator<Item = OsString>,
) -> Result<Option<PickerRequest>, String> {
    let mut mode: Option<PickerMode> = None;
    let mut out: Option<PathBuf> = None;
    let mut initial: Option<PathBuf> = None;
    let mut saw_picker_flag = false;
    let mut positional_only = false;

    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        if !positional_only && let Some(raw) = arg.to_str() {
            if raw.starts_with("-psn_") || raw.starts_with("--renderer=") {
                continue;
            }
            if raw == "--renderer" {
                let _ = iter.next();
                continue;
            }
            if raw == "--" {
                positional_only = true;
                continue;
            }
            if raw == "--pick" {
                saw_picker_flag = true;
                let value = iter.next().ok_or_else(|| {
                    "missing value for --pick (expected file|files|dir|save)".to_owned()
                })?;
                let text = value
                    .to_str()
                    .ok_or_else(|| "invalid UTF-8 value for --pick".to_owned())?;
                mode = Some(PickerMode::parse(text).ok_or_else(|| {
                    format!("invalid --pick mode '{text}' (expected file, files, dir, or save)")
                })?);
                continue;
            }
            if let Some(rest) = raw.strip_prefix("--pick=") {
                saw_picker_flag = true;
                mode = Some(PickerMode::parse(rest).ok_or_else(|| {
                    format!("invalid --pick mode '{rest}' (expected file, files, dir, or save)")
                })?);
                continue;
            }
            if raw == "--out" {
                saw_picker_flag = true;
                let value = iter
                    .next()
                    .ok_or_else(|| "missing value for --out".to_owned())?;
                if value.is_empty() {
                    return Err("--out path must not be empty".to_owned());
                }
                out = Some(PathBuf::from(value));
                continue;
            }
            if let Some(rest) = raw.strip_prefix("--out=") {
                saw_picker_flag = true;
                if rest.is_empty() {
                    return Err("--out path must not be empty".to_owned());
                }
                out = Some(PathBuf::from(rest));
                continue;
            }
            if raw.starts_with('-') {
                // Leave unrelated flags (e.g. Rune flags) alone when not in picker mode.
                if saw_picker_flag {
                    return Err(format!("unknown option '{raw}' in --pick mode"));
                }
                continue;
            }
        }
        if initial.is_none() {
            initial = Some(PathBuf::from(arg));
        } else if saw_picker_flag {
            return Err("unexpected extra positional argument in --pick mode".to_owned());
        }
    }

    if !saw_picker_flag {
        return Ok(None);
    }

    let mode = mode.ok_or_else(|| "--out requires --pick file|files|dir|save".to_owned())?;
    let out = out.ok_or_else(|| "--pick requires --out <path>".to_owned())?;
    Ok(Some(PickerRequest { mode, out, initial }))
}

/// Resolve the starting folder and suggested save filename from the CLI argument and
/// persisted per-extension directories (`picker-dirs.json`).
pub fn resolve_initial(
    request: &PickerRequest,
    picker_dirs: &PickerDirs,
    home: &Path,
    cwd: &Path,
) -> ResolvedInitial {
    let fallback_dir = if home.is_dir() {
        home.to_path_buf()
    } else {
        cwd.to_path_buf()
    };
    let Some(raw) = &request.initial else {
        return ResolvedInitial {
            dir: fallback_dir,
            ..ResolvedInitial::default()
        };
    };

    if request.mode == PickerMode::Save {
        let is_plain_name = !raw.is_absolute()
            && raw.components().count() == 1
            && matches!(raw.components().next(), Some(Component::Normal(_)))
            && !cwd.join(raw).is_dir();
        if is_plain_name {
            let save_name = raw.to_string_lossy().into_owned();
            let dir = picker_dirs
                .existing_dir_for_name(&save_name)
                .unwrap_or(fallback_dir);
            return ResolvedInitial {
                dir,
                save_name,
                select: None,
            };
        }

        let resolved = if raw.is_absolute() {
            raw.clone()
        } else {
            cwd.join(raw)
        };
        if resolved.is_dir() {
            return ResolvedInitial {
                dir: resolved,
                ..ResolvedInitial::default()
            };
        }
        let save_name = resolved
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(parent) = resolved.parent().filter(|p| p.is_dir()) {
            return ResolvedInitial {
                dir: parent.to_path_buf(),
                save_name,
                select: None,
            };
        }
        let dir = picker_dirs
            .existing_dir_for_name(&save_name)
            .unwrap_or(fallback_dir);
        return ResolvedInitial {
            dir,
            save_name,
            select: None,
        };
    }

    let resolved = if raw.is_absolute() {
        raw.clone()
    } else {
        cwd.join(raw)
    };
    if resolved.is_dir() {
        return ResolvedInitial {
            dir: resolved,
            ..ResolvedInitial::default()
        };
    }
    if let Some(parent) = resolved.parent().filter(|p| p.is_dir()) {
        return ResolvedInitial {
            dir: parent.to_path_buf(),
            select: resolved.is_file().then(|| resolved.clone()),
            ..ResolvedInitial::default()
        };
    }
    ResolvedInitial {
        dir: fallback_dir,
        ..ResolvedInitial::default()
    }
}

/// What a worker found at the chosen paths, waiting for the UI to act on it.
struct Check {
    activated: bool,
    paths: Vec<(PathBuf, Found)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Dir,
    File,
    Missing,
}

/// Live UI state for a picker window.
pub struct PickerState {
    pub request: PickerRequest,
    pub save_name: TextEdit,
    /// The listed file the save name came from, while it stays selected.
    synced_selection: Option<PathBuf>,
    /// File named on the command line, selected once its folder is listed.
    pub initial_select: Option<PathBuf>,
    pub picker_dirs_path: Option<PathBuf>,
    check: Option<rune::task::Reply<Check>>,
    finished: bool,
    focused: bool,
}

impl PickerState {
    pub fn new(request: PickerRequest) -> Self {
        Self {
            request,
            save_name: TextEdit::default(),
            synced_selection: None,
            initial_select: None,
            picker_dirs_path: None,
            check: None,
            finished: false,
            focused: false,
        }
    }

    pub fn mode(&self) -> PickerMode {
        self.request.mode
    }

    /// Fill the name field with the part before the extension selected.
    pub fn suggest_name(&mut self, name: String) {
        let stem = Path::new(&name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map_or(name.len(), str::len);
        self.save_name = TextEdit::new(name);
        self.save_name.set_selection(0, stem);
    }

    /// Write selected paths (one per line) to `--out` and persist extension dir on save.
    ///
    /// Runs on the UI thread on purpose: it is a few bytes to a file the caller made, and
    /// the window closes right after, so nothing may still be in flight.
    pub fn write_result(&mut self, paths: &[PathBuf]) -> io::Result<()> {
        fs::write(&self.request.out, encode_paths(paths)?)?;
        self.finished = true;
        if self.request.mode == PickerMode::Save
            && let Some(saved) = paths.first()
            && let Some(store_path) = &self.picker_dirs_path
        {
            // Read again: another picker may have saved since this one opened.
            let store = PickerDirsStore::new(store_path);
            let mut dirs = store.load();
            if dirs.record_saved_path(saved)
                && let Err(error) = store.save(&dirs)
            {
                eprintln!("cajonera: could not remember the save folder: {error}");
            }
        }
        Ok(())
    }

    /// Leave `--out` empty on cancel or window close.
    pub fn write_cancelled(&mut self) {
        if self.finished {
            return;
        }
        if let Err(error) = fs::write(&self.request.out, b"") {
            eprintln!("cajonera: could not empty the --out file: {error}");
        }
        self.finished = true;
    }
}

/// Create or empty `--out` before the window opens, so a caller never reads a stale
/// choice and an unwritable path fails at once.
pub fn prepare_out(out: &Path) -> io::Result<()> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::write(out, b"")
}

/// One path per line, byte for byte. A path the format cannot carry is an error: the
/// caller would otherwise read or write the wrong file.
fn encode_paths(paths: &[PathBuf]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    for path in paths {
        #[cfg(unix)]
        let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
        #[cfg(not(unix))]
        let bytes = path
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "path is not Unicode"))?
            .as_bytes();
        if bytes.contains(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path contains a line break",
            ));
        }
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    Ok(out)
}

/// Focus the name field, follow the selection in `Save` mode without ever clearing the
/// typed name, and act on a finished check.
pub fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    let Some(picker) = s.picker.as_mut() else {
        return false;
    };
    let checked = picker.check.as_mut().and_then(|check| check.take());
    if checked.is_some() {
        picker.check = None;
    }
    if !picker.focused && s.startup == Startup::Ready {
        picker.focused = true;
        if picker.mode() == PickerMode::Save {
            tx.focus_when_shown(SAVE_NAME_KEY, true);
        }
    }
    let mut changed = select_initial(s);
    changed |= sync_name(s);
    if let Some(result) = checked {
        match result {
            Ok(check) => settle(s, check),
            Err(error) => write_failed(s, error.to_string()),
        }
        changed = true;
    }
    changed
}

fn select_initial(s: &mut AppState) -> bool {
    let Some(path) = s.picker.as_ref().and_then(|p| p.initial_select.clone()) else {
        return false;
    };
    let away = s.active_folder() != path.parent();
    let listed = !away
        && s.files_pane()
            .is_some_and(|files| files.entries().iter().any(|entry| entry.path() == path));
    if !away && !listed {
        return false;
    }
    if let Some(picker) = s.picker.as_mut() {
        picker.initial_select = None;
    }
    if listed
        && let Some(pane) = s.active_pane_id()
        && let Some(files) = s.files.get_mut(&pane)
    {
        files.files_mut().selection.select_only(&path);
    }
    listed
}

fn sync_name(s: &mut AppState) -> bool {
    if s.picker.as_ref().map(PickerState::mode) != Some(PickerMode::Save) {
        return false;
    }
    let selected = match s.selection_in_order().as_slice() {
        [path] if s.entry_kind(path) == Some(EntryKind::File) => Some(path.clone()),
        _ => None,
    };
    let Some(picker) = s.picker.as_mut() else {
        return false;
    };
    if picker.synced_selection == selected {
        return false;
    }
    let name = selected.as_deref().and_then(file_name);
    picker.synced_selection = selected;
    match name {
        Some(name) if picker.save_name.text != name => {
            picker.suggest_name(name);
            true
        }
        _ => false,
    }
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

/// Selected paths eligible for confirmation in the current picker mode.
///
/// Links are offered in every mode; [`confirm`] finds out where they lead.
pub fn current_selection(s: &AppState) -> Vec<PathBuf> {
    let Some(picker) = &s.picker else {
        return Vec::new();
    };
    let selected = |wanted: fn(EntryKind) -> bool| -> Vec<PathBuf> {
        s.selection_in_order()
            .into_iter()
            .filter(|path| s.entry_kind(path).is_some_and(wanted))
            .collect()
    };
    let folder = || s.active_folder().map(Path::to_path_buf);
    match picker.mode() {
        PickerMode::File => selected(|kind| !kind.is_dir())
            .into_iter()
            .take(1)
            .collect(),
        PickerMode::Files => selected(|kind| !kind.is_dir()),
        PickerMode::Dir => selected(|kind| matches!(kind, EntryKind::Dir | EntryKind::Symlink))
            .into_iter()
            .next()
            .or_else(folder)
            .into_iter()
            .collect(),
        PickerMode::Save => {
            let name = picker.save_name.text.trim();
            // A search result keeps its own folder, not the one being searched.
            if let Some(path) = &picker.synced_selection
                && file_name(path).as_deref() == Some(picker.save_name.text.as_str())
            {
                return vec![path.clone()];
            }
            if !valid_save_name(name) {
                return Vec::new();
            }
            folder().map(|dir| dir.join(name)).into_iter().collect()
        }
    }
}

fn valid_save_name(name: &str) -> bool {
    !name.contains(['\\', '\n']) && cajonera_core::fsops::validate_name(name.as_ref()).is_ok()
}

/// Whether the primary confirm button should be enabled right now.
pub fn can_confirm(s: &AppState) -> bool {
    !current_selection(s).is_empty()
}

/// Handle double-click / Enter on a non-directory entry in picker mode.
pub fn activate_file(s: &mut AppState, path: PathBuf) -> bool {
    let Some(picker) = s.picker.as_mut() else {
        return false;
    };
    let paths = match picker.mode() {
        // Enter with several files selected takes them all.
        PickerMode::Files => {
            let selected = current_selection(s);
            if selected.contains(&path) {
                selected
            } else {
                vec![path]
            }
        }
        PickerMode::Save => {
            if let Some(name) = file_name(&path) {
                picker.suggest_name(name);
            }
            vec![path]
        }
        PickerMode::File | PickerMode::Dir => vec![path],
    };
    start_check(s, paths, true);
    true
}

/// Confirm the current picker choice. A worker looks at the paths first: a folder is
/// opened instead of returned, and an existing file in `Save` mode asks for confirmation.
pub fn confirm(s: &mut AppState) {
    let paths = current_selection(s);
    if !paths.is_empty() {
        start_check(s, paths, false);
    }
}

fn start_check(s: &mut AppState, paths: Vec<PathBuf>, activated: bool) {
    let wake = s.wake.clone();
    let Some(picker) = s.picker.as_mut() else {
        return;
    };
    if picker.finished || picker.check.is_some() {
        return;
    }
    let job = rune::task::spawn_reply("picker-check", wake, move || Check {
        activated,
        paths: paths
            .into_iter()
            .map(|path| {
                let found = match fs::metadata(&path) {
                    Ok(meta) if meta.is_dir() => Found::Dir,
                    Ok(_) => Found::File,
                    // Present but unreadable, or a link to nowhere: it would be replaced.
                    Err(_) if fs::symlink_metadata(&path).is_ok() => Found::File,
                    Err(_) => Found::Missing,
                };
                (path, found)
            })
            .collect(),
    });
    match job {
        Ok(job) => picker.check = Some(job),
        Err(error) => write_failed(s, error.to_string()),
    }
}

fn settle(s: &mut AppState, check: Check) {
    let Some(mode) = s.picker.as_ref().map(PickerState::mode) else {
        return;
    };
    let Some((first, found)) = check.paths.first().cloned() else {
        return;
    };
    match (mode, found) {
        (PickerMode::Dir, Found::Dir) if !check.activated => finish_with(s, &[first]),
        (PickerMode::Dir, Found::File | Found::Missing) => {}
        (_, Found::Dir) if check.paths.len() == 1 => {
            if let Some(pane) = s.active_pane_id() {
                s.open_path(pane, first, true);
            }
        }
        (PickerMode::Save, Found::File) => {
            let name = file_name(&first).unwrap_or_default();
            s.shell.overlays.confirm = Some(crate::views::shell::ConfirmDialog {
                title: t("picker.overwrite.title"),
                message: t_args("picker.overwrite.message", &[("name", name)]),
                confirm: t("picker.overwrite.confirm"),
                action: crate::views::shell::ConfirmCmd::PickerOverwrite,
                targets: vec![first],
                arg: None,
                admin_request: None,
            });
        }
        _ => {
            let files: Vec<PathBuf> = check
                .paths
                .into_iter()
                .filter(|(_, found)| *found != Found::Dir)
                .map(|(path, _)| path)
                .collect();
            if !files.is_empty() {
                finish_with(s, &files);
            }
        }
    }
}

/// Commit a confirmed overwrite target in `Save` mode.
pub fn confirm_overwrite(s: &mut AppState, target: PathBuf) {
    finish_with(s, &[target]);
}

/// Cancel the picker, leave `--out` empty, and close the window cleanly.
pub fn cancel(s: &mut AppState) {
    if busy(s) {
        return;
    }
    if let Some(picker) = s.picker.as_mut() {
        picker.write_cancelled();
    }
    if let Some(window) = &s.window {
        window.close();
    }
}

/// A running operation keeps the window open, so the picker must not be settled yet.
fn busy(s: &mut AppState) -> bool {
    let busy = !s.ops.is_empty();
    if busy {
        s.push_toast(cajonera_core::ToastLevel::Warning, t("undo.busy"));
    }
    busy
}

fn finish_with(s: &mut AppState, paths: &[PathBuf]) {
    if busy(s) {
        return;
    }
    match s.picker.as_mut().map(|picker| picker.write_result(paths)) {
        Some(Ok(())) => {
            if let Some(window) = &s.window {
                window.close();
            }
        }
        Some(Err(error)) => write_failed(s, error.to_string()),
        None => {}
    }
}

fn write_failed(s: &mut AppState, error: String) {
    s.push_toast(
        cajonera_core::ToastLevel::Error,
        t_args("picker.write_failed", &[("error", error)]),
    );
}

/// Bottom confirmation bar rendered in picker mode above the status bar.
pub fn bottom_bar(s: &AppState, appearance: theme::Appearance) -> El {
    let Some(picker) = &s.picker else {
        return row();
    };
    let p = appearance.palette();
    let enabled = can_confirm(s);
    let action_label = picker.mode().action_label();

    let mut bar = row()
        .key("picker/bar")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle.ink());

    if picker.mode() == PickerMode::Save {
        let label = txt(t("picker.save_name"), TYPE_SMALL, p.text_secondary.ink()).shrink();
        let input = rune::text_input(&picker.save_name, TYPE_BODY.rune())
            .key(SAVE_NAME_KEY)
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .h(22.0)
            .pt(2.0)
            .color(p.text_primary.ink())
            .placeholder(t("picker.save_name_placeholder"), p.text_muted.ink())
            .autofocus()
            .label(t("picker.save_name"))
            .focus_ring(1.0, 1.0, p.focus_ring.ink())
            .on_edit_opt(|s: &mut AppState| Some(&mut s.picker.as_mut()?.save_name))
            .on_submit(|s: &mut AppState, _: &mut Tx| confirm(s))
            .on_key_preview(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                if ev.key == Key::Escape {
                    crate::views::shell::picker_escape(s, tx);
                    true
                } else {
                    false
                }
            });
        let input_box = row()
            .key("picker/save-name/container")
            .grow(1.0)
            .min_w(160.0)
            .h(32.0)
            .px(10.0)
            .center_y()
            .radius(theme::RADIUS_MD)
            .fill(p.bg.ink())
            .border(1.0, p.border.ink())
            .child(input);
        bar = bar.child(label).child(input_box);
    } else {
        let summary = selection_summary(s, picker.mode());
        bar = bar.child(
            txt(summary, TYPE_SMALL, p.text_secondary.ink())
                .key("picker/summary")
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    }

    let cancel_btn = row()
        .key("picker/cancel")
        .h(32.0)
        .px(14.0)
        .center()
        .radius(theme::RADIUS_MD)
        .fill(p.surface_hover.ink())
        .hover_fill(p.surface_active.ink())
        .press_fill(p.surface_active.ink())
        .border(1.0, p.border.ink())
        .focusable(true)
        .role("button")
        .label(t("common.cancel"))
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, _: &mut Tx| cancel(s))
        .child(txt(t("common.cancel"), TYPE_BODY, p.text_primary.ink()));

    let mut confirm_btn = row()
        .key("picker/confirm")
        .h(32.0)
        .px(16.0)
        .center()
        .radius(theme::RADIUS_MD)
        .role("button")
        .label(action_label.clone());
    if enabled {
        confirm_btn = confirm_btn
            .fill(p.accent.ink())
            .hover_fill(p.accent.ink().alpha(0.9))
            .press_fill(p.accent.ink().alpha(0.8))
            .focusable(true)
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, _: &mut Tx| confirm(s))
            .child(txt(action_label, TYPE_BODY, p.bg.ink()));
    } else {
        confirm_btn = confirm_btn
            .fill(p.surface_hover.ink())
            .border(1.0, p.border_subtle.ink())
            .disabled(true)
            .focusable(false)
            .opacity(theme::OPACITY_MUTED)
            .child(txt(action_label, TYPE_BODY, p.text_muted.ink()));
    }

    col()
        .w_full()
        .shrink()
        .child(bar.child(cancel_btn).child(confirm_btn))
}

fn selection_summary(s: &AppState, mode: PickerMode) -> String {
    let chosen = current_selection(s);
    match (mode, chosen.as_slice()) {
        (PickerMode::Dir, [path]) => path.display().to_string(),
        (_, [path]) => file_name(path).unwrap_or_else(|| path.display().to_string()),
        (PickerMode::Files, [_, _, ..]) => t_args(
            "picker.selected_count",
            &[("count", chosen.len().to_string())],
        ),
        (PickerMode::File, _) => t("picker.hint.file"),
        (PickerMode::Files, _) => t("picker.hint.files"),
        (PickerMode::Dir, _) => t("picker.hint.dir"),
        (PickerMode::Save, _) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn normal_launch_without_picker_flags_returns_none() {
        assert_eq!(parse_args(args(&["cajonera"])).unwrap(), None);
        assert_eq!(parse_args(args(&["cajonera", "/tmp"])).unwrap(), None);
        assert_eq!(
            parse_args(args(&["cajonera", "-psn_0_12345", "/tmp"])).unwrap(),
            None
        );
    }

    #[test]
    fn parses_all_picker_modes_and_initial_path() {
        let req = parse_args(args(&[
            "cajonera",
            "--pick",
            "save",
            "--out",
            "/tmp/out.txt",
            "report.pdf",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(req.mode, PickerMode::Save);
        assert_eq!(req.out, PathBuf::from("/tmp/out.txt"));
        assert_eq!(req.initial, Some(PathBuf::from("report.pdf")));

        let req_eq = parse_args(args(&[
            "cajonera",
            "--pick=files",
            "--out=/tmp/list.txt",
            "/home/user/docs",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(req_eq.mode, PickerMode::Files);
        assert_eq!(req_eq.out, PathBuf::from("/tmp/list.txt"));
        assert_eq!(req_eq.initial, Some(PathBuf::from("/home/user/docs")));

        for (raw, expected) in [
            ("file", PickerMode::File),
            ("files", PickerMode::Files),
            ("dir", PickerMode::Dir),
            ("save", PickerMode::Save),
        ] {
            let parsed = parse_args(args(&["cajonera", "--pick", raw, "--out", "/tmp/o"]))
                .unwrap()
                .unwrap();
            assert_eq!(parsed.mode, expected);
        }
    }

    #[test]
    fn rejects_invalid_or_incomplete_picker_cli() {
        assert!(parse_args(args(&["cajonera", "--pick", "file"])).is_err());
        assert!(parse_args(args(&["cajonera", "--out", "/tmp/o"])).is_err());
        assert!(parse_args(args(&["cajonera", "--pick", "bogus", "--out", "/tmp/o"])).is_err());
        assert!(parse_args(args(&["cajonera", "--pick", "file", "--out"])).is_err());
    }

    #[test]
    fn save_mode_uses_last_dir_for_extension_when_initial_has_no_folder() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let pdfs = temp.path().join("pdfs");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&pdfs).unwrap();

        let mut dirs = PickerDirs::default();
        dirs.record_extension("pdf", &pdfs);

        let req = PickerRequest {
            mode: PickerMode::Save,
            out: temp.path().join("out.txt"),
            initial: Some(PathBuf::from("invoice.PDF")),
        };
        let resolved = resolve_initial(&req, &dirs, &home, &home);
        assert_eq!(resolved.dir, pdfs);
        assert_eq!(resolved.save_name, "invoice.PDF");

        // Explicit folder overrides remembered extension directory.
        let explicit = PickerRequest {
            mode: PickerMode::Save,
            out: temp.path().join("out.txt"),
            initial: Some(home.join("explicit.pdf")),
        };
        let resolved_explicit = resolve_initial(&explicit, &dirs, &home, &home);
        assert_eq!(resolved_explicit.dir, home);
        assert_eq!(resolved_explicit.save_name, "explicit.pdf");
    }

    #[test]
    fn write_result_and_cancel_follow_out_file_contract() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("chosen.txt");
        let store_path = temp.path().join("picker-dirs.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();

        let mut state = PickerState::new(PickerRequest {
            mode: PickerMode::Save,
            out: out.clone(),
            initial: None,
        });
        state.picker_dirs_path = Some(store_path.clone());
        let saved = docs.join("notes.md");
        state.write_result(std::slice::from_ref(&saved)).unwrap();
        assert_eq!(
            fs::read_to_string(&out).unwrap(),
            format!("{}\n", saved.display())
        );
        let reloaded = PickerDirsStore::new(&store_path).load();
        assert_eq!(reloaded.dir_for_name("other.MD"), Some(docs.as_path()));

        let out_cancel = temp.path().join("cancelled.txt");
        fs::write(&out_cancel, "stale").unwrap();
        let mut cancel_state = PickerState::new(PickerRequest {
            mode: PickerMode::File,
            out: out_cancel.clone(),
            initial: None,
        });
        cancel_state.write_cancelled();
        assert_eq!(fs::read_to_string(&out_cancel).unwrap(), "");
    }

    #[test]
    fn opening_a_file_starts_in_its_folder_with_it_selected() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.txt");
        fs::write(&file, "a").unwrap();
        let request = PickerRequest {
            mode: PickerMode::File,
            out: temp.path().join("out"),
            initial: Some(file.clone()),
        };
        let resolved = resolve_initial(&request, &PickerDirs::default(), temp.path(), temp.path());
        assert_eq!(resolved.dir, temp.path());
        assert_eq!(resolved.select, Some(file));
    }

    #[test]
    fn prepare_out_empties_a_stale_choice_and_reports_a_bad_path() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("new/out");
        prepare_out(&out).unwrap();
        fs::write(&out, "stale").unwrap();
        prepare_out(&out).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"");
        assert!(
            prepare_out(temp.path()).is_err(),
            "a folder is not writable"
        );
    }

    #[test]
    fn a_path_the_format_cannot_carry_is_an_error() {
        assert!(encode_paths(&[PathBuf::from("a\nb")]).is_err());
        assert_eq!(
            encode_paths(&["a".into(), "é".into()]).unwrap(),
            "a\né\n".as_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;
            let raw = std::ffi::OsStr::from_bytes(b"/tmp/\xff");
            assert_eq!(encode_paths(&[raw.into()]).unwrap(), b"/tmp/\xff\n");
        }
    }

    // ---- window behaviour ------------------------------------------------------------

    use cajonera_core::{FileEntry, MetaState, ViewMode};
    use rune::{Env, Mods, Runtime};

    struct Window {
        rt: Runtime<AppState>,
        root: PathBuf,
        out: PathBuf,
        _temp: tempfile::TempDir,
    }

    fn view(s: &AppState, _: &mut rune::Cx<AppState>) -> El {
        crate::views::shell::view(s, &s.shell)
    }

    /// A picker showing `a.txt`, `b.txt` and the folder `sub`, all of them on disk.
    fn window(mode: PickerMode) -> Window {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir_all(root.join("sub")).unwrap();
        let mut entries = Vec::new();
        for (id, name) in ["a.txt", "b.txt", "sub"].into_iter().enumerate() {
            let dir = name == "sub";
            if !dir {
                fs::write(root.join(name), name).unwrap();
            }
            entries.push(FileEntry {
                id: id as u32,
                parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                    &(root.join(name)),
                ))
                .0,
                name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                    &(root.join(name)),
                ))
                .1,
                kind: if dir { EntryKind::Dir } else { EntryKind::File },
                hidden: false,
                readonly: false,
                size: None,
                modified: None,
                mime: None,
                icon: Default::default(),
                meta: MetaState::Ready,
            });
        }
        let out = temp.path().join("out");
        prepare_out(&out).unwrap();
        let mut state = AppState {
            startup: Startup::Ready,
            picker: Some(PickerState::new(PickerRequest {
                mode,
                out: out.clone(),
                initial: None,
            })),
            ..AppState::default()
        };
        state.workspace.open_tab(&root, ViewMode::Details);
        let pane = state.active_pane_id().unwrap();
        state.sync_shell();
        let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        files.change_directory(root.clone(), entries);
        state.files.insert(pane, files);
        let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let mut window = Window {
            rt,
            root,
            out,
            _temp: temp,
        };
        window.poll();
        window
    }

    impl Window {
        fn poll(&mut self) {
            self.rt.update(|s, tx| {
                poll(s, tx);
            });
            let _ = self.rt.frame(0.0);
        }

        /// Poll until the worker has looked at the chosen paths.
        fn settle(&mut self) {
            for _ in 0..500 {
                self.poll();
                if self.picker().check.is_none() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the check never finished");
        }

        fn picker(&self) -> &PickerState {
            self.rt.state.picker.as_ref().unwrap()
        }

        fn select(&mut self, names: &[&str]) {
            let paths: Vec<_> = names.iter().map(|name| self.root.join(name)).collect();
            let pane = self.rt.state.active_pane_id().unwrap();
            let files = self.rt.state.files.get_mut(&pane).unwrap();
            files.files_mut().selection.set_paths(paths, false);
            self.poll();
        }

        fn type_name(&mut self, name: &str) {
            self.rt.state.picker.as_mut().unwrap().save_name = TextEdit::new(name);
        }

        fn key(&mut self, key: Key, mods: Mods) {
            self.rt.key(KeyEvent { key, mods });
            let _ = self.rt.frame(0.0);
        }

        fn chosen(&self) -> Vec<PathBuf> {
            let text = fs::read_to_string(&self.out).unwrap();
            text.lines().map(PathBuf::from).collect()
        }
    }

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn save_keeps_the_typed_name_while_browsing_from_the_field() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Save);
            assert_eq!(w.rt.presented_focus_key(), Some(SAVE_NAME_KEY));
            w.type_name("report.pdf");
            let hidden = w.rt.state.show_hidden;
            #[cfg(not(target_os = "macos"))]
            {
                let ctrl = Mods {
                    cmd: true,
                    ..Mods::NONE
                };
                w.key(Key::Command('h'), ctrl);
                assert_ne!(w.rt.state.show_hidden, hidden, "Ctrl+H reaches the list");
                let alt = Mods {
                    alt: true,
                    ..Mods::NONE
                };
                w.key(Key::Up, alt);
                assert_eq!(w.rt.state.active_folder(), w.root.parent());
                w.key(Key::Left, alt);
                assert_eq!(w.rt.state.active_folder(), Some(w.root.as_path()));
                w.key(Key::Command('f'), ctrl);
                assert_eq!(w.rt.presented_focus_key(), Some("toolbar/search"));
                w.key(Key::Command('l'), ctrl);
                assert!(
                    w.rt.state
                        .shell
                        .active_toolbar()
                        .unwrap()
                        .path
                        .editing
                        .is_some()
                );
            }
            let _ = hidden;
            w.poll();
            assert_eq!(w.picker().save_name.text, "report.pdf");
        });
    }

    #[test]
    fn middle_click_in_the_path_opens_a_tab_as_the_plus_button_does() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Save);
            w.type_name("report.pdf");
            // A picker already has tabs; the path adds no other way out of it.
            w.rt.click("tabs/new");
            w.poll();
            assert_eq!(w.rt.state.workspace.tab_count(), 2);
            let first = w.rt.state.workspace.tabs()[0].id.0.to_string();
            w.rt.state.select_tab(first);
            w.poll();

            let path = &w.rt.state.shell.active_toolbar().unwrap().path;
            let (_, _, tail) = path.visible_parts(false);
            let expected = PathBuf::from(&tail[0].path);
            let key = format!("crumb/1/{}", tail[0].id);
            let (x, y) = w.rt.find(&key).expect("a visible segment");
            w.rt.pointer_move(x, y);
            w.rt.button_down(x, y, rune::PointerButton::Middle);
            w.rt.button_up(x, y, rune::PointerButton::Middle);
            w.poll();
            assert_eq!(w.rt.state.workspace.tab_count(), 3);
            assert_eq!(w.rt.state.active_folder(), Some(expected.as_path()));
            assert_eq!(w.picker().save_name.text, "report.pdf");
            assert!(w.chosen().is_empty(), "nothing is returned");
        });
    }

    #[test]
    fn save_follows_a_selected_file_but_not_a_folder() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Save);
            w.type_name("new.md");
            w.select(&["sub"]);
            assert_eq!(w.picker().save_name.text, "new.md");
            w.select(&["a.txt"]);
            assert_eq!(w.picker().save_name.text, "a.txt");
            assert_eq!(w.picker().save_name.selected(), "a");
            w.select(&[]);
            assert_eq!(w.picker().save_name.text, "a.txt");
        });
    }

    #[test]
    fn save_asks_before_replacing_and_enters_a_folder_of_that_name() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Save);
            w.type_name("b.txt");
            confirm(&mut w.rt.state);
            w.settle();
            let dialog = w.rt.state.shell.overlays.confirm.take().unwrap();
            assert!(
                w.chosen().is_empty(),
                "nothing is returned before the answer"
            );
            confirm_overwrite(&mut w.rt.state, dialog.targets[0].clone());
            assert_eq!(w.chosen(), [w.root.join("b.txt")]);

            let mut w = window(PickerMode::Save);
            w.type_name("sub");
            confirm(&mut w.rt.state);
            w.settle();
            assert!(w.rt.state.shell.overlays.confirm.is_none());
            assert_eq!(
                w.rt.state.active_folder(),
                Some(w.root.join("sub").as_path())
            );
            assert!(w.chosen().is_empty());

            let mut w = window(PickerMode::Save);
            w.type_name("new.md");
            confirm(&mut w.rt.state);
            w.settle();
            assert_eq!(w.chosen(), [w.root.join("new.md")]);
        });
    }

    #[test]
    fn enter_with_several_files_returns_them_all() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Files);
            w.select(&["a.txt", "b.txt"]);
            let path = w.root.join("a.txt");
            activate_file(&mut w.rt.state, path);
            w.settle();
            assert_eq!(w.chosen(), [w.root.join("a.txt"), w.root.join("b.txt")]);
        });
    }

    #[test]
    fn dir_returns_the_selected_folder_or_the_open_one() {
        on_big_stack(|| {
            let mut w = window(PickerMode::Dir);
            w.select(&["a.txt"]);
            assert_eq!(current_selection(&w.rt.state), [w.root.clone()]);
            w.select(&["sub"]);
            confirm(&mut w.rt.state);
            w.settle();
            assert_eq!(w.chosen(), [w.root.join("sub")]);
        });
    }

    #[test]
    fn escape_cancels_from_the_field_and_from_the_list() {
        on_big_stack(|| {
            for mode in [PickerMode::Save, PickerMode::File] {
                let mut w = window(mode);
                w.type_name("x.txt");
                w.key(Key::Escape, Mods::NONE);
                assert!(w.picker().finished, "{mode:?}");
                assert!(w.chosen().is_empty());
            }

            // With a filter typed, the first Escape clears it and the second cancels.
            let mut w = window(PickerMode::File);
            w.rt.update(|_, tx| tx.focus("toolbar/search", true));
            let _ = w.rt.frame(0.0);
            w.key(Key::Text("a".into()), Mods::NONE);
            w.key(Key::Escape, Mods::NONE);
            assert!(!w.picker().finished);
            w.key(Key::Escape, Mods::NONE);
            assert!(w.picker().finished);
        });
    }

    #[test]
    fn a_picker_remembers_no_browsing_history() {
        let mut s = AppState {
            paths: Some(cajonera_core::config::Paths::with_roots("c", "s", "t")),
            ..AppState::default()
        };
        assert!(s.history_paths().is_some());
        s.picker = Some(PickerState::new(PickerRequest {
            mode: PickerMode::File,
            out: PathBuf::from("out"),
            initial: None,
        }));
        assert!(s.history_paths().is_none());
        s.mark_session_dirty();
        assert!(!s.session_dirty);
    }
}
