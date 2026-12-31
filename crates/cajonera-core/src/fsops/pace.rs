//! How fast a transfer goes and how long it has left.
//!
//! Pure arithmetic: the caller hands in the instants, so tests run on a made-up clock, and
//! it is only asked when a progress event is due, never per copied block.
//!
//! - A file costs time of its own besides its bytes. Both costs are fitted together, so
//!   thousands of small files do not make a large one look slow, nor the other way round.
//! - Copying and re-reading to verify are timed apart: neither spoils the other's average.
//! - Waiting for the user is not time spent copying.
//! - The time left is only told while the estimate holds still, rounded as a person would.

use std::ops::{Add, Sub};
use std::time::{Duration, Instant};

use crate::events::Pace;

/// Observations shorter than this are added up first (seconds).
const BUCKET: f64 = 0.2;
/// How far back the costs remember (seconds of work).
const COST_MEMORY: f64 = 8.0;
/// How far back the speed on screen remembers.
const SPEED_MEMORY: f64 = 4.0;
/// How slowly the time left follows new estimates, and how slowly that is trusted. The
/// first is the longer one, so an estimate that keeps moving away is noticed.
const SMOOTHING: f64 = 12.0;
const TRUST: f64 = 3.0;
/// The speed on screen changes this often at most.
const SPEED_REFRESH: f64 = 1.0;
/// Longest gap taken as work: a computer that slept did not spend the night copying.
const LONGEST_GAP: f64 = 30.0;
/// What a file is assumed to cost, in MiB, until files of other sizes tell.
const FILE_COST: f64 = 0.5;
/// How much evidence it takes to move away from [`FILE_COST`].
const DOUBT: f64 = 0.05;
/// Relative error below which the estimate starts to be told, and above which it stops.
const STEADY: f64 = 0.15;
const UNSTEADY: f64 = 0.3;

const MIB: f64 = 1024.0 * 1024.0;

/// An amount of work, in bytes and entries.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Work {
    pub bytes: u64,
    pub files: u64,
}

impl Work {
    pub fn new(files: u64, bytes: u64) -> Self {
        Self { bytes, files }
    }

    fn is_none(self) -> bool {
        self == Self::default()
    }
}

impl Add for Work {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            files: self.files.saturating_add(other.files),
        }
    }
}

/// Never below zero: a failed file gives its bytes back.
impl Sub for Work {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_sub(other.bytes),
            files: self.files.saturating_sub(other.files),
        }
    }
}

/// Work of each kind, either already done or still to do.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Tally {
    pub copy: Work,
    pub verify: Work,
}

/// What bytes and files cost, learnt from recent work: a decayed least-squares fit of
/// `time = a * bytes + b * files`, pulled towards [`FILE_COST`] while every file is alike.
#[derive(Clone, Copy, Debug, Default)]
struct Cost {
    seconds: f64,
    mib: f64,
    files: f64,
    // Sums of products; `x` is the size with the assumed cost of its files added.
    xx: f64,
    xf: f64,
    ff: f64,
    xt: f64,
    ft: f64,
    pending: (f64, f64, f64),
}

impl Cost {
    fn add(&mut self, seconds: f64, work: Work) {
        self.pending.0 += seconds;
        self.pending.1 += work.bytes as f64 / MIB;
        self.pending.2 += work.files as f64;
        if self.pending.0 < BUCKET {
            return;
        }
        let (t, mib, f) = std::mem::take(&mut self.pending);
        let keep = (-t / COST_MEMORY).exp();
        let x = mib + FILE_COST * f;
        for (sum, new) in [
            (&mut self.seconds, t),
            (&mut self.mib, mib),
            (&mut self.files, f),
            (&mut self.xx, x * x),
            (&mut self.xf, x * f),
            (&mut self.ff, f * f),
            (&mut self.xt, x * t),
            (&mut self.ft, f * t),
        ] {
            *sum = *sum * keep + new;
        }
    }

