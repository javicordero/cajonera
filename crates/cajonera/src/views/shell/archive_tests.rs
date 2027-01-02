//! Archives end to end: a live core, a headless window and temporary folders only.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::nav::Location;
use cajonera_core::session::Workspace;
use cajonera_core::{Config, CoreHandle, ListingState, ViewMode};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::super::keys::{context_menu_model, run_menu_cmd};
use super::*;
use crate::state::Startup;
use crate::views::files::FilesHost;

struct NoWake;

impl cajonera_core::Wake for NoWake {
    fn wake(&self) {}
}

type Window = Runtime<AppState>;

/// `work` with `notes.txt`, `site/index.html`, `site/css/main.css` and `work.zip`, which
/// holds the first two. The window shows `work`.
fn in_window(test: impl FnOnce(&mut Window, &Path) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let tmp = tempfile::tempdir().unwrap();
            let work = tmp.path().join("work");
            std::fs::create_dir_all(work.join("site/css")).unwrap();
            std::fs::write(work.join("notes.txt"), "notes").unwrap();
            std::fs::write(work.join("site/index.html"), "<p>").unwrap();
            std::fs::write(work.join("site/css/main.css"), "p{}").unwrap();
            let mut rt = window(&work, tmp.path());
            let sources = vec![work.join("notes.txt"), work.join("site")];
            rt.update(move |s, _| compress_quick(s, sources, CompressFormat::Zip));
            settle(&mut rt);
            until(&mut rt, "the new archive is listed", |s| {
                s.entry_kind(&work.join("work.zip")).is_some()
            });
            test(&mut rt, &work);
        })
        .unwrap()
        .join()
        .expect("test thread panicked");
}

fn window(folder: &Path, root: &Path) -> Window {
    let mut workspace = Workspace::new();
    workspace.open_tab(folder, ViewMode::Details);
    let config = Config {
        cache_dir: Some(root.join("cache")),
        ..Config::default()
    };
    let mut state = AppState {
        workspace,
        core: Some(CoreHandle::start(config, Arc::new(NoWake)).unwrap()),
        startup: Startup::Ready,
        ..AppState::default()
    };
    state.sync_shell();
    state.activate_visible_panes();
    let view = |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell);
    let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    listed(&mut rt);
    rt
}

fn until(rt: &mut Window, what: &str, done: impl Fn(&AppState) -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done(&rt.state) {
        assert!(Instant::now() < limit, "timed out: {what}");
        rt.update(|s, tx| {
            crate::poll::poll(s, 0.0, tx);
        });
        let _ = rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = rt.frame(0.016);
}

fn listed(rt: &mut Window) {
    until(rt, "the pane is listed", |s| {
        s.workspace
            .active_pane()
            .is_some_and(|pane| pane.dir.state == ListingState::Complete)
            && !s.files_pane().unwrap().entries().is_empty()
    });
}

fn settle(rt: &mut Window) {
    until(rt, "the operations end", |s| s.ops.is_empty());
}

fn place(rt: &Window) -> Location {
    rt.state
        .workspace
        .active_pane()
        .unwrap()
        .nav
        .current
        .clone()
}

fn names(rt: &Window) -> Vec<String> {
    let mut names: Vec<_> = rt
        .state
        .files_pane()
        .unwrap()
        .entries()
        .iter()
        .map(|entry| entry.display_name().into_owned())
        .collect();
    names.sort();
    names
}

fn select(rt: &mut Window, path: PathBuf) {
    rt.update(move |s, tx| {
        assert!(s.entry_kind(&path).is_some(), "{path:?} is listed");
        s.files_pane_mut().files_mut().selection.select_only(&path);
        focus_file_view(s, tx);
    });
    let _ = rt.frame(0.016);
}

fn enter(rt: &mut Window, path: PathBuf) {
    select(rt, path);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    let _ = rt.frame(0.016);
    listed(rt);
}

fn run(rt: &mut Window, cmd: MenuCmd) {
    rt.update(move |s, tx| run_menu_cmd(s, cmd, tx));
    let _ = rt.frame(0.016);
}

fn menu_keys(s: &AppState) -> Vec<String> {
    context_menu_model(s)
        .items
        .into_iter()
        .map(|item| item.key)
        .collect()
}

#[test]
fn enter_walks_through_an_archive_like_a_folder() {
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        enter(rt, zip.clone());
        assert_eq!(place(rt), Location::in_archive(&zip, ""));
        assert_eq!(names(rt), ["notes.txt", "site"]);
        let pane = rt.state.active_pane_id().unwrap().0;
        assert!(rt.find(&format!("pane/{pane}/archive/extract")).is_some());
        assert!(rt.state.shell.status.read_only);
        assert_eq!(rt.state.workspace.active_tab().unwrap().title, "work.zip");

        enter(rt, zip.join("site"));
        assert_eq!(place(rt), Location::in_archive(&zip, "site"));
        assert_eq!(names(rt), ["css", "index.html"]);
        let crumbs = &rt.state.shell.active_toolbar().unwrap().path.segments;
        let labels: Vec<_> = crumbs.iter().map(|crumb| crumb.label.as_str()).collect();
        assert!(
            labels.ends_with(&["work", "work.zip", "site"]),
            "{labels:?}"
        );
        assert_eq!(crumbs.iter().filter(|crumb| crumb.current).count(), 1);

        for expected in [Location::in_archive(&zip, ""), Location::from(work)] {
            rt.update(|s, _| s.up());
            listed(rt);
            assert_eq!(place(rt), expected);
        }
        assert!(rt.find(&format!("pane/{pane}/archive/extract")).is_none());
        assert!(!rt.state.shell.status.read_only);
        rt.update(|s, _| s.back());
        listed(rt);
        assert_eq!(place(rt), Location::in_archive(&zip, ""));
    });
}

