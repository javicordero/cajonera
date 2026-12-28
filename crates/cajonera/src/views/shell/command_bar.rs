//! The Windows 11-style command bar directly beneath the toolbar:
//! `+ New ⌄ | Cut Copy Paste Rename Share Trash Properties ••• ⌄`.
//!
//! Every action reuses the shell's existing `MenuCmd` dispatch and modal menu
//! overlay (`open_command_menu`), so keyboard navigation, Escape, outside click
//! dismissal and focus return behave identically across single and split panes.

use super::keys::{open_command_menu, run_menu_cmd};
use super::{Ink, MenuCmd, MenuItemView, MenuView, PaneView, glyph, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY_MEDIUM};
use rune::{El, Tx, el, row};

use cajonera_core::{SortBy, SortSpec};

/// Which dropdown menu on the command bar was requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommandMenu {
    /// `+ New ⌄`: New Folder, New File.
    New,
    /// `⇅ Sort ⌄`: sort key and direction.
    Sort,
    /// `••• ⌄`: secondary selection and folder actions.
    More,
}

/// Snapshot of the active pane's selection and sort state for command bar actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CommandSelection {
    pub(super) count: u64,
    pub(super) entries: usize,
    pub(super) single_file: bool,
    pub(super) sort: SortSpec,
    pub(super) calculating_sizes: bool,
    pub(super) folder_sizes_enabled: bool,
}

impl CommandSelection {
    pub(super) fn of_pane(s: &AppState, pane_id: u32) -> Self {
        let Some(files) = s.files.get(&cajonera_core::PaneId(pane_id)) else {
            return Self::default();
        };
        let summary = files.summary();
        let single_file = summary.single.is_some_and(|index| {
            files
                .entries()
                .get(index)
                .is_some_and(|entry| matches!(entry.kind, cajonera_core::EntryKind::File))
        });
        Self {
            count: summary.count,
            entries: files.entries().len(),
            single_file,
            sort: files.sort(),
            calculating_sizes: s.folder_sizes.calculating_all(),
            folder_sizes_enabled: crate::folder_sizes::mode(s)
                != cajonera_core::config::FolderSizes::Off
                && s.search.is_none()
                && s.pane(cajonera_core::PaneId(pane_id)).is_some_and(|p| {
                    p.dir.state == cajonera_core::ListingState::Complete
                        && !matches!(
                            p.view,
                            cajonera_core::ViewMode::Grid | cajonera_core::ViewMode::Columns
                        )
                }),
        }
    }
}

