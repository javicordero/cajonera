//! Coalesced progress reporting for running operations.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::events::{OpPhase, OpProgress};
use crate::ids::OpId;

/// Destination of progress events (usually a channel sender or a test closure).
pub trait ProgressSink {
    fn progress(&mut self, progress: OpProgress);
}

impl<F> ProgressSink for F
where
    F: FnMut(OpProgress),
{
    fn progress(&mut self, progress: OpProgress) {
        self(progress);
    }
}

/// Builds [`OpProgress`] snapshots and rate-limits them so a 64 KiB chunk loop cannot
/// flood the UI channel.
pub struct ProgressReporter {
    pub phase: OpPhase,
    pub files_done: u64,
    pub files_total: Option<u64>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub errors: u32,
    pub current: PathBuf,
    interval: Duration,
    last_emit: Option<Instant>,
}

impl ProgressReporter {
    pub fn new(interval: Duration) -> Self {
        Self {
            phase: OpPhase::Planning,
            files_done: 0,
            files_total: None,
            bytes_done: 0,
            bytes_total: None,
            errors: 0,
            current: PathBuf::new(),
            interval,
            last_emit: None,
        }
    }

    pub fn snapshot(&self, id: OpId) -> OpProgress {
        OpProgress {
            id,
            phase: self.phase,
            files_done: self.files_done,
            files_total: self.files_total,
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
            current: self.current.clone(),
            errors: self.errors,
        }
    }

    /// Emit when forced, on the first event, or once the coalescing interval elapsed.
    pub fn maybe_emit(&mut self, id: OpId, sink: &mut dyn ProgressSink, force: bool) {
        let now = Instant::now();
        let due = force
            || match self.last_emit {
                None => true,
                Some(last) => now.duration_since(last) >= self.interval,
            };
        if due {
            self.last_emit = Some(now);
            sink.progress(self.snapshot(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_events_within_the_interval() {
        let mut sink_events = Vec::new();
        {
            let mut sink = |progress: OpProgress| sink_events.push(progress);
            let mut reporter = ProgressReporter::new(Duration::from_secs(3600));
            reporter.maybe_emit(OpId(1), &mut sink, false); // first always
            reporter.bytes_done = 10;
            reporter.maybe_emit(OpId(1), &mut sink, false); // coalesced
            reporter.bytes_done = 20;
            reporter.maybe_emit(OpId(1), &mut sink, true); // forced
        }
        assert_eq!(sink_events.len(), 2);
        assert_eq!(sink_events[1].bytes_done, 20);
    }
}
