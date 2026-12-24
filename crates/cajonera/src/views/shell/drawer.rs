//! The drawer at the bottom of the window: files gathered from any folder, waiting to
//! be copied or moved together. The model and the rules live in [`crate::drawer`].

use cajonera_core::{FileEntry, OpKind};
use rune::{
    Curve, DragOutcome, Easing, Edge, PayloadHover, PointerEvent, Shape, ShapeGradient, Transition,
    canvas_with,
};
use rune_kit::ScrollBar as _;

use super::keys::focus_file_view;
use super::layout::text_button;
use super::path::folder_label;
use super::*;
use crate::files_drag::{self, FileDrag};
use crate::views::icon_button;

/// The drawer's front, with the handle and the actions.
const FRONT: f32 = 54.0;
/// The front of an empty drawer, seen only during a drag: just the handle.
const EMPTY_FRONT: f32 = 26.0;
/// What shows of the inside while the list is folded: the tops of the items.
const PEEK: f32 = 34.0;
/// The inside of an empty drawer, where a drag drops its files.
const EMPTY_INSIDE: f32 = 46.0;
/// How far the side walls lean in at the back and at the front.
const WALL_BACK: f32 = 30.0;
const WALL_FRONT: f32 = 8.0;
/// Thickness of the side walls.
const WALL: f32 = 7.0;
/// Items that show their tops; more never fit.
const MAX_TABS: usize = 12;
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
        .fill(p.surface.ink())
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
    let (height, content) = if s.drawer.is_empty() {
        (EMPTY_INSIDE, drop_hint(&p, hovered))
    } else if s.drawer.expanded {
        (list_height(s) + 12.0, list(s, appearance))
    } else {
        (PEEK, tabs(s, &p))
    };
    drawer = drawer
        .child(
            col()
                .key("drawer/inside")
                .w_full()
                .h(height)
                .clip_soft(0.0)
                .child(cavity(appearance, hovered))
                .child(content),
        )
        .child(front(s, appearance));
    drawer
}

