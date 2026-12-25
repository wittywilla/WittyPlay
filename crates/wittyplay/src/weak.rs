// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Weak computers: how strong this one is, and what to say about a console's speed on it before anyone
//! presses Play.
//!
//! What has been measured (two cores of a Ryzen 9 3900X):
//! - The video encoder, with this module's libx264 settings, costs 0.6 ms of processor time a frame at
//!   256x224, 2.9 ms at 640x480 and 8.9 ms at 1280x960, so drawing sharper than native is what a weak
//!   computer can't spare.
//! - No console's emulation: there were no free demo games and no Linux cores to time. [`TIMINGS`] is
//!   therefore empty, and no console is said to run at full speed.

use std::sync::OnceLock;
use std::time::Instant;

use serde::Serialize;
use wittyplay_core::consoles::Console;
use wittyplay_core::traits::{default_resolution, traits};

use crate::api::performance::{chosen_profile, profile};
use crate::app::App;

/// How long [`probe`] takes on the measuring machine, in microseconds.
const REFERENCE_MICROS: f64 = 7100.0;
/// A processor this much slower than the measuring machine's is a weak one.
const SLOW: f64 = 0.5;
/// The most processor threads a weak computer has.
pub const WEAK_THREADS: usize = 4;
/// The most a frame's emulation may take and still keep full speed, in milliseconds (a frame is 16.7).
const FRAME_BUDGET_MS: f64 = 12.0;

/// How strong a computer is.
#[derive(Debug, Clone, Copy)]
pub struct Machine {
    /// Processor threads this process may use.
    pub threads: usize,
    /// One thread's speed beside the measuring machine's: 1 is the same, 0.5 half.
    pub speed: f64,
}

impl Machine {
    /// Whether it needs lighter settings.
    pub fn weak(self) -> bool {
        self.threads <= WEAK_THREADS || self.speed < SLOW
    }
}

/// A fixed piece of work of the kind emulating is: integer steps and scattered memory.
fn probe() -> u128 {
    let began = Instant::now();
    let mut x = 0x9E37_79B9_7F4A_7C15_u64;
    let mut table = [0_u32; 4096];
    for i in 0..std::hint::black_box(4_000_000_u64) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let at = (x >> 40) as usize & 4095;
        table[at] = table[at].wrapping_add(i as u32);
    }
    std::hint::black_box(&table);
    began.elapsed().as_micros()
}

/// This computer, timed once. The best of three, so a busy moment doesn't make it look slow. A build
/// without optimisation isn't timed: it would say every computer is slow.
pub fn machine() -> Machine {
    static HERE: OnceLock<Machine> = OnceLock::new();
    // Tests say the same on every computer that runs them.
    if cfg!(test) {
        return Machine { threads: 16, speed: 1.0 };
    }
    *HERE.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let speed = if cfg!(debug_assertions) {
            1.0
        } else {
            (0..3).map(|_| probe()).min().map_or(1.0, |t| REFERENCE_MICROS / t.max(1) as f64)
        };
        Machine { threads, speed }
    })
}

/// The performance profile a computer starts with when nobody chose one: a lighter one on a weak
/// computer, else none.
pub fn auto_profile(m: Machine) -> Option<&'static str> {
    if !m.weak() {
        return None;
    }
    Some(if m.threads <= 2 { "lightest" } else { "light" })
}

/// One measurement: what a frame of a console's game costs a core, in milliseconds of processor time on
/// the measuring machine, at the console's own picture size.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub core: &'static str,
    pub frame_ms: f64,
}

/// Every core that has been timed.
pub const TIMINGS: &[Timing] = &[];

/// What is said about a console's speed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    RunsWell,
    NeedsLighter,
    MayBeSlow,
    NotMeasured,
}

impl Verdict {
    /// Its few words.
    pub fn title(self) -> &'static str {
        match self {
            Verdict::RunsWell => "Runs well here",
            Verdict::NeedsLighter => "Needs lighter settings here",
            Verdict::MayBeSlow => "May be slow here",
            Verdict::NotMeasured => "Speed not measured",
        }
    }
}

