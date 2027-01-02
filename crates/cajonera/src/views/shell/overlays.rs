//! Overlays: task center, search results, menus and dialogs.

use super::keys::{commit_name_dialog, focus_file_view};
use super::layout::text_button;
use super::*;
use crate::search_results::{SearchCategory, SearchKeyOutcome, SearchRow, handle_search_key};
use rune_kit::ScrollBar as _;

/// The task center: a small sheet listing the operation in progress, what is queued
/// and the operations a previous run left in the journal.
pub(super) fn task_center(s: &AppState, appearance: theme::Appearance) -> El {
    let m = &s.shell;
    let p = appearance.palette();
    let operation = m
        .status
        .operation
        .as_ref()
        .filter(|op| op.waiting.is_none());
    let mut body = col().key("tasks/body").w_full().gap(8.0);
    let mut any_shown = false;
    if let Some(op) = operation {
        any_shown = true;
        let mut line = row().w_full().gap(8.0).center_y().child(
            txt(op.operation.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        );
        if let Some(percent) = op.resolved_percent() {
            line = line.child(mono(
                format!("{percent}%"),
                TYPE_MONO,
                p.text_secondary.ink(),
            ));
        } else {
            let total = op
                .total
                .map(|total| total.to_string())
                .unwrap_or_else(|| "?".into());
            line = line.child(mono(
                format!("{}/{}", op.done, total),
                TYPE_MONO,
                p.text_secondary.ink(),
            ));
        }
        body = body.child(line);
        if let Some(percent) = op.resolved_percent() {
            let ratio = percent.min(100) as f32 / 100.0;
            body = body.child(
                row()
                    .w_full()
                    .h(4.0)
                    .radius(2.0)
                    .fill(p.surface_active.ink())
                    .child(
                        el().h_full()
                            .grow(ratio * 100.0)
                            .radius(2.0)
                            .fill(p.accent.ink()),
                    )
                    .child(el().h_full().grow((1.0 - ratio) * 100.0)),
            );
        }
        let files = op
            .total
            .filter(|_| op.bytes.is_some() || op.pace.files_per_second.is_some())
            .map(|total| {
                crate::i18n::t_args(
                    &crate::i18n::plural_key("ops.progress.files", total),
                    &[("done", op.done.to_string()), ("total", total.to_string())],
                )
            });
        for (key, text) in [
            ("tasks/files", files),
            ("tasks/bytes", op.bytes_text()),
            ("tasks/pace", op.pace_text()),
        ] {
            if let Some(text) = text {
                body = body.child(
                    txt(text, TYPE_SMALL, p.text_secondary.ink())
                        .key(key)
                        .truncate(),
                );
            }
        }
        if op.cancellable {
            let id = op.id;
            let cancel = settings_look(appearance)
                .button(&t("ops.progress.cancel"), false)
                .key("tasks/running/cancel")
                .on_press(move |s: &mut AppState| s.cancel_operation(id));
            body = body.child(cancel.w_full());
        }
    }
    for op in s.waiting_ops.values() {
        let Some(waiting) = &op.waiting else {
            continue;
        };
        if any_shown {
            body = body.child(super::hairline(p.border_subtle.ink()));
        }
        any_shown = true;
        let id = op.id;
        let (title_key, hint_key) = if waiting.another {
            ("ops.waiting.another", "ops.waiting.another_hint")
        } else {
            ("ops.waiting.device", "ops.waiting.hint")
        };
        let message = t_args(title_key, &[("device", waiting.device.clone())]);
        let hint = t(hint_key);

        let mut card = col().key(format!("tasks/waiting/{id}")).w_full().gap(8.0);

        let mut header = row().w_full().gap(8.0).center_y().child(
            txt(op.operation.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        );
        if let Some(total) = op.total {
            header = header.child(mono(
                format!("{}/{}", op.done, total),
                TYPE_MONO,
                p.text_secondary.ink(),
            ));
        }
        card = card.child(header);

        if let Some(percent) = op.resolved_percent() {
            let ratio = percent.min(100) as f32 / 100.0;
            card = card.child(
                row()
                    .w_full()
                    .h(4.0)
                    .radius(2.0)
                    .fill(p.surface_active.ink())
                    .child(
                        el().h_full()
                            .grow(ratio * 100.0)
                            .radius(2.0)
                            .fill(p.warning.ink()),
                    )
                    .child(el().h_full().grow((1.0 - ratio) * 100.0)),
            );
        }

        if let Some(current) = &op.current {
            card = card.child(
                txt(current.clone(), TYPE_MICRO, p.text_muted.ink())
                    .w_full()
                    .truncate(),
            );
        }

        let callout = row()
            .key(format!("tasks/waiting/{id}/callout"))
            .w_full()
            .gap(8.0)
            .px(10.0)
            .py(8.0)
            .radius(theme::RADIUS_MD)
            .fill(p.warning.ink().alpha(0.10))
            .border(1.0, p.warning.ink().alpha(0.28))
            .child(
                el().pt(2.0)
                    .child(super::glyph(&icons::WARNING, 14.0, p.warning.ink())),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        txt(message, TYPE_SMALL_MEDIUM, p.text_primary.ink())
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        txt(hint, TYPE_MICRO, p.text_secondary.ink())
                            .w_full()
                            .wrap(),
                    ),
            );
        card = card.child(callout);

        let actions = row()
            .w_full()
            .justify_end()
            .gap(6.0)
            .child(
                compact_action_button(t("ops.progress.cancel"), appearance, false, move |s, _| {
                    s.cancel_operation(id);
                })
                .key(format!("tasks/waiting/{id}/cancel")),
            )
            .child(
                compact_action_button(
                    t("ops.waiting.skip_finish"),
                    appearance,
                    true,
                    move |s, _| {
                        s.finish_waiting_operation(id);
                    },
                )
                .key(format!("tasks/waiting/{id}/skip")),
            );
        card = card.child(actions);
        body = body.child(card);
    }
    if !any_shown {
        body = body.child(txt(t("tasks.empty"), TYPE_BODY, p.text_muted.ink()));
    }
    if m.status.queued > 0 {
        body = body.child(txt(
            format!("+{}", m.status.queued),
            TYPE_SMALL,
            p.text_secondary.ink(),
        ));
    }
    body = body
        .child(super::hairline(p.border_subtle.ink()))
        .child(verify_after_copy_toggle(s, appearance));
    if let Some(journal) = journal_section(s, appearance) {
        body = body
            .child(super::hairline(p.border_subtle.ink()))
            .child(journal);
    }

    col()
        .key("overlay/tasks")
        .pin(
            None,
            Some(crate::views::sizing::toolbar_bottom() + 8.0),
            Some(8.0),
            None,
        )
        .w(340.0)
        .padding(14.0)
        .gap(10.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("tasks.title"))
        .focus_return("status/tasks")
        .on_escape(|s: &mut AppState, _| s.shell.overlays.task_center = false)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(txt(t("tasks.title"), TYPE_SMALL_MEDIUM, p.text_primary.ink()).grow(1.0))
                .child(
                    row()
                        .key("tasks/close")
                        .size(24.0, 24.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .label(t("common.close"))
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(|s: &mut AppState, _: &mut Tx| {
                            s.shell.overlays.task_center = false
                        })
                        .child(super::glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
                ),
        )
        .child(body)
}

/// Compact button for inline task actions: the way forward, or a quiet way out.
fn compact_action_button(
    label: String,
    appearance: theme::Appearance,
    emphasized: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    settings_look(appearance)
        .small(
            &label,
            if emphasized {
                rune_settings::Tone::Soft
            } else {
                rune_settings::Tone::Quiet
            },
        )
        .on_press(on_press)
}

/// Compact toggle inside the Task Center for post-copy SHA-256 verification.
fn verify_after_copy_toggle(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let checked = s.verify_after_copy;
    let label = t("tasks.verify_after_copy");
    row()
        .key("tasks/verify-after-copy")
        .w_full()
        .h(26.0)
        .px(4.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("checkbox")
        .label(label.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut AppState, _: &mut Tx| s.toggle_verify_after_copy())
        .child(
            row()
                .size(14.0, 14.0)
                .center()
                .radius(theme::RADIUS_XS)
                .fill(if checked {
                    p.accent.ink()
                } else {
                    p.surface_inset.ink()
                })
                .border(
                    1.0,
                    if checked {
                        p.accent.ink()
                    } else {
                        p.border.ink()
                    },
                )
                .child(if checked {
                    txt("✓", TYPE_MICRO, p.text_on_accent.ink())
                } else {
                    el()
                }),
        )
        .child(
            txt(label, TYPE_SMALL, p.text_secondary.ink())
                .grow(1.0)
                .truncate(),
        )
}
// ---- operations, dialogs and the context menu ---------------------------------------

fn close_name_dialog(s: &mut AppState) {
    super::icon_overrides::cancel_dialog_image_job(s);
    if let Some(dialog) = s.shell.overlays.name_dialog.take() {
        super::icon_overrides::cleanup_unreferenced_files(s, &dialog.staged_images);
    }
}

#[derive(Clone, Copy)]
struct IconTileBehavior {
    clear_custom_image: bool,
    refocus_field: bool,
}

fn section_icon_tile(
    look: rune_settings::Look,
    key: String,
    label: String,
    icon_ref: &'static rune::Icon,
    selected: bool,
    target_icon: Option<&'static str>,
    behavior: IconTileBehavior,
) -> El {
    let fg = if selected { look.accent } else { look.muted };
    let bg = if selected {
        look.accent.alpha(0.16)
    } else {
        look.background
    };
    let border_color = if selected {
        look.accent
    } else {
        look.border.alpha(0.7)
    };
    let border_width = if selected { 1.5 } else { 1.0 };
    row()
        .key(key)
        .grow(1.0)
        .h(34.0)
        .center()
        .radius(6.0)
        .fill(bg)
        .border(border_width, border_color)
        .hover_fill(if selected {
            look.accent.alpha(0.20)
        } else {
            look.text.alpha(0.06)
        })
        .press_fill(look.accent.alpha(0.22))
        .focusable(true)
        .role("radio")
        .label(label.clone())
        .help(label)
        .a11y_selected(selected)
        .focus_ring(1.5, 1.0, look.accent)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            if behavior.clear_custom_image {
                super::icon_overrides::cancel_dialog_image_job(s);
            }
            if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
                dialog.icon = target_icon.map(str::to_owned);
                if behavior.clear_custom_image {
                    dialog.custom_image_file = None;
                    dialog.custom_image_preview = None;
                }
            }
            if behavior.refocus_field {
                tx.focus("name-dialog/field", false);
            }
        })
        .child(super::glyph(icon_ref, 16.0, fg))
}

