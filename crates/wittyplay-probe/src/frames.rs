// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `frames`: plays a game with the real runner and writes what the core draws to PNG files, before
//! any encoder sees it. It answers one question about a fault in the picture: is it already there
//! when the frame leaves the core?

use std::io::{Read, Write};
use std::path::Path;
use std::time::Instant;

use wittyplay_ipc as ipc;
use wittyplay_stream::runner::{Runner, kill_runner, start_runner};

use crate::flags::{Spec, parse};
use crate::game::{GAME_FLAGS, GameFlags, Press, add_press, add_tap, button_id, input_message, parse_presses, write_png};

const FRAMES_FLAGS: &[Spec] = &[
    Spec::float("seconds", "60", "how long to play"),
    Spec::float("every", "5", "seconds between pictures"),
    Spec::text("out", "", "folder for the pictures"),
    Spec::text("press", "", "buttons to press, as name@seconds, comma separated: start@40,a@45"),
    Spec::text("state", "", "a save state to start from"),
    Spec::text("options-out", "", "write the options the core offers to this file"),
    Spec::text(
        "control",
        "",
        "a file to watch for lines to act on: a button name (a tap), hold or release and a button name, shot, state FILE, load FILE, or option KEY=VALUE",
    ),
];

/// One line of the control file.
#[derive(Debug, PartialEq, Eq)]
pub enum Order {
    /// Save a picture now.
    Shot,
    /// Save the game's state to this file.
    SaveState(String),
    /// Set a core option.
    SetOption(String, String),
    /// Keep a button down.
    Hold(u32),
    /// Let a button up.
    Release(u32),
    /// Load a state from this file.
    LoadState(String),
    /// Tap a button.
    Tap(u32),
}

/// Reads one line of the control file; anything it doesn't know is nothing.
pub fn parse_order(line: &str) -> Option<Order> {
    let line = line.trim();
    if line == "shot" {
        return Some(Order::Shot);
    }
    if let Some(f) = line.strip_prefix("state ") {
        return Some(Order::SaveState(f.to_string()));
    }
    if let Some(kv) = line.strip_prefix("option ") {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        return Some(Order::SetOption(k.to_string(), v.to_string()));
    }
    if line.starts_with("hold ") || line.starts_with("release ") {
        let (verb, name) = line.split_once(' ')?;
        let b = button_id(name)?;
        return Some(if verb == "hold" { Order::Hold(b) } else { Order::Release(b) });
    }
    if let Some(f) = line.strip_prefix("load ") {
        return Some(Order::LoadState(f.to_string()));
    }
    button_id(line).map(Order::Tap)
}

/// The complete lines of a control file from the `seen`th on. A line still being written has no end
/// yet, and waits.
pub fn new_lines(text: &str, seen: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.split('\n').collect();
    lines.get(seen..lines.len().saturating_sub(1)).unwrap_or_default().to_vec()
}

/// The names of the pictures: the number, the second, and the size.
pub fn picture_name(n: usize, second: f64, w: i32, h: i32) -> String {
    format!("raw-{n:03}-{}s-{w}x{h}.png", second as i64)
}

/// Plays a game and writes what the core draws.
pub fn frames(args: &[String]) -> Result<(), String> {
    let p = parse("frames", &[GAME_FLAGS, FRAMES_FLAGS], args)?;
    let g = GameFlags::from_parsed(&p);
    let out = p.text("out");
    if out.is_empty() {
        return Err("-out is needed".into());
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{out}: {e}"))?;
    let presses = parse_presses(&p.text("press"))?;
    crate::log::init(tracing::Level::WARN, None);
    g.check()?;
    let (load, runner_args) = g.load();
    std::fs::create_dir_all(&g.save).map_err(|e| format!("{}: {e}", g.save))?;
    let Runner { mut child, mut stdin, stdout, mut stderr, job } =
        start_runner(&g.runner, &runner_args, Path::new(&g.save), g.memory_mb()).map_err(|e| e.to_string())?;
    let verbose = g.verbose;
    std::thread::spawn(move || {
        let mut b = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut b) {
            if n == 0 {
                return;
            }
            if verbose {
                let _ = std::io::stderr().write_all(&b[..n]);
            }
        }
    });
    let body = serde_json::to_vec(&load).map_err(|e| e.to_string())?;
    let mut rd = ipc::Reader::new(stdout);
    let result = ipc::write(&mut stdin, ipc::CMD_LOAD, &[body.as_slice()]).map_err(|e| e.to_string()).and_then(|()| {
        play(
            &mut stdin,
            &mut rd,
            &Settings {
                seconds: p.float("seconds"),
                every: p.float("every"),
                out: out.clone(),
                state: p.text("state"),
                options_out: p.text("options-out"),
                control: p.text("control"),
                verbose,
                presses,
            },
        )
    });
    let _ = ipc::write(&mut stdin, ipc::CMD_QUIT, &[&[0]]);
    kill_runner(child.id());
    let _ = child.wait();
    job.close();
    result
}

