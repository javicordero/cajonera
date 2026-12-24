//! The drawer at the bottom of the window: files gathered from any folder, waiting to
//! be copied or moved together. The model and the rules live in [`crate::drawer`].

use cajonera_core::{FileEntry, OpKind};
use rune::{Curve, DragOutcome, Easing, Edge, PayloadHover, PointerEvent, Transition};
use rune_kit::ScrollBar as _;

use super::keys::focus_file_view;
use super::layout::text_button;
use super::path::folder_label;
use super::*;
use crate::files_drag::{self, FileDrag};
use crate::views::icon_button;

/// The bar that is always visible while the drawer is open.
const BAR: f32 = 48.0;
/// One row of the unfolded list.
const ROW: f32 = 30.0;
/// Rows on screen before the list scrolls.
const MAX_ROWS: f32 = 5.0;
/// Key of the bar's main control: it unfolds the list and drags everything out.
const ITEMS: &str = "drawer/items";

pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let hovered = s.drawer.hovered;
    let mut drawer = col()
        .key("drawer")
        .w_full()
        .fill(if hovered { p.accent_muted } else { p.surface }.ink())
        .border_sides([2.0, 0.0, 0.0, 0.0], p.accent.ink())
        .role("group")
        .label(t("drawer.title"))
        // It slides out from behind the status bar, like a drawer from its cabinet.
        // Rune crossfades it in place when the system asks for reduced motion.
        .transition(Transition::move_edge(Edge::Bottom).fade_last(0.01))
        .transition_motion(
            Curve::tween(0.18, Easing::EASE_OUT),
            Curve::tween(0.12, Easing::EASE_IN),
        )
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            if s.drawer.expanded {
                s.drawer.expanded = false;
                tx.animated();
            }
            focus_file_view(s, tx);
        })
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
            crate::drawer::accepts_payload(payload)
        })
        .on_payload_hover(|s: &mut AppState, hover: &PayloadHover, _: &mut Tx| {
            crate::drawer::hover(s, hover.over());
        })
        .on_payload_drop(
            |s: &mut AppState, payload: &rune::DragPayload, _: PointerEvent, tx: &mut Tx| {
                if let Some(drag) = payload.downcast_ref::<FileDrag>() {
                    crate::drawer::drop_here(s, drag, tx);
                }
            },
        );
    if s.drawer.is_empty() {
        return drawer.child(empty_bar(&p, hovered));
    }
    if s.drawer.expanded {
        drawer = drawer.child(list(s, appearance));
    }
    drawer.child(bar(s, appearance))
}

/// The bar of an empty drawer, seen only during a drag.
fn empty_bar(p: &theme::Palette, hovered: bool) -> El {
    let ink = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    row()
        .w_full()
        .h(BAR)
        .px(16.0)
        .gap(10.0)
        .center()
        .child(glyph(&icons::DRAWER, 18.0, p.accent.ink()))
        .child(
            txt(t("drawer.drop_hint"), TYPE_BODY_MEDIUM, ink.ink())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
}

fn bar(s: &AppState, appearance: theme::Appearance) -> El {
    // The web bookmarks view has no folder to receive the items.
    let can_receive = s.drawer.can_transfer() && !s.bookmarks.active;
    let action = |key: &'static str, label: &str, kind: OpKind| {
        let button = text_button(t(label), appearance, false, move |s, _| {
            crate::drawer::bring_here(s, kind);
        })
        .key(key)
        .press_on_return();
        if can_receive {
            button
        } else {
            button.opacity(0.5).disabled(true)
        }
    };
    row()
        .key("drawer/bar")
        .w_full()
        .h(BAR)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .child(items_button(s, appearance))
        .child(action("drawer/copy", "drawer.copy_here", OpKind::Copy))
        .child(action("drawer/move", "drawer.move_here", OpKind::Move))
        .child(
            icon_button(
                appearance,
                &icons::CLOSE,
                Some(t("drawer.clear")),
                true,
                false,
                |s: &mut AppState, tx: &mut Tx| {
                    s.drawer.clear();
                    tx.animated();
                    focus_file_view(s, tx);
                },
            )
            .key("drawer/clear")
            .press_on_return(),
        )
}

