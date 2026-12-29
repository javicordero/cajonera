//! Rich preview renderers for Quick Look and the docked Preview panel:
//! formatted Markdown, virtualized archive trees, and off-thread font specimens.

use cajonera_core::preview::{
    ArchiveListing, FontSampleSize, MAX_SHOWN_MARKDOWN_BYTES, MarkdownBlock, MarkdownDoc,
    StyledText, TableAlign,
};
use rune::{Align, El, GrowthSpec, ScrollSpec, Span, col, el, rich, row};
use rune_kit::ScrollBar as _;

use crate::i18n::{t, t_args};
use crate::preview::RenderedFontSpecimen;
use crate::state::AppState;
use crate::theme::{
    self, TYPE_BODY, TYPE_HEADING, TYPE_MICRO, TYPE_MONO, TYPE_MONO_SMALL, TYPE_SMALL,
    TYPE_SMALL_MEDIUM,
};
use crate::views::{Ink, files, glyph, hairline, icons, mono, txt};

/// Converts a `cajonera_core` [`StyledText`] into a wrapping Rune `rich` text element
/// styled with Cajonera's active theme tokens.
fn styled_rich(
    styled: &StyledText,
    style: rune::tok::TextStyle,
    base_color: rune::Color,
    p: &theme::Palette,
) -> El {
    if styled.spans.is_empty() {
        return rune::text(styled.text.clone())
            .font(style)
            .color(base_color)
            .wrap()
            .w_full()
            .min_w(0.0);
    }
    let spans: Vec<Span> = styled
        .spans
        .iter()
        .map(|span| {
            let mut s = Span::new(span.start, span.end);
            if span.style.bold {
                s = s.bold();
            }
            if span.style.italic {
                s = s.italic();
            }
            if span.style.code {
                s = s
                    .mono()
                    .color(p.accent.ink())
                    .bg(p.surface_active.ink(), 2.0);
            }
            if span.style.link {
                s = s.color(p.accent.ink()).underline(p.accent.ink());
            }
            if span.style.strikethrough {
                s = s.color(p.text_muted.ink());
            }
            s
        })
        .collect();
    rich(styled.text.clone(), spans)
        .font(style)
        .color(base_color)
        .w_full()
        .min_w(0.0)
}

/// Renders a Markdown document either formatted or as plain source text.
pub(super) fn markdown_view(
    doc: &MarkdownDoc,
    raw: bool,
    appearance: theme::Appearance,
    quick: bool,
    plain_renderer: impl FnOnce(&str) -> El,
) -> El {
    if raw {
        return plain_renderer(&doc.raw);
    }
    let p = appearance.palette();
    let mut stack = col()
        .key(if quick {
            "quick-preview/markdown"
        } else {
            "inspector-markdown"
        })
        .w_full()
        .min_w(0.0)
        .pr(12.0)
        .gap(8.0);

    for block in &doc.blocks {
        stack = stack.child(render_markdown_block(block, &p));
    }

    if doc.truncated {
        let size = files::format_size(Some(MAX_SHOWN_MARKDOWN_BYTES as u64));
        stack = stack.child(
            txt(
                t_args("preview.truncated", &[("size", size)]),
                TYPE_SMALL,
                p.text_muted.ink(),
            )
            .pt(4.0),
        );
    }

    col()
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .clip_rounded(2.0)
        .scroll(ScrollSpec::default())
        .child(stack)
        .scroll_bar_styled(p.scroll_bar_style())
}

