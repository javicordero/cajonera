//! Decode, orient, resize and encode one thumbnail.
//!
//! Every decoder is treated as hostile input: the source size is capped by a limited
//! reader, dimensions/pixels are checked from the header before decoding and again with
//! \`image::Limits\`, and only PNG output is produced. SVG goes through \`resvg\`/\`usvg\`
//! with a resolver that refuses every external resource (only inline data URIs load).

use std::cell::RefCell;
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::metadata::Orientation;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, ImageFormat, ImageReader};
use resvg::{tiny_skia, usvg};

use crate::events::ThumbClass;

use super::document::{DocumentKind, render_document};
use super::video::{is_video_path, render_video};

/// Maximum width/height accepted from a decoder.
pub const DEFAULT_MAX_DIMENSION: u32 = 16_384;
/// Maximum total pixels accepted from a decoder (32 Mi pixels = 128 MiB of RGBA).
pub const DEFAULT_MAX_PIXELS: u64 = 32 * 1024 * 1024;
/// Maximum source file size read for a thumbnail.
pub const DEFAULT_MAX_SOURCE_BYTES: u64 = 100 * 1024 * 1024;

/// Hard limits applied before and during decoding.
#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    pub max_dimension: u32,
    pub max_pixels: u64,
    pub max_source_bytes: u64,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_dimension: DEFAULT_MAX_DIMENSION,
            max_pixels: DEFAULT_MAX_PIXELS,
            max_source_bytes: DEFAULT_MAX_SOURCE_BYTES,
        }
    }
}

/// A successfully rendered thumbnail: encoded PNG bytes (for disk cache) plus
/// already-decoded straight-alpha RGBA pixels (so the UI thread never runs a PNG decoder).
#[derive(Clone, Debug)]
pub struct RenderedThumb {
    pub bytes: Vec<u8>,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl RenderedThumb {
    /// Long edge in pixels (the thumbnail class never upscales).
    pub fn size(&self) -> u32 {
        self.width.max(self.height)
    }
}

/// Typed thumbnail failure. Any error means "show the MIME icon".
#[derive(Debug, thiserror::Error)]
pub enum ThumbError {
    #[error("unsupported image format")]
    Unsupported,
    #[error("the file is online-only; reading it would download it")]
    OnlineOnly,
    #[error("source file is too large")]
    SourceTooLarge,
    #[error("image dimensions exceed the configured limits")]
    DimensionsTooLarge,
    #[error("the source changed after the thumbnail was requested")]
    Stale,
    #[error("cancelled")]
    Cancelled,
    #[error("I/O error at {path}: {source}")]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("decode failed: {0}")]
    Decode(String),
    #[error("SVG render failed: {0}")]
    Svg(String),
    #[error("resize failed: {0}")]
    Resize(String),
    #[error("PNG encode failed: {0}")]
    Encode(String),
    #[error("failed to start a thumbnail worker: {0}")]
    Spawn(String),
}

impl ThumbError {
    pub(super) fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Worker function: validate → sniff → decode with limits → resize (never upscale)
/// → EXIF orientation → fast PNG encode (keeping RGBA pixels for immediate UI display).
///
/// \`is_cancelled\` is checked before decoding and after the decoder returns; a decode
/// already in flight is not interrupted (the caller drops its result by generation).
pub fn render_thumbnail(
    source: &Path,
    class: ThumbClass,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }

    // Checked before opening: a placeholder may be downloaded on open.
    let metadata = std::fs::metadata(source).map_err(|error| ThumbError::io(source, error))?;
    if crate::platform::is_online_only(&metadata) {
        return Err(ThumbError::OnlineOnly);
    }
    let mut file = File::open(source).map_err(|error| ThumbError::io(source, error))?;
    let metadata = file
        .metadata()
        .map_err(|error| ThumbError::io(source, error))?;
    if !metadata.is_file() {
        return Err(ThumbError::Unsupported);
    }
    if is_video_path(source) {
        return render_video(source, class, is_cancelled);
    }
    let document = DocumentKind::of(source);
    if metadata.len() > limits.max_source_bytes
        && !document.is_some_and(DocumentKind::reads_partially)
    {
        return Err(ThumbError::SourceTooLarge);
    }
    if let Some(kind) = document {
        return render_document(source, kind, class, limits, is_cancelled);
    }

    let head = read_head_from(&mut file, 1024).map_err(|error| ThumbError::io(source, error))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ThumbError::io(source, error))?;
    if looks_like_svg(source, &head) {
        return render_svg(source, file, class, limits, is_cancelled);
    }
    render_raster(source, file, &head, class, limits, is_cancelled)
}

