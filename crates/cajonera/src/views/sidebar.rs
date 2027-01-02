//! The sidebar: collapsible user-defined folder sections (including the default
//! Favorites section with a star icon), Devices, Free Up Space, and Trash.

use std::path::PathBuf;
use std::time::Instant;

use cajonera_core::config::sidebar::SidebarDensity;

use super::{Ink, icons, metrics, txt};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_CAPTION, TYPE_MICRO};
use crate::views::shell::sidebar_sections;
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

/// The leading mark of a sidebar row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarGlyph {
    /// A generic folder.
    #[default]
    Folder,
    /// A mounted device.
    Drive,
    /// A cloud storage provider or mount.
    Cloud,
    /// A network location.
    Network,
    /// Free Up Space (Smart Clean).
    Clean,
    /// The trash.
    Trash,
    /// All Bookmarks entry.
    Bookmark,
    /// A user bookmark collection.
    BookmarkCollection,
}

impl SidebarGlyph {
    /// The icon for this kind of row.
    pub const fn icon(self) -> &'static rune::Icon {
        match self {
            Self::Folder => &icons::FOLDER,
            Self::Drive => &icons::DRIVE,
            Self::Cloud => &icons::CLOUD,
            Self::Network => &rune_settings::GLOBE,
            Self::Clean => &icons::CLEAN,
            Self::Trash => &icons::TRASH,
            Self::Bookmark | Self::BookmarkCollection => &icons::BOOKMARK,
        }
    }
}

/// A decoded custom row icon (raster override winner over the drawn glyph).
#[derive(Clone)]
pub struct RowIcon(pub rune::Pixels);

impl std::fmt::Debug for RowIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RowIcon").finish_non_exhaustive()
    }
}

/// One row in the sidebar.
#[derive(Clone, Debug, Default)]
pub struct SidebarRowView {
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
    /// Full-path tooltip (Favorites and custom section rows).
    pub tooltip: Option<String>,
    /// Highlighted as a drop target (visual only).
    pub drop_target: bool,
    /// Show the eject affordance (removable device).
    pub ejectable: bool,
    /// Decoded custom icon image, when an override applies to this row.
    pub custom_icon: Option<RowIcon>,
    /// Icon override key for this row (device rows: UUID or mount point).
    pub icon_key: Option<String>,
    /// Backing device path (device rows), for mount actions.
    pub device_source: Option<PathBuf>,
    /// Optional tint for the tag glyph.
    pub tag_color: Option<String>,
    /// Optional 0.0..=1.0 used capacity ratio for device rows to render a mini progress bar.
    pub capacity_ratio: Option<f32>,
    /// Optional SMART health state for device rows (renders warning/danger dot when not `Ok`).
    pub health_status: Option<cajonera_core::mounts::smart::SmartStatus>,
    /// When `show_hidden_devices` is enabled and a device is hidden, render slightly dimmed.
    pub hidden_dimmed: bool,
}

/// A collapsible group of rows.
#[derive(Clone, Debug, Default)]
pub struct SidebarSectionView {
    /// Stable id, also the section key.
    pub id: String,
    /// Already-translated header title.
    pub title: String,
    /// Optional built-in icon identifier displayed before the title.
    pub icon: Option<String>,
    /// Decoded custom local image for the section header (wins over `icon`).
    pub custom_icon: Option<RowIcon>,
    /// Optional hex color (`#RRGGBB`) for the section header icon/accent.
    pub color: Option<String>,
    /// Whether the section is hidden from the sidebar.
    pub hidden: bool,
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

/// Temporary folder order shown while dragging pinned folders inside or across sections.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinnedDragPreview {
    /// Section view id the dragged row came from (`None` for drags from the file pane).
    pub source_section: Option<String>,
    /// Section view id currently hovered.
    pub target_section: String,
    /// Insertion boundary in the original list.
    pub slot: usize,
    /// Path strings being moved.
    pub moving_ids: Vec<String>,
    /// Temporary row id order for `target_section`.
    pub target_order: Vec<String>,
}

/// Collapsed sections that open while a drag rests on them, so their rows can be reached.
#[derive(Clone, Debug, Default)]
pub struct SectionSpring {
    /// Section view id under the drag and when it opens.
    pub pending: Option<(String, Instant)>,
    /// Sections opened by the current drag. They collapse again when it ends.
    pub opened: Vec<String>,
    /// When to collapse them, once the drag is over.
    pub closing: Option<Instant>,
    /// A drag from another application is over the sidebar.
    pub external: bool,
}

/// The sidebar's state.
#[derive(Clone, Debug)]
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
    /// Section view id currently highlighted for an external OS folder drop.
    pub drop_hover_section: Option<String>,
    pub drop_hover_tag: Option<String>,
    /// Window scale for the physical-pixel insertion marker.
    pub drop_scale: f32,
    /// Temporary order shown while dragging pinned folders.
    pub pinned_drag_preview: Option<PinnedDragPreview>,
    /// Temporary order of section view ids while dragging any section header.
    pub section_order_preview: Option<Vec<String>>,
    /// Collapsed sections opened by a drag.
    pub section_spring: SectionSpring,
    /// Optional sidebar background tint hex color (`#RRGGBB`).
    pub background_color: Option<String>,
    /// Optional default sidebar header icon/accent hex color (`#RRGGBB`).
    pub accent_color: Option<String>,
    /// Whether the fixed Clean (Free Up Space) item is visible at the bottom.
    pub show_clean: bool,
    /// Whether the fixed Trash item is visible at the bottom.
    pub show_trash: bool,
    /// Whether the "Connect to server…" shortcut is visible.
    pub show_connect_server: bool,
    /// Whether the disk capacity bar is visible at the bottom.
    pub show_capacity: bool,
    /// Whether mini capacity bars are shown inside device rows.
    pub show_device_bars: bool,
    /// Sidebar density / display mode.
    pub density: SidebarDensity,
    /// Whether hairline dividers are rendered between visible sections.
    pub show_dividers: bool,
    /// Ordered view ids shown in the top scrollable area.
    pub top_order: Vec<String>,
    /// Ordered view ids docked in the bottom fixed panel.
    pub bottom_order: Vec<String>,
}

impl Default for SidebarView {
    fn default() -> Self {
        Self {
            sections: Vec::new(),
            width: 0.0,
            collapsed: false,
            active: None,
            capacity: None,
            drop_hover_section: None,
            drop_hover_tag: None,
            drop_scale: 1.0,
            pinned_drag_preview: None,
            section_order_preview: None,
            section_spring: SectionSpring::default(),
            background_color: None,
            accent_color: None,
            show_clean: true,
            show_trash: true,
            show_connect_server: true,
            show_capacity: true,
            show_device_bars: true,
            density: SidebarDensity::Normal,
            show_dividers: false,
            top_order: Vec::new(),
            bottom_order: vec!["clean".into(), "trash".into()],
        }
    }
}

