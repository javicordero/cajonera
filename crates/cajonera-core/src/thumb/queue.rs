//! Bounded thumbnail request queue with visible-first priority and generation tagging.
//!
//! Requests are deduplicated by key, bounded by capacity and tagged with the navigation
//! generation that produced them. When a pane navigates, the app calls
//! [\`ThumbQueue::cancel_before\`] (or [\`ThumbQueue::cancel_generation\`]) and every queued
//! request of a stale generation is dropped, both on push and when a worker pops it.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use parking_lot::{Condvar, Mutex};

use crate::events::{ThumbClass, ThumbKey};
use crate::ids::Generation;

/// Visible rows win over prefetch/background work.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ThumbPriority {
    #[default]
    Visible,
    Background,
}

/// Internal deduplication identity for queued and in-flight requests.
///
/// Keyed requests deduplicate by their precomputed [`ThumbKey`]; path-only
/// requests (whose metadata is resolved on a worker) deduplicate by `(source, class)`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum QueueKey {
    Key(ThumbKey),
    Path(PathBuf, ThumbClass),
}

/// One unit of thumbnail work.
#[derive(Clone, Debug)]
pub struct ThumbRequest {
    /// Precomputed cache key, or `None` when a worker should stat `source` and
    /// derive the key off the host thread.
    pub key: Option<ThumbKey>,
    pub source: PathBuf,
    pub class: ThumbClass,
    pub generation: Generation,
    pub priority: ThumbPriority,
}

impl ThumbRequest {
    /// A request for a row the user can see, with a precomputed key.
    pub fn visible(
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    ) -> Self {
        Self {
            key: Some(key),
            source,
            class,
            generation,
            priority: ThumbPriority::Visible,
        }
    }

    /// A visible request identified only by path; a worker resolves metadata and
    /// derives [`ThumbKey`] without blocking the thumbnail host thread.
    pub fn visible_path(source: PathBuf, class: ThumbClass, generation: Generation) -> Self {
        Self {
            key: None,
            source,
            class,
            generation,
            priority: ThumbPriority::Visible,
        }
    }

    /// A request worth doing eventually (prefetch, off-screen rows).
    pub fn background(
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    ) -> Self {
        Self {
            key: Some(key),
            source,
            class,
            generation,
            priority: ThumbPriority::Background,
        }
    }

    pub(crate) fn queue_key(&self) -> QueueKey {
        match self.key {
            Some(key) => QueueKey::Key(key),
            None => QueueKey::Path(self.source.clone(), self.class),
        }
    }
}

/// What happened to a pushed request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushOutcome {
    Queued,
    /// The same key is already queued.
    DroppedDuplicate,
    /// The request belongs to a cancelled generation.
    DroppedStale,
    /// The bounded queue is full and this request lost.
    DroppedFull,
}

struct QueueState {
    visible: VecDeque<ThumbRequest>,
    background: VecDeque<ThumbRequest>,
    queued: HashSet<QueueKey>,
    /// Keys a worker has popped and is decoding right now.
    in_flight: HashMap<QueueKey, Generation>,
    /// Latest request that arrived while its key was in flight, replayed when needed.
    waiters: HashMap<QueueKey, ThumbRequest>,
    cancelled: BTreeSet<Generation>,
    /// Every generation strictly below this one is stale (set on navigation).
    cancel_before: Option<Generation>,
    closed: bool,
}

impl QueueState {
    fn is_stale(&self, generation: Generation) -> bool {
        self.cancel_before.is_some_and(|floor| generation < floor)
            || self.cancelled.contains(&generation)
    }

    fn drop_stale(&mut self) {
        let cancelled = &self.cancelled;
        let floor = self.cancel_before;
        let is_stale = |generation: Generation| {
            floor.is_some_and(|value| generation < value) || cancelled.contains(&generation)
        };
        for queue in [&mut self.visible, &mut self.background] {
            queue.retain(|request| {
                let keep = !is_stale(request.generation);
                if !keep {
                    self.queued.remove(&request.queue_key());
                }
                keep
            });
        }
    }
}

/// Thread-safe bounded queue. \`pop\` blocks until work is available or the queue closes.
pub struct ThumbQueue {
    state: Mutex<QueueState>,
    available: Condvar,
    capacity: usize,
}

