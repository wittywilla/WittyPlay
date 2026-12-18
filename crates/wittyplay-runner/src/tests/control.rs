// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::io::Read;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use wittyplay_engine::Handlers;
use wittyplay_ipc as ipc;

use super::harness::{Cfg, Counter, Harness, Shared};
use super::pipe::pipe;
use crate::control::Control;
use crate::host::run;
use crate::rewind::RewindBuffer;
use crate::runner::Runner;
use crate::sender::Out;

fn sink_runner() -> Rc<Runner> {
    Runner::new(Out::new(Box::new(std::io::sink())))
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn fast_forward_sends_no_more_frames_than_normal() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { speed: Some(4.0), ..ipc::Control::default() });
    thread::sleep(ms(30)); // what was on its way when that was said
    let (frames, audio) = h.run_for(ms(500));
    // The game's own rate is 120 a second, so about 60 go out in this time. However fast the game
    // runs at four times that, no more than that may be sent.
    assert!(frames.len() <= 90, "{} frames went out in half a second: fast-forward is costing the encoder", frames.len());
    assert_eq!(audio, 0, "{audio} lots of sound during fast-forward");
    let (frames, _) = h.collect(2);
    assert!(frames.len() >= 2, "nothing was shown");
}

/// Which frames are sent is decided here, with no clock running.
#[test]
fn which_frames_are_sent() {
    let now = Instant::now();
    let frame = ms(10);
    let mut c = Control::new(sink_runner());
    c.frame_time = frame;
    assert!(c.show(now), "at normal speed every frame goes out");
    c.speed = 4.0;
    c.last_shown = Some(now - ms(2));
    assert!(!c.show(now), "going fast, a frame so soon after the last one should stay back");
    c.last_shown = Some(now - frame);
    assert!(c.show(now), "going fast, a frame is still due at the game's own rate");
    c.speed = 1.0;
    c.skip_mode = ipc::FRAME_SKIP_AUTO;
    c.skipped = 0;
    c.lag = Duration::ZERO;
    assert!(c.show(now), "automatic skip shouldn't skip when on time");
    c.lag = 3 * frame;
    assert!(!c.show(now), "automatic skip should skip when behind");
    c.skipped = 3;
    assert!(c.show(now), "however far behind, some frames must get out");
    c.skip_mode = 2;
    c.skipped = 0;
    c.lag = Duration::ZERO;
    assert!(!c.show(now), "fixed skip should skip");
    c.skipped = 2;
    assert!(c.show(now), "fixed skip should send one after skipping");
    c.skipped = 0;
    c.advance = 1;
    assert!(c.show(now), "a frame advanced by hand always shows");
}

#[test]
fn slow_motion_runs_slower() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { speed: Some(0.25), ..ipc::Control::default() });
    thread::sleep(ms(30));
    let (frames, audio) = h.run_for(ms(500));
    assert!(frames.len() <= 25, "{} frames in half a second at quarter speed of 120 a second", frames.len());
    assert_eq!(audio, 0, "{audio} lots of sound during slow motion");
    assert!(h.collect(2).0.len() >= 2, "the game stopped");
}

#[test]
fn a_speed_is_held_to_its_limits() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { speed: Some(1e12), ..ipc::Control::default() });
    h.send(ipc::CMD_CONTROL, &ipc::Control { speed: Some(-5.0), ..ipc::Control::default() });
    thread::sleep(ms(30));
    let (frames, _) = h.run_for(ms(300));
    assert!(frames.len() <= 10, "{} frames: a negative speed wasn't held to the slowest", frames.len());
    // The slowest is a tenth, so a frame comes every 83ms.
    assert!(!h.collect(1).0.is_empty(), "a nonsense speed stopped the game");
}

#[test]
fn fixed_frame_skip_sends_one_in_so_many() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { frame_skip: Some(2), ..ipc::Control::default() });
    thread::sleep(ms(30));
    let (frames, audio) = h.collect(6);
    assert!(frames.len() >= 6, "only {} frames", frames.len());
    for w in frames.windows(2) {
        assert_eq!(w[1] - w[0], 3, "frames {} and {}: {} apart, want 3", w[0], w[1], w[1] - w[0]);
    }
    assert!(audio > 0, "frame skip must keep the sound");
}

#[test]
fn automatic_frame_skip_keeps_a_game_going() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { frame_skip: Some(ipc::FRAME_SKIP_AUTO), ..ipc::Control::default() });
    thread::sleep(ms(30));
    let (frames, _) = h.collect(5);
    assert!(frames.len() >= 5, "only {} frames", frames.len());
}

