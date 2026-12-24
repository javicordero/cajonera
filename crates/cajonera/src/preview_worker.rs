//! Linux preview subprocess. This bounds resources and contains decoder crashes;
//! it does not restrict filesystem access like a security sandbox would.
use cajonera_core::thumb::{DecodeLimits, RenderedThumb, ThumbClass, ThumbError, render_thumbnail};
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FLAG: &str = "--cajonera-preview-worker";
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const MAX_ADDRESS_SPACE: u64 = 384 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(8);
const TOO_LARGE: i32 = 3;
const UNSUPPORTED: i32 = 4;

fn limit(resource: Resource, cap: u64) -> io::Result<()> {
    let old = getrlimit(resource);
    let value = Some(old.current.unwrap_or(cap).min(cap));
    setrlimit(
        resource,
        Rlimit {
            current: value,
            maximum: value,
        },
    )?;
    Ok(())
}

fn run(kind: &str, path: &Path) -> Result<(), i32> {
    for (resource, cap) in [
        (Resource::Core, 0),
        (Resource::As, MAX_ADDRESS_SPACE),
        (Resource::Cpu, 5),
        (Resource::Fsize, MAX_OUTPUT),
    ] {
        limit(resource, cap).map_err(|_| 1)?;
    }
    let bytes = match kind {
        "text" => crate::preview::read_text(path)
            .map_err(|_| 1)?
            .unwrap_or_default()
            .into_bytes(),
        _ => {
            let class = match kind {
                "128" => ThumbClass::Px128,
                "256" => ThumbClass::Px256,
                "512" => ThumbClass::Px512,
                _ => return Err(UNSUPPORTED),
            };
            render_thumbnail(path, class, &DecodeLimits::default(), &|| false)
                .map_err(|e| match e {
                    ThumbError::DimensionsTooLarge | ThumbError::SourceTooLarge => TOO_LARGE,
                    ThumbError::Unsupported => UNSUPPORTED,
                    _ => 1,
                })?
                .bytes
        }
    };
    let mut out = io::stdout().lock();
    out.write_all(&bytes)
        .and_then(|_| out.flush())
        .map_err(|_| 1)
}

/// Dispatch before Rune, the updater, logging or any application threads start.
pub fn entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    let (Some(kind), Some(path), None) = (args.next(), args.next(), args.next()) else {
        return Some(2);
    };
    Some(
        run(kind.to_str().unwrap_or_default(), Path::new(&path))
            .err()
            .unwrap_or(0),
    )
}

fn invoke(kind: &str, path: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ThumbError> {
    if cancelled() {
        return Err(ThumbError::Cancelled);
    }
    // A pipe can fill before wait completes. A private, size-limited memory file
    // needs neither a reader thread nor a temporary path on disk.
    let spawn = |e: io::Error| ThumbError::Spawn(e.to_string());
    let mut output = File::from(
        memfd_create("cajonera-preview", MemfdFlags::CLOEXEC).map_err(|e| spawn(e.into()))?,
    );
    let mut child = Command::new("/proc/self/exe")
        .args([FLAG, kind])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(spawn)?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(spawn)?;
    let start = Instant::now();
    loop {
        let failure = match child.try_wait() {
            Ok(Some(status)) => match status.code() {
                Some(0) => break,
                Some(TOO_LARGE) => return Err(ThumbError::DimensionsTooLarge),
                Some(UNSUPPORTED) => return Err(ThumbError::Unsupported),
                _ => return Err(ThumbError::Decode(format!("preview worker: {status}"))),
            },
            Err(e) => spawn(e),
            Ok(None) if cancelled() => ThumbError::Cancelled,
            Ok(None) if start.elapsed() >= TIMEOUT => {
                ThumbError::Decode("preview timed out".into())
            }
            Ok(None) => {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(failure);
    }
    output.rewind().map_err(spawn)?;
    let mut bytes = Vec::new();
    output
        .take(MAX_OUTPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(spawn)?;
    if bytes.len() as u64 > MAX_OUTPUT {
        return Err(ThumbError::SourceTooLarge);
    }
    Ok(bytes)
}

pub fn text(path: &Path, cancel: &cajonera_core::CancelToken) -> Result<Option<String>, String> {
    let bytes = invoke("text", path, &|| cancel.is_cancelled()).map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| e.to_string())
}

pub fn thumbnail(
    path: &Path,
    class: ThumbClass,
    limits: &DecodeLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<RenderedThumb, ThumbError> {
    // The app always uses the built-in policy. Never silently weaken a caller's limit.
    let defaults = DecodeLimits::default();
    if limits.max_pixels < defaults.max_pixels
        || limits.max_dimension < defaults.max_dimension
        || limits.max_source_bytes < defaults.max_source_bytes
    {
        return Err(ThumbError::Unsupported);
    }
    // ffmpeg is already its own bounded process, and would not fit in the worker's
    // address-space limit.
    if cajonera_core::thumb::is_video_path(path) {
        return render_thumbnail(path, class, limits, cancelled);
    }
    let bytes = invoke(&class.long_edge().to_string(), path, cancelled)?;
    let (width, height) = cajonera_core::thumb::png_dimensions(&bytes, class)
        .ok_or_else(|| ThumbError::Decode("invalid thumbnail response".into()))?;
    Ok(RenderedThumb {
        bytes,
        rgba: Vec::new(),
        width,
        height,
    })
}