fn custom_image_picker(look: rune_settings::Look, dialog: &NameDialog) -> El {
    let has_image = dialog.custom_image_file.is_some();
    let status = if has_image {
        t("sidebar.custom_image_active")
    } else {
        t("sidebar.icon_none")
    };
    let mut controls = row().w_full().px(12.0).py(8.0).gap(8.0).center_y();
    if let Some(crate::views::sidebar::RowIcon(pixels)) = &dialog.custom_image_preview {
        controls = controls.child(
            el().key("name-dialog/custom-image-preview")
                .size(24.0, 24.0)
                .radius(5.0)
                .pixels_fit(pixels, rune::SurfaceFit::Fit),
        );
    } else {
        controls = controls.child(
            row()
                .size(24.0, 24.0)
                .center()
                .radius(5.0)
                .fill(look.background)
                .border(1.0, look.border.alpha(0.7))
                .child(super::glyph(&icons::PHOTO, 14.0, look.muted)),
        );
    }
    controls = controls
        .child(
            rune::text(status)
                .font(rune_settings::BODY.family(look.family))
                .color(if has_image { look.text } else { look.muted })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            look.button(&t("sidebar.choose_image"), false)
                .key("name-dialog/choose-image")
                .h(28.0)
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    super::icon_overrides::open_pick_dialog_image(s);
                }),
        );
    if has_image {
        controls = controls.child(
            look.button(&t("sidebar.reset_image"), false)
                .key("name-dialog/reset-image")
                .h(28.0)
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    super::icon_overrides::cancel_dialog_image_job(s);
                    if let Some(d) = s.shell.overlays.name_dialog.as_mut() {
                        d.custom_image_file = None;
                        d.custom_image_preview = None;
                    }
                }),
        );
    }
    rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
        .key("name-dialog/image-picker")
        .child(
            row().w_full().px(14.0).py(6.0).gap(8.0).center_y().child(
                rune::text(t("sidebar.custom_image"))
                    .font(rune_settings::CAPTION.family(look.family))
                    .color(look.muted)
                    .grow(1.0),
            ),
        )
        .child(rune_settings::divider(look.border.alpha(0.6)))
        .child(controls)
}

fn section_icon_picker(
    look: rune_settings::Look,
    selected: Option<&str>,
    is_folder: bool,
    has_custom_image: bool,
    refocus_field: bool,
) -> El {
    let title = if is_folder {
        t("dialog.properties.folder_badge")
    } else {
        t("sidebar.icon")
    };
    let effective_selected = if !is_folder && has_custom_image {
        None
    } else {
        selected
    };
    let selected_label = if !is_folder && has_custom_image {
        t("sidebar.custom_image_active")
    } else {
        selected
            .and_then(|id| {
                super::sidebar_sections::SECTION_ICONS
                    .iter()
                    .find(|entry| entry.id == id)
            })
            .map(|entry| t(entry.label_key))
            .unwrap_or_else(|| t("sidebar.icon_none"))
    };

    let behavior = IconTileBehavior {
        clear_custom_image: !is_folder,
        refocus_field,
    };
    let mut tiles: Vec<El> = Vec::with_capacity(super::sidebar_sections::SECTION_ICONS.len() + 1);
    tiles.push(section_icon_tile(
        look,
        "name-dialog/icon/none".into(),
        t("sidebar.icon_none"),
        &icons::BAN,
        effective_selected.is_none() && (is_folder || !has_custom_image),
        None,
        behavior,
    ));
    for entry in super::sidebar_sections::SECTION_ICONS {
        tiles.push(section_icon_tile(
            look,
            format!("name-dialog/icon/{}", entry.id),
            t(entry.label_key),
            entry.icon,
            effective_selected == Some(entry.id),
            Some(entry.id),
            behavior,
        ));
    }

    let mut grid = col().w_full().px(12.0).py(8.0).gap(5.0);
    const ICON_COLS: usize = 8;
    for chunk in tiles.chunks(ICON_COLS) {
        let mut line = row().w_full().gap(5.0);
        for tile in chunk.iter().cloned() {
            line = line.child(tile);
        }
        for _ in chunk.len()..ICON_COLS {
            line = line.child(el().grow(1.0));
        }
        grid = grid.child(line);
    }

    rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
        .key("name-dialog/icon-picker")
        .child(
            row()
                .w_full()
                .px(14.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(
                    rune::text(title)
                        .font(rune_settings::CAPTION.family(look.family))
                        .color(look.muted)
                        .grow(1.0),
                )
                .child(
                    rune::text(selected_label)
                        .font(rune_settings::LABEL.family(look.family))
                        .color(look.text),
                ),
        )
        .child(rune_settings::divider(look.border.alpha(0.6)))
        .child(grid)
}

fn section_color_picker(
    look: rune_settings::Look,
    selected: Option<&str>,
    is_folder: bool,
    refocus_field: bool,
) -> El {
    let title = if is_folder {
        t("dialog.properties.folder_color")
    } else {
        t("sidebar.color")
    };
    let selected_label = selected
        .and_then(|hex| {
            super::sidebar_sections::COLOR_SWATCHES
                .iter()
                .find(|(code, _)| code.eq_ignore_ascii_case(hex))
        })
        .map(|(_, key)| t(key))
        .or_else(|| selected.map(str::to_owned))
        .unwrap_or_else(|| t("sidebar.color_default"));

    let mut swatches = row().w_full().px(12.0).py(8.0).gap(6.0).center_y();
    let default_selected = selected.is_none();
    swatches = swatches.child(
        row()
            .key("name-dialog/color/default")
            .size(24.0, 24.0)
            .center()
            .radius(12.0)
            .fill(look.background)
            .border(
                if default_selected { 2.0 } else { 1.0 },
                if default_selected {
                    look.accent
                } else {
                    look.border
                },
            )
            .focusable(true)
            .role("radio")
            .label(t("sidebar.color_default"))
            .help(t("sidebar.color_default"))
            .a11y_selected(default_selected)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
                    dialog.color = None;
                }
                if refocus_field {
                    tx.focus("name-dialog/field", false);
                }
            })
            .child(super::glyph(&icons::BAN, 12.0, look.muted)),
    );

    for (hex, label_key) in super::sidebar_sections::COLOR_SWATCHES {
        let is_selected = selected.is_some_and(|c| c.eq_ignore_ascii_case(hex));
        let swatch_color = theme::Color::parse_hex(hex)
            .map(theme::Color::to_rune)
            .unwrap_or(look.accent);
        let hex_owned = (*hex).to_owned();
        let label = t(label_key);
        swatches = swatches.child(
            row()
                .key(format!("name-dialog/color/{hex}"))
                .size(24.0, 24.0)
                .center()
                .radius(12.0)
                .fill(swatch_color)
                .border(
                    if is_selected { 2.5 } else { 1.0 },
                    if is_selected {
                        look.text
                    } else {
                        look.border.alpha(0.5)
                    },
                )
                .focusable(true)
                .role("radio")
                .label(label.clone())
                .help(label)
                .a11y_selected(is_selected)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    if let Some(dialog) = s.shell.overlays.name_dialog.as_mut() {
                        dialog.color = Some(hex_owned.clone());
                    }
                    if refocus_field {
                        tx.focus("name-dialog/field", false);
                    }
                }),
        );
    }

    rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
        .key("name-dialog/color-picker")
        .child(
            row()
                .w_full()
                .px(14.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(
                    rune::text(title)
                        .font(rune_settings::CAPTION.family(look.family))
                        .color(look.muted)
                        .grow(1.0),
                )
                .child(
                    rune::text(selected_label)
                        .font(rune_settings::LABEL.family(look.family))
                        .color(look.text),
                ),
        )
        .child(rune_settings::divider(look.border.alpha(0.6)))
        .child(swatches)
}

pub(super) fn inline_rename(s: &AppState, dialog: &NameDialog) -> bool {
    use cajonera_core::ViewMode;
    let NameKind::Rename(path) = &dialog.kind else {
        return false;
    };
    let Some(pane) = s.files_pane() else {
        return false;
    };
    let supported = match pane.mode() {
        ViewMode::Details | ViewMode::List => true,
        ViewMode::Grid => !pane.files().grid.is_grouped_overview(),
        _ => false,
    };
    supported && s.search.is_none() && pane.entries().iter().any(|e| e.path() == *path)
}

/// Lines the icon grid's rename field shows before it scrolls.
const GRID_RENAME_MAX_LINES: f32 = 8.;

/// Room the listing leaves below its last row, so a long name there can scroll into view.
pub(crate) fn rename_overflow(s: &AppState) -> f32 {
    match &s.shell.overlays.name_dialog {
        Some(NameDialog {
            kind: NameKind::Rename(_),
            ..
        }) => (GRID_RENAME_MAX_LINES - 2.) * TYPE_SMALL_MEDIUM.line_height,
        _ => 0.,
    }
}

pub(crate) fn rename_editor(s: &AppState, path: &std::path::Path) -> Option<El> {
    let dialog = s.shell.overlays.name_dialog.as_ref()?;
    if !matches!(&dialog.kind, NameKind::Rename(target) if target == path)
        || !inline_rename(s, dialog)
    {
        return None;
    }
    let look = settings_look(s.appearance());
    let grid = s.files_pane()?.mode() == cajonera_core::ViewMode::Grid;
    let field = rune::text_input(
        &dialog.text,
        if grid {
            TYPE_SMALL_MEDIUM.rune()
        } else {
            TYPE_SMALL.rune().family(look.family)
        },
    )
    .key("name-dialog/field")
    .min_w(0.0)
    .color(look.text)
    .autofocus()
    .label(dialog.title())
    .focus_ring(0.0, 0.0, look.accent)
    .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.overlays.name_dialog.as_mut()?.text))
    .on_submit(commit_name_dialog);
    let container = (if grid { col() } else { row() })
        .key("rename-inline")
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            s.shell.overlays.name_dialog = None;
            focus_file_view(s, tx);
        })
        .motion(rune::Spring::NONE)
        .frame_motion(rune::Anim::INSTANT);
    let (container, field) = if grid {
        let field = field
            .w_full()
            .align(rune::Align::Center)
            .wrap_anywhere()
            .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx| {
                if ev.key != rune::Key::Enter {
                    return false;
                }
                commit_name_dialog(s, tx);
                true
            });
        // The cell has room for two lines: a longer name grows over the tiles
        // below instead of shrinking to fit, and scrolls past the cap.
        let container = container
            .shrink_by(0.)
            .max_h(GRID_RENAME_MAX_LINES * TYPE_SMALL_MEDIUM.line_height)
            .radius(3.)
            .outline(1., 1., look.accent)
            .fill(look.background)
            .scroll(rune::ScrollSpec::default());
        (container, field)
    } else {
        (
            container
                .h(22.0)
                .clip_rounded(5.0)
                .px(4.0)
                .center_y()
                .radius(5.0)
                .fill(look.background)
                .border(1.0, look.accent),
            field.grow(1.).single_line().h(18.).pt(1.),
        )
    };
    Some(
        container.child(field.on_focus_change(|s: &mut AppState, focused, _| {
            if !focused
                && matches!(
                    s.shell.overlays.name_dialog.as_ref().map(|d| &d.kind),
                    Some(NameKind::Rename(_))
                )
            {
                s.shell.overlays.name_dialog = None;
            }
        })),
    )
}

fn name_field(dialog: &NameDialog, appearance: theme::Appearance) -> El {
    let look = settings_look(appearance);
    rune::text_input(&dialog.text, rune_settings::BODY.family(look.family))
        .key("name-dialog/field")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(23.0)
        // Verified by headless caret measurement: centres glyph & caret in the 34pt box.
        .pt(3.5)
        .color(look.text)
        .autofocus()
        .label(dialog.title())
        .focus_ring(1.0, 1.0, look.accent)
        .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.overlays.name_dialog.as_mut()?.text))
        .on_submit(commit_name_dialog)
}

