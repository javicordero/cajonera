//! Toolbar editor: the actions that can go in the command bar on one side and the bar
//! on the other, with the same rows, drag behaviour and window as Sidebar Properties.
//!
//! Every edit is saved at once, so the real bar is the preview. Everything a drag does
//! has a button too, and the result of each edit is announced through a status line.

use cajonera_core::ToastLevel;
use cajonera_core::config::toolbar::{TOOLBAR_SEPARATOR, ToolbarConfig};
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::actions::{self, Action};
use super::keys::focus_file_view;
use super::settings_look;
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_CAPTION};
use crate::views::{Ink, glyph, icons, txt};

const WINDOW_KEY: &str = "toolbar-editor";

/// State of the open editor.
#[derive(Clone, Debug, Default)]
pub struct ToolbarEditor {
    /// Order shown while a drag is over the bar.
    drag: Option<Preview>,
    /// Result of the last edit, for the status line and the screen reader.
    status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Preview {
    slots: Vec<Slot>,
    /// Where the dragged entry is in `slots`.
    at: usize,
}

/// One entry of the bar. Separators share their id, so the key tells them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Slot {
    key: String,
    id: String,
}

/// What a drag inside the editor carries.
#[derive(Clone, Debug)]
enum Dragged {
    /// The entry at this index of the bar.
    Placed(usize),
    /// An id from the list of available actions.
    New(String),
}

/// The configured bar, or the default one before the configuration loads.
pub(super) fn config(s: &AppState) -> ToolbarConfig {
    s.config
        .as_ref()
        .map(|file| file.config().toolbar.clone())
        .unwrap_or_default()
}

/// Apply `change` and save it, undoing it when the file cannot be written.
pub(super) fn edit(s: &mut AppState, change: impl FnOnce(&mut ToolbarConfig) -> bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().toolbar.clone();
    if !change(&mut file.config_mut().toolbar) {
        return false;
    }
    if let Err(error) = file.save() {
        file.config_mut().toolbar = previous;
        let message = error.to_string();
        s.push_toast(ToastLevel::Error, message);
        return false;
    }
    true
}

fn slots(config: &ToolbarConfig) -> Vec<Slot> {
    let mut separators = 0;
    config
        .items()
        .into_iter()
        .map(|id| Slot {
            key: if id == TOOLBAR_SEPARATOR {
                separators += 1;
                format!("{TOOLBAR_SEPARATOR}-{separators}")
            } else {
                id.to_owned()
            },
            id: id.to_owned(),
        })
        .collect()
}

/// Name of a bar entry. An id this version does not know is shown as written.
fn slot_name(id: &str) -> String {
    if id == TOOLBAR_SEPARATOR {
        return t("toolbar.separator");
    }
    actions::placeable(id).map_or_else(|| id.to_owned(), Action::title)
}

/// Actions left to add, in catalog order.
fn available(s: &AppState) -> Vec<&'static Action> {
    let config = config(s);
    actions::offered(s.kdeconnect_available)
        .filter(|action| !config.contains(action.id))
        .collect()
}

fn set_status(s: &mut AppState, status: String) {
    if let Some(editor) = s.shell.overlays.toolbar_editor.as_mut() {
        editor.status = status;
    }
}

/// Move focus without drawing a ring after a mouse press.
fn refocus(tx: &mut Tx, key: String) {
    let ring = tx.press_point().is_none();
    tx.focus_when_shown(key, ring);
}

fn announce_position(s: &mut AppState, id: &str, index: usize) {
    let total = config(s).items().len();
    set_status(
        s,
        t_args(
            "toolbar.moved",
            &[
                ("name", slot_name(id)),
                ("position", (index + 1).to_string()),
                ("total", total.to_string()),
            ],
        ),
    );
}

/// Move the entry at `index` one place, keeping focus on a button that still works.
fn move_by(s: &mut AppState, index: usize, down: bool, tx: &mut Tx) {
    let Some(to) = (if down {
        Some(index + 1)
    } else {
        index.checked_sub(1)
    }) else {
        return;
    };
    if !edit(s, |config| config.move_item(index, to)) {
        return;
    }
    tx.animated();
    let slots = slots(&config(s));
    let Some(slot) = slots.get(to) else { return };
    announce_position(s, &slot.id, to);
    let at_end = if down { to + 1 == slots.len() } else { to == 0 };
    let button = if down != at_end { "down" } else { "up" };
    refocus(tx, format!("toolbar-editor/{button}/{}", slot.key));
}