/// Build the dropdown model for `+ New ⌄`, `⇅ Sort ⌄` or `••• ⌄`.
pub(super) fn menu_model(kind: CommandMenu, sel: CommandSelection) -> MenuView {
    let entry = |key: &str,
                 label: String,
                 shortcut: Option<&str>,
                 enabled: bool,
                 danger: bool,
                 action: MenuCmd| {
        super::keys::menu_entry(key, label, shortcut, enabled, false, danger, action)
    };
    let check = |key: &str, label: String, checked: bool, action: MenuCmd| {
        super::keys::menu_entry(key, label, None, true, checked, false, action)
    };
    let items = match kind {
        CommandMenu::New => vec![
            entry(
                "new-folder",
                t("ops.new_folder"),
                Some("Ctrl+Shift+N"),
                true,
                false,
                MenuCmd::NewFolder,
            ),
            entry(
                "new-file",
                t("ops.new_file"),
                Some("Ctrl+Alt+N"),
                true,
                false,
                MenuCmd::NewFile,
            ),
        ],
        CommandMenu::Sort => vec![
            check(
                "sort-name",
                t("view.sort.name"),
                sel.sort.by == SortBy::Name,
                MenuCmd::SortBy(SortBy::Name),
            ),
            check(
                "sort-size",
                t("view.sort.size"),
                sel.sort.by == SortBy::Size,
                MenuCmd::SortBy(SortBy::Size),
            ),
            check(
                "sort-type",
                t("view.sort.type"),
                sel.sort.by == SortBy::Type,
                MenuCmd::SortBy(SortBy::Type),
            ),
            check(
                "sort-modified",
                t("view.sort.modified"),
                sel.sort.by == SortBy::Modified,
                MenuCmd::SortBy(SortBy::Modified),
            ),
            MenuItemView::separator(),
            entry(
                "calculate-folder-sizes",
                t(if sel.calculating_sizes {
                    "sizes.cancel_all"
                } else {
                    "sizes.calculate_all"
                }),
                None,
                sel.folder_sizes_enabled && sel.entries > 0,
                false,
                MenuCmd::ToggleCalculateFolderSizes,
            ),
            MenuItemView::separator(),
            check(
                "sort-asc",
                t("view.sort.ascending"),
                !sel.sort.reverse,
                MenuCmd::SortReverse(false),
            ),
            check(
                "sort-desc",
                t("view.sort.descending"),
                sel.sort.reverse,
                MenuCmd::SortReverse(true),
            ),
        ],
        CommandMenu::More => vec![
            entry(
                "copy-path",
                t("ops.copy_path"),
                Some("Ctrl+Shift+C"),
                sel.count > 0,
                false,
                MenuCmd::CopyPath,
            ),
            entry(
                "duplicate",
                t("ops.duplicate"),
                Some("Ctrl+D"),
                sel.count > 0,
                false,
                MenuCmd::Duplicate,
            ),
            entry(
                "delete",
                t("ops.delete"),
                Some("Shift+Del"),
                sel.count > 0,
                true,
                MenuCmd::Delete,
            ),
            MenuItemView::separator(),
            entry(
                "open-with",
                t("ops.open_with"),
                None,
                sel.single_file,
                false,
                MenuCmd::OpenWith,
            ),
            entry(
                "terminal",
                t("ops.open_terminal"),
                Some("F4"),
                true,
                false,
                MenuCmd::OpenTerminal,
            ),
            MenuItemView::separator(),
            entry(
                "select-all",
                t("ops.select_all"),
                Some("Ctrl+A"),
                sel.entries > 0,
                false,
                MenuCmd::SelectAll,
            ),
            entry(
                "deselect-all",
                t("ops.deselect_all"),
                Some("Ctrl+Shift+A"),
                sel.count > 0,
                false,
                MenuCmd::DeselectAll,
            ),
            MenuItemView::separator(),
            entry(
                "properties",
                t("ops.properties"),
                Some("Alt+Enter"),
                true,
                false,
                MenuCmd::Properties,
            ),
        ],
    };
    MenuView { title: None, items }
}

#[allow(clippy::too_many_arguments)]
fn dropdown_button(
    key: String,
    label: String,
    icon: &'static rune::Icon,
    text_label: Option<String>,
    enabled: bool,
    compact: bool,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = appearance.palette();
    let h = if compact {
        metrics::TOOLBAR_BUTTON
    } else {
        35.0
    };
    let icon_px = if compact { 16.0 } else { 18.0 };
    let (icon_fg, text_fg, chev_fg) = if enabled {
        (p.text_secondary, p.text_primary, p.text_muted)
    } else {
        (p.text_disabled, p.text_disabled, p.text_disabled)
    };
    let mut btn = row()
        .key(key)
        .h(h)
        .px(if text_label.is_some() { 8.0 } else { 6.0 })
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(enabled)
        .role("button")
        .label(label.clone())
        .help(label)
        .child(glyph(icon, icon_px, icon_fg.ink()));
    if enabled {
        btn = btn
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(on_press);
    } else {
        btn = btn.cursor(rune::Cursor::Default).disabled(true);
    }
    if let Some(text_label) = text_label {
        btn = btn.child(txt(text_label, TYPE_BODY_MEDIUM, text_fg.ink()));
    }
    btn.child(glyph(&icons::CHEVRON_DOWN, 11.0, chev_fg.ink()))
}

