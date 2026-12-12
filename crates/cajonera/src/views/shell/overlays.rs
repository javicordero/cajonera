//! Overlays: task center, search results, menus and dialogs.

use super::keys::{commit_name_dialog, focus_file_view, name_dialog_key, run_menu_cmd};
use super::layout::text_button;
use super::*;

/// The task center: a small sheet listing the operation in progress, what is queued
/// and the operations a previous run left in the journal.
pub(super) fn task_center(s: &AppState, appearance: theme::Appearance) -> El {
    let m = &s.shell;
    let p = appearance.palette();
    let operation = m.status.operation.as_ref();
    let mut body = col().key("tasks/body").w_full().gap(8.0);
    if let Some(op) = operation {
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
        if op.cancellable {
            let id = op.id;
            body = body.child(text_button(
                t("ops.progress.cancel"),
                appearance,
                false,
                move |s, _| {
                    s.cancel_operation(id);
                },
            ));
        }
    } else {
        body = body.child(txt(t("tasks.empty"), TYPE_BODY, p.text_muted.ink()));
    }
    if m.status.queued > 0 {
        body = body.child(txt(
            format!("+{}", m.status.queued),
            TYPE_SMALL,
            p.text_secondary.ink(),
        ));
    }
    if let Some(journal) = journal_section(s, appearance) {
        body = body
            .child(super::hairline(p.border_subtle.ink()))
            .child(journal);
    }

    col()
        .key("overlay/tasks")
        .pin(
            None,
            Some(metrics::TAB_STRIP + metrics::TOOLBAR + 8.0),
            Some(8.0),
            None,
        )
        .w(320.0)
        .padding(12.0)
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
// ---- operations, dialogs and the context menu ---------------------------------------

pub(super) fn name_dialog_overlay(dialog: &NameDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let title = dialog.title();
    let field = row()
        .key("name-dialog/field")
        .h(30.0)
        .w_full()
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, p.accent.ink())
        .focusable(true)
        .autofocus()
        .role("textbox")
        .label(title.clone())
        .focus_ring(2.0, 0.0, p.focus_ring.ink())
        .on_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| name_dialog_key(s, ev, tx))
        .child(
            txt(dialog.text.clone(), TYPE_BODY, p.text_primary.ink())
                .shrink()
                .truncate(),
        )
        .child(el().size(1.0, 16.0).fill(p.accent.ink()));
    let cancel = text_button(t("common.cancel"), appearance, false, |s, tx| {
        s.shell.overlays.name_dialog = None;
        focus_file_view(s, tx);
    })
    .key("name-dialog/cancel");
    let ok = text_button(t("common.ok"), appearance, true, |s, tx| {
        commit_name_dialog(s, tx)
    })
    .key("name-dialog/ok")
    .default_button();

    el().key("overlay/name")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/name/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("name-dialog")
                .w(420.0)
                .padding(20.0)
                .gap(12.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(title.clone())
                .modal(true, |s: &mut AppState| s.shell.overlays.name_dialog = None)
                .child(txt(title, TYPE_HEADING, p.text_primary.ink()))
                .child(field)
                .child(row().justify_end().gap(8.0).child(cancel).child(ok)),
        )
}