pub(super) fn name_dialog_overlay(
    dialog: &NameDialog,
    appearance: theme::Appearance,
    sidebar_accent: Option<&str>,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let title = dialog.title();
    let is_section = matches!(
        dialog.kind,
        NameKind::NewSidebarSection | NameKind::RenameSidebarSection(_)
    );
    let folder_edit_alias = match &dialog.kind {
        NameKind::EditFolder { edit_alias, .. } => Some(*edit_alias),
        _ => None,
    };
    let is_folder = folder_edit_alias.is_some();
    let has_text_field = !is_folder || folder_edit_alias == Some(true);
    let selected_icon = dialog.icon.as_deref();
    let selected_color = dialog.color.as_deref();
    let has_custom_image = dialog.custom_image_file.is_some();
    let preview_icon_color = selected_color
        .and_then(theme::Color::parse_hex)
        .or_else(|| sidebar_accent.and_then(theme::Color::parse_hex))
        .map(theme::Color::to_rune)
        .unwrap_or(look.accent);

    let folder_preview_art = || -> El {
        let base_color = selected_color
            .and_then(theme::Color::parse_hex)
            .unwrap_or_else(|| p.icon_accent());
        let style = super::icon_overrides::folder::FolderStyle {
            color: Some(base_color),
            badge: super::sidebar_sections::resolve_icon(selected_icon),
        };
        let art = if let Some(crate::views::sidebar::RowIcon(pixels)) = &dialog.custom_image_preview
        {
            el().size(20.0, 20.0)
                .radius(4.0)
                .pixels_fit(pixels, rune::SurfaceFit::Fit)
        } else {
            super::glyph(&icons::FOLDER_SOLID, 20.0, base_color.ink())
        };
        style.decorate(art, 20.0, &p)
    };

    let mut input = name_field(dialog, appearance);
    if let NameKind::Filter(mode, ..) = dialog.kind {
        let hint = match mode {
            "date" => "2026-01-01 .. 2026-01-31".to_owned(),
            "size" => "1 MiB .. 100 MiB".to_owned(),
            _ => t("range.name"),
        };
        input = input.placeholder(hint, look.muted);
    }
    if is_section {
        input = input.placeholder(t("sidebar.section_name_placeholder"), look.muted);
    } else if let NameKind::EditFolder { path, .. } = &dialog.kind {
        let fallback = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        input = input.placeholder(fallback, look.muted);
    }

    let mut input_box = row()
        .key("name-dialog/field/container")
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .fill(look.background)
        .border(1.0, look.border);
    if is_section {
        if let Some(crate::views::sidebar::RowIcon(pixels)) = &dialog.custom_image_preview {
            input_box = input_box.child(
                el().size(16.0, 16.0)
                    .radius(3.0)
                    .pixels_fit(pixels, rune::SurfaceFit::Fit),
            );
        } else if let Some(icon_ref) = super::sidebar_sections::resolve_icon(selected_icon) {
            input_box = input_box.child(super::glyph(icon_ref, 14.0, preview_icon_color));
        }
    } else if is_folder {
        input_box = input_box.child(folder_preview_art());
    }
    let input_box = input_box.child(input);

    let cancel = rune_settings::press(
        look.toned(&t("common.cancel"), rune_settings::Tone::Quiet)
            .key("name-dialog/cancel"),
        |s: &mut AppState, tx: &mut Tx| {
            close_name_dialog(s);
            focus_file_view(s, tx);
        },
    );
    let ok = rune_settings::press(
        look.button(&t("common.ok"), true)
            .key("name-dialog/ok")
            .default_button(),
        |s: &mut AppState, tx: &mut Tx| commit_name_dialog(s, tx),
    );

    let mut body = col().w_full().gap(10.0);
    if is_section {
        let name_group =
            rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
                .child(rune_settings::header(
                    &t("sidebar.section_name"),
                    look.muted,
                    look.family,
                ))
                .child(rune_settings::divider(look.border.alpha(0.6)))
                .child(col().w_full().px(12.0).py(8.0).child(input_box));
        body = body
            .child(name_group)
            .child(custom_image_picker(look, dialog))
            .child(section_icon_picker(
                look,
                selected_icon,
                false,
                has_custom_image,
                true,
            ))
            .child(section_color_picker(look, selected_color, false, true));
    } else if is_folder {
        let top_group = if folder_edit_alias == Some(true) {
            rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0)
                .child(rune_settings::header(
                    &t("sidebar.folder_alias"),
                    look.muted,
                    look.family,
                ))
                .child(rune_settings::divider(look.border.alpha(0.6)))
                .child(col().w_full().px(12.0).py(8.0).child(input_box))
        } else {
            rune_settings::card(look.background.mix(look.surface, 0.45), look.border, 1.0).child(
                row()
                    .key("name-dialog/folder-preview")
                    .w_full()
                    .px(12.0)
                    .py(10.0)
                    .gap(10.0)
                    .center_y()
                    .child(folder_preview_art())
                    .child(
                        rune::text(dialog.text.text.clone())
                            .font(rune_settings::BODY.family(look.family))
                            .color(look.text)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            )
        };
        body = body
            .child(top_group)
            .child(custom_image_picker(look, dialog))
            .child(section_icon_picker(
                look,
                selected_icon,
                true,
                has_custom_image,
                has_text_field,
            ))
            .child(section_color_picker(
                look,
                selected_color,
                true,
                has_text_field,
            ));
    } else {
        if let NameKind::Filter(mode, names, error) = &dialog.kind {
            if !names.is_empty() && *mode == "load" {
                let mut list = col()
                    .key("filter/presets")
                    .w_full()
                    .h((names.len() as f32 * 40.).min(240.))
                    .gap(4.)
                    .scroll(rune::ScrollSpec::default());
                for name in names {
                    let load = name.clone();
                    let remove = name.clone();
                    list = list.child(
                        row()
                            .gap(6.)
                            .w_full()
                            .child(
                                text_button(name.clone(), appearance, false, move |s, tx| {
                                    filter_dialog::commit(s, "load", &load, tx)
                                })
                                .grow(1.),
                            )
                            .child(
                                settings_look(appearance)
                                    .row_action(&t("range.delete"), &icons::TRASH)
                                    .on_press(move |s: &mut AppState, tx: &mut Tx| {
                                        filter_dialog::commit(s, "delete", &remove, tx)
                                    }),
                            ),
                    );
                }
                body = body.child(list);
            }
            if *error {
                body = body.child(txt(t("range.error"), TYPE_BODY, p.text_primary.ink()));
            }
        }
        body = body.child(input_box);
    }

    el().key("overlay/name")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/name/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key("name-dialog")
                .w(420.0)
                .padding(16.0)
                .gap(10.0)
                .shadow(8.0, 28.0, rune::Color::BLACK.alpha(0.32))
                .role("dialog")
                .label(title.clone())
                .modal(true, close_name_dialog)
                .child(
                    rune::text(title)
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text),
                )
                .child(body)
                .child(rune_settings::divider(look.border))
                .child(look.bar("").child(cancel).child(ok)),
        )
}

pub(super) fn confirm_overlay(dialog: &ConfirmDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let danger = matches!(
        dialog.action,
        ConfirmCmd::DeleteSelection
            | ConfirmCmd::DeleteSidebarSection
            | ConfirmCmd::PickerOverwrite
            | ConfirmCmd::AdminPermanentDelete
            | ConfirmCmd::CloseWindow
    );
    // Beside a red button Return presses Cancel, so there it keeps a shape.
    let tone = if danger {
        rune_settings::Tone::Soft
    } else {
        rune_settings::Tone::Quiet
    };
    // "Cancel" next to "Close and Cancel" would not say which one keeps the copy going.
    let keep = if dialog.action == ConfirmCmd::CloseWindow {
        "window.close_ops.keep"
    } else {
        "common.cancel"
    };
    let cancel = settings_look(appearance)
        .toned(&t(keep), tone)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            let was_picker = s
                .shell
                .overlays
                .confirm
                .as_ref()
                .is_some_and(|d| d.action == ConfirmCmd::PickerOverwrite);
            s.shell.overlays.confirm = None;
            if was_picker {
                tx.focus_when_shown(crate::picker::SAVE_NAME_KEY, true);
            } else if s.clean.open {
                super::clean::disk_usage::focus(tx);
            } else {
                focus_file_view(s, tx);
            }
        })
        .key("confirm/cancel");
    let cancel = if danger {
        cancel.autofocus().default_button()
    } else {
        cancel
    };
    let on_confirm = |s: &mut AppState, tx: &mut Tx| {
        if let Some(dialog) = s.shell.overlays.confirm.take() {
            match dialog.action {
                ConfirmCmd::TrashSelection => {
                    s.trash_targets(dialog.targets);
                }
                ConfirmCmd::TrashDiskUsage => {
                    for path in dialog.targets {
                        super::clean::disk_usage::trash(s, path);
                    }
                    super::clean::disk_usage::focus(tx);
                    return;
                }
                ConfirmCmd::DeleteSelection => {
                    s.delete_targets(dialog.targets);
                }
                ConfirmCmd::UnmountDevices => super::devices::run_unmounts(s, dialog.targets),
                ConfirmCmd::EjectDevices => super::devices::run_ejects(s, dialog.targets),
                ConfirmCmd::DeleteSidebarSection => {
                    if let Some(raw) = dialog.arg.as_deref() {
                        super::sidebar_sections::delete_section(s, raw);
                    }
                }
                ConfirmCmd::PickerOverwrite => {
                    if let Some(target) = dialog.targets.into_iter().next() {
                        crate::picker::confirm_overwrite(s, target);
                    }
                    return;
                }
                ConfirmCmd::AdminPermanentDelete => {
                    if let Some(request) = dialog.admin_request {
                        s.run_admin_op(t("ops.delete"), request);
                    }
                }
                ConfirmCmd::CloseWindow => {
                    let ids: Vec<u64> = s.ops.keys().copied().collect();
                    for id in ids {
                        s.cancel_operation(id);
                    }
                    s.force_close = true;
                    tx.close_window();
                    return;
                }
                ConfirmCmd::None => {}
            }
        }
        focus_file_view(s, tx);
    };
    let confirm = if danger {
        super::layout::danger_text_button(dialog.confirm.clone(), appearance, on_confirm)
            .key("confirm/ok")
    } else {
        text_button(dialog.confirm.clone(), appearance, true, on_confirm)
            .key("confirm/ok")
            .autofocus()
            .default_button()
    };

    el().key("overlay/confirm")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/confirm/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("confirm-dialog")
                .w(420.0)
                .padding(20.0)
                .gap(12.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(dialog.title.clone())
                .modal(true, |s: &mut AppState| s.shell.overlays.confirm = None)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(super::glyph(&icons::WARNING, 16.0, p.danger.ink()))
                        .child(txt(
                            dialog.title.clone(),
                            TYPE_HEADING,
                            p.text_primary.ink(),
                        )),
                )
                .child(txt(dialog.message.clone(), TYPE_BODY, p.text_secondary.ink()).wrap())
                .child(row().justify_end().gap(8.0).child(cancel).child(confirm)),
        )
}

// ---- operation error summary ---------------------------------------------------------

