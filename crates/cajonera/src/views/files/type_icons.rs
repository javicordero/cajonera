//! Bundled file-type icons: one sheet of paper per type, with the extension as a tag.
//!
//! They stand in for entries that have neither a thumbnail nor a desktop theme icon.
//! The art lives in `assets/file-types`; the tag is live text, so one drawing serves
//! every extension of its type. Classification never touches the filesystem.

use std::collections::HashMap;
use std::path::Path;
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
/// Longest extension that fits the tag, on small and on large icons.
const TAG_MAX_CHARS: (usize, usize) = (5, 6);
/// From this size the longer limit applies.
const LONG_TAG_MIN_SIZE: f32 = 96.0;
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
    Model,
    Database,
    Mail,
    Subtitles,
    Disk,
    Key,
    System,
    Shortcut,
    Calendar,
    Contact,
    Download,
    Design,
    Unknown,
}

impl TypeIcon {
    #[cfg(test)]
    const ALL: [Self; 26] = [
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
        Self::Model,
        Self::Database,
        Self::Mail,
        Self::Subtitles,
        Self::Disk,
        Self::Key,
        Self::System,
        Self::Shortcut,
        Self::Calendar,
        Self::Contact,
        Self::Download,
        Self::Design,
        Self::Unknown,
    ];

