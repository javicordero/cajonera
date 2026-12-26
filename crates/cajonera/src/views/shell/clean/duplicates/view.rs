//! Drawing of the Duplicates tab: folder, results and footer.

use std::borrow::Cow;

use cajonera_core::clean::{
    DuplicateCopy, DuplicateOutcome, DuplicateProgress, DuplicateSet, KeepRule,
};
use cajonera_core::{EntryKind, SearchHit};
use rune::{El, GrowthSpec, ScrollSpec, SurfaceFit, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::super::super::layout::text_button;
use super::super::super::overlays::hit_entry;
use super::super::super::*;
use super::super::{
    checkbox_mark, close, danger_button, ghost_button, outline_icon_button, running,
};
use super::{COPIES_SHOWN, DuplicatesUi, Row, cancel, keep, pick_folder, request_trash};

/// Height of the results, so the dialog does not jump while they arrive.
const LIST_HEIGHT: f32 = 320.0;
/// Estimate for rows not measured yet.
const ROW_HEIGHT: f32 = 48.0;

/// Everything under the tabs and the subtitle.
pub(in super::super) fn body(card: El, s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.duplicates;
    let cleaning = s.clean.is_cleaning();
    let idle = !ui.is_scanning() && !ui.is_checking() && !cleaning;

    let mut card = card.child(folder_bar(s, idle, a));
    if !ui.sets.is_empty() && idle {
        card = card.child(keep_bar(ui, a));
    }
    card = card.child(hairline(p.border_subtle.ink()));
    if let Some(notice) = &ui.notice {
        card = card.child(
            txt(notice.clone(), TYPE_SMALL, p.warning.ink())
                .key("dup/notice")
                .w_full()
                .wrap(),
        );
    }

    card = if cleaning {
        card.child(running(&s.clean, a))
    } else if ui.sets.is_empty() {
        card.child(empty(ui, a))
    } else {
        card.child(results(ui, a)).child(status_line(ui, a))
    };
    card.child(hairline(p.border_subtle.ink()))
        .child(footer(s, idle, cleaning, a))
}

/// Which folder is searched, and the ways to change it.
fn folder_bar(s: &AppState, idle: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.duplicates;
    let path = ui
        .root
        .as_ref()
        .map(|root| root.display().to_string())
        .unwrap_or_else(|| "…".to_owned());
    let mut bar = row()
        .key("dup/folder")
        .w_full()
        .center_y()
        .gap(6.0)
        .child(glyph(&icons::FOLDER, 14.0, p.text_secondary.ink()))
        .child(
            mono(path.clone(), TYPE_MONO, p.text_primary.ink())
                .key("dup/folder/path")
                .grow(1.0)
                .shrink()
                .truncate_middle()
                .help(path),
        );
    if !idle {
        return bar;
    }
    let current = s.workspace.active_pane().map(|pane| &pane.nav.current);
    if let Some(current) = current.filter(|current| ui.root.as_ref() != Some(current)) {
        let folder = current.clone();
        bar = bar.child(
            small_button(
                "dup/folder/current".to_owned(),
                t("clean.duplicates.folder.current"),
                a,
                move |s, _| super::set_folder(s, folder.clone()),
            )
            .help(current.display().to_string()),
        );
    }
    bar.child(small_button(
        "dup/folder/choose".to_owned(),
        t("clean.duplicates.folder.choose"),
        a,
        |s, tx| pick_folder(s, tx, "clean.duplicates.folder.choose", super::set_folder),
    ))
}

/// Choose the extra copies of every set in one step.
fn keep_bar(ui: &DuplicatesUi, a: theme::Appearance) -> El {
    let p = a.palette();
    let mut bar = row()
        .key("dup/keep")
        .w_full()
        .center_y()
        .gap(4.0)
        .child(
            txt(
                t("clean.duplicates.keep.label"),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .pr(2.0),
        )
        .child(small_button(
            "dup/keep/oldest".to_owned(),
            t("clean.duplicates.keep.oldest"),
            a,
            |s, _| keep(s, None, &KeepRule::Oldest),
        ))
        .child(small_button(
            "dup/keep/newest".to_owned(),
            t("clean.duplicates.keep.newest"),
            a,
            |s, _| keep(s, None, &KeepRule::Newest),
        ))
        .child(small_button(
            "dup/keep/folder".to_owned(),
            t("clean.duplicates.keep.folder"),
            a,
            |s, tx| {
                pick_folder(s, tx, "clean.duplicates.keep.folder_title", |s, folder| {
                    keep(s, None, &KeepRule::InFolder(folder));
                });
            },
        ))
        .child(el().grow(1.0));
    if ui.has_selection() {
        bar = bar.child(small_button(
            "dup/keep/none".to_owned(),
            t("clean.deselect_all"),
            a,
            |s, _| s.clean.duplicates.chosen.clear(),
        ));
    }
    bar
}

fn small_button(
    key: String,
    label: String,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .key(key)
        .h(22.0)
        .px(6.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .hover_fill(p.accent_muted.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_SMALL_MEDIUM, p.accent.ink()))
}

/// What is happening, or why there is nothing to list.
fn empty(ui: &DuplicatesUi, a: theme::Appearance) -> El {
    let p = a.palette();
    let message = if ui.is_scanning() {
        progress_text(ui)
    } else if ui.stopped {
        t("clean.duplicates.stopped")
    } else {
        match ui.summary.map(|summary| summary.outcome) {
            None => t("clean.duplicates.hint"),
            Some(DuplicateOutcome::FolderUnreadable) => t("clean.duplicates.folder.unreadable"),
            Some(_) => t("clean.duplicates.empty"),
        }
    };
    let mut body = col()
        .key("dup/empty")
        .w_full()
        .padding(16.0)
        .gap(6.0)
        .child(txt(message, TYPE_BODY, p.text_muted.ink()).w_full().wrap());
    let details = summary_text(ui);
    if !ui.is_scanning() && !details.is_empty() {
        body = body.child(txt(details, TYPE_SMALL, p.text_muted.ink()).w_full().wrap());
    }
    body
}

fn results(ui: &DuplicatesUi, a: theme::Appearance) -> El {
    let p = a.palette();
    let rows = col()
        .key("dup/rows")
        .w_full()
        .pr(14.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            ui.rows.len(),
            ROW_HEIGHT,
            |s: &AppState, index| row_key(&s.clean.duplicates, index),
            move |s: &AppState, index| row_view(s, index, a),
        )
        .virtual_rows_version(ui.version)
        .on_visible_rows(|s: &mut AppState, range| {
            s.clean.duplicates.visible = range;
            super::request_thumbs(s);
            false
        });
    col()
        .key("dup/viewport")
        .w_full()
        .h(LIST_HEIGHT)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows)
        .scroll_bar_styled(p.scroll_bar_style())
}

fn row_key(ui: &DuplicatesUi, index: usize) -> Cow<'_, str> {
    let key = match ui.rows.get(index) {
        Some(Row::Set(set)) => format!("dup/set/{}", ui.sets[*set].id),
        Some(Row::Copy(set, copy)) => {
            format!("dup/copy/{}", ui.sets[*set].copies[*copy].path.display())
        }
        Some(Row::More(set)) => format!("dup/more/{}", ui.sets[*set].id),
        None => String::new(),
    };
    key.into()
}

