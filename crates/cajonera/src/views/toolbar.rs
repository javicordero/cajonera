//! The per-pane toolbar: history buttons, path bar, search entry, view switcher and
//! overflow menu, folded for narrow windows (design §2.3 and §3.3).

use super::shell::close_overflow;
use super::{Ink, breadcrumbs, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_MICRO};
use cajonera_core::config::DefaultLayoutAction;
use cajonera_core::session::LayoutPreset;
use rune::{El, ScrollSpec, Tx, el, row};
use rune_kit::ScrollBar as _;

/// Drag payload for swapping two split panes by dragging one pane's toolbar
/// onto another pane.
#[derive(Clone, Debug)]
pub(crate) struct PaneDrag(pub u32);

/// The file view modes, in the order the segmented switcher shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// Details table (default).
    #[default]
    Details,
    /// Compact single column.
    List,
    /// Icon grid.
    Icons,
    /// Parent folders, current folder and preview side by side.
    Columns,
    /// Pictures at their own proportions with a month and year timeline.
    Photos,
}

impl ViewMode {
    /// The mode of the file view it stands for.
    pub fn model(self) -> cajonera_core::ViewMode {
        match self {
            Self::Details => cajonera_core::ViewMode::Details,
            Self::List => cajonera_core::ViewMode::List,
            Self::Icons => cajonera_core::ViewMode::Grid,
            Self::Photos => cajonera_core::ViewMode::Photos,
            Self::Columns => cajonera_core::ViewMode::Columns,
        }
    }

    /// Catalog key with the mode's name.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Details => "view.mode.details",
            Self::List => "view.mode.list",
            Self::Icons => "view.mode.icons",
            Self::Photos => "view.mode.photos",
            Self::Columns => "view.mode.columns",
        }
    }

    /// Stable key segment.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Details => "details",
            Self::List => "list",
            Self::Icons => "icons",
            Self::Photos => "photos",
            Self::Columns => "columns",
        }
    }

    /// The mode's icon.
    pub const fn icon(self) -> &'static rune::Icon {
        match self {
            Self::Details => &icons::DETAILS,
            Self::List => &icons::LIST,
            Self::Icons => &icons::GRID,
            Self::Photos => &icons::PHOTOS,
            Self::Columns => &icons::COLUMNS,
        }
    }

    /// All modes in switcher order.
    pub const ALL: [Self; 5] = [
        Self::Details,
        Self::List,
        Self::Icons,
        Self::Columns,
        Self::Photos,
    ];
}

/// Search entry state for one pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchState {
    /// No query.
    #[default]
    Idle,
    /// Filtering the current listing.
    Filtering,
    /// Recursive search running.
    Searching,
}

/// The search field in the toolbar.
#[derive(Clone, Debug, Default)]
pub struct SearchField {
    /// Query typed so far.
    pub query: rune::TextEdit,
    /// What the search is doing.
    pub state: SearchState,
}

/// One pane's toolbar state.
#[derive(Clone, Debug, Default)]
pub struct ToolbarView {
    /// Owning pane id (used to disambiguate keys across split panes).
    pub pane_id: u32,
    /// Whether this is the first pane (it owns the sidebar toggle).
    pub first_pane: bool,
    /// Whether this pane owns the keyboard.
    pub active: bool,
    /// Whether the sidebar is collapsed.
    pub sidebar_collapsed: bool,
    /// Back is available.
    pub back: bool,
    /// Forward is available.
    pub forward: bool,
    /// Up is available (not at a filesystem root).
    pub up: bool,
    /// Path bar state.
    pub path: breadcrumbs::BreadcrumbsView,
    /// Search entry.
    pub search: SearchField,
    /// Active file view mode.
    pub view: ViewMode,
    /// View-only grouping by file kind in Icons view.
    pub group_by_kind: bool,
    /// Narrow window: the view switcher folds into the overflow menu.
    pub narrow: bool,
    /// Overflow menu open.
    pub overflow_open: bool,
    /// Split view can be offered (main area wide enough).
    pub show_split: bool,
    /// The active tab currently shows two or more panes.
    pub split_active: bool,
    /// Multi-pane layouts popover is open.
    pub layouts_open: bool,
    /// Action applied when clicking the toolbar Layouts button directly.
    pub default_layout_action: DefaultLayoutAction,
    /// Whether hidden files are visible (global setting).
    pub show_hidden: bool,
}

impl ToolbarView {
    /// A representative toolbar for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        Self {
            pane_id: 0,
            first_pane: true,
            active: true,
            sidebar_collapsed: false,
            back: true,
            forward: false,
            up: true,
            path: breadcrumbs::BreadcrumbsView::sample(),
            search: SearchField::default(),
            view: ViewMode::Details,
            group_by_kind: false,
            narrow: false,
            overflow_open: false,
            show_split: true,
            split_active: false,
            layouts_open: false,
            default_layout_action: DefaultLayoutAction::default(),
            show_hidden: false,
        }
    }

    /// The same toolbar in a narrow window with the switcher folded away.
    #[cfg(test)]
    pub fn sample_narrow() -> Self {
        Self {
            narrow: true,
            ..Self::sample()
        }
    }
}

/// How much of the toolbar fits a pane. The path keeps its place, so the controls the
/// overflow menu repeats go first.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Room {
    /// Everything fits.
    #[default]
    Full,
    /// The view switcher folds into the overflow menu.
    Tight,
    /// Settings and layouts fold there too, and the ancestors into the path's `…` menu.
    Minimal,
}

impl Room {
    /// The controls take about 290pt, and the view switcher 140pt more.
    pub fn for_width(width: f32) -> Self {
        if width < 560.0 {
            Self::Minimal
        } else if width < 800.0 {
            Self::Tight
        } else {
            Self::Full
        }
    }
}

