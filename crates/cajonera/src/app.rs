//! Rune app hooks: core startup, the Wake adapter and the root view.

use cajonera_core::Wake;
use rune::{Anim, Cx, El, Waker};

use crate::state::{AppState, Startup};
use crate::views::shell::{self, ShellView};

/// Bridges the core's Wake contract to Rune's waker.
pub(crate) struct RuneWake(pub rune::Waker);

impl Wake for RuneWake {
    fn wake(&self) {
        (self.0)();
    }
}

/// AppSpec setup: pick the locale, build the startup shell without touching the filesystem.
///
/// Nothing heavy runs here: the core only spawns its (blocked) workers, and config /
/// session files are read from `App::on_ready`, after the first frame.
pub fn setup(state: &mut AppState, waker: Waker) {
    if state.windows.primary() {
        crate::i18n::init(None);
    }
    if state.startup != Startup::Pending {
        // A headless scene already built its shell, home and listing data and
        // marked startup Ready. Do not read user config/session or start core
        // threads: the snapshot must be deterministic and touch nothing personal.
        // English is pinned so the environment's locale never changes a snap.
        crate::i18n::set_scene_language();
        return;
    }
    state.shell = ShellView::from_state(state);
    state.wake = Some(waker);
}

/// Root view: the explorer shell (tabs, sidebar, panes, status bar, overlays).
pub fn view(state: &AppState, cx: &mut Cx<AppState>) -> El {
    // The OS appearance is only reachable from the view context at this Rune rev;
    // ThemeMode::System resolves against it in AppState::appearance.
    state.system_dark.set(cx.system_dark());
    state.window_size.set(cx.window_size());
    let insets = cx.chrome_insets();
    state.chrome_insets.set((
        insets.leading,
        insets.trailing,
        rune_settings::show_controls(insets, cx.is_full_screen()).then(|| cx.is_maximized()),
    ));
    crate::theme::set_custom(state.active_theme_custom());
    cx.titlebar_height(if state.shell.panes.len() > 1 {
        crate::views::metrics::WINDOW_TITLEBAR
    } else {
        crate::views::sizing::tab_height(state)
    });
    cx.caption_color(state.appearance().palette().text_primary.to_rune());
    // Hover enters instantly (Rune's default) and must also leave instantly:
    // a fading-out element would still be dimming while the pointer already
    // hovers the next one when moving fast across rows/buttons.
    shell::view(state, &state.shell).hover_motion_within(Anim::INSTANT, Anim::INSTANT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn root_view_is_the_explorer_shell() {
        on_big_stack(|| {
            let state = AppState {
                shell: ShellView::launch(),
                ..AppState::default()
            };
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            for key in ["shell", "tab-strip", "sidebar", "toolbar", "status-bar"] {
                assert!(rt.find(key).is_some(), "missing {key}");
            }
        });
    }

    fn virtual_hover_tree(within: bool) -> El {
        use rune::{Color, GrowthSpec, ScrollSpec, col, row};
        let rows = col()
            .key("rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                20,
                24.0,
                |_s: &(), i| format!("row{i}").into(),
                |_s: &(), _i| {
                    row()
                        .w_full()
                        .h(24.0)
                        .hover_fill(Color::WHITE)
                        .press_fill(Color::WHITE)
                },
            );
        let mut root = col().key("root").w_full().h_full().child(
            col()
                .key("viewport")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );
        if within {
            root = root.hover_motion_within(Anim::INSTANT, Anim::INSTANT);
        }
        root
    }

    fn virtual_hover_within(_s: &(), _cx: &mut Cx<()>) -> El {
        virtual_hover_tree(true)
    }

    fn virtual_hover_plain(_s: &(), _cx: &mut Cx<()>) -> El {
        virtual_hover_tree(false)
    }

    fn hover_exit_animating(view: fn(&(), &mut Cx<()>) -> El) -> bool {
        let mut rt = Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let _ = rt.frame(1.0 / 60.0);
        let (x0, y0) = rt.find("row0").expect("row0 mounted");
        rt.pointer_move(x0, y0);
        let _ = rt.frame(1.0 / 60.0);
        let (x1, y1) = rt.find("row1").expect("row1 mounted");
        rt.pointer_move(x1, y1);
        rt.frame(1.0 / 120.0)
    }

    #[test]
    fn list_row_hover_exit_is_instant_in_the_app_view() {
        use std::path::PathBuf;

        use cajonera_core::session::Workspace;
        use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};

        on_big_stack(|| {
            let root = PathBuf::from("/work");
            let mut workspace = Workspace::new();
            workspace.open_tab(&root, ViewMode::List);
            let mut state = AppState {
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            let entries: Vec<FileEntry> = (0..8)
                .map(|i| FileEntry {
                    readonly: false,
                    id: i as u32 + 1,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join(format!("f{i}"))),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join(format!("f{i}"))),
                    ))
                    .1,
                    kind: EntryKind::Dir,
                    hidden: false,
                    size: None,
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Pending,
                    extra: None,
                })
                .collect();
            state
                .files_pane_mut()
                .change_directory(root.clone(), entries);
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let _ = rt.frame(1.0 / 60.0);
            let settled = rt.frame(1.0 / 60.0);
            assert!(
                !settled,
                "the mounted shell must be at rest before hovering"
            );
            let row0 = crate::views::files::row_key(&root.join("f0")).into_owned();
            let row1 = crate::views::files::row_key(&root.join("f1")).into_owned();
            let (x0, y0) = rt.find(&row0).expect("list row 0 mounted");
            rt.pointer_move(x0, y0);
            let _ = rt.frame(1.0 / 60.0);
            let (x1, y1) = rt.find(&row1).expect("list row 1 mounted");
            rt.pointer_move(x1, y1);
            let animating = rt.frame(1.0 / 120.0);
            assert!(
                !animating,
                "moving from list row 0 to row 1 must not start a fade-out"
            );
        });
    }

    #[test]
    fn ctrl_wheel_zooms_the_icons_view_only() {
        use std::path::PathBuf;

        use crate::views::files::FilesHost;
        use cajonera_core::session::Workspace;
        use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};
        use rune::{Mods, WheelEvent};

        on_big_stack(|| {
            let root = PathBuf::from("/work");
            let mut workspace = Workspace::new();
            workspace.open_tab(&root, ViewMode::Grid);
            let mut state = AppState {
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            state.set_icon_size(64);
            let entries = vec![FileEntry {
                readonly: false,
                id: 1,
                parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                    &(root.join("song.mp3")),
                ))
                .0,
                name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                    &(root.join("song.mp3")),
                ))
                .1,
                kind: EntryKind::File,
                hidden: false,
                size: None,
                modified: None,
                mime: None,
                icon: Default::default(),
                meta: MetaState::Pending,
                extra: None,
            }];
            let files = state.files_pane_mut();
            files.change_directory(root.clone(), entries);
            files.set_mode(ViewMode::Grid);
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let _ = rt.frame(1.0 / 60.0);
            let tile = crate::views::files::row_key(&root.join("song.mp3")).into_owned();
            let (x, y) = rt.find(&tile).expect("tile mounted");
            rt.pointer_move(x, y);

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let mut turn = |ticks: f32, mods: Mods| {
                let event = WheelEvent::new(0.0, ticks * 48.0)
                    .at(x, y)
                    .ticks(Some(ticks))
                    .mods(mods);
                rt.wheel_event(event);
                let _ = rt.frame(1.0 / 60.0);
                rt.state.files_pane().unwrap().files().grid.icon_size.px()
            };
            assert_eq!(turn(1.0, Mods::default()), 64.0, "a plain wheel scrolls");
            assert_eq!(turn(1.0, ctrl), 72.0);
            assert_eq!(turn(-2.0, ctrl), 56.0);
            assert_eq!(turn(0.5, ctrl), 56.0, "half a notch waits for the rest");
            assert_eq!(turn(0.5, ctrl), 64.0);
            assert_eq!(turn(50.0, ctrl), 256.0);
            assert_eq!(turn(-1.0, ctrl), 248.0, "no hidden steps past the end");

            let mut state = rt.state;
            state.files_pane_mut().set_mode(ViewMode::List);
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            let _ = rt.frame(1.0 / 60.0);
            let (x, y) = rt.find(&tile).expect("row mounted");
            rt.wheel_event(
                WheelEvent::new(0.0, 48.0)
                    .at(x, y)
                    .ticks(Some(1.0))
                    .mods(ctrl),
            );
            let _ = rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.icon_size, 248, "only the Icons view zooms");
        });
    }

    #[test]
    fn photos_zoom_with_the_wheel_and_the_keys_and_keep_their_place() {
        use std::path::PathBuf;

        use crate::views::files::FilesHost;
        use cajonera_core::session::Workspace;
        use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};
        use rune::{Key, KeyEvent, Mods, WheelEvent};

        on_big_stack(|| {
            let root = PathBuf::from("/work");
            let mut workspace = Workspace::new();
            workspace.open_tab(&root, ViewMode::Photos);
            let mut state = AppState {
                workspace,
                ..AppState::default()
            };
            state.sync_shell();
            state.set_icon_size(64);
            let entries = (0..300)
                .map(|id| FileEntry {
                    readonly: false,
                    id,
                    parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join(format!("{id:03}.png"))),
                    ))
                    .0,
                    name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                        &(root.join(format!("{id:03}.png"))),
                    ))
                    .1,
                    kind: EntryKind::File,
                    hidden: false,
                    size: None,
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Pending,
                    extra: None,
                })
                .collect();
            let files = state.files_pane_mut();
            files.change_directory(root.clone(), entries);
            files.set_mode(ViewMode::Photos);
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            fn settle(rt: &mut Runtime<AppState>) {
                for _ in 0..90 {
                    let _ = rt.frame(1.0 / 60.0);
                }
            }
            /// Name, top and width of the pictures on screen, from the top.
            fn shown(rt: &Runtime<AppState>) -> Vec<(String, f32, f32)> {
                let elements = rt.elements();
                let mut tiles: Vec<_> = elements
                    .iter()
                    .filter_map(|e| {
                        let name = e.key.as_deref()?.strip_prefix("photo/")?;
                        Some((name.to_owned(), e.rect[1], e.rect[2]))
                    })
                    .collect();
                tiles.sort_by(|a, b| a.0.cmp(&b.0));
                tiles
            }
            settle(&mut rt);
            let start = shown(&rt);
            let wall_top = start[0].1;
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let wheel = |rt: &mut Runtime<AppState>, ticks: f32, mods: Mods| {
                let event = WheelEvent::new(0.0, ticks * 48.0)
                    .at(600.0, 450.0)
                    .ticks(Some(ticks))
                    .mods(mods);
                rt.wheel_event(event);
                settle(rt);
            };
            rt.pointer_move(600.0, 450.0);

            wheel(&mut rt, 1.0, ctrl);
            let bigger = shown(&rt);
            assert_eq!(bigger[0].0, start[0].0);
            assert!((bigger[0].1 - start[0].1).abs() < 1.0, "stays at the top");
            assert!(bigger[0].2 > start[0].2 + 10.0, "one notch is enough");
            wheel(&mut rt, -1.0, ctrl);
            assert_eq!(shown(&rt)[0].2, start[0].2, "and one goes back");

            wheel(&mut rt, -30.0, Mods::default());
            let top = |rt: &Runtime<AppState>| {
                rt.state
                    .files_pane()
                    .unwrap()
                    .files()
                    .photos
                    .place()
                    .unwrap()
            };
            let before = top(&rt);
            assert!(before.index() > 12, "scrolled: {before:?}");
            for (key, wider) in [('+', true), ('+', true), ('-', false), ('0', false)] {
                let was = shown(&rt)[0].2;
                rt.key(KeyEvent {
                    key: Key::Command(key),
                    mods: ctrl,
                });
                settle(&mut rt);
                let tiles = shown(&rt);
                assert_eq!(tiles[0].2 > was, wider, "Ctrl+{key}");
                assert_eq!(top(&rt).index(), before.index(), "Ctrl+{key}");
                let kept = format!("{:03}.png", before.index());
                let kept = tiles.iter().find(|t| t.0.ends_with(&kept)).unwrap();
                assert!((kept.1 - wall_top).abs() < 200.0, "Ctrl+{key}: {kept:?}");
                assert!(tiles.iter().any(|t| t.1 > 300.0 && t.1 < 600.0), "drawn");
            }
            assert_eq!(rt.state.icon_size, 48, "Ctrl+0 is the configured size");

            wheel(&mut rt, 50.0, ctrl);
            let largest = rt.state.icon_size;
            wheel(&mut rt, -1.0, ctrl);
            assert!(rt.state.icon_size < largest, "no hidden steps past the end");
        });
    }

    #[test]
    fn virtual_row_hover_exit_is_instant_under_within_context() {
        on_big_stack(|| {
            assert!(
                hover_exit_animating(virtual_hover_plain),
                "control: without the context the default 0.1 s fade-out keeps animating"
            );
            assert!(
                !hover_exit_animating(virtual_hover_within),
                "hover_motion_within(INSTANT, INSTANT) must make the virtual-row exit land at once"
            );
        });
    }
}
