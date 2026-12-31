//! What one operation really changed on disk, item by item.
//!
//! The engine writes a [`ChangeLog`] while it works, at the point where each entry reached
//! its final name. Undo reads only this log: the request says what was asked for, not which
//! name "Keep both" picked, what was skipped, or how far a cancelled job got.

use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::fsops::kind_of;
use crate::model::EntryKind;

use super::trash_bin::TrashToken;

/// Items one step may hold. A merge can touch one item per file, so the log is bounded; past
/// this the step is kept in the history but reported as too large to undo.
pub(crate) const MAX_STEP_ITEMS: usize = 50_000;

/// One reversible change.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// Renamed or moved.
    Moved { from: PathBuf, to: PathBuf },
    /// Created: a copy, a duplicate, a new file or a new folder (with everything in it).
    Created { path: PathBuf },
    /// Moved to the Trash.
    Trashed { path: PathBuf },
    /// A folder that was removed because a merge moved everything out of it.
    FolderRemoved {
        path: PathBuf,
        permissions: Option<fs::Permissions>,
    },
}

/// How to recognise the entry a change left behind.
#[derive(Clone, Debug)]
pub(crate) enum Witness {
    /// On disk; it must still be the same item, but its content may have been edited.
    Item(Option<Stamp>),
    /// On disk; it must be exactly as the operation left it.
    Unmodified(Option<u64>),
    /// In the Trash. `None` when the Trash did not list it.
    Bin(Option<TrashToken>),
    /// Nothing to compare.
    Nothing,
}

#[derive(Clone, Debug)]
pub(crate) struct ChangeItem {
    pub change: Change,
    pub witness: Witness,
}

impl ChangeItem {
    /// The path the user knows this item by.
    pub fn path(&self) -> &Path {
        match &self.change {
            Change::Moved { from, .. } => from,
            Change::Created { path }
            | Change::Trashed { path }
            | Change::FolderRemoved { path, .. } => path,
        }
    }

    /// Every path this item appeared at or vanished from.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        let to = match &self.change {
            Change::Moved { to, .. } => Some(to.as_path()),
            _ => None,
        };
        std::iter::once(self.path()).chain(to)
    }

    pub fn is_folder_removal(&self) -> bool {
        matches!(self.change, Change::FolderRemoved { .. })
    }
}

/// Something the operation did that cannot be taken back.
#[derive(Clone, Debug)]
pub(crate) enum Fixed {
    /// A copy replaced the entry that was here. The old content is gone, so the copy stays:
    /// removing it would leave nothing where the user had something.
    Replaced(PathBuf),
    /// A move across disks finished its copy but could not remove all of the source folder.
    SourceLeft(PathBuf),
}

/// Written by the engine while one operation runs.
#[derive(Clone, Debug, Default)]
pub struct ChangeLog {
    pub(crate) items: Vec<ChangeItem>,
    pub(crate) fixed: Vec<Fixed>,
    /// Entries a move or a rename replaced: the item itself can go back, they cannot.
    pub(crate) overwritten: usize,
    pub(crate) too_large: bool,
    /// Depth inside a tree whose root is recorded (or staged), where children are implied.
    nested: u32,
}

