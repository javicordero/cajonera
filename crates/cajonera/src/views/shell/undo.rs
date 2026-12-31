//! Undo and redo: shortcuts, the toast offer and the history panel.
//!
//! The core owns the history and sends a copy after every change; nothing here decides
//! what an undo does. A request names the step the user saw, so it never acts on another.

use std::path::Path;

use cajonera_core::{
    Command, OpId, OpKind, OpStatus, UndoDirection, UndoHistory, UndoOutcome, UndoProblem,
    UndoRefusal, UndoStepId, UndoStepView,
};
use rune::{ScrollSpec, col, el, row};
use rune_kit::ScrollBar as _;

use super::layout::text_button;
use super::*;

/// Refused entries named in the panel; the rest are counted.
const LISTED: usize = 3;
/// Focus target: the button that undoes the next step.
const UNDO_BUTTON: &str = "undo/run-undo";
const REDO_BUTTON: &str = "undo/run-redo";
const CLOSE_BUTTON: &str = "undo/close";

#[derive(Default)]
pub struct UndoUi {
    pub history: UndoHistory,
    pub open: bool,
    /// The undo or redo that is running, by operation id.
    running: Option<(u64, UndoDirection)>,
    /// What the last attempt could not do, shown in the panel until the next one.
    report: Option<String>,
}

impl UndoUi {
    fn next(&self, direction: UndoDirection) -> Option<&UndoStepView> {
        match direction {
            UndoDirection::Undo => self.history.undo.first(),
            UndoDirection::Redo => self.history.redo.first(),
        }
    }
}

// ---- actions ------------------------------------------------------------------------

/// Undo or redo the next step.
pub fn run(s: &mut AppState, direction: UndoDirection) {
    s.undo.report = None;
    // The running operation will add its own step, and this one would no longer be next.
    if !s.ops.is_empty() {
        return say(s, t("undo.busy"));
    }
    let Some((step, kind)) = s.undo.next(direction).map(|step| (step.id, step.kind)) else {
        return say(
            s,
            t(match direction {
                UndoDirection::Undo => "undo.nothing_to_undo",
                UndoDirection::Redo => "undo.nothing_to_redo",
            }),
        );
    };
    let id = s.allocate_operation();
    let sent = s.send(Command::Undo {
        id: OpId(id),
        direction,
        step,
    });
    if sent {
        s.track_operation(id, kind);
        s.undo.running = Some((id, direction));
        s.shell.status.tasks = s.visible_tasks();
    } else {
        say(s, t("undo.stale"));
    }
}

/// Drop the next step of one list, so one that cannot be undone does not block older ones.
fn forget(s: &mut AppState, step: UndoStepId) {
    s.undo.report = None;
    s.send(Command::ForgetUndo { step });
}

pub fn open(s: &mut AppState, tx: &mut Tx) {
    s.undo.open = true;
    s.undo.report = None;
    let focus = if !s.undo.history.undo.is_empty() {
        UNDO_BUTTON
    } else if !s.undo.history.redo.is_empty() {
        REDO_BUTTON
    } else {
        CLOSE_BUTTON
    };
    tx.focus_when_shown(focus, true);
    // Many undone steps above can push the next one out of view.
    tx.scroll_center_in_instant("undo/viewport", focus);
}

fn close(s: &mut AppState, tx: &mut Tx) {
    s.undo.open = false;
    s.undo.report = None;
    focus_file_view(s, tx);
}

/// A short answer to a shortcut or a button: in the panel if it is open, and in the status bar.
fn say(s: &mut AppState, message: String) {
    if s.undo.open {
        s.undo.report = Some(message.clone());
    }
    s.set_status(message);
}

enum Chord {
    Run(UndoDirection),
    History,
}

fn chord(s: &AppState, ev: &KeyEvent) -> Option<Chord> {
    use cajonera_core::config::ShortcutAction as SA;
    let pressed = super::keys::chord_from_event(ev)?;
    match s.keymap.resolve(pressed)? {
        SA::Undo => Some(Chord::Run(UndoDirection::Undo)),
        SA::Redo => Some(Chord::Run(UndoDirection::Redo)),
        SA::UndoHistory => Some(Chord::History),
        _ => None,
    }
}

