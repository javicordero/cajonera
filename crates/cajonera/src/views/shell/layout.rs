//! Layout: the window tree and every region it composes.

use super::keys::{activate_pane, dismiss_transients, open_context_menu, shortcut};
use super::overlays::{
    confirm_overlay, conflict_overlay, context_menu, dialog_overlay, journal_cleanup_overlay,
    name_dialog_overlay, search_results, task_center, toasts,
};
use super::*;

/// The root shell view: tab strip, body and status bar, with every overlay rendered last
/// (design §2.9 z-order: content, peek, menus, dialogs, toasts).
pub fn view(s: &AppState, m: &ShellView) -> El {
    // ThemeMode::System resolves from the OS value app::view copied into AppState.
    let appearance = s.appearance();
    let p = appearance.palette();
    let mut root = col()
        .key("shell")
        .w_full()
        .h_full()
        .fill(p.bg.ink())
        // Window-wide shortcuts. A key layer hears keys wherever focus is, and is
        // inactive behind a modal, so dialogs and menus keep their own keys.
        .key_layer(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| shortcut(s, ev, tx))
        .on_escape(|s: &mut AppState, tx: &mut Tx| {
            if !dismiss_transients(s, tx) {
                tx.blur();
            }
        });

    // The tab strip is always visible in v1, even with one tab (design §2.1).
    root = root.child(tabs::tab_strip(&m.tabs, appearance));

    let mut body = row().key("shell/body").w_full().grow(1.0).min_h(0.0);
    if !m.sidebar_collapsed && !m.narrow {
        body = body.child(sidebar::sidebar(&m.sidebar, appearance));
        body = body.child(split_divider(appearance, "sidebar"));
    }
    body = body.child(main_area(s, m, appearance));
    if m.inspector_open && !m.narrow {
        body = body.child(split_divider(appearance, "inspector"));
        body = body.child(inspector(m, appearance));
    }
    root = root.child(body);

    root = root.child(status::status_bar(&m.status, appearance));

    // Overlays, bottom to top.
    if m.narrow && m.sidebar_collapsed && m.sidebar_peek {
        root = root.child(sidebar_peek(m, appearance));
    }
    if m.narrow && m.inspector_open {
        root = root.child(inspector_sheet(m, appearance));
    }
    if m.overlays.task_center {
        root = root.child(task_center(s, appearance));
    }
    // Recursive search results, virtualized and anchored under the toolbar.
    if s.search.is_some() {
        root = root.child(search_results(s, appearance));
    }
    if let Some(pane) = m.panes.iter().find(|pane| pane.toolbar.overflow_open) {
        root = root.child(toolbar::overflow_menu(&pane.toolbar, appearance));
    }
    if let Some(menu) = &m.overlays.menu {
        root = root.child(context_menu(
            menu,
            m.overlays.menu_point,
            m.overlays.menu_trigger.as_deref(),
            appearance,
        ));
    }
    if let Some(dialog) = &m.overlays.dialog {
        root = root.child(dialog_overlay(dialog, appearance));
    }
    if let Some(dialog) = &m.overlays.name_dialog {
        root = root.child(name_dialog_overlay(dialog, appearance));
    }
    if let Some(confirm) = &m.overlays.confirm {
        root = root.child(confirm_overlay(confirm, appearance));
    }
    // Journal cleanup only exists after the user asked for it; the confirm
    // dialog is the only path that ever deletes anything.
    if s.journal_cleanup_pending {
        root = root.child(journal_cleanup_overlay(s, appearance));
    }
    if s.conflict.is_some() {
        root = root.child(conflict_overlay(s, appearance));
    }
    if !m.overlays.toasts.is_empty() {
        root = root.child(toasts(&m.overlays.toasts, appearance));
    }

    root
}

pub(super) fn main_area(s: &AppState, m: &ShellView, appearance: theme::Appearance) -> El {
    let mut main = col().key("main").grow(1.0).min_w(0.0).h_full().min_h(0.0);
    if m.panes.len() >= 2 {
        let mut panes = row().key("panes").w_full().h_full().min_h(0.0);
        for (i, pane) in m.panes.iter().enumerate() {
            if i > 0 {
                panes = panes.child(split_divider(appearance, "panes"));
            }
            panes = panes.child(pane_view(s, pane, appearance, m.narrow));
        }
        main = main.child(panes);
    } else if let Some(pane) = m.panes.first() {
        main = main.child(pane_view(s, pane, appearance, m.narrow));
    }
    main
}

pub(super) fn split_divider(appearance: theme::Appearance, id: &'static str) -> El {
    let p = appearance.palette();
    row()
        .key(format!("divider/{id}"))
        .w(metrics::DIVIDER_HIT)
        .h_full()
        .justify_center()
        .hover_fill(p.accent_muted.ink())
        .child(el().w(1.0).h_full().fill(p.border_subtle.ink()))
}