impl SidebarView {
    /// Width clamped to the design range (or fixed rail width in IconsOnly mode).
    pub fn resolved_width(&self) -> f32 {
        if self.density == SidebarDensity::IconsOnly {
            return metrics::SIDEBAR_ICON_RAIL;
        }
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
        let trash = place("trash", t("nav.sidebar.trash"), SidebarGlyph::Trash);
        let mut unmounted = place("device-2", "2 TB HDD".into(), SidebarGlyph::Drive);
        unmounted.disabled = true;
        Self {
            sections: vec![
                SidebarSectionView {
                    id: "custom:favorites".into(),
                    title: t("nav.sidebar.favorites"),
                    icon: Some("star".into()),
                    custom_icon: None,
                    color: None,
                    hidden: false,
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
                    icon: Some("drive".into()),
                    custom_icon: None,
                    color: None,
                    hidden: false,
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
                    icon: None,
                    custom_icon: None,
                    color: None,
                    hidden: false,
                    collapsed: true,
                    rows: vec![trash],
                },
            ],
            width: metrics::SIDEBAR_WIDTH,
            collapsed: false,
            active: Some("favorite-proyectos".into()),
            capacity: Some(CapacityHint {
                free: 128 * 1024 * 1024 * 1024,
                total: 512 * 1024 * 1024 * 1024,
            }),
            drop_hover_section: None,
            drop_hover_tag: None,
            drop_scale: 1.0,
            pinned_drag_preview: None,
            section_order_preview: None,
            section_spring: SectionSpring::default(),
            background_color: None,
            accent_color: None,
            ..Self::default()
        }
    }
}

/// Ordered list of visible sections to render, applying any active section header drag preview.
fn ordered_sections(m: &SidebarView) -> Vec<&SidebarSectionView> {
    let base: Vec<&SidebarSectionView> = m
        .sections
        .iter()
        .filter(|s| s.id != "trash" && !s.hidden)
        .collect();
    let Some(preview) = &m.section_order_preview else {
        return base;
    };
    let mut out = Vec::with_capacity(base.len());
    for vid in preview {
        if let Some(sec) = base.iter().copied().find(|s| &s.id == vid) {
            out.push(sec);
        }
    }
    for sec in &base {
        if !out.iter().any(|e| e.id == sec.id) {
            out.push(sec);
        }
    }
    out
}