fn read_head_from(file: &mut File, max: usize) -> io::Result<Vec<u8>> {
    let mut head = vec![0u8; max];
    let read = file.read(&mut head)?;
    head.truncate(read);
    Ok(head)
}

fn looks_like_svg(path: &Path, head: &[u8]) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "svg" | "svgz") {
        return true;
    }
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start();
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && text.contains("<svg"))
}

fn render_raster(
    source: &Path,
    mut file: File,
    head: &[u8],
    class: ThumbClass,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    precheck_dimensions(head, limits)?;

    // Fast path for large JPEGs with a high-enough EXIF embedded thumbnail:
    // avoids decoding a 12-48 MP photo just to produce a 128-256 px thumbnail.
    if head.len() >= 2 && head[0] == 0xFF && head[1] == 0xD8 {
        if let Some(rendered) = try_jpeg_exif_thumbnail(&mut file, class, limits, is_cancelled) {
            return Ok(rendered);
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|error| ThumbError::io(source, error))?;
    }

    let capped = CappedFile::new(file, limits.max_source_bytes.saturating_add(1));
    let mut reader = ImageReader::new(BufReader::new(capped))
        .with_guessed_format()
        .map_err(|error| ThumbError::io(source, error))?;
    if reader.format().is_none() {
        return Err(ThumbError::Unsupported);
    }

    let mut image_limits = image::Limits::default();
    image_limits.max_image_width = Some(limits.max_dimension);
    image_limits.max_image_height = Some(limits.max_dimension);
    image_limits.max_alloc = Some(limits.max_pixels.saturating_mul(4).max(1024));
    reader.limits(image_limits);

    let mut decoder = reader.into_decoder().map_err(classify_image_error)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(ThumbError::Decode("zero-sized image".to_owned()));
    }
    if width > limits.max_dimension
        || height > limits.max_dimension
        || u64::from(width) * u64::from(height) > limits.max_pixels
    {
        return Err(ThumbError::DimensionsTooLarge);
    }
    // Read EXIF orientation from the already-open decoder instead of reopening
    // the file and scanning up to max_source_bytes a second time.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);

    let decoded = DynamicImage::from_decoder(decoder).map_err(classify_image_error)?;
    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }

    // Resize BEFORE applying EXIF orientation: `fit_dimensions` fits the long
    // edge, which is invariant under 90/270-degree rotations, so orienting the
    // small thumbnail instead of the full-resolution source avoids transposing
    // tens of megabytes of pixels.
    let resized = resize_to_rgba(decoded, class)?;
    let oriented = if orientation != Orientation::NoTransforms {
        let mut img = DynamicImage::ImageRgba8(resized);
        img.apply_orientation(orientation);
        img.into_rgba8()
    } else {
        resized
    };
    encode_png(oriented)
}

