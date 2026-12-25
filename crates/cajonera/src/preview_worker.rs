//! Preview subprocess. It contains decoder crashes and hangs, and on Linux it also bounds
//! memory and CPU; it does not restrict filesystem access like a security sandbox would.
//!
//! Linux renders every thumbnail and text preview here except videos. Windows, where a
//! process costs more to start, only sends PDF, the one format that needs an interpreter.
use cajonera_core::thumb::{DecodeLimits, RenderedThumb, ThumbClass, ThumbError, render_thumbnail};
#[cfg(target_os = "linux")]
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FLAG: &str = "--cajonera-preview-worker";
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
#[cfg(target_os = "linux")]
const MAX_ADDRESS_SPACE: u64 = 384 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(8);
const TOO_LARGE: i32 = 3;
const UNSUPPORTED: i32 = 4;
/// Nested PDF forms recurse, and a Windows main thread has only 1 MiB of stack.
const STACK: usize = 16 * 1024 * 1024;

#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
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
    let work = move || run(kind.to_str().unwrap_or_default(), Path::new(&path));
    let result = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(work)
        .map(std::thread::JoinHandle::join);
    Some(match result {
        Ok(Ok(result)) => result.err().unwrap_or(0),
        _ => 1,
    })
}

fn read_output(output: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    output.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn command(program: impl AsRef<std::ffi::OsStr>, kind: &str, path: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args([FLAG, kind])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn invoke(kind: &str, path: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ThumbError> {
    if cancelled() {
        return Err(ThumbError::Cancelled);
    }
    let spawn = |e: io::Error| ThumbError::Spawn(e.to_string());
    // A pipe can fill before wait completes. A private, size-limited memory file
    // needs neither a reader thread nor a temporary path on disk.
    #[cfg(target_os = "linux")]
    let (mut child, output) = {
        use rustix::fs::{MemfdFlags, memfd_create};
        let output = std::fs::File::from(
            memfd_create("cajonera-preview", MemfdFlags::CLOEXEC).map_err(|e| spawn(e.into()))?,
        );
        let child = command("/proc/self/exe", kind, path)
            .stdout(output.try_clone().map_err(spawn)?)
            .spawn()
            .map_err(spawn)?;
        (child, output)
    };
    // Without memory files, a thread drains the pipe; it ends when the child does.
    #[cfg(windows)]
    let (mut child, output) = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = command(std::env::current_exe().map_err(spawn)?, kind, path)
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(spawn)?;
        let pipe = child.stdout.take();
        let output = std::thread::spawn(move || pipe.map_or(Ok(Vec::new()), read_output));
        (child, output)
    };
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
    #[cfg(target_os = "linux")]
    let bytes = {
        use std::io::Seek;
        let mut output = output;
        output.rewind().and_then(|()| read_output(output))
    };
    #[cfg(windows)]
    let bytes = output
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("preview reader panicked")));
    let bytes = bytes.map_err(spawn)?;
    if bytes.len() as u64 > MAX_OUTPUT {
        return Err(ThumbError::SourceTooLarge);
    }
    Ok(bytes)
}

#[cfg(target_os = "linux")]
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
    #[cfg(windows)]
    if cajonera_core::thumb::DocumentKind::of(path) != Some(cajonera_core::thumb::DocumentKind::Pdf)
    {
        return render_thumbnail(path, class, limits, cancelled);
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
