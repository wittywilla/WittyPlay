// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Everything about how a game runs beyond running it: speed, frame skip, rewind, run-ahead and
//! frame advance, plus core options and cheats. All of it happens on the one thread that runs the
//! engine.

use std::rc::Rc;
use std::time::{Duration, Instant};

use wittyplay_engine::Engine;
use wittyplay_ipc as ipc;

use crate::rewind::RewindBuffer;
use crate::runner::Runner;

/// How a game is being run.
pub struct Control {
    pub(crate) r: Rc<Runner>,

    pub(crate) speed: f64,
    pub(crate) skip_mode: i32,
    /// In a row.
    pub(crate) skipped: i32,
    pub(crate) lag: Duration,
    pub(crate) last_shown: Option<Instant>,
    pub(crate) advance: i32,

    pub(crate) rewind: Option<RewindBuffer>,
    rewind_seconds: i32,
    rewind_bytes: i64,
    pub(crate) rewind_every: i32,
    rewind_count: i32,
    rewind_empty: bool,
    state_buf: Vec<u8>,

    pub(crate) run_ahead: i32,
    ahead_buf: Vec<u8>,
    /// When this count of late and on-time frames began.
    pub(crate) ahead_since: Option<Instant>,
    pub(crate) ahead_late: i32,
    pub(crate) ahead_on_time: i32,

    pub(crate) frame_time: Duration,
    /// A new press waits for its frame's turn like anything else.
    pub(crate) no_early: bool,
    /// Run-ahead turning itself off needs no message.
    quiet_ahead: bool,
    /// To move the frame schedule by, once, in nanoseconds.
    pub(crate) shift_ns: i64,
    /// The screen the game keeps to, when it's close to the game's own rate.
    pub(crate) display_hz: f64,

    stats_at: Option<Instant>,
    ran: i32,
    shown: i32,
    skip_sum: i32,
}

/// Takes a state with as little garbage as the engine allows; empty when the engine has none.
fn save_state(eng: &mut dyn Engine, buf: Vec<u8>) -> Vec<u8> {
    if let Some(s) = eng.state_into() {
        return s.save_state_into(buf).unwrap_or_default();
    }
    eng.save_state()
}

impl Control {
    /// A control for a runner, at normal speed.
    pub fn new(r: Rc<Runner>) -> Control {
        Control {
            r,
            speed: 1.0,
            skip_mode: 0,
            skipped: 0,
            lag: Duration::ZERO,
            last_shown: None,
            advance: 0,
            rewind: None,
            rewind_seconds: 0,
            rewind_bytes: 0,
            rewind_every: 1,
            rewind_count: 0,
            rewind_empty: false,
            state_buf: Vec::new(),
            run_ahead: 0,
            ahead_buf: Vec::new(),
            ahead_since: None,
            ahead_late: 0,
            ahead_on_time: 0,
            frame_time: Duration::ZERO,
            no_early: false,
            quiet_ahead: false,
            shift_ns: 0,
            display_hz: 0.0,
            stats_at: None,
            ran: 0,
            shown: 0,
            skip_sum: 0,
        }
    }

    /// How many times faster than normal the loop runs. Rewind is always at normal speed: it's
    /// watched, and it spends its memory one step at a time.
    pub fn pace(&self) -> f64 {
        if self.r.gates.rewinding.get() { 1.0 } else { self.speed }
    }

    /// Says a paused game has frames to run.
    pub fn wants_frame(&self) -> bool {
        self.advance > 0
    }