/// One pane's toolbar, 44px tall (design §3.3).
pub fn toolbar(m: &ToolbarView, recursive: bool, room: Room, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let bar_key = if !m.split_active {
        "toolbar".to_owned()
    } else {
        format!("pane/{}/toolbar", m.pane_id)
    };
    let mut bar = row()
        .key(bar_key)
        .w_full()
        .h(metrics::TOOLBAR)
        .px(8.0)
        .gap(if m.first_pane && !m.narrow {
            2.
        } else {
            metrics::TOOLBAR_GAP
        })
        .center_y()
        .fill(crate::theme::window_fill(p.bg).ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .role("toolbar");

    if m.split_active {
        let drag_id = m.pane_id;
        let drag_label = m
            .path
            .segments
            .last()
            .map(|seg| seg.label.clone())
            .unwrap_or_else(|| t("layouts.title"));
        bar = bar.child(
            row()
                .key(format!("pane/{}/drag", m.pane_id))
                .size(20.0, metrics::TOOLBAR_BUTTON)
                .center()
                .radius(theme::RADIUS_SM)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .help(t("layouts.drag_swap"))
                .label(t("layouts.drag_swap"))
                .on_drag_payload(move |_s: &AppState| {
                    Some(rune::DragPayload::new(PaneDrag(drag_id)))
                })
                .drag_preview(move |_s: &AppState| {
                    row()
                        .px(10.0)
                        .py(6.0)
                        .gap(6.0)
                        .center_y()
                        .radius(theme::RADIUS_MD)
                        .fill(p.surface_overlay.ink())
                        .border(1.0, p.accent.ink())
                        .child(super::glyph(&icons::LAYOUT_DUAL_V, 14.0, p.accent.ink()))
                        .child(txt(drag_label.clone(), TYPE_BODY, p.text_primary.ink()))
                })
                .child(super::glyph(&icons::GRIP, 14.0, p.text_muted.ink())),
        );
    }

    if m.first_pane {
        bar = bar.child(
            super::icon_button(
                appearance,
                &icons::SIDEBAR,
                Some(t("nav.sidebar.toggle")),
                true,
                !m.sidebar_collapsed,
                |s, _| s.toggle_sidebar(),
            )
            .key("toolbar/sidebar"),
        );
    }

    // Searching never reshapes the toolbar: the search field stays in its
    // place and the breadcrumb and navigation actions remain visible.
    bar = bar
        .child(
            super::icon_button(
                appearance,
                &icons::ARROW_LEFT,
                Some(t("nav.back")),
                m.back,
                false,
                |s, _| s.back(),
            )
            .key("toolbar/back"),
        )
        .child(
            super::icon_button(
                appearance,
                &icons::ARROW_RIGHT,
                Some(t("nav.forward")),
                m.forward,
                false,
                |s, _| s.forward(),
            )
            .key("toolbar/forward"),
        )
        .child(
            super::icon_button(
                appearance,
                &icons::ARROW_UP,
                Some(t("nav.up")),
                m.up,
                false,
                |s, _| s.up(),
            )
            .key("toolbar/up"),
        )
        .child(
            super::icon_button(
                appearance,
                &icons::RELOAD,
                Some(t("nav.reload")),
                true,
                false,
                |s, _| s.reload(),
            )
            .key("toolbar/reload"),
        )
        .child(el().w(metrics::CLUSTER_GAP));
    let path = breadcrumbs::breadcrumbs(&m.path, room == Room::Minimal, appearance);
    let location = if m.path.editing.is_some() {
        path
    } else {
        row()
            .key("toolbar/location")
            .grow(1.0)
            .shrink()
            .min_w(84.0)
            .h(metrics::BREADCRUMB)
            .pl(4.0)
            .center_y()
            .radius(theme::RADIUS_XL)
            .fill(p.surface.ink())
            .child(path)
            .child(breadcrumbs::edit_target())
    };
    bar = bar.child(location);
    // The home page searches with its own field: there is no folder to filter.
    if !m.path.home_page {
        bar = bar.child(el().w(metrics::CLUSTER_GAP)).child(search_field(
            &m.search,
            m.narrow || m.split_active,
            recursive,
            room,
            appearance,
        ));
    }

    if m.split_active {
        let pane_id = m.pane_id;
        let label = t("layouts.close_pane");
        bar = bar.child(
            row()
                .key(format!("pane/{pane_id}/toolbar/close-pane"))
                .size(metrics::TOOLBAR_BUTTON, metrics::TOOLBAR_BUTTON)
                .center()
                .radius(theme::RADIUS_LG)
                .focusable(true)
                .role("button")
                .label(label.clone())
                .help(label)
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    close_overflow(s);
                    s.close_layouts();
                    tx.animated();
                    activate_layout_pane(s, Some(pane_id));
                    s.close_active_pane();
                })
                .child(super::glyph(&icons::CLOSE, 14.0, p.text_muted.ink())),
        );
    }

    if m.active {
        bar
    } else {
        bar.opacity(theme::OPACITY_INACTIVE)
    }
}

/// View mode switcher, split layout button and overflow menu, rendered on the
/// right side of the command bar.
pub(super) fn trailing_controls(
    m: &ToolbarView,
    room: Room,
    compact: bool,
    appearance: theme::Appearance,
) -> El {
    let btn_size = if compact {
        metrics::TOOLBAR_BUTTON
    } else {
        32.0
    };
    let icon_px = if compact { 16.0 } else { 17.0 };
    let mut controls = row()
        .gap(if compact { 2.0 } else { metrics::TOOLBAR_GAP })
        .center_y();

    // The home page is not a listing: nothing to switch.
    let show_switcher = !m.path.home_page && !m.narrow && !m.split_active && room == Room::Full;
    if show_switcher {
        controls = controls.child(view_switcher(m, appearance));
        let can_group = m.view == ViewMode::Icons;
        controls = controls.child(
            super::icon_button(
                appearance,
                &icons::GROUP_BY_KIND,
                Some(t("view.group_by_kind")),
                can_group,
                can_group && m.group_by_kind,
                |s, _| s.toggle_group_by_kind(),
            )
            .size(btn_size, btn_size)
            .key("toolbar/group-by-kind"),
        );
    }

    let layouts_key = if !m.split_active {
        "toolbar/layouts".to_owned()
    } else {
        format!("pane/{}/toolbar/layouts", m.pane_id)
    };
    let overflow_key = if !m.split_active {
        "toolbar/overflow".to_owned()
    } else {
        format!("pane/{}/toolbar/overflow", m.pane_id)
    };

    if m.show_split && !m.narrow && (m.split_active || room != Room::Minimal) {
        let pane_id = m.pane_id;
        controls = controls.child(
            super::icon_button(
                appearance,
                default_layout_icon(m.default_layout_action),
                None,
                true,
                m.split_active || m.layouts_open,
                |s, tx| {
                    close_overflow(s);
                    s.close_layouts();
                    tx.animated();
                    s.apply_default_layout_action();
                },
            )
            .label(t("layouts.title"))
            .size(btn_size, btn_size)
            .key(layouts_key)
            .hover_delays(std::time::Duration::from_millis(260), PICKER_GRACE)
            .on_hover_change(move |s: &mut AppState, inside, _| {
                if inside {
                    s.layouts_hover.trigger = Some(pane_id);
                    s.layouts_hover.pane = Some(pane_id);
                } else if s.layouts_hover.trigger == Some(pane_id) {
                    s.layouts_hover.trigger = None;
                }
            }),
        );
    }

    if m.first_pane && !m.narrow && room != Room::Minimal {
        controls = controls.child(
            super::icon_button(
                appearance,
                &rune_settings::GEAR,
                Some(t("app.settings")),
                true,
                false,
                |s, tx| super::shell::preferences::launch(s, tx, true),
            )
            .size(btn_size, btn_size)
            .key("toolbar/settings"),
        );
    }

    let p = appearance.palette();
    let more_fg = if m.overflow_open {
        p.accent
    } else {
        p.text_secondary
    };
    let mut more_btn = row()
        .key(overflow_key)
        .size(btn_size, btn_size)
        .center()
        .radius(theme::RADIUS_LG)
        .focusable(true)
        .role("button")
        .label(t("view.mode.menu"))
        .help(t("view.mode.menu"))
        .cursor(rune::Cursor::Pointer)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(super::glyph(&icons::MORE, icon_px, more_fg.ink()))
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.toggle_overflow();
            let first = s
                .shell
                .active_toolbar()
                .filter(|toolbar| toolbar.overflow_open)
                .and_then(|toolbar| {
                    overflow_menu_items(toolbar)
                        .iter()
                        .find_map(|item| match item {
                            OverflowItem::Action { key, .. } => Some(*key),
                            OverflowItem::Separator => None,
                        })
                });
            if let Some(key) = first {
                // The menu mounts next frame; focus its first item once it shows.
                tx.focus_when_shown(format!("overflow/{key}"), true);
            }
        });
    if m.overflow_open {
        more_btn = more_btn.fill(p.selection.ink());
    }
    if show_switcher {
        return controls;
    }
    controls.child(more_btn)
}

