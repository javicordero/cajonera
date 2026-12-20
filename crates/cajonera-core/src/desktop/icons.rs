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

/// Freedesktop icon-name candidates for a MIME type (design §6.2), in order:
/// exact MIME name (`application/pdf` → `application-pdf`), archive package
/// name, MIME family (`text/*` → `text-x-generic`), then the extension map.
/// Callers resolve them in order against the active theme and fall back to
/// their own glyph when none resolves. Directories resolve to the theme
/// `folder` icon (§6.3); symlinks and unknown (`application/octet-stream`)
/// types get no candidate from the MIME itself, so the extension map — and
/// ultimately the caller's glyph — decides (§6.2 rule 4).
pub fn icon_name_candidates(mime: Option<&str>, extension: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let ext = extension.unwrap_or_default().to_ascii_lowercase();
    let mime = mime.unwrap_or_default().to_ascii_lowercase();
    match mime.as_str() {
        "inode/directory" => return vec!["folder".to_owned()],
        "inode/symlink" => return Vec::new(),
        _ => {}
    }
    if !mime.is_empty() && mime != "application/octet-stream" {
        push_unique(&mut names, mime.replace('/', "-"));
        if is_archive_mime(&mime) || is_archive_extension(&ext) {
            push_unique(&mut names, "package-x-generic");
        }
        if let Some(family) = family_icon_name(&mime) {
            push_unique(&mut names, family);
        }
    }
    if let Some(by_ext) = extension_icon_name(&ext) {
        push_unique(&mut names, by_ext);
    }
    names
}

fn push_unique(names: &mut Vec<String>, name: impl Into<String>) {
    let name = name.into();
    if !names.contains(&name) {
        names.push(name);
    }
}

fn is_archive_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-gzip"
            | "application/x-7z-compressed"
            | "application/x-bzip2"
            | "application/x-xz"
            | "application/vnd.rar"
    )
}

fn is_archive_extension(ext: &str) -> bool {
    matches!(
        ext,
        "zip" | "tar" | "tgz" | "gz" | "bz2" | "xz" | "7z" | "rar"
    )
}

/// `<top>-x-generic` family icon for a MIME type, when the top level has one.
fn family_icon_name(mime: &str) -> Option<String> {
    let top = mime.split('/').next()?;
    match top {
        "image" | "video" | "audio" | "text" | "application" | "font" => {
            Some(format!("{top}-x-generic"))
        }
        _ => None,
    }
}

/// Extension map (design §6.2 step 3): only the documented cases.
fn extension_icon_name(ext: &str) -> Option<&'static str> {
    match ext {
        "pdf" => Some("application-pdf"),
        "zip" | "tar" | "tgz" | "gz" | "bz2" | "xz" | "7z" | "rar" => Some("package-x-generic"),
        "rs" => Some("text-x-generic"),
        _ => None,
    }
}

/// The user's active icon theme, detected once per process: KDE
/// (`kdeglobals` `[Icons] Theme`) first, then GTK 3/4 (`settings.ini`
/// `gtk-icon-theme-name`). `None` leaves [`resolve_icon`] on its hicolor
/// default. Changing the theme while the app runs needs a restart: both
/// this detection and the theme index in the lookup crate are cached.
pub fn active_icon_theme() -> Option<String> {
    static THEME: LazyLock<Option<String>> = LazyLock::new(detect_icon_theme);
    THEME.clone()
}

fn detect_icon_theme() -> Option<String> {
    let config_home = config_home_dir()?;
    icon_theme_from_config_dir(&config_home)
}

/// Theme detection against an explicit config root (`$XDG_CONFIG_HOME`),
/// so tests can use fixtures instead of the user's real configuration.
pub fn icon_theme_from_config_dir(config_home: &Path) -> Option<String> {
    read_trimmed(config_home.join("kdeglobals"))
        .and_then(|text| parse_kde_icon_theme(&text))
        .or_else(|| {
            read_trimmed(config_home.join("gtk-3.0/settings.ini"))
                .and_then(|text| parse_gtk_icon_theme(&text))
        })
        .or_else(|| {
            read_trimmed(config_home.join("gtk-4.0/settings.ini"))
                .and_then(|text| parse_gtk_icon_theme(&text))
        })
}

fn config_home_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".config"))
}

fn read_trimmed(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// `[Icons] Theme=` from `kdeglobals` content.
fn parse_kde_icon_theme(text: &str) -> Option<String> {
    let mut in_icons = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_icons = line == "[Icons]";
            continue;
        }
        if in_icons
            && let Some(value) = line
                .strip_prefix("Theme=")
                .map(str::trim)
                .filter(|value| !value.is_empty())
        {
            return Some(value.to_owned());
        }
    }
    None
}

