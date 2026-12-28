//! Native recycling-bin operations. Preserve native IDs even when multiple
//! deleted versions have identical names and original locations.
pub use ::trash::TrashItem as Item;

#[derive(Clone, Debug)]
pub struct Entry {
    pub item: Item,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
    pub entry_count: Option<usize>,
}

pub const CHANGED: &str = "Trash changed. Refresh and confirm again.";
pub const PERMISSION_DENIED: &str = "TRASH_PERMISSION_DENIED";

/// Whether `item` carries enough origin metadata to be restored directly by Cajonera.
pub fn can_restore(item: &Item) -> bool {
    #[cfg(target_os = "macos")]
    {
        !item.original_parent.as_os_str().is_empty() && item.original_parent.is_absolute()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = item;
        true
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub fn list() -> Result<Vec<Item>, String> {
    let mut items = ::trash::os_limited::list().map_err(|e| e.to_string())?;
    items.sort_unstable_by(|a, b| {
        b.time_deleted
            .cmp(&a.time_deleted)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(items)
}

#[cfg(any(windows, target_os = "linux"))]
pub fn list_entries() -> Result<Vec<Entry>, String> {
    let items = list()?;
    Ok(items
        .into_iter()
        .map(|item| {
            let (is_dir, size_bytes, entry_count) = match ::trash::os_limited::metadata(&item) {
                Ok(meta) => match meta.size {
                    ::trash::TrashItemSize::Bytes(bytes) => (false, Some(bytes), None),
                    ::trash::TrashItemSize::Entries(count) => (true, None, Some(count)),
                },
                Err(_) => (false, None, None),
            };
            Entry {
                item,
                is_dir,
                size_bytes,
                entry_count,
            }
        })
        .collect())
}

#[cfg(any(windows, target_os = "linux"))]
pub fn restore(item: Item) -> Result<(), String> {
    ::trash::os_limited::restore_all([item]).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "linux"))]
pub fn purge_one(item: Item) -> Result<(), String> {
    ::trash::os_limited::purge_all([item]).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "linux"))]
