//! Batch Rename modal dialog: template tokens, find & replace, case transformation,
//! live "Current → New" preview with validation/collision highlighting, and keyboard navigation.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cajonera_core::fsops::{
    BatchRenameEntry, BatchRenamePreview, BatchRenameSpec, BatchRenameStatus, CaseTransform,
    NameError, SiblingNames, preview_batch_rename,
};
use rune::task::Reply;
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::keys::focus_file_view;
use super::{Ink, glyph, icons, settings_look, txt};
use crate::i18n::{plural, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_MICRO, TYPE_SMALL, TYPE_SMALL_MEDIUM};

const TEMPLATE_KEY: &str = "batch-rename/template";
const FIND_KEY: &str = "batch-rename/find";
const REPLACE_KEY: &str = "batch-rename/replace";
const START_KEY: &str = "batch-rename/start";
const STEP_KEY: &str = "batch-rename/step";

const PREVIEW_ROW: f32 = 28.0;

const TOKEN_CHIPS: [&str; 8] = [
    "{name}", "{ext}", "{orig}", "{n}", "{n:3}", "{date}", "{time}", "{parent}",
];

/// Modal state for Batch Rename.
#[derive(Clone, Debug)]
pub struct BatchRenameDialog {
    pub entries: Vec<BatchRenameEntry>,
    pub siblings: SiblingNames,
    pub template: rune::TextEdit,
    pub counter_start: rune::TextEdit,
    pub counter_step: rune::TextEdit,
    pub counter_padding: usize,
    pub find: rune::TextEdit,
    pub replace: rune::TextEdit,
    pub case_sensitive: bool,
    pub include_extension: bool,
    pub case_transform: CaseTransform,
    /// The last preview and what it was computed from: every frame and every visible row asks
    /// for it, and a selection can hold thousands of entries.
    cache: RefCell<Option<(BatchRenameSpec, Rc<BatchRenamePreview>)>>,
    /// Raised with every new preview, so the table rebuilds its rows.
    version: std::cell::Cell<u64>,
}

impl BatchRenameDialog {
    pub fn new(entries: Vec<BatchRenameEntry>, siblings: SiblingNames) -> Self {
        let mut template = rune::TextEdit::new("{orig}");
        template.set_selection(0, template.text.len());
        Self {
            entries,
            siblings,
            template,
            counter_start: rune::TextEdit::new("1"),
            counter_step: rune::TextEdit::new("1"),
            counter_padding: 1,
            find: rune::TextEdit::default(),
            replace: rune::TextEdit::default(),
            case_sensitive: false,
            include_extension: false,
            case_transform: CaseTransform::Unchanged,
            cache: RefCell::default(),
            version: std::cell::Cell::default(),
        }
    }

    pub fn reset(&mut self) {
        self.template = rune::TextEdit::new("{orig}");
        self.template.set_selection(0, self.template.text.len());
        self.counter_start = rune::TextEdit::new("1");
        self.counter_step = rune::TextEdit::new("1");
        self.counter_padding = 1;
        self.find = rune::TextEdit::default();
        self.replace = rune::TextEdit::default();
        self.case_sensitive = false;
        self.include_extension = false;
        self.case_transform = CaseTransform::Unchanged;
    }

    pub fn spec(&self) -> BatchRenameSpec {
        let counter_start = self.counter_start.text.trim().parse::<i64>().unwrap_or(1);
        let counter_step = self.counter_step.text.trim().parse::<i64>().unwrap_or(1);
        BatchRenameSpec {
            template: self.template.text.clone(),
            counter_start,
            counter_step,
            counter_padding: self.counter_padding,
            find: self.find.text.clone(),
            replace: self.replace.text.clone(),
            case_sensitive: self.case_sensitive,
            include_extension: self.include_extension,
            case_transform: self.case_transform,
        }
    }

    pub fn preview(&self) -> Rc<BatchRenamePreview> {
        let spec = self.spec();
        if let Some((from, preview)) = &*self.cache.borrow()
            && *from == spec
        {
            return Rc::clone(preview);
        }
        let preview = Rc::new(preview_batch_rename(&self.entries, &self.siblings, &spec));
        *self.cache.borrow_mut() = Some((spec, Rc::clone(&preview)));
        self.version.set(self.version.get() + 1);
        preview
    }
}