    /// Seconds that `left` will take, or `None` before anything was measured.
    fn predict(&self, left: Work) -> Option<f64> {
        if left.is_none() {
            return Some(0.0);
        }
        if self.xx <= 0.0 {
            return None;
        }
        let spread = self.ff * (1.0 + DOUBT) - self.xf * self.xf / self.xx;
        let extra = if spread > f64::EPSILON {
            (self.ft - self.xf * self.xt / self.xx) / spread
        } else {
            0.0
        };
        let per_mib = ((self.xt - extra * self.xf) / self.xx).max(0.0);
        let per_file = (per_mib * FILE_COST + extra).max(0.0);
        // The fit only says how the time splits between bytes and files. Bursts bias its
        // level, so that one comes from the totals.
        let explained = per_mib * self.mib + per_file * self.files;
        if explained <= 0.0 {
            return None;
        }
        let raw = per_mib * left.bytes as f64 / MIB + per_file * left.files as f64;
        Some(raw * self.seconds / explained)
    }
}

/// Measures one operation. See the module documentation.
#[derive(Clone, Debug)]
pub(crate) struct PaceMeter {
    /// Where the running measurement started; `None` before the first and while waiting.
    last: Option<(Instant, Tally)>,
    copying: Cost,
    verifying: Cost,
    /// Seconds measured so far, without the waits.
    busy: f64,
    /// When the verification under way started, in `busy` seconds.
    verify_started: Option<f64>,
    /// Use entry counts for delete, trash and restore.
    pub by_entry: bool,
    /// Decayed units (bytes or entries) and seconds, for the speed.
    recent: (f64, f64),
    speed: Option<u64>,
    speed_at: f64,
    estimated_at: f64,
    /// When it should end, in `busy` seconds, smoothed.
    finish: Option<f64>,
    /// How far new estimates fall from the smoothed one, relative to it.
    drift: f64,
    steady: bool,
    left: Option<u64>,
}

impl Default for PaceMeter {
    fn default() -> Self {
        Self {
            last: None,
            copying: Cost::default(),
            verifying: Cost::default(),
            busy: 0.0,
            verify_started: None,
            by_entry: false,
            recent: (0.0, 0.0),
            speed: None,
            speed_at: 0.0,
            estimated_at: 0.0,
            finish: None,
            drift: 1.0,
            steady: false,
            left: None,
        }
    }
}

impl PaceMeter {
    /// Take in the work done until `now` and say how it goes. `left` is what remains, or
    /// `None` when the total is unknown.
    pub fn observe(&mut self, now: Instant, done: Tally, left: Option<Tally>) -> Pace {
        self.lap(now, done);
        self.last = Some((now, done));
        let speed = self.speed_now();
        Pace {
            bytes_per_second: speed.filter(|_| !self.by_entry),
            files_per_second: speed.filter(|_| self.by_entry),
            remaining: self.remaining(left).map(Duration::from_secs),
        }
    }

    /// Stop the clock: what follows is not work.
    pub fn pause(&mut self, now: Instant, done: Tally) {
        self.lap(now, done);
        self.last = None;
    }

    /// Start the clock again after [`Self::pause`].
    pub fn resume(&mut self, now: Instant, done: Tally) {
        self.last = Some((now, done));
    }

    /// Say whether what follows is the verification of a copied file.
    pub fn set_verifying(&mut self, now: Instant, done: Tally, verifying: bool) {
        self.lap(now, done);
        self.last = Some((now, done));
        self.verify_started = verifying.then_some(self.busy);
    }

    fn lap(&mut self, now: Instant, done: Tally) {
        let Some((then, before)) = self.last else {
            return;
        };
        let seconds = now
            .saturating_duration_since(then)
            .as_secs_f64()
            .min(LONGEST_GAP);
        self.busy += seconds;
        if self.verify_started.is_some() {
            let guessed = self.verifying.xx <= 0.0;
            self.verifying.add(seconds, done.verify - before.verify);
            if guessed && self.verifying.xx > 0.0 {
                // Knowing at last what reading back takes is news, not a wavering estimate.
                self.finish = None;
            }
            return;
        }
        let copied = done.copy - before.copy;
        self.copying.add(seconds, copied);
        let keep = (-seconds / SPEED_MEMORY).exp();
        let units = if self.by_entry {
            copied.files
        } else {
            copied.bytes
        };
        self.recent.0 = self.recent.0 * keep + units as f64;
        self.recent.1 = self.recent.1 * keep + seconds;
    }

