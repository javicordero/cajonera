//! Cooperative cancellation and generation checks for long filesystem jobs.
//!
//! A [`TaskGuard`] is owned by whoever schedules work (the core dispatcher, one per pane or
//! job) and handed out as cheap [`Task`] clones. Each task carries the [`Generation`] it was
//! started for and stops as soon as the guard is cancelled or a newer generation supersedes it.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::ids::{CancelToken, Generation};

/// Shared cancellation state for one pane/job. Cloning shares the same state.
#[derive(Clone, Default)]
pub struct TaskGuard {
    inner: Arc<TaskGuardInner>,
}

#[derive(Default)]
struct TaskGuardInner {
    generation: AtomicU64,
    cancel: CancelToken,
}

impl TaskGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// A guard that shares an existing cancellation token (for example the dispatcher's
    /// per-pane token), so cancelling either side stops the work.
    pub fn with_cancel_token(token: CancelToken) -> Self {
        Self {
            inner: Arc::new(TaskGuardInner {
                generation: AtomicU64::new(0),
                cancel: token,
            }),
        }
    }

    /// Start work for `generation`; tasks sharing this guard for older generations become
    /// stale.
    pub fn begin(&self, generation: Generation) -> Task {
        self.supersede(generation);
        Task {
            generation,
            guard: self.clone(),
        }
    }

    /// Mark a newer generation without starting a task (navigation away, new sort, ...).
    pub fn supersede(&self, generation: Generation) {
        self.inner.generation.store(generation.0, Ordering::SeqCst);
    }

    /// Cancel every task sharing this guard. Cancellation is sticky.
    pub fn cancel(&self) {
        self.inner.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.is_cancelled()
    }
}

/// One job's view of a [`TaskGuard`]: cheap to clone, safe to check between entries.
#[derive(Clone)]
pub struct Task {
    generation: Generation,
    guard: TaskGuard,
}

impl Task {
    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn is_cancelled(&self) -> bool {
        self.guard.is_cancelled()
    }

    /// True while the guard was not cancelled and no newer generation was started.
    pub fn is_current(&self) -> bool {
        !self.is_cancelled()
            && self.guard.inner.generation.load(Ordering::SeqCst) == self.generation.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn superseding_makes_old_tasks_stale() {
        let guard = TaskGuard::new();
        let first = guard.begin(Generation(1));
        assert!(first.is_current());

        let second = guard.begin(Generation(2));
        assert!(!first.is_current());
        assert!(second.is_current());

        guard.supersede(Generation(3));
        assert!(!second.is_current());
    }

    #[test]
    fn cancel_is_shared_and_sticky() {
        let token = CancelToken::default();
        let guard = TaskGuard::with_cancel_token(token.clone());
        let task = guard.begin(Generation(1));
        assert!(task.is_current());

        token.cancel();
        assert!(task.is_cancelled());
        assert!(!task.is_current());
    }

    #[test]
    fn begin_after_cancel_stays_cancelled() {
        let guard = TaskGuard::new();
        guard.cancel();
        let task = guard.begin(Generation(1));
        assert!(task.is_cancelled());
        assert!(!task.is_current());
    }
}