#[test]
fn rewind_goes_back() {
    // At 10 frames a second, a pause of the test machine is never longer than a quarter of a frame,
    // so the runner's own check of how long a state takes to save doesn't thin out or stop rewind.
    let mut h = Harness::new(Shared::new(Cfg { fps: 10.0, ..Cfg::default() }, ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { rewind_bytes: Some(1 << 20), rewind_seconds: Some(30), ..ipc::Control::default() });
    let (frames, _) = h.collect(12);
    assert!(frames.len() >= 12, "only {} frames", frames.len());
    h.send(ipc::CMD_CONTROL, &ipc::Control { rewinding: Some(true), ..ipc::Control::default() });
    thread::sleep(ms(20));
    let (back, audio) = h.collect(3);
    assert!(back.len() >= 3, "only {} frames while rewinding", back.len());
    for w in back.windows(2) {
        assert!(w[1] < w[0], "frames went {} then {} while rewinding", w[0], w[1]);
    }
    assert_eq!(audio, 0, "{audio} lots of sound while rewinding");
    h.send(ipc::CMD_CONTROL, &ipc::Control { rewinding: Some(false), ..ipc::Control::default() });
    thread::sleep(ms(20));
    let (on, _) = h.collect(4);
    for w in on.windows(2) {
        assert_eq!(w[1], w[0] + 1, "frames went {} then {} after rewinding", w[0], w[1]);
    }
}

/// Rewinding on a core with no states, or with states too big, turns itself off and says why. The
/// game carries on.
#[test]
fn rewind_gives_up_when_it_cant() {
    for (name, cfg) in [("no states", Cfg { no_states: true, ..Cfg::default() }), ("too big", Cfg { big: 8 << 20, ..Cfg::default() })] {
        let mut h = Harness::new(Shared::new(cfg, ""));
        h.pause(false);
        h.send(ipc::CMD_CONTROL, &ipc::Control { rewind_bytes: Some(1 << 20), ..ipc::Control::default() });
        assert!(h.collect(3).0.len() >= 3, "{name}: the game stopped");
        assert!(h.wait_event("message").is_some(), "{name}: nobody was told");
    }
}

/// A state that takes too long to save slows the capture down, not the game. This drives the capture
/// directly, so that how busy the machine is doesn't change the answer.
#[test]
fn rewind_backs_off_when_states_are_slow() {
    let shared = Shared::new(Cfg::default(), "");
    shared.live.lock().unwrap().slow_state = ms(30);
    let mut core = Counter::new(Handlers::default(), shared.clone());
    let mut c = Control::new(sink_runner());
    c.frame_time = ms(100);
    c.rewind_every = 1;
    c.rewind = Some(RewindBuffer::new(1 << 20, 1000));
    for _ in 0..60 {
        core.n += 1;
        c.capture_rewind(&mut core);
    }
    assert!(c.rewind.is_some(), "it gave up before it had tried taking states less often");
    assert!(c.rewind_every >= 2, "still taking a state every {} frames", c.rewind_every);
    // And once it's cheap again, it goes back to keeping more.
    shared.live.lock().unwrap().slow_state = Duration::ZERO;
    for _ in 0..400 {
        core.n += 1;
        c.capture_rewind(&mut core);
    }
    assert_eq!(c.rewind_every, 1, "still taking a state every {} frames", c.rewind_every);
    // A state that takes longer than a frame, even that rarely, is more than it can afford.
    shared.live.lock().unwrap().slow_state = ms(2);
    c.frame_time = ms(1);
    for _ in 0..200 {
        if c.rewind.is_none() {
            break;
        }
        core.n += 1;
        c.capture_rewind(&mut core);
    }
    assert!(c.rewind.is_none(), "it should have given up");
}

#[test]
fn frame_advance_runs_exactly_that_many() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.send(ipc::CMD_CONTROL, &ipc::Control { advance: Some(3), ..ipc::Control::default() });
    h.wait_frame(|f| f == 3);
    thread::sleep(ms(50));
    let n = h.seen.lock().unwrap().frames.len();
    assert_eq!(n, 3, "{n} frames for three advances");
    // One more, and pausing again is the same as not having moved.
    h.send(ipc::CMD_CONTROL, &ipc::Control { advance: Some(1), ..ipc::Control::default() });
    h.wait_frame(|f| f == 4);
}

#[test]
fn run_ahead_shows_the_future_and_keeps_the_present() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { run_ahead: Some(2), ..ipc::Control::default() });
    thread::sleep(ms(30));
    let (frames, audio) = h.collect(6);
    assert!(frames.len() >= 6, "only {} frames", frames.len());
    // The picture is from two frames on, but the machine itself only advanced one a time.
    for w in frames.windows(2) {
        assert_eq!(w[1], w[0] + 1, "frames went {} then {}", w[0], w[1]);
    }
    assert!(audio != 0 && audio <= frames.len() + 2, "{audio} lots of sound for {} frames: the extra frames' sound got out", frames.len());
}

