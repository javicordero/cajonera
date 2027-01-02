//! The command bar directly beneath the toolbar:
//! `+ New ⌄ | Cut Copy Paste Rename Share Trash | Sort ⌄ Filter ⌄ ••• ⌄` unless `[toolbar]` in the
//! configuration says otherwise. What does not fit goes to the top of the `•••` menu,
//! which is always there. The active filters follow the buttons while there is room.
//!
//! Its buttons and menus come from the action catalog (`actions.rs`). Every one reuses
//! the shell's existing `MenuCmd` dispatch and modal menu overlay, so keyboard
//! navigation, Escape, outside click dismissal and focus return behave identically
//! across single and split panes.

use super::actions::{self, Action, Context, Place};
use super::filter_menu::{Chip, filter_chips};
use super::keys::{activate_pane, file_view_key, open_command_menu, run_menu_cmd};
use super::{Ink, MenuCmd, MenuItemView, MenuView, PaneView, glyph, icons, metrics, txt};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY_MEDIUM, TYPE_SMALL};
use crate::views::files::filter::FilterAction;
use crate::views::toolbar::Room;
use cajonera_core::config::toolbar::TOOLBAR_SEPARATOR;
use rune::{El, Tx, el, row};

/// Which dropdown menu on the command bar was requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandMenu {
    /// `+ New ⌄`: New Folder, New File.
    New,
    /// `⇅ Sort ⌄`: sort key and direction.
    Sort,
    /// `Filter ⌄`: criteria for the listing (`filter_menu.rs`).
    Filter,
    /// `••• ⌄`: secondary selection and folder actions.
    More,
}

/// Build the dropdown model for `+ New ⌄`, `⇅ Sort ⌄` or `••• ⌄`. `hidden` are the
/// buttons that did not fit, which come first in `••• ⌄`.
fn menu_model(kind: CommandMenu, context: &Context, hidden: &[Button]) -> MenuView {
    let mut rows: Vec<Option<&'static Action>> = Vec::new();
    if kind == CommandMenu::More {
        rows.extend(hidden.iter().map(|button| Some(button.action)));
        rows.push(None);
    }
    // The rest of `••• ⌄` acts on a folder.
    if kind != CommandMenu::More || context.place.lists_files() {
        rows.extend(actions::menu_actions(kind).iter().filter(|row| {
            row.is_none_or(|action| !hidden.iter().any(|button| button.action.id == action.id))
        }));
    }
    let items = tidy(rows)
        .into_iter()
        .map(|action| match action {
            Some(action) => action.menu_item(context),
            None => MenuItemView::separator(),
        })
        .collect();
    MenuView { title: None, items }
}

/// Drop the separators (`None`) that have nothing to separate.
fn tidy<T>(rows: Vec<Option<T>>) -> Vec<Option<T>> {
    let mut kept: Vec<Option<T>> = Vec::with_capacity(rows.len());
    for row in rows {
        if row.is_some() || kept.last().is_some_and(Option::is_some) {
            kept.push(row);
        }
    }
    if kept.last().is_some_and(Option::is_none) {
        kept.pop();
    }
    kept
}

/// Open one of the bar's menus where the button (or the menu) that asked for it was.
pub(super) fn open_menu(s: &mut AppState, kind: CommandMenu, tx: &mut Tx) {
    let Some(pane) = s.shell.active_pane() else {
        return;
    };
    let context = Context::of_pane(s, pane.id);
    let style = Style::of_pane(s, pane, s.shell.narrow, s.appearance());
    let point = s.shell.overlays.menu_point;
    if kind == CommandMenu::Filter {
        let trigger = s.shell.overlays.menu_trigger.take().unwrap_or_default();
        super::filter_menu::open_at(s, point, trigger, tx);
        return;
    }
    let menu = menu_model(kind, &context, &Buttons::of_pane(s, &context, style).hidden);
    let trigger = s.shell.overlays.menu_trigger.take().unwrap_or_default();
    open_command_menu(s, menu, point, trigger, tx);
}

/// Open the filter menu from the keyboard, below its button when the bar shows it.
pub(super) fn open_filter_menu(s: &mut AppState, tx: &mut Tx) {
    let overlays = &s.shell.overlays;
    if !super::filter_menu::available(s)
        || overlays.name_dialog.is_some()
        || overlays.batch_rename.is_some()
        || overlays.confirm.is_some()
        || overlays.op_error_summary.is_some()
    {
        return;
    }
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    let key = format!("{}/{}", bar_key(s, pane.0), actions::FILTER.key);
    tx.read_layout(key, |s: &mut AppState, rect, tx| {
        let point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
        let trigger = file_view_key(s);
        super::filter_menu::open_at(s, point, trigger, tx);
    });
}

/// How the buttons of one bar are drawn.
#[derive(Clone, Copy)]
struct Style {
    pane: u32,
    /// Narrow or split panes: smaller buttons without names.
    compact: bool,
    appearance: theme::Appearance,
}

impl Style {
    fn of_pane(s: &AppState, pane: &PaneView, narrow: bool, appearance: theme::Appearance) -> Self {
        Self {
            pane: pane.id,
            compact: narrow
                || pane.toolbar.narrow
                || pane.toolbar.split_active
                || room(s, pane.id) != Room::Full,
            appearance,
        }
    }

    fn gap(self) -> f32 {
        if self.compact { 2.0 } else { 6.0 }
    }

    fn height(self) -> f32 {
        if self.compact {
            metrics::TOOLBAR_BUTTON
        } else {
            35.0
        }
    }

    fn icon(self) -> f32 {
        if self.compact { 16.0 } else { 18.0 }
    }
}

/// One action of the bar.
#[derive(Clone, Copy)]
struct Button {
    /// Its id in the configuration. The Trash replaces some actions with its own.
    id: &'static str,
    action: &'static Action,
    named: bool,
}

/// The buttons of one bar.
struct Buttons {
    /// Left to right; `None` separates groups.
    shown: Vec<Option<Button>>,
    /// The ones without room, offered by the More menu.
    hidden: Vec<Button>,
    /// Buttons that only this place has, after the More menu.
    place: Vec<&'static Action>,
}

