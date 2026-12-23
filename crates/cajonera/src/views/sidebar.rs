//! The sidebar: collapsible Favorites, Devices and Trash sections of rows with
//! active, disabled and drop-target states, plus the device capacity hint.

use std::path::PathBuf;

use super::{Ink, badge, icons, metrics, txt};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_CAPTION, TYPE_MICRO};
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
    /// Full-path tooltip (Favorites rows).
    pub tooltip: Option<String>,
    /// Trailing count badge.
    pub badge: Option<u32>,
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
    /// A file drag hovers the Favorites section (drop-target highlight).
    pub favorites_drop_hover: bool,
    /// Temporary order shown while one favorite is dragged over another.
    pub favorites_order_preview: Option<Vec<String>>,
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
        let mut trash = place("trash", t("nav.sidebar.trash"), SidebarGlyph::Trash);
        trash.badge = Some(3);
        let mut unmounted = place("device-2", "2 TB HDD".into(), SidebarGlyph::Drive);
        unmounted.disabled = true;
        Self {
            sections: vec![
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
            active: Some("favorite-proyectos".into()),
            capacity: Some(CapacityHint {
                free: 128 * 1024 * 1024 * 1024,
                total: 512 * 1024 * 1024 * 1024,
            }),
            trash_count: 3,
            favorites_drop_hover: false,
            favorites_order_preview: None,
        }
    }
}

/// The sidebar column (design §3.2). Hidden when collapsed; the shell decides.
pub fn sidebar(s: &AppState, m: &SidebarView, appearance: theme::Appearance) -> El {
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
        .label(t("nav.sidebar.label"));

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
            .children(m.sections.iter().filter(|s| s.id != "trash").map(|sec| {
                section(
                    s,
                    sec,
                    m.active.as_deref(),
                    appearance,
                    m.favorites_drop_hover,
                )
            }))
            .scroll_bar_styled(p.scroll_bar_style()),
    );

    if let Some(capacity) = &m.capacity {
        root = root.child(capacity_hint(capacity, appearance));
    }

    {
        let clean = SidebarRowView {
            id: "clean".into(),
            label: t("nav.sidebar.clean"),
            glyph: SidebarGlyph::Clean,
            active: s.clean.open,
            ..Default::default()
        };
        root = root.child(row_view(s, &clean, s.clean.open, appearance, "tools"));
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
        root = root.child(row_view(s, &trash, false, appearance, "trash"));
    }
    root
}

