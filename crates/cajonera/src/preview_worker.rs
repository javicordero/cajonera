//! Preview processes. They contain decoder crashes and hangs, and on Linux they also have
//! bounded memory and CPU; it does not restrict filesystem access like a security sandbox
//! would. `cajonera_core::worker_pool` starts, reuses and ends them.
//!
//! Linux renders every thumbnail and text preview here except videos. Windows and macOS
//! only send PDF, the one format that needs an interpreter.
use cajonera_core::CancelToken;
use cajonera_core::preview::{MAX_SHOWN_TEXT_BYTES, load_text};
use cajonera_core::thumb::{DecodeLimits, RenderedThumb, ThumbClass, ThumbError, render_thumbnail};
use cajonera_core::worker_pool::{self, MAX_REPLY, Pool, PoolError, PoolLimits, WorkerLimits};
#[cfg(target_os = "linux")]
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

const FLAG: &str = "--cajonera-preview-worker";
/// An update can replace the program while the old one still runs. Change this with the
/// request, the answer or the meaning of the numbers below, so the two never talk.
const PROTOCOL: &str = "3";

/// The answer is whether the file goes on, as one byte, and then its start. Empty when there is
/// no text to show.
const TEXT: u8 = 0;
const CLASSES: [(u8, ThumbClass); 3] = [
    (1, ThumbClass::Px128),
    (2, ThumbClass::Px256),
    (3, ThumbClass::Px512),
];
const FAILED: u8 = 1;
const TOO_LARGE: u8 = 3;
const UNSUPPORTED: u8 = 4;

const POOL_LIMITS: PoolLimits = PoolLimits {
    request: Duration::from_secs(8),
    cancel_grace: Duration::from_millis(50),
    idle: Duration::from_secs(30),
    kept: 4,
    processes: 12,
};
const WORKER_LIMITS: WorkerLimits = WorkerLimits {
    requests: 256,
    memory: 64 * 1024 * 1024,
};
#[cfg(target_os = "linux")]
const MAX_ADDRESS_SPACE: u64 = 384 * 1024 * 1024;
#[cfg(target_os = "linux")]
const MAX_CPU_SECONDS: u64 = 5;
/// Nested PDF forms recurse, and a Windows main thread has only 1 MiB of stack.
const STACK: usize = 16 * 1024 * 1024;

static POOL: LazyLock<Pool> = LazyLock::new(|| {
    // An update can also leave the running program without a path.
    #[cfg(target_os = "linux")]
    let program = PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let program: PathBuf = std::env::current_exe().unwrap_or_default();
    Pool::new(program, vec![FLAG.into(), PROTOCOL.into()], POOL_LIMITS)
});

#[cfg(target_os = "linux")]
fn limit_process() -> io::Result<()> {
    for (resource, cap) in [
        (Resource::Core, 0),
        (Resource::As, MAX_ADDRESS_SPACE),
        (Resource::Fsize, MAX_REPLY as u64),
    ] {
        let value = Some(getrlimit(resource).current.unwrap_or(cap).min(cap));
        setrlimit(
            resource,
            Rlimit {
                current: value,
                maximum: value,
            },
        )?;
    }
    Ok(())
}

/// The system counts CPU time over the whole life of the process, so each request moves the
/// limit. Reaching it ends the process.
#[cfg(target_os = "linux")]
fn limit_cpu() -> io::Result<()> {
    use rustix::time::{ClockId, clock_gettime};
    let used = clock_gettime(ClockId::ProcessCPUTime).tv_sec;
    let cap = u64::try_from(used).unwrap_or(0) + 1 + MAX_CPU_SECONDS;
    let maximum = getrlimit(Resource::Cpu).maximum;
    setrlimit(
        Resource::Cpu,
        Rlimit {
            current: Some(maximum.unwrap_or(cap).min(cap)),
            maximum,
        },
    )?;
    Ok(())
}