fn row_view(s: &AppState, index: usize, a: theme::Appearance) -> El {
    let ui = &s.clean.duplicates;
    match ui.rows.get(index) {
        Some(Row::Set(set)) => set_row(s, &ui.sets[*set], index == 0, a),
        Some(Row::Copy(set, copy)) => {
            let set = &ui.sets[*set];
            copy_row(ui, set, &set.copies[*copy], a)
        }
        Some(Row::More(set)) => more_row(ui, &ui.sets[*set], a),
        None => el(),
    }
}

/// The heading of one set: preview, what the copies are and what they waste.
fn set_row(s: &AppState, set: &DuplicateSet, first: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let name = set
        .copies
        .first()
        .and_then(|copy| copy.path.file_name())
        .unwrap_or_default();
    let picture = match s.clean.duplicates.thumbs.get(&set.id) {
        Some(pixels) => el()
            .size(32.0, 32.0)
            .radius(theme::RADIUS_XS)
            .pixels_fit(pixels, SurfaceFit::Fit),
        None => {
            let entry = hit_entry(&SearchHit {
                path: set
                    .copies
                    .first()
                    .map(|c| c.path.clone())
                    .unwrap_or_default(),
                name: name.to_owned(),
                kind: EntryKind::File,
                score: 0,
            });
            files::entry_icon(s, &entry, 24.0)
        }
    };
    let heading = row()
        .w_full()
        .center_y()
        .gap(10.0)
        .child(row().size(32.0, 32.0).center().child(picture).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    txt(
                        name.to_string_lossy(),
                        TYPE_BODY_MEDIUM,
                        p.text_primary.ink(),
                    )
                    .w_full()
                    .truncate_middle(),
                )
                .child(txt(
                    t_args(
                        "clean.duplicates.set",
                        &[
                            ("count", set.copies.len().to_string()),
                            ("size", i18n::size(set.size)),
                        ],
                    ),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                )),
        )
        .child(mono(
            t_args(
                "clean.duplicates.frees",
                &[("size", i18n::size(set.reclaimable()))],
            ),
            TYPE_MONO,
            p.accent.ink(),
        ));
    let mut block = col().w_full().pb(6.0).gap(10.0);
    if first {
        block = block.pt(2.0);
    } else {
        block = block.pt(10.0).child(hairline(p.border_subtle.ink()));
    }
    block.child(heading)
}