/// Remove the entry at `index` and leave focus on the one that takes its place.
fn remove_at(s: &mut AppState, index: usize, tx: &mut Tx) {
    let Some(id) = slots(&config(s)).get(index).map(|slot| slot.id.clone()) else {
        return;
    };
    if !edit(s, |config| config.remove_at(index)) {
        return;
    }
    tx.animated();
    set_status(s, t_args("toolbar.removed", &[("name", slot_name(&id))]));
    let slots = slots(&config(s));
    let next = slots.get(index).or(slots.last());
    refocus(
        tx,
        match next {
            Some(slot) => format!("toolbar-editor/remove/{}", slot.key),
            None => format!("toolbar-editor/add/{TOOLBAR_SEPARATOR}"),
        },
    );
}

/// Append `id` and leave focus on the next action of the list.
fn add(s: &mut AppState, id: &str, tx: &mut Tx) {
    let position = available(s).iter().position(|action| action.id == id);
    if !edit(s, |config| config.insert(id, None)) {
        return;
    }
    tx.animated();
    set_status(s, t_args("toolbar.added", &[("name", slot_name(id))]));
    if let Some(position) = position {
        let rest = available(s);
        let next = rest
            .get(position)
            .or(rest.last())
            .map_or(TOOLBAR_SEPARATOR, |action| action.id);
        refocus(tx, format!("toolbar-editor/add/{next}"));
    }
}

fn reset(s: &mut AppState) {
    let changed = edit(s, |config| {
        let changed = !config.is_default();
        *config = ToolbarConfig::default();
        changed
    });
    if changed || config(s).is_default() {
        set_status(s, t("toolbar.reset_done"));
    }
}

/// Show the dragged entry at `to` (the end when `None`); returns whether it moved.
fn preview(s: &mut AppState, dragged: &Dragged, to: Option<usize>) -> bool {
    let placed = slots(&config(s));
    let Some(editor) = s.shell.overlays.toolbar_editor.as_mut() else {
        return false;
    };
    let (mut slots, from) = match (editor.drag.take(), dragged) {
        (Some(preview), _) => (preview.slots, Some(preview.at)),
        (None, Dragged::Placed(index)) if *index < placed.len() => (placed, Some(*index)),
        (None, Dragged::Placed(_)) => return false,
        (None, Dragged::New(_)) => (placed, None),
    };
    let slot = match (from, dragged) {
        (Some(from), _) => slots.remove(from),
        (None, Dragged::New(id)) => Slot {
            key: format!("new-{id}"),
            id: id.clone(),
        },
        (None, Dragged::Placed(_)) => return false,
    };
    let at = to.unwrap_or(slots.len()).min(slots.len());
    slots.insert(at, slot);
    editor.drag = Some(Preview { slots, at });
    from != Some(at)
}

/// Save the order on screen.
fn drop_preview(s: &mut AppState, dragged: &Dragged) {
    let Some(preview) = s
        .shell
        .overlays
        .toolbar_editor
        .as_mut()
        .and_then(|editor| editor.drag.take())
    else {
        return;
    };
    let id = preview.slots[preview.at].id.clone();
    let items = preview.slots.into_iter().map(|slot| slot.id).collect();
    if !edit(s, |config| config.set_items(items)) {
        return;
    }
    match dragged {
        Dragged::New(_) => set_status(s, t_args("toolbar.added", &[("name", slot_name(&id))])),
        Dragged::Placed(_) => announce_position(s, &id, preview.at),
    }
}

/// Open the editor in its own window, like Settings.
pub(super) fn open(s: &mut AppState, tx: &mut Tx) {
    let overlays = &mut s.shell.overlays;
    if overlays.toolbar_editor.is_none() {
        overlays.toolbar_editor = Some(ToolbarEditor::default());
    }
    if overlays.toolbar_editor_window {
        tx.focus_window(WINDOW_KEY);
        return;
    }
    overlays.toolbar_editor_window = true;
    let spec = rune::SharedWindowSpec::new(
        WINDOW_KEY,
        t("toolbar.title"),
        rune_settings::WINDOW_SIZE,
        window_view,
    )
    .min_size((640.0, 420.0))
    .titlebar(rune_settings::integrated_titlebar(
        rune_settings::TITLEBAR_HEIGHT,
    ))
    .on_close(|s: &mut AppState, _| {
        s.shell.overlays.toolbar_editor_window = false;
        s.shell.overlays.toolbar_editor = None;
    });
    tx.open_shared_window(spec);
}