fn render_markdown_block(block: &MarkdownBlock, p: &theme::Palette) -> El {
    match block {
        MarkdownBlock::Heading { level, content } => {
            let (size, lh) = match level {
                1 => (20.0, 26.0),
                2 => (17.0, 23.0),
                3 => (15.0, 20.0),
                _ => (13.0, 18.0),
            };
            let style = rune::tok::TextStyle::new(size, 600.0).lh(lh);
            let color = if *level <= 3 {
                p.text_primary.ink()
            } else {
                p.text_secondary.ink()
            };
            let mut box_el = col()
                .w_full()
                .min_w(0.0)
                .pt(if *level <= 2 { 6.0 } else { 2.0 })
                .gap(4.0)
                .child(styled_rich(content, style, color, p));
            if *level <= 2 {
                box_el = box_el.child(hairline(p.border_subtle.ink()));
            }
            box_el
        }
        MarkdownBlock::Paragraph(content) => {
            styled_rich(content, TYPE_BODY.rune(), p.text_primary.ink(), p)
        }
        MarkdownBlock::CodeBlock { language, code } => {
            let mut card = col()
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(8.0)
                .gap(4.0)
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border_subtle.ink());
            if let Some(lang) = language {
                card = card.child(mono(lang.clone(), TYPE_MICRO, p.text_muted.ink()));
            }
            card.child(
                mono(code.clone(), TYPE_MONO, p.text_primary.ink())
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
        }
        MarkdownBlock::ListItem {
            depth,
            ordered,
            checked,
            content,
        } => {
            let indent = f32::from(*depth) * 16.0;
            let marker: El = match checked {
                Some(true) => row()
                    .size(14.0, 14.0)
                    .mt(2.0)
                    .center()
                    .radius(theme::RADIUS_XS)
                    .fill(p.accent.ink())
                    .child(txt("\u{2713}", TYPE_MICRO, p.text_on_accent.ink())),
                Some(false) => row()
                    .size(14.0, 14.0)
                    .mt(2.0)
                    .radius(theme::RADIUS_XS)
                    .fill(p.surface_inset.ink())
                    .border(1.0, p.border_strong.ink()),
                None => match ordered {
                    Some(n) => {
                        mono(format!("{n}."), TYPE_SMALL_MEDIUM, p.text_muted.ink()).min_w(18.0)
                    }
                    None => txt(
                        if *depth == 0 { "\u{2022}" } else { "\u{25e6}" },
                        TYPE_BODY,
                        p.accent.ink(),
                    )
                    .w(12.0),
                },
            };
            let text_color = if *checked == Some(true) {
                p.text_muted.ink()
            } else {
                p.text_primary.ink()
            };
            row()
                .w_full()
                .min_w(0.0)
                .pl(indent)
                .gap(8.0)
                .child(marker)
                .child(
                    styled_rich(content, TYPE_BODY.rune(), text_color, p)
                        .grow(1.0)
                        .min_w(0.0),
                )
        }
        MarkdownBlock::Blockquote { depth, content } => {
            let indent = f32::from(depth.saturating_sub(1)) * 12.0;
            row().w_full().min_w(0.0).pl(indent).child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .py(4.0)
                    .px(10.0)
                    .gap(10.0)
                    .radius(theme::RADIUS_SM)
                    .fill(p.surface.ink())
                    .border_sides([0.0, 0.0, 0.0, 3.0], p.accent.ink())
                    .child(styled_rich(
                        content,
                        TYPE_BODY.rune().italic(),
                        p.text_secondary.ink(),
                        p,
                    )),
            )
        }
        MarkdownBlock::ThematicBreak => col().w_full().py(4.0).child(hairline(p.border.ink())),
        MarkdownBlock::Table {
            headers,
            alignments,
            rows,
        } => {
            let align_of = |idx: usize| match alignments.get(idx).copied().unwrap_or_default() {
                TableAlign::Left => Align::Start,
                TableAlign::Center => Align::Center,
                TableAlign::Right => Align::End,
            };
            let mut table = col()
                .w_full()
                .min_w(0.0)
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border_subtle.ink());

            let mut header_row = row()
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .fill(p.surface.ink());
            for (idx, cell) in headers.iter().enumerate() {
                header_row = header_row.child(
                    styled_rich(cell, TYPE_SMALL_MEDIUM.rune(), p.text_primary.ink(), p)
                        .align(align_of(idx))
                        .grow(1.0)
                        .min_w(0.0),
                );
            }
            table = table.child(header_row);

            for (row_idx, cells) in rows.iter().enumerate() {
                table = table.child(hairline(p.border_subtle.ink()));
                let mut tr = row().w_full().px(8.0).py(5.0).gap(8.0);
                if row_idx % 2 == 1 {
                    tr = tr.fill(p.surface.ink().alpha(0.45));
                }
                for (idx, cell) in cells.iter().enumerate() {
                    tr = tr.child(
                        styled_rich(cell, TYPE_SMALL.rune(), p.text_secondary.ink(), p)
                            .align(align_of(idx))
                            .grow(1.0)
                            .min_w(0.0),
                    );
                }
                table = table.child(tr);
            }
            table
        }
    }
}

