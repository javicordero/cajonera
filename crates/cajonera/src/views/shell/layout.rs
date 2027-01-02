//! Layout: the window tree and every region it composes.

use super::keys::{
    activate_pane, dismiss_transients, mouse_nav, mouse_nav_pane, open_context_menu, shortcut,
};
use super::overlays::{
    confirm_overlay, conflict_batch_overlay, conflict_overlay, context_menu, dialog_overlay,
    journal_cleanup_overlay, name_dialog_overlay, op_error_summary_overlay, search_results_body,
    task_center, toasts,
};
use super::*;
use std::rc::Rc;

use rune_kit::ScrollBar as _;

/// The root shell view: tab strip, body and status bar, with every overlay rendered last
/// (design Â§2.9 z-order: content, peek, menus, dialogs, toasts).
pub fn view(s: &AppState, m: &ShellView) -> El {
    crate::views::sizing::with_sizes(&s.sizing, || build_view(s, m))
}
fn build_view(s: &AppState, m: &ShellView) -> El {
    // ThemeMode::System resolves from the OS value app::view copied into AppState.
    let appearance = s.appearance();
    let p = appearance.palette();
    let custom = theme::custom();
    let mut root = col()
        .key("shell")
        .w_full()
        .h_full()
        // Window-wide shortcuts. A key layer hears keys wherever focus is, and is
        // inactive behind a modal, so dialogs and menus keep their own keys.
        .key_layer(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| shortcut(s, ev, tx))
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            if s.is_picker() {
                super::picker_escape(s, tx);
            } else if dismiss_transients(s, tx) {
                // Transient popup closed.
            } else if s.windows.picker.is_some() {
                super::folder_picker::cancel(s, tx);
            } else {
                tx.blur();
            }
        })
        // Extra mouse buttons 8/9 anywhere outside a pane (sidebar, tab
        // strip, status bar): navigate the active pane. Inside a pane the
        // pane's own handler consumes the press first, so nothing doubles.
        .on_button(|s: &mut AppState, button, _tx| mouse_nav(s, button));
    // A translucent window has no root fill: each region paints its own, once.
    if !custom.translucent() {
        root = root.fill(p.bg.ink());
    }

    if let Some(backdrop) = &s.backdrop_pixels {
        root = root.child(
            el().key("shell/backdrop")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .pixels_fit(backdrop, rune::SurfaceFit::Fill)
                .opacity(custom.image_opacity(f32::from(p.bg.a) / 255.0))
                .paint_order(-10)
                .a11y_hidden(),
        );
    }

    let locale = crate::i18n::current();
    let chrome = s.chrome_insets.get();
    let idle = s.windows.can_restart();
    let update_ready = rune_updater::ready();
    let drag_over = s.drag.pending_tab.as_ref().map(|tab| tab.id.as_str());
    let lift_chrome = m.panes.len() <= 1;
    if lift_chrome {
        root = root.child(rune::memo(
            "tab-strip",
            (
                &m.tabs,
                appearance,
                custom,
                locale,
                chrome.0.to_bits(),
                chrome.1.to_bits(),
                chrome.2,
                idle,
                update_ready,
                drag_over,
            ),
            || tabs::tab_strip(&m.tabs, appearance, chrome, idle, drag_over),
        ));
    } else {
        let title = s.window_title();
        root = root.child(rune::memo(
            "window-titlebar",
            (
                &title,
                appearance,
                custom,
                locale,
                chrome.0.to_bits(),
                chrome.1.to_bits(),
                chrome.2,
                idle,
                update_ready,
            ),
            || window_titlebar(&title, appearance, chrome, idle),
        ));
    }

    if lift_chrome && let Some(pane) = m.panes.first() {
        let id = pane.id;
        let mut chrome_top = col()
            .key("shell/chrome-top")
            .w_full()
            .shrink()
            .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
                let room = toolbar::Room::for_width(rect[2]);
                if s.pane_room.get(&id) != Some(&room) {
                    s.pane_room.insert(id, room);
                }
            })
            .child(toolbar::toolbar(
                &pane.toolbar,
                s.recursive_search,
                s.pane_room.get(&id).copied().unwrap_or_default(),
                appearance,
            ));
        chrome_top = chrome_top.child(command_bar::view(s, pane, appearance, m.narrow, true));
        root = root.child(chrome_top);
    }

    let mut body = row().key("shell/body").w_full().grow(1.0).min_h(0.0);
    if !m.sidebar_collapsed && !m.narrow {
        body = body.child(sidebar::sidebar(s, &m.sidebar, appearance));
        body = body.child(sidebar_divider(appearance, m.sidebar.density));
    }
    let mut work = row()
        .key("shell/work")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(main_area(s, m, appearance));
    if m.inspector_open && !m.narrow {
        work = work.child(split_divider(appearance, "inspector"));
        work = work.child(inspector(s, m, appearance));
    }
    // The drawer takes its own space beside the sidebar. It never covers a row, the
    // edge where a drag scrolls a view ends above it, and the sidebar stays put.
    let mut area = col()
        .key("shell/area")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(work);
    if crate::drawer::visible(s) {
        area = area.child(drawer::view(s, appearance));
    }
    root = root.child(body.child(area));
    if s.is_picker() {
        root = root.child(crate::picker::bottom_bar(s, appearance));
    } else if let Some(picker) = &s.windows.picker {
        root = root.child(super::folder_picker::bar(s, picker, appearance));
    }

    let mut status = m.status.clone();
    if let Some(files) = s.files_pane() {
        let summary = files.summary();
        status.items = files.entries().len() as u64;
        if !files.filters().is_empty() || (s.search.is_none() && !files.filter().is_empty()) {
            status.unfiltered_items = Some(match &s.search {
                Some(search) => search.total_hits() as u64,
                None => files.unfiltered_count() as u64,
            });
        }
        status.selected = summary.count;
        status.selected_size = summary.size;
    }
    if s.search.is_some() {
        // The results cover the listing and its selection.
        status.selected = 0;
    }
    status.folder_view = crate::folder_views::hint(s);
    if s.on_home() {
        status.home = true;
        status.selected = 0;
        status.free = None;
        status.zoom_percent = None;
        status.folder_view = None;
    }
    status.recovered_tasks = s.recovered_operations().len() as u32;
    status.tags = tag_panel::button_state(s);
    status.tags_shortcut = s
        .keymap
        .display(cajonera_core::config::ShortcutAction::TagPanel);
    root = root.child(rune::memo(
        "status-bar",
        (&status, appearance, custom, locale),
        || status::status_bar(&status, appearance),
    ));

    // Overlays, bottom to top.
    if let Some(edit) = m.active_toolbar().and_then(|bar| bar.path.editing.as_ref())
        && let Some(menu) = crate::views::breadcrumbs::completion::menu(edit, appearance)
    {
        root = root.child(menu);
    }
    for pane in m.panes.iter().filter(|pane| pane.active) {
        let bar = &pane.toolbar;
        let room = s.pane_room.get(&pane.id).copied().unwrap_or_default();
        if let Some(menu) = crate::views::breadcrumbs::overflow_menu(
            &bar.path,
            room == toolbar::Room::Minimal,
            bar.split_active.then_some(bar.pane_id),
            appearance,
        ) {
            root = root.child(menu);
        }
    }
    if let Some(mode) = s.view_hover.mode() {
        root = root.child(toolbar::view_picker(s, mode, appearance));
    }
    if m.narrow && m.sidebar_collapsed && m.sidebar_peek {
        root = root.child(sidebar_peek(s, m, appearance));
    }
    if m.narrow && m.inspector_open {
        root = root.child(inspector_sheet(s, m, appearance));
    }
    if s.quick_preview.is_some() {
        let (width, height) = QuickLook::of(s).dialog;
        root = root.child(
            el().key("overlay/quick-preview")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG))
                .on_wheel(|s: &mut AppState, wheel: rune::WheelEvent, tx| {
                    let Some(notches) = zoom_notches(&wheel) else {
                        return false;
                    };
                    let steps = s.zoom_steps(notches);
                    zoom_quick_preview(s, s.preview_zoom.step(steps), None, tx);
                    true
                })
                .child(
                    col()
                        .key("quick-preview")
                        .size(width, height)
                        .px(16.0)
                        .py(10.0)
                        .radius(theme::RADIUS_XL)
                        .fill(p.surface_overlay.ink())
                        .border(1.0, p.border_subtle.ink())
                        .shadow(8.0, 24.0, p.shadow.ink().alpha(0.2))
                        .focusable(true)
                        .no_focus_ring()
                        .role("dialog")
                        .label(t("preview.title"))
                        .modal(true, |s: &mut AppState| {
                            s.quick_preview = None;
                            s.quick_media = None;
                        })
                        .on_escape(|s: &mut AppState, tx: &mut Tx| {
                            s.quick_preview = None;
                            s.quick_media = None;
                            super::keys::focus_file_view(s, tx);
                        })
                        .on_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                            handle_quick_preview_key(s, ev, tx)
                        })
                        .on_wheel(|s: &mut AppState, wheel: rune::WheelEvent, tx| {
                            let Some(notches) = zoom_notches(&wheel) else {
                                return false;
                            };
                            let steps = s.zoom_steps(notches);
                            zoom_quick_preview(s, s.preview_zoom.step(steps), None, tx);
                            true
                        })
                        .child(preview_panel(s, appearance, true)),
                ),
        );
    }
    if m.overlays.task_center {
        root = root.child(task_center(s, appearance));
    }
    if s.tags.panel.open {
        root = root.child(tag_panel::view(s, appearance));
    }
    if let Some(pane) = m.panes.iter().find(|pane| pane.toolbar.overflow_open)
        && s.floating_menu.draws_overflow_in_window(pane.id)
    {
        root = root.child(toolbar::overflow_menu(
            &pane.toolbar,
            s.window_size.get().1,
            appearance,
        ));
    }
    if (m.overlays.layouts_open || s.layouts_hover.visible()) && s.tab_dock.dragging.is_none() {
        root = root.child(toolbar::layouts_popover(s, appearance));
    }
    if let Some(menu) = &m.overlays.menu
        && s.floating_menu.draws_in_window(m.overlays.menu_serial)
    {
        if let Some((x, y)) = m.overlays.menu_point {
            root = root.child(el().key("menu-anchor").absolute(x, y).size(1.0, 1.0));
        }
        root = root.child(context_menu(
            menu,
            m.overlays.menu_search.as_ref(),
            m.overlays.submenu.open,
            m.overlays.menu_point,
            m.overlays.menu_trigger.as_deref(),
            s.window_size.get().1,
            appearance,
        ));
        if let Some(submenu) = super::submenu::in_window(
            menu,
            m.overlays.submenu.open,
            s.window_size.get().1,
            appearance,
        ) {
            root = root.child(submenu);
        }
    } else if let (Some(menu), Some(search)) = (&m.overlays.menu, &m.overlays.menu_search) {
        root = root.child(super::menu_search::catcher(
            menu,
            search,
            m.overlays.menu_point,
            appearance,
        ));
    }
    // Spring-loaded folder cascade panels sit above content but below menus,
    // dialogs and toasts.
    for cascade_panel in cascade::panels(s, appearance) {
        root = root.child(cascade_panel);
    }
    if s.clean.open {
        root = root.child(clean::view(s, appearance));
    }
    if s.undo.open {
        root = root.child(undo::view(s, appearance));
    }
    if m.overlays.preferences.is_some() && !m.overlays.window.visible {
        return preferences::view(s, appearance);
    }
    if let Some(dialog) = &m.overlays.dialog {
        root = root.child(dialog_overlay(dialog, appearance));
    }
    if let Some(dialog) = &m.overlays.name_dialog
        && !super::overlays::inline_rename(s, dialog)
    {
        root = root.child(name_dialog_overlay(
            dialog,
            appearance,
            m.sidebar.accent_color.as_deref(),
        ));
    }
    if let Some(dialog) = &m.overlays.batch_rename {
        root = root.child(super::batch_rename::view(s, dialog, appearance));
    }
    if let Some(confirm) = &m.overlays.confirm {
        root = root.child(confirm_overlay(confirm, appearance));
    }
    if let Some(summary) = &m.overlays.op_error_summary {
        root = root.child(op_error_summary_overlay(summary, appearance));
    }
    if let Some(dialog) = &m.overlays.network_connect {
        root = root.child(super::network_connect::view(s, dialog, appearance));
    }
    if m.overlays.secret_op.is_some()
        && let Some(dialog) = super::secret::op_dialog_overlay(s, appearance)
    {
        root = root.child(dialog);
    }
    if let Some(dialog) = &m.overlays.compress_dialog {
        root = root.child(super::archive::compress_view(dialog, appearance));
    }
    if let Some(properties) = &m.overlays.properties {
        root = root.child(properties::view(s, properties, appearance));
    }
    if let Some(dialog) = &m.overlays.sidebar_properties
        && !m.overlays.sidebar_props_window
    {
        root = root.child(sidebar_properties::view(s, dialog, appearance));
    }
    if let Some(editor) = &m.overlays.toolbar_editor
        && !m.overlays.toolbar_editor_window
    {
        root = root.child(super::toolbar_editor::view(s, editor, appearance));
    }
    if let Some(bm_overlay) = bookmarks::overlays(s, appearance) {
        root = root.child(bm_overlay);
    }
    if s.quick_open.open {
        root = root.child(super::quick_open::view(s, appearance));
    }
    if s.palette.open {
        root = root.child(super::command_palette::view(s, appearance));
    }
    // Journal cleanup only exists after the user asked for it; the confirm
    // dialog is the only path that ever deletes anything.
    if s.journal_cleanup_pending {
        root = root.child(journal_cleanup_overlay(s, appearance));
    }
    if s.conflict_batch.is_some() {
        root = root.child(conflict_batch_overlay(s, appearance));
    }
    if s.conflict.is_some() {
        root = root.child(conflict_overlay(s, appearance));
    }
    if !s.archive_passwords.is_empty() {
        root = root.child(super::archive::password_view(s, appearance));
    }
    if !m.overlays.toasts.is_empty() {
        // Over the drawer they would cover the button that clears it.
        let bottom = if crate::drawer::visible(s) {
            crate::views::sizing::px(crate::views::sizing::Status, metrics::STATUS)
                + drawer::height(s)
                + 16.0
        } else {
            16.0
        };
        root = root.child(toasts(&m.overlays.toasts, bottom, appearance));
    }

    root
}