/// The same shortcuts inside the panel: a modal silences the window's.
fn panel_shortcut(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match chord(s, ev) {
        Some(Chord::Run(direction)) => run(s, direction),
        Some(Chord::History) => close(s, tx),
        None => return false,
    }
    true
}

// ---- core events --------------------------------------------------------------------

/// The name of a running operation in the status bar.
pub(crate) fn running_label(s: &AppState, id: u64) -> Option<String> {
    let (_, direction) = s.undo.running.filter(|(running, _)| *running == id)?;
    Some(t(match direction {
        UndoDirection::Undo => "ops.undo",
        UndoDirection::Redo => "ops.redo",
    }))
}

pub(crate) fn on_history(s: &mut AppState, history: UndoHistory) {
    s.undo.history = history;
    // A toast only offers the step that is still next.
    let next = s.undo.history.undo.first().map(|step| step.id);
    for toast in &mut s.shell.overlays.toasts {
        toast.undo = toast.undo.filter(|step| Some(*step) == next);
    }
}

/// Let the toast just shown for `op` undo it, if it left something to undo.
pub(crate) fn offer(s: &mut AppState, op: OpId) {
    let Some(step) = s.undo.history.undo.first().filter(|step| step.op == op) else {
        return;
    };
    if let Some(toast) = s.shell.overlays.toasts.last_mut() {
        toast.offer_undo(step.id);
    }
}

pub(crate) fn on_finished(s: &mut AppState, outcome: &UndoOutcome) {
    s.undo.running = None;
    s.finish_op(outcome.id.0);
    s.shell.status.operation = None;
    s.shell.status.tasks = s.visible_tasks();
    s.folder_sizes.invalidate();
    // What came back may be hidden from when it was thrown away.
    for files in s.files.values_mut() {
        files.clear_omitted();
    }
    s.dirty_panes.extend(s.visible_panes());
    // Items in the drawer may be back, or gone again.
    crate::drawer::refresh(s);

    s.undo.report = report(outcome, LISTED);
    let mut message = summary(outcome);
    if let Some(reason) = report(outcome, 1) {
        message = format!("{message}\n{reason}");
    }
    s.push_toast(level(outcome), message);
}

// ---- texts --------------------------------------------------------------------------

