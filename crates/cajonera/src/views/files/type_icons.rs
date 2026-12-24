//! Bundled file-type icons: one sheet of paper per type, with the extension as a tag.
//!
//! They stand in for entries that have neither a thumbnail nor a desktop theme icon.
//! The art lives in `assets/file-types`; the tag is live text, so one drawing serves
//! every extension of its type. Classification never touches the filesystem.

use std::collections::HashMap;
use std::sync::LazyLock;

use cajonera_core::thumb::{DocumentKind, is_video_path, rasterize_bundled_svg};
use cajonera_core::{EntryKind, FileEntry};
use parking_lot::Mutex;
use rune::{El, Pixels, SurfaceFit, el, text};

use super::kind::{FileKind, classify_entry};
use crate::theme::{Color, Palette};

/// Below this logical size the extension would not be readable, so only the art is drawn.
const TAG_MIN_SIZE: f32 = 64.0;
/// From this size a video frame has room for both the tag and the play mark; between the
/// two limits only the tag is drawn.
const PLAY_WITH_TAG_MIN_SIZE: f32 = 96.0;
/// Space around the sheet in the art, as a fraction of the icon size.
const SHEET_MARGIN_X: f32 = 18.0 / 120.0;
const SHEET_MARGIN_Y: f32 = 4.0 / 120.0;
/// Longest extension that fits the tag.
const TAG_MAX_CHARS: usize = 5;
/// Rasters kept before the cache starts over (every type at several sizes).
const CACHE_CAP: usize = 96;

/// Which drawing represents a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeIcon {
    Document,
    Sheet,
    Slides,
    Text,
    Pdf,
    Book,
    Code,
    Archive,
    Font,
    App,
    Image,
    Video,
    Audio,
    Unknown,
}

impl TypeIcon {
    #[cfg(test)]
    const ALL: [Self; 14] = [
        Self::Document,
        Self::Sheet,
        Self::Slides,
        Self::Text,
        Self::Pdf,
        Self::Book,
        Self::Code,
        Self::Archive,
        Self::Font,
        Self::App,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Unknown,
    ];

    /// The drawing for `entry`: extension first, then MIME type, then the broad kind.
    pub fn of(entry: &FileEntry) -> Self {
        if !matches!(entry.kind, EntryKind::File | EntryKind::Symlink) {
            return Self::Unknown;
        }
        let mime = entry.mime.as_ref().map(|info| info.mime.as_str());
        extension(entry)
            .and_then(|ext| Self::from_extension(&ext))
            .or_else(|| mime.and_then(Self::from_mime))
            .unwrap_or_else(|| match classify_entry(entry) {
                FileKind::Images => Self::Image,
                FileKind::Videos => Self::Video,
                FileKind::Audio => Self::Audio,
                FileKind::Documents => Self::Text,
                FileKind::Archives => Self::Archive,
                FileKind::Code => Self::Code,
                FileKind::Other => Self::Unknown,
            })
    }

    fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "doc" | "docx" | "docm" | "dotx" | "odt" | "rtf" | "pages" => Self::Document,
            "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" | "numbers" => Self::Sheet,
            "ppt" | "pptx" | "pptm" | "ppsx" | "odp" => Self::Slides,
            "pdf" => Self::Pdf,
            "epub" | "mobi" | "azw3" | "fb2" | "djvu" | "cbz" | "cbr" => Self::Book,
            "ttf" | "otf" | "ttc" | "woff" | "woff2" => Self::Font,
            "exe" | "msi" | "msix" | "appimage" => Self::App,
            _ => return None,
        })
    }

    fn from_mime(mime: &str) -> Option<Self> {
        Some(match mime {
            "application/pdf" => Self::Pdf,
            "application/msword" | "application/rtf" | "text/rtf" => Self::Document,
            "application/vnd.ms-excel" => Self::Sheet,
            "application/vnd.ms-powerpoint" => Self::Slides,
            "application/epub+zip" => Self::Book,
            "application/x-executable" | "application/x-pie-executable" => Self::App,
            m if m.starts_with("font/") => Self::Font,
            m if m.contains("officedocument.wordprocessingml")
                || m.contains("opendocument.text") =>
            {
                Self::Document
            }
            m if m.contains("officedocument.spreadsheetml")
                || m.contains("opendocument.spreadsheet") =>
            {
                Self::Sheet
            }
            m if m.contains("officedocument.presentationml")
                || m.contains("opendocument.presentation") =>
            {
                Self::Slides
            }
            _ => return None,
        })
    }

    const fn svg(self) -> &'static str {
        macro_rules! art {
            ($name:literal) => {
                include_str!(concat!("../../../../../assets/file-types/", $name, ".svg"))
            };
        }
        match self {
            Self::Document => art!("document"),
            Self::Sheet => art!("sheet"),
            Self::Slides => art!("slides"),
            Self::Text => art!("text"),
            Self::Pdf => art!("pdf"),
            Self::Book => art!("book"),
            Self::Code => art!("code"),
            Self::Archive => art!("archive"),
            Self::Font => art!("font"),
            Self::App => art!("app"),
            Self::Image => art!("image"),
            Self::Video => art!("video"),
            Self::Audio => art!("audio"),
            Self::Unknown => art!("unknown"),
        }
    }

    /// Tag fill: a deeper shade of the type's color that keeps white text readable.
    fn tag_fill(self) -> Color {
        Color::from_hex(match self {
            Self::Document => "#2F6BE0",
            Self::Sheet => "#1A7A4D",
            Self::Slides => "#C04518",
            Self::Text => "#5A6382",
            Self::Pdf => "#B52531",
            Self::Book => "#754825",
            Self::Code => "#6641D3",
            Self::Archive => "#8F5B0B",
            Self::Font => "#B53273",
            Self::App => "#3A4270",
            Self::Image => "#1C6E9E",
            Self::Video => "#3843BD",
            Self::Audio => "#0F6F7D",
            Self::Unknown => "#4A5068",
        })
    }
}

