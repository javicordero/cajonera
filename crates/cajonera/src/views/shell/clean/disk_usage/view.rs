//! Rendering of the Disk Usage Map tab: Treemap, Sunburst, breadcrumbs,
//! hover details, heaviest-items list, and direct item actions.

use std::f32::consts::{FRAC_PI_2, TAU};

use cajonera_core::clean::{
    DEFAULT_SMALL_THRESHOLD, DiskUsageNodeId, DiskUsageNodeKind, DisplayItem, SUNBURST_CENTER_R,
    SunburstArc, SunburstHit, hit_test_sunburst, layout_treemap,
};
use rune::{El, Path, Phase, ScrollSpec, Shape, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::super::super::*;
use super::super::{close, danger_button, ghost_button, outline_icon_button, running};
use super::{
    BODY_KEY, DiskUsageChartMode, DiskUsageUi, HoverInfo, cancel, drill_into, handle_key,
    navigate_up, pick_folder, press_sunburst, properties_selected, request_trash, reveal_selected,
    scan_folder, select, set_mode, start,
};

/// Padding of the Free Up Space card, both sides.
const CARD_PADDING: f32 = 40.0;
const GAP: f32 = 12.0;

/// Card width that leaves a margin in the window; wider than the other tabs, for the map.
pub(in super::super) fn card_width(s: &AppState) -> f32 {
    match s.window_size.get().0 {
        width if width > 0.0 => (width - 48.0).clamp(440.0, 960.0),
        _ => 824.0,
    }
}

/// Whether the actions on the selection need a row of their own above the other buttons.
fn is_narrow(s: &AppState) -> bool {
    card_width(s) < 800.0
}

/// Room for the chart and the list beside it.
#[derive(Clone, Copy)]
struct Room {
    chart: (f32, f32),
    list: f32,
}

impl Room {
    fn new(s: &AppState) -> Self {
        let inner = card_width(s) - CARD_PADDING - GAP;
        let width = (inner * 0.58).floor();
        // The rest is what the card shows above and below the map.
        let reserved = if is_narrow(s) { 440.0 } else { 400.0 };
        let height = match s.window_size.get().1 {
            height if height > 0.0 => (height - reserved).clamp(110.0, 380.0),
            _ => 290.0,
        };
        Self {
            chart: (width, height),
            list: inner - width,
        }
    }
}

/// Theme-derived categorical palette built strictly from `docs/design.md` tokens.
fn segment_color(index: usize, kind: DiskUsageNodeKind, a: theme::Appearance) -> theme::Color {
    let p = a.palette();
    if matches!(kind, DiskUsageNodeKind::SmallItems { .. }) {
        return p.surface_active;
    }
    let is_dark = a.is_dark();
    let base = [
        p.accent,
        p.info,
        p.success,
        p.warning,
        p.danger,
        p.accent.mix(p.info, 0.5),
        p.info.mix(p.success, 0.5),
        p.warning.mix(p.danger, 0.5),
    ][index % 8];
    // Soften slightly toward the surface so large blocks feel calm and furniture-grade.
    let mix_t = if is_dark { 0.24 } else { 0.14 };
    base.mix(p.surface, mix_t)
}

/// Pick the highest-contrast text token from the palette for a given tile fill.
fn label_color_on(bg: theme::Color, a: theme::Appearance) -> theme::Color {
    let p = a.palette();
    if p.text_primary.contrast_ratio(bg) >= p.text_on_accent.contrast_ratio(bg) {
        p.text_primary
    } else {
        p.text_on_accent
    }
}

fn format_percent(share: f64) -> String {
    let pct = (share * 100.0).clamp(0.0, 100.0);
    if pct >= 0.1 {
        format!("{pct:.1}%")
    } else {
        "<0.1%".to_owned()
    }
}

fn display_name(kind: DiskUsageNodeKind, name: &str) -> String {
    match kind {
        DiskUsageNodeKind::SmallItems { count } => {
            i18n::plural("clean.disk_usage.small_items", count)
        }
        DiskUsageNodeKind::Directory | DiskUsageNodeKind::File => name.to_owned(),
    }
}

/// Full Disk Usage Map body under the Free Up Space tabs and subtitle.
pub(in super::super) fn body(card: El, s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.disk_usage;
    let cleaning = s.clean.is_cleaning();
    let scanning = ui.is_scanning();
    let idle = !scanning && !cleaning;

    let room = Room::new(s);
    let card = card
        .child(folder_bar(s, idle, a))
        .child(toolbar_strip(ui, a))
        .child(hairline(p.border_subtle.ink()));

    // One element in every state, so the keyboard stays here when a scan ends.
    let mut body = col()
        .key(BODY_KEY)
        .w_full()
        .gap(GAP)
        .radius(theme::RADIUS_MD)
        .focusable(true)
        .autofocus()
        .label(t("clean.tab.disk_usage"))
        .focus_ring(2.0, 2.0, p.focus_ring.ink())
        .on_key(handle_key);
    if scanning {
        body = body.child(scanning_state(ui, room, a));
    } else if let Some(tree) = &ui.tree {
        let focus = ui.focus.unwrap_or(tree.root);
        let items = tree.compact_children(focus, DEFAULT_SMALL_THRESHOLD);
        if items.is_empty() {
            body = body.child(empty_state(ui, room, a));
        } else {
            let chart = match ui.mode {
                DiskUsageChartMode::Treemap => treemap_view(ui, focus, room, a),
                DiskUsageChartMode::Sunburst => sunburst_view(ui, focus, room, a),
            };
            body = body.child(
                row()
                    .key("du/split")
                    .w_full()
                    .gap(GAP)
                    .child(
                        col()
                            .gap(6.0)
                            .child(chart)
                            .child(hover_strip(ui, room.chart.0, a)),
                    )
                    .child(heaviest_list(ui, &items, room, a)),
            );
        }
        body = body.child(summary_strip(tree, a));
    } else if cleaning {
        body = body.child(running(&s.clean, a));
    } else {
        body = body.child(empty_state(ui, room, a));
    }

    card.child(body)
        .child(hairline(p.border_subtle.ink()))
        .child(footer(s, idle, scanning, cleaning, a))
}

fn folder_bar(s: &AppState, idle: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.disk_usage;
    let path = ui
        .root
        .as_ref()
        .map(|root| root.display().to_string())
        .unwrap_or_else(|| "…".to_owned());

    let mut bar = row()
        .key("du/folder")
        .w_full()
        .center_y()
        .gap(6.0)
        .child(glyph(&icons::FOLDER, 14.0, p.text_secondary.ink()))
        .child(
            mono(path.clone(), TYPE_MONO, p.text_primary.ink())
                .key("du/folder/path")
                .grow(1.0)
                .shrink()
                .truncate_middle()
                .help(path),
        );

    if !idle {
        return bar;
    }

    let current = s.active_folder();
    if let Some(current) = current.filter(|current| ui.root.as_deref() != Some(*current)) {
        let folder = current.to_path_buf();
        bar = bar.child(
            small_button(
                "du/folder/current".to_owned(),
                t("clean.disk_usage.folder.current"),
                a,
                move |s, _| scan_folder(s, folder.clone()),
            )
            .help(current.display().to_string()),
        );
    }

    bar.child(small_button(
        "du/folder/choose".to_owned(),
        t("clean.disk_usage.folder.choose"),
        a,
        |s, tx| {
            pick_folder(s, tx, scan_folder);
        },
    ))
}

fn toolbar_strip(ui: &DiskUsageUi, a: theme::Appearance) -> El {
    let p = a.palette();
    let mut bar = row().key("du/toolbar").w_full().center_y().gap(8.0);

    // Up button + breadcrumbs when a tree is loaded.
    if let Some(tree) = &ui.tree {
        let focus = ui.focus.unwrap_or(tree.root);
        let can_up = ui.can_go_up();
        let mut up_btn = row()
            .key("du/up")
            .h(24.0)
            .px(7.0)
            .center_y()
            .gap(4.0)
            .radius(theme::RADIUS_SM)
            .border(1.0, p.border_subtle.ink())
            .fill(p.surface.ink())
            .child(glyph(
                &icons::ARROW_UP,
                12.0,
                if can_up {
                    p.text_primary.ink()
                } else {
                    p.text_disabled.ink()
                },
            ))
            .child(txt(
                t("nav.up"),
                TYPE_SMALL_MEDIUM,
                if can_up {
                    p.text_primary.ink()
                } else {
                    p.text_disabled.ink()
                },
            ));
        if can_up {
            up_btn = up_btn
                .focusable(true)
                .role("button")
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(|s: &mut AppState| navigate_up(s));
        }
        bar = bar.child(up_btn);

        let ancestors = tree.ancestors(focus);
        let mut crumbs = row()
            .key("du/crumbs")
            .grow(1.0)
            .shrink()
            .center_y()
            .gap(2.0);
        // Show at most the last 4 breadcrumb segments so narrow widths stay clean.
        let skip = ancestors.len().saturating_sub(4);
        if skip > 0 {
            crumbs = crumbs.child(txt("…", TYPE_SMALL, p.text_muted.ink()));
        }
        for (idx, anc_id) in ancestors.into_iter().skip(skip).enumerate() {
            if idx > 0 || skip > 0 {
                crumbs = crumbs.child(txt("›", TYPE_SMALL, p.text_muted.ink()).px(2.0));
            }
            let is_current = anc_id == focus;
            let mut seg = row()
                .key(format!("du/crumb/{}", anc_id.0))
                .h(22.0)
                .px(5.0)
                .center_y()
                .radius(theme::RADIUS_SM)
                .child(
                    txt(
                        tree.display_name(anc_id),
                        if is_current {
                            TYPE_SMALL_MEDIUM
                        } else {
                            TYPE_SMALL
                        },
                        if is_current {
                            p.text_primary.ink()
                        } else {
                            p.text_secondary.ink()
                        },
                    )
                    .truncate(),
                );
            if !is_current {
                seg = seg
                    .focusable(true)
                    .role("button")
                    .cursor(rune::Cursor::Pointer)
                    .hover_fill(p.surface_hover.ink())
                    .on_press(move |s: &mut AppState| drill_into(s, anc_id));
            }
            crumbs = crumbs.child(seg);
        }
        bar = bar.child(crumbs);
    } else {
        bar = bar.child(el().grow(1.0));
    }

    // Treemap / Sunburst segmented switcher.
    let switcher = row()
        .key("du/mode")
        .padding(2.0)
        .gap(2.0)
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border_subtle.ink())
        .child(mode_pill(
            "du/mode/treemap",
            t("clean.disk_usage.mode.treemap"),
            ui.mode == DiskUsageChartMode::Treemap,
            a,
            |s, _| set_mode(s, DiskUsageChartMode::Treemap),
        ))
        .child(mode_pill(
            "du/mode/sunburst",
            t("clean.disk_usage.mode.sunburst"),
            ui.mode == DiskUsageChartMode::Sunburst,
            a,
            |s, _| set_mode(s, DiskUsageChartMode::Sunburst),
        ));

    bar.child(switcher)
}

