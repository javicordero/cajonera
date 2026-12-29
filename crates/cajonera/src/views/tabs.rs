//! The window's tab strip: keyed tabs with close buttons, active state and a new-tab button.

use super::{Ink, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};
use rune::{El, Tx, el, row};

/// A tab's status mark, drawn in the slot before the close button.
///
/// The full vocabulary is kept: every state has a renderer and the app feeds the
/// ones it tracks today (`None`, `Busy`); attention and unread arrive with their
/// producers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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
#[derive(Clone, Debug, Default, Hash)]
pub struct TabView {
    /// Stable tab id; the element key is tab/<id>.
    pub id: String,
    /// Folder name of the active pane.
    pub title: String,
    /// The active pane shows the home page.
    pub home: bool,
    /// Shortest distinguishing parent path for repeated folder names.
    pub context: Option<String>,
    /// Full path shown as a tooltip.
    pub tooltip: Option<String>,
    /// Job / attention / unread mark.
    pub status: TabStatus,
    /// Whether the close button and middle click close it.
    pub closable: bool,
}

/// Only decorate the strip, never the saved tab name or its full path tooltip.
pub(crate) fn distinguish_folders(tabs: &mut [TabView]) {
    use std::{collections::HashMap, path::Path};
    let mut groups = HashMap::<&str, Vec<usize>>::new();
    for (index, tab) in tabs.iter().enumerate() {
        groups.entry(&tab.title).or_default().push(index);
    }
    let mut labels = vec![None; tabs.len()];
    for group in groups.values().filter(|group| group.len() > 1) {
        let parents: Vec<_> = group
            .iter()
            .map(|&i| {
                tabs[i]
                    .tooltip
                    .as_deref()
                    .and_then(|path| Path::new(path).parent())
                    .map(|parent| parent.components().rev().collect::<Vec<_>>())
                    .unwrap_or_default()
            })
            .collect();
        for (i, parent) in parents.iter().enumerate() {
            if parent.is_empty() {
                continue;
            }
            let depth = parents
                .iter()
                .filter(|other| *other != parent)
                .map(|other| parent.iter().zip(other).take_while(|(a, b)| a == b).count() + 1)
                .max()
                .unwrap_or(1)
                .min(parent.len());
            let suffix: std::path::PathBuf = parent[..depth].iter().rev().collect();
            let mut context = suffix.display().to_string();
            if parents.iter().filter(|other| *other == parent).count() > 1 {
                let ordinal = parents[..=i]
                    .iter()
                    .filter(|other| *other == parent)
                    .count();
                context.push_str(&format!(" · {ordinal}"));
            }
            labels[group[i]] = Some(context);
        }
    }
    for (tab, label) in tabs.iter_mut().zip(labels) {
        tab.context = label;
    }
}

/// The strip's state.
#[derive(Clone, Debug, Default, Hash)]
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

const TAB_FOOT: f32 = 8.0;

/// The tab strip, 42px tall with attached tabs and a 1px bottom hairline.
pub fn tab_strip(
    m: &TabStripView,
    appearance: theme::Appearance,
    chrome: (f32, f32, Option<bool>),
    idle: bool,
    drag_over: Option<&str>,
) -> El {
    let p = appearance.palette();
    let tabs = row()
        .key("tabs")
        .px(TAB_FOOT)
        .h_full()
        .gap(2.0)
        .center_y()
        .role("tablist")
        .label(t("app.name"))
        .children(m.tabs.iter().enumerate().map(|(i, tab)| {
            let item = tab_item(tab, i == m.active, m.narrow, appearance, m.tabs.len(), i);
            file_drag_target(item, &tab.id, drag_over == Some(tab.id.as_str()), &p)
        }));

    // The scroller sizes to its tabs (no grow): the new-tab button must
    // sit right after the last tab, with any free width left after it.
    let scroller = row()
        .key("tab-scroll")
        .shrink()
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
            super::shell::focus_new_tab(s, tx);
        },
    )
    .key("tabs/new");

    let hairline = el()
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .h(1.0)
        .fill(p.border_subtle.ink())
        .paint_order(-2)
        .a11y_hidden();

    let mut strip = row()
        .key("tab-strip")
        .w_full()
        .h(metrics::TAB_STRIP)
        .pl(chrome.0 + 8.0 - TAB_FOOT)
        .pr(chrome.1 + 8.0)
        .pt(metrics::TAB_STRIP - metrics::TAB_HEIGHT)
        .gap(2.0)
        .center_y()
        .window_drag()
        .fill(crate::theme::window_fill(p.surface).ink())
        .child(hairline)
        .child(scroller)
        .child(row().h_full().center_y().child(plus))
        .child(el().key("tabs/spacer").grow(1.0).h_full());
    strip = rune_updater::pill!(
        @label on_press,
        strip,
        t("settings.updates.update"),
        p.accent.ink(),
        idle,
        |s: &mut AppState, tx: &mut Tx| {
            if s.ops.is_empty() && rune_updater::restart() {
                tx.quit();
            }
        }
    );
    if let Some(maximized) = chrome.2 {
        strip.child(rune_settings::window_controls::<AppState>(
            p.text_primary.to_rune(),
            maximized,
        ))
    } else {
        strip
    }
}