    /// The drawing for `entry`: extension first, then MIME type, then the broad kind.
    pub fn of(entry: &FileEntry) -> Self {
        if !matches!(entry.kind, EntryKind::File | EntryKind::Symlink) {
            return Self::Unknown;
        }
        let mime = entry.mime.as_ref().map(|info| info.mime.as_str());
        // `.env` has no extension, and `.env.local` a meaningless one.
        let name = entry.name().to_string_lossy();
        if name == ".env" || name.starts_with(".env.") {
            return Self::Code;
        }
        extension(entry)
            .and_then(|ext| Self::from_extension(&ext))
            .or_else(|| mime.and_then(Self::from_mime))
            // Until its size is known, `.key` is more likely a secret.
            .or_else(|| (extension(entry)? == "key").then_some(Self::Key))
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
            "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "ott" | "rtf" | "pages" | "wps"
            | "wpd" | "pub" | "xps" | "oxps" | "odf" => Self::Document,
            "xls" | "xlsx" | "xlsm" | "xlsb" | "xltx" | "ods" | "ots" | "csv" | "tsv"
            | "numbers" | "mpp" => Self::Sheet,
            "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "pot" | "potx" | "odp" | "otp" => {
                Self::Slides
            }
            "txt" | "log" | "nfo" | "one" => Self::Text,
            "pdf" => Self::Pdf,
            "epub" | "mobi" | "azw" | "azw3" | "kfx" | "fb2" | "lit" | "djvu" | "cbz" | "cbr"
            | "cb7" | "cbt" => Self::Book,
            "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2" | "eot" | "fon" | "pfa" | "pfb" => {
                Self::Font
            }
            "exe" | "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "com" | "scr"
            | "appimage" | "deb" | "rpm" | "flatpak" | "flatpakref" | "snap" | "run" | "apk"
            | "xapk" | "aab" | "ipa" => Self::App,
            "psd" | "psb" | "ai" | "eps" | "xcf" | "kra" | "ora" | "cdr" | "afdesign"
            | "afphoto" | "afpub" | "procreate" | "clip" | "sketch" | "fig" | "xd" | "indd"
            | "vsd" | "vsdx" | "drawio" | "odg" => Self::Design,
            "srw" | "srf" | "3fr" | "iiq" | "erf" | "dcr" | "mos" | "hif" | "jxr" | "dds"
            | "exr" | "qoi" | "pcx" | "j2k" | "icns" | "cur" | "emf" | "wmf" => Self::Image,
            "ogm" | "rm" | "rmvb" | "mxf" => Self::Video,
            "ape" | "wv" | "mpc" | "amr" | "dsf" | "dff" | "cue" => Self::Audio,
            "stl" | "obj" | "fbx" | "gltf" | "glb" | "3mf" | "step" | "stp" | "iges" | "igs"
            | "blend" | "dwg" | "dxf" | "skp" | "ply" | "dae" | "usd" | "usdz" | "f3d"
            | "gcode" => Self::Model,
            "db" | "db3" | "sqlite" | "sqlite3" | "mdb" | "accdb" | "dbf" | "parquet" => {
                Self::Database
            }
            "eml" | "msg" | "mbox" | "pst" | "ost" => Self::Mail,
            "srt" | "vtt" | "ass" | "ssa" | "sub" => Self::Subtitles,
            "iso" | "img" | "dmg" | "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "ova" | "wim" => {
                Self::Disk
            }
            "pem" | "crt" | "cer" | "der" | "csr" | "p12" | "pfx" | "jks" | "ppk" | "gpg"
            | "asc" | "kdbx" => Self::Key,
            "dll" | "sys" | "ocx" | "drv" | "cpl" | "so" | "dylib" | "reg" => Self::System,
            "lnk" | "url" | "webloc" | "desktop" => Self::Shortcut,
            "ics" => Self::Calendar,
            "vcf" => Self::Contact,
            "torrent" | "part" | "crdownload" => Self::Download,
            "br" => Self::Archive,
            "ipynb" | "diff" | "patch" | "env" | "lock" | "ino" | "asm" | "vb" | "vbs" | "sln"
            | "csproj" | "gpx" | "kml" | "geojson" => Self::Code,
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
            // `.key` is a presentation or a secret; the listing tells them apart by size.
            "application/vnd.apple.keynote" => Self::Slides,
            "application/x-pem-key" | "application/pgp-keys" => Self::Key,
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
            Self::Model => art!("model"),
            Self::Database => art!("database"),
            Self::Mail => art!("mail"),
            Self::Subtitles => art!("subtitles"),
            Self::Disk => art!("disk"),
            Self::Key => art!("key"),
            Self::System => art!("system"),
            Self::Shortcut => art!("shortcut"),
            Self::Calendar => art!("calendar"),
            Self::Contact => art!("contact"),
            Self::Download => art!("download"),
            Self::Design => art!("design"),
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
            Self::Model => "#4A7D18",
            Self::Database => "#3A5588",
            Self::Mail => "#1F68B8",
            Self::Subtitles => "#5238BD",
            Self::Disk => "#59637D",
            Self::Key => "#8A5E08",
            Self::System => "#454D69",
            Self::Shortcut => "#374EC2",
            Self::Calendar => "#B8372A",
            Self::Contact => "#17735C",
            Self::Download => "#176C90",
            Self::Design => "#8A2FA8",
            Self::Unknown => "#4A5068",
        })
    }
}

/// Marks laid over a thumbnail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Overlay {
    Vinyl,
    Sleeve,
    /// Over the frame of a video.
    Play,
    /// In the corner of a shortcut's icon.
    Shortcut,
}

/// Bundled art that is rasterized and cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Art {
    Icon(TypeIcon),
    Overlay(Overlay),
}

impl From<TypeIcon> for Art {
    fn from(icon: TypeIcon) -> Self {
        Self::Icon(icon)
    }
}

impl From<Overlay> for Art {
    fn from(overlay: Overlay) -> Self {
        Self::Overlay(overlay)
    }
}

impl Art {
    const fn svg(self) -> &'static str {
        match self {
            Self::Icon(icon) => icon.svg(),
            Self::Overlay(Overlay::Vinyl) => {
                include_str!("../../../../../assets/file-types/vinyl.svg")
            }
            Self::Overlay(Overlay::Sleeve) => {
                include_str!("../../../../../assets/file-types/sleeve.svg")
            }
            Self::Overlay(Overlay::Play) => {
                include_str!("../../../../../assets/file-types/play.svg")
            }
            Self::Overlay(Overlay::Shortcut) => {
                include_str!("../../../../../assets/file-types/shortcut-mark.svg")
            }
        }
    }
}

