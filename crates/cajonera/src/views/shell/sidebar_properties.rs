//! Settings-styled Sidebar Properties window: mirrors Global Settings
//! (`preferences.rs`) with `rune_settings::layout`, `nav_item`, `look.group`,
//! `Form::select`, `look.frame`, and interactive HSV color wheels.

use cajonera_core::config::sidebar::{
    BOOKMARKS_SECTION_ID, CLEAN_SECTION_ID, CONNECT_SERVER_SECTION_ID, DEVICES_SECTION_ID,
    RECENTS_SECTION_ID, SidebarDensity, TAGS_SECTION_ID, TRASH_SECTION_ID,
};
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::keys::focus_file_view;
use super::{SidebarPropertiesDialog, SidebarPropertiesTab, settings_look};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_CAPTION};
use crate::views::{Ink, glyph, icons, txt};

fn update_props_drag_preview(
    st: &mut AppState,
    dragging_vid: &str,
    target_bottom: bool,
    target_index: Option<usize>,
) -> bool {
    let (mut top, mut bottom) = st
        .shell
        .overlays
        .sidebar_properties
        .as_ref()
        .and_then(|d| d.drag_preview.clone())
        .unwrap_or_else(|| {
            let cfg = st
                .config
                .as_ref()
                .map(|file| file.config().sidebar.clone())
                .unwrap_or_default();
            (cfg.effective_top_order(), cfg.effective_bottom_order())
        });

    let was_in_top = top.iter().any(|id| id == dragging_vid);
    let was_in_bottom = bottom.iter().any(|id| id == dragging_vid);
    if !was_in_top && !was_in_bottom {
        return false;
    }

    top.retain(|id| id != dragging_vid);
    bottom.retain(|id| id != dragging_vid);

    let dest = if target_bottom { &mut bottom } else { &mut top };
    let idx = target_index
        .map(|i| i.min(dest.len()))
        .unwrap_or(dest.len());
    dest.insert(idx, dragging_vid.to_owned());

    let next = (top, bottom);
    if let Some(d) = st.shell.overlays.sidebar_properties.as_mut()
        && d.drag_preview.as_ref() != Some(&next)
    {
        d.drag_preview = Some(next);
        return true;
    }
    false
}

fn persist_props_drag_preview(st: &mut AppState) {
    let preview = st
        .shell
        .overlays
        .sidebar_properties
        .as_mut()
        .and_then(|d| d.drag_preview.take());
    let Some((top, bottom)) = preview else {
        return;
    };
    let Some(file) = st.config.as_mut() else {
        return;
    };
    let previous = file.config().sidebar.clone();
    file.config_mut().sidebar.order = top;
    file.config_mut().sidebar.bottom_order = Some(bottom);
    if let Err(error) = file.save() {
        file.config_mut().sidebar = previous;
        let message = error.to_string();
        st.push_toast(cajonera_core::ToastLevel::Error, message);
    } else {
        super::sidebar_sections::rebuild_sections(st);
    }
}

/// Full-window view rendered inside the native resizable Sidebar Properties window.
pub(super) fn window_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
    let appearance = s.appearance();
    let look = settings_look(appearance);
    cx.caption_color(look.text);
    let Some(dialog) = s.shell.overlays.sidebar_properties.as_ref() else {
        return el();
    };
    let chrome = cx.chrome_insets();
    rune_settings::wrap_titlebar::<AppState>(
        look,
        chrome,
        rune_settings::show_controls(chrome, cx.is_full_screen()).then(|| cx.is_maximized()),
        &t("sidebar.properties_title"),
        include_bytes!("../../../../../assets/icons/png/cajonera-64.png"),
        build_layout(s, dialog, appearance, true),
    )
}

/// In-window modal fallback (used when no native secondary window is open).
pub(super) fn view(
    s: &AppState,
    dialog: &SidebarPropertiesDialog,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let (win_w, win_h) = s.window_size.get();
    let dialog_w = if win_w > 0.0 {
        (win_w - 80.0).clamp(580.0, 800.0)
    } else {
        760.0
    };
    let dialog_h = if win_h > 0.0 {
        (win_h - 80.0).clamp(420.0, 640.0)
    } else {
        600.0
    };

    el().key("overlay/sidebar-properties")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/sidebar-properties/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key("sidebar-properties-dialog")
                .w(dialog_w)
                .h(dialog_h)
                .shadow(8.0, 28.0, rune::Color::BLACK.alpha(0.32))
                .role("dialog")
                .label(t("sidebar.properties_title"))
                .modal(true, |st: &mut AppState| {
                    st.shell.overlays.sidebar_properties = None;
                })
                .child(build_layout(s, dialog, appearance, false)),
        )
}