/// Modal summary shown when a file operation finishes with errors. Offers normal retry of
/// failed items and, on Linux when `pkexec` is available and items failed with
/// `EACCES`/`EPERM`, punctual administrator retry (or confirmed permanent delete when
/// Move to Trash failed on system files).
pub(super) fn op_error_summary_overlay(
    summary: &OpErrorSummary,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let title = t_args(
        "ops.error.summary_title",
        &[("operation", summary.operation.clone())],
    );
    let counts = t_args(
        "ops.progress.done",
        &[
            ("completed", summary.completed.to_string()),
            ("failed", summary.errors.len().to_string()),
        ],
    );

    let mut list = col()
        .key("op-error-summary/list")
        .w_full()
        .gap(6.0)
        .max_h(220.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (idx, item) in summary.errors.iter().take(50).enumerate() {
        let path_text = item.path.display().to_string();
        let note = item.note.as_ref().map(|note| {
            txt(note.clone(), TYPE_SMALL, p.text_secondary.ink())
                .key(format!("op-error-summary/note-{idx}"))
                .w_full()
                .wrap()
        });
        list = list.child(
            col()
                .key(format!("op-error-summary/item-{idx}"))
                .w_full()
                .gap(2.0)
                .px(8.0)
                .py(6.0)
                .radius(theme::RADIUS_SM)
                .fill(p.surface.ink())
                .child(
                    mono(path_text, TYPE_MONO, p.text_primary.ink())
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(
                    txt(item.message.clone(), TYPE_SMALL, p.danger.ink())
                        .w_full()
                        .wrap(),
                )
                .children(note),
        );
    }
    if summary.errors.len() > 50 {
        list = list.child(txt(
            format!("+{}", summary.errors.len() - 50),
            TYPE_MICRO,
            p.text_muted.ink(),
        ));
    }

    let mut actions = row().justify_end().gap(8.0).child(
        super::layout::quiet_button(t("common.close"), appearance, |s, tx| {
            s.shell.overlays.op_error_summary = None;
            focus_file_view(s, tx);
        })
        .key("op-error-summary/close")
        .autofocus(),
    );

    let can_retry = !summary.retry_requests.is_empty();
    if let Some(plan) = &summary.admin_plan {
        if plan.requires_permanent_delete_confirm {
            // It asks first, and that question has the red button.
            let delete_btn = text_button(
                t("ops.admin.delete_as_admin"),
                appearance,
                false,
                |s, tx| {
                    if let Some(summary) = s.shell.overlays.op_error_summary.take()
                        && let Some(plan) = summary.admin_plan
                    {
                        let count = plan.affected_paths.len();
                        let preview: Vec<String> = plan
                            .affected_paths
                            .iter()
                            .take(3)
                            .map(|p| p.display().to_string())
                            .collect();
                        let message = t_args(
                            "ops.admin.delete_confirm_message",
                            &[("count", count.to_string()), ("items", preview.join("\n"))],
                        );
                        s.shell.overlays.confirm = Some(ConfirmDialog {
                            title: t("ops.admin.delete_confirm_title"),
                            message,
                            confirm: t("ops.admin.delete_confirm_button"),
                            action: ConfirmCmd::AdminPermanentDelete,
                            targets: plan.affected_paths,
                            arg: None,
                            admin_request: Some(plan.request),
                        });
                        tx.focus_when_shown("confirm/cancel", true);
                    }
                },
            )
            .key("op-error-summary/delete-admin");
            actions = actions.child(delete_btn);
        } else {
            actions = actions.child(
                text_button(
                    t("ops.admin.retry_as_admin"),
                    appearance,
                    !can_retry,
                    |s, tx| {
                        if let Some(summary) = s.shell.overlays.op_error_summary.take()
                            && let Some(plan) = summary.admin_plan
                        {
                            s.run_admin_op(summary.operation, plan.request);
                        }
                        focus_file_view(s, tx);
                    },
                )
                .key("op-error-summary/retry-admin"),
            );
        }
    }

    // Trying again is the main way on, so it closes the row.
    if can_retry {
        actions = actions.child(
            text_button(
                t(if summary.errors.len() == 1 {
                    "common.retry"
                } else {
                    "ops.progress.retry_failed"
                }),
                appearance,
                true,
                |s, tx| {
                    if let Some(summary) = s.shell.overlays.op_error_summary.take() {
                        for request in summary.retry_requests {
                            s.run_op(request);
                        }
                    }
                    focus_file_view(s, tx);
                },
            )
            .key("op-error-summary/retry"),
        );
    }

    el().key("overlay/op-error-summary")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/op-error-summary/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("op-error-summary-dialog")
                .w(500.0)
                .padding(20.0)
                .gap(12.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(title.clone())
                .modal(true, |s: &mut AppState| {
                    s.shell.overlays.op_error_summary = None
                })
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(super::glyph(&icons::WARNING, 16.0, p.danger.ink()))
                        .child(txt(title, TYPE_HEADING, p.text_primary.ink())),
                )
                .child(txt(counts, TYPE_BODY, p.text_secondary.ink()))
                .child(list)
                .child(actions),
        )
}

// ---- journal recovery ----------------------------------------------------------------

/// Recovered operations from the previous run: interrupted jobs, pending case-only
/// renames (never deleted) and the entry point to the confirmed cleanup.
pub(super) fn journal_section(s: &AppState, appearance: theme::Appearance) -> Option<El> {
    let ops = s.recovered_operations();
    let pending = s.journal_pending_renames();
    if ops.is_empty() && pending == 0 {
        return None;
    }
    let p = appearance.palette();
    let has_leftovers = s.journal_has_leftovers();
    let mut section = col().key("tasks/journal").w_full().gap(6.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(super::glyph(&icons::WARNING, 14.0, p.warning.ink()))
            .child(txt(t("journal.title"), TYPE_SMALL_MEDIUM, p.text_primary.ink()).grow(1.0)),
    );
    if has_leftovers {
        if let Some(paths) = &s.paths {
            section = section.child(
                txt(
                    t_args(
                        "session.interrupted",
                        &[("path", paths.journal_dir().display().to_string())],
                    ),
                    TYPE_MICRO,
                    p.text_muted.ink(),
                )
                .wrap(),
            );
        }
    } else {
        section =
            section.child(txt(t("journal.no_leftovers"), TYPE_MICRO, p.text_muted.ink()).wrap());
    }
    for op in ops.iter().take(6) {
        let source = op
            .sources
            .first()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let mut line = row()
            .key(format!("tasks/journal/op-{}", op.id.0))
            .w_full()
            .gap(6.0)
            .center_y()
            .child(txt(op.kind.clone(), TYPE_SMALL, p.text_secondary.ink()).shrink());
        if !source.is_empty() {
            line = line.child(
                mono(source, TYPE_MONO, p.text_primary.ink())
                    .shrink()
                    .truncate(),
            );
        }
        if !op.leftover_temps.is_empty() {
            line = line.child(super::badge(
                appearance,
                op.leftover_temps.len() as u32,
                false,
            ));
        }
        section = section.child(line);
    }
    if ops.len() > 6 {
        section = section.child(txt(
            format!("+{}", ops.len() - 6),
            TYPE_MICRO,
            p.text_muted.ink(),
        ));
    }
    if pending > 0 {
        section = section.child(
            row()
                .key("tasks/journal/pending")
                .w_full()
                .gap(6.0)
                .child(super::glyph(&icons::WARNING, 12.0, p.danger.ink()))
                .child(
                    txt(
                        i18n::plural("journal.pending_renames", pending as u64),
                        TYPE_MICRO,
                        p.danger.ink(),
                    )
                    .wrap(),
                ),
        );
    }
    let action = if has_leftovers {
        compact_action_button(
            t("journal.review"),
            appearance,
            true,
            |s: &mut AppState, tx: &mut Tx| {
                if s.request_journal_cleanup() {
                    tx.focus_when_shown("journal/confirm/clean", true);
                }
            },
        )
        .key("tasks/journal/clean")
    } else {
        compact_action_button(
            t("journal.dismiss"),
            appearance,
            true,
            |s: &mut AppState, tx: &mut Tx| {
                let cleared = s.dismiss_journal_recovery();
                s.set_status(i18n::plural("journal.dismissed", cleared as u64));
                if s.shell.status.operation.is_none() {
                    s.shell.overlays.task_center = false;
                }
                focus_file_view(s, tx);
            },
        )
        .key("tasks/journal/clean")
    };
    section = section.child(row().justify_end().child(action));
    Some(section)
}

/// Confirmation for the journal cleanup. Only this dialog can delete anything, and
/// only after the user pressed Review and then Clean Up.
pub(super) fn journal_cleanup_overlay(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let candidates = s.journal_cleanup_candidates();
    let pending = s.journal_pending_renames();

    let mut list = col()
        .key("journal/candidates")
        .w_full()
        .gap(2.0)
        .max_h(140.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if !candidates.is_empty() {
        for path in candidates.iter().take(8) {
            list = list
                .child(mono(path.display().to_string(), TYPE_MONO, p.text_muted.ink()).truncate());
        }
        if candidates.len() > 8 {
            list = list.child(txt(
                format!("+{}", candidates.len() - 8),
                TYPE_MICRO,
                p.text_muted.ink(),
            ));
        }
    }

    let cancel = text_button(t("journal.later"), appearance, false, |s, _| {
        s.cancel_journal_cleanup()
    })
    .key("journal/confirm/cancel")
    .autofocus()
    .default_button();
    let clean = super::layout::danger_text_button(t("journal.confirm"), appearance, |s, tx| {
        let (removed, cleared) = s.confirm_journal_cleanup();
        s.set_status(t_args(
            "journal.cleaned",
            &[
                ("removed", removed.to_string()),
                ("cleared", cleared.to_string()),
            ],
        ));
        focus_file_view(s, tx);
    })
    .key("journal/confirm/clean");

    el().key("overlay/journal")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/journal/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("journal-dialog")
                .w(480.0)
                .padding(20.0)
                .gap(10.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(t("journal.confirm_title"))
                .modal(true, |s: &mut AppState| s.cancel_journal_cleanup())
                .focus_return("tasks/journal/clean")
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(super::glyph(&icons::WARNING, 16.0, p.warning.ink()))
                        .child(txt(
                            t("journal.confirm_title"),
                            TYPE_HEADING,
                            p.text_primary.ink(),
                        )),
                )
                .child(
                    txt(
                        t("journal.confirm_message"),
                        TYPE_BODY,
                        p.text_secondary.ink(),
                    )
                    .wrap(),
                )
                .child(txt(
                    i18n::plural("journal.candidates", candidates.len() as u64),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(list)
                .child(if pending > 0 {
                    txt(
                        i18n::plural("journal.pending_renames", pending as u64),
                        TYPE_SMALL,
                        p.danger.ink(),
                    )
                    .wrap()
                } else {
                    el()
                })
                .child(row().justify_end().gap(8.0).child(cancel).child(clean)),
        )
}

// ---- search results ------------------------------------------------------------------

/// Icon representing one search result category in its section header.
const fn category_icon(category: SearchCategory) -> &'static rune::Icon {
    match category {
        SearchCategory::Folders => &icons::FOLDER,
        SearchCategory::Images => &icons::PHOTO,
        SearchCategory::Documents => &icons::DOCUMENT,
        SearchCategory::Videos => &icons::PHOTO,
        SearchCategory::Audio => &icons::DETAILS,
        SearchCategory::Archives => &icons::ARCHIVE,
        SearchCategory::Other => &icons::DETAILS,
    }
}

/// Handle keyboard navigation inside the categorized search results list,
/// seamlessly skipping over category section headers.
pub(super) fn search_results_key(
    s: &mut AppState,
    ev: &KeyEvent,
    row_height: f32,
    tx: &mut Tx,
) -> bool {
    let outcome = {
        let Some(search) = &s.search else {
            return false;
        };
        let page = if search.viewport_h > 0.0 {
            files::page_rows(search.viewport_h, row_height)
        } else {
            8
        };
        handle_search_key(&search.rows, search.cursor_row(), ev, page)
    };
    match outcome {
        SearchKeyOutcome::Ignored => false,
        SearchKeyOutcome::Moved(row) => {
            if let Some(key) = s
                .search
                .as_mut()
                .and_then(|search| search.set_cursor_row(row))
            {
                tx.scroll_into_view_in("search/scroll", key);
            }
            true
        }
        SearchKeyOutcome::Open(hit_index) => {
            s.open_search_hit(hit_index);
            true
        }
        SearchKeyOutcome::OpenNewTab(hit_index) => {
            s.open_search_hit_in_new_tab(hit_index);
            true
        }
        SearchKeyOutcome::RevealParent(hit_index) => {
            s.reveal_search_hit(hit_index);
            true
        }
        SearchKeyOutcome::Cancel => {
            s.clear_search();
            tx.focus("toolbar/search", true);
            true
        }
    }
}

/// The recursive search results: a categorized virtualized list under the toolbar,
/// driven by the AppState search model.
pub(super) fn search_results_body(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let hits = s.search_hits();
    let count = hits.len();
    let rows_len = s.search_rows().len();
    let rows_version = s.search.as_ref().map_or(0, |search| search.rows_version);
    let query = s.search_query().unwrap_or_default().to_owned();
    let done = s.search_done();
    let outcome = s.search.as_ref().and_then(|search| search.outcome.clone());
    let root = s
        .search
        .as_ref()
        .map(|search| search.root.clone())
        .unwrap_or_default();
    let active_hit_index = s.search.as_ref().and_then(|search| {
        let row = search.cursor_row()?;
        search.rows.get(row)?.hit_index()
    });
    // Design B rows: a hit below the search root shows its parent folder on
    // a second small line, so the list grows taller rows only then. The
    // virtual list has one fixed row height, so it is tall for the whole
    // list when any hit is below the root.
    let two_line = s
        .search
        .as_ref()
        .is_some_and(|search| search.has_nested_hits);
    let row_height = if two_line { 40.0 } else { 28.0 };

    // Design B: results occupy the pane's main area (layout renders this
    // body in place of the file view), so there is no floating card, no
    // duplicated query title and no close button here. While streaming, one
    // slim status line carries the stop affordance.
    let mut body = col()
        .key("search/results")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .role("listbox")
        .label(t("search.open"))
        .focus_return("toolbar/search")
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            search_results_key(s, ev, row_height, tx)
        })
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            s.clear_search();
            tx.focus("toolbar/search", true);
        });
    if let Some(hit_index) = active_hit_index {
        body = body.active_descendant(format!("search/hit/{hit_index}"));
    }
    if !done {
        body = body.child(
            row()
                .key("search/status")
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .child(super::glyph(&icons::RELOAD, 12.0, p.accent.ink()))
                .child(txt(t("search.searching"), TYPE_MICRO, p.text_muted.ink()))
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("search/stop")
                        .h(20.0)
                        .px(6.0)
                        .center_y()
                        .radius(theme::RADIUS_XS)
                        .focusable(true)
                        .role("button")
                        .label(t("search.stop"))
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(|s: &mut AppState, _: &mut Tx| {
                            if let Some(search) = &s.search {
                                s.send(Command::CancelSearch { id: search.id });
                            }
                        })
                        .child(txt(t("search.stop"), TYPE_MICRO, p.text_secondary.ink())),
                ),
        );
    }

    if count == 0 || rows_len == 0 {
        // While searching, the status row above already announces progress.
        if done {
            body =
                body.child(crate::views::files::empty::no_results(&p, &query).key("search/empty"));
        }
    } else {
        let row_root = root.clone();
        let rows = col()
            .key("search/rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                rows_len,
                row_height,
                |s: &AppState, i| match s.search_rows().get(i).copied() {
                    Some(SearchRow::Header { category, .. }) => {
                        std::borrow::Cow::Borrowed(category.header_key())
                    }
                    Some(SearchRow::Hit { hit_index, .. }) => s
                        .search_hits()
                        .get(hit_index)
                        .map(|hit| hit.path.to_string_lossy())
                        .unwrap_or_default(),
                    None => std::borrow::Cow::Borrowed(""),
                },
                move |s: &AppState, i| match s.search_rows().get(i).copied() {
                    Some(SearchRow::Header { category, count }) => {
                        search_category_header_row(category, count, row_height, appearance)
                    }
                    Some(SearchRow::Hit {
                        hit_index,
                        category,
                    }) => match s.search_hits().get(hit_index) {
                        Some(hit) => {
                            let selected = s
                                .search
                                .as_ref()
                                .and_then(|search| search.cursor_path.as_deref())
                                == Some(hit.path.as_path());
                            search_hit_row(
                                s, hit_index, hit, category, &row_root, two_line, selected,
                                appearance,
                            )
                        }
                        None => row().h(row_height),
                    },
                    None => row().h(row_height),
                },
            )
            .virtual_rows_version(rows_version)
            .on_visible_rows(|s: &mut AppState, range| {
                s.search
                    .as_mut()
                    .is_some_and(|search| search.set_visible_rows(range))
            });
        body = body.child(
            col()
                .key("search/scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_layout(|s: &mut AppState, rect: [f32; 4]| {
                    if let Some(search) = &mut s.search {
                        search.update_viewport(rect[3]);
                    }
                })
                .child(rows)
                .scroll_bar_styled(p.scroll_bar_style()),
        );
    }

    if done && let Some(outcome) = outcome {
        match outcome {
            cajonera_core::SearchOutcome::Completed { errors, capped } => {
                if capped {
                    body = body.child(
                        txt(
                            t_args("search.capped", &[("count", count.to_string())]),
                            TYPE_MICRO,
                            p.text_muted.ink(),
                        )
                        .px(8.0)
                        .py(4.0),
                    );
                }
                if errors > 0 {
                    body = body.child(
                        txt(t("search.errors"), TYPE_MICRO, p.warning.ink())
                            .px(8.0)
                            .py(4.0),
                    );
                }
            }
            cajonera_core::SearchOutcome::Failed(error) => {
                body = body.child(
                    txt(error.to_string(), TYPE_MICRO, p.danger.ink())
                        .px(8.0)
                        .py(4.0)
                        .wrap(),
                );
            }
            cajonera_core::SearchOutcome::Cancelled => {}
        }
    }
    body
}