fn search_field(
    m: &SearchField,
    narrow: bool,
    recursive: bool,
    room: Room,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();

    let mut field = row()
        .key("toolbar/search/container")
        .focus_within_ring(1.0, -1.0, p.accent.ink())
        .h(32.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_XL)
        .fill(p.surface.ink());
    if !m.query.text.trim().is_empty() {
        field = field.border(1.0, p.accent.ink());
    }
    field = if narrow {
        field
            .grow(1.0)
            .min_w(if room == Room::Minimal { 52.0 } else { 96.0 })
    } else {
        // Preferred 360pt, but it gives way before the path does, so the
        // buttons after it stay inside the pane.
        field.w(360.0).min_w(96.0).shrink_by(100.0)
    };

    field = field.child(super::glyph(&icons::SEARCH, 15.0, p.text_muted.ink()));

    let fg = if recursive {
        p.accent
    } else {
        p.text_secondary
    };
    let recursive_toggle = row()
        .key("toolbar/search/recursive")
        .size(22.0, 22.0)
        .center()
        .radius(theme::RADIUS_SM)
        .cursor(rune::Cursor::Pointer)
        .focusable(true)
        .role("button")
        .label(t("search.recursive"))
        .help(t("search.recursive"))
        .a11y_selected(recursive)
        .focus_ring(1.0, 0.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.recursive_search = !s.recursive_search;
            // Enabling with a query already typed searches recursively at
            // once instead of leaving the local filter on screen; disabling
            // cancels the recursive search and returns to that filter.
            let query = s
                .shell
                .active_toolbar()
                .map(|bar| bar.search.query.text.clone())
                .unwrap_or_default();
            if s.recursive_search && !query.trim().is_empty() {
                s.start_search(query);
            } else {
                s.query_changed();
            }
            // Keep Enter meaning "search": hand focus back to the entry
            // instead of leaving it on this button, where Enter would
            // press the toggle again.
            tx.focus("toolbar/search", true);
        })
        .child(super::glyph(&icons::FOLDER, 14.0, fg.ink()));

    field = field.child(
        rune::text_input(&m.query, TYPE_BODY.rune())
            .key("toolbar/search")
            .grow(1.0)
            .min_w(0.0)
            .h(23.0)
            // Ink, not line box: centred line (18pt) still leaves the
            // x-height/baseline ~2pt high in the 28pt pill, so drop the
            // text 2pt inside its unchanged 23pt hit box.
            .pt(2.0)
            .single_line()
            .placeholder(t("search.placeholder"), p.text_muted.ink())
            .label(t("search.placeholder"))
            .color(p.text_primary.ink())
            .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.active_toolbar_mut()?.search.query))
            .on_input_change(|s: &mut AppState, _| s.query_changed())
            .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx| {
                if s.search.is_none() || s.search_rows().is_empty() {
                    return false;
                }
                match &ev.key {
                    rune::Key::Down | rune::Key::PageDown => {
                        if let Some(row) = crate::search_results::first_hit_row(s.search_rows())
                            && let Some(key) = s
                                .search
                                .as_mut()
                                .and_then(|search| search.set_cursor_row(row))
                        {
                            tx.focus("search/results", true);
                            tx.scroll_into_view_in("search/scroll", key);
                            return true;
                        }
                        false
                    }
                    rune::Key::Up | rune::Key::PageUp => {
                        if let Some(row) = crate::search_results::last_hit_row(s.search_rows())
                            && let Some(key) = s
                                .search
                                .as_mut()
                                .and_then(|search| search.set_cursor_row(row))
                        {
                            tx.focus("search/results", true);
                            tx.scroll_into_view_in("search/scroll", key);
                            return true;
                        }
                        false
                    }
                    rune::Key::Enter if (ev.mods.ctrl || ev.mods.cmd) && !ev.mods.alt => {
                        let hit_index = s.search.as_ref().and_then(|search| {
                            search
                                .cursor_row()
                                .or_else(|| crate::search_results::first_hit_row(&search.rows))
                                .and_then(|row| search.rows.get(row)?.hit_index())
                        });
                        if let Some(hit_index) = hit_index {
                            s.open_search_hit_in_new_tab(hit_index);
                            return true;
                        }
                        false
                    }
                    _ => false,
                }
            })
            .on_escape(|s: &mut AppState, _| s.clear_search())
            .on_submit(|s: &mut AppState, tx| {
                if s.recursive_search {
                    if let Some(bar) = s.shell.active_toolbar() {
                        s.start_search(bar.search.query.text.clone());
                    }
                } else {
                    super::shell::focus_file_view(s, tx);
                }
            }),
    );
    field = field.child(recursive_toggle);
    if m.state == SearchState::Searching {
        field = field.child(super::glyph(&icons::RELOAD, 12.0, p.accent.ink()));
    }

    if !m.query.text.is_empty() {
        field = field.child(
            row()
                .key("toolbar/search/clear")
                .size(16.0, 16.0)
                .center()
                .radius(theme::RADIUS_XS)
                .focusable(true)
                .role("button")
                .label(t("search.clear"))
                .hover_fill(p.surface_active.ink())
                .press_fill(p.surface_hover.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    s.clear_search();
                })
                .child(super::glyph(&icons::CLOSE, 10.0, p.text_muted.ink())),
        );
    }

    field
}