/// Renders an archive summary header and a virtualized scrollable directory tree.
pub(super) fn archive_view(
    listing: &ArchiveListing,
    appearance: theme::Appearance,
    quick: bool,
) -> El {
    let p = appearance.palette();
    let summary = t_args(
        "preview.archive.summary",
        &[
            ("files", listing.file_count.to_string()),
            ("folders", listing.dir_count.to_string()),
            (
                "size",
                files::format_size(Some(listing.total_uncompressed_bytes)),
            ),
        ],
    );

    let mut header = row()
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
                .child(mono(listing.format, TYPE_MICRO, p.accent.ink())),
        )
        .child(
            txt(summary, TYPE_SMALL, p.text_secondary.ink())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );

    if listing.truncated {
        header = header.child(txt(
            t_args(
                "preview.archive.truncated",
                &[("count", listing.rows.len().to_string())],
            ),
            TYPE_MICRO,
            p.warning.ink(),
        ));
    }

    if listing.rows.is_empty() {
        return col()
            .key(if quick {
                "quick-preview/archive"
            } else {
                "inspector-archive"
            })
            .w_full()
            .min_h(0.0)
            .grow(1.0)
            .gap(8.0)
            .child(header)
            .child(el().w_full().grow(1.0).center().child(txt(
                t("preview.archive.empty"),
                TYPE_BODY,
                p.text_muted.ink(),
            )));
    }

    let rows_data = listing.rows.clone();
    let row_h = 24.0;
    let accent = p.accent.ink();
    let primary = p.text_primary.ink();
    let secondary = p.text_secondary.ink();
    let muted = p.text_muted.ink();

    let tree = col()
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            rows_data.len(),
            row_h,
            |_: &AppState, i| i.to_string().into(),
            move |_: &AppState, i| {
                let item = &rows_data[i];
                let indent = f32::from(item.depth.min(12)) * 14.0;
                let mut line = row()
                    .w_full()
                    .h(row_h)
                    .pl(6.0 + indent)
                    .pr(12.0)
                    .gap(6.0)
                    .center_y()
                    .child(glyph(
                        if item.is_dir {
                            &icons::FOLDER
                        } else {
                            &icons::DOCUMENT
                        },
                        13.0,
                        if item.is_dir { accent } else { muted },
                    ))
                    .child(
                        txt(
                            item.name.clone(),
                            if item.is_dir {
                                TYPE_SMALL_MEDIUM
                            } else {
                                TYPE_SMALL
                            },
                            if item.is_dir { primary } else { secondary },
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    );
                if !item.is_dir {
                    line = line.child(mono(
                        files::format_size(Some(item.size)),
                        TYPE_MONO_SMALL,
                        muted,
                    ));
                }
                line
            },
        )
        .virtual_overscan(2.0, 2.0);

    col()
        .key(if quick {
            "quick-preview/archive"
        } else {
            "inspector-archive"
        })
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .gap(8.0)
        .child(header)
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
                .scroll(ScrollSpec::default())
                .child(tree)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
}

/// Renders an off-thread rasterized font specimen with family metadata and multi-size samples.
pub(super) fn font_view(
    specimen: &RenderedFontSpecimen,
    appearance: theme::Appearance,
    quick: bool,
) -> El {
    let p = appearance.palette();

    let mut meta_badges = row().gap(6.0).center_y().child(
        row()
            .px(6.0)
            .py(2.0)
            .radius(theme::RADIUS_SM)
            .fill(p.accent_muted.ink())
            .child(mono(specimen.format, TYPE_MICRO, p.accent.ink())),
    );
    if let Some(sub) = &specimen.subfamily {
        meta_badges = meta_badges.child(txt(sub.clone(), TYPE_SMALL, p.text_secondary.ink()));
    }
    meta_badges = meta_badges.child(txt(
        t_args(
            "preview.font.glyphs",
            &[("count", specimen.glyph_count.to_string())],
        ),
        TYPE_SMALL,
        p.text_muted.ink(),
    ));

    let header = col()
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(4.0)
        .radius(theme::RADIUS_MD)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .child(
            txt(specimen.family.clone(), TYPE_HEADING, p.text_primary.ink())
                .w_full()
                .truncate(),
        )
        .child(meta_badges);

    let mut samples = col().w_full().min_w(0.0).pr(12.0).gap(12.0);
    for line in &specimen.lines {
        let caption = match line.kind {
            FontSampleSize::Symbols => t("preview.font.symbols"),
            _ => format!("{} pt", line.size_pt),
        };
        samples = samples.child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(mono(caption, TYPE_MICRO, p.text_muted.ink()))
                .child(
                    el().w_full()
                        .max_w(line.width)
                        .h(line.height)
                        .pixels_fit(&line.pixels, rune::SurfaceFit::Fit),
                )
                .child(hairline(p.border_subtle.ink())),
        );
    }

    col()
        .key(if quick {
            "quick-preview/font"
        } else {
            "inspector-font"
        })
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .grow(1.0)
        .gap(10.0)
        .child(header)
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .min_h(0.0)
                .grow(1.0)
                .clip_rounded(2.0)
                .scroll(ScrollSpec::default())
                .child(samples)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
}

/// Compact toggle pill for switching between rendered Markdown and plain text.
pub(super) fn markdown_mode_toggle(raw: bool, appearance: theme::Appearance, quick: bool) -> El {
    let p = appearance.palette();
    let label = if raw {
        t("preview.markdown.rendered")
    } else {
        t("preview.markdown.plain")
    };
    row()
        .key(if quick {
            "quick-preview/markdown-toggle"
        } else {
            "inspector/markdown-toggle"
        })
        .h(24.0)
        .px(8.0)
        .center()
        .radius(theme::RADIUS_SM)
        .fill(if raw {
            p.accent_muted.ink()
        } else {
            p.surface.ink()
        })
        .border(1.0, p.border_subtle.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focusable(true)
        .role("button")
        .label(label.clone())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut AppState, _: &mut rune::Tx| {
            s.preview.toggle_markdown_raw();
        })
        .child(txt(
            label,
            TYPE_MICRO,
            if raw {
                p.accent.ink()
            } else {
                p.text_secondary.ink()
            },
        ))
}