/// Non-interactive category section header row with localized label and hit count.
fn search_category_header_row(
    category: SearchCategory,
    count: usize,
    row_height: f32,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let label = t(category.label_key());
    let icon_color = if category == SearchCategory::Folders {
        p.accent.ink()
    } else {
        p.text_muted.ink()
    };
    row()
        .key(category.header_key())
        .w_full()
        .h(row_height)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .role("heading")
        .label(label.clone())
        .child(super::glyph(category_icon(category), 12.0, icon_color).a11y_hidden())
        .child(txt(label, TYPE_SMALL_MEDIUM, p.text_secondary.ink()).truncate())
        .child(
            super::badge(appearance, count as u32, false)
                .key(format!("{}/count", category.header_key())),
        )
}

/// Parent folder of a hit relative to the search root (design B second
/// line). `None` when the hit sits directly in the root; the full parent
/// path when it cannot be made relative.
fn parent_relative(root: &std::path::Path, hit: &cajonera_core::SearchHit) -> Option<String> {
    let parent = hit.path.parent()?;
    match parent.strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => None,
        Ok(rel) => Some(rel.display().to_string()),
        Err(_) => Some(parent.display().to_string()),
    }
}

/// A hit seen as a listing entry, so result rows reuse the main view's
/// themed/thumbnail/placeholder icon logic. The MIME type is guessed from
/// the path extension, mirroring how core metadata builds it.
pub(crate) fn hit_entry(hit: &cajonera_core::SearchHit) -> cajonera_core::FileEntry {
    let mime_text = match hit.kind {
        cajonera_core::EntryKind::Dir => Some("inode/directory".to_owned()),
        cajonera_core::EntryKind::Symlink => Some("inode/symlink".to_owned()),
        cajonera_core::EntryKind::File => mime_guess::from_path(&hit.path)
            .first()
            .map(|found| found.essence_str().to_owned()),
        cajonera_core::EntryKind::Other => None,
    };
    cajonera_core::FileEntry {
        readonly: hit.metadata.as_ref().is_some_and(|m| m.readonly),
        id: 0,
        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(hit.path.clone()))).0,
        name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(hit.path.clone()))).1,
        kind: hit.kind,
        hidden: hit.hidden,
        size: hit.metadata.as_ref().and_then(|m| m.size),
        modified: hit.metadata.as_ref().and_then(|m| m.modified),
        mime: mime_text.map(|text| cajonera_core::MimeInfo {
            mime: text.into(),
            source: cajonera_core::MimeSource::Extension,
        }),
        icon: Default::default(),
        meta: cajonera_core::MetaState::Ready,
        extra: None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn search_hit_row(
    s: &AppState,
    index: usize,
    hit: &cajonera_core::SearchHit,
    category: SearchCategory,
    root: &std::path::Path,
    two_line: bool,
    selected: bool,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let name = hit.name.to_string_lossy().into_owned();
    let parent = parent_relative(root, hit);
    let mut texts = col()
        .gap(1.0)
        .child(txt(name.clone(), TYPE_BODY, p.text_primary.ink()).shrink());
    if let Some(rel) = &parent {
        texts = texts.child(
            txt(rel.clone(), TYPE_MICRO, p.text_muted.ink())
                .key(format!("search/hit/{index}/parent"))
                .shrink()
                .truncate(),
        );
    }
    let slot_size = if two_line { 28.0 } else { 22.0 };
    let icon_size = if category == SearchCategory::Images {
        slot_size
    } else {
        20.0
    };
    let path = hit.path.clone();
    let mut hit_row = row()
        .key(format!("search/hit/{index}"))
        .h(if two_line { 40.0 } else { 28.0 })
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .role("option")
        .a11y_selected(selected)
        .label(name)
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            if let Some(search) = &mut s.search {
                search.cursor_path = Some(path.clone());
            }
            let mods = tx.mods();
            if mods.ctrl || mods.cmd {
                s.open_search_hit_in_new_tab(index);
            } else if mods.shift {
                s.reveal_search_hit(index);
            } else {
                s.open_search_hit(index);
            }
        })
        .child(
            row().size(slot_size, slot_size).center().child(
                files::entry_icon(s, &hit_entry(hit), icon_size)
                    .a11y_hidden()
                    .key(format!("search/hit/{index}/icon")),
            ),
        )
        .child(texts);
    if selected {
        hit_row = hit_row
            .fill(p.selection.ink())
            .outline(1.0, -1.0, p.focus_ring.ink());
    } else {
        hit_row = hit_row
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }
    if parent.is_some() {
        // Full parent path as the hover tooltip.
        hit_row = hit_row.help(
            hit.path
                .parent()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        );
    }
    hit_row
}

fn menu_items_max_h(menu: &MenuView, window_height: f32) -> f32 {
    let title_h = if menu.title.is_some() {
        TYPE_MICRO.line_height + 8.0
    } else {
        0.0
    };
    // Subtract outer padding, 1pt border on top/bottom, optional title, and
    // Rune's 8pt anchor margin on both vertical edges so the menu never clips
    // when it falls back to drawing inside a short window.
    let chrome = MENU_PAD * 2.0 + 2.0 + title_h + 16.0;
    if window_height > 0.0 {
        (window_height - chrome).max(120.0)
    } else {
        520.0
    }
}

