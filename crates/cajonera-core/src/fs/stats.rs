//! Directory statistics for the current level only.

use crate::model::{DirStats, EntryKind, FileEntry};

/// Counts from already-listed entries: entries, files, dirs and the summed size of regular
/// files. Never walks into subdirectories; entries without metadata contribute no bytes.
pub fn stats_of(entries: &[FileEntry]) -> DirStats {
    let mut stats = DirStats::default();
    for entry in entries {
        stats.entries += 1;
        match entry.kind {
            EntryKind::Dir => stats.dirs += 1,
            EntryKind::File => {
                stats.files += 1;
                stats.bytes += entry.size.unwrap_or(0);
            }
            EntryKind::Symlink | EntryKind::Other => {}
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MetaState, MimeInfo, MimeSource};
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn entry(id: u32, kind: EntryKind, size: Option<u64>) -> FileEntry {
        FileEntry {
            id,
            path: PathBuf::from(format!("entry{id}")),
            name: OsString::from(format!("entry{id}")),
            kind,
            hidden: false,
            readonly: false,
            size,
            modified: None,
            mime: Some(MimeInfo {
                mime: "application/octet-stream".into(),
                source: MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: MetaState::Ready,
        }
    }

    #[test]
    fn counts_entries_files_dirs_and_file_bytes() {
        let entries = vec![
            entry(0, EntryKind::Dir, None),
            entry(1, EntryKind::File, Some(10)),
            entry(2, EntryKind::File, Some(32)),
            entry(3, EntryKind::Symlink, None),
            entry(4, EntryKind::Other, None),
        ];
        let stats = stats_of(&entries);
        assert_eq!(stats.entries, 5);
        assert_eq!(stats.files, 2);
        assert_eq!(stats.dirs, 1);
        assert_eq!(stats.bytes, 42);
    }

    #[test]
    fn pending_sizes_contribute_no_bytes() {
        let entries = vec![entry(0, EntryKind::File, None)];
        assert_eq!(stats_of(&entries).bytes, 0);
    }
}