fn mode_pill(
    key: &'static str,
    label: String,
    active: bool,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    let mut pill = row()
        .key(key)
        .h(22.0)
        .px(9.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("tab")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(
            label,
            TYPE_SMALL_MEDIUM,
            if active {
                p.text_primary.ink()
            } else {
                p.text_muted.ink()
            },
        ));
    if active {
        pill = pill
            .fill(p.surface_overlay.ink())
            .border(1.0, p.border.ink());
    }
    pill
}

fn small_button(
    key: String,
    label: String,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .key(key)
        .h(22.0)
        .px(6.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .hover_fill(p.accent_muted.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_SMALL_MEDIUM, p.accent.ink()))
}

// ---------------------------------------------------------------------------
// Treemap visualization
// ---------------------------------------------------------------------------

fn treemap_view(ui: &DiskUsageUi, focus: DiskUsageNodeId, room: Room, a: theme::Appearance) -> El {
    let (width, height) = room.chart;
    let p = a.palette();
    let Some(tree) = &ui.tree else {
        return el();
    };
    let rects = layout_treemap(tree, focus, width, height, DEFAULT_SMALL_THRESHOLD);

    let mut canvas = el()
        .key("du/treemap")
        .size(width, height)
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border_subtle.ink())
        .clip_x();

    for (idx, rect) in rects.into_iter().enumerate() {
        let w = (rect.w - 2.0).max(1.0);
        let h = (rect.h - 2.0).max(1.0);
        let x = rect.x + 1.0;
        let y = rect.y + 1.0;

        let is_selected = rect.item.node_id.is_some() && rect.item.node_id == ui.selected;
        let is_hovered = is_hovered(ui, &rect.item);

        let mut fill = segment_color(rect.item.color_index, rect.item.kind, a);
        if is_hovered {
            fill = fill.mix(p.text_primary, if a.is_dark() { 0.16 } else { 0.10 });
        }
        let border_color = if is_selected {
            p.focus_ring
        } else if is_hovered {
            p.border_strong
        } else {
            p.surface_inset
        };
        let border_w = if is_selected { 2.0 } else { 1.0 };

        let label = display_name(rect.item.kind, &rect.item.name);
        let size_str = i18n::size(rect.item.bytes);
        let pct_str = format_percent(rect.item.share);
        let tooltip = format!("{label} — {size_str} ({pct_str})");
        let fg = label_color_on(fill, a);

        let node_id = rect.item.node_id;
        let is_dir = rect.item.kind == DiskUsageNodeKind::Directory;
        let hover_info = HoverInfo::from_item(&rect.item);

        let mut tile = col()
            .key(format!("du/tm/{idx}"))
            .pin(Some(x), Some(y), None, None)
            .size(w, h)
            .padding(if w >= 48.0 && h >= 28.0 { 5.0 } else { 2.0 })
            .gap(1.0)
            .radius(theme::RADIUS_SM)
            .fill(fill.ink())
            .border(border_w, border_color.ink())
            .clip_x()
            .cursor(rune::Cursor::Pointer)
            .help(tooltip)
            .on_hover_change(move |s: &mut AppState, inside, _| {
                if inside {
                    s.clean.disk_usage.hovered = Some(hover_info.clone());
                } else if s.clean.disk_usage.hovered.as_ref() == Some(&hover_info) {
                    s.clean.disk_usage.hovered = None;
                }
            })
            // The list has the same items for the keyboard and for assistive technology.
            .on_background_press(move |s: &mut AppState| select(s, node_id))
            .a11y_hidden();

        if is_dir && let Some(id) = node_id {
            tile = tile.on_double_press(move |s: &mut AppState| {
                drill_into(s, id);
            });
        }

        if w >= 42.0 && h >= 20.0 {
            tile = tile.child(txt(label, TYPE_SMALL_MEDIUM, fg.ink()).w_full().truncate());
            if w >= 64.0 && h >= 38.0 {
                tile = tile.child(
                    mono(
                        if w >= 130.0 {
                            format!("{size_str} · {pct_str}")
                        } else {
                            size_str
                        },
                        TYPE_MONO,
                        fg.ink().alpha(0.82),
                    )
                    .w_full()
                    .truncate(),
                );
            }
        }

        canvas = canvas.child(tile);
    }

    canvas
}