fn build_layout(
    s: &AppState,
    dialog: &SidebarPropertiesDialog,
    appearance: theme::Appearance,
    in_native_window: bool,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let dark_tint = matches!(
        appearance,
        theme::Appearance::Dark | theme::Appearance::DarkGray | theme::Appearance::DarkLegacy
    );

    let form = rune_settings::Form::new(look, dialog.choice, |st: &mut AppState| {
        &mut st
            .shell
            .overlays
            .sidebar_properties
            .as_mut()
            .expect("sidebar properties open")
            .choice
    });

    let cfg = s
        .config
        .as_ref()
        .map(|file| file.config().sidebar.clone())
        .unwrap_or_default();
    let all_sections = cfg.effective_order();
    let (top_items, bottom_items) = match &dialog.drag_preview {
        Some((top, bottom)) => (top.clone(), bottom.clone()),
        None => (cfg.effective_top_order(), cfg.effective_bottom_order()),
    };

    let selected_id = dialog
        .selected_section
        .as_deref()
        .filter(|id| all_sections.iter().any(|entry| entry == id))
        .or_else(|| all_sections.first().map(String::as_str))
        .map(str::to_owned);

    let item_title = |vid: &str| -> String {
        match vid {
            BOOKMARKS_SECTION_ID => t("nav.sidebar.bookmarks"),
            DEVICES_SECTION_ID => t("nav.sidebar.devices"),
            "cloud" => t("nav.sidebar.cloud"),
            "network" => t("nav.sidebar.network"),
            TAGS_SECTION_ID => t("nav.sidebar.tags"),
            RECENTS_SECTION_ID => t("nav.sidebar.recents"),
            CLEAN_SECTION_ID => t("nav.sidebar.clean"),
            TRASH_SECTION_ID => t("nav.sidebar.trash"),
            CONNECT_SERVER_SECTION_ID => {
                t("network.connect.action").trim_end_matches('…').to_owned()
            }
            other => super::sidebar_sections::raw_id(other)
                .and_then(|raw| cfg.section(raw))
                .map(|sec| sec.name.clone())
                .unwrap_or_else(|| other.to_owned()),
        }
    };

    let item_icon_ref = |vid: &str| -> Option<&'static rune::Icon> {
        match vid {
            CLEAN_SECTION_ID => Some(&icons::CLEAN),
            TRASH_SECTION_ID => Some(&icons::TRASH),
            CONNECT_SERVER_SECTION_ID => Some(&icons::GLOBE),
            other => super::sidebar_sections::resolve_icon(cfg.resolved_icon(other).as_deref()),
        }
    };

    let icon_btn = |key: String,
                    label: String,
                    icon: &'static rune::Icon,
                    enabled: bool,
                    color: rune::Color| {
        let mut b = row()
            .key(key)
            .size(26.0, 26.0)
            .center()
            .radius(6.0)
            .focusable(enabled)
            .role("button")
            .label(label.clone())
            .help(label)
            .cursor(if enabled {
                rune::Cursor::Pointer
            } else {
                rune::Cursor::Default
            })
            .child(glyph(
                icon,
                13.0,
                if enabled {
                    color
                } else {
                    look.muted.alpha(0.32)
                },
            ));
        if enabled {
            b = b.hover_fill(look.text.alpha(0.07));
        } else {
            b = b.disabled(true);
        }
        b
    };

    let render_zone_rows = |items: &[String], is_bottom_zone: bool| -> El {
        let mut list = col().w_full();
        if items.is_empty() {
            return list.child(rune_settings::field().child(txt(
                t("sidebar.panel_empty"),
                TYPE_CAPTION,
                look.muted,
            )));
        }
        for (idx, vid) in items.iter().enumerate() {
            if idx > 0 {
                list = list.child(rune_settings::divider(look.border.alpha(0.55)));
            }
            let title = item_title(vid);
            let hidden = cfg.is_hidden(vid);
            let icon_ref = item_icon_ref(vid);
            let custom_icon = s
                .shell
                .sidebar
                .sections
                .iter()
                .find(|sec| &sec.id == vid)
                .and_then(|sec| sec.custom_icon.clone());
            let preview_custom = custom_icon.clone();
            let is_utility = vid == CLEAN_SECTION_ID
                || vid == TRASH_SECTION_ID
                || vid == CONNECT_SERVER_SECTION_ID;
            let is_custom = super::sidebar_sections::is_custom_id(vid);
            let icon_color = if is_utility {
                look.muted
            } else {
                cfg.section_color(vid)
                    .or(cfg.accent_color.as_deref())
                    .and_then(theme::Color::parse_hex)
                    .map(theme::Color::to_rune)
                    .unwrap_or(look.accent)
            };
            let can_up = idx > 0;
            let can_down = idx + 1 < items.len();

            let up_vid = vid.clone();
            let down_vid = vid.clone();
            let dock_vid = vid.clone();
            let toggle_vid = vid.clone();
            let drag_vid = vid.clone();
            let preview_title = title.clone();
            let custom_raw = super::sidebar_sections::raw_id(vid).map(str::to_owned);

            let mut name_cell = row().grow(1.0).min_w(0.0).gap(8.0).center_y().child(glyph(
                &icons::GRIP,
                12.0,
                look.muted.alpha(0.45),
            ));
            if let Some(crate::views::sidebar::RowIcon(pixels)) = &custom_icon {
                name_cell = name_cell.child(
                    el().size(14.0, 14.0)
                        .radius(3.0)
                        .pixels_fit(pixels, rune::SurfaceFit::Fit),
                );
            } else if let Some(icon) = icon_ref {
                name_cell = name_cell.child(glyph(icon, 14.0, icon_color));
            } else {
                name_cell = name_cell.child(el().size(14.0, 14.0));
            }
            name_cell = name_cell.child(
                rune::text(title)
                    .font(rune_settings::BODY.family(look.family))
                    .color(if hidden { look.muted } else { look.text })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
            if hidden {
                name_cell = name_cell.child(
                    rune_settings::chip().fill(look.text.alpha(0.06)).child(
                        rune::text(t("sidebar.hidden_badge"))
                            .font(rune_settings::CAPTION.family(look.family))
                            .color(look.muted),
                    ),
                );
            }

            let dock_btn = if is_bottom_zone {
                icon_btn(
                    format!("sidebar-props/to-top/{vid}"),
                    t("sidebar.move_to_top"),
                    &icons::ARROW_UP,
                    true,
                    look.muted,
                )
                .on_press(move |st: &mut AppState, _: &mut Tx| {
                    super::sidebar_sections::move_to_top(st, &dock_vid);
                })
            } else {
                icon_btn(
                    format!("sidebar-props/to-bottom/{vid}"),
                    t("sidebar.move_to_bottom"),
                    &icons::DOWNLOAD,
                    true,
                    look.muted,
                )
                .on_press(move |st: &mut AppState, _: &mut Tx| {
                    super::sidebar_sections::move_to_bottom(st, &dock_vid);
                })
            };

            let mut actions = row()
                .gap(2.0)
                .center_y()
                .child(
                    icon_btn(
                        format!("sidebar-props/up/{vid}"),
                        t("sidebar.move_up"),
                        &icons::CHEVRON_UP,
                        can_up,
                        look.muted,
                    )
                    .on_press(move |st: &mut AppState, _: &mut Tx| {
                        super::sidebar_sections::move_in_zone(st, &up_vid, -1);
                    }),
                )
                .child(
                    icon_btn(
                        format!("sidebar-props/down/{vid}"),
                        t("sidebar.move_down"),
                        &icons::CHEVRON_DOWN,
                        can_down,
                        look.muted,
                    )
                    .on_press(move |st: &mut AppState, _: &mut Tx| {
                        super::sidebar_sections::move_in_zone(st, &down_vid, 1);
                    }),
                )
                .child(dock_btn)
                .child(
                    icon_btn(
                        format!("sidebar-props/toggle/{vid}"),
                        if hidden {
                            t("sidebar.show_section")
                        } else {
                            t("sidebar.hide_section")
                        },
                        if hidden { &icons::EYE_OFF } else { &icons::EYE },
                        true,
                        if hidden {
                            look.muted.alpha(0.55)
                        } else {
                            look.text.alpha(0.78)
                        },
                    )
                    .on_press(move |st: &mut AppState, _: &mut Tx| {
                        super::sidebar_sections::set_view_hidden(st, &toggle_vid, !hidden);
                    }),
                );

            if is_custom && let Some(raw) = custom_raw {
                actions = actions.child(
                    icon_btn(
                        format!("sidebar-props/delete/{vid}"),
                        t("sidebar.delete_section"),
                        &icons::TRASH,
                        true,
                        p.danger.ink().alpha(0.85),
                    )
                    .on_press(move |st: &mut AppState, _: &mut Tx| {
                        super::sidebar_sections::request_delete_section(st, &raw);
                    }),
                );
            } else {
                actions = actions.child(el().size(26.0, 26.0));
            }

            let line = rune_settings::field()
                .key(format!("sidebar-props/row/{vid}"))
                .animate_layout()
                .frame_motion(rune::tok::motion::REFLOW)
                .hover_fill(look.text.alpha(0.03))
                .cursor(rune::Cursor::Grab)
                .on_drag_payload(move |_: &AppState| {
                    Some(rune::DragPayload::new(
                        super::sidebar_sections::SectionDrag(drag_vid.clone()),
                    ))
                })
                .drag_preview(move |_: &AppState| {
                    let mut pill = row()
                        .px(10.0)
                        .py(5.0)
                        .gap(6.0)
                        .center_y()
                        .radius(6.0)
                        .fill(look.surface)
                        .border(1.0, look.border);
                    if let Some(crate::views::sidebar::RowIcon(pixels)) = &preview_custom {
                        pill = pill.child(
                            el().size(13.0, 13.0)
                                .radius(2.5)
                                .pixels_fit(pixels, rune::SurfaceFit::Fit),
                        );
                    } else if let Some(icon) = icon_ref {
                        pill = pill.child(glyph(icon, 13.0, icon_color));
                    }
                    pill.child(
                        rune::text(preview_title.clone())
                            .font(rune_settings::BODY.family(look.family))
                            .color(look.text),
                    )
                })
                .on_payload_drag_end(|st: &mut AppState, _outcome, tx: &mut Tx| {
                    if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                        d.drag_preview = None;
                    }
                    tx.animated();
                })
                .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
                    payload
                        .downcast_ref::<super::sidebar_sections::SectionDrag>()
                        .is_some()
                })
                .on_payload_hover(
                    move |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                        if hover.left() {
                            return;
                        }
                        if let Some(drag) =
                            hover.downcast_ref::<super::sidebar_sections::SectionDrag>()
                            && update_props_drag_preview(st, &drag.0, is_bottom_zone, Some(idx))
                        {
                            tx.animated();
                        }
                    },
                )
                .on_payload_drop(
                    move |st: &mut AppState,
                          payload: &rune::DragPayload,
                          _: rune::PointerEvent,
                          tx: &mut Tx| {
                        if let Some(drag) =
                            payload.downcast_ref::<super::sidebar_sections::SectionDrag>()
                        {
                            update_props_drag_preview(st, &drag.0, is_bottom_zone, Some(idx));
                            persist_props_drag_preview(st);
                            tx.animated();
                        }
                    },
                )
                .child(name_cell)
                .child(actions);

            list = list.child(line);
        }
        list
    };

    let section_title = match dialog.tab {
        SidebarPropertiesTab::Sections => t("sidebar.tab.sections"),
        SidebarPropertiesTab::Colors => t("sidebar.tab.colors"),
        SidebarPropertiesTab::Appearance => t("sidebar.tab.appearance"),
    };

    let page_body = match dialog.tab {
        SidebarPropertiesTab::Sections => {
            let new_section_btn = look
                .button(t("sidebar.new_section").trim_end_matches('…'), false)
                .key("sidebar-props/new-section")
                .h(28.0)
                .on_press(move |st: &mut AppState, tx: &mut Tx| {
                    st.shell.overlays.sidebar_properties = None;
                    if in_native_window {
                        st.shell.overlays.sidebar_props_window = false;
                        st.sidebar_props_window = None;
                        tx.close_window();
                    }
                    super::sidebar_sections::open_new_section_dialog(st, tx);
                });

            let top_card = look
                .group(&t("sidebar.top_panel"))
                .key("sidebar-props/sections-card")
                .py(4.0)
                .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
                    payload
                        .downcast_ref::<super::sidebar_sections::SectionDrag>()
                        .is_some()
                })
                .on_payload_hover(
                    |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                        if hover.left() {
                            return;
                        }
                        if let Some(drag) =
                            hover.downcast_ref::<super::sidebar_sections::SectionDrag>()
                        {
                            let already_top = st
                                .shell
                                .overlays
                                .sidebar_properties
                                .as_ref()
                                .and_then(|d| d.drag_preview.as_ref())
                                .map(|(top, _)| top.iter().any(|id| id == &drag.0))
                                .unwrap_or_else(|| {
                                    st.config.as_ref().is_some_and(|f| {
                                        !f.config().sidebar.is_bottom_docked(&drag.0)
                                    })
                                });
                            if !already_top && update_props_drag_preview(st, &drag.0, false, None) {
                                tx.animated();
                            }
                        }
                    },
                )
                .on_payload_drop(
                    |st: &mut AppState,
                     payload: &rune::DragPayload,
                     _: rune::PointerEvent,
                     tx: &mut Tx| {
                        if let Some(drag) =
                            payload.downcast_ref::<super::sidebar_sections::SectionDrag>()
                        {
                            if st
                                .shell
                                .overlays
                                .sidebar_properties
                                .as_ref()
                                .is_some_and(|d| d.drag_preview.is_some())
                            {
                                persist_props_drag_preview(st);
                            } else {
                                super::sidebar_sections::reorder_or_move_to_zone(
                                    st, &drag.0, false, None,
                                );
                            }
                            tx.animated();
                        }
                    },
                )
                .child(render_zone_rows(&top_items, false))
                .child(rune_settings::divider(look.border))
                .child(
                    row()
                        .w_full()
                        .px(14.0)
                        .py(8.0)
                        .justify_end()
                        .child(new_section_btn),
                );

            let show_cap = cfg.show_capacity;
            let cap_row = look.row(
                &t("sidebar.show_capacity"),
                rune_settings::toggle(&t("sidebar.show_capacity"), show_cap, look)
                    .key("sidebar-props/toggle/capacity")
                    .on_press(move |st: &mut AppState| {
                        super::sidebar_sections::set_show_capacity(st, !show_cap);
                    }),
            );

            let bottom_card = look
                .group(&t("sidebar.bottom_panel"))
                .key("sidebar-props/bottom-card")
                .py(4.0)
                .accepts_payload(|_: &AppState, payload: &rune::DragPayload| {
                    payload
                        .downcast_ref::<super::sidebar_sections::SectionDrag>()
                        .is_some()
                })
                .on_payload_hover(
                    |st: &mut AppState, hover: &rune::PayloadHover, tx: &mut Tx| {
                        if hover.left() {
                            return;
                        }
                        if let Some(drag) =
                            hover.downcast_ref::<super::sidebar_sections::SectionDrag>()
                        {
                            let already_bottom = st
                                .shell
                                .overlays
                                .sidebar_properties
                                .as_ref()
                                .and_then(|d| d.drag_preview.as_ref())
                                .map(|(_, bottom)| bottom.iter().any(|id| id == &drag.0))
                                .unwrap_or_else(|| {
                                    st.config.as_ref().is_some_and(|f| {
                                        f.config().sidebar.is_bottom_docked(&drag.0)
                                    })
                                });
                            if !already_bottom && update_props_drag_preview(st, &drag.0, true, None)
                            {
                                tx.animated();
                            }
                        }
                    },
                )
                .on_payload_drop(
                    |st: &mut AppState,
                     payload: &rune::DragPayload,
                     _: rune::PointerEvent,
                     tx: &mut Tx| {
                        if let Some(drag) =
                            payload.downcast_ref::<super::sidebar_sections::SectionDrag>()
                        {
                            if st
                                .shell
                                .overlays
                                .sidebar_properties
                                .as_ref()
                                .is_some_and(|d| d.drag_preview.is_some())
                            {
                                persist_props_drag_preview(st);
                            } else {
                                super::sidebar_sections::reorder_or_move_to_zone(
                                    st, &drag.0, true, None,
                                );
                            }
                            tx.animated();
                        }
                    },
                )
                .child(render_zone_rows(&bottom_items, true))
                .child(rune_settings::divider(look.border))
                .child(cap_row.key("sidebar-props/row/capacity"));

            col().w_full().gap(12.0).child(top_card).child(bottom_card)
        }
        SidebarPropertiesTab::Colors => {
            let bg_current = cfg
                .background_color
                .as_deref()
                .and_then(theme::Color::parse_hex);
            let accent_current = cfg
                .accent_color
                .as_deref()
                .and_then(theme::Color::parse_hex);

            let global_colors_card = look
                .group(&t("sidebar.properties_colors"))
                .key("sidebar-props/colors-card")
                .py(4.0)
                .child(super::preferences::color_wheel_card_opt(
                    "sidebar-props/bg-wheel",
                    t("sidebar.background_color"),
                    bg_current,
                    p.surface,
                    &dialog.bg_hex,
                    "#1E293B",
                    dark_tint,
                    &p,
                    |st, picked| {
                        let hex = picked.to_hex_rgb();
                        super::sidebar_sections::set_background_color(st, Some(&hex));
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.bg_hex = rune::TextEdit::new(hex);
                        }
                    },
                    |st| {
                        super::sidebar_sections::set_background_color(st, None);
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.bg_hex = rune::TextEdit::default();
                        }
                    },
                    |st| Some(&mut st.shell.overlays.sidebar_properties.as_mut()?.bg_hex),
                    |st, _| {
                        let raw = st
                            .shell
                            .overlays
                            .sidebar_properties
                            .as_ref()
                            .map(|d| d.bg_hex.text.clone())
                            .unwrap_or_default();
                        if raw.trim().is_empty() {
                            super::sidebar_sections::set_background_color(st, None);
                        } else if let Some(c) = theme::Color::parse_hex(&raw) {
                            let hex = c.to_hex_rgb();
                            super::sidebar_sections::set_background_color(st, Some(&hex));
                            if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                                d.bg_hex = rune::TextEdit::new(hex);
                            }
                        }
                    },
                ))
                .child(rune_settings::divider(look.border))
                .child(super::preferences::color_wheel_card_opt(
                    "sidebar-props/accent-wheel",
                    t("sidebar.accent_color"),
                    accent_current,
                    p.accent,
                    &dialog.accent_hex,
                    "#6366F1",
                    false,
                    &p,
                    |st, picked| {
                        let hex = picked.to_hex_rgb();
                        super::sidebar_sections::set_accent_color(st, Some(&hex));
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.accent_hex = rune::TextEdit::new(hex);
                        }
                    },
                    |st| {
                        super::sidebar_sections::set_accent_color(st, None);
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.accent_hex = rune::TextEdit::default();
                        }
                    },
                    |st| Some(&mut st.shell.overlays.sidebar_properties.as_mut()?.accent_hex),
                    |st, _| {
                        let raw = st
                            .shell
                            .overlays
                            .sidebar_properties
                            .as_ref()
                            .map(|d| d.accent_hex.text.clone())
                            .unwrap_or_default();
                        if raw.trim().is_empty() {
                            super::sidebar_sections::set_accent_color(st, None);
                        } else if let Some(c) = theme::Color::parse_hex(&raw) {
                            let hex = c.to_hex_rgb();
                            super::sidebar_sections::set_accent_color(st, Some(&hex));
                            if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                                d.accent_hex = rune::TextEdit::new(hex);
                            }
                        }
                    },
                ));

            let mut col_body = col().w_full().gap(12.0).child(global_colors_card);

            if let Some(sel_vid) = selected_id {
                let sel_icon = cfg.resolved_icon(&sel_vid);
                let sel_color = cfg
                    .section_color(&sel_vid)
                    .and_then(theme::Color::parse_hex);
                let preview_icon_color = sel_color.or(accent_current).map(theme::Color::to_rune);
                let sel_image_key = super::icon_overrides::section_icon_key(&sel_vid);
                let sel_has_image = sel_image_key
                    .as_deref()
                    .is_some_and(|key| super::icon_overrides::has_override(s, key));
                let sel_custom_icon = s
                    .shell
                    .sidebar
                    .sections
                    .iter()
                    .find(|sec| sec.id == sel_vid)
                    .and_then(|sec| sec.custom_icon.clone());

                let mut selector_rows = col().w_full().px(14.0).py(8.0).gap(6.0);
                for chunk in all_sections.chunks(5) {
                    let mut strip = row().w_full().gap(6.0).center_y();
                    for vid in chunk {
                        let active = vid == &sel_vid;
                        let label = item_title(vid);
                        let pick_vid = vid.clone();
                        strip = strip.child(
                            row()
                                .key(format!("sidebar-props/select/{vid}"))
                                .grow(1.0)
                                .min_w(0.0)
                                .h(28.0)
                                .px(10.0)
                                .center()
                                .radius(7.0)
                                .fill(if active {
                                    look.accent.alpha(0.16)
                                } else {
                                    look.text.alpha(0.04)
                                })
                                .hover_fill(if active {
                                    look.accent.alpha(0.20)
                                } else {
                                    look.text.alpha(0.08)
                                })
                                .focusable(true)
                                .role("radio")
                                .label(label.clone())
                                .a11y_selected(active)
                                .cursor(rune::Cursor::Pointer)
                                .on_press(move |st: &mut AppState, _: &mut Tx| {
                                    if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                                        d.selected_section = Some(pick_vid.clone());
                                    }
                                    super::sidebar_sections::sync_properties_hex_fields(st);
                                })
                                .child(
                                    rune::text(label)
                                        .font(rune_settings::LABEL.family(look.family))
                                        .color(if active { look.accent } else { look.text })
                                        .truncate(),
                                ),
                        );
                    }
                    for _ in chunk.len()..5 {
                        strip = strip.child(el().grow(1.0));
                    }
                    selector_rows = selector_rows.child(strip);
                }

                let mut icon_tiles: Vec<El> =
                    Vec::with_capacity(super::sidebar_sections::SECTION_ICONS.len() + 1);
                let make_icon_tile =
                    |key: String,
                     label: String,
                     icon_ref: &'static rune::Icon,
                     active: bool,
                     vid: String,
                     target_icon: Option<&'static str>| {
                        let active_accent = preview_icon_color.unwrap_or(look.accent);
                        let glyph_color = active_accent;
                        row()
                            .key(key)
                            .grow(1.0)
                            .h(32.0)
                            .center()
                            .radius(7.0)
                            .fill(if active {
                                active_accent.alpha(0.16)
                            } else {
                                look.text.alpha(0.04)
                            })
                            .border(
                                if active { 1.5 } else { 0.0 },
                                if active {
                                    active_accent
                                } else {
                                    rune::Color::TRANSPARENT
                                },
                            )
                            .hover_fill(look.text.alpha(0.08))
                            .focusable(true)
                            .role("radio")
                            .label(label.clone())
                            .help(label)
                            .a11y_selected(active)
                            .cursor(rune::Cursor::Pointer)
                            .on_press(move |st: &mut AppState, _: &mut Tx| {
                                super::sidebar_sections::set_view_icon(st, &vid, target_icon);
                                if let Some(key) = super::icon_overrides::section_icon_key(&vid) {
                                    super::icon_overrides::reset_icon(st, &key);
                                }
                            })
                            .child(glyph(icon_ref, 15.0, glyph_color))
                    };

                icon_tiles.push(make_icon_tile(
                    "sidebar-props/icon/none".into(),
                    t("sidebar.icon_none"),
                    &icons::BAN,
                    !sel_has_image && sel_icon.is_none(),
                    sel_vid.clone(),
                    None,
                ));
                for entry in super::sidebar_sections::SECTION_ICONS {
                    icon_tiles.push(make_icon_tile(
                        format!("sidebar-props/icon/{}", entry.id),
                        t(entry.label_key),
                        entry.icon,
                        !sel_has_image && sel_icon.as_deref() == Some(entry.id),
                        sel_vid.clone(),
                        Some(entry.id),
                    ));
                }

                const ICON_COLS: usize = 8;
                let mut icon_grid = col().w_full().px(14.0).py(8.0).gap(6.0);
                for chunk in icon_tiles.chunks(ICON_COLS) {
                    let mut line = row().w_full().gap(6.0);
                    for tile in chunk.iter().cloned() {
                        line = line.child(tile);
                    }
                    for _ in chunk.len()..ICON_COLS {
                        line = line.child(el().grow(1.0));
                    }
                    icon_grid = icon_grid.child(line);
                }

                let sec_title = item_title(&sel_vid);
                let sec_wheel = super::preferences::color_wheel_card_opt(
                    "sidebar-props/sec-wheel",
                    t_args("sidebar.properties_style_for", &[("name", sec_title)]),
                    sel_color,
                    accent_current.unwrap_or(p.accent),
                    &dialog.section_hex,
                    "#6366F1",
                    false,
                    &p,
                    |st, picked| {
                        let hex = picked.to_hex_rgb();
                        let vid = st
                            .shell
                            .overlays
                            .sidebar_properties
                            .as_ref()
                            .and_then(|d| d.selected_section.clone());
                        if let Some(vid) = vid {
                            super::sidebar_sections::set_section_color(st, &vid, Some(&hex));
                        }
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.section_hex = rune::TextEdit::new(hex);
                        }
                    },
                    |st| {
                        let vid = st
                            .shell
                            .overlays
                            .sidebar_properties
                            .as_ref()
                            .and_then(|d| d.selected_section.clone());
                        if let Some(vid) = vid {
                            super::sidebar_sections::set_section_color(st, &vid, None);
                        }
                        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                            d.section_hex = rune::TextEdit::default();
                        }
                    },
                    |st| Some(&mut st.shell.overlays.sidebar_properties.as_mut()?.section_hex),
                    |st, _| {
                        let (vid, raw) = st
                            .shell
                            .overlays
                            .sidebar_properties
                            .as_ref()
                            .map(|d| (d.selected_section.clone(), d.section_hex.text.clone()))
                            .unwrap_or_default();
                        let Some(vid) = vid else { return };
                        if raw.trim().is_empty() {
                            super::sidebar_sections::set_section_color(st, &vid, None);
                        } else if let Some(c) = theme::Color::parse_hex(&raw) {
                            let hex = c.to_hex_rgb();
                            super::sidebar_sections::set_section_color(st, &vid, Some(&hex));
                            if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
                                d.section_hex = rune::TextEdit::new(hex);
                            }
                        }
                    },
                );

                let mut image_row = row()
                    .key("sidebar-props/custom-image")
                    .w_full()
                    .px(14.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y();
                if let Some(crate::views::sidebar::RowIcon(pixels)) = &sel_custom_icon {
                    image_row = image_row.child(
                        el().size(20.0, 20.0)
                            .radius(4.0)
                            .pixels_fit(pixels, rune::SurfaceFit::Fit),
                    );
                } else {
                    image_row = image_row.child(glyph(&icons::PHOTO, 16.0, look.muted));
                }
                image_row = image_row.child(
                    rune::text(t("sidebar.custom_image"))
                        .font(rune_settings::BODY.family(look.family))
                        .color(look.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                );
                if let Some(img_key) = sel_image_key {
                    let choose_key = img_key.clone();
                    image_row = image_row.child(
                        look.button(&t("sidebar.choose_image"), false)
                            .key("sidebar-props/choose-image")
                            .h(28.0)
                            .on_press(move |st: &mut AppState, _: &mut Tx| {
                                super::icon_overrides::open_change_icon(st, choose_key.clone());
                            }),
                    );
                    if sel_has_image {
                        image_row = image_row.child(
                            look.button(&t("sidebar.reset_image"), false)
                                .key("sidebar-props/reset-image")
                                .h(28.0)
                                .on_press(move |st: &mut AppState, _: &mut Tx| {
                                    super::icon_overrides::reset_icon(st, &img_key);
                                }),
                        );
                    }
                }

                let section_style_card = look
                    .group(&t("sidebar.section_style_title"))
                    .key("sidebar-props/section-style")
                    .py(4.0)
                    .child(selector_rows)
                    .child(rune_settings::divider(look.border))
                    .child(image_row)
                    .child(rune_settings::divider(look.border))
                    .child(icon_grid)
                    .child(rune_settings::divider(look.border))
                    .child(sec_wheel);
                col_body = col_body.child(section_style_card);
            }

            col_body
        }
        SidebarPropertiesTab::Appearance => {
            let toggle_row =
                |key: &'static str,
                 label_key: &'static str,
                 on: bool,
                 on_toggle: fn(&mut AppState, bool) -> bool| {
                    let label = t(label_key);
                    look.row(
                        &label,
                        rune_settings::toggle(&label, on, look).key(key).on_press(
                            move |st: &mut AppState| {
                                on_toggle(st, !on);
                            },
                        ),
                    )
                };

            let layout_card = look
                .group(&t("sidebar.properties_layout"))
                .key("sidebar-props/layout-card")
                .py(4.0)
                .child(crate::views::sizing::sidebar(s))
                .child(toggle_row(
                    "sidebar-props-density",
                    "sidebar.density.icons_only",
                    cfg.density == SidebarDensity::IconsOnly,
                    |s, on| {
                        super::sidebar_sections::set_density(
                            s,
                            if on {
                                SidebarDensity::IconsOnly
                            } else {
                                SidebarDensity::Normal
                            },
                        )
                    },
                ))
                .child(rune_settings::divider(look.border))
                .child(toggle_row(
                    "sidebar-props/show-dividers",
                    "sidebar.show_dividers",
                    cfg.show_dividers,
                    super::sidebar_sections::set_show_dividers,
                ))
                .child(rune_settings::divider(look.border))
                .child(toggle_row(
                    "sidebar-props/show-hidden-devices",
                    "sidebar.show_hidden_devices",
                    cfg.show_hidden_devices,
                    super::sidebar_sections::set_show_hidden_devices,
                ));

            let indicators_card = look
                .group(&t("sidebar.properties_indicators"))
                .key("sidebar-props/indicators-card")
                .py(4.0)
                .child(toggle_row(
                    "sidebar-props/show-capacity",
                    "sidebar.show_capacity",
                    cfg.show_capacity,
                    super::sidebar_sections::set_show_capacity,
                ))
                .child(rune_settings::divider(look.border))
                .child(toggle_row(
                    "sidebar-props/show-device-bars",
                    "sidebar.show_device_bars",
                    cfg.show_device_bars,
                    super::sidebar_sections::set_show_device_bars,
                ));

            col()
                .w_full()
                .gap(12.0)
                .child(layout_card)
                .child(indicators_card)
        }
    };

    let switch_tab = |st: &mut AppState, tab: SidebarPropertiesTab| {
        if let Some(d) = st.shell.overlays.sidebar_properties.as_mut() {
            d.choice.close();
            d.tab = tab;
        }
        super::sidebar_sections::sync_properties_hex_fields(st);
    };

    let nav = col()
        .w_full()
        .px(8.0)
        .gap(2.0)
        .child(
            look.nav_item(
                rune_settings::Section::Files,
                &t("sidebar.tab.sections"),
                dialog.tab == SidebarPropertiesTab::Sections,
            )
            .key("sidebar-props/tab/sections")
            .on_press(move |st: &mut AppState| switch_tab(st, SidebarPropertiesTab::Sections)),
        )
        .child(
            look.nav_item(
                rune_settings::Section::Appearance,
                &t("sidebar.tab.colors"),
                dialog.tab == SidebarPropertiesTab::Colors,
            )
            .key("sidebar-props/tab/colors")
            .on_press(move |st: &mut AppState| switch_tab(st, SidebarPropertiesTab::Colors)),
        )
        .child(
            look.nav_item(
                rune_settings::Section::General,
                &t("sidebar.tab.appearance"),
                dialog.tab == SidebarPropertiesTab::Appearance,
            )
            .key("sidebar-props/tab/appearance")
            .on_press(move |st: &mut AppState| switch_tab(st, SidebarPropertiesTab::Appearance)),
        );

    let footer = rune_settings::version_label(
        t_args(
            "app.version",
            &[("version", env!("CARGO_PKG_VERSION").to_owned())],
        ),
        look.muted,
        rune::Family::Sans,
    );

    let side = look
        .side(&t("nav.sidebar.label"))
        .child(nav)
        .child(el().grow(1.0).min_h(0.0))
        .child(footer);

    let reset = look
        .button(&t("sidebar.reset_defaults"), false)
        .key("sidebar-props/reset")
        .on_press(|st: &mut AppState| {
            super::sidebar_sections::reset_sidebar_defaults(st);
            super::sidebar_sections::sync_properties_hex_fields(st);
        });

    let close_action = move |st: &mut AppState, tx: &mut Tx| {
        st.shell.overlays.sidebar_properties = None;
        if in_native_window {
            st.shell.overlays.sidebar_props_window = false;
            st.sidebar_props_window = None;
            tx.close_window();
        } else {
            focus_file_view(st, tx);
        }
    };

    let close = look
        .button(&t("common.close"), false)
        .key("sidebar-props/close")
        .default_button()
        .on_press(close_action);

    let scroll_body = col()
        .min_h(0.0)
        .grow(1.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .w_full()
        .gap(14.0)
        .child(page_body)
        .scroll_bar_styled(p.scroll_bar_style());

    let framed = look.frame(
        scroll_body,
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(reset)
            .child(el().grow(1.0))
            .child(close),
    );

    let main_col = rune_settings::content()
        .w(0.0)
        .child(
            rune::text(section_title)
                .font(rune_settings::TITLE.family(look.family))
                .color(look.text),
        )
        .child(framed);

    let root = rune_settings::layout(side, main_col, look.border).fill(look.background);
    let root = if in_native_window {
        root.on_escape(close_action)
    } else {
        root
    };
    form.finish(root)
}
