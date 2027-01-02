//! Second-pass metadata fill: size, mtime, symlink-aware kind and extension-only MIME.
//!
//! This pass runs on the listing pool (rayon) and never follows symlinks. Magic sniffing,
//! shared-mime-info and icon-theme resolution belong to the `mime`/`desktop` modules.

use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::events::MetaUpdate;
use crate::model::{EntryId, EntryKind, FileEntry, MetaState, MimeInfo, MimeSource};

use super::cancel::Task;
use super::entry::{EntryError, io_error, kind_of};

/// Minimal data kept after the name-first entries were sent, so the metadata pass does not
/// have to retain whole entries.
#[derive(Clone, Debug)]
pub struct MetaRef {
    pub id: EntryId,
    pub path: PathBuf,
    pub kind: EntryKind,
}

/// One metadata batch: updates to send to the UI plus entry errors to collect.
#[derive(Clone, Debug, Default)]
pub struct MetaBatch {
    pub updates: Vec<MetaUpdate>,
    pub errors: Vec<EntryError>,
}

/// Metadata for one entry; `meta` is `Failed` when the path cannot be inspected.
/// Size is only reported for regular files (never for directories or symlink targets).
pub fn fill_metadata(id: EntryId, path: &Path, kind: EntryKind) -> MetaUpdate {
    fill_metadata_inner(id, path, kind).0
}

/// Metadata plus the typed error when the path cannot be inspected; never panics.
fn fill_metadata_inner(
    id: EntryId,
    path: &Path,
    kind: EntryKind,
) -> (MetaUpdate, Option<EntryError>) {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            let kind = kind_of(metadata.file_type());
            let mime = sized_mime(path, kind, metadata.len());
            let extra = extra_from_metadata(&metadata);
            let update = MetaUpdate {
                id,
                size: (kind == EntryKind::File).then_some(metadata.len()),
                modified: metadata.modified().ok(),
                icon: icon_name(path, &mime),
                mime,
                readonly: metadata.permissions().readonly(),
                meta: MetaState::Ready,
                extra,
            };
            (update, None)
        }
        Err(error) => {
            let mime = extension_mime(path, kind);
            let update = MetaUpdate {
                id,
                size: None,
                modified: None,
                icon: icon_name(path, &mime),
                mime,
                readonly: false,
                meta: MetaState::Failed,
                extra: None,
            };
            let error = EntryError {
                path: path.to_path_buf(),
                error: io_error(path, error),
            };
            (update, Some(error))
        }
    }
}

/// Extract extended metadata (created/accessed times, and on Unix permissions/owner/group).
/// Returns `None` if nothing could be read.
fn extra_from_metadata(metadata: &fs::Metadata) -> Option<Box<crate::model::EntryExtra>> {
    let created = metadata.created().ok();
    let accessed = metadata.accessed().ok();

    #[cfg(unix)]
    let (permissions, owner, group) = {
        use std::os::unix::fs::MetadataExt;
        let perms = Some(metadata.mode() & 0o7777);
        let owner = Some(unix_user_name(metadata.uid()));
        let group = Some(unix_group_name(metadata.gid()));
        (perms, owner, group)
    };

    #[cfg(not(unix))]
    let (permissions, owner, group) = (None, None, None);

    let extra = crate::model::EntryExtra {
        created,
        accessed,
        permissions,
        owner,
        group,
    };
    if extra.is_empty() {
        None
    } else {
        Some(Box::new(extra))
    }
}

#[cfg(unix)]
fn parse_id_table(path: &str) -> std::collections::HashMap<u32, crate::model::SharedStr> {
    let mut map = std::collections::HashMap::new();
    let Ok(content) = fs::read_to_string(path) else {
        return map;
    };
    for line in content.lines() {
        let mut fields = line.split(':');
        let Some(name) = fields.next() else { continue };
        let _pw = fields.next();
        let Some(id_str) = fields.next() else {
            continue;
        };
        if let Ok(id) = id_str.parse::<u32>() {
            map.insert(id, crate::model::SharedStr::new(name));
        }
    }
    map
}

#[cfg(unix)]
fn unix_user_name(uid: u32) -> crate::model::SharedStr {
    static USERS: std::sync::OnceLock<std::collections::HashMap<u32, crate::model::SharedStr>> =
        std::sync::OnceLock::new();
    let table = USERS.get_or_init(|| parse_id_table("/etc/passwd"));
    table
        .get(&uid)
        .cloned()
        .unwrap_or_else(|| crate::model::SharedStr::new(&uid.to_string()))
}

#[cfg(unix)]
fn unix_group_name(gid: u32) -> crate::model::SharedStr {
    static GROUPS: std::sync::OnceLock<std::collections::HashMap<u32, crate::model::SharedStr>> =
        std::sync::OnceLock::new();
    let table = GROUPS.get_or_init(|| parse_id_table("/etc/group"));
    table
        .get(&gid)
        .cloned()
        .unwrap_or_else(|| crate::model::SharedStr::new(&gid.to_string()))
}