/// The sidebar column (design §3.2). Hidden when collapsed; the shell decides.
pub fn sidebar(s: &AppState, m: &SidebarView, appearance: theme::Appearance) -> El {
    if m.collapsed {
        return el().w(0.0);
    }
    let p = appearance.palette();
    let default_surface = if appearance.is_dark() {
        p.surface
    } else {
        p.bg
    };
    let base_surface = match m
        .background_color
        .as_deref()
        .and_then(theme::Color::parse_hex)
    {
        Some(tint) => default_surface.mix(tint, 0.14),
        None => default_surface,
    };
    let sidebar_accent = m.accent_color.as_deref().and_then(theme::Color::parse_hex);

    let density = m.density;
    let icons_only = density == SidebarDensity::IconsOnly;
    let cluster_gap = match density {
        SidebarDensity::Normal => metrics::CLUSTER_GAP + 3.0,
        SidebarDensity::Compact => 4.0,
        SidebarDensity::IconsOnly => 4.0,
    };
    let cluster_gap = super::sizing::px(super::sizing::Sections, cluster_gap);
    let header_h = match density {
        SidebarDensity::Normal => metrics::SECTION_HEADER,
        SidebarDensity::Compact => metrics::SECTION_HEADER_COMPACT,
        SidebarDensity::IconsOnly => 16.0,
    };
    let row_h = match density {
        SidebarDensity::Normal => metrics::SIDEBAR_ROW,
        SidebarDensity::Compact => metrics::SIDEBAR_ROW_COMPACT,
        SidebarDensity::IconsOnly => metrics::SIDEBAR_ROW,
    };
    let row_h = super::sizing::px(super::sizing::Side, row_h);
    let header_h = header_h.min(row_h.max(16.));

    let pad_x = if icons_only {
        4.0
    } else {
        metrics::SIDEBAR_PADDING
    };

    let mut root = col()
        .key("sidebar")
        .w(m.resolved_width())
        .h_full()
        .min_h(0.0)
        .py(metrics::SIDEBAR_PADDING)
        .px(pad_x)
        .gap(cluster_gap)
        .fill(crate::theme::window_fill(base_surface).ink())
        .role("navigation")
        .label(t("nav.sidebar.label"))
        .on_drop_hover_within(|st: &mut AppState, over: bool, tx: &mut Tx| {
            st.shell.sidebar.section_spring.external = over;
            tx.request_poll();
        });

    let ordered = ordered_sections(m);
    let bottom_ids: &[String] = &m.bottom_order;
    let is_bottom = |id: &str| bottom_ids.iter().any(|b| b == id);

    // Build top items: respect `top_order` when populated, falling back to `ordered` sections.
    let mut top_ids: Vec<String> = if m.top_order.is_empty() {
        ordered
            .iter()
            .filter(|sec| !is_bottom(&sec.id))
            .map(|sec| sec.id.clone())
            .collect()
    } else {
        m.top_order
            .iter()
            .filter(|id| !is_bottom(id))
            .cloned()
            .collect()
    };
    for sec in &ordered {
        if !is_bottom(&sec.id) && !top_ids.iter().any(|id| id == &sec.id) {
            top_ids.push(sec.id.clone());
        }
    }
    if let Some(preview) = &m.section_order_preview {
        let mut reordered = Vec::with_capacity(top_ids.len());
        for vid in preview {
            if top_ids.iter().any(|id| id == vid) && !reordered.contains(vid) {
                reordered.push(vid.clone());
            }
        }
        for vid in top_ids {
            if !reordered.contains(&vid) {
                reordered.push(vid);
            }
        }
        top_ids = reordered;
    }

    let has_custom = ordered
        .iter()
        .any(|sec| sidebar_sections::is_custom_id(&sec.id));

    let make_utility_row = |vid: &str| -> Option<El> {
        match vid {
            "connect_server" if m.show_connect_server => {
                let mut connect_btn = row()
                    .key("sidebar/connect-server")
                    .w_full()
                    .h(26.0)
                    .px(metrics::SIDEBAR_PADDING)
                    .gap(8.0)
                    .center_y()
                    .radius(theme::RADIUS_SM)
                    .hover_fill(p.surface_hover.ink())
                    .on_press(|st: &mut AppState, tx: &mut Tx| {
                        super::shell::network_connect::open(st, tx);
                    })
                    .on_drag_payload(|_: &AppState| {
                        Some(rune::DragPayload::new(sidebar_sections::SectionDrag(
                            "connect_server".into(),
                        )))
                    })
                    .on_secondary_press(|st: &mut AppState, press, tx| {
                        sidebar_sections::open_utility_menu(
                            st,
                            "connect_server".into(),
                            (press.x, press.y),
                            "sidebar/connect-server".into(),
                            tx,
                        );
                    });
                if icons_only {
                    connect_btn = connect_btn.center().child(
                        super::glyph(SidebarGlyph::Network.icon(), 13.0, p.text_muted.ink())
                            .group_color(p.text_primary.ink()),
                    );
                } else {
                    connect_btn = connect_btn
                        .child(
                            row().size(16.0, 16.0).center().child(
                                super::glyph(
                                    SidebarGlyph::Network.icon(),
                                    12.0,
                                    p.text_muted.ink(),
                                )
                                .group_color(p.text_primary.ink()),
                            ),
                        )
                        .child(
                            txt(
                                t("network.connect.action"),
                                TYPE_CAPTION,
                                p.text_muted.ink(),
                            )
                            .group_color(p.text_primary.ink()),
                        );
                }
                Some(connect_btn)
            }
            "clean" if m.show_clean => {
                let clean = SidebarRowView {
                    id: "clean".into(),
                    label: t("nav.sidebar.clean"),
                    glyph: SidebarGlyph::Clean,
                    active: s.clean.open,
                    ..Default::default()
                };
                Some(
                    row_view(
                        s,
                        &clean,
                        s.clean.open,
                        appearance,
                        "tools",
                        density,
                        m.show_device_bars,
                        row_h,
                        TrailingColumns::default(),
                    )
                    .on_drag_payload(|_: &AppState| {
                        Some(rune::DragPayload::new(sidebar_sections::SectionDrag(
                            "clean".into(),
                        )))
                    })
                    .on_secondary_press(|st: &mut AppState, press, tx| {
                        sidebar_sections::open_utility_menu(
                            st,
                            "clean".into(),
                            (press.x, press.y),
                            "sidebar/row/clean".into(),
                            tx,
                        );
                    }),
                )
            }
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            "trash" if m.show_trash => {
                #[cfg(target_os = "macos")]
                let active = false;
                #[cfg(not(target_os = "macos"))]
                let active = s.trash.open;
                let trash = SidebarRowView {
                    id: "trash".into(),
                    label: t("nav.sidebar.trash"),
                    glyph: SidebarGlyph::Trash,
                    ..Default::default()
                };
                Some(
                    row_view(
                        s,
                        &trash,
                        active,
                        appearance,
                        "trash",
                        density,
                        m.show_device_bars,
                        row_h,
                        TrailingColumns::default(),
                    )
                    .on_drag_payload(|_: &AppState| {
                        Some(rune::DragPayload::new(sidebar_sections::SectionDrag(
                            "trash".into(),
                        )))
                    })
                    .on_secondary_press(|st: &mut AppState, press, tx| {
                        sidebar_sections::open_utility_menu(
                            st,
                            "trash".into(),
                            (press.x, press.y),
                            "sidebar/row/trash".into(),
                            tx,
                        );
                    }),
                )
            }
            _ => None,
        }
    };

    let mut list = col()
        .key("sidebar/sections")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(cluster_gap)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_secondary_press(|st: &mut AppState, press, tx| {
            sidebar_sections::open_new_section_menu(st, (press.x, press.y), "sidebar".into(), tx);
        })
        .accepts_payload(|_st: &AppState, payload: &rune::DragPayload| {
            payload
                .downcast_ref::<sidebar_sections::SectionDrag>()
                .is_some()
        })
        .on_payload_drop(
            |st: &mut AppState, payload: &rune::DragPayload, _: rune::PointerEvent, tx: &mut Tx| {
                if let Some(drag) = payload.downcast_ref::<sidebar_sections::SectionDrag>() {
                    if st
                        .config
                        .as_ref()
                        .is_some_and(|f| f.config().sidebar.is_bottom_docked(&drag.0))
                    {
                        sidebar_sections::move_to_top(st, &drag.0);
                    } else {
                        sidebar_sections::persist_section_order_preview(st);
                    }
                    tx.animated();
                }
            },
        );
    if !has_custom {
        let mut new_btn = row()
            .key("sidebar/new-section")
            .w_full()
            .h(header_h)
            .px(if icons_only {
                0.0
            } else {
                metrics::SIDEBAR_PADDING
            })
            .gap(if density == SidebarDensity::Compact {
                6.0
            } else {
                metrics::SIDEBAR_PADDING
            })
            .center_y()
            .radius(theme::RADIUS_SM)
            .hover_group()
            .focusable(true)
            .role("button")
            .label(t("sidebar.new_section"))
            .help(t("sidebar.new_section"))
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .cursor(rune::Cursor::Pointer)
            .on_press(|st: &mut AppState, tx: &mut Tx| {
                sidebar_sections::open_new_section_dialog(st, tx);
            });
        if icons_only {
            new_btn = new_btn.center().child(
                super::glyph(&icons::PLUS, 12.0, p.text_muted.ink())
                    .group_color(p.text_primary.ink()),
            );
        } else {
            new_btn = new_btn
                .child(
                    row().size(16.0, 16.0).center().child(
                        super::glyph(&icons::PLUS, 11.0, p.text_muted.ink())
                            .group_color(p.text_primary.ink()),
                    ),
                )
                .child(
                    txt(
                        t("sidebar.new_section").trim_end_matches('…').to_owned(),
                        TYPE_CAPTION,
                        p.text_muted.ink(),
                    )
                    .group_color(p.text_primary.ink()),
                );
        }
        list = list.child(new_btn);
    }

    let mut rendered_top = 0usize;
    for vid in &top_ids {
        let item_el = if let Some(util) = make_utility_row(vid) {
            Some(util)
        } else {
            ordered
                .iter()
                .copied()
                .find(|sec| &sec.id == vid)
                .map(|sec| {
                    let drop_hover = m.drop_hover_section.as_deref() == Some(sec.id.as_str());
                    let show_add = has_custom && rendered_top == 0;
                    section(
                        s,
                        sec,
                        m.active.as_deref(),
                        appearance,
                        sidebar_accent,
                        drop_hover,
                        show_add,
                        density,
                        m.show_device_bars,
                        header_h,
                        row_h,
                    )
                })
        };
        if let Some(child) = item_el {
            if m.show_dividers && rendered_top > 0 {
                list = list.child(
                    row()
                        .w_full()
                        .px(if icons_only {
                            4.0
                        } else {
                            metrics::SIDEBAR_PADDING
                        })
                        .py(2.0)
                        .child(el().w_full().h(1.0).fill(p.border_subtle.ink())),
                );
            }
            list = list.child(child);
            rendered_top += 1;
        }
    }

    root = root.child(list.scroll_bar_styled(p.scroll_bar_style()));

    // Bottom fixed panel: capacity bar + any bottom-docked sections or utilities.
    let mut bottom_children: Vec<El> = Vec::new();
    if m.show_capacity
        && !icons_only
        && let Some(capacity) = &m.capacity
    {
        bottom_children.push(capacity_hint(capacity, appearance));
    }
    for vid in bottom_ids {
        if let Some(util) = make_utility_row(vid) {
            bottom_children.push(util);
        } else if let Some(sec) = ordered.iter().copied().find(|sec| &sec.id == vid) {
            let drop_hover = m.drop_hover_section.as_deref() == Some(sec.id.as_str());
            bottom_children.push(section(
                s,
                sec,
                m.active.as_deref(),
                appearance,
                sidebar_accent,
                drop_hover,
                false,
                density,
                m.show_device_bars,
                header_h,
                row_h,
            ));
        }
    }
    if !bottom_children.is_empty() {
        let mut bottom_panel = col()
            .key("sidebar/bottom")
            .w_full()
            .gap(2.0)
            .accepts_payload(|_st: &AppState, payload: &rune::DragPayload| {
                payload
                    .downcast_ref::<sidebar_sections::SectionDrag>()
                    .is_some()
            })
            .on_payload_drop(
                |st: &mut AppState,
                 payload: &rune::DragPayload,
                 _: rune::PointerEvent,
                 tx: &mut Tx| {
                    if let Some(drag) = payload.downcast_ref::<sidebar_sections::SectionDrag>() {
                        sidebar_sections::move_to_bottom(st, &drag.0);
                        tx.animated();
                    }
                },
            );
        if m.show_dividers {
            bottom_panel = bottom_panel.child(
                row()
                    .w_full()
                    .px(if icons_only {
                        4.0
                    } else {
                        metrics::SIDEBAR_PADDING
                    })
                    .py(2.0)
                    .child(el().w_full().h(1.0).fill(p.border_subtle.ink())),
            );
        }
        bottom_panel = bottom_panel.children(bottom_children);
        root = root.child(bottom_panel);
    }
    root
}

