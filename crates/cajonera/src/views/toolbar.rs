//! The per-pane toolbar: history buttons, path bar, search entry, view switcher and
//! overflow menu, folded for narrow windows (design §2.3 and §3.3).

use super::shell::close_overflow;
use super::{Ink, breadcrumbs, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_MICRO};
use rune::{El, Tx, el, row};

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
}

impl ViewMode {
    /// Catalog key with the mode's name.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Details => "view.mode.details",
            Self::List => "view.mode.list",
            Self::Icons => "view.mode.icons",
        }
    }

    /// Stable key segment.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Details => "details",
            Self::List => "list",
            Self::Icons => "icons",
        }
    }

    /// The mode's icon.
    pub const fn icon(self) -> &'static rune::Icon {
        match self {
            Self::Details => &icons::DETAILS,
            Self::List => &icons::LIST,
            Self::Icons => &icons::GRID,
        }
    }

    /// All modes in switcher order.
    pub const ALL: [Self; 3] = [Self::Details, Self::List, Self::Icons];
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
    /// Narrow window: the view switcher folds into the overflow menu.
    pub narrow: bool,
    /// Overflow menu open.
    pub overflow_open: bool,
    /// Split view can be offered (main area wide enough).
    pub show_split: bool,
    /// The active tab currently shows two panes.
    pub split_active: bool,
    /// Whether hidden files are visible (global setting).
    pub show_hidden: bool,
}

impl ToolbarView {
    /// A representative toolbar for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        Self {
            first_pane: true,
            active: true,
            sidebar_collapsed: false,
            back: true,
            forward: false,
            up: true,
            path: breadcrumbs::BreadcrumbsView::sample(),
            search: SearchField::default(),
            view: ViewMode::Details,
            narrow: false,
            overflow_open: false,
            show_split: true,
            split_active: false,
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

/// One pane's toolbar, 44px tall (design §3.3).
pub fn toolbar(m: &ToolbarView, recursive: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut bar = row()
        .key("toolbar")
        .w_full()
        .h(metrics::TOOLBAR)
        .px(8.0)
        .gap(metrics::TOOLBAR_GAP)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .role("toolbar");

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
        .child(el().w(metrics::CLUSTER_GAP))
        .child(breadcrumbs::breadcrumbs(&m.path, appearance))
        .child(el().w(metrics::CLUSTER_GAP))
        .child(search_field(
            &m.search,
            m.narrow || m.split_active,
            recursive,
            appearance,
        ));

    if !m.narrow && !m.split_active {
        bar = bar.child(view_switcher(m, appearance));
    }

    bar = bar.child(
        super::icon_button(
            appearance,
            &icons::MORE,
            Some(t("view.mode.menu")),
            true,
            m.overflow_open,
            |s, tx| {
                s.toggle_overflow();
                if s.shell
                    .active_toolbar()
                    .is_some_and(|toolbar| toolbar.overflow_open)
                {
                    // The menu mounts next frame; focus its first item once it shows.
                    tx.focus_when_shown("overflow/details", true);
                }
            },
        )
        .key("toolbar/overflow"),
    );

    if m.active {
        bar
    } else {
        bar.opacity(theme::OPACITY_INACTIVE)
    }
}

fn search_field(
    m: &SearchField,
    narrow: bool,
    recursive: bool,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();

    let mut field = row()
        .key("toolbar/search/container")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink());
    field = if narrow {
        field.grow(1.0).min_w(96.0)
    } else {
        field.w(320.0)
    };

    field = field.child(super::glyph(&icons::SEARCH, 12.0, p.text_muted.ink()));

    field = field.child(
        row()
            .key("toolbar/search/recursive")
            .size(18.0, 18.0)
            .center()
            .radius(theme::RADIUS_XS)
            .focusable(true)
            .role("button")
            .label(t("search.recursive"))
            .help(t("search.recursive"))
            .a11y_selected(recursive)
            .hover_fill(p.surface_active.ink())
            .press_fill(p.surface_hover.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, _: &mut Tx| {
                s.recursive_search = !s.recursive_search;
                s.query_changed();
            })
            .child(super::glyph(
                &icons::FOLDER,
                11.0,
                if recursive {
                    p.accent.ink()
                } else {
                    p.text_muted.ink()
                },
            )),
    );