/// Bundled art at logical `size`, rasterized at twice that so it stays sharp on scaled
/// displays. Each drawing and size is rasterized once.
fn pixels(art: Art, size: f32) -> Option<Pixels> {
    type Cache = HashMap<(Art, u32), Pixels>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

    let edge = (size * 2.0).round().clamp(32.0, 512.0) as u32;
    let mut cache = CACHE.lock();
    if let Some(pixels) = cache.get(&(art, edge)) {
        return Some(pixels.clone());
    }
    let (width, height, rgba) = rasterize_bundled_svg(art.svg(), edge)?;
    if cache.len() >= CACHE_CAP {
        cache.clear();
    }
    let pixels = Pixels::from_rgba(width, height, rgba);
    cache.insert((art, edge), pixels.clone());
    Some(pixels)
}

/// Straight-alpha RGBA raster of the bundled icon for `entry`, used when no
/// thumbnail or theme icon is available to crumple.
pub fn icon_rgba(entry: &FileEntry, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    rasterize_bundled_svg(TypeIcon::of(entry).svg(), size)
}

fn extension(entry: &FileEntry) -> Option<String> {
    Some(entry.path().extension()?.to_str()?.to_ascii_lowercase())
}

/// The extension as tag text, or `None` when it is missing, too long or not a file type
/// (for example the `2024` in `report.2024`).
fn tag(entry: &FileEntry, size: f32) -> Option<String> {
    let max = if size < LONG_TAG_MIN_SIZE {
        TAG_MAX_CHARS.0
    } else {
        TAG_MAX_CHARS.1
    };
    let ext = extension(entry)?;
    let readable = (1..=max).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && ext.bytes().any(|b| b.is_ascii_alphabetic());
    readable.then(|| ext.to_ascii_uppercase())
}