fn window_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
    let appearance = s.appearance();
    let look = settings_look(appearance);
    cx.caption_color(look.text);
    let Some(editor) = s.shell.overlays.toolbar_editor.as_ref() else {
        return el();
    };
    let chrome = cx.chrome_insets();
    rune_settings::wrap_titlebar::<AppState>(
        look,
        chrome,
        rune_settings::show_controls(chrome, cx.is_full_screen()).then(|| cx.is_maximized()),
        &t("toolbar.title"),
        include_bytes!("../../../../../assets/icons/png/cajonera-64.png"),
        body(s, editor, appearance, true),
    )
}

/// The editor inside the main window, for when it has no window of its own.
pub(super) fn view(s: &AppState, editor: &ToolbarEditor, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let (window_w, window_h) = s.window_size.get();
    let size = |window: f32, min: f32, max: f32| {
        if window > 0.0 {
            (window - 80.0).clamp(min, max)
        } else {
            max
        }
    };
    el().key("overlay/toolbar-editor")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/toolbar-editor/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key("toolbar-editor-dialog")
                .w(size(window_w, 580.0, 800.0))
                .h(size(window_h, 420.0, 640.0))
                .shadow(8.0, 28.0, rune::Color::BLACK.alpha(0.32))
                .role("dialog")
                .label(t("toolbar.title"))
                .modal(true, |s: &mut AppState| {
                    s.shell.overlays.toolbar_editor = None;
                })
                .child(body(s, editor, appearance, false)),
        )
}

fn body(
    s: &AppState,
    editor: &ToolbarEditor,
    appearance: theme::Appearance,
    own_window: bool,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);

    let close_action = move |s: &mut AppState, tx: &mut Tx| {
        s.shell.overlays.toolbar_editor = None;
        if own_window {
            s.shell.overlays.toolbar_editor_window = false;
            tx.close_window();
        } else {
            focus_file_view(s, tx);
        }
    };
    let footer = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(
            look.button(&t("sidebar.reset_defaults"), false)
                .key("toolbar-editor/reset")
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    tx.animated();
                    reset(s);
                }),
        )
        .child(
            txt(editor.status.clone(), TYPE_CAPTION, look.muted)
                .key("toolbar-editor/status")
                .role("status")
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            look.button(&t("common.close"), false)
                .key("toolbar-editor/close")
                .default_button()
                .on_press(close_action),
        );

    let list = |rows: El| {
        rows.w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_bar_styled(p.scroll_bar_style())
    };
    let half = |card: El| card.w(0.0).grow(1.0).h_full().min_h(0.0).pb(4.0);
    let columns = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(half(available_card(look, list(available_rows(s, look)))))
        .child(half(bar_card(look, list(bar_rows(s, editor, look)))));

    let root = rune_settings::content()
        .w_full()
        .h_full()
        .fill(look.background)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    rune::text(t("toolbar.title"))
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text),
                )
                .child(
                    txt(t("toolbar.hint"), TYPE_CAPTION, look.muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(look.frame(columns, footer));
    if own_window {
        root.on_escape(close_action)
    } else {
        root
    }
}

/// The list of actions to add. Dropping an entry of the bar here removes it.
fn available_card(look: rune_settings::Look, rows: El) -> El {
    look.group(&t("toolbar.available"))
        .key("toolbar-editor/available")
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
            matches!(payload.downcast_ref(), Some(Dragged::Placed(_)))
        })
        .on_payload_hover(
            |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                if !hover.left()
                    && let Some(editor) = s.shell.overlays.toolbar_editor.as_mut()
                    && editor.drag.take().is_some()
                {
                    tx.animated();
                }
            },
        )
        .on_payload_drop(
            |s: &mut AppState, payload: &rune::DragPayload, _: rune::PointerEvent, tx: &mut Tx| {
                if let Some(Dragged::Placed(index)) = payload.downcast_ref() {
                    remove_at(s, *index, tx);
                }
            },
        )
        .child(rows)
}