pub(super) fn context_menu(
    menu: &MenuView,
    search: Option<&super::menu_search::MenuSearch>,
    submenu: Option<super::submenu::Open>,
    point: Option<(f32, f32)>,
    trigger: Option<&str>,
    window_height: f32,
    appearance: theme::Appearance,
) -> El {
    let has_submenus = menu.has_submenus();
    let surface = match search {
        Some(search) => super::menu_search::in_window(menu, search, window_height, appearance),
        None => {
            let max_h = menu_items_max_h(menu, window_height);
            menu_surface(menu, appearance, Some(max_h), |index, item| {
                let row = menu_item(item, appearance, index, menu.has_leading_marks());
                if item.separator {
                    return row;
                }
                let row = if has_submenus {
                    super::submenu::window_entry(row, item, index, submenu, appearance)
                } else {
                    row
                };
                // Closes first: an action may open a dialog in the same change, and
                // that dialog (not the menu trigger) keeps focus. The anchor is
                // kept for a follow-up submenu (Open with).
                row.on_press(move |s: &mut AppState, tx: &mut Tx| {
                    super::menu_search::run(s, index, tx);
                })
            })
            // Up/Down, Home/End and type-ahead, as in the native popup.
            .focus_group()
        }
    };
    let mut m = surface
        // A menu is a modal popup: Escape and outside presses dismiss it, focus is
        // trapped inside, and it hands focus back to its trigger when it closes.
        .modal(true, |s: &mut AppState| s.shell.overlays.menu = None);
    if let Some(trigger) = trigger {
        m = m.focus_return(trigger);
    }
    match point {
        // Anchored to the 1pt trigger the layout renders at the press
        // point: Rune flips, shifts, and constrains it inside the window.
        Some(_) => m.anchored_fit("menu-anchor", rune::Side::Bottom, rune::Align::Start, 0.0),
        None => m.pin(
            None,
            Some(crate::views::sizing::toolbar_bottom()),
            Some(8.0),
            None,
        ),
    }
}

/// Narrowest menu, in points.
const MENU_MIN_W: f32 = 252.0;
/// Padding between the menu surface and its items.
pub(super) const MENU_PAD: f32 = 4.0;
/// Gap between items.
pub(super) const MENU_GAP: f32 = 1.0;
/// Height of a separator row.
pub(super) const MENU_SEPARATOR_H: f32 = 8.0;

/// Configured row height for context and submenu entries.
pub(super) fn menu_row_height() -> f32 {
    crate::views::sizing::px(crate::views::sizing::Menu, metrics::MENU_ROW)
}
/// Item padding at the start edge, and vertical padding of the title.
pub(super) const MENU_ITEM_PAD: f32 = 10.0;
/// Item padding at the end edge: wider than the 10pt scroll bar strip, so the bar
/// never covers a shortcut.
pub(super) const MENU_ITEM_PAD_END: f32 = 12.0;
/// Room between the name of an entry and its example.
const MENU_PREVIEW_GAP: f32 = 28.0;
/// Mark of an entry with a submenu.
const MENU_CHEVRON_W: f32 = 11.0;
/// Leading slot for the check mark, only in menus with a checked item.
const MENU_LEADING_W: f32 = 15.0;

pub(super) fn menu_icon(key: &str) -> Option<&'static rune::Icon> {
    Some(match key {
        "view.sort.type" => &icons::FOLDER,
        "view.sort.modified" => &icons::CLOCK,
        "view.sort.size" => &icons::DRIVE,
        "dialog.properties.attributes" => &icons::STATUS_INFO,
        "nav.sidebar.tags" => &icons::TAG,
        "dialog.properties.extension" => &icons::DOCUMENT,
        "filter-saved" => &icons::BOOKMARK,
        "filter-clear" => &icons::CLOSE,
        "open" | "open-with" => &icons::EXTERNAL_LINK,
        "compress-to" => &icons::ARCHIVE,
        "extract-here" | "extract-to" => &icons::PACKAGE,
        "new-folder" => &icons::FOLDER,
        "new-file" => &icons::DOCUMENT,
        "cut" => &icons::CUT,
        "copy" | "copy-path" | "copy-path-as" => &icons::COPY,
        "paste" => &icons::PASTE,
        "rename" | "rename-alias" | "section-rename" | "edit-folder" => &icons::RENAME,
        "share" => &icons::SHARE,
        "trash" | "delete" | "trash-delete" | "trash-empty" => &icons::TRASH,
        "customize-folder" => &rune_kit::glyphs::FILE_IMAGE,
        "properties" | "sidebar-properties" => &icons::STATUS_INFO,
        "reload" | "trash-reload" => &icons::RELOAD,
        "add-bookmark" => &icons::BOOKMARK,
        "folder-view" => &icons::FOLDER_VIEW,
        "home-pin" => &icons::PIN,
        "tags-menu" | "manage-tags" | "tag-view" => &icons::TAG,
        "tag-delete" => &icons::TRASH,
        _ => return None,
    })
}

/// The icon of a menu entry: its own, or the one a custom action asks for by its
/// freedesktop name. A name with nothing alike among the app's icons shows none.
pub(super) fn item_icon(item: &MenuItemView) -> Option<&'static rune::Icon> {
    if let Some(icon) = menu_icon(&item.key) {
        return Some(icon);
    }
    let name = item.icon.as_deref()?.to_ascii_lowercase();
    let known: [(&[&str], &'static rune::Icon); 15] = [
        (&["terminal"], &icons::TERMINAL),
        (&["image", "photo", "picture"], &icons::PHOTO),
        (&["audio", "music"], &icons::MUSIC),
        (&["video", "movie"], &icons::VIDEO),
        (&["archive", "package", "compress"], &icons::ARCHIVE),
        (&["code", "script", "development"], &icons::CODE),
        (&["folder", "directory"], &icons::FOLDER),
        (&["copy"], &icons::COPY),
        (&["edit", "rename"], &icons::RENAME),
        (&["download"], &icons::DOWNLOAD),
        (&["share", "send"], &icons::SHARE),
        (&["web", "browser", "network", "globe"], &icons::GLOBE),
        (&["search", "find"], &icons::SEARCH),
        (&["wrench", "tool", "preferences"], &icons::WRENCH),
        (&["document", "text"], &icons::DOCUMENT),
    ];
    known
        .iter()
        .find(|(words, _)| words.iter().any(|word| name.contains(word)))
        .map(|(_, icon)| *icon)
}

/// The menu's opaque surface with its title and scrolling items, shared by the
/// in-window menu and the native popup. `max_h` caps the items; None lets them
/// fill whatever height the surface gets.
pub(super) fn menu_surface(
    menu: &MenuView,
    appearance: theme::Appearance,
    max_h: Option<f32>,
    item: impl Fn(usize, &MenuItemView) -> El,
) -> El {
    surface("overlay/menu", menu, appearance, max_h, item)
        .focusable(true)
        .autofocus()
        // Drawn outside the border, it would show at the corners of the native popup.
        .no_focus_ring()
}

/// [`menu_surface`] of a submenu, which leaves the focus in its menu.
pub(super) fn submenu_surface(
    menu: &MenuView,
    appearance: theme::Appearance,
    max_h: Option<f32>,
    item: impl Fn(usize, &MenuItemView) -> El,
) -> El {
    surface(
        "overlay/submenu",
        menu,
        appearance,
        max_h,
        |index, entry| {
            let row = item(index, entry);
            if entry.separator {
                // The menu has separators with the same index.
                row.key(format!("submenu/separator-{index}"))
            } else {
                row
            }
        },
    )
}

fn surface(
    key: &str,
    menu: &MenuView,
    appearance: theme::Appearance,
    max_h: Option<f32>,
    item: impl Fn(usize, &MenuItemView) -> El,
) -> El {
    let p = appearance.palette();
    let mut m = col()
        .key(key.to_owned())
        // Content-sized (at least 252pt): the widest
        // label+shortcut row decides, so no item clips its shortcut.
        .min_w(MENU_MIN_W)
        .padding(MENU_PAD)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("menu");
    if menu.items.iter().any(|item| item.preview.is_some()) {
        // Names and examples give way to each other: neither decides the width alone.
        m = m.w(menu_size(menu).0);
    }
    if let Some(title) = &menu.title {
        m = m.child(
            txt(title.clone(), TYPE_MICRO, p.text_muted.ink())
                .px(MENU_ITEM_PAD)
                .py(4.0),
        );
    }
    // Keep the scroll area strictly inside the opaque menu surface so the
    // scrollbar wrapper never makes the outer popup background transparent.
    let mut items = col().key(format!("{key}/items")).gap(MENU_GAP);
    items = match max_h {
        Some(max_h) => items.max_h(max_h).shrink().min_h(0.0),
        None => items.w_full().grow(1.0).min_h(0.0),
    };
    m.child(
        items
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .children(
                menu.items
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| item(index, entry)),
            )
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

/// Natural size of `menu` as [`menu_surface`] lays it out: a native popup needs it
/// before its first frame.
pub(super) fn menu_size(menu: &MenuView) -> (f32, f32) {
    let width_of = |text: &str, style| rune::text::measure(text, &[], style, None).0;
    let mut width = 0.0_f32;
    let mut height = MENU_PAD * 2.0;
    if let Some(title) = &menu.title {
        width = width_of(title, TYPE_MICRO.rune()) + MENU_ITEM_PAD * 2.0;
        height += TYPE_MICRO.line_height + 8.0;
    }
    height += menu.items.len().saturating_sub(1) as f32 * MENU_GAP;
    for item in &menu.items {
        if item.separator {
            height += MENU_SEPARATOR_H;
            continue;
        }
        height += menu_row_height();
        let mut row = MENU_ITEM_PAD
            + if menu.has_leading_marks() {
                MENU_LEADING_W + MENU_ITEM_PAD
            } else {
                0.0
            }
            + width_of(&item.label, TYPE_BODY.rune())
            + MENU_ITEM_PAD_END;
        if let Some(shortcut) = &item.shortcut {
            row += MENU_ITEM_PAD + width_of(shortcut, TYPE_SMALL.rune().mono());
        }
        if let Some(preview) = &item.preview {
            row += MENU_PREVIEW_GAP + width_of(preview, TYPE_SMALL.rune().mono());
        }
        if item.submenu.is_some() {
            row += MENU_ITEM_PAD + MENU_CHEVRON_W;
        }
        width = width.max(row);
    }
    // Whole points: a fraction lost to rounding would ellipsize the widest label.
    (
        (width + MENU_PAD * 2.0).ceil().max(MENU_MIN_W),
        height.ceil(),
    )
}

/// One menu row, without its press handler: the in-window menu and the native
/// popup run against different state types. Icons and checks share one leading slot.
pub(super) fn menu_item(
    item: &MenuItemView,
    appearance: theme::Appearance,
    index: usize,
    leading: bool,
) -> El {
    menu_row(item, appearance, index, leading, None)
}

/// [`menu_item`] with its own drawing of the label, such as one with matches marked.
pub(super) fn menu_row(
    item: &MenuItemView,
    appearance: theme::Appearance,
    index: usize,
    leading: bool,
    label: Option<El>,
) -> El {
    let p = appearance.palette();
    if item.separator {
        return row()
            .key(format!("menu/separator-{index}"))
            .h(MENU_SEPARATOR_H)
            .px(MENU_ITEM_PAD)
            .center_y()
            .child(super::hairline(p.border.ink()));
    }
    let fg = if !item.enabled {
        p.text_disabled
    } else if item.danger {
        p.danger
    } else {
        p.text_primary
    };
    let mut row = row()
        .key(format!("menu/{}", item.key))
        .h(menu_row_height())
        .pl(MENU_ITEM_PAD)
        .pr(MENU_ITEM_PAD_END)
        .gap(MENU_ITEM_PAD)
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(item.enabled)
        .role("menuitem")
        .label(item.label.clone());
    if item.enabled {
        row = row
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_fill(p.selection.ink())
            .focus_ring(1.5, -1.5, p.focus_ring.ink());
    } else {
        row = row.disabled(true);
    }
    if leading {
        let slot = el().size(MENU_LEADING_W, MENU_LEADING_W).center();
        row = row.child(if item.checked {
            slot.child(txt("✓", TYPE_SMALL, p.accent.ink()))
        } else if let Some(icon) = item_icon(item) {
            let ink = if item.enabled && !item.danger {
                p.text_secondary
            } else {
                fg
            };
            slot.child(super::glyph(icon, MENU_LEADING_W, ink.ink()))
        } else {
            slot
        });
    }
    if let Some(hex) = &item.color_dot
        && let Some(color) = theme::Color::parse_hex(hex)
    {
        row = row.child(
            el().size(10.0, 10.0)
                .radius(5.0)
                .fill(color.ink())
                .border(1.0, p.border_subtle.ink())
                .a11y_hidden(),
        );
    }
    if let Some(preview) = &item.preview {
        row = row.help(preview.clone());
    }
    // A found entry has its menu in front of the name, which leaves no room for the example.
    let example = item.preview.as_ref().filter(|_| label.is_none());
    let label = label.unwrap_or_else(|| txt(item.label.clone(), TYPE_BODY, fg.ink()));
    // Next to an example the name keeps its width, and the example takes what is left.
    row = row.child(if example.is_some() {
        label.shrink().truncate()
    } else {
        label.grow(1.0).shrink().truncate()
    });
    if let Some(shortcut) = &item.shortcut {
        row = row.child(mono(shortcut.clone(), TYPE_SMALL, p.text_muted.ink()));
    }
    if let Some(example) = example {
        let example = mono(example.clone(), TYPE_SMALL, p.text_muted.ink());
        row = row.child(
            super::row()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pl(MENU_PREVIEW_GAP - MENU_ITEM_PAD)
                .justify_end()
                .child(example.shrink().min_w(0.0).truncate()),
        );
    }
    if item.submenu.is_some() {
        row = row.child(super::glyph(
            &icons::CHEVRON_RIGHT,
            MENU_CHEVRON_W,
            p.text_muted.ink(),
        ));
    }
    row
}

pub(super) fn dialog_overlay(dialog: &DialogView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut buttons = row().justify_end().gap(8.0);
    if let Some(cancel) = &dialog.cancel {
        let cancel = text_button(cancel.clone(), appearance, false, |s: &mut AppState, _| {
            s.shell.overlays.dialog = None;
        });
        // A destructive dialog opens on Cancel and Return presses it.
        buttons = buttons.child(if dialog.danger {
            cancel.autofocus().default_button()
        } else {
            cancel
        });
    }
    buttons = buttons.child(if dialog.danger {
        super::layout::danger_text_button(
            dialog.confirm.clone(),
            appearance,
            |s: &mut AppState, _| {
                s.shell.overlays.dialog = None;
            },
        )
    } else {
        text_button(
            dialog.confirm.clone(),
            appearance,
            true,
            |s: &mut AppState, _| {
                s.shell.overlays.dialog = None;
            },
        )
        .default_button()
    });

    el().key("overlay/dialog")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/dialog/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("dialog")
                .w(420.0)
                .padding(20.0)
                .gap(12.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(dialog.title.clone())
                // Escape and an outside press close it; focus is trapped while open
                // and returns to the opener when it closes.
                .modal(true, |s: &mut AppState| s.shell.overlays.dialog = None)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(if dialog.danger {
                            super::glyph(&icons::WARNING, 16.0, p.danger.ink())
                        } else {
                            el()
                        })
                        .child(txt(
                            dialog.title.clone(),
                            TYPE_HEADING,
                            p.text_primary.ink(),
                        )),
                )
                .child(txt(dialog.message.clone(), TYPE_BODY, p.text_secondary.ink()).wrap())
                .child(buttons),
        )
}

