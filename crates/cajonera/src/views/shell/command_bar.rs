//! The Windows 11-style command bar directly beneath the toolbar:
//! `+ New ⌄ | Cut Copy Paste Rename Share Trash | Sort ⌄ ••• ⌄`.
//!
//! Its buttons and menus come from the action catalog (`actions.rs`). Every one reuses
//! the shell's existing `MenuCmd` dispatch and modal menu overlay, so keyboard
//! navigation, Escape, outside click dismissal and focus return behave identically
//! across single and split panes.

use super::actions::{self, Action, Context, Place};
use super::keys::{activate_pane, open_command_menu, run_menu_cmd};
use super::{Ink, MenuCmd, MenuItemView, MenuView, PaneView, glyph, icons, metrics, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY_MEDIUM};
use rune::{El, Tx, el, row};

/// Which dropdown menu on the command bar was requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandMenu {
    /// `+ New ⌄`: New Folder, New File.
    New,
    /// `⇅ Sort ⌄`: sort key and direction.
    Sort,
    /// `••• ⌄`: secondary selection and folder actions.
    More,
}

/// Build the dropdown model for `+ New ⌄`, `⇅ Sort ⌄` or `••• ⌄`.
pub(super) fn menu_model(kind: CommandMenu, context: &Context) -> MenuView {
    let items = actions::menu_actions(kind)
        .iter()
        .map(|action| match action {
            Some(action) => action.menu_item(context),
            None => MenuItemView::separator(),
        })
        .collect();
    MenuView { title: None, items }
}

/// Open one of the bar's menus where the button (or the menu) that asked for it was.
pub(super) fn open_menu(s: &mut AppState, kind: CommandMenu, tx: &mut Tx) {
    let pane = s
        .shell
        .active_pane()
        .map(|pane| pane.id)
        .unwrap_or_default();
    let menu = menu_model(kind, &Context::of_pane(s, pane));
    let point = s.shell.overlays.menu_point;
    let trigger = s.shell.overlays.menu_trigger.take().unwrap_or_default();
    open_command_menu(s, menu, point, trigger, tx);
}

/// How the buttons of one bar are drawn.
#[derive(Clone, Copy)]
struct Style {
    pane: u32,
    /// Narrow or split panes: smaller buttons without names.
    compact: bool,
    appearance: theme::Appearance,
}

impl Style {
    fn height(self) -> f32 {
        if self.compact {
            metrics::TOOLBAR_BUTTON
        } else {
            35.0
        }
    }

    fn icon(self) -> f32 {
        if self.compact { 16.0 } else { 18.0 }
    }
}

/// The part every button shares: size, states and accessibility.
fn button(key: &str, label: String, help: String, enabled: bool, style: Style) -> El {
    let p = style.appearance.palette();
    let button = row()
        .key(key.to_owned())
        .h(style.height())
        .center_y()
        .radius(theme::RADIUS_MD)
        .focusable(enabled)
        .role("button")
        .label(label)
        .help(help);
    if enabled {
        button
            .cursor(rune::Cursor::Pointer)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
    } else {
        button.cursor(rune::Cursor::Default).disabled(true)
    }
}

/// Run `command` for the pane of this bar. Commands that open a menu get it below the
/// button at `key`.
fn press(s: &mut AppState, tx: &mut Tx, pane: u32, key: &str, command: MenuCmd) {
    activate_pane(s, pane);
    let opens_menu = matches!(
        command,
        MenuCmd::CommandMenu(_) | MenuCmd::OpenWith | MenuCmd::SendViaKdeConnect
    );
    if !opens_menu {
        run_menu_cmd(s, command, tx);
        return;
    }
    let trigger = key.to_owned();
    tx.read_layout(key.to_owned(), move |s: &mut AppState, rect, tx| {
        s.shell.overlays.menu_point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
        s.shell.overlays.menu_trigger = Some(trigger);
        run_menu_cmd(s, command, tx);
    });
}

fn action_button(
    action: &'static Action,
    context: &Context,
    prefix: &str,
    show_name: bool,
    style: Style,
) -> El {
    let p = style.appearance.palette();
    let enabled = action.enabled(context);
    let name = action.name(context);
    let show_name = show_name && !style.compact;
    let (icon_ink, text_ink, chevron_ink) = if enabled {
        (p.text_secondary, p.text_primary, p.text_muted)
    } else {
        (p.text_disabled, p.text_disabled, p.text_disabled)
    };
    let mut button = button(
        action.key,
        name.clone(),
        action.help(context),
        enabled,
        style,
    )
    .child(glyph(action.icon, style.icon(), icon_ink.ink()));
    button = if show_name || action.is_menu() {
        button.px(if show_name { 8.0 } else { 6.0 }).gap(6.0)
    } else {
        button.w(style.height()).justify_center()
    };
    if show_name {
        button = button.child(txt(name, TYPE_BODY_MEDIUM, text_ink.ink()));
    }
    if action.is_menu() {
        button = button.child(glyph(&icons::CHEVRON_DOWN, 11.0, chevron_ink.ink()));
    }
    if enabled {
        let key = format!("{prefix}/{}", action.key);
        button = button.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(s, tx, style.pane, &key, action.command);
        });
    }
    button
}

