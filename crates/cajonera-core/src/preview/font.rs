//! Off-thread font specimen rendering for `.ttf`, `.otf`, `.ttc`, `.woff`, and `.woff2`.
//!
//! Reads font metadata (family, subfamily, glyph count) and rasterizes multi-size
//! typographic samples (64 pt, 32 pt, 16 pt + digits/symbols) using `ttf-parser` and
//! `resvg::tiny_skia` without blocking the UI thread.

use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use flate2::read::ZlibDecoder;
use resvg::tiny_skia;

use crate::ids::CancelToken;

use super::PreviewError;

/// Maximum font file size read for specimen preview (64 MiB).
pub const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum decompressed SFNT size when unpacking WOFF 1.0 (64 MiB).
const MAX_UNPACKED_FONT_BYTES: usize = 64 * 1024 * 1024;

/// Foreground color used to rasterize font specimen lines onto a transparent canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSampleColors {
    /// Primary ink RGBA for the rendered glyphs.
    pub ink: [u8; 4],
}

impl FontSampleColors {
    /// Default ink for Cajonera Dark (`#F0F1FB`).
    pub const fn dark() -> Self {
        Self {
            ink: [0xF0, 0xF1, 0xFB, 0xFF],
        }
    }

    /// Default ink for Cajonera Light (`#29272B`).
    pub const fn light() -> Self {
        Self {
            ink: [0x29, 0x27, 0x2B, 0xFF],
        }
    }
}

/// Standard specimen point sizes rendered for every font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontSampleSize {
    /// 64 pt display headline.
    Pt64,
    /// 32 pt medium sample sentence.
    Pt32,
    /// 16 pt body sample sentence.
    Pt16,
    /// 18 pt digits and punctuation symbols.
    Symbols,
}

impl FontSampleSize {
    /// Point size in logical pixels.
    pub const fn pt(self) -> u16 {
        match self {
            Self::Pt64 => 64,
            Self::Pt32 => 32,
            Self::Pt16 => 16,
            Self::Symbols => 18,
        }
    }
}

/// One rasterized specimen line (straight RGBA pixels on a transparent background).
#[derive(Clone, Debug)]
pub struct FontSpecimenLine {
    /// Semantic size band.
    pub kind: FontSampleSize,
    /// Point size rendered.
    pub size_pt: u16,
    /// Sample string that was rasterized.
    pub sample_text: String,
    /// Bitmap width in physical pixels.
    pub width: u32,
    /// Bitmap height in physical pixels.
    pub height: u32,
    /// Straight RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

/// Complete font specimen payload ready for Quick Look and the Preview panel.
#[derive(Clone, Debug)]
pub struct FontSpecimen {
    /// Font family name (from the `name` table, or filename stem fallback).
    pub family: String,
    /// Subfamily / style (e.g. `"Regular"`, `"Bold Italic"`), if declared.
    pub subfamily: Option<String>,
    /// Short format tag (`"TTF"`, `"OTF"`, `"TTC"`, `"WOFF"`, `"WOFF2"`).
    pub format: &'static str,
    /// Total number of glyphs in the first face.
    pub glyph_count: u16,
    /// Number of faces in a collection (`.ttc`), or 1 for single-face fonts.
    pub face_count: u32,
    /// Physical pixels per point of the strips.
    pub scale: f32,
    /// Rasterized sample strips (64 pt, 32 pt, 16 pt, digits/symbols).
    pub lines: Vec<FontSpecimenLine>,
}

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

/// Loads `path` and renders a multi-size typographic specimen off-thread, in strips up to
/// `target_width` points wide with `scale` pixels per point.
pub fn render_font_specimen(
    path: &Path,
    target_width: u32,
    scale: f32,
    colors: FontSampleColors,
    cancel: &CancelToken,
) -> Result<FontSpecimen, PreviewError> {
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let format = match ext.as_str() {
        "ttf" => "TTF",
        "otf" => "OTF",
        "ttc" => "TTC",
        "woff" => "WOFF",
        "woff2" => "WOFF2",
        _ => return Err(PreviewError::Unavailable),
    };

    let meta = std::fs::metadata(path).map_err(|e| PreviewError::Failed(e.to_string()))?;
    if meta.len() > MAX_FONT_BYTES {
        return Err(PreviewError::TooLarge(meta.len()));
    }
    let mut raw = Vec::with_capacity(meta.len().min(MAX_FONT_BYTES) as usize);
    File::open(path)
        .map_err(|e| PreviewError::Failed(e.to_string()))?
        .take(MAX_FONT_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| PreviewError::Failed(e.to_string()))?;
    if raw.len() as u64 > MAX_FONT_BYTES {
        return Err(PreviewError::TooLarge(raw.len() as u64));
    }
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }

    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Font")
        .to_owned();