fn dragged_folder(s: &AppState, path: &std::path::Path) -> bool {
    s.entry_kind(path)
        .map_or_else(|| path.is_dir(), |kind| kind.is_dir())
}

// Round one edge only. Rounding both edges of a two-point rectangle
// independently alternates between two and three pixels at 125% scale.
fn marker_geometry(edge: f32, scale: f32) -> (f32, f32) {
    (((edge * scale).round() - 2.0) / scale, 2.0 / scale)
}

fn folder_slot(y: f32, header: f32, row: f32) -> usize {
    ((y - header + row * 0.5) / (row + 1.0)) as usize
}

fn preview_folder_drop(
    s: &mut AppState,
    payload: &rune::DragPayload,
    target: &str,
    y: f32,
    header: f32,
    row: f32,
) -> bool {
    let slot = folder_slot(y, header, row);
    if s.shell
        .sidebar
        .pinned_drag_preview
        .as_ref()
        .is_some_and(|p| p.target_section == target && p.slot == slot)
    {
        return false;
    }
    let (source, paths) =
        if let Some(drag) = payload.downcast_ref::<sidebar_sections::SectionFolderDrag>() {
            (
                Some(sidebar_sections::view_id(&drag.section_id)),
                vec![drag.path.clone()],
            )
        } else if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
            (
                None,
                drag.sources
                    .iter()
                    .filter(|p| dragged_folder(s, p))
                    .cloned()
                    .collect(),
            )
        } else if let Some(folder) = super::tabs::dragged_tab_folder(s, payload) {
            (None, vec![folder])
        } else if let Some(drag) = payload.downcast_ref::<super::breadcrumbs::SegmentDrag>() {
            (None, vec![drag.0.clone()])
        } else {
            return false;
        };
    sidebar_sections::update_folder_preview(s, target, source, paths, slot)
}

