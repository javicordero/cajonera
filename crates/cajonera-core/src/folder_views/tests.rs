use std::sync::mpsc;

use super::*;
use crate::model::SortBy;

fn at(path: &str) -> PathBuf {
    let root = if cfg!(windows) {
        r"C:\Users\ana"
    } else {
        "/home/ana"
    };
    path.split('/').fold(PathBuf::from(root), |dir, name| {
        if name.is_empty() { dir } else { dir.join(name) }
    })
}

fn look(mode: ViewMode) -> FolderLook {
    FolderLook {
        spacing: None,
        mode,
        sort: SortSpec::default(),
        icon_size: 128,
        group_by_kind: false,
    }
}

fn mode_of(library: &FolderViewLibrary, path: &str) -> Option<ViewMode> {
    library.resolve(&at(path)).look.map(|look| look.mode)
}

#[test]
fn own_view_wins_over_the_nearest_inherited_one() {
    let mut library = FolderViewLibrary::default();
    assert!(library.set(&at(""), Some(look(ViewMode::List)), true));
    assert!(library.set(&at("Photos"), Some(look(ViewMode::Grid)), true));
    assert!(library.set(&at("Photos/Scans"), Some(look(ViewMode::Details)), false));

    assert_eq!(mode_of(&library, "Music"), Some(ViewMode::List));
    assert_eq!(mode_of(&library, "Photos"), Some(ViewMode::Grid));
    assert_eq!(
        mode_of(&library, "Photos/Summer/Day 1"),
        Some(ViewMode::Grid)
    );
    assert_eq!(mode_of(&library, "Photos/Scans"), Some(ViewMode::Details));
    // Scans keeps its view to itself, so the folders inside look further up.
    let inside = library.resolve(&at("Photos/Scans/2024"));
    assert_eq!(inside.origin, ViewOrigin::Inherited(at("Photos")));
    // Neither a sibling with the same prefix nor the folder above inherits.
    assert_eq!(mode_of(&library, "Photos old"), Some(ViewMode::List));
    let outside = library.resolve(at("").parent().unwrap());
    assert_eq!(outside, ResolvedView::default());
}

#[test]
fn a_folder_without_apply_below_does_not_reach_the_ones_inside() {
    let mut library = FolderViewLibrary::default();
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), false);
    assert_eq!(library.resolve(&at("Photos")).origin, ViewOrigin::Own);
    assert_eq!(
        library.resolve(&at("Photos/Summer")).origin,
        ViewOrigin::Normal
    );
}

#[test]
fn a_folder_can_keep_the_normal_view_inside_one_that_applies_its_own() {
    let mut library = FolderViewLibrary::default();
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), true);
    library.set(&at("Photos/Notes"), None, true);
    assert_eq!(library.resolve(&at("Photos/Notes")).look, None);
    assert_eq!(library.resolve(&at("Photos/Notes/Old")).look, None);
    assert_eq!(mode_of(&library, "Photos/Summer"), Some(ViewMode::Grid));
}

#[test]
fn paths_are_normalized_and_unusable_ones_are_refused() {
    let mut library = FolderViewLibrary::default();
    assert!(library.set(
        &at("Photos/../Downloads"),
        Some(look(ViewMode::List)),
        false
    ));
    assert!(library.own(&at("Downloads")).is_some());
    assert!(!library.set(Path::new("relative"), None, false));
    assert_eq!(library.len(), 1);
    assert!(library.remove(&at("./Downloads")));
    assert!(!library.remove(&at("Downloads")));
}

#[cfg(windows)]
#[test]
fn windows_paths_ignore_case_and_the_verbatim_prefix() {
    let mut library = FolderViewLibrary::default();
    library.set(
        Path::new(r"C:\Users\Ana\Ñandú"),
        Some(look(ViewMode::Grid)),
        true,
    );
    for same in [
        r"c:\users\ana\ÑANDÚ",
        r"\\?\C:\Users\Ana\Ñandú",
        r"C:/Users/ana/ñandú",
    ] {
        assert_eq!(
            library.resolve(Path::new(same)).origin,
            ViewOrigin::Own,
            "{same}"
        );
    }
    assert!(
        library
            .resolve(Path::new(r"c:\USERS\ana\ñandú\x"))
            .look
            .is_some()
    );
    library.set(
        Path::new(r"c:\users\ana\ñandú"),
        Some(look(ViewMode::List)),
        true,
    );
    assert_eq!(library.len(), 1, "one folder has one entry");
    library.set(
        Path::new(r"\\?\UNC\nas\media"),
        Some(look(ViewMode::Grid)),
        true,
    );
    assert!(library.own(Path::new(r"\\NAS\media")).is_some());
}