fn bar_card(look: rune_settings::Look, rows: El) -> El {
    look.group(&t("toolbar.placed"))
        .key("toolbar-editor/bar")
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
            payload.downcast_ref::<Dragged>().is_some()
        })
        .on_payload_hover(
            |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                // The rows place the entry; the card only takes it when it first arrives.
                let arrived = s
                    .shell
                    .overlays
                    .toolbar_editor
                    .as_ref()
                    .is_some_and(|editor| editor.drag.is_none());
                if !hover.left()
                    && arrived
                    && let Some(dragged @ Dragged::New(_)) = hover.downcast_ref::<Dragged>()
                    && preview(s, dragged, None)
                {
                    tx.animated();
                }
            },
        )
        .on_payload_drop(
            |s: &mut AppState, payload: &rune::DragPayload, _: rune::PointerEvent, tx: &mut Tx| {
                if let Some(dragged) = payload.downcast_ref::<Dragged>() {
                    drop_preview(s, dragged);
                    tx.animated();
                }
            },
        )
        .child(rows)
}

fn available_rows(s: &AppState, look: rune_settings::Look) -> El {
    let mut list = col()
        .key("toolbar-editor/available/rows")
        .role("list")
        .label(t("toolbar.available"));
    let separator = (TOOLBAR_SEPARATOR, &icons::SEPARATOR);
    let actions = available(s)
        .into_iter()
        .map(|action| (action.id, action.icon));
    for (index, (id, icon)) in std::iter::once(separator).chain(actions).enumerate() {
        if index > 0 {
            list = list.child(rune_settings::divider(look.border.alpha(0.55)));
        }
        let name = slot_name(id);
        let add_button = button(
            look,
            format!("toolbar-editor/add/{id}"),
            t_args("toolbar.add_item", &[("name", name.clone())]),
            &icons::PLUS,
            true,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| add(s, id, tx));
        list = list.child(
            draggable(
                look,
                format!("toolbar-editor/available/{id}"),
                Some(icon),
                name.clone(),
                Dragged::New(id.to_owned()),
            )
            .child(name_cell(look, Some(icon), name, false))
            .child(add_button),
        );
    }
    list
}

fn bar_rows(s: &AppState, editor: &ToolbarEditor, look: rune_settings::Look) -> El {
    let config = config(s);
    let mut list = col()
        .key("toolbar-editor/bar/rows")
        .role("list")
        .label(t("toolbar.placed"));
    let slots = match &editor.drag {
        Some(preview) => preview.slots.clone(),
        None => slots(&config),
    };
    if slots.is_empty() {
        return list.child(rune_settings::field().child(txt(
            t("toolbar.empty"),
            TYPE_CAPTION,
            look.muted,
        )));
    }
    let last = slots.len() - 1;
    for (index, Slot { key, id }) in slots.into_iter().enumerate() {
        if index > 0 {
            list = list.child(rune_settings::divider(look.border.alpha(0.55)));
        }
        let separator = id == TOOLBAR_SEPARATOR;
        let action = actions::placeable(&id);
        let unknown = action.is_none() && !separator;
        let icon = if separator {
            Some(&icons::SEPARATOR)
        } else {
            action.map(|action| action.icon)
        };
        let name = slot_name(&id);
        let label = |key: &str| t_args(key, &[("name", name.clone())]);

        let text_toggle = if action.is_some() {
            let on = config.shows_label(&id);
            let mut toggle = button_inked(
                look,
                format!("toolbar-editor/text/{key}"),
                label("toolbar.show_text_item"),
                &icons::TEXT,
                true,
                if on {
                    look.accent
                } else {
                    look.text.alpha(0.78)
                },
            )
            .role("switch")
            .checked(on)
            .on_press(move |s: &mut AppState, _: &mut Tx| {
                edit(s, |config| config.set_label(&id, !on));
            });
            if on {
                toggle = toggle.fill(look.accent.alpha(0.18));
            }
            toggle
        } else {
            el().size(26.0, 26.0)
        };
        let controls = row()
            .gap(2.0)
            .center_y()
            .child(text_toggle)
            .child(
                button(
                    look,
                    format!("toolbar-editor/up/{key}"),
                    label("toolbar.move_up_item"),
                    &icons::CHEVRON_UP,
                    index > 0,
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| move_by(s, index, false, tx)),
            )
            .child(
                button(
                    look,
                    format!("toolbar-editor/down/{key}"),
                    label("toolbar.move_down_item"),
                    &icons::CHEVRON_DOWN,
                    index < last,
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| move_by(s, index, true, tx)),
            )
            .child(
                button(
                    look,
                    format!("toolbar-editor/remove/{key}"),
                    label("toolbar.remove_item"),
                    &icons::CLOSE,
                    true,
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| remove_at(s, index, tx)),
            );

        list = list.child(
            draggable(
                look,
                format!("toolbar-editor/row/{key}"),
                icon,
                name.clone(),
                Dragged::Placed(index),
            )
            .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
                payload.downcast_ref::<Dragged>().is_some()
            })
            .on_payload_hover(
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if !hover.left()
                        && let Some(dragged) = hover.downcast_ref::<Dragged>()
                        && preview(s, dragged, Some(index))
                    {
                        tx.animated();
                    }
                },
            )
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    if let Some(dragged) = payload.downcast_ref::<Dragged>() {
                        preview(s, dragged, Some(index));
                        drop_preview(s, dragged);
                        tx.animated();
                    }
                },
            )
            .child(name_cell(look, icon, name, unknown))
            .child(controls),
        );
    }
    list
}

