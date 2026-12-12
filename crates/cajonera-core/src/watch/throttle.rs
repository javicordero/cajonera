//! Refresh coalescing for tree-like consumers.
//!
//! Fine-grained events are already debounced by `notify-debouncer-full`; this throttle is
//! only for refresh-type events ([`FsEvent::Overflow`] and [`FsEvent::Rescan`]) where a full
//! directory rescan is the consumer's response. It enforces:
//!
//! - the first refresh is delivered immediately;
//! - at most one refresh per window (500 ms by default) afterwards;
//! - the most recent buffered refresh is always delivered when the window elapses, never
//!   dropped (an Overflow always wins over a plain Rescan).
//!
//! The clock is injected as [`Instant`] values, so tests need no sleeping.

use std::time::{Duration, Instant};

use crate::events::FsEvent;

#[derive(Clone, Debug)]
pub struct RefreshThrottle {
    window: Duration,
    last_emit: Option<Instant>,
    pending: Option<FsEvent>,
}

impl RefreshThrottle {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            last_emit: None,
            pending: None,
        }
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Offer a refresh event. Returns the event to deliver right now, if any.
    pub fn push(&mut self, now: Instant, event: FsEvent) -> Option<FsEvent> {
        match self.last_emit {
            Some(last) if now.saturating_duration_since(last) < self.window => {
                self.pending = Some(merge(self.pending.take(), event));
                None
            }
            _ => {
                self.last_emit = Some(now);
                self.pending = None;
                Some(event)
            }
        }
    }

    /// Deliver the buffered refresh if its window has elapsed. The last buffered event is
    /// always returned exactly once.
    pub fn poll(&mut self, now: Instant) -> Option<FsEvent> {
        let last = self.last_emit?;
        if now.saturating_duration_since(last) < self.window {
            return None;
        }
        let event = self.pending.take()?;
        self.last_emit = Some(now);
        Some(event)
    }

    /// When [`Self::poll`] should next be called, if anything is buffered.
    pub fn next_deadline(&self) -> Option<Instant> {
        match (self.pending.as_ref(), self.last_emit) {
            (Some(_), Some(last)) => last.checked_add(self.window),
            _ => None,
        }
    }

    /// Force delivery of a buffered event (used when shutting down or when the consumer
    /// explicitly asks for a final flush).
    pub fn flush(&mut self, now: Instant) -> Option<FsEvent> {
        let event = self.pending.take()?;
        self.last_emit = Some(now);
        Some(event)
    }
}

fn merge(previous: Option<FsEvent>, next: FsEvent) -> FsEvent {
    match (previous, next) {
        (Some(FsEvent::Overflow), _) | (_, FsEvent::Overflow) => FsEvent::Overflow,
        (Some(_), _) | (None, _) => FsEvent::Rescan,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Instant {
        Instant::now()
    }

    fn ms(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn first_event_is_immediate() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert!(matches!(
            throttle.push(t0, FsEvent::Rescan),
            Some(FsEvent::Rescan)
        ));
        assert!(!throttle.has_pending());
    }

    #[test]
    fn coalesces_within_window_and_delivers_last() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert!(throttle.push(t0, FsEvent::Rescan).is_some());
        assert!(throttle.push(ms(t0, 100), FsEvent::Rescan).is_none());
        assert!(throttle.push(ms(t0, 200), FsEvent::Rescan).is_none());
        assert!(throttle.has_pending());
        assert!(throttle.poll(ms(t0, 499)).is_none());
        assert!(matches!(throttle.poll(ms(t0, 500)), Some(FsEvent::Rescan)));
        assert!(!throttle.has_pending());
        assert!(throttle.poll(ms(t0, 600)).is_none());
    }

    #[test]
    fn overflow_wins_over_rescan() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert!(throttle.push(t0, FsEvent::Rescan).is_some());
        assert!(throttle.push(ms(t0, 10), FsEvent::Rescan).is_none());
        assert!(throttle.push(ms(t0, 20), FsEvent::Overflow).is_none());
        assert!(matches!(
            throttle.poll(ms(t0, 500)),
            Some(FsEvent::Overflow)
        ));
    }

    #[test]
    fn event_after_window_is_immediate_again() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert!(throttle.push(t0, FsEvent::Rescan).is_some());
        assert!(matches!(
            throttle.push(ms(t0, 501), FsEvent::Overflow),
            Some(FsEvent::Overflow)
        ));
    }

    #[test]
    fn deadline_tracks_pending_event() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert_eq!(throttle.next_deadline(), None);
        assert!(throttle.push(t0, FsEvent::Rescan).is_some());
        assert_eq!(throttle.next_deadline(), None);
        assert!(throttle.push(ms(t0, 10), FsEvent::Rescan).is_none());
        assert_eq!(throttle.next_deadline(), Some(ms(t0, 500)));
    }

    #[test]
    fn flush_forces_delivery() {
        let t0 = base();
        let mut throttle = RefreshThrottle::new(Duration::from_millis(500));
        assert!(throttle.push(t0, FsEvent::Rescan).is_some());
        assert!(throttle.push(ms(t0, 10), FsEvent::Overflow).is_none());
        assert!(matches!(
            throttle.flush(ms(t0, 20)),
            Some(FsEvent::Overflow)
        ));
        assert!(throttle.flush(ms(t0, 30)).is_none());
    }
}
