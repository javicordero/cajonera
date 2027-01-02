use super::*;
use crate::app::view as app_view;
use cajonera_core::nav::Location;
use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, MetaState, ViewMode};
use rune::a11y::{Node, Role, Toggled};
use rune::{Env, Mods, Runtime};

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
    std::env::temp_dir().join("cajonera-tag-panel-tests")
}

fn file(id: u32, name: &str) -> FileEntry {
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
}

/// One pane on a folder with three files, and `selected` selected.
fn state(selected: &[&str]) -> AppState {
    let mut workspace = Workspace::new();
    workspace.open_tab(root(), ViewMode::Details);
    let pane = workspace.active_pane().unwrap().id;
    let mut state = AppState {
        workspace,
        startup: crate::state::Startup::Ready,
        ..AppState::default()
    };
    let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
    let names = ["a.txt", "b.txt", "c.txt"];
    files.change_directory(
        root(),
        (0..).zip(names).map(|(id, name)| file(id, name)).collect(),
    );
    let paths = selected.iter().map(|name| root().join(name));
    files.files_mut().selection.set_paths(paths, false);
    state.files.insert(pane, files);
    state.tags.library = TagLibrary::with_defaults();
    state.sync_shell();
    state
}

fn runtime(state: AppState) -> Runtime<AppState> {
    let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
    let _ = rt.frame(0.0);
    rt
}

fn click(rt: &mut Runtime<AppState>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let _ = rt.frame(0.0);
    let _ = rt.frame(0.0);
}

fn press(rt: &mut Runtime<AppState>, key: Key) {
    let mods = Mods::NONE;
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(0.0);
    let _ = rt.frame(0.0);
}

fn write(rt: &mut Runtime<AppState>, text: &str) {
    for ch in text.chars() {
        press(rt, Key::Text(ch.to_string()));
    }
}

/// The control that assistive technology calls `name`.
fn node(rt: &Runtime<AppState>, name: &str) -> Node {
    let mut nodes = rt.accessibility_tree().nodes.into_iter();
    nodes
        .find(|(_, node)| node.label() == Some(name) && node.role() != Role::Dialog)
        .unwrap_or_else(|| panic!("{name} has a name"))
        .1
}

fn tagged(s: &AppState, name: &str, tag: &str) -> bool {
    s.tags.library.has_tag(&root().join(name), tag)
}

fn tags(names: &[&str]) -> Vec<ColorTag> {
    let mut library = TagLibrary::default();
    for name in names {
        library.add_tag(name, "#112233").unwrap();
    }
    library.tags
}

fn tag(id: &str) -> Line {
    Line::Tag(id.to_owned())
}

#[test]
fn the_button_opens_the_panel_above_it_and_a_click_toggles_the_whole_selection() {
    on_big_stack(|| {
        let mut s = state(&["a.txt", "b.txt"]);
        s.tags.library.set_tag(&root().join("a.txt"), "red", true);
        let mut rt = runtime(s);
        let (_, bar) = rt.find(BUTTON).unwrap();
        click(&mut rt, BUTTON);
        assert_eq!(rt.presented_focus_key(), Some(FIELD));
        let (_, field) = rt.find(FIELD).unwrap();
        let (_, red) = rt.find("tag-panel/tag/red").unwrap();
        assert!(field < red && red < bar, "{field} {red} {bar}");

        // Only one has it: the first click puts it on both and the second takes it off.
        assert_eq!(rt.state.tags.panel.counts.get("red"), Some(&1));
        click(&mut rt, "tag-panel/tag/red");
        assert!(tagged(&rt.state, "a.txt", "red") && tagged(&rt.state, "b.txt", "red"));
        assert!(!tagged(&rt.state, "c.txt", "red"));
        assert_eq!(rt.state.tags.panel.counts.get("red"), Some(&2));
        click(&mut rt, "tag-panel/tag/red");
        assert!(!tagged(&rt.state, "a.txt", "red") && !tagged(&rt.state, "b.txt", "red"));
        assert_eq!(rt.presented_focus_key(), Some(FIELD), "the field keeps it");

        // A press on the button closes it, without opening it again.
        click(&mut rt, BUTTON);
        assert!(!rt.state.tags.panel.open);
        assert_eq!(rt.state.selection_in_order().len(), 2);
    });
}