/// Slim window titlebar shown when the window is split into multiple panels, each
/// with its own per-panel tab strip. Carries the window drag surface, update pill,
/// and OS window controls.
fn window_titlebar(
    title: &str,
    appearance: theme::Appearance,
    chrome: (f32, f32, Option<bool>),
    idle: bool,
) -> El {
    let p = appearance.palette();
    let mut bar = row()
        .key("window-titlebar")
        .w_full()
        .h(metrics::WINDOW_TITLEBAR)
        .shrink()
        .pl(chrome.0 + 12.0)
        .pr(chrome.1 + 8.0)
        .gap(8.0)
        .center_y()
        .window_drag()
        .fill(crate::theme::window_fill(p.surface).ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(
            txt(title.to_owned(), TYPE_SMALL_MEDIUM, p.text_secondary.ink())
                .min_w(0.0)
                .truncate(),
        )
        .child(el().grow(1.0).h_full());
    bar = rune_updater::pill!(
        @label on_press,
        bar,
        t("settings.updates.update"),
        p.accent.ink(),
        idle,
        |s: &mut AppState, tx: &mut Tx| {
            if s.windows.can_restart() && rune_updater::restart() {
                tx.quit();
            }
        }
    );
    if let Some(maximized) = chrome.2 {
        bar.child(rune_settings::window_controls::<AppState>(
            p.text_primary.to_rune(),
            maximized,
        ))
    } else {
        bar
    }
}

pub(super) fn main_area(s: &AppState, m: &ShellView, appearance: theme::Appearance) -> El {
    let mut main = col().key("main").grow(1.0).min_w(0.0).h_full().min_h(0.0);
    if s.bookmarks.active {
        return main.child(bookmarks::view(s, appearance));
    }
    if s.tags.active_tag.is_some() {
        return main.child(tags::view(s, appearance));
    }
    if s.trash.open {
        return main.child(trash::view(s, appearance));
    }
    let show_chrome = m.panes.len() != 1;
    if let Some(root) = s.workspace.root()
        && pane_tree_matches(root, &m.panes)
    {
        main = main.child(render_pane_node(
            s,
            root,
            &m.panes,
            appearance,
            m.narrow,
            show_chrome,
            "root",
        ));
    } else if m.panes.len() >= 2 {
        let mut panes = row().key("panes").w_full().h_full().min_h(0.0);
        for (i, pane) in m.panes.iter().enumerate() {
            if i > 0 {
                panes = panes.child(split_divider(appearance, "panes"));
            }
            panes = panes.child(pane_view(s, pane, appearance, m.narrow, true));
        }
        main = main.child(panes);
    } else if let Some(pane) = m.panes.first() {
        main = main.child(pane_view(s, pane, appearance, m.narrow, show_chrome));
    }
    for outer in tabs::outer_dock_targets(s, appearance) {
        main = main.child(outer);
    }
    main
}

fn pane_tree_matches(node: &cajonera_core::PaneNode, panes: &[PaneView]) -> bool {
    let leaves = cajonera_core::session::pane_leaves(node);
    leaves.len() == panes.len()
        && leaves
            .iter()
            .all(|id| panes.iter().any(|pane| pane.id == id.0))
}

fn render_pane_node(
    s: &AppState,
    node: &cajonera_core::PaneNode,
    panes: &[PaneView],
    appearance: theme::Appearance,
    narrow: bool,
    show_chrome: bool,
    path: &str,
) -> El {
    match node {
        cajonera_core::PaneNode::Leaf(group) => match group
            .active_pane_id()
            .and_then(|id| panes.iter().find(|p| p.id == id.0))
        {
            Some(pv) => pane_view(s, pv, appearance, narrow, show_chrome),
            None => el().grow(1.0),
        },
        cajonera_core::PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let ratio = cajonera_core::session::clamp_ratio(*ratio);
            let first_path = format!("{path}/0");
            let second_path = format!("{path}/1");
            let first_el = render_pane_node(
                s,
                first,
                panes,
                appearance,
                narrow,
                show_chrome,
                &first_path,
            );
            let second_el = render_pane_node(
                s,
                second,
                panes,
                appearance,
                narrow,
                show_chrome,
                &second_path,
            );
            let divider_id = if path == "root" {
                "panes".to_owned()
            } else {
                format!("panes-{path}")
            };
            match axis {
                cajonera_core::SplitAxis::Horizontal => row()
                    .key(format!("split/{path}"))
                    .grow(1.0)
                    .w_full()
                    .h_full()
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(
                        col()
                            .key(format!("slot/{path}/0"))
                            .grow(ratio)
                            .h_full()
                            .min_w(0.0)
                            .min_h(0.0)
                            .child(first_el),
                    )
                    .child(split_divider_owned(appearance, divider_id))
                    .child(
                        col()
                            .key(format!("slot/{path}/1"))
                            .grow(1.0 - ratio)
                            .h_full()
                            .min_w(0.0)
                            .min_h(0.0)
                            .child(second_el),
                    ),
                cajonera_core::SplitAxis::Vertical => col()
                    .key(format!("split/{path}"))
                    .grow(1.0)
                    .w_full()
                    .h_full()
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(
                        col()
                            .key(format!("slot/{path}/0"))
                            .grow(ratio)
                            .w_full()
                            .min_w(0.0)
                            .min_h(0.0)
                            .child(first_el),
                    )
                    .child(split_divider_horizontal(appearance, divider_id))
                    .child(
                        col()
                            .key(format!("slot/{path}/1"))
                            .grow(1.0 - ratio)
                            .w_full()
                            .min_w(0.0)
                            .min_h(0.0)
                            .child(second_el),
                    ),
            }
        }
    }
}

fn sidebar_divider(
    appearance: theme::Appearance,
    density: cajonera_core::config::sidebar::SidebarDensity,
) -> El {
    let p = appearance.palette();
    let line = el().w(1.0).h_full().fill(p.border_subtle.ink());
    if density == cajonera_core::config::sidebar::SidebarDensity::IconsOnly {
        return line.key("divider/sidebar");
    }
    let backing = if appearance.is_dark() {
        p.surface
    } else {
        p.bg
    };
    row()
        .key("divider/sidebar")
        .w(metrics::DIVIDER_HIT)
        .h_full()
        .justify_end()
        .cursor(rune::Cursor::ResizeEw)
        .fill(crate::theme::window_fill(backing).ink())
        .child(line)
        .on_drag(|s: &mut AppState, d, tx| {
            tx.instant();
            match d.phase {
                rune::Phase::Move => {
                    s.shell.sidebar.width =
                        (d.data + d.dx).clamp(metrics::SIDEBAR_MIN, metrics::SIDEBAR_MAX);
                }
                rune::Phase::Up if d.cancelled() => s.shell.sidebar.width = d.data,
                rune::Phase::Up => s.mark_session_dirty(),
                rune::Phase::Down => d.data = s.shell.sidebar.resolved_width(),
            }
        })
}