pub fn empty(snapshot: Vec<Item>) -> Result<(), String> {
    let current = list()?;
    if !same_items(&snapshot, &current) {
        return Err(CHANGED.into());
    }
    ::trash::os_limited::purge_all(snapshot).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
pub fn list() -> Result<Vec<Item>, String> {
    Ok(list_entries()?.into_iter().map(|e| e.item).collect())
}

#[cfg(target_os = "macos")]
pub fn list_entries() -> Result<Vec<Entry>, String> {
    let dirs = macos_trash::system_trash_dirs()?;
    macos_trash::list_entries_in(&dirs)
}

#[cfg(target_os = "macos")]
pub fn restore(item: Item) -> Result<(), String> {
    let dirs = macos_trash::system_trash_dirs()?;
    macos_trash::restore_in(&item, &dirs)
}

#[cfg(target_os = "macos")]
pub fn purge_one(item: Item) -> Result<(), String> {
    let dirs = macos_trash::system_trash_dirs()?;
    macos_trash::purge_in(&item, &dirs)
}

#[cfg(target_os = "macos")]
pub fn empty(snapshot: Vec<Item>) -> Result<(), String> {
    let dirs = macos_trash::system_trash_dirs()?;
    macos_trash::empty_in(snapshot, &dirs)
}

#[cfg(any(target_os = "macos", test))]
mod macos_trash {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    #[cfg(target_os = "macos")]
    pub(super) fn system_trash_dirs() -> Result<Vec<PathBuf>, String> {
        use std::os::unix::fs::MetadataExt;
        let home = crate::platform::home_dir()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| "Home directory could not be determined.".to_owned())?;
        let uid = fs::metadata(&home).ok().map(|meta| meta.uid());
        Ok(trash_dirs(&home, Some(Path::new("/Volumes")), uid))
    }

    pub(super) fn trash_dirs(
        home: &Path,
        volumes_root: Option<&Path>,
        uid: Option<u32>,
    ) -> Vec<PathBuf> {
        let mut dirs = vec![home.join(".Trash")];
        if let (Some(volumes), Some(uid)) = (volumes_root, uid)
            && let Ok(entries) = fs::read_dir(volumes)
        {
            let uid_str = uid.to_string();
            for entry in entries.flatten() {
                let mount = entry.path();
                // Skip symlinks (e.g. /Volumes/Macintosh HD -> /) so the root volume is not scanned twice.
                let Ok(meta) = fs::symlink_metadata(&mount) else {
                    continue;
                };
                if !meta.is_dir() {
                    continue;
                }
                let candidate = mount.join(".Trashes").join(&uid_str);
                if fs::symlink_metadata(&candidate).is_ok_and(|m| m.is_dir()) {
                    dirs.push(candidate);
                }
            }
        }
        dirs
    }

    pub(super) fn list_entries_in(dirs: &[PathBuf]) -> Result<Vec<Entry>, String> {
        let mut entries = Vec::new();
        for (idx, dir) in dirs.iter().enumerate() {
            let read_dir = match fs::read_dir(dir) {
                Ok(rd) => rd,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    if idx == 0 {
                        return Err(PERMISSION_DENIED.into());
                    }
                    continue;
                }
                Err(err) => {
                    if idx == 0 {
                        return Err(err.to_string());
                    }
                    continue;
                }
            };
            for child in read_dir.flatten() {
                let name = child.file_name();
                if name == OsStr::new(".DS_Store") {
                    continue;
                }
                let path = child.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                let time_deleted = deleted_timestamp(&meta);
                let is_dir = meta.is_dir();
                let (size_bytes, entry_count) = if is_dir {
                    let count = fs::read_dir(&path)
                        .ok()
                        .map(|rd| rd.filter_map(Result::ok).count());
                    (None, count)
                } else {
                    (Some(meta.len()), None)
                };
                entries.push(Entry {
                    item: Item {
                        id: path.into_os_string(),
                        name,
                        original_parent: PathBuf::new(),
                        time_deleted,
                    },
                    is_dir,
                    size_bytes,
                    entry_count,
                });
            }
        }
        entries.sort_unstable_by(|a, b| {
            b.item
                .time_deleted
                .cmp(&a.item.time_deleted)
                .then_with(|| a.item.id.cmp(&b.item.id))
        });
        Ok(entries)
    }

    fn deleted_timestamp(meta: &fs::Metadata) -> i64 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            meta.ctime()
        }
        #[cfg(not(unix))]
        {
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        }
    }

    fn is_direct_child_of_any(path: &Path, dirs: &[PathBuf]) -> bool {
        let Some(name) = path.file_name() else {
            return false;
        };
        if name == OsStr::new(".DS_Store") || name == OsStr::new(".") || name == OsStr::new("..") {
            return false;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        dirs.iter().any(|dir| parent == dir.as_path())
    }

    pub(super) fn purge_in(item: &Item, dirs: &[PathBuf]) -> Result<(), String> {
        let path = PathBuf::from(&item.id);
        if !is_direct_child_of_any(&path, dirs) {
            return Err("Refusing to delete an item outside the Trash.".into());
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            fs::remove_dir_all(&path).map_err(|e| e.to_string())
        } else {
            fs::remove_file(&path).map_err(|e| e.to_string())
        }
    }

    pub(super) fn restore_in(item: &Item, dirs: &[PathBuf]) -> Result<(), String> {
        if item.original_parent.as_os_str().is_empty() || !item.original_parent.is_absolute() {
            return Err(
                "Original location is unknown on macOS. Reveal the item in Finder to put it back."
                    .into(),
            );
        }
        let src = PathBuf::from(&item.id);
        if !is_direct_child_of_any(&src, dirs) {
            return Err("Refusing to restore an item outside the Trash.".into());
        }
        let dest = item.original_parent.join(&item.name);
        if fs::symlink_metadata(&dest).is_ok() {
            return Err("An entry with that name already exists at the original location.".into());
        }
        fs::create_dir_all(&item.original_parent).map_err(|e| e.to_string())?;
        fs::rename(&src, &dest).map_err(|e| e.to_string())
    }

    pub(super) fn empty_in(snapshot: Vec<Item>, dirs: &[PathBuf]) -> Result<(), String> {
        let current: Vec<Item> = list_entries_in(dirs)?.into_iter().map(|e| e.item).collect();
        if !same_items(&snapshot, &current) {
            return Err(CHANGED.into());
        }
        for item in &snapshot {
            purge_in(item, dirs)?;
        }
        Ok(())
    }
}