    catch_unwind(AssertUnwindSafe(|| {
        let sfnt = unpack_font_bytes(raw)?;
        render_sfnt_specimen(
            sfnt,
            &fallback_name,
            format,
            target_width,
            scale,
            colors,
            cancel,
        )
    }))
    .unwrap_or_else(|_| Err(PreviewError::Failed("font parser panicked".into())))
}

/// Turns a WOFF or WOFF2 file into the TTF/OTF data inside; other fonts stay as they are.
fn unpack_font_bytes(raw: Vec<u8>) -> Result<Vec<u8>, PreviewError> {
    match raw.get(..4) {
        Some(b"wOFF") => unpack_woff1(&raw),
        // It bounds the unpacked size (128 MiB) and the compression ratio by itself.
        Some(b"wOF2") => wuff::decompress_woff2(&raw).map_err(|_| PreviewError::Unavailable),
        Some(_) => Ok(raw),
        None => Err(PreviewError::Unavailable),
    }
}

/// Unpacks a WOFF 1.0 container into a standard SFNT (TTF/OTF) byte buffer.
pub(crate) fn unpack_woff1(raw: &[u8]) -> Result<Vec<u8>, PreviewError> {
    if raw.len() < 44 || &raw[0..4] != b"wOFF" {
        return Err(PreviewError::Unavailable);
    }
    let u16_be = |off: usize| u16::from_be_bytes([raw[off], raw[off + 1]]);
    let u32_be =
        |off: usize| u32::from_be_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);

    let flavor = u32_be(4);
    let num_tables = usize::from(u16_be(12));
    if num_tables == 0 || num_tables > 512 {
        return Err(PreviewError::Unavailable);
    }
    let dir_end = 44usize
        .checked_add(num_tables * 20)
        .ok_or(PreviewError::Unavailable)?;
    if raw.len() < dir_end {
        return Err(PreviewError::Unavailable);
    }

    struct TableInfo<'a> {
        tag: [u8; 4],
        checksum: u32,
        orig_len: usize,
        compressed: bool,
        slice: &'a [u8],
    }

    let mut tables = Vec::with_capacity(num_tables);
    let mut total_unpacked = 12usize + num_tables * 16;
    for i in 0..num_tables {
        let off = 44 + i * 20;
        let tag = [raw[off], raw[off + 1], raw[off + 2], raw[off + 3]];
        let offset = u32_be(off + 4) as usize;
        let comp_len = u32_be(off + 8) as usize;
        let orig_len = u32_be(off + 12) as usize;
        let checksum = u32_be(off + 16);
        let end = offset
            .checked_add(comp_len)
            .ok_or(PreviewError::Unavailable)?;
        if end > raw.len() || comp_len > orig_len {
            return Err(PreviewError::Unavailable);
        }
        let padded = orig_len.checked_add(3).ok_or(PreviewError::Unavailable)? & !3;
        total_unpacked = total_unpacked
            .checked_add(padded)
            .ok_or(PreviewError::TooLarge(MAX_FONT_BYTES))?;
        if total_unpacked > MAX_UNPACKED_FONT_BYTES {
            return Err(PreviewError::TooLarge(total_unpacked as u64));
        }
        tables.push(TableInfo {
            tag,
            checksum,
            orig_len,
            compressed: comp_len < orig_len,
            slice: &raw[offset..end],
        });
    }

    let mut sfnt = Vec::with_capacity(total_unpacked);
    let max_pow2 = (num_tables as u16).ilog2();
    let search_range = (1u16 << max_pow2) * 16;
    let entry_selector = max_pow2 as u16;
    let range_shift = (num_tables as u16) * 16 - search_range;

    sfnt.extend_from_slice(&flavor.to_be_bytes());
    sfnt.extend_from_slice(&(num_tables as u16).to_be_bytes());
    sfnt.extend_from_slice(&search_range.to_be_bytes());
    sfnt.extend_from_slice(&entry_selector.to_be_bytes());
    sfnt.extend_from_slice(&range_shift.to_be_bytes());

    let mut data_offset = 12 + num_tables * 16;
    for table in &tables {
        sfnt.extend_from_slice(&table.tag);
        sfnt.extend_from_slice(&table.checksum.to_be_bytes());
        sfnt.extend_from_slice(&(data_offset as u32).to_be_bytes());
        sfnt.extend_from_slice(&(table.orig_len as u32).to_be_bytes());
        let padded = (table.orig_len + 3) & !3;
        data_offset += padded;
    }

    for table in &tables {
        if table.compressed {
            let decoder = ZlibDecoder::new(table.slice);
            let mut buf = Vec::with_capacity(table.orig_len);
            decoder
                .take(table.orig_len as u64 + 1)
                .read_to_end(&mut buf)
                .map_err(|_| PreviewError::Unavailable)?;
            if buf.len() != table.orig_len {
                return Err(PreviewError::Unavailable);
            }
            sfnt.extend_from_slice(&buf);
        } else {
            sfnt.extend_from_slice(table.slice);
        }
        while sfnt.len() % 4 != 0 {
            sfnt.push(0);
        }
    }

    Ok(sfnt)
}