fn name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn folder(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// What the operation did, such as “Rename “a” to “b””.
fn describe(step: &UndoStepView) -> String {
    let key = match step.kind {
        OpKind::Copy => "undo.step.copy",
        OpKind::Move => "undo.step.move",
        OpKind::Duplicate => "undo.step.duplicate",
        OpKind::Trash => "undo.step.trash",
        OpKind::Rename => "undo.step.rename",
        OpKind::CreateDir => "undo.step.new_folder",
        OpKind::CreateFile => "undo.step.new_file",
        // Neither leaves anything to undo.
        OpKind::Delete
        | OpKind::RestoreTrash
        | OpKind::ExtractArchive
        | OpKind::CompressArchive => return AppState::op_label(step.kind),
    };
    let target = step.target.as_deref().unwrap_or(&step.path);
    let target = match step.kind {
        OpKind::Move => name(folder(target)),
        _ => name(target),
    };
    i18n::t_args(
        &i18n::plural_key(key, step.items as u64),
        &[
            ("count", step.items.to_string()),
            ("name", name(&step.path)),
            ("target", target),
        ],
    )
}

/// Where it happened.
fn place(step: &UndoStepView) -> String {
    let from = folder(&step.path);
    match step.target.as_deref().map(folder) {
        Some(to) if to != from => format!("{} → {}", from.display(), to.display()),
        _ => from.display().to_string(),
    }
}

/// Status icon of the toast that reports `outcome`.
fn level(outcome: &UndoOutcome) -> ToastLevel {
    match (outcome.status, outcome.done, outcome.refused) {
        (OpStatus::Cancelled, ..) => ToastLevel::Info,
        (_, 0, _) => ToastLevel::Error,
        (_, _, 0) => ToastLevel::Success,
        _ => ToastLevel::Warning,
    }
}

fn summary(outcome: &UndoOutcome) -> String {
    let Some(step) = &outcome.step else {
        return t("undo.stale");
    };
    let undo = outcome.direction == UndoDirection::Undo;
    let key = match (outcome.status, outcome.done, outcome.refused) {
        (OpStatus::Cancelled, ..) if undo => "undo.result.undo_cancelled",
        (OpStatus::Cancelled, ..) => "undo.result.redo_cancelled",
        (_, 0, _) if undo => "undo.result.not_undone",
        (_, 0, _) => "undo.result.not_redone",
        (_, _, 0) if undo => "undo.result.undone",
        (_, _, 0) => "undo.result.redone",
        _ if undo => "undo.result.partly_undone",
        _ => "undo.result.partly_redone",
    };
    let mut text = i18n::t_args(
        key,
        &[
            ("step", describe(step)),
            ("done", outcome.done.to_string()),
            ("total", step.items.to_string()),
        ],
    );
    // The entries that a move or rename replaced; a copy reports its own as refused.
    let refused_as_replaced = outcome
        .problems
        .iter()
        .filter(|problem| matches!(problem.reason, UndoRefusal::Replaced))
        .count();
    let lost = step.replaced.saturating_sub(refused_as_replaced);
    if undo && outcome.done > 0 && lost > 0 {
        text = format!("{text}\n{}", i18n::plural("undo.replaced", lost as u64));
    }
    text
}

/// Why entries were refused: the first `listed` of them, then how many more.
fn report(outcome: &UndoOutcome, listed: usize) -> Option<String> {
    if outcome.problems.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = outcome.problems.iter().take(listed).map(reason).collect();
    let more = outcome.refused.saturating_sub(lines.len());
    if more > 0 {
        lines.push(i18n::plural("undo.more", more as u64));
    }
    Some(lines.join("\n"))
}

fn reason(problem: &UndoProblem) -> String {
    let key = match &problem.reason {
        UndoRefusal::Missing => "undo.reason.missing",
        UndoRefusal::Changed => "undo.reason.changed",
        UndoRefusal::Occupied => "undo.reason.occupied",
        UndoRefusal::ParentMissing => "undo.reason.parent_missing",
        UndoRefusal::NotInTrash => "undo.reason.not_in_trash",
        UndoRefusal::Replaced => "undo.reason.replaced",
        UndoRefusal::SourceLeft => "undo.reason.source_left",
        UndoRefusal::TooLarge => "undo.reason.too_large",
        UndoRefusal::Failed(error) => return format!("“{}”: {error}", name(&problem.path)),
    };
    i18n::t_args(key, &[("name", name(&problem.path))])
}

// ---- views --------------------------------------------------------------------------

/// The action of a toast: accent text, so it takes no more room than the message.
pub(super) fn toast_action(
    label: String,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .h(18.0)
        .center_y()
        .radius(theme::RADIUS_XS)
        .focusable(true)
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(label.clone())
        .child(txt(label, TYPE_BODY_MEDIUM, p.accent.ink()))
        .on_press(on_press)
        .press_on_return()
}

/// The button of a toast that offers to undo `step`.
pub(super) fn toast_button(step: UndoStepId, a: theme::Appearance) -> El {
    toast_action(t("ops.undo"), a, move |s: &mut AppState, _: &mut Tx| {
        if s.undo.next(UndoDirection::Undo).map(|next| next.id) == Some(step) {
            run(s, UndoDirection::Undo);
        }
    })
    .key("toast/undo")
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let UndoHistory { undo, redo } = &s.undo.history;
    let mut body = col()
        .key("undo")
        .w(620.0)
        .padding(20.0)
        .gap(14.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("undo.title"))
        .modal_tx(true, close)
        .key_layer(panel_shortcut)
        .child(txt(t("undo.title"), TYPE_HEADING, p.text_primary.ink()));
    if undo.is_empty() && redo.is_empty() {
        body = body.child(txt(t("undo.empty"), TYPE_BODY, p.text_muted.ink()).wrap());
    } else {
        // Newest first: what was undone happened after everything that can still be undone.
        let rows = col()
            .key("undo/items")
            .w_full()
            .gap(2.0)
            .role("list")
            .children(
                redo.iter()
                    .enumerate()
                    .rev()
                    .map(|(i, step)| step_row(step, UndoDirection::Redo, i == 0, a)),
            )
            .children(
                undo.iter()
                    .enumerate()
                    .map(|(i, step)| step_row(step, UndoDirection::Undo, i == 0, a)),
            );
        body = body.child(
            col()
                .key("undo/viewport")
                .w_full()
                .max_h(360.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows)
                .scroll_bar_styled(p.scroll_bar_style()),
        );
    }
    if let Some(report) = &s.undo.report {
        body = body.child(
            txt(report.clone(), TYPE_BODY, p.danger.ink())
                .key("undo/report")
                .role("status")
                .w_full()
                .wrap(),
        );
    }
    let footer = row()
        .w_full()
        .center_y()
        .gap(16.0)
        .child(
            txt(t("undo.hint"), TYPE_SMALL, p.text_muted.ink())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(text_button(t("common.close"), a, false, close).key(CLOSE_BUTTON));
    el().key("overlay/undo")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG))
        .child(body.child(footer))
}

