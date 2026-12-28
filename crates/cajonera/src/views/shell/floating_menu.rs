//! Context and toolbar overflow menus in their own native popup surface.
//!
//! A menu drawn inside the window can never be taller or wider than the window.
//! [`FloatingMenu`] mirrors `overlays.menu` and the single-pane toolbar overflow menu
//! into a Rune [`PopupHost`] surface that the platform places against the monitor work
//! area instead. When there is no native popup (headless scenes, a compositor without
//! `xdg_popup`, or a machine where no GPU/software adapter can initialize), the shell
//! logs a warning and keeps drawing the same menu inside the window.

use std::time::Duration;

use rune::{
    Anim, Cx, El, PopupActionSender, PopupAnchorEdge, PopupAnchorRect, PopupConstraintAdjustment,
    PopupDismissReason, PopupFallbackReason, PopupGrabPolicy, PopupGravity, PopupHost, PopupId,
    PopupNotification, PopupOutcome, PopupPlacement, PopupSpec, Tx, WindowHandle,
};

use super::super::metrics;
use super::super::toolbar::{
    OverflowItem, overflow_menu_items, overflow_menu_size, overflow_menu_surface,
    run_overflow_action,
};
use super::close_overflow;
use super::keys::run_menu_cmd_on;
use super::overlays::{menu_item, menu_size, menu_surface};
use super::{MenuItemView, MenuView};
use crate::state::AppState;
use crate::theme;

/// Action id a pressed item emits; the payload is the item's index.
const PICK: &str = "pick";

/// Bounded wakes while waiting for background GPU handover to finish if a menu
/// opened during the first frames (`30 * 50 ms = 1.5 s`).
const HANDOVER_RETRY_ATTEMPTS: u8 = 30;
const HANDOVER_RETRY_INTERVAL: Duration = Duration::from_millis(50);

/// Which logical menu [`FloatingMenu`] is currently hosting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    ContextMenu { serial: u64 },
    OverflowMenu { pane_id: u32 },
}

/// Where the current menu is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Surface {
    /// No menu has been placed yet.
    #[default]
    Closed,
    /// The menu for `target` lives in this native popup.
    Native { id: PopupId, target: Target },
    /// The menu for `target` could not get a popup: draw it in the window.
    /// `retry_remaining > 0` means we fell back only because background GPU
    /// handover had not finished yet and should promote as soon as it does.
    InWindow { target: Target, retry_remaining: u8 },
}

/// The native popup host of the main window and the menu it currently shows.
#[derive(Default)]
pub struct FloatingMenu {
    /// None until the window exists (always None in headless scenes and tests).
    host: Option<PopupHost>,
    surface: Surface,
}

impl FloatingMenu {
    /// Attach to the main window. Must run before the first press so the platform
    /// can capture the input serial a keyboard-grabbing popup needs.
    pub fn bind(&mut self, window: WindowHandle, wake: impl Fn() + 'static) {
        let mut host = PopupHost::for_window(window);
        host.set_waker(wake);
        self.host = Some(host);
        self.surface = Surface::Closed;
    }

    /// The parent window gained or lost focus.
    pub fn parent_focus_changed(&mut self, focused: bool) {
        if let Some(host) = &mut self.host {
            host.handle_parent_focus_changed(focused);
        }
    }

    /// The parent window is closing or being rebuilt: release the popup surface first.
    pub fn parent_closed(&mut self) {
        if let Some(host) = &mut self.host {
            host.handle_parent_closed();
        }
        self.surface = Surface::Closed;
    }

    /// Whether the shell has to draw the context menu opened as `serial` itself.
    pub fn draws_in_window(&self, serial: u64) -> bool {
        !matches!(
            self.surface,
            Surface::Native {
                target: Target::ContextMenu { serial: shown },
                ..
            } if shown == serial
        )
    }

