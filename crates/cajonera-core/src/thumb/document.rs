//! Thumbnails drawn from what a document contains: the first page of a PDF, the cover art
//! of a song, the cover of a book, a sample of a font, the preview of a Photoshop file and, on
//! Windows, photos that need a system codec and the icons of programs.
//!
//! The files are untrusted. Reads and sizes are bounded, embedded images go through the
//! same limits as image files, and a panic in a parser becomes a decode error. PDF is the
//! only full interpreter here: the app renders it in a child process (`preview_worker`).

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use resvg::tiny_skia;
use resvg::usvg::roxmltree;
use zip::ZipArchive;

use crate::events::ThumbClass;

use super::decode::{
    DecodeLimits, RenderedThumb, ThumbError, decode_raster, encode_png, resize_to_rgba,
};

/// Largest image read out of a book.
const MAX_EMBEDDED_IMAGE: u64 = 32 * 1024 * 1024;
/// Largest XML part read out of a book.
const MAX_XML: u64 = 2 * 1024 * 1024;
/// Largest font file read.
const MAX_FONT: u64 = 64 * 1024 * 1024;

/// Files whose content can be shown, beyond plain images and videos.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentKind {
    Pdf,
    /// Embedded cover art.
    Audio,
    /// EPUB cover.
    Book,
    /// First page of a comic archive.
    Comic,
    Font,
    /// The preview Photoshop stores in the file.
    Photoshop,
    /// HEIC, AVIF, JPEG XL, DDS and camera raw, through the system codecs.
    Photo,
    /// The icon of a program or of what a shortcut opens.
    Program,
}

impl DocumentKind {
    /// The kind for `path`, from its extension only. `None` when this platform cannot
    /// show the content.
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            // Illustrator files usually are a PDF with extra data.
            "pdf" | "ai" => Self::Pdf,
            "mp3" | "flac" | "m4a" | "m4b" | "ogg" | "oga" | "opus" | "aac" | "aif" | "aiff"
            | "wav" | "ape" | "wv" => Self::Audio,
            "epub" => Self::Book,
            "cbz" | "cbr" | "cbt" | "cb7" => Self::Comic,
            "ttf" | "otf" | "ttc" => Self::Font,
            "psd" | "psb" => Self::Photoshop,
            "heic" | "heif" | "hif" | "avif" | "jxl" | "jxr" | "wdp" | "dds" | "dng" | "cr2"
            | "cr3" | "crw" | "nef" | "nrw" | "arw" | "sr2" | "srf" | "srw" | "orf" | "rw2"
            | "raf" | "pef" | "3fr" | "iiq" | "rwl" | "x3f" | "erf" | "mrw" | "kdc" | "dcr"
            | "mos"
                if cfg!(windows) =>
            {
                Self::Photo
            }
            "exe" | "scr" | "lnk" | "url" if cfg!(windows) => Self::Program,
            _ => return None,
        })
    }

    /// Whether only part of the file is read, so the source-size cap does not apply.
    pub(super) fn reads_partially(self) -> bool {
        !matches!(self, Self::Pdf | Self::Font)
    }
}

pub(super) fn render_document(
    source: &Path,
    kind: DocumentKind,
    class: ThumbClass,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    if is_online_only(source) {
        return Err(ThumbError::Unsupported);
    }
    let thumb = catch_unwind(AssertUnwindSafe(|| match kind {
        DocumentKind::Pdf => pdf_page(source, class, limits),
        DocumentKind::Audio => embedded(&audio_cover(source)?, class, limits),
        DocumentKind::Book => embedded(&epub_cover(source)?, class, limits),
        DocumentKind::Comic => embedded(&comic_page(source, is_cancelled)?, class, limits),
        DocumentKind::Font => font_sample(source, class),
        DocumentKind::Photoshop => embedded(&photoshop_preview(source)?, class, limits),
        DocumentKind::Photo => photo(source, class),
        DocumentKind::Program => program_icon(source, class),
    }))
    .unwrap_or_else(|_| Err(ThumbError::Decode("document parser panicked".to_owned())))?;
    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }
    Ok(thumb)
}