/// The bundled icon for `entry` in a `size` square.
pub fn view(entry: &FileEntry, size: f32) -> El {
    let icon = TypeIcon::of(entry);
    let mut art = el().size(size, size);
    if let Some(pixels) = pixels(icon.into(), size) {
        art = art.pixels_fit(&pixels, SurfaceFit::Fit);
    }
    if size < TAG_MIN_SIZE {
        return art;
    }
    let Some(tag) = tag(entry, size) else {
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

/// Whether `path` is a file that only opens something else.
pub fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url"))
}

/// Adds an arrow to the icon of a shortcut, which otherwise looks like its target.
pub fn with_shortcut_mark(entry: &FileEntry, art: El, size: f32) -> El {
    let mark = (size * 0.3).round();
    if !is_shortcut(&entry.path()) || size < 32.0 {
        return art;
    }
    let Some(pixels) = pixels(Overlay::Shortcut.into(), mark) else {
        return art;
    };
    art.child(
        el().size(mark, mark)
            .pin(None, None, Some(0.0), Some(0.0))
            .pixels_fit(&pixels, SurfaceFit::Fit),
    )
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

/// Use a small part of the grid padding to reveal the record without shrinking the sleeve.
pub(super) fn vinyl(entry: &FileEntry, cover: Option<Pixels>, size: f32, hovered: bool) -> El {
    let edge = (size * 0.84).round();
    let diameter = (size * 0.79).round();
    let Some(record) = pixels(Overlay::Vinyl.into(), diameter) else {
        return view(entry, size);
    };
    let Some(image) = cover.or_else(|| pixels(Overlay::Sleeve.into(), edge)) else {
        return view(entry, size);
    };
    let overhang = (size * 0.04).round() * 0.5;
    let travel = (size * 0.07).round();
    let disc = el()
        .key(format!("vinyl/{}", entry.path().display()))
        .pin(
            Some(size + overhang - diameter - travel),
            Some((size - diameter) * 0.5),
            None,
            None,
        )
        .size(diameter, diameter)
        .pixels_fit(&record, SurfaceFit::Fit)
        .offset(if hovered { travel } else { 0.0 }, 0.0)
        .offset_motion(rune::Spring::new(0.20, 0.0));
    let black = Color::from_hex("#080811").to_rune();
    let sleeve = el()
        .pin(Some(-overhang), Some((size - edge) * 0.5), None, None)
        .size(edge, edge)
        .radius(2.0)
        .fill(Color::from_hex("#24242C").to_rune())
        .pixels_fit(&image, SurfaceFit::Fit)
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(2.0)
                .border(1.0, Color::from_hex("#FFFFFF").to_rune().alpha(0.16)),
        )
        .child(
            el().pin(Some(edge * 0.045), Some(0.0), None, None)
                .size(1.0, edge)
                .fill(black.alpha(0.24)),
        );
    el().size(size, size).child(disc).child(sleeve)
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
    let video = is_video_path(&entry.path());
    let play_size = (size * 0.28).round();
    let play_fits = !(TAG_MIN_SIZE..PLAY_WITH_TAG_MIN_SIZE).contains(&size);
    if video
        && play_fits
        && let Some(play) = self::pixels(Overlay::Play.into(), play_size)
    {
        art = art.center().child(
            el().size(play_size, play_size)
                .pixels_fit(&play, SurfaceFit::Fit),
        );
    }
    let labelled = video
        || matches!(
            DocumentKind::of(&entry.path()),
            Some(
                DocumentKind::Pdf
                    | DocumentKind::Audio
                    | DocumentKind::Font
                    | DocumentKind::Photoshop
            )
        );
    if labelled
        && size >= TAG_MIN_SIZE
        && let Some(tag) = tag(entry, size)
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
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .1,
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: Some(1),
            modified: None,
            mime: mime.map(|mime| MimeInfo {
                mime: mime.into(),
                source: MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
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
        for overlay in [
            Overlay::Play,
            Overlay::Shortcut,
            Overlay::Vinyl,
            Overlay::Sleeve,
        ] {
            assert!(pixels(overlay.into(), 32.0).is_some());
        }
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
                TypeIcon::System,
            ),
            ("main.ts", None, TypeIcon::Code),
            ("main.ts", Some("text/typescript"), TypeIcon::Code),
            ("tele.ts", Some("video/mp2t"), TypeIcon::Video),
            (
                "charla.key",
                Some("application/vnd.apple.keynote"),
                TypeIcon::Slides,
            ),
            ("server.key", Some("application/x-pem-key"), TypeIcon::Key),
            ("vieja.key", None, TypeIcon::Key),
            ("main.ts", Some("video/vnd.dlna.mpeg-tts"), TypeIcon::Code),
            (".env.local", None, TypeIcon::Code),
            ("pieza.stl", None, TypeIcon::Model),
            ("disco.iso", None, TypeIcon::Disk),
            ("foto.SRW", None, TypeIcon::Image),
            ("foto.heic", None, TypeIcon::Image),
            ("sin-extension", Some("application/pdf"), TypeIcon::Pdf),
            ("dato.zzz", None, TypeIcon::Unknown),
        ] {
            assert_eq!(TypeIcon::of(&entry(name, mime)), expected, "{name}");
        }
    }

    #[test]
    fn tags_show_only_readable_extensions() {
        assert_eq!(tag(&entry("a.docx", None), 64.0).as_deref(), Some("DOCX"));
        assert_eq!(tag(&entry("a.7z", None), 64.0).as_deref(), Some("7Z"));
        assert_eq!(tag(&entry("a.tar.gz", None), 64.0).as_deref(), Some("GZ"));
        assert_eq!(tag(&entry("a.sqlite", None), 64.0), None);
        assert_eq!(
            tag(&entry("a.sqlite", None), 128.0).as_deref(),
            Some("SQLITE")
        );
        assert_eq!(
            tag(&entry("a.sqlite", None), 256.0).as_deref(),
            Some("SQLITE")
        );
        for name in ["README", ".gitignore", "informe.2024", "a.crdownload"] {
            assert_eq!(tag(&entry(name, None), 128.0), None, "{name}");
        }
    }
}
