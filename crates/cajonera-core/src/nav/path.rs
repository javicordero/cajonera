//! Path helpers for navigation: lexical normalization, home expansion, breadcrumbs and
//! nearest-existing-ancestor resolution.
//!
//! Everything here is pure except the `is_dir` probes in [`nearest_existing_dir`]. No
//! symlink is ever resolved: canonicalization belongs to the listing layer.

use std::path::{Component, Path, PathBuf};

/// Lexically normalizes `path` and makes it absolute when it is relative.
///
/// `.` components are dropped, `..` pops the previous component (never past the root) and
/// duplicate separators disappear. Relative paths are resolved against the current
/// directory without touching the filesystem.
pub fn normalize_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    };

    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(name) => normalized.push(name),
        }
    }
    normalized
}

/// True when both paths point to the same location after lexical normalization.
pub fn same_location(a: &Path, b: &Path) -> bool {
    normalize_path(a) == normalize_path(b)
}

/// True when `parent` is a strict ancestor of `child` (component-wise, no string prefix
/// false positives such as `/a` vs `/ab`).
pub fn is_parent_of(parent: &Path, child: &Path) -> bool {
    let parent = normalize_path(parent);
    let child = normalize_path(child);
    parent != child && child.starts_with(&parent)
}

/// Nearest ancestor of `path` that exists and is a directory.
///
/// If `path` itself is a directory it is returned unchanged. A file path resolves to its
/// parent directory. Returns `None` only when nothing up to the filesystem root exists.
pub fn nearest_existing_dir(path: &Path) -> Option<PathBuf> {
    normalize_path(path)
        .ancestors()
        .find(|candidate| candidate.is_dir())
        .map(Path::to_path_buf)
}

/// Expands a leading `~` using the provided home directory. `~user` is left untouched.
///
/// The UI decides where home comes from; core never guesses it.
pub fn expand_home(path: &Path, home: &Path) -> PathBuf {
    if path == Path::new("~") {
        return home.to_path_buf();
    }
    match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// Human-readable path with the home directory collapsed to `~` when it is a prefix.
pub fn display_path(path: &Path, home: Option<&Path>) -> String {
    let path = normalize_path(path);
    if let Some(home) = home.map(normalize_path) {
        if path == home {
            return "~".to_owned();
        }
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
        }
    }
    path.display().to_string()
}

/// One clickable breadcrumb: display label plus the absolute path it navigates to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Breadcrumb {
    pub label: String,
    pub path: PathBuf,
}

/// Splits `path` into breadcrumb segments.
///
/// When `home` is a prefix of the path, everything from the home directory down is
/// collapsed into a single `~` segment; otherwise the filesystem root is the first segment.
pub fn breadcrumbs(path: &Path, home: Option<&Path>) -> Vec<Breadcrumb> {
    let path = normalize_path(path);
    let mut segments: Vec<Breadcrumb> = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => {
                current.push(Component::RootDir.as_os_str());
                segments.push(Breadcrumb {
                    label: current.display().to_string(),
                    path: current.clone(),
                });
            }
            Component::CurDir => {}
            Component::ParentDir => {
                current.pop();
            }
            Component::Normal(name) => {
                current.push(name);
                segments.push(Breadcrumb {
                    label: name.to_string_lossy().into_owned(),
                    path: current.clone(),
                });
            }
        }
    }

    if let Some(home) = home.map(normalize_path)
        && let Some(index) = segments.iter().position(|segment| segment.path == home)
    {
        let rest = segments.split_off(index + 1);
        segments.clear();
        segments.push(Breadcrumb {
            label: "~".to_owned(),
            path: home,
        });
        segments.extend(rest);
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn normalization_collapses_dot_segments() {
        let tmp = tempfile::tempdir().unwrap();
        let messy = tmp
            .path()
            .join("a")
            .join("..")
            .join("a")
            .join(".")
            .join("b");
        assert_eq!(normalize_path(&messy), tmp.path().join("a").join("b"));
        assert!(normalize_path(&messy).is_absolute());
    }

    #[test]
    fn same_location_ignores_lexical_noise() {
        let tmp = tempfile::tempdir().unwrap();
        let messy = tmp.path().join("a").join("..").join("b");
        assert!(same_location(&messy, &tmp.path().join("b")));
        assert!(!same_location(&tmp.path().join("b"), &tmp.path().join("c")));
    }

    #[test]
    fn parent_detection_is_component_wise() {
        let tmp = tempfile::tempdir().unwrap();
        let child = tmp.path().join("child");
        assert!(is_parent_of(tmp.path(), &child));
        assert!(!is_parent_of(tmp.path(), tmp.path()));
        assert!(!is_parent_of(&child, tmp.path()));
        // `/a` must not be considered the parent of `/ab`.
        assert!(!is_parent_of(&tmp.path().join("a"), &tmp.path().join("ab")));
    }

    #[test]
    fn nearest_existing_dir_walks_up() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("ghost").join("deeper");
        assert_eq!(
            nearest_existing_dir(&missing),
            Some(tmp.path().to_path_buf())
        );

        let file = tmp.path().join("file.txt");
        fs::write(&file, b"x").unwrap();
        assert_eq!(nearest_existing_dir(&file), Some(tmp.path().to_path_buf()));
    }

    #[test]
    fn home_expansion_only_touches_leading_tilde() {
        let home = Path::new("/home/user");
        assert_eq!(expand_home(Path::new("~/docs"), home), home.join("docs"));
        assert_eq!(expand_home(Path::new("~"), home), home.to_path_buf());
        assert_eq!(
            expand_home(Path::new("~other"), home),
            PathBuf::from("~other")
        );
        assert_eq!(
            expand_home(Path::new("relative"), home),
            PathBuf::from("relative")
        );
    }

    #[test]
    fn breadcrumbs_collapse_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let deep = home.join("a").join("b");
        let crumbs = breadcrumbs(&deep, Some(home));
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0].label, "~");
        assert_eq!(crumbs[0].path, home);
        assert_eq!(crumbs[1].label, "a");
        assert_eq!(crumbs[2].label, "b");
        assert_eq!(crumbs[2].path, deep);
    }

    #[test]
    fn breadcrumbs_keep_root_without_home() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("x").join("y");
        let crumbs = breadcrumbs(&deep, None);
        assert_eq!(crumbs.last().unwrap().path, deep);
        #[cfg(unix)]
        assert_eq!(crumbs.first().unwrap().label, "/");
        #[cfg(windows)]
        assert!(crumbs.first().unwrap().label.ends_with('\\'));
    }

    #[test]
    fn display_path_shortens_home() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("docs");
        let shown = display_path(&deep, Some(tmp.path()));
        assert!(shown.starts_with('~'));
        assert!(shown.ends_with("docs"));
        assert_eq!(display_path(tmp.path(), Some(tmp.path())), "~");
    }
}
