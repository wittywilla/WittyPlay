// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The built `wittyplay-input-agent`, set up by its environment as an emulator's sandbox sets it up, with a
//! stand-in for `xdotool` that writes down what it was asked.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SECRET: &str = "0123456789abcdef0123456789abcdef";

/// A folder holding an `xdotool` that appends its arguments, a line at a time, to `calls`.
fn stand_in() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let tool = dir.path().join("xdotool");
    std::fs::write(&tool, format!("#!/bin/sh\necho \"$@ token=$WITTYPLAY_INPUT_TOKEN\" >> {}/calls\n", dir.path().display())).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// The agent with only these settings.
fn agent(tools: &Path, env: &[(&str, &str)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_wittyplay-input-agent"))
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "{what} never came");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Asks the agent to stop, as its sandbox does; its exit code and what it said.
fn terminate(mut c: Child) -> (Option<i32>, String) {
    assert!(Command::new("kill").args(["-TERM", &c.id().to_string()]).status().unwrap().success());
    let status = until("the agent's end", || c.try_wait().unwrap());
    let mut said = String::new();
    c.stderr.take().unwrap().read_to_string(&mut said).unwrap();
    (status.code(), said)
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn send(to: &mut impl Write, message: &[u8]) {
    to.write_all(&[u8::try_from(message.len()).unwrap()]).unwrap();
    to.write_all(message).unwrap();
}

/// Player one holding A.
fn holding_a() -> [u8; 11] {
    let mut p = [0u8; 11];
    p[1..3].copy_from_slice(&(1u16 << 8).to_le_bytes());
    p
}

/// A press in the middle of the picture.
const MIDDLE: [u8; 6] = [wittyplay_ipc::POINTER_MARK, 1, 0, 0, 0, 0];

fn calls(tools: &Path, at_least: usize) -> Vec<String> {
    until("xdotool's calls", || {
        let text = std::fs::read_to_string(tools.join("calls")).unwrap_or_default();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        (lines.len() >= at_least).then_some(lines)
    })
}

/// Over TCP: the port, the key map and the display's size come from the environment, the secret reaches no
/// tool, and a request to stop lets go of what was held and ends cleanly.
#[test]
fn it_listens_where_told_with_the_keys_and_size_given_and_stops_when_asked() {
    for (size, at) in [(Some(("800", "600")), "400 300"), (None, "640 360")] {
        let tools = stand_in();
        let port = free_port().to_string();
        let mut env = vec![("WITTYPLAY_INPUT_TOKEN", SECRET), ("WITTYPLAY_INPUT_PORT", &port), ("WITTYPLAY_KEYS", r#"[{"a":"c"}]"#)];
        if let Some((w, h)) = size {
            env.extend([("WITTYPLAY_WIDTH", w), ("WITTYPLAY_HEIGHT", h)]);
        }
        let child = agent(tools.path(), &env);
        let mut link = until("the port", || TcpStream::connect(format!("127.0.0.1:{port}")).ok());
        writeln!(link, "{SECRET}").unwrap();
        send(&mut link, &holding_a());
        send(&mut link, &MIDDLE);
        let got = calls(tools.path(), 2);
        assert_eq!(got[0], "keydown -- c token=");
        assert_eq!(got[1], format!("mousemove -- {at} mousedown 1 token="));
        let (code, said) = terminate(child);
        assert_eq!(code, Some(0), "{said}");
        assert_eq!(calls(tools.path(), 3)[2], "keyup -- c token=", "what was held is let go");
    }
}

#[test]
fn a_key_map_it_cant_read_is_said_and_its_own_is_used() {
    let tools = stand_in();
    let port = free_port().to_string();
    let child =
        agent(tools.path(), &[("WITTYPLAY_INPUT_TOKEN", SECRET), ("WITTYPLAY_INPUT_PORT", &port), ("WITTYPLAY_KEYS", "not json")]);
    let mut link = until("the port", || TcpStream::connect(format!("127.0.0.1:{port}")).ok());
    writeln!(link, "{SECRET}").unwrap();
    send(&mut link, &holding_a());
    assert_eq!(calls(tools.path(), 1)[0], "keydown -- x token=");
    let (code, said) = terminate(child);
    assert!(code == Some(0) && said.contains("the key map is unreadable"), "{code:?} {said}");
}

#[test]
fn without_a_secret_or_a_place_to_listen_it_says_what_it_needs() {
    let tools = stand_in();
    for env in [vec![], vec![("WITTYPLAY_INPUT_TOKEN", SECRET)], vec![("WITTYPLAY_INPUT_PORT", "0")]] {
        let out = agent(tools.path(), &env).wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{env:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("needs WITTYPLAY_INPUT_TOKEN and"), "{env:?}");
    }
}

/// In the local sandbox: it connects to `host.sock` in the folder given, says the secret, carries the packets
/// sent to its picture and sound ports, takes input back, and stops when asked.
#[test]
fn in_a_sandbox_with_no_network_everything_goes_through_the_hosts_socket() {
    let tools = stand_in();
    let io = tempfile::tempdir().unwrap();
    let host = UnixListener::bind(io.path().join("host.sock")).unwrap();
    let udp = || UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let (video, audio) = (udp(), udp());
    let folder = io.path().to_str().unwrap();
    let child = agent(
        tools.path(),
        &[("WITTYPLAY_INPUT_TOKEN", SECRET), ("WITTYPLAY_IO", folder), ("WITTYPLAY_RTP_VIDEO", &video), ("WITTYPLAY_RTP_AUDIO", &audio)],
    );
    host.set_nonblocking(true).unwrap();
    let c = until("the agent's connection", || host.accept().ok()).0;
    c.set_nonblocking(false).unwrap();
    c.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let mut up = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    until("the secret", || (up.read_line(&mut line).is_ok() && line.ends_with('\n')).then_some(()));
    assert_eq!(line.trim_end(), SECRET);

    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    for (port, kind) in [(&video, b'v'), (&audio, b'a')] {
        let mut got = Vec::new();
        until("the packet", || {
            // Sent again until it is carried: the port is bound a moment after the secret is said.
            sender.send_to(b"packet", format!("127.0.0.1:{port}")).unwrap();
            let mut buf = [0u8; 64];
            if let Ok(n) = up.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
            }
            let want = [&[kind, 0, 6], &b"packet"[..]].concat();
            got.windows(want.len()).any(|w| w == want).then_some(())
        });
    }

    let mut down = c;
    send(&mut down, &holding_a());
    assert_eq!(calls(tools.path(), 1)[0], "keydown -- x token=");
    let (code, said) = terminate(child);
    assert_eq!(code, Some(0), "{said}");
}