/// Whether reading `path` would download it (a OneDrive-style placeholder).
#[cfg(windows)]
fn is_online_only(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.file_attributes() & RECALL_ON_DATA_ACCESS != 0)
}

#[cfg(not(windows))]
fn is_online_only(_path: &Path) -> bool {
    false
}

fn decode_error(error: impl std::fmt::Display) -> ThumbError {
    ThumbError::Decode(error.to_string())
}

fn open(path: &Path) -> Result<File, ThumbError> {
    File::open(path).map_err(|error| ThumbError::io(path, error))
}

/// Reads at most `max` bytes, failing when there are more.
fn read_capped(reader: impl Read, max: u64) -> Result<Vec<u8>, ThumbError> {
    let mut bytes = Vec::new();
    reader
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(decode_error)?;
    if bytes.len() as u64 > max {
        return Err(ThumbError::SourceTooLarge);
    }
    Ok(bytes)
}

fn embedded(
    bytes: &[u8],
    class: ThumbClass,
    limits: &DecodeLimits,
) -> Result<RenderedThumb, ThumbError> {
    encode_png(resize_to_rgba(
        decode_raster(Cursor::new(bytes), limits)?,
        class,
    )?)
}

// --- PDF ------------------------------------------------------------------------------

fn pdf_page(
    source: &Path,
    class: ThumbClass,
    limits: &DecodeLimits,
) -> Result<RenderedThumb, ThumbError> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let data = read_capped(open(source)?, limits.max_source_bytes)?;
    let pdf = Pdf::new(data).map_err(|error| ThumbError::Decode(format!("{error:?}")))?;
    let page = pdf.pages().first().ok_or(ThumbError::Unsupported)?;
    let (width, height) = page.render_dimensions();
    let scale = class.long_edge() as f32 / width.max(height);
    if !scale.is_finite() || width * scale < 1.0 || height * scale < 1.0 {
        return Err(ThumbError::Unsupported);
    }
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings {
            hinting: false,
            ..RenderSettings::default()
        },
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    // The page is painted over opaque white, so premultiplied and straight alpha agree.
    let image = image::RgbaImage::from_raw(
        u32::from(pixmap.width()),
        u32::from(pixmap.height()),
        pixmap.data_as_u8_slice().to_vec(),
    )
    .ok_or_else(|| ThumbError::Decode("page buffer mismatch".to_owned()))?;
    encode_png(image)
}

// --- Audio ----------------------------------------------------------------------------

fn audio_cover(source: &Path) -> Result<Vec<u8>, ThumbError> {
    use lofty::config::ParseOptions;
    use lofty::file::TaggedFileExt;
    use lofty::picture::PictureType;
    use lofty::probe::Probe;

    let file = Probe::open(source)
        .map_err(decode_error)?
        .options(ParseOptions::new().read_properties(false))
        .guess_file_type()
        .map_err(|error| ThumbError::io(source, error))?
        .read()
        .map_err(decode_error)?;
    let pictures = || file.tags().iter().flat_map(|tag| tag.pictures());
    pictures()
        .find(|picture| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())
        .map(|picture| picture.data().to_vec())
        .ok_or(ThumbError::Unsupported)
}

// --- Books ----------------------------------------------------------------------------

type Archive = ZipArchive<BufReader<File>>;

fn open_archive(source: &Path) -> Result<Archive, ThumbError> {
    ZipArchive::new(BufReader::new(open(source)?)).map_err(decode_error)
}

fn archive_file(archive: &mut Archive, name: &str, max: u64) -> Result<Vec<u8>, ThumbError> {
    read_capped(archive.by_name(name).map_err(decode_error)?, max)
}

fn is_image_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // `__MACOSX` holds resource forks named like the real images.
    !name.starts_with("__macosx/")
        && [".jpg", ".jpeg", ".png", ".webp", ".gif"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

fn image_names(archive: &Archive) -> impl Iterator<Item = String> + '_ {
    archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| is_image_name(name))
        .map(|name| name.into_owned())
}