fn view_switcher(m: &ToolbarView, appearance: theme::Appearance) -> El {
    row()
        .key("toolbar/views")
        .h(32.0)
        .padding(2.0)
        .gap(1.0)
        // One Tab stop: Left/Right rove the modes, Space or Return picks one.
        .focus_group()
        .role("group")
        .label(t("view.mode.menu"))
        .children(
            ViewMode::ALL
                .into_iter()
                .map(|mode| view_segment(mode, m.view, appearance)),
        )
}

fn view_segment(mode: ViewMode, current: ViewMode, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let on = mode == current;
    let fg = if on { p.accent } else { p.text_secondary };
    let button = row()
        .key(format!("toolbar/view/{}", mode.key()))
        .size(30.0, 26.0)
        .a11y_selected(on)
        .center()
        .radius(theme::RADIUS_MD)
        .focusable(true)
        .role("button")
        .label(t(mode.label_key()))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .cursor(rune::Cursor::Pointer)
        .focus_ring(1.0, 0.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| s.set_view_mode(mode))
        .child(super::glyph(mode.icon(), 16.0, fg.ink()));
    button
        .hover_delays(std::time::Duration::from_millis(260), PICKER_GRACE)
        .on_hover_change(move |s: &mut AppState, inside, _| {
            let hover = &mut s.view_hover;
            if inside {
                hover.trigger = Some(mode);
            } else if hover.trigger == Some(mode) {
                hover.trigger = None;
            }
        })
}

const PICKER_GRACE: std::time::Duration = std::time::Duration::from_millis(170);
const GRID_SIZES: [(&str, u16); 5] = [("XS", 48), ("S", 64), ("M", 80), ("L", 96), ("XL", 128)];

#[derive(Default)]
pub struct ViewHover {
    trigger: Option<ViewMode>,
    pub(crate) picker: Option<ViewMode>,
}

impl ViewHover {
    pub(super) fn mode(&self) -> Option<ViewMode> {
        self.trigger.or(self.picker)
    }
}

fn default_layout_icon(action: DefaultLayoutAction) -> &'static rune::Icon {
    match action {
        DefaultLayoutAction::SplitRight | DefaultLayoutAction::DualVertical => {
            &icons::LAYOUT_DUAL_V
        }
        DefaultLayoutAction::SplitDown => &icons::LAYOUT_DUAL_H,
        DefaultLayoutAction::Single => &icons::LAYOUT_SINGLE,
        DefaultLayoutAction::ThreePanes => &icons::LAYOUT_THREE,
        DefaultLayoutAction::QuadGrid => &icons::LAYOUT_QUAD,
    }
}

fn preset_default_action(preset: LayoutPreset) -> DefaultLayoutAction {
    match preset {
        LayoutPreset::Single => DefaultLayoutAction::Single,
        LayoutPreset::DualVertical => DefaultLayoutAction::DualVertical,
        LayoutPreset::DualHorizontal => DefaultLayoutAction::SplitDown,
        LayoutPreset::ThreePanes => DefaultLayoutAction::ThreePanes,
        LayoutPreset::QuadGrid => DefaultLayoutAction::QuadGrid,
    }
}

/// Hover ownership shared across the gap between the Layouts button and its popover.
#[derive(Default)]
pub struct LayoutsHover {
    trigger: Option<u32>,
    picker: bool,
    pane: Option<u32>,
}

impl LayoutsHover {
    pub(crate) fn visible(&self) -> bool {
        self.trigger.is_some() || self.picker
    }

    /// Pane whose Layouts button owns the hover popover.
    pub(crate) fn pane(&self) -> Option<u32> {
        self.pane.filter(|_| self.visible())
    }

    pub(crate) fn clear(&mut self) {
        self.trigger = None;
        self.picker = false;
        self.pane = None;
    }
}

pub(super) fn view_picker(s: &AppState, mode: ViewMode, appearance: theme::Appearance) -> El {
    use cajonera_core::config::FileDensity;
    let p = appearance.palette();
    let choice = |selected: bool| {
        let button = row()
            .h(28.0)
            .center_y()
            .role("button")
            .focusable(true)
            .a11y_selected(selected)
            .cursor(rune::Cursor::Pointer)
            .radius(theme::RADIUS_MD)
            .focus_ring(1.0, -1.0, p.focus_ring.ink())
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
        if selected {
            button.fill(p.accent_muted.ink())
        } else {
            button
        }
    };
    let mut picker = rune::col()
        .key("toolbar/view-options")
        .w(182.0)
        .padding(7.0)
        .gap(2.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border_subtle.ink())
        .shadow(4.0, 14.0, p.shadow.ink().alpha(0.16))
        .role("group")
        .label(t(mode.label_key()))
        .hover_delays(std::time::Duration::ZERO, PICKER_GRACE)
        .on_hover_change(move |s: &mut AppState, inside, _| {
            s.view_hover.picker = inside.then_some(mode);
        })
        .anchored_fit(
            format!("toolbar/view/{}", mode.key()),
            rune::Side::Bottom,
            rune::Align::Center,
            4.0,
        )
        .child(
            row()
                .w_full()
                .h(22.0)
                .px(7.0)
                .center_y()
                .child(txt(t(mode.label_key()), TYPE_MICRO, p.text_muted.ink()).truncate()),
        );
    if mode == ViewMode::Icons {
        let size = crate::folder_views::icon_size(s);
        let nearest = GRID_SIZES
            .iter()
            .min_by_key(|(_, px)| px.abs_diff(size))
            .map(|(_, px)| *px);
        let sizes = row()
            .key("toolbar/grid-sizes")
            .w_full()
            .gap(2.0)
            .role("group")
            .label(t("settings.icon_size"))
            .children(GRID_SIZES.into_iter().map(|(label, px)| {
                let selected = nearest == Some(px);
                let ink = if selected { p.accent } else { p.text_primary };
                choice(selected)
                    .w(0.0)
                    .grow(1.0)
                    .justify_center()
                    .key(format!("toolbar/grid-size/{label}"))
                    .label(format!("{label} · {px} px"))
                    .help(format!("{px} px"))
                    .child(txt(label.to_owned(), theme::TYPE_SMALL_MEDIUM, ink.ink()))
                    .on_press(move |s: &mut AppState| {
                        s.view_hover = ViewHover::default();
                        crate::folder_views::pick_icon_size(s, px);
                        s.set_view_mode(mode);
                    })
            }));
        picker = picker
            .child(sizes)
            .child(el().w_full().h(1.0).my(4.0).fill(p.border_subtle.ink()));
    }
    if crate::folder_views::available(s) {
        use crate::folder_views::{self, FolderViewCmd};
        let current = s.workspace.active_pane().map(|pane| pane.view);
        let saved = folder_views::is_saved(s) && current == Some(mode.model());
        let ink = if saved { p.accent } else { p.text_secondary };
        let label = t("folder_view.remember_here");
        picker = picker
            .child(
                choice(saved)
                    .key("toolbar/view-remember")
                    .w_full()
                    .px(8.0)
                    .gap(10.0)
                    .label(label.clone())
                    .child(super::glyph(&icons::FOLDER_VIEW, 14.0, ink.ink()))
                    .child(txt(label, theme::TYPE_SMALL_MEDIUM, ink.ink()).truncate())
                    .on_press(move |s: &mut AppState| {
                        s.view_hover = ViewHover::default();
                        if saved {
                            folder_views::run(s, FolderViewCmd::UseNormal);
                        } else {
                            s.set_view_mode(mode);
                            folder_views::run(s, FolderViewCmd::Save);
                        }
                    }),
            )
            .child(el().w_full().h(1.0).my(4.0).fill(p.border_subtle.ink()));
    }
    picker.children(FileDensity::ALL.iter().copied().map(|density| {
        let (key, gap) = match density {
            FileDensity::Compact => ("sidebar.density.compact", 2.0),
            FileDensity::Normal => ("sidebar.density.normal", 4.0),
            FileDensity::Spacious => ("settings.file_density.spacious", 6.0),
        };
        let label = t(key);
        let selected = s.file_density == density.into();
        let ink = if selected { p.accent } else { p.text_secondary };
        let sample = rune::col()
            .gap(gap)
            .a11y_hidden()
            .children((0..3).map(|_| el().w(14.0).h(1.5).radius(0.75).fill(ink.ink())));
        choice(selected)
            .key(format!("toolbar/density/{}", density.name()))
            .w_full()
            .px(8.0)
            .gap(10.0)
            .label(label.clone())
            .child(sample)
            .child(txt(label, theme::TYPE_SMALL_MEDIUM, ink.ink()).grow(1.0))
            .on_press(move |s: &mut AppState| {
                s.view_hover = ViewHover::default();
                s.set_file_density(density);
                s.set_view_mode(mode);
            })
    }))
}