impl ChangeLog {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.fixed.is_empty() && !self.too_large
    }

    pub(crate) fn enter(&mut self) {
        self.nested += 1;
    }

    pub(crate) fn leave(&mut self) {
        self.nested = self.nested.saturating_sub(1);
    }

    fn push(&mut self, change: Change, witness: impl FnOnce() -> Witness) {
        if self.nested > 0 || self.too_large {
            return;
        }
        if self.items.len() + self.fixed.len() >= MAX_STEP_ITEMS {
            // Undoing only the first part would look like a complete undo.
            self.items = Vec::new();
            self.fixed = Vec::new();
            self.too_large = true;
            return;
        }
        let witness = witness();
        self.items.push(ChangeItem { change, witness });
    }

    /// A file or link that did not exist before, already complete.
    pub(crate) fn created(&mut self, path: &Path) {
        self.push(
            Change::Created {
                path: path.to_path_buf(),
            },
            || Witness::Unmodified(digest(path)),
        );
    }

    /// A folder that did not exist before and is about to be filled. Recorded now, so a job
    /// that stops half way still knows about it. Close it with [`Self::folder_filled`].
    pub(crate) fn folder_created(&mut self, path: &Path) {
        self.push(
            Change::Created {
                path: path.to_path_buf(),
            },
            || Witness::Unmodified(None),
        );
        self.enter();
    }

    pub(crate) fn folder_filled(&mut self, path: &Path) {
        self.leave();
        if self.nested > 0 {
            return;
        }
        if let Some(item) = self.items.last_mut()
            && matches!(&item.change, Change::Created { path: created } if created == path)
        {
            item.witness = Witness::Unmodified(digest(path));
        }
    }

    pub(crate) fn replaced_by_copy(&mut self, path: &Path) {
        if self.nested == 0 && !self.too_large {
            self.fixed.push(Fixed::Replaced(path.to_path_buf()));
        }
    }

    pub(crate) fn moved(&mut self, from: &Path, to: &Path, overwrote: bool) {
        if self.nested == 0 && overwrote {
            self.overwritten += 1;
        }
        self.push(
            Change::Moved {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            },
            || Witness::Item(Stamp::of(to)),
        );
    }

    #[cfg(windows)]
    pub(crate) fn moved_with_stamp(
        &mut self,
        from: &Path,
        to: &Path,
        stamp: Option<Stamp>,
        overwrote: bool,
    ) {
        if self.nested == 0 && overwrote {
            self.overwritten += 1;
        }
        self.push(
            Change::Moved {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            },
            || Witness::Item(stamp),
        );
    }

    /// One rename of a batch. A batch is recorded once it is over, when an entry that passed
    /// through a temporary name is already `at` its last one.
    pub(crate) fn stepped(&mut self, from: &Path, to: &Path, at: &Path) {
        self.push(
            Change::Moved {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            },
            || Witness::Item(Stamp::of(at)),
        );
    }

    /// A move across disks whose source could not be removed afterwards. The caller says
    /// whether it was a folder: its disk may be gone.
    pub(crate) fn source_left(&mut self, folder: bool, target: &Path, overwrote: bool) {
        if overwrote {
            self.replaced_by_copy(target);
        } else if folder {
            // Part of the folder may exist only at the target now.
            if self.nested == 0 && !self.too_large {
                self.fixed.push(Fixed::SourceLeft(target.to_path_buf()));
            }
        } else {
            // The source is whole: in effect this was a copy.
            self.created(target);
        }
    }

    pub(crate) fn trashed(&mut self, path: &Path, token: Option<TrashToken>) {
        self.push(
            Change::Trashed {
                path: path.to_path_buf(),
            },
            || Witness::Bin(token),
        );
    }

    pub(crate) fn folder_removed(&mut self, path: &Path, permissions: Option<fs::Permissions>) {
        self.push(
            Change::FolderRemoved {
                path: path.to_path_buf(),
                permissions,
            },
            || Witness::Nothing,
        );
    }
}

/// Where every item started and ended, with intermediate names removed: `a -> tmp -> b` is
/// one move from `a` to `b`. Created and trashed items have no second path.
pub(crate) fn net_paths(items: &[ChangeItem]) -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut net: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut at: HashMap<PathBuf, usize> = HashMap::new();
    for item in items {
        match &item.change {
            Change::Moved { from, to } => {
                let index = at.remove(from).unwrap_or_else(|| {
                    net.push((from.clone(), None));
                    net.len() - 1
                });
                net[index].1 = Some(to.clone());
                at.insert(to.clone(), index);
            }
            Change::Created { path } | Change::Trashed { path } => net.push((path.clone(), None)),
            Change::FolderRemoved { .. } => {}
        }
    }
    net
}

