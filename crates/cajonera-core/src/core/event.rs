//! Event delivery: one bounded UI channel, cancellation-aware, wake on send.
//!
//! Workers never block forever on a full channel: a worker whose result must not be
//! lost waits in short slices and re-checks the shutdown token between them, while
//! coalesced results (progress, thumbnails) are dropped when the UI is behind.

use std::time::Duration;

use crossbeam_channel::{SendTimeoutError, Sender, TrySendError};

use crate::events::UiEvent;
use crate::ids::CancelToken;

use super::Wake;

/// How long a worker waits for room before re-checking cancellation.
const SEND_POLL: Duration = Duration::from_millis(50);

/// Deliver `event`, waiting for room while the UI catches up. Returns `false` when
/// the event was dropped because `cancel` fired or the receiver is gone.
pub(crate) fn send_event(
    events: &Sender<UiEvent>,
    wake: &dyn Wake,
    cancel: &CancelToken,
    event: UiEvent,
) -> bool {
    if cancel.is_cancelled() {
        return false;
    }
    let mut event = event;
    loop {
        match events.send_timeout(event, SEND_POLL) {
            Ok(()) => {
                wake.wake();
                return true;
            }
            Err(SendTimeoutError::Timeout(returned)) => {
                if cancel.is_cancelled() {
                    return false;
                }
                event = returned;
            }
            Err(SendTimeoutError::Disconnected(_)) => return false,
        }
    }
}

/// Deliver `event` only if the channel has room right now.
pub(crate) fn try_event(events: &Sender<UiEvent>, wake: &dyn Wake, event: UiEvent) -> bool {
    match events.try_send(event) {
        Ok(()) => {
            wake.wake();
            true
        }
        Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
    }
}
