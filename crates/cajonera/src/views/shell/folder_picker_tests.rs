use cajonera_core::nav::Location;

use super::*;
use crate::views::files::FilesHost;

#[test]
fn only_a_real_folder_can_be_chosen() {
    let root = std::env::temp_dir();
    let mut s = AppState::default();
    s.workspace
        .open_tab(root.clone(), cajonera_core::ViewMode::Details);
    assert_eq!(chosen(&s), Some(root.clone()));
    s.trash.open = true;
    assert_eq!(chosen(&s), None);
    s.trash.open = false;

    for place in [
        Location::Home,
        Location::in_archive(root.join("a.zip"), "docs"),
    ] {
        let mut s = AppState::default();
        s.workspace
            .open_tab(place.clone(), cajonera_core::ViewMode::Details);
        assert_eq!(chosen(&s), None, "{place:?}");
    }
}

/// A window that chooses an image, on a folder with one entry of each kind.
fn image_picker() -> (AppState, PathBuf) {
    use cajonera_core::{EntryId, FileEntry, MetaState};

    let root = std::env::temp_dir();
    let mut s = AppState::default();
    s.windows.picker = Some(FolderPicker {
        owner: 0,
        settings: None,
        wanted: Wanted::IMAGE,
        title: "Choose".into(),
        button: "OK".into(),
        accept: None,
    });
    s.workspace
        .open_tab(root.clone(), cajonera_core::ViewMode::Details);
    let entries = [
        ("album.png", EntryKind::Dir),
        ("link", EntryKind::Symlink),
        ("notes.txt", EntryKind::File),
        ("photo.JPG", EntryKind::File),
    ];
    let entries = entries
        .into_iter()
        .enumerate()
        .map(|(id, (name, kind))| FileEntry {
            id: id as EntryId,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(root.join(name))))
                .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(root.join(name)))).1,
            kind,
            hidden: false,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Pending,
            extra: None,
        })
        .collect();
    s.files_pane_mut().change_directory(root.clone(), entries);
    (s, root)
}

#[test]
fn an_image_picker_shows_images_and_ways_into_folders() {
    use crate::views::files::filter::FilterAction;

    let (mut s, _) = image_picker();
    let shown = |s: &mut AppState| -> Vec<String> {
        s.files_pane_mut()
            .entries()
            .iter()
            .map(|entry| entry.display_name().into_owned())
            .collect()
    };
    assert_eq!(shown(&mut s), ["album.png", "link", "photo.JPG"]);
    s.change_filter(FilterAction::Clear);
    assert_eq!(shown(&mut s), ["album.png", "link", "photo.JPG"]);
}

#[test]
fn an_image_picker_chooses_one_image_and_never_a_folder() {
    let (mut s, root) = image_picker();
    assert_eq!(chosen(&s), None, "the folder on screen is not an image");
    for (name, wanted) in [("album.png", false), ("link", false), ("photo.JPG", true)] {
        let path = root.join(name);
        s.files_pane_mut()
            .files_mut()
            .selection
            .set_paths(vec![path.clone()], false);
        assert_eq!(chosen(&s), wanted.then_some(path), "{name}");
    }
}