/// `gtk-icon-theme-name=` from a GTK `settings.ini` content.
fn parse_gtk_icon_theme(text: &str) -> Option<String> {
    for raw in text.lines() {
        if let Some(value) = raw.trim().strip_prefix("gtk-icon-theme-name=") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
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

    #[test]
    fn no_theme_means_the_default_hicolor_lookup() {
        // Verified against freedesktop-icons: Lookup::new defaults the theme
        // to "hicolor", so resolve_icon(.., None, ..) must match an explicit
        // hicolor lookup whether or not any icon is installed.
        for name in ["google-chrome", "cajonera-no-such-icon-xyz"] {
            assert_eq!(
                resolve_icon(name, None, 48, 1),
                resolve_icon(name, Some("hicolor"), 48, 1),
                "{name}"
            );
        }
    }

    #[test]
    fn unknown_theme_names_fall_back_to_hicolor() {
        // The lookup crate falls back to hicolor when the named theme is not
        // installed, and resolve_icon retries the default lookup after it.
        assert_eq!(
            resolve_icon("google-chrome", Some("cajonera-no-such-theme-xyz"), 48, 1),
            resolve_icon("google-chrome", Some("hicolor"), 48, 1)
        );
    }

    #[test]
    fn candidates_start_with_the_exact_mime_name() {
        assert_eq!(
            icon_name_candidates(Some("application/pdf"), Some("pdf"))[0],
            "application-pdf"
        );
        assert_eq!(
            icon_name_candidates(Some("text/plain"), Some("txt"))[0],
            "text-plain"
        );
        assert_eq!(
            icon_name_candidates(Some("application/json"), Some("json"))[0],
            "application-json"
        );
    }

    #[test]
    fn candidates_fall_back_to_the_mime_family() {
        let image = icon_name_candidates(Some("image/png"), Some("png"));
        assert!(image.contains(&"image-x-generic".to_owned()), "{image:?}");
        let video = icon_name_candidates(Some("video/mp4"), Some("mp4"));
        assert!(video.contains(&"video-x-generic".to_owned()), "{video:?}");
        let audio = icon_name_candidates(Some("audio/mpeg"), Some("mp3"));
        assert!(audio.contains(&"audio-x-generic".to_owned()), "{audio:?}");
        let text = icon_name_candidates(Some("text/x-rust"), Some("rs"));
        assert!(text.contains(&"text-x-generic".to_owned()), "{text:?}");
        let app = icon_name_candidates(Some("application/x-executable"), None);
        assert!(app.contains(&"application-x-generic".to_owned()), "{app:?}");
    }

    #[test]
    fn candidates_use_the_extension_map_after_the_mime_chain() {
        // Unknown extension MIME: only the extension map can name the icon.
        assert_eq!(
            icon_name_candidates(Some("application/octet-stream"), Some("pdf")),
            vec!["application-pdf".to_owned()]
        );
        assert_eq!(
            icon_name_candidates(None, Some("rs")),
            vec!["text-x-generic".to_owned()]
        );
        // Archives resolve to the package icon after the exact name.
        let zip = icon_name_candidates(Some("application/zip"), Some("zip"));
        let pos = zip.iter().position(|n| n == "package-x-generic").unwrap();
        assert_eq!(zip[0], "application-zip");
        assert!(pos > 0);
    }

    #[test]
    fn candidates_are_empty_for_everything_unknown() {
        assert!(icon_name_candidates(Some("application/octet-stream"), Some("zzq")).is_empty());
        assert!(icon_name_candidates(None, None).is_empty());
        assert!(icon_name_candidates(Some(""), Some("")).is_empty());
    }

    #[test]
    fn candidates_special_cases_directory_and_symlink() {
        assert_eq!(
            icon_name_candidates(Some("inode/directory"), None),
            vec!["folder".to_owned()]
        );
        assert!(icon_name_candidates(Some("inode/symlink"), Some("txt")).is_empty());
    }

    #[test]
    fn kde_theme_parsing_reads_the_icons_section_only() {
        let text = "[General]\nTheme=NotIcons\n\n[Icons]\nTheme=Tela\nOther=1\n";
        assert_eq!(parse_kde_icon_theme(text).as_deref(), Some("Tela"));
        assert_eq!(parse_kde_icon_theme("[General]\nTheme=X\n"), None);
        assert_eq!(parse_kde_icon_theme("[Icons]\nTheme=\n"), None);
    }

    #[test]
    fn gtk_theme_parsing_reads_the_icon_theme_name() {
        let text = "[Settings]\ngtk-icon-theme-name=Tela\ngtk-theme-name=X\n";
        assert_eq!(parse_gtk_icon_theme(text).as_deref(), Some("Tela"));
        assert_eq!(parse_gtk_icon_theme("[Settings]\ngtk-theme-name=X\n"), None);
    }

    #[test]
    fn theme_detection_prefers_kde_then_gtk() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(icon_theme_from_config_dir(root), None);
        std::fs::create_dir_all(root.join("gtk-3.0")).unwrap();
        std::fs::write(
            root.join("gtk-3.0/settings.ini"),
            "[Settings]\ngtk-icon-theme-name=GtkTheme\n",
        )
        .unwrap();
        assert_eq!(
            icon_theme_from_config_dir(root).as_deref(),
            Some("GtkTheme")
        );
        std::fs::write(root.join("kdeglobals"), "[Icons]\nTheme=KdeTheme\n").unwrap();
        assert_eq!(
            icon_theme_from_config_dir(root).as_deref(),
            Some("KdeTheme")
        );
    }
}