pub(super) fn split_divider(appearance: theme::Appearance, id: &'static str) -> El {
    split_divider_owned(appearance, id.to_owned())
}

fn split_divider_owned(appearance: theme::Appearance, id: String) -> El {
    let p = appearance.palette();
    divider_backing(appearance, row())
        .key(format!("divider/{id}"))
        .w(metrics::DIVIDER_HIT)
        .h_full()
        .justify_center()
        .hover_fill(p.accent_muted.ink())
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .child(el().w(1.0).h_full().fill(p.border_subtle.ink()))
}

/// Over a background image or in a translucent window the divider strip is a region of its
/// own. Without a fill the image would show there at full strength.
fn divider_backing(appearance: theme::Appearance, strip: El) -> El {
    let custom = theme::custom();
    if custom.translucent() || custom.has_background_image {
        strip.fill(theme::window_fill(appearance.palette().bg).ink())
    } else {
        strip
    }
}

fn split_divider_horizontal(appearance: theme::Appearance, id: String) -> El {
    let p = appearance.palette();
    divider_backing(appearance, col())
        .key(format!("divider/{id}"))
        .w_full()
        .h(metrics::DIVIDER_HIT)
        .justify_center()
        .hover_fill(p.accent_muted.ink())
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .child(el().w_full().h(1.0).fill(p.border_subtle.ink()))
}

/// Travel of a touchpad, in points, that zooms icons and photos as much as one wheel notch.
const TOUCHPAD_NOTCH: f32 = 40.0;

/// Notches of a wheel turned with only Ctrl (or ⌘) held, which zooms.
fn zoom_notches(wheel: &rune::WheelEvent) -> Option<f32> {
    let mods = wheel.mods;
    ((mods.ctrl || mods.cmd) && !mods.alt && !mods.shift)
        .then(|| wheel.ticks.unwrap_or(wheel.dy / TOUCHPAD_NOTCH))
}

pub(super) fn pane_view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
    show_chrome: bool,
) -> El {
    let p = appearance.palette();
    let id = pane.id;
    let group_id = pane.group_id;
    let toolbar_h = crate::views::sizing::px(crate::views::sizing::Tools, metrics::TOOLBAR);
    let dock_top_offset = if show_chrome {
        crate::views::sizing::px(crate::views::sizing::Tabs, metrics::PANE_TAB_STRIP)
    } else {
        0.0
    };
    // Clip the pane content to its own box: a toolbar wider than the pane
    // (the inspector can shrink it faster than its fixed-width search field)
    // must never paint over the neighbouring divider or inspector panel.
    let mut view = col()
        .key(format!("pane/{}", pane.id))
        .grow(1.0)
        .h_full()
        .min_h(if narrow { 0.0 } else { metrics::PANE_MIN })
        .min_w(if narrow { 0.0 } else { metrics::PANE_MIN })
        .clip_soft(0.0)
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
            let room = toolbar::Room::for_width(rect[2]);
            if s.pane_room.get(&id) != Some(&room) {
                s.pane_room.insert(id, room);
            }
        })
        .transition(rune::Transition::opacity())
        .transition_motion(
            rune::Curve::tween(0.16, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.10, rune::Easing::EASE_IN),
        )
        .accepts_payload(tabs::accepts_tab)
        .on_payload_hover(
            move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                tabs::handle_panel_dock_hover(s, group_id, dock_top_offset, hover, tx);
            },
        )
        .on_payload_drop_as(
            move |s: &mut AppState,
                  drag: &tabs::TabDrag,
                  point: rune::PointerEvent,
                  tx: &mut Tx| {
                tabs::handle_panel_dock_drop(s, group_id, dock_top_offset, drag, point, tx);
            },
        )
        // A press anywhere inside switches the keyboard to this pane before the
        // pressed control runs, so toolbar actions always target the pane you used.
        .on_any_press(move |s: &mut AppState, button, press, tx| {
            let inside =
                press.x >= 0.0 && press.y >= 0.0 && press.x <= press.w && press.y <= press.h;
            // Activating swaps an inactive pane's file view for the live one,
            // which would drop the element under the pointer mid-gesture. A
            // primary press there waits for the release (or becomes a drag).
            // Presses inside a split panel's own tab strip are handled directly
            // by its tabs and new-tab button so dragging an inactive tab does
            // not steal focus.
            let in_tab_strip = show_chrome && press.y <= dock_top_offset;
            let top_chrome = if show_chrome {
                dock_top_offset + toolbar_h + metrics::COMMAND_BAR
            } else {
                0.0
            };
            let in_files = button == rune::PointerButton::Primary
                && press.y > top_chrome
                && s.files.contains_key(&cajonera_core::PaneId(id));
            if inside
                && !in_tab_strip
                && !(in_files && s.active_pane_id() != Some(cajonera_core::PaneId(id)))
            {
                if s.active_pane_id() != Some(cajonera_core::PaneId(id)) {
                    tx.animated();
                }
                activate_pane(s, id);
            }
        })
        // Right click anywhere in the pane: the file rows already make the
        // clicked entry the selection, so the menu only has to be built.
        .on_secondary_press(move |s: &mut AppState, press, tx| {
            activate_pane(s, id);
            open_context_menu(s, Some((press.x, press.y)), tx);
        })
        // Mouse buttons 8/9 inside this pane: back/forward in this pane's
        // own history (the press activates the pane first).
        .on_button(move |s: &mut AppState, button, _tx| mouse_nav_pane(s, id, button));
    let translucent = theme::custom().translucent();
    if !translucent {
        view = view.fill(p.bg.ink());
    }
    if show_chrome {
        let drag_over = s.drag.pending_tab.as_ref().map(|tab| tab.id.as_str());
        view = view.child(tabs::pane_tab_strip(
            &pane.tabs,
            pane.active,
            appearance,
            drag_over,
        ));
        view = view.child(toolbar::toolbar(
            &pane.toolbar,
            s.recursive_search,
            s.pane_room.get(&id).copied().unwrap_or_default(),
            appearance,
        ));
        view = view.child(command_bar::view(s, pane, appearance, narrow, false));
    }
    let content = pane_content(s, pane, appearance, narrow);
    let content = if pane.active {
        content
    } else {
        content.opacity(theme::OPACITY_INACTIVE)
    };
    let view = if !translucent {
        view.child(content)
    } else {
        // The fill goes outside the inactive-pane dimming, so both panes match.
        view.child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .fill(theme::window_fill(p.bg).ink())
                .child(content),
        )
    };
    if let Some(overlay) = tabs::panel_dock_overlay(s, group_id, dock_top_offset, appearance) {
        view.child(overlay)
    } else {
        view
    }
}

pub(super) fn pane_content(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    // The active pane goes through the AppState FilesHost (its actions become
    // navigation in poll). Every other pane that still has its mounted FilesPane
    // renders the same virtualized file view through that pane's host instead of
    // the placeholder that builds every row; a press activates it first, so the
    // next frame routes keys and actions to it. Only panes without a mounted view
    // fall back to the read-only projection.
    let mounted = s.files.contains_key(&cajonera_core::PaneId(pane.id));
    // Design B: an active recursive search replaces the file view with its
    // results at full pane width; the local filter still renders through
    // the file view below.
    let body = if s.is_home_pane(cajonera_core::PaneId(pane.id)) {
        home::view(s, pane.id, appearance)
    } else if s
        .secret_prompts
        .contains_key(&cajonera_core::PaneId(pane.id))
    {
        super::secret::unlock_view(s, pane.id, appearance)
    } else if pane.active && s.search.is_some() {
        search_results_body(s, appearance)
    } else if pane.active && s.files_pane().is_some() {
        files::view(s)
    } else if mounted {
        inactive_files_view(s, pane, appearance, narrow)
    } else {
        match pane.content.state {
            PaneLoadState::Empty => empty_state(appearance),
            PaneLoadState::Loading => loading_state(appearance),
            PaneLoadState::Failed => error_state(pane, appearance),
            PaneLoadState::Ready => empty_state(appearance),
        }
    };
    // The active pane takes no drag of its own rows, only what comes from the drawer
    // or from another tab.
    let drawer_drop_dir = (pane.active && s.search.is_none())
        .then(|| s.pane(cajonera_core::PaneId(pane.id)))
        .flatten()
        .and_then(|p| p.nav.current.folder().map(std::path::Path::to_path_buf));
    let inactive_drop_dir = if !pane.active {
        s.pane(cajonera_core::PaneId(pane.id))
            .and_then(|p| p.nav.current.folder().map(std::path::Path::to_path_buf))
    } else {
        None
    };
    let mut content = col()
        .key(format!("pane/{}/content", pane.id))
        .w_full()
        .grow(1.0)
        .min_h(0.0);
    if !(pane.active && s.search.is_some())
        && let Some((archive, _)) = s
            .pane(cajonera_core::PaneId(pane.id))
            .and_then(|p| p.nav.current.archive())
    {
        content = content.child(super::archive::readonly_banner(
            archive, pane.id, appearance,
        ));
    }
    if s.pane_is_secret(cajonera_core::PaneId(pane.id))
        && !s
            .secret_prompts
            .contains_key(&cajonera_core::PaneId(pane.id))
    {
        content = content.child(super::secret::banner(s, pane.id, appearance));
    }
    content = content.child(body);
    if !theme::custom().translucent() {
        content = content.fill(p.bg.ink());
    }
    // Rows and tiles handle their own right click, so this one only sees empty
    // space: it deselects, as a left click there does, and opens the folder menu.
    let pane_id = pane.id;
    content = content.on_secondary_press(move |s: &mut AppState, press, tx| {
        activate_pane(s, pane_id);
        if let Some(files) = s.files.get_mut(&cajonera_core::PaneId(pane_id)) {
            files.files_mut().selection.none();
        }
        open_context_menu(s, Some((press.x, press.y)), tx);
    });
    let sized = s
        .files
        .get(&cajonera_core::PaneId(pane_id))
        .is_some_and(|files| crate::state::has_icon_size(files.mode()));
    if sized {
        content = content.on_wheel(move |s: &mut AppState, wheel: rune::WheelEvent, tx| {
            let Some(notches) = zoom_notches(&wheel) else {
                return false;
            };
            s.zoom_icons(cajonera_core::PaneId(pane_id), notches, tx);
            true
        });
    }
    if let Some(dir) = drawer_drop_dir {
        content = drawer::pane_target(s, content, dir, &p);
    }
    if let Some(dir) = inactive_drop_dir {
        let accept_dir = dir.clone();
        let hover_dir = dir.clone();
        let drop_dir = dir;
        let anchor = format!("pane/{}/content", pane.id);
        let id = pane.id;
        content = content
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                tx.animated();
                activate_pane(s, id);
            })
            .accepts_payload(move |_s: &AppState, payload: &rune::DragPayload| {
                crate::files_drag::accepts_payload(payload, &accept_dir)
            })
            .on_payload_hover(
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    crate::files_drag::hover(s, &hover_dir, &anchor, None, false, hover.over(), tx);
                },
            )
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() else {
                        return;
                    };
                    let mods = tx.mods();
                    crate::files_drag::drop_on_target(s, drag, &drop_dir, mods.ctrl || mods.cmd);
                },
            );
    }
    if !s.is_home_pane(cajonera_core::PaneId(pane_id)) && !(pane.active && s.search.is_some()) {
        let was_inactive = !pane.active;
        content = content.chain_on_background_press(move |s: &mut AppState, tx: &mut Tx| {
            if was_inactive && s.active_pane_id() != Some(cajonera_core::PaneId(pane_id)) {
                activate_pane(s, pane_id);
            }
            s.handle_background_press(cajonera_core::PaneId(pane_id), tx);
        });
    }
    content
}