    /// Whether the shell has to draw the toolbar overflow menu for `pane_id` itself.
    pub fn draws_overflow_in_window(&self, pane_id: u32) -> bool {
        !matches!(
            self.surface,
            Surface::Native {
                target: Target::OverflowMenu { pane_id: shown },
                ..
            } if shown == pane_id
        )
    }
}

/// Retained state of the popup's own view.
enum PopupKind {
    Context(MenuView),
    Overflow(Vec<OverflowItem>),
}

struct MenuPopup {
    kind: PopupKind,
    appearance: theme::Appearance,
    sender: PopupActionSender,
}

fn popup_view(s: &MenuPopup, _: &mut Cx<MenuPopup>) -> El {
    match &s.kind {
        PopupKind::Context(menu) => popup_tree(menu, s.appearance, Some(&s.sender)),
        PopupKind::Overflow(items) => overflow_popup_tree(items, s.appearance, Some(&s.sender)),
    }
}

fn popup_tree(
    menu: &MenuView,
    appearance: theme::Appearance,
    sender: Option<&PopupActionSender>,
) -> El {
    let first = menu.items.iter().position(selectable);
    // The surface already has the menu's size, or less when the monitor is short:
    // fill it and let the items scroll.
    menu_surface(menu, appearance, None, |index, item| {
        let row = menu_item(item, appearance, index, menu.has_leading_marks());
        if !selectable(item) {
            return row;
        }
        let row = match sender {
            Some(sender) => row.on_press(sender.on_press_with_dismiss(PICK, index.to_string())),
            None => row,
        };
        if first == Some(index) {
            row.autofocus()
        } else {
            row
        }
    })
    // Up/Down, Home/End and type-ahead; in the window the menu's modal gives these.
    .focus_group()
    // The native popup runs in its own Runtime outside app::view and steps with dt = 0.0,
    // so the default hover fade-out never finishes and visited items stay highlighted.
    .hover_motion_within(Anim::INSTANT, Anim::INSTANT)
    .w_full()
    .h_full()
}

fn overflow_popup_tree(
    items: &[OverflowItem],
    appearance: theme::Appearance,
    sender: Option<&PopupActionSender>,
) -> El {
    let first = items
        .iter()
        .position(|item| matches!(item, OverflowItem::Action { .. }));
    overflow_menu_surface(items, appearance, None, |index, _, row| {
        let row = match sender {
            Some(sender) => row.on_press(sender.on_press_with_dismiss(PICK, index.to_string())),
            None => row,
        };
        if first == Some(index) {
            row.autofocus()
        } else {
            row
        }
    })
    .focus_group()
    .hover_motion_within(Anim::INSTANT, Anim::INSTANT)
    .w_full()
    .h_full()
}

fn selectable(item: &MenuItemView) -> bool {
    item.enabled && !item.separator
}

/// One coordinate of the anchor rect: kept inside the window so the platform's wire
/// clamping cannot shrink the rect to zero at the right or bottom edge. The margin is
/// two points, not one: at scales below 1 the window size in points can round up past
/// the real window geometry.
fn anchor_coord(value: f32, window_len: f32) -> f32 {
    let value = value.max(0.0);
    if window_len > 2.0 {
        value.min(window_len - 2.0)
    } else {
        value
    }
}

/// Placement of a menu of `size` in a `window`, in window points. `None` anchors it
/// under the toolbar at the right edge, like the in-window menu.
///
/// The anchor rect is 1x1, never a zero-size point: Hyprland rejects an
/// `xdg_positioner.set_anchor_rect` with a zero width or height ("Invalid box",
/// error 0), and that protocol error poisons the display connection instead of
/// letting the menu fall back to the window.
fn placement(point: Option<(f32, f32)>, size: (f32, f32), window: (f32, f32)) -> PopupPlacement {
    let placement = match point {
        Some((x, y)) => PopupPlacement::new(
            PopupAnchorRect::new(
                anchor_coord(x, window.0),
                anchor_coord(y, window.1),
                1.0,
                1.0,
            ),
            size,
        )
        .anchor(PopupAnchorEdge::TopLeft)
        .gravity(PopupGravity::BottomRight),
        None => PopupPlacement::new(
            PopupAnchorRect::new(
                // The rect's right edge, 1pt further, keeps the 8pt margin.
                (window.0 - 9.0).max(0.0),
                metrics::TAB_STRIP + metrics::TOOLBAR,
                1.0,
                1.0,
            ),
            size,
        )
        .anchor(PopupAnchorEdge::TopRight)
        .gravity(PopupGravity::BottomLeft),
    };
    let placement = placement.constraints(PopupConstraintAdjustment::ALL);
    if window.0 > 0.0 && window.1 > 0.0 {
        placement.parent_size(window.0, window.1)
    } else {
        placement
    }
}