/// A button that only the Trash or Bookmarks shows, always with its name when there is
/// room.
fn place_button(action: &'static Action, context: &Context, prefix: &str, style: Style) -> El {
    let p = style.appearance.palette();
    let enabled = action.enabled(context);
    let name = action.name(context);
    let (icon_ink, text_ink) = if enabled {
        (p.text_secondary, p.text_primary)
    } else {
        (p.text_disabled, p.text_disabled)
    };
    let mut button = button(action.key, name.clone(), name.clone(), enabled, style)
        .px(if style.compact { 8.0 } else { 10.0 })
        .gap(6.0)
        .child(glyph(
            action.icon,
            if style.compact { 15.0 } else { 16.0 },
            icon_ink.ink(),
        ));
    if !style.compact {
        button = button.child(txt(name, TYPE_BODY_MEDIUM, text_ink.ink()));
    }
    if enabled {
        let key = format!("{prefix}/{}", action.key);
        button = button.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(s, tx, style.pane, &key, action.command);
        });
    }
    button
}

fn more_button(context: &Context, prefix: &str, style: Style) -> El {
    let p = style.appearance.palette();
    let enabled = context.place == Place::Folder;
    let (icon_ink, chevron_ink) = if enabled {
        (p.text_secondary, p.text_muted)
    } else {
        (p.text_disabled, p.text_disabled)
    };
    let label = t("command_bar.more");
    let mut button = button("more", label.clone(), label, enabled, style)
        .px(6.0)
        .gap(6.0)
        .child(glyph(&icons::MORE, style.icon(), icon_ink.ink()))
        .child(glyph(&icons::CHEVRON_DOWN, 11.0, chevron_ink.ink()));
    if enabled {
        let key = format!("{prefix}/more");
        button = button.on_press(move |s: &mut AppState, tx: &mut Tx| {
            press(
                s,
                tx,
                style.pane,
                &key,
                MenuCmd::CommandMenu(CommandMenu::More),
            );
        });
    }
    button
}

/// Grid or list switch at the end of the bar in Bookmarks.
fn bookmark_layouts(s: &AppState, appearance: theme::Appearance) -> El {
    use super::bookmarks::BookmarkLayout;
    let p = appearance.palette();
    let segment =
        |key: &'static str, icon: &'static rune::Icon, help: String, layout: BookmarkLayout| {
            let ink = if s.bookmarks.layout == layout {
                p.accent
            } else {
                p.text_secondary
            };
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
                .child(glyph(icon, 15.0, ink.ink()))
        };
    row()
        .h(30.0)
        .px(2.0)
        .gap(2.0)
        .center_y()
        .radius(7.0)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .child(segment(
            "bookmarks/layout/grid",
            &icons::GRID,
            t("bookmarks.view.grid"),
            BookmarkLayout::Grid,
        ))
        .child(segment(
            "bookmarks/layout/list",
            &icons::LIST,
            t("bookmarks.view.list"),
            BookmarkLayout::List,
        ))
}

/// The bar, left to right; `None` separates groups.
static ITEMS: &[Option<&Action>] = &[
    Some(&actions::NEW),
    None,
    Some(&actions::CUT),
    Some(&actions::COPY),
    Some(&actions::PASTE),
    Some(&actions::RENAME),
    Some(&actions::SHARE),
    Some(&actions::TRASH),
    None,
    Some(&actions::SORT),
];

/// Render one pane's command bar.
pub(super) fn view(
    s: &AppState,
    pane: &PaneView,
    appearance: theme::Appearance,
    narrow: bool,
    lifted: bool,
) -> El {
    let p = appearance.palette();
    let context = Context::of_pane(s, pane.id);
    let room = s.pane_room.get(&pane.id).copied().unwrap_or_default();
    let compact = narrow
        || pane.toolbar.narrow
        || pane.toolbar.split_active
        || room != crate::views::toolbar::Room::Full;
    let style = Style {
        pane: pane.id,
        compact,
        appearance,
    };
    let prefix = if lifted {
        "shell/chrome-top/command-bar".to_owned()
    } else {
        format!("pane/{}/command-bar", pane.id)
    };
    let separator = || el().w(1.0).h(20.0).fill(p.border_subtle.ink());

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
        .label(t("command_bar.new"));
    for item in ITEMS {
        bar = bar.child(match item {
            Some(action) => action_button(
                action.in_place(context.place),
                &context,
                &prefix,
                action.is_menu(),
                style,
            ),
            None => separator(),
        });
    }
    bar = bar.child(more_button(&context, &prefix, style));
    let own = actions::place_actions(context.place);
    if !own.is_empty() {
        bar = bar.child(separator());
    }
    for action in own {
        bar = bar.child(place_button(action, &context, &prefix, style));
    }
    bar = bar
        .child(el().grow(1.0).min_w(0.0))
        .child(if context.place == Place::Bookmarks {
            bookmark_layouts(s, appearance)
        } else {
            crate::views::toolbar::trailing_controls(&pane.toolbar, room, compact, appearance)
        });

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
    use cajonera_core::{EntryKind, FileEntry, PaneId, SortSpec};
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
            &Context {
                count: 0,
                entries: 2,
                single_file: false,
                sort: SortSpec::default(),
                ..Context::default()
            },
        );
        let new_keys: Vec<&str> = none.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(new_keys, ["new-folder", "new-file"]);
        assert!(none.items.iter().all(|i| i.enabled));

        let single_more = menu_model(
            CommandMenu::More,
            &Context {
                count: 1,
                entries: 2,
                single_file: true,
                sort: SortSpec::default(),
                ..Context::default()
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
            &Context {
                count: 0,
                entries: 0,
                single_file: false,
                sort: SortSpec::default(),
                ..Context::default()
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