#[allow(clippy::too_many_arguments)]
fn section(
    s: &AppState,
    sec: &SidebarSectionView,
    current: Option<&str>,
    appearance: theme::Appearance,
    sidebar_accent: Option<theme::Color>,
    drop_hover: bool,
    show_add: bool,
    density: SidebarDensity,
    show_device_bars: bool,
    header_h: f32,
    row_h: f32,
) -> El {
    let icons_only = density == SidebarDensity::IconsOnly;
    let p = appearance.palette();
    let custom_raw = sidebar_sections::raw_id(&sec.id).map(str::to_owned);
    let in_custom = custom_raw.is_some();
    let collapsed = sec.collapsed;
    let icon_color = sec
        .color
        .as_deref()
        .and_then(theme::Color::parse_hex)
        .or(sidebar_accent)
        .unwrap_or(p.accent);

    let drag_view_id = sec.id.clone();
    let menu_view_id = sec.id.clone();
    let trigger = format!("sidebar/section/{}/header", sec.id);
    let label = sec.title.clone();
    let preview_icon = sidebar_sections::resolve_icon(sec.icon.as_deref());
    let preview_custom = sec.custom_icon.clone();

    let mut header = row()
        .key(trigger.clone())
        .h(header_h)
        .px(if icons_only {
            0.0
        } else {
            metrics::SIDEBAR_PADDING
        })
        .gap(if density == SidebarDensity::Compact {
            6.0
        } else {
            metrics::SIDEBAR_PADDING
        })
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(sec.title.clone())
        .help(sec.title.clone())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let id = sec.id.clone();
            move |st: &mut AppState, _: &mut Tx| st.toggle_section(&id)
        })
        .on_drag_payload(move |_s: &AppState| {
            Some(rune::DragPayload::new(sidebar_sections::SectionDrag(
                drag_view_id.clone(),
            )))
        })
        .drag_preview(move |_s: &AppState| {
            let mut pill = row()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .radius(theme::RADIUS_MD)
                .fill(p.surface_active.ink());
            if let Some(RowIcon(pixels)) = &preview_custom {
                pill = pill.child(
                    el().size(12.0, 12.0)
                        .radius(2.5)
                        .pixels_fit(pixels, rune::SurfaceFit::Fit),
                );
            } else if let Some(icon) = preview_icon {
                pill = pill.child(super::glyph(icon, 12.0, icon_color.ink()));
            }
            pill.child(txt(label.clone(), TYPE_MICRO, p.text_primary.ink()))
        })
        .on_payload_drag_end(|st: &mut AppState, _outcome, tx: &mut Tx| {
            st.shell.sidebar.section_order_preview = None;
            tx.animated();
        })
        .on_secondary_press(move |st: &mut AppState, press, tx| {
            sidebar_sections::open_section_header_menu(
                st,
                menu_view_id.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    if s.shell.sidebar.pinned_drag_preview.is_none() {
        header = header
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.surface_active.ink());
    }
    if icons_only {
        header = header.center();
        if let Some(RowIcon(pixels)) = &sec.custom_icon {
            header = header.child(
                el().size(14.0, 14.0)
                    .radius(3.0)
                    .pixels_fit(pixels, rune::SurfaceFit::Fit),
            );
        } else if let Some(icon) = sidebar_sections::resolve_icon(sec.icon.as_deref()) {
            header = header.child(super::glyph(icon, 12.0, icon_color.ink()));
        } else {
            header = header.child(el().w(14.0).h(1.0).fill(p.border_subtle.ink()));
        }
    } else {
        if let Some(RowIcon(pixels)) = &sec.custom_icon {
            header = header.child(
                el().size(16.0, 16.0)
                    .radius(3.0)
                    .pixels_fit(pixels, rune::SurfaceFit::Fit),
            );
        } else if let Some(icon) = sidebar_sections::resolve_icon(sec.icon.as_deref()) {
            header = header.child(super::glyph(icon, 16.0, icon_color.ink()));
        } else {
            header = header.child(el().w(16.0).h(16.0));
        }
        header = header
            .child(txt(
                sec.title.clone(),
                theme::TYPE_BODY_MEDIUM,
                p.text_secondary.ink(),
            ))
            .child(el().grow(1.0));

        if show_add {
            header = header.child(
                row()
                    .key("sidebar/new-section")
                    .size(20.0, 20.0)
                    .center()
                    .radius(theme::RADIUS_XS)
                    .hover_group()
                    .focusable(true)
                    .role("button")
                    .label(t("sidebar.new_section"))
                    .help(t("sidebar.new_section"))
                    .hover_fill(p.surface_active.ink())
                    .focus_ring(2.0, 1.0, p.focus_ring.ink())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|st: &mut AppState, tx: &mut Tx| {
                        sidebar_sections::open_new_section_dialog(st, tx);
                    })
                    .child(
                        super::glyph(&icons::PLUS, 12.0, p.text_muted.ink())
                            .group_color(p.text_primary.ink()),
                    ),
            );
        }

        header = header.child(super::glyph(
            if sec.collapsed {
                &icons::CHEVRON_RIGHT
            } else {
                &icons::CHEVRON_DOWN
            },
            12.0,
            p.text_muted.ink(),
        ));
    }

    let mut group = col()
        .key(format!("sidebar/section/{}", sec.id))
        .w_full()
        .gap(1.0)
        .radius(theme::RADIUS_MD)
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .child(header);
    if in_custom && drop_hover && s.shell.sidebar.pinned_drag_preview.is_none() {
        group = group.fill(p.accent_muted.ink());
    }
    if let Some(raw) = custom_raw {
        let drop_raw = raw.clone();
        let hover_sec_id = sec.id.clone();
        let payload_target_id = sec.id.clone();
        group = group
            // External OS drops (from another app) and in-app payload drags
            // (a folder row, a tab or a path segment of Cajonera) both pin folders
            // here; Rune routes them through separate handler sets.
            .accepts_drag(|_: &AppState, paths: &[PathBuf]| paths.iter().any(|path| path.is_dir()))
            .on_drop_hover(move |st: &mut AppState, over: bool, tx: &mut Tx| {
                sidebar_sections::spring_hover(st, &hover_sec_id, over, tx);
                if over {
                    st.shell.sidebar.drop_hover_section = Some(hover_sec_id.clone());
                } else if st.shell.sidebar.drop_hover_section.as_deref()
                    == Some(hover_sec_id.as_str())
                {
                    st.shell.sidebar.drop_hover_section = None;
                }
            })
            .on_drop_files(move |st: &mut AppState, files: &[PathBuf], _tx: &mut Tx| {
                sidebar_sections::add_folders(st, &drop_raw, files);
                st.shell.sidebar.drop_hover_section = None;
            })
            .accepts_payload(move |st: &AppState, payload: &rune::DragPayload| {
                payload
                    .downcast_ref::<sidebar_sections::SectionDrag>()
                    .is_some()
                    || payload
                        .downcast_ref::<sidebar_sections::SectionFolderDrag>()
                        .is_some()
                    || payload
                        .downcast_ref::<crate::files_drag::FileDrag>()
                        // Files go to a row, which a collapsed section has to show first.
                        .is_some_and(|d| {
                            collapsed || d.sources.iter().any(|p| dragged_folder(st, p))
                        })
                    || super::tabs::dragged_tab_folder(st, payload).is_some()
                    || payload
                        .downcast_ref::<super::breadcrumbs::SegmentDrag>()
                        .is_some()
            })
            .on_payload_hover({
                let payload_target_id = payload_target_id.clone();
                move |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if hover.left() {
                        sidebar_sections::spring_hover(st, &payload_target_id, false, tx);
                        if st
                            .shell
                            .sidebar
                            .pinned_drag_preview
                            .as_ref()
                            .is_some_and(|p| p.target_section == payload_target_id)
                        {
                            st.shell.sidebar.pinned_drag_preview = None;
                        }
                        if st.shell.sidebar.drop_hover_section.as_deref()
                            == Some(payload_target_id.as_str())
                        {
                            st.shell.sidebar.drop_hover_section = None;
                        }
                        st.windows.set_drag_pin(None);
                        tx.animated();
                        return;
                    }
                    if let Some(drag) = hover.downcast_ref::<sidebar_sections::SectionDrag>() {
                        if sidebar_sections::update_section_order_preview(
                            st,
                            &drag.0,
                            &payload_target_id,
                        ) {
                            tx.animated();
                        }
                        return;
                    }
                    sidebar_sections::spring_hover(st, &payload_target_id, true, tx);
                    if let Some(point) = hover.point()
                        && preview_folder_drop(
                            st,
                            hover.payload(),
                            &payload_target_id,
                            point.y,
                            header_h,
                            row_h,
                        )
                    {
                        st.shell.sidebar.drop_scale = tx.scale();
                        st.shell.sidebar.drop_hover_section = Some(payload_target_id.clone());
                        let title = sidebar_sections::drop_section_title(st);
                        st.windows.set_drag_pin(title.map(str::to_owned));
                        tx.animated();
                    }
                }
            })
            .on_payload_drop(
                move |st: &mut AppState,
                      payload: &rune::DragPayload,
                      point: rune::PointerEvent,
                      tx: &mut Tx| {
                    if payload
                        .downcast_ref::<sidebar_sections::SectionDrag>()
                        .is_some()
                    {
                        sidebar_sections::persist_section_order_preview(st);
                        tx.animated();
                        return;
                    }
                    // Use the same row midpoint on release as on hover.
                    preview_folder_drop(st, payload, &payload_target_id, point.y, header_h, row_h);
                    if st
                        .shell
                        .sidebar
                        .pinned_drag_preview
                        .as_ref()
                        .is_some_and(|p| p.target_section == payload_target_id)
                    {
                        sidebar_sections::persist_folder_preview(st);
                    }
                    tx.animated();
                },
            );
    } else {
        let payload_target_id = sec.id.clone();
        // The rows of the Tags section take files too.
        let springs = collapsed && sec.id == cajonera_core::config::sidebar::TAGS_SECTION_ID;
        group = group
            .accepts_payload(move |_st: &AppState, payload: &rune::DragPayload| {
                payload
                    .downcast_ref::<sidebar_sections::SectionDrag>()
                    .is_some()
                    || (springs
                        && payload
                            .downcast_ref::<crate::files_drag::FileDrag>()
                            .is_some())
            })
            .on_payload_hover(
                move |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if hover.left() {
                        sidebar_sections::spring_hover(st, &payload_target_id, false, tx);
                        return;
                    }
                    if let Some(drag) = hover.downcast_ref::<sidebar_sections::SectionDrag>() {
                        if sidebar_sections::update_section_order_preview(
                            st,
                            &drag.0,
                            &payload_target_id,
                        ) {
                            tx.animated();
                        }
                        return;
                    }
                    sidebar_sections::spring_hover(st, &payload_target_id, true, tx);
                },
            )
            .on_payload_drop(
                move |st: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    if payload
                        .downcast_ref::<sidebar_sections::SectionDrag>()
                        .is_some()
                    {
                        sidebar_sections::persist_section_order_preview(st);
                        tx.animated();
                    }
                },
            );
    }

    if !sec.collapsed {
        let trailing = TrailingColumns::of(&sec.rows, row_h);
        let render = |r: &SidebarRowView| {
            row_view(
                s,
                r,
                current.map_or(r.active, |path| path == r.id),
                appearance,
                &sec.id,
                density,
                show_device_bars,
                row_h,
                trailing,
            )
        };
        group = group.children(sec.rows.iter().map(render));
        if in_custom && sec.rows.is_empty() && !icons_only {
            let empty_key = if sec.id == "custom:favorites" {
                "nav.sidebar.favorites_empty"
            } else {
                "sidebar.section_empty"
            };
            group = group.child(
                row()
                    .key(format!("sidebar/section/{}/empty", sec.id))
                    .h(row_h)
                    .px(metrics::SIDEBAR_PADDING + 8.0)
                    .center_y()
                    .radius(theme::RADIUS_MD)
                    .child(txt(t(empty_key), TYPE_CAPTION, p.text_muted.ink())),
            );
        }
    }

    // Absolute positioning keeps the marker out of layout and hit geometry.
    if let Some(preview) = &s.shell.sidebar.pinned_drag_preview
        && preview.target_section == sec.id
    {
        let slot = if sec.collapsed {
            0
        } else {
            preview.slot.min(sec.rows.len())
        };
        let (y, height) = marker_geometry(
            header_h + slot as f32 * (row_h + 1.0),
            s.shell.sidebar.drop_scale,
        );
        let inset = if icons_only {
            8.0
        } else {
            metrics::SIDEBAR_PADDING + 8.0
        };
        group = group.child(
            el().key(format!("sidebar/insert/{}", sec.id))
                .pin(Some(inset), Some(y), Some(inset), None)
                .h(height)
                .fill(p.text_muted.ink())
                .frame_motion(rune::Anim::INSTANT),
        );
    }
    group
}

