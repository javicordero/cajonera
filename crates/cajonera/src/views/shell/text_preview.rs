//! Text in Quick Look and the docked Preview panel: code with its colours and line numbers, and
//! any other text as it is.

use std::ops::Range;
use std::sync::Arc;

use cajonera_core::preview::MAX_SHOWN_TEXT_BYTES;
use rune::{Align, El, GrowthSpec, ScrollSpec, Span, Tx, col, rich, row};
use rune_kit::ScrollBar as _;

use crate::i18n::t_args;
use crate::preview::{TAB, TextDoc};
use crate::state::AppState;
use crate::theme::{self, TYPE_MONO, TYPE_SMALL};
use crate::views::{Ink, files, metrics, mono, txt};

/// Height of a line of information over or under the content.
const NOTICE: f32 = 24.0;

/// Room between the line numbers and the text.
const GUTTER_GAP: f32 = 12.0;

/// How wide a character of `font` is.
pub(super) fn advance(font: rune::tok::TextStyle) -> f32 {
    rune::text::measure("0", &[], font, None).0.max(1.0)
}

/// Room for the content of the docked panel.
fn panel_width(s: &AppState) -> f32 {
    s.shell
        .inspector_width
        .clamp(metrics::INSPECTOR_MIN, metrics::INSPECTOR_MAX)
        - 24.0
}

/// A line that says something about the preview.
pub(super) fn notice(label: String, color: theme::Color) -> El {
    row()
        .w_full()
        .h(NOTICE)
        .center_y()
        .child(txt(label, TYPE_SMALL, color.ink()).min_w(0.0).truncate())
}

/// `text` drawn as one row: its tabs as spaces, and its colours where they end up.
fn drawn(doc: &TextDoc, range: &Range<usize>, p: &theme::Palette) -> (String, Vec<Span>) {
    let raw = &doc.text()[range.clone()];
    let marks = doc.marks_in(range);
    if marks.is_empty() {
        return (raw.replace('\t', TAB), Vec::new());
    }
    let mut out = String::with_capacity(raw.len());
    let mut done = 0;
    let mut spans = Vec::with_capacity(marks.len());
    let mut up_to = |out: &mut String, at: usize| {
        for (i, part) in raw[done..at].split('\t').enumerate() {
            if i > 0 {
                out.push_str(TAB);
            }
            out.push_str(part);
        }
        done = at;
        out.len()
    };
    for mark in marks {
        let start = (mark.start as usize).max(range.start) - range.start;
        let end = (mark.end as usize).min(range.end) - range.start;
        let start = up_to(&mut out, start);
        let end = up_to(&mut out, end);
        spans.push(Span::new(start, end).color(p.code(mark.ink).ink()));
    }
    up_to(&mut out, raw.len());
    (out, spans)
}

/// Where byte `drawn` of a row is in the text, whose tabs are drawn as spaces.
fn source_offset(text: &str, row: Range<usize>, drawn: usize) -> usize {
    let mut width = 0;
    for (at, ch) in text[row.clone()].char_indices() {
        if width >= drawn {
            return row.start + at;
        }
        width += if ch == '\t' { TAB.len() } else { ch.len_utf8() };
    }
    row.end
}

/// A short message in place of the content.
pub(super) fn message(s: &AppState, text: &str, p: &theme::Palette, quick: bool) -> El {
    text_view(s, &Arc::new(TextDoc::plain(text)), p, quick)
}