/// Attempts to decode an EXIF-embedded JPEG thumbnail (IFD1) when it is large enough
/// for `class` and matches the primary image's aspect ratio.
fn try_jpeg_exif_thumbnail(
    file: &mut File,
    class: ThumbClass,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<RenderedThumb> {
    // Only read the first 128 KiB where JPEG APP1/EXIF headers live.
    const EXIF_PREFIX_CAP: usize = 128 * 1024;
    let mut prefix = Vec::with_capacity(16 * 1024);
    file.by_ref()
        .take(EXIF_PREFIX_CAP as u64)
        .read_to_end(&mut prefix)
        .ok()?;
    let (full_w, full_h) = jpeg_dimensions(&prefix)?;
    if full_w == 0 || full_h == 0 {
        return None;
    }
    if full_w > limits.max_dimension
        || full_h > limits.max_dimension
        || u64::from(full_w) * u64::from(full_h) > limits.max_pixels
    {
        return None;
    }
    // Small JPEGs decode fast already; skip EXIF parsing overhead for them.
    if full_w.max(full_h) <= class.long_edge().saturating_mul(2) {
        return None;
    }

    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(&prefix))
        .ok()?;
    let offset = exif
        .get_field(exif::Tag::JPEGInterchangeFormat, exif::In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let length = exif
        .get_field(exif::Tag::JPEGInterchangeFormatLength, exif::In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let buf = exif.buf();
    let end = offset.checked_add(length)?;
    if length < 64 || end > buf.len() {
        return None;
    }
    let thumb_bytes = &buf[offset..end];
    if !thumb_bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let (tw, th) = jpeg_dimensions(thumb_bytes)?;
    // Never upscale an undersized embedded thumbnail (e.g. 160x120 for a 256px slot).
    if tw.max(th) < class.long_edge() || tw == 0 || th == 0 {
        return None;
    }
    // Reject cropped or letterboxed embedded thumbnails whose aspect ratio diverges
    // from the full photo (e.g. 4:3 thumbnail for a 16:9 image).
    let full_aspect = f64::from(full_w) / f64::from(full_h);
    let thumb_aspect = f64::from(tw) / f64::from(th);
    if (full_aspect / thumb_aspect - 1.0).abs() > 0.05 {
        return None;
    }
    if is_cancelled() {
        return None;
    }

    let decoded = ImageReader::with_format(Cursor::new(thumb_bytes), ImageFormat::Jpeg)
        .decode()
        .ok()?;
    let resized = resize_to_rgba(decoded, class).ok()?;
    let orientation = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .unwrap_or(1);
    let oriented = if orientation > 1 {
        apply_exif_orientation(DynamicImage::ImageRgba8(resized), orientation).into_rgba8()
    } else {
        resized
    };
    encode_png(oriented).ok()
}

/// Decodes an image held by another file, under the same limits as image files.
pub(super) fn decode_raster(
    source: impl io::BufRead + Seek,
    limits: &DecodeLimits,
) -> Result<DynamicImage, ThumbError> {
    let mut reader = ImageReader::new(source)
        .with_guessed_format()
        .map_err(|error| ThumbError::Decode(error.to_string()))?;
    if reader.format().is_none() {
        return Err(ThumbError::Unsupported);
    }
    let mut image_limits = image::Limits::default();
    image_limits.max_image_width = Some(limits.max_dimension);
    image_limits.max_image_height = Some(limits.max_dimension);
    image_limits.max_alloc = Some(limits.max_pixels.saturating_mul(4));
    reader.limits(image_limits);
    let decoded = reader.decode().map_err(classify_image_error)?;
    let (width, height) = decoded.dimensions();
    if u64::from(width) * u64::from(height) > limits.max_pixels {
        return Err(ThumbError::DimensionsTooLarge);
    }
    Ok(decoded)
}

fn classify_image_error(error: image::ImageError) -> ThumbError {
    match error {
        image::ImageError::Limits(_) => ThumbError::DimensionsTooLarge,
        image::ImageError::Unsupported(_) => ThumbError::Unsupported,
        other => ThumbError::Decode(other.to_string()),
    }
}

fn read_svg(
    source: &Path,
    mut file: File,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<usvg::Tree, ThumbError> {
    // SVG parsing expands a text tree and may include inline data.
    let max_svg = limits.max_source_bytes.min(8 * 1024 * 1024);
    let mut data = Vec::new();
    file.by_ref()
        .take(max_svg.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| ThumbError::io(source, error))?;
    if data.starts_with(&[0x1F, 0x8B]) {
        // `.svgz`: bound the expanded size here, before the parser sees it.
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(data.as_slice())
            .take(max_svg.saturating_add(1))
            .read_to_end(&mut text)
            .map_err(|error| ThumbError::Svg(error.to_string()))?;
        data = text;
    }
    if data.len() as u64 > max_svg {
        return Err(ThumbError::SourceTooLarge);
    }
    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }

    let options = usvg::Options::default();
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_href, _options, _resolvers| None),
        },
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(&data, &options, &resolvers)
        .map_err(|error| ThumbError::Svg(error.to_string()))?;

    Ok(tree)
}

/// Fit a theme SVG or SVGZ to a physical icon slot, returning straight RGBA.
pub fn rasterize_theme_svg(source: &Path, long_edge: u16) -> Option<(u32, u32, Vec<u8>)> {
    let metadata = source.metadata().ok()?;
    if !(1..=512).contains(&long_edge)
        || !metadata.is_file()
        || crate::platform::is_online_only(&metadata)
        || metadata.len() > 8 * 1024 * 1024
    {
        return None;
    }
    let tree = read_svg(
        source,
        File::open(source).ok()?,
        &DecodeLimits::default(),
        &|| false,
    )
    .ok()?;
    rasterize_svg_tree(&tree, long_edge.into())
}

