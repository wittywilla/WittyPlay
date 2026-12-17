// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How what's sent follows the network. A steady picture matters more than a sharp one, so it comes
//! down quickly and goes back up slowly. A change means another encoder and so a keyframe, which is
//! itself a burst on the network, so changes are kept far apart.
//!
//! Round trips that grow say a queue is filling, but only when they stay grown: a queue takes
//! seconds to fill and to drain. A machine that's busy for a moment, the server's or the browser's,
//! answers late once or twice and then catches up, and that's no reason to make the picture worse
//! and stop it while a new encoder starts.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// More than this lost means the network is full.
pub const RATE_LOSS_LIMIT: f64 = 0.03;
/// Round trips this far over the best seen mean its queues are filling.
pub const RATE_RTT_GROWTH: Duration = Duration::from_millis(40);
/// The least time between changes.
pub const RATE_CHANGE_EVERY: Duration = Duration::from_secs(5);
/// How long it has to be calm before going back up.
pub const RATE_RECOVERY: Duration = Duration::from_secs(20);
/// The step down.
pub const RATE_DOWN: f64 = 0.7;
/// The step up.
pub const RATE_UP: f64 = 1.25;
/// Never less than this share of the full rate.
pub const RATE_FLOOR: f64 = 0.1;
/// More than this lost is a network far too small.
pub const RATE_HEAVY_LOSS: f64 = 0.15;
/// How far under what got through to aim.
pub const RATE_MARGIN: f64 = 0.85;
/// The least time between changes for that.
pub const RATE_CHANGE_HEAVY: Duration = Duration::from_millis(1500);
/// How long the best round trip counts for.
pub const RATE_RTT_MEMORY: Duration = Duration::from_secs(30);
/// How long after connecting before reports count.
pub const RATE_SETTLE: Duration = Duration::from_secs(3);
/// Reports in a row with grown round trips before they count.
pub const RATE_RTT_REPORTS: u32 = 4;
/// A longer one is a stalled machine, not a queue.
pub const RATE_RTT_SANE: Duration = Duration::from_secs(1);

/// The least time between keyframe requests, so a browser that keeps asking can't hold the stream
/// in a restart loop.
pub const KEY_MIN_GAP: Duration = Duration::from_secs(2);
/// A keyframe due this soon anyway will do.
pub const KEY_DUE_SOON: Duration = Duration::from_millis(300);

#[derive(Debug, Default)]
struct RateState {
    scale: f64,
    bad_reports: u32,
    heavy_reports: u32,
    slow_reports: u32,
    last_change: Option<Instant>,
    last_bad: Option<Instant>,
    best_rtt: Duration,
    best_rtt_at: Option<Instant>,
}

/// How much of its full bitrate the game's video gets, for all its viewers.
#[derive(Debug, Default)]
pub struct RateControl {
    st: Mutex<RateState>,
}

fn since(now: Instant, then: Option<Instant>) -> Duration {
    // A change that never happened is a very long time ago.
    then.map_or(Duration::from_secs(u32::MAX as u64), |t| now.saturating_duration_since(t))
}

impl RateControl {
    /// Starts lower than the full rate, for a device away from home, if nothing has been learnt
    /// about the network yet.
    pub fn start_at(&self, share: f64) {
        let mut c = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if c.scale == 0.0 || (c.scale == 1.0 && c.last_change.is_none()) {
            c.scale = share.clamp(RATE_FLOOR, 1.0);
        }
    }

    /// The share of the full bitrate to encode at.
    pub fn rate(&self) -> f64 {
        let c = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if c.scale == 0.0 { 1.0 } else { c.scale }
    }

