//! Icon-theme lookup with hicolor fallback and a small process-wide cache.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use freedesktop_icons::lookup;
use parking_lot::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct IconKey {
    name: String,
    theme: Option<String>,
    size: u16,
    scale: u16,
}

/// Soft cap on cached lookups (hits and misses); the cache is cleared beyond it so
/// a directory full of exotic MIME icons cannot grow it without bound.
const CACHE_CAP: usize = 1024;

static CACHE: LazyLock<Mutex<HashMap<IconKey, Option<PathBuf>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Resolve an icon name to a file path.
///
/// The active theme is tried first (Breeze on Plasma), then the default
/// hicolor/pixmaps fallback. Results, including misses, are cached per
/// name/theme/size/scale. Returns `None` when the icon is not installed anywhere.
pub fn resolve_icon(name: &str, theme: Option<&str>, size: u16, scale: u16) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    // The spec allows an absolute path instead of a themed icon name.
    let direct = Path::new(name);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    let key = IconKey {
        name: name.to_owned(),
        theme: theme.map(str::to_owned),
        size,
        scale,
    };
    if let Some(hit) = CACHE.lock().get(&key) {
        return hit.clone();
    }

    let found = theme
        .and_then(|theme| {
            lookup(name)
                .with_theme(theme)
                .with_size(size)
                .with_scale(scale)
                .find()
        })
        .or_else(|| lookup(name).with_size(size).with_scale(scale).find());

    let mut cache = CACHE.lock();
    if cache.len() >= CACHE_CAP {
        cache.clear();
    }
    cache.insert(key, found.clone());
    found
}

/// Drop cached icon lookups (e.g. after the user changes the icon theme).
pub fn clear_icon_cache() {
    CACHE.lock().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_icon_paths_are_used_directly() {
        let dir = tempfile::tempdir().unwrap();
        let icon = dir.path().join("app.png");
        std::fs::write(&icon, b"png").unwrap();
        assert_eq!(
            resolve_icon(icon.to_str().unwrap(), None, 48, 1),
            Some(icon)
        );
        let missing = dir.path().join("missing.png");
        assert_eq!(resolve_icon(missing.to_str().unwrap(), None, 48, 1), None);
    }

    #[test]
    fn empty_names_resolve_to_nothing() {
        assert_eq!(resolve_icon("", None, 48, 1), None);
    }
}