/// A row that can be dragged by any part of it that is not a button.
fn draggable(
    look: rune_settings::Look,
    key: String,
    icon: Option<&'static rune::Icon>,
    name: String,
    dragged: Dragged,
) -> El {
    rune_settings::field()
        .key(key)
        .role("listitem")
        .label(name.clone())
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .hover_fill(look.text.alpha(0.03))
        .cursor(rune::Cursor::Grab)
        .on_drag_payload(move |_: &AppState| Some(rune::DragPayload::new(dragged.clone())))
        .drag_preview(move |_: &AppState| {
            let mut pill = row()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(look.surface)
                .border(1.0, look.border);
            if let Some(icon) = icon {
                pill = pill.child(glyph(icon, 13.0, look.accent));
            }
            pill.child(
                rune::text(name.clone())
                    .font(rune_settings::BODY.family(look.family))
                    .color(look.text),
            )
        })
        .on_payload_drag_end(|s: &mut AppState, _outcome, tx: &mut Tx| {
            if let Some(editor) = s.shell.overlays.toolbar_editor.as_mut() {
                editor.drag = None;
            }
            tx.animated();
        })
}

fn name_cell(
    look: rune_settings::Look,
    icon: Option<&'static rune::Icon>,
    name: String,
    unknown: bool,
) -> El {
    let mut cell = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .center_y()
        .child(glyph(&icons::GRIP, 12.0, look.muted.alpha(0.45)))
        .child(match icon {
            Some(icon) => glyph(icon, 14.0, look.accent),
            None => el().size(14.0, 14.0),
        })
        .child(
            rune::text(name)
                .font(rune_settings::BODY.family(look.family))
                .color(if unknown { look.muted } else { look.text })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if unknown {
        cell = cell.child(
            rune_settings::chip().fill(look.text.alpha(0.06)).child(
                rune::text(t("toolbar.unknown"))
                    .font(rune_settings::CAPTION.family(look.family))
                    .color(look.muted),
            ),
        );
    }
    cell
}

fn button(
    look: rune_settings::Look,
    key: String,
    label: String,
    icon: &'static rune::Icon,
    enabled: bool,
) -> El {
    let ink = if enabled {
        look.text.alpha(0.78)
    } else {
        look.muted.alpha(0.32)
    };
    button_inked(look, key, label, icon, enabled, ink)
}

fn button_inked(
    look: rune_settings::Look,
    key: String,
    label: String,
    icon: &'static rune::Icon,
    enabled: bool,
    ink: rune::Color,
) -> El {
    let button = row()
        .key(key)
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .focusable(enabled)
        .role("button")
        .label(label.clone())
        .help(label)
        .child(glyph(icon, 13.0, ink));
    if enabled {
        button
            .cursor(rune::Cursor::Pointer)
            .hover_fill(look.text.alpha(0.07))
            .focus_ring(1.5, 0.0, look.accent)
    } else {
        button.cursor(rune::Cursor::Default).disabled(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::shell::ShellView;
    use cajonera_core::config::ConfigFile;
    use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Headless layout overflows the default test stack in Windows debug builds.
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn app_view(s: &AppState, _: &mut Cx<AppState>) -> El {
        super::super::view(s, &s.shell)
    }

    fn state(dir: &tempfile::TempDir, items: &str) -> AppState {
        let source = format!("[toolbar]\nitems = {items}\n");
        AppState {
            shell: ShellView::sample(),
            config: Some(ConfigFile::from_source(
                dir.path().join("config.toml"),
                &source,
            )),
            ..AppState::default()
        }
    }

    /// The editor inside the main window, on a bar with `items`.
    fn editing(dir: &tempfile::TempDir, items: &str) -> Runtime<AppState> {
        let mut state = state(dir, items);
        state.shell.overlays.toolbar_editor = Some(ToolbarEditor::default());
        let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt
    }

    fn settle(rt: &mut Runtime<AppState>) {
        for step in 1..60 {
            let _ = rt.frame(step as f64 / 60.0);
        }
    }

    fn items(rt: &Runtime<AppState>) -> Vec<String> {
        config(&rt.state)
            .items()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    /// What a new start would read.
    fn stored(rt: &Runtime<AppState>) -> ToolbarConfig {
        let path = rt.state.config.as_ref().unwrap().path();
        ConfigFile::load(path).config().toolbar.clone()
    }

    fn status(rt: &Runtime<AppState>) -> String {
        let editor = rt.state.shell.overlays.toolbar_editor.as_ref();
        editor.unwrap().status.clone()
    }

    fn press_key(rt: &mut Runtime<AppState>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::NONE,
        });
        let _ = rt.frame(0.0);
        let _ = rt.frame(0.0);
    }

    /// Focus `key` and press it with the space bar.
    fn space(rt: &mut Runtime<AppState>, key: &str) {
        let target = key.to_owned();
        rt.update(move |_, tx| tx.focus(target, true));
        let _ = rt.frame(0.0);
        assert!(focused(rt, key), "{key} takes the focus");
        press_key(rt, Key::Text(" ".into()));
    }

    fn focused(rt: &mut Runtime<AppState>, key: &str) -> bool {
        let mut on = false;
        rt.update(|_, tx| on = tx.focus_within(key));
        on
    }

    #[test]
    fn every_edit_works_from_the_keyboard_is_saved_and_is_announced() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = editing(&dir, r#"["ops.cut", "separator", "ops.copy"]"#);

            space(&mut rt, "toolbar-editor/add/ops.copy_path");
            assert_eq!(
                items(&rt),
                ["ops.cut", "separator", "ops.copy", "ops.copy_path"]
            );
            assert!(status(&rt).contains(&t("ops.copy_path")), "{}", status(&rt));
            assert!(
                focused(&mut rt, "toolbar-editor/add/ops.duplicate"),
                "focus goes to the next action to add",
            );

            space(&mut rt, "toolbar-editor/up/ops.copy_path");
            assert_eq!(items(&rt)[2], "ops.copy_path");
            let moved = t_args(
                "toolbar.moved",
                &[
                    ("name", t("ops.copy_path")),
                    ("position", "3".into()),
                    ("total", "4".into()),
                ],
            );
            assert_eq!(status(&rt), moved);
            assert!(focused(&mut rt, "toolbar-editor/up/ops.copy_path"));

            space(&mut rt, "toolbar-editor/up/separator-1");
            assert_eq!(items(&rt)[0], "separator");
            assert!(
                focused(&mut rt, "toolbar-editor/down/separator-1"),
                "the first entry can only go down",
            );

            space(&mut rt, "toolbar-editor/text/ops.copy");
            assert!(stored(&rt).shows_label("ops.copy"));

            space(&mut rt, "toolbar-editor/remove/ops.cut");
            assert_eq!(items(&rt), ["separator", "ops.copy_path", "ops.copy"]);
            assert!(status(&rt).contains(&t("ops.cut")));
            assert!(focused(&mut rt, "toolbar-editor/remove/ops.copy_path"));
            assert_eq!(stored(&rt), config(&rt.state));

            space(&mut rt, "toolbar-editor/reset");
            assert!(config(&rt.state).is_default() && stored(&rt).is_default());
            assert_eq!(status(&rt), t("toolbar.reset_done"));
        });
    }

    #[test]
    fn removing_everything_leaves_an_empty_bar_and_a_place_for_the_focus() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = editing(&dir, r#"["ops.cut"]"#);
            space(&mut rt, "toolbar-editor/remove/ops.cut");
            assert!(items(&rt).is_empty() && stored(&rt).items().is_empty());
            assert!(focused(&mut rt, "toolbar-editor/add/separator"));
            space(&mut rt, "toolbar-editor/add/separator");
            space(&mut rt, "toolbar-editor/add/separator");
            assert_eq!(items(&rt), ["separator", "separator"]);
        });
    }

    #[test]
    fn unknown_ids_are_listed_and_can_only_be_moved_or_removed() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = editing(&dir, r#"["future.action", "ops.copy"]"#);
            assert!(rt.find("toolbar-editor/row/future.action").is_some());
            assert!(rt.find("toolbar-editor/text/future.action").is_none());
            space(&mut rt, "toolbar-editor/down/future.action");
            assert_eq!(items(&rt), ["ops.copy", "future.action"]);
            space(&mut rt, "toolbar-editor/remove/future.action");
            assert_eq!(items(&rt), ["ops.copy"]);
        });
    }

    fn center(rt: &Runtime<AppState>, key: &str) -> (f32, f32) {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("{key}")).0;
        (x + w * 0.4, y + h / 2.0)
    }

    fn drag(rt: &mut Runtime<AppState>, from: &str, to: &str) {
        let (from, to) = (center(rt, from), center(rt, to));
        rt.pointer_down(from.0, from.1);
        for step in 1..=60 {
            let at = (step as f32 / 30.0).min(1.0);
            rt.pointer_move(from.0 + (to.0 - from.0) * at, from.1 + (to.1 - from.1) * at);
            let _ = rt.frame(step as f64 / 60.0);
        }
        rt.pointer_up(to.0, to.1);
        settle(rt);
    }

    #[test]
    fn dragging_reorders_adds_and_removes() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = editing(&dir, r#"["ops.cut", "ops.copy", "ops.paste"]"#);
            drag(
                &mut rt,
                "toolbar-editor/row/ops.cut",
                "toolbar-editor/row/ops.paste",
            );
            assert_eq!(items(&rt), ["ops.copy", "ops.paste", "ops.cut"]);

            drag(
                &mut rt,
                "toolbar-editor/available/ops.rename",
                "toolbar-editor/row/ops.paste",
            );
            assert_eq!(items(&rt).len(), 4);
            assert_eq!(items(&rt)[1], "ops.rename");

            drag(
                &mut rt,
                "toolbar-editor/row/ops.copy",
                "toolbar-editor/available/ops.trash",
            );
            assert_eq!(items(&rt), ["ops.rename", "ops.paste", "ops.cut"]);
            assert_eq!(stored(&rt), config(&rt.state));
            let editor = rt.state.shell.overlays.toolbar_editor.as_ref();
            assert!(editor.unwrap().drag.is_none());
        });
    }

    #[test]
    fn a_failed_save_changes_nothing_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let taken = dir.path().join("file");
        std::fs::write(&taken, "").unwrap();
        let mut state = AppState {
            config: Some(ConfigFile::from_source(taken.join("config.toml"), "")),
            ..AppState::default()
        };
        assert!(!edit(&mut state, |config| config.remove("ops.copy")));
        assert!(config(&state).is_default());
        assert_eq!(state.shell.overlays.toasts.len(), 1);
    }

    #[test]
    fn the_editor_opens_in_its_own_window_and_escape_closes_it() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let state = state(&dir, "[]");
            let size = (1180.0, 760.0);
            let spec = rune::AppSpec::new("Cajonera", size, AppState::default, app_view);
            let mut rt = rune::App::new(spec)
                .init(move || state)
                .headless_runtime(size, Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            rt.update(open);
            let _ = rt.frame(0.0);
            assert!(rt.find("toolbar-editor-dialog").is_none(), "not a modal");
            rt.with_window(WINDOW_KEY, |rt| {
                let _ = rt.frame(0.0);
                assert!(rt.find("toolbar-editor/reset").is_some());
                rt.click("toolbar-editor/add/ops.copy");
                let _ = rt.frame(0.0);
            })
            .expect("the editor window");
            assert_eq!(items(&rt), ["ops.copy"]);
            rt.with_window(WINDOW_KEY, |rt| press_key(rt, Key::Escape));
            assert!(rt.state.shell.overlays.toolbar_editor.is_none());
            assert!(!rt.state.shell.overlays.toolbar_editor_window);
        });
    }
}
