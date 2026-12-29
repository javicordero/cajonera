//! Reusable child processes for work that may crash, hang or grow without bound.
//!
//! The parent keeps a [`Pool`]; the child, which is the same program started with other
//! arguments, runs [`serve`]. A worker answers one request at a time, so a request that
//! blocks holds one process and never the others. Workers start on demand, are reused, and
//! end after a failure, after a number of requests, when they keep too much memory, or when
//! nothing has used them for a while.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// Largest answer a worker may send.
pub const MAX_REPLY: usize = 2 * 1024 * 1024;
/// Longest path a worker reads, in bytes: Windows allows 32,767 UTF-16 units.
const MAX_PATH: usize = 64 * 1024;
/// How often a waiting request looks at its cancellation.
const POLL: Duration = Duration::from_millis(5);
/// How long to wait for a killed process before leaving that to another thread.
const REAP: Duration = Duration::from_millis(50);
/// Opens every answer, so stray output from a library is not read as one.
const MAGIC: [u8; 2] = *b"CJ";

/// Limits the parent applies.
#[derive(Debug, Clone, Copy)]
pub struct PoolLimits {
    /// Time for one request, including the start of its process.
    pub request: Duration,
    /// A cancelled request that ends within this time does not cost its worker.
    pub cancel_grace: Duration,
    /// An unused worker is closed after this time.
    pub idle: Duration,
    /// Unused workers kept at most.
    pub kept: usize,
    /// Processes alive at most, including killed ones the system has not ended yet.
    pub processes: usize,
}