/// Width of the toolbar overflow menu, in points.
const OVERFLOW_MENU_W: f32 = 220.0;
/// Inner padding of the toolbar overflow menu surface.
const OVERFLOW_MENU_PAD: f32 = 4.0;
/// Vertical gap between rows in the toolbar overflow menu.
const OVERFLOW_MENU_GAP: f32 = 1.0;
/// Height of the separator hairline in the toolbar overflow menu.
const OVERFLOW_MENU_SEP_H: f32 = 1.0;

/// One row in the toolbar overflow menu.
#[derive(Clone)]
pub(crate) enum OverflowItem {
    Action {
        key: &'static str,
        icon: &'static rune::Icon,
        label: String,
        checked: bool,
        action: OverflowAction,
    },
    Separator,
}

/// Items of the toolbar overflow menu, shared by the in-window fallback and the
/// native floating popup.
pub(crate) fn overflow_menu_items(m: &ToolbarView) -> Vec<OverflowItem> {
    let mut items = Vec::with_capacity(14);
    // The home page lists nothing: no view modes, grouping or hidden files.
    let listing = !m.path.home_page;
    for mode in ViewMode::ALL.into_iter().filter(|_| listing) {
        items.push(OverflowItem::Action {
            key: mode.key(),
            icon: mode.icon(),
            label: t(mode.label_key()),
            checked: m.view == mode,
            action: OverflowAction::View(mode),
        });
    }
    if listing && m.view == ViewMode::Icons {
        items.push(OverflowItem::Action {
            key: "group-by-kind",
            icon: &icons::GROUP_BY_KIND,
            label: t("view.group_by_kind"),
            checked: m.group_by_kind,
            action: OverflowAction::GroupByKind,
        });
    }
    if listing {
        items.push(OverflowItem::Action {
            key: "folder-view",
            icon: &icons::FOLDER_VIEW,
            label: t("folder_view.menu"),
            checked: false,
            action: OverflowAction::FolderView,
        });
        items.push(OverflowItem::Separator);
    }
    if m.show_split {
        let label = if m.split_active {
            t("panes.close_split")
        } else {
            t("panes.split")
        };
        items.push(OverflowItem::Action {
            key: "split",
            icon: &icons::LAYOUT_DUAL_V,
            label,
            checked: m.split_active,
            action: OverflowAction::Split,
        });
        items.push(OverflowItem::Action {
            key: "layouts",
            icon: &icons::LAYOUT_QUAD,
            label: t("layouts.title"),
            checked: m.layouts_open,
            action: OverflowAction::Layouts,
        });
    }
    items.push(OverflowItem::Action {
        key: "preview",
        icon: &icons::GRID,
        label: t("preview.title"),
        checked: false,
        action: OverflowAction::Preview,
    });
    items.push(OverflowItem::Action {
        key: "history",
        icon: &icons::RELOAD,
        label: t("undo.title"),
        checked: false,
        action: OverflowAction::History,
    });
    items.push(OverflowItem::Action {
        key: "settings",
        icon: &rune_settings::GEAR,
        label: t("app.settings"),
        checked: false,
        action: OverflowAction::Settings,
    });
    items.push(OverflowItem::Action {
        key: "shortcuts",
        icon: &icons::DETAILS,
        label: t("app.shortcuts"),
        checked: false,
        action: OverflowAction::Shortcuts,
    });
    if !listing {
        return items;
    }
    let hidden = if m.show_hidden {
        t("view.hide_hidden")
    } else {
        t("view.show_hidden")
    };
    items.push(OverflowItem::Action {
        key: "hidden",
        icon: &icons::FOLDER,
        label: hidden,
        checked: m.show_hidden,
        action: OverflowAction::Hidden,
    });
    items
}

/// Natural size of the toolbar overflow menu for native popup placement.
pub(crate) fn overflow_menu_size(items: &[OverflowItem]) -> (f32, f32) {
    let mut height = OVERFLOW_MENU_PAD * 2.0 + 2.0; // padding + 1pt border top/bottom
    height += items.len().saturating_sub(1) as f32 * OVERFLOW_MENU_GAP;
    for item in items {
        height += match item {
            OverflowItem::Action { .. } => metrics::MENU_ROW,
            OverflowItem::Separator => OVERFLOW_MENU_SEP_H,
        };
    }
    (OVERFLOW_MENU_W, height.ceil())
}

