//! Spring-loaded folder cascade panels drawn above the shell while a file drag is active.
//!
//! Each panel is anchored to the row that opened it (a main file-view row or a row of the
//! previous panel). The panel (and therefore its whole listing) and its folder rows are
//! in-app payload drop targets; the actual state transitions live in [`crate::files_drag`].

use cajonera_core::FileEntry;
use rune::{
    Align, Curve, Easing, El, PayloadHover, PointerEvent, ScrollSpec, Side, Transition, Tx, col,
    row,
};

use super::{Ink, glyph, icons, txt};
use crate::files_drag::{self, CascadeEntries, CascadeLevel, FileDrag};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_MICRO, TYPE_SMALL};
use crate::views::files::format_modified;

/// Air between the anchor folder and the first panel.
const FIRST_GAP: f32 = 8.0;
/// Air between consecutive cascade panels: they sit practically together.
const PANEL_GAP: f32 = 4.0;

/// Absolute window positions for the whole cascade, or `None` per level when
/// the first anchor's rect is not known yet (the view falls back to
/// `anchored_fit` then). The chain keeps the first panel's direction and
/// every panel stays where it first opened — opening a deeper level never
/// moves the ones already up. A level whose slot would leave the window
/// also falls back to `anchored_fit` (which flips just that panel).
fn chain_positions(s: &AppState) -> Vec<Option<(f32, f32)>> {
    let levels = &s.drag.levels;
    let Some(first) = levels.first() else {
        return Vec::new();
    };
    let Some(rect) = s.drag.anchor_rects.get(&first.anchor).copied() else {
        return vec![None; levels.len()];
    };
    // In Details/List the first panel drops below the folder row (like a
    // menu) and the chain continues rightward from there; in Icons it opens
    // beside the tile, in the direction the first panel chose.
    let down_first =
        first.anchor.starts_with("details/anchor/") || first.anchor.starts_with("list/anchor/");
    let dir: f32 = if down_first || !first.left { 1.0 } else { -1.0 };
    let step = files_drag::PANEL_WIDTH + PANEL_GAP;
    let w = s.drag.window_w;
    let x0 = if down_first {
        let max_x = if w > 0.0 {
            (w - 8.0 - files_drag::PANEL_WIDTH).max(8.0)
        } else {
            rect[0]
        };
        rect[0].min(max_x)
    } else if first.left {
        rect[0] - FIRST_GAP - files_drag::PANEL_WIDTH
    } else {
        rect[0] + rect[2] + FIRST_GAP
    };
    let mut positions = Vec::with_capacity(levels.len());
    // Center the first entry on a text anchor so the panel clears the
    // next filename. Tall grid tiles keep their top alignment. A downward
    // first panel instead starts just below the anchor row.
    let row_center = files_drag::BODY_TOP + files_drag::ROW_H * 0.5;
    let mut y = if down_first {
        rect[1] + rect[3] + FIRST_GAP
    } else {
        (rect[1] + (rect[3] * 0.5 - row_center).min(0.0)).max(0.0)
    };
    for (index, level) in levels.iter().enumerate() {
        if index > 0 {
            y += files_drag::BODY_TOP
                + level.anchor_index.map_or(0.0, |idx| {
                    idx as f32 * (files_drag::ROW_H + files_drag::ROW_GAP)
                });
        }
        let x = x0 + dir * index as f32 * step;
        let fits = w <= 0.0
            || (dir > 0.0 && x + files_drag::PANEL_WIDTH <= w - 8.0)
            || (dir < 0.0 && x >= 8.0);
        positions.push(if fits { Some((x, y)) } else { None });
    }
    positions
}

/// Every open cascade panel, outermost first, for mounting at the shell root.
pub(super) fn panels(s: &AppState, appearance: theme::Appearance) -> Vec<El> {
    let positions = chain_positions(s);
    s.drag
        .levels
        .iter()
        .enumerate()
        .map(|(level, cascade)| {
            panel(
                s,
                level,
                cascade,
                positions.get(level).copied().flatten(),
                appearance,
            )
        })
        .collect()
}