fn render_svg(
    source: &Path,
    file: File,
    class: ThumbClass,
    limits: &DecodeLimits,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    let tree = read_svg(source, file, limits, is_cancelled)?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(ThumbError::Svg("empty viewport".to_owned()));
    }
    let long_edge = class.long_edge() as f32;
    let scale = (long_edge / width.max(height)).min(1.0);
    let target_width = ((width * scale).round() as u32).max(1);
    let target_height = ((height * scale).round() as u32).max(1);

    let mut pixmap = tiny_skia::Pixmap::new(target_width, target_height)
        .ok_or_else(|| ThumbError::Svg("invalid pixmap size".to_owned()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(
            target_width as f32 / width,
            target_height as f32 / height,
        ),
        &mut pixmap.as_mut(),
    );

    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }
    let image = image::RgbaImage::from_raw(target_width, target_height, pixmap.data().to_vec())
        .ok_or_else(|| ThumbError::Svg("pixmap buffer mismatch".to_owned()))?;
    encode_png(image)
}

/// Rasterizes SVG art shipped with the app to a `long_edge` square fit, returning
/// `(width, height, straight_rgba)`. Unlike thumbnails it may upscale. `None` when the
/// art does not parse or the size is zero.
pub fn rasterize_bundled_svg(svg: &str, long_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    rasterize_svg_tree(&tree, long_edge)
}

fn rasterize_svg_tree(tree: &usvg::Tree, long_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    if long_edge == 0 {
        return None;
    }
    let size = tree.size();
    let scale = long_edge as f32 / size.width().max(size.height());
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia stores premultiplied alpha; the UI expects straight alpha.
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Some((width, height, rgba))
}

#[cfg(test)]
fn resize_image(image: DynamicImage, class: ThumbClass) -> Result<RenderedThumb, ThumbError> {
    encode_png(resize_to_rgba(image, class)?)
}

/// Decodes, orients, and scales an image for use as a window background (up to `max_edge`
/// on the long edge, never upscaling), returning `(width, height, straight_rgba)`.
pub fn render_backdrop(source: &Path, max_edge: u32) -> Result<(u32, u32, Vec<u8>), ThumbError> {
    let limits = DecodeLimits::default();
    let mut file = File::open(source).map_err(|error| ThumbError::io(source, error))?;
    let metadata = file
        .metadata()
        .map_err(|error| ThumbError::io(source, error))?;
    if !metadata.is_file() {
        return Err(ThumbError::Unsupported);
    }
    if metadata.len() > limits.max_source_bytes {
        return Err(ThumbError::SourceTooLarge);
    }
    let head = read_head_from(&mut file, 1024).map_err(|error| ThumbError::io(source, error))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ThumbError::io(source, error))?;
    if looks_like_svg(source, &head) {
        let rendered = render_svg(source, file, ThumbClass::Px512, &limits, &|| false)?;
        return Ok((rendered.width, rendered.height, rendered.rgba));
    }
    let orientation = read_exif_orientation(source, limits.max_source_bytes);
    let mut reader = ImageReader::new(BufReader::new(CappedFile::new(
        file,
        limits.max_source_bytes,
    )))
    .with_guessed_format()
    .map_err(|error| ThumbError::io(source, error))?;
    let mut img_limits = image::Limits::default();
    img_limits.max_image_width = Some(limits.max_dimension);
    img_limits.max_image_height = Some(limits.max_dimension);
    img_limits.max_alloc = Some(limits.max_pixels.saturating_mul(8));
    reader.limits(img_limits.clone());
    let (w, h) = reader
        .into_dimensions()
        .map_err(|error| ThumbError::Decode(error.to_string()))?;
    if w == 0 || h == 0 || w > limits.max_dimension || h > limits.max_dimension {
        return Err(ThumbError::DimensionsTooLarge);
    }
    if u64::from(w) * u64::from(h) > limits.max_pixels {
        return Err(ThumbError::DimensionsTooLarge);
    }
    let file = File::open(source).map_err(|error| ThumbError::io(source, error))?;
    let mut reader = ImageReader::new(BufReader::new(CappedFile::new(
        file,
        limits.max_source_bytes,
    )))
    .with_guessed_format()
    .map_err(|error| ThumbError::io(source, error))?;
    reader.limits(img_limits.clone());
    let decoded = reader
        .decode()
        .map_err(|error| ThumbError::Decode(error.to_string()))?;
    let oriented = apply_exif_orientation(decoded, orientation);
    let rgba = resize_to_rgba_edge(oriented, max_edge.max(64))?;
    let (rw, rh) = rgba.dimensions();
    Ok((rw, rh, rgba.into_raw()))
}