    /// Handles a control, option or cheat message.
    pub fn command(&mut self, eng: &mut dyn Engine, t: u8, p: &[u8]) {
        match t {
            ipc::CMD_CONTROL => {
                if let Ok(m) = serde_json::from_slice::<ipc::Control>(p) {
                    self.apply(m);
                }
            }
            ipc::CMD_OPTION => {
                let Ok(m) = serde_json::from_slice::<ipc::OptionSet>(p) else { return };
                if eng.options().is_some_and(|o| o.set_option(&m.key, &m.value)) {
                    self.send_options(eng);
                }
            }
            ipc::CMD_CHEATS => {
                let Ok(list) = serde_json::from_slice::<Vec<ipc::Cheat>>(p) else { return };
                if let Some(ch) = eng.cheats() {
                    ch.cheat_reset();
                    for (i, x) in list.iter().enumerate() {
                        ch.cheat_set(i as i32, x.enabled, &x.code);
                    }
                }
            }
            _ => {}
        }
    }

    /// Takes a control message's changes.
    pub fn apply(&mut self, m: ipc::Control) {
        if let Some(s) = m.speed.filter(|s| !s.is_nan()) {
            self.speed = s.clamp(ipc::SPEED_MIN, ipc::SPEED_MAX);
        }
        if let Some(s) = m.frame_skip {
            self.skip_mode = s.clamp(ipc::FRAME_SKIP_AUTO, ipc::FRAME_SKIP_MAX);
            self.skipped = 0;
        }
        if let Some(n) = m.run_ahead {
            self.run_ahead = n.clamp(0, ipc::RUN_AHEAD_MAX);
        }
        if let Some(n) = m.advance {
            self.advance = n.clamp(0, ipc::ADVANCE_MAX);
        }
        if let Some(b) = m.no_early_input {
            self.no_early = b;
        }
        if let Some(hz) = m.display_hz {
            self.display_hz = if (10.0..=500.0).contains(&hz) { hz } else { 0.0 };
        }
        if let Some(b) = m.quiet_ahead {
            self.quiet_ahead = b;
        }
        if let Some(ms) = m.shift_ms.filter(|s| !s.is_nan()) {
            // Never more than a frame at a time, whatever it's told.
            let limit = self.frame_time.as_secs_f64() * 1000.0;
            let ms = ms.clamp(-limit, limit);
            self.shift_ns += (ms * 1e6) as i64;
        }
        if let Some(s) = m.rewind_seconds {
            self.rewind_seconds = s.clamp(1, 600);
        }
        if let Some(b) = m.rewind_bytes {
            self.rewind_bytes = b.clamp(0, ipc::REWIND_BYTES_MAX);
        }
        if m.rewind_bytes.is_some() || m.rewind_seconds.is_some() {
            self.reset_rewind();
        }
        if let Some(b) = m.rewinding {
            self.r.gates.rewinding.set(b && self.rewind.is_some());
            self.rewind_empty = false;
        }
    }

    fn reset_rewind(&mut self) {
        self.r.gates.rewinding.set(false);
        if self.rewind_bytes <= 0 {
            self.rewind = None;
            return;
        }
        self.rewind = Some(RewindBuffer::new(self.rewind_bytes, self.max_steps()));
        self.rewind_every = 1;
        self.rewind_count = 0;
    }

    fn max_steps(&self) -> usize {
        let secs = if self.rewind_seconds <= 0 { 20 } else { self.rewind_seconds };
        let fps = if self.frame_time > Duration::ZERO { 1.0 / self.frame_time.as_secs_f64() } else { 60.0 };
        ((secs as f64 * fps) as usize).max(1)
    }

    /// Loading a state or resetting makes what rewind holds a different timeline, so it starts
    /// over from here.
    pub fn state_changed(&mut self) {
        if self.rewind.is_some() {
            self.reset_rewind();
        }
    }

    /// Tells the module the options the engine offers now.
    pub fn send_options(&self, eng: &mut dyn Engine) {
        let Some(o) = eng.options() else { return };
        let options = o
            .options()
            .into_iter()
            .map(|x| ipc::CoreOption {
                key: x.key,
                label: x.label,
                info: x.info,
                category: x.category,
                choices: x.choices,
                labels: x.labels,
                default: x.default,
                value: x.value,
                hidden: x.hidden,
            })
            .collect();
        self.r.event(ipc::Event { kind: "options".into(), options, ..ipc::Event::default() });
    }