    fn speed_now(&mut self) -> Option<u64> {
        if self.busy - self.speed_at >= SPEED_REFRESH {
            self.speed_at = self.busy;
            let speed = self.recent.0 / self.recent.1.max(f64::EPSILON);
            self.speed = if self.by_entry {
                (speed > 0.0).then_some(if speed < 1.0 { 0 } else { speed.round() as u64 })
            } else {
                (speed >= 1.0).then_some(speed as u64)
            };
        }
        // Nothing is being copied during a long verification.
        let verifying = self
            .verify_started
            .is_some_and(|started| self.busy - started > 2.0 * SPEED_REFRESH);
        self.speed.filter(|_| !verifying)
    }

    fn remaining(&mut self, left: Option<Tally>) -> Option<u64> {
        let estimate = left
            .filter(|left| *left != Tally::default())
            .and_then(|left| {
                let copy = self.copying.predict(left.copy)?;
                // Until one file was verified, reading back is taken to go as copying does.
                let verify = self
                    .verifying
                    .predict(left.verify)
                    .or_else(|| self.copying.predict(left.verify))?;
                Some(copy + verify)
            });
        let Some(estimate) = estimate else {
            self.left = None;
            return None;
        };
        let elapsed = self.busy - self.estimated_at;
        self.estimated_at = self.busy;
        // At the start every estimate counts the same, not the first one the most.
        let share = elapsed / self.busy.max(f64::EPSILON);
        let follow = (1.0 - (-elapsed / SMOOTHING).exp()).max(share);
        let trust = 1.0 - (-elapsed / TRUST).exp();
        let end = self.busy + estimate;
        let finish = self
            .finish
            .map_or(end, |finish| finish + (end - finish) * follow);
        self.finish = Some(finish);
        let left = (finish - self.busy).max(0.0);
        // A few seconds up or down are not a change of plans.
        let off = (estimate - left).abs() / estimate.max(left).max(5.0);
        self.drift += (off - self.drift) * trust;
        self.steady = self.drift < if self.steady { UNSTEADY } else { STEADY };
        self.left = self.steady.then(|| rounded(left, self.left));
        self.left
    }
}

/// Seconds between the figures a person would say around `seconds`.
fn step(seconds: f64) -> f64 {
    match seconds {
        s if s < 20.0 => 5.0,
        s if s < 55.0 => 10.0,
        s if s < 3600.0 => 60.0,
        s if s < 3.0 * 3600.0 => 5.0 * 60.0,
        s if s < 10.0 * 3600.0 => 30.0 * 60.0,
        _ => 3600.0,
    }
}