fn desired_target(state: &AppState) -> Option<Target> {
    if state.shell.overlays.menu.is_some() {
        return Some(Target::ContextMenu {
            serial: state.shell.overlays.menu_serial,
        });
    }
    state
        .shell
        .panes
        .iter()
        .find(|pane| pane.toolbar.overflow_open && !pane.toolbar.split_active)
        .map(|pane| Target::OverflowMenu { pane_id: pane.id })
}

/// Drain the popup's input and bring it in line with `overlays.menu` and the toolbar
/// overflow menu.
///
/// Rune polls again after a handler ran and before it commits, so a menu that a
/// press opened goes straight to its popup without a frame inside the window.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(host) = &mut state.floating_menu.host else {
        return false;
    };
    let notes = host.poll_events();
    let actions = host.drain_actions();
    let mut changed = false;

    if let Surface::Native { id, target } = state.floating_menu.surface {
        let picked = actions
            .iter()
            .find(|action| action.popup_id() == id && action.id() == PICK)
            .and_then(|action| action.payload()?.parse::<usize>().ok());
        let failed_reason = notes.iter().find_map(|note| match note {
            PopupNotification::FallbackRequired { id: failed, reason } if *failed == id => {
                Some(*reason)
            }
            _ => None,
        });
        let dismissed = notes.iter().any(
            |note| matches!(note, PopupNotification::Dismissed { id: gone, .. } if *gone == id),
        );
        if let Some(reason) = failed_reason {
            tracing::warn!(
                ?reason,
                ?target,
                "native floating menu surface failed; falling back to the window"
            );
            state.floating_menu.surface = Surface::InWindow {
                target,
                retry_remaining: 0,
            };
            changed = true;
        } else if dismissed {
            state.floating_menu.surface = Surface::Closed;
            changed = true;
        }

        if failed_reason.is_none() && (picked.is_some() || dismissed) {
            match target {
                Target::ContextMenu { serial } => {
                    // A press outside may already have opened the next menu: only close our own.
                    if state.shell.overlays.menu_serial == serial {
                        // Close first: the action may open a dialog or another menu.
                        let menu = state.shell.overlays.menu.take();
                        changed = true;
                        if let Some(item) =
                            picked.and_then(|index| menu?.items.into_iter().nth(index))
                        {
                            run_menu_cmd_on(
                                state,
                                item.action,
                                item.target.as_deref(),
                                item.arg.as_deref(),
                                tx,
                            );
                        }
                    }
                }
                Target::OverflowMenu { pane_id } => {
                    let still_open = state
                        .shell
                        .panes
                        .iter()
                        .any(|pane| pane.id == pane_id && pane.toolbar.overflow_open);
                    if still_open {
                        let picked_action = picked.and_then(|index| {
                            let pane = state.shell.panes.iter().find(|p| p.id == pane_id)?;
                            match overflow_menu_items(&pane.toolbar).into_iter().nth(index)? {
                                OverflowItem::Action { action, .. } => Some(action),
                                OverflowItem::Separator => None,
                            }
                        });
                        close_overflow(state);
                        changed = true;
                        if let Some(action) = picked_action {
                            run_overflow_action(state, action, tx);
                        }
                    }
                }
            }
        }
    }

    changed |= sync(state, tx);
    if let Some(host) = &mut state.floating_menu.host {
        let _ = host.schedule_retry_wake(tx);
    }
    changed
}