/// Side of the eject button, and its distance from the right edge of the row.
const EJECT_SIZE: f32 = 16.0;
const EJECT_INSET: f32 = 2.0;

/// Measures shared by the rows of a section, so their bars and sizes form columns.
#[derive(Clone, Copy, Default)]
struct TrailingColumns {
    /// Width of the widest size next to a capacity bar.
    detail_w: f32,
    /// Some row has an eject button, which sits in the right padding of the row.
    eject: bool,
}

impl TrailingColumns {
    fn of(rows: &[SidebarRowView], row_h: f32) -> Self {
        let style = TYPE_MICRO.fit(row_h).rune();
        Self {
            detail_w: rows
                .iter()
                .filter(|r| r.capacity_ratio.is_some())
                .filter_map(|r| r.detail.as_deref())
                .map(|detail| rune::text::measure(detail, &[], style, None).0.ceil())
                .fold(0.0, f32::max),
            eject: rows.iter().any(|r| r.ejectable),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn row_view(
    s: &AppState,
    r: &SidebarRowView,
    active: bool,
    appearance: theme::Appearance,
    section_id: &str,
    density: SidebarDensity,
    show_device_bars: bool,
    row_h: f32,
    trailing: TrailingColumns,
) -> El {
    let icon_px = super::sizing::px(super::sizing::SideIcon, 16.).min(row_h);
    let icons_only = density == SidebarDensity::IconsOnly;
    let in_bookmarks = section_id == crate::views::shell::bookmarks::SECTION_ID;
    let in_tags = section_id == cajonera_core::config::sidebar::TAGS_SECTION_ID;
    let in_recents = section_id == cajonera_core::config::sidebar::RECENTS_SECTION_ID;
    let custom_raw = sidebar_sections::raw_id(section_id).map(str::to_owned);
    let pinnable = custom_raw.is_some();
    let pinned_path = pinnable.then(|| PathBuf::from(&r.id));
    let folder_drop = pinnable
        && !r.disabled
        && pinned_path
            .as_deref()
            .is_some_and(|path| s.drag.target.as_deref() == Some(path));
    let row_key = if custom_raw.is_some() {
        format!("sidebar/row/{section_id}/{}", r.id)
    } else {
        format!("sidebar/row/{}", r.id)
    };
    let p = appearance.palette();
    let fg = if r.disabled {
        p.text_disabled
    } else {
        p.text_primary
    };
    let icon_fg = if active {
        p.icon_accent()
    } else if r.disabled {
        p.text_disabled
    } else {
        p.text_secondary
    };
    let is_clean = r.glyph == SidebarGlyph::Clean;
    let trash = r.glyph == SidebarGlyph::Trash;
    let disabled = r.disabled;
    let id = r.id.clone();
    let middle_id = r.id.clone();

    // Utility rows align with section headers, leaving nested folders indented.
    let utility = matches!(r.glyph, SidebarGlyph::Clean | SidebarGlyph::Trash);
    let inset = if icons_only {
        0.0
    } else if utility {
        metrics::SIDEBAR_PADDING
    } else {
        metrics::SIDEBAR_PADDING + 8.0
    };
    let inset = super::sizing::px(super::sizing::Side, 32.) / 32. * inset;
    let inset = inset.min(22.);
    let inset_right = if trailing.eject && !icons_only {
        inset.max(EJECT_SIZE + EJECT_INSET * 2.0)
    } else {
        inset
    };
    let mut line = row()
        .key(row_key.clone())
        .instant_changes()
        .h(row_h)
        .pl(inset)
        .pr(inset_right)
        .gap(if icons_only {
            0.0
        } else {
            (row_h / 4.).clamp(2., 12.)
        })
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(!disabled)
        .role("button")
        .label(r.label.clone())
        .a11y_selected(active)
        .hover_group()
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .cursor(if disabled {
            rune::Cursor::Default
        } else {
            rune::Cursor::Pointer
        })
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            tx.instant();
            if is_clean {
                super::shell::clean::open(s);
                return;
            }
            if trash {
                super::shell::trash::open(s);
                return;
            }
            if in_bookmarks {
                super::shell::bookmarks::activate_sidebar_row(s, &id);
                return;
            }
            if in_tags {
                super::shell::tags::activate_tag_row(s, &id);
                return;
            }
            if in_recents {
                let raw = id
                    .strip_prefix(super::shell::tags::ROW_RECENT_PREFIX)
                    .unwrap_or(&id);
                super::shell::bookmarks::exit(s);
                super::shell::tags::exit(s);
                super::shell::trash::exit(s);
                s.navigate(raw.to_owned());
                super::shell::focus_listing_after_click(s, tx);
                return;
            }
            if let Some(device_id) =
                id.strip_prefix(super::shell::kdeconnect::ROW_KDECONNECT_PREFIX)
            {
                super::shell::bookmarks::exit(s);
                super::shell::tags::exit(s);
                super::shell::trash::exit(s);
                super::shell::kdeconnect::activate_sidebar_row(s, device_id);
                return;
            }
            if !disabled {
                super::shell::bookmarks::exit(s);
                super::shell::tags::exit(s);
                super::shell::trash::exit(s);
                s.navigate(id.clone());
                super::shell::focus_listing_after_click(s, tx);
            }
        })
        .on_middle_press(move |s: &mut AppState, tx: &mut Tx| {
            if disabled
                || is_clean
                || trash
                || in_bookmarks
                || in_tags
                || middle_id.starts_with(super::shell::kdeconnect::ROW_KDECONNECT_PREFIX)
            {
                return;
            }
            let target = if in_recents {
                middle_id
                    .strip_prefix(super::shell::tags::ROW_RECENT_PREFIX)
                    .unwrap_or(&middle_id)
            } else {
                &middle_id
            };
            tx.instant();
            super::shell::bookmarks::exit(s);
            super::shell::tags::exit(s);
            super::shell::trash::exit(s);
            super::shell::open_in_new_tab(s, cajonera_core::nav::Location::from(target));
            super::shell::focus_listing_after_click(s, tx);
        });

    if !active && s.shell.sidebar.pinned_drag_preview.is_none() {
        line = line
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.surface_active.ink());
    }
    if disabled {
        line = line.disabled(true).opacity(theme::OPACITY_MUTED);
    } else if r.hidden_dimmed {
        line = line.opacity(0.52);
    }
    if r.drop_target
        || folder_drop
        || (in_tags && s.shell.sidebar.drop_hover_tag.as_deref() == Some(r.id.as_str()))
    {
        line = line.fill(p.accent_muted.ink()).border(1.0, p.accent.ink());
    }