/// Dispatches one toolbar overflow menu action and closes the menu.
pub(crate) fn run_overflow_action(s: &mut AppState, action: OverflowAction, tx: &mut Tx) {
    match action {
        OverflowAction::View(mode) => s.set_view_mode(mode),
        OverflowAction::GroupByKind => s.toggle_group_by_kind(),
        OverflowAction::Split => {
            tx.animated();
            s.toggle_split();
        }
        OverflowAction::Layouts => {
            tx.animated();
            s.layouts_hover.clear();
            s.shell.overlays.layouts_open = true;
            tx.focus_when_shown("layouts/preset/single", true);
        }
        // The authoritative path: flips the global flag, re-lists every
        // visible pane and reprojects the shell (toolbar checkbox included).
        OverflowAction::Hidden => s.toggle_show_hidden(),
        OverflowAction::FolderView => {
            super::shell::open_folder_view_menu(s, None, "toolbar/overflow".into(), tx);
        }
        OverflowAction::History => super::shell::undo::open(s, tx),
        OverflowAction::Settings => super::shell::preferences::launch(s, tx, true),
        OverflowAction::Shortcuts => super::shell::preferences::launch(s, tx, false),
        OverflowAction::Preview => s.shell.inspector_open = !s.shell.inspector_open,
    }
    close_overflow(s);
}

/// Shared surface for the toolbar overflow menu (in-window fallback and native popup).
pub(crate) fn overflow_menu_surface(
    items: &[OverflowItem],
    appearance: theme::Appearance,
    max_h: Option<f32>,
    row_handler: impl Fn(usize, OverflowAction, El) -> El,
) -> El {
    let p = appearance.palette();
    let check = |on: bool| {
        if on {
            txt("✓", TYPE_MICRO, p.accent.ink())
        } else {
            el().size(11.0, 14.0)
        }
    };
    let mut rows = rune::col()
        .key("overflow-menu/items")
        .gap(OVERFLOW_MENU_GAP);
    rows = match max_h {
        Some(max_h) => rows.max_h(max_h).shrink().min_h(0.0),
        None => rows.w_full().grow(1.0).min_h(0.0),
    };
    for (index, entry) in items.iter().enumerate() {
        match entry {
            OverflowItem::Separator => {
                rows = rows.child(super::hairline(p.border_subtle.ink()));
            }
            OverflowItem::Action {
                key,
                icon,
                label,
                checked,
                action,
            } => {
                let r = row()
                    .key(format!("overflow/{key}"))
                    .h(metrics::MENU_ROW)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(theme::RADIUS_SM)
                    .hover_fill(p.surface_hover.ink())
                    .press_fill(p.surface_active.ink())
                    .focus_fill(p.surface_active.ink())
                    .focus_ring(2.0, 1.0, p.focus_ring.ink())
                    .focusable(true)
                    .role("menuitem")
                    .label(label.clone())
                    .child(check(*checked))
                    .child(super::glyph(icon, 14.0, p.text_secondary.ink()))
                    .child(txt(label.clone(), TYPE_BODY, p.text_primary.ink()).truncate());
                rows = rows.child(row_handler(index, *action, r));
            }
        }
    }
    rune::col()
        .key("overflow-menu")
        .w(OVERFLOW_MENU_W)
        .padding(OVERFLOW_MENU_PAD)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("menu")
        .label(t("view.mode.menu"))
        .child(
            rows.scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_bar_styled(p.scroll_bar_style()),
        )
}

fn overflow_items_max_h(window_height: f32) -> f32 {
    let chrome = OVERFLOW_MENU_PAD * 2.0 + 2.0;
    let margin = 16.0;
    if window_height > 0.0 {
        (window_height
            - metrics::TAB_STRIP
            - metrics::TOOLBAR
            - metrics::COMMAND_BAR
            - chrome
            - margin)
            .max(120.0)
    } else {
        480.0
    }
}

/// The overflow menu (view modes, split, settings, shortcuts, hidden files).
///
/// Rendered by the shell's overlay layer when not hosted in a native popup.
pub fn overflow_menu(m: &ToolbarView, window_height: f32, appearance: theme::Appearance) -> El {
    let items = overflow_menu_items(m);
    let overflow_anchor = if !m.split_active {
        "toolbar/overflow".to_owned()
    } else {
        format!("pane/{}/toolbar/overflow", m.pane_id)
    };
    overflow_menu_surface(
        &items,
        appearance,
        Some(overflow_items_max_h(window_height)),
        |_, action, r| {
            r.on_press(move |s: &mut AppState, tx: &mut Tx| {
                run_overflow_action(s, action, tx);
            })
        },
    )
    // Closing hands focus back to the overflow button that opened it.
    .focus_return(overflow_anchor.clone())
    .modal(true, |s: &mut AppState| close_overflow(s))
    .anchored_fit(overflow_anchor, rune::Side::Bottom, rune::Align::End, 4.0)
}

fn preset_meta(
    preset: cajonera_core::session::LayoutPreset,
) -> (&'static str, &'static rune::Icon, &'static str) {
    use cajonera_core::session::LayoutPreset;
    match preset {
        LayoutPreset::Single => ("single", &icons::LAYOUT_SINGLE, "layouts.preset.single"),
        LayoutPreset::DualVertical => (
            "dual-vertical",
            &icons::LAYOUT_DUAL_V,
            "layouts.preset.dual_vertical",
        ),
        LayoutPreset::DualHorizontal => (
            "dual-horizontal",
            &icons::LAYOUT_DUAL_H,
            "layouts.preset.dual_horizontal",
        ),
        LayoutPreset::ThreePanes => ("three-panes", &icons::LAYOUT_THREE, "layouts.preset.three"),
        LayoutPreset::QuadGrid => ("quad-grid", &icons::LAYOUT_QUAD, "layouts.preset.quad"),
    }
}

/// Callback for a Layouts popover action row.
type LayoutAction = Box<dyn Fn(&mut AppState, &mut Tx)>;

/// Make the pane whose Layouts button opened a hover popover active before
/// running a pane-targeted layout action.
fn activate_layout_pane(s: &mut AppState, pane: Option<u32>) {
    if let Some(id) = pane {
        super::shell::activate_pane(s, id);
    }
}