/// The inside of the drawer seen from above: the back edge is narrower than the front,
/// the side walls lean out towards the reader, and the cabinet shades the back.
fn cavity(appearance: theme::Appearance, hovered: bool) -> El {
    let p = appearance.palette();
    let light = appearance == theme::Appearance::Light;
    let shadow = p.shadow.ink();
    let shade = move |alpha: f32| shadow.alpha(alpha);
    let (wall, floor, back) = if light {
        (shade(0.22), p.surface_active.ink(), shade(0.18))
    } else {
        (shade(0.85), shade(0.50), shade(0.75))
    };
    let floor = if hovered { p.accent_muted.ink() } else { floor };
    let edge = p.border_strong.ink();
    canvas_with(move |[w, h], _| {
        // Outer top corner, outer bottom corner, inner bottom corner, inner top corner.
        let (back_x, front_x) = (WALL_BACK, WALL_FRONT);
        let left = vec![
            [back_x, 0.0],
            [front_x, h],
            [front_x + WALL, h],
            [back_x + WALL, 0.0],
        ];
        let mirror = |points: &[[f32; 2]]| -> Vec<[f32; 2]> {
            points.iter().map(|[x, y]| [w - x, *y]).collect()
        };
        let right = mirror(&left);
        let inside = vec![
            [back_x + WALL, 0.0],
            [w - back_x - WALL, 0.0],
            [w - front_x - WALL, h],
            [front_x + WALL, h],
        ];
        let depth = h.min(16.0);
        Shape::new()
            .fill(inside.clone(), floor)
            .fill(left.clone(), wall)
            .fill(right.clone(), wall)
            .fill_gradient(
                vec![
                    [back_x, 0.0],
                    [w - back_x, 0.0],
                    [w - back_x + (back_x - front_x) * depth / h, depth],
                    [back_x - (back_x - front_x) * depth / h, depth],
                ],
                ShapeGradient::linear([0.0, 0.0], [0.0, depth], [(0.0, back), (1.0, shade(0.0))]),
            )
            .stroke(vec![left[0], left[1]], 1.0, edge)
            .stroke(vec![right[0], right[1]], 1.0, edge)
            .stroke(vec![[0.0, 0.5], [w, 0.5]], 1.0, edge)
    })
    .key("drawer/cavity")
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

/// What an empty drawer says during a drag.
fn drop_hint(p: &theme::Palette, hovered: bool) -> El {
    let ink = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    row()
        .key("drawer/hint")
        .w_full()
        .h(EMPTY_INSIDE)
        .px(WALL_BACK + WALL + 8.0)
        .center()
        .child(
            txt(t("drawer.drop_hint"), TYPE_BODY_MEDIUM, ink.ink())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
}

/// The tops of the items, standing in the drawer behind its front.
fn tabs(s: &AppState, p: &theme::Palette) -> El {
    let mut tabs = row()
        .key("drawer/tabs")
        .grow(1.0)
        .min_w(0.0)
        .h(PEEK)
        .pt(8.0)
        .gap(6.0)
        .clip_soft(0.0);
    for item in s.drawer.items.iter().take(MAX_TABS) {
        let ink = if item.missing {
            p.text_muted
        } else {
            p.text_primary
        };
        tabs = tabs.child(
            row()
                .key(format!("drawer/tab/{}", item.entry.path.display()))
                .w(132.0)
                .min_w(64.0)
                .shrink()
                .h(PEEK)
                .px(8.0)
                .pt(5.0)
                .gap(6.0)
                .radius(theme::RADIUS_SM)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                // They rise from behind the front, like files in a drawer being opened.
                .transition(Transition::move_edge(Edge::Bottom).fade_last(0.01))
                .child(files::entry_icon(s, &item.entry, 14.0))
                .child(
                    txt(
                        item.entry.name.to_string_lossy().into_owned(),
                        TYPE_SMALL,
                        ink.ink(),
                    )
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
                ),
        );
    }
    // The items that do not fit end at the wall, never over it.
    row()
        .key("drawer/peek")
        .w_full()
        .h(PEEK)
        .px(WALL_BACK + WALL + 4.0)
        // They are gone before the list below them can be read.
        .transition(Transition::opacity())
        .transition_motion(
            Curve::tween(0.14, Easing::EASE_OUT),
            Curve::tween(0.05, Easing::EASE_IN),
        )
        .on_press(toggle)
        .child(tabs)
}

/// The front of the drawer. All of it is the handle: a press opens or closes the
/// drawer and a drag takes everything out.
fn front(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let empty = s.drawer.is_empty();
    let front = col()
        .key("drawer/front")
        .w_full()
        .h(if empty { EMPTY_FRONT } else { FRONT })
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .radius(theme::RADIUS_SM)
        .shadow(-1.0, 6.0, p.shadow.ink().alpha(0.22))
        .child(
            row()
                .key("drawer/handle")
                .pin(
                    Some(0.0),
                    Some(if empty { 10.0 } else { 5.0 }),
                    Some(0.0),
                    None,
                )
                .h(5.0)
                .center()
                .child(el().size(52.0, 5.0).radius(2.5).fill(p.accent.ink())),
        );
    if empty {
        return front;
    }
    drag_source(front.on_press(toggle).child(bar(s, appearance)))
}

fn toggle(s: &mut AppState, tx: &mut Tx) {
    s.drawer.expanded = !s.drawer.expanded;
    tx.animated();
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
        .h(FRONT)
        .pt(8.0)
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

/// Icon and count. A press unfolds the list; a drag takes everything out.
fn items_button(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let items = &s.drawer.items;
    let expanded = s.drawer.expanded;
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
        .on_press(toggle)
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

/// Height of the unfolded rows. A short window keeps most of its height for the files.
fn list_height(s: &AppState) -> f32 {
    let window = s.window_height.get();
    let max = if window > 0.0 {
        (window * 0.3).clamp(ROW, ROW * MAX_ROWS)
    } else {
        ROW * MAX_ROWS
    };
    (s.drawer.len() as f32 * ROW).min(max)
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
    col()
        .key("drawer/list")
        .w_full()
        .h(list_height(s) + 12.0)
        .px(WALL_BACK + WALL)
        .pt(8.0)
        .pb(4.0)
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