/// Read-only virtualized projection of another split pane's mounted \`FilesPane\`.
///
/// Rune registers one state type per window for virtual rows, and the active pane
/// renders through AppState's FilesHost; the same window cannot mount a second
/// virtual list typed for \`FilesPane\`. So this reads that pane's FilesPane from
/// AppState inside AppState-typed row closures: one mounted window of rows instead
/// of building the whole listing, sharing the empty/loading states. The full-pane
/// error panel is not shared because \`empty::error_panel\` needs a FilesHost of the
/// window's state type.
pub(super) fn inactive_files_view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let mut listing = inactive_listing(s, pane, appearance, narrow);
    if let Some(files) = s.files.get(&cajonera_core::PaneId(pane.id))
        && let files::ListingUi::Away { device } = &files.files().listing
        && !files.entries().is_empty()
    {
        let banner = files::empty::away_banner(&appearance.palette(), device);
        listing = col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(banner)
            .child(col().w_full().grow(1.0).min_h(0.0).child(listing));
    }
    match s.files.get(&cajonera_core::PaneId(pane.id)) {
        Some(files) if files.mode() == cajonera_core::ViewMode::Columns => {
            files::columns::render(s, files.files(), files.entries(), pane.id, listing)
        }
        _ => listing,
    }
}

fn inactive_listing(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    let id = cajonera_core::PaneId(pane.id);
    let Some(files) = s.files.get(&id) else {
        return empty_state(appearance);
    };
    match &files.files().listing {
        files::ListingUi::Failed { .. } => return error_state(pane, appearance),
        files::ListingUi::Away { device } if files.entries().is_empty() => {
            return files::empty::away_panel(&p, device);
        }
        files::ListingUi::Loading if files.entries().is_empty() => {
            return loading_state(appearance);
        }
        _ => {}
    }
    if files.entries().is_empty() && !files.files().grid.has_folds() {
        return match files.filter_query() {
            Some(query) if !query.is_empty() => files::empty::no_results(&p, query),
            _ if files.mode() == cajonera_core::ViewMode::Photos => files::photos::no_photos(&p),
            _ => files::empty::empty_folder(&p),
        };
    }

    let count = files.entries().len();
    let version = files.files().rows_version.unwrap_or(0);
    match files.mode() {
        cajonera_core::ViewMode::Grid => {
            return inactive_grid_view(files, pane.id, appearance);
        }
        cajonera_core::ViewMode::Photos => {
            return files::photos::render(s, files.files(), files.entries(), pane.id, false);
        }
        cajonera_core::ViewMode::List | cajonera_core::ViewMode::Columns => {
            return inactive_list_view(files, pane.id, count, version, appearance);
        }
        cajonera_core::ViewMode::Details => {}
    }

    let row_h = files.files().density.details_row();
    let mut rows = col()
        .key(format!("pane/{}/files/rows", pane.id))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            move |s: &AppState, i| {
                s.files
                    .get(&id)
                    .and_then(|files| files.entries().get(i))
                    .map(files::row_key_entry)
                    .unwrap_or_default()
            },
            move |s: &AppState, i| inactive_row(s, id, i, appearance, narrow, true),
        )
        // rows_version bumps exactly when the keys rekey, so the append-only
        // promise holds while the listing streams in.
        .virtual_rows_version(version)
        .virtual_rows_append_only();

    rows = rows.virtual_overscan(1.0, 0.5);

    col()
        .key(format!("pane/{}/files", pane.id))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(inactive_header(appearance, narrow))
        .child(inactive_viewport(
            files,
            pane.id,
            "files",
            rows,
            &DETAILS_BAND,
            row_hits(row_h),
            appearance,
        ))
}

