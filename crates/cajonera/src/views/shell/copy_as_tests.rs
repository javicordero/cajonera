use super::*;
use crate::state::Startup;
use crate::views::files::FilesPane;
use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, MetaState, SplitAxis, ViewMode};

fn root() -> PathBuf {
    std::env::temp_dir().join("cajonera-copy-as")
}

fn listed(id: u32, path: &Path, kind: EntryKind) -> FileEntry {
    let (parent, name) = FileEntry::split_path(path);
    FileEntry {
        id,
        parent,
        name,
        kind,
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

/// A pane on `Projects`, with `notes 1.txt`, `plan.md` and the folder `v1.2`.
fn state(selected: &[&str]) -> AppState {
    let folder = root().join("Projects");
    let mut workspace = Workspace::new();
    workspace.open_tab(folder.clone(), ViewMode::Details);
    let pane = workspace.active_pane().unwrap().id;
    let mut state = AppState {
        workspace,
        startup: Startup::Ready,
        ..AppState::default()
    };
    let mut files = FilesPane::new(crate::theme::Appearance::Dark);
    let entries = [
        ("notes 1.txt", EntryKind::File),
        ("plan.md", EntryKind::File),
        ("v1.2", EntryKind::Dir),
    ];
    files.change_directory(
        folder.clone(),
        entries
            .iter()
            .zip(0..)
            .map(|((name, kind), id)| listed(id, &folder.join(name), *kind))
            .collect(),
    );
    files
        .files_mut()
        .selection
        .set_paths(selected.iter().map(|name| folder.join(name)), false);
    state.files.insert(pane, files);
    state.sync_shell();
    state
}

/// Another pane on `folder`; the first one stays active.
fn split(s: &mut AppState, folder: &Path) {
    let pane = s.active_pane_id().unwrap();
    s.workspace
        .split_active(SplitAxis::Vertical, 0.5, folder, ViewMode::Details)
        .unwrap();
    assert!(s.workspace.focus_pane_id(pane));
}

fn offer(s: &AppState, format: PathFormat) -> Option<Offer> {
    offers(s).into_iter().find(|offer| offer.format == format)
}

fn copied(s: &AppState, format: PathFormat) -> Option<String> {
    text(s, format, None, None)
}

fn native(parts: &[&str]) -> String {
    parts.join(std::path::MAIN_SEPARATOR_STR)
}

#[test]
fn several_items_go_one_per_line_in_the_order_shown() {
    let s = state(&["v1.2", "notes 1.txt"]);
    assert_eq!(
        copied(&s, PathFormat::Name).as_deref(),
        Some("notes 1.txt\nv1.2")
    );
    assert_eq!(
        copied(&s, PathFormat::Stem).as_deref(),
        Some("notes 1\nv1.2")
    );
    let offer = offer(&s, PathFormat::Name).unwrap();
    assert_eq!(offer.preview, "notes 1.txt  +1");
    let uris = copied(&s, PathFormat::Uri).unwrap();
    assert_eq!(uris.lines().count(), 2);
    assert!(uris.lines().all(|line| line.starts_with("file:///")));
    assert!(uris.contains("/Projects/notes%201.txt\n"));
}

#[test]
fn with_nothing_selected_it_is_the_open_folder() {
    let s = state(&[]);
    assert_eq!(copied(&s, PathFormat::Name).as_deref(), Some("Projects"));
    assert!(offer(&s, PathFormat::Stem).is_none(), "it is a folder");
    let quoted = copied(&s, PathFormat::Quoted).unwrap();
    assert!(quoted.contains(&native(&["cajonera-copy-as", "Projects"])));
    assert!(quoted.starts_with(['"', '\'']) && quoted.ends_with(['"', '\'']));
}

#[test]
fn only_a_file_offers_its_name_without_extension() {
    assert!(offer(&state(&["plan.md"]), PathFormat::Stem).is_some());
    assert!(offer(&state(&["v1.2"]), PathFormat::Stem).is_none());
}

#[test]
fn a_relative_path_starts_from_the_folder_of_the_other_pane() {
    let mut s = state(&["plan.md"]);
    split(&mut s, &root().join("Photos"));
    let relative = offer(&s, PathFormat::Relative).unwrap();
    assert_eq!(
        relative.name,
        t_args("ops.copy_as.relative", &[("folder", "Photos".to_owned())])
    );
    let expected = native(&["..", "Projects", "plan.md"]);
    assert_eq!(relative.preview, expected);
    assert_eq!(copied(&s, PathFormat::Relative), Some(expected));
}

#[test]
fn a_pane_on_the_same_folder_is_no_base() {
    let mut s = state(&["plan.md"]);
    // Each new pane goes next to the active one, so this one is the last.
    split(&mut s, &root());
    split(&mut s, &root().join("Projects"));
    assert_eq!(
        copied(&s, PathFormat::Relative),
        Some(native(&["Projects", "plan.md"]))
    );
}

#[test]
fn with_one_pane_a_relative_path_starts_from_home() {
    let home = cajonera_core::platform::home_dir().unwrap();
    let mut s = state(&[]);
    let item = home.join("Documents").join("a.txt");
    assert_eq!(
        text(&s, PathFormat::Relative, Some(&item), None),
        Some(native(&["Documents", "a.txt"]))
    );
    // Only its name would be left.
    let direct = home.join("a.txt");
    assert_eq!(text(&s, PathFormat::Relative, Some(&direct), None), None);
    let outside = home.parent().unwrap().join("somebody else");
    assert_eq!(text(&s, PathFormat::Relative, Some(&outside), None), None);
    // The other pane goes first.
    split(&mut s, &home.join("Documents").join("x"));
    assert_eq!(
        text(&s, PathFormat::Relative, Some(&item), None),
        Some(native(&["..", "a.txt"]))
    );
}

#[test]
fn nothing_is_offered_where_there_is_no_folder() {
    let mut trash = state(&["plan.md"]);
    trash.trash.open = true;
    let mut tag = state(&["plan.md"]);
    tag.tags.active_tag = Some("red".to_owned());
    for s in [trash, tag, AppState::default()] {
        assert!(offers(&s).is_empty());
        assert!(menu(&s, None, None).items.is_empty());
    }
}

#[test]
fn inside_an_archive_only_the_names_make_sense() {
    use cajonera_core::nav::Location;
    let mut s = state(&[]);
    let archive = root().join("site.zip");
    let generation = s.generations.next();
    s.workspace
        .navigate_active_pane(Location::in_archive(&archive, ""), generation);
    let file = archive.join("logo.svg");
    let pane = s.active_pane_id().unwrap();
    let files = s.files.get_mut(&pane).unwrap();
    files.change_directory(archive.clone(), vec![listed(0, &file, EntryKind::File)]);
    files.files_mut().selection.select_only(&file);
    let formats: Vec<PathFormat> = offers(&s).into_iter().map(|offer| offer.format).collect();
    assert_eq!(formats, [PathFormat::Name, PathFormat::Stem]);
    // The archive itself is an ordinary file.
    let menu = menu(&s, Some(&archive), None);
    assert!(menu.items.iter().any(|item| item.key == "copy-as-uri"));
}

#[test]
fn a_menu_on_another_item_keeps_it() {
    let s = state(&["plan.md"]);
    let folder = root().join("v2.0");
    let entry = entry_for(&folder, true);
    assert_eq!(entry.action, MenuCmd::CopyPathMenu);
    let menu = menu(&s, entry.target.as_deref(), entry.arg.as_deref());
    assert_eq!(menu.items[0].preview.as_deref(), Some("v2.0"));
    for item in &menu.items {
        let MenuCmd::CopyAs(format) = item.action else {
            panic!("{}", item.key);
        };
        assert_ne!(format, PathFormat::Stem, "folders keep their dots");
        assert!(item.enabled && item.preview.is_some(), "{}", item.key);
        let text = text(&s, format, item.target.as_deref(), item.arg.as_deref());
        assert!(text.unwrap().contains("v2.0"), "{}", item.key);
    }
}

#[cfg(windows)]
#[test]
fn a_mapped_drive_offers_its_network_path() {
    let mut s = state(&[]);
    s.volumes = cajonera_core::mounts::network::windows_locations(
        vec![r"N:\".to_owned()],
        vec![(Some("N:".to_owned()), r"\\nas\Media".to_owned())],
    );
    let film = Path::new(r"N:\Films\a.mkv");
    assert_eq!(
        text(&s, PathFormat::Network, Some(film), None).as_deref(),
        Some(r"\\nas\Media\Films\a.mkv")
    );
    assert!(offer(&s, PathFormat::Network).is_none(), "a local folder");
}

#[test]
fn the_example_fits_on_one_line() {
    assert_eq!(preview("a\nb", 0), "a b");
    let long = format!("/home/ana/{}/写真.jpg", "x".repeat(200));
    let short = preview(&long, 0);
    assert_eq!(short.chars().count(), PREVIEW);
    assert!(short.starts_with("/home/ana/") && short.ends_with("/写真.jpg"));
    assert_eq!(preview("a", 2), "a  +2");
}

/// A long example gives way before the name of its format does.
#[test]
fn every_name_is_whole_next_to_its_example() {
    let run = || {
        let mut s = state(&["notes 1.txt"]);
        scene(&mut s);
        let labels: Vec<String> = offers(&s).into_iter().map(|offer| offer.name).collect();
        assert!(labels.len() > 3);
        let mut rt = rune::Runtime::new(
            s,
            crate::app::view,
            (1180.0, 760.0),
            rune::Env::new(true, 1.0),
        );
        let _ = rt.frame(1.0);
        for label in labels {
            let shown = rt
                .elements()
                .into_iter()
                .find(|e| e.text.as_deref() == Some(&label))
                .expect("label")
                .target;
            let natural = rune::text::measure(&label, &[], crate::theme::TYPE_BODY.rune(), None).0;
            assert!(shown[2] >= natural, "{label}: {shown:?} cuts {natural}");
        }
    };
    // Windows debug builds overflow the main thread's stack during headless layout.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

/// The clipboard after the shortcut of "Copy Path" with these names selected.
fn after_the_shortcut(selected: &'static [&'static str]) -> Option<String> {
    let run = move || {
        let mut rt = rune::Runtime::new(
            state(selected),
            crate::app::view,
            (1180.0, 760.0),
            rune::Env::new(true, 1.0),
        );
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let _ = rt.frame(0.0);
        let primary = if cfg!(target_os = "macos") {
            rune::Mods::CMD
        } else {
            rune::Mods::CTRL
        };
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('c'),
            mods: primary | rune::Mods::SHIFT,
        });
        let _ = rt.frame(1.0);
        clipboard.text().map(|text| text.to_string())
    };
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn the_copy_path_shortcut_takes_the_selection_or_the_open_folder() {
    let folder = root().join("Projects");
    let path = |path: PathBuf| path.to_string_lossy().into_owned();
    assert_eq!(after_the_shortcut(&[]), Some(path(folder.clone())));
    let two = [folder.join("notes 1.txt"), folder.join("plan.md")].map(path);
    assert_eq!(
        after_the_shortcut(&["notes 1.txt", "plan.md"]),
        Some(two.join("\n"))
    );
}

#[test]
fn copy_path_takes_nothing_where_there_is_no_folder() {
    use cajonera_core::nav::Location;
    let mut s = state(&[]);
    s.trash.open = true;
    assert_eq!(plain(&s), None);
    s.trash.open = false;
    let generation = s.generations.next();
    let archive = Location::in_archive(root().join("site.zip"), "");
    s.workspace.navigate_active_pane(archive, generation);
    assert_eq!(plain(&s), None, "nothing selected inside an archive");
    let generation = s.generations.next();
    s.workspace.navigate_active_pane(Location::Home, generation);
    assert_eq!(plain(&s), None);
}