// ---------------------------------------------------------------------------
// Sunburst visualization
// ---------------------------------------------------------------------------

fn sunburst_view(ui: &DiskUsageUi, focus: DiskUsageNodeId, room: Room, a: theme::Appearance) -> El {
    let p = a.palette();
    let Some(tree) = &ui.tree else {
        return el();
    };
    let (width, height) = room.chart;
    let size = width.min(height) - 4.0;
    let center = size * SUNBURST_CENTER_R * 0.8;
    let offset = (size - center) * 0.5;
    let name = tree.display_name(focus);
    let bytes = tree.node(focus).map_or(0, |node| node.bytes);

    let wheel = el()
        .key("du/sunburst/wheel")
        .size(size, size)
        .shape(sunburst_shape(ui, size, a))
        .cursor(rune::Cursor::Pointer)
        .on_pointer_move_local(move |s: &mut AppState, at, _| {
            let arcs = s.clean.disk_usage.sunburst_arcs();
            s.clean.disk_usage.hovered = match hit_test_sunburst(&arcs, at.x, at.y, size) {
                SunburstHit::Arc(index) => Some(HoverInfo::from_item(&arcs[index].item)),
                SunburstHit::Center | SunburstHit::None => None,
            };
        })
        .on_hover_change(|s: &mut AppState, inside, _| {
            if !inside {
                s.clean.disk_usage.hovered = None;
            }
        })
        .on_drag(move |s: &mut AppState, drag, _| {
            if drag.phase == Phase::Down {
                press_sunburst(s, drag.x, drag.y, size, drag.clicks);
            }
        })
        .a11y_hidden()
        .child(
            col()
                .key("du/sunburst/center")
                .pin(Some(offset), Some(offset), None, None)
                .size(center, center)
                .center()
                .gap(1.0)
                .child(
                    txt(
                        if ui.can_go_up() {
                            format!("↑ {name}")
                        } else {
                            name
                        },
                        TYPE_SMALL_MEDIUM,
                        p.text_primary.ink(),
                    )
                    .max_w(center)
                    .truncate(),
                )
                .children(
                    (center >= 64.0)
                        .then(|| mono(i18n::size(bytes), TYPE_MONO, p.text_secondary.ink())),
                ),
        );

    row()
        .key("du/sunburst")
        .size(width, height)
        .center()
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border_subtle.ink())
        .child(wheel)
}

