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

pub fn list() -> Result<Vec<Item>, String> {
    let mut items = ::trash::os_limited::list().map_err(|e| e.to_string())?;
    items.sort_unstable_by(|a, b| {
        b.time_deleted
            .cmp(&a.time_deleted)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(items)
}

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

pub fn restore(item: Item) -> Result<(), String> {
    ::trash::os_limited::restore_all([item]).map_err(|e| e.to_string())
}

pub fn purge_one(item: Item) -> Result<(), String> {
    ::trash::os_limited::purge_all([item]).map_err(|e| e.to_string())
}

pub const CHANGED: &str = "Trash changed. Refresh and confirm again.";

pub fn empty(snapshot: Vec<Item>) -> Result<(), String> {
    let current = list()?;
    if !same_items(&snapshot, &current) {
        return Err(CHANGED.into());
    }
    ::trash::os_limited::purge_all(snapshot).map_err(|e| e.to_string())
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
}
