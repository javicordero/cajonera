//! Report progress while a call that cannot do it itself blocks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, Thread};
use std::time::Duration;

/// Tells the waiting thread that the work ended, however it did.
struct Finished<'a> {
    flag: &'a AtomicBool,
    waiting: Thread,
}

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.flag.store(true, Ordering::Release);
        self.waiting.unpark();
    }
}

/// Run `work` on a thread of its own and call `tick` on this one every `interval` until it
/// ends. The work only has to keep its counters: nothing is added to each block it copies.
pub(super) fn with_ticks<T: Send>(
    interval: Duration,
    work: impl FnOnce() -> T + Send,
    mut tick: impl FnMut(),
) -> T {
    let interval = interval.clamp(Duration::from_millis(1), Duration::from_millis(100));
    let flag = AtomicBool::new(false);
    thread::scope(|scope| {
        let finished = Finished {
            flag: &flag,
            waiting: thread::current(),
        };
        let worker = scope.spawn(move || {
            let _finished = finished;
            work()
        });
        loop {
            thread::park_timeout(interval);
            if flag.load(Ordering::Acquire) {
                break;
            }
            tick();
        }
        match worker.join() {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn ticks_until_the_work_ends() {
        let (tell, told) = channel();
        let mut ticks = 0;
        let result = with_ticks(
            Duration::from_millis(1),
            move || told.recv().map(|()| 7),
            || {
                ticks += 1;
                if ticks == 3 {
                    tell.send(()).unwrap();
                }
            },
        );
        assert_eq!(result, Ok(7));
        assert!(ticks >= 3);
    }

    #[test]
    fn a_panic_in_the_work_reaches_the_caller() {
        let result = std::panic::catch_unwind(|| {
            with_ticks(Duration::from_millis(1), || panic!("stopped"), || {})
        });
        assert!(result.is_err());
    }
}
