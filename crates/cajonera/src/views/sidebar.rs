//! The sidebar: collapsible Places, Favorites, Devices and Trash sections of rows with
//! active, disabled and drop-target states, plus the device capacity hint.

use super::{Ink, badge, icons, metrics, txt};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_CAPTION, TYPE_MICRO};
use rune::{El, ScrollSpec, Tx, col, el, row};

/// The leading mark of a sidebar row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarGlyph {
    /// A generic folder.
    #[default]
    Folder,
    /// The user's home.
    Home,
    /// A mounted device.
    Drive,
    /// The trash.
    Trash,
}

impl SidebarGlyph {
    /// The icon for this kind of row.
    pub const fn icon(self) -> &'static rune::Icon {
        match self {
            Self::Folder => &icons::FOLDER,
            Self::Home => &icons::HOME,
            Self::Drive => &icons::DRIVE,
            Self::Trash => &icons::TRASH,
        }
    }
}

/// One row in the sidebar.
#[derive(Clone, Debug, Default)]
pub struct SidebarRowView {
    pub label_key: Option<&'static str>,
    /// Stable id used as the row key.
    pub id: String,
    /// Already-translated label.
    pub label: String,
    /// Leading icon.
    pub glyph: SidebarGlyph,
    /// Current location (accent bar, accent icon, selection fill).
    pub active: bool,
    /// Missing folder or unmounted device: dimmed and not pressable.
    pub disabled: bool,
    /// Extra trailing text (a shortcut, a size).
    pub detail: Option<String>,
    /// Trailing count badge.
    pub badge: Option<u32>,
    /// Highlighted as a drop target (visual only).
    pub drop_target: bool,
    /// Show the eject affordance (removable device).
    pub ejectable: bool,
}

/// A collapsible group of rows.
#[derive(Clone, Debug, Default)]
pub struct SidebarSectionView {
    /// Stable id, also the section key.
    pub id: String,
    /// Already-translated header title.
    pub title: String,
    /// Whether the rows are hidden.
    pub collapsed: bool,
    /// Rows in order.
    pub rows: Vec<SidebarRowView>,
}

/// Free / total space of the filesystem under the pointer (design §2.1).
#[derive(Clone, Copy, Debug, Default)]
pub struct CapacityHint {
    /// Free bytes.
    pub free: u64,
    /// Total bytes.
    pub total: u64,
}

/// The sidebar's state.
#[derive(Clone, Debug, Default)]
pub struct SidebarView {
    /// Sections top to bottom; the section with id "trash" is pinned at the bottom.
    pub sections: Vec<SidebarSectionView>,
    /// Width in points (0 uses the design default, 232).
    pub width: f32,
    /// Whether the sidebar is hidden.
    pub collapsed: bool,
    /// Id of the active row, when it is not stored on the row itself.
    pub active: Option<String>,
    /// Capacity of the selected device, if known.
    pub capacity: Option<CapacityHint>,
    /// Items in the trash (badge on the Trash row).
    pub trash_count: u32,
}

impl SidebarView {
    /// Width clamped to the design range.
    pub fn resolved_width(&self) -> f32 {
        if self.width > 0.0 {
            self.width.clamp(metrics::SIDEBAR_MIN, metrics::SIDEBAR_MAX)
        } else {
            metrics::SIDEBAR_WIDTH
        }
    }