    field = field.child(
        rune::text_input(&m.query, TYPE_BODY.rune())
            .key("toolbar/search")
            .grow(1.0)
            .min_w(0.0)
            .h(23.0)
            .single_line()
            .placeholder(t("search.placeholder"), p.text_muted.ink())
            .label(t("search.placeholder"))
            .color(p.text_primary.ink())
            .focus_ring(1.0, 1.0, p.focus_ring.ink())
            .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.active_toolbar_mut()?.search.query))
            .on_input_change(|s: &mut AppState, _| s.query_changed())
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
    let p = appearance.palette();
    row()
        .key("toolbar/views")
        .h(26.0)
        .padding(2.0)
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink())
        // One Tab stop: Left/Right rove the three modes, Space or Return picks one.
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
    let mut seg = row()
        .key(format!("toolbar/view/{}", mode.key()))
        .size(26.0, 22.0)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(t(mode.label_key()))
        .help(t(mode.label_key()))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| s.set_view_mode(mode))
        .child(super::glyph(mode.icon(), 14.0, fg.ink()));
    if on {
        seg = seg.fill(p.surface.ink()).border(1.0, p.border.ink());
    }
    seg
}

/// The overflow menu (view modes, split, settings, shortcuts, hidden files).
///
/// Rendered by the shell's overlay layer, not inside the toolbar, so it paints above
/// the file views.
pub fn overflow_menu(m: &ToolbarView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let check = |on: bool| {
        if on {
            txt("✓", TYPE_MICRO, p.accent.ink())
        } else {
            el().size(11.0, 14.0)
        }
    };
    let item = |key: &'static str,
                icon: &'static rune::Icon,
                label: String,
                on: bool,
                action: MenuAction| {
        row()
            .key(format!("overflow/{key}"))
            .h(metrics::SIDEBAR_ROW)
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
            .on_press(move |s: &mut AppState, _: &mut Tx| {
                match action {
                    MenuAction::View(mode) => s.set_view_mode(mode),
                    MenuAction::Split => s.toggle_split(),
                    // The authoritative path: flips the global flag, re-lists every
                    // visible pane and reprojects the shell (toolbar checkbox included).
                    MenuAction::Hidden => s.toggle_show_hidden(),
                    MenuAction::Settings => super::shell::preferences::open(s, true),
                    MenuAction::Shortcuts => super::shell::preferences::open(s, false),
                    MenuAction::Preview => s.shell.inspector_open = !s.shell.inspector_open,
                }
                close_overflow(s);
            })
            .child(check(on))
            .child(super::glyph(icon, 14.0, p.text_secondary.ink()))
            .child(txt(label, TYPE_BODY, p.text_primary.ink()).truncate())
    };

    let mut menu = rune::col()
        .key("overflow-menu")
        .w(220.0)
        .padding(4.0)
        .gap(1.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("menu")
        .label(t("view.mode.menu"))
        // Closing hands focus back to the overflow button that opened it.
        .focus_return("toolbar/overflow")
        .on_escape(|s: &mut AppState, _| close_overflow(s))
        .pin(
            None,
            Some(metrics::TAB_STRIP + metrics::TOOLBAR),
            Some(8.0),
            None,
        );

    for mode in ViewMode::ALL {
        menu = menu.child(item(
            mode.key(),
            mode.icon(),
            t(mode.label_key()),
            m.view == mode,
            MenuAction::View(mode),
        ));
    }
    menu = menu.child(super::hairline(p.border_subtle.ink()));
    if m.show_split {
        let label = if m.split_active {
            t("panes.close_split")
        } else {
            t("panes.split")
        };
        menu = menu.child(item(
            "split",
            &icons::GRID,
            label,
            m.split_active,
            MenuAction::Split,
        ));
    }
    menu = menu
        .child(item(
            "preview",
            &icons::GRID,
            t("preview.title"),
            false,
            MenuAction::Preview,
        ))
        .child(item(
            "settings",
            &icons::TASK,
            t("app.settings"),
            false,
            MenuAction::Settings,
        ))
        .child(item(
            "shortcuts",
            &icons::DETAILS,
            t("app.shortcuts"),
            false,
            MenuAction::Shortcuts,
        ));
    let hidden = if m.show_hidden {
        t("view.hide_hidden")
    } else {
        t("view.show_hidden")
    };
    menu.child(item(
        "hidden",
        &icons::FOLDER,
        hidden,
        m.show_hidden,
        MenuAction::Hidden,
    ))
}

#[derive(Clone, Copy)]
enum MenuAction {
    View(ViewMode),
    Split,
    Preview,
    Settings,
    Shortcuts,
    Hidden,
}