fn step_row(step: &UndoStepView, direction: UndoDirection, next: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let undone = direction == UndoDirection::Redo;
    let id = step.id;
    let icon = match step.kind {
        OpKind::Copy | OpKind::Duplicate => &icons::COPY,
        OpKind::Trash | OpKind::Delete => &icons::TRASH,
        OpKind::Rename => &icons::RENAME,
        OpKind::CreateDir => &icons::FOLDER,
        OpKind::CreateFile => &icons::DOCUMENT,
        OpKind::Move | OpKind::RestoreTrash | OpKind::ExtractArchive | OpKind::CompressArchive => {
            &icons::ARROW_RIGHT
        }
    };
    let what = describe(step);
    let place = place(step);
    let title_ink = if undone { p.text_muted } else { p.text_primary };
    let mut text = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            txt(what.clone(), TYPE_BODY_MEDIUM, title_ink.ink())
                .truncate()
                .help(what.clone()),
        )
        .child(
            txt(place.clone(), TYPE_SMALL, p.text_muted.ink())
                .truncate()
                .help(place),
        );
    if step.replaced > 0 {
        text = text.child(
            txt(
                i18n::plural("undo.replaced", step.replaced as u64),
                TYPE_SMALL,
                p.warning.ink(),
            )
            .wrap(),
        );
    }
    let mut line = row()
        .key(format!("undo/step/{}", id.0))
        .w_full()
        .min_h(48.0)
        .px(8.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .role("listitem")
        .label(what)
        .child(super::glyph(icon, 16.0, p.text_muted.ink()))
        .child(text);
    if undone {
        line = line.child(txt(t("undo.undone"), TYPE_SMALL, p.text_muted.ink()));
    }
    if next {
        let (key, label) = match direction {
            UndoDirection::Undo => (UNDO_BUTTON, "ops.undo"),
            UndoDirection::Redo => (REDO_BUTTON, "ops.redo"),
        };
        line = line
            .radius(theme::RADIUS_SM)
            .fill(p.surface_inset.ink())
            .child(
                settings_look(a)
                    .small(&t(label), rune_settings::Tone::Soft)
                    .key(key)
                    .on_press(move |s: &mut AppState| run(s, direction)),
            )
            .child(
                row()
                    .key(format!("{key}/forget"))
                    .size(28.0, 28.0)
                    .center()
                    .radius(theme::RADIUS_SM)
                    .focusable(true)
                    .role("button")
                    .label(t("undo.forget"))
                    .help(t("undo.forget_help"))
                    .hover_fill(p.surface_hover.ink())
                    .press_fill(p.surface_active.ink())
                    .focus_ring(2.0, 1.0, p.focus_ring.ink())
                    .on_press(move |s: &mut AppState, _: &mut Tx| forget(s, id))
                    .child(super::glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
            );
    }
    line
}

#[cfg(test)]
#[path = "undo_tests.rs"]
mod tests;