    /// A representative sidebar for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        let place = |id: &str, label: String, glyph| SidebarRowView {
            id: id.into(),
            label,
            glyph,
            ..SidebarRowView::default()
        };
        let mut home = place("home", t("nav.sidebar.home"), SidebarGlyph::Home);
        home.active = true;
        let mut trash = place("trash", t("nav.sidebar.trash"), SidebarGlyph::Trash);
        trash.badge = Some(3);
        let mut unmounted = place("device-2", "2 TB HDD".into(), SidebarGlyph::Drive);
        unmounted.disabled = true;
        Self {
            sections: vec![
                SidebarSectionView {
                    id: "places".into(),
                    title: t("nav.sidebar.title"),
                    collapsed: false,
                    rows: vec![
                        home,
                        place("desktop", t("nav.sidebar.desktop"), SidebarGlyph::Folder),
                        place(
                            "documents",
                            t("nav.sidebar.documents"),
                            SidebarGlyph::Folder,
                        ),
                        place(
                            "downloads",
                            t("nav.sidebar.downloads"),
                            SidebarGlyph::Folder,
                        ),
                        place("pictures", t("nav.sidebar.pictures"), SidebarGlyph::Folder),
                        place("videos", t("nav.sidebar.videos"), SidebarGlyph::Folder),
                    ],
                },
                SidebarSectionView {
                    id: "favorites".into(),
                    title: t("nav.sidebar.favorites"),
                    collapsed: false,
                    rows: vec![place(
                        "favorite-proyectos",
                        "Proyectos".into(),
                        SidebarGlyph::Folder,
                    )],
                },
                SidebarSectionView {
                    id: "devices".into(),
                    title: t("nav.sidebar.devices"),
                    collapsed: false,
                    rows: vec![
                        SidebarRowView {
                            ejectable: true,
                            ..place("device-1", "512 GB SSD".into(), SidebarGlyph::Drive)
                        },
                        unmounted,
                        // Network locations are listed by the mount service; the row
                        // shows the catalog name until it reports a real one.
                        place("network", t("nav.sidebar.network"), SidebarGlyph::Drive),
                    ],
                },
                SidebarSectionView {
                    id: "trash".into(),
                    title: t("nav.sidebar.trash"),
                    collapsed: true,
                    rows: vec![trash],
                },
            ],
            width: metrics::SIDEBAR_WIDTH,
            collapsed: false,
            active: Some("home".into()),
            capacity: Some(CapacityHint {
                free: 128 * 1024 * 1024 * 1024,
                total: 512 * 1024 * 1024 * 1024,
            }),
            trash_count: 3,
        }
    }
}

/// The sidebar column (design §3.2). Hidden when collapsed; the shell decides.
pub fn sidebar(m: &SidebarView, appearance: theme::Appearance) -> El {
    if m.collapsed {
        return el().w(0.0);
    }
    let p = appearance.palette();
    let mut root = col()
        .key("sidebar")
        .w(m.resolved_width())
        .h_full()
        .min_h(0.0)
        .py(metrics::SIDEBAR_PADDING)
        .px(metrics::SIDEBAR_PADDING)
        .gap(metrics::CLUSTER_GAP)
        .fill(p.surface.ink())
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.ink())
        .role("navigation")
        .label(t("nav.sidebar.title"));

    root = root.child(
        col()
            .key("sidebar/sections")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(metrics::CLUSTER_GAP)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .children(
                m.sections
                    .iter()
                    .filter(|s| s.id != "trash")
                    .map(|s| section(s, m.active.as_deref(), appearance)),
            ),
    );

    if let Some(capacity) = &m.capacity {
        root = root.child(capacity_hint(capacity, appearance));
    }

    #[cfg(any(windows, target_os = "linux"))]
    {
        let trash = SidebarRowView {
            id: "trash".into(),
            label: t("nav.sidebar.trash"),
            glyph: SidebarGlyph::Trash,
            badge: (m.trash_count > 0).then_some(m.trash_count),
            ..Default::default()
        };
        root = root.child(row_view(&trash, false, appearance));
    }
    root
}

