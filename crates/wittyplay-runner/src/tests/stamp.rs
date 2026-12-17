// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::time::{Duration, Instant};

use wittyplay_engine::PadState;
use wittyplay_ipc as ipc;

use crate::control::Control;
use crate::host::wait_for_frame;
use crate::pads::Pads;
use crate::runner::Runner;
use crate::sender::Out;

fn runner() -> std::rc::Rc<Runner> {
    Runner::new(Out::new(Box::new(std::io::sink())))
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn press(p: &Pads) {
    p.set(0, PadState { buttons: 1, ..PadState::default() }, 0);
}

#[test]
fn a_press_ends_the_wait_for_the_next_frame() {
    let r = runner();
    let c = Control::new(r.clone());
    press(&r.pads);
    let start = Instant::now();
    wait_for_frame(&r.pads, &c, ms(200), ms(200));
    assert!(start.elapsed() <= ms(100), "it waited {:?} with a press waiting", start.elapsed());
    // The same state again isn't a press.
    press(&r.pads);
    let start = Instant::now();
    wait_for_frame(&r.pads, &c, ms(50), ms(50));
    assert!(start.elapsed() >= ms(40), "it only waited {:?} with nothing new", start.elapsed());
}

#[test]
fn a_frame_already_ahead_of_its_turn_is_not_brought_forward_again() {
    let r = runner();
    let c = Control::new(r.clone());
    press(&r.pads);
    let start = Instant::now();
    wait_for_frame(&r.pads, &c, ms(60), ms(20)); // more than a whole frame to go
    assert!(start.elapsed() >= ms(50), "it only waited {:?}", start.elapsed());
}

#[test]
fn a_steady_game_ignores_presses() {
    let r = runner();
    let mut c = Control::new(r.clone());
    c.no_early = true;
    press(&r.pads);
    let start = Instant::now();
    wait_for_frame(&r.pads, &c, ms(40), ms(40));
    assert!(start.elapsed() >= ms(30), "it only waited {:?}", start.elapsed());
}

#[test]
fn sound_from_a_chip_is_thinned_to_what_can_be_used() {
    let r = runner();
    let got = r.audio_rate(48000.0);
    assert!(got == 48000.0 && r.audio_step() == 1, "an ordinary rate became {got}, step {}", r.audio_step());
    let got = r.audio_rate(2097152.0);
    assert!(r.audio_step() == 43 && (48000.0..=49000.0).contains(&got), "a chip's rate became {got}, step {}", r.audio_step());
    // Twice the step's worth, in two uneven pieces, gives two samples of the average.
    let inp: Vec<i16> = (0..r.audio_step() * 2 * 2).map(|i| if i % 2 == 0 { 1000 } else { -1000 }).collect();
    let mut out = Vec::new();
    r.thin_audio(&inp[..10], |v| out.push(v));
    r.thin_audio(&inp[10..], |v| out.push(v));
    assert_eq!(out, vec![1000, -1000, 1000, -1000], "got {out:?}");
}

#[test]
fn frame_shifts_are_bounded() {
    let mut c = Control::new(runner());
    c.frame_time = ms(16);
    c.apply(ipc::Control { shift_ms: Some(100000.0), ..ipc::Control::default() });
    assert_eq!(c.shift_ns, 16_000_000, "shifted by {}ns", c.shift_ns);
    c.shift_ns = 0;
    c.apply(ipc::Control { shift_ms: Some(f64::NAN), ..ipc::Control::default() });
    assert_eq!(c.shift_ns, 0, "NaN shifted by {}ns", c.shift_ns);
}

#[test]
fn the_pads_say_which_input_the_core_looked_at() {
    let p = Pads::default();
    p.set(0, PadState { buttons: 1, ..PadState::default() }, 41);
    assert_eq!(p.seen().0, 0, "the core hasn't looked yet, and it says {}", p.seen().0);
    p.poll();
    let (seq, at) = p.seen();
    assert!(seq == 41 && at != 0, "got {seq} at {at}");
    p.set(0, PadState { buttons: 3, ..PadState::default() }, 0); // no number: the last one still stands
    p.poll();
    assert_eq!(p.seen().0, 41, "got {}", p.seen().0);
}