/// The folders among `items` that were renamed or moved, as `(from, to)`.
pub(crate) fn moved_folders(items: &[ChangeItem]) -> Vec<(PathBuf, PathBuf)> {
    moved(items, true)
}

/// Everything but folders among `items` that was renamed or moved, as `(from, to)`.
pub(crate) fn moved_files(items: &[ChangeItem]) -> Vec<(PathBuf, PathBuf)> {
    moved(items, false)
}

fn moved(items: &[ChangeItem], folders: bool) -> Vec<(PathBuf, PathBuf)> {
    let moved: Vec<ChangeItem> = items
        .iter()
        .filter(|item| {
            matches!(&item.change, Change::Moved { .. })
                && matches!(&item.witness, Witness::Item(Some(stamp)) if stamp.kind.is_dir() == folders)
        })
        .cloned()
        .collect();
    net_paths(&moved)
        .into_iter()
        .filter_map(|(from, to)| Some((from, to?)))
        .collect()
}

/// Identity of an entry, independent of its name and content.
#[derive(Clone, Debug)]
pub(crate) struct Stamp {
    kind: EntryKind,
    id: Option<file_id::FileId>,
    created: Option<SystemTime>,
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    #[cfg(windows)]
    pub fn from_listing(kind: EntryKind, len: u64, modified: Option<SystemTime>) -> Self {
        Self {
            kind,
            id: None,
            created: None,
            len,
            modified,
        }
    }

    pub fn of(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        let kind = kind_of(&meta);
        Some(Self {
            kind,
            // The id of a link would be the id of what it points at.
            id: (kind != EntryKind::Symlink)
                .then(|| file_id::get_file_id(path).ok())
                .flatten(),
            created: meta.created().ok(),
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }

    /// Whether both describe the same item. The creation time is compared too because Linux
    /// filesystems reuse an inode number at once. Filesystems without stable ids (FAT on
    /// Linux) are recognised by size and time instead.
    pub fn same_item(&self, other: &Self) -> bool {
        if self.kind != other.kind {
            return false;
        }
        let same_id = self.id.is_some() && self.id == other.id && self.created == other.created;
        let same_look =
            self.modified.is_some() && self.modified == other.modified && self.len == other.len;
        same_id || same_look
    }
}

/// Fingerprint of an entry and everything below it: names, kinds, sizes and file times.
/// Contents are not read and links are not followed. `None` when `path` is not there.
pub(crate) fn digest(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok()?;
    let mut total = 0u64;
    let mut pending = vec![path.to_path_buf()];
    while let Some(current) = pending.pop() {
        let mut hasher = DefaultHasher::new();
        current
            .strip_prefix(path)
            .unwrap_or(&current)
            .hash(&mut hasher);
        // `symlink_metadata`, not the directory entry: Windows updates the size and time kept
        // in the directory late.
        match fs::symlink_metadata(&current) {
            Ok(meta) => match kind_of(&meta) {
                EntryKind::Dir => {
                    // A folder's own time is left out; its entries say what changed.
                    1u8.hash(&mut hasher);
                    match fs::read_dir(&current) {
                        Ok(entries) => pending.extend(entries.flatten().map(|entry| entry.path())),
                        Err(_) => 2u8.hash(&mut hasher),
                    }
                }
                EntryKind::Symlink => {
                    3u8.hash(&mut hasher);
                    fs::read_link(&current).ok().hash(&mut hasher);
                }
                _ => {
                    4u8.hash(&mut hasher);
                    meta.len().hash(&mut hasher);
                    meta.modified().ok().hash(&mut hasher);
                }
            },
            Err(_) => 5u8.hash(&mut hasher),
        }
        // Order independent: read_dir promises no order.
        total = total.wrapping_add(hasher.finish());
    }
    Some(total)
}