struct Settings {
    seconds: f64,
    every: f64,
    out: String,
    state: String,
    options_out: String,
    control: String,
    verbose: bool,
    presses: Vec<Press>,
}

fn send(stdin: &mut impl Write, t: u8, body: &[u8]) {
    let _ = ipc::write(stdin, t, &[body]);
}

/// Reads what the runner says and acts on it for as long as asked.
fn play<R: Read>(stdin: &mut impl Write, rd: &mut ipc::Reader<R>, s: &Settings) -> Result<(), String> {
    let mut presses = s.presses.clone();
    let mut start = Instant::now();
    let (mut next_shot, mut shot, mut made) = (0.0f64, 0usize, 0u32);
    let mut saw_ready = false;
    let mut last_count = Instant::now();
    let mut want_shot = false;
    let mut state_to = String::new();
    let mut watched = 0usize;
    let mut held: u16 = 0; // buttons kept down by "hold", until "release"
    let mut last_look = Instant::now();
    while start.elapsed().as_secs_f64() < s.seconds {
        let (t, p) = rd.read_message().map_err(|e| format!("the runner stopped: {e}"))?;
        if !s.control.is_empty() && last_look.elapsed().as_millis() > 200 {
            last_look = Instant::now();
            if let Ok(text) = std::fs::read_to_string(&s.control) {
                let lines = new_lines(&text, watched);
                watched += lines.len();
                for line in lines {
                    let now = start.elapsed().as_secs_f64();
                    match parse_order(line) {
                        Some(Order::Shot) => want_shot = true,
                        Some(Order::SaveState(f)) => {
                            state_to = f;
                            send(stdin, ipc::CMD_SAVE_STATE, &[7, 0, 0, 0]);
                        }
                        Some(Order::SetOption(key, value)) => {
                            if let Ok(b) = serde_json::to_vec(&ipc::OptionSet { key, value }) {
                                send(stdin, ipc::CMD_OPTION, &b);
                            }
                        }
                        Some(Order::Hold(b)) => {
                            held |= 1 << b;
                            add_press(&mut presses, Press { at: now, button: None, down: false });
                        }
                        Some(Order::Release(b)) => {
                            held &= !(1 << b);
                            add_press(&mut presses, Press { at: now, button: None, down: false });
                        }
                        Some(Order::LoadState(f)) => {
                            if let Ok(b) = std::fs::read(&f) {
                                send(stdin, ipc::CMD_STATE, &b);
                            }
                        }
                        Some(Order::Tap(b)) => add_tap(&mut presses, now, b),
                        None => {}
                    }
                }
            }
        }
        match t {
            ipc::MSG_STATE => {
                if !state_to.is_empty() && p.len() > 4 {
                    let _ = std::fs::write(&state_to, &p[4..]);
                    println!("wrote the state {state_to} {}", p.len() - 4);
                    state_to.clear();
                }
            }
            ipc::MSG_READY => {
                println!("ready: {}", String::from_utf8_lossy(p));
                saw_ready = true;
                if !s.state.is_empty() {
                    let b = std::fs::read(&s.state).map_err(|e| format!("{}: {e}", s.state))?;
                    ipc::write(stdin, ipc::CMD_STATE, &[b.as_slice()]).map_err(|e| e.to_string())?;
                }
                send(stdin, ipc::CMD_PAUSE, &[0]);
                start = Instant::now();
            }
            ipc::MSG_ERROR => return Err(format!("runner: {}", String::from_utf8_lossy(p))),
            ipc::MSG_EVENT => {
                if let Ok(e) = serde_json::from_slice::<ipc::Event>(p) {
                    match e.kind.as_str() {
                        "message" | "statefail" => println!("core says: {} {}", e.kind, e.text),
                        "log" if s.verbose => println!("core log: {}", e.text),
                        "options" if !s.options_out.is_empty() => {
                            if let Ok(b) = serde_json::to_string_pretty(&e.options) {
                                let _ = std::fs::write(&s.options_out, b);
                            }
                        }
                        _ => {}
                    }
                }
            }
            ipc::MSG_VIDEO => {
                let (hdr, data) = ipc::parse_video(p).map_err(|e| e.to_string())?;
                made += 1;
                let now = start.elapsed().as_secs_f64();
                if saw_ready && (now >= next_shot || want_shot) {
                    want_shot = false;
                    let name = picture_name(shot, now, hdr.width, hdr.height);
                    write_png(&Path::new(&s.out).join(&name), hdr, data)?;
                    shot += 1;
                    next_shot = now + s.every;
                    println!("{now:6.1}s {name} ({:.1} frames a second)", f64::from(made) / last_count.elapsed().as_secs_f64());
                    made = 0;
                    last_count = Instant::now();
                }
            }
            _ => {}
        }
        while presses.first().is_some_and(|b| start.elapsed().as_secs_f64() >= b.at) {
            let b = presses.remove(0);
            let mut buttons = held;
            if b.down
                && let Some(id) = b.button
            {
                buttons |= 1 << id;
            }
            send(stdin, ipc::CMD_INPUT, &input_message(ipc::INPUT_SIZE_FULL, buttons));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wittyplay_engine as engine;

    #[test]
    fn each_line_of_the_control_file_is_an_order() {
        assert_eq!(parse_order("shot"), Some(Order::Shot));
        assert_eq!(parse_order("state /tmp/a.state"), Some(Order::SaveState("/tmp/a.state".into())));
        assert_eq!(parse_order("load /tmp/a.state"), Some(Order::LoadState("/tmp/a.state".into())));
        assert_eq!(parse_order("option core_x=high"), Some(Order::SetOption("core_x".into(), "high".into())));
        assert_eq!(parse_order("option flag"), Some(Order::SetOption("flag".into(), String::new())));
        assert_eq!(parse_order("hold left"), Some(Order::Hold(engine::BUTTON_LEFT)));
        assert_eq!(parse_order("release left"), Some(Order::Release(engine::BUTTON_LEFT)));
        assert_eq!(parse_order("start"), Some(Order::Tap(engine::BUTTON_START)));
        assert_eq!(parse_order("  a  "), Some(Order::Tap(engine::BUTTON_A)));
        assert_eq!(parse_order("hold nothing"), None);
        assert_eq!(parse_order("dance"), None);
        assert_eq!(parse_order(""), None);
    }

    #[test]
    fn only_whole_lines_that_are_new_are_acted_on() {
        assert_eq!(new_lines("a\nb\nc", 0), vec!["a", "b"]);
        assert_eq!(new_lines("a\nb\nc\n", 0), vec!["a", "b", "c"]);
        assert_eq!(new_lines("a\nb\nc\n", 2), vec!["c"]);
        assert!(new_lines("a\nb\nc\n", 3).is_empty());
        assert!(new_lines("", 0).is_empty());
        assert!(new_lines("a\n", 5).is_empty());
    }

    #[test]
    fn pictures_are_named_in_order_with_their_second_and_size() {
        assert_eq!(picture_name(0, 0.4, 320, 240), "raw-000-0s-320x240.png");
        assert_eq!(picture_name(12, 65.9, 640, 480), "raw-012-65s-640x480.png");
    }

    #[test]
    fn a_missing_out_folder_is_said_before_anything_starts() {
        assert_eq!(frames(&[]).unwrap_err(), "-out is needed");
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("pictures").to_string_lossy().into_owned();
        let bad = ["-out".to_string(), out, "-press".to_string(), "oops".to_string()];
        assert!(frames(&bad).unwrap_err().contains("can't read the press"));
    }
}