/// The rings and the centre. Outlines in the background colour separate the parts.
fn sunburst_shape(ui: &DiskUsageUi, size: f32, a: theme::Appearance) -> Shape {
    let p = a.palette();
    let center = [size * 0.5; 2];
    // The same radius as `hit_test_sunburst`.
    let radius = size * 0.5 - 2.0;
    let mut shape = Shape::new();
    let mut selected = None;
    for arc in ui.sunburst_arcs() {
        let mut color = segment_color(arc.item.color_index, arc.item.kind, a);
        // Outer rings are softer, so the hierarchy reads at a glance.
        color = color.mix(p.surface, (arc.depth - 1) as f32 * 0.14);
        if is_hovered(ui, &arc.item) {
            color = color.mix(p.text_primary, if a.is_dark() { 0.22 } else { 0.14 });
        }
        let path = arc_path(&arc, center, radius);
        shape = shape.fill_path(&path, color.ink()).stroke_path(
            &path,
            1.5,
            rune::LineCap::Butt,
            p.surface_inset.ink(),
        );
        if arc.item.node_id.is_some() && arc.item.node_id == ui.selected {
            selected = Some(path);
        }
    }
    // Last, so no neighbour covers part of it.
    if let Some(path) = selected {
        shape = shape.stroke_path(&path, 2.0, rune::LineCap::Round, p.focus_ring.ink());
    }
    let hub = Path::arc(center, SUNBURST_CENTER_R * radius - 2.0, 0.0, TAU).close();
    shape.fill_path(&hub, p.surface_overlay.ink()).stroke_path(
        &hub,
        1.0,
        rune::LineCap::Butt,
        p.border.ink(),
    )
}