    /// Decides whether this frame's picture is sent. Going faster than normal, no more are sent than
    /// the game's own frame rate: the viewer can't use more, and the encoder and the pipe would pay
    /// for them. Frame skip leaves out more, on request or when the machine has fallen behind.
    pub fn show(&self, now: Instant) -> bool {
        if self.advance > 0 {
            return true;
        }
        if self.speed > 1.0 {
            let since = self.last_shown.map(|t| now.saturating_duration_since(t));
            if since.is_some_and(|d| d < self.frame_time * 9 / 10) {
                return false;
            }
        }
        if self.skip_mode > 0 {
            if self.skipped < self.skip_mode {
                return false;
            }
        } else if self.skip_mode == ipc::FRAME_SKIP_AUTO && self.lag > self.frame_time && self.skipped < 3 {
            return false;
        }
        true
    }

    /// Stands in for the engine's `run`: one step of the game, in whichever mode is on.
    pub fn run_frame(&mut self, eng: &mut dyn Engine) {
        let now = Instant::now();
        if self.r.gates.rewinding.get() {
            self.step_back(eng);
            self.count(true, now);
            return;
        }
        let show = self.show(now);
        let normal = self.speed == 1.0;
        self.set_output(eng, show, normal);
        if self.run_ahead > 0 && normal && self.advance == 0 {
            self.run_ahead_frame(eng, show);
        } else {
            eng.run();
        }
        self.capture_rewind(eng);
        if self.r.gates.drop_audio.get() {
            self.r.audio.borrow_mut().clear();
        }
        self.r.gates.drop_video.set(false);
        self.r.gates.drop_audio.set(false);
        if self.advance > 0 {
            self.advance -= 1;
        }
        self.count(show, now);
        if eng.options().is_some_and(|o| o.options_changed()) {
            self.send_options(eng);
        }
    }

    fn set_output(&self, eng: &mut dyn Engine, video: bool, audio: bool) {
        self.r.gates.drop_video.set(!video);
        self.r.gates.drop_audio.set(!audio);
        let ff = self.speed > 1.0;
        if let Some(o) = eng.output() {
            o.set_output(video, audio, ff);
        }
    }

