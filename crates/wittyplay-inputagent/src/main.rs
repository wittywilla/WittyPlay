// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay-input-agent` runs beside a standalone emulator, in its container or its local
//! sandbox. It turns input from WittyPlay into key and mouse events on the X display, and passes on
//! a request to encode the picture at another bitrate. In the local sandbox, which has no network,
//! it also carries the picture and sound out through a socket. See the `wittyplay_inputagent` crate
//! for what it does and doesn't do. It's built into the container images; for the local sandbox it
//! sits beside the module.
//!
//! It is set up by environment: `WITTYPLAY_INPUT_TOKEN` (the secret), and `WITTYPLAY_INPUT_PORT`
//! (TCP) or `WITTYPLAY_IO` (the folder holding `host.sock`, with `WITTYPLAY_RTP_VIDEO` and
//! `WITTYPLAY_RTP_AUDIO` the UDP ports to forward), `WITTYPLAY_WIDTH` and `WITTYPLAY_HEIGHT` (the
//! display, 1280x720 if unset) and `WITTYPLAY_KEYS` (a key map, as JSON). With `WITTYPLAY_STREAM` set
//! to `kasmvnc` it also has the emulator's sound encoded while WittyPlay asks for it, and sent to
//! `WITTYPLAY_RTP_HOST` on `WITTYPLAY_RTP_AUDIO`.

// One call, `remove_var`, which Rust 2024 makes unsafe because another thread may be reading the
// environment. It is made once, at the start of `main`, while the program has a single thread.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use wittyplay_inputagent::{Agent, SoundEncoder, XDoTool, parse_keys, serve_with};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// Clears the secret from this process's own environment once it is read: the emulator it runs
/// beside doesn't need it, and a child process or a look at `/proc/<pid>/environ` can't find it.
fn clear_token() {
    // SAFETY: called from `main` before any thread is started, so nothing else reads or writes the
    // environment while it changes.
    unsafe { std::env::remove_var("WITTYPLAY_INPUT_TOKEN") };
}

fn main() {
    let port = env("WITTYPLAY_INPUT_PORT");
    let secret = env("WITTYPLAY_INPUT_TOKEN");
    let io = env("WITTYPLAY_IO");
    clear_token();
    let (mut w, mut h) = (env("WITTYPLAY_WIDTH").parse::<i32>().unwrap_or(0), env("WITTYPLAY_HEIGHT").parse::<i32>().unwrap_or(0));
    if (port.is_empty() && io.is_empty()) || secret.is_empty() {
        eprintln!("wittyplay-input-agent needs WITTYPLAY_INPUT_TOKEN and WITTYPLAY_INPUT_PORT or WITTYPLAY_IO");
        std::process::exit(2);
    }
    if w <= 0 || h <= 0 {
        (w, h) = (1280, 720);
    }
    let keys = parse_keys(&env("WITTYPLAY_KEYS")).unwrap_or_else(|e| {
        eprintln!("wittyplay-input-agent: the key map is unreadable, so its own is used: {e}");
        wittyplay_inputagent::default_keys()
    });
    // Two workers: the sink waits on a program, and the picture mustn't wait with it.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("a runtime");
    std::process::exit(rt.block_on(run(port, secret, io, w, h, keys)));
}

async fn run(port: String, secret: String, io: String, w: i32, h: i32, keys: wittyplay_inputagent::KeyMap) -> i32 {
    let stop = CancellationToken::new();
    let s = stop.clone();
    tokio::spawn(async move {
        wait_for_signal().await;
        s.cancel();
    });
    // A streamed emulator's sound goes with its picture, from the entrypoint's own encoder.
    let sound_to = (env("WITTYPLAY_STREAM") == "kasmvnc")
        .then(|| (env("WITTYPLAY_RTP_HOST"), env("WITTYPLAY_RTP_AUDIO").parse::<u16>().unwrap_or(0)))
        .filter(|(host, port)| !host.is_empty() && *port > 0);
    let make = move || {
        let agent = Agent::new(XDoTool::new(w, h)).with_keys(keys.clone()).with_bitrate(set_bitrate);
        match &sound_to {
            Some((host, port)) => {
                let mut sound = SoundEncoder::new(host, *port);
                agent.with_sound(move |want| sound.set(want))
            }
            None => agent,
        }
    };
    if !io.is_empty() {
        // The local sandbox: one socket for everything, tried again if WittyPlay isn't there yet.
        #[cfg(unix)]
        {
            let video = env("WITTYPLAY_RTP_VIDEO").parse::<u16>().unwrap_or(0);
            let audio = env("WITTYPLAY_RTP_AUDIO").parse::<u16>().unwrap_or(0);
            let path = PathBuf::from(&io).join("host.sock");
            while !stop.is_cancelled() {
                if let Err(e) = wittyplay_inputagent::bridge(&stop, &path, &secret, video, audio, make()).await {
                    eprintln!("wittyplay-input-agent: {e}");
                }
                tokio::select! {
                    () = stop.cancelled() => {}
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
            return 0;
        }
        #[cfg(not(unix))]
        {
            let _ = (video_unused(), PathBuf::new(), Duration::ZERO);
            eprintln!("wittyplay-input-agent: the local sandbox's bridge needs Unix sockets");
            return 1;
        }
    }
    let l = match tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    match serve_with(&stop, l, &secret, make).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(not(unix))]
fn video_unused() {}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Has the entrypoint's encoder start again at another bitrate: the number goes in a file the
/// entrypoint's loop reads, and the running encoder is asked to stop. The picture freezes for a
/// moment while the new one starts; WittyPlay asks only when the connection needs it.
fn set_bitrate(kbps: i32) {
    let dir = env("XDG_RUNTIME_DIR");
    if dir.is_empty() || !(300..=50000).contains(&kbps) {
        return;
    }
    let dir = PathBuf::from(dir);
    let tmp = dir.join("kbps.tmp");
    if std::fs::write(&tmp, format!("{kbps}\n")).is_err() || std::fs::rename(&tmp, dir.join("kbps")).is_err() {
        return;
    }
    signal_encoder(&dir);
}

/// Asks the running encoder to stop, so the loop that started it starts it again.
#[cfg(unix)]
fn signal_encoder(dir: &std::path::Path) {
    let Ok(b) = std::fs::read_to_string(dir.join("encoder.pid")) else { return };
    if let Ok(pid) = b.trim().parse::<i32>()
        && pid > 1
        && let Some(pid) = rustix::process::Pid::from_raw(pid)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
}

/// The sandboxes this serves are Linux, so there is no encoder to signal elsewhere.
#[cfg(not(unix))]
fn signal_encoder(_dir: &std::path::Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The secret is gone from the process's environment once it is read, as in the Go.
    #[test]
    fn the_token_is_cleared_from_the_environment() {
        // SAFETY: this is the only test in the binary, so no other thread touches the environment.
        unsafe { std::env::set_var("WITTYPLAY_INPUT_TOKEN", "secret") };
        assert_eq!(env("WITTYPLAY_INPUT_TOKEN"), "secret");
        clear_token();
        assert!(std::env::var_os("WITTYPLAY_INPUT_TOKEN").is_none());
    }
}
