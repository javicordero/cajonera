use super::*;
use crate::app::view as app_view;
use crate::preview::{Preview, PreviewContent};
use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};
use rune::{Env, Mods, Runtime};
use std::path::PathBuf;

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

fn root() -> PathBuf {
    std::env::temp_dir().join("cajonera-preview-tests")
}

/// A folder with `name`, selected, and another file after it.
fn runtime(name: &str, text: &str, quick: bool) -> Runtime<AppState> {
    let mut workspace = Workspace::new();
    workspace.open_tab(root(), ViewMode::Details);
    let pane = workspace.active_pane().unwrap().id;
    let mut state = AppState {
        workspace,
        startup: crate::state::Startup::Ready,
        ..AppState::default()
    };
    let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
    let entry = |(id, name): (u32, &str)| {
        let (parent, name) = FileEntry::split_path(&root().join(name));
        FileEntry {
            id,
            parent,
            name,
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: Some(1),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
        }
    };
    files.change_directory(
        root(),
        (0..).zip([name, "zz-next.bin"]).map(entry).collect(),
    );
    let path = root().join(name);
    files.files_mut().selection.select_only(&path);
    state.files.insert(pane, files);
    state.window_size.set((1180.0, 760.0));
    state.shell.inspector_open = !quick;
    state.quick_preview = quick.then(|| path.clone());
    let content = PreviewContent::of_text(&path, text).unwrap();
    state.preview = Preview::with_content(path, content);
    state.sync_shell();
    let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
    for i in 0..3 {
        let _ = rt.frame(0.1 * f64::from(i));
    }
    rt
}

fn press(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(1.0);
    let _ = rt.frame(1.1);
}

fn click(rt: &mut Runtime<AppState>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let _ = rt.frame(2.0);
    let _ = rt.frame(2.1);
}

fn texts(rt: &Runtime<AppState>) -> Vec<String> {
    let texts = rt.elements().into_iter().filter_map(|e| e.text);
    texts.map(|text| text.to_string()).collect()
}

fn shows(rt: &Runtime<AppState>, text: &str) -> bool {
    texts(rt).iter().any(|t| t == text)
}

/// Where a text is drawn.
fn rect(rt: &Runtime<AppState>, text: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(text))
        .unwrap_or_else(|| panic!("{text:?} is on screen: {:?}", texts(rt)))
        .rect
}