#[test]
fn the_keyboard_filters_tags_and_creates_without_the_mouse() {
    on_big_stack(|| {
        let mut rt = runtime(state(&["a.txt", "c.txt"]));
        rt.update(|_, tx| tx.focus(BUTTON, true));
        let _ = rt.frame(0.0);
        press(&mut rt, Key::Text(" ".into()));
        assert_eq!(rt.presented_focus_key(), Some(FIELD));

        // Nothing is highlighted yet, so Enter changes nothing.
        press(&mut rt, Key::Enter);
        assert!(rt.state.tags.library.assignments.is_empty());

        write(&mut rt, "gre");
        assert!(rt.find("tag-panel/tag/red").is_none());
        press(&mut rt, Key::Enter);
        assert!(tagged(&rt.state, "a.txt", "green") && tagged(&rt.state, "c.txt", "green"));

        // The next name replaces the one that was typed.
        write(&mut rt, "Love");
        assert_eq!(rt.state.tags.panel.query.text, "Love");
        assert_eq!(rt.state.tags.panel.highlighted, Some(Line::Create));
        assert!(rt.find(CREATE).is_some());
        press(&mut rt, Key::Enter);
        let love = rt.state.tags.library.tag("love").expect("created").clone();
        assert_eq!(
            (love.name.as_str(), love.color.as_str()),
            ("Love", "#84CC16")
        );
        assert!(tagged(&rt.state, "a.txt", "love") && tagged(&rt.state, "c.txt", "love"));
        assert_eq!(rt.state.tags.panel.query.text, "");
        assert_eq!(rt.state.tags.panel.highlighted, Some(tag("love")));

        // The arrows go round the list.
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.tags.panel.highlighted, Some(tag("red")));
        press(&mut rt, Key::Up);
        assert_eq!(rt.state.tags.panel.highlighted, Some(tag("love")));

        press(&mut rt, Key::Escape);
        assert!(!rt.state.tags.panel.open);
        assert_eq!(rt.presented_focus_key(), Some("files/details"));
    });
}

#[test]
fn enter_prefers_a_tag_with_that_name_and_creates_when_none_starts_like_it() {
    let all = tags(&["Homework", "Año", "Ano", "Client invoices"]);
    let ids = |query: &str| lines(&all, query);
    assert_eq!(ids("").len(), 4);
    assert_eq!(ids("  ").len(), 4, "blanks are not a name");
    assert_eq!(best(&all, ""), None);

    // In the middle of a word it is listed, but Enter creates the tag.
    assert_eq!(ids("work"), [tag("homework"), Line::Create]);
    assert_eq!(best(&all, "work"), Some(Line::Create));
    assert_eq!(best(&all, "invoi"), Some(tag("client-invoices")));

    // Case does not make another tag and an accent does.
    assert_eq!(ids(" HOMEWORK "), [tag("homework")]);
    assert_eq!(ids("ano").len(), 2);
    assert_eq!(best(&all, "ano"), Some(tag("ano")));
    let only_accented = tags(&["Año"]);
    assert_eq!(lines(&only_accented, "Ano").last(), Some(&Line::Create));
    assert_eq!(lines(&[], "Love"), [Line::Create]);
}