/// Limits the worker applies to itself, checked after each answer.
#[derive(Debug, Clone, Copy)]
pub struct WorkerLimits {
    pub requests: u32,
    /// Bytes still held between requests.
    pub memory: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum PoolError {
    #[error("cancelled")]
    Cancelled,
    #[error("the worker took too long")]
    TimedOut,
    #[error("the worker ended without an answer")]
    Died,
    #[error("the worker could not start: {0}")]
    Spawn(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// 0 for success; the other values belong to the handler.
    pub status: u8,
    pub bytes: Vec<u8>,
}

struct Answer {
    reply: Reply,
    /// The worker ends after this answer.
    last: bool,
}

/// Counts a process until the system has ended it.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Worker {
    process: Option<(Child, Slot)>,
    requests: ChildStdin,
    answers: Receiver<Answer>,
}

impl Worker {
    fn exchange(
        &mut self,
        kind: u8,
        path: &[u8],
        deadline: Instant,
        cancel_grace: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Answer, PoolError> {
        write_request(&mut self.requests, kind, path).map_err(|_| PoolError::Died)?;
        let mut cancelled_at = None;
        loop {
            match self.answers.recv_timeout(POLL) {
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Disconnected) => return Err(PoolError::Died),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            if cancelled_at.is_none() && cancelled() {
                cancelled_at = Some(now);
            }
            if cancelled_at.is_some_and(|at| now.duration_since(at) >= cancel_grace) {
                return Err(PoolError::Cancelled);
            }
            if now >= deadline {
                return Err(PoolError::TimedOut);
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let Some((mut child, slot)) = self.process.take() else {
            return;
        };
        let _ = child.kill();
        let start = Instant::now();
        while start.elapsed() < REAP {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        // Blocked inside the system, for example on a network folder that does not answer.
        // `slot` keeps counting it, which bounds how many can pile up.
        let _ = thread::Builder::new()
            .name("worker-reaper".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let _ = child.wait();
                drop(slot);
            });
    }
}

#[derive(Default)]
struct Idle {
    /// Oldest first; the most recent one is reused first, so the rest can expire.
    workers: Vec<(Instant, Worker)>,
    /// A thread is waiting to close them.
    closing: bool,
}

struct Shared {
    program: PathBuf,
    args: Vec<OsString>,
    limits: PoolLimits,
    idle: Mutex<Idle>,
    processes: Arc<AtomicUsize>,
}

/// Starts nothing until the first request. Dropping it ends the unused workers.
pub struct Pool(Arc<Shared>);

impl Pool {
    /// `program` started with `args` has to run [`serve`] and nothing that writes to its
    /// standard output.
    pub fn new(program: PathBuf, args: Vec<OsString>, limits: PoolLimits) -> Self {
        Self(Arc::new(Shared {
            program,
            args,
            limits,
            idle: Mutex::default(),
            processes: Arc::default(),
        }))
    }

    /// Processes alive now.
    pub fn processes(&self) -> usize {
        self.0.processes.load(Ordering::Relaxed)
    }

    /// Runs one request and waits for it. It never waits for another request: with no
    /// unused worker it starts one.
    pub fn request(
        &self,
        kind: u8,
        path: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Reply, PoolError> {
        if cancelled() {
            return Err(PoolError::Cancelled);
        }
        let shared = &self.0;
        let deadline = Instant::now() + shared.limits.request;
        let path = path_bytes(path);
        let unused = shared.idle.lock().workers.pop();
        let mut reused = unused.is_some();
        let mut worker = match unused {
            Some((_, worker)) => worker,
            None => shared.start()?,
        };
        loop {
            match worker.exchange(kind, &path, deadline, shared.limits.cancel_grace, cancelled) {
                Ok(answer) => {
                    if !answer.last {
                        shared.keep(worker);
                    }
                    return Ok(answer.reply);
                }
                // It may have ended while unused, or what earlier requests left behind may
                // be the reason: only a new process tells whether this request is at fault.
                Err(PoolError::Died) if reused => {
                    reused = false;
                    drop(worker);
                    worker = shared.start()?;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Shared {
    fn start(&self) -> Result<Worker, PoolError> {
        let slot = Slot(Arc::clone(&self.processes));
        if self.processes.fetch_add(1, Ordering::Relaxed) >= self.limits.processes {
            return Err(io::Error::other("too many workers are still ending").into());
        }
        let mut command = Command::new(&self.program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let (sender, answers) = channel();
        let Some((requests, mut output)) = pipes else {
            unreachable!("both pipes were requested");
        };
        let worker = Worker {
            process: Some((child, slot)),
            requests,
            answers,
        };
        // Ends with the process, or at the first thing that is not an answer; either way the
        // closed channel tells the request.
        thread::Builder::new()
            .name("worker-answers".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                while let Ok(answer) = read_answer(&mut output) {
                    if sender.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        Ok(worker)
    }

    fn keep(self: &Arc<Self>, worker: Worker) {
        let mut idle = self.idle.lock();
        if !idle.closing {
            let shared = Arc::downgrade(self);
            idle.closing = thread::Builder::new()
                .name("worker-idle".into())
                .stack_size(128 * 1024)
                .spawn(move || close_unused(&shared))
                .is_ok();
        }
        if idle.closing && idle.workers.len() < self.limits.kept {
            idle.workers.push((Instant::now(), worker));
        } else {
            // Ending a process can take a moment; do not hold the others meanwhile.
            drop(idle);
            drop(worker);
        }
    }
}

fn close_unused(shared: &Weak<Shared>) {
    loop {
        let wait = {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let limit = shared.limits.idle;
            let mut idle = shared.idle.lock();
            let expired = idle
                .workers
                .partition_point(|(since, _)| since.elapsed() >= limit);
            let expired: Vec<_> = idle.workers.drain(..expired).collect();
            let next = idle
                .workers
                .first()
                .map(|(since, _)| limit.saturating_sub(since.elapsed()));
            idle.closing = next.is_some();
            drop(idle);
            drop(expired);
            next
        };
        let Some(wait) = wait else {
            return;
        };
        thread::sleep(wait);
    }
}

/// Answers requests from standard input until the parent closes it or a limit is reached.
/// `handle` returns the answer, or a status other than 0. A panic in it ends the process.
pub fn serve(
    limits: WorkerLimits,
    mut handle: impl FnMut(u8, &Path) -> Result<Vec<u8>, u8>,
) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut memory = Memory::new();
    let mut served = 0;
    while let Some((kind, path)) = read_request(&mut input)? {
        let (status, bytes) = match handle(kind, &path) {
            Ok(bytes) => (0, bytes),
            Err(status) => (status, Vec::new()),
        };
        served += 1;
        let last = served >= limits.requests || memory.held() > limits.memory;
        // Locked only here: a library that prints from another thread must not deadlock.
        write_answer(&mut io::stdout().lock(), status, last, &bytes)?;
        if last {
            break;
        }
    }
    Ok(())
}

fn write_request(output: &mut impl Write, kind: u8, path: &[u8]) -> io::Result<()> {
    let length = u32::try_from(path.len()).map_err(io::Error::other)?;
    let mut request = Vec::with_capacity(5 + path.len());
    request.push(kind);
    request.extend(length.to_le_bytes());
    request.extend(path);
    output.write_all(&request)
}

/// `None` when the parent closed the pipe.
fn read_request(input: &mut impl Read) -> io::Result<Option<(u8, PathBuf)>> {
    let mut kind = [0];
    if input.read(&mut kind)? == 0 {
        return Ok(None);
    }
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let path = read_block(input, u32::from_le_bytes(length), MAX_PATH)?;
    Ok(Some((kind[0], path_from_bytes(path))))
}

fn write_answer(output: &mut impl Write, status: u8, last: bool, bytes: &[u8]) -> io::Result<()> {
    let length = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut header = [0; 8];
    header[..2].copy_from_slice(&MAGIC);
    header[2] = status;
    header[3] = u8::from(last);
    header[4..].copy_from_slice(&length.to_le_bytes());
    output.write_all(&header)?;
    output.write_all(bytes)?;
    output.flush()
}

fn read_answer(input: &mut impl Read) -> io::Result<Answer> {
    let mut header = [0; 8];
    input.read_exact(&mut header)?;
    let [m0, m1, status, last, length @ ..] = header;
    if [m0, m1] != MAGIC || last > 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Answer {
        reply: Reply {
            status,
            bytes: read_block(input, u32::from_le_bytes(length), MAX_REPLY)?,
        },
        last: last == 1,
    })
}

fn read_block(input: &mut impl Read, length: u32, limit: usize) -> io::Result<Vec<u8>> {
    let length = length as usize;
    if length > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes).into()
}

/// As UTF-16, which also carries the names that are not valid Unicode.
#[cfg(windows)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let wide: Vec<u16> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    OsString::from_wide(&wide).into()
}

/// What this process holds, by the best figure each system offers.
struct Memory {
    /// Address space at the start: Linux workers run under a limit on it, so what earlier
    /// requests leave mapped counts even when it is not resident.
    #[cfg(target_os = "linux")]
    mapped: u64,
    #[cfg(not(any(target_os = "linux", windows)))]
    system: Option<sysinfo::System>,
}

#[cfg(target_os = "linux")]
impl Memory {
    fn new() -> Self {
        Self {
            mapped: Self::read().map_or(0, |(_, mapped)| mapped),
        }
    }

    fn held(&mut self) -> u64 {
        Self::read().map_or(0, |(private, mapped)| {
            private.max(mapped.saturating_sub(self.mapped))
        })
    }

    /// Private resident bytes and address space.
    fn read() -> Option<(u64, u64)> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let field = |name: &str| -> Option<u64> {
            let line = status.lines().find_map(|line| line.strip_prefix(name))?;
            let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
            Some(kib * 1024)
        };
        Some((field("RssAnon:")?, field("VmSize:")?))
    }
}

#[cfg(windows)]
impl Memory {
    fn new() -> Self {
        Self {}
    }

    fn held(&mut self) -> u64 {
        cajonera_winshare::private_bytes().unwrap_or(0)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
impl Memory {
    fn new() -> Self {
        Self {
            system: sysinfo::System::new().ok(),
        }
    }

    fn held(&mut self) -> u64 {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        let (Some(system), Ok(pid)) = (&mut self.system, sysinfo::get_current_pid()) else {
            return 0;
        };
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            false,
            ProcessRefreshKind::nothing().with_memory(),
        );
        system.process(pid).map_or(0, |it| it.memory())
    }
}
