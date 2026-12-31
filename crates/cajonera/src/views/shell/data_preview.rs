//! Tables and JSON trees in Quick Look and the docked Preview panel.

use std::borrow::Cow;
use std::sync::Arc;

use cajonera_core::preview::{JsonKind, JsonLabel, JsonNode, JsonTree, Table};
use rune::{Align, El, GrowthSpec, KeyEvent, ScrollSpec, Span, Tx, col, el, rich, row};
use rune_kit::ScrollBar as _;

use super::text_preview::{advance, notice};
use crate::highlight::Ink as Code;
use crate::i18n::{plural, t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_MICRO, TYPE_MONO, TYPE_SMALL, TYPE_SMALL_MEDIUM};
use crate::views::{Ink, glyph, icons, mono, txt};

/// Most characters drawn of a cell or a value: each stays on one line.
const MAX_DRAWN: usize = 300;

/// `text` on one line, cut when long.
fn one_line(text: &str) -> String {
    let mut chars = text.chars();
    let mut line: String = chars
        .by_ref()
        .take(MAX_DRAWN)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line
}

/// Rows and columns under a header that stays in place, with the row numbers at the side.
pub(super) fn table_view(
    table: &Arc<Table>,
    appearance: theme::Appearance,
    quick: bool,
    zoom: f32,
) -> El {
    const PAD: f32 = 8.0;
    let p = appearance.palette();
    let font = TYPE_SMALL.scaled(zoom);
    let head = TYPE_SMALL_MEDIUM.scaled(zoom);
    let row_h = 24.0 * zoom;
    let digit = advance(font.rune());
    let numbers = (table.rows().max(10).ilog10() + 1) as f32 * digit + PAD * 2.0;
    let widths: Vec<f32> = table
        .widths
        .iter()
        // A little more than the digits take, for wider letters.
        .map(|chars| (*chars as f32 * 1.08).clamp(4.0, 44.0) * digit + PAD * 2.0)
        .collect();
    let total = numbers + widths.iter().sum::<f32>();

    let mut summary = row()
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .child(
            row()
                .px(6.0)
                .py(2.0)
                .radius(theme::RADIUS_SM)
                .fill(p.accent_muted.ink())
                .child(mono(
                    if table.delimiter == '\t' {
                        "TSV"
                    } else {
                        "CSV"
                    },
                    TYPE_MICRO,
                    p.accent.ink(),
                )),
        )
        .child(
            txt(
                [
                    plural("preview.table.rows", table.rows() as u64),
                    plural("preview.table.columns", table.columns as u64),
                ]
                .join("  \u{b7}  "),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        );
    for (cut, label, count) in [
        (table.truncated, "preview.table.rows_shown", table.rows()),
        (
            widths.len() < table.columns,
            "preview.table.columns_shown",
            widths.len(),
        ),
    ] {
        if cut {
            let label = t_args(label, &[("count", count.to_string())]);
            summary = summary.child(txt(label, TYPE_MICRO, p.warning.ink()).truncate());
        }
    }

    let selection = p.text_selection().ink();
    let rows = {
        let table = table.clone();
        move |_: &AppState, i: usize| {
            let header = i == 0;
            let fill = match i {
                0 => p.surface,
                _ if i.is_multiple_of(2) => p.surface_inset.mix(p.surface, 0.6),
                _ => p.surface_inset,
            };
            let number = if header { String::new() } else { i.to_string() };
            let mut line = row()
                .w(total)
                .h(row_h)
                .center_y()
                .role("row")
                .fill(fill.ink())
                .child(
                    row()
                        .w(numbers)
                        .h_full()
                        .px(PAD)
                        .center_y()
                        .fill(fill.ink())
                        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.ink())
                        .sticky_left(0.0)
                        .child(
                            txt(number, font, p.text_muted.ink())
                                .w_full()
                                .align(Align::End),
                        ),
                );
            for (column, width) in widths.iter().enumerate() {
                let text = table.cell(i, column).unwrap_or(Cow::Borrowed(""));
                let (font, color) = if header {
                    (head, p.text_primary)
                } else {
                    (font, p.text_secondary)
                };
                line = line.child(
                    row().w(*width).px(PAD).child(
                        txt(one_line(&text), font, color.ink())
                            .role(if header { "columnheader" } else { "cell" })
                            .selectable(true)
                            .selection_color(selection)
                            .w_full()
                            .min_w(0.0)
                            .truncate(),
                    ),
                );
            }
            if header {
                line = line
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border.ink())
                    .sticky_top(0.0);
            }
            line
        }
    };
    let grid = col()
        .w(total)
        .growth(GrowthSpec::default())
        .virtual_rows(
            table.rows() + 1,
            row_h,
            |_: &AppState, i| i.to_string().into(),
            rows,
        )
        .virtual_overscan(0.5, 0.5)
        .virtual_sticky_headers([0])
        .selection_group(true)
        .selection_enabled(quick);

    let bar = p.scroll_bar_style();
    col()
        .key(if quick {
            "quick-preview/table"
        } else {
            "inspector-table"
        })
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .gap(8.0)
        .child(summary)
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .min_h(0.0)
                .grow(1.0)
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border_subtle.ink())
                .clip_rounded(theme::RADIUS_MD)
                .child(
                    col()
                        .key(if quick {
                            "quick-preview/table-rows"
                        } else {
                            "inspector/table-rows"
                        })
                        .w_full()
                        .min_w(0.0)
                        .min_h(0.0)
                        .grow(1.0)
                        .scroll_xy()
                        .child(grid)
                        .scroll_bars_xy_styled(bar, bar.horizontal()),
                ),
        )
}

