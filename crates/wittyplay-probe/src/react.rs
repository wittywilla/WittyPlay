// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `react`: says how many frames a game takes to show a press, on a screen that's otherwise still.
//! It's the part of the delay that's the game's own, which only run-ahead can change.

use std::io::Read;
use std::path::Path;
use std::time::Instant;

use wittyplay_ipc as ipc;
use wittyplay_stream::runner::{Runner, kill_runner, start_runner};

use crate::flags::{Spec, parse};
use crate::game::{GAME_FLAGS, GameFlags, button_id, input_message};

const REACT_FLAGS: &[Spec] = &[
    Spec::float("at", "8", "seconds into the game to press, on a still screen"),
    Spec::text("button", "start", "the button"),
    Spec::int("run-ahead", "0", "frames of run-ahead"),
];

/// How many frames of a game's own to wait for a change before giving up.
const GIVE_UP: u32 = 300;

/// Where the wait for a change has got to.
#[derive(Debug, PartialEq, Eq)]
pub enum Wait {
    /// Pressed, and nothing has changed yet.
    Counting,
    /// The picture changed this many frames after the press.
    Changed(u32),
    /// Nothing changed in as many frames as are worth waiting for.
    GaveUp,
}

/// Follows what happens after the press, a frame at a time: `frames` is how many have gone by since
/// it, counting this one, and `same` says whether this one is the same as the one before.
pub fn after_press(frames: u32, same: bool) -> Wait {
    if !same {
        Wait::Changed(frames)
    } else if frames > GIVE_UP {
        Wait::GaveUp
    } else {
        Wait::Counting
    }
}

/// Measures how many frames a game takes to show a press.
pub fn react(args: &[String]) -> Result<(), String> {
    let p = parse("react", &[GAME_FLAGS, REACT_FLAGS], args)?;
    let g = GameFlags::from_parsed(&p);
    let button = p.text("button");
    let id = button_id(&button).ok_or_else(|| format!("no such button: {button}"))?;
    crate::log::init(tracing::Level::WARN, None);
    g.check()?;
    let (load, runner_args) = g.load();
    std::fs::create_dir_all(&g.save).map_err(|e| format!("{}: {e}", g.save))?;
    let Runner { mut child, mut stdin, stdout, stderr, job } =
        start_runner(&g.runner, &runner_args, Path::new(&g.save), g.memory_mb()).map_err(|e| e.to_string())?;
    // Nothing reads what it says on its error stream here, and a runner that fills the pipe stops.
    std::thread::spawn(move || {
        let mut stderr = stderr;
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
    });
    let body = serde_json::to_vec(&load).map_err(|e| e.to_string())?;
    let mut rd = ipc::Reader::new(stdout);
    let result = ipc::write(&mut stdin, ipc::CMD_LOAD, &[body.as_slice()])
        .map_err(|e| e.to_string())
        .and_then(|()| watch(&mut stdin, &mut rd, p.float("at"), id, p.int("run-ahead")));
    kill_runner(child.id());
    let _ = child.wait();
    job.close();
    result
}

fn watch<R: Read>(stdin: &mut impl std::io::Write, rd: &mut ipc::Reader<R>, at: f64, id: u32, ahead: i64) -> Result<(), String> {
    let mut start: Option<Instant> = None;
    let mut last: Vec<u8> = Vec::new();
    let (mut pressed, mut frames) = (false, 0u32);
    loop {
        let (t, p) = rd.read_message().map_err(|e| e.to_string())?;
        match t {
            ipc::MSG_READY => {
                let _ = ipc::write(stdin, ipc::CMD_PAUSE, &[&[0]]);
                if ahead > 0 {
                    let c = ipc::Control { run_ahead: i32::try_from(ahead).ok(), ..ipc::Control::default() };
                    if let Ok(b) = serde_json::to_vec(&c) {
                        let _ = ipc::write(stdin, ipc::CMD_CONTROL, &[b.as_slice()]);
                    }
                }
                start = Some(Instant::now());
            }
            ipc::MSG_ERROR => return Err(format!("runner: {}", String::from_utf8_lossy(p))),
            ipc::MSG_VIDEO | ipc::MSG_DUPE => {
                let data: Option<&[u8]> = if t == ipc::MSG_VIDEO { Some(ipc::parse_video(p).map_err(|e| e.to_string())?.1) } else { None };
                let same = data.is_none_or(|d| d == last.as_slice());
                if pressed {
                    frames += 1;
                    match after_press(frames, same) {
                        Wait::Changed(n) => {
                            println!("the picture changed {n} frames after the press");
                            let _ = ipc::write(stdin, ipc::CMD_QUIT, &[&[0]]);
                            return Ok(());
                        }
                        Wait::GaveUp => return Err(format!("nothing changed in {GIVE_UP} frames")),
                        _ => {}
                    }
                } else if start.is_some_and(|s| s.elapsed().as_secs_f64() > at) {
                    let _ = ipc::write(stdin, ipc::CMD_INPUT, &[input_message(ipc::INPUT_SIZE, 1 << id).as_slice()]);
                    pressed = true;
                }
                if let Some(d) = data {
                    last.clear();
                    last.extend_from_slice(d);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_picture_ends_the_wait_and_a_still_one_gives_up_after_three_hundred() {
        assert_eq!(after_press(1, true), Wait::Counting);
        assert_eq!(after_press(4, false), Wait::Changed(4));
        assert_eq!(after_press(GIVE_UP, true), Wait::Counting);
        assert_eq!(after_press(GIVE_UP + 1, true), Wait::GaveUp);
        assert_eq!(after_press(GIVE_UP + 1, false), Wait::Changed(GIVE_UP + 1));
    }

    #[test]
    fn a_button_that_doesnt_exist_is_said_before_anything_starts() {
        let a = ["-button".to_string(), "turbo".to_string()];
        assert_eq!(react(&a).unwrap_err(), "no such button: turbo");
    }
}
