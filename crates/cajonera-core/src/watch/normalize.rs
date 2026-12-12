//! Conversion from raw notify events to the UI-facing [`FsEvent`] contract.
//!
//! The debouncer has already coalesced bursts and paired renames when these run, so this is
//! a pure classification step: it never touches the filesystem and never fails. Anything the
//! backend reports that cannot be mapped to a concrete path becomes a rescan request instead
//! of being silently lost.

use std::path::PathBuf;

use notify::EventKind;
use notify::event::{ModifyKind, RenameMode};

use crate::events::FsEvent;

/// Classify one raw event.
///
/// `needs_rescan` is notify's rescan flag (kernel queue overflow, backend restart, ...); when
/// set, [`FsEvent::Overflow`] wins over whatever kind the event claims to be.
pub fn normalize_event(kind: &EventKind, paths: &[PathBuf], needs_rescan: bool) -> Vec<FsEvent> {
    if needs_rescan {
        return vec![FsEvent::Overflow];
    }
    match kind {
        EventKind::Access(_) => Vec::new(),
        EventKind::Create(_) => map_paths(paths, FsEvent::Created),
        EventKind::Remove(_) => map_paths(paths, FsEvent::Removed),
        EventKind::Modify(ModifyKind::Name(mode)) => match mode {
            RenameMode::Both => rename(paths),
            RenameMode::From => first(paths).map(FsEvent::Removed).into_iter().collect(),
            RenameMode::To => first(paths).map(FsEvent::Created).into_iter().collect(),
            // Direction is unknown with fewer than two paths: rescan instead of guessing.
            RenameMode::Any | RenameMode::Other => match paths.len() {
                0 | 1 => vec![FsEvent::Rescan],
                _ => rename(paths),
            },
        },
        EventKind::Modify(_) => map_paths(paths, FsEvent::Modified),
        EventKind::Any | EventKind::Other => map_paths(paths, FsEvent::Modified),
    }
}

/// Classify a full notify event, including its rescan flag.
pub fn normalize_notify_event(event: &notify::Event) -> Vec<FsEvent> {
    normalize_event(&event.kind, &event.paths, event.need_rescan())
}

fn first(paths: &[PathBuf]) -> Option<PathBuf> {
    paths.first().cloned()
}

fn map_paths(paths: &[PathBuf], make: impl Fn(PathBuf) -> FsEvent) -> Vec<FsEvent> {
    if paths.is_empty() {
        // A mutation without a path cannot be applied incrementally.
        return vec![FsEvent::Rescan];
    }
    paths.iter().cloned().map(make).collect()
}

fn rename(paths: &[PathBuf]) -> Vec<FsEvent> {
    match (paths.first(), paths.last()) {
        (Some(from), Some(to)) if paths.len() >= 2 => vec![FsEvent::Renamed {
            from: from.clone(),
            to: to.clone(),
        }],
        (Some(path), _) => vec![FsEvent::Modified(path.clone())],
        _ => vec![FsEvent::Rescan],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::EventKind;
    use notify::event::{CreateKind, DataChange, RemoveKind};

    fn p(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    #[test]
    fn maps_create_and_remove() {
        assert!(matches!(
            normalize_event(&EventKind::Create(CreateKind::File), &[p("a.txt")], false).as_slice(),
            [FsEvent::Created(path)] if path == &p("a.txt")
        ));
        assert!(matches!(
            normalize_event(&EventKind::Remove(RemoveKind::File), &[p("a.txt")], false).as_slice(),
            [FsEvent::Removed(path)] if path == &p("a.txt")
        ));
    }

    #[test]
    fn pairs_rename_both() {
        let events = normalize_event(
            &EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[p("old"), p("new")],
            false,
        );
        match events.as_slice() {
            [FsEvent::Renamed { from, to }] => {
                assert_eq!(from, &p("old"));
                assert_eq!(to, &p("new"));
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn unpaired_rename_halves_degrade_to_remove_and_create() {
        assert!(matches!(
            normalize_event(
                &EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                &[p("old")],
                false
            )
            .as_slice(),
            [FsEvent::Removed(path)] if path == &p("old")
        ));
        assert!(matches!(
            normalize_event(
                &EventKind::Modify(ModifyKind::Name(RenameMode::To)),
                &[p("new")],
                false
            )
            .as_slice(),
            [FsEvent::Created(path)] if path == &p("new")
        ));
    }

    #[test]
    fn single_path_rename_with_unknown_direction_rescans() {
        assert!(matches!(
            normalize_event(
                &EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
                &[p("unknown")],
                false
            )
            .as_slice(),
            [FsEvent::Rescan]
        ));
    }

    #[test]
    fn maps_data_modify_and_ignores_access() {
        assert!(matches!(
            normalize_event(
                &EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                &[p("a.txt")],
                false
            )
            .as_slice(),
            [FsEvent::Modified(path)] if path == &p("a.txt")
        ));
        assert!(
            normalize_event(
                &EventKind::Access(notify::event::AccessKind::Read),
                &[p("a")],
                false
            )
            .is_empty()
        );
    }

    #[test]
    fn rescan_flag_becomes_overflow() {
        assert!(matches!(
            normalize_event(&EventKind::Other, &[], true).as_slice(),
            [FsEvent::Overflow]
        ));
    }

    #[test]
    fn pathless_mutation_becomes_rescan() {
        assert!(matches!(
            normalize_event(&EventKind::Create(CreateKind::Any), &[], false).as_slice(),
            [FsEvent::Rescan]
        ));
        assert!(matches!(
            normalize_event(&EventKind::Other, &[], false).as_slice(),
            [FsEvent::Rescan]
        ));
    }

    #[test]
    fn unknown_kind_with_path_is_modified() {
        assert!(matches!(
            normalize_event(&EventKind::Any, &[p("x")], false).as_slice(),
            [FsEvent::Modified(path)] if path == &p("x")
        ));
    }
}
