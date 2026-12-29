use cajonera_core::nav::Location;

use super::*;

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