/// The tab context menu (close, close others/right, duplicate, reopen closed).
fn open_tab_menu(
    s: &mut AppState,
    id: String,
    total: usize,
    index: usize,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    use crate::views::shell::{MenuCmd, MenuItemView, MenuView};
    let item = |key: &str, cmd: MenuCmd, enabled: bool| MenuItemView {
        enabled,
        ..MenuItemView::new(
            key,
            t(match key {
                "close" => "tabs.close",
                "close-others" => "tabs.close_others",
                "close-right" => "tabs.close_right",
                "reopen" => "tabs.reopen",
                _ => "tabs.duplicate",
            }),
        )
        .action(cmd)
        .arg(id.clone())
    };
    let reopen = MenuItemView {
        shortcut: Some("Ctrl+Alt+W".into()),
        ..item("reopen", MenuCmd::ReopenTab, s.workspace.can_reopen_tab())
    };
    let menu = MenuView {
        title: None,
        items: vec![
            item("close", MenuCmd::CloseTab, total > 1),
            item("close-others", MenuCmd::CloseOtherTabs, total > 1),
            item("close-right", MenuCmd::CloseTabsRight, index + 1 < total),
            MenuItemView::separator(),
            item("duplicate", MenuCmd::DuplicateTab, true),
            reopen,
        ],
    };
    tx.focus_when_shown("menu/close", true);
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Lets a file drag activate the tab by waiting on it. The tab takes no drop: which
/// folder it would reach is not on screen, so a release there leaves the files alone.
fn file_drag_target(item: El, id: &str, waiting: bool, p: &theme::Palette) -> El {
    let id = id.to_owned();
    let item = item
        .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
            payload
                .downcast_ref::<crate::files_drag::FileDrag>()
                .is_some()
        })
        .on_payload_hover(
            move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                crate::files_drag::hover_tab(s, &id, hover.over(), tx);
            },
        );
    if waiting {
        item.fill(p.accent_muted.ink())
            .hover_fill(p.accent_muted.ink())
            .border(1.0, p.accent.ink())
    } else {
        item
    }
}