fn inactive_list_view(
    files: &files::FilesPane,
    pane_id: u32,
    count: usize,
    version: u64,
    appearance: theme::Appearance,
) -> El {
    let id = cajonera_core::PaneId(pane_id);
    let row_h = files.files().density.list_row();
    let mut rows = col()
        .key(format!("pane/{pane_id}/files/list/rows"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            move |s: &AppState, i| {
                s.files
                    .get(&id)
                    .and_then(|files| files.entries().get(i))
                    .map(files::row_key_entry)
                    .unwrap_or_default()
            },
            move |s: &AppState, i| inactive_row(s, id, i, appearance, true, false),
        )
        .virtual_rows_version(version)
        .virtual_rows_append_only();
    rows = rows.virtual_overscan(1.0, 0.5);

    col()
        .key(format!("pane/{pane_id}/files/list"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(inactive_viewport(
            files,
            pane_id,
            "files/list",
            rows,
            &LIST_BAND,
            row_hits(row_h),
            appearance,
        ))
}

fn inactive_grid_view(files: &files::FilesPane, pane_id: u32, appearance: theme::Appearance) -> El {
    let id = cajonera_core::PaneId(pane_id);
    let icon_size = files.files().grid.icon_size;
    let cell = files.files().grid.cell(files.files().density);
    let icon_px = icon_size.px();
    let label_w = icon_size.label_width().min(cell - 8.0);
    let p = appearance.palette();

    let data = files.files().grid.section_data(
        files.entries(),
        files.files().rows_version,
        crate::i18n::current(),
    );
    let sections: Vec<rune::GridSection> = data
        .groups
        .iter()
        .map(|g| {
            rune::GridSection::new(g.count)
                .header_height(files::grid::SECTION_HEADER_H)
                .sticky()
        })
        .collect();
    let offsets_key = Rc::clone(&data.offsets);
    let offsets_build = Rc::clone(&data.offsets);
    let labels_build = Rc::clone(&data.labels);
    let headers = Rc::clone(&data.groups);
    let groups = Rc::clone(&data.groups);
    let hits: BandHits = Rc::new(move |rect, width, _count| {
        let cols = files::grid_cols(width, cell);
        files::grid::marquee_hits(rect, cols, (cell, cell), &groups)
    });

    let mut grid = col()
        .key(format!("pane/{pane_id}/files/grid/rows"))
        .w_full()
        .gap(files::grid::TILE_GAP)
        .virtual_grid_sections(
            sections,
            (cell, cell),
            move |s: &AppState, item| match item {
                rune::GridSectionItem::Header(section) => format!("p{pane_id}-h{section}").into(),
                rune::GridSectionItem::Tile { section, index } => {
                    let i = offsets_key.get(section).copied().unwrap_or(0) + index;
                    s.files
                        .get(&id)
                        .and_then(|files| files.entries().get(i))
                        .map(|entry| {
                            format!("p{pane_id}:{}", entry.path().to_string_lossy()).into()
                        })
                        .unwrap_or_default()
                }
            },
            move |s: &AppState, item| match item {
                rune::GridSectionItem::Header(section) => {
                    let label = labels_build.get(section).cloned().unwrap_or_default();
                    let group = headers[section];
                    files::grid::section_header(
                        format!("pane/{pane_id}/grid-header/{section}"),
                        label,
                        group.count == 0,
                        &p,
                    )
                    .on_press(move |s: &mut AppState, tx: &mut Tx| {
                        activate_pane(s, pane_id);
                        files::FilesHost::toggle_grid_section(s, section, group.dir);
                        tx.focus("files/grid", false);
                    })
                }
                rune::GridSectionItem::Tile { section, index } => {
                    let i = offsets_build.get(section).copied().unwrap_or(0) + index;
                    inactive_grid_tile(s, id, i, cell, icon_px, label_w, appearance)
                }
            },
        );
    if let Some(version) = files.files().rows_version {
        grid = grid
            .virtual_rows_version(version)
            .virtual_rows_append_only();
    }

    col()
        .key(format!("pane/{pane_id}/files/grid"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(inactive_viewport(
            files,
            pane_id,
            "files/grid",
            grid,
            &GRID_BAND,
            hits,
            appearance,
        ))
}

/// Where one view of an inactive pane keeps its rubber band and its viewport size. Both are
/// the active view's own, so they carry over when the pane takes the keyboard.
struct BandSlot {
    marquee: fn(&files::FilesState) -> &files::grid::Marquee,
    marquee_mut: fn(&mut files::FilesState) -> &mut files::grid::Marquee,
    viewport_h: fn(&files::FilesState) -> f32,
    note_viewport: fn(&mut files::FilesState, f32, f32),
    /// What hides the rows under a header pinned at the viewport's top.
    top_mask: Option<fn() -> rune::ScrollFade>,
}

const DETAILS_BAND: BandSlot = BandSlot {
    marquee: |files| &files.details.marquee,
    marquee_mut: |files| &mut files.details.marquee,
    viewport_h: |files| files.details.viewport_h,
    note_viewport: |files, w, h| {
        files.details.update_layout(w, h);
    },
    top_mask: None,
};

const LIST_BAND: BandSlot = BandSlot {
    marquee: |files| &files.list.marquee,
    marquee_mut: |files| &mut files.list.marquee,
    viewport_h: |files| files.list.viewport_h,
    note_viewport: |files, _w, h| {
        files.list.update_viewport(h);
    },
    top_mask: None,
};

const GRID_BAND: BandSlot = BandSlot {
    marquee: |files| &files.grid.marquee,
    marquee_mut: |files| &mut files.grid.marquee,
    viewport_h: |files| files.grid.viewport.1,
    note_viewport: |files, w, h| files.grid.viewport = (w, h),
    top_mask: Some(files::grid::header_mask),
};

/// The entries under a band, from its rectangle, the listing's width and the entry count.
type BandHits = Rc<dyn Fn(files::grid::MarqueeRect, f32, usize) -> Vec<usize>>;

fn row_hits(row_h: f32) -> BandHits {
    Rc::new(move |mut rect, _width, count| {
        // A level drag has no height but still crosses its row.
        rect.h = rect.h.max(1.0);
        files::grid::row_marquee_hits(rect, row_h, count)
    })
}

/// Starts a rubber band from `el` in a pane without the keyboard. The pane is activated on
/// release: doing it earlier would swap the view under the pointer. `top` is where a row
/// sits in the listing, or None for the listing's own empty space.
fn inactive_band(
    el: El,
    pane: u32,
    slot: &'static BandSlot,
    hits: BandHits,
    top: Option<f32>,
) -> El {
    let id = cajonera_core::PaneId(pane);
    // A vertical finger drag still scrolls the listing.
    el.touch_drag_axis(true)
        .on_drag(move |s: &mut AppState, d, tx| {
            let Some(files) = s.files.get_mut(&id) else {
                return;
            };
            let (state, entries) = files.split_mut();
            let band = (slot.marquee_mut)(state);
            let rect = match d.phase {
                rune::Phase::Down => {
                    let mods = d.press_mods();
                    band.begin_on_entry(
                        d.start_x,
                        top.unwrap_or_default() + d.start_y,
                        mods.ctrl || mods.cmd,
                    );
                    None
                }
                rune::Phase::Move => {
                    band.drag_by(d.dx, d.dy);
                    band.rect()
                }
                rune::Phase::Up => band.finish(),
            };
            let additive = band.is_additive();
            if let Some(rect) = rect {
                let paths: Vec<PathBuf> = hits(rect, d.w, entries.len())
                    .into_iter()
                    .filter_map(|i| entries.get(i).map(|entry| entry.path()))
                    .collect();
                state.selection.set_paths(paths, additive);
            }
            // A click on a row runs the row's own press, which activates the pane.
            if d.phase == rune::Phase::Up && (rect.is_some() || top.is_none()) {
                activate_in_place(s, id, tx);
            }
        })
}

/// The scrolling listing of a pane without the keyboard, with its rubber band.
fn inactive_viewport(
    files: &files::FilesPane,
    pane: u32,
    key: &str,
    rows: El,
    slot: &'static BandSlot,
    hits: BandHits,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let id = cajonera_core::PaneId(pane);
    let state = files.files();
    let marquee = (slot.marquee)(state);
    let mut content = col()
        .key(format!("pane/{pane}/{key}/content"))
        .w_full()
        .min_h((slot.viewport_h)(state).max(0.0))
        .frame_motion(rune::Anim::INSTANT)
        .child(rows);
    content = inactive_band(content, pane, slot, hits, None).chain_on_background_press(
        move |s: &mut AppState, tx: &mut Tx| {
            s.handle_background_press(id, tx);
        },
    );
    if let Some(rect) = marquee.rect() {
        content = content.child(
            el().key(format!("pane/{pane}/{key}/marquee"))
                .pin(Some(rect.x), Some(rect.y), None, None)
                .size(rect.w.max(1.0), rect.h.max(1.0))
                .radius(2.0)
                .fill(p.accent.ink().alpha(0.16))
                .border(1.0, p.accent.ink())
                .paint_order(10)
                .a11y_hidden(),
        );
    }
    let band_scroll = marquee.scroll();
    let mut viewport = col()
        .key(format!("pane/{pane}/{key}/viewport"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if let Some(mask) = slot.top_mask {
        viewport = viewport.scroll_fade(mask());
    }
    viewport
        .on_scroll_offset(move |at: rune::ScrollPos| band_scroll.set(at.offset[1]))
        .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
            if let Some(files) = s.files.get_mut(&id) {
                (slot.note_viewport)(files.files_mut(), rect[2], rect[3]);
            }
        })
        .child(content)
        .scroll_bar_styled(p.scroll_bar_style())
}

/// Activates a pane from its own listing. The active view is another element, which would
/// open at the top, so it is scrolled to where this one was.
fn activate_in_place(s: &mut AppState, pane: cajonera_core::PaneId, tx: &mut Tx) {
    use cajonera_core::ViewMode;
    tx.animated();
    let place = s.files.get(&pane).and_then(|pane| {
        let files = pane.files();
        let (key, slot) = match pane.mode() {
            ViewMode::Details => ("files/details/viewport", &DETAILS_BAND),
            ViewMode::List | ViewMode::Columns => ("files/list/viewport", &LIST_BAND),
            ViewMode::Grid => ("files/grid/viewport", &GRID_BAND),
            ViewMode::Photos => return None,
        };
        Some((key, (slot.marquee)(files).scroll().get()))
    });
    let was_active = s.active_pane_id() == Some(pane);
    activate_pane(s, pane.0);
    if let Some((key, y)) = place
        && !was_active
    {
        tx.scroll_to_y(key, y);
    }
}

/// A click on a row of a pane without the keyboard, outside its icon and name.
fn press_inactive_row(
    s: &mut AppState,
    pane: cajonera_core::PaneId,
    path: &std::path::Path,
    tx: &mut Tx,
) {
    let armed = files::FilesHost::background_double_click(s);
    let mode = s.files.get(&pane).map(files::FilesPane::mode);
    if mode.is_some_and(|mode| files::on_empty_row_end(armed, mode, tx)) {
        press_inactive_space(s, pane, tx);
    } else {
        press_inactive_entry(s, pane, path, tx);
    }
}

/// A click on the part of such a row that counts as empty space.
fn press_inactive_space(s: &mut AppState, pane: cajonera_core::PaneId, tx: &mut Tx) {
    activate_in_place(s, pane, tx);
    s.entry_click = None;
    if tx.mods() == rune::Mods::NONE
        && let Some(files) = s.files.get_mut(&pane)
    {
        files.files_mut().selection.none();
    }
    s.handle_background_press(pane, tx);
}

/// A click on a row of a pane without the keyboard: activates the pane and selects.
fn press_inactive_entry(
    s: &mut AppState,
    pane: cajonera_core::PaneId,
    path: &std::path::Path,
    tx: &mut Tx,
) {
    activate_in_place(s, pane, tx);
    if let Some(files) = s.files.get_mut(&pane) {
        let mods = tx.mods();
        let (state, entries) = files.split_mut();
        if entries.iter().any(|entry| entry.path() == path) {
            state.selection.click(path, mods, entries);
        }
    }
    if tx.mods() == rune::Mods::NONE {
        if s.single_click() {
            s.inactive_click = None;
            s.entry_click = None;
            files::FilesHost::open_path(s, path, tx);
        } else {
            s.inactive_click = Some((pane, path.to_path_buf(), std::time::Instant::now()));
            s.note_entry_click(pane, path, tx.mods());
        }
    } else {
        s.entry_click = None;
    }
}

fn inactive_entry_icon(
    s: &AppState,
    files: &files::FilesPane,
    entry: &cajonera_core::FileEntry,
    size: f32,
) -> El {
    if entry.kind.is_dir() {
        return files::entry_icon(s, entry, size);
    }
    if files::has_plain_thumbnail(entry, size)
        && let Some(files::Thumbnail(pixels)) = files.thumbnail(entry)
    {
        return el()
            .size(size, size)
            .radius(3.0)
            .clip_soft(3.0)
            .pixels_fit(&pixels, rune::SurfaceFit::Fit);
    }
    files::entry_icon(files, entry, size)
}

/// Lets a row of a pane that does not have the keyboard be dragged straight
/// away, carrying that pane's own selection.
/// Makes a row of `pane` draggable, whichever pane has the keyboard.
pub(crate) fn pane_drag_source(el: El, pane: cajonera_core::PaneId, path: &std::path::Path) -> El {
    let payload_path = path.to_path_buf();
    let preview_path = path.to_path_buf();
    let out_path = path.to_path_buf();
    let payload = move |s: &AppState, path: &std::path::Path| {
        if s.drag.carried.is_some() {
            return files::FilesHost::file_drag_payload(s, path);
        }
        // There is no file on disk to carry out of an archive.
        if s.is_archive_pane(pane) || s.pane_is_secret(pane) {
            return None;
        }
        files::FilesHost::file_drag_payload(s.files.get(&pane)?, path)
    };
    el.on_drag_payload(move |s: &AppState| payload(s, &payload_path).map(rune::DragPayload::new))
        .drag_preview(move |s: &AppState| match s.files.get(&pane) {
            _ if s.drag.carried.is_some() => files::drag_preview_pill(s, &preview_path),
            Some(files) => files::drag_preview_pill(files, &preview_path),
            None => rune::el(),
        })
        .on_payload_drag_start(|s: &mut AppState, payload, tx| {
            if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
                crate::files_drag::start_drag(s, drag, tx);
            }
        })
        .on_payload_drag_end(|s: &mut AppState, _outcome, tx| {
            crate::files_drag::end_drag(s);
            tx.animated();
        })
        .drag_out(move |s: &AppState| {
            let drag = payload(s, &out_path)?;
            let mut item = rune::DragItem::new();
            for source in drag.sources {
                item = item.file(source);
            }
            Some(item.within_app())
        })
}

fn inactive_grid_tile(
    s: &AppState,
    pane: cajonera_core::PaneId,
    index: usize,
    cell: f32,
    icon_px: f32,
    label_w: f32,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let Some(files) = s.files.get(&pane) else {
        return el().size(cell, cell);
    };
    let Some(entry) = files.entries().get(index) else {
        return el().size(cell, cell);
    };
    let selection = &files.files().selection;
    let selected = selection.is_selected(&entry.path());
    let focused = selection.cursor() == Some(entry.path().as_path());
    let cut = selection.is_cut(&entry.path());
    let name = entry.display_name().into_owned();
    let press_path = entry.path();
    let menu_path = entry.path();

    let mut tile = col()
        .key(format!("pane/{}/files/grid/tile/{index}", pane.0))
        .size(cell, cell)
        .padding(5.0)
        .gap(2.0)
        .items_center()
        .radius(8.0)
        .focusable(true)
        .role("button")
        .label(name.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            press_inactive_entry(s, pane, &press_path, tx);
        })
        .on_secondary_press(move |s: &mut AppState, press, tx| {
            activate_in_place(s, pane, tx);
            if let Some(files) = s.files.get_mut(&pane)
                && let (state, entries) = files.split_mut()
                && entries.iter().any(|entry| entry.path() == menu_path)
                && !state.selection.is_selected(&menu_path)
            {
                state.selection.select_only(&menu_path);
            }
            open_context_menu(s, Some((press.x, press.y)), tx);
        });
    let is_drop_target =
        entry.kind.is_dir() && s.drag.target.as_deref() == Some(entry.path().as_path());
    if selected {
        let fill = if focused {
            p.selection
        } else {
            p.selection_inactive
        };
        tile = tile.fill(fill.ink());
    }
    tile = pane_drag_source(tile, pane, &entry.path());
    if is_drop_target {
        tile = tile.fill(p.accent_muted.ink()).border(1.0, p.accent.ink());
    }
    if entry.kind.is_dir() {
        let accept_dir = entry.path();
        let hover_dir = entry.path();
        let drop_dir = entry.path();
        let anchor_key = format!("grid/anchor/{}", entry.path().display());
        let layout_anchor = anchor_key.clone();
        tile = tile
            .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
                s.drag.anchor_rects.insert(layout_anchor.clone(), rect);
            })
            .accepts_payload(move |_s: &AppState, payload: &rune::DragPayload| {
                crate::files_drag::accepts_payload(payload, &accept_dir)
            })
            .on_payload_hover(
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    crate::files_drag::hover(
                        s,
                        &hover_dir,
                        &anchor_key,
                        None,
                        true,
                        hover.over(),
                        tx,
                    );
                },
            )
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() else {
                        return;
                    };
                    let mods = tx.mods();
                    crate::files_drag::drop_on_target(s, drag, &drop_dir, mods.ctrl || mods.cmd);
                },
            );
    }
    if cut {
        tile = tile.opacity(theme::OPACITY_MUTED);
    }
    tile.child(inactive_entry_icon(s, files, entry, icon_px).a11y_hidden())
        .child(
            txt(name, TYPE_SMALL, p.text_primary.ink())
                .w(label_w)
                .align(rune::Align::Center)
                .max_lines(2)
                .wrap_anywhere(),
        )
}