/// Outline of one part of a ring, clockwise and back.
fn arc_path(arc: &SunburstArc, center: [f32; 2], radius: f32) -> Path {
    const STEP: f32 = 0.05;
    let (start, end) = (arc.start_angle, arc.end_angle);
    let steps = ((end - start) / STEP).ceil().max(1.0);
    let angles = (0..=steps as usize).map(|step| start + (end - start) * step as f32 / steps);
    let point = |angle: f32, r: f32| {
        // Angles start at twelve o'clock.
        let (sin, cos) = (angle - FRAC_PI_2).sin_cos();
        [center[0] + r * radius * cos, center[1] + r * radius * sin]
    };
    let mut points: Vec<[f32; 2]> = angles
        .clone()
        .map(|angle| point(angle, arc.outer_r))
        .collect();
    points.extend(angles.rev().map(|angle| point(angle, arc.inner_r)));
    Path::new().polygon(points)
}

fn is_hovered(ui: &DiskUsageUi, item: &DisplayItem) -> bool {
    ui.hovered.as_ref() == Some(&HoverInfo::from_item(item))
}

// ---------------------------------------------------------------------------
// Hover strip, heaviest-items list, summary & footer
// ---------------------------------------------------------------------------

fn hover_strip(ui: &DiskUsageUi, width: f32, a: theme::Appearance) -> El {
    let p = a.palette();
    let active = ui.hovered.clone().or_else(|| {
        let tree = ui.tree.as_ref()?;
        let id = ui.selected?;
        let node = tree.node(id)?;
        let focus_bytes = ui.focused_bytes().max(1);
        Some(HoverInfo {
            node_id: Some(id),
            name: tree.display_name(id),
            kind: node.kind,
            bytes: node.bytes,
            share: node.bytes as f64 / focus_bytes as f64,
        })
    });

    let mut strip = row()
        .key("du/hover")
        .w(width)
        .h(26.0)
        .px(8.0)
        .center_y()
        .gap(6.0)
        .radius(theme::RADIUS_SM)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink());

    if let Some(info) = active {
        let icon = match info.kind {
            DiskUsageNodeKind::Directory => &icons::FOLDER,
            DiskUsageNodeKind::File => &icons::DOCUMENT,
            DiskUsageNodeKind::SmallItems { .. } => &icons::LAYERS,
        };
        strip = strip
            .child(glyph(icon, 13.0, p.text_secondary.ink()))
            .child(
                txt(
                    display_name(info.kind, &info.name),
                    TYPE_SMALL_MEDIUM,
                    p.text_primary.ink(),
                )
                .grow(1.0)
                .shrink()
                .truncate(),
            )
            .child(mono(
                format!(
                    "{} ({})",
                    i18n::size(info.bytes),
                    format_percent(info.share)
                ),
                TYPE_MONO,
                p.accent.ink(),
            ));
    } else {
        strip = strip.child(
            txt(
                t("clean.disk_usage.hover_hint"),
                TYPE_SMALL,
                p.text_muted.ink(),
            )
            .grow(1.0)
            .shrink()
            .truncate(),
        );
    }
    strip
}