/// Reads only the image header and EXIF orientation to return display
/// `(width, height)` without decoding pixel data or reopening the file.
pub fn probe_image_dimensions(source: &Path) -> Option<(u32, u32)> {
    // Checked before opening: reading the header would download a placeholder.
    #[cfg(windows)]
    if crate::platform::is_online_only(&std::fs::metadata(source).ok()?) {
        return None;
    }
    let file = File::open(source).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > DEFAULT_MAX_SOURCE_BYTES {
        return None;
    }
    let reader = ImageReader::new(BufReader::new(CappedFile::new(file, 256 * 1024)))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let swapped = matches!(
        decoder.orientation().unwrap_or(Orientation::NoTransforms),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    if swapped { Some((h, w)) } else { Some((w, h)) }
}

/// Probes image dimensions for a batch of paths in parallel across CPU cores.
pub fn probe_image_dimensions_batch(
    paths: &[std::path::PathBuf],
) -> Vec<(std::path::PathBuf, u32, u32)> {
    use rayon::prelude::*;
    paths
        .par_iter()
        .filter_map(|path| probe_image_dimensions(path).map(|(w, h)| (path.clone(), w, h)))
        .collect()
}

pub(super) fn resize_to_rgba(
    image: DynamicImage,
    class: ThumbClass,
) -> Result<image::RgbaImage, ThumbError> {
    resize_to_rgba_edge(image, class.long_edge())
}

thread_local! {
    // Reuse fast_image_resize's internal scratch buffer per worker thread.
    static THREAD_RESIZER: RefCell<fast_image_resize::Resizer> =
        RefCell::new(fast_image_resize::Resizer::new());
}

fn resize_to_rgba_edge(
    image: DynamicImage,
    long_edge: u32,
) -> Result<image::RgbaImage, ThumbError> {
    let (width, height) = image.dimensions();
    let (target_width, target_height) = fit_dimensions(width, height, long_edge);
    if (target_width, target_height) == (width, height) {
        return Ok(image.into_rgba8());
    }

    // Keep opaque photos at three bytes per pixel until the image is small.
    // Converting an entire RGB photo to RGBA first keeps both full buffers live.
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions};
    let (bytes, pixel_type) = match image {
        DynamicImage::ImageRgb8(rgb) => (rgb.into_raw(), PixelType::U8x3),
        other => (other.into_rgba8().into_raw(), PixelType::U8x4),
    };
    let source = fast_image_resize::images::Image::from_vec_u8(width, height, bytes, pixel_type)
        .map_err(|error| ThumbError::Resize(error.to_string()))?;
    let mut target = fast_image_resize::images::Image::new(target_width, target_height, pixel_type);
    // Pick the convolution kernel by downscale ratio: Box is exact area-averaging and
    // 3-4x faster than CatmullRom when shrinking multi-megapixel photos to thumbnails.
    let longest = width.max(height);
    let filter = if longest >= long_edge.saturating_mul(4) {
        FilterType::Box
    } else if longest >= long_edge.saturating_mul(2) {
        FilterType::Bilinear
    } else {
        FilterType::CatmullRom
    };
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    THREAD_RESIZER.with(|cell| {
        cell.borrow_mut()
            .resize(&source, &mut target, &options)
            .map_err(|error| ThumbError::Resize(error.to_string()))
    })?;

    let bytes = target.into_vec();
    if pixel_type == PixelType::U8x3 {
        image::RgbImage::from_raw(target_width, target_height, bytes)
            .map(|rgb| DynamicImage::ImageRgb8(rgb).into_rgba8())
    } else {
        image::RgbaImage::from_raw(target_width, target_height, bytes)
    }
    .ok_or_else(|| ThumbError::Resize("resized buffer mismatch".to_owned()))
}

pub(super) fn encode_png(image: image::RgbaImage) -> Result<RenderedThumb, ThumbError> {
    let (width, height) = image.dimensions();
    let rgba = image.into_raw();
    let mut bytes = Vec::with_capacity((width as usize * height as usize).min(65_536));
    let encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, PngFilterType::Sub);
    encoder
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| ThumbError::Encode(error.to_string()))?;
    Ok(RenderedThumb {
        bytes,
        rgba,
        width,
        height,
    })
}

/// Decodes a validated cached PNG into straight-alpha RGBA pixels on a worker thread.
pub fn decode_png_rgba(bytes: &[u8], class: ThumbClass) -> Option<(u32, u32, Vec<u8>)> {
    let (expected_w, expected_h) = super::service::png_dimensions(bytes, class)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(class.long_edge());
    limits.max_image_height = Some(class.long_edge());
    limits.max_alloc = Some(u64::from(class.long_edge()) * u64::from(class.long_edge()) * 8);
    reader.limits(limits);
    let decoded = reader.decode().ok()?.into_rgba8();
    let (width, height) = decoded.dimensions();
    if width != expected_w || height != expected_h {
        return None;
    }
    Some((width, height, decoded.into_raw()))
}