pub(super) fn inactive_header(appearance: theme::Appearance, narrow: bool) -> El {
    let p = appearance.palette();
    let mut header = row()
        .key("inactive/files/header")
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(
            txt(
                t("view.column.name"),
                TYPE_SMALL_MEDIUM,
                p.text_secondary.ink(),
            )
            .grow(1.0),
        )
        .child(row().w(96.0).justify_end().child(txt(
            t("view.column.size"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )));
    if !narrow {
        header = header.child(row().w(160.0).child(txt(
            t("view.column.modified"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )));
    }
    header
}

/// One row of an inactive pane, read from that pane's FilesPane. A press selects
/// there and activates the pane; a double press opens the entry.
pub(super) fn inactive_row(
    s: &AppState,
    pane: cajonera_core::PaneId,
    index: usize,
    appearance: theme::Appearance,
    narrow: bool,
    details: bool,
) -> El {
    let p = appearance.palette();
    let Some(files) = s.files.get(&pane) else {
        return row();
    };
    let density = files.files().density;
    let row_h = if details {
        density.details_row()
    } else {
        density.list_row()
    };
    let Some(entry) = files.entries().get(index) else {
        return row().h(row_h);
    };
    let selection = &files.files().selection;
    let selected = selection.is_selected(&entry.path());
    let focused = selection.cursor() == Some(entry.path().as_path());
    let cut = selection.is_cut(&entry.path());
    let name = entry.display_name().into_owned();
    let size = entry.size.map(i18n::size).unwrap_or_else(|| "-".into());
    let modified = entry
        .modified
        .map(|m| files::format_modified(Some(m)))
        .unwrap_or_default();
    let menu_path = entry.path();
    let name_only = s.name_clicks() && files.mode() != cajonera_core::ViewMode::Columns;

    let armed = files::FilesHost::background_double_click(s);
    let empty_ends = !name_only && files::has_empty_row_ends(armed, files.mode());

    // The part that stands for the entry: the whole row, or only its icon and name.
    let entry_label = name.clone();
    let entry_part = move |part: El, press_path: PathBuf| {
        let part = part
            .focusable(true)
            .role("button")
            .label(entry_label)
            .hover_fill(p.surface_hover.ink())
            .focus_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                press_inactive_entry(s, pane, &press_path, tx);
            })
            .on_secondary_press(move |s: &mut AppState, press, tx| {
                activate_in_place(s, pane, tx);
                if let Some(files) = s.files.get_mut(&pane)
                    && let (state, entries) = files.split_mut()
                    && entries.iter().any(|entry| entry.path() == menu_path)
                    && !state.selection.is_selected(&menu_path)
                {
                    state.selection.select_only(&menu_path);
                }
                open_context_menu(s, Some((press.x, press.y)), tx);
            });
        let part = if empty_ends {
            // A pressed row would flash under a press on its ends.
            part.children(files::empty_row_ends())
        } else {
            part.press_fill(p.surface_active.ink())
        };
        match (selected, focused) {
            (true, true) => part.fill(p.selection.ink()),
            (true, false) => part.fill(p.selection_inactive.ink()),
            _ => part,
        }
    };

    let mut line = row()
        .key(format!("pane/{}/files/row/{index}", pane.0))
        .h(row_h)
        .px(10.0)
        .gap(8.0)
        .center_y();
    let mut handle = row()
        .key(format!("pane/{}/files/handle/{index}", pane.0))
        .h_full()
        .shrink()
        .gap(8.0)
        .center_y();
    if name_only {
        handle = entry_part(
            handle.px(files::NAME_PAD).radius(theme::RADIUS_MD),
            entry.path(),
        );
        line = line.on_background_press(move |s: &mut AppState, tx: &mut Tx| {
            press_inactive_space(s, pane, tx);
        });
    } else {
        let row_path = entry.path();
        line = entry_part(line, entry.path()).on_press(move |s: &mut AppState, tx: &mut Tx| {
            press_inactive_row(s, pane, &row_path, tx);
        });
        let handle_path = entry.path();
        handle = handle.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press_inactive_entry(s, pane, &handle_path, tx);
        });
    }
    let is_drop_target =
        entry.kind.is_dir() && s.drag.target.as_deref() == Some(entry.path().as_path());
    // As in the active pane: a selected row carries the selection, the icon and name carry
    // their entry, and the rest of an unselected row starts a rubber band.
    let slot = if details { &DETAILS_BAND } else { &LIST_BAND };
    line = if selected && !name_only && !(slot.marquee)(files.files()).is_active() {
        pane_drag_source(line, pane, &entry.path())
    } else {
        let top = index as f32 * row_h;
        inactive_band(line, pane.0, slot, row_hits(row_h), Some(top))
    };
    if is_drop_target {
        line = line.fill(p.accent_muted.ink()).border(1.0, p.accent.ink());
    }
    if entry.kind.is_dir() {
        let accept_dir = entry.path();
        let hover_dir = entry.path();
        let drop_dir = entry.path();
        let anchor_key = format!("details/anchor/{}", entry.path().display());
        let layout_anchor = anchor_key.clone();
        line = line
            .on_layout(move |s: &mut AppState, rect: [f32; 4]| {
                s.drag.anchor_rects.insert(layout_anchor.clone(), rect);
            })
            .accepts_payload(move |_s: &AppState, payload: &rune::DragPayload| {
                crate::files_drag::accepts_payload(payload, &accept_dir)
            })
            .on_payload_hover(
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    crate::files_drag::hover(
                        s,
                        &hover_dir,
                        &anchor_key,
                        None,
                        true,
                        hover.over(),
                        tx,
                    );
                },
            )
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() else {
                        return;
                    };
                    let mods = tx.mods();
                    crate::files_drag::drop_on_target(s, drag, &drop_dir, mods.ctrl || mods.cmd);
                },
            );
    }
    if cut {
        line = line.opacity(theme::OPACITY_MUTED);
    }
    if details && !s.is_archive_pane(pane) {
        use files::FilesHost as _;
        let path = entry.path();
        let level = files.open_in_place_level(&path) as f32;
        let open = (entry.kind.is_dir() && files.can_open_in_place())
            .then(|| files.is_open_in_place(&path));
        let key = format!("pane/{}/files/arrow/{index}", pane.0);
        let arrow = files::tree::arrow(
            &path,
            open,
            key,
            &p,
            move |s: &mut AppState, path: &std::path::Path, tx: &mut Tx| {
                activate_in_place(s, pane, tx);
                files::FilesHost::toggle_in_place(s, path, tx);
            },
        );
        line = line
            .gap(4.0)
            .child(row().h_full().pl(level * files::tree::ARROW).child(arrow));
    }
    let handle = handle
        .child(inactive_entry_icon(s, files, entry, 16.0).a11y_hidden())
        .child(txt(name, TYPE_BODY, p.text_primary.ink()).truncate());
    line = line
        .child(pane_drag_source(handle, pane, &entry.path()))
        .child(el().grow(1.0));
    if entry.kind.is_dir() && files.mode() == cajonera_core::ViewMode::Columns {
        line = line.child(files::columns::chevron(&p));
    }
    if details {
        line = line.child(row().w(96.0).justify_end().child(mono(
            size,
            TYPE_MONO,
            p.text_muted.ink(),
        )));
        if !narrow {
            line = line.child(
                row()
                    .w(160.0)
                    .child(mono(modified, TYPE_MONO, p.text_muted.ink()).truncate()),
            );
        }
    }
    line
}

pub(super) fn empty_state(appearance: theme::Appearance) -> El {
    files::empty::empty_folder(&appearance.palette())
}

/// Streaming skeletons, shared with the mounted file views.
pub(super) fn loading_state(appearance: theme::Appearance) -> El {
    files::empty::loading_skeletons(&appearance.palette(), 8)
}

pub(super) fn error_state(pane: &PaneView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let error = pane
        .content
        .error
        .clone()
        .unwrap_or_else(|| t("ops.error.unknown"));
    col()
        .key("files/error")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .padding(24.0)
        .child(super::glyph(&icons::WARNING, 32.0, p.danger.ink()))
        .child(
            txt(
                t_args("view.error.read", &[("error", error)]),
                TYPE_BODY,
                p.text_secondary.ink(),
            )
            .max_w(480.0)
            .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .child(text_button(t("common.retry"), appearance, true, |s, _| {
                    s.reload();
                }))
                .child(text_button(
                    t("view.open_parent"),
                    appearance,
                    false,
                    |s, _| {
                        s.up();
                    },
                )),
        )
}