fn middle(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn copied(rt: &mut Runtime<AppState>) -> String {
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    press(rt, Key::Command('a'), Mods::CTRL);
    press(rt, Key::Command('c'), Mods::CTRL);
    let text = clipboard.text().map(|text| text.to_string());
    text.unwrap_or_default()
}

#[test]
fn code_has_line_numbers_that_are_not_copied() {
    on_big_stack(|| {
        let long = format!("let long = \"{}\";", "word ".repeat(40));
        let text = format!("fn main() {{\n\t{long}\n}}\n");
        let mut rt = runtime("a.rs", &text, true);
        for number in ["1", "2", "3"] {
            assert!(shows(&rt, number), "{number}");
        }
        assert!(!shows(&rt, "4"), "a wrapped line has one number");
        assert_eq!(rect(&rt, "1")[1], rect(&rt, "fn main() {")[1]);
        assert!(rect(&rt, "3")[1] >= rect(&rt, "2")[1] + 3.0 * 16.0);
        assert_eq!(copied(&mut rt), text.trim_end());
        assert!(rt.find("quick-preview/source-toggle").is_none());

        let rt = runtime("a.txt", &text, true);
        assert!(!shows(&rt, "1"), "prose has no line numbers");
    });
}

fn orders() -> String {
    let mut text = "id,city,a,b,c,d,e,f,last column\n".to_owned();
    for i in 1..=300 {
        text += &format!(
            "n{i},\"Málaga, ES\",{0},{0},{0},{0},{0},{0},end {i}\n",
            "x".repeat(20)
        );
    }
    text
}

#[test]
fn a_table_keeps_its_header_and_scrolls_both_ways() {
    on_big_stack(|| {
        for quick in [true, false] {
            let mut rt = runtime("orders.csv", &orders(), quick);
            assert!(
                shows(&rt, "300 rows  \u{b7}  9 columns"),
                "{:?}",
                texts(&rt)
            );
            assert!(shows(&rt, "Málaga, ES"));
            assert!(!shows(&rt, "n200"), "only the rows in sight are built");
            let header = rect(&rt, "id");
            assert!(header[1] < rect(&rt, "n1")[1]);

            let at = middle(rect(&rt, "n3"));
            for i in 0..90 {
                rt.wheel(at.0, at.1, -100.0);
                let _ = rt.frame(3.0 + 0.1 * f64::from(i));
            }
            assert!(!shows(&rt, "n1") && shows(&rt, "300"), "{:?}", texts(&rt));
            let after = rect(&rt, "id");
            assert!((after[1] - header[1]).abs() < 1.0, "{header:?} {after:?}");

            let before = rect(&rt, "last column")[0];
            for i in 0..40 {
                let event = rune::WheelEvent::new(-100.0, 0.0).at(at.0, at.1);
                rt.wheel_event(event);
                let _ = rt.frame(20.0 + 0.1 * f64::from(i));
            }
            assert!(rect(&rt, "last column")[0] < before - 50.0);
            // The numbers of the rows stay at the side.
            assert!((rect(&rt, "300")[0] - header[0]).abs() < 60.0);
        }
    });
}

#[test]
fn a_table_copies_its_cells_and_shows_the_text_of_the_file() {
    on_big_stack(|| {
        let text = "a;b\n1;\"x;y\"\n";
        let mut rt = runtime("a.csv", text, true);
        assert_eq!(copied(&mut rt), "a\tb\n1\tx;y");
        let toggle = rt.find("quick-preview/source-toggle").unwrap();
        click(&mut rt, toggle);
        assert!(rt.find("quick-preview/table").is_none());
        assert!(shows(&rt, "1;\"x;y\""));
        assert_eq!(copied(&mut rt), text.trim_end());
        click(&mut rt, toggle);
        assert!(rt.find("quick-preview/table").is_some());
    });
}

const TRIP: &str = r#"{"name": "Ruta", "stops": ["Ronda", {"n": 2}], "ok": true}"#;

#[test]
fn a_json_tree_opens_and_closes_with_the_pointer_and_the_keys() {
    on_big_stack(|| {
        for quick in [true, false] {
            let key = if quick {
                "quick-preview/json"
            } else {
                "inspector-json"
            };
            let mut rt = runtime("a.json", TRIP, quick);
            for row in ["{ 3 }", "\"name\": \"Ruta\"", "0: \"Ronda\"", "\"n\": 2"] {
                assert!(shows(&rt, row), "{row}: {:?}", texts(&rt));
            }
            let stops = "\"stops\": [ 2 ]";
            let on_stops = middle(rect(&rt, stops));
            click(&mut rt, on_stops);
            assert!(!shows(&rt, "0: \"Ronda\""), "closed by a click");
            assert!(shows(&rt, "\"ok\": true"));
            let mut focused = false;
            rt.update(|_, tx| focused = tx.focus_within(key));
            assert!(focused, "and the keys go on from there");
            press(&mut rt, Key::Right, Mods::NONE);
            assert!(shows(&rt, "0: \"Ronda\""));
            press(&mut rt, Key::Home, Mods::NONE);
            press(&mut rt, Key::Left, Mods::NONE);
            assert!(!shows(&rt, stops), "the root closes too");
            assert!(shows(&rt, "{ 3 }"));
            assert_eq!(rt.state.preview.tree.cursor(), Some(0));
            assert_eq!(rt.state.quick_preview.is_some(), quick);
        }
    });
}

#[test]
fn the_arrows_change_file_until_the_tree_has_the_focus() {
    on_big_stack(|| {
        let mut rt = runtime("a.json", TRIP, true);
        rt.update(|_, tx| tx.focus("quick-preview/close", false));
        let _ = rt.frame(0.5);
        let shown = |rt: &Runtime<AppState>| {
            let path = rt.state.quick_preview.clone().unwrap();
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        press(&mut rt, Key::Tab, Mods::NONE);
        press(&mut rt, Key::Down, Mods::NONE);
        press(&mut rt, Key::Down, Mods::NONE);
        assert_eq!(shown(&rt), "a.json");
        assert_eq!(rt.state.preview.tree.cursor(), Some(1));
        press(&mut rt, Key::Tab, Mods::SHIFT);
        press(&mut rt, Key::Down, Mods::NONE);
        assert_eq!(shown(&rt), "zz-next.bin");
        press(&mut rt, Key::Up, Mods::NONE);
        assert_eq!(shown(&rt), "a.json");

        // The focus is not lost with a tree that goes away.
        press(&mut rt, Key::Tab, Mods::NONE);
        rt.update(|s, _| step_to_next(s));
        let _ = rt.frame(5.0);
        let _ = rt.frame(5.1);
        press(&mut rt, Key::Up, Mods::NONE);
        assert_eq!(shown(&rt), "a.json");
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(rt.state.quick_preview.is_none());
    });
}

fn step_to_next(s: &mut AppState) {
    let next = root().join("zz-next.bin");
    s.files_pane_mut().files_mut().selection.select_only(&next);
    s.quick_preview = Some(next);
}

#[test]
fn broken_json_is_text_that_says_where_it_fails() {
    on_big_stack(|| {
        let text = "{\n".to_owned() + &"  \"a\": 1,\n".repeat(200) + "}\n";
        for quick in [true, false] {
            let mut rt = runtime("a.json", &text, quick);
            let notice = "Not valid JSON: error at line 202, column 1";
            assert!(shows(&rt, notice), "{:?}", texts(&rt));
            assert!(shows(&rt, "{") && !shows(&rt, "202"));
            assert!(rt.find("quick-preview/source-toggle").is_none());
            let at = middle(rect(&rt, notice));
            click(&mut rt, at);
            assert!(shows(&rt, "202"), "the notice leads to the line");
        }
    });
}

#[test]
fn a_cut_file_says_so() {
    on_big_stack(|| {
        let text = "a line of text\n".repeat(20_000);
        for quick in [true, false] {
            let rt = runtime("a.log", &text, quick);
            let notice = "Preview truncated to the first 256 KiB";
            let shown = texts(&rt);
            assert!(shown.iter().any(|t| t == notice), "{shown:?}");
            assert!(shown.len() < 400, "only the rows in sight are built");
        }
    });
}