impl ThumbQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(QueueState {
                visible: VecDeque::new(),
                background: VecDeque::new(),
                queued: HashSet::new(),
                in_flight: HashMap::new(),
                waiters: HashMap::new(),
                cancelled: BTreeSet::new(),
                cancel_before: None,
                closed: false,
            }),
            available: Condvar::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn push(&self, request: ThumbRequest) -> PushOutcome {
        let mut state = self.state.lock();
        if state.closed || state.is_stale(request.generation) {
            return PushOutcome::DroppedStale;
        }
        let qkey = request.queue_key();
        if state.queued.contains(&qkey) {
            return PushOutcome::DroppedDuplicate;
        }
        if state.in_flight.contains_key(&qkey) {
            // Same key is being decoded: keep the newest request as a waiter so the
            // result can be delivered to it (or replayed if the decode is cancelled).
            let waiter = state.waiters.entry(qkey).or_insert_with(|| request.clone());
            if request.generation >= waiter.generation {
                *waiter = request;
            }
            return PushOutcome::DroppedDuplicate;
        }

        let queued_len = state.visible.len() + state.background.len();
        if queued_len >= self.capacity {
            match request.priority {
                ThumbPriority::Background => return PushOutcome::DroppedFull,
                ThumbPriority::Visible => {
                    // Make room by dropping the oldest background work, then the oldest
                    // visible work: the newest visible rows matter most.
                    let evicted = state
                        .background
                        .pop_front()
                        .or_else(|| state.visible.pop_front());
                    if let Some(evicted) = evicted {
                        state.queued.remove(&evicted.queue_key());
                    }
                }
            }
        }

        state.queued.insert(qkey);
        match request.priority {
            ThumbPriority::Visible => state.visible.push_back(request),
            ThumbPriority::Background => state.background.push_back(request),
        }
        self.available.notify_one();
        PushOutcome::Queued
    }

    /// Blocks until a non-stale request is available. Returns \`None\` once the queue is
    /// closed and drained.
    ///
    /// Visible requests are popped LIFO so the most recently scrolled-into-view tiles
    /// decode ahead of rows the user already scrolled past.
    pub fn pop(&self) -> Option<ThumbRequest> {
        let mut state = self.state.lock();
        loop {
            if let Some(request) = state
                .visible
                .pop_back()
                .or_else(|| state.background.pop_front())
            {
                let qkey = request.queue_key();
                state.queued.remove(&qkey);
                if state.is_stale(request.generation) {
                    continue;
                }
                state.in_flight.insert(qkey, request.generation);
                return Some(request);
            }
            if state.closed {
                return None;
            }
            self.available.wait(&mut state);
        }
    }

    /// Marks an in-flight key as done and returns the generation the result should be
    /// tagged with, or `None` when the result is obsolete and must be dropped.
    ///
    /// `delivered` says whether the worker produced a result. If it did not (the decode
    /// was cancelled) and a newer request is waiting for the same key, that request is
    /// re-queued so the work is not lost.
    pub fn finish(&self, key: ThumbKey, delivered: bool) -> Option<Generation> {
        self.finish_key(&QueueKey::Key(key), delivered)
    }

    pub(crate) fn finish_key(&self, key: &QueueKey, delivered: bool) -> Option<Generation> {
        let mut state = self.state.lock();
        let original = state.in_flight.remove(key);
        let waiter = state.waiters.remove(key);
        if !delivered {
            if let Some(waiter) = waiter
                && !state.closed
                && !state.is_stale(waiter.generation)
                && !state.queued.contains(key)
            {
                state.queued.insert(key.clone());
                match waiter.priority {
                    ThumbPriority::Visible => state.visible.push_back(waiter),
                    ThumbPriority::Background => state.background.push_back(waiter),
                }
                self.available.notify_one();
            }
            return None;
        }
        let mut best: Option<Generation> = None;
        for generation in [original, waiter.as_ref().map(|request| request.generation)]
            .into_iter()
            .flatten()
        {
            if !state.is_stale(generation) && best.is_none_or(|current| generation > current) {
                best = Some(generation);
            }
        }
        best
    }

    /// Number of requests currently being decoded by workers.
    pub fn in_flight_len(&self) -> usize {
        self.state.lock().in_flight.len()
    }

    /// Cancels one generation (navigation away from it).
    pub fn cancel_generation(&self, generation: Generation) {
        let mut state = self.state.lock();
        state.cancelled.insert(generation);
        state.drop_stale();
        self.available.notify_all();
    }

    /// Cancels every generation older than \`generation\`: the usual call on navigation.
    pub fn cancel_before(&self, generation: Generation) {
        let mut state = self.state.lock();
        state.cancel_before = Some(
            state
                .cancel_before
                .map_or(generation, |current| current.max(generation)),
        );
        state.cancelled.retain(|value| *value >= generation);
        state.drop_stale();
        self.available.notify_all();
    }

    pub fn is_cancelled(&self, generation: Generation) -> bool {
        let state = self.state.lock();
        state.closed || state.is_stale(generation)
    }

    /// Drops all queued work and wakes every worker so they can exit.
    pub fn close(&self) {
        let mut state = self.state.lock();
        state.closed = true;
        state.visible.clear();
        state.background.clear();
        state.queued.clear();
        // In-flight entries are released by their workers in `finish`; waiters are
        // no longer useful once the queue is closed and their paths can be freed now.
        state.waiters.clear();
        self.available.notify_all();
    }

    pub(super) fn demand(&self) -> usize {
        let state = self.state.lock();
        state.visible.len() + state.background.len() + state.in_flight.len()
    }

    pub fn len(&self) -> usize {
        let state = self.state.lock();
        state.visible.len() + state.background.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, key: ThumbKey) -> bool {
        self.state.lock().queued.contains(&QueueKey::Key(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn request(key: u64, generation: u64) -> ThumbRequest {
        ThumbRequest::visible(
            ThumbKey(key),
            PathBuf::from(format!("file-{key}.png")),
            ThumbClass::Px128,
            Generation(generation),
        )
    }

    #[test]
    fn visible_requests_prioritize_most_recent_scroll_window() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.push(request(2, 2)), PushOutcome::Queued);
        assert_eq!(queue.push(request(3, 3)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(3)));
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(2)));
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(1)));
    }

    #[test]
    fn visible_requests_pop_before_background() {
        let queue = ThumbQueue::new(8);
        let mut background = request(2, 1);
        background.priority = ThumbPriority::Background;
        assert_eq!(queue.push(background), PushOutcome::Queued);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(1)));
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(2)));
    }

    #[test]
    fn duplicates_are_dropped() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::DroppedDuplicate);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn capacity_is_bounded_and_background_loses() {
        let queue = ThumbQueue::new(2);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.push(request(2, 1)), PushOutcome::Queued);
        let mut background = request(3, 1);
        background.priority = ThumbPriority::Background;
        assert_eq!(queue.push(background), PushOutcome::DroppedFull);
        assert_eq!(queue.len(), 2);
        // A new visible request evicts the oldest visible one instead of growing.
        assert_eq!(queue.push(request(4, 1)), PushOutcome::Queued);
        assert_eq!(queue.len(), 2);
        assert!(!queue.contains(ThumbKey(1)));
        assert!(queue.contains(ThumbKey(4)));
    }

    #[test]
    fn cancel_before_drops_queued_and_rejects_stale() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.push(request(2, 2)), PushOutcome::Queued);
        queue.cancel_before(Generation(2));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.push(request(3, 1)), PushOutcome::DroppedStale);
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(2)));
    }

    #[test]
    fn cancel_generation_drops_only_that_generation() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.push(request(2, 2)), PushOutcome::Queued);
        queue.cancel_generation(Generation(1));
        assert_eq!(queue.len(), 1);
        assert!(queue.is_cancelled(Generation(1)));
        assert!(!queue.is_cancelled(Generation(2)));
    }

    #[test]
    fn pop_skips_stale_and_returns_none_after_close() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        queue.cancel_generation(Generation(1));
        queue.close();
        assert!(queue.pop().is_none());
    }

    #[test]
    fn in_flight_requests_are_deduplicated() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().key, Some(ThumbKey(1)));
        assert_eq!(queue.in_flight_len(), 1);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::DroppedDuplicate);
        assert_eq!(queue.len(), 0);
        assert_eq!(queue.finish(ThumbKey(1), true), Some(Generation(1)));
        assert_eq!(queue.in_flight_len(), 0);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
    }

    #[test]
    fn waiter_generation_is_forwarded_to_the_result() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().generation, Generation(1));
        assert_eq!(queue.push(request(1, 2)), PushOutcome::DroppedDuplicate);
        // Navigation made the in-flight result stale; the waiter must still get it.
        queue.cancel_before(Generation(2));
        assert_eq!(queue.finish(ThumbKey(1), true), Some(Generation(2)));
    }

    #[test]
    fn waiter_is_requeued_when_the_in_flight_result_is_cancelled() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().generation, Generation(1));
        assert_eq!(queue.push(request(1, 2)), PushOutcome::DroppedDuplicate);
        queue.cancel_before(Generation(2));
        assert_eq!(queue.finish(ThumbKey(1), false), None);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.pop().unwrap().generation, Generation(2));
    }

    #[test]
    fn finish_drops_stale_in_flight_work_without_waiters() {
        let queue = ThumbQueue::new(8);
        assert_eq!(queue.push(request(1, 1)), PushOutcome::Queued);
        assert_eq!(queue.pop().unwrap().generation, Generation(1));
        queue.cancel_before(Generation(2));
        assert_eq!(queue.finish(ThumbKey(1), true), None);
    }
}