/// The text of a file. Only the rows in sight are built.
pub(super) fn text_view(s: &AppState, doc: &Arc<TextDoc>, p: &theme::Palette, quick: bool) -> El {
    let key = if quick {
        "quick-preview/text"
    } else {
        "inspector-text"
    };
    let (font, room) = if quick {
        let width = (s.window_size.get().0 - 48.0).clamp(1.0, 720.0) - 48.0;
        (TYPE_MONO.scaled(s.preview_zoom.factor()), width)
    } else {
        (TYPE_MONO, panel_width(s) - 12.0)
    };
    let line_h = font.line_height;
    let advance = advance(font.rune().mono());
    let numbers = if doc.numbered {
        (doc.lines.max(10).ilog10() + 1) as f32 * advance
    } else {
        0.0
    };
    let gutter = if doc.numbered { GUTTER_GAP } else { 0.0 };
    let columns = ((room - numbers - gutter) / advance).floor().max(1.0) as usize;
    let rows = doc.rows(columns);

    let palette = *p;
    let selection = p.text_selection().ink();
    let failing = doc.error.map(|error| error.line as u32);
    // The same rows hold other text after a zoom or in another file.
    let revision = {
        use std::hash::{Hash as _, Hasher as _};
        let mut hash = std::hash::DefaultHasher::new();
        (
            s.selected_entry().map(|entry| entry.path()),
            doc.text().len(),
            rows.len(),
            font.size.to_bits(),
        )
            .hash(&mut hash);
        hash.finish()
    };
    let line = {
        let (doc, rows) = (doc.clone(), rows.clone());
        // The row of the failing line is marked whole, also where it wraps.
        let failed = failing.and_then(|line| {
            let first = rows.iter().position(|row| row.line == Some(line))?;
            let after = rows[first + 1..].iter().position(|row| row.line.is_some());
            Some(first..after.map_or(rows.len(), |n| first + 1 + n))
        });
        move |_: &AppState, i: usize| {
            let (text, spans) = drawn(&doc, &rows[i].range, &palette);
            let bad = failed.as_ref().is_some_and(|rows| rows.contains(&i));
            let text = rich(text, spans)
                .font(font.rune().mono())
                .color(palette.text_secondary.ink())
                .selectable(true)
                .selection_color(selection)
                .h(line_h)
                .truncate();
            if !doc.numbered {
                return text.w_full().pr(12.0);
            }
            let number = rows[i].line.map_or_else(String::new, |n| n.to_string());
            let color = if bad {
                palette.danger
            } else {
                palette.text_muted
            };
            let line = row()
                .w_full()
                .h(line_h)
                .pr(12.0)
                .gap(GUTTER_GAP)
                .child(mono(number, font, color.ink()).w(numbers).align(Align::End))
                .child(text.grow(1.0).min_w(0.0));
            if bad {
                line.fill(palette.danger_muted.ink())
            } else {
                line
            }
        }
    };
    let content = col()
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            rows.len(),
            line_h,
            |_: &AppState, i| i.to_string().into(),
            line,
        )
        .virtual_overscan(0.0, 0.0)
        .selection_group(true)
        .selection_enabled(quick)
        // As it is in the file: without the breaks of the wrapping and with its tabs.
        .virtual_document_copy(revision, {
            let (doc, rows) = (doc.clone(), rows.clone());
            move |range| {
                let at = |end: &rune::VirtualDocumentEndpoint| {
                    let row = rows.get(end.row_index())?.range.clone();
                    Some(source_offset(doc.text(), row, end.byte_offset()))
                };
                Some(
                    doc.text()
                        .get(at(range.start())?..at(range.end())?)?
                        .to_owned(),
                )
            }
        });

    let notices = usize::from(doc.error.is_some()) + usize::from(doc.truncated);
    let mut view = col().key(key).w_full().min_w(0.0).min_h(0.0);
    view = if quick {
        // Whole lines only.
        let height = (s.window_size.get().1 - 48.0).clamp(1.0, 540.0) - 100.0;
        let height = (height - notices as f32 * (NOTICE + 8.0)).max(0.0);
        view.h((height / line_h).floor() * line_h)
    } else {
        view.grow(1.0)
    };
    let view = view
        .clip_rounded(2.0)
        .scroll(ScrollSpec::default())
        .child(content)
        .scroll_bar_styled(p.scroll_bar_style());
    if notices == 0 {
        return view;
    }
    let mut all = col().w_full().min_w(0.0).min_h(0.0).gap(8.0);
    if !quick {
        all = all.grow(1.0);
    }
    if let Some(error) = doc.error {
        let label = t_args(
            "preview.json.invalid",
            &[
                ("line", error.line.to_string()),
                ("column", error.column.to_string()),
            ],
        );
        let at = rows.iter().position(|row| row.line == failing);
        let mut line = notice(label.clone(), p.danger)
            .key(if quick {
                "quick-preview/json-error"
            } else {
                "inspector/json-error"
            })
            .px(8.0)
            .radius(theme::RADIUS_SM)
            .fill(p.danger_muted.ink());
        // It leads to the line, unless that is past what is shown.
        if let Some(at) = at {
            line = line
                .focusable(true)
                .role("button")
                .label(label)
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |_: &mut AppState, tx: &mut Tx| {
                    let y = at.saturating_sub(4) as f32 * line_h;
                    tx.scroll_to_instant(key, 0.0, y);
                });
        }
        all = all.child(line);
    }
    all = all.child(view);
    if doc.truncated {
        let size = files::format_size(Some(MAX_SHOWN_TEXT_BYTES as u64));
        let label = t_args("preview.truncated", &[("size", size)]);
        all = all.child(notice(label, p.text_muted));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::{Ink as Code, Mark};

    #[test]
    fn drawn_tabs_are_one_character_of_the_text() {
        let text = "\té\tx";
        for (drawn, source) in [(0, 0), (4, 1), (6, 3), (10, 4), (11, 5)] {
            assert_eq!(source_offset(text, 0..5, drawn), source, "{drawn}");
        }
    }

    #[test]
    fn colours_follow_the_text_past_its_tabs() {
        let mut doc = TextDoc::plain("a\tbc\té = 1");
        let ink = Code::Number;
        doc.marks = vec![
            Mark {
                start: 0,
                end: 4,
                ink,
            },
            Mark {
                start: 5,
                end: 7,
                ink,
            },
        ];
        let spans = |range| {
            let (text, spans) = drawn(&doc, &range, &theme::DARK);
            let runs: Vec<_> = spans
                .iter()
                .map(|span| text[span.start as usize..span.end as usize].to_owned())
                .collect();
            (text, runs)
        };
        let whole = spans(0..11);
        assert_eq!(whole.0, "a    bc    é = 1");
        assert_eq!(whole.1, ["a    bc", "é"]);
        assert_eq!(spans(2..5), ("bc    ".to_owned(), vec!["bc".to_owned()]));
    }
}