impl Buttons {
    fn of_pane(s: &AppState, context: &Context, style: Style) -> Self {
        let config = super::toolbar_editor::config(s);
        let mut all: Vec<Option<Button>> = Vec::new();
        let has = |all: &[Option<Button>], id: &str| {
            all.iter().flatten().any(|button| button.action.id == id)
        };
        for id in config.items() {
            if id == TOOLBAR_SEPARATOR {
                all.push(None);
            } else if let Some(placed) = actions::placeable(id) {
                let action = placed.in_place(context.place);
                if !has(&all, action.id) {
                    all.push(Some(Button {
                        id: placed.id,
                        action,
                        named: config.shows_label(id) && !style.compact,
                    }));
                }
            }
        }
        let mut all = tidy(all);
        let mut place: Vec<_> = actions::place_actions(context.place)
            .iter()
            .copied()
            .filter(|action| !has(&all, action.id))
            .collect();
        // Deleting from the Trash must not depend on what the user keeps in the bar.
        if context.place == Place::Trash && !has(&all, actions::TRASH_DELETE.id) {
            place.insert(0, &actions::TRASH_DELETE);
        }

        // Unknown until the first layout: assume there is room, as there usually is.
        let Some(room) = s.command_bar_width.get(&style.pane) else {
            return Self {
                shown: all,
                hidden: Vec::new(),
                place,
            };
        };
        let mut tail = more_width(style);
        if !place.is_empty() {
            tail += style.gap() + SEPARATOR_W;
        }
        for action in &place {
            tail += style.gap() + place_width(action, context, style);
        }
        let widths: Vec<f32> = all
            .iter()
            .map(|item| match item {
                Some(button) => button_width(button, context, style),
                None => SEPARATOR_W,
            })
            .collect();
        let rest = all.split_off(fitting(&widths, style.gap(), room - tail));
        Self {
            shown: tidy(all),
            hidden: rest.into_iter().flatten().collect(),
            place,
        }
    }
}

const SEPARATOR_W: f32 = 1.0;
const CHEVRON_W: f32 = 11.0;
/// Between the icon, the name and the chevron of one button.
const INNER_GAP: f32 = 6.0;

/// How many items fit in `room`, each followed by `gap`.
fn fitting(widths: &[f32], gap: f32, room: f32) -> usize {
    let mut used = 0.0;
    widths
        .iter()
        .take_while(|width| {
            used += **width + gap;
            // Layout rounds to whole pixels.
            used <= room + 0.5
        })
        .count()
}

fn name_width(name: &str) -> f32 {
    rune::text::measure(name, &[], TYPE_BODY_MEDIUM.rune(), None).0
}

fn button_width(button: &Button, context: &Context, style: Style) -> f32 {
    let menu = button.action.is_menu();
    if !button.named && !menu {
        return style.height();
    }
    let mut width = style.icon() + 2.0 * side_padding(button.named);
    if button.named {
        width += INNER_GAP + name_width(&button.action.name(context));
    }
    if menu {
        width += INNER_GAP + CHEVRON_W;
    }
    width
}

fn side_padding(named: bool) -> f32 {
    if named { 8.0 } else { 6.0 }
}

fn more_width(style: Style) -> f32 {
    style.icon() + 2.0 * side_padding(false) + INNER_GAP + CHEVRON_W
}

/// Side padding and icon size of a button that belongs to a place.
fn place_metrics(style: Style) -> (f32, f32) {
    if style.compact {
        (8.0, 15.0)
    } else {
        (10.0, 16.0)
    }
}

fn place_width(action: &Action, context: &Context, style: Style) -> f32 {
    let (padding, icon) = place_metrics(style);
    let name = if style.compact {
        0.0
    } else {
        INNER_GAP + name_width(&action.name(context))
    };
    icon + 2.0 * padding + name
}

/// Remove the action `id` from the bar, leaving the keyboard on the More button.
pub(super) fn remove_item(s: &mut AppState, id: &str, tx: &mut Tx) {
    if super::toolbar_editor::edit(s, |config| config.remove(id)) {
        tx.animated();
        let Some(pane) = s.shell.active_pane().map(|pane| pane.id) else {
            return;
        };
        let ring = tx.press_point().is_none();
        tx.focus_when_shown(format!("{}/more", bar_key(s, pane)), ring);
    }
}

/// Show or hide the name of the action `id` in the bar.
pub(super) fn toggle_label(s: &mut AppState, id: &str) {
    super::toolbar_editor::edit(s, |config| {
        let show = !config.shows_label(id);
        config.set_label(id, show)
    });
}

/// Key of the bar of `pane`: a single pane shares its bar with the window.
fn bar_key(s: &AppState, pane: u32) -> String {
    if s.shell.panes.len() == 1 {
        "shell/chrome-top/command-bar".to_owned()
    } else {
        format!("pane/{pane}/command-bar")
    }
}

/// The right-click menu of the bar, or of the button of the action `id`.
fn customize_menu(s: &AppState, id: Option<&'static str>) -> MenuView {
    let mut items = Vec::new();
    if let Some(id) = id {
        let named = super::toolbar_editor::config(s).shows_label(id);
        items.push(
            MenuItemView::new("toolbar-remove", t("toolbar.remove"))
                .action(MenuCmd::RemoveToolbarItem)
                .arg(id),
        );
        items.push(MenuItemView {
            checked: named,
            ..MenuItemView::new("toolbar-text", t("toolbar.show_text"))
                .action(MenuCmd::ToggleToolbarLabel)
                .arg(id)
        });
        items.push(MenuItemView::separator());
    }
    items.push(
        MenuItemView::new("toolbar-customize", t("toolbar.customize"))
            .action(MenuCmd::CustomizeToolbar),
    );
    MenuView { title: None, items }
}

/// Open [`customize_menu`] on right click, the Menu key or Shift+F10. `trigger` gets the
/// keyboard back when the menu closes.
fn customizable(target: El, pane: u32, id: Option<&'static str>, trigger: Option<String>) -> El {
    target.on_secondary_press(move |s: &mut AppState, press, tx| {
        activate_pane(s, pane);
        let menu = customize_menu(s, id);
        let trigger = trigger.clone().unwrap_or_else(|| file_view_key(s));
        open_command_menu(s, menu, Some((press.x, press.y)), trigger, tx);
    })
}

/// The part every button shares: size, states and accessibility.
fn button(label: String, help: String, enabled: bool, style: Style) -> El {
    let p = style.appearance.palette();
    let button = row()
        .h(style.height())
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(enabled)
        .role("button")
        .label(label)
        .help(help);
    if enabled {
        button
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
    } else {
        button.cursor(rune::Cursor::Default).disabled(true)
    }
}

/// Run `command` for the pane of this bar. Commands that open a menu get it below the
/// button at `key`.
fn press(s: &mut AppState, tx: &mut Tx, pane: u32, key: &str, command: MenuCmd) {
    activate_pane(s, pane);
    let opens_menu = matches!(
        command,
        MenuCmd::CommandMenu(_) | MenuCmd::OpenWith | MenuCmd::SendViaKdeConnect
    );
    if !opens_menu {
        run_menu_cmd(s, command, tx);
        return;
    }
    let trigger = key.to_owned();
    tx.read_layout(key.to_owned(), move |s: &mut AppState, rect, tx| {
        s.shell.overlays.menu_point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
        s.shell.overlays.menu_trigger = Some(trigger);
        run_menu_cmd(s, command, tx);
    });
}