fn epub_cover(source: &Path) -> Result<Vec<u8>, ThumbError> {
    let mut archive = open_archive(source)?;
    let name = declared_epub_cover(&mut archive)
        .filter(|name| is_image_name(name) && archive.index_for_name(name).is_some())
        .or_else(|| {
            image_names(&archive)
                .filter(|name| name.to_ascii_lowercase().contains("cover"))
                .min()
        })
        .ok_or(ThumbError::Unsupported)?;
    archive_file(&mut archive, &name, MAX_EMBEDDED_IMAGE)
}

/// The cover the package document declares, as an archive path (EPUB 3, then EPUB 2).
fn declared_epub_cover(archive: &mut Archive) -> Option<String> {
    fn xml(archive: &mut Archive, name: &str) -> Option<String> {
        String::from_utf8(archive_file(archive, name, MAX_XML).ok()?).ok()
    }
    fn parse(text: &str) -> Option<roxmltree::Document<'_>> {
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        };
        roxmltree::Document::parse_with_options(text, options).ok()
    }

    let container = xml(archive, "META-INF/container.xml")?;
    let package_path = parse(&container)?
        .descendants()
        .find(|node| node.tag_name().name() == "rootfile")?
        .attribute("full-path")?
        .to_owned();
    let package = xml(archive, &package_path)?;
    let package = parse(&package)?;
    let items = || {
        package
            .descendants()
            .filter(|node| node.tag_name().name() == "item")
    };
    let item = items()
        .find(|node| {
            node.attribute("properties")
                .is_some_and(|value| value.split_whitespace().any(|p| p == "cover-image"))
        })
        .or_else(|| {
            let id = package
                .descendants()
                .find(|node| {
                    node.tag_name().name() == "meta" && node.attribute("name") == Some("cover")
                })?
                .attribute("content")?;
            items().find(|node| node.attribute("id") == Some(id))
        })?;
    let base = package_path.rsplit_once('/').map_or("", |(dir, _)| dir);
    Some(join_href(base, item.attribute("href")?))
}

/// Resolves a relative, percent-encoded `href` against an archive directory.
fn join_href(base: &str, href: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let joined = parts.join("/");
    let bytes = joined.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escape = (bytes[index] == b'%')
            .then(|| joined.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        decoded.push(escape.unwrap_or(bytes[index]));
        index += if escape.is_some() { 3 } else { 1 };
    }
    String::from_utf8(decoded).unwrap_or(joined)
}