/// Open the Batch Rename modal for the active pane's multi-selection.
pub(super) fn open(s: &mut AppState, tx: &mut Tx) {
    let Some(dialog) = dialog(s) else {
        return;
    };
    let folders: HashSet<PathBuf> = dialog
        .entries
        .iter()
        .filter_map(|entry| entry.path.parent())
        .map(Path::to_path_buf)
        .collect();
    s.batch_rename_names = rune::task::spawn_reply("batch-rename-names", s.wake.clone(), || {
        SiblingNames::read(folders)
    })
    .ok();
    s.shell.overlays.batch_rename = Some(dialog);
    tx.focus_when_shown(TEMPLATE_KEY, true);
}

/// A new dialog for the selection, from what the listing already knows: it leaves out hidden
/// entries, so [`open`] also reads the names from disk.
pub(crate) fn dialog(s: &AppState) -> Option<BatchRenameDialog> {
    let selected: HashSet<PathBuf> = s.selection_in_order().into_iter().collect();
    if selected.len() < 2 {
        return None;
    }
    let files = s.files_pane()?;
    let entries: Vec<BatchRenameEntry> = files
        .entries()
        .iter()
        .filter(|entry| selected.contains(&entry.path()))
        .map(BatchRenameEntry::from_file_entry)
        .collect();
    let mut siblings = SiblingNames::default();
    for entry in files.source_entries().iter().chain(files.entries()) {
        if let Some(folder) = entry.parent_path() {
            siblings.add(folder, entry.name());
        }
    }
    Some(BatchRenameDialog::new(entries, siblings))
}

/// Use the names read from disk once they are there. Returns whether the preview may change.
pub(crate) fn poll(s: &mut AppState) -> bool {
    let Some(result) = s.batch_rename_names.as_mut().and_then(Reply::take) else {
        return false;
    };
    s.batch_rename_names = None;
    let (Some(dialog), Ok(names)) = (s.shell.overlays.batch_rename.as_mut(), result) else {
        return false;
    };
    dialog.siblings.merge(names);
    dialog.cache.take();
    true
}

pub(super) fn close(s: &mut AppState, tx: &mut Tx) {
    s.shell.overlays.batch_rename = None;
    s.batch_rename_names = None;
    focus_file_view(s, tx);
}

pub(super) fn commit(s: &mut AppState, tx: &mut Tx) {
    let Some(dialog) = s.shell.overlays.batch_rename.as_ref() else {
        return;
    };
    let preview = dialog.preview();
    if !preview.can_apply() {
        return;
    }
    s.batch_rename_entries(preview.pairs());
    close(s, tx);
}

fn insert_token(s: &mut AppState, token: &'static str, tx: &mut Tx) {
    if let Some(dialog) = s.shell.overlays.batch_rename.as_mut() {
        let edit = &mut dialog.template;
        let len = edit.text.len();
        let start = edit.anchor.min(edit.focus).min(len);
        let end = edit.anchor.max(edit.focus).min(len);
        if edit.text.is_char_boundary(start) && edit.text.is_char_boundary(end) {
            edit.text.replace_range(start..end, token);
            let cursor = start + token.len();
            edit.set_selection(cursor, cursor);
        } else {
            edit.text.push_str(token);
            let cursor = edit.text.len();
            edit.set_selection(cursor, cursor);
        }
    }
    tx.focus(TEMPLATE_KEY, false);
}