fn cmd_button(
    key: &'static str,
    icon: &'static rune::Icon,
    label: String,
    enabled: bool,
    compact: bool,
    appearance: theme::Appearance,
    cmd: MenuCmd,
) -> El {
    let p = appearance.palette();
    let size = if compact {
        metrics::TOOLBAR_BUTTON
    } else {
        35.0
    };
    let icon_px = if compact { 16.0 } else { 18.0 };
    let fg = if enabled {
        p.text_secondary
    } else {
        p.text_disabled
    };
    let shortcut = match cmd {
        MenuCmd::Cut => Some("Ctrl+X"),
        MenuCmd::Copy => Some("Ctrl+C"),
        MenuCmd::Paste => Some("Ctrl+V"),
        MenuCmd::Rename => Some("F2"),
        MenuCmd::Trash => Some("Del"),
        _ => None,
    };
    let help = shortcut.map_or_else(|| label.clone(), |key| format!("{label}  ·  {key}"));
    let mut button = row()
        .key(key)
        .size(size, size)
        .center()
        .radius(theme::RADIUS_MD)
        .focusable(enabled)
        .role("button")
        .label(label)
        .help(help)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(glyph(icon, icon_px, fg.ink()));
    if enabled {
        button = button.cursor(rune::Cursor::Pointer);
    } else {
        button = button.disabled(true);
    }
    button.on_press(move |s: &mut AppState, tx: &mut Tx| {
        run_menu_cmd(s, cmd, tx);
    })
}