#[cfg(not(windows))]
#[test]
fn paths_differing_in_case_are_different_folders() {
    let mut library = FolderViewLibrary::default();
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), true);
    assert_eq!(library.resolve(&at("photos")).origin, ViewOrigin::Normal);
}

#[test]
fn renames_and_moves_carry_the_saved_folders_inside() {
    let mut library = FolderViewLibrary::default();
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), true);
    library.set(&at("Photos/Scans"), Some(look(ViewMode::Details)), false);
    library.set(&at("Photos old"), Some(look(ViewMode::List)), false);
    library.set(&at("Media/Pictures"), Some(look(ViewMode::Columns)), false);

    let to = at("Media/Pictures");
    assert!(library.relocate(&[(at("Photos"), to.clone())]));
    assert_eq!(library.len(), 3, "the moved folder replaces the old entry");
    assert_eq!(mode_of(&library, "Media/Pictures"), Some(ViewMode::Grid));
    assert_eq!(
        mode_of(&library, "Media/Pictures/Scans"),
        Some(ViewMode::Details)
    );
    assert_eq!(mode_of(&library, "Photos old"), Some(ViewMode::List));
    assert_eq!(library.resolve(&at("Photos")).origin, ViewOrigin::Normal);
    assert!(!library.relocate(&[(at("Videos"), at("Films"))]));
}

#[test]
fn the_oldest_folder_goes_when_the_limit_is_reached() {
    let mut library = FolderViewLibrary::from_folders(
        (0..MAX_FOLDER_VIEWS)
            .map(|n| SavedFolder {
                path: at(&format!("f{n}")).to_str().unwrap().to_owned(),
                view: None,
                apply_below: false,
            })
            .collect(),
    );
    // Saving a folder again makes it the most recent one.
    library.set(&at("f0"), None, true);
    library.set(&at("new"), None, false);
    assert_eq!(library.len(), MAX_FOLDER_VIEWS);
    assert!(library.own(&at("f0")).is_some());
    assert!(library.own(&at("f1")).is_none());
    assert!(library.own(&at("new")).is_some());
}

#[test]
fn the_saver_writes_and_the_store_reads_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = FolderViewStore::new(dir.path().join("state/folder-views.json"));
    assert!(store.load().library.is_empty());

    let mut library = FolderViewLibrary::default();
    let mut downloads = look(ViewMode::List);
    downloads.sort.by = SortBy::Modified;
    downloads.sort.reverse = true;
    library.set(&at("Downloads"), Some(downloads), false);
    let saver = store.clone().saver(|| {}).unwrap();
    saver.save(library.clone());
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), true);
    saver.save(library.clone());
    drop(saver);

    let loaded = store.load();
    assert!(!loaded.damaged);
    assert_eq!(loaded.library, library);
}

#[test]
fn a_failed_write_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("file");
    fs::write(&blocker, b"x").unwrap();
    let (woken, wait) = mpsc::channel();
    let store = FolderViewStore::new(blocker.join("views.json"));
    let saver = store
        .saver(move || {
            let _ = woken.send(());
        })
        .unwrap();
    saver.save(FolderViewLibrary::default());
    wait.recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(saver.take_error().is_some());
    assert!(saver.take_error().is_none());
}

#[test]
fn a_damaged_file_starts_empty_and_is_set_aside_once() {
    for text in ["{ not json", r#"{"schema":2,"folders":[]}"#, "", "[]"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folder-views.json");
        fs::write(&path, text).unwrap();
        let store = FolderViewStore::new(path);
        let loaded = store.load();
        assert!(loaded.damaged && loaded.library.is_empty(), "{text}");
        let copy = dir.path().join("folder-views.json.bak");
        assert_eq!(fs::read_to_string(copy).unwrap(), text);
        assert!(!store.load().damaged);
    }
}

#[test]
fn one_bad_entry_does_not_lose_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("folder-views.json");
    let store = FolderViewStore::new(path.clone());
    let mut library = FolderViewLibrary::default();
    library.set(&at("Photos"), Some(look(ViewMode::Grid)), true);
    library.set(&at("Downloads"), Some(look(ViewMode::List)), false);
    store.save(&library).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("\"List\"", "\"Spiral\"")).unwrap();

    let loaded = store.load();
    assert!(loaded.damaged);
    assert_eq!(loaded.library.len(), 1);
    assert!(loaded.library.own(&at("Photos")).is_some());
    assert_eq!(
        store.load().library,
        loaded.library,
        "the rest was saved again"
    );
}
