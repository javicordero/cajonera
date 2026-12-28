//! Video thumbnails: one frame from the platform, never decoded in-process by us.
//!
//! Windows asks the shell (the same thumbnails Explorer shows). Elsewhere an optional
//! `ffmpeg` on PATH extracts a frame; without it the row keeps its type icon.

use std::path::Path;

use image::DynamicImage;

use crate::events::ThumbClass;

use super::decode::{RenderedThumb, ThumbError, encode_png, resize_to_rgba};

/// Whether `path` has a video extension. `.ts` is left out because it is usually
/// TypeScript. Videos are exempt from the image source-size
/// cap: the platform reads only the frames it needs.
pub fn is_video_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "m4v"
            | "mov"
            | "mkv"
            | "webm"
            | "avi"
            | "wmv"
            | "mpg"
            | "mpeg"
            | "mpe"
            | "m2v"
            | "mts"
            | "m2ts"
            | "vob"
            | "asf"
            | "flv"
            | "f4v"
            | "ogv"
            | "ogm"
            | "3gp"
            | "3g2"
            | "divx"
            | "dv"
            | "qt"
            | "mxf"
            | "rm"
            | "rmvb"
    )
}

pub(super) fn render_video(
    source: &Path,
    class: ThumbClass,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    let frame = frame(source, class.long_edge(), is_cancelled)?;
    if is_cancelled() {
        return Err(ThumbError::Cancelled);
    }
    encode_png(resize_to_rgba(frame, class)?)
}

/// Fast-path lookup for a video thumbnail already present in the OS shell cache.
///
/// Returns `Some` immediately on a cache hit without invoking any slow video decoder,
/// or `None` when full extraction is needed (or unsupported on this platform).
#[cfg(windows)]
pub(super) fn render_video_cached(
    source: &Path,
    class: ThumbClass,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<RenderedThumb> {
    if is_cancelled() {
        return None;
    }
    let (width, height, rgba) =
        cajonera_winshare::shell_thumbnail_cached(source, class.long_edge()).ok()?;
    let frame = image::RgbaImage::from_raw(width, height, rgba).map(DynamicImage::ImageRgba8)?;
    if is_cancelled() {
        return None;
    }
    encode_png(resize_to_rgba(frame, class).ok()?).ok()
}

#[cfg(not(windows))]
pub(super) fn render_video_cached(
    _source: &Path,
    _class: ThumbClass,
    _is_cancelled: &dyn Fn() -> bool,
) -> Option<RenderedThumb> {
    None
}

#[cfg(windows)]
fn frame(
    source: &Path,
    long_edge: u32,
    _is_cancelled: &dyn Fn() -> bool,
) -> Result<DynamicImage, ThumbError> {
    let (width, height, rgba) = cajonera_winshare::shell_thumbnail(source, long_edge)
        .map_err(|_| ThumbError::Unsupported)?;
    image::RgbaImage::from_raw(width, height, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| ThumbError::Decode("shell thumbnail buffer mismatch".to_owned()))
}

#[cfg(not(windows))]
fn frame(
    source: &Path,
    long_edge: u32,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<DynamicImage, ThumbError> {
    // One second in skips black intros; shorter clips fall back to the first frame.
    let mut bmp = ffmpeg_frame(source, "1", long_edge, is_cancelled)?;
    if bmp.is_empty() {
        bmp = ffmpeg_frame(source, "0", long_edge, is_cancelled)?;
    }
    image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)
        .map_err(|error| ThumbError::Decode(error.to_string()))
}

/// Runs `ffmpeg` with a deadline and bounded output, without a shell.
#[cfg(not(windows))]
fn ffmpeg_frame(
    source: &Path,
    seek: &str,
    long_edge: u32,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, ThumbError> {
    const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

    // A relative name could be read as an option or a protocol.
    if !source.is_absolute() {
        return Err(ThumbError::Unsupported);
    }
    let scale = format!(
        "scale=w='min({long_edge},iw)':h='min({long_edge},ih)':force_original_aspect_ratio=decrease"
    );
    let mut command = std::process::Command::new("ffmpeg");
    // `-noaccurate_seek` decodes only the nearest keyframe instead of decoding an entire GOP,
    // `-an -sn -dn` skips audio/subtitle/data streams, and uncompressed BMP avoids a
    // redundant PNG encode+decode roundtrip before our own thumbnail cache encoder.
    command
        .args(["-v", "error", "-nostdin", "-threads", "1"])
        .args(["-probesize", "1M", "-analyzeduration", "1M"])
        .args(["-protocol_whitelist", "file,pipe"])
        .args([
            "-format_whitelist",
            "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,avi,mpeg,mpegvideo,mpegts,asf,flv,mxf,dv,rm",
        ])
        .args(["-noaccurate_seek", "-ss", seek, "-i"])
        .arg(source)
        .args([
            "-an",
            "-sn",
            "-dn",
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            &scale,
        ])
        .args(["-f", "image2pipe", "-c:v", "bmp", "pipe:1"]);
    super::child::run(&mut command, MAX_OUTPUT, is_cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumb::{DecodeLimits, render_thumbnail};

    #[test]
    fn video_extensions_are_recognised_without_typescript() {
        assert!(is_video_path(Path::new("clip.MP4")));
        assert!(is_video_path(Path::new("clip.webm")));
        assert!(!is_video_path(Path::new("main.ts")));
        assert!(!is_video_path(Path::new("photo.png")));
    }

    /// Set CAJONERA_TEST_VIDEO to a local sample (and CAJONERA_TEST_OUTPUT to keep the PNG).
    #[test]
    #[ignore = "requires a local video and the platform thumbnailer"]
    fn renders_a_real_video() {
        let path = std::env::var_os("CAJONERA_TEST_VIDEO").expect("sample path");
        let thumb = render_thumbnail(
            Path::new(&path),
            ThumbClass::Px256,
            &DecodeLimits::default(),
            &|| false,
        )
        .unwrap();
        assert!(thumb.size() <= 256);
        if let Some(out) = std::env::var_os("CAJONERA_TEST_OUTPUT") {
            std::fs::write(out, thumb.bytes).unwrap();
        }
    }
}