/// Mark laid over the frame of a video.
const PLAY: &str = include_str!("../../../../../assets/file-types/play.svg");

/// Bundled art at logical `size`, rasterized at twice that so it stays sharp on scaled
/// displays. Each drawing and size is rasterized once; `None` is the play mark.
fn pixels(icon: Option<TypeIcon>, size: f32) -> Option<Pixels> {
    type Cache = HashMap<(Option<TypeIcon>, u32), Pixels>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

    let edge = (size * 2.0).round().clamp(32.0, 512.0) as u32;
    let mut cache = CACHE.lock();
    if let Some(pixels) = cache.get(&(icon, edge)) {
        return Some(pixels.clone());
    }
    let (width, height, rgba) = rasterize_bundled_svg(icon.map_or(PLAY, TypeIcon::svg), edge)?;
    if cache.len() >= CACHE_CAP {
        cache.clear();
    }
    let pixels = Pixels::from_rgba(width, height, rgba);
    cache.insert((icon, edge), pixels.clone());
    Some(pixels)
}

fn extension(entry: &FileEntry) -> Option<String> {
    Some(entry.path.extension()?.to_str()?.to_ascii_lowercase())
}

/// The extension as tag text, or `None` when it is missing, too long or not a file type
/// (for example the `2024` in `report.2024`).
fn tag(entry: &FileEntry) -> Option<String> {
    let ext = extension(entry)?;
    let readable = (1..=TAG_MAX_CHARS).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && ext.bytes().any(|b| b.is_ascii_alphabetic());
    readable.then(|| ext.to_ascii_uppercase())
}

/// The bundled icon for `entry` in a `size` square.
pub fn view(entry: &FileEntry, size: f32) -> El {
    let icon = TypeIcon::of(entry);
    let mut art = el().size(size, size);
    if let Some(pixels) = pixels(Some(icon), size) {
        art = art.pixels_fit(&pixels, SurfaceFit::Fit);
    }
    if size < TAG_MIN_SIZE {
        return art;
    }
    let Some(tag) = tag(entry) else {
        return art;
    };
    let inset = tag_inset(size);
    art.child(chip(tag, icon.tag_fill().to_rune(), size).pin(
        None,
        None,
        Some((size * SHEET_MARGIN_X).round() + inset),
        Some((size * SHEET_MARGIN_Y).round() + inset),
    ))
}

/// Distance from the tag to the right and bottom edges of the sheet or thumbnail.
fn tag_inset(size: f32) -> f32 {
    (size * 0.04).round()
}

/// The extension label for an icon of `size`.
fn chip(tag: String, fill: rune::Color, size: f32) -> El {
    let font = (size * 0.105).max(9.0);
    el().px(font * 0.5)
        .py(font * 0.2)
        .radius(font * 0.45)
        .fill(fill)
        .child(
            text(tag)
                .font(rune::tok::TextStyle::new(font, 600.0).lh(font * 1.25))
                .color(Color::from_hex("#FFFFFF").to_rune()),
        )
}