fn action_button(
    Button { id, action, named }: Button,
    context: &Context,
    prefix: &str,
    style: Style,
) -> El {
    let p = style.appearance.palette();
    let enabled = action.enabled(context);
    let name = action.name(context);
    let (icon_ink, text_ink, chevron_ink) = if !enabled {
        (p.text_disabled, p.text_disabled, p.text_disabled)
    } else if action.checked(context) {
        // What it switches is on, which changes the files in view.
        (p.accent, p.accent, p.accent)
    } else {
        (p.text_secondary, p.text_primary, p.text_muted)
    };
    let mut button = button(name.clone(), action.help(context), enabled, style).child(glyph(
        action.icon,
        style.icon(),
        icon_ink.ink(),
    ));
    button = if named || action.is_menu() {
        button.px(side_padding(named)).gap(INNER_GAP)
    } else {
        button.w(style.height()).justify_center()
    };
    if named {
        button = button.child(txt(name, TYPE_BODY_MEDIUM, text_ink.ink()));
    }
    if action.is_menu() {
        button = button.child(glyph(&icons::CHEVRON_DOWN, CHEVRON_W, chevron_ink.ink()));
    }
    // Focus is asked for by key, and split panes repeat the buttons.
    let key = format!("{prefix}/{}", action.key);
    if !enabled {
        // A disabled button takes no presses, but it can still be removed.
        return customizable(row().child(button.key(key)), style.pane, Some(id), None);
    }
    let trigger = Some(key.clone());
    let button = button
        .key(key.clone())
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(s, tx, style.pane, &key, action.command);
        });
    customizable(button, style.pane, Some(id), trigger)
}

/// A button that only the Trash or Bookmarks shows, always with its name when there is
/// room.
fn place_button(action: &'static Action, context: &Context, prefix: &str, style: Style) -> El {
    let p = style.appearance.palette();
    let enabled = action.enabled(context);
    let name = action.name(context);
    let (icon_ink, text_ink) = if enabled {
        (p.text_secondary, p.text_primary)
    } else {
        (p.text_disabled, p.text_disabled)
    };
    let (padding, icon) = place_metrics(style);
    let mut button = button(name.clone(), name.clone(), enabled, style)
        .key(action.key)
        .px(padding)
        .gap(INNER_GAP)
        .child(glyph(action.icon, icon, icon_ink.ink()));
    if !style.compact {
        button = button.child(txt(name, TYPE_BODY_MEDIUM, text_ink.ink()));
    }
    if enabled {
        let key = format!("{prefix}/{}", action.key);
        button = button.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(s, tx, style.pane, &key, action.command);
        });
    }
    button
}

fn more_button(context: &Context, overflow: bool, prefix: &str, style: Style) -> El {
    let p = style.appearance.palette();
    let enabled = overflow || context.place.lists_files();
    let (icon_ink, chevron_ink) = if enabled {
        (p.text_secondary, p.text_muted)
    } else {
        (p.text_disabled, p.text_disabled)
    };
    let label = t("command_bar.more");
    let key = format!("{prefix}/more");
    let mut button = button(label.clone(), label, enabled, style)
        .key(key.clone())
        .px(side_padding(false))
        .gap(INNER_GAP)
        .child(glyph(&icons::MORE, style.icon(), icon_ink.ink()))
        .child(glyph(&icons::CHEVRON_DOWN, CHEVRON_W, chevron_ink.ink()));
    if enabled {
        button = button.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(
                s,
                tx,
                style.pane,
                &key,
                MenuCmd::CommandMenu(CommandMenu::More),
            );
        });
    }
    button
}

const CHIP_H: f32 = 25.0;
const CHIP_GAP: f32 = 5.0;
const CHIP_PADDING: f32 = 9.0;
const CHIP_INNER_GAP: f32 = 6.0;
const CHIP_CLOSE: f32 = 12.0;
const CHIP_DOT: f32 = 9.0;
/// Longer names, which only tags have, end in an ellipsis.
const CHIP_TEXT_MAX: f32 = 150.0;

fn small_width(text: &str) -> f32 {
    rune::text::measure(text, &[], TYPE_SMALL.rune(), None)
        .0
        .ceil()
}

fn chip_width(chip: &Chip) -> f32 {
    let dot = if chip.dot.is_some() {
        CHIP_DOT + CHIP_INNER_GAP
    } else {
        0.0
    };
    2.0 * CHIP_PADDING
        + dot
        + small_width(&chip.label).min(CHIP_TEXT_MAX)
        + CHIP_INNER_GAP
        + CHIP_CLOSE
}

/// A pill of the filters: what it holds goes between its paddings.
fn pill(key: String, width: f32, label: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .key(key)
        .w(width)
        .min_w(width)
        .h(CHIP_H)
        .px(CHIP_PADDING)
        .gap(CHIP_INNER_GAP)
        .center_y()
        .radius(theme::RADIUS_MD)
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .focusable(true)
        .role("button")
        .label(label.clone())
        .help(label)
        .cursor(rune::Cursor::Pointer)
}

/// The active filters that fit in `room`. The other ones are counted by a last pill,
/// which opens the menu.
fn filter_strip(s: &AppState, room: f32, prefix: &str, style: Style) -> Option<El> {
    let pane = cajonera_core::PaneId(style.pane);
    let chips = filter_chips(s.files.get(&pane)?, &s.tags.library);
    let total = chips.len();
    if total == 0 {
        return None;
    }
    let p = style.appearance.palette();
    let more_width = 2.0 * CHIP_PADDING + small_width(&format!("+{total}"));
    let widths: Vec<f32> = chips.iter().map(chip_width).collect();
    let used: f32 = widths.iter().map(|width| width + CHIP_GAP).sum();
    let mut count = fitting(&widths, CHIP_GAP, room);
    if count < total {
        count = fitting(&widths, CHIP_GAP, room - more_width - CHIP_GAP);
        if room < more_width + CHIP_GAP {
            return None;
        }
    }
    let mut strip = row().key("filters").h_full().center_y().gap(CHIP_GAP);
    for (index, (chip, width)) in chips.into_iter().zip(widths).take(count).enumerate() {
        let label = t_args("filter_row.remove", &[("name", chip.label.clone())]);
        let mut pill = pill(
            format!("{prefix}/filters/{index}"),
            width,
            label,
            style.appearance,
        )
        .fill(p.accent_muted.ink())
        .hover_fill(p.selection.ink());
        if let Some(color) = chip.dot {
            pill = pill.child(
                el().size(CHIP_DOT, CHIP_DOT)
                    .radius(CHIP_DOT / 2.0)
                    .fill(color.ink())
                    .border(1.0, p.border_subtle.ink())
                    .a11y_hidden(),
            );
        }
        let remove = chip.remove;
        strip = strip.child(
            pill.child(
                txt(chip.label, TYPE_SMALL, p.text_primary.ink())
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            )
            .child(glyph(&icons::CLOSE, CHIP_CLOSE, p.accent.ink()))
            .on_press(move |s: &mut AppState, _: &mut Tx| {
                activate_pane(s, style.pane);
                s.change_filter(remove.clone());
            }),
        );
    }
    if count < total {
        let key = format!("{prefix}/filters/more");
        strip = strip.child(
            pill(
                key.clone(),
                more_width,
                t("filter_menu.title"),
                style.appearance,
            )
            .fill(p.accent_muted.ink())
            .hover_fill(p.selection.ink())
            .child(txt(
                format!("+{}", total - count),
                TYPE_SMALL,
                p.text_primary.ink(),
            ))
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                press(s, tx, style.pane, &key, actions::FILTER.command);
            }),
        );
    } else if total > 1 {
        let label = t("filter_row.clear");
        let width = 2.0 * CHIP_PADDING + small_width(&label);
        if used + width <= room {
            strip = strip.child(
                pill(
                    format!("{prefix}/filters/clear"),
                    width,
                    label.clone(),
                    style.appearance,
                )
                .hover_fill(p.surface_hover.ink())
                .child(txt(label, TYPE_SMALL, p.text_secondary.ink()))
                .on_press(move |s: &mut AppState, _: &mut Tx| {
                    activate_pane(s, style.pane);
                    s.change_filter(FilterAction::Clear);
                }),
            );
        }
    }
    Some(strip)
}