fn same_items(a: &[Item], b: &[Item]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    // The UI can sort by any column. Compare the full multiset, including
    // duplicates, without changing the order of the confirmed native items.
    fn identities(
        items: &[Item],
    ) -> Vec<(&std::ffi::OsStr, i64, &std::ffi::OsStr, &std::path::Path)> {
        let mut keys: Vec<_> = items
            .iter()
            .map(|item| {
                (
                    item.id.as_os_str(),
                    item.time_deleted,
                    item.name.as_os_str(),
                    item.original_parent.as_path(),
                )
            })
            .collect();
        keys.sort_unstable();
        keys
    }
    identities(a) == identities(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn purge_accepts_reordered_versions_but_rejects_replaced_ids() {
        let a = Item {
            id: "1".into(),
            name: "same".into(),
            original_parent: "/home".into(),
            time_deleted: 1,
        };
        let b = Item {
            id: "2".into(),
            ..a.clone()
        };
        let snapshot = [a.clone(), b.clone()];
        assert!(same_items(&snapshot, &[b, a.clone()]));
        assert!(!same_items(&snapshot, &[a.clone(), a]));
        assert!(!same_items(&snapshot, &snapshot[..1]));
    }

    #[test]
    fn purge_rejects_replaced_or_added_items() {
        let one = Item {
            id: "1".into(),
            name: "a".into(),
            original_parent: "/home".into(),
            time_deleted: 1,
        };
        let mut newer = one.clone();
        newer.time_deleted = 2;
        assert!(!same_items(
            std::slice::from_ref(&one),
            std::slice::from_ref(&newer)
        ));
        assert!(!same_items(
            std::slice::from_ref(&one),
            &[one.clone(), newer]
        ));
    }

    #[test]
    fn macos_trash_lists_skips_ds_store_purges_and_checks_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let trash = home.join(".Trash");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(trash.join(".DS_Store"), b"finder").unwrap();
        std::fs::write(trash.join("note.txt"), b"hello").unwrap();
        std::fs::create_dir_all(trash.join("folder")).unwrap();
        std::fs::write(trash.join("folder").join("a.txt"), b"1").unwrap();
        std::fs::write(trash.join("folder").join("b.txt"), b"2").unwrap();

        let dirs = macos_trash::trash_dirs(&home, None, None);
        let entries = macos_trash::list_entries_in(&dirs).unwrap();
        assert_eq!(entries.len(), 2);
        let file = entries
            .iter()
            .find(|e| e.item.name == std::ffi::OsStr::new("note.txt"))
            .unwrap();
        assert!(!file.is_dir);
        assert_eq!(file.size_bytes, Some(5));
        let folder = entries
            .iter()
            .find(|e| e.item.name == std::ffi::OsStr::new("folder"))
            .unwrap();
        assert!(folder.is_dir);
        assert_eq!(folder.entry_count, Some(2));

        // Snapshot mismatch must refuse to empty.
        let snapshot: Vec<Item> = entries.iter().map(|e| e.item.clone()).collect();
        std::fs::write(trash.join("newer.txt"), b"x").unwrap();
        assert_eq!(macos_trash::empty_in(snapshot, &dirs).unwrap_err(), CHANGED);

        // Purging outside Trash is refused.
        let outside = temp.path().join("outside.txt");
        std::fs::write(&outside, b"keep").unwrap();
        let bad = Item {
            id: outside.clone().into_os_string(),
            name: "outside.txt".into(),
            original_parent: std::path::PathBuf::new(),
            time_deleted: 0,
        };
        assert!(macos_trash::purge_in(&bad, &dirs).is_err());
        assert!(outside.exists());

        // Emptying a fresh snapshot removes user items while keeping .DS_Store.
        let fresh: Vec<Item> = macos_trash::list_entries_in(&dirs)
            .unwrap()
            .into_iter()
            .map(|e| e.item)
            .collect();
        macos_trash::empty_in(fresh, &dirs).unwrap();
        assert!(macos_trash::list_entries_in(&dirs).unwrap().is_empty());
        assert!(trash.join(".DS_Store").exists());
    }

    #[test]
    fn macos_trash_restore_requires_origin_and_refuses_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let trash = home.join(".Trash");
        let origin = temp.path().join("origin");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        let trashed = trash.join("doc.txt");
        std::fs::write(&trashed, b"trashed").unwrap();

        let dirs = macos_trash::trash_dirs(&home, None, None);
        let without_origin = Item {
            id: trashed.clone().into_os_string(),
            name: "doc.txt".into(),
            original_parent: std::path::PathBuf::new(),
            time_deleted: 1,
        };
        assert!(macos_trash::restore_in(&without_origin, &dirs).is_err());
        assert!(trashed.exists());

        // Existing file at destination blocks restore.
        let dest = origin.join("doc.txt");
        std::fs::write(&dest, b"existing").unwrap();
        let with_origin = Item {
            original_parent: origin.clone(),
            ..without_origin
        };
        assert!(macos_trash::restore_in(&with_origin, &dirs).is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"existing");

        // Removing the conflict allows clean restore.
        std::fs::remove_file(&dest).unwrap();
        macos_trash::restore_in(&with_origin, &dirs).unwrap();
        assert!(!trashed.exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"trashed");
    }
}