fn panel(
    s: &AppState,
    level: usize,
    cascade: &CascadeLevel,
    position: Option<(f32, f32)>,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let is_target = s.drag.target.as_deref() == Some(cascade.dir.as_path());

    let accept_dir = cascade.dir.clone();
    let hover_dir = cascade.dir.clone();
    let hover_anchor = cascade.anchor.clone();
    let drop_dir = cascade.dir.clone();

    let mut panel = col()
        .key(cascade.key.clone())
        .w(files_drag::PANEL_WIDTH)
        .max_h(files_drag::PANEL_HEIGHT)
        .padding(4.0)
        .gap(2.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(
            1.0,
            if is_target {
                p.accent.ink()
            } else {
                p.border.ink()
            },
        )
        // Keep the full clearance even when anchored_fit flips the panel.
        // Fade the surface in place while the listing settles inside it.
        .transition(Transition::opacity())
        .transition_motion(
            Curve::tween(0.18, Easing::EASE_OUT),
            Curve::tween(0.12, Easing::EASE_IN),
        )
        .accepts_payload(move |_s: &AppState, payload: &rune::DragPayload| {
            files_drag::accepts_payload(payload, &accept_dir)
        })
        .on_payload_hover(move |s: &mut AppState, hover: &PayloadHover, tx: &mut Tx| {
            files_drag::hover(
                s,
                &hover_dir,
                &hover_anchor,
                Some(level),
                false,
                hover.over(),
                tx,
            );
            // Track where in this listing the drop would land, so the gap can
            // push the rows below it down while the drag hovers here.
            if hover.over()
                && let Some(point) = hover.point()
            {
                let label = hover
                    .downcast_ref::<FileDrag>()
                    .map(|drag| drag.label())
                    .unwrap_or_default();
                files_drag::hover_insert(s, level, point.y, &label);
            }
        })
        .on_payload_drop(
            move |s: &mut AppState, payload: &rune::DragPayload, _: PointerEvent, tx: &mut Tx| {
                let Some(drag) = payload.downcast_ref::<FileDrag>() else {
                    return;
                };
                let mods = tx.mods();
                files_drag::drop_on_target(s, drag, &drop_dir, mods.ctrl || mods.cmd);
            },
        );

    // Placement: absolute chain position when known; the anchored fallback
    // (which flips per panel when its side has no room) only covers the
    // frames before the first anchor rect has been laid out.
    let down_first = level == 0
        && (cascade.anchor.starts_with("details/anchor/")
            || cascade.anchor.starts_with("list/anchor/"));
    panel = match position {
        Some((x, y)) => panel.absolute(x, y),
        None => panel.anchored_fit(
            cascade.anchor.clone(),
            if down_first {
                Side::Bottom
            } else if cascade.left {
                Side::Left
            } else {
                Side::Right
            },
            Align::Start,
            if level == 0 { FIRST_GAP } else { PANEL_GAP },
        ),
    };

    // No header: like the reference video, the panel is just the listing —
    // the folder it belongs to is the row it hangs from.
    // The listing reads as the target (accent fill while this panel's directory
    // is the drop target). Releasing anywhere in it — including over a file row,
    // which carries no handler of its own — bubbles to the panel's handler and
    // drops into this directory. (Payload handlers on the scroll body itself
    // break drop delivery in Rune, so the panel stays the accepting element.)
    let mut body = col()
        .key(format!("cascade/{level}/body"))
        .w_full()
        .min_h(0.0)
        .max_h(files_drag::PANEL_HEIGHT - 8.0)
        .gap(1.0)
        .radius(theme::RADIUS_SM)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if is_target {
        body = body.fill(p.accent_muted.ink());
    }

    match &cascade.entries {
        CascadeEntries::Loading => {
            body = body.child(message_row(
                t("common.loading"),
                TYPE_SMALL,
                p.text_muted.ink(),
            ));
        }
        CascadeEntries::Error(error) => {
            body = body.child(message_row(error.clone(), TYPE_SMALL, p.danger.ink()));
        }
        CascadeEntries::Ready(entries) if entries.is_empty() => {
            body = body.child(message_row(t("view.empty"), TYPE_SMALL, p.text_muted.ink()));
        }
        CascadeEntries::Ready(entries) => {
            let insert = s
                .drag
                .insert
                .as_ref()
                .filter(|insert| insert.level == level);
            for (index, entry) in entries.iter().enumerate() {
                if insert.is_some_and(|insert| insert.index == index) {
                    body = body.child(insert_row(level, insert.unwrap(), appearance));
                }
                body = body.child(entry_row(s, level, index, entry, appearance));
            }
            if insert.is_some_and(|insert| insert.index == entries.len()) {
                body = body.child(insert_row(level, insert.unwrap(), appearance));
            }
        }
    }

    panel = panel.child(body);
    panel
}

/// The insertion gap: a row-sized slot showing what would land here. Entries
/// below it shift down and the panel grows by one row while it is shown.
fn insert_row(
    level: usize,
    insert: &crate::files_drag::InsertPreview,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    row()
        .key(format!("cascade/{level}/insert"))
        .w_full()
        .h(files_drag::ROW_H)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.accent_muted.ink())
        .border(1.0, p.accent.ink())
        .child(glyph(&icons::DOCUMENT, 14.0, p.accent.ink()))
        .child(
            txt(insert.label.clone(), TYPE_SMALL, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

fn message_row(message: String, style: theme::TypeToken, color: rune::Color) -> El {
    row()
        .w_full()
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .child(txt(message, style, color).grow(1.0).shrink().truncate())
}

fn entry_row(
    s: &AppState,
    level: usize,
    index: usize,
    entry: &FileEntry,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let is_dir = entry.kind.is_dir();
    let row_key = format!("cascade/{level}/row/{}", entry.path.display());
    let hovered = is_dir && s.drag.target.as_deref() == Some(entry.path.as_path());

    let mut item = row()
        .key(row_key.clone())
        .w_full()
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .hover_fill(p.surface_hover.ink())
        // Rows land with the worker reply: rise and fade in with a small
        // stagger so the listing settles instead of popping whole.
        .transition(Transition::offset(0.0, 3.0).combined(Transition::opacity()))
        .transition_motion(
            Curve::tween(0.16, Easing::EASE_OUT),
            Curve::tween(0.10, Easing::EASE_IN),
        )
        .enter_delay((index.min(6) as f32) * 0.008);
    if hovered {
        item = item.fill(p.accent_muted.ink()).border(1.0, p.accent.ink());
    }
    if is_dir {
        item = item.child(glyph(&icons::FOLDER_SOLID, 14.0, p.accent.ink()));
    } else {
        item = item.child(glyph(&icons::DOCUMENT, 14.0, p.text_muted.ink()));
    }
    item = item.child(
        txt(entry.display_name(), TYPE_SMALL, p.text_primary.ink())
            .grow(1.0)
            .shrink()
            .truncate(),
    );
    item = item.child(txt(
        format_modified(entry.modified),
        TYPE_MICRO,
        p.text_muted.ink(),
    ));
    if is_dir {
        item = item.child(glyph(&icons::CHEVRON_RIGHT, 10.0, p.text_muted.ink()));

        let accept_path = entry.path.clone();
        let hover_path = entry.path.clone();
        let drop_path = entry.path.clone();
        let anchor = row_key;
        item = item
            .accepts_payload(move |_s: &AppState, payload: &rune::DragPayload| {
                files_drag::accepts_payload(payload, &accept_path)
            })
            .on_payload_hover(move |s: &mut AppState, hover: &PayloadHover, tx: &mut Tx| {
                files_drag::hover(s, &hover_path, &anchor, Some(level), true, hover.over(), tx);
            })
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: PointerEvent,
                      tx: &mut Tx| {
                    let Some(drag) = payload.downcast_ref::<FileDrag>() else {
                        return;
                    };
                    let mods = tx.mods();
                    files_drag::drop_on_target(s, drag, &drop_path, mods.ctrl || mods.cmd);
                },
            );
    }
    item
}