/// The Layouts popover: per-pane split actions (right / down),
/// one-click presets (1–4 panes), and saved layouts persisted in `config.toml`.
pub fn layouts_popover(s: &AppState, appearance: theme::Appearance) -> El {
    use super::shell::keys::LayoutChord;
    use cajonera_core::SplitAxis;
    use cajonera_core::session::{LayoutPreset, MAX_PANES_PER_TAB};
    let p = appearance.palette();
    let pane_count = s.visible_panes().len();
    let can_split = pane_count < MAX_PANES_PER_TAB;
    let default_action = s.default_layout_action;
    let saved = s.saved_layouts();
    let pinned = s.shell.overlays.layouts_open;
    let active_pane_id = s.shell.active_pane().map(|pane| pane.id).unwrap_or(0);
    // A hover popover belongs to the pane whose button opened it; a pinned one
    // acts on the active pane.
    let target_pane = if pinned { None } else { s.layouts_hover.pane() };
    let anchor_pane_id = target_pane.unwrap_or(active_pane_id);
    let anchor = if s.shell.narrow {
        if pane_count < 2 {
            "toolbar/overflow".to_owned()
        } else {
            format!("pane/{anchor_pane_id}/toolbar/overflow")
        }
    } else if pane_count < 2 {
        "toolbar/layouts".to_owned()
    } else {
        format!("pane/{anchor_pane_id}/toolbar/layouts")
    };

    let mut panel = rune::col()
        .key("layouts-popover")
        .w(284.0)
        .padding(8.0)
        .gap(6.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("layouts.title"))
        .transition(rune::Transition::offset(0.0, -6.0).combined(rune::Transition::opacity()))
        .transition_motion(
            rune::Curve::tween(0.16, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.12, rune::Easing::EASE_IN),
        )
        .hover_delays(std::time::Duration::ZERO, PICKER_GRACE)
        .on_hover_change(|s: &mut AppState, inside, _| {
            s.layouts_hover.picker = inside;
        });
    if pinned {
        panel = panel
            .focus_return(anchor.clone())
            .modal(true, |s: &mut AppState| s.close_layouts());
    } else {
        panel = panel.on_escape(|s: &mut AppState, tx: &mut Tx| {
            tx.animated();
            s.close_layouts();
        });
    }
    let mut panel = panel
        .anchored_fit(anchor, rune::Side::Bottom, rune::Align::End, 4.0)
        .on_key(|s: &mut AppState, ev, tx| super::shell::keys::layout_chord(s, ev, tx));
    let hint = |chord: super::shell::keys::LayoutChord| {
        super::mono(chord.hint().to_owned(), TYPE_MICRO, p.text_muted.ink())
    };

    // Per-pane split actions (split right/down are also selectable as the button default).
    let action_row = |key: &'static str,
                      icon: &'static rune::Icon,
                      label: String,
                      enabled: bool,
                      selected: bool,
                      chord: super::shell::keys::LayoutChord,
                      on_press: LayoutAction| {
        let fg = if !enabled {
            p.text_disabled
        } else {
            p.text_primary
        };
        let icon_fg = if !enabled {
            p.text_disabled
        } else if selected {
            p.accent
        } else {
            p.text_secondary
        };
        let check = if selected {
            txt("✓", TYPE_MICRO, p.accent.ink())
        } else {
            el().size(11.0, 14.0)
        };
        let mut r = row()
            .key(key)
            .w_full()
            .h(metrics::MENU_ROW)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .focusable(enabled)
            .a11y_selected(selected)
            .role("menuitem")
            .label(label.clone())
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .child(check)
            .child(super::glyph(icon, 14.0, icon_fg.ink()))
            .child(
                txt(label, TYPE_BODY, fg.ink())
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            )
            .child(hint(chord));
        if selected {
            r = r.fill(p.selection.ink());
        }
        if !enabled {
            r = r.disabled(true);
        }
        r.on_press(on_press)
    };

    panel = panel.child(
        txt(t("layouts.split_section"), TYPE_MICRO, p.text_muted.ink())
            .px(6.0)
            .py(2.0),
    );
    let split_col = rune::col()
        .gap(1.0)
        .w_full()
        .child(action_row(
            "layouts/split-right",
            &icons::LAYOUT_DUAL_V,
            t("layouts.split_right"),
            can_split,
            default_action == DefaultLayoutAction::SplitRight,
            LayoutChord::SplitRight,
            Box::new(move |s, tx| {
                tx.animated();
                activate_layout_pane(s, target_pane);
                s.set_default_layout_action(DefaultLayoutAction::SplitRight);
                s.split_pane(SplitAxis::Horizontal);
                s.close_layouts();
            }),
        ))
        .child(action_row(
            "layouts/split-down",
            &icons::LAYOUT_DUAL_H,
            t("layouts.split_down"),
            can_split,
            default_action == DefaultLayoutAction::SplitDown,
            LayoutChord::SplitDown,
            Box::new(move |s, tx| {
                tx.animated();
                activate_layout_pane(s, target_pane);
                s.set_default_layout_action(DefaultLayoutAction::SplitDown);
                s.split_pane(SplitAxis::Vertical);
                s.close_layouts();
            }),
        ));
    panel = panel
        .child(split_col)
        .child(super::hairline(p.border_subtle.ink()));

    panel = panel.child(
        txt(t("layouts.presets"), TYPE_MICRO, p.text_muted.ink())
            .px(6.0)
            .py(2.0),
    );

    let mut presets_col = rune::col().gap(1.0).w_full();
    for preset in [
        LayoutPreset::Single,
        LayoutPreset::DualVertical,
        LayoutPreset::ThreePanes,
        LayoutPreset::QuadGrid,
    ] {
        let (key_slug, icon, label_key) = preset_meta(preset);
        let preset_action = preset_default_action(preset);
        let selected = default_action == preset_action;
        let label = t(label_key);
        let check = if selected {
            txt("✓", TYPE_MICRO, p.accent.ink())
        } else {
            el().size(11.0, 14.0)
        };
        let mut item = row()
            .key(format!("layouts/preset/{key_slug}"))
            .w_full()
            .h(metrics::MENU_ROW)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .focusable(true)
            .a11y_selected(selected)
            .role("menuitem")
            .label(label.clone())
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                tx.animated();
                activate_layout_pane(s, target_pane);
                s.set_default_layout_action(preset_action);
                s.apply_layout_preset(preset);
                s.close_layouts();
            })
            .child(check)
            .child(super::glyph(
                icon,
                14.0,
                if selected {
                    p.accent.ink()
                } else {
                    p.text_secondary.ink()
                },
            ))
            .child(
                txt(label, TYPE_BODY, p.text_primary.ink())
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            )
            .child(hint(LayoutChord::Preset(preset)));
        if selected {
            item = item.fill(p.selection.ink());
        }
        presets_col = presets_col.child(item);
    }
    panel = panel
        .child(presets_col)
        .child(super::hairline(p.border_subtle.ink()));

    panel = panel.child(
        txt(t("layouts.saved_title"), TYPE_MICRO, p.text_muted.ink())
            .px(6.0)
            .py(2.0),
    );

    let save_row = row()
        .key("layouts/save-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            row()
                .key("layouts/save-input/container")
                .grow(1.0)
                .min_w(0.0)
                .h(28.0)
                .px(8.0)
                .center_y()
                .radius(theme::RADIUS_SM)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border.ink())
                .child(
                    rune::text_input(&s.shell.overlays.layouts_name, TYPE_BODY.rune())
                        .key("layouts/save-input")
                        .grow(1.0)
                        .min_w(0.0)
                        .h(22.0)
                        .pt(2.0)
                        .single_line()
                        .color(p.text_primary.ink())
                        .placeholder(t("layouts.name_placeholder"), p.text_muted.ink())
                        .label(t("layouts.name_placeholder"))
                        .focus_ring(1.0, 1.0, p.focus_ring.ink())
                        .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.overlays.layouts_name))
                        .on_submit(|s: &mut AppState, tx| {
                            tx.animated();
                            let name = s.shell.overlays.layouts_name.text.clone();
                            s.save_current_layout(&name);
                        }),
                ),
        )
        .child(
            row()
                .key("layouts/save-btn")
                .h(28.0)
                .px(10.0)
                .center_y()
                .radius(theme::RADIUS_SM)
                .fill(p.accent.ink())
                .hover_fill(p.accent_hover.ink())
                .press_fill(p.accent_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .focusable(true)
                .role("button")
                .label(t("layouts.save"))
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    tx.animated();
                    let name = s.shell.overlays.layouts_name.text.clone();
                    s.save_current_layout(&name);
                })
                .child(txt(
                    t("layouts.save"),
                    theme::TYPE_SMALL_MEDIUM,
                    p.text_on_accent.ink(),
                )),
        );
    panel = panel.child(save_row);

    if saved.is_empty() {
        panel = panel.child(
            txt(t("layouts.empty"), theme::TYPE_SMALL, p.text_muted.ink())
                .px(6.0)
                .py(4.0),
        );
    } else {
        let mut list = rune::col().key("layouts/saved-list").w_full().gap(2.0);
        for (idx, layout) in saved.iter().enumerate() {
            let panes = layout.root.pane_count() as u32;
            let name = layout.name.clone();
            let row_el = row()
                .key(format!("layouts/saved-row/{idx}"))
                .w_full()
                .h(metrics::MENU_ROW)
                .gap(4.0)
                .center_y()
                .animate_layout()
                .frame_motion(rune::tok::motion::REFLOW)
                .transition(rune::Transition::opacity())
                .transition_motion(
                    rune::Curve::tween(0.16, rune::Easing::EASE_OUT),
                    rune::Curve::tween(0.12, rune::Easing::EASE_IN),
                )
                .child(
                    row()
                        .key(format!("layouts/saved/{idx}"))
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .px(8.0)
                        .gap(6.0)
                        .center_y()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("menuitem")
                        .label(name.clone())
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(move |s: &mut AppState, tx: &mut Tx| {
                            tx.animated();
                            activate_layout_pane(s, target_pane);
                            s.apply_saved_layout(idx, false);
                            s.close_layouts();
                        })
                        .child(
                            txt(name, TYPE_BODY, p.text_primary.ink())
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        )
                        .child(super::badge(appearance, panes, false)),
                )
                .child(
                    row()
                        .key(format!("layouts/saved/{idx}/new-tab"))
                        .size(24.0, 24.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .label(t("layouts.open_new_tab"))
                        .help(t("layouts.open_new_tab"))
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(move |s: &mut AppState, tx: &mut Tx| {
                            tx.animated();
                            activate_layout_pane(s, target_pane);
                            s.apply_saved_layout(idx, true);
                            s.close_layouts();
                        })
                        .child(super::glyph(&icons::PLUS, 12.0, p.text_secondary.ink())),
                )
                .child(
                    row()
                        .key(format!("layouts/saved/{idx}/delete"))
                        .size(24.0, 24.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .label(t("layouts.delete"))
                        .help(t("layouts.delete"))
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(move |s: &mut AppState, tx: &mut Tx| {
                            tx.animated();
                            s.delete_saved_layout(idx);
                        })
                        .child(super::glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
                );
            list = list.child(row_el);
        }
        panel = panel.child(list);
    }

    panel
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverflowAction {
    View(ViewMode),
    GroupByKind,
    FolderView,
    Split,
    Layouts,
    Preview,
    History,
    Settings,
    Shortcuts,
    Hidden,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use crate::views::shell::{ShellView, view as shell_view};
    use rune::{Cx, Env, Runtime};
    use std::cell::RefCell;

    thread_local! {
        static CARET: RefCell<Option<[f32; 4]>> = const { RefCell::new(None) };
    }

    fn capturing_view(state: &AppState, cx: &mut Cx<AppState>) -> El {
        CARET.with_borrow_mut(|c| *c = cx.caret("toolbar/search"));
        shell_view(state, &state.shell)
    }

    /// The search text (placeholder/caret line) must sit centred in its
    /// 28pt pill: caret centre within half a point of the pill centre,
    /// while the field keeps its 23pt hit box and hit-testing resolves.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn search_text_is_vertically_centred_in_its_pill() {
        std::thread::Builder::new()
            .name("search-centre".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let mut state = AppState::default();
                state.shell = ShellView::sample();
                let mut rt =
                    Runtime::new(state, capturing_view, (1180.0, 760.0), Env::new(true, 1.25));
                // The first layout settles how much of the toolbar the pane fits.
                for frame in 0..3 {
                    let _ = rt.frame(f64::from(frame) / 60.0);
                }
                rt.update(|_, tx| {
                    tx.focus("toolbar/search", true);
                });
                let _ = rt.frame(0.1);
                let _ = rt.frame(0.2);
                let container = rt
                    .presented("toolbar/search/container")
                    .expect("search container")
                    .0;
                let field = rt.presented("toolbar/search").expect("search field").0;
                let caret = CARET.with_borrow(|c| *c).expect("search caret");
                let caret_centre = caret[1] + caret[3] / 2.0;
                let pill_centre = container[1] + container[3] / 2.0;
                assert!(
                    (field[3] - 23.0).abs() < 0.5,
                    "search hit box must stay 23pt tall, got {}",
                    field[3]
                );
                assert!(
                    (caret_centre - pill_centre).abs() <= 0.5,
                    "caret centre {caret_centre} vs pill centre {pill_centre}"
                );
                let off = rt.text_offset_at("toolbar/search", field[0] + 4.0, caret_centre);
                assert!(off.is_some(), "hit-test inside search field must resolve");
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }
}