/// The text of a value and its colours: its name or place, and what it is.
fn json_row(json: &JsonTree, node: &JsonNode, p: &theme::Palette) -> (String, Vec<Span>) {
    let text = &*json.source.text;
    let mut line = String::new();
    let mut spans = Vec::new();
    match node.label {
        JsonLabel::Root => {}
        JsonLabel::Name(start, end) => {
            line = one_line(&text[start as usize..end as usize]);
            spans.push(Span::new(0, line.len()).color(p.code(Code::Name).ink()));
        }
        JsonLabel::Index(at) => {
            line = at.to_string();
            spans.push(Span::new(0, line.len()).color(p.text_muted.ink()));
        }
    }
    if !line.is_empty() {
        line.push_str(": ");
    }
    let start = line.len();
    let value = || one_line(&text[node.start as usize..node.end as usize]);
    let (value, color) = match node.kind {
        JsonKind::Object if node.children == 0 => ("{}".to_owned(), p.text_muted),
        JsonKind::Array if node.children == 0 => ("[]".to_owned(), p.text_muted),
        JsonKind::Object => (format!("{{ {} }}", node.children), p.text_muted),
        JsonKind::Array => (format!("[ {} ]", node.children), p.text_muted),
        JsonKind::String => (value(), p.code(Code::Text)),
        JsonKind::Number => (value(), p.code(Code::Number)),
        JsonKind::Word => (value(), p.code(Code::Keyword)),
    };
    line.push_str(&value);
    spans.push(Span::new(start, line.len()).color(color.ink()));
    (line, spans)
}

/// The values of a JSON file, which open and close with the pointer or, once the tree has the
/// focus, with the arrows.
pub(super) fn json_view(
    s: &AppState,
    json: &JsonTree,
    appearance: theme::Appearance,
    quick: bool,
    zoom: f32,
) -> El {
    /// Deeper values keep this indent, so that they still fit.
    const MAX_INDENT: u16 = 24;
    let p = appearance.palette();
    let font = TYPE_MONO.scaled(zoom);
    let row_h = 20.0 * zoom;
    let key = if quick {
        "quick-preview/json"
    } else {
        "inspector-json"
    };
    let shown = s.preview.tree.rows().clone();
    let count = shown.len();
    let cursor = s.preview.tree.cursor();
    let selection = p.text_selection().ink();
    let json = json.clone();
    let truncated = json.truncated.then_some(json.nodes.len());
    let rows = move |s: &AppState, i: usize| {
        let node = &json.nodes[shown[i] as usize];
        let open = s.preview.tree.is_open(i);
        let (text, spans) = json_row(&json, node, &p);
        let mut line = row()
            .w_full()
            .h(row_h)
            .pl(4.0 + f32::from(node.depth.min(MAX_INDENT)) * 14.0 * zoom)
            .pr(12.0)
            .gap(4.0)
            .center_y()
            .radius(theme::RADIUS_XS)
            .role("treeitem")
            .level(u32::from(node.depth) + 1)
            .label(text.clone());
        let mut fold = el().size(14.0 * zoom, row_h).center();
        if let Some(open) = open {
            let icon = if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            };
            fold = fold.child(glyph(icon, 11.0 * zoom, p.text_muted.ink()));
            line = line
                .expanded(open)
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.preview.tree.toggle(i);
                    tx.focus(key, false);
                });
        }
        if cursor == Some(i) {
            line = line.fill(p.selection.ink()).a11y_selected(true);
        }
        line.child(fold).child(
            rich(text, spans)
                .font(font.rune().mono())
                .color(p.text_secondary.ink())
                .selectable(true)
                .selection_color(selection)
                .min_w(0.0)
                .truncate(),
        )
    };
    let tree = col()
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(count, row_h, |_: &AppState, i| i.to_string().into(), rows)
        .virtual_overscan(0.5, 0.5)
        .selection_group(true)
        .selection_enabled(quick);
    let view = col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .py(4.0)
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border_subtle.ink())
        .clip_rounded(theme::RADIUS_MD)
        .role("tree")
        .label(t("preview.mode.tree"))
        .focusable(true)
        .focus_ring(2.0, -1.0, p.focus_ring.ink())
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let mods = ev.mods;
            if mods.ctrl || mods.cmd || mods.alt || mods.shift || !s.preview.tree.key(&ev.key) {
                return false;
            }
            if let Some(row) = s.preview.tree.cursor() {
                tx.scroll_into_view(format!("{key}/{row}"));
            }
            true
        })
        .scroll(ScrollSpec::default())
        .child(tree)
        .scroll_bar_styled(p.scroll_bar_style());
    let Some(count) = truncated else {
        return view;
    };
    let label = t_args("preview.archive.truncated", &[("count", count.to_string())]);
    col()
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .gap(8.0)
        .child(view)
        .child(notice(label, p.warning))
}
