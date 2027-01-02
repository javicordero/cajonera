//! Freedesktop theme icons for file entries (design Â§6.2: theme first,
//! bundled glyph as fallback).
//!
//! The core metadata pass stores the first icon-name candidate in
//! `FileEntry.icon`; this module walks the full candidate chain
//! (exact MIME name, package/family, extension map), resolves the first
//! name the active theme provides, and rasterizes it once per
//! name+size into a process-wide pixel cache. PNG theme icons decode
//! directly. Core renders SVGs to straight RGBA and handles other formats
//! through the thumbnail pipeline. Any failure returns `None` and the file views draw the
//! bundled file-type icon (`views::files::type_icons`).
//!
//! First decode of each distinct icon happens on the view thread: the
//! distinct count is bounded by the file types on screen, and repeats
//! are cache hits. The active theme is detected once per process in the
//! core, so changing the icon theme needs an app restart.

use cajonera_core::FileEntry;
use rune::Pixels;

/// Themed icon pixels for `entry` at logical `size`, already rasterized.
/// `None` when the theme has no candidate icon (or off Unix): the caller
/// draws its bundled glyph instead.
pub fn themed_icon(
    entry: &FileEntry,
    size: f32,
    window: Option<&rune::WindowHandle>,
) -> Option<Pixels> {
    #[cfg(unix)]
    {
        let scale = window.and_then(rune::WindowHandle::scale).unwrap_or(1.0);
        imp::themed_icon(entry, physical_size(size, scale as f32))
    }
    #[cfg(not(unix))]
    {
        let _ = (entry, size, window);
        None
    }
}

/// Round once after DPI scaling for both lookup and pixel caching.
#[cfg(any(unix, test))]
fn physical_size(size: f32, scale: f32) -> u16 {
    let size = if size.is_finite() { size } else { 20.0 };
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    ((size * scale).round() as u16).clamp(16, 512)
}

