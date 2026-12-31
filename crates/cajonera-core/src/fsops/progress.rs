//! Coalesced progress reporting for running operations.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::events::{OpPhase, OpProgress, Pace};
use crate::ids::OpId;

use super::pace::{PaceMeter, Tally, Work};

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
    /// Speed and time left; `None` for operations that transfer nothing.
    meter: Option<PaceMeter>,
    pace: Pace,
    waiting: bool,
    /// Part of what is done that was only renamed: it says nothing about the speed.
    renamed: Work,
    /// Planned work that will not happen: skipped or failed.
    left_out: Work,
    verify: bool,
    /// `bytes_done` up to where the copies were verified, and what that took reading.
    verified_to: u64,
    verified: Work,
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
            meter: None,
            pace: Pace::default(),
            waiting: false,
            renamed: Work::default(),
            left_out: Work::default(),
            verify: false,
            verified_to: 0,
            verified: Work::default(),
        }
    }

    /// Measure the speed and the time left. `verify` when every copied file is read back.
    pub(crate) fn measuring(mut self, verify: bool) -> Self {
        self.meter = Some(PaceMeter::default());
        self.verify = verify;
        self
    }

    /// Count directory entries, independent of their byte sizes.
    pub(crate) fn measuring_entries(mut self) -> Self {
        let mut meter = PaceMeter::default();
        meter.by_entry = true;
        self.meter = Some(meter);
        self
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(crate) fn interval(&self) -> Duration {
        self.interval
    }

    /// Count entries that were moved without copying them.
    pub(crate) fn add_renamed(&mut self, files: u64, bytes: u64) {
        self.files_done += files;
        self.bytes_done += bytes;
        self.renamed = self.renamed + Work::new(files, bytes);
    }

    /// Planned work accounted for so far, done or not. A mark for [`Self::settle`].
    pub(crate) fn accounted(&self) -> Work {
        Work::new(self.files_done, self.bytes_done) + self.left_out
    }

    /// The part that started at `mark` is over: what it planned and did not do is not
    /// waited for any longer.
    pub(crate) fn settle(&mut self, mark: Work, files: u64, bytes: u64) {
        let missing = (mark + Work::new(files, bytes)) - self.accounted();
        self.left_out = self.left_out + missing;
    }

    /// Leave a planned entry out.
    pub(crate) fn leave_out(&mut self, files: u64, bytes: u64) {
        self.left_out = self.left_out + Work::new(files, bytes);
    }

    /// A file that will be verified starts here.
    pub(crate) fn begin_file(&mut self) {
        self.verified_to = self.bytes_done;
    }

    pub(crate) fn begin_verify(&mut self) {
        self.set_verifying(true);
    }

    pub(crate) fn add_verified(&mut self, bytes: u64) {
        self.verified_to += bytes;
        self.verified.bytes += bytes;
    }

    pub(crate) fn end_verify(&mut self) {
        self.verified.files += 1;
        self.set_verifying(false);
    }

    fn set_verifying(&mut self, verifying: bool) {
        let done = self.tally();
        if let Some(meter) = &mut self.meter {
            meter.set_verifying(Instant::now(), done, verifying);
        }
    }

    /// Stop measuring while the user decides something, and take the figures off the
    /// screen: they are not true meanwhile.
    pub fn begin_wait(&mut self, id: OpId, sink: &mut dyn ProgressSink) {
        let done = self.tally();
        if let Some(meter) = &mut self.meter {
            meter.pause(Instant::now(), done);
            self.waiting = true;
            let shown = std::mem::take(&mut self.pace) != Pace::default();
            if shown {
                self.maybe_emit(id, sink, true);
            }
        }
    }

    pub fn end_wait(&mut self) {
        let done = self.tally();
        if let Some(meter) = &mut self.meter {
            meter.resume(Instant::now(), done);
        }
        self.waiting = false;
    }

    fn tally(&self) -> Tally {
        Tally {
            copy: Work::new(self.files_done, self.bytes_done) - self.renamed,
            verify: self.verified,
        }
    }

    fn left(&self) -> Option<Tally> {
        let total = Work::new(self.files_total?, self.bytes_total?);
        let copy = total - self.accounted();
        let verify = if self.verify {
            // What was copied of the current file is still to be read back.
            copy + Work::new(0, self.bytes_done.saturating_sub(self.verified_to))
        } else {
            Work::default()
        };
        Some(Tally { copy, verify })
    }

    fn measure(&mut self, now: Instant) {
        let (done, left) = if self.meter.as_ref().is_some_and(|meter| meter.by_entry) {
            let entries = |files| Tally {
                copy: Work::new(files, 0),
                ..Tally::default()
            };
            (
                entries(self.files_done),
                self.files_total
                    .map(|total| entries(total.saturating_sub(self.accounted().files))),
            )
        } else {
            (self.tally(), self.left())
        };
        if let Some(meter) = &mut self.meter {
            self.pace = if self.phase == OpPhase::Running && !self.waiting {
                meter.observe(now, done, left)
            } else {
                Pace::default()
            };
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
            pace: self.pace,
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
            self.measure(now);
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

    #[test]
    fn entry_rate_ignores_bytes_and_excludes_failed_items_from_time_left() {
        let mut reporter = ProgressReporter::new(Duration::ZERO).measuring_entries();
        reporter.phase = OpPhase::Running;
        reporter.files_total = Some(1500);
        reporter.leave_out(100, 0);
        let start = Instant::now();
        for second in 0..=20 {
            reporter.files_done = 10 * second;
            reporter.bytes_done = if second >= 10 { 1 << 40 } else { 0 };
            reporter.measure(start + Duration::from_secs(second));
        }
        assert_eq!(reporter.pace.bytes_per_second, None);
        assert_eq!(reporter.pace.files_per_second, Some(10));
        assert_eq!(reporter.pace.remaining, Some(Duration::from_secs(120)));
        reporter.files_total = None;
        reporter.measure(start + Duration::from_secs(21));
        assert_eq!(reporter.pace.remaining, None);
        reporter.phase = OpPhase::Done;
        reporter.measure(start + Duration::from_secs(22));
        assert_eq!(reporter.pace, Pace::default());
    }

    #[test]
    fn slow_entry_operations_do_not_claim_one_file_per_second() {
        let mut reporter = ProgressReporter::new(Duration::ZERO).measuring_entries();
        reporter.phase = OpPhase::Running;
        let start = Instant::now();
        reporter.measure(start);
        reporter.files_done = 1;
        reporter.measure(start + Duration::from_secs(3));
        assert_eq!(reporter.pace.files_per_second, Some(0));
        assert_eq!(reporter.pace.remaining, None);
    }

    /// Ten files of 100 bytes are planned.
    fn measuring(verify: bool) -> ProgressReporter {
        let mut reporter = ProgressReporter::new(Duration::ZERO).measuring(verify);
        reporter.phase = OpPhase::Running;
        reporter.files_total = Some(10);
        reporter.bytes_total = Some(1000);
        reporter
    }

    fn left(reporter: &ProgressReporter) -> (Work, Work) {
        let left = reporter.left().unwrap();
        (left.copy, left.verify)
    }

    #[test]
    fn what_was_skipped_or_failed_is_not_left() {
        let mut reporter = measuring(false);
        reporter.leave_out(2, 200);
        assert_eq!(left(&reporter).0, Work::new(8, 800));

        // An item of five files: one copied, one half way when it failed.
        let mark = reporter.accounted();
        reporter.files_done += 1;
        reporter.bytes_done += 150;
        reporter.settle(mark, 5, 500);
        assert_eq!(left(&reporter).0, Work::new(3, 300));
        assert_eq!((reporter.files_done, reporter.bytes_done), (1, 150));
    }

    #[test]
    fn renamed_items_are_done_but_say_nothing_about_the_speed() {
        let mut reporter = measuring(false);
        reporter.add_renamed(4, 400);
        assert_eq!((reporter.files_done, reporter.bytes_done), (4, 400));
        assert_eq!(left(&reporter).0, Work::new(6, 600));
        assert_eq!(reporter.tally().copy, Work::default());
    }

    #[test]
    fn copied_bytes_are_left_to_verify_until_they_are_read_back() {
        let mut reporter = measuring(true);
        assert_eq!(left(&reporter), (Work::new(10, 1000), Work::new(10, 1000)));
        reporter.begin_file();
        reporter.bytes_done += 100;
        assert_eq!(left(&reporter), (Work::new(10, 900), Work::new(10, 1000)));
        reporter.begin_verify();
        reporter.add_verified(60);
        assert_eq!(left(&reporter).1, Work::new(10, 940));
        reporter.add_verified(40);
        reporter.end_verify();
        reporter.files_done += 1;
        assert_eq!(left(&reporter), (Work::new(9, 900), Work::new(9, 900)));

        // The next one fails half way: its bytes are not waited for.
        let mark = reporter.accounted();
        reporter.begin_file();
        reporter.bytes_done += 50;
        reporter.settle(mark, 1, 100);
        reporter.begin_file();
        assert_eq!(left(&reporter), (Work::new(8, 800), Work::new(8, 800)));
    }

    #[test]
    fn a_wait_takes_the_figures_off_the_screen() {
        let mut events = Vec::new();
        let mut sink = |progress: OpProgress| events.push(progress);
        let mut reporter = measuring(false);
        reporter.begin_wait(OpId(1), &mut sink);
        reporter.end_wait();
        reporter.pace.bytes_per_second = Some(5);
        reporter.begin_wait(OpId(1), &mut sink);
        reporter.end_wait();
        // Nothing was on screen the first time.
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].pace, Pace::default());
    }
}