/// Metadata for one already-listed entry.
pub fn fill_entry(entry: &FileEntry) -> MetaUpdate {
    fill_metadata(entry.id, &entry.path(), entry.kind)
}

/// Fill one batch in parallel on the shared pool; `None` when the task went stale.
/// Failures are returned in [`MetaBatch::errors`], never dropped.
pub fn fill_batch(items: &[MetaRef], task: &Task) -> Option<MetaBatch> {
    if !task.is_current() {
        return None;
    }
    let results: Vec<(MetaUpdate, Option<EntryError>)> = if items.len() <= 1 {
        items
            .iter()
            .map(|item| fill_metadata_inner(item.id, &item.path, item.kind))
            .collect()
    } else if let Some(pool) = crate::batch::pool() {
        pool.install(|| {
            items
                .par_iter()
                .map(|item| fill_metadata_inner(item.id, &item.path, item.kind))
                .collect()
        })
    } else {
        items
            .iter()
            .map(|item| fill_metadata_inner(item.id, &item.path, item.kind))
            .collect()
    };
    if !task.is_current() {
        return None;
    }
    let mut batch = MetaBatch::default();
    for (update, error) in results {
        batch.updates.push(update);
        if let Some(error) = error {
            batch.errors.push(error);
        }
    }
    Some(batch)
}

/// Theme icon name for an entry, from its MIME and extension (design §6.2).
/// The name only; rasterizing it against the active theme is the UI's job.
/// `None` means the caller falls back to its bundled glyphs. There is no
/// icon theme on non-Unix targets, so the name stays empty there.
#[cfg(unix)]
pub(crate) fn icon_name(path: &Path, mime: &Option<MimeInfo>) -> Option<crate::model::SharedStr> {
    let extension = path.extension().and_then(|e| e.to_str());
    crate::desktop::icon_name_candidates(mime.as_ref().map(|m| m.mime.as_str()), extension)
        .into_iter()
        .next()
        .map(crate::model::SharedStr::from)
}

#[cfg(not(unix))]
pub(crate) fn icon_name(_path: &Path, _mime: &Option<MimeInfo>) -> Option<crate::model::SharedStr> {
    None
}

/// The extension MIME, except for extensions two formats share. Their sizes are so far
/// apart that telling them needs no read, which would also download cloud files.
pub(crate) fn sized_mime(path: &Path, kind: EntryKind, size: u64) -> Option<MimeInfo> {
    /// Larger than any TypeScript source, smaller than seconds of recorded video.
    const MIN_STREAM: u64 = 4 * 1024 * 1024;
    /// Larger than any key, smaller than an empty Keynote presentation.
    const MIN_KEYNOTE: u64 = 32 * 1024;

    if kind != EntryKind::File {
        return extension_mime(path, kind);
    }
    let ext = path.extension().and_then(|ext| ext.to_str());
    let mime = match ext {
        Some(e)
            if e.eq_ignore_ascii_case("ts")
                || e.eq_ignore_ascii_case("mts")
                || e.eq_ignore_ascii_case("cts") =>
        {
            if size >= MIN_STREAM {
                "video/mp2t"
            } else {
                "text/typescript"
            }
        }
        Some(e) if e.eq_ignore_ascii_case("key") => {
            if size >= MIN_KEYNOTE {
                "application/vnd.apple.keynote"
            } else {
                "application/x-pem-key"
            }
        }
        _ => return extension_mime(path, kind),
    };
    Some(MimeInfo {
        mime: crate::model::SharedStr::new(mime),
        source: MimeSource::Extension,
    })
}