/// One copy with its whole path: it wraps instead of being cut.
fn copy_row(
    ui: &DuplicatesUi,
    set: &DuplicateSet,
    copy: &DuplicateCopy,
    a: theme::Appearance,
) -> El {
    let p = a.palette();
    let chosen = ui.chosen.contains(&copy.path);
    let last = ui.is_last_copy(set, &copy.path);
    let path = copy.path.display().to_string();

    let mut facts = row().w_full().center_y().gap(10.0).child(txt(
        files::format_modified(copy.modified),
        TYPE_MICRO,
        p.text_muted.ink(),
    ));
    if last {
        facts = facts.child(txt(
            t("clean.duplicates.stays"),
            TYPE_MICRO,
            p.success.ink(),
        ));
    }
    facts = facts.child(el().grow(1.0));
    if !last && !ui.is_locked() {
        let (id, keep_path) = (set.id.clone(), copy.path.clone());
        facts = facts.child(small_button(
            format!("dup/only/{path}"),
            t("clean.duplicates.keep.only"),
            a,
            move |s, _| keep(s, Some(&id), &KeepRule::Only(keep_path.clone())),
        ));
    }
    let reveal_path = copy.path.clone();
    facts = facts.child(small_button(
        format!("dup/reveal/{path}"),
        t("clean.duplicates.reveal"),
        a,
        move |s, _| super::reveal(s, &reveal_path),
    ));

    let (id, toggle_path) = (set.id.clone(), copy.path.clone());
    let mut text = col().grow(1.0).min_w(0.0).gap(1.0).child(
        mono(path.clone(), TYPE_MONO, p.text_primary.ink())
            .w_full()
            .wrap_anywhere(),
    );
    if copy.other_names > 0 {
        text = text.child(
            txt(
                i18n::plural("clean.duplicates.other_names", copy.other_names),
                TYPE_MICRO,
                p.warning.ink(),
            )
            .w_full()
            .wrap(),
        );
    }
    let mut line = row()
        .key(format!("dup/check/{path}"))
        .w_full()
        .px(8.0)
        .py(4.0)
        .gap(10.0)
        .radius(theme::RADIUS_MD)
        .focusable(!last)
        .role("checkbox")
        .label(path)
        .a11y_selected(chosen)
        .focus_ring(2.0, -2.0, p.focus_ring.ink())
        .child(
            // Level with the first line of the path.
            row().pt(1.0).child(if last {
                el().size(16.0, 16.0)
            } else {
                checkbox_mark(chosen, a)
            }),
        )
        .child(text.child(facts));
    // Leave the parent row enabled when `last` is true so child buttons (e.g. Reveal) remain clickable.
    // Selection is already blocked by omitting `on_press`, `focusable`, and hover/pointer styling.
    if !last {
        line = line
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .on_press(move |s: &mut AppState, _: &mut Tx| super::toggle(s, &id, &toggle_path));
    }
    if chosen {
        line = line.fill(p.selection.ink());
    }
    col().w_full().pb(2.0).child(line)
}

