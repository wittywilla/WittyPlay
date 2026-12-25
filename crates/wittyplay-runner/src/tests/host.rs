// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::io::Read;
use std::thread;
use std::time::Duration;

use wittyplay_engine::{self as engine, Engine, Handlers, PadState};
use wittyplay_ipc as ipc;

use super::pipe::pipe;
use crate::host::run;
use crate::pads::Pads;
use crate::runner::Runner;
use crate::sender::Out;
use crate::testcore::TestCore;

/// Leaving a resumed game before its first frame must not save over the state it was about to
/// restore.
#[test]
fn leaving_before_the_first_frame_keeps_the_state() {
    let (in_r, mut in_w) = pipe();
    let (mut out_r, out_w) = pipe();
    let done = thread::spawn(move || run(in_r, out_w, &mut |_l, h| Ok(Box::new(TestCore::new(h)))));
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game");
    std::fs::write(&rom, b"a test game").unwrap();
    let load =
        serde_json::to_vec(&ipc::Load { core: ipc::TEST_CORE.into(), rom: rom.to_string_lossy().into_owned(), ..ipc::Load::default() })
            .unwrap();
    let saved = b"the state someone's progress is in".to_vec();
    let s2 = saved.clone();
    let writer = thread::spawn(move || {
        let _ = ipc::write(&mut in_w, ipc::CMD_LOAD, &[&load]);
        let _ = ipc::write(&mut in_w, ipc::CMD_STATE, &[&s2]);
        let _ = ipc::write(&mut in_w, ipc::CMD_QUIT, &[&[1u8]]);
        in_w
    });
    {
        let mut rd = ipc::Reader::new(&mut out_r);
        loop {
            let (typ, p) = rd.read_message().expect("no state came back");
            assert_ne!(typ, ipc::MSG_ERROR, "the runner failed: {}", String::from_utf8_lossy(p));
            if typ == ipc::MSG_STATE {
                assert_eq!(&p[4..], &saved[..], "saved {} bytes of something else", p.len() - 4);
                break;
            }
        }
    }
    thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = out_r.read_to_end(&mut sink);
    });
    let in_w = writer.join().unwrap();
    drop(in_w);
    let _ = done.join().unwrap();
}

#[test]
fn short_tap_reaches_the_game() {
    let p = Pads::default();
    let a: u16 = 1 << engine::BUTTON_A;
    // Pressed and released between two frames, as a quick tap can be.
    p.set(0, PadState { buttons: a, ..PadState::default() }, 0);
    p.set(0, PadState::default(), 0);
    assert!(p.poll()[0].buttons & a != 0, "a tap between frames was lost");
    assert!(p.poll()[0].buttons & a != 0, "a core looking twice in one frame should see the same press");
    p.frame_done();
    assert!(p.poll()[0].buttons & a == 0, "the tap should last one frame, not two");
    p.frame_done();

    // A held button stays held, and other players are their own.
    p.set(1, PadState { buttons: a, lx: 7, ..PadState::default() }, 0);
    p.frame_done();
    let st = p.poll();
    assert!(st[1].buttons & a != 0 && st[1].lx == 7 && st[0].buttons == 0, "held state: {:?}", &st[..2]);
    p.frame_done();
    p.set(1, PadState::default(), 0);
    assert_eq!(p.poll()[1].buttons, 0, "a released button should read released");
}

/// A server that has stopped reading can't hold the game up on a frame from a graphics card, and
/// what it gets when it comes back is the newest one.
#[test]
fn large_frames_never_wait_on_the_server() {
    let (out_r, out_w) = pipe();
    let (tx, rx) = std::sync::mpsc::channel();
    // The handlers belong to the game's thread, so the whole game runs on its own thread, and the
    // test only waits for it.
    thread::spawn(move || {
        let out = Out::new(Box::new(out_w));
        let r = Runner::new(out.clone());
        let mut h = r.handlers();
        let flipped = h.video_flipped.as_mut().unwrap();
        for v in 1..=5u8 {
            flipped(&[v; 16], 2, 2, 8, engine::FORMAT_XRGB8888);
        }
        let _ = tx.send((out, r.frames.clone()));
    });
    let (out, frames) = rx.recv_timeout(Duration::from_secs(5)).expect("the game waited for a server that wasn't reading");
    // Whatever was already on its way, then the newest, which always arrives.
    let mut rd = ipc::Reader::new(out_r);
    let mut seen = 0;
    loop {
        assert!(seen <= 2, "frames queued up instead of replacing each other");
        seen += 1;
        let (mut typ, mut p) = rd.read_message().map(|(t, p)| (t, p.to_vec())).unwrap();
        if typ == ipc::MSG_TIMING {
            // Each picture says when it was made.
            (typ, p) = rd.read_message().map(|(t, p)| (t, p.to_vec())).unwrap();
        }
        assert_eq!(typ, ipc::MSG_VIDEO);
        let (_, data) = ipc::parse_video(&p).unwrap();
        if data[0] == 5 {
            break;
        }
    }
    frames.stop();
    // Other messages still go through, in one piece.
    let w = thread::spawn(move || out.send(ipc::MSG_DUPE, &[]));
    let (typ, _) = rd.read_message().unwrap();
    assert_eq!(typ, ipc::MSG_DUPE);
    w.join().unwrap();
}

/// A battery save newer than the state being resumed stays: the server sends it again after the state.
#[test]
fn a_newer_battery_save_outlives_the_state_resumed() {
    let (in_r, mut in_w) = pipe();
    let (mut out_r, out_w) = pipe();
    let done = thread::spawn(move || run(in_r, out_w, &mut |_l, h| Ok(Box::new(TestCore::new(h)))));
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game");
    std::fs::write(&rom, b"a test game").unwrap();
    let load =
        serde_json::to_vec(&ipc::Load { core: ipc::TEST_CORE.into(), rom: rom.to_string_lossy().into_owned(), ..ipc::Load::default() })
            .unwrap();
    // The state of a machine whose battery save is all zeros, then a newer battery save.
    let old = TestCore::new(Handlers::default()).save_state();
    let newer = [7u8; 16];
    let _ = ipc::write(&mut in_w, ipc::CMD_LOAD, &[&load]);
    let _ = ipc::write(&mut in_w, ipc::CMD_SAVE_RAM, &[&newer]);
    let _ = ipc::write(&mut in_w, ipc::CMD_STATE, &[&old]);
    let _ = ipc::write(&mut in_w, ipc::CMD_SAVE_RAM, &[&newer]);
    let _ = ipc::write(&mut in_w, ipc::CMD_PAUSE, &[&[0u8]]);
    let reader = thread::spawn(move || {
        let mut rd = ipc::Reader::new(&mut out_r);
        let mut last = Vec::new();
        while let Ok((typ, p)) = rd.read_message() {
            if typ == ipc::MSG_SAVE_RAM {
                last = p.to_vec();
            }
        }
        last
    });
    thread::sleep(Duration::from_millis(500)); // well past the frames a held state waits for
    let _ = ipc::write(&mut in_w, ipc::CMD_QUIT, &[&[1u8]]);
    let _ = done.join().unwrap();
    drop(in_w);
    let ram = reader.join().unwrap();
    assert_eq!(&ram[..16], &newer, "the state put the older battery save back");
}
