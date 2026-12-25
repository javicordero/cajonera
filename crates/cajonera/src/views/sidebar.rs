//! The sidebar: collapsible user-defined folder sections (including the default
//! Favorites section with a star icon), Devices, Free Up Space, and Trash.

use std::path::PathBuf;

use super::{Ink, badge, icons, metrics, txt};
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
    /// Full-path tooltip (Favorites and custom section rows).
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
    /// Optional built-in icon identifier displayed before the title.
    pub icon: Option<String>,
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
    /// Path strings being moved (hidden in `source_section` when crossing sections).
    pub moving_ids: Vec<String>,
    /// Temporary row id order for `target_section`.
    pub target_order: Vec<String>,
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
    /// Section view id currently highlighted for an external OS folder drop.
    pub drop_hover_section: Option<String>,
    /// Temporary order shown while dragging pinned folders.
    pub pinned_drag_preview: Option<PinnedDragPreview>,
    /// Temporary order of raw custom section ids while dragging a section header.
    pub custom_sections_preview: Option<Vec<String>>,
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
                    id: "custom:favorites".into(),
                    title: t("nav.sidebar.favorites"),
                    icon: Some("star".into()),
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
                    icon: None,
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
            drop_hover_section: None,
            pinned_drag_preview: None,
            custom_sections_preview: None,
        }
    }
}