/// Extension-only MIME: instant and never reads file contents.
pub fn extension_mime(path: &Path, kind: EntryKind) -> Option<MimeInfo> {
    let mime = match kind {
        EntryKind::Dir => "inode/directory",
        EntryKind::Symlink => "inode/symlink",
        EntryKind::File => {
            let guess = mime_guess::from_path(path).first()?;
            return Some(MimeInfo {
                mime: crate::model::SharedStr::new(guess.essence_str()),
                source: MimeSource::Extension,
            });
        }
        EntryKind::Other => return None,
    };
    Some(MimeInfo {
        mime: crate::model::SharedStr::new(mime),
        source: MimeSource::Extension,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::cancel::TaskGuard;
    use crate::ids::Generation;

    #[test]
    fn extension_mime_is_instant_and_kind_aware() {
        assert_eq!(
            extension_mime(Path::new("a/photo.PNG"), EntryKind::File)
                .unwrap()
                .mime,
            "image/png"
        );
        assert_eq!(
            extension_mime(Path::new("a/dir"), EntryKind::Dir)
                .unwrap()
                .mime,
            "inode/directory"
        );
        assert!(extension_mime(Path::new("a/no-extension"), EntryKind::File).is_none());
    }

    #[test]
    fn extensions_with_two_meanings_are_told_apart_by_size() {
        let mime = |name: &str, kind, size| sized_mime(Path::new(name), kind, size).unwrap().mime;
        assert_eq!(mime("main.ts", EntryKind::File, 9_000), "text/typescript");
        assert_eq!(mime("tv.TS", EntryKind::File, 900_000_000), "video/mp2t");
        assert_eq!(mime("00001.mts", EntryKind::File, 90_000_000), "video/mp2t");
        assert_eq!(
            mime("server.key", EntryKind::File, 1_704),
            "application/x-pem-key"
        );
        assert_eq!(
            mime("talk.key", EntryKind::File, 700_000),
            "application/vnd.apple.keynote"
        );
        assert_eq!(mime("folder.ts", EntryKind::Dir, 0), "inode/directory");
        assert_eq!(mime("notes.txt", EntryKind::File, 90_000_000), "text/plain");
    }

    #[test]
    fn fill_metadata_reads_size_mtime_and_mime() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        fs::write(&file, b"hello").unwrap();

        let update = fill_metadata(7, &file, EntryKind::File);
        assert_eq!(update.id, 7);
        assert_eq!(update.size, Some(5));
        assert!(update.modified.is_some());
        assert_eq!(update.meta, MetaState::Ready);
        assert_eq!(update.mime.unwrap().mime, "text/plain");
    }

    #[cfg(unix)]
    #[test]
    fn fill_metadata_assigns_theme_icon_names() {
        let dir = tempfile::tempdir().unwrap();
        for (name, icon) in [
            ("notes.txt", Some("text-plain")),
            ("data.json", Some("application-json")),
            ("doc.pdf", Some("application-pdf")),
            ("blob.zzqunknown", None),
        ] {
            let file = dir.path().join(name);
            fs::write(&file, b"x").unwrap();
            let update = fill_metadata(1, &file, EntryKind::File);
            assert_eq!(update.icon.as_deref(), icon, "{name}");
        }
        // Folders take the theme folder icon (§6.2/§6.3); symlinks keep none,
        // so the views show the placeholder glyph plus the link badge.
        let update = fill_metadata(2, dir.path(), EntryKind::Dir);
        assert_eq!(update.icon.as_deref(), Some("folder"));
        let target = dir.path().join("target.txt");
        fs::write(&target, b"x").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let update = fill_metadata(3, &link, EntryKind::File);
        assert_eq!(update.icon, None);
    }

    #[test]
    fn directories_have_no_size() {
        let dir = tempfile::tempdir().unwrap();
        let update = fill_metadata(1, dir.path(), EntryKind::Dir);
        assert_eq!(update.size, None);
        assert_eq!(update.meta, MetaState::Ready);
        assert_eq!(update.mime.unwrap().mime, "inode/directory");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.bin");
        fs::write(&target, b"0123456789").unwrap();
        let link = dir.path().join("link.bin");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        // Even when the caller says "file", lstat wins: it is a symlink, size is not the target.
        let update = fill_metadata(1, &link, EntryKind::File);
        assert_eq!(update.size, None);
        assert_eq!(update.mime.unwrap().mime, "inode/symlink");
        assert_eq!(update.meta, MetaState::Ready);
    }

    #[test]
    fn missing_paths_fail_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let update = fill_metadata(3, &dir.path().join("gone.txt"), EntryKind::File);
        assert_eq!(update.meta, MetaState::Failed);
        assert_eq!(update.size, None);
        // Extension MIME is still useful for a missing file.
        assert_eq!(update.mime.unwrap().mime, "text/plain");
    }

    #[test]
    fn fill_batch_stops_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"x").unwrap();
        let items = vec![MetaRef {
            id: 0,
            path: file,
            kind: EntryKind::File,
        }];

        let guard = TaskGuard::new();
        let task = guard.begin(Generation(1));
        assert_eq!(fill_batch(&items, &task).unwrap().updates.len(), 1);

        guard.cancel();
        assert!(fill_batch(&items, &task).is_none());
    }

    #[test]
    fn fill_batch_collects_errors() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone.txt");
        let items = vec![MetaRef {
            id: 0,
            path: missing.clone(),
            kind: EntryKind::File,
        }];

        let guard = TaskGuard::new();
        let task = guard.begin(Generation(1));
        let batch = fill_batch(&items, &task).unwrap();
        assert_eq!(batch.updates.len(), 1);
        assert_eq!(batch.updates[0].meta, MetaState::Failed);
        assert_eq!(batch.errors.len(), 1);
        assert_eq!(batch.errors[0].path, missing);
        assert!(matches!(
            batch.errors[0].error,
            crate::events::FsError::NotFound { .. }
        ));
    }
}