fn status_label(status: &BatchRenameStatus) -> Option<String> {
    match status {
        BatchRenameStatus::Unchanged | BatchRenameStatus::Ready => None,
        BatchRenameStatus::CollisionInBatch => Some(t("batch_rename.error.collision_batch")),
        BatchRenameStatus::CollisionOnDisk => Some(t("batch_rename.error.collision_disk")),
        BatchRenameStatus::InsideRenamed => Some(t("batch_rename.error.inside_renamed")),
        BatchRenameStatus::InvalidName(err) => Some(match err {
            NameError::Empty => t("batch_rename.error.empty"),
            NameError::Reserved => t("batch_rename.error.reserved"),
            NameError::InvalidChar(_) => t("batch_rename.error.invalid_char"),
            NameError::TooLong => t("batch_rename.error.too_long"),
            NameError::TrailingDotOrSpace => t("batch_rename.error.trailing"),
        }),
    }
}

fn text_field(
    key: &'static str,
    value: &rune::TextEdit,
    placeholder: String,
    label: String,
    look: rune_settings::Look,
    autofocus: bool,
    accessor: fn(&mut BatchRenameDialog) -> &mut rune::TextEdit,
) -> El {
    let mut input = rune::text_input(value, rune_settings::BODY.family(look.family))
        .key(key)
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(22.0)
        .pt(3.0)
        .color(look.text)
        .label(label)
        .focus_ring(1.5, 1.0, look.accent)
        .on_edit_opt(move |s: &mut AppState| s.shell.overlays.batch_rename.as_mut().map(accessor))
        .on_submit(commit);
    if !placeholder.is_empty() {
        input = input.placeholder(placeholder, look.muted);
    }
    if autofocus {
        input = input.autofocus();
    }
    row()
        .w_full()
        .h(30.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .fill(look.background)
        .border(1.0, look.border)
        .child(input)
}

fn checkbox_row(
    key: &'static str,
    label: String,
    checked: bool,
    appearance: theme::Appearance,
    on_toggle: fn(&mut BatchRenameDialog),
) -> El {
    let p = appearance.palette();
    row()
        .key(key)
        .h(26.0)
        .px(6.0)
        .gap(7.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("checkbox")
        .label(label.clone())
        .checked(checked)
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            if let Some(dialog) = s.shell.overlays.batch_rename.as_mut() {
                on_toggle(dialog);
            }
        })
        .press_on_return()
        .child(
            row()
                .size(15.0, 15.0)
                .center()
                .radius(3.0)
                .fill(if checked {
                    p.accent.ink()
                } else {
                    p.surface.ink()
                })
                .border(
                    1.0,
                    if checked {
                        p.accent.ink()
                    } else {
                        p.border.ink()
                    },
                )
                .child(if checked {
                    txt("✓", TYPE_MICRO, p.bg.ink())
                } else {
                    el().size(0.0, 0.0)
                }),
        )
        .child(txt(label, TYPE_SMALL, p.text_primary.ink()))
}

/// One "Current → New" line of the preview table.
fn preview_row(s: &AppState, index: usize, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let preview = s.shell.overlays.batch_rename.as_ref().map(|d| d.preview());
    let Some(item) = preview
        .as_ref()
        .and_then(|preview| preview.items.get(index))
    else {
        return row().h(PREVIEW_ROW);
    };
    let is_error = item.status.is_error();
    let is_ready = item.status.is_ready();
    let row_bg = if is_error {
        p.danger.ink().alpha(0.10)
    } else if is_ready {
        p.accent.ink().alpha(0.08)
    } else {
        rune::Color::TRANSPARENT
    };
    let new_color = if is_error {
        p.danger.ink()
    } else if is_ready {
        p.text_primary.ink()
    } else {
        p.text_muted.ink()
    };
    let new_type = if is_ready || is_error {
        TYPE_BODY_MEDIUM
    } else {
        TYPE_BODY
    };

    let mut target_cell = row().grow(1.0).min_w(0.0).gap(6.0).center_y().child(
        txt(item.new_name.clone(), new_type, new_color)
            .grow(1.0)
            .shrink()
            .truncate(),
    );
    if let Some(err_text) = status_label(&item.status) {
        target_cell = target_cell.child(
            row()
                .h(18.0)
                .px(6.0)
                .center()
                .radius(theme::RADIUS_XS)
                .fill(p.danger.ink().alpha(0.16))
                .child(txt(err_text, TYPE_MICRO, p.danger.ink())),
        );
    }

    row()
        .key(format!("batch-rename/row/{index}"))
        .w_full()
        .h(PREVIEW_ROW)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(row_bg)
        .child(
            txt(
                item.original_name.clone(),
                TYPE_BODY,
                p.text_secondary.ink(),
            )
            .grow(1.0)
            .shrink()
            .truncate(),
        )
        .child(txt("→", TYPE_SMALL, p.text_muted.ink()))
        .child(target_cell)
}