fn comic_page(source: &Path, is_cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ThumbError> {
    // The extension is not reliable: many `.cbr` files are zip archives.
    let Ok(mut archive) = open_archive(source) else {
        return tar_comic_page(source, is_cancelled);
    };
    let name = image_names(&archive).min().ok_or(ThumbError::Unsupported)?;
    archive_file(&mut archive, &name, MAX_EMBEDDED_IMAGE)
}

/// RAR, tar and 7z comics, read by libarchive's `bsdtar`: part of Windows, and of every
/// Arch system through pacman. Without it the file keeps its icon.
fn tar_comic_page(source: &Path, is_cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ThumbError> {
    const MAX_LISTING: u64 = 1024 * 1024;

    if !source.is_absolute() {
        return Err(ThumbError::Unsupported);
    }
    let tar = |mode: &str| {
        // The full path: another `tar` earlier on PATH may not read RAR.
        #[cfg(windows)]
        let program = std::env::var_os("SystemRoot")
            .map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from)
            .join("System32\\tar.exe");
        #[cfg(not(windows))]
        let program = "bsdtar";
        let mut command = std::process::Command::new(program);
        command.arg(mode).arg(source);
        command
    };
    let listing = super::child::run(&mut tar("-tf"), MAX_LISTING, is_cancelled)?;
    let listing = String::from_utf8_lossy(&listing);
    let name = listing
        .lines()
        .filter(|name| is_image_name(name))
        .min()
        .ok_or(ThumbError::Unsupported)?;
    let mut extract = tar("-xOf");
    extract.arg("--").arg(tar_pattern(name));
    super::child::run(&mut extract, MAX_EMBEDDED_IMAGE, is_cancelled)
}

/// `name` as a bsdtar pattern. Wildcards, and characters the listing may have escaped or
/// converted, become `*`; should that match two pages, the decoder reads the first.
fn tar_pattern(name: &str) -> String {
    let mut pattern = String::new();
    let mut rest = name.chars().peekable();
    while let Some(character) = rest.next() {
        if character.is_ascii_alphanumeric() || " ._-/()!,+=".contains(character) {
            pattern.push(character);
            continue;
        }
        if character == '\\' {
            // An octal escape such as `\303`.
            for _ in 0..3 {
                rest.next_if(char::is_ascii_digit);
            }
        }
        if !pattern.ends_with('*') {
            pattern.push('*');
        }
    }
    pattern
}

// --- Photoshop ------------------------------------------------------------------------

/// The JPEG preview in the image resources of a PSD or PSB file.
fn photoshop_preview(source: &Path) -> Result<Vec<u8>, ThumbError> {
    const PREVIEW: u16 = 1036;
    /// Fixed fields before the JPEG data.
    const PREVIEW_HEADER: u64 = 28;

    fn number(file: &mut impl Read) -> Result<u32, ThumbError> {
        let mut bytes = [0; 4];
        file.read_exact(&mut bytes).map_err(decode_error)?;
        Ok(u32::from_be_bytes(bytes))
    }
    fn skip(file: &mut impl Seek, bytes: u64) -> Result<(), ThumbError> {
        file.seek_relative(i64::try_from(bytes).map_err(decode_error)?)
            .map_err(decode_error)
    }

    let mut file = BufReader::new(open(source)?);
    if number(&mut file)? != u32::from_be_bytes(*b"8BPS") {
        return Err(ThumbError::Unsupported);
    }
    skip(&mut file, 22)?;
    let palette = number(&mut file)?;
    skip(&mut file, palette.into())?;
    let mut left = u64::from(number(&mut file)?);
    while left > 12 {
        let _signature = number(&mut file)?;
        // Identifier and the length of the name, whose padding makes it even in total.
        let mut head = [0; 3];
        file.read_exact(&mut head).map_err(decode_error)?;
        let name = u64::from(head[2]) | 1;
        skip(&mut file, name)?;
        let size = u64::from(number(&mut file)?);
        if u16::from_be_bytes([head[0], head[1]]) == PREVIEW && size > PREVIEW_HEADER {
            skip(&mut file, PREVIEW_HEADER)?;
            if size > MAX_EMBEDDED_IMAGE {
                return Err(ThumbError::SourceTooLarge);
            }
            return read_capped(file.take(size - PREVIEW_HEADER), MAX_EMBEDDED_IMAGE);
        }
        let padded = size + size % 2;
        skip(&mut file, padded)?;
        left = left.saturating_sub(4 + 3 + name + 4 + padded);
    }
    Err(ThumbError::Unsupported)
}

// --- Fonts ----------------------------------------------------------------------------

/// Headline samples: the first one the font covers is drawn.
const FONT_SAMPLES: [&str; 8] = ["Aa", "Аа", "Αα", "אב", "あア", "字", "가", "अ"];

struct Outline(tiny_skia::PathBuilder);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn glyph_index(face: &ttf_parser::Face<'_>, character: char) -> Option<ttf_parser::GlyphId> {
    face.glyph_index(character).or_else(|| {
        // Symbol fonts have no Unicode map: theirs starts at U+F000.
        let code = 0xF000 + u32::from(u8::try_from(character).ok()?);
        face.tables()
            .cmap?
            .subtables
            .into_iter()
            .find_map(|subtable| subtable.glyph_index(code))
    })
}

/// The outline of `text` in font units (y up), or `None` when a glyph is missing or blank.
fn text_outline(face: &ttf_parser::Face<'_>, text: &str) -> Option<tiny_skia::Path> {
    let mut line = tiny_skia::PathBuilder::new();
    let mut x = 0.0;
    for character in text.chars() {
        let glyph = glyph_index(face, character)?;
        if character != ' ' {
            let mut outline = Outline(tiny_skia::PathBuilder::new());
            face.outline_glyph(glyph, &mut outline)?;
            let path = outline.0.finish()?;
            line.push_path(&path.transform(tiny_skia::Transform::from_translate(x, 0.0))?);
        }
        x += f32::from(face.glyph_hor_advance(glyph)?);
    }
    line.finish()
}

/// Draws `path` as large as fits in `area`, centred.
fn draw_fitted(pixmap: &mut tiny_skia::Pixmap, path: &tiny_skia::Path, area: tiny_skia::Rect) {
    let bounds = path.bounds();
    let scale = (area.width() / bounds.width()).min(area.height() / bounds.height());
    if !scale.is_finite() {
        return;
    }
    let transform = tiny_skia::Transform::from_row(
        scale,
        0.0,
        0.0,
        -scale,
        area.x() + area.width() / 2.0 - (bounds.left() + bounds.width() / 2.0) * scale,
        area.y() + area.height() / 2.0 + (bounds.top() + bounds.height() / 2.0) * scale,
    );
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(0x2B, 0x2A, 0x35, 0xFF);
    pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, transform, None);
}