fn section(s: &SidebarSectionView, current: Option<&str>, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let header = row()
        .key(format!("sidebar/section/{}/header", s.id))
        .h(metrics::SECTION_HEADER)
        .px(metrics::SIDEBAR_PADDING)
        .gap(4.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(s.title.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let id = s.id.clone();
            move |st: &mut AppState, _: &mut Tx| st.toggle_section(&id)
        })
        .child(txt(s.title.to_uppercase(), TYPE_MICRO, p.text_muted.ink()))
        .child(el().grow(1.0))
        .child(super::glyph(
            if s.collapsed {
                &icons::CHEVRON_RIGHT
            } else {
                &icons::CHEVRON_DOWN
            },
            10.0,
            p.text_muted.ink(),
        ));

    let mut group = col()
        .key(format!("sidebar/section/{}", s.id))
        .w_full()
        .gap(1.0)
        .child(header);

    if !s.collapsed {
        group = group.children(
            s.rows
                .iter()
                .map(|r| row_view(r, current.map_or(r.active, |path| path == r.id), appearance)),
        );
    }

    group
}

fn row_view(r: &SidebarRowView, active: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let fg = if r.disabled {
        p.text_disabled
    } else {
        p.text_primary
    };
    let icon_fg = if active {
        p.accent
    } else if r.disabled {
        p.text_disabled
    } else {
        p.text_secondary
    };
    #[cfg(any(windows, target_os = "linux"))]
    let trash = r.glyph == SidebarGlyph::Trash;
    let disabled = r.disabled;
    let id = r.id.clone();

    let mut line = row()
        .key(format!("sidebar/row/{}", r.id))
        .h(metrics::SIDEBAR_ROW)
        .px(metrics::SIDEBAR_PADDING)
        .gap(metrics::SIDEBAR_PADDING)
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(!disabled)
        .role("button")
        .label(r.label.clone())
        .hover_group()
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            #[cfg(any(windows, target_os = "linux"))]
            if trash {
                super::shell::trash::open(s);
                return;
            }
            if !disabled {
                s.navigate(id.clone());
            }
        });

    if disabled {
        line = line.disabled(true).opacity(theme::OPACITY_MUTED);
    }
    if active {
        line = line.fill(p.selection.ink());
    }
    if r.drop_target {
        line = line.fill(p.accent_muted.ink()).border(1.0, p.accent.ink());
    }

    line = line.child(el().w(2.0).h(16.0).radius(1.0).fill(if active {
        p.accent.ink()
    } else {
        rune::Color {
            a: 0.0,
            ..p.surface.ink()
        }
    }));
    line = line.child(super::glyph(r.glyph.icon(), 16.0, icon_fg.ink()));
    line = line.child(
        txt(r.label.clone(), TYPE_BODY, fg.ink())
            .shrink()
            .truncate(),
    );
    line = line.child(el().grow(1.0));

    if let Some(detail) = &r.detail {
        line = line.child(txt(detail.clone(), TYPE_MICRO, p.text_muted.ink()));
    }
    if let Some(n) = r.badge {
        line = line.child(badge(appearance, n, true));
    }
    if r.ejectable {
        line = line.child(
            row()
                .size(16.0, 16.0)
                .center()
                .radius(theme::RADIUS_XS)
                .role("button")
                .label(t("nav.device.eject"))
                .help(t("nav.device.eject"))
                .hover_fill(p.surface_active.ink())
                .child(
                    super::glyph(&icons::EJECT, 12.0, p.text_muted.ink())
                        .group_color(p.text_primary.ink()),
                ),
        );
    }

    line
}

fn capacity_hint(cap: &CapacityHint, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let total = cap.total.max(1);
    let free = (cap.free as f32 / total as f32).clamp(0.0, 1.0);
    col()
        .key("sidebar/capacity")
        .w_full()
        .px(metrics::SIDEBAR_PADDING)
        .py(4.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(p.surface_active.ink())
                .child(
                    el().h_full()
                        .grow(free * 100.0)
                        .radius(2.0)
                        .fill(p.accent.ink()),
                )
                .child(el().h_full().grow((1.0 - free) * 100.0)),
        )
        .child(txt(
            i18n::t_args(
                "nav.device.capacity",
                &[
                    ("free", i18n::size(cap.free)),
                    ("total", i18n::size(cap.total)),
                ],
            ),
            TYPE_CAPTION,
            p.text_muted.ink(),
        ))
}