/// The last step of something that cannot be undone.
pub(super) fn danger_text_button(
    label: String,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    super::tags::settings_look(appearance)
        .toned(&label, rune_settings::Tone::Destroy)
        .on_press(on_press)
}

/// Cancel, Close or Later beside the main action.
pub(super) fn quiet_button(
    label: String,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    super::tags::settings_look(appearance)
        .toned(&label, rune_settings::Tone::Quiet)
        .on_press(on_press)
}

pub(super) fn text_button(
    label: String,
    appearance: theme::Appearance,
    accent: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    super::tags::settings_look(appearance)
        .button(&label, accent)
        .on_press(on_press)
}

pub(super) fn inspector(s: &AppState, m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let width = m
        .inspector_width
        .clamp(metrics::INSPECTOR_MIN, metrics::INSPECTOR_MAX);
    preview_panel(s, appearance, false)
        .key("inspector")
        .w(width)
        .padding(12.0)
        .fill(theme::window_fill(p.surface).ink())
        .border_sides([0.0, 0.0, 0.0, 1.0], p.border_subtle.ink())
}

/// Room the title, the details and the margins of Quick Look take around the content.
const QUICK_LOOK_CHROME: (f32, f32) = (32.0, 96.0);

/// Sizes in the Quick Look dialog.
#[derive(Clone, Copy)]
struct QuickLook {
    dialog: (f32, f32),
    /// The picture at the current zoom, which can be larger than the room for it.
    picture: Option<(f32, f32)>,
}

impl QuickLook {
    /// The dialog of a picture grows with it as far as the window allows.
    fn of(s: &AppState) -> Self {
        let (w, h) = s.window_size.get();
        let (max_w, max_h) = ((w - 48.0).max(1.0), (h - 48.0).max(1.0));
        let pixels = s
            .selected_entry()
            .filter(|entry| cajonera_core::preview::RichPreviewKind::of(&entry.path()).is_none())
            .and_then(|entry| s.thumbnail(entry))
            .map(|files::Thumbnail(px)| px.size());
        let Some((x, y)) = pixels.map(|(x, y)| (x.max(1) as f32, y.max(1) as f32)) else {
            return Self {
                dialog: (
                    (w * 0.82).clamp(720.0, 1120.0).min(max_w),
                    (h * 0.84).clamp(540.0, 860.0).min(max_h),
                ),
                picture: None,
            };
        };
        let (side, ends) = QUICK_LOOK_CHROME;
        let base_max_w = (w * 0.82).max(544.0).min(max_w);
        let base_max_h = (h * 0.84).max(608.0).min(max_h);
        let avail_w = (base_max_w - side).max(1.0);
        let avail_h = (base_max_h - ends).max(1.0);
        let base_fit = (avail_w / x).min(avail_h / y).max(0.0);
        let base_w = (x * base_fit + side).clamp(320.0_f32.min(max_w), base_max_w);
        let base_h = (y * base_fit + ends).clamp(210.0_f32.min(max_h), base_max_h);
        let zoom = s.preview_zoom.factor();
        let fit = base_fit * zoom;
        let picture = (x * fit, y * fit);
        Self {
            dialog: (
                (picture.0 + side).clamp(base_w, max_w),
                (picture.1 + ends).clamp(base_h, max_h),
            ),
            picture: Some(picture),
        }
    }

    /// Room for the content.
    fn view(&self) -> (f32, f32) {
        let (side, ends) = QUICK_LOOK_CHROME;
        (
            (self.dialog.0 - side).max(0.0),
            (self.dialog.1 - ends).max(0.0),
        )
    }
}

/// Changes the zoom of Quick Look. What a picture has `at` a point of the room for it, or in
/// the middle, stays where it is on screen.
pub(super) fn zoom_quick_preview(
    s: &mut AppState,
    zoom: crate::preview::Zoom,
    at: Option<(f32, f32)>,
    tx: &mut Tx,
) {
    if zoom == s.preview_zoom {
        return;
    }
    let before = QuickLook::of(s);
    s.preview_zoom = zoom;
    let after = QuickLook::of(s);
    let (Some(from), Some(to)) = (before.picture, after.picture) else {
        return;
    };
    let along = |scroll: f32, view: f32, from: f32, next_view: f32, to: f32, at: f32| {
        // A picture smaller than its room is centred in it.
        let margin = |view: f32, picture: f32| (view - picture).max(0.0) / 2.0;
        let point = ((scroll + at - margin(view, from)) / from.max(1.0)).clamp(0.0, 1.0);
        // The dialog grows from its middle.
        let at = at + (next_view - view) / 2.0;
        (point * to + margin(next_view, to) - at).clamp(0.0, (to - next_view).max(0.0))
    };
    let scroll = s.preview_scroll.get();
    let (view, next) = (before.view(), after.view());
    let at = at.unwrap_or((view.0 / 2.0, view.1 / 2.0));
    let x = along(scroll[0], view.0, from.0, next.0, to.0, at.0);
    let y = along(scroll[1], view.1, from.1, next.1, to.1, at.1);
    // Another notch can arrive before the frame that reports this one.
    s.preview_scroll.set([x, y]);
    s.preview_pan = None;
    tx.scroll_to_instant(PICTURE, x, y);
}

/// The scrolling room of the picture in Quick Look.
const PICTURE: &str = "quick-preview/picture";

/// The picture in Quick Look: dragging moves it when it does not fit.
fn quick_picture(s: &AppState, image: El, view: (f32, f32), size: (f32, f32)) -> El {
    let scroll = std::rc::Rc::clone(&s.preview_scroll);
    let content = el()
        .size(size.0.max(view.0), size.1.max(view.1))
        .center()
        .child(image.key("quick-preview/thumb").size(size.0, size.1));
    let room = col()
        .key("quick-preview/pan")
        .w_full()
        .min_h(0.0)
        .grow(1.0)
        .on_wheel(|s: &mut AppState, wheel: rune::WheelEvent, tx| {
            let Some(notches) = zoom_notches(&wheel) else {
                return false;
            };
            let steps = s.zoom_steps(notches);
            let zoom = s.preview_zoom.step(steps);
            zoom_quick_preview(s, zoom, Some((wheel.x, wheel.y)), tx);
            true
        })
        .child(
            col()
                .key(PICTURE)
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .scroll_xy()
                .on_scroll_offset(move |at: rune::ScrollPos| scroll.set(at.offset))
                .child(content),
        );
    if size.0 <= view.0 + 0.5 && size.1 <= view.1 + 0.5 {
        return room;
    }
    room.cursor(if s.preview_pan.is_some() {
        rune::Cursor::Grabbing
    } else {
        rune::Cursor::Grab
    })
    .on_drag(|s: &mut AppState, d, tx: &mut Tx| match d.phase {
        rune::Phase::Down => s.preview_pan = Some(s.preview_scroll.get()),
        rune::Phase::Move => {
            if let Some([x, y]) = s.preview_pan {
                tx.scroll_to_instant(PICTURE, (x - d.dx).max(0.0), (y - d.dy).max(0.0));
            }
        }
        rune::Phase::Up => s.preview_pan = None,
    })
}

fn handle_quick_preview_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use cajonera_core::config::ShortcutAction as SA;
    let action = super::keys::chord_from_event(ev).and_then(|chord| s.keymap.resolve(chord));
    let zoom = match action {
        Some(SA::ZoomIn) => Some(s.preview_zoom.step(1)),
        Some(SA::ZoomOut) => Some(s.preview_zoom.step(-1)),
        Some(SA::ZoomReset) => Some(Default::default()),
        _ => None,
    };
    if let Some(zoom) = zoom {
        zoom_quick_preview(s, zoom, None, tx);
        return true;
    }
    if (ev.mods.ctrl || ev.mods.cmd) && ev.key == Key::Command('a') {
        if !ev.mods.shift && !ev.mods.alt {
            tx.select_all_text("quick-preview");
        }
        return true;
    }
    if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt {
        return false;
    }
    // Shift and the arrows extend a selection.
    if ev.mods.shift && tx.text_selection().is_some() {
        return false;
    }
    if matches!(&ev.key, Key::Text(text) if text == " ") && !ev.mods.shift {
        s.quick_preview = None;
        s.quick_media = None;
        super::keys::focus_file_view(s, tx);
        return true;
    }
    match ev.key {
        Key::Escape => {
            s.quick_preview = None;
            s.quick_media = None;
            super::keys::focus_file_view(s, tx);
            true
        }
        Key::Enter => {
            if let Some(path) = s.selected_entry().map(|e| e.path()) {
                s.quick_preview = None;
                s.quick_media = None;
                FilesHost::open_path(s, &path, tx);
                return true;
            }
            false
        }
        Key::Left | Key::Up => step_quick_preview(s, -1, tx),
        Key::Right | Key::Down => step_quick_preview(s, 1, tx),
        _ => super::media_preview::handle_key(s, ev),
    }
}

fn step_quick_preview(s: &mut AppState, delta: isize, tx: &mut Tx) -> bool {
    let Some(current_path) = s.quick_preview.clone() else {
        return false;
    };
    let Some(pane) = s.active_pane_id() else {
        return false;
    };
    let Some(files) = s.files.get_mut(&pane) else {
        return false;
    };
    let file_paths: Vec<PathBuf> = files
        .entries()
        .iter()
        .filter(|e| e.kind == cajonera_core::EntryKind::File)
        .map(|e| e.path())
        .collect();
    if file_paths.len() <= 1 {
        return true;
    }
    let Some(pos) = file_paths.iter().position(|p| *p == current_path) else {
        return false;
    };
    let next_idx = (pos as isize + delta).clamp(0, file_paths.len() as isize - 1) as usize;
    if next_idx == pos {
        return true;
    }
    let next_path = file_paths[next_idx].clone();
    files.files_mut().selection.select_only(&next_path);
    s.quick_preview = Some(next_path);
    tx.clear_text_selection();
    true
}