fn font_sample(source: &Path, class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    let data = read_capped(open(source)?, MAX_FONT)?;
    let face = ttf_parser::Face::parse(&data, 0).map_err(decode_error)?;
    let headline = FONT_SAMPLES
        .iter()
        .find_map(|sample| text_outline(&face, sample))
        .ok_or(ThumbError::Unsupported)?;

    // A 112 × 100 card scaled to the class.
    let unit = class.long_edge() as f32 / 112.0;
    let (width, height) = (class.long_edge(), (100.0 * unit).round() as u32);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| ThumbError::Decode("invalid card size".to_owned()))?;
    pixmap.fill(tiny_skia::Color::from_rgba8(0xF8, 0xF6, 0xF0, 0xFF));
    let area = |x: f32, y: f32, w: f32, h: f32| {
        tiny_skia::Rect::from_xywh(x * unit, y * unit, w * unit, h * unit)
            .ok_or_else(|| ThumbError::Decode("invalid card area".to_owned()))
    };
    // The bottom stays clear for the extension label the views add. The alphabet would be
    // unreadable in the smallest class.
    if class == ThumbClass::Px128 {
        draw_fitted(&mut pixmap, &headline, area(16.0, 14.0, 80.0, 52.0)?);
    } else {
        draw_fitted(&mut pixmap, &headline, area(18.0, 13.0, 76.0, 42.0)?);
        if let Some(alphabet) = text_outline(&face, "abcdefghijklm") {
            draw_fitted(&mut pixmap, &alphabet, area(16.0, 62.0, 80.0, 11.0)?);
        }
    }
    // Every pixel is opaque, so premultiplied and straight alpha agree.
    let image = image::RgbaImage::from_raw(width, height, pixmap.take())
        .ok_or_else(|| ThumbError::Decode("card buffer mismatch".to_owned()))?;
    encode_png(image)
}

// --- Photos ---------------------------------------------------------------------------

#[cfg(windows)]
fn photo(source: &Path, class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    let (width, height, rgba) = cajonera_winshare::shell_thumbnail(source, class.long_edge())
        .map_err(|_| ThumbError::Unsupported)?;
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| ThumbError::Decode("shell thumbnail buffer mismatch".to_owned()))?;
    encode_png(resize_to_rgba(image.into(), class)?)
}

#[cfg(not(windows))]
fn photo(_source: &Path, _class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    Err(ThumbError::Unsupported)
}

// --- Programs -------------------------------------------------------------------------

#[cfg(windows)]
fn program_icon(source: &Path, class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    let (width, height, rgba) = cajonera_winshare::shell_icon(source, class.long_edge())
        .map_err(|_| ThumbError::Unsupported)?;
    let mut image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| ThumbError::Decode("shell icon buffer mismatch".to_owned()))?;
    // An icon without large sizes comes tiny inside an empty canvas.
    let visible = image.enumerate_pixels().filter(|(.., pixel)| pixel[3] > 0);
    let (left, top, right, bottom) = visible.fold(
        (width, height, 0, 0),
        |(left, top, right, bottom), (x, y, _)| {
            (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1))
        },
    );
    if right == 0 {
        return Err(ThumbError::Unsupported);
    }
    if (right - left).max(bottom - top) * 2 <= width.max(height) {
        image = image::imageops::crop_imm(&image, left, top, right - left, bottom - top).to_image();
    }
    encode_png(resize_to_rgba(image.into(), class)?)
}