fn render_sfnt_specimen(
    sfnt: Vec<u8>,
    fallback_name: &str,
    format: &'static str,
    target_width: u32,
    scale: f32,
    colors: FontSampleColors,
    cancel: &CancelToken,
) -> Result<FontSpecimen, PreviewError> {
    let face_count = ttf_parser::fonts_in_collection(&sfnt).unwrap_or(1);
    let face =
        ttf_parser::Face::parse(&sfnt, 0).map_err(|e| PreviewError::Failed(e.to_string()))?;

    let family = read_name(&face, ttf_parser::name_id::TYPOGRAPHIC_FAMILY)
        .or_else(|| read_name(&face, ttf_parser::name_id::FAMILY))
        .unwrap_or_else(|| fallback_name.to_owned());
    let subfamily = read_name(&face, ttf_parser::name_id::TYPOGRAPHIC_SUBFAMILY)
        .or_else(|| read_name(&face, ttf_parser::name_id::SUBFAMILY));

    let (headline, sentence, symbols) = pick_sample_strings(&face);
    let width = target_width.clamp(200, 960);
    let scale = scale.clamp(1.0, 4.0);
    let shaping =
        harfrust::Font::new(sfnt.clone(), 0).ok_or(PreviewError::Failed("no font".into()))?;

    let specs = [
        (FontSampleSize::Pt64, headline),
        (FontSampleSize::Pt32, sentence.clone()),
        (FontSampleSize::Pt16, sentence),
        (FontSampleSize::Symbols, symbols),
    ];

    let mut lines = Vec::new();
    for (kind, text) in specs {
        if cancel.is_cancelled() {
            return Err(PreviewError::Cancelled);
        }
        if text.is_empty() {
            continue;
        }
        if let Some(line) = rasterize_line(&face, &shaping, kind, &text, width, scale, colors) {
            lines.push(line);
        }
    }

    if lines.is_empty() {
        return Err(PreviewError::Unavailable);
    }

    Ok(FontSpecimen {
        family,
        subfamily,
        format,
        glyph_count: face.number_of_glyphs(),
        face_count,
        scale,
        lines,
    })
}