#[test]
fn middle_click_in_the_path_opens_another_tab_inside_the_archive() {
    let middle_click = |rt: &mut Window, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_move(x, y);
        rt.button_down(x, y, rune::PointerButton::Middle);
        rt.button_up(x, y, rune::PointerButton::Middle);
        let _ = rt.frame(0.016);
        listed(rt);
    };
    in_window(move |rt, work| {
        let zip = work.join("work.zip");
        let css = Location::in_archive(&zip, "site/css");
        let target = css.clone();
        rt.update(move |s, _| s.open_active_location(target));
        listed(rt);
        let first = rt.state.workspace.active_tab().unwrap().id;

        // A visible segment, then the archive itself, which the menu hides.
        let key = format!("crumb/1/{}", zip.join("site").display());
        middle_click(rt, &key);
        assert_eq!(place(rt), Location::in_archive(&zip, "site"));
        assert_eq!(names(rt), ["css", "index.html"]);

        rt.update(move |s, _| s.select_tab(first.0.to_string()));
        listed(rt);
        assert_eq!(place(rt), css, "the first tab stays where it is");
        rt.click("crumb/overflow");
        let _ = rt.frame(0.016);
        let hidden = {
            let path = &rt.state.shell.active_toolbar().unwrap().path;
            path.visible_parts(false).1.len()
        };
        middle_click(rt, &format!("crumb/overflow/{}", hidden - 1));
        assert_eq!(place(rt), Location::in_archive(&zip, ""));
        assert_eq!(names(rt), ["notes.txt", "site"]);
        assert_eq!(rt.state.workspace.tab_count(), 3);
        assert_eq!(rt.state.workspace.active_index(), 2);

        // A plain click on a hidden segment stays in the archive as well.
        rt.update(move |s, _| s.select_tab(first.0.to_string()));
        listed(rt);
        rt.click("crumb/overflow");
        let _ = rt.frame(0.016);
        rt.click(&format!("crumb/overflow/{}", hidden - 1));
        let _ = rt.frame(0.016);
        listed(rt);
        assert_eq!(place(rt), Location::in_archive(&zip, ""));
        assert_eq!(rt.state.workspace.tab_count(), 3);
    });
}

#[test]
fn a_path_segment_inside_an_archive_cannot_be_dragged() {
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        enter(rt, zip.clone());
        enter(rt, zip.join("site"));
        let drag = |rt: &mut Window, key: String| {
            let (x, y) = rt.find(&key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_move(x + 30.0, y);
            let _ = rt.frame(0.016);
            let dragging = rt.is_app_dragging();
            rt.pointer_move(x, y + 300.0);
            rt.pointer_up(x, y + 300.0);
            let _ = rt.frame(0.016);
            dragging
        };
        assert!(!drag(rt, format!("crumb/2/{}", zip.join("site").display())));
        assert!(!drag(rt, format!("crumb/1/{}", zip.display())));
    });
}