pub(super) fn pane_view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    let id = pane.id;
    let mut view = col()
        .key(format!("pane/{}", pane.id))
        .grow(1.0)
        .h_full()
        .min_h(0.0)
        .min_w(if narrow { 0.0 } else { 320.0 })
        .fill(p.bg.ink())
        // A press anywhere inside switches the keyboard to this pane before the
        // pressed control runs, so toolbar actions always target the pane you used.
        .on_any_press(move |s: &mut AppState, _button, press, _tx| {
            let inside =
                press.x >= 0.0 && press.y >= 0.0 && press.x <= press.w && press.y <= press.h;
            if inside {
                // A press in the file area leaves the search field: file-operation
                // chords must not be stolen while the user is typing a query.
                if press.y > metrics::TAB_STRIP + metrics::TOOLBAR
                    && let Some(toolbar) = s.shell.active_toolbar_mut()
                {
                    toolbar.search.focused = false;
                }
                activate_pane(s, id);
            }
        })
        // Right click anywhere in the pane: the file rows already make the
        // clicked entry the selection, so the menu only has to be built.
        .on_secondary_press(move |s: &mut AppState, press, tx| {
            activate_pane(s, id);
            open_context_menu(s, Some((press.x, press.y)), tx);
        });
    let mut bar = pane.toolbar.clone();
    bar.active = pane.active;
    bar.path.active_pane = pane.active;
    // The scope toggle reads the live flag, not the last search's snapshot.
    bar.search.recursive = s.recursive_search;
    view = view.child(toolbar::toolbar(&bar, appearance));
    let content = pane_content(s, pane, appearance, narrow);
    view.child(if pane.active {
        content
    } else {
        content.opacity(theme::OPACITY_INACTIVE)
    })
}

pub(super) fn pane_content(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    // The active pane goes through the AppState FilesHost (its actions become
    // navigation in poll). Every other pane that still has its mounted FilesPane
    // renders the same virtualized file view through that pane's host instead of
    // the placeholder that builds every row; a press activates it first, so the
    // next frame routes keys and actions to it. Only panes without a mounted view
    // fall back to the read-only projection.
    let mounted = s.files.contains_key(&cajonera_core::PaneId(pane.id));
    let body = if pane.active && s.files_pane().is_some() {
        files::view(s)
    } else if mounted {
        inactive_files_view(s, pane, appearance, narrow)
    } else {
        match pane.content.state {
            PaneLoadState::Empty => empty_state(appearance),
            PaneLoadState::Loading => loading_state(appearance),
            PaneLoadState::Failed => error_state(pane, appearance),
            PaneLoadState::Ready => file_list(&pane.content, appearance, narrow),
        }
    };
    col()
        .key(format!("pane/{}/content", pane.id))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg.ink())
        .child(body)
}

/// Read-only virtualized projection of another split pane's mounted \`FilesPane\`.
///
/// Rune registers one state type per window for virtual rows, and the active pane
/// renders through AppState's FilesHost; the same window cannot mount a second
/// virtual list typed for \`FilesPane\`. So this reads that pane's FilesPane from
/// AppState inside AppState-typed row closures: one mounted window of rows instead
/// of building the whole listing, sharing the empty/loading states. The full-pane
/// error panel is not shared because \`empty::error_panel\` needs a FilesHost of the
/// window's state type.
pub(super) fn inactive_files_view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    let id = cajonera_core::PaneId(pane.id);
    let Some(files) = s.files.get(&id) else {
        return empty_state(appearance);
    };
    match &files.files().listing {
        files::ListingUi::Failed { .. } => return error_state(pane, appearance),
        files::ListingUi::Loading if files.entries().is_empty() => {
            return loading_state(appearance);
        }
        _ => {}
    }
    if files.entries().is_empty() {
        return match files.filter_query() {
            Some(query) if !query.is_empty() => files::empty::no_results(p, query),
            _ => files::empty::empty_folder(p),
        };
    }

    let count = files.entries().len();
    let row_h = 28.0;
    let version = files.files().rows_version.unwrap_or(0);
    let mut rows = col()
        .key(format!("pane/{}/files/rows", pane.id))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            move |s: &AppState, i| {
                s.files
                    .get(&id)
                    .and_then(|files| files.entries().get(i))
                    .map(|entry| entry.path.to_string_lossy())
                    .unwrap_or_default()
            },
            move |s: &AppState, i| inactive_row(s, id, i, appearance, narrow),
        )
        // rows_version bumps exactly when the keys rekey, so the append-only
        // promise holds while the listing streams in.
        .virtual_rows_version(version)
        .virtual_rows_append_only();

    rows = rows.virtual_overscan(1.0, 0.5);

    col()
        .key(format!("pane/{}/files", pane.id))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(inactive_header(appearance, narrow))
        .child(
            col()
                .key(format!("pane/{}/files/viewport", pane.id))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        )
}