fn format_conflict_time(time: Option<std::time::SystemTime>) -> String {
    let Some(time) = time else {
        return "–".to_owned();
    };
    match jiff::Timestamp::try_from(time) {
        Ok(ts) => ts
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime(i18n::current().date_time_format())
            .to_string(),
        Err(_) => "–".to_owned(),
    }
}

fn format_conflict_meta(
    size: Option<u64>,
    modified: Option<std::time::SystemTime>,
    kind: Option<cajonera_core::EntryKind>,
) -> String {
    let date = format_conflict_time(modified);
    if kind == Some(cajonera_core::EntryKind::Dir) {
        return date;
    }
    let size_text = size.map(i18n::size).unwrap_or_else(|| "–".to_owned());
    t_args("conflict.meta_line", &[("size", size_text), ("date", date)])
}

fn conflict_age_badge(
    age: cajonera_core::ConflictAge,
    appearance: theme::Appearance,
) -> Option<El> {
    let p = appearance.palette();
    let (label, fg, bg) = match age {
        cajonera_core::ConflictAge::SourceNewer => (
            t("conflict.age.newer"),
            p.success.ink(),
            p.success.ink().alpha(0.14),
        ),
        cajonera_core::ConflictAge::SourceOlder => (
            t("conflict.age.older"),
            p.warning.ink(),
            p.warning.ink().alpha(0.14),
        ),
        cajonera_core::ConflictAge::SameTime => (
            t("conflict.age.same"),
            p.text_muted.ink(),
            p.surface_active.ink(),
        ),
        cajonera_core::ConflictAge::Unknown => return None,
    };
    Some(
        row()
            .h(20.0)
            .px(7.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .fill(bg)
            .child(txt(label, TYPE_MICRO, fg)),
    )
}

/// Modal grouped conflict dialog shown after pre-scanning conflicts before a copy/move.
pub(super) fn conflict_batch_overlay(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let Some(batch) = &s.conflict_batch else {
        return el();
    };
    let count = batch.conflicts.len() as u64;
    let title = i18n::plural("conflict.batch.title", count);
    let subtitle = t("conflict.batch.subtitle");

    let mut newer_count = 0usize;
    let mut older_count = 0usize;
    let mut same_count = 0usize;
    let mut any_dir_merge = false;
    let mut any_replaceable = false;
    for item in &batch.conflicts {
        match item.metadata.age_comparison() {
            cajonera_core::ConflictAge::SourceNewer => newer_count += 1,
            cajonera_core::ConflictAge::SourceOlder => older_count += 1,
            cajonera_core::ConflictAge::SameTime => same_count += 1,
            cajonera_core::ConflictAge::Unknown => {}
        }
        if matches!(
            (item.metadata.source_kind, item.metadata.destination_kind),
            (
                Some(cajonera_core::EntryKind::Dir),
                Some(cajonera_core::EntryKind::Dir)
            )
        ) {
            any_dir_merge = true;
        }
        let replaceable = match (item.metadata.source_kind, item.metadata.destination_kind) {
            (Some(src), Some(dst)) => src.is_dir() == dst.is_dir(),
            _ => true,
        };
        if replaceable {
            any_replaceable = true;
        }
    }

    let summary = t_args(
        "conflict.batch.summary",
        &[
            ("newer", newer_count.to_string()),
            ("older", older_count.to_string()),
            ("same", same_count.to_string()),
        ],
    );

    let mut list = col().w_full().gap(6.0);
    for (idx, item) in batch.conflicts.iter().enumerate() {
        let name = item
            .destination
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| item.destination.display().to_string());
        let src_meta = format_conflict_meta(
            item.metadata.source_size,
            item.metadata.source_modified,
            item.metadata.source_kind,
        );
        let dst_meta = format_conflict_meta(
            item.metadata.destination_size,
            item.metadata.destination_modified,
            item.metadata.destination_kind,
        );
        let mut header = row().w_full().gap(8.0).center_y().child(
            txt(name, TYPE_SMALL_MEDIUM, p.text_primary.ink())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
        if let Some(badge) = conflict_age_badge(item.metadata.age_comparison(), appearance) {
            header = header.child(badge);
        }
        list = list.child(
            col()
                .key(format!("conflict-batch/item/{idx}"))
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(3.0)
                .radius(theme::RADIUS_MD)
                .fill(p.surface.ink())
                .border(1.0, p.border_subtle.ink())
                .child(header)
                .child(
                    row()
                        .w_full()
                        .gap(12.0)
                        .child(
                            txt(
                                t_args("conflict.source", &[("path", src_meta)]),
                                TYPE_MICRO,
                                p.text_muted.ink(),
                            )
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                        )
                        .child(
                            txt(
                                t_args("conflict.destination", &[("path", dst_meta)]),
                                TYPE_MICRO,
                                p.text_muted.ink(),
                            )
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                        ),
                ),
        );
    }

    let list_scroll = col()
        .key("conflict-batch/list")
        .w_full()
        .max_h(if conflict_is_roomy(s) { 220.0 } else { 112.0 })
        .scroll(rune::ScrollSpec::default())
        .child(list);

    let roomy = conflict_is_roomy(s);
    let answer = |key: &str, label: &str, desc: &str, decision: ConflictDecision| {
        let decision = cajonera_core::ConflictBatchDecision::ApplyAll(decision);
        conflict_option(appearance, BATCH_OPTION, &t(label), &t(desc), roomy)
            .key(format!("conflict-batch/{key}"))
            .on_press(move |s: &mut AppState| s.resolve_conflict_batch(decision))
    };
    let mut answers = vec![
        answer(
            "newer-only",
            "conflict.newer_only",
            "conflict.newer_only_desc",
            ConflictDecision::NewerOnly,
        ),
        answer(
            "skip",
            "common.skip",
            "conflict.skip_desc",
            ConflictDecision::Skip,
        ),
        answer(
            "keep-both",
            "common.keep_both",
            "conflict.keep_both_desc",
            ConflictDecision::KeepBoth,
        ),
        answer(
            "rename-existing",
            "conflict.rename_existing",
            "conflict.rename_existing_desc",
            ConflictDecision::RenameExisting,
        ),
    ];
    if any_replaceable {
        answers.insert(
            1,
            answer(
                "replace",
                "common.replace",
                "conflict.replace_desc",
                ConflictDecision::Overwrite,
            ),
        );
    }
    if any_dir_merge {
        answers.push(answer(
            "merge",
            "common.merge",
            "conflict.merge_desc",
            ConflictDecision::Merge,
        ));
    }

    let review_each = text_button(
        t("conflict.batch.review_each"),
        appearance,
        false,
        |s: &mut AppState, _: &mut Tx| {
            s.resolve_conflict_batch(cajonera_core::ConflictBatchDecision::ReviewOneByOne);
        },
    )
    .key("conflict-batch/review-each");

    let cancel = super::layout::quiet_button(
        t("conflict.cancel_job"),
        appearance,
        |s: &mut AppState, _: &mut Tx| {
            s.cancel_conflict_batch();
        },
    )
    .key("conflict-batch/cancel");

    let mut dialog = col()
        .key("conflict-batch-dialog")
        .w(580.0)
        .padding(20.0)
        .gap(12.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(title.clone())
        .modal(true, |s: &mut AppState| s.cancel_conflict_batch())
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(theme::RADIUS_MD)
                        .fill(p.warning.ink().alpha(0.14))
                        .child(super::glyph(&icons::WARNING, 15.0, p.warning.ink())),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(txt(title, TYPE_HEADING, p.text_primary.ink()).wrap())
                        .child(txt(summary, TYPE_SMALL, p.text_muted.ink()).wrap()),
                ),
        )
        .child(
            txt(subtitle, TYPE_BODY, p.text_secondary.ink())
                .w_full()
                .min_w(0.0)
                .wrap(),
        )
        .child(list_scroll);

    if batch.truncated {
        dialog = dialog.child(txt(
            t_args("conflict.batch.truncated", &[("count", count.to_string())]),
            TYPE_SMALL,
            p.text_muted.ink(),
        ));
    }

    dialog = dialog
        .child(option_grid("conflict-batch/options", answers))
        .child(hairline(p.border_subtle.ink()))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(cancel)
                .child(review_each),
        );

    el().key("overlay/conflict-batch")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/conflict-batch/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(dialog)
}

