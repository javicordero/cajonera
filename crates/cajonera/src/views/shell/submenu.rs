//! Submenus of the open menu: one opens beside its entry while the pointer rests on it,
//! and closes when the pointer rests on another entry.
//!
//! The state lives here and the menu is drawn from it, by the window or by the native
//! popups of [`super::floating_menu`].

use std::time::{Duration, Instant};

use rune::{Align, El, Key, KeyEvent, Mods, Side, Tx, el};

use super::super::Ink as _;
use super::keys::run_menu_cmd_on;
use super::overlays::{
    MENU_GAP, MENU_PAD, MENU_SEPARATOR_H, menu_item, menu_row_height, menu_size, submenu_surface,
};
use super::{MenuItemView, MenuView, menu_search};
use crate::state::AppState;
use crate::theme;

/// How long the pointer rests on an entry before its submenu opens.
const OPEN_DELAY: Duration = Duration::from_millis(110);
/// The same while another submenu is open: enough to cross other entries on the way to it.
const SWITCH_DELAY: Duration = Duration::from_millis(240);
/// A longer submenu scrolls. The half row shows that there is more.
const MAX_ROWS: f32 = 12.5;
/// Zero-size mark over the open entry that the submenu of an in-window menu hangs from.
const ANCHOR: &str = "overlay/submenu/anchor";

/// The submenu on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    /// Index of its entry in the menu.
    pub parent: usize,
    /// It has the keyboard, not only the pointer.
    pub keyboard: bool,
}

/// Which submenu is open, and the one the pointer is asking for.
#[derive(Clone, Debug, Default)]
pub struct Submenu {
    pub(super) open: Option<Open>,
    /// Entry under the pointer and when it takes effect.
    pending: Option<(usize, Instant)>,
}

/// What a key pressed on an entry of the menu does to the submenus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Open,
    /// Close it. The key goes on to move in the menu when it is not `consumed`.
    Close {
        consumed: bool,
    },
}

impl MenuView {
    pub(super) fn has_submenus(&self) -> bool {
        self.items.iter().any(|item| item.submenu.is_some())
    }

    pub(super) fn submenu(&self, parent: usize) -> Option<&MenuView> {
        self.items.get(parent)?.submenu.as_deref()
    }
}

/// `open` is the entry whose submenu is on screen.
pub(super) fn step(item: &MenuItemView, open: Option<usize>, ev: &KeyEvent) -> Option<Step> {
    if ev.mods != Mods::NONE {
        return None;
    }
    let enter = matches!(ev.key, Key::Right | Key::Enter) || is_space(&ev.key);
    if enter && item.submenu.is_some() {
        return Some(Step::Open);
    }
    open?;
    Some(Step::Close {
        consumed: match ev.key {
            Key::Left | Key::Escape => true,
            Key::Up | Key::Down | Key::Home | Key::End => false,
            _ => return None,
        },
    })
}

fn is_space(key: &Key) -> bool {
    matches!(key, Key::Text(text) if text == " ")
}

/// Whether a key pressed inside a submenu goes back to its menu.
pub(super) fn goes_back(ev: &KeyEvent) -> bool {
    ev.mods == Mods::NONE && matches!(ev.key, Key::Left | Key::Escape)
}

/// The pointer entered or left the entry at `index`.
pub(super) fn hover(s: &mut AppState, index: usize, over: bool, tx: &mut Tx) {
    let overlays = &mut s.shell.overlays;
    let Some(menu) = &overlays.menu else { return };
    let submenu = &mut overlays.submenu;
    let current = submenu.open.map(|open| open.parent);
    if !over {
        // Entering the next entry may be heard before leaving this one.
        if submenu.pending.is_some_and(|(pending, _)| pending == index) {
            submenu.pending = None;
        }
    } else if current == Some(index) || (current.is_none() && menu.submenu(index).is_none()) {
        submenu.pending = None;
    } else {
        let delay = if current.is_some() {
            SWITCH_DELAY
        } else {
            OPEN_DELAY
        };
        submenu.pending = Some((index, Instant::now() + delay));
        tx.wake_after(delay);
    }
}

/// The pointer reached the submenu: entries crossed on the way no longer count.
pub(super) fn entered(s: &mut AppState) {
    s.shell.overlays.submenu.pending = None;
}

/// Apply the entry the pointer has rested on for long enough.
pub(super) fn settle(s: &mut AppState, tx: &mut Tx) -> bool {
    let overlays = &mut s.shell.overlays;
    let Some((index, due)) = overlays.submenu.pending else {
        return false;
    };
    let now = Instant::now();
    if now < due {
        tx.wake_after(due - now);
        return false;
    }
    overlays.submenu.pending = None;
    let Some(menu) = &overlays.menu else {
        return false;
    };
    overlays.submenu.open = menu.submenu(index).map(|_| Open {
        parent: index,
        keyboard: false,
    });
    true
}