pub(super) fn inactive_header(appearance: theme::Appearance, narrow: bool) -> El {
    let p = appearance.palette();
    let mut header = row()
        .key("inactive/files/header")
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(
            txt(
                t("view.column.name"),
                TYPE_SMALL_MEDIUM,
                p.text_secondary.ink(),
            )
            .grow(1.0),
        )
        .child(row().w(96.0).justify_end().child(txt(
            t("view.column.size"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )));
    if !narrow {
        header = header.child(row().w(160.0).child(txt(
            t("view.column.modified"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )));
    }
    header
}

/// One row of an inactive pane, read from that pane's FilesPane. A press selects
/// there and activates the pane; a double press opens the entry.
pub(super) fn inactive_row(
    s: &AppState,
    pane: cajonera_core::PaneId,
    index: usize,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    let Some(files) = s.files.get(&pane) else {
        return row().h(28.0);
    };
    let Some(entry) = files.entries().get(index) else {
        return row().h(28.0);
    };
    let selection = &files.files().selection;
    let selected = selection.is_selected(&entry.path);
    let focused = selection.cursor() == Some(entry.path.as_path());
    let cut = selection.is_cut(&entry.path);
    let name = entry.display_name().into_owned();
    let size = entry.size.map(i18n::size).unwrap_or_else(|| "-".into());
    let modified = entry
        .modified
        .map(|m| files::format_modified(Some(m)))
        .unwrap_or_default();
    let dir = entry.kind.is_dir();
    let press_path = entry.path.clone();
    let open_path = entry.path.clone();

    let mut line = row()
        .key(format!("pane/{}/files/row/{index}", pane.0))
        .h(28.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .focusable(true)
        .role("button")
        .label(name.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            activate_pane(s, pane.0);
            if let Some(files) = s.files.get_mut(&pane) {
                let mods = tx.mods();
                let (state, entries) = files.split_mut();
                if entries.iter().any(|entry| entry.path == press_path) {
                    state.selection.click(&press_path, mods, entries);
                }
            }
        })
        .on_double_press(move |s: &mut AppState, _: &mut Tx| {
            activate_pane(s, pane.0);
            if s.entry_kind(&open_path) == Some(cajonera_core::EntryKind::Dir) {
                s.open_path(pane, open_path.clone(), true);
            } else {
                s.open_external(&open_path);
            }
        });
    if selected {
        let fill = if focused {
            p.selection
        } else {
            p.selection_inactive
        };
        line = line.fill(fill.ink());
    }
    if cut {
        line = line.opacity(theme::OPACITY_MUTED);
    }
    line =
        line.child(super::glyph(
            if dir { &icons::FOLDER } else { &icons::DETAILS },
            16.0,
            if dir {
                p.accent.ink()
            } else {
                p.text_muted.ink()
            },
        ))
        .child(
            txt(name, TYPE_BODY, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(row().w(96.0).justify_end().child(mono(
            size,
            TYPE_MONO,
            p.text_muted.ink(),
        )));
    if !narrow {
        line = line.child(
            row()
                .w(160.0)
                .child(mono(modified, TYPE_MONO, p.text_muted.ink()).truncate()),
        );
    }
    line
}

pub(super) fn file_list(content: &PaneContent, appearance: theme::Appearance, narrow: bool) -> El {
    let p = appearance.palette();
    if content.rows.is_empty() {
        return empty_state(appearance);
    }
    let header = row()
        .key("files/header")
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(
            txt(
                t("view.column.name"),
                TYPE_SMALL_MEDIUM,
                p.text_secondary.ink(),
            )
            .grow(1.0),
        )
        .child(row().w(96.0).justify_end().child(txt(
            t("view.column.size"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )))
        .child(row().w(160.0).child(txt(
            t("view.column.modified"),
            TYPE_SMALL_MEDIUM,
            p.text_secondary.ink(),
        )));

    let rows = content
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| file_row(i, r, appearance, narrow));

    col()
        .key("files")
        .w_full()
        .h_full()
        .min_h(0.0)
        .role("list")
        .label(content.title.clone())
        .child(header)
        .child(
            col()
                .key("files/rows")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        )
}

pub(super) fn file_row(
    index: usize,
    r: &FileRow,
    appearance: theme::Appearance,
    narrow: bool,
) -> El {
    let p = appearance.palette();
    let size = r.size.map(i18n::size).unwrap_or_else(|| "-".into());
    let modified = r.modified.clone().unwrap_or_default();
    let mut line = row()
        .key(format!("files/row/{index}"))
        .h(28.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .hover_fill(p.surface_hover.ink())
        .child(super::glyph(
            if r.dir {
                &icons::FOLDER
            } else {
                &icons::DETAILS
            },
            16.0,
            if r.dir {
                p.accent.ink()
            } else {
                p.text_muted.ink()
            },
        ))
        .child(
            txt(r.name.clone(), TYPE_BODY, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(
            row()
                .w(96.0)
                .justify_end()
                .child(mono(size, TYPE_MONO, p.text_muted.ink())),
        );
    if !narrow {
        line = line.child(
            row()
                .w(160.0)
                .child(mono(modified, TYPE_MONO, p.text_muted.ink()).truncate()),
        );
    }
    line
}

/// Empty folder state, shared with the mounted file views.
pub(super) fn empty_state(appearance: theme::Appearance) -> El {
    files::empty::empty_folder(appearance.palette())
}

/// Streaming skeletons, shared with the mounted file views.
pub(super) fn loading_state(appearance: theme::Appearance) -> El {
    files::empty::loading_skeletons(appearance.palette(), 8)
}

pub(super) fn error_state(pane: &PaneView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let error = pane
        .content
        .error
        .clone()
        .unwrap_or_else(|| t("ops.error.unknown"));
    col()
        .key("files/error")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .padding(24.0)
        .child(super::glyph(&icons::WARNING, 32.0, p.danger.ink()))
        .child(
            txt(
                t_args("view.error.read", &[("error", error)]),
                TYPE_BODY,
                p.text_secondary.ink(),
            )
            .max_w(480.0)
            .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .child(text_button(t("common.retry"), appearance, true, |s, _| {
                    s.reload();
                }))
                .child(text_button(
                    t("view.open_parent"),
                    appearance,
                    false,
                    |s, _| {
                        s.up();
                    },
                )),
        )
}

pub(super) fn text_button(
    label: String,
    appearance: theme::Appearance,
    accent: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = appearance.palette();
    let (bg, fg) = if accent {
        (p.accent, p.text_on_accent)
    } else {
        (p.surface_active, p.text_primary)
    };
    row()
        .h(28.0)
        .px(12.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(label.clone())
        .fill(bg.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_BODY_MEDIUM, fg.ink()))
}

pub(super) fn inspector(m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let width = m
        .inspector_width
        .clamp(metrics::INSPECTOR_MIN, metrics::INSPECTOR_MAX);
    col()
        .key("inspector")
        .w(width)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(12.0)
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 0.0, 1.0], p.border_subtle.ink())
        .child(
            row()
                .h(36.0)
                .center_y()
                .gap(8.0)
                .child(txt(t("preview.title"), TYPE_SMALL_MEDIUM, p.text_primary.ink()).grow(1.0))
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .label(t("preview.close"))
                        .hover_fill(p.surface_hover.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(|s: &mut AppState, _: &mut Tx| s.shell.inspector_open = false)
                        .child(super::glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
                ),
        )
        .child(
            row()
                .key("inspector-thumb")
                .w_full()
                .h(120.0)
                .center()
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border.ink())
                .child(super::glyph(&icons::GRID, 32.0, p.text_muted.ink())),
        )
        .child(txt("main.rs", TYPE_BODY_MEDIUM, p.text_primary.ink()))
        .child(meta_row(
            t("dialog.properties.size"),
            i18n::size(4_312),
            appearance,
        ))
        .child(meta_row(
            t("dialog.properties.type"),
            "text/x-rust".into(),
            appearance,
        ))
        .child(meta_row(
            t("dialog.properties.modified"),
            "10:24".into(),
            appearance,
        ))
        .child(text_button(t("preview.open"), appearance, false, |_, _| {}))
}

pub(super) fn meta_row(label: String, value: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .child(txt(label, TYPE_SMALL, p.text_muted.ink()).w(120.0))
        .child(mono(value, TYPE_MONO, p.text_primary.ink()).truncate())
}

pub(super) fn sidebar_peek(m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut sb = m.sidebar.clone();
    sb.width = metrics::SIDEBAR_PEEK;
    el().key("sidebar-peek")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("sidebar-peek/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_SOFT))
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    s.toggle_sidebar();
                }),
        )
        .child(
            row()
                .key("sidebar-peek/panel")
                .pin(Some(0.0), Some(0.0), None, Some(0.0))
                .child(sidebar::sidebar(&sb, appearance)),
        )
}

pub(super) fn inspector_sheet(m: &ShellView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    el().key("inspector-sheet")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("inspector-sheet/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_SOFT)),
        )
        .child(
            row()
                .key("inspector-sheet/panel")
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .child(inspector(m, appearance)),
        )
}
