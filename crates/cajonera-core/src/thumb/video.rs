//! Video thumbnails: one frame from the platform, never decoded in-process by us.
//!
//! Windows asks the shell (the same thumbnails Explorer shows). Elsewhere an optional
//! `ffmpeg` on PATH extracts a frame; without it the row keeps its type icon.

use std::path::Path;

use image::DynamicImage;

use crate::events::ThumbClass;

use super::decode::{RenderedThumb, ThumbError, encode_png, resize_to_rgba};

/// Whether `path` has a video extension. Videos are exempt from the image source-size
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
            | "m2ts"
            | "flv"
            | "ogv"
            | "3gp"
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
    let mut png = ffmpeg_frame(source, "1", long_edge, is_cancelled)?;
    if png.is_empty() {
        png = ffmpeg_frame(source, "0", long_edge, is_cancelled)?;
    }
    image::load_from_memory_with_format(&png, image::ImageFormat::Png)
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
    use std::io::{self, Read};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(8);
    const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

    // A relative name could be read as an option or a protocol.
    if !source.is_absolute() {
        return Err(ThumbError::Unsupported);
    }
    let scale = format!(
        "scale=w='min({long_edge},iw)':h='min({long_edge},ih)':force_original_aspect_ratio=decrease"
    );
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-threads", "1"])
        .args(["-protocol_whitelist", "file,pipe"])
        .args([
            "-format_whitelist",
            "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,avi,mpeg,mpegts,asf,flv",
        ])
        .args(["-ss", seek, "-i"])
        .arg(source)
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf", &scale])
        .args(["-f", "image2pipe", "-c:v", "png", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => ThumbError::Unsupported,
            _ => ThumbError::Spawn(error.to_string()),
        })?;
    let stdout = child.stdout.take();
    std::thread::scope(|scope| {
        // Drain while waiting: a full pipe would otherwise stall ffmpeg.
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stdout) = stdout {
                stdout.take(MAX_OUTPUT).read_to_end(&mut bytes)?;
            }
            Ok::<_, io::Error>(bytes)
        });
        let start = Instant::now();
        let failure = loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break None,
                Ok(Some(status)) => {
                    break Some(ThumbError::Decode(format!("ffmpeg: {status}")));
                }
                Err(error) => break Some(ThumbError::Spawn(error.to_string())),
                Ok(None) if is_cancelled() => break Some(ThumbError::Cancelled),
                Ok(None) if start.elapsed() >= TIMEOUT => {
                    break Some(ThumbError::Decode("ffmpeg timed out".to_owned()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        if failure.is_some() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let bytes = reader.join();
        match failure {
            Some(error) => Err(error),
            None => bytes
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| ThumbError::Decode("ffmpeg output unreadable".to_owned())),
        }
    })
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
