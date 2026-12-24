//! Helper processes with a deadline and bounded output, never through a shell.

use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::decode::ThumbError;

const TIMEOUT: Duration = Duration::from_secs(8);

/// Runs `command` and returns at most `max_output` bytes of its standard output.
/// `Unsupported` when the program is not installed.
pub(super) fn run(
    command: &mut Command,
    max_output: u64,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, ThumbError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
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
        // Drain while waiting: a full pipe would otherwise stall the child.
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stdout) = stdout {
                stdout.take(max_output).read_to_end(&mut bytes)?;
            }
            Ok::<_, io::Error>(bytes)
        });
        let start = Instant::now();
        let failure = loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break None,
                Ok(Some(status)) => {
                    break Some(ThumbError::Decode(format!("helper process: {status}")));
                }
                Err(error) => break Some(ThumbError::Spawn(error.to_string())),
                Ok(None) if is_cancelled() => break Some(ThumbError::Cancelled),
                Ok(None) if start.elapsed() >= TIMEOUT => {
                    break Some(ThumbError::Decode("helper process timed out".to_owned()));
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
                .ok_or_else(|| ThumbError::Decode("helper output unreadable".to_owned())),
        }
    })
}