/// Grid or list switch at the end of the bar in Bookmarks.
fn bookmark_layouts(s: &AppState, appearance: theme::Appearance) -> El {
    use super::bookmarks::BookmarkLayout;
    let p = appearance.palette();
    let segment =
        |key: &'static str, icon: &'static rune::Icon, help: String, layout: BookmarkLayout| {
            let ink = if s.bookmarks.layout == layout {
                p.accent
            } else {
                p.text_secondary
            };
            row()
                .key(key)
                .size(28.0, 26.0)
                .center()
                .radius(5.0)
                .hover_fill(p.surface_hover.ink())
                .focusable(true)
                .role("button")
                .label(help.clone())
                .help(help)
                .cursor(rune::Cursor::Pointer)
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .on_press(move |s: &mut AppState, _: &mut Tx| s.bookmarks.layout = layout)
                .child(glyph(icon, 15.0, ink.ink()))
        };
    row()
        .h(30.0)
        .px(2.0)
        .gap(2.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .child(segment(
            "bookmarks/layout/grid",
            &icons::GRID,
            t("bookmarks.view.grid"),
            BookmarkLayout::Grid,
        ))
        .child(segment(
            "bookmarks/layout/list",
            &icons::LIST,
            t("bookmarks.view.list"),
            BookmarkLayout::List,
        ))
}

fn room(s: &AppState, pane: u32) -> Room {
    s.pane_room.get(&pane).copied().unwrap_or_default()
}

/// Render one pane's command bar.
pub(super) fn view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
    lifted: bool,
) -> El {
    let p = appearance.palette();
    let context = Context::of_pane(s, pane.id);
    let style = Style::of_pane(s, pane, narrow, appearance);
    let prefix = if lifted {
        "shell/chrome-top/command-bar".to_owned()
    } else {
        format!("pane/{}/command-bar", pane.id)
    };
    let separator = |index: usize| {
        el().key(format!("separator-{index}"))
            .w(SEPARATOR_W)
            .h(20.0)
            .fill(p.border_subtle.ink())
    };

    let buttons = Buttons::of_pane(s, &context, style);
    let id = pane.id;
    // It takes what the controls at the end leave, whatever it holds.
    let mut actions = row()
        .w(0.0)
        .grow(1.0)
        .h_full()
        .gap(style.gap())
        .center_y()
        .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
            if s.command_bar_width.get(&id) != Some(&rect[2]) {
                s.command_bar_width.insert(id, rect[2]);
            }
        });
    let end = buttons.shown.len();
    // What the buttons leave free. Unknown until the first layout.
    let used: f32 = buttons
        .shown
        .iter()
        .map(|item| match item {
            Some(button) => button_width(button, &context, style),
            None => SEPARATOR_W,
        } + style.gap())
        .sum();
    let free = s
        .command_bar_width
        .get(&id)
        .map(|room| room - used - more_width(style) - style.gap());
    for (index, item) in buttons.shown.into_iter().enumerate() {
        actions = actions.child(match item {
            Some(button) => action_button(button, &context, &prefix, style),
            None => separator(index),
        });
    }
    if context.filters > 0
        && let Some(strip) = free.and_then(|free| filter_strip(s, free, &prefix, style))
    {
        actions = actions.child(strip);
    }
    actions = actions.child(more_button(
        &context,
        !buttons.hidden.is_empty(),
        &prefix,
        style,
    ));
    if !buttons.place.is_empty() {
        actions = actions.child(separator(end));
    }
    for action in buttons.place {
        actions = actions.child(place_button(action, &context, &prefix, style));
    }

    let bar = row()
        .key("command-bar")
        .w_full()
        .h(metrics::COMMAND_BAR)
        .px(metrics::SIDEBAR_PADDING)
        .gap(style.gap())
        .center_y()
        .fill(crate::theme::window_fill(p.bg).ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .role("toolbar")
        .label(t("toolbar.placed"))
        .child(actions)
        .child(if context.place == Place::Bookmarks {
            bookmark_layouts(s, appearance)
        } else {
            crate::views::toolbar::trailing_controls(
                &pane.toolbar,
                room(s, pane.id),
                style.compact,
                appearance,
            )
        });
    let bar = customizable(bar, pane.id, None, None);

    if pane.active {
        bar
    } else {
        bar.opacity(theme::OPACITY_INACTIVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::files::{FilesHost, FilesPane};
    use crate::views::shell::{ShellView, view as shell_view};
    use cajonera_core::{EntryKind, FileEntry, PaneId, SortSpec};
    use rune::{Cx, Env, Runtime};
    use std::path::PathBuf;

    fn render_shell(state: &AppState, _: &mut Cx<AppState>) -> El {
        shell_view(state, &state.shell)
    }

    fn state_with_entries(entries: Vec<FileEntry>, selected: Vec<PathBuf>) -> AppState {
        let mut state = AppState::default();
        let pane_id = PaneId(0);
        let mut files = FilesPane::new(theme::Appearance::Dark);
        files.set_entries(entries);
        files.files_mut().selection.set_paths(selected, false);
        state.files.insert(pane_id, files);
        state.shell = ShellView::sample();
        state
    }

    fn sample_entry(id: u32, name: &str, kind: EntryKind) -> FileEntry {
        FileEntry {
            readonly: false,
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .1,
            kind,
            hidden: false,
            size: Some(128),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn command_bar_menus_match_selection_state() {
        let none = menu_model(
            CommandMenu::New,
            &Context {
                count: 0,
                entries: 2,
                single_file: false,
                sort: SortSpec::default(),
                ..Context::default()
            },
            &[],
        );
        let new_keys: Vec<&str> = none.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(new_keys, ["new-folder", "new-file"]);
        assert!(none.items.iter().all(|i| i.enabled));

        let single_more = menu_model(
            CommandMenu::More,
            &Context {
                count: 1,
                entries: 2,
                single_file: true,
                sort: SortSpec::default(),
                ..Context::default()
            },
            &[],
        );
        let item = |k: &str| single_more.items.iter().find(|i| i.key == k).unwrap();
        assert!(item("copy-path").enabled);
        assert!(item("duplicate").enabled);
        assert!(item("delete").enabled && item("delete").danger);
        assert!(item("open-with").enabled);
        assert!(item("select-all").enabled);
        assert!(item("deselect-all").enabled);
        assert!(item("properties").enabled);

        let empty_more = menu_model(
            CommandMenu::More,
            &Context {
                count: 0,
                entries: 0,
                single_file: false,
                sort: SortSpec::default(),
                ..Context::default()
            },
            &[],
        );
        let empty_item = |k: &str| empty_more.items.iter().find(|i| i.key == k).unwrap();
        assert!(empty_item("copy-path").enabled, "the open folder");
        assert!(!empty_item("duplicate").enabled);
        assert!(!empty_item("delete").enabled);
        assert!(!empty_item("open-with").enabled);
        assert!(!empty_item("select-all").enabled);
        assert!(!empty_item("deselect-all").enabled);
        assert!(empty_item("properties").enabled);
    }

    #[test]
    fn command_bar_buttons_render_and_open_dropdowns() {
        std::thread::Builder::new()
            .name("command-bar-test".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let entries = vec![
                    sample_entry(1, "a.txt", EntryKind::File),
                    sample_entry(2, "b.txt", EntryKind::File),
                ];
                let selected = vec![entries[0].path()];
                let state = state_with_entries(entries, selected);
                let mut rt =
                    Runtime::new(state, render_shell, (1180.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);

                for key in [
                    "shell/chrome-top/command-bar",
                    "shell/chrome-top/command-bar/new",
                    "shell/chrome-top/command-bar/cut",
                    "shell/chrome-top/command-bar/copy",
                    "shell/chrome-top/command-bar/paste",
                    "shell/chrome-top/command-bar/rename",
                    "shell/chrome-top/command-bar/share",
                    "shell/chrome-top/command-bar/trash",
                    "shell/chrome-top/command-bar/sort",
                    "shell/chrome-top/command-bar/filter",
                    "shell/chrome-top/command-bar/more",
                ] {
                    assert!(rt.presented(key).is_some(), "missing {key}");
                }

                let bar = rt.presented("shell/chrome-top/command-bar").unwrap().0;
                let more = rt.presented("shell/chrome-top/command-bar/more").unwrap().0;
                assert!(
                    more[0] + more[2] <= bar[0] + bar[2],
                    "more button stays inside command bar: more={more:?} bar={bar:?}"
                );

                // Click `+ New ⌄` and confirm its dropdown opens anchored right below it.
                let new_rect = rt.presented("shell/chrome-top/command-bar/new").unwrap().0;
                let (cx, cy) = (
                    new_rect[0] + new_rect[2] / 2.0,
                    new_rect[1] + new_rect[3] / 2.0,
                );
                rt.pointer_down(cx, cy);
                rt.pointer_up(cx, cy);
                let _ = rt.frame(1.0 / 60.0);
                let _ = rt.frame(2.0 / 60.0);
                let point = rt
                    .state
                    .shell
                    .overlays
                    .menu_point
                    .expect("new dropdown must anchor to the button, not top-right fallback");
                assert!(
                    (point.0 - new_rect[0]).abs() < 1.0
                        && (point.1 - (new_rect[1] + new_rect[3] + 2.0)).abs() < 1.0,
                    "unexpected anchor point {point:?} for button {new_rect:?}"
                );
                let menu = rt
                    .state
                    .shell
                    .overlays
                    .menu
                    .as_ref()
                    .expect("new dropdown opens");
                let keys: Vec<&str> = menu.items.iter().map(|i| i.key.as_str()).collect();
                assert_eq!(keys, ["new-folder", "new-file"]);
                assert!(rt.presented("menu/new-folder").is_some());
                let menu_rect = rt.presented("overlay/menu").expect("menu presented").0;
                assert!(
                    (menu_rect[0] - new_rect[0]).abs() < 2.0,
                    "menu left edge aligns with button: menu={menu_rect:?} new={new_rect:?}"
                );
                assert!(
                    menu_rect[1] >= new_rect[1] + new_rect[3],
                    "menu opens below button: menu={menu_rect:?} new={new_rect:?}"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn command_bar_fits_narrow_pane() {
        std::thread::Builder::new()
            .name("command-bar-narrow".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let state = AppState {
                    shell: ShellView::sample_narrow(),
                    ..AppState::default()
                };
                let mut rt = Runtime::new(state, render_shell, (420.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let bar = rt
                    .presented("shell/chrome-top/command-bar")
                    .expect("bar present")
                    .0;
                let more = rt
                    .presented("shell/chrome-top/command-bar/more")
                    .expect("more present")
                    .0;
                assert!(
                    more[0] + more[2] <= bar[0] + bar[2] + 0.5,
                    "more button stays inside narrow command bar: more={more:?} bar={bar:?}"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    /// A folder with one file selected and `toolbar` as the `[toolbar]` section.
    fn customized(dir: &tempfile::TempDir, toolbar: &str) -> AppState {
        let entries = vec![
            sample_entry(1, "a.txt", EntryKind::File),
            sample_entry(2, "b.txt", EntryKind::File),
        ];
        let selected = vec![entries[0].path()];
        AppState {
            config: Some(cajonera_core::config::ConfigFile::from_source(
                dir.path().join("config.toml"),
                &format!("[toolbar]\n{toolbar}"),
            )),
            ..state_with_entries(entries, selected)
        }
    }

    fn runtime(state: AppState, width: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(state, render_shell, (width, 760.0), Env::new(true, 1.0));
        for step in 0..30 {
            let _ = rt.frame(step as f64 / 60.0);
        }
        rt
    }

    /// Every action the bar takes, all of them with their name.
    fn everything() -> (String, Vec<&'static Action>) {
        let actions: Vec<_> = actions::offered(true).collect();
        let ids: Vec<_> = actions.iter().map(|action| action.id).collect();
        (format!("items = {ids:?}\nlabels = {ids:?}\n"), actions)
    }

    const BAR: &str = "shell/chrome-top/command-bar";

    fn rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.presented(key).unwrap_or_else(|| panic!("{key}")).0
    }

    fn menu_keys(rt: &Runtime<AppState>) -> Vec<String> {
        let menu = rt.state.shell.overlays.menu.as_ref().expect("a menu");
        menu.items.iter().map(|item| item.key.clone()).collect()
    }

    /// The widths decide what fits, so they have to be the ones on screen.
    #[test]
    fn computed_widths_are_the_ones_on_screen() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let (toolbar, actions) = everything();
            {
                for narrow in [false, true] {
                    let mut state = customized(&dir, &toolbar);
                    state.shell.narrow = narrow;
                    let rt = runtime(state, 4000.0);
                    let s = &rt.state;
                    let context = Context::of_pane(s, 0);
                    let pane = &s.shell.panes[0];
                    let style = Style::of_pane(s, pane, narrow, s.appearance());
                    assert_eq!(style.compact, narrow);
                    let buttons = Buttons::of_pane(s, &context, style);
                    assert!(buttons.hidden.is_empty());
                    assert_eq!(buttons.shown.len(), actions.len());
                    for button in buttons.shown.iter().flatten() {
                        let laid = rect(&rt, &format!("{BAR}/{}", button.action.key))[2];
                        let computed = button_width(button, &context, style);
                        assert!(
                            (laid - computed).abs() <= 1.0,
                            "{}: {laid} on screen, {computed} computed",
                            button.id
                        );
                    }
                    let more = rect(&rt, &format!("{BAR}/more"))[2];
                    assert!((more - more_width(style)).abs() <= 1.0);
                }
            }
        });
    }

    #[test]
    fn what_does_not_fit_goes_to_the_top_of_the_more_menu() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let (toolbar, actions) = everything();
            for width in [300.0, 420.0, 640.0, 900.0, 1180.0, 1600.0] {
                let mut rt = runtime(customized(&dir, &toolbar), width);
                let bar = rect(&rt, BAR);
                let shown: Vec<&str> = actions
                    .iter()
                    .map(|action| action.key)
                    .filter(|key| rt.presented(&format!("{BAR}/{key}")).is_some())
                    .collect();
                assert!(!shown.is_empty(), "{width}");
                // Medium windows hide the names, so everything fits there.
                assert_eq!(shown.len() < actions.len(), width != 1180.0, "{width}");
                let end = ["toolbar/views", "toolbar/layouts", "toolbar/overflow"]
                    .iter()
                    .filter_map(|key| rt.presented(key))
                    .map(|(rect, _)| rect[0])
                    .fold(bar[0] + bar[2], f32::min);
                let mut last = 0.0;
                for key in shown.iter().copied().chain(["more"]) {
                    let at = rect(&rt, &format!("{BAR}/{key}"));
                    assert!(at[0] >= last, "{key} overlaps at {width}");
                    last = at[0] + at[2];
                    assert!(last <= end + 0.5, "{key} is cut at {width}");
                }

                rt.click(&format!("{BAR}/more"));
                let _ = rt.frame(0.0);
                let menu = menu_keys(&rt);
                let hidden: Vec<&str> = actions.iter().map(|a| a.key).skip(shown.len()).collect();
                assert_eq!(menu[..hidden.len()], hidden, "{width}");
                let mut unique = menu.clone();
                unique.retain(|key| !key.is_empty());
                let count = unique.len();
                unique.sort();
                unique.dedup();
                assert_eq!(unique.len(), count, "repeated rows at {width}: {menu:?}");
            }
        });
    }

    #[test]
    fn split_panes_overflow_on_their_own() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let (toolbar, actions) = everything();
            let mut state = AppState::default();
            state
                .workspace
                .open_tab(dir.path(), cajonera_core::ViewMode::Details);
            state.sync_shell();
            assert!(state.split_pane(cajonera_core::SplitAxis::Horizontal));
            state.sync_shell();
            state.config = customized(&dir, &toolbar).config;
            let rt = runtime(state, 1180.0);
            assert_eq!(rt.state.shell.panes.len(), 2);
            for pane in &rt.state.shell.panes {
                let id = pane.id;
                let bar = rect(&rt, &format!("pane/{id}/command-bar"));
                let more = rect(&rt, &format!("pane/{id}/command-bar/more"));
                let controls = rect(&rt, &format!("pane/{id}/toolbar/overflow"));
                assert!(more[0] + more[2] <= controls[0] && controls[0] < bar[0] + bar[2]);
                let context = Context::of_pane(&rt.state, id);
                let style = Style::of_pane(&rt.state, pane, false, rt.state.appearance());
                let buttons = Buttons::of_pane(&rt.state, &context, style);
                assert!(!buttons.hidden.is_empty());
                assert_eq!(buttons.shown.len() + buttons.hidden.len(), actions.len());
            }
        });
    }

    /// A menu that lost its button to the More menu opens from there.
    #[test]
    fn a_menu_in_the_more_menu_still_opens() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut ids: Vec<_> = actions::offered(false).map(|action| action.id).collect();
            ids.retain(|id| *id != "command_bar.sort");
            ids.push("command_bar.sort");
            let mut rt = runtime(customized(&dir, &format!("items = {ids:?}")), 420.0);
            rt.click(&format!("{BAR}/more"));
            let _ = rt.frame(0.0);
            rt.click("menu/sort");
            let _ = rt.frame(0.0);
            assert_eq!(menu_keys(&rt)[0], "sort-name");
            assert!(rt.state.shell.overlays.menu_point.is_some());
        });
    }

    /// An open folder with every kind of filter pill, one of them a tag.
    fn filtered(width: f32) -> Runtime<AppState> {
        let mut state = AppState::default();
        state
            .workspace
            .open_tab(std::env::temp_dir(), cajonera_core::ViewMode::Details);
        state.sync_shell();
        let id = state.active_pane_id().unwrap();
        let mut files = FilesPane::new(theme::Appearance::Dark);
        let entry = sample_entry(1, "a.txt", EntryKind::File);
        state.tags.library = cajonera_core::tags::TagLibrary::with_defaults();
        state.tags.library.set_tag(&entry.path(), "red", true);
        files.set_entries(vec![entry, sample_entry(2, "b.txt", EntryKind::File)]);
        state.files.insert(id, files);
        for action in [
            FilterAction::ToggleTag("red".into()),
            FilterAction::ToggleExtension("txt".into()),
            FilterAction::ToggleExtension("a-rather-long-extension".into()),
        ] {
            state.change_filter(action);
        }
        assert_eq!(state.files_pane().unwrap().entries().len(), 1);
        runtime(state, width)
    }

    #[test]
    fn filter_pills_stay_between_the_filter_button_and_more() {
        on_big_stack(|| {
            let mut rt = filtered(1800.0);
            let pill = |n: usize| format!("{BAR}/filters/{n}");
            let button = rect(&rt, &format!("{BAR}/filter"));
            let first = rect(&rt, &pill(0));
            assert!(first[0] >= button[0] + button[2]);
            let clear = rect(&rt, &format!("{BAR}/filters/clear"));
            let more = rect(&rt, &format!("{BAR}/more"));
            assert!(clear[0] + clear[2] <= more[0]);
            let bar = rect(&rt, BAR);
            assert!(first[1] >= bar[1] && first[1] + first[3] <= bar[1] + bar[3]);
            assert!(first[2] < 90.0, "as wide as its text: {first:?}");

            rt.click(&pill(0));
            let _ = rt.frame(1.0);
            let left =
                |rt: &Runtime<AppState>| rt.state.files_pane().unwrap().filters().active_count();
            assert_eq!(left(&rt), 2, "the tag is gone");
            assert_eq!(rt.state.files_pane().unwrap().entries().len(), 2);
            rt.click(&format!("{BAR}/filters/clear"));
            let _ = rt.frame(1.1);
            assert_eq!(left(&rt), 0);
            assert!(rt.presented(&pill(0)).is_none());
        });
    }

    #[test]
    fn filter_pills_without_room_are_counted() {
        on_big_stack(|| {
            for width in [420.0, 700.0, 900.0, 1100.0, 1180.0, 1300.0, 1450.0, 1600.0] {
                let mut rt = filtered(width);
                let more = rect(&rt, &format!("{BAR}/more"));
                let end = ["toolbar/views", "toolbar/layouts", "toolbar/overflow"]
                    .iter()
                    .filter_map(|key| rt.presented(key))
                    .map(|(rect, _)| rect[0])
                    .fold(width, f32::min);
                assert!(more[0] + more[2] <= end + 0.5, "More is cut at {width}");
                let shown = (0..3)
                    .filter(|n| rt.presented(&format!("{BAR}/filters/{n}")).is_some())
                    .count();
                let rest = format!("{BAR}/filters/more");
                assert!(shown == 3 || shown == 0 || rt.presented(&rest).is_some());
                if rt.presented(&rest).is_some() {
                    rt.click(&rest);
                    let _ = rt.frame(1.0);
                    assert!(menu_keys(&rt).contains(&"nav.sidebar.tags".to_owned()));
                }
            }
        });
    }

    /// The filter menu open from its shortcut, and a clock for the frames that follow.
    fn filter_menu() -> (Runtime<AppState>, f64) {
        let mut rt = filtered(1600.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('l'),
            mods: rune::Mods {
                cmd: true,
                ctrl: true,
                shift: true,
                ..rune::Mods::NONE
            },
        });
        let mut now = 1.0;
        frames(&mut rt, &mut now);
        (rt, now)
    }

    fn frames(rt: &mut Runtime<AppState>, now: &mut f64) {
        for _ in 0..3 {
            *now += 0.1;
            let _ = rt.frame(*now);
        }
    }

    fn press(rt: &mut Runtime<AppState>, now: &mut f64, key: rune::Key) {
        rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::NONE,
        });
        frames(rt, now);
    }

    /// Move the pointer over `key` and leave it there for `ms`.
    fn rest_on(rt: &mut Runtime<AppState>, now: &mut f64, key: &str, ms: u64) {
        let [x, y, w, h] = rect(rt, key);
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        frames(rt, now);
        std::thread::sleep(std::time::Duration::from_millis(ms));
        rt.update(|s, tx| {
            super::super::floating_menu::poll(s, tx);
        });
        frames(rt, now);
    }

    fn filters(rt: &Runtime<AppState>) -> usize {
        rt.state.files_pane().unwrap().filters().active_count()
    }

    #[test]
    fn filter_submenus_open_beside_the_entry_under_the_pointer() {
        on_big_stack(|| {
            let (mut rt, mut now) = filter_menu();
            let button = rect(&rt, &format!("{BAR}/filter"));
            assert_eq!(rt.state.shell.overlays.menu_point.unwrap().0, button[0]);
            assert!(rt.presented("overlay/submenu").is_none());

            rest_on(&mut rt, &mut now, "menu/view.sort.type", 150);
            let (menu, submenu) = (rect(&rt, "overlay/menu"), rect(&rt, "overlay/submenu"));
            assert!(submenu[0] >= menu[0] + menu[2] - 8.0, "beside the menu");
            let (parent, first) = (rect(&rt, "menu/view.sort.type"), rect(&rt, "menu/folders"));
            assert!((parent[1] - first[1]).abs() <= 1.0, "{parent:?} {first:?}");

            // Crossing another entry on the way to the submenu does not change it.
            rest_on(&mut rt, &mut now, "menu/nav.sidebar.tags", 0);
            rest_on(&mut rt, &mut now, "menu/images", 300);
            assert!(rt.presented("menu/images").is_some());
            // Resting there does.
            rest_on(&mut rt, &mut now, "menu/nav.sidebar.tags", 300);
            assert!(rt.presented("menu/images").is_none());

            // Several tags can be chosen without opening the menu again.
            for (key, active) in [("blue", 4), ("green", 5), ("blue", 4)] {
                rt.click(&format!("menu/filter-tag-{key}"));
                frames(&mut rt, &mut now);
                assert_eq!(filters(&rt), active);
                assert!(rt.presented("overlay/submenu").is_some());
            }
            let menu = rt.state.shell.overlays.menu.as_ref().unwrap();
            let tags = menu.items.iter().find(|i| i.key == "nav.sidebar.tags");
            assert_eq!(tags.unwrap().shortcut.as_deref(), Some("2"));

            // An entry without a submenu closes the open one, and pressing it the menu.
            rest_on(&mut rt, &mut now, "menu/filter-clear", 300);
            assert!(rt.presented("overlay/submenu").is_none());
            rt.click("menu/filter-clear");
            frames(&mut rt, &mut now);
            assert_eq!(filters(&rt), 0);
            assert!(rt.presented("overlay/menu").is_none());
        });
    }

    #[test]
    fn filter_submenus_work_from_the_keyboard() {
        use rune::Key;
        on_big_stack(|| {
            let (mut rt, mut now) = filter_menu();
            press(&mut rt, &mut now, Key::Down);
            press(&mut rt, &mut now, Key::Up);
            press(&mut rt, &mut now, Key::Right);
            assert!(rt.presented("overlay/submenu").is_some());
            press(&mut rt, &mut now, Key::Down);
            press(&mut rt, &mut now, Key::Down);
            press(&mut rt, &mut now, Key::Enter);
            assert_eq!(filters(&rt), 4, "images, after folders and executables");
            press(&mut rt, &mut now, Key::Left);
            assert!(rt.presented("overlay/submenu").is_none());
            assert!(rt.presented("overlay/menu").is_some());

            // The keyboard is back on its entry: the next one is the date.
            press(&mut rt, &mut now, Key::Down);
            press(&mut rt, &mut now, Key::Enter);
            assert!(rt.presented("menu/date-Today").is_some());
            press(&mut rt, &mut now, Key::Escape);
            assert!(rt.presented("overlay/submenu").is_none());
            assert!(rt.presented("overlay/menu").is_some());
            press(&mut rt, &mut now, Key::Right);
            press(&mut rt, &mut now, Key::Enter);
            assert_eq!(filters(&rt), 5);
            assert!(rt.presented("overlay/menu").is_none(), "only one date fits");
        });
    }

    #[test]
    fn unknown_ids_and_idle_separators_leave_no_gap() {
        let dir = tempfile::tempdir().unwrap();
        let s = customized(
            &dir,
            r#"items = ["separator", "ops.copy", "separator", "future.action", "separator", "ops.cut", "separator"]"#,
        );
        let style = Style::of_pane(&s, &s.shell.panes[0], false, s.appearance());
        let buttons = Buttons::of_pane(&s, &Context::default(), style);
        let ids: Vec<_> = buttons.shown.iter().map(|b| b.map(|b| b.id)).collect();
        assert_eq!(ids, [Some("ops.copy"), None, Some("ops.cut")]);
    }

    #[test]
    fn fitting_counts_whole_items() {
        assert_eq!(fitting(&[10.0, 10.0, 10.0], 2.0, 36.0), 3);
        assert_eq!(fitting(&[10.0, 10.0, 10.0], 2.0, 35.0), 2);
        assert_eq!(fitting(&[10.0], 2.0, -5.0), 0);
        assert_eq!(
            tidy(vec![None, Some(1), None, None, Some(2), None]).len(),
            3
        );
    }

    #[test]
    fn the_trash_keeps_its_own_buttons_whatever_the_bar_holds() {
        let dir = tempfile::tempdir().unwrap();
        let trash = Context {
            place: Place::Trash,
            ..Context::default()
        };
        let own = |items: &str, context: &Context| {
            let s = customized(&dir, &format!("items = {items}"));
            let style = Style::of_pane(&s, &s.shell.panes[0], false, s.appearance());
            let buttons = Buttons::of_pane(&s, context, style);
            let shown: Vec<_> = buttons
                .shown
                .iter()
                .flatten()
                .map(|b| b.action.id)
                .collect();
            let place: Vec<_> = buttons.place.iter().map(|action| action.id).collect();
            (shown, place)
        };
        assert_eq!(
            own(r#"["ops.copy", "ops.trash"]"#, &trash),
            (
                vec!["ops.copy", "trash.delete"],
                vec!["trash.reload", "trash.empty"]
            )
        );
        assert_eq!(
            own(r#"["ops.trash", "ops.delete", "nav.reload"]"#, &trash),
            (vec!["trash.delete", "trash.reload"], vec!["trash.empty"]),
            "nothing appears twice"
        );
        assert_eq!(
            own("[]", &trash).1,
            ["trash.delete", "trash.reload", "trash.empty"]
        );
        assert!(own("[]", &Context::default()).1.is_empty());
    }

    #[test]
    fn outside_a_folder_the_more_menu_only_holds_what_did_not_fit() {
        let trash = Context {
            place: Place::Trash,
            ..Context::default()
        };
        let copy = Button {
            id: actions::COPY.id,
            action: &actions::COPY,
            named: false,
        };
        assert!(menu_model(CommandMenu::More, &trash, &[]).items.is_empty());
        assert_eq!(
            menu_model(CommandMenu::More, &trash, &[copy]).items.len(),
            1
        );
    }

    fn right_click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect(rt, key);
        rt.secondary_down(x + w / 2.0, y + h / 2.0);
        rt.secondary_up(x + w / 2.0, y + h / 2.0);
        let _ = rt.frame(0.0);
        let _ = rt.frame(0.0);
    }

    #[test]
    fn right_click_removes_a_button_even_when_it_is_disabled() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut state = customized(&dir, r#"items = ["ops.copy", "ops.open_new_tab"]"#);
            state.files.clear();
            let mut rt = runtime(state, 1180.0);
            let key = format!("{BAR}/{}", actions::OPEN_NEW_TAB.key);
            assert!(!actions::OPEN_NEW_TAB.enabled(&Context::of_pane(&rt.state, 0)));
            right_click(&mut rt, &key);
            assert_eq!(
                menu_keys(&rt),
                ["toolbar-remove", "toolbar-text", "", "toolbar-customize"]
            );
            rt.click("menu/toolbar-text");
            let _ = rt.frame(0.0);
            let config = |rt: &Runtime<AppState>| super::super::toolbar_editor::config(&rt.state);
            assert!(config(&rt).shows_label("ops.open_new_tab"));

            right_click(&mut rt, &key);
            let menu = rt.state.shell.overlays.menu.as_ref().unwrap();
            assert!(menu.items[1].checked);
            rt.click("menu/toolbar-remove");
            for step in 30..60 {
                let _ = rt.frame(step as f64 / 60.0);
            }
            assert_eq!(config(&rt).items(), ["ops.copy"]);
            assert!(rt.presented(&key).is_none());
            let mut on_more = false;
            rt.update(|_, tx| on_more = tx.focus_within(&format!("{BAR}/more")));
            assert!(on_more, "the keyboard stays in the bar");
        });
    }

    #[test]
    fn the_bar_itself_and_its_fixed_buttons_only_offer_to_customize() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = runtime(customized(&dir, r#"items = ["ops.copy"]"#), 1180.0);
            right_click(&mut rt, BAR);
            assert_eq!(menu_keys(&rt), ["toolbar-customize"]);
            rt.update(|s, _| s.shell.overlays.menu = None);
            let _ = rt.frame(0.0);
            right_click(&mut rt, &format!("{BAR}/more"));
            assert_eq!(menu_keys(&rt), ["toolbar-customize"]);
            rt.click("menu/toolbar-customize");
            let _ = rt.frame(0.0);
            assert!(rt.state.shell.overlays.toolbar_editor.is_some());
        });
    }

    #[test]
    fn closing_a_menu_returns_the_keyboard_to_its_button() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = runtime(customized(&dir, ""), 1180.0);
            let key = format!("{BAR}/sort");
            rt.click(&key);
            let _ = rt.frame(1.0);
            assert_eq!(menu_keys(&rt)[0], "sort-name");
            rt.key(rune::KeyEvent {
                key: rune::Key::Escape,
                mods: rune::Mods::NONE,
            });
            let _ = rt.frame(1.1);
            let _ = rt.frame(1.2);
            assert!(rt.state.shell.overlays.menu.is_none());
            let mut on = false;
            rt.update(|_, tx| on = tx.focus_within(&key));
            assert!(on);
        });
    }

    #[test]
    fn the_keyboard_opens_the_menu_of_the_focused_button() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            for key in [rune::Key::ContextMenu, rune::Key::Function(10)] {
                let mut rt = runtime(customized(&dir, r#"items = ["ops.copy"]"#), 1180.0);
                rt.update(|_, tx| tx.focus(format!("{BAR}/copy"), true));
                let _ = rt.frame(0.0);
                rt.key(rune::KeyEvent {
                    key,
                    mods: rune::Mods {
                        shift: true,
                        ..rune::Mods::NONE
                    },
                });
                let _ = rt.frame(0.0);
                assert_eq!(menu_keys(&rt)[0], "toolbar-remove");
            }
        });
    }

    /// The menu of the files repeats some of these actions with its own code.
    #[test]
    fn the_file_menu_names_the_same_actions_the_same_way() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = customized(&dir, "");
        let mut shared = 0;
        for _ in 0..2 {
            for item in super::super::keys::context_menu_model(&s).items {
                let Some(action) =
                    actions::offered(true).find(|action| action.command == item.action)
                else {
                    continue;
                };
                shared += 1;
                assert_eq!(item.label, action.name(&Context::of_pane(&s, 0)));
                assert_eq!(item.shortcut.as_deref(), action.shortcut, "{}", action.id);
            }
            let files = s.files.get_mut(&PaneId(0)).unwrap();
            files.files_mut().selection.none();
        }
        assert!(shared >= 15, "{shared}");
    }
}