/// Icon, count and names. A press unfolds the list; a drag takes everything out.
fn items_button(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let items = &s.drawer.items;
    let expanded = s.drawer.expanded;
    // More names never fit in one line.
    let names: Vec<_> = items
        .iter()
        .take(8)
        .map(|item| item.entry.name.to_string_lossy())
        .collect();
    let button = row()
        .key(ITEMS)
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .h(36.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .press_on_return()
        .role("button")
        .label(crate::drawer::count_label(items.len()))
        .help(t("drawer.drag_hint"))
        .expanded(expanded)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.drawer.expanded = !s.drawer.expanded;
            tx.animated();
        })
        // With the keyboard here Delete must not reach the selected files.
        .on_key(|_: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            matches!(ev.key, Key::Delete) && !ev.mods.cmd
        })
        .child(glyph(&icons::DRAWER, 18.0, p.accent.ink()))
        .child(
            txt(t("drawer.title"), TYPE_BODY_MEDIUM, p.text_primary.ink())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(badge(appearance, items.len() as u32, true))
        .child(
            txt(names.join(", "), TYPE_SMALL, p.text_muted.ink())
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(glyph(
            if expanded {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            },
            14.0,
            p.text_muted.ink(),
        ));
    drag_source(button)
}

/// Makes `el` the handle that takes every item out of the drawer.
fn drag_source(el: El) -> El {
    el.on_drag_payload(|s: &AppState| s.drawer.drag().map(rune::DragPayload::new))
        .drag_preview(|s: &AppState| match s.drawer.drag() {
            Some(drag) => {
                let entries: Vec<&FileEntry> =
                    s.drawer.items.iter().map(|item| &item.entry).collect();
                files::stacked_drag_preview(s, &drag, &entries)
            }
            None => rune::el(),
        })
        // The sources stay in their listings: they may be anywhere, and a drop may
        // copy them.
        .on_payload_drag_start(|s: &mut AppState, _, _| {
            s.folder_highlights.clear_hover();
        })
        .on_payload_drag_end(|s: &mut AppState, _, tx| {
            files_drag::end_drag(s);
            tx.animated();
        })
        .drag_out(|s: &AppState| {
            let mut item = rune::DragItem::new();
            for source in s.drawer.drag()?.sources {
                item = item.file(source);
            }
            Some(item.within_app())
        })
        .on_drag_end(|s: &mut AppState, outcome: DragOutcome, _: &mut Tx| {
            crate::drawer::taken_out(s, matches!(outcome, DragOutcome::Moved));
        })
}

fn list(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let count = s.drawer.len();
    let rows = col()
        .key("drawer/rows")
        .w_full()
        .role("list")
        .label(crate::drawer::count_label(count))
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            ROW,
            |s: &AppState, index| {
                s.drawer
                    .items
                    .get(index)
                    .map(|item| item.entry.path.to_string_lossy())
                    .unwrap_or_default()
            },
            move |s: &AppState, index| item_row(s, index, appearance),
        );
    // A short window keeps most of its height for the files.
    let window = s.window_height.get();
    let max = if window > 0.0 {
        (window * 0.3).clamp(ROW, ROW * MAX_ROWS)
    } else {
        ROW * MAX_ROWS
    };
    col()
        .key("drawer/list")
        .w_full()
        .h((count as f32 * ROW).min(max) + 8.0)
        .px(8.0)
        .pt(8.0)
        .child(
            col()
                .key("drawer/viewport")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
}

fn item_row(s: &AppState, index: usize, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let Some(item) = s.drawer.items.get(index) else {
        return row().h(ROW);
    };
    let path = item.entry.path.clone();
    let name = item.entry.name.to_string_lossy().into_owned();
    let folder = path.parent().map(folder_label).unwrap_or_default();
    let mut label = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(8.0)
        .center_y()
        .help(path.display().to_string())
        .child(files::entry_icon(s, &item.entry, 18.0))
        .child(
            txt(
                name.clone(),
                TYPE_BODY,
                if item.missing {
                    p.text_muted
                } else {
                    p.text_primary
                }
                .ink(),
            )
            .min_w(0.0)
            .shrink()
            .truncate(),
        );
    label = if item.missing {
        label.child(txt(t("drawer.missing"), TYPE_SMALL, p.warning.ink()))
    } else {
        label.child(
            txt(folder, TYPE_SMALL, p.text_muted.ink())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
    };
    let on_press = path.clone();
    let on_key = path.clone();
    row()
        .w_full()
        .h(ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .role("listitem")
        .hover_fill(p.surface_hover.ink())
        .child(label)
        .child(
            icon_button(
                appearance,
                &icons::CLOSE,
                Some(t_args("drawer.remove", &[("name", name)])),
                true,
                false,
                move |s: &mut AppState, tx: &mut Tx| take_out(s, &on_press, tx),
            )
            .key(remove_key(&path))
            .press_on_return()
            .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                // Delete here means this row, never the files selected above.
                let mine = matches!(ev.key, Key::Delete) && !ev.mods.cmd;
                if mine {
                    take_out(s, &on_key, tx);
                }
                mine
            }),
        )
}

fn remove_key(path: &Path) -> String {
    format!("drawer/remove/{}", path.display())
}

/// Takes one item out and leaves the keyboard on the item that follows it.
fn take_out(s: &mut AppState, path: &Path, tx: &mut Tx) {
    let index = s
        .drawer
        .items
        .iter()
        .position(|item| item.entry.path == path)
        .unwrap_or(0);
    s.drawer.remove(path);
    tx.animated();
    match s.drawer.len().checked_sub(1) {
        Some(last) => {
            let next = remove_key(&s.drawer.items[index.min(last)].entry.path);
            tx.focus(next, true);
        }
        None => focus_file_view(s, tx),
    }
}

/// Lets the drawer's items be dropped on the background of the active pane, which
/// takes no drag of its own rows.
pub(super) fn pane_target(s: &AppState, content: El, dir: PathBuf, p: &theme::Palette) -> El {
    let accept_dir = dir.clone();
    let hover_dir = dir.clone();
    let from_drawer = |payload: &rune::DragPayload| {
        payload
            .downcast_ref::<FileDrag>()
            .is_some_and(|drag| drag.from_drawer)
    };
    let is_target = s.drag.target.as_deref() == Some(dir.as_path());
    let content = content
        .accepts_payload(move |_: &AppState, payload: &rune::DragPayload| {
            from_drawer(payload) && files_drag::accepts_payload(payload, &accept_dir)
        })
        .on_payload_hover(move |s: &mut AppState, hover: &PayloadHover, _: &mut Tx| {
            crate::drawer::hover_pane(s, &hover_dir, hover.over());
        })
        .on_payload_drop(
            move |s: &mut AppState, payload: &rune::DragPayload, _: PointerEvent, tx: &mut Tx| {
                if let Some(drag) = payload.downcast_ref::<FileDrag>() {
                    let mods = tx.mods();
                    files_drag::drop_on_target(s, drag, &dir, mods.ctrl || mods.cmd);
                }
            },
        );
    if is_target {
        content.border(1.0, p.accent.ink())
    } else {
        content
    }
}