pub(super) fn view(s: &AppState, dialog: &BatchRenameDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let preview = dialog.preview();
    let changed = preview.changed_count();
    let errors = preview.error_count();
    let can_apply = preview.can_apply();
    let count = dialog.entries.len();

    let (win_w, win_h) = s.window_size.get();
    let width = (win_w - 48.0).clamp(280.0, 760.0);
    let max_h = (win_h - 48.0).clamp(240.0, 680.0);
    // The title and the buttons stay in view; what is between them scrolls in a low window.
    let body_h = max_h - 130.0;
    let table_h = (body_h - 300.0).clamp(140.0, 260.0);

    // Header
    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(
                    rune::text(t("batch_rename.title"))
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text),
                )
                .child(txt(
                    plural("batch_rename.subtitle", count as u64),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                )),
        )
        .child(
            row()
                .key("batch-rename/close")
                .size(26.0, 26.0)
                .center()
                .radius(theme::RADIUS_SM)
                .focusable(true)
                .role("button")
                .label(t("common.close"))
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(close)
                .press_on_return()
                .child(glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
        );

    // Token chips
    let mut chips = row().w_full().flex_wrap().gap(5.0).center_y();
    for token in TOKEN_CHIPS {
        chips = chips.child(
            row()
                .key(format!("batch-rename/chip/{token}"))
                .h(22.0)
                .px(7.0)
                .center()
                .radius(theme::RADIUS_SM)
                .fill(p.surface.ink())
                .border(1.0, p.border_subtle.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focusable(true)
                .role("button")
                .label(token)
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |st: &mut AppState, tx: &mut Tx| insert_token(st, token, tx))
                .press_on_return()
                .child(txt(token, TYPE_MICRO, p.text_secondary.ink())),
        );
    }

    // Counter controls: Start, Step, Padding pills
    let start_input = text_field(
        START_KEY,
        &dialog.counter_start,
        "1".into(),
        t("batch_rename.counter_start"),
        look,
        false,
        |d| &mut d.counter_start,
    )
    .w(68.0);
    let step_input = text_field(
        STEP_KEY,
        &dialog.counter_step,
        "1".into(),
        t("batch_rename.counter_step"),
        look,
        false,
        |d| &mut d.counter_step,
    )
    .w(68.0);

    let mut pad_group = row().gap(4.0).center_y();
    for width_opt in [1usize, 2, 3, 4] {
        let selected = dialog.counter_padding == width_opt;
        pad_group = pad_group.child(
            row()
                .key(format!("batch-rename/pad/{width_opt}"))
                .size(26.0, 26.0)
                .center()
                .radius(theme::RADIUS_SM)
                .fill(if selected {
                    p.accent_muted.ink()
                } else {
                    p.surface.ink()
                })
                .border(
                    1.0,
                    if selected {
                        p.accent.ink()
                    } else {
                        p.border_subtle.ink()
                    },
                )
                .hover_fill(p.surface_hover.ink())
                .focusable(true)
                .role("radio")
                .label(format!("{width_opt}"))
                .a11y_selected(selected)
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |st: &mut AppState, _: &mut Tx| {
                    if let Some(d) = st.shell.overlays.batch_rename.as_mut() {
                        d.counter_padding = width_opt;
                    }
                })
                .press_on_return()
                .child(txt(
                    width_opt.to_string(),
                    TYPE_SMALL_MEDIUM,
                    if selected {
                        p.accent.ink()
                    } else {
                        p.text_secondary.ink()
                    },
                )),
        );
    }

    let counter_row = row()
        .w_full()
        .flex_wrap()
        .gap(14.0)
        .center_y()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(txt(
                    t("batch_rename.counter_start"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(start_input),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(txt(
                    t("batch_rename.counter_step"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(step_input),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(txt(
                    t("batch_rename.counter_padding"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(pad_group),
        );

    // Find & Replace
    let find_replace_row = row()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .grow(1.0)
                .gap(4.0)
                .child(txt(
                    t("batch_rename.find"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(text_field(
                    FIND_KEY,
                    &dialog.find,
                    t("batch_rename.find_placeholder"),
                    t("batch_rename.find"),
                    look,
                    false,
                    |d| &mut d.find,
                )),
        )
        .child(
            col()
                .grow(1.0)
                .gap(4.0)
                .child(txt(
                    t("batch_rename.replace"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(text_field(
                    REPLACE_KEY,
                    &dialog.replace,
                    t("batch_rename.replace_placeholder"),
                    t("batch_rename.replace"),
                    look,
                    false,
                    |d| &mut d.replace,
                )),
        );

    // Case transform segmented buttons + checkboxes
    let case_options = [
        (
            CaseTransform::Unchanged,
            "batch_rename.case.unchanged",
            "unchanged",
        ),
        (CaseTransform::Lowercase, "batch_rename.case.lower", "lower"),
        (CaseTransform::Uppercase, "batch_rename.case.upper", "upper"),
        (CaseTransform::TitleCase, "batch_rename.case.title", "title"),
    ];
    let mut case_segment = row().flex_wrap().gap(4.0).center_y();
    for (variant, label_key, id) in case_options {
        let selected = dialog.case_transform == variant;
        let label = t(label_key);
        case_segment = case_segment.child(
            row()
                .key(format!("batch-rename/case/{id}"))
                .h(26.0)
                .px(9.0)
                .center()
                .radius(theme::RADIUS_SM)
                .fill(if selected {
                    p.accent_muted.ink()
                } else {
                    p.surface.ink()
                })
                .border(
                    1.0,
                    if selected {
                        p.accent.ink()
                    } else {
                        p.border_subtle.ink()
                    },
                )
                .hover_fill(p.surface_hover.ink())
                .focusable(true)
                .role("radio")
                .label(label.clone())
                .a11y_selected(selected)
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |st: &mut AppState, _: &mut Tx| {
                    if let Some(d) = st.shell.overlays.batch_rename.as_mut() {
                        d.case_transform = variant;
                    }
                })
                .press_on_return()
                .child(txt(
                    label,
                    TYPE_SMALL_MEDIUM,
                    if selected {
                        p.accent.ink()
                    } else {
                        p.text_secondary.ink()
                    },
                )),
        );
    }

    let checks = row()
        .grow(1.0)
        .flex_wrap()
        .gap(12.0)
        .center_y()
        .child(checkbox_row(
            "batch-rename/case-sensitive",
            t("batch_rename.match_case"),
            dialog.case_sensitive,
            appearance,
            |d| d.case_sensitive = !d.case_sensitive,
        ))
        .child(checkbox_row(
            "batch-rename/include-ext",
            t("batch_rename.include_extension"),
            dialog.include_extension,
            appearance,
            |d| d.include_extension = !d.include_extension,
        ));
    // Long translations put the case buttons on a second line.
    let options_row = row()
        .w_full()
        .flex_wrap()
        .gap(10.0)
        .center_y()
        .child(checks)
        .child(case_segment);

    // Controls card
    let controls_card =
        rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
            .padding(12.0)
            .gap(10.0)
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(txt(
                        t("batch_rename.template"),
                        TYPE_SMALL_MEDIUM,
                        p.text_secondary.ink(),
                    ))
                    .child(text_field(
                        TEMPLATE_KEY,
                        &dialog.template,
                        "{orig}".into(),
                        t("batch_rename.template"),
                        look,
                        true,
                        |d| &mut d.template,
                    ))
                    .child(chips),
            )
            .child(counter_row)
            .child(rune_settings::divider(look.border.alpha(0.6)))
            .child(find_replace_row)
            .child(options_row);

    // Preview summary badge
    let summary_el = if errors > 0 {
        txt(
            plural("batch_rename.summary_errors", errors as u64),
            TYPE_SMALL_MEDIUM,
            p.danger.ink(),
        )
    } else if changed > 0 {
        txt(
            plural("batch_rename.summary_changes", changed as u64),
            TYPE_SMALL_MEDIUM,
            p.accent.ink(),
        )
    } else {
        txt(
            t("batch_rename.summary_none"),
            TYPE_SMALL,
            p.text_muted.ink(),
        )
    };

    let rows = col()
        .key("batch-rename/rows")
        .w_full()
        .virtual_rows(
            count,
            PREVIEW_ROW,
            |_: &AppState, index| Cow::Owned(format!("batch-rename/row/{index}")),
            move |s: &AppState, index| preview_row(s, index, appearance),
        )
        .virtual_rows_version(dialog.version.get());

    let preview_card = rune_settings::card(look.background, look.border, 1.0)
        .w_full()
        .child(
            row()
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .child(
                    txt(
                        t("batch_rename.col.current"),
                        TYPE_SMALL_MEDIUM,
                        p.text_muted.ink(),
                    )
                    .grow(1.0),
                )
                .child(txt("→", TYPE_SMALL, p.text_muted.ink()))
                .child(
                    row()
                        .grow(1.0)
                        .center_y()
                        .gap(8.0)
                        .child(
                            txt(
                                t("batch_rename.col.new"),
                                TYPE_SMALL_MEDIUM,
                                p.text_muted.ink(),
                            )
                            .grow(1.0),
                        )
                        .child(summary_el),
                ),
        )
        .child(rune_settings::divider(look.border.alpha(0.6)))
        .child(
            col()
                .key("batch-rename/preview-scroll")
                .w_full()
                .h(table_h)
                .padding(4.0)
                .scroll(ScrollSpec::default())
                .child(rows)
                .scroll_bar_styled(p.scroll_bar_style()),
        );

    // Footer buttons
    let reset_btn = rune_settings::press(
        look.button(&t("batch_rename.reset"), false)
            .key("batch-rename/reset"),
        |st: &mut AppState, tx: &mut Tx| {
            if let Some(d) = st.shell.overlays.batch_rename.as_mut() {
                d.reset();
            }
            tx.focus(TEMPLATE_KEY, true);
        },
    );
    let cancel_btn = rune_settings::press(
        look.button(&t("common.cancel"), false)
            .key("batch-rename/cancel"),
        close,
    );
    let apply_btn = if can_apply {
        rune_settings::press(
            look.button(&t("batch_rename.apply"), true)
                .key("batch-rename/apply")
                .default_button(),
            commit,
        )
    } else {
        rune_settings::button_surface()
            .key("batch-rename/apply")
            .fill(p.surface_active.ink())
            .border(1.0, p.border_subtle.ink())
            .role("button")
            .label(t("batch_rename.apply"))
            .child(
                rune::text(t("batch_rename.apply"))
                    .font(rune::tok::TextStyle::new(13.0, 600.0).family(look.family))
                    .color(p.text_disabled.ink()),
            )
    };

    let footer = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(reset_btn)
        .child(el().grow(1.0))
        .child(cancel_btn)
        .child(apply_btn);

    el().key("overlay/batch-rename")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/batch-rename/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key("batch-rename-dialog")
                .w(width)
                .max_h(max_h)
                .padding(16.0)
                .gap(12.0)
                .shadow(8.0, 28.0, rune::Color::BLACK.alpha(0.32))
                .role("dialog")
                .label(t("batch_rename.title"))
                .modal(true, |st: &mut AppState| {
                    st.shell.overlays.batch_rename = None;
                })
                .on_escape(close)
                .child(header)
                .child(
                    col()
                        .key("batch-rename/body")
                        .w_full()
                        .max_h(body_h)
                        .gap(12.0)
                        .scroll(ScrollSpec::default())
                        .child(controls_card)
                        .child(preview_card)
                        .scroll_bar_styled(p.scroll_bar_style()),
                )
                .child(footer),
        )
}
