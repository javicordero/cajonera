//! The user's pinned sidebar folders (`[favorites]` in `config.toml`).
//!
//! Cajonera keeps its own list: absolute folder paths in insertion order,
//! deduplicated by a safely resolved local path where possible and by lexical
//! normalization otherwise. Network and automount paths are never opened just
//! to compare favorites.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// `[favorites]`: the folders pinned to the top of the sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Favorites {
    /// Absolute folder paths in insertion order; duplicates are not stored.
    pub paths: Vec<PathBuf>,
}

impl Favorites {
    /// Build a list from `paths`, dropping relative entries and duplicates.
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut favorites = Self::default();
        for path in paths {
            if let Some(normalized) = normalize_absolute(&path)
                && !favorites.contains(&normalized)
            {
                favorites.paths.push(normalized);
            }
        }
        favorites
    }

    /// The pinned paths in insertion order.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Whether `path` is pinned, resolving safe local paths when possible.
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.iter().any(|pinned| same_path(pinned, path))
    }

    /// Pin `path`; returns whether the list changed.
    ///
    /// Only absolute paths are stored. A path that exists must be a folder;
    /// a path that cannot be read yet is still accepted so a favorite can be
    /// recorded ahead of its mount (the sidebar reports the failure later).
    pub fn add(&mut self, path: &Path) -> bool {
        let Some(normalized) = normalize_absolute(path) else {
            return false;
        };
        if let Some(local) = safe_dedup_key(&normalized)
            && let Ok(metadata) = fs::metadata(local)
            && !metadata.is_dir()
        {
            return false;
        }
        if self.contains(&normalized) {
            return false;
        }
        self.paths.push(normalized);
        true
    }

    /// Unpin `path` (by safely resolved or normalized equality).
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.paths.len();
        self.paths.retain(|pinned| !same_path(pinned, path));
        self.paths.len() != before
    }

    /// Unpin when pinned, otherwise pin; returns whether the list changed.
    pub fn toggle(&mut self, path: &Path) -> bool {
        if self.contains(path) {
            self.remove(path)
        } else {
            self.add(path)
        }
    }
}

/// Lexically normalize an absolute path: drop `.` components and resolve
/// `..` against the preceding normal component without touching the disk.
/// Relative paths return `None`.
pub fn normalize_absolute(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(name) => normalized.push(name),
        }
    }
    Some(normalized)
}

/// Compare lexically first, then resolve local symlinks without entering an
/// unknown, network or automount filesystem.
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || normalize_absolute(left)
            .zip(normalize_absolute(right))
            .is_some_and(|(a, b)| a == b)
        || safe_dedup_key(left)
            .zip(safe_dedup_key(right))
            .is_some_and(|(a, b)| a == b)
}

pub(crate) fn safe_dedup_key(path: &Path) -> Option<PathBuf> {
    safe_dedup_key_with(path, crate::mounts::is_local_filesystem)
}

fn safe_dedup_key_with(path: &Path, mut is_safe: impl FnMut(&Path) -> bool) -> Option<PathBuf> {
    let mut path = normalize_absolute(path)?;
    for _ in 0..32 {
        let mut current = PathBuf::new();
        let mut redirected = None;
        for component in path.components() {
            current.push(component.as_os_str());
            // A Windows drive prefix is not absolute until its root follows.
            if !current.is_absolute() {
                continue;
            }
            if !is_safe(&current) {
                return None;
            }
            let metadata = fs::symlink_metadata(&current).ok()?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                // Junctions and other reparse points can redirect to a share.
                if metadata.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
            if metadata.file_type().is_symlink() {
                let target = fs::read_link(&current).ok()?;
                let mut next = if target.is_absolute() {
                    target
                } else {
                    current.parent()?.join(target)
                };
                next.push(path.strip_prefix(&current).ok()?);
                redirected = Some(normalize_absolute(&next)?);
                break;
            }
        }
        match redirected {
            Some(next) => path = next,
            None => return Some(path),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute_base() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\tmp")
        } else {
            PathBuf::from("/tmp")
        }
    }

    #[test]
    fn add_remove_and_insertion_order() {
        let base = absolute_base();
        let a = base.join("cajonera-fav-a");
        let b = base.join("cajonera-fav-b");
        let mut favorites = Favorites::default();
        assert!(favorites.add(&a));
        assert!(favorites.add(&b));
        assert!(!favorites.add(&a));
        assert_eq!(favorites.paths(), [a.clone(), b.clone()]);
        assert!(favorites.contains(&b));
        assert!(favorites.remove(&a));
        assert!(!favorites.remove(&a));
        assert_eq!(favorites.paths(), [b]);
    }

    #[test]
    fn lexical_dedup_resolves_dot_components_without_the_disk() {
        let base = absolute_base();
        let raw = base.join("cajonera-fav").join("..").join("fav-b");
        let normalized = base.join("fav-b");
        let lookalike = base.join(".").join("fav-b");
        let mut favorites = Favorites::default();
        assert!(favorites.add(&raw));
        assert_eq!(favorites.paths(), std::slice::from_ref(&normalized));
        assert!(!favorites.add(&lookalike));
        assert!(favorites.contains(&normalized));
    }

    #[test]
    fn relative_paths_are_never_stored() {
        let base = absolute_base();
        let absolute = base.join("abs");
        let mut favorites = Favorites::default();
        assert!(!favorites.add(Path::new("relative/folder")));
        assert!(!favorites.toggle(Path::new("relative/folder")));
        assert!(favorites.paths().is_empty());
        let built = Favorites::from_paths([PathBuf::from("rel"), absolute.clone()]);
        assert_eq!(built.paths(), [absolute]);
    }

    #[test]
    fn existing_files_cannot_be_pinned_but_folders_can() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.txt");
        fs::write(&file, b"x").unwrap();
        let mut favorites = Favorites::default();
        assert!(!favorites.add(&file));
        assert!(!favorites.toggle(&file));
        assert!(favorites.add(dir.path()));
        // The lexical path is stored, not the canonical one, so a pinned
        // symlink keeps its own name as the sidebar label source.
        assert_eq!(
            favorites.paths()[0],
            normalize_absolute(dir.path()).unwrap()
        );
        assert!(favorites.toggle(dir.path()));
        assert!(favorites.paths().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn resolving_a_favorite_stops_before_a_network_symlink_target() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("share");
        std::os::unix::fs::symlink("/unavailable-nas", &link).unwrap();
        let mut visited_target = false;
        let result = safe_dedup_key_with(&link, |path| {
            if path == Path::new("/unavailable-nas") {
                visited_target = true;
                false
            } else {
                true
            }
        });
        assert_eq!(result, None);
        assert!(visited_target);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_and_target_are_the_same_favorite() {
        let dir = tempfile::tempdir().unwrap();
        if !crate::mounts::is_local_filesystem(dir.path()) {
            return;
        }
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let mut favorites = Favorites::default();
        assert!(favorites.add(dir.path()));
        assert!(favorites.contains(&link));
        assert!(!favorites.add(&link));
        assert!(favorites.remove(&link));
        assert!(favorites.paths().is_empty());
    }
}
