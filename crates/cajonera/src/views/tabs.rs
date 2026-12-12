//! The window's tab strip: keyed tabs with close buttons, active state and a new-tab button.

use super::{Ink, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_SMALL_MEDIUM};
use rune::{El, Tx, row};

/// A tab's status mark, drawn in the slot before the close button.
///
/// The full vocabulary is kept: every state has a renderer and the app feeds the
/// ones it tracks today (`None`, `Busy`); attention and unread arrive with their
/// producers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabStatus {
    /// Nothing to report.
    #[default]
    None,
    /// A job runs in this tab.
    Busy,
    /// The tab waits on the user (a conflict, a dialog).
    Attention,
    /// Something new arrived.
    Unread,
    /// Something new failed.
    Failed,
}

/// One tab in the strip.
#[derive(Clone, Debug, Default)]
pub struct TabView {
    /// Stable tab id; the element key is tab/<id>.
    pub id: String,
    /// Folder name of the active pane.
    pub title: String,
    /// Full path shown as a tooltip.
    pub tooltip: Option<String>,
    /// Job / attention / unread mark.
    pub status: TabStatus,
    /// Whether the close button and middle click close it.
    pub closable: bool,
}

/// The strip's state.
#[derive(Clone, Debug, Default)]
pub struct TabStripView {
    /// Tabs in strip order.
    pub tabs: Vec<TabView>,
    /// Index of the active tab.
    pub active: usize,
    /// Narrow window: tabs scroll horizontally.
    pub narrow: bool,
}

impl TabStripView {
    /// The active tab, if any.
    pub fn active_tab(&self) -> Option<&TabView> {
        self.tabs.get(self.active)
    }

    /// A representative strip for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        let mut tabs = vec![
            TabView {
                id: "home".into(),
                title: t("nav.sidebar.home"),
                closable: true,
                ..TabView::default()
            },
            TabView {
                id: "documents".into(),
                title: t("nav.sidebar.documents"),
                closable: true,
                ..TabView::default()
            },
            TabView {
                id: "proyecto".into(),
                title: "proyecto".into(),
                closable: true,
                ..TabView::default()
            },
        ];
        tabs[2].status = TabStatus::Busy;
        Self {
            tabs,
            active: 2,
            narrow: false,
        }
    }
}

/// The tab strip, 36px tall with a 1px bottom border (design §3.3).
pub fn tab_strip(m: &TabStripView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let tabs = row()
        .key("tabs")
        .h_full()
        .gap(2.0)
        .center_y()
        .role("tablist")
        .label(t("app.name"))
        .children(
            m.tabs
                .iter()
                .enumerate()
                .map(|(i, tab)| tab_item(tab, i == m.active, m.narrow, appearance)),
        );

    let scroller = row()
        .key("tab-scroll")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center_y()
        .gap(2.0)
        .scroll_x()
        .child(tabs);

    let plus = super::icon_button(
        appearance,
        &icons::PLUS,
        Some(t("tabs.new")),
        true,
        false,
        |s, tx| {
            s.new_tab();
            if let Some(id) = s.shell.active_tab().map(|tab| tab.id.clone()) {
                tx.focus(format!("tab/{id}"), true);
            }
        },
    )
    .key("tabs/new");

    row()
        .key("tab-strip")
        .w_full()
        .h(metrics::TAB_STRIP)
        .px(8.0)
        .gap(2.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(scroller)
        .child(plus)
}

fn tab_item(tab: &TabView, active: bool, narrow: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let mut item = row()
        .key(format!("tab/{}", tab.id))
        .h(metrics::TAB_HEIGHT)
        .min_w(metrics::TAB_MIN)
        .max_w(if narrow { 160.0 } else { metrics::TAB_MAX })
        .shrink()
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(true)
        .role("tab")
        .label(tab.title.clone())
        .a11y_selected(active)
        .hover_group()
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let id = tab.id.clone();
            move |s: &mut AppState, _: &mut Tx| s.select_tab(id.clone())
        })
        .on_middle_press({
            let id = tab.id.clone();
            let closable = tab.closable;
            move |s: &mut AppState, _: &mut Tx| {
                if closable {
                    s.close_tab(id.clone());
                }
            }
        })
        .child(super::glyph(
            &icons::FOLDER,
            14.0,
            if active {
                p.accent.ink()
            } else {
                p.text_muted.ink()
            },
        ))
        .child(
            txt(tab.title.clone(), TYPE_SMALL_MEDIUM, fg.ink())
                .shrink()
                .truncate(),
        );

    if let Some(tooltip) = &tab.tooltip {
        item = item.help(tooltip.clone());
    }

    let mark = match tab.status {
        TabStatus::None => None,
        TabStatus::Busy => Some((p.accent, None)),
        TabStatus::Attention => Some((p.warning, Some(t("ops.progress.waiting")))),
        TabStatus::Unread => Some((p.accent, None)),
        TabStatus::Failed => Some((p.danger, Some(t("ops.error.unknown")))),
    };
    if let Some((color, help)) = mark {
        let mut dot = rune::el().size(6.0, 6.0).radius(3.0).fill(color.ink());
        if let Some(help) = help {
            dot = dot.help(help);
        }
        item = item.child(dot);
    }

    if tab.closable {
        item = item.child(
            row()
                .key(format!("tab/{}/close", tab.id))
                .size(16.0, 16.0)
                .center()
                .radius(theme::RADIUS_XS)
                .focusable(true)
                .role("button")
                .label(t("tabs.close"))
                .hover_fill(p.surface_active.ink())
                .press_fill(p.surface_hover.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .group_opacity(0.4, 1.0)
                .on_press({
                    let id = tab.id.clone();
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.close_tab(id.clone());
                        if let Some(next) = s.shell.active_tab().map(|tab| tab.id.clone()) {
                            tx.focus(format!("tab/{next}"), true);
                        }
                    }
                })
                .child(super::glyph(
                    &icons::CLOSE,
                    10.0,
                    if active {
                        p.text_secondary.ink()
                    } else {
                        p.text_muted.ink()
                    },
                )),
        );
    }

    if active {
        item = item
            .fill(p.surface_active.ink())
            .border_sides([0.0, 0.0, 2.0, 0.0], p.accent.ink());
    }

    item
}