    if icons_only {
        line = line.center();
    } else {
        let top = ((row_h - icon_px) / 2.0).max(0.0);
        line = line.child(
            el().pin(Some(if utility { 0.0 } else { 6.0 }), Some(top), None, None)
                .w(2.0)
                .h(icon_px)
                .radius(1.0)
                .fill(if active {
                    p.accent.ink()
                } else {
                    rune::Color::TRANSPARENT
                }),
        );
    }
    let folder_style = if r.glyph == SidebarGlyph::Folder {
        if in_recents {
            r.id.strip_prefix(super::shell::tags::ROW_RECENT_PREFIX)
                .map(|raw| {
                    super::shell::icon_overrides::folder::style(s, std::path::Path::new(raw))
                })
        } else if pinnable {
            Some(super::shell::icon_overrides::folder::style(
                s,
                std::path::Path::new(&r.id),
            ))
        } else {
            None
        }
    } else {
        None
    };
    let art = if let Some(RowIcon(pixels)) = &r.custom_icon {
        el().size(icon_px, icon_px)
            .radius(3.0)
            .pixels_fit(pixels, rune::SurfaceFit::Fit)
    } else if let Some(hex) = &r.tag_color
        && let Some(dot_color) = theme::Color::parse_hex(hex)
    {
        super::glyph(&super::icons::TAG, icon_px, dot_color.ink())
    } else {
        let icon = r.glyph.icon();
        let tint = folder_style
            .and_then(|st| st.color)
            .filter(|_| !r.disabled)
            .map(theme::Color::to_rune)
            .unwrap_or_else(|| icon_fg.ink());
        super::glyph(icon, icon_px, tint)
    };
    line = line.child(match folder_style {
        Some(style) => style.decorate(art, icon_px, &p),
        None => art,
    });

