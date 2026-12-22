//! A cancellable, time-limited call, as Go's `context.Context` was for the sources.
//!
//! Waiting is done on a condition variable, so a cancel wakes a sleeper at once and an idle wait
//! costs nothing.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::Error;

#[derive(Default)]
struct State {
    cancelled: Mutex<bool>,
    cv: Condvar,
}

/// What a call may be told: stop (cancel), stop by a time (deadline), and whether it may ask the
/// network at all (`offline`). Cloning shares the cancel, so cancelling any clone stops them all.
#[derive(Clone, Default)]
pub struct Ctx {
    state: Arc<State>,
    deadline: Option<Instant>,
    offline: bool,
}

impl Ctx {
    /// A call that is never cancelled and has no deadline.
    pub fn background() -> Ctx {
        Ctx::default()
    }

    /// Cancels this call and every clone of it. Sleepers wake at once.
    pub fn cancel(&self) {
        let mut c = self.state.cancelled.lock().unwrap_or_else(|e| e.into_inner());
        *c = true;
        self.state.cv.notify_all();
    }

    /// Says whether the call was cancelled.
    pub fn is_cancelled(&self) -> bool {
        *self.state.cancelled.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The same call with a deadline `d` from now, or the earlier deadline it already had.
    pub fn with_timeout(&self, d: Duration) -> Ctx {
        let at = Instant::now() + d;
        let mut c = self.clone();
        c.deadline = Some(match c.deadline {
            Some(old) if old < at => old,
            _ => at,
        });
        c
    }

    /// The same call, marked so that lists are read only from what is already downloaded:
    /// describing a game during a scan asks nobody.
    pub fn offline(&self) -> Ctx {
        let mut c = self.clone();
        c.offline = true;
        c
    }

    /// Says whether this call may not use the network (see [`Ctx::offline`]).
    pub fn is_offline(&self) -> bool {
        self.offline
    }

    /// Why the call should stop, if it should: cancelled, or past its deadline.
    pub fn err(&self) -> Option<Error> {
        if self.is_cancelled() {
            return Some(Error::Canceled);
        }
        match self.deadline {
            Some(d) if Instant::now() >= d => Some(Error::DeadlineExceeded),
            _ => None,
        }
    }

    /// The time left before the deadline, if there is one.
    pub fn remaining(&self) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(Instant::now()))
    }

    /// Sleeps for `d`, or until the call is cancelled or reaches its deadline, which is the error.
    pub fn sleep(&self, d: Duration) -> Result<(), Error> {
        let target = Instant::now() + d;
        let mut c = self.state.cancelled.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if *c {
                return Err(Error::Canceled);
            }
            let now = Instant::now();
            if let Some(dl) = self.deadline
                && now >= dl
            {
                return Err(Error::DeadlineExceeded);
            }
            if now >= target {
                return Ok(());
            }
            let until = match self.deadline {
                Some(dl) if dl < target => dl,
                _ => target,
            };
            let (g, _) = self.state.cv.wait_timeout(c, until.saturating_duration_since(now)).unwrap_or_else(|e| e.into_inner());
            c = g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_wakes_a_sleeper() {
        let c = Ctx::background();
        let c2 = c.clone();
        let t = std::thread::spawn(move || c2.sleep(Duration::from_secs(30)));
        std::thread::sleep(Duration::from_millis(30));
        c.cancel();
        assert!(matches!(t.join().unwrap(), Err(Error::Canceled)));
    }

    #[test]
    fn a_deadline_ends_the_sleep() {
        let c = Ctx::background().with_timeout(Duration::from_millis(20));
        assert!(matches!(c.sleep(Duration::from_secs(30)), Err(Error::DeadlineExceeded)));
        assert!(matches!(c.err(), Some(Error::DeadlineExceeded)));
    }
}