    /// Takes one report and says whether the rate has changed.
    pub fn note(&self, lost: f64, mut rtt: Duration, now: Instant) -> bool {
        let mut c = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if c.scale == 0.0 {
            c.scale = 1.0;
        }
        // Heavy loss says how much is getting through, so it can go straight there rather than
        // finding it a step at a time while nothing arrives. That's worth a change at once.
        if lost > RATE_HEAVY_LOSS {
            c.heavy_reports += 1;
            if c.heavy_reports >= 2 && since(now, c.last_change) >= RATE_CHANGE_HEAVY && c.scale > RATE_FLOOR {
                c.scale = (c.scale * (1.0 - lost) * RATE_MARGIN).max(RATE_FLOOR);
                c.last_change = Some(now);
                c.last_bad = Some(now);
                c.bad_reports = 0;
                c.heavy_reports = 0;
                return true;
            }
        } else {
            c.heavy_reports = 0;
        }
        if rtt > RATE_RTT_SANE {
            rtt = Duration::ZERO;
            c.slow_reports = 0; // a stalled machine, which also explains the slow ones before it
        }
        if rtt > Duration::ZERO && (c.best_rtt.is_zero() || rtt < c.best_rtt || since(now, c.best_rtt_at) > RATE_RTT_MEMORY) {
            c.best_rtt = rtt;
            c.best_rtt_at = Some(now);
        }
        if rtt > Duration::ZERO && !c.best_rtt.is_zero() && rtt > c.best_rtt + RATE_RTT_GROWTH + c.best_rtt / 2 {
            c.slow_reports += 1;
        } else if rtt > Duration::ZERO {
            c.slow_reports = 0;
        }
        let bad = lost > RATE_LOSS_LIMIT || c.slow_reports >= RATE_RTT_REPORTS;
        if bad {
            c.bad_reports += 1;
            c.last_bad = Some(now);
        } else {
            c.bad_reports = 0;
        }
        if since(now, c.last_change) < RATE_CHANGE_EVERY {
            return false;
        }
        if c.bad_reports >= 2 && c.scale > RATE_FLOOR {
            c.scale = (c.scale * RATE_DOWN).max(RATE_FLOOR);
        } else if !bad && c.scale < 1.0 && since(now, c.last_bad) > RATE_RECOVERY {
            c.scale = (c.scale * RATE_UP).min(1.0);
        } else {
            return false;
        }
        c.last_change = Some(now);
        c.bad_reports = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS5: Duration = Duration::from_millis(5);

    #[test]
    fn the_rate_comes_down_quickly_and_goes_up_slowly() {
        let c = RateControl::default();
        let mut now = Instant::now();
        let mut step = |c: &RateControl| {
            now += Duration::from_secs(1);
            c.note(0.0, MS5, now)
        };
        assert!(!step(&c) && c.rate() == 1.0, "a calm network shouldn't change anything: {}", c.rate());
        // Lost packets, reported twice.
        now += RATE_CHANGE_EVERY;
        assert!(!c.note(0.1, MS5, now), "one bad report might be nothing");
        now += Duration::from_secs(1);
        assert!(c.note(0.1, MS5, now) && c.rate() == RATE_DOWN, "it should have stepped down, to {}", c.rate());
        // Still bad, but it has only just changed.
        now += Duration::from_secs(1);
        c.note(0.1, MS5, now);
        now += Duration::from_secs(1);
        assert!(!c.note(0.1, MS5, now), "changes are kept apart");
        // Calm again: not straight away.
        for _ in 0..15 {
            now += Duration::from_secs(1);
            assert!(!c.note(0.0, MS5, now), "it went up too soon");
        }
        let mut went = false;
        for _ in 0..15 {
            if went {
                break;
            }
            now += Duration::from_secs(1);
            went = c.note(0.0, MS5, now);
        }
        assert!(went && c.rate() > RATE_DOWN, "it never recovered: {}", c.rate());
        for _ in 0..200 {
            now += Duration::from_secs(1);
            c.note(0.0, MS5, now);
        }
        assert_eq!(c.rate(), 1.0, "it should end up back at full rate");
    }

    #[test]
    fn filling_queues_count_even_with_nothing_lost() {
        let c = RateControl::default();
        let mut now = Instant::now();
        c.note(0.0, Duration::from_millis(10), now);
        now += RATE_CHANGE_EVERY;
        let mut changed = false;
        for _ in 0..=RATE_RTT_REPORTS {
            if changed {
                break;
            }
            now += Duration::from_secs(1);
            changed = c.note(0.0, Duration::from_millis(90), now);
        }
        assert!(changed, "round trips that stay grown like that mean the network is full");
    }

    /// A busy machine answers late now and then. Measured on loopback: 45 ms, 133 ms, 3.6 s and
    /// 4.3 s against a usual 1 to 3, a report or two at a time.
    #[test]
    fn a_busy_machine_is_not_a_full_network() {
        let c = RateControl::default();
        let mut now = Instant::now();
        let calm = Duration::from_millis(2);
        for rtt in [calm, calm, ms(45), ms(133), calm, ms(3600), ms(4300), calm, calm, ms(73), ms(45), ms(60), calm] {
            now += Duration::from_secs(1);
            assert!(!c.note(0.0, rtt, now), "a {rtt:?} round trip changed the rate to {}", c.rate());
        }
        for _ in 0..10 {
            now += Duration::from_secs(1);
            assert!(
                !c.note(0.0, Duration::from_secs(4), now),
                "a round trip of seconds on a network that usually takes milliseconds is a stalled machine"
            );
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_rate_has_a_floor() {
        let c = RateControl::default();
        let mut now = Instant::now();
        for _ in 0..100 {
            now += Duration::from_secs(3);
            c.note(0.5, Duration::ZERO, now);
        }
        assert_eq!(c.rate(), RATE_FLOOR, "it reached {}", c.rate());
    }
}

#[cfg(test)]
mod away_tests {
    use super::*;

    /// A device away starts lower, until the network says otherwise; what's been learnt isn't undone.
    #[test]
    fn away_starts_lower_until_the_network_says_otherwise() {
        let c = RateControl::default();
        c.start_at(crate::connect::AWAY_START);
        assert_eq!(c.rate(), crate::connect::AWAY_START);
        // Once something has been learnt, a new device away doesn't undo it.
        c.note(0.0, Duration::from_millis(10), Instant::now());
        {
            let mut st = c.st.lock().unwrap();
            st.scale = 0.8;
            st.last_change = Some(Instant::now());
        }
        c.start_at(crate::connect::AWAY_START);
        assert_eq!(c.rate(), 0.8, "after learning");
    }
}