fn section(
    s: &AppState,
    sec: &SidebarSectionView,
    current: Option<&str>,
    appearance: theme::Appearance,
    drop_hover: bool,
) -> El {
    let p = appearance.palette();
    let header = row()
        .key(format!("sidebar/section/{}/header", sec.id))
        .h(metrics::SECTION_HEADER)
        .px(metrics::SIDEBAR_PADDING)
        .gap(4.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(sec.title.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let id = sec.id.clone();
            move |st: &mut AppState, _: &mut Tx| st.toggle_section(&id)
        })
        .child(txt(
            sec.title.to_uppercase(),
            TYPE_MICRO,
            p.text_muted.ink(),
        ))
        .child(el().grow(1.0))
        .child(super::glyph(
            if sec.collapsed {
                &icons::CHEVRON_RIGHT
            } else {
                &icons::CHEVRON_DOWN
            },
            10.0,
            p.text_muted.ink(),
        ));

    let mut group = col()
        .key(format!("sidebar/section/{}", sec.id))
        .w_full()
        .gap(1.0)
        .radius(theme::RADIUS_MD)
        .child(header);
    let in_favorites = sec.id == "favorites";
    if in_favorites && drop_hover {
        group = group.fill(p.accent_muted.ink());
    }
    if in_favorites {
        group = group
            // External OS drops (from another app) and in-app payload drags
            // (a folder row dragged within Cajonera) both pin folders here;
            // Rune routes them through separate handler sets.
            .accepts_drag(|_: &AppState, paths: &[PathBuf]| paths.iter().any(|path| path.is_dir()))
            .on_drop_hover(|st: &mut AppState, over: bool, _tx: &mut Tx| {
                st.shell.sidebar.favorites_drop_hover = over;
            })
            .on_drop_files(|st: &mut AppState, files: &[PathBuf], _tx: &mut Tx| {
                crate::views::shell::favorites::add_folders(st, files);
            })
            .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
                payload
                    .downcast_ref::<crate::views::shell::favorites::FavoriteDrag>()
                    .is_some()
                    || payload
                        .downcast_ref::<crate::files_drag::FileDrag>()
                        .is_some_and(|d| d.sources.iter().any(|p| p.is_dir()))
            })
            .on_payload_hover(
                |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if hover.left() {
                        st.shell.sidebar.favorites_order_preview = None;
                        st.shell.sidebar.favorites_drop_hover = false;
                        tx.animated();
                        return;
                    }
                    let paths: Vec<PathBuf> = if let Some(drag) =
                        hover.downcast_ref::<crate::views::shell::favorites::FavoriteDrag>()
                    {
                        vec![drag.0.clone()]
                    } else if let Some(drag) = hover.downcast_ref::<crate::files_drag::FileDrag>() {
                        drag.sources
                            .iter()
                            .filter(|p| p.is_dir())
                            .cloned()
                            .collect()
                    } else {
                        return;
                    };
                    let Some(point) = hover.point() else { return };
                    let mut favorites = crate::views::shell::favorites::favorites_of(st);
                    for path in &paths {
                        favorites.add(path);
                    }
                    let mut moving = Vec::new();
                    for path in paths {
                        if let Some(index) = favorites.paths.iter().position(|p| p == &path) {
                            moving.push(favorites.paths.remove(index));
                        }
                    }
                    if moving.is_empty() {
                        return;
                    }
                    let slot = (((point.y - metrics::SECTION_HEADER - 1.0)
                        / (metrics::SIDEBAR_ROW + 1.0))
                        .floor() as isize)
                        .max(0) as usize;
                    let index = slot.min(favorites.paths.len());
                    favorites.paths.splice(index..index, moving);
                    let order: Vec<String> = favorites
                        .paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    if st.shell.sidebar.favorites_order_preview.as_ref() != Some(&order) {
                        st.shell.sidebar.favorites_order_preview = Some(order);
                        tx.animated();
                    }
                },
            )
            .on_payload_drop(
                |st: &mut AppState, _: &rune::DragPayload, _: rune::PointerEvent, tx: &mut Tx| {
                    crate::views::shell::favorites::persist_preview(st);
                    st.shell.sidebar.favorites_drop_hover = false;
                    tx.animated();
                },
            );
    }

    if !sec.collapsed {
        let rows = if in_favorites {
            if let Some(order) = &s.shell.sidebar.favorites_order_preview {
                order
                    .iter()
                    .map(|id| {
                        sec.rows
                            .iter()
                            .find(|r| &r.id == id)
                            .cloned()
                            .unwrap_or_else(|| {
                                crate::views::shell::favorites::favorite_rows(&[PathBuf::from(id)])
                                    .remove(0)
                            })
                    })
                    .collect::<Vec<_>>()
            } else {
                sec.rows.clone()
            }
        } else {
            sec.rows.clone()
        };
        group = group.children(rows.iter().map(|r| {
            row_view(
                s,
                r,
                current.map_or(r.active, |path| path == r.id),
                appearance,
                &sec.id,
            )
        }));
        if in_favorites && sec.rows.is_empty() {
            group = group.child(
                row()
                    .key("sidebar/favorites-empty")
                    .h(metrics::SIDEBAR_ROW)
                    .px(metrics::SIDEBAR_PADDING)
                    .center_y()
                    .radius(theme::RADIUS_MD)
                    .child(txt(
                        t("nav.sidebar.favorites_empty"),
                        TYPE_CAPTION,
                        p.text_muted.ink(),
                    )),
            );
        }
    }

    group
}