fn heaviest_list(ui: &DiskUsageUi, items: &[DisplayItem], room: Room, a: theme::Appearance) -> El {
    let p = a.palette();
    let mut rows = col().key("du/list/rows").w_full().pr(10.0).gap(2.0);

    for (idx, item) in items.iter().enumerate() {
        let is_selected = item.node_id.is_some() && item.node_id == ui.selected;
        let is_hovered = is_hovered(ui, item);
        let swatch = segment_color(item.color_index, item.kind, a);
        let label = display_name(item.kind, &item.name);
        let size_str = i18n::size(item.bytes);
        let pct_str = format_percent(item.share);
        let bar_w = ((item.share as f32).clamp(0.02, 1.0) * 64.0).round();

        let node_id = item.node_id;
        let is_dir = item.kind == DiskUsageNodeKind::Directory;
        let hover_info = HoverInfo::from_item(item);

        let mut item_row = row()
            .key(format!("du/list/{idx}"))
            .w_full()
            .h(34.0)
            .px(8.0)
            .center_y()
            .gap(8.0)
            .radius(theme::RADIUS_SM)
            .cursor(rune::Cursor::Pointer)
            .fill(if is_selected {
                p.selection.ink()
            } else if is_hovered {
                p.surface_hover.ink()
            } else {
                p.surface.ink()
            })
            .border(
                1.0,
                if is_selected {
                    p.accent.ink()
                } else {
                    p.border_subtle.ink().alpha(0.5)
                },
            )
            .hover_fill(if is_selected {
                p.selection.ink()
            } else {
                p.surface_hover.ink()
            })
            .on_hover_change(move |s: &mut AppState, inside, _| {
                if inside {
                    s.clean.disk_usage.hovered = Some(hover_info.clone());
                } else if s.clean.disk_usage.hovered.as_ref() == Some(&hover_info) {
                    s.clean.disk_usage.hovered = None;
                }
            })
            .on_press(move |s: &mut AppState| {
                select(s, node_id);
            });

        if is_dir && let Some(id) = node_id {
            item_row = item_row.on_double_press(move |s: &mut AppState| {
                drill_into(s, id);
            });
        }

        let icon = match item.kind {
            DiskUsageNodeKind::Directory => &icons::FOLDER,
            DiskUsageNodeKind::File => &icons::DOCUMENT,
            DiskUsageNodeKind::SmallItems { .. } => &icons::LAYERS,
        };

        item_row = item_row
            .child(
                el().size(8.0, 8.0)
                    .radius(theme::RADIUS_PILL)
                    .fill(swatch.ink()),
            )
            .child(glyph(icon, 14.0, p.text_secondary.ink()))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(2.0)
                    .child(txt(label, TYPE_SMALL_MEDIUM, p.text_primary.ink()).truncate())
                    .child(
                        el().w(64.0)
                            .h(3.0)
                            .radius(theme::RADIUS_PILL)
                            .fill(p.surface_inset.ink())
                            .child(
                                el().w(bar_w)
                                    .h(3.0)
                                    .radius(theme::RADIUS_PILL)
                                    .fill(swatch.ink()),
                            ),
                    ),
            )
            .child(
                col()
                    .w(78.0)
                    .gap(1.0)
                    .child(
                        mono(size_str, TYPE_MONO, p.text_primary.ink())
                            .w_full()
                            .align(rune::Align::End),
                    )
                    .child(
                        mono(pct_str, TYPE_MONO, p.text_muted.ink())
                            .w_full()
                            .align(rune::Align::End),
                    ),
            );

        rows = rows.child(item_row);
    }

    col()
        .key("du/list")
        .w(room.list)
        .h(room.chart.1 + 32.0)
        .gap(6.0)
        .child(txt(
            t("clean.disk_usage.heaviest"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        ))
        .child(
            col()
                .key("du/list/scroll")
                .w_full()
                .grow(1.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
}

fn scanning_state(ui: &DiskUsageUi, room: Room, a: theme::Appearance) -> El {
    let p = a.palette();
    let detail = if let Some(prog) = &ui.progress {
        t_args(
            "clean.disk_usage.scanning_progress",
            &[
                ("files", prog.files_scanned.to_string()),
                ("size", i18n::size(prog.bytes_scanned)),
            ],
        )
    } else {
        t("clean.disk_usage.scanning")
    };
    let mut box_el = col()
        .key("du/scanning")
        .w_full()
        .h(room.chart.1 + 32.0)
        .center()
        .gap(6.0)
        .child(txt(detail, TYPE_BODY_MEDIUM, p.text_primary.ink()));
    if let Some(prog) = &ui.progress {
        box_el = box_el.child(
            mono(
                prog.current_path.display().to_string(),
                TYPE_MONO,
                p.text_muted.ink(),
            )
            .w_full()
            .truncate_middle(),
        );
    }
    box_el
}

fn empty_state(ui: &DiskUsageUi, room: Room, a: theme::Appearance) -> El {
    let p = a.palette();
    let message = if ui.unreadable {
        t("clean.disk_usage.unreadable")
    } else if ui.stopped {
        t("clean.disk_usage.stopped")
    } else if ui.tree.is_some() {
        t("clean.disk_usage.empty")
    } else {
        t("clean.disk_usage.hint")
    };
    col()
        .key("du/empty")
        .w_full()
        .h(room.chart.1 + 32.0)
        .center()
        .padding(16.0)
        .child(txt(message, TYPE_BODY, p.text_muted.ink()).wrap())
}

fn summary_strip(tree: &cajonera_core::clean::DiskUsageTree, a: theme::Appearance) -> El {
    let p = a.palette();
    let mut parts = vec![t_args(
        "clean.disk_usage.summary",
        &[
            ("files", tree.total_files.to_string()),
            ("dirs", tree.total_dirs.to_string()),
        ],
    )];
    if tree.cloud_only_skipped > 0 {
        parts.push(t_args(
            "clean.disk_usage.skipped_cloud",
            &[("count", tree.cloud_only_skipped.to_string())],
        ));
    }
    if tree.unreadable > 0 {
        parts.push(t_args(
            "clean.disk_usage.skipped_unreadable",
            &[("count", tree.unreadable.to_string())],
        ));
    }
    txt(parts.join(" · "), TYPE_SMALL, p.text_muted.ink()).w_full()
}

fn footer(s: &AppState, idle: bool, scanning: bool, cleaning: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    let ui = &s.clean.disk_usage;
    let has_sel = ui.has_selection();

    // Direct actions on the selected item.
    let mut actions = row().key("du/actions").center_y().gap(8.0);
    if idle && has_sel {
        actions = actions
            .child(danger_button(t("ops.trash"), a, |s, _| request_trash(s)).key("du/action/trash"))
            .child(
                outline_icon_button(
                    t("clean.disk_usage.show_in_folder"),
                    &icons::FOLDER,
                    a,
                    |s, _| reveal_selected(s),
                )
                .key("du/action/reveal"),
            )
            .child(
                outline_icon_button(t("ops.properties"), &icons::STATUS_INFO, a, |s, _| {
                    properties_selected(s)
                })
                .key("du/action/properties"),
            );
    }

    let mut bar = row().key("du/footer").w_full().center_y().gap(8.0);
    let mut footer = col().w_full().gap(GAP);
    if is_narrow(s) {
        // Kept while empty, so choosing something does not move the map.
        footer = footer.child(actions.h(28.0));
    } else {
        bar = bar.child(actions);
    }
    bar = bar.child(el().grow(1.0));

    if cleaning && s.clean.active_op.is_some() {
        bar = bar.child(
            danger_button(t("common.cancel"), a, |s, _| super::super::cancel_clean(s))
                .key("du/cancel-op"),
        );
    } else if scanning {
        bar = bar.child(danger_button(t("common.stop"), a, |s, _| cancel(s)).key("du/cancel-scan"));
    } else {
        bar = bar.child(
            outline_icon_button(t("clean.rescan"), &icons::RELOAD, a, |s, _| start(s))
                .key("du/rescan"),
        );
    }

    footer.child(bar.child(
        ghost_button(t("common.close"), p.text_secondary, a, |s, _| close(s)).key("du/close"),
    ))
}