/// Fits inside a square box of \`long_edge\`, preserving the aspect ratio and never upscaling.
pub(crate) fn fit_dimensions(width: u32, height: u32, long_edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest == 0 || longest <= long_edge {
        return (width.max(1), height.max(1));
    }
    let scale = f64::from(long_edge) / f64::from(longest);
    let scaled_width = ((f64::from(width) * scale).round() as u32).max(1);
    let scaled_height = ((f64::from(height) * scale).round() as u32).max(1);
    (scaled_width.min(long_edge), scaled_height.min(long_edge))
}

/// Applies an EXIF orientation value (1..=8) read with \`kamadak-exif\`.
pub(crate) fn apply_exif_orientation(mut image: DynamicImage, orientation: u32) -> DynamicImage {
    if let Ok(value) = u8::try_from(orientation)
        && let Some(orientation) = image::metadata::Orientation::from_exif(value)
    {
        image.apply_orientation(orientation);
    }
    image
}

fn read_exif_orientation(path: &Path, max_source_bytes: u64) -> u32 {
    let Ok(file) = File::open(path) else {
        return 1;
    };
    let mut reader = BufReader::new(CappedFile::new(file, max_source_bytes));
    let Ok(exif) = exif::Reader::new().read_from_container(&mut reader) else {
        return 1;
    };
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .unwrap_or(1)
}

/// Reads at most \`cap\` bytes from the underlying file while still supporting seeks, so
/// \`image\` can sniff the format without ever reading an unbounded source.
struct CappedFile {
    file: File,
    cap: u64,
    position: u64,
}

impl CappedFile {
    fn new(file: File, cap: u64) -> Self {
        Self {
            file,
            cap,
            position: 0,
        }
    }
}

impl Read for CappedFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self.cap.saturating_sub(self.position);
        if remaining == 0 {
            return Ok(0);
        }
        let allowed = remaining.min(buffer.len() as u64) as usize;
        let read = self.file.read(&mut buffer[..allowed])?;
        self.position += read as u64;
        Ok(read)
    }
}

impl Seek for CappedFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let position = self.file.seek(position)?;
        self.position = position;
        Ok(position)
    }
}

/// Dimension pre-check from the file header, before any decoder allocates.
fn precheck_dimensions(head: &[u8], limits: &DecodeLimits) -> Result<(), ThumbError> {
    let Some((width, height)) = header_dimensions(head) else {
        return Ok(());
    };
    if width == 0 || height == 0 {
        return Err(ThumbError::Decode("zero-sized image".to_owned()));
    }
    if width > limits.max_dimension
        || height > limits.max_dimension
        || u64::from(width) * u64::from(height) > limits.max_pixels
    {
        return Err(ThumbError::DimensionsTooLarge);
    }
    Ok(())
}