/// Open, replace or dismiss the popup so it matches the active floating menu target.
fn sync(state: &mut AppState, tx: &mut Tx) -> bool {
    let appearance = state.appearance();
    let desired = desired_target(state);
    let Some(host) = &mut state.floating_menu.host else {
        return false;
    };
    let mut changed = false;
    if let Surface::Native { id, target: shown } = state.floating_menu.surface
        && desired != Some(shown)
    {
        host.dismiss(id, PopupDismissReason::Programmatic);
        state.floating_menu.surface = Surface::Closed;
        changed = true;
    }
    let Some(target) = desired else {
        if matches!(state.floating_menu.surface, Surface::InWindow { .. }) {
            state.floating_menu.surface = Surface::Closed;
            changed = true;
        }
        return changed;
    };
    match state.floating_menu.surface {
        Surface::Native { .. } => return changed,
        Surface::InWindow {
            target: shown,
            retry_remaining,
        } if shown == target => {
            if retry_remaining == 0 {
                return changed;
            }
            if !host.is_native_supported() {
                let next = retry_remaining - 1;
                state.floating_menu.surface = Surface::InWindow {
                    target: shown,
                    retry_remaining: next,
                };
                if next > 0 {
                    tx.wake_after(HANDOVER_RETRY_INTERVAL);
                }
                return changed;
            }
            // Background GPU handover completed while this menu was open: promote it
            // to a native out-of-window popup now.
            tracing::info!(
                ?target,
                "promoting floating menu to native popup after GPU handover"
            );
        }
        Surface::InWindow { .. } | Surface::Closed => {}
    }

    let window_size = state.window_size.get();
    let (placement, kind, focus_restore) = match target {
        Target::ContextMenu { .. } => {
            let Some(menu) = state.shell.overlays.menu.clone() else {
                return changed;
            };
            let place = placement(
                state.shell.overlays.menu_point,
                menu_size(&menu),
                window_size,
            );
            let restore = state
                .shell
                .overlays
                .menu_trigger
                .clone()
                .map(|trigger| (trigger, state.shell.overlays.menu_point.is_none()));
            (place, PopupKind::Context(menu), restore)
        }
        Target::OverflowMenu { pane_id } => {
            let Some(pane) = state.shell.panes.iter().find(|p| p.id == pane_id) else {
                return changed;
            };
            let items = overflow_menu_items(&pane.toolbar);
            let place = placement(None, overflow_menu_size(&items), window_size);
            (
                place,
                PopupKind::Overflow(items),
                Some(("toolbar/overflow".to_owned(), false)),
            )
        }
    };

    host.set_system_dark(state.system_dark.get());
    let spec = PopupSpec::new(placement).grab(PopupGrabPolicy::PreferGrab);
    let outcome = host.open_stateful(
        &spec,
        |sender| MenuPopup {
            kind,
            appearance,
            sender,
        },
        popup_view,
    );
    state.floating_menu.surface = match outcome {
        PopupOutcome::Native(handle) => {
            tracing::debug!(
                ?target,
                keyboard = handle.grab_attached(),
                "floating menu opened in native popup"
            );
            // The items are not in this window: replace the focus request the opener
            // made for them, leaving focus where the closed menu would return it.
            if let Some((trigger, focus_visible)) = focus_restore {
                tx.focus(trigger, focus_visible);
            }
            Surface::Native {
                id: handle.id(),
                target,
            }
        }
        PopupOutcome::FallbackInWindow(reason) => {
            let retry_remaining = if reason == PopupFallbackReason::NoSurfaceRenderer {
                tx.wake_after(HANDOVER_RETRY_INTERVAL);
                HANDOVER_RETRY_ATTEMPTS
            } else {
                0
            };
            tracing::warn!(
                ?reason,
                ?target,
                retry_remaining,
                "floating menu falls back to the window"
            );
            Surface::InWindow {
                target,
                retry_remaining,
            }
        }
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_menu_anchors_a_1x1_rect_at_the_press() {
        let placement = placement(Some((10.0, 20.0)), (200.0, 300.0), (1100.0, 720.0));
        assert_eq!(placement.anchor_rect().to_array(), [10.0, 20.0, 1.0, 1.0]);
        assert_eq!(placement.get_anchor(), PopupAnchorEdge::TopLeft);
        assert_eq!(placement.get_gravity(), PopupGravity::BottomRight);
        assert_eq!(placement.get_parent_size(), Some((1100.0, 720.0)));
    }

    #[test]
    fn point_menu_anchor_stays_1x1_at_the_window_edges() {
        // At (or past) the right/bottom edge the platform clamps the rect inside
        // the parent geometry; starting two points in keeps its size positive.
        let at_edge = placement(Some((1100.0, 720.0)), (200.0, 300.0), (1100.0, 720.0));
        assert_eq!(at_edge.anchor_rect().to_array(), [1098.0, 718.0, 1.0, 1.0]);

        let negative = placement(Some((-5.0, -1.0)), (200.0, 300.0), (1100.0, 720.0));
        assert_eq!(negative.anchor_rect().to_array(), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn point_menu_without_a_known_window_size_keeps_the_press_point() {
        let placement = placement(Some((10.0, 20.0)), (200.0, 300.0), (0.0, 0.0));
        assert_eq!(placement.anchor_rect().to_array(), [10.0, 20.0, 1.0, 1.0]);
        assert_eq!(placement.get_parent_size(), None);
    }

    #[test]
    fn toolbar_menu_anchors_a_1x1_rect_under_the_toolbar() {
        let placement = placement(None, (200.0, 300.0), (1100.0, 720.0));
        assert_eq!(
            placement.anchor_rect().to_array(),
            [
                1100.0 - 9.0,
                metrics::TAB_STRIP + metrics::TOOLBAR,
                1.0,
                1.0
            ]
        );
        assert_eq!(placement.get_anchor(), PopupAnchorEdge::TopRight);
        assert_eq!(placement.get_gravity(), PopupGravity::BottomLeft);
    }

    #[test]
    fn unbound_host_draws_context_and_overflow_menus_in_window() {
        let menu = FloatingMenu::default();
        assert!(menu.draws_in_window(1));
        assert!(menu.draws_overflow_in_window(0));
    }

    #[test]
    fn popup_menu_item_hover_exit_is_instant() {
        use super::super::MenuCmd;
        use rune::{Env, Runtime};

        fn item(key: &str, label: &str, enabled: bool) -> MenuItemView {
            MenuItemView {
                key: key.into(),
                label: label.into(),
                shortcut: None,
                action: MenuCmd::None,
                target: None,
                arg: None,
                enabled,
                danger: false,
                separator: false,
                checked: false,
            }
        }

        fn test_view(menu: &MenuView, _: &mut Cx<MenuView>) -> El {
            popup_tree(menu, theme::Appearance::Light, None)
        }

        let menu = MenuView {
            title: None,
            items: vec![
                item("open", "Open", true),
                item("open-tab", "Open in new tab", true),
                item("open-with", "Open with...", false),
                item("copy", "Copy", true),
            ],
        };
        let size = menu_size(&menu);
        let mut rt = Runtime::new(menu, test_view, size, Env::new(false, 1.0));
        let _ = rt.frame(0.0);
        let _ = rt.frame(0.0);
        let (x0, y0) = rt.find("menu/open").expect("open item mounted");
        rt.pointer_move(x0, y0);
        let _ = rt.frame(0.0);
        let (x1, y1) = rt.find("menu/open-tab").expect("open-tab item mounted");
        rt.pointer_move(x1, y1);
        let animating = rt.frame(0.0);
        assert!(
            !animating,
            "moving between popup menu items must not start a hover fade-out"
        );
    }
}
