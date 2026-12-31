//! Writes a state file on its own thread, so the UI never waits for the disk.

use std::sync::mpsc;
use std::thread::JoinHandle;

/// Saves the latest value it was given. Dropping it waits for the last write.
pub struct StateSaver<T> {
    queue: Option<mpsc::Sender<T>>,
    errors: mpsc::Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> StateSaver<T> {
    /// `write` saves one value. `wake` runs after a failed write, so the UI picks the
    /// error up.
    pub fn start(
        name: &str,
        write: impl Fn(&T) -> Result<(), String> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let (queue, jobs) = mpsc::channel::<T>();
        let (report, errors) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Ok(mut value) = jobs.recv() {
                    // Only the latest one matters.
                    while let Ok(newer) = jobs.try_recv() {
                        value = newer;
                    }
                    if let Err(error) = write(&value)
                        && report.send(error).is_ok()
                    {
                        wake();
                    }
                }
            })
            .ok()?;
        Some(Self {
            queue: Some(queue),
            errors,
            thread: Some(thread),
        })
    }

    pub fn save(&self, value: T) {
        if let Some(queue) = &self.queue {
            let _ = queue.send(value);
        }
    }

    /// The reason of a write that failed since the last call.
    pub fn take_error(&self) -> Option<String> {
        self.errors.try_iter().last()
    }
}

impl<T> Drop for StateSaver<T> {
    fn drop(&mut self) {
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