#[test]
fn the_button_is_off_where_nothing_can_be_tagged() {
    assert_eq!(button_state(&state(&["a.txt"])), TagButton::Ready);
    assert_eq!(button_state(&state(&[])), TagButton::NoSelection);

    let covers: [fn(&mut AppState); 5] = [
        |s| s.trash.open = true,
        |s| s.bookmarks.active = true,
        |s| s.tags.active_tag = Some("red".into()),
        |s| s.workspace.active_pane_mut().unwrap().nav.current = Location::Home,
        |s| {
            s.workspace.active_pane_mut().unwrap().nav.current = Location::Archive {
                archive: root().join("a.zip"),
                inner: PathBuf::new(),
            }
        },
    ];
    for (i, cover) in covers.into_iter().enumerate() {
        let mut s = state(&["a.txt"]);
        cover(&mut s);
        assert_eq!(button_state(&s), TagButton::Unavailable, "place {i}");
        open(&mut s, &mut Tx::default());
        assert!(!s.tags.panel.open, "place {i}");
    }
}

#[test]
fn a_disabled_button_says_why_and_does_not_open() {
    on_big_stack(|| {
        let mut rt = runtime(state(&[]));
        click(&mut rt, BUTTON);
        assert!(!rt.state.tags.panel.open);
        let button = node(&rt, &t("tags.menu"));
        assert!(button.is_disabled());
        assert_eq!(button.description(), Some(&*t("tags.panel.no_selection")));
    });
}

#[test]
fn in_search_results_it_tags_the_highlighted_one() {
    let mut s = state(&["a.txt"]);
    let hit = |name: &str| cajonera_core::SearchHit {
        path: root().join("nested").join(name),
        name: name.into(),
        kind: EntryKind::File,
        score: 1,
        metadata: None,
        hidden: false,
    };
    s.search = Some(crate::state::SearchUi::with_hits(
        cajonera_core::SearchId(1),
        cajonera_core::Generation(1),
        "z".into(),
        root(),
        vec![hit("z.txt")],
        true,
    ));
    assert_eq!(
        button_state(&s),
        TagButton::NoSelection,
        "the selection under the results does not count"
    );
    s.search.as_mut().unwrap().cursor_path = Some(root().join("nested").join("z.txt"));
    open(&mut s, &mut Tx::default());
    run(&mut s, tag("red"), &mut Tx::default());
    assert!(tagged(&s, "nested/z.txt", "red") && !tagged(&s, "a.txt", "red"));
}

#[test]
fn an_item_that_leaves_a_filtered_view_can_get_its_tag_back() {
    use crate::views::files::filter::FilterAction;
    let mut s = state(&["a.txt"]);
    s.tags.library.set_tag(&root().join("a.txt"), "red", true);
    s.change_filter(FilterAction::ToggleTag("red".into()));
    open(&mut s, &mut Tx::default());
    run(&mut s, tag("red"), &mut Tx::default());
    assert!(!tagged(&s, "a.txt", "red"));
    assert!(s.selection_in_order().is_empty(), "the filter hides it");
    run(&mut s, tag("red"), &mut Tx::default());
    assert!(tagged(&s, "a.txt", "red"));
}

#[test]
fn moving_a_selected_item_closes_the_panel() {
    let mut s = state(&["a.txt"]);
    open(&mut s, &mut Tx::default());
    let to = root().with_file_name("elsewhere");
    paths_moved(&mut s, &[(root().join("b.txt"), to.join("b.txt"))]);
    assert!(s.tags.panel.open, "another item");
    paths_moved(&mut s, &[(root(), to)]);
    assert!(!s.tags.panel.open, "its folder");
}

#[test]
fn assistive_technology_gets_named_checkboxes_with_a_mixed_state() {
    on_big_stack(|| {
        let mut s = state(&["a.txt", "b.txt"]);
        s.tags.library.set_tag(&root().join("a.txt"), "red", true);
        open(&mut s, &mut Tx::default());
        let rt = runtime(s);
        let toggled = |name: &str| node(&rt, name).toggled();
        assert_eq!(toggled("Red"), Some(Toggled::Mixed));
        assert_eq!(toggled("Orange"), Some(Toggled::False));
        let partial = [("count", "1".into()), ("total", "2".into())];
        assert_eq!(
            node(&rt, "Red").description(),
            Some(&*t_args("tags.panel.partial", &partial))
        );
        let dialogs = rt
            .elements()
            .iter()
            .filter(|el| el.role == "dialog")
            .count();
        assert_eq!(dialogs, 1);
    });
}