fn read_name(face: &ttf_parser::Face<'_>, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .filter(|name| name.name_id == id && name.is_unicode())
        .find_map(|name| {
            let s = name.to_string()?;
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
}

fn glyph_index(face: &ttf_parser::Face<'_>, ch: char) -> Option<ttf_parser::GlyphId> {
    face.glyph_index(ch).or_else(|| {
        let code = 0xF000 + u32::from(u8::try_from(ch).ok()?);
        face.tables()
            .cmap?
            .subtables
            .into_iter()
            .find_map(|subtable| subtable.glyph_index(code))
    })
}

/// How many of the visible characters of `text` the font can draw, and how many there are.
fn coverage(face: &ttf_parser::Face<'_>, text: &str) -> (usize, usize) {
    let visible = text.chars().filter(|c| !c.is_whitespace());
    let drawn = visible.clone().filter(|&ch| {
        glyph_index(face, ch).is_some_and(|gid| face.glyph_bounding_box(gid).is_some())
    });
    (drawn.count(), visible.count())
}

/// Picks headline, sample sentence, and digits/symbols matching the font's script coverage.
fn pick_sample_strings(face: &ttf_parser::Face<'_>) -> (String, String, String) {
    /// Fonts for these scripts also carry Latin letters, so they are looked for first and
    /// need every character. Chinese and Korean fonts include kana too, so Japanese is after them.
    const EAST_ASIAN: [(&str, &str); 4] = [
        ("Aa 天地玄黄", "天地玄黄 宇宙洪荒 字体预览示例"),
        ("Aa 가나다라", "다람쥐 헌 쳇바퀴에 타고파"),
        ("Aa あア永字", "いろはにほへと ちりぬるを 永遠の書体"),
        ("Aa 天地玄黃", "天地玄黃 宇宙洪荒 字體預覽示例"),
    ];
    const SCRIPTS: [(&str, &str); 6] = [
        ("AaBbCcDd", "The quick brown fox jumps over the lazy dog."),
        ("АаБбВвГг", "Съешь ещё этих мягких французских булок."),
        ("ΑαΒβΓγΔδ", "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία."),
        ("אבגדהו", "דג סקרן שט בים מאוכזב"),
        ("أبجد هوز", "أبجد هوز حطي كلمن سعفص قرشت"),
        ("कखगघङ", "कखगघङ चछजझञ टठडढण तथदधन"),
    ];

    let covers_all = |text: &str| {
        let (drawn, visible) = coverage(face, text);
        drawn == visible
    };
    let covers_most = |text: &str| {
        let (drawn, visible) = coverage(face, text);
        drawn * 4 >= visible * 3
    };
    let (headline, sentence) = EAST_ASIAN
        .iter()
        .find(|(_, sentence)| covers_all(sentence))
        .or_else(|| SCRIPTS.iter().find(|(_, sentence)| covers_most(sentence)))
        .or_else(|| SCRIPTS.iter().find(|(head, _)| covers_most(head)))
        .map(|(h, s)| ((*h).to_owned(), (*s).to_owned()))
        .unwrap_or_else(|| {
            // Symbol and display fonts: the first printable characters they can draw.
            let found: String = ('!'..='~')
                .filter(|ch| coverage(face, ch.encode_utf8(&mut [0; 4])).0 == 1)
                .take(24)
                .collect();
            (found.chars().take(8).collect(), found)
        });

    let symbols: String = "0123456789  !@#$%&*()[]{}+-=/.,:;?"
        .chars()
        .filter(|&ch| ch == ' ' || glyph_index(face, ch).is_some())
        .collect();

    (headline, sentence, symbols.trim().to_owned())
}

/// A glyph and its origin on the line, in font units.
type PlacedGlyph = (ttf_parser::GlyphId, f32, f32);

/// Glyphs of `text` in drawing order, and the line's length in font units. Shaping joins
/// Arabic letters, orders right-to-left text and applies kerning.
fn shape_line(font: &harfrust::Font, text: &str) -> Option<(Vec<PlacedGlyph>, f32)> {
    let mut buffer = harfrust::Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    harfrust::shape(
        &harfrust::ShaperFont::new(font),
        &mut buffer,
        harfrust::ShapeOptions::new(),
    )
    .ok()?;
    let mut x = 0.0;
    let glyphs = buffer
        .glyph_infos()
        .iter()
        .zip(buffer.glyph_positions())
        .filter_map(|(info, pos)| {
            let origin = (x + pos.x_offset as f32, pos.y_offset as f32);
            x += pos.x_advance as f32;
            let id = u16::try_from(info.glyph_id).ok().filter(|&id| id != 0)?;
            Some((ttf_parser::GlyphId(id), origin.0, origin.1))
        })
        .collect();
    Some((glyphs, x))
}

fn rasterize_line(
    face: &ttf_parser::Face<'_>,
    shaping: &harfrust::Font,
    kind: FontSampleSize,
    text: &str,
    max_width: u32,
    pixels_per_point: f32,
    colors: FontSampleColors,
) -> Option<FontSpecimenLine> {
    /// Room for strokes that reach past the line's box, in points.
    const PAD: f32 = 4.0;

    let upem = f32::from(face.units_per_em().max(1));
    let size_pt = kind.pt();
    let scale = f32::from(size_pt) * pixels_per_point / upem;
    let pad = PAD * pixels_per_point;
    let max_px = max_width as f32 * pixels_per_point;
    let ascender = f32::from(face.ascender()).max(upem * 0.75);
    let descender = f32::from(face.descender()).min(-upem * 0.2);

    // Whole words that fit, or letters when the first word alone is too long.
    let mut text = text;
    let (glyphs, length) = loop {
        let (glyphs, length) = shape_line(shaping, text)?;
        if length * scale + pad * 2.0 <= max_px {
            break (glyphs, length);
        }
        text = match text.trim_end().rsplit_once(' ') {
            Some((head, _)) => head,
            None => &text[..text.char_indices().next_back()?.0],
        };
    };

    let mut builder = tiny_skia::PathBuilder::new();
    for (id, x, y) in glyphs {
        let mut outline = Outline(tiny_skia::PathBuilder::new());
        if face.outline_glyph(id, &mut outline).is_some()
            && let Some(glyph) = outline.0.finish()
            && let Some(glyph) = glyph.transform(tiny_skia::Transform::from_translate(x, y))
        {
            builder.push_path(&glyph);
        }
    }
    let path = builder.finish()?;
    let height = ((ascender - descender) * scale + pad * 2.0)
        .ceil()
        .clamp(16.0, 200.0 * pixels_per_point) as u32;
    let width = (length * scale + pad * 2.0).ceil().max(1.0) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    let baseline_y = pad + ascender * scale;
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, -scale, pad, baseline_y);

    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color_rgba8(colors.ink[0], colors.ink[1], colors.ink[2], colors.ink[3]);
    pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, transform, None);

    // Convert premultiplied RGBA from tiny-skia to straight RGBA for Rune's Pixels::from_rgba.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let a_u16 = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
        }
    }

    Some(FontSpecimenLine {
        kind,
        size_pt,
        sample_text: text.to_owned(),
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    /// Finds any real `.ttf`/`.otf` system font on Windows, Linux, or macOS for testing.
    fn find_system_font() -> Option<std::path::PathBuf> {
        let candidates = [
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\consola.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ];
        candidates
            .iter()
            .map(std::path::PathBuf::from)
            .find(|p| p.is_file())
    }

    #[test]
    fn renders_multi_size_specimen_from_real_font_and_woff1() {
        let Some(font_path) = find_system_font() else {
            return;
        };
        let specimen = render_font_specimen(
            &font_path,
            600,
            1.0,
            FontSampleColors::dark(),
            &CancelToken::default(),
        )
        .unwrap();
        assert!(!specimen.family.is_empty());
        assert!(specimen.glyph_count > 0);
        let sizes: Vec<u16> = specimen.lines.iter().map(|l| l.size_pt).collect();
        assert!(sizes.contains(&64));
        assert!(sizes.contains(&32));
        assert!(sizes.contains(&16));
        for line in &specimen.lines {
            assert_eq!(line.rgba.len(), (line.width * line.height * 4) as usize);
            assert!(
                line.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                "expected visible glyphs for {}pt",
                line.size_pt
            );
        }

        // Also verify WOFF 1.0 wrapping/unpacking round-trip on single-face TTF/OTF.
        let sfnt = std::fs::read(&font_path).unwrap();
        if &sfnt[0..4] != b"ttcf" {
            let woff = wrap_sfnt_as_woff1(&sfnt);
            let dir = tempfile::tempdir().unwrap();
            let woff_path = dir.path().join("wrapped.woff");
            std::fs::write(&woff_path, &woff).unwrap();
            let woff_specimen = render_font_specimen(
                &woff_path,
                480,
                2.0,
                FontSampleColors::light(),
                &CancelToken::default(),
            )
            .unwrap();
            assert_eq!(woff_specimen.format, "WOFF");
            assert_eq!(woff_specimen.family, specimen.family);
            assert!(!woff_specimen.lines.is_empty());
        }
    }

    #[test]
    fn reads_woff2_and_draws_at_the_display_scale() {
        // A box for each letter and digit, 0.4 em wide with an advance of 0.5 em.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("boxes.woff2");
        std::fs::write(&path, include_bytes!("testdata/boxes.woff2")).unwrap();
        let render = |scale| {
            let (ink, cancel) = (FontSampleColors::dark(), CancelToken::default());
            render_font_specimen(&path, 660, scale, ink, &cancel).unwrap()
        };
        let (once, twice) = (render(1.0), render(2.0));
        assert_eq!(
            (once.format, once.family.as_str()),
            ("WOFF2", "Cajonera Boxes")
        );
        // Eight letters of 32 points and the padding.
        assert_eq!(once.lines[0].width, 8 * 32 + 8);
        assert_eq!(twice.lines[0].width, 2 * once.lines[0].width);
        assert_eq!(twice.lines[0].height, 2 * once.lines[0].height);
        // The sentence is longer than the strip: it loses whole words.
        assert!(once.lines.iter().all(|line| line.width <= 660));
    }

    #[test]
    fn rejects_corrupt_font_files_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["bad.ttf", "bad.otf", "bad.woff", "bad.woff2"] {
            let p = dir.path().join(name);
            std::fs::write(&p, b"not a valid font file").unwrap();
            assert!(
                render_font_specimen(
                    &p,
                    400,
                    1.0,
                    FontSampleColors::dark(),
                    &CancelToken::default()
                )
                .is_err(),
                "{name}"
            );
        }
    }

    fn wrap_sfnt_as_woff1(sfnt: &[u8]) -> Vec<u8> {
        let num_tables = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
        let mut comp_tables = Vec::with_capacity(num_tables);
        for i in 0..num_tables {
            let off = 12 + i * 16;
            let tag = [sfnt[off], sfnt[off + 1], sfnt[off + 2], sfnt[off + 3]];
            let checksum =
                u32::from_be_bytes([sfnt[off + 4], sfnt[off + 5], sfnt[off + 6], sfnt[off + 7]]);
            let offset =
                u32::from_be_bytes([sfnt[off + 8], sfnt[off + 9], sfnt[off + 10], sfnt[off + 11]])
                    as usize;
            let length = u32::from_be_bytes([
                sfnt[off + 12],
                sfnt[off + 13],
                sfnt[off + 14],
                sfnt[off + 15],
            ]) as usize;
            let orig = &sfnt[offset..offset + length];
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(orig).unwrap();
            let deflated = enc.finish().unwrap();
            let stored = if deflated.len() < orig.len() {
                deflated
            } else {
                orig.to_vec()
            };
            comp_tables.push((tag, checksum, length, stored));
        }

        let mut out = Vec::new();
        out.extend_from_slice(b"wOFF");
        out.extend_from_slice(&sfnt[0..4]); // flavor
        out.extend_from_slice(&0u32.to_be_bytes()); // length placeholder
        out.extend_from_slice(&(num_tables as u16).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes()); // reserved
        out.extend_from_slice(&(sfnt.len() as u32).to_be_bytes()); // totalSfntSize
        out.extend_from_slice(&[0u8; 24]); // major/minor + meta + priv

        let mut data_off = 44 + num_tables * 20;
        for (tag, checksum, orig_len, stored) in &comp_tables {
            out.extend_from_slice(tag);
            out.extend_from_slice(&(data_off as u32).to_be_bytes());
            out.extend_from_slice(&(stored.len() as u32).to_be_bytes());
            out.extend_from_slice(&(*orig_len as u32).to_be_bytes());
            out.extend_from_slice(&checksum.to_be_bytes());
            data_off += (stored.len() + 3) & !3;
        }
        for (_, _, _, stored) in &comp_tables {
            out.extend_from_slice(stored);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        let total_len = out.len() as u32;
        out[8..12].copy_from_slice(&total_len.to_be_bytes());
        out
    }
}
