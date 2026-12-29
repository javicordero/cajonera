//! Worker threads that take jobs in order and give the results back in that same order.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::mpsc::{channel, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;

/// How often a wait reports back.
const TICK: Duration = Duration::from_millis(20);
/// Jobs waiting for each thread, so none runs out of work while results are being used.
const QUEUED_PER_THREAD: usize = 32;

/// Threads for work that keeps a core busy. One core is left for the rest of the system.
pub(super) fn cpu_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    if cores > 2 { cores - 1 } else { cores }
}

/// Threads that mostly wait for the disk.
pub(super) fn disk_threads() -> usize {
    cpu_threads().min(8)
}

/// A job and where to send its result.
type Job<T, R> = (T, SyncSender<R>);
type Work<T, R> = dyn Fn() -> Box<dyn FnMut(T) -> R> + Send + Sync;

/// Dropping it discards the jobs that have not started and waits for the running ones.
pub(super) struct Pool<T, R> {
    jobs: Option<Sender<Job<T, R>>>,
    queue: Arc<Mutex<Receiver<Job<T, R>>>>,
    pending: VecDeque<(u64, Receiver<R>)>,
    weight: u64,
    max_weight: u64,
    threads: usize,
    workers: Vec<JoinHandle<()>>,
    work: Arc<Work<T, R>>,
    stop: Arc<AtomicBool>,
}

fn stopped() -> io::Error {
    io::Error::other("a worker thread stopped unexpectedly")
}

impl<T: Send + 'static, R: Send + 'static> Pool<T, R> {
    /// `work` runs once in each thread and returns what handles its jobs. `max_weight` limits
    /// the jobs and results in memory, in the unit given to [`Self::submit`].
    pub(super) fn new(
        threads: usize,
        max_weight: u64,
        work: impl Fn() -> Box<dyn FnMut(T) -> R> + Send + Sync + 'static,
    ) -> Self {
        let (jobs, queue) = channel();
        Self {
            jobs: Some(jobs),
            queue: Arc::new(Mutex::new(queue)),
            pending: VecDeque::new(),
            weight: 0,
            max_weight,
            threads: threads.max(1),
            workers: Vec::new(),
            work: Arc::new(work),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether a result has to be taken before submitting more.
    pub(super) fn is_full(&self) -> bool {
        self.weight >= self.max_weight || self.pending.len() >= self.threads * QUEUED_PER_THREAD
    }

    pub(super) fn submit(&mut self, weight: u64, job: T) -> io::Result<()> {
        if self.workers.len() < self.threads {
            let (queue, stop) = (Arc::clone(&self.queue), Arc::clone(&self.stop));
            let work = Arc::clone(&self.work);
            let started = std::thread::Builder::new()
                .name("archive-worker".to_owned())
                .spawn(move || {
                    let mut handle = work();
                    loop {
                        let job = queue.lock().recv();
                        let Ok((job, result)) = job else { return };
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let _ = result.send(handle(job));
                    }
                });
            match started {
                Ok(worker) => self.workers.push(worker),
                // The threads that did start do the work.
                Err(_) if !self.workers.is_empty() => self.threads = self.workers.len(),
                Err(error) => return Err(error),
            }
        }
        let (sender, receiver) = sync_channel(1);
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.send((job, sender)).ok())
            .ok_or_else(stopped)?;
        self.weight += weight;
        self.pending.push_back((weight, receiver));
        Ok(())
    }

    fn taken(&mut self) {
        if let Some((weight, _)) = self.pending.pop_front() {
            self.weight -= weight;
        }
    }

    /// The next result if it is ready.
    pub(super) fn ready(&mut self) -> Option<io::Result<R>> {
        let result = match self.pending.front()?.1.try_recv() {
            Ok(result) => Ok(result),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(stopped()),
        };
        self.taken();
        Some(result)
    }

    /// Wait for the next result, calling `tick` meanwhile. `None` when there are no more jobs.
    pub(super) fn wait(&mut self, mut tick: impl FnMut()) -> Option<io::Result<R>> {
        let result = loop {
            match self.pending.front()?.1.recv_timeout(TICK) {
                Ok(result) => break Ok(result),
                Err(RecvTimeoutError::Timeout) => tick(),
                Err(RecvTimeoutError::Disconnected) => break Err(stopped()),
            }
        };
        self.taken();
        Some(result)
    }
}

impl<T, R> Drop for Pool<T, R> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_the_order_of_the_jobs() {
        let mut pool = Pool::new(4, 10, || {
            Box::new(|n: u64| {
                std::thread::sleep(Duration::from_millis(5 - n % 5));
                n * 2
            })
        });
        let mut results = Vec::new();
        for n in 0..40 {
            while pool.is_full() {
                results.push(pool.wait(|| {}).unwrap().unwrap());
            }
            pool.submit(1, n).unwrap();
        }
        while let Some(result) = pool.wait(|| {}) {
            results.push(result.unwrap());
        }
        assert_eq!(results, (0..40).map(|n| n * 2).collect::<Vec<_>>());
        assert!(pool.ready().is_none());
    }

    #[test]
    fn a_panic_is_an_error_and_dropping_skips_what_waits() {
        let mut pool = Pool::new(1, 100, || {
            Box::new(|n: u32| assert!(n != 0, "expected by the test"))
        });
        pool.submit(1, 0).unwrap();
        assert!(pool.wait(|| {}).unwrap().is_err());

        let done = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&done);
        let mut pool = Pool::new(1, 100, move || {
            let seen = Arc::clone(&seen);
            Box::new(move |last: bool| {
                std::thread::sleep(Duration::from_millis(30));
                seen.fetch_or(last, Ordering::Relaxed);
            })
        });
        pool.submit(1, false).unwrap();
        pool.submit(1, true).unwrap();
        drop(pool);
        assert!(!done.load(Ordering::Relaxed));
    }
}