/// A page, cover, font sample or video frame fitted in a `size` square. A hairline keeps
/// white pages and dark frames apart from the background. Pages, songs, fonts and videos
/// carry their extension, because the picture alone would pass for a photo; book covers
/// speak for themselves. Videos also get a play mark where it
/// does not collide with the tag.
pub fn framed_thumbnail(entry: &FileEntry, pixels: &Pixels, size: f32, p: &Palette) -> El {
    let (width, height) = pixels.size();
    let scale = size / width.max(height).max(1) as f32;
    let mut art = el()
        .size(width as f32 * scale, height as f32 * scale)
        .radius(3.0)
        .pixels_fit(pixels, SurfaceFit::Fit)
        .child(
            // Its own layer: the pixels would cover the border of the same element.
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(3.0)
                .border(1.0, p.border_strong.to_rune().alpha(0.5)),
        );
    let video = is_video_path(&entry.path);
    let play_size = (size * 0.28).round();
    let play_fits = !(TAG_MIN_SIZE..PLAY_WITH_TAG_MIN_SIZE).contains(&size);
    if video
        && play_fits
        && let Some(play) = self::pixels(None, play_size)
    {
        art = art.center().child(
            el().size(play_size, play_size)
                .pixels_fit(&play, SurfaceFit::Fit),
        );
    }
    let labelled = video
        || matches!(
            DocumentKind::of(&entry.path),
            Some(DocumentKind::Pdf | DocumentKind::Audio | DocumentKind::Font)
        );
    if labelled
        && size >= TAG_MIN_SIZE
        && let Some(tag) = tag(entry)
    {
        let inset = tag_inset(size);
        let fill = Color::from_hex("#12141E").to_rune().alpha(0.82);
        art = art.child(chip(tag, fill, size).pin(None, None, Some(inset), Some(inset)));
    }
    el().size(size, size).center().child(art)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::{MetaState, MimeInfo, MimeSource};
    use std::path::PathBuf;

    fn entry(name: &str, mime: Option<&str>) -> FileEntry {
        FileEntry {
            id: 0,
            path: PathBuf::from(format!("/tmp/{name}")),
            name: name.into(),
            kind: EntryKind::File,
            hidden: false,
            size: Some(1),
            modified: None,
            mime: mime.map(|mime| MimeInfo {
                mime: mime.to_owned(),
                source: MimeSource::Extension,
            }),
            icon: String::new(),
            meta: MetaState::Ready,
        }
    }

    #[test]
    fn every_drawing_rasterizes_to_visible_straight_alpha_pixels() {
        for icon in TypeIcon::ALL {
            let (width, height, rgba) = rasterize_bundled_svg(icon.svg(), 96).unwrap();
            assert_eq!((width, height), (96, 96), "{icon:?}");
            let centre = &rgba[(48 * 96 + 48) * 4..][..4];
            assert_eq!(centre[3], 255, "{icon:?} has no opaque sheet");
        }
        assert!(pixels(None, 32.0).is_some());
    }

    #[test]
    fn types_come_from_extension_then_mime_then_kind() {
        for (name, mime, expected) in [
            ("Carta.DOCX", None, TypeIcon::Document),
            ("gastos.csv", Some("text/csv"), TypeIcon::Sheet),
            ("propuesta.odp", None, TypeIcon::Slides),
            ("contrato.pdf", None, TypeIcon::Pdf),
            ("notas.txt", Some("text/plain"), TypeIcon::Text),
            ("main.rs", Some("text/x-rust"), TypeIcon::Code),
            ("Makefile", None, TypeIcon::Code),
            ("entrega.7z", None, TypeIcon::Archive),
            ("faro.epub", Some("application/epub+zip"), TypeIcon::Book),
            (
                "editor.exe",
                Some("application/x-msdownload"),
                TypeIcon::App,
            ),
            (
                "driver.dll",
                Some("application/x-msdownload"),
                TypeIcon::Unknown,
            ),
            ("foto.heic", None, TypeIcon::Image),
            ("sin-extension", Some("application/pdf"), TypeIcon::Pdf),
            ("dato.zzz", None, TypeIcon::Unknown),
        ] {
            assert_eq!(TypeIcon::of(&entry(name, mime)), expected, "{name}");
        }
    }

    #[test]
    fn tags_show_only_readable_extensions() {
        assert_eq!(tag(&entry("a.docx", None)).as_deref(), Some("DOCX"));
        assert_eq!(tag(&entry("a.7z", None)).as_deref(), Some("7Z"));
        assert_eq!(tag(&entry("a.tar.gz", None)).as_deref(), Some("GZ"));
        for name in ["README", ".gitignore", "informe.2024", "a.crdownload"] {
            assert_eq!(tag(&entry(name, None)), None, "{name}");
        }
    }
}
