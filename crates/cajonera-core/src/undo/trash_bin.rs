//! The Trash as undo needs it: discard an entry, find it again, bring that same one back.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::events::FsError;
use crate::fsops::TrashError;

/// One entry inside the Trash. Its id tells apart versions deleted from the same path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrashToken {
    pub id: OsString,
    pub name: OsString,
    pub original_parent: PathBuf,
    pub time_deleted: i64,
}

/// Trash operations behind a trait, so tests never touch the user's real Trash.
pub trait TrashBin {
    /// Move `path` to the Trash. Never deletes: a failure leaves the entry in place.
    fn discard(&mut self, path: &Path) -> Result<(), FsError>;
    /// The Trash entries of paths just discarded, in the same order.
    fn locate(&mut self, discarded: &[PathBuf]) -> Vec<Option<TrashToken>>;
    /// Whether the entry is still in the Trash.
    fn holds(&mut self, token: &TrashToken) -> bool;
    /// Bring one entry back to its original path. Fails when that path is taken.
    fn restore(&mut self, token: &TrashToken) -> Result<(), FsError>;
}

/// Deletion times have one-second resolution; ids older than this cannot be confused.
const RECENT_SECONDS: i64 = 10;

/// The desktop's Trash (freedesktop.org Trash or the Windows Recycle Bin).
#[derive(Default)]
pub struct SystemTrash {
    /// Entries located a moment ago, so deleting the same path twice within one second does
    /// not hand out the older entry again.
    recent: Vec<(i64, OsString)>,
    /// Tokens produced directly by the Windows fast Recycle Bin path so `locate` needs no
    /// Shell enumeration.
    #[cfg(windows)]
    known: HashMap<PathBuf, TrashToken>,
}

impl SystemTrash {
    /// The entry left the Trash, so its id may be used again at once.
    #[cfg(any(windows, target_os = "linux"))]
    fn forget(&mut self, token: &TrashToken) {
        self.recent.retain(|(_, id)| *id != token.id);
    }

    fn pick(&mut self, candidates: &[TrashToken]) -> Option<TrashToken> {
        let mut fresh = candidates.iter().filter(|token| {
            !self
                .recent
                .iter()
                .any(|(time, id)| *time == token.time_deleted && *id == token.id)
        });
        let mut best = fresh.next()?;
        let mut tied = false;
        for token in fresh {
            if token.time_deleted > best.time_deleted {
                best = token;
                tied = false;
            } else if token.time_deleted == best.time_deleted {
                tied = true;
            }
        }
        if tied {
            // Restoring the wrong version would be worse than refusing.
            return None;
        }
        let newest = best.time_deleted;
        self.recent
            .retain(|(time, _)| newest.saturating_sub(*time) <= RECENT_SECONDS);
        self.recent.push((best.time_deleted, best.id.clone()));
        Some(best.clone())
    }
}

/// The path the Trash records for `path`: the parent is resolved, the entry itself is not.
fn trash_key(path: &Path, parents: &mut HashMap<PathBuf, PathBuf>) -> PathBuf {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return path.to_path_buf();
    };
    let parent = parents
        .entry(parent.to_path_buf())
        .or_insert_with(|| parent.canonicalize().unwrap_or_else(|_| parent.into()));
    fold_case(&parent.join(name))
}

#[cfg(windows)]
fn fold_case(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let plain = if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{share}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    };
    PathBuf::from(plain.to_lowercase())
}

#[cfg(not(windows))]
fn fold_case(path: &Path) -> PathBuf {
    path.to_path_buf()
}

impl TrashBin for SystemTrash {
    fn discard(&mut self, path: &Path) -> Result<(), FsError> {
        #[cfg(windows)]
        if let Some(recycled) = cajonera_winshare::fast_recycle::try_recycle_fast(path) {
            let token = TrashToken {
                id: recycled.id,
                name: recycled.name,
                original_parent: recycled.original_parent,
                time_deleted: recycled.time_deleted,
            };
            self.known.insert(fold_case(path), token);
            return Ok(());
        }
        ::trash::delete(path).map_err(|source| {
            TrashError::Unavailable {
                path: path.to_path_buf(),
                source,
            }
            .into_fs_error()
        })
    }