#[cfg(not(windows))]
fn program_icon(_source: &Path, _class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    Err(ThumbError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumb::render_thumbnail;
    use std::io::Write;
    use std::path::PathBuf;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([200, 40, 40, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn render(path: &Path) -> Result<RenderedThumb, ThumbError> {
        render_thumbnail(path, ThumbClass::Px128, &DecodeLimits::default(), &|| false)
    }

    fn fixture(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        (dir, path)
    }

    /// A one-page PDF of `width` × `height` points with a red lower half.
    fn pdf(width: u32, height: u32) -> Vec<u8> {
        let content = format!("1 0 0 rg 0 0 {width} {} re f", height / 2);
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>"
            ),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ];
        let mut out = "%PDF-1.4\n".to_owned();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
        }
        let xref = out.len();
        out += "xref\n0 5\n0000000000 65535 f \n";
        for offset in offsets {
            out += &format!("{offset:010} 00000 n \n");
        }
        out += &format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        out.into_bytes()
    }

    #[test]
    fn pdf_shows_its_first_page_upright() {
        let (_dir, path) = fixture("page.pdf");
        std::fs::write(&path, pdf(300, 600)).unwrap();
        let thumb = render(&path).unwrap();
        assert_eq!((thumb.width, thumb.height), (64, 128));
        let pixel = |x: usize, y: usize| &thumb.rgba[(y * 64 + x) * 4..][..4];
        assert_eq!(pixel(32, 20), [255, 255, 255, 255]);
        assert_eq!(pixel(32, 110), [255, 0, 0, 255]);
    }

    #[test]
    fn damaged_documents_fail_without_panicking() {
        for name in [
            "a.pdf", "a.epub", "a.cbz", "a.cbr", "a.ttf", "a.mp3", "a.flac", "a.psd",
        ] {
            let (_dir, path) = fixture(name);
            for bytes in [&b""[..], &b"not really that format"[..], &[0xFF; 4096][..]] {
                std::fs::write(&path, bytes).unwrap();
                assert!(render(&path).is_err(), "{name}");
            }
        }
    }

    #[test]
    fn epub_uses_the_declared_cover() {
        let container = br#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#;
        let (declared, other) = (png(60, 90), png(90, 60));
        for opf in [
            r#"<package><manifest><item id="x" href="img/my%20front.png" properties="cover-image"/></manifest></package>"#,
            r#"<package><metadata><meta name="cover" content="x"/></metadata><manifest><item id="x" href="./img/my%20front.png"/></manifest></package>"#,
        ] {
            let (_dir, path) = fixture("book.epub");
            write_zip(
                &path,
                &[
                    ("META-INF/container.xml", container),
                    ("OEBPS/book.opf", opf.as_bytes()),
                    ("OEBPS/a-cover.png", &other),
                    ("OEBPS/img/my front.png", &declared),
                ],
            );
            let thumb = render(&path).unwrap();
            assert_eq!((thumb.width, thumb.height), (60, 90));
        }
    }

    #[test]
    fn epub_without_metadata_falls_back_to_a_file_named_cover() {
        let (_dir, path) = fixture("book.epub");
        write_zip(
            &path,
            &[("a.png", &png(10, 10)), ("Cover.png", &png(20, 30))],
        );
        assert_eq!(render(&path).unwrap().height, 30);
        write_zip(&path, &[("a.png", &png(10, 10))]);
        assert!(matches!(render(&path), Err(ThumbError::Unsupported)));
    }

    #[test]
    fn comic_uses_its_first_page_and_ignores_resource_forks() {
        let (_dir, path) = fixture("comic.cbz");
        write_zip(
            &path,
            &[
                ("p/02.png", &png(30, 10)),
                ("p/01.png", &png(20, 30)),
                ("__MACOSX/p/._01.png", b"fork"),
            ],
        );
        assert_eq!(render(&path).unwrap().height, 30);
    }

    #[test]
    fn a_zip_comic_with_a_rar_name_still_opens() {
        let (_dir, path) = fixture("comic.cbr");
        write_zip(&path, &[("01.png", &png(20, 30))]);
        assert_eq!(render(&path).unwrap().height, 30);
    }

    #[test]
    fn tar_patterns_match_names_the_listing_changed() {
        assert_eq!(tar_pattern("Vol 1/p-01.jpg"), "Vol 1/p-01.jpg");
        assert_eq!(tar_pattern("p\\303\\241g[1]?.jpg"), "p*g*1*.jpg");
        assert_eq!(tar_pattern("página.jpg"), "p*gina.jpg");
    }

    #[test]
    fn photoshop_uses_the_stored_preview() {
        let mut jpeg = Cursor::new(Vec::new());
        image::RgbImage::new(50, 40)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let mut preview = vec![0; 28];
        preview.extend(jpeg.into_inner());

        let mut resources = Vec::new();
        // An unrelated resource with an odd name and an odd size comes first.
        for (id, name, data) in [(1005u16, &b"abc"[..], &[7u8; 5][..]), (1036, b"", &preview)] {
            resources.extend(b"8BIM");
            resources.extend(id.to_be_bytes());
            resources.push(name.len() as u8);
            resources.extend(name);
            if name.len() % 2 == 0 {
                resources.push(0);
            }
            resources.extend((data.len() as u32).to_be_bytes());
            resources.extend(data);
            if data.len() % 2 == 1 {
                resources.push(0);
            }
        }
        let mut file = b"8BPS".to_vec();
        file.extend([0; 22]);
        file.extend([0; 4]);
        file.extend((resources.len() as u32).to_be_bytes());
        file.extend(&resources);
        let (_dir, path) = fixture("poster.psd");
        std::fs::write(&path, &file).unwrap();
        let thumb = render(&path).unwrap();
        assert_eq!((thumb.width, thumb.height), (50, 40));
    }

    #[test]
    fn audio_shows_its_embedded_cover() {
        // ID3v2.3 with one APIC frame, followed by a silent MPEG frame.
        let cover = png(40, 40);
        let mut frame = b"\0image/png\0\x03\0".to_vec();
        frame.extend_from_slice(&cover);
        let mut tag = b"APIC".to_vec();
        tag.extend_from_slice(&(frame.len() as u32).to_be_bytes());
        tag.extend_from_slice(&[0, 0]);
        tag.extend_from_slice(&frame);
        let size = tag.len() as u32;
        let mut file = b"ID3\x03\0\0".to_vec();
        file.extend((0..4).rev().map(|i| ((size >> (7 * i)) & 0x7F) as u8));
        file.extend_from_slice(&tag);
        for _ in 0..4 {
            file.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            file.extend_from_slice(&[0; 413]);
        }
        let (_dir, path) = fixture("song.mp3");
        std::fs::write(&path, file).unwrap();
        assert_eq!(render(&path).unwrap().width, 40);
    }

    #[test]
    fn hrefs_resolve_inside_the_archive() {
        assert_eq!(join_href("OEBPS", "../img/a%20b.png"), "img/a b.png");
        assert_eq!(join_href("", "cover.jpg"), "cover.jpg");
        assert_eq!(join_href("a/b", "./c%zz.png"), "a/b/c%zz.png");
    }

    /// Set CAJONERA_TEST_DOCUMENTS to a folder of samples and CAJONERA_TEST_OUTPUT to a
    /// folder for the PNGs.
    #[test]
    #[ignore = "requires local documents"]
    fn renders_real_documents() {
        let dir = std::env::var_os("CAJONERA_TEST_DOCUMENTS").expect("sample folder");
        let out = PathBuf::from(std::env::var_os("CAJONERA_TEST_OUTPUT").expect("output folder"));
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if DocumentKind::of(&path).is_none() {
                continue;
            }
            let start = std::time::Instant::now();
            let result =
                render_thumbnail(&path, ThumbClass::Px256, &DecodeLimits::default(), &|| {
                    false
                });
            println!(
                "{:?} {:?} {:?}",
                path.extension().unwrap(),
                start.elapsed(),
                result.as_ref().map(|t| (t.width, t.height))
            );
            if let Ok(thumb) = result {
                let name = format!("{}.png", entry.file_name().to_string_lossy());
                std::fs::write(out.join(name), thumb.bytes).unwrap();
            }
        }
    }
}