/// Open the submenu of the entry at `index` now.
pub(super) fn open(s: &mut AppState, index: usize, keyboard: bool, tx: &mut Tx) {
    let native = menu_search::is_native(s);
    let overlays = &mut s.shell.overlays;
    let Some(submenu) = overlays.menu.as_ref().and_then(|menu| menu.submenu(index)) else {
        return;
    };
    overlays.submenu.pending = None;
    overlays.submenu.open = Some(Open {
        parent: index,
        keyboard,
    });
    if keyboard
        && !native
        && let Some(first) = submenu.items.iter().find(|item| selectable(item))
    {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
}

/// Close the submenu and give the keyboard back to its entry.
pub(super) fn close(s: &mut AppState, tx: &mut Tx) {
    let native = menu_search::is_native(s);
    let overlays = &mut s.shell.overlays;
    overlays.submenu.pending = None;
    let Some(open) = overlays.submenu.open.take() else {
        return;
    };
    if !native
        && let Some(entry) = overlays
            .menu
            .as_ref()
            .and_then(|menu| menu.items.get(open.parent))
    {
        tx.focus_when_shown(format!("menu/{}", entry.key), true);
    }
}

/// Run the entry at `index` of the open submenu.
pub(super) fn run(s: &mut AppState, index: usize, tx: &mut Tx) {
    let overlays = &s.shell.overlays;
    let Some(item) = overlays
        .submenu
        .open
        .and_then(|open| overlays.menu.as_ref()?.submenu(open.parent))
        .and_then(|menu| menu.items.get(index))
        .filter(|item| selectable(item))
        .cloned()
    else {
        return;
    };
    if !item.keep_open {
        // The action may open a dialog or another menu.
        menu_search::close(s, tx);
    }
    run_menu_cmd_on(
        s,
        item.action,
        item.target.as_deref(),
        item.arg.as_deref(),
        tx,
    );
}

pub(super) fn selectable(item: &MenuItemView) -> bool {
    item.enabled && !item.separator
}

/// Size of a submenu on screen.
pub(super) fn size(menu: &MenuView) -> (f32, f32) {
    let (width, height) = menu_size(menu);
    (width, height.min(MENU_PAD * 2.0 + max_items_h()))
}

fn max_items_h() -> f32 {
    MAX_ROWS * (menu_row_height() + MENU_GAP)
}

/// Distance from the top of an untitled `menu` to its entry at `index`.
pub(super) fn entry_top(menu: &MenuView, index: usize) -> f32 {
    MENU_PAD
        + menu.items[..index.min(menu.items.len())]
            .iter()
            .map(|item| {
                MENU_GAP
                    + if item.separator {
                        MENU_SEPARATOR_H
                    } else {
                        menu_row_height()
                    }
            })
            .sum::<f32>()
}

/// Keep the entry of the open submenu marked while the pointer is in the submenu.
pub(super) fn mark_open(row: El, appearance: theme::Appearance) -> El {
    row.fill(appearance.palette().selection.ink())
}

/// Give an entry of an in-window menu its submenu behavior.
pub(super) fn window_entry(
    row: El,
    item: &MenuItemView,
    index: usize,
    open: Option<Open>,
    appearance: theme::Appearance,
) -> El {
    let entry = item.clone();
    let parent = open.map(|open| open.parent);
    let row = row
        .on_hover_change(move |s: &mut AppState, over, tx| hover(s, index, over, tx))
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            match step(&entry, parent, ev) {
                Some(Step::Open) => {
                    self::open(s, index, true, tx);
                    true
                }
                Some(Step::Close { consumed }) => {
                    if consumed {
                        close(s, tx);
                    } else {
                        s.shell.overlays.submenu = Submenu::default();
                    }
                    consumed
                }
                None => false,
            }
        });
    if parent != Some(index) {
        return row;
    }
    mark_open(row, appearance).child(el().key(ANCHOR).pin(
        Some(0.0),
        // Lines up the first entry of the submenu with this one.
        Some(-MENU_PAD),
        Some(0.0),
        Some(0.0),
    ))
}

/// The open submenu of a menu drawn inside the window.
pub(super) fn in_window(
    menu: &MenuView,
    open: Option<Open>,
    window_height: f32,
    appearance: theme::Appearance,
) -> Option<El> {
    let submenu = menu.submenu(open?.parent)?;
    let max_h = if window_height > 0.0 {
        max_items_h().min((window_height - MENU_PAD * 2.0 - 18.0).max(60.0))
    } else {
        max_items_h()
    };
    Some(
        submenu_surface(submenu, appearance, Some(max_h), |index, item| {
            let row = menu_item(item, appearance, index, submenu.has_leading_marks());
            if !selectable(item) {
                return row;
            }
            row.on_press(move |s: &mut AppState, tx: &mut Tx| run(s, index, tx))
        })
        .focus_group()
        .on_hover_change(|s: &mut AppState, over, _: &mut Tx| {
            if over {
                entered(s);
            }
        })
        .on_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let back = goes_back(ev);
            if back {
                close(s, tx);
            }
            back
        })
        .anchored_fit(ANCHOR, Side::Right, Align::Start, 2.0),
    )
}