fn render(kind: u8, path: &Path) -> Result<Vec<u8>, u8> {
    #[cfg(target_os = "linux")]
    limit_cpu().map_err(|_| FAILED)?;
    let bytes = if kind == TEXT {
        load_text(path, MAX_SHOWN_TEXT_BYTES, &CancelToken::default())
            .map_err(|_| FAILED)?
            .map(|source| [&[u8::from(source.truncated)], source.text.as_bytes()].concat())
            .unwrap_or_default()
    } else {
        let (_, class) = CLASSES
            .into_iter()
            .find(|(it, _)| *it == kind)
            .ok_or(UNSUPPORTED)?;
        render_thumbnail(path, class, &DecodeLimits::default(), &|| false)
            .map_err(|e| match e {
                ThumbError::DimensionsTooLarge | ThumbError::SourceTooLarge => TOO_LARGE,
                ThumbError::Unsupported => UNSUPPORTED,
                _ => FAILED,
            })?
            .bytes
    };
    if bytes.len() > MAX_REPLY {
        return Err(TOO_LARGE);
    }
    Ok(bytes)
}

fn run() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    limit_process()?;
    worker_pool::serve(WORKER_LIMITS, render)
}

/// Dispatch before Rune, the updater, logging or any application threads start.
pub fn entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    if args.next().is_none_or(|it| it != PROTOCOL) || args.next().is_some() {
        return Some(2);
    }
    let result = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(run)
        .map(std::thread::JoinHandle::join);
    Some(match result {
        Ok(Ok(Ok(()))) => 0,
        _ => 1,
    })
}

fn request(kind: u8, path: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ThumbError> {
    let reply = POOL
        .request(kind, path, cancelled)
        .map_err(|error| match error {
            PoolError::Cancelled => ThumbError::Cancelled,
            PoolError::Spawn(error) => ThumbError::Spawn(error.to_string()),
            PoolError::TimedOut | PoolError::Died => ThumbError::Decode(error.to_string()),
        })?;
    match reply.status {
        0 => Ok(reply.bytes),
        TOO_LARGE => Err(ThumbError::DimensionsTooLarge),
        UNSUPPORTED => Err(ThumbError::Unsupported),
        _ => Err(ThumbError::Decode("the preview failed".into())),
    }
}

#[cfg(target_os = "linux")]
pub fn text(
    path: &Path,
    cancel: &CancelToken,
) -> Result<Option<cajonera_core::preview::SourceText>, String> {
    let bytes = request(TEXT, path, &|| cancel.is_cancelled()).map_err(|e| e.to_string())?;
    let Some((truncated, text)) = bytes.split_first() else {
        return Ok(None);
    };
    let text = std::str::from_utf8(text).map_err(|e| e.to_string())?;
    Ok(Some(cajonera_core::preview::SourceText {
        text: text.into(),
        truncated: *truncated != 0,
    }))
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
    #[cfg(not(target_os = "linux"))]
    if cajonera_core::thumb::DocumentKind::of(path) != Some(cajonera_core::thumb::DocumentKind::Pdf)
    {
        return render_thumbnail(path, class, limits, cancelled);
    }
    // ffmpeg is already its own bounded process, and would not fit in the worker's
    // address-space limit.
    if cajonera_core::thumb::is_video_path(path) {
        return render_thumbnail(path, class, limits, cancelled);
    }
    let kind = CLASSES
        .into_iter()
        .find_map(|(kind, it)| (it == class).then_some(kind))
        .ok_or(ThumbError::Unsupported)?;
    let bytes = request(kind, path, cancelled)?;
    let (width, height) = cajonera_core::thumb::png_dimensions(&bytes, class)
        .ok_or_else(|| ThumbError::Decode("invalid thumbnail response".into()))?;
    Ok(RenderedThumb {
        bytes,
        rgba: Vec::new(),
        width,
        height,
    })
}
