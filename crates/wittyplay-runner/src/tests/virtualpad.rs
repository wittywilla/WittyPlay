// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `testdata/virtual-pad.json`: the states the web player sends for a virtual gamepad pressed
//! through the browser's Gamepad API (`web/tests/virtualpad.test.ts` checks that it does).

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use wittyplay_core::{controls, profiles};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;

use super::pipe::pipe;
use crate::host::run;
use crate::testcore::TestCore;

#[derive(Deserialize)]
struct Step {
    say: String,
    sends: String,
    buttons: Vec<String>,
    frames: usize,
}

#[derive(Deserialize)]
struct GameWants {
    #[serde(rename = "startPresses")]
    start_presses: u32,
    led: Vec<i32>,
    rumble: Vec<i32>,
    moves: String,
}

#[derive(Deserialize)]
struct VirtualPad {
    controls: Value,
    steps: Vec<Step>,
    game: GameWants,
}

fn read_virtual_pad() -> VirtualPad {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/virtual-pad.json");
    let b = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&b).expect("virtual-pad.json")
}

/// The web side of the test plays the NES's controls as the server sends them; if the console table
/// changes, the fixture has to change with it.
#[test]
fn virtual_pad_controls_are_the_servers() {
    let f = read_virtual_pad();
    let id = "nes";
    let want = json!({
        "console": id,
        "pad": controls::pad_for(id),
        "controls": controls::controls(id),
        "targets": controls::targets(id),
        "defaults": {
            "gamepad": controls::default_gamepad_for(id),
            "keyboard": controls::default_keyboard_for(id),
            "remote": controls::default_remote(),
            "options": profiles::default_options(id),
        },
    });
    assert_eq!(f.controls, want, "testdata/virtual-pad.json's controls aren't what GET /consoles/nes/controls sends now:\n{want}");
}