    fn locate(&mut self, discarded: &[PathBuf]) -> Vec<Option<TrashToken>> {
        if discarded.is_empty() {
            return Vec::new();
        }
        #[cfg(windows)]
        {
            if !self.known.is_empty() {
                let mut resolved: Vec<Option<TrashToken>> = Vec::with_capacity(discarded.len());
                let mut all_found = true;
                for path in discarded {
                    if let Some(tok) = self.known.remove(&fold_case(path)) {
                        resolved.push(Some(tok));
                    } else {
                        resolved.push(None);
                        all_found = false;
                    }
                }
                if all_found {
                    return resolved;
                }
                let mut listed: HashMap<PathBuf, Vec<TrashToken>> = HashMap::new();
                for token in list() {
                    let key = fold_case(&token.original_parent.join(&token.name));
                    listed.entry(key).or_default().push(token);
                }
                let mut parents = HashMap::new();
                for (slot, path) in resolved.iter_mut().zip(discarded) {
                    if slot.is_none()
                        && let Some(candidates) = listed.get(&trash_key(path, &mut parents))
                    {
                        *slot = self.pick(candidates);
                    }
                }
                return resolved;
            }
        }
        let mut listed: HashMap<PathBuf, Vec<TrashToken>> = HashMap::new();
        for token in list() {
            let key = fold_case(&token.original_parent.join(&token.name));
            listed.entry(key).or_default().push(token);
        }
        let mut parents = HashMap::new();
        discarded
            .iter()
            .map(|path| {
                let candidates = listed.get(&trash_key(path, &mut parents))?;
                self.pick(candidates)
            })
            .collect()
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn holds(&mut self, token: &TrashToken) -> bool {
        ::trash::os_limited::metadata(&item(token)).is_ok()
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn holds(&mut self, _token: &TrashToken) -> bool {
        false
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn restore(&mut self, token: &TrashToken) -> Result<(), FsError> {
        let path = token.original_parent.join(&token.name);
        ::trash::os_limited::restore_all([item(token)]).map_err(|error| {
            TrashError::RestoreFailed {
                path,
                message: error.to_string(),
            }
            .into_fs_error()
        })?;
        self.forget(token);
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn restore(&mut self, _token: &TrashToken) -> Result<(), FsError> {
        Err(TrashError::RestoreUnavailable.into_fs_error())
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn item(token: &TrashToken) -> ::trash::TrashItem {
    ::trash::TrashItem {
        id: token.id.clone(),
        name: token.name.clone(),
        original_parent: token.original_parent.clone(),
        time_deleted: token.time_deleted,
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn list() -> Vec<TrashToken> {
    match ::trash::os_limited::list() {
        Ok(items) => items
            .into_iter()
            .map(|item| TrashToken {
                id: item.id,
                name: item.name,
                original_parent: item.original_parent,
                time_deleted: item.time_deleted,
            })
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "could not list the trash; these items cannot be restored by undo");
            Vec::new()
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn list() -> Vec<TrashToken> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(id: &str, time_deleted: i64) -> TrashToken {
        TrashToken {
            id: id.into(),
            name: "a.txt".into(),
            original_parent: "/home".into(),
            time_deleted,
        }
    }

    #[test]
    fn the_newest_version_of_a_path_is_picked() {
        let mut bin = SystemTrash::default();
        let picked = bin.pick(&[token("old", 5), token("new", 9), token("older", 1)]);
        assert_eq!(picked, Some(token("new", 9)));
    }

    #[test]
    fn two_deletions_in_one_second_are_told_apart_or_refused() {
        let mut bin = SystemTrash::default();
        assert_eq!(bin.pick(&[token("one", 7)]), Some(token("one", 7)));
        assert_eq!(
            bin.pick(&[token("one", 7), token("two", 7)]),
            Some(token("two", 7)),
            "the first one was already handed out"
        );
        let mut other = SystemTrash::default();
        assert_eq!(other.pick(&[token("one", 7), token("two", 7)]), None);
    }

    #[test]
    fn a_reused_trash_name_with_a_new_time_is_a_new_entry() {
        let mut bin = SystemTrash::default();
        bin.pick(&[token("a.trashinfo", 7)]);
        assert_eq!(
            bin.pick(&[token("a.trashinfo", 8)]),
            Some(token("a.trashinfo", 8))
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn an_entry_that_left_the_trash_frees_its_id_in_the_same_second() {
        let mut bin = SystemTrash::default();
        let first = bin.pick(&[token("a.trashinfo", 7)]).unwrap();
        bin.forget(&first);
        assert_eq!(bin.pick(&[token("a.trashinfo", 7)]), Some(first));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_match_without_prefix_or_case() {
        assert_eq!(
            fold_case(Path::new(r"\\?\C:\Users\Me\A.txt")),
            fold_case(Path::new(r"c:\users\me\a.TXT"))
        );
        assert_eq!(
            fold_case(Path::new(r"\\?\UNC\nas\Share\a")),
            fold_case(Path::new(r"\\NAS\share\A"))
        );
    }
}