fn tab_item(
    tab: &TabView,
    active: bool,
    narrow: bool,
    appearance: theme::Appearance,
    total: usize,
    index: usize,
) -> El {
    let p = appearance.palette();
    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let min_w = if narrow { 132.0 } else { metrics::TAB_MIN };
    let max_w = if narrow { 180.0 } else { metrics::TAB_MAX };
    let mut item = row()
        .key(format!("tab/{}", tab.id))
        .h(if active {
            metrics::TAB_HEIGHT
        } else {
            metrics::TAB_HEIGHT - 4.0
        })
        .min_w(min_w)
        .max_w(max_w)
        .shrink()
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(if active {
            theme::RADIUS_XL
        } else {
            theme::RADIUS_MD
        })
        .focusable(true)
        .role("tab")
        .label(tab.context.as_ref().map_or_else(
            || tab.title.clone(),
            |context| format!("{} · {context}", tab.title),
        ))
        .a11y_selected(active)
        .hover_group()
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
        .on_secondary_press({
            let id = tab.id.clone();
            let trigger = format!("tab/{}", tab.id);
            move |s: &mut AppState, press, tx| {
                open_tab_menu(
                    s,
                    id.clone(),
                    total,
                    index,
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            }
        });

    if !active {
        item = item
            .mb(2.0)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }

    item = item
        .child(super::glyph(
            if tab.home {
                &icons::HOME
            } else if active {
                &icons::FOLDER_SOLID
            } else {
                &icons::FOLDER
            },
            16.0,
            if active {
                p.icon_accent().ink()
            } else {
                p.text_secondary.ink()
            },
        ))
        .child({
            let title = txt(
                tab.title.clone(),
                if active { TYPE_BODY_MEDIUM } else { TYPE_BODY },
                fg.ink(),
            )
            .min_w(0.0)
            .truncate();
            if let Some(context) = &tab.context {
                rune::col()
                    .grow(1.0)
                    .min_w(0.0)
                    .justify_center()
                    .child(title.w_full())
                    .child(
                        txt(context.clone(), theme::TYPE_CAPTION, p.text_muted.ink())
                            .w_full()
                            .truncate(),
                    )
            } else {
                title.grow(1.0)
            }
        });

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
        let mut close = row()
            .key(format!("tab/{}/close", tab.id))
            .size(24.0, 24.0)
            .center()
            .radius(theme::RADIUS_SM)
            .cursor(rune::Cursor::Pointer)
            .focusable(true)
            .role("button")
            .label(t("tabs.close"))
            .help(t("tabs.close"))
            .hover_fill(if active {
                p.surface_hover.ink()
            } else {
                p.surface_active.ink()
            })
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press({
                let id = tab.id.clone();
                move |s: &mut AppState, tx: &mut Tx| {
                    s.close_tab(id.clone());
                    if let Some(next) = s.shell.active_tab().map(|tab| tab.id.clone()) {
                        tx.focus(format!("tab/{next}"), false);
                    }
                }
            })
            .child(super::glyph(
                &icons::CLOSE,
                14.0,
                if active {
                    p.text_primary.ink()
                } else {
                    p.text_secondary.ink()
                },
            ));
        if !active {
            close = close.group_opacity(0.0, 1.0);
        }
        item = item.child(close);
    }

    if active {
        let active_bg = crate::theme::window_fill(p.bg).ink();
        // Inverse corners meet the navigation surface outside the tab's hit box.
        let foot = |icon, left, right| {
            super::glyph(icon, TAB_FOOT, active_bg)
                .pin(left, None, right, Some(0.0))
                .a11y_hidden()
        };
        item = item
            .fill(active_bg)
            .child(
                el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(theme::RADIUS_XL)
                    .fill(active_bg)
                    .paint_order(-1)
                    .a11y_hidden(),
            )
            .child(foot(&icons::TAB_LEFT, Some(-TAB_FOOT), None))
            .child(foot(&icons::TAB_RIGHT, None, Some(-TAB_FOOT)));
    }

    item
}
#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn render(m: TabStripView) -> Runtime<TabStripView> {
        let mut rt = Runtime::new(
            m,
            |m: &TabStripView, _cx| {
                tab_strip(
                    m,
                    crate::theme::Appearance::Dark,
                    (0.0, 0.0, None),
                    true,
                    None,
                )
            },
            (1180.0, 760.0),
            Env::new(true, 1.0),
        );
        let _ = rt.frame(0.0);
        let _ = rt.frame(1.0 / 60.0);
        rt
    }

    fn rect_of(rt: &Runtime<TabStripView>, suffix: &str) -> [f32; 4] {
        let elements = rt.elements();
        elements
            .iter()
            .find(|e| {
                e.path.ends_with(suffix)
                    || e.key
                        .as_deref()
                        .is_some_and(|k| k == suffix || k.ends_with(suffix))
            })
            .unwrap_or_else(|| {
                let keys: Vec<&str> = elements.iter().filter_map(|e| e.key.as_deref()).collect();
                panic!("element {suffix} is mounted; keys: {keys:?}")
            })
            .target
    }

    fn assert_plus_follows_last_tab(m: TabStripView) {
        let last_id = m.tabs.last().expect("at least one tab").id.clone();
        let rt = render(m);
        let tab = rect_of(&rt, &last_id);
        let plus = rect_of(&rt, "new");
        let gap = plus[0] - (tab[0] + tab[2]);
        assert!(
            (gap - TAB_FOOT - 2.0).abs() <= 1.0,
            "plus sits {gap}px after the last tab (expected the curved foot and a 2px gap)"
        );
        assert!(
            plus[0] + plus[2] < 1180.0 - 100.0,
            "plus is not pinned to the right edge of the strip"
        );
    }

    #[test]
    fn duplicate_names_get_the_shortest_distinct_parent_suffix() {
        let mut tabs = [
            "a/src/tests",
            "b/src/tests",
            "lib/tests",
            "lib/tests",
            "a/data",
        ]
        .map(|path| TabView {
            title: path.rsplit('/').next().unwrap().into(),
            tooltip: Some(path.into()),
            ..TabView::default()
        });
        distinguish_folders(&mut tabs);
        assert_eq!(
            tabs[0].context.as_deref(),
            Some(std::path::Path::new("a").join("src").to_str().unwrap())
        );
        assert_eq!(
            tabs[1].context.as_deref(),
            Some(std::path::Path::new("b").join("src").to_str().unwrap())
        );
        assert_eq!(tabs[2].context.as_deref(), Some("lib · 1"));
        assert_eq!(tabs[3].context.as_deref(), Some("lib · 2"));
        assert!(tabs[4].context.is_none());
        distinguish_folders(&mut tabs[..1]);
        assert!(tabs[0].context.is_none());
    }

    #[test]
    fn new_tab_button_follows_the_only_tab() {
        let mut m = TabStripView::sample();
        m.tabs.truncate(1);
        m.active = 0;
        assert_plus_follows_last_tab(m);
    }

    #[test]
    fn new_tab_button_follows_the_last_of_several_tabs() {
        assert_plus_follows_last_tab(TabStripView::sample());
    }

    #[test]
    fn new_tab_button_stays_visible_when_tabs_overflow() {
        let mut m = TabStripView::sample();
        let first = m.tabs[0].clone();
        m.tabs = (0..12)
            .map(|i| TabView {
                id: format!("t{i}"),
                title: format!("tab-{i}"),
                ..first.clone()
            })
            .collect();
        m.active = 0;
        let rt = render(m);
        let scroller = rect_of(&rt, "tab-scroll");
        let plus = rect_of(&rt, "new");
        let gap = plus[0] - (scroller[0] + scroller[2]);
        assert!(
            (gap - 2.0).abs() <= 1.0,
            "plus sits {gap}px after the (clipped) scroller edge"
        );
        assert!(
            plus[0] + plus[2] <= 1180.0,
            "plus stays inside the strip when tabs overflow"
        );
    }
}