/// Render one pane's command bar.
pub(super) fn view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
    lifted: bool,
) -> El {
    let p = appearance.palette();
    let pane_id = pane.id;
    let sel = CommandSelection::of_pane(s, pane_id);
    let in_bookmarks = s.bookmarks.active;
    let in_trash = {
        #[cfg(any(windows, target_os = "linux"))]
        {
            s.trash.open
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    };
    let in_virtual = in_trash || in_bookmarks;
    let trash_selected = {
        #[cfg(any(windows, target_os = "linux"))]
        {
            if in_trash {
                super::trash::selected_index(s)
            } else {
                None
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None::<usize>
        }
    };
    let has_selection = !in_virtual && sel.count > 0;
    let single = !in_virtual && sel.count == 1;
    let share_enabled = !in_virtual && cfg!(windows) && sel.count > 0;
    let share_label = if cfg!(windows) {
        t("ops.share")
    } else {
        t("ops.share_unavailable")
    };
    let room = s.pane_room.get(&pane_id).copied().unwrap_or_default();
    let compact = narrow
        || pane.toolbar.narrow
        || pane.toolbar.split_active
        || room != crate::views::toolbar::Room::Full;

    let bar_prefix = if lifted {
        "shell/chrome-top/command-bar".to_owned()
    } else {
        format!("pane/{pane_id}/command-bar")
    };
    let new_key = format!("{bar_prefix}/new");
    let sort_key = format!("{bar_prefix}/sort");
    let more_key = format!("{bar_prefix}/more");

    let new_btn = dropdown_button(
        "new".to_owned(),
        t("command_bar.new"),
        &icons::PLUS_CIRCLE,
        (!compact).then(|| t("command_bar.new")),
        !in_virtual,
        compact,
        appearance,
        move |_, tx| {
            let trigger = new_key.clone();
            tx.read_layout(new_key.clone(), move |s: &mut AppState, rect, tx| {
                let point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
                let sel = CommandSelection::of_pane(s, pane_id);
                let menu = menu_model(CommandMenu::New, sel);
                open_command_menu(s, menu, point, trigger, tx);
            });
        },
    );

    let sort_btn = dropdown_button(
        "sort".to_owned(),
        t("command_bar.sort"),
        &icons::SORT,
        (!compact).then(|| t("command_bar.sort")),
        !in_bookmarks,
        compact,
        appearance,
        move |_, tx| {
            let trigger = sort_key.clone();
            tx.read_layout(sort_key.clone(), move |s: &mut AppState, rect, tx| {
                let point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
                let mut sel = CommandSelection::of_pane(s, pane_id);
                sel.folder_sizes_enabled &= !in_virtual;
                let menu = menu_model(CommandMenu::Sort, sel);
                open_command_menu(s, menu, point, trigger, tx);
            });
        },
    );

    let more_btn = dropdown_button(
        "more".to_owned(),
        t("command_bar.more"),
        &icons::MORE,
        None,
        !in_virtual,
        compact,
        appearance,
        move |_, tx| {
            let trigger = more_key.clone();
            tx.read_layout(more_key.clone(), move |s: &mut AppState, rect, tx| {
                let point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
                let sel = CommandSelection::of_pane(s, pane_id);
                let menu = menu_model(CommandMenu::More, sel);
                open_command_menu(s, menu, point, trigger, tx);
            });
        },
    );

    let trash_btn = if in_trash {
        let enabled = trash_selected.is_some();
        let size = if compact {
            metrics::TOOLBAR_BUTTON
        } else {
            32.0
        };
        let icon_px = if compact { 16.0 } else { 17.0 };
        let fg = if enabled {
            p.text_secondary
        } else {
            p.text_disabled
        };
        let mut button = row()
            .key("trash")
            .size(size, size)
            .center()
            .radius(theme::RADIUS_MD)
            .focusable(enabled)
            .role("button")
            .label(t("ops.delete"))
            .help(t("ops.delete"))
            .child(glyph(&icons::TRASH, icon_px, fg.ink()));
        if let Some(sel) = trash_selected {
            button = button
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(move |s: &mut AppState, _: &mut Tx| {
                    #[cfg(any(windows, target_os = "linux"))]
                    super::trash::request_delete(s, sel);
                    #[cfg(not(any(windows, target_os = "linux")))]
                    let _ = (s, sel);
                });
        } else {
            button = button.cursor(rune::Cursor::Default).disabled(true);
        }
        button
    } else {
        cmd_button(
            "trash",
            &icons::TRASH,
            t("ops.trash"),
            has_selection,
            compact,
            appearance,
            MenuCmd::Trash,
        )
    };

    let sep = || el().w(1.0).h(20.0).fill(p.border_subtle.ink());

    let mut bar = row()
        .key("command-bar")
        .w_full()
        .h(metrics::COMMAND_BAR)
        .px(metrics::SIDEBAR_PADDING)
        .gap(if compact { 2.0 } else { 6.0 })
        .center_y()
        .fill(crate::theme::window_fill(p.bg).ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .role("toolbar")
        .label(t("command_bar.new"))
        .child(new_btn)
        .child(sep())
        .child(cmd_button(
            "cut",
            &icons::CUT,
            t("ops.cut"),
            has_selection,
            compact,
            appearance,
            MenuCmd::Cut,
        ))
        .child(cmd_button(
            "copy",
            &icons::COPY,
            t("ops.copy"),
            has_selection,
            compact,
            appearance,
            MenuCmd::Copy,
        ))
        .child(cmd_button(
            "paste",
            &icons::PASTE,
            t("ops.paste"),
            !in_virtual,
            compact,
            appearance,
            MenuCmd::Paste,
        ))
        .child(cmd_button(
            "rename",
            &icons::RENAME,
            t("ops.rename"),
            single,
            compact,
            appearance,
            MenuCmd::Rename,
        ))
        .child(cmd_button(
            "share",
            &icons::SHARE,
            share_label,
            share_enabled,
            compact,
            appearance,
            MenuCmd::Share,
        ))
        .child(trash_btn)
        .child(sep())
        .child(sort_btn)
        .child(more_btn);

    if in_trash {
        let (trash_count, loading) = {
            #[cfg(any(windows, target_os = "linux"))]
            {
                (super::trash::item_count(s), super::trash::is_loading(s))
            }
            #[cfg(not(any(windows, target_os = "linux")))]
            {
                (0usize, false)
            }
        };
        let btn_h = if compact {
            metrics::TOOLBAR_BUTTON
        } else {
            35.0
        };
        let reload_enabled = !loading;
        let mut reload_btn = row()
            .key("trash-reload")
            .h(btn_h)
            .px(if compact { 8.0 } else { 10.0 })
            .gap(6.0)
            .center_y()
            .radius(theme::RADIUS_MD)
            .focusable(reload_enabled)
            .role("button")
            .label(t("nav.reload"))
            .help(t("nav.reload"))
            .child(glyph(
                &icons::RELOAD,
                if compact { 15.0 } else { 16.0 },
                if reload_enabled {
                    p.text_secondary
                } else {
                    p.text_disabled
                }
                .ink(),
            ));
        if reload_enabled {
            reload_btn = reload_btn
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    #[cfg(any(windows, target_os = "linux"))]
                    super::trash::reload(s);
                    #[cfg(not(any(windows, target_os = "linux")))]
                    let _ = s;
                });
        } else {
            reload_btn = reload_btn.cursor(rune::Cursor::Default).disabled(true);
        }
        if !compact {
            reload_btn = reload_btn.child(txt(
                t("nav.reload"),
                TYPE_BODY_MEDIUM,
                if reload_enabled {
                    p.text_primary
                } else {
                    p.text_disabled
                }
                .ink(),
            ));
        }

        let empty_enabled = !loading && trash_count > 0;
        let mut empty_btn = row()
            .key("trash-empty")
            .h(btn_h)
            .px(if compact { 8.0 } else { 10.0 })
            .gap(6.0)
            .center_y()
            .radius(theme::RADIUS_MD)
            .focusable(empty_enabled)
            .role("button")
            .label(t("trash.empty"))
            .help(t("trash.empty"))
            .child(glyph(
                &icons::TRASH,
                if compact { 15.0 } else { 16.0 },
                if empty_enabled {
                    p.text_secondary
                } else {
                    p.text_disabled
                }
                .ink(),
            ));
        if empty_enabled {
            empty_btn = empty_btn
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    #[cfg(any(windows, target_os = "linux"))]
                    super::trash::request_empty(s);
                    #[cfg(not(any(windows, target_os = "linux")))]
                    let _ = s;
                });
        } else {
            empty_btn = empty_btn.cursor(rune::Cursor::Default).disabled(true);
        }
        if !compact {
            empty_btn = empty_btn.child(txt(
                t("trash.empty"),
                TYPE_BODY_MEDIUM,
                if empty_enabled {
                    p.text_primary
                } else {
                    p.text_disabled
                }
                .ink(),
            ));
        }

        bar = bar.child(sep()).child(reload_btn).child(empty_btn);
    }

    if in_bookmarks {
        let btn_h = if compact {
            metrics::TOOLBAR_BUTTON
        } else {
            35.0
        };
        let new_col_btn = row()
            .key("bookmarks/new-collection")
            .h(btn_h)
            .px(if compact { 8.0 } else { 10.0 })
            .gap(6.0)
            .center_y()
            .radius(theme::RADIUS_MD)
            .focusable(true)
            .role("button")
            .label(t("bookmarks.new_collection"))
            .help(t("bookmarks.new_collection"))
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, _: &mut Tx| {
                super::bookmarks::open_new_collection_dialog(s);
            })
            .child(glyph(
                &icons::FOLDER,
                if compact { 15.0 } else { 16.0 },
                p.text_secondary.ink(),
            ));
        let new_col_btn = if !compact {
            new_col_btn.child(txt(
                t("bookmarks.new_collection"),
                TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            ))
        } else {
            new_col_btn
        };

        let add_btn = row()
            .key("bookmarks/add")
            .h(btn_h)
            .px(if compact { 8.0 } else { 10.0 })
            .gap(6.0)
            .center_y()
            .radius(theme::RADIUS_MD)
            .focusable(true)
            .role("button")
            .label(t("bookmarks.add"))
            .help(t("bookmarks.add"))
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, _: &mut Tx| {
                super::bookmarks::open_add_dialog(s);
            })
            .child(glyph(
                &icons::PLUS_CIRCLE,
                if compact { 15.0 } else { 16.0 },
                p.text_secondary.ink(),
            ));
        let add_btn = if !compact {
            add_btn.child(txt(
                t("bookmarks.add"),
                TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            ))
        } else {
            add_btn
        };

        let bm_layout = s.bookmarks.layout;
        let seg_btn = |key: &'static str,
                       ic: &'static rune::Icon,
                       help: String,
                       active: bool,
                       layout: super::bookmarks::BookmarkLayout| {
            row()
                .key(key)
                .size(28.0, 26.0)
                .center()
                .radius(5.0)
                .hover_fill(p.surface_hover.ink())
                .focusable(true)
                .role("button")
                .label(help.clone())
                .help(help)
                .cursor(rune::Cursor::Pointer)
                .focus_ring(1.5, 1.0, p.focus_ring.ink())
                .on_press(move |s: &mut AppState, _: &mut Tx| s.bookmarks.layout = layout)
                .child(glyph(
                    ic,
                    15.0,
                    if active {
                        p.accent.ink()
                    } else {
                        p.text_secondary.ink()
                    },
                ))
        };
        let layout_switch = row()
            .h(30.0)
            .px(2.0)
            .gap(2.0)
            .center_y()
            .radius(7.0)
            .fill(p.surface_overlay.ink())
            .border(1.0, p.border.ink())
            .child(seg_btn(
                "bookmarks/layout/grid",
                &icons::GRID,
                t("bookmarks.view.grid"),
                bm_layout == super::bookmarks::BookmarkLayout::Grid,
                super::bookmarks::BookmarkLayout::Grid,
            ))
            .child(seg_btn(
                "bookmarks/layout/list",
                &icons::LIST,
                t("bookmarks.view.list"),
                bm_layout == super::bookmarks::BookmarkLayout::List,
                super::bookmarks::BookmarkLayout::List,
            ));

        bar = bar
            .child(sep())
            .child(new_col_btn)
            .child(add_btn)
            .child(el().grow(1.0).min_w(0.0))
            .child(layout_switch);
    } else {
        bar = bar
            .child(el().grow(1.0).min_w(0.0))
            .child(crate::views::toolbar::trailing_controls(
                &pane.toolbar,
                room,
                compact,
                appearance,
            ));
    }

    let bar = bar;

    if pane.active {
        bar
    } else {
        bar.opacity(theme::OPACITY_INACTIVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::files::{FilesHost, FilesPane};
    use crate::views::shell::{ShellView, view as shell_view};
    use cajonera_core::{EntryKind, FileEntry, PaneId};
    use rune::{Cx, Env, Runtime};
    use std::path::PathBuf;

    fn render_shell(state: &AppState, _: &mut Cx<AppState>) -> El {
        shell_view(state, &state.shell)
    }

    fn state_with_entries(entries: Vec<FileEntry>, selected: Vec<PathBuf>) -> AppState {
        let mut state = AppState::default();
        let pane_id = PaneId(0);
        let mut files = FilesPane::new(theme::Appearance::Dark);
        files.set_entries(entries);
        files.files_mut().selection.set_paths(selected, false);
        state.files.insert(pane_id, files);
        state.shell = ShellView::sample();
        state
    }

    fn sample_entry(id: u32, name: &str, kind: EntryKind) -> FileEntry {
        FileEntry {
            id,
            name: name.into(),
            path: PathBuf::from(format!("/tmp/{name}")),
            kind,
            hidden: false,
            size: Some(128),
            modified: None,
            mime: None,
            icon: String::new(),
            meta: cajonera_core::MetaState::Ready,
        }
    }

    #[test]
    fn command_bar_menus_match_selection_state() {
        let none = menu_model(
            CommandMenu::New,
            CommandSelection {
                count: 0,
                entries: 2,
                single_file: false,
                sort: SortSpec::default(),
                ..CommandSelection::default()
            },
        );
        let new_keys: Vec<&str> = none.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(new_keys, ["new-folder", "new-file"]);
        assert!(none.items.iter().all(|i| i.enabled));

        let single_more = menu_model(
            CommandMenu::More,
            CommandSelection {
                count: 1,
                entries: 2,
                single_file: true,
                sort: SortSpec::default(),
                ..CommandSelection::default()
            },
        );
        let item = |k: &str| single_more.items.iter().find(|i| i.key == k).unwrap();
        assert!(item("copy-path").enabled);
        assert!(item("duplicate").enabled);
        assert!(item("delete").enabled && item("delete").danger);
        assert!(item("open-with").enabled);
        assert!(item("select-all").enabled);
        assert!(item("deselect-all").enabled);
        assert!(item("properties").enabled);

        let empty_more = menu_model(
            CommandMenu::More,
            CommandSelection {
                count: 0,
                entries: 0,
                single_file: false,
                sort: SortSpec::default(),
                ..CommandSelection::default()
            },
        );
        let empty_item = |k: &str| empty_more.items.iter().find(|i| i.key == k).unwrap();
        assert!(!empty_item("copy-path").enabled);
        assert!(!empty_item("duplicate").enabled);
        assert!(!empty_item("delete").enabled);
        assert!(!empty_item("open-with").enabled);
        assert!(!empty_item("select-all").enabled);
        assert!(!empty_item("deselect-all").enabled);
        assert!(empty_item("properties").enabled);
    }

    #[test]
    fn command_bar_buttons_render_and_open_dropdowns() {
        std::thread::Builder::new()
            .name("command-bar-test".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let entries = vec![
                    sample_entry(1, "a.txt", EntryKind::File),
                    sample_entry(2, "b.txt", EntryKind::File),
                ];
                let selected = vec![entries[0].path.clone()];
                let state = state_with_entries(entries, selected);
                let mut rt =
                    Runtime::new(state, render_shell, (1180.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);

                for key in [
                    "shell/chrome-top/command-bar",
                    "shell/chrome-top/command-bar/new",
                    "shell/chrome-top/command-bar/cut",
                    "shell/chrome-top/command-bar/copy",
                    "shell/chrome-top/command-bar/paste",
                    "shell/chrome-top/command-bar/rename",
                    "shell/chrome-top/command-bar/share",
                    "shell/chrome-top/command-bar/trash",
                    "shell/chrome-top/command-bar/sort",
                    "shell/chrome-top/command-bar/more",
                ] {
                    assert!(rt.presented(key).is_some(), "missing {key}");
                }

                let bar = rt.presented("shell/chrome-top/command-bar").unwrap().0;
                let more = rt.presented("shell/chrome-top/command-bar/more").unwrap().0;
                assert!(
                    more[0] + more[2] <= bar[0] + bar[2],
                    "more button stays inside command bar: more={more:?} bar={bar:?}"
                );

                // Click `+ New ⌄` and confirm its dropdown opens anchored right below it.
                let new_rect = rt.presented("shell/chrome-top/command-bar/new").unwrap().0;
                let (cx, cy) = (
                    new_rect[0] + new_rect[2] / 2.0,
                    new_rect[1] + new_rect[3] / 2.0,
                );
                rt.pointer_down(cx, cy);
                rt.pointer_up(cx, cy);
                let _ = rt.frame(1.0 / 60.0);
                let _ = rt.frame(2.0 / 60.0);
                let point = rt
                    .state
                    .shell
                    .overlays
                    .menu_point
                    .expect("new dropdown must anchor to the button, not top-right fallback");
                assert!(
                    (point.0 - new_rect[0]).abs() < 1.0
                        && (point.1 - (new_rect[1] + new_rect[3] + 2.0)).abs() < 1.0,
                    "unexpected anchor point {point:?} for button {new_rect:?}"
                );
                let menu = rt
                    .state
                    .shell
                    .overlays
                    .menu
                    .as_ref()
                    .expect("new dropdown opens");
                let keys: Vec<&str> = menu.items.iter().map(|i| i.key.as_str()).collect();
                assert_eq!(keys, ["new-folder", "new-file"]);
                assert!(rt.presented("menu/new-folder").is_some());
                let menu_rect = rt.presented("overlay/menu").expect("menu presented").0;
                assert!(
                    (menu_rect[0] - new_rect[0]).abs() < 2.0,
                    "menu left edge aligns with button: menu={menu_rect:?} new={new_rect:?}"
                );
                assert!(
                    menu_rect[1] >= new_rect[1] + new_rect[3],
                    "menu opens below button: menu={menu_rect:?} new={new_rect:?}"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn command_bar_fits_narrow_pane() {
        std::thread::Builder::new()
            .name("command-bar-narrow".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let state = AppState {
                    shell: ShellView::sample_narrow(),
                    ..AppState::default()
                };
                let mut rt = Runtime::new(state, render_shell, (420.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                let bar = rt
                    .presented("shell/chrome-top/command-bar")
                    .expect("bar present")
                    .0;
                let more = rt
                    .presented("shell/chrome-top/command-bar/more")
                    .expect("more present")
                    .0;
                assert!(
                    more[0] + more[2] <= bar[0] + bar[2] + 0.5,
                    "more button stays inside narrow command bar: more={more:?} bar={bar:?}"
                );
            })
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }
}