fn preview_panel(s: &AppState, appearance: theme::Appearance, quick: bool) -> El {
    use super::text_preview::{message, text_view};
    use crate::preview::{PreviewContent, PreviewOutcome};

    let p = appearance.palette();
    let zoom = if quick { s.preview_zoom.factor() } else { 1.0 };
    let title = if quick {
        s.selected_entry()
            .map(|e| e.display_name().into_owned())
            .unwrap_or_else(|| t("preview.title"))
    } else {
        t("preview.title")
    };
    let content = s
        .selected_entry()
        .and_then(|entry| match s.preview.outcome_for(entry)? {
            PreviewOutcome::Ready(content) => content.has_source().then_some(content),
            _ => None,
        });
    let mut header = row().h(36.0).center_y().gap(8.0).child(
        txt(
            title,
            if quick {
                TYPE_BODY_MEDIUM
            } else {
                TYPE_SMALL_MEDIUM
            },
            p.text_primary.ink(),
        )
        .grow(1.0)
        .min_w(0.0)
        .truncate(),
    );
    if let Some(content) = content {
        header = header.child(super::rich_preview::source_toggle(
            s.preview.shows_source(),
            match content {
                PreviewContent::Table(..) => "preview.mode.table",
                PreviewContent::Json(..) => "preview.mode.tree",
                _ => "preview.markdown.rendered",
            },
            appearance,
            quick,
        ));
    }
    header = header.child(
        row()
            .size(24.0, 24.0)
            .center()
            .radius(theme::RADIUS_SM)
            .focusable(true)
            .role("button")
            .key(if quick {
                "quick-preview/close"
            } else {
                "inspector/close"
            })
            .label(t("preview.close"))
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if quick {
                    s.quick_preview = None;
                    s.quick_media = None;
                    super::keys::focus_file_view(s, tx);
                } else {
                    s.shell.inspector_open = false;
                }
            })
            .child(super::glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
    );
    let panel = col()
        .h_full()
        .min_h(0.0)
        .gap(if quick { 8.0 } else { 12.0 })
        .child(header);
    let Some(entry) = s.selected_entry() else {
        let n = s.files_pane().map_or(0, |files| files.summary().count);
        let label = if n > 1 {
            i18n::plural("preview.multiple", n)
        } else {
            t("preview.select")
        };
        return panel.child(txt(label, TYPE_BODY, p.text_muted.ink()));
    };
    let mut panel = if quick {
        panel
    } else {
        panel
            .child(
                txt(
                    entry.display_name().into_owned(),
                    TYPE_BODY_MEDIUM,
                    p.text_primary.ink(),
                )
                .truncate(),
            )
            .child(meta_row(
                t("dialog.properties.type"),
                files::type_label(entry),
                appearance,
            ))
            .child(meta_row(
                t("dialog.properties.size"),
                files::format_size(entry.size),
                appearance,
            ))
            .child(meta_row(
                t("dialog.properties.modified"),
                files::format_modified(entry.modified),
                appearance,
            ))
    };
    let is_rich = cajonera_core::preview::RichPreviewKind::of(&entry.path()).is_some();
    if quick && let Some(media_el) = super::media_preview::view(s, entry, appearance) {
        panel = panel.child(media_el);
    } else if !is_rich && let Some(files::Thumbnail(pixels)) = s.thumbnail(entry) {
        let image = el().pixels_fit(&pixels, rune::SurfaceFit::Fit);
        let look = quick.then(|| QuickLook::of(s));
        panel = panel.child(
            match look.and_then(|look| Some((look.view(), look.picture?))) {
                Some((view, size)) => quick_picture(s, image, view, size),
                None => image.key("inspector-thumb").w_full().h(180.0),
            },
        );
    } else if let Some(outcome) = s.preview.outcome_for(entry) {
        let body = match outcome {
            PreviewOutcome::Ready(PreviewContent::Markdown(doc)) => {
                super::rich_preview::markdown_view(
                    doc,
                    s.preview.shows_source(),
                    appearance,
                    quick,
                    zoom,
                    |raw| message(s, raw, &p, quick),
                )
            }
            PreviewOutcome::Ready(PreviewContent::Archive(listing)) => {
                super::rich_preview::archive_view(listing, appearance, quick, zoom)
            }
            PreviewOutcome::Ready(PreviewContent::Font(specimen)) => {
                super::rich_preview::font_view(specimen, appearance, quick, zoom)
            }
            PreviewOutcome::Ready(PreviewContent::Text(text)) => text_view(s, text, &p, quick),
            PreviewOutcome::Ready(
                PreviewContent::Table(_, text) | PreviewContent::Json(_, text),
            ) if s.preview.shows_source() => text_view(s, text, &p, quick),
            PreviewOutcome::Ready(PreviewContent::Table(table, _)) => {
                super::data_preview::table_view(table, appearance, quick, zoom)
            }
            PreviewOutcome::Ready(PreviewContent::Json(tree, _)) => {
                super::data_preview::json_view(s, tree, appearance, quick, zoom)
            }
            PreviewOutcome::TooLarge(size) => message(
                s,
                &t_args(
                    "preview.too_large",
                    &[("size", files::format_size(Some(*size)))],
                ),
                &p,
                quick,
            ),
            PreviewOutcome::Unavailable => message(s, &t("preview.unavailable"), &p, quick),
            PreviewOutcome::Error(error) => message(
                s,
                &t_args("preview.error", &[("error", error.clone())]),
                &p,
                quick,
            ),
        };
        panel = panel.child(body);
    } else if s.preview.is_loading(entry) {
        panel = panel.child(message(s, &t("common.loading"), &p, quick));
    } else if quick {
        panel = panel.child(
            el().grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .child(super::glyph(&icons::DOCUMENT, 60.0, p.text_muted.ink())),
        );
    }
    if quick {
        let info = [
            files::type_label(entry),
            files::format_size(entry.size),
            files::format_modified(entry.modified),
        ]
        .join("  \u{b7}  ");
        return panel.child(
            row()
                .h(24.0)
                .center()
                .child(txt(info, TYPE_SMALL, p.text_secondary.ink()).truncate()),
        );
    }
    panel.child(
        text_button(t("preview.open"), appearance, false, |s, tx| {
            if let Some(path) = s.selected_entry().map(|e| e.path()) {
                FilesHost::open_path(s, &path, tx);
            }
        })
        .key("inspector/open"),
    )
}

pub(super) fn meta_row(label: String, value: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(txt(label, TYPE_SMALL, p.text_muted.ink()).w(120.0))
        .child(mono(value, TYPE_MONO, p.text_primary.ink()).truncate())
}

pub(super) fn sidebar_peek(s: &AppState, m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut sb = m.sidebar.clone();
    sb.width = metrics::SIDEBAR_PEEK;
    el().key("sidebar-peek")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("sidebar-peek/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_SOFT))
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    s.toggle_sidebar();
                }),
        )
        .child(
            row()
                .key("sidebar-peek/panel")
                .pin(Some(0.0), Some(0.0), None, Some(0.0))
                .fill(p.surface.ink())
                .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.ink())
                .child(sidebar::sidebar(s, &sb, appearance)),
        )
}

pub(super) fn inspector_sheet(s: &AppState, m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    el().key("inspector-sheet")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("inspector-sheet/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_SOFT)),
        )
        .child(
            row()
                .key("inspector-sheet/panel")
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .fill(p.surface.ink())
                .child(inspector(s, m, appearance)),
        )
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod preview_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use crate::views::shell::ShellView;
    use rune::{El, Env, Runtime};

    fn test_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
        view(state, &state.shell)
    }

    #[test]
    fn inspector_opening_keeps_the_toolbar_inside_the_pane() {
        // A big stack like the shell tests: laying out the full shell can
        // overflow a default test-thread stack.
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                // 1000pt window: sidebar and inspector leave the pane about
                // 432pt wide, narrower than the toolbar fixed-width search
                // field plus the view switcher and overflow button.
                let mut rt = Runtime::new(
                    AppState {
                        shell: ShellView::sample(),
                        ..AppState::default()
                    },
                    test_view,
                    (1000.0, 760.0),
                    Env::new(true, 1.0),
                );
                // The first layout measures the pane; the toolbar then folds to fit.
                for i in 0..6 {
                    let _ = rt.frame(0.2 * f64::from(i));
                }
                assert!(
                    rt.presented("toolbar/views").is_none(),
                    "folded into the menu"
                );
                let bar = rt.presented("shell/chrome-top").expect("chrome top").0;
                let bar_right = bar[0] + bar[2];
                for key in ["breadcrumbs-row", "toolbar/overflow"] {
                    let rect = rt.presented(key).expect(key).0;
                    assert!(
                        rect[0] + rect[2] <= bar_right + 0.5,
                        "{key} right edge {} past bar right edge {bar_right}",
                        rect[0] + rect[2]
                    );
                }
                let search = rt
                    .presented("toolbar/search/container")
                    .expect("search field")
                    .0;
                assert!(
                    search[2] <= 420.5,
                    "search field must stay within preferred width: {}",
                    search[2]
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
        view(state, &state.shell)
    }

    #[test]
    fn mouse_back_and_forward_buttons_navigate_the_pane() {
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                use rune::PointerButton;
                let start = std::env::temp_dir().join("cajonera-mouse-nav-start");
                let a = std::env::temp_dir().join("cajonera-mouse-nav-a");
                let b = std::env::temp_dir().join("cajonera-mouse-nav-b");
                let mut workspace = cajonera_core::session::Workspace::new();
                workspace.open_tab(&start, cajonera_core::ViewMode::Details);
                let pane = workspace.active_pane().map(|pane| pane.id).unwrap();
                let mut state = AppState {
                    workspace,
                    ..AppState::default()
                };
                state.open_path(pane, a.clone(), true);
                state.open_path(pane, b.clone(), true);
                let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let normalize = cajonera_core::nav::normalize_path;
                assert_eq!(rt.state.pane(pane).unwrap().nav.current, normalize(&b));

                // Back button over the pane navigates its history back.
                let (x, y) = rt.find(&format!("pane/{}", pane.0)).unwrap();
                rt.button_down(x, y, PointerButton::Back);
                rt.button_up(x, y, PointerButton::Back);
                let _ = rt.frame(0.0);
                assert_eq!(
                    rt.state.pane(pane).unwrap().nav.current,
                    normalize(&a),
                    "mouse Back over the pane"
                );

                // Forward button returns to b.
                rt.button_down(x, y, PointerButton::Forward);
                rt.button_up(x, y, PointerButton::Forward);
                let _ = rt.frame(0.0);
                assert_eq!(
                    rt.state.pane(pane).unwrap().nav.current,
                    normalize(&b),
                    "mouse Forward over the pane"
                );

                // Outside any pane (tab strip) the buttons still navigate
                // the active pane.
                let (tx, ty) = rt.find("tab-strip").unwrap();
                rt.button_down(tx, ty, PointerButton::Back);
                rt.button_up(tx, ty, PointerButton::Back);
                let _ = rt.frame(0.0);
                assert_eq!(
                    rt.state.pane(pane).unwrap().nav.current,
                    normalize(&a),
                    "mouse Back over the tab strip"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }
}