fn row_view(
    s: &AppState,
    r: &SidebarRowView,
    active: bool,
    appearance: theme::Appearance,
    section_id: &str,
) -> El {
    let in_favorites = section_id == "favorites";
    let in_bookmarks = section_id == crate::views::shell::bookmarks::SECTION_ID;
    let favorite_path = in_favorites.then(|| PathBuf::from(&r.id));
    let favorite_drop = in_favorites
        && !r.disabled
        && favorite_path
            .as_deref()
            .is_some_and(|path| s.drag.target.as_deref() == Some(path));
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
    let is_clean = r.glyph == SidebarGlyph::Clean;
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
        .cursor(if disabled {
            rune::Cursor::Default
        } else {
            rune::Cursor::Pointer
        })
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            if is_clean {
                super::shell::clean::open(s);
                return;
            }
            #[cfg(any(windows, target_os = "linux"))]
            if trash {
                super::shell::trash::open(s);
                return;
            }
            if in_bookmarks {
                super::shell::bookmarks::activate_sidebar_row(s, &id);
                return;
            }
            if !disabled {
                super::shell::bookmarks::exit(s);
                s.navigate(id.clone());
            }
        });

    if disabled {
        line = line.disabled(true).opacity(theme::OPACITY_MUTED);
    }
    if active {
        line = line.fill(p.selection.ink());
    }
    if r.drop_target || favorite_drop {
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
    line = if let Some(RowIcon(pixels)) = &r.custom_icon {
        line.child(
            el().size(16.0, 16.0)
                .radius(3.0)
                .pixels_fit(pixels, rune::SurfaceFit::Fit),
        )
    } else if active && r.glyph == SidebarGlyph::Folder {
        line.child(super::glyph(&icons::FOLDER_SOLID, 16.0, icon_fg.ink()))
    } else {
        line.child(super::glyph(r.glyph.icon(), 16.0, icon_fg.ink()))
    };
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
        let eject_mount = PathBuf::from(&r.id);
        let eject_source = r.device_source.clone();
        line = line.child(
            row()
                .size(16.0, 16.0)
                .center()
                .radius(theme::RADIUS_XS)
                .role("button")
                .label(t("nav.device.eject"))
                .help(t("nav.device.eject"))
                .hover_fill(p.surface_active.ink())
                .on_press(move |s: &mut AppState, _: &mut Tx| {
                    if let Some(source) = &eject_source {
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
    if in_favorites {
        // Rows glide into their new slots on the same reflow spring the
        // cascade listing uses when its insertion gap pushes entries down:
        // a spring retargets smoothly while the preview keeps changing,
        // where a short tween restarts and feels abrupt.
        line = line
            .animate_layout()
            .frame_motion(rune::tok::motion::REFLOW);
        let path = PathBuf::from(&r.id);
        let drag_path = path.clone();
        line = line
            .on_drag_payload(move |_s: &AppState| {
                Some(rune::DragPayload::new(
                    crate::views::shell::favorites::FavoriteDrag(drag_path.clone()),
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
                move |_: &AppState, payload: &rune::DragPayload| {
                    !disabled
                        && payload
                            .downcast_ref::<crate::files_drag::FileDrag>()
                            .is_some_and(|d| !d.sources.iter().any(|p| p.is_dir()))
                        && crate::files_drag::accepts_payload(payload, &target)
                }
            })
            .on_payload_hover({
                let target = path.clone();
                move |s: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    crate::files_drag::hover(s, &target, "", None, false, hover.over(), tx);
                }
            })
            .on_payload_drop({
                let target = path.clone();
                move |s: &mut AppState,
                      payload: &rune::DragPayload,
                      _: rune::PointerEvent,
                      tx: &mut Tx| {
                    if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
                        let mods = tx.mods();
                        crate::files_drag::drop_on_target(s, drag, &target, mods.ctrl || mods.cmd);
                    }
                }
            })
            .on_payload_drag_end(|s: &mut AppState, _outcome, tx: &mut Tx| {
                s.shell.sidebar.favorites_order_preview = None;
                tx.animated();
            });
        let trigger = format!("sidebar/row/{}", r.id);
        line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
            crate::views::shell::favorites::open_favorite_menu(
                s,
                path.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    } else if in_bookmarks
        && let Some(collection) =
            r.id.strip_prefix(crate::views::shell::bookmarks::ROW_COL_PREFIX)
    {
        let col_name = collection.to_owned();
        let trigger = format!("sidebar/row/{}", r.id);
        line = line.on_secondary_press(move |s: &mut AppState, press, tx| {
            crate::views::shell::bookmarks::open_collection_menu(
                s,
                col_name.clone(),
                (press.x, press.y),
                trigger.clone(),
                tx,
            );
        });
    } else if section_id == "devices" {
        let data = crate::views::shell::devices::DeviceMenuData {
            mount_point: PathBuf::from(&r.id),
            source: r.device_source.clone(),
            icon_key: r.icon_key.clone().unwrap_or_else(|| {
                crate::views::shell::icon_overrides::device_icon_key(None, &PathBuf::from(&r.id))
            }),
            removable: r.ejectable,
            mounted: !r.disabled,
        };
        let trigger = format!("sidebar/row/{}", r.id);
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