#[test]
fn physical_sizes_round_after_scaling_and_stay_bounded() {
    assert_eq!(physical_size(20.0, 1.5), 30);
    assert_eq!(physical_size(20.4, 2.0), 41);
    assert_eq!(physical_size(128.0, 3.0), 384);
    assert_eq!(physical_size(0.0, 1.0), 16);
    assert_eq!(physical_size(10_000.0, 1.0), 512);
    assert_eq!(physical_size(f32::NAN, 1.0), 20);
    assert_eq!(physical_size(48.0, f32::NAN), 48);
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::LazyLock;

    use cajonera_core::desktop::{active_icon_theme, icon_name_candidates, resolve_icon};
    use cajonera_core::thumb::{DecodeLimits, ThumbClass, rasterize_theme_svg, render_thumbnail};
    use parking_lot::Mutex;

    /// Soft cap on cached icons; the cache is cleared beyond it, mirroring
    /// the path cache in the core resolver.
    const CACHE_CAP: usize = 256;

    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    struct IconKey {
        name: String,
        size: u16,
    }

    #[derive(Default)]
    struct PixelCache {
        hits: HashMap<IconKey, Pixels>,
        misses: HashSet<IconKey>,
    }

    static CACHE: LazyLock<Mutex<PixelCache>> = LazyLock::new(|| Mutex::new(PixelCache::default()));

    pub fn themed_icon(entry: &FileEntry, size: u16) -> Option<Pixels> {
        let theme = active_icon_theme();
        for name in candidates(entry) {
            let key = IconKey {
                name: name.clone(),
                size,
            };
            {
                let cache = CACHE.lock();
                if let Some(pixels) = cache.hits.get(&key) {
                    return Some(pixels.clone());
                }
                if cache.misses.contains(&key) {
                    continue;
                }
            }
            let pixels = resolve_icon(&name, theme.as_deref(), size, 1)
                .and_then(|path| rasterize(&path, size));
            let mut cache = CACHE.lock();
            if cache.hits.len() >= CACHE_CAP {
                cache.hits.clear();
                cache.misses.clear();
            }
            match &pixels {
                Some(pixels) => {
                    cache.misses.remove(&key);
                    cache.hits.insert(key, pixels.clone());
                }
                None => {
                    cache.hits.remove(&key);
                    cache.misses.insert(key);
                }
            }
            if pixels.is_some() {
                return pixels;
            }
        }
        None
    }

    /// Candidate chain for an entry: the stored name first, then the core
    /// chain recomputed from MIME and extension (the stored name is the
    /// chain's head, kept for hosts that never recompute it).
    fn candidates(entry: &FileEntry) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut push = |name: String| {
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        };
        push(entry.icon.to_string());
        let extension = Path::new(entry.name()).extension().and_then(|e| e.to_str());
        for name in icon_name_candidates(entry.mime.as_ref().map(|m| m.mime.as_str()), extension) {
            push(name);
        }
        names
    }

    /// Rasterize one resolved theme icon file to pixels at `size`.
    fn rasterize(path: &Path, size: u16) -> Option<Pixels> {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz") {
            let (width, height, rgba) = rasterize_theme_svg(path, size)?;
            return Some(Pixels::from_rgba(width, height, rgba));
        }
        let bytes = if extension.eq_ignore_ascii_case("png") {
            std::fs::read(path).ok()?
        } else {
            // Any other raster the theme ships: reuse the thumbnail
            // pipeline (sniffing, limits, PNG output).
            let class = if size <= 128 {
                ThumbClass::Px128
            } else if size <= 256 {
                ThumbClass::Px256
            } else {
                ThumbClass::Px512
            };
            render_thumbnail(path, class, &DecodeLimits::default(), &|| false)
                .ok()?
                .bytes
        };
        let (width, height, rgba) = rune::image::png_rgba_bytes(&bytes)?;
        if width == 0 || height == 0 {
            return None;
        }
        Some(Pixels::from_rgba(width, height, rgba))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use cajonera_core::{EntryKind, MetaState, MimeInfo, MimeSource};

        fn entry(icon: &str, mime: Option<&str>, name: &str) -> FileEntry {
            FileEntry {
                readonly: false,
                id: 1,
                parent: None,
                name: std::ffi::OsStr::new(name).into(),
                kind: EntryKind::File,
                hidden: false,
                size: Some(1),
                modified: None,
                mime: mime.map(|m| MimeInfo {
                    mime: m.into(),
                    source: MimeSource::Extension,
                }),
                icon: icon.into(),
                meta: MetaState::Ready,
                extra: None,
            }
        }

        #[test]
        fn svg_theme_icon_rasterizes_and_caches_by_name_and_size() {
            let dir = tempfile::tempdir().unwrap();
            let svg = dir.path().join("doc-pdf.svg");
            std::fs::write(
                &svg,
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##,
            )
            .unwrap();
            // resolve_icon accepts absolute paths, so the fixture stands in
            // for a theme file without depending on the installed themes.
            let entry = entry(svg.to_str().unwrap(), Some("application/pdf"), "doc.pdf");
            let first = themed_icon(&entry, 20).expect("svg icon rasterizes");
            assert_eq!(first.size(), (20, 20));
            // A different size bucket is a different cache entry.
            assert_eq!(
                themed_icon(&entry, physical_size(20.0, 1.5))
                    .unwrap()
                    .size(),
                (30, 30)
            );
            // The same physical size must still hit after the source disappears.
            std::fs::remove_file(svg).unwrap();
            let cached = themed_icon(&entry, physical_size(16.0, 1.25)).unwrap();
            assert_eq!(cached.size(), first.size());
        }

        #[test]
        fn unknown_and_symlink_entries_have_no_theme_icon() {
            let unknown = entry("", Some("application/octet-stream"), "blob.zzqunknown");
            assert!(themed_icon(&unknown, 20).is_none());
            let bare = entry("", None, "README");
            assert!(themed_icon(&bare, 20).is_none());
            // Symlinks keep the placeholder glyph plus the link badge.
            let link = entry("", Some("inode/symlink"), "link.txt");
            assert!(themed_icon(&link, 20).is_none());
        }
    }
}