/// `Ctrl+Shift+T`, or `⌘⇧T` on macOS.
fn chord(rt: &mut Runtime<AppState>) {
    let mods = Mods::CMD | Mods::SHIFT;
    let key = Key::Command('t');
    rt.key(KeyEvent { key, mods });
    let _ = rt.frame(0.0);
    let _ = rt.frame(0.0);
}

#[test]
fn the_shortcut_opens_and_closes_the_panel_or_says_why_it_cannot() {
    on_big_stack(|| {
        let mut rt = runtime(state(&["a.txt"]));
        chord(&mut rt);
        assert!(rt.state.tags.panel.open);
        assert_eq!(rt.presented_focus_key(), Some(FIELD));
        chord(&mut rt);
        assert!(!rt.state.tags.panel.open);
        assert_eq!(rt.presented_focus_key(), Some("files/details"));
        assert!(rt.state.shell.overlays.toasts.is_empty());

        let mut rt = runtime(state(&[]));
        chord(&mut rt);
        assert!(!rt.state.tags.panel.open);
        let toasts = &rt.state.shell.overlays.toasts;
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].message, t("tags.panel.no_selection"));
    });
}

#[test]
fn a_color_can_be_chosen_before_creating_the_tag() {
    on_big_stack(|| {
        let mut rt = runtime(state(&["a.txt"]));
        click(&mut rt, BUTTON);
        assert!(rt.find(COLORS).is_none(), "nothing to create yet");

        // With the pointer: the field keeps the keyboard and Enter creates.
        write(&mut rt, "Love");
        click(&mut rt, &color_key("#EC4899"));
        assert_eq!(rt.presented_focus_key(), Some(FIELD));
        assert_eq!(
            node(&rt, &t("sidebar.color.pink")).toggled(),
            Some(Toggled::True)
        );
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.tags.library.tag("love").unwrap().color, "#EC4899");
        assert!(rt.find(COLORS).is_none());

        // The next tag starts from the least used one again. With the keyboard, the colors
        // are the next stop after the field.
        write(&mut rt, "Home");
        assert_eq!(new_color(&rt.state), "#84CC16");
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some(COLORS));
        press(&mut rt, Key::Left);
        assert_eq!(new_color(&rt.state), "#F59E0B");
        press(&mut rt, Key::Home);
        press(&mut rt, Key::Left);
        assert_eq!(new_color(&rt.state), "#64748B", "it goes round");
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.tags.library.tag("home").unwrap().color, "#64748B");
        assert!(tagged(&rt.state, "a.txt", "home"));
        assert_eq!(rt.presented_focus_key(), Some(FIELD));
    });
}

#[test]
fn every_color_has_its_own_name() {
    let names: HashSet<String> = COLOR_NAMES.iter().map(|key| t(key)).collect();
    assert_eq!(names.len(), TAG_COLOR_PRESETS.len());
    assert!(COLOR_NAMES.iter().all(|key| !names.contains(*key)));
}

#[test]
fn the_switch_shows_the_names_on_the_files_and_is_kept() {
    use cajonera_core::config::ConfigFile;
    on_big_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = state(&["a.txt"]);
        s.tags.library.set_tag(&root().join("a.txt"), "red", true);
        s.config = Some(ConfigFile::load(path.clone()));
        let shown = |s: &AppState| s.entry_tags(&root().join("a.txt"))[0].name.clone();
        assert_eq!(shown(&s), None);

        let mut rt = runtime(s);
        click(&mut rt, BUTTON);
        click(&mut rt, NAMES);
        assert_eq!(shown(&rt.state).as_deref(), Some("Red"));
        assert_eq!(rt.presented_focus_key(), Some(FIELD), "the field keeps it");
        assert!(ConfigFile::load(path.clone()).config().appearance.tag_names);
        click(&mut rt, NAMES);
        assert!(!ConfigFile::load(path).config().appearance.tag_names);
        assert_eq!(shown(&rt.state), None);
    });
}
