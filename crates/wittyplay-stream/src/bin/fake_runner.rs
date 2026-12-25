// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A stand-in for the game runner, for tests: it speaks the runner's protocol and misbehaves as its
//! first argument says:
//!
//! - `plain`: loads (a core named `dies` exits with 3; one named `slow` never finishes loading and
//!   listens for being told to stop), says it is ready, answers a state it can't read with a
//!   `statefail` event, and ends when told to quit or when its input ends.
//! - `crash-loading`: crashes when told to load. `crash-on-bad`: crashes only for a core named `bad`.
//!   `crash-playing`: crashes when told to pause.
//! - `repeats-ready`: says it is ready three times.
//! - `forks`: leaves a child behind holding the pipes (its own process group).
//! - `saves-on-quit`: sends a state (of "a fresh machine") when told to quit.
//! - `echoes-ram`: when told to quit, sends the battery save it was last given, or "blank".
//!
//! The ready message's name is every argument joined by spaces, so a test can read what it was given.

use std::io::{Read, Write};
use std::process::exit;

use wittyplay_ipc as ipc;

fn crash() -> ! {
    eprintln!("lots of chatter from the core");
    eprintln!("Exception 0xc0000005 0x0 0xc0 0x7ffae35bc9ab");
    exit(2);
}

fn next<R: Read>(rd: &mut ipc::Reader<R>) -> Option<(u8, Vec<u8>)> {
    rd.read_message().ok().map(|(t, p)| (t, p.to_vec()))
}

fn leave_a_child() {
    // A child holding this process's pipes, in a group of its own so that only the pipes closing can
    // free the session.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = std::process::Command::new("sleep").arg("30").stdin(std::process::Stdio::null()).process_group(0).spawn();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().cloned().unwrap_or_else(|| "plain".into());
    let mut rd = ipc::Reader::new(std::io::stdin());
    let Some((t, mut first)) = next(&mut rd) else { exit(1) };
    // What a runner in a room is told before anything else.
    if t == ipc::CMD_ROOM {
        let Some(m) = next(&mut rd) else { exit(1) };
        first = m.1;
    }
    let load: ipc::Load = serde_json::from_slice(&first).unwrap_or_default();
    if load.core == "dies" {
        exit(3);
    }
    if load.core == "slow" {
        // Still loading, and listening for being told to stop.
        loop {
            match next(&mut rd) {
                Some((c, _)) if c != ipc::CMD_QUIT => {}
                _ => exit(0),
            }
        }
    }
    if mode == "crash-loading" || (mode == "crash-on-bad" && load.core == "bad") {
        crash();
    }
    let ready = ipc::Ready { name: args.join(" "), width: 16, height: 16, fps: 60.0, sample_rate: 44100.0, ..ipc::Ready::default() };
    let ready = serde_json::to_vec(&ready).unwrap_or_default();
    let mut out = std::io::stdout();
    let n = if mode == "repeats-ready" { 3 } else { 1 };
    for _ in 0..n {
        let _ = ipc::write(&mut out, ipc::MSG_READY, &[&ready]);
    }
    let _ = out.flush();
    if mode == "forks" {
        leave_a_child();
    }
    let mut ram = b"blank".to_vec();
    loop {
        let Some((c, p)) = next(&mut rd) else { exit(0) };
        match c {
            ipc::CMD_SAVE_RAM => ram = p,
            // This core can't read a state another one made.
            ipc::CMD_STATE => {
                let e = serde_json::to_vec(&ipc::Event { kind: "statefail".into(), ..ipc::Event::default() }).unwrap_or_default();
                let _ = ipc::write(&mut out, ipc::MSG_EVENT, &[&e]);
                let _ = out.flush();
            }
            ipc::CMD_PAUSE if mode == "crash-playing" => crash(),
            ipc::CMD_QUIT => {
                if mode == "saves-on-quit" {
                    let _ = ipc::write(&mut out, ipc::MSG_STATE, &[&0u32.to_le_bytes(), b"a fresh machine"]);
                    let _ = out.flush();
                }
                if mode == "echoes-ram" {
                    let _ = ipc::write(&mut out, ipc::MSG_SAVE_RAM, &[&ram]);
                    let _ = out.flush();
                }
                exit(0);
            }
            _ => {}
        }
    }
}