    if icons_only {
        // The label is not drawn here, so the tooltip has to name the row.
        line = line.help(match &r.tooltip {
            Some(tooltip) => format!("{}\n{tooltip}", r.label),
            None => r.label.clone(),
        });
    } else {
        line = line.child(
            txt(r.label.clone(), TYPE_BODY.fit(row_h), fg.ink())
                .shrink()
                .truncate(),
        );
        line = line.child(el().grow(1.0));

        if let Some(status) = r.health_status
            && status != cajonera_core::mounts::smart::SmartStatus::Ok
        {
            let dot_color = match status {
                cajonera_core::mounts::smart::SmartStatus::Warning => p.warning.ink(),
                cajonera_core::mounts::smart::SmartStatus::Failing => p.danger.ink(),
                cajonera_core::mounts::smart::SmartStatus::Ok => unreachable!(),
            };
            line = line.child(
                el().key(format!("{}/health-dot", r.id))
                    .size(6.0, 6.0)
                    .radius(3.0)
                    .fill(dot_color),
            );
        }

        if show_device_bars && let Some(used_ratio) = r.capacity_ratio {
            let used = used_ratio.clamp(0.0, 1.0);
            let fill_color = if used > 0.9 {
                p.danger.ink()
            } else {
                p.accent.ink()
            };
            line = line.child(
                row()
                    .key(format!("{row_key}/bar"))
                    .w(40.0)
                    .h(4.0)
                    .radius(2.0)
                    .fill(p.surface_active.ink())
                    .child(
                        el().h_full()
                            .grow(used * 100.0)
                            .radius(2.0)
                            .fill(fill_color),
                    )
                    .child(el().h_full().grow((1.0 - used) * 100.0)),
            );
        }
        if let Some(detail) = &r.detail {
            let detail = txt(detail.clone(), TYPE_MICRO.fit(row_h), p.text_muted.ink());
            line = line.child(if r.capacity_ratio.is_some() {
                row()
                    .key(format!("{row_key}/detail"))
                    .w(trailing.detail_w)
                    .justify_end()
                    .child(detail)
            } else {
                detail
            });
        }
        if r.ejectable {
            let eject_id = r.id.clone();
            let eject_mount = PathBuf::from(&r.id);
            let eject_source = r.device_source.clone();
            let is_network_row = section_id == "network" || section_id == "cloud";
            let action_label = if is_network_row {
                t("network.connect.disconnect")
            } else {
                t("nav.device.eject")
            };
            line = line.child(
                row()
                    .key(format!("{row_key}/eject"))
                    .pin(
                        None,
                        Some((row_h - EJECT_SIZE) / 2.0),
                        Some(EJECT_INSET),
                        None,
                    )
                    .size(EJECT_SIZE, EJECT_SIZE)
                    .center()
                    .radius(theme::RADIUS_XS)
                    .role("button")
                    .label(action_label.clone())
                    .help(action_label)
                    .hover_fill(p.surface_active.ink())
                    .on_press(move |s: &mut AppState, _: &mut Tx| {
                        if is_network_row {
                            super::shell::network_connect::disconnect_mount(s, eject_mount.clone());
                        } else if let Some(device_id) =
                            eject_id.strip_prefix(super::shell::kdeconnect::ROW_KDECONNECT_PREFIX)
                        {
                            super::shell::kdeconnect::unmount_device(s, device_id);
                        } else if let Some(source) = &eject_source {
                            super::shell::devices::request_eject(s, &eject_mount, source.clone());
                        }
                    })
                    .child(
                        super::glyph(&icons::EJECT, 12.0, p.text_muted.ink())
                            .group_color(p.text_primary.ink()),
                    ),
            );
        }

        if let Some(tooltip) = &r.tooltip {
            line = line.help(tooltip.clone());
        }
    }
    if let Some(raw) = custom_raw {
        let path = PathBuf::from(&r.id);
        let drag_path = path.clone();
        let drag_raw = raw.clone();
        line = line
            .on_drag_payload(move |_s: &AppState| {
                Some(rune::DragPayload::new(
                    sidebar_sections::SectionFolderDrag {
                        section_id: drag_raw.clone(),
                        path: drag_path.clone(),
                    },
                ))
            })
            .drag_preview({
                let label = r.label.clone();
                move |_s: &AppState| {
                    row()
                        .px(10.0)
                        .py(5.0)
                        .radius(theme::RADIUS_MD)
                        .fill(p.surface_active.ink())
                        .child(txt(label.clone(), TYPE_BODY, p.text_primary.ink()))
                }
            })
            .accepts_payload({
                let target = path.clone();
                move |st: &AppState, payload: &rune::DragPayload| {
                    !disabled
                        && payload
                            .downcast_ref::<crate::files_drag::FileDrag>()
                            .is_some_and(|d| !d.sources.iter().any(|p| dragged_folder(st, p)))
                        && crate::files_drag::accepts_payload(payload, &target)
                }
            })
            .on_payload_hover({
                let target = path.clone();
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    let is_file_drop = hover
                        .downcast_ref::<crate::files_drag::FileDrag>()
                        .is_some_and(|d| !d.sources.iter().any(|p| dragged_folder(s, p)));
                    if is_file_drop {
                        crate::files_drag::hover(s, &target, "", None, false, hover.over(), tx);
                    } else if hover.left() {
                        crate::files_drag::hover(s, &target, "", None, false, false, tx);
                    }
                }
            })
            .on_payload_drop({
                let target = path.clone();
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() else {
                        return;
                    };
                    if drag.sources.iter().any(|p| dragged_folder(s, p)) {
                        return;
                    }
                    let mods = tx.mods();
                    crate::files_drag::drop_on_target(s, drag, &target, mods.ctrl || mods.cmd);
                }
            })
            .on_payload_drag_end(|s: &mut AppState, _outcome, tx: &mut Tx| {
                s.shell.sidebar.pinned_drag_preview = None;
                s.shell.sidebar.drop_hover_section = None;
                tx.animated();
            });
        let trigger = row_key;
        line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
            sidebar_sections::open_section_row_menu(
                s,
                raw.clone(),
                path.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    } else if in_bookmarks {
        let trigger = format!("sidebar/row/{}", r.id);
        if let Some(collection) =
            r.id.strip_prefix(crate::views::shell::bookmarks::ROW_COL_PREFIX)
        {
            let col_name = collection.to_owned();
            line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
                crate::views::shell::bookmarks::open_collection_menu(
                    s,
                    col_name.clone(),
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            });
        } else {
            line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
                crate::views::shell::bookmarks::open_all_bookmarks_menu(
                    s,
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            });
        }
    } else if in_tags
        && let Some(tag_id) = r.id.strip_prefix(crate::views::shell::tags::ROW_TAG_PREFIX)
    {
        let tag_id = tag_id.to_owned();
        let hover_id = r.id.clone();
        let drop_id = tag_id.clone();
        let enabled = !r.disabled;
        line = line
            .accepts_payload(move |_: &AppState, payload: &rune::DragPayload| {
                enabled
                    && payload
                        .downcast_ref::<crate::files_drag::FileDrag>()
                        .is_some_and(|drag| !drag.sources.is_empty())
            })
            .on_payload_hover(
                move |s: &mut AppState, hover: &rune::PayloadHover, _: &mut Tx| {
                    let target = &mut s.shell.sidebar.drop_hover_tag;
                    if hover.over() {
                        *target = Some(hover_id.clone());
                    } else if target.as_ref() == Some(&hover_id) {
                        *target = None;
                    }
                },
            )
            .on_payload_drop(
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      _: &mut Tx| {
                    s.shell.sidebar.drop_hover_tag = None;
                    if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
                        super::shell::tags::assign_tag_on_paths(s, &drag.sources, &drop_id);
                    }
                },
            );
        let trigger = row_key;
        line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
            crate::views::shell::tags::open_tag_row_menu(
                s,
                tag_id.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    } else if in_recents
        && let Some(raw) =
            r.id.strip_prefix(crate::views::shell::tags::ROW_RECENT_PREFIX)
    {
        let path = PathBuf::from(raw);
        let trigger = row_key;
        line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
            crate::views::shell::tags::open_recent_row_menu(
                s,
                path.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    } else if section_id == "devices" || section_id == "cloud" || section_id == "network" {
        if let Some(device_id) =
            r.id.strip_prefix(super::shell::kdeconnect::ROW_KDECONNECT_PREFIX)
        {
            let device_id = device_id.to_owned();
            let trigger = row_key;
            line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
                super::shell::kdeconnect::open_device_menu(
                    s,
                    device_id.clone(),
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            });
        } else {
            let data = crate::views::shell::devices::DeviceMenuData {
                mount_point: PathBuf::from(&r.id),
                source: r.device_source.clone(),
                icon_key: r.icon_key.clone().unwrap_or_else(|| {
                    crate::views::shell::icon_overrides::device_icon_key(
                        None,
                        &PathBuf::from(&r.id),
                    )
                }),
                removable: r.ejectable,
                mounted: !r.disabled,
                network: section_id == "network" || section_id == "cloud",
            };
            let trigger = row_key;
            line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
                crate::views::shell::devices::open_device_menu(
                    s,
                    data.clone(),
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            });
        }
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
        .radius(theme::RADIUS_SM)
        .hover_fill(p.surface_hover.ink())
        .on_secondary_press(|st: &mut AppState, press, tx| {
            sidebar_sections::open_capacity_menu(
                st,
                (press.x, press.y),
                "sidebar/capacity".into(),
                tx,
            );
        })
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

#[cfg(test)]
mod drop_tests {
    use super::*;
    #[test]
    fn sidebar_marker_is_two_physical_pixels_at_every_boundary() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for slot in 0..32 {
                let edge = metrics::SECTION_HEADER + slot as f32 * (metrics::SIDEBAR_ROW + 1.0);
                let (y, height) = marker_geometry(edge, scale);
                assert_eq!(((y + height) * scale).round() - (y * scale).round(), 2.0);
            }
        }
    }

    #[test]
    fn sidebar_last_slot_is_reachable_before_leaving_the_section() {
        for (h, r) in [
            (metrics::SECTION_HEADER, metrics::SIDEBAR_ROW),
            (
                metrics::SECTION_HEADER_COMPACT,
                metrics::SIDEBAR_ROW_COMPACT,
            ),
        ] {
            let last = h + 1.0 + 4.0 * (r + 1.0);
            assert_eq!(folder_slot(h, h, r), 0);
            assert_eq!(folder_slot(last + r * 0.5 - 0.1, h, r), 4);
            assert_eq!(folder_slot(last + r * 0.5, h, r), 5);
            assert_eq!(folder_slot(last + r - 1.0, h, r), 5);
        }
    }
}