pub(super) fn confirm_overlay(dialog: &ConfirmDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let danger = dialog.action == ConfirmCmd::DeleteSelection;
    let cancel = text_button(t("common.cancel"), appearance, false, |s, tx| {
        s.shell.overlays.confirm = None;
        focus_file_view(s, tx);
    })
    .key("confirm/cancel");
    let cancel = if danger {
        cancel.autofocus().default_button()
    } else {
        cancel
    };
    let confirm = text_button(dialog.confirm.clone(), appearance, true, |s, tx| {
        let action = s
            .shell
            .overlays
            .confirm
            .as_ref()
            .map(|dialog| dialog.action)
            .unwrap_or_default();
        s.shell.overlays.confirm = None;
        match action {
            ConfirmCmd::None => {}
            ConfirmCmd::DeleteSelection => {
                s.delete_selection();
            }
        }
        focus_file_view(s, tx);
    })
    .key("confirm/ok");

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
    let mut section = col().key("tasks/journal").w_full().gap(6.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(super::glyph(&icons::WARNING, 14.0, p.warning.ink()))
            .child(txt(t("journal.title"), TYPE_SMALL_MEDIUM, p.text_primary.ink()).grow(1.0)),
    );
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
    section = section.child(
        row().justify_end().child(
            text_button(
                t("journal.review"),
                appearance,
                false,
                |s: &mut AppState, tx: &mut Tx| {
                    if s.request_journal_cleanup() {
                        tx.focus_when_shown("journal/confirm/clean", true);
                    }
                },
            )
            .key("tasks/journal/clean"),
        ),
    );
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
    let clean = text_button(t("journal.confirm"), appearance, true, |s, tx| {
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

/// The recursive search results: a virtualized list under the toolbar, driven by the
/// AppState search model (hits arrive in batches, so rows are append-only).
pub(super) fn search_results(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let hits = s.search_hits();
    let count = hits.len();
    let query = s.search_query().unwrap_or_default().to_owned();
    let done = s.search_done();
    let outcome = s.search.as_ref().and_then(|search| search.outcome.clone());

    let mut header = row()
        .key("search/header")
        .w_full()
        .h(36.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .child(super::glyph(&icons::SEARCH, 12.0, p.text_muted.ink()))
        .child(
            txt(query.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                .shrink()
                .truncate(),
        );
    if !done {
        header = header.child(super::glyph(&icons::RELOAD, 12.0, p.accent.ink()));
    }
    header = header.child(el().grow(1.0));
    header = header.child(txt(
        if done {
            i18n::plural("search.results", count as u64)
        } else {
            t("search.searching")
        },
        TYPE_MICRO,
        p.text_muted.ink(),
    ));
    if !done {
        header = header.child(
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
        );
    }
    header = header.child(
        row()
            .key("search/close")
            .size(20.0, 20.0)
            .center()
            .radius(theme::RADIUS_XS)
            .focusable(true)
            .role("button")
            .label(t("search.clear"))
            .hover_fill(p.surface_active.ink())
            .press_fill(p.surface_hover.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, tx: &mut Tx| {
                s.clear_search();
                tx.focus("toolbar/search", true);
            })
            .child(super::glyph(&icons::CLOSE, 10.0, p.text_muted.ink())),
    );

    let mut panel = col()
        .key("search/results")
        .pin(
            None,
            Some(metrics::TAB_STRIP + metrics::TOOLBAR + 4.0),
            Some(8.0),
            None,
        )
        .w(560.0)
        .max_h(420.0)
        .padding(4.0)
        .gap(1.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("region")
        .label(t("search.open"))
        .focus_return("toolbar/search")
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            s.clear_search();
            tx.focus("toolbar/search", true);
        })
        .child(header);

    if count == 0 {
        let message = if done {
            t_args("search.no_results", &[("query", query)])
        } else {
            t("search.searching").to_owned()
        };
        panel = panel.child(
            row()
                .key("search/empty")
                .w_full()
                .padding(12.0)
                .child(txt(message, TYPE_BODY, p.text_muted.ink()).wrap()),
        );
    } else {
        // A pinned panel has no intrinsic height: give the virtual list an explicit
        // viewport (cheap arithmetic, no per-row work) so its window can mount.
        let viewport = (count as f32 * 28.0).clamp(56.0, 340.0);
        let rows = col()
            .key("search/rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                28.0,
                |s: &AppState, i| {
                    s.search_hits()
                        .get(i)
                        .map(|hit| hit.path.to_string_lossy())
                        .unwrap_or_default()
                },
                move |s: &AppState, i| match s.search_hits().get(i) {
                    Some(hit) => search_hit_row(i, hit, appearance),
                    None => row().h(28.0),
                },
            )
            .virtual_rows_append_only();
        panel = panel.child(
            col()
                .key("search/scroll")
                .w_full()
                .min_h(0.0)
                // No grow here: the panel is content-sized, so a flex basis of 0
                // would collapse the viewport the virtual list needs.
                .h(viewport)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );
    }

    if done && let Some(outcome) = outcome {
        match outcome {
            cajonera_core::SearchOutcome::Completed { errors, capped } => {
                if capped {
                    panel = panel.child(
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
                    panel = panel.child(
                        txt(t("search.errors"), TYPE_MICRO, p.warning.ink())
                            .px(8.0)
                            .py(4.0),
                    );
                }
            }
            cajonera_core::SearchOutcome::Failed(error) => {
                panel = panel.child(
                    txt(error.to_string(), TYPE_MICRO, p.danger.ink())
                        .px(8.0)
                        .py(4.0)
                        .wrap(),
                );
            }
            cajonera_core::SearchOutcome::Cancelled => {}
        }
    }
    panel
}

pub(super) fn search_hit_row(
    index: usize,
    hit: &cajonera_core::SearchHit,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let name = hit.name.to_string_lossy().into_owned();
    let parent = hit
        .path
        .parent()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let dir = hit.kind == cajonera_core::EntryKind::Dir;
    row()
        .key(format!("search/hit/{index}"))
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(name.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            s.open_search_hit(index);
        })
        .child(super::glyph(
            if dir { &icons::FOLDER } else { &icons::DETAILS },
            14.0,
            if dir {
                p.accent.ink()
            } else {
                p.text_muted.ink()
            },
        ))
        .child(txt(name, TYPE_BODY, p.text_primary.ink()).shrink())
        .child(el().grow(1.0))
        .child(
            txt(parent, TYPE_MONO, p.text_muted.ink())
                .max_w(260.0)
                .truncate(),
        )
}

pub(super) fn context_menu(
    menu: &MenuView,
    point: Option<(f32, f32)>,
    trigger: Option<&str>,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let mut m = col()
        .key("overlay/menu")
        .w(240.0)
        .padding(4.0)
        .gap(1.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("menu")
        // A menu is a modal popup: Escape and outside presses dismiss it, focus is
        // trapped inside, and it hands focus back to its trigger when it closes.
        .modal(true, |s: &mut AppState| s.shell.overlays.menu = None);
    if let Some(trigger) = trigger {
        m = m.focus_return(trigger);
    }
    m = match point {
        Some((x, y)) => m.absolute(x, y),
        None => m.pin(
            None,
            Some(metrics::TAB_STRIP + metrics::TOOLBAR),
            Some(8.0),
            None,
        ),
    };
    if let Some(title) = &menu.title {
        m = m.child(
            txt(title.clone(), TYPE_MICRO, p.text_muted.ink())
                .px(8.0)
                .py(4.0),
        );
    }
    m.children(menu.items.iter().map(|item| menu_item(item, appearance)))
}

pub(super) fn menu_item(item: &MenuItemView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let fg = if !item.enabled {
        p.text_disabled
    } else if item.danger {
        p.danger
    } else {
        p.text_primary
    };
    let mut row = row()
        .key(format!("menu/{}", item.key))
        .h(metrics::SIDEBAR_ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(item.enabled)
        .role("menuitem")
        .label(item.label.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.selection.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press({
            let action = item.action;
            move |s: &mut AppState, tx: &mut Tx| {
                // Close first: an action may open a dialog in the same change, and
                // that dialog (not the menu trigger) keeps focus.
                s.shell.overlays.menu = None;
                run_menu_cmd(s, action, tx);
            }
        });
    if !item.enabled {
        row = row.disabled(true);
    }
    row = row.child(if item.checked {
        txt("✓", TYPE_MICRO, p.accent.ink())
    } else {
        el().size(11.0, 14.0)
    });
    row = row.child(txt(item.label.clone(), TYPE_BODY, fg.ink()).grow(1.0));
    if let Some(shortcut) = &item.shortcut {
        row = row.child(mono(shortcut.clone(), TYPE_MICRO, p.text_muted.ink()));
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
        // A destructive dialog opens on Cancel and Return presses it, as AppKit does.
        buttons = buttons.child(if dialog.danger {
            cancel.autofocus().default_button()
        } else {
            cancel
        });
    }
    let confirm = text_button(
        dialog.confirm.clone(),
        appearance,
        true,
        |s: &mut AppState, _| {
            s.shell.overlays.dialog = None;
        },
    );
    buttons = buttons.child(if dialog.danger {
        confirm
    } else {
        confirm.default_button()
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
    let button = |key: &'static str, label: String, decision: ConflictDecision, primary: bool| {
        text_button(
            label,
            appearance,
            primary,
            move |s: &mut AppState, _: &mut Tx| {
                s.resolve_conflict(decision);
            },
        )
        .key(format!("conflict/{key}"))
    };

    let mut first = row().justify_end().gap(8.0);
    first = first
        .child(button(
            "skip",
            t("common.skip"),
            ConflictDecision::Skip,
            false,
        ))
        .child(button(
            "rename",
            t("ops.rename"),
            ConflictDecision::Rename,
            false,
        ))
        .child(button(
            "keep-both",
            t("common.keep_both"),
            ConflictDecision::KeepBoth,
            false,
        ));
    let mut second = row().justify_end().gap(8.0);
    second = second
        .child(button(
            "cancel",
            t("common.cancel"),
            ConflictDecision::Cancel,
            false,
        ))
        .child(button(
            "merge",
            t("common.merge"),
            ConflictDecision::Merge,
            false,
        ))
        .child(
            button(
                "replace",
                t("common.replace"),
                ConflictDecision::Overwrite,
                true,
            )
            .default_button(),
        );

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
                .w(480.0)
                .padding(20.0)
                .gap(10.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(title.clone())
                .modal(true, |s: &mut AppState| s.cancel_conflict())
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(super::glyph(&icons::WARNING, 16.0, p.warning.ink()))
                        .child(txt(title, TYPE_HEADING, p.text_primary.ink())),
                )
                .child(txt(message, TYPE_BODY, p.text_secondary.ink()).wrap())
                .child(txt(source, TYPE_MONO, p.text_muted.ink()).truncate())
                .child(txt(destination, TYPE_MONO, p.text_muted.ink()).truncate())
                .child(apply_all_toggle(s, appearance))
                .child(first)
                .child(second),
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

pub(super) fn toasts(list: &[ToastView], appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    col()
        .key("overlay/toasts")
        .pin(None, None, Some(16.0), Some(16.0))
        .gap(8.0)
        .children(list.iter().take(3).map(|toast| {
            row()
                .w(320.0)
                .padding(16.0)
                .radius(theme::RADIUS_LG)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("status")
                .label(toast.message.clone())
                .child(txt(toast.message.clone(), TYPE_BODY, p.text_primary.ink()).wrap())
        }))
}