fn more_row(ui: &DuplicatesUi, set: &DuplicateSet, a: theme::Appearance) -> El {
    let shown = ui.shown.get(&set.id).copied().unwrap_or(COPIES_SHOWN);
    let left = set.copies.len().saturating_sub(shown);
    let id = set.id.clone();
    row().w_full().pl(28.0).child(small_button(
        format!("dup/more-button/{id}"),
        i18n::plural("clean.duplicates.more", left as u64),
        a,
        move |s, _| super::show_more(s, &id),
    ))
}

fn progress_text(ui: &DuplicatesUi) -> String {
    match ui.progress {
        Some(DuplicateProgress::Listing { files }) => {
            i18n::plural("clean.duplicates.listing", files)
        }
        Some(DuplicateProgress::Comparing { done, total, bytes }) => t_args(
            "clean.duplicates.comparing",
            &[
                ("done", done.to_string()),
                ("total", total.to_string()),
                ("size", i18n::size(bytes)),
            ],
        ),
        Some(DuplicateProgress::Checking { done, total }) => t_args(
            "clean.duplicates.checking",
            &[("done", done.to_string()), ("total", total.to_string())],
        ),
        None if ui.is_checking() => t("clean.duplicates.check_started"),
        None => t("clean.duplicates.started"),
    }
}

/// Totals of the finished search, including everything it left out.
fn summary_text(ui: &DuplicatesUi) -> String {
    let Some(summary) = ui.summary else {
        return String::new();
    };
    let mut parts = Vec::new();
    if summary.outcome != DuplicateOutcome::FolderUnreadable {
        parts.push(i18n::plural("clean.duplicates.searched", summary.files));
    }
    if summary.more_files {
        parts.push(t("clean.duplicates.more_files"));
    }
    if summary.more_sets {
        parts.push(i18n::plural(
            "clean.duplicates.more_sets",
            ui.sets.len() as u64,
        ));
    }
    if summary.cloud_only > 0 {
        parts.push(i18n::plural(
            "clean.duplicates.cloud_only",
            summary.cloud_only,
        ));
    }
    if summary.unreadable > 0 {
        parts.push(i18n::plural(
            "clean.duplicates.unreadable",
            summary.unreadable,
        ));
    }
    parts.join(" · ")
}

fn status_line(ui: &DuplicatesUi, a: theme::Appearance) -> El {
    let text = if ui.is_scanning() || ui.is_checking() {
        progress_text(ui)
    } else if ui.stopped {
        t("clean.duplicates.stopped")
    } else {
        summary_text(ui)
    };
    txt(text, TYPE_SMALL, a.palette().text_muted.ink())
        .key("dup/status")
        .w_full()
        .wrap()
}

fn footer(s: &AppState, idle: bool, cleaning: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.duplicates;
    let mut footer = row().w_full().center_y().gap(8.0);
    let (bytes, copies) = ui.selected_totals();
    if copies > 0 {
        footer = footer.child(
            txt(
                t_args(
                    &i18n::plural_key("clean.duplicates.selected", copies),
                    &[("count", copies.to_string()), ("size", i18n::size(bytes))],
                ),
                TYPE_SMALL_MEDIUM,
                p.text_secondary.ink(),
            )
            .key("dup/selected"),
        );
    }
    footer = footer.child(el().grow(1.0));
    if cleaning {
        footer = footer.child(
            danger_button(t("common.cancel"), a, |s, _| super::super::cancel_clean(s))
                .key("dup/cancel-op"),
        );
    } else if !idle {
        footer = footer.child(danger_button(t("common.stop"), a, |s, _| cancel(s)).key("dup/stop"));
    } else if ui.root.is_some() {
        let fresh = ui.summary.is_none() && !ui.stopped;
        footer = footer.child(if fresh {
            text_button(t("clean.duplicates.search"), a, true, |s, _| {
                super::start(s);
            })
            .key("dup/search")
        } else {
            outline_icon_button(
                t("clean.duplicates.search_again"),
                &icons::RELOAD,
                a,
                |s, _| super::start(s),
            )
            .key("dup/search")
        });
        if copies > 0 {
            footer = footer.child(
                text_button(t("ops.trash"), a, true, |s, _| request_trash(s)).key("dup/trash"),
            );
        }
    }
    footer.child(
        ghost_button(t("common.close"), p.text_secondary, a, |s, _| close(s))
            .key("clean/close")
            .autofocus(),
    )
}
