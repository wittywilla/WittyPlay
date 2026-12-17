// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The bitrate of a relayed stream, from what browsers say they lost.
//!
//! A core's game is encoded here, so its bitrate can follow the connection frame by frame. A
//! standalone emulator's picture is encoded by an FFmpeg beside it, and changing its bitrate means
//! starting that FFmpeg again: a short freeze. So this moves in a few large steps, and slowly: down
//! after loss has stayed high for several reports in a row, up only after a long clean stretch, and
//! never twice within [`HOLD_FOR`].

use std::time::{Duration, Instant};

/// More than this lost, report after report, and the picture is breaking up.
pub const LOSS_HIGH: f64 = 0.08;
/// Less than this lost is clean.
pub const LOSS_LOW: f64 = 0.01;
/// Browsers report about once a second.
pub const BAD_REPORTS: u32 = 3;
/// Most of a minute without loss before trying more.
pub const GOOD_REPORTS: u32 = 45;
/// The least time between changes.
pub const HOLD_FOR: Duration = Duration::from_secs(20);
/// Below this 720p isn't worth watching; the stream stays here.
pub const MIN_KBPS: i32 = 800;

/// RateLadder decides the bitrate of a relayed stream.
#[derive(Debug)]
pub struct RateLadder {
    top: i32,
    pub(crate) now: i32,
    bad: u32,
    good: u32,
    changed: Option<Instant>,
}

impl RateLadder {
    /// Starts at `kbps` (6000 when 0 or less), which is also the most it goes to.
    pub fn new(kbps: i32) -> Self {
        let kbps = if kbps <= 0 { 6000 } else { kbps };
        RateLadder { top: kbps, now: kbps, bad: 0, good: 0, changed: None }
    }

    /// Takes one loss fraction (0 to 1) and says what the bitrate should be, and whether that's a
    /// change.
    pub fn report(&mut self, loss: f64, at: Instant) -> (i32, bool) {
        if loss > LOSS_HIGH {
            self.bad += 1;
            self.good = 0;
        } else if loss < LOSS_LOW {
            self.good += 1;
            self.bad = 0;
        } else {
            self.bad = 0;
            self.good = 0;
        }
        if let Some(c) = self.changed
            && at.saturating_duration_since(c) < HOLD_FOR
        {
            return (self.now, false);
        }
        let mut next = self.now;
        if self.bad >= BAD_REPORTS {
            next = (self.now * 7 / 10).max(MIN_KBPS.min(self.top));
        } else if self.good >= GOOD_REPORTS {
            next = (self.now * 13 / 10).min(self.top);
        }
        if next == self.now {
            return (self.now, false);
        }
        self.now = next;
        self.bad = 0;
        self.good = 0;
        self.changed = Some(at);
        (next, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_ladder() {
        let mut l = RateLadder::new(6000);
        let mut at = Instant::now();
        let mut tick = |l: &mut RateLadder, loss: f64| {
            at += Duration::from_secs(1);
            l.report(loss, at)
        };
        // One bad report is a blip, not a reason to freeze the picture.
        assert!(!tick(&mut l, 0.3).1, "one bad report changed the bitrate");
        tick(&mut l, 0.0);
        // Loss that stays brings it down a step.
        tick(&mut l, 0.2);
        tick(&mut l, 0.2);
        let (kbps, changed) = tick(&mut l, 0.2);
        assert!(changed && kbps == 4200, "after lasting loss: {kbps} {changed}");
        // And not again at once, however bad: each change is a restart.
        for _ in 0..10 {
            assert!(!tick(&mut l, 0.5).1, "two changes inside the hold");
        }
        // It never goes below what's worth watching.
        for _ in 0..600 {
            tick(&mut l, 0.5);
        }
        assert_eq!(l.now, MIN_KBPS, "the floor");
        // A long clean stretch brings it back, a step at a time, and never past where it started.
        for _ in 0..3600 {
            tick(&mut l, 0.0);
        }
        assert_eq!(l.now, 6000, "after a long clean stretch");
        assert!(!tick(&mut l, 0.0).1, "it went past its starting bitrate");
        // Middling loss holds where it is.
        for _ in 0..100 {
            assert!(!tick(&mut l, 0.04).1, "middling loss changed the bitrate");
        }
    }
}