/// Round to a figure a person would say, keeping `shown` while it is still about right.
fn rounded(seconds: f64, shown: Option<u64>) -> u64 {
    let width = step(seconds);
    if let Some(shown) = shown {
        let near = 0.75 * width.min(step(shown as f64));
        if (seconds - shown as f64).abs() <= near {
            return shown;
        }
    }
    ((seconds / width).round() * width).max(5.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    /// Drives a meter on a made-up clock.
    struct Bench {
        meter: PaceMeter,
        now: Instant,
        done: Tally,
        total: Tally,
        seen: Vec<Pace>,
    }

    impl Bench {
        fn new(copy: Work, verify: bool) -> Self {
            let mut bench = Self {
                meter: PaceMeter::default(),
                now: Instant::now(),
                done: Tally::default(),
                total: Tally {
                    copy,
                    verify: if verify { copy } else { Work::default() },
                },
                seen: Vec::new(),
            };
            bench.look();
            bench
        }

        fn left(&self) -> Tally {
            Tally {
                copy: self.total.copy - self.done.copy,
                verify: self.total.verify - self.done.verify,
            }
        }

        fn look(&mut self) -> Pace {
            let pace = self.meter.observe(self.now, self.done, Some(self.left()));
            self.seen.push(pace);
            pace
        }

        fn copy(&mut self, millis: u64, files: u64, bytes: u64) -> Pace {
            self.now += Duration::from_millis(millis);
            self.done.copy = self.done.copy + Work::new(files, bytes);
            self.look()
        }

        fn verify(&mut self, millis: u64, files: u64, bytes: u64) -> Pace {
            self.now += Duration::from_millis(millis);
            self.done.verify = self.done.verify + Work::new(files, bytes);
            self.look()
        }

        /// `seconds` of copying at `rate` bytes per second, ten looks each.
        fn steady(&mut self, seconds: u64, rate: u64) -> Pace {
            for _ in 0..seconds * 10 {
                self.copy(100, 0, rate / 10);
            }
            *self.seen.last().unwrap()
        }

        fn figures(&self) -> Vec<u64> {
            let mut figures: Vec<u64> = self
                .seen
                .iter()
                .filter_map(|pace| pace.remaining.map(|left| left.as_secs()))
                .collect();
            figures.dedup();
            figures
        }
    }

    fn near(pace: Pace, seconds: u64) -> bool {
        pace.remaining
            .is_some_and(|left| left.as_secs().abs_diff(seconds) * 10 <= seconds * 3)
    }

    #[test]
    fn a_steady_copy_says_its_speed_and_counts_down() {
        let mut bench = Bench::new(Work::new(1, 100 * 300 * MB), false);
        let first = bench.copy(100, 0, 10 * MB);
        assert_eq!(first, Pace::default(), "one look says nothing yet");
        let pace = bench.steady(10, 100 * MB);
        assert!(pace.bytes_per_second.unwrap().abs_diff(100 * MB) < MB);
        assert_eq!(pace.remaining, Some(Duration::from_secs(5 * 60)));
        bench.steady(289, 100 * MB);
        let figures = bench.figures();
        assert!(
            figures.windows(2).all(|pair| pair[1] < pair[0]),
            "only counts down: {figures:?}"
        );
        assert_eq!(figures, [300, 240, 180, 120, 60, 50, 40, 30, 20, 15, 10, 5]);
    }

    #[test]
    fn a_wavering_speed_does_not_make_the_time_jump() {
        let mut bench = Bench::new(Work::new(1, 100 * 300 * MB), false);
        for second in 0..200u64 {
            // From nothing to double, as a write cache that fills and empties.
            let rate = [100, 200, 0, 100, 160, 40][second as usize % 6] * MB;
            bench.steady(1, rate);
        }
        let figures = bench.figures();
        assert!(figures.len() <= 6, "changes too often: {figures:?}");
        assert!(
            figures.windows(2).all(|pair| pair[1] < pair[0]),
            "goes back up: {figures:?}"
        );
    }

    #[test]
    fn a_change_of_speed_hides_the_time_until_it_is_known_again() {
        let mut bench = Bench::new(Work::new(1, 200_000 * MB), false);
        assert!(near(bench.steady(20, 1000 * MB), 180));
        // The fast part of the disk is full.
        let before = bench.seen.len();
        let after = bench.steady(60, 100 * MB);
        assert!(
            bench.seen[before..]
                .iter()
                .any(|pace| pace.remaining.is_none()),
            "not told while it changes"
        );
        assert!(near(after, 1740), "{after:?}");
    }

    #[test]
    fn small_files_do_not_make_a_large_one_look_slow() {
        // 20 s of 4 KiB files, 1 ms each, and a 10 GiB file to go. By bytes alone it
        // would take 44 minutes.
        let small = 20_000;
        let total = Work::new(small + 1, small * 4096 + 10 * 1024 * MB);
        let mut bench = Bench::new(total, false);
        for _ in 0..200 {
            bench.copy(100, 100, 100 * 4096);
        }
        let pace = *bench.seen.last().unwrap();
        assert!(pace.bytes_per_second.unwrap() < 5 * MB, "the real speed");
        assert!(pace.remaining.unwrap() < Duration::from_secs(60));
    }

    #[test]
    fn a_large_file_does_not_make_small_ones_look_fast() {
        // Both kinds were seen: 400 MiB/s, and 5 ms for each small file.
        let mut bench = Bench::new(Work::new(40_000, 8_000 * MB), false);
        for _ in 0..5 {
            bench.steady(2, 400 * MB);
            for _ in 0..20 {
                bench.copy(100, 20, 20 * 4096);
            }
        }
        // No large file is left, and the bytes of the small ones take next to nothing.
        bench.total.copy.bytes = bench.done.copy.bytes + bench.left().copy.files * 4096;
        for _ in 0..50 {
            bench.copy(100, 20, 20 * 4096);
        }
        let left = bench.left().copy.files * 5 / 1000;
        let pace = *bench.seen.last().unwrap();
        assert!(near(pace, left), "{pace:?} instead of {left}");
    }

    #[test]
    fn waiting_for_an_answer_does_not_count() {
        let mut bench = Bench::new(Work::new(1, 100 * 200 * MB), false);
        let before = bench.steady(20, 100 * MB);
        bench.meter.pause(bench.now, bench.done);
        bench.now += Duration::from_secs(600);
        bench.meter.resume(bench.now, bench.done);
        let after = bench.copy(100, 0, 10 * MB);
        assert_eq!(after.remaining, before.remaining);
        assert!(after.bytes_per_second.unwrap() > 99 * MB);
    }

    #[test]
    fn a_computer_that_slept_recovers_soon() {
        let mut bench = Bench::new(Work::new(1, 100 * 600 * MB), false);
        bench.steady(20, 100 * MB);
        bench.now += Duration::from_secs(8 * 3600);
        let pace = bench.steady(90, 100 * MB);
        assert!(near(pace, 490), "{pace:?}");
    }

    #[test]
    fn verifying_is_part_of_what_is_left() {
        // Two files of 6 GiB, copied at 100 MiB/s and read back at 600.
        let size = 6_000 * MB;
        let mut bench = Bench::new(Work::new(2, 2 * size), true);
        let pace = bench.steady(50, 100 * MB);
        assert!(
            near(pace, 70 + 120),
            "both copies and both readings: {pace:?}"
        );
        bench.steady(10, 100 * MB);

        bench.meter.set_verifying(bench.now, bench.done, true);
        for _ in 0..100 {
            bench.verify(100, 0, 60 * MB);
        }
        let pace = *bench.seen.last().unwrap();
        assert_eq!(pace.bytes_per_second, None, "nothing is being copied");
        bench.meter.set_verifying(bench.now, bench.done, false);

        bench.copy(100, 1, 0);
        let pace = bench.steady(5, 100 * MB);
        assert!(pace.bytes_per_second.unwrap().abs_diff(100 * MB) < 2 * MB);
        assert!(near(pace, 55 + 10), "{pace:?}");
    }

    #[test]
    fn the_last_file_still_has_time_left_while_reading_it_back() {
        let mut bench = Bench::new(Work::new(1, 1500 * MB), true);
        bench.steady(60, 25 * MB);
        bench.meter.set_verifying(bench.now, bench.done, true);
        for _ in 0..500 {
            bench.verify(100, 0, 2 * MB);
        }
        let pace = bench.seen.last().unwrap();
        assert_eq!(pace.bytes_per_second, None);
        assert_eq!(pace.remaining, Some(Duration::from_secs(30)));
    }

    #[test]
    fn without_a_total_there_is_a_speed_but_no_time() {
        let mut meter = PaceMeter::default();
        let mut now = Instant::now();
        let mut pace = Pace::default();
        for look in 0..200u64 {
            let done = Tally {
                copy: Work::new(0, look * 10 * MB),
                verify: Work::default(),
            };
            pace = meter.observe(now, done, None);
            now += Duration::from_millis(100);
        }
        assert!(pace.bytes_per_second.is_some());
        assert_eq!(pace.remaining, None);
    }

    #[test]
    fn nothing_left_says_no_time() {
        let mut bench = Bench::new(Work::new(1, 2000 * MB), false);
        let pace = bench.steady(20, 100 * MB);
        assert_eq!(bench.left().copy.bytes, 0);
        assert!(pace.remaining.is_some(), "the file is not in place yet");
        assert_eq!(bench.copy(100, 1, 0).remaining, None);
    }

    #[test]
    fn times_are_rounded_as_a_person_would() {
        for (seconds, said) in [
            (0.0, 5),
            (6.0, 5),
            (13.0, 15),
            (34.0, 30),
            (58.0, 60),
            (100.0, 120),
            (3590.0, 3600),
            (4000.0, 3900),
            (5.0 * 3600.0 + 700.0, 5 * 3600),
        ] {
            assert_eq!(rounded(seconds, None), said, "{seconds}");
        }
        // Around the edge between two figures, the one on screen stays.
        assert_eq!(rounded(88.0, Some(120)), 120);
        assert_eq!(rounded(92.0, Some(60)), 60);
        assert_eq!(rounded(50.0, Some(60)), 50);
    }
}
