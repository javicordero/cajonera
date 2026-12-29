//! Freedesktop theme icons for file entries (design §6.2: theme first,
//! bundled glyph as fallback).
//!
//! The core metadata pass stores the first icon-name candidate in
//! `FileEntry.icon`; this module walks the full candidate chain
//! (exact MIME name, package/family, extension map), resolves the first
//! name the active theme provides, and rasterizes it once per
//! name+size into a process-wide pixel cache. PNG theme icons decode
//! directly; SVG and other raster formats go through the core thumbnail
//! pipeline (hostile-input limits included), never the UI thread's own
//! decoders. Any failure returns `None` and the file views draw the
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
pub fn themed_icon(entry: &FileEntry, size: f32) -> Option<Pixels> {
    #[cfg(unix)]
    {
        imp::themed_icon(entry, size)
    }
    #[cfg(not(unix))]
    {
        let _ = (entry, size);
        None
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::LazyLock;

    use cajonera_core::desktop::{active_icon_theme, icon_name_candidates, resolve_icon};
    use cajonera_core::thumb::{DecodeLimits, ThumbClass, render_thumbnail};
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

    pub fn themed_icon(entry: &FileEntry, size: f32) -> Option<Pixels> {
        let size = size_bucket(size);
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
        push(entry.icon.clone());
        let extension = entry.path.extension().and_then(|e| e.to_str());
        for name in icon_name_candidates(entry.mime.as_ref().map(|m| m.mime.as_str()), extension) {
            push(name);
        }
        names
    }

    /// Logical sizes the views ask for (20 rows, 48–128 grid), clamped to
    /// the raster range of design §6.5. The lookup runs at scale 1: theme
    /// SVGs rasterize at the 128 px class and stay sharp when scaled.
    fn size_bucket(size: f32) -> u16 {
        if !size.is_finite() {
            return 20;
        }
        (size.round() as u16).clamp(16, 256)
    }

    /// Rasterize one resolved theme icon file to pixels at `size`.
    fn rasterize(path: &Path, size: u16) -> Option<Pixels> {
        let is_png = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let bytes = if is_png {
            std::fs::read(path).ok()?
        } else {
            // SVG and any other raster the theme ships: reuse the thumbnail
            // pipeline (sniffing, limits, resvg for SVG, PNG output).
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
    fn cached_icon_count() -> usize {
        CACHE.lock().hits.len()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use cajonera_core::{EntryKind, MetaState, MimeInfo, MimeSource};
        use std::path::PathBuf;

        fn entry(icon: &str, mime: Option<&str>, name: &str) -> FileEntry {
            FileEntry {
                readonly: false,
                id: 1,
                path: PathBuf::from(name),
                name: name.into(),
                kind: EntryKind::File,
                hidden: false,
                size: Some(1),
                modified: None,
                mime: mime.map(|m| MimeInfo {
                    mime: m.to_owned(),
                    source: MimeSource::Extension,
                }),
                icon: icon.to_owned(),
                meta: MetaState::Ready,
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
            let first = themed_icon(&entry, 20.0).expect("svg icon rasterizes");
            assert_eq!(first.size(), (10, 10));
            let cached = cached_icon_count();
            let second = themed_icon(&entry, 20.0).expect("cache hit");
            assert_eq!(second.size(), first.size());
            assert_eq!(
                cached_icon_count(),
                cached,
                "second call must not re-decode"
            );
            // A different size bucket is a different cache entry.
            let _ = themed_icon(&entry, 48.0);
            assert_eq!(cached_icon_count(), cached + 1);
        }

        #[test]
        fn unknown_and_symlink_entries_have_no_theme_icon() {
            let unknown = entry("", Some("application/octet-stream"), "blob.zzqunknown");
            assert!(themed_icon(&unknown, 20.0).is_none());
            let bare = entry("", None, "README");
            assert!(themed_icon(&bare, 20.0).is_none());
            // Symlinks keep the placeholder glyph plus the link badge.
            let link = entry("", Some("inode/symlink"), "link.txt");
            assert!(themed_icon(&link, 20.0).is_none());
        }

        #[test]
        fn size_bucket_clamps_to_the_design_range() {
            assert_eq!(size_bucket(0.0), 16);
            assert_eq!(size_bucket(20.0), 20);
            assert_eq!(size_bucket(48.4), 48);
            assert_eq!(size_bucket(10_000.0), 256);
            assert_eq!(size_bucket(f32::NAN), 20);
        }
    }
}
