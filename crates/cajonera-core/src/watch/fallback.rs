//! Polling fallback for paths the backend cannot watch reliably.
//!
//! Network mounts often deliver no events at all and inotify can hit its watch limit. Those
//! paths are moved here and refreshed on a configurable interval (or only by an explicit
//! manual refresh when no interval is configured). The interval is clamped to a sane range so
//! a bad config can never turn into a tight polling loop.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Smallest accepted polling interval, even if a caller asks for less.
pub const MIN_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Largest accepted polling interval.
pub const MAX_POLL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Set of fallback paths plus the next time they should be refreshed.
///
/// The schedule can be paused (window hidden, no visible pane): while paused it reports no
/// deadline, so the worker keeps zero polling work. Resuming schedules one refresh interval
/// ahead; the caller is expected to request one immediate rescan to revalidate what changed
/// while nobody was looking.
#[derive(Clone, Debug)]
pub struct PollSchedule {
    interval: Option<Duration>,
    paths: BTreeSet<PathBuf>,
    next: Option<Instant>,
    paused: bool,
}

impl PollSchedule {
    /// `None` disables polling entirely: then only manual refresh is available.
    pub fn new(interval: Option<Duration>) -> Self {
        let interval = interval.map(|d| d.clamp(MIN_POLL_INTERVAL, MAX_POLL_INTERVAL));
        Self {
            interval,
            paths: BTreeSet::new(),
            next: None,
            paused: false,
        }
    }

    /// Suspend automatic polling (no visible pane). Paths and their schedule are kept.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resume automatic polling. Returns whether any path is scheduled, in which case the
    /// caller should request one immediate rescan to revalidate the paused interval.
    pub fn resume(&mut self, now: Instant) -> bool {
        self.paused = false;
        let Some(interval) = self.interval else {
            return false;
        };
        if self.paths.is_empty() {
            return false;
        }
        self.next = now.checked_add(interval);
        true
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn enabled(&self) -> bool {
        self.interval.is_some()
    }

    pub fn interval(&self) -> Option<Duration> {
        self.interval
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.paths.iter()
    }

    /// Add a path that could not be watched. No-op when polling is disabled.
    pub fn add(&mut self, path: PathBuf, now: Instant) {
        let Some(interval) = self.interval else {
            return;
        };
        let was_empty = self.paths.is_empty();
        self.paths.insert(path);
        if was_empty || self.next.is_none() {
            self.next = now.checked_add(interval);
        }
    }

    pub fn remove(&mut self, path: &Path) {
        self.paths.remove(path);
        if self.paths.is_empty() {
            self.next = None;
        }
    }

    /// Keep only paths accepted by `keep` (used when the watch scope is replaced).
    pub fn retain(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        self.paths.retain(|path| keep(path));
        if self.paths.is_empty() {
            self.next = None;
        }
    }

    pub fn clear(&mut self) {
        self.paths.clear();
        self.next = None;
    }

    pub fn is_due(&self, now: Instant) -> bool {
        !self.paused && self.next.is_some_and(|next| now >= next)
    }

    /// If due, return the paths to refresh and schedule the next poll.
    pub fn poll(&mut self, now: Instant) -> Option<Vec<PathBuf>> {
        let interval = self.interval?;
        if self.paused || self.paths.is_empty() || !self.is_due(now) {
            return None;
        }
        self.next = now.checked_add(interval);
        Some(self.paths.iter().cloned().collect())
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        if self.paused {
            return None;
        }
        self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    #[test]
    fn clamps_interval_to_avoid_tight_loops() {
        assert_eq!(
            PollSchedule::new(Some(Duration::from_millis(0))).interval(),
            Some(MIN_POLL_INTERVAL)
        );
        assert_eq!(
            PollSchedule::new(Some(Duration::from_secs(60))).interval(),
            Some(Duration::from_secs(60))
        );
        assert_eq!(PollSchedule::new(None).interval(), None);
    }

    #[test]
    fn disabled_schedule_ignores_paths() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(None);
        schedule.add(p("a"), now);
        assert!(schedule.is_empty());
        assert_eq!(schedule.next_deadline(), None);
        assert!(schedule.poll(now + Duration::from_secs(60)).is_none());
    }

    #[test]
    fn polls_once_per_interval() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(Some(Duration::from_secs(2)));
        schedule.add(p("a"), now);
        schedule.add(p("b"), now + Duration::from_millis(1));

        assert!(!schedule.is_due(now + Duration::from_secs(1)));
        assert!(schedule.poll(now + Duration::from_secs(1)).is_none());

        let due = schedule.poll(now + Duration::from_secs(2));
        assert_eq!(due, Some(vec![p("a"), p("b")]));
        assert!(!schedule.is_due(now + Duration::from_secs(3)));
        assert!(schedule.poll(now + Duration::from_secs(4)).is_some());
    }

    #[test]
    fn removing_last_path_clears_deadline() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(Some(Duration::from_secs(2)));
        schedule.add(p("a"), now);
        assert!(schedule.next_deadline().is_some());
        schedule.remove(&p("a"));
        assert_eq!(schedule.next_deadline(), None);
    }

    #[test]
    fn pause_suspends_deadline_and_resume_reschedules() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(Some(Duration::from_secs(2)));
        schedule.add(p("a"), now);
        schedule.pause();
        assert!(schedule.is_paused());
        assert_eq!(schedule.next_deadline(), None);
        assert!(!schedule.is_due(now + Duration::from_secs(60)));
        assert!(schedule.poll(now + Duration::from_secs(60)).is_none());

        assert!(schedule.resume(now + Duration::from_secs(60)));
        assert!(
            !schedule.is_due(now + Duration::from_secs(61)),
            "resume must not poll immediately twice"
        );
        assert!(
            schedule.poll(now + Duration::from_secs(62)).is_some(),
            "resumed schedule polls again"
        );
    }

    #[test]
    fn resume_without_paths_needs_no_rescan() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(Some(Duration::from_secs(2)));
        schedule.pause();
        assert!(!schedule.resume(now));
        assert!(!schedule.is_paused());
        assert_eq!(schedule.next_deadline(), None);
    }

    #[test]
    fn retain_drops_paths_outside_scope() {
        let now = Instant::now();
        let mut schedule = PollSchedule::new(Some(Duration::from_secs(2)));
        schedule.add(p("a"), now);
        schedule.add(p("b"), now);
        schedule.retain(|path| path == p("b"));
        let due = schedule.poll(now + Duration::from_secs(2));
        assert_eq!(due, Some(vec![p("b")]));
    }
}