/// The verdict for a core on a computer. `heavy` is a core that draws in 3D or needs much of the
/// processor, `sharper` one whose console is usually drawn above its own size, and `software` says
/// the processor draws it.
pub fn verdict(timings: &[Timing], core: &str, heavy: bool, sharper: bool, software: bool, m: Machine) -> Verdict {
    if let Some(t) = timings.iter().find(|t| t.core == core) {
        return match t.frame_ms / m.speed.max(0.01) {
            ms if ms > FRAME_BUDGET_MS => Verdict::MayBeSlow,
            _ if m.weak() => Verdict::NeedsLighter,
            _ => Verdict::RunsWell,
        };
    }
    match m.weak() {
        true if heavy && software => Verdict::MayBeSlow,
        true if heavy || sharper => Verdict::NeedsLighter,
        _ => Verdict::NotMeasured,
    }
}

/// A verdict in plain words, with what the server chose.
#[derive(Debug, Clone, Serialize)]
pub struct Speed {
    pub verdict: Verdict,
    pub title: &'static str,
    pub text: String,
}

/// What to say about a console that starts on `core`.
pub fn speed(app: &App, console: &Console, core: &str, software: bool) -> Speed {
    let core = if core.is_empty() { console.cores.first().map_or("", |c| c.id.as_str()) } else { core };
    say(&console.id, core, software, machine(), &chosen_profile(app), profile(app).id)
}

fn say(console: &str, core: &str, software: bool, m: Machine, chosen: &str, in_use: &str) -> Speed {
    let t = traits(core);
    let v = verdict(TIMINGS, core, t.gpu || t.demanding, default_resolution(console) > 1, software, m);
    let mut text = match v {
        Verdict::RunsWell => "This computer keeps up with it at full speed.",
        Verdict::NeedsLighter => "This is a small computer for it. Lighter settings help it keep up.",
        Verdict::MayBeSlow => "This is a small computer, and its processor has to draw these games itself.",
        Verdict::NotMeasured => "Nobody has timed these games on a computer like this one yet.",
    }
    .to_string();
    let chose = crate::api::performance::profile_by_id(in_use).filter(|_| m.weak() || !chosen.is_empty());
    if let Some(p) = chose {
        let threads = if m.threads == 1 { "1 processor thread".to_string() } else { format!("{} processor threads", m.threads) };
        if chosen.is_empty() {
            text.push_str(&format!(" The server has {threads}, so it chose the {} settings by itself: {}", p.label, p.does));
        } else {
            text.push_str(&format!(" The settings are {}, as chosen for this server.", p.label));
        }
    }
    Speed { verdict: v, title: v.title(), text }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEAK: Machine = Machine { threads: 2, speed: 1.0 };
    const STRONG: Machine = Machine { threads: 16, speed: 1.0 };

    #[test]
    fn only_a_timed_core_is_said_to_run_well() {
        assert_eq!(verdict(&[], "fceumm", false, false, false, STRONG), Verdict::NotMeasured);
        let timed = [Timing { core: "fceumm", frame_ms: 3.0 }];
        assert_eq!(verdict(&timed, "fceumm", false, false, false, STRONG), Verdict::RunsWell);
        assert_eq!(verdict(&timed, "fceumm", false, false, false, WEAK), Verdict::NeedsLighter);
        let slow = Machine { threads: 2, speed: 0.2 };
        assert_eq!(verdict(&timed, "fceumm", false, false, false, slow), Verdict::MayBeSlow);
    }

    #[test]
    fn untimed_cores_on_a_weak_computer() {
        assert_eq!(verdict(&[], "x", true, true, true, WEAK), Verdict::MayBeSlow);
        assert_eq!(verdict(&[], "x", true, false, false, WEAK), Verdict::NeedsLighter);
        assert_eq!(verdict(&[], "x", false, false, false, WEAK), Verdict::NotMeasured);
        assert_eq!(verdict(&[], "x", true, true, true, STRONG), Verdict::NotMeasured);
    }

    #[test]
    fn a_weak_computer_starts_lighter_and_says_so() {
        assert_eq!(auto_profile(WEAK), Some("lightest"));
        assert_eq!(auto_profile(Machine { threads: 4, speed: 1.0 }), Some("light"));
        assert_eq!(auto_profile(Machine { threads: 8, speed: 0.3 }), Some("light"));
        assert_eq!(auto_profile(STRONG), None);
        let said = say("nes", "fceumm", false, WEAK, "", "lightest").text;
        assert!(said.contains("2 processor threads") && said.contains("by itself"), "{said}");
        let said = say("nes", "fceumm", false, WEAK, "high", "high").text;
        assert!(said.contains("as chosen") && !said.contains("by itself"), "{said}");
        assert!(!say("nes", "fceumm", false, STRONG, "", "balanced").text.contains("settings"));
    }
}