/// A machine that can't keep up turns run-ahead off, and says so. A busy moment doesn't.
#[test]
fn run_ahead_turns_itself_off_when_too_slow() {
    let shared = Shared::new(Cfg::default(), "");
    shared.live.lock().unwrap().slow_state = ms(20);
    let mut h = Harness::new(shared.clone());
    h.pause(false);
    h.send(ipc::CMD_CONTROL, &ipc::Control { run_ahead: Some(2), ..ipc::Control::default() });
    assert!(h.wait_event("message").is_some(), "nobody was told");
    shared.live.lock().unwrap().slow_state = Duration::ZERO;
    assert!(h.collect(2).0.len() >= 2, "the game stopped");
}

#[test]
fn a_busy_moment_leaves_run_ahead_on() {
    let h = Handlers { video: Some(Box::new(|_, _, _, _, _| {})), audio: Some(Box::new(|_| {})), ..Handlers::default() };
    let mut core = Counter::new(h, Shared::new(Cfg::default(), ""));
    let mut c = Control::new(sink_runner());
    c.frame_time = ms(10);
    c.run_ahead = 1;
    c.speed = 1.0;
    // A second of lateness, then on time for longer: not what turns it off.
    c.ahead_since = Instant::now().checked_sub(Duration::from_secs(2));
    c.ahead_late = 60;
    c.ahead_on_time = 100;
    c.run_ahead_frame(&mut core, true);
    assert_eq!(c.run_ahead, 1, "a busy moment turned it off");
    // Two seconds of nothing else does.
    c.ahead_since = Instant::now().checked_sub(Duration::from_secs(2));
    c.ahead_late = 30;
    c.ahead_on_time = 2;
    c.run_ahead_frame(&mut core, true);
    assert_eq!(c.run_ahead, 0, "it should have given up");
}

#[test]
fn options_are_listed_and_only_offered_values_take_effect() {
    let shared = Shared::new(Cfg::default(), "a");
    let mut h = Harness::new(shared.clone());
    let e = h.find_event("options");
    let e = e.expect("the options weren't listed");
    assert!(e.options.len() == 1 && e.options[0].key == "k", "the options weren't listed: {e:?}");
    h.pause(false);
    for (k, v) in [("k", "../../etc/passwd"), ("other", "a"), ("k", "b")] {
        h.send(ipc::CMD_OPTION, &ipc::OptionSet { key: k.into(), value: v.into() });
    }
    thread::sleep(ms(50));
    let got = shared.live.lock().unwrap().option.clone();
    assert_eq!(got, "b", "option is {got:?}");
}

#[test]
fn cheats_replace_the_list() {
    let shared = Shared::new(Cfg::default(), "");
    let mut h = Harness::new(shared.clone());
    h.pause(false);
    h.send(ipc::CMD_CHEATS, &vec![ipc::Cheat { code: "one".into(), enabled: true }, ipc::Cheat { code: "two".into(), enabled: false }]);
    h.send(ipc::CMD_CHEATS, &vec![ipc::Cheat { code: "three".into(), enabled: true }]);
    thread::sleep(ms(50));
    let live = shared.live.lock().unwrap();
    assert!(live.cheats.len() == 1 && live.cheats.get(&0).map(String::as_str) == Some("three"), "cheats are {:?}", live.cheats);
}

/// A control that makes no sense changes nothing, and the game keeps running.
#[test]
fn bad_controls_change_nothing() {
    let mut h = Harness::new(Shared::new(Cfg::default(), ""));
    h.pause(false);
    for bad in ["{", "\"text\"", "{\"speed\":\"fast\"}", "[]", "{\"frameSkip\":99999}", "{\"rewindBytes\":-1}", "{\"runAhead\":100000}"] {
        h.send_raw(ipc::CMD_CONTROL, bad.as_bytes());
        h.send_raw(ipc::CMD_OPTION, bad.as_bytes());
        h.send_raw(ipc::CMD_CHEATS, bad.as_bytes());
    }
    assert!(h.collect(2).0.len() >= 2, "the game stopped");
}

#[test]
fn probe_says_whats_offered_without_a_game() {
    let (in_r, mut in_w) = pipe();
    let (mut out_r, out_w) = pipe();
    let shared = Shared::new(Cfg::default(), "a");
    let done = thread::spawn(move || {
        let _ = run(in_r, out_w, &mut |_l, hd| Ok(Box::new(Counter::new(hd, shared.clone()))));
    });
    let b = serde_json::to_vec(&ipc::Load { core: "x".into(), probe: true, ..ipc::Load::default() }).unwrap();
    ipc::write(&mut in_w, ipc::CMD_LOAD, &[&b]).unwrap();
    let mut rd = ipc::Reader::new(&mut out_r);
    let mut offered = Vec::new();
    while let Ok((m, p)) = rd.read_message() {
        if m == ipc::MSG_EVENT
            && let Ok(e) = serde_json::from_slice::<ipc::Event>(p)
            && e.kind == "options"
        {
            offered = e.options;
        }
    }
    assert_eq!(offered.len(), 1, "got {offered:?}");
    done.join().unwrap();
    let mut rest = Vec::new();
    let _ = out_r.read_to_end(&mut rest);
}