fn header_dimensions(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() >= 24 && head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        let width = u32::from_be_bytes(head[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(head[20..24].try_into().ok()?);
        return Some((width, height));
    }
    if head.len() >= 10 && (head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a")) {
        let width = u16::from_le_bytes([head[6], head[7]]) as u32;
        let height = u16::from_le_bytes([head[8], head[9]]) as u32;
        return Some((width, height));
    }
    if head.len() >= 26 && head.starts_with(b"BM") {
        let width = i32::from_le_bytes(head[18..22].try_into().ok()?);
        let height = i32::from_le_bytes(head[22..26].try_into().ok()?);
        return Some((width.unsigned_abs(), height.unsigned_abs()));
    }
    if head.len() >= 4 && head[0] == 0xFF && head[1] == 0xD8 {
        return jpeg_dimensions(head);
    }
    None
}

fn jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut index = 2;
    while index + 4 <= data.len() {
        if data[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = data[index + 1];
        if marker == 0xFF {
            index += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) {
            index += 2;
            continue;
        }
        let length = u16::from_be_bytes([data[index + 2], data[index + 3]]) as usize;
        if length < 2 {
            return None;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            if index + 9 > data.len() {
                return None;
            }
            let height = u16::from_be_bytes([data[index + 5], data[index + 6]]) as u32;
            let width = u16::from_be_bytes([data[index + 7], data[index + 8]]) as u32;
            return Some((width, height));
        }
        index += 2 + length;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Write;
    use tempfile::tempdir;

    fn write_png(path: &Path, width: u32, height: u32) {
        let image = RgbaImage::from_fn(width, height, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
        });
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        std::fs::write(path, cursor.into_inner()).unwrap();
    }

    fn decode_png(bytes: &[u8]) -> RgbaImage {
        image::load_from_memory_with_format(bytes, ImageFormat::Png)
            .unwrap()
            .into_rgba8()
    }

    fn never() -> bool {
        false
    }

    #[test]
    fn opaque_rgb_resizes_before_expanding_to_rgba() {
        let photo = image::RgbImage::from_pixel(600, 300, image::Rgb([17, 81, 197]));
        let result = resize_image(DynamicImage::ImageRgb8(photo), ThumbClass::Px128).unwrap();
        let pixels = decode_png(&result.bytes);
        assert_eq!(pixels.dimensions(), (128, 64));
        assert!(pixels.pixels().all(|p| p.0 == [17, 81, 197, 255]));
    }

    #[test]
    fn decodes_png_and_fits_the_class_box() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("wide.png");
        write_png(&path, 300, 100);
        let thumb =
            render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never).unwrap();
        assert_eq!(thumb.width, 128);
        assert_eq!(thumb.height, 43);
        assert_eq!(
            &thumb.bytes[..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        assert_eq!(decode_png(&thumb.bytes).dimensions(), (128, 43));
    }

    #[test]
    fn never_upscales() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("small.png");
        write_png(&path, 20, 10);
        let thumb =
            render_thumbnail(&path, ThumbClass::Px512, &DecodeLimits::default(), &never).unwrap();
        assert_eq!((thumb.width, thumb.height), (20, 10));
    }

    #[test]
    fn corrupt_image_is_a_typed_error_not_a_panic() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("corrupt.png");
        std::fs::write(&path, b"this is definitely not an image").unwrap();
        let error = render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never)
            .unwrap_err();
        assert!(matches!(
            error,
            ThumbError::Unsupported | ThumbError::Decode(_)
        ));
    }

    #[test]
    fn oversized_dimension_header_is_rejected_before_decoding() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.png");
        // Valid IHDR chunk (with correct CRC) claiming a 1_000_000 x 1_000_000 image.
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1_000_000u32.to_be_bytes());
        ihdr.extend_from_slice(&1_000_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&ihdr);
        let mut crc_input = b"IHDR".to_vec();
        crc_input.extend_from_slice(&ihdr);
        png.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&crc32(b"IEND").to_be_bytes());
        std::fs::write(&path, png).unwrap();

        let limits = DecodeLimits {
            max_dimension: 4096,
            max_pixels: 16 * 1024 * 1024,
            ..DecodeLimits::default()
        };
        let error = render_thumbnail(&path, ThumbClass::Px128, &limits, &never).unwrap_err();
        assert!(matches!(error, ThumbError::DimensionsTooLarge));
    }

    #[test]
    fn source_size_cap_is_enforced() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("big.png");
        write_png(&path, 8, 8);
        let limits = DecodeLimits {
            max_source_bytes: 4,
            ..DecodeLimits::default()
        };
        let error = render_thumbnail(&path, ThumbClass::Px128, &limits, &never).unwrap_err();
        assert!(matches!(error, ThumbError::SourceTooLarge));
    }

    #[test]
    fn theme_svg_fits_physical_edge_and_returns_straight_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("icon.svg");
        std::fs::write(&path, br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="red" opacity="0.5"/></svg>"#).unwrap();
        for edge in [4, 20, 30, 40] {
            let (w, h, bytes) = rasterize_theme_svg(&path, edge).unwrap();
            assert_eq!((w, h), (u32::from(edge), u32::from(edge) / 2));
            assert_eq!(bytes.len(), (w * h * 4) as usize);
            assert_eq!(&bytes[..3], &[255, 0, 0]);
            assert!((127..=128).contains(&bytes[3]));
        }
        assert!(rasterize_theme_svg(&path, 0).is_none());
        assert!(rasterize_theme_svg(&path, 513).is_none());
        std::fs::write(&path, b"invalid").unwrap();
        assert!(rasterize_theme_svg(&path, 20).is_none());
    }

    #[test]
    fn svg_renders_tiny_and_never_upscales() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("icon.svg");
        std::fs::write(
            &path,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let thumb =
            render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never).unwrap();
        assert_eq!((thumb.width, thumb.height), (10, 10));
        let image = decode_png(&thumb.bytes);
        assert_eq!(image.dimensions(), (10, 10));
        let pixel = image.get_pixel(5, 5);
        assert!(pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60);
    }

    #[test]
    fn compressed_svg_renders_within_the_expanded_size_cap() {
        use std::io::Write;
        let dir = tempdir().unwrap();
        let path = dir.path().join("icon.svgz");
        let gzip = |text: &[u8]| {
            let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            out.write_all(text).unwrap();
            out.finish().unwrap()
        };
        let render =
            || render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never);
        let mut svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="10"/>"#.to_vec();
        std::fs::write(&path, gzip(&svg)).unwrap();
        assert_eq!(render().unwrap().width, 12);
        svg.resize(9 * 1024 * 1024, b' ');
        std::fs::write(&path, gzip(&svg)).unwrap();
        assert!(matches!(render(), Err(ThumbError::SourceTooLarge)));
    }

    #[test]
    fn svg_does_not_load_external_resources() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("external.svg");
        std::fs::write(
            &path,
            br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16"><image xlink:href="file:///definitely/not/here.png" width="16" height="16"/><rect width="16" height="16" fill="#00ff00"/></svg>"##,
        )
        .unwrap();
        let thumb =
            render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never).unwrap();
        assert_eq!((thumb.width, thumb.height), (16, 16));
    }

    #[test]
    fn non_ascii_paths_render() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("ñandú 日本語 🗂.png");
        write_png(&path, 16, 16);
        let thumb =
            render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &never).unwrap();
        assert_eq!((thumb.width, thumb.height), (16, 16));
    }

    #[test]
    fn exif_orientation_is_applied_before_resizing() {
        let mut image = RgbaImage::new(2, 1);
        image.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        image.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
        let rotated = apply_exif_orientation(DynamicImage::ImageRgba8(image), 6);
        assert_eq!(rotated.dimensions(), (1, 2));
        // Orientation 6 rotates 90° clockwise: the left (red) pixel ends up on top.
        let rotated = rotated.into_rgba8();
        assert_eq!(rotated.get_pixel(0, 0)[0], 255);
        assert_eq!(rotated.get_pixel(0, 1)[2], 255);
    }

    #[test]
    fn fit_dimensions_preserves_aspect_and_never_upscales() {
        assert_eq!(fit_dimensions(300, 100, 128), (128, 43));
        assert_eq!(fit_dimensions(100, 300, 128), (43, 128));
        assert_eq!(fit_dimensions(10, 10, 128), (10, 10));
        assert_eq!(fit_dimensions(0, 0, 128), (1, 1));
    }

    #[test]
    fn cancelled_before_decode_returns_cancelled() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("x.png");
        write_png(&path, 4, 4);
        let error = render_thumbnail(&path, ThumbClass::Px128, &DecodeLimits::default(), &|| true)
            .unwrap_err();
        assert!(matches!(error, ThumbError::Cancelled));
    }

    #[test]
    fn cancelled_after_decode_returns_cancelled() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("x.png");
        write_png(&path, 4, 4);
        let checks = std::cell::Cell::new(0u32);
        let is_cancelled = || {
            let count = checks.get();
            checks.set(count + 1);
            count >= 1
        };
        let error = render_thumbnail(
            &path,
            ThumbClass::Px128,
            &DecodeLimits::default(),
            &is_cancelled,
        )
        .unwrap_err();
        assert!(matches!(error, ThumbError::Cancelled));
    }

    /// `FILE_ATTRIBUTE_OFFLINE` can be set on an ordinary file: a stand-in for a placeholder.
    #[cfg(windows)]
    #[test]
    fn dimension_probe_skips_online_only_files_until_local() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("photo.png");
        DynamicImage::new_rgba8(64, 32).save(&path).unwrap();
        let attrib = |flag: &str| {
            let done = std::process::Command::new("attrib")
                .arg(flag)
                .arg(&path)
                .status()
                .unwrap();
            assert!(done.success());
        };

        attrib("+O");
        assert_eq!(probe_image_dimensions(&path), None);
        attrib("-O");
        assert_eq!(probe_image_dimensions(&path), Some((64, 32)));
    }

    #[test]
    fn capped_file_never_reads_past_the_cap() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("payload.bin");
        let mut file = File::create(&path).unwrap();
        file.write_all(&[7u8; 64]).unwrap();
        drop(file);
        let file = File::open(&path).unwrap();
        let mut capped = CappedFile::new(file, 10);
        let mut out = Vec::new();
        capped.read_to_end(&mut out).unwrap();
        assert_eq!(out, vec![7u8; 10]);
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    0xEDB8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
}