#[test]
fn nothing_can_be_written_inside_an_archive() {
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        let before = std::fs::read(&zip).unwrap();
        enter(rt, zip.clone());
        select(rt, zip.join("notes.txt"));
        for cmd in [
            MenuCmd::Copy,
            MenuCmd::Cut,
            MenuCmd::Paste,
            MenuCmd::Duplicate,
            MenuCmd::Rename,
            MenuCmd::NewFolder,
            MenuCmd::NewFile,
            MenuCmd::Trash,
            MenuCmd::Delete,
            MenuCmd::AddToDrawer,
            MenuCmd::OpenTerminal,
            MenuCmd::Properties,
            MenuCmd::CompressMenu,
            MenuCmd::CompressFormat(CompressFormat::Zip),
            MenuCmd::CompressCustom,
        ] {
            rt.state.toasts.clear();
            run(rt, cmd);
            let s = &rt.state;
            assert_eq!(s.toasts, [t("archive.read_only")], "{cmd:?}");
            assert!(s.ops.is_empty() && s.clipboard.is_empty(), "{cmd:?}");
            let overlays = &s.shell.overlays;
            assert!(
                overlays.name_dialog.is_none()
                    && overlays.confirm.is_none()
                    && overlays.menu.is_none()
                    && overlays.compress_dialog.is_none()
                    && overlays.properties.is_none(),
                "{cmd:?}"
            );
        }
        let folder = zip.join("site");
        let drag = crate::files_drag::FileDrag {
            sources: vec![work.join("notes.txt")],
            lead: work.join("notes.txt"),
            from_drawer: false,
        };
        rt.update(move |s, _| {
            assert!(s.create_folder("new").is_none());
            assert!(s.rename_entry(&folder, "other").is_none());
            crate::files_drag::drop_on_target(s, &drag, &folder, false);
        });
        assert!(rt.state.ops.is_empty());
        assert!(work.join("notes.txt").is_file());
        assert_eq!(std::fs::read(&zip).unwrap(), before);
    });
}

#[test]
fn extract_takes_the_selection_or_everything() {
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        std::fs::remove_dir_all(work.join("site")).unwrap();
        std::fs::remove_file(work.join("notes.txt")).unwrap();
        assert_eq!(
            extraction_source(&rt.state, Some(&zip)),
            Some((zip.clone(), None))
        );
        enter(rt, zip.clone());
        select(rt, zip.join("site"));
        assert!(menu_keys(&rt.state).contains(&"extract-here".to_owned()));
        run(rt, MenuCmd::ExtractHere);
        settle(rt);
        assert_eq!(
            std::fs::read(work.join("site/css/main.css")).unwrap(),
            b"p{}"
        );
        assert!(!work.join("notes.txt").exists(), "it was not selected");

        rt.update(|s, _| s.files_pane_mut().files_mut().selection.none());
        std::fs::remove_dir_all(work.join("site")).unwrap();
        run(rt, MenuCmd::ExtractHere);
        settle(rt);
        assert_eq!(std::fs::read(work.join("notes.txt")).unwrap(), b"notes");
        assert!(work.join("site/index.html").is_file());
    });
}

#[test]
fn the_menu_offers_to_compress_and_to_extract() {
    in_window(|rt, work| {
        select(rt, work.join("notes.txt"));
        let keys = menu_keys(&rt.state);
        assert!(keys.contains(&"compress-to".to_owned()));
        assert!(!keys.contains(&"extract-here".to_owned()));
        select(rt, work.join("work.zip"));
        let keys = menu_keys(&rt.state);
        for key in ["compress-to", "extract-here", "extract-to"] {
            assert!(keys.contains(&key.to_owned()), "{key}");
        }
    });
}

/// Pressing an entry with the mouse, as in the window, and not only running its command.
#[test]
fn compress_to_works_from_the_file_menu() {
    in_window(|rt, work| {
        select(rt, work.join("notes.txt"));
        rt.update(|s, tx| super::super::keys::open_context_menu(s, Some((400.0, 60.0)), tx));
        let _ = rt.frame(0.016);
        rt.click("menu/compress-to");
        let _ = rt.frame(0.016);
        rt.click("menu/compress-tar.gz");
        assert!(rt.state.shell.overlays.menu.is_none());
        settle(rt);
        assert!(work.join("notes.tar.gz").is_file());
    });
}

