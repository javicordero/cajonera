//! Spring-loaded folder cascade panels drawn above the shell while a file drag is active.
//!
//! Each panel is anchored to the row that opened it (a main file-view row or a row of the
//! previous panel). Its background and its folder rows are in-app payload drop targets; the
//! actual state transitions live in [`crate::files_drag`].

use cajonera_core::FileEntry;
use rune::{Align, El, PayloadHover, PointerEvent, ScrollSpec, Side, Tx, col, row};

use super::{Ink, glyph, icons, txt};
use crate::files_drag::{self, CascadeEntries, CascadeLevel, FileDrag};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_MICRO, TYPE_SMALL, TYPE_SMALL_MEDIUM};
use crate::views::files::format_modified;

/// Every open cascade panel, outermost first, for mounting at the shell root.
pub(super) fn panels(s: &AppState, appearance: theme::Appearance) -> Vec<El> {
    s.drag
        .levels
        .iter()
        .enumerate()
        .map(|(level, cascade)| panel(s, level, cascade, appearance))
        .collect()
}

fn panel(s: &AppState, level: usize, cascade: &CascadeLevel, appearance: theme::Appearance) -> El {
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
        .anchored_fit(cascade.anchor.clone(), Side::Right, Align::Start, 4.0)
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

    let name = cascade
        .dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| cascade.dir.display().to_string());
    panel = panel.child(
        row()
            .key(format!("cascade/{level}/header"))
            .w_full()
            .h(28.0)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .child(glyph(&icons::FOLDER_SOLID, 15.0, p.accent.ink()))
            .child(
                txt(name, TYPE_SMALL_MEDIUM, p.text_primary.ink())
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            ),
    );

    let mut body = col()
        .key(format!("cascade/{level}/body"))
        .w_full()
        .min_h(0.0)
        .max_h(files_drag::PANEL_HEIGHT - 40.0)
        .gap(1.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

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
            for entry in entries {
                body = body.child(entry_row(s, level, entry, appearance));
            }
        }
    }

    panel = panel.child(body);
    panel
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

fn entry_row(s: &AppState, level: usize, entry: &FileEntry, appearance: theme::Appearance) -> El {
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
        .hover_fill(p.surface_hover.ink());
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