/// Finds the test core's white square, below the row of button lights; `None` if the picture isn't
/// one it can read.
fn square_at(p: &[u8]) -> Option<usize> {
    let (h, data) = ipc::parse_video(p).ok()?;
    let (w, ht) = (h.width as usize, h.height as usize);
    if h.format != engine::FORMAT_XRGB8888 || data.len() < w * ht * 4 {
        return None;
    }
    for y in 20..ht {
        let row = &data[y * w * 4..];
        for x in 0..w {
            let px = &row[x * 4..];
            if px[0] == 0xff && px[1] == 0xff && px[2] == 0xff {
                return Some(x);
            }
        }
    }
    None
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// The states a virtual pad sent through the web player, played into the game runner with the test
/// core: the game counts each Start, lights its LED while Select is held, rumbles while A is, and the
/// D-pad the left stick steered moves its square.
#[test]
fn virtual_pad_plays_the_game() {
    let f = read_virtual_pad();
    let retro: BTreeMap<&str, u32> = [
        ("b", engine::BUTTON_B),
        ("select", engine::BUTTON_SELECT),
        ("start", engine::BUTTON_START),
        ("up", engine::BUTTON_UP),
        ("down", engine::BUTTON_DOWN),
        ("left", engine::BUTTON_LEFT),
        ("right", engine::BUTTON_RIGHT),
        ("a", engine::BUTTON_A),
    ]
    .into_iter()
    .collect();

    let (in_r, mut in_w) = pipe();
    let (out_r, out_w) = pipe();
    let done = thread::spawn(move || run(in_r, out_w, &mut |_l, h| Ok(Box::new(TestCore::new(h)))));
    let (tx, msgs): (_, Receiver<(u8, Vec<u8>)>) = mpsc::channel();
    thread::spawn(move || {
        let mut rd = ipc::Reader::new(out_r);
        while let Ok((t, p)) = rd.read_message() {
            if tx.send((t, p.to_vec())).is_err() {
                return;
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game");
    std::fs::write(&rom, b"a test game").unwrap();
    let load =
        serde_json::to_vec(&ipc::Load { core: ipc::TEST_CORE.into(), rom: rom.to_string_lossy().into_owned(), ..ipc::Load::default() })
            .unwrap();
    ipc::write(&mut in_w, ipc::CMD_LOAD, &[&load]).unwrap();

    let mut leds: Vec<i32> = Vec::new();
    let mut rumbles: Vec<i32> = Vec::new();
    let mut ram: Vec<u8> = Vec::new();
    // The left edge of the test core's square in the newest picture.
    let mut square: Option<usize> = None;
    // Waiting for the first message also waits for the game to have loaded.
    loop {
        let (t, p) = msgs.recv_timeout(Duration::from_secs(10)).expect("the runner stopped");
        assert_ne!(t, ipc::MSG_ERROR, "the runner failed: {}", String::from_utf8_lossy(&p));
        if t == ipc::MSG_READY {
            break;
        }
    }
    // Takes what the runner says until it has shown n more pictures.
    let mut next = |n: usize, square: &mut Option<usize>| {
        let mut n = n;
        while n > 0 {
            let (t, p) = msgs.recv_timeout(Duration::from_secs(10)).expect("the game stopped showing pictures");
            match t {
                ipc::MSG_ERROR => panic!("the runner failed: {}", String::from_utf8_lossy(&p)),
                ipc::MSG_VIDEO => {
                    if let Some(x) = square_at(&p) {
                        *square = Some(x);
                    }
                    n -= 1;
                }
                ipc::MSG_DUPE => n -= 1,
                ipc::MSG_EVENT => {
                    let e: ipc::Event = serde_json::from_slice(&p).unwrap_or_default();
                    match e.kind.as_str() {
                        "led" => leds.push(e.state),
                        "rumble" if e.port == 0 && e.effect == 0 => rumbles.push(e.strength),
                        _ => {}
                    }
                }
                ipc::MSG_SAVE_RAM => ram = p,
                _ => {}
            }
        }
    };
    ipc::write(&mut in_w, ipc::CMD_PAUSE, &[&[0u8]]).unwrap();
    next(3, &mut square);

    let mut start_x = None;
    for s in &f.steps {
        let b = decode_hex(&s.sends)
            .filter(|b| b.len() == ipc::INPUT_SIZE_FULL)
            .unwrap_or_else(|| panic!("{}: {:?} isn't a {}-byte state", s.say, s.sends, ipc::INPUT_SIZE_FULL));
        let i = ipc::parse_input(&b).expect("a state");
        let want: u16 = s.buttons.iter().fold(0, |m, n| m | 1 << retro[n.as_str()]);
        assert!(
            i.port == 0 && i.buttons == want,
            "{}: the runner reads player {} holding {:016b}, want player 1 holding {:?}",
            s.say,
            i.port + 1,
            i.buttons,
            s.buttons
        );
        let moving = s.buttons.len() == 1 && s.buttons[0] == f.game.moves;
        if moving {
            start_x = square;
        }
        ipc::write(&mut in_w, ipc::CMD_INPUT, &[&b]).unwrap();
        next(s.frames.max(2), &mut square);
        if moving {
            assert!(square > start_x, "{}: the square stayed at x={square:?}", s.say);
        }
    }
    ipc::write(&mut in_w, ipc::CMD_QUIT, &[&[0u8]]).unwrap();
    while let Ok((t, p)) = msgs.recv_timeout(Duration::from_secs(10)) {
        if t == ipc::MSG_SAVE_RAM {
            ram = p;
        }
    }
    drop(in_w);
    let _ = done.join().unwrap();

    assert!(
        ram.len() >= 4 && u32::from_le_bytes([ram[0], ram[1], ram[2], ram[3]]) == f.game.start_presses,
        "the game counted {ram:?} presses of Start, want {}",
        f.game.start_presses
    );
    assert_eq!(leds, f.game.led, "the LED went {leds:?} with Select, want {:?}", f.game.led);
    assert_eq!(rumbles, f.game.rumble, "the pad rumbled {rumbles:?} with A, want {:?}", f.game.rumble);
}