/// Width of an answer in the dialog of one conflict: two of them fill its 500.
const OPTION: f32 = 246.0;
/// The same in the dialog of several conflicts, 540 inside.
const BATCH_OPTION: f32 = 266.0;

/// Whether the window has the height for the explanation of every answer. Otherwise it
/// stays in the tooltip, and the buttons of the dialog stay in view.
fn conflict_is_roomy(s: &AppState) -> bool {
    let height = s.window_size.get().1;
    height <= 0.0 || height >= 660.0
}

/// One answer to a conflict, which says what it does without hovering it.
fn conflict_option(
    appearance: theme::Appearance,
    width: f32,
    label: &str,
    desc: &str,
    roomy: bool,
) -> El {
    let p = appearance.palette();
    let option = col()
        .w(width)
        .px(12.0)
        .py(8.0)
        .gap(1.0)
        .radius(theme::RADIUS_LG)
        .fill(p.text_primary.ink().alpha(0.06))
        .hover_fill(p.text_primary.ink().alpha(0.12))
        .press_fill(p.text_primary.ink().alpha(0.18))
        .focusable(true)
        .press_on_return()
        .role("button")
        .label(label.to_owned())
        .help(desc.to_owned())
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(txt(label, TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate());
    if !roomy {
        return option;
    }
    option.child(
        txt(desc, TYPE_SMALL, p.text_secondary.ink())
            .w_full()
            .min_w(0.0)
            .wrap()
            .max_lines(2),
    )
}

/// Answers in two columns.
fn option_grid(key: &'static str, answers: Vec<El>) -> El {
    let mut grid = col().key(key).w_full().gap(8.0);
    let mut answers = answers.into_iter();
    while let Some(first) = answers.next() {
        grid = grid.child(
            row()
                .w_full()
                .gap(8.0)
                .child(first)
                .children(answers.next()),
        );
    }
    grid
}

/// Modal conflict dialog for the running operation.
///
/// Every button answers the core with a real [`ConflictDecision`] through
/// `AppState::resolve_conflict`; closing it (Escape, outside press) cancels the
/// operation instead of silently renaming.
pub(super) fn conflict_overlay(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let Some(conflict) = &s.conflict else {
        return el();
    };
    let name = conflict
        .destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = t_args("conflict.title", &[("name", name.clone())]);
    let message = t_args("conflict.message", &[("name", name)]);
    let source = t_args(
        "conflict.source",
        &[("path", conflict.source.display().to_string())],
    );
    let destination = t_args(
        "conflict.destination",
        &[("path", conflict.destination.display().to_string())],
    );
    let source_meta = format_conflict_meta(
        conflict.metadata.source_size,
        conflict.metadata.source_modified,
        conflict.source_kind,
    );
    let destination_meta = format_conflict_meta(
        conflict.metadata.destination_size,
        conflict.metadata.destination_modified,
        conflict.destination_kind,
    );
    let can_merge = matches!(
        (conflict.source_kind, conflict.destination_kind),
        (
            Some(cajonera_core::EntryKind::Dir),
            Some(cajonera_core::EntryKind::Dir)
        )
    );
    let can_replace = match (conflict.source_kind, conflict.destination_kind) {
        (Some(src), Some(dst)) => src.is_dir() == dst.is_dir(),
        _ => true,
    };

    let roomy = conflict_is_roomy(s);
    let answer = |key: &str, label: &str, desc: &str, decision: ConflictDecision| {
        conflict_option(appearance, OPTION, &t(label), &t(desc), roomy)
            .key(format!("conflict/{key}"))
            .on_press(move |s: &mut AppState| s.resolve_conflict(decision))
    };
    let mut answers = vec![
        answer(
            "skip",
            "common.skip",
            "conflict.skip_desc",
            ConflictDecision::Skip,
        ),
        answer(
            "keep-both",
            "common.keep_both",
            "conflict.keep_both_desc",
            ConflictDecision::KeepBoth,
        ),
        answer(
            "rename",
            "ops.rename",
            "conflict.rename_desc",
            ConflictDecision::Rename,
        ),
        answer(
            "rename-existing",
            "conflict.rename_existing",
            "conflict.rename_existing_desc",
            ConflictDecision::RenameExisting,
        ),
    ];
    if can_replace {
        answers.push(answer(
            "newer-only",
            "conflict.newer_only",
            "conflict.newer_only_desc",
            ConflictDecision::NewerOnly,
        ));
    }
    if can_merge {
        answers.push(answer(
            "merge",
            "common.merge",
            "conflict.merge_desc",
            ConflictDecision::Merge,
        ));
    }

    let cancel = super::layout::quiet_button(
        t("conflict.cancel_job"),
        appearance,
        |s: &mut AppState, _: &mut Tx| {
            s.resolve_conflict(ConflictDecision::Cancel);
        },
    )
    .key("conflict/cancel");

    let replace = can_replace.then(|| {
        text_button(
            t("common.replace"),
            appearance,
            true,
            |s: &mut AppState, _: &mut Tx| {
                s.resolve_conflict(ConflictDecision::Overwrite);
            },
        )
        .key("conflict/replace")
        .help(t("conflict.replace_desc"))
        .default_button()
    });

    let mut paths_card = col()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .radius(theme::RADIUS_MD)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .child(
            txt(source, TYPE_MONO, p.text_muted.ink())
                .w_full()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            txt(source_meta, TYPE_MICRO, p.text_secondary.ink())
                .w_full()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            txt(destination, TYPE_MONO, p.text_muted.ink())
                .w_full()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            txt(destination_meta, TYPE_MICRO, p.text_secondary.ink())
                .w_full()
                .min_w(0.0)
                .truncate(),
        );
    if let Some(badge) = conflict_age_badge(conflict.metadata.age_comparison(), appearance) {
        paths_card = paths_card.child(row().pt(2.0).child(badge));
    }

    let mut footer = row().w_full().center_y().gap(8.0);
    if conflict.multiple {
        footer = footer.child(apply_all_toggle(s, appearance).grow(1.0));
    } else {
        footer = footer.child(el().grow(1.0));
    }
    footer = footer.child(cancel);
    if let Some(replace) = replace {
        footer = footer.child(replace);
    }

    el().key("overlay/conflict")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/conflict/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("conflict-dialog")
                .w(540.0)
                .padding(20.0)
                .gap(14.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(title.clone())
                .modal(true, |s: &mut AppState| s.cancel_conflict())
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .child(
                            row()
                                .size(28.0, 28.0)
                                .center()
                                .radius(theme::RADIUS_MD)
                                .fill(p.warning.ink().alpha(0.14))
                                .child(super::glyph(&icons::WARNING, 15.0, p.warning.ink())),
                        )
                        .child(
                            txt(title, TYPE_HEADING, p.text_primary.ink())
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                )
                .child(
                    txt(message, TYPE_BODY, p.text_secondary.ink())
                        .w_full()
                        .min_w(0.0)
                        .wrap(),
                )
                .child(paths_card)
                .child(option_grid("conflict/options", answers))
                .child(hairline(p.border_subtle.ink()))
                .child(footer),
        )
}

/// Checkbox that mirrors `ConflictDecision` answers to the remaining conflicts.
pub(super) fn apply_all_toggle(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let checked = s.conflict_apply_to_all;
    row()
        .key("conflict/apply-all")
        .h(24.0)
        .gap(6.0)
        .center_y()
        .focusable(true)
        .role("checkbox")
        .label(t("common.apply_to_all"))
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(|s: &mut AppState, _: &mut Tx| s.conflict_apply_to_all = !s.conflict_apply_to_all)
        .child(
            row()
                .size(14.0, 14.0)
                .center()
                .radius(theme::RADIUS_XS)
                .fill(if checked {
                    p.accent.ink()
                } else {
                    p.surface_inset.ink()
                })
                .border(
                    1.0,
                    if checked {
                        p.accent.ink()
                    } else {
                        p.border.ink()
                    },
                )
                .child(if checked {
                    txt("✓", TYPE_MICRO, p.text_on_accent.ink())
                } else {
                    el()
                }),
        )
        .child(txt(
            t("common.apply_to_all"),
            TYPE_SMALL,
            p.text_secondary.ink(),
        ))
}

pub(super) fn toasts(list: &[ToastView], bottom: f32, appearance: theme::Appearance) -> El {
    col()
        .key("overlay/toasts")
        .pin(None, None, Some(16.0), Some(bottom))
        .w(TOAST_MAX)
        .items_end()
        .gap(8.0)
        .children(
            list.iter()
                .take(3)
                .enumerate()
                .map(|(index, toast)| toast_card(index, toast, appearance)),
        )
}

/// Widest toast. Shorter messages take only their own width.
const TOAST_MAX: f32 = 360.0;

fn toast_card(index: usize, toast: &ToastView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let (icon, ink) = match toast.level {
        ToastLevel::Info => (&icons::STATUS_INFO, p.info),
        ToastLevel::Success => (&icons::STATUS_SUCCESS, p.success),
        ToastLevel::Warning => (&icons::STATUS_WARNING, p.warning),
        ToastLevel::Error => (&icons::WARNING, p.danger),
    };
    let shadow = if !appearance.is_dark() { 0.15 } else { 0.6 };
    let close = t("common.close");
    row()
        .key(format!("toast/{index}"))
        .max_w(TOAST_MAX)
        .gap(10.0)
        .center_y()
        .px(12.0)
        .py(8.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .shadow(5.0, 18.0, p.shadow.ink().alpha(shadow))
        // A click on a toast must not reach what it covers.
        .hit()
        .role("status")
        .label(toast.message.clone())
        .child(glyph(icon, 16.0, ink.ink()))
        .child(
            // Messages carry paths: a word wider than the card has to break.
            txt(toast.message.clone(), TYPE_BODY, p.text_primary.ink())
                .min_w(0.0)
                .shrink()
                .wrap_anywhere(),
        )
        .children(toast.undo.map(|step| undo::toast_button(step, appearance)))
        .children(toast.action.map(|action| {
            match action {
                ToastAction::ReviewJournal => undo::toast_action(
                    t("journal.open_tasks"),
                    appearance,
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.shell.overlays.task_center = true;
                        s.dismiss_toast(index);
                        tx.focus_when_shown("tasks/journal/clean", true);
                    },
                )
                .key("toast/journal"),
                ToastAction::TerminalSettings => undo::toast_action(
                    t("app.settings"),
                    appearance,
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.dismiss_toast(index);
                        super::preferences::launch_tab(
                            s,
                            tx,
                            super::preferences::SettingsTab::Files,
                        );
                    },
                )
                .key("toast/terminal-settings"),
            }
        }))
        .child(
            row()
                .key(format!("toast/close/{index}"))
                .size(18.0, 18.0)
                .center()
                .radius(theme::RADIUS_XS)
                .focusable(true)
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .label(close.clone())
                .help(close)
                .child(glyph(&icons::CLOSE, 14.0, p.text_muted.ink()))
                .on_press(move |s: &mut AppState, _: &mut Tx| s.dismiss_toast(index))
                .press_on_return(),
        )
}