#[test]
fn the_quick_formats_never_replace_an_archive() {
    in_window(|rt, work| {
        let before = std::fs::read(work.join("work.zip")).unwrap();
        let sources = vec![work.join("notes.txt"), work.join("site")];
        rt.update(move |s, _| compress_quick(s, sources, CompressFormat::Zip));
        settle(rt);
        assert_eq!(std::fs::read(work.join("work.zip")).unwrap(), before);
        assert!(work.join("work (2).zip").is_file());
    });
}

#[test]
fn the_dialog_names_and_remembers_the_archive() {
    in_window(|rt, work| {
        let file = work.parent().unwrap().join("config.toml");
        rt.state.config = Some(cajonera_core::config::ConfigFile::from_source(
            file.clone(),
            "",
        ));
        select(rt, work.join("notes.txt"));
        run(rt, MenuCmd::CompressCustom);
        let dialog = rt.state.shell.overlays.compress_dialog.as_ref().unwrap();
        assert_eq!(dialog.file_name(), "notes.zip");
        rt.click("compress-dialog/format/tar.zst");
        rt.click("compress-dialog/level/maximum");
        for bad in ["", "a/b", ".."] {
            let dialog = rt.state.shell.overlays.compress_dialog.as_mut().unwrap();
            dialog.name = TextEdit::new(bad);
            rt.click("compress-dialog/ok");
            let dialog = rt.state.shell.overlays.compress_dialog.as_ref();
            assert!(dialog.is_some_and(|d| d.error.is_some()), "{bad:?}");
        }
        let dialog = rt.state.shell.overlays.compress_dialog.as_mut().unwrap();
        dialog.name = TextEdit::new("backup");
        let _ = rt.frame(0.016);
        rt.click("compress-dialog/ok");
        assert!(rt.state.shell.overlays.compress_dialog.is_none());
        settle(rt);
        assert!(work.join("backup.tar.zst").is_file());
        assert_eq!(
            rt.state.last_archive_prefs(),
            (CompressFormat::TarZst, CompressionLevel::Maximum)
        );
        let saved = std::fs::read_to_string(file).unwrap();
        assert!(
            saved.contains("archive_format = \"tar.zst\"")
                && saved.contains("archive_level = \"maximum\""),
            "{saved}"
        );

        select(rt, work.join("notes.txt"));
        run(rt, MenuCmd::CompressCustom);
        let dialog = rt.state.shell.overlays.compress_dialog.as_ref().unwrap();
        assert_eq!(dialog.format, CompressFormat::TarZst);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::NONE,
        });
        let _ = rt.frame(0.016);
        assert!(rt.state.shell.overlays.compress_dialog.is_none());
    });
}

#[test]
fn views_that_read_the_disk_wait_until_the_archive_is_left() {
    use crate::views::toolbar::ViewMode as Pick;
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        rt.update(|s, _| s.set_view_mode(Pick::Columns));
        let location = Location::in_archive(&zip, "");
        rt.update(move |s, _| s.open_active_location(location));
        listed(rt);
        let mode = |rt: &Window| rt.state.files_pane().unwrap().mode();
        assert_eq!(mode(rt), ViewMode::Details);
        rt.update(|s, _| s.set_view_mode(Pick::Photos));
        assert_eq!(mode(rt), ViewMode::Details);
        rt.update(|s, _| s.up());
        listed(rt);
        assert_eq!(mode(rt), ViewMode::Columns);
    });
}

#[test]
fn a_typed_path_can_go_inside_an_archive() {
    in_window(|rt, work| {
        let zip = work.join("work.zip");
        let typed = zip.join("site").display().to_string();
        rt.update(move |s, _| {
            s.toggle_path_edit();
            let bar = s.shell.active_toolbar_mut().unwrap();
            bar.path.editing.as_mut().unwrap().text = TextEdit::new(typed);
            s.submit_path();
        });
        until(rt, "the path is checked", |s| s.path_check.is_none());
        listed(rt);
        assert_eq!(place(rt), Location::in_archive(&zip, "site"));
    });
}

#[test]
fn the_session_goes_back_to_the_folder_of_the_archive() {
    in_window(|rt, work| {
        enter(rt, work.join("work.zip"));
        let snapshot = cajonera_core::session::snapshot_from_workspace(
            &rt.state.workspace,
            Default::default(),
            Default::default(),
        );
        let Some(cajonera_core::GroupSnapshot::Leaf(group)) = snapshot.layout else {
            panic!("one panel");
        };
        let pane = &group.tabs[0].pane;
        assert_eq!((pane.path.as_path(), pane.home), (work, false));
    });
}
