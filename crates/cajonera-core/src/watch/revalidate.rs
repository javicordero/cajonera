//! Metadata re-validation before events reach the model.
//!
//! Backends routinely report paths that no longer exist (create followed by delete,
//! rename races, buffered events from a previous generation). The UI model is incremental,
//! so applying a stale event desynchronizes it. This pass stats each event's paths with
//! \`symlink_metadata\` (symlinks are entries, never followed) and downgrades only when the
//! path is provably gone: permission errors and other I/O failures keep the event, because
//! absence cannot be proven from them.

use std::io::ErrorKind;
use std::path::Path;

use crate::events::FsEvent;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Presence {
    Exists,
    Missing,
    Unknown,
}

fn presence(path: &Path) -> Presence {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Presence::Exists,
        Err(error) if error.kind() == ErrorKind::NotFound => Presence::Missing,
        Err(_) => Presence::Unknown,
    }
}

/// Re-validate one normalized event. Returns zero or more events: a rename whose
/// destination vanished becomes the removal of its source.
pub fn revalidate(event: FsEvent) -> Vec<FsEvent> {
    match event {
        FsEvent::Overflow | FsEvent::Rescan => vec![event],
        FsEvent::Created(path) => match presence(&path) {
            Presence::Missing => vec![FsEvent::Removed(path)],
            Presence::Exists | Presence::Unknown => vec![FsEvent::Created(path)],
        },
        FsEvent::Modified(path) => match presence(&path) {
            Presence::Missing => vec![FsEvent::Removed(path)],
            Presence::Exists | Presence::Unknown => vec![FsEvent::Modified(path)],
        },
        FsEvent::Removed(path) => vec![FsEvent::Removed(path)],
        FsEvent::Renamed { from, to } => match presence(&to) {
            Presence::Missing => vec![FsEvent::Removed(from)],
            Presence::Exists | Presence::Unknown => vec![FsEvent::Renamed { from, to }],
        },
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn keeps_existing_modified_event() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("a.txt");
        fs::write(&file, b"x").expect("write");

        assert!(matches!(
            revalidate(FsEvent::Modified(file.clone())).as_slice(),
            [FsEvent::Modified(path)] if path == &file
        ));
    }

    #[test]
    fn missing_created_or_modified_becomes_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gone = dir.path().join("gone.txt");

        assert!(matches!(
            revalidate(FsEvent::Created(gone.clone())).as_slice(),
            [FsEvent::Removed(path)] if path == &gone
        ));
        assert!(matches!(
            revalidate(FsEvent::Modified(gone.clone())).as_slice(),
            [FsEvent::Removed(path)] if path == &gone
        ));
    }

    #[test]
    fn rename_to_missing_destination_becomes_source_removal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let from = dir.path().join("from.txt");
        let to = dir.path().join("to.txt");

        assert!(matches!(
            revalidate(FsEvent::Renamed { from: from.clone(), to }).as_slice(),
            [FsEvent::Removed(path)] if path == &from
        ));
    }

    #[test]
    fn keeps_rename_with_existing_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let from = dir.path().join("from.txt");
        let to = dir.path().join("to.txt");
        fs::write(&to, b"x").expect("write");

        assert!(matches!(
            revalidate(FsEvent::Renamed { from, to: to.clone() }).as_slice(),
            [FsEvent::Renamed { to: path, .. }] if path == &to
        ));
    }

    #[test]
    fn overflow_and_rescan_pass_through() {
        assert!(matches!(
            revalidate(FsEvent::Overflow).as_slice(),
            [FsEvent::Overflow]
        ));
        assert!(matches!(
            revalidate(FsEvent::Rescan).as_slice(),
            [FsEvent::Rescan]
        ));
    }

    #[test]
    fn removed_events_pass_through() {
        let path = PathBuf::from("already-gone");
        assert!(matches!(
            revalidate(FsEvent::Removed(path.clone())).as_slice(),
            [FsEvent::Removed(p)] if p == &path
        ));
    }
}