/// Ordered list of sections to render, applying any active section header drag preview.
fn ordered_sections(m: &SidebarView) -> Vec<&SidebarSectionView> {
    let base: Vec<&SidebarSectionView> = m.sections.iter().filter(|s| s.id != "trash").collect();
    let Some(preview) = &m.custom_sections_preview else {
        return base;
    };
    let mut out = Vec::with_capacity(base.len());
    // All user-defined sections (including Favorites) follow the preview order.
    for raw in preview {
        let vid = sidebar_sections::view_id(raw);
        if let Some(sec) = base.iter().copied().find(|s| s.id == vid) {
            out.push(sec);
        }
    }
    for sec in &base {
        if sidebar_sections::is_custom_id(&sec.id) && !out.iter().any(|e| e.id == sec.id) {
            out.push(sec);
        }
    }
    // Any built-in section (Devices) stays at the bottom of the scroll area.
    out.extend(
        base.iter()
            .copied()
            .filter(|s| !sidebar_sections::is_custom_id(&s.id)),
    );
    out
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
        .fill(crate::theme::window_fill(p.surface).ink())
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.ink())
        .role("navigation")
        .label(t("nav.sidebar.label"));

    let ordered = ordered_sections(m);
    let has_custom = ordered
        .iter()
        .any(|sec| sidebar_sections::is_custom_id(&sec.id));
    let mut list = col()
        .key("sidebar/sections")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(metrics::CLUSTER_GAP)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_secondary_press(|st: &mut AppState, press, tx| {
            sidebar_sections::open_new_section_menu(st, (press.x, press.y), "sidebar".into(), tx);
        });
    if !has_custom {
        list = list.child(
            row()
                .key("sidebar/new-section")
                .w_full()
                .h(metrics::SECTION_HEADER)
                .px(metrics::SIDEBAR_PADDING)
                .gap(5.0)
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
                })
                .child(
                    super::glyph(&icons::PLUS, 11.0, p.text_muted.ink())
                        .group_color(p.text_primary.ink()),
                )
                .child(
                    txt(
                        t("sidebar.new_section").trim_end_matches('…').to_owned(),
                        TYPE_CAPTION,
                        p.text_muted.ink(),
                    )
                    .group_color(p.text_primary.ink()),
                ),
        );
    }
    for (idx, sec) in ordered.into_iter().enumerate() {
        let drop_hover = m.drop_hover_section.as_deref() == Some(sec.id.as_str());
        let show_add = has_custom && idx == 0;
        list = list.child(section(
            s,
            sec,
            m.active.as_deref(),
            appearance,
            drop_hover,
            show_add,
        ));
    }

    root = root.child(list.scroll_bar_styled(p.scroll_bar_style()));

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
    show_add: bool,
) -> El {
    let p = appearance.palette();
    let custom_raw = sidebar_sections::raw_id(&sec.id).map(str::to_owned);
    let in_custom = custom_raw.is_some();

    let mut header = row()
        .key(format!("sidebar/section/{}/header", sec.id))
        .h(metrics::SECTION_HEADER)
        .px(metrics::SIDEBAR_PADDING)
        .gap(5.0)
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
        });
    if let Some(icon) = sidebar_sections::resolve_icon(sec.icon.as_deref()) {
        header = header.child(super::glyph(icon, 12.0, p.text_muted.ink()));
    }
    header = header
        .child(txt(
            sec.title.to_uppercase(),
            TYPE_MICRO,
            p.text_muted.ink(),
        ))
        .child(el().grow(1.0));

    if let Some(raw) = custom_raw.clone() {
        let drag_raw = raw.clone();
        let menu_raw = raw.clone();
        let trigger = format!("sidebar/section/{}/header", sec.id);
        let label = sec.title.clone();
        let preview_icon = sidebar_sections::resolve_icon(sec.icon.as_deref());
        header = header
            .on_drag_payload(move |_s: &AppState| {
                Some(rune::DragPayload::new(sidebar_sections::SectionDrag(
                    drag_raw.clone(),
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
                if let Some(icon) = preview_icon {
                    pill = pill.child(super::glyph(icon, 12.0, p.text_primary.ink()));
                }
                pill.child(txt(label.clone(), TYPE_MICRO, p.text_primary.ink()))
            })
            .on_payload_drag_end(|st: &mut AppState, _outcome, tx: &mut Tx| {
                st.shell.sidebar.custom_sections_preview = None;
                tx.animated();
            })
            .on_secondary_press(move |st: &mut AppState, press, tx| {
                sidebar_sections::open_section_header_menu(
                    st,
                    menu_raw.clone(),
                    (press.x, press.y),
                    trigger.clone(),
                    tx,
                );
            });
    }

    if show_add {
        header = header.child(
            row()
                .key("sidebar/new-section")
                .size(16.0, 16.0)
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
                    super::glyph(&icons::PLUS, 10.0, p.text_muted.ink())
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
        10.0,
        p.text_muted.ink(),
    ));

    let mut group = col()
        .key(format!("sidebar/section/{}", sec.id))
        .w_full()
        .gap(1.0)
        .radius(theme::RADIUS_MD)
        .animate_layout()
        .frame_motion(rune::tok::motion::REFLOW)
        .child(header);
    if in_custom && drop_hover {
        group = group.fill(p.accent_muted.ink());
    }
    if let Some(raw) = custom_raw {
        let drop_raw = raw.clone();
        let hover_sec_id = sec.id.clone();
        let payload_target_id = sec.id.clone();
        let payload_custom_raw = raw.clone();
        group = group
            // External OS drops (from another app) and in-app payload drags
            // (a folder row dragged within Cajonera) both pin folders here;
            // Rune routes them through separate handler sets.
            .accepts_drag(|_: &AppState, paths: &[PathBuf]| paths.iter().any(|path| path.is_dir()))
            .on_drop_hover(move |st: &mut AppState, over: bool, _tx: &mut Tx| {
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
            .accepts_payload(|st: &AppState, payload: &rune::DragPayload| {
                payload
                    .downcast_ref::<sidebar_sections::SectionDrag>()
                    .is_some()
                    || payload
                        .downcast_ref::<sidebar_sections::SectionFolderDrag>()
                        .is_some()
                    || payload
                        .downcast_ref::<crate::files_drag::FileDrag>()
                        .is_some_and(|d| {
                            d.sources
                                .iter()
                                .any(|p| st.entry_kind(p).is_some_and(|k| k.is_dir()))
                        })
            })
            .on_payload_hover(
                move |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                    if hover.left() {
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
                        tx.animated();
                        return;
                    }
                    if let Some(drag) = hover.downcast_ref::<sidebar_sections::SectionDrag>() {
                        if sidebar_sections::update_section_order_preview(
                            st,
                            &drag.0,
                            &payload_custom_raw,
                        ) {
                            tx.animated();
                        }
                        return;
                    }
                    let (source_view, paths): (Option<String>, Vec<PathBuf>) = if let Some(drag) =
                        hover.downcast_ref::<sidebar_sections::SectionFolderDrag>()
                    {
                        (
                            Some(sidebar_sections::view_id(&drag.section_id)),
                            vec![drag.path.clone()],
                        )
                    } else if let Some(drag) = hover.downcast_ref::<crate::files_drag::FileDrag>() {
                        (
                            None,
                            drag.sources
                                .iter()
                                .filter(|p| st.entry_kind(p).is_some_and(|k| k.is_dir()))
                                .cloned()
                                .collect(),
                        )
                    } else {
                        return;
                    };
                    let Some(point) = hover.point() else { return };
                    if sidebar_sections::update_folder_preview(
                        st,
                        &payload_target_id,
                        source_view,
                        paths,
                        point.y,
                    ) {
                        tx.animated();
                    }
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
                        return;
                    }
                    sidebar_sections::persist_folder_preview(st);
                    tx.animated();
                },
            );
    }

    if !sec.collapsed {
        let rows = if in_custom {
            sidebar_sections::preview_rows_for_section(s, sec)
        } else {
            sec.rows.clone()
        };
        let is_empty = rows.is_empty();
        group = group.children(rows.iter().map(|r| {
            row_view(
                s,
                r,
                current.map_or(r.active, |path| path == r.id),
                appearance,
                &sec.id,
            )
        }));
        if in_custom && is_empty {
            let empty_key = if sec.id == "custom:favorites" {
                "nav.sidebar.favorites_empty"
            } else {
                "sidebar.section_empty"
            };
            group = group.child(
                row()
                    .key(format!("sidebar/section/{}/empty", sec.id))
                    .h(metrics::SIDEBAR_ROW)
                    .px(metrics::SIDEBAR_PADDING)
                    .center_y()
                    .radius(theme::RADIUS_MD)
                    .child(txt(t(empty_key), TYPE_CAPTION, p.text_muted.ink())),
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
    let in_bookmarks = section_id == crate::views::shell::bookmarks::SECTION_ID;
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
        .key(row_key.clone())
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
    if r.drop_target || folder_drop {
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
    if let Some(raw) = custom_raw {
        // Rows glide into their new slots on the same reflow spring the
        // cascade listing uses when its insertion gap pushes entries down:
        // a spring retargets smoothly while the preview keeps changing,
        // where a short tween restarts and feels abrupt.
        line = line
            .animate_layout()
            .frame_motion(rune::tok::motion::REFLOW);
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
                            .is_some_and(|d| {
                                !d.sources
                                    .iter()
                                    .any(|p| st.entry_kind(p).is_some_and(|k| k.is_dir()))
                            })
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