    fn count(&mut self, show: bool, now: Instant) {
        self.ran += 1;
        if show {
            self.shown += 1;
            self.skipped = 0;
            self.last_shown = Some(now);
        } else {
            self.skipped += 1;
            self.skip_sum += 1;
        }
        let due = self.stats_at.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1));
        if due {
            if self.stats_at.is_some() {
                let mut st = ipc::RunStats { ran: self.ran, shown: self.shown, skipped: self.skip_sum, ..ipc::RunStats::default() };
                if let Some(rw) = &self.rewind {
                    st.rewind_bytes = rw.held();
                    st.rewind_frames = rw.len() as i32;
                }
                self.r.event(ipc::Event { kind: "stats".into(), stats: Some(st), ..ipc::Event::default() });
            }
            self.stats_at = Some(now);
            self.ran = 0;
            self.shown = 0;
            self.skip_sum = 0;
        }
    }

    /// Keeps a state now and then. How often depends on what it costs: with a slow machine or a
    /// big state it backs off, so that rewind never takes the frame rate with it, and when even that's
    /// too much, it gives up and says so.
    pub fn capture_rewind(&mut self, eng: &mut dyn Engine) {
        if self.rewind.is_none() {
            return;
        }
        self.rewind_count += 1;
        if self.rewind_count < self.rewind_every {
            return;
        }
        self.rewind_count = 0;
        let start = Instant::now();
        let state = save_state(eng, std::mem::take(&mut self.state_buf));
        if state.is_empty() {
            self.rewind = None;
            self.message("This core can’t rewind: it has no save states.");
            return;
        }
        let pushed = self.rewind.as_mut().is_some_and(|rw| rw.push(&state));
        self.state_buf = state;
        if !pushed {
            self.rewind = None;
            self.message("This game’s saved state is too large to rewind with the memory allowed.");
            return;
        }
        self.adjust_rewind(start.elapsed());
    }

    /// Decides how often to keep a state from what the last one cost to take. Apart from the
    /// capture so that a test can give it costs of its own, which don't move with how busy the
    /// machine is.
    pub fn adjust_rewind(&mut self, cost: Duration) {
        let ft = self.frame_time;
        if cost > ft && self.rewind_every >= 16 {
            self.rewind = None;
            self.message("Rewind is off: saving this game’s state takes too long on this server.");
        } else if cost > ft / 4 && self.rewind_every < 16 {
            self.rewind_every *= 2;
        } else if cost < ft / 16 && self.rewind_every > 1 {
            self.rewind_every /= 2;
        }
    }

    fn message(&self, text: &str) {
        self.r.event(ipc::Event { kind: "message".into(), text: text.into(), ..ipc::Event::default() });
    }

    /// Restores the previous state and runs one frame of it for the picture, with no sound and
    /// nobody's buttons.
    fn step_back(&mut self, eng: &mut dyn Engine) {
        let state = self.rewind.as_mut().and_then(|rw| rw.pop().map(<[u8]>::to_vec));
        let Some(state) = state else {
            if !self.rewind_empty {
                self.rewind_empty = true;
                self.message("That’s as far back as rewind goes.");
            }
            return;
        };
        eng.load_state(&state);
        self.r.gates.quiet.set(true);
        self.set_output(eng, true, false);
        eng.run();
        self.r.audio.borrow_mut().clear();
        self.r.gates.quiet.set(false);
        self.r.gates.drop_video.set(false);
        self.r.gates.drop_audio.set(false);
    }

    /// Shows the future: it runs the frame that counts with its sound, saves the state, runs on a
    /// little with what's held now, sends only that last picture, and goes back. The game reacts
    /// that many frames sooner. It costs that many extra frames and a save and a load each time, so
    /// it turns itself off when it doesn't fit.
    pub fn run_ahead_frame(&mut self, eng: &mut dyn Engine, show: bool) {
        self.set_output(eng, false, true);
        eng.run();
        let state = save_state(eng, std::mem::take(&mut self.ahead_buf));
        if state.is_empty() {
            self.run_ahead = 0;
            return;
        }
        // The real frame's sound goes out now, while the frames ahead make none.
        self.r.flush_audio();
        self.r.gates.quiet.set(true);
        for i in 0..self.run_ahead {
            self.set_output(eng, show && i == self.run_ahead - 1, false);
            eng.run();
        }
        if !eng.load_state(&state) {
            self.run_ahead = 0;
            if !self.quiet_ahead {
                self.message("Run-ahead is off: this core can’t go back to a state that quickly.");
            }
        }
        self.ahead_buf = state;
        self.r.gates.quiet.set(false);
        // What counts is whether the game has fallen behind its schedule. Timing this work would
        // also count the wait for whoever reads the picture, which isn't this work's fault. A late
        // frame says nothing: another program ran for a moment. A couple of seconds of almost nothing
        // but late frames says it doesn't fit. It's counted over time rather than in frames, because
        // the later they are, the fewer there are.
        if self.lag > self.frame_time {
            self.ahead_late += 1;
        } else {
            self.ahead_on_time += 1;
        }
        let now = Instant::now();
        match self.ahead_since {
            None => self.ahead_since = Some(now),
            Some(since) if now.saturating_duration_since(since) >= Duration::from_secs(2) => {
                if self.ahead_late > 3 * self.ahead_on_time {
                    self.run_ahead = 0;
                    if !self.quiet_ahead {
                        self.message("Run-ahead is off: this server can’t keep up with it on this game.");
                    }
                }
                self.ahead_since = Some(now);
                self.ahead_late = 0;
                self.ahead_on_time = 0;
            }
            Some(_) => {}
        }
    }
}
