// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The stream's messages: what a client says as it connects (the hello), what it gets back, and the
//! refusals. The same messages travel over WebRTC and over a WebSocket.

use serde::{Deserialize, Serialize};

use crate::{MAX_PLAYERS, haptics::LedState, haptics::MotionWant, net::reached_ip};

/// The version a mode says it can be reached with, in `Mode::stream`.
pub const STREAM_VERSION: i32 = 2;

/// Hello is what a client says about itself as it connects.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hello {
    /// `"hello"`, over a WebSocket.
    #[serde(rename = "type", skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// Whose device it is: the server's word, so that their seat can be changed while they play.
    #[serde(skip)]
    pub person: i64,
    /// The stream version it speaks.
    pub v: i32,
    /// The program it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub app: String,
    /// Which device it is, to tell a reconnection from another device.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// What the player calls this device.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `Some(false)`: a controller only; left out is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch: Option<bool>,
    /// The codecs it decodes, best first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub video: Vec<String>,
    /// `opus` or `pcm`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<String>,
    /// The players it drives; `None`: any nobody holds.
    pub seats: Option<Vec<i32>>,
    /// Its screen.
    pub display: Display,
    /// `auto`, `fastest`, `balanced` or `steady`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub latency: String,
    /// The most it wants sent, in kilobits a second.
    #[serde(rename = "maxKbps", skip_serializing_if = "is_zero")]
    pub max_kbps: i32,
    /// The address this device reached the server by, from the server's `X-Witty-Reached`. The
    /// module sets it from that header on every connection, so what a device sends here is replaced;
    /// [`clean_hello`] keeps it only when it's a plain IP address.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reached: String,
    /// It joined another account's game with a code. The module says so, never the device: such a device
    /// is the players it was given and no other.
    #[serde(skip)]
    pub guest: bool,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// The screen a client shows the game on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// Its refresh rate.
    #[serde(skip_serializing_if = "is_zero_f")]
    pub hz: f64,
    /// Its width in pixels.
    #[serde(skip_serializing_if = "is_zero")]
    pub width: i32,
    /// Its height in pixels.
    #[serde(skip_serializing_if = "is_zero")]
    pub height: i32,
}

fn is_zero_f(v: &f64) -> bool {
    *v == 0.0
}

impl Hello {
    /// Whether it is shown the game.
    pub fn watching(&self) -> bool {
        self.watch.unwrap_or(true)
    }

    /// Makes it the hello of someone who joined with a code, for these players and no others.
    pub fn guest_of(&mut self, seats: Vec<i32>) {
        self.seats = Some(seats);
        self.guest = true;
    }

    /// Says which of two codecs a hello lists first; "" if it lists neither.
    pub fn prefers<'a>(&self, a: &'a str, b: &'a str) -> &'a str {
        for c in &self.video {
            if c == a {
                return a;
            }
            if c == b {
                return b;
            }
        }
        ""
    }
}

/// StreamInfo is what a connection gets: in the answer, and as the first event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    /// `"stream"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The stream version.
    pub v: i32,
    /// This connection's id in seats.
    pub conn: String,
    /// `webrtc` or `websocket`.
    pub transport: String,
    /// `h264`, `vp8`, `jpeg` or "".
    pub video: String,
    /// `opus`, `pcm` or "".
    pub audio: String,
    /// The picture's width.
    pub width: i32,
    /// The picture's height.
    pub height: i32,
    /// Its shape.
    pub aspect: f64,
    /// Frames a second.
    pub fps: f64,
    /// The sound's rate.
    pub rate: i32,
    /// Quarter turns anticlockwise to draw the picture.
    pub turns: i32,
    /// How many players the game takes.
    pub ports: i32,
    /// Whether the core reads motion.
    pub motion: bool,
    /// The players whose motion it reads now.
    #[serde(rename = "motionOn")]
    pub motion_on: Vec<MotionWant>,
    /// The game's lights.
    pub leds: Vec<LedState>,
    /// The refresh rate the game runs at, or 0 for its own.
    pub pace: f64,
    /// Who holds which player.
    pub seats: Vec<Seat>,
    /// What the video starts at.
    pub kbps: i32,
    /// The server counts the device as away from home.
    pub away: bool,
}

/// Seat is one player and the device that has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    /// The player.
    pub port: i32,
    /// The connection that holds it.
    pub conn: String,
    /// The device's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// This connection holds it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub you: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Connected is the answer to a WebRTC connection: what it gets, and the SDP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Connected {
    /// What the connection gets.
    pub stream: StreamInfo,
    /// The answer.
    pub sdp: String,
}

/// StreamError is a refusal with its HTTP status and a code a client can act on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{text}")]
pub struct StreamError {
    /// The HTTP status.
    pub status: u16,
    /// What a client can act on.
    pub code: String,
    /// The words for a person.
    pub text: String,
}

/// A refusal.
pub fn stream_err(status: u16, code: &str, text: impl Into<String>) -> StreamError {
    StreamError { status, code: code.to_string(), text: text.into() }
}

/// The hello is wrong.
pub const CODE_BAD_HELLO: &str = "bad-hello";
/// There is no such game.
pub const CODE_NO_SESSION: &str = "no-session";
/// The offer is too large.
pub const CODE_TOO_LARGE: &str = "too-large";
/// No video format is shared.
pub const CODE_NO_CODEC: &str = "no-codec";
/// The server is busy.
pub const CODE_BUSY: &str = "busy";
/// The connection failed.
pub const CODE_FAILED: &str = "failed";
/// Another device holds the player.
pub const CODE_SEAT_TAKEN: &str = "seat-taken";
/// No such player.
pub const CODE_BAD_SEAT: &str = "bad-seat";
/// A message that can't be read.
pub const CODE_BAD_MSG: &str = "bad-message";

/// The game was stopped.
pub const END_STOPPED: &str = "stopped";
/// The game shut itself down.
pub const END_QUIT: &str = "quit";
/// The game crashed.
pub const END_CRASHED: &str = "crashed";
/// Nobody was playing.
pub const END_IDLE: &str = "idle";
/// Too many devices connected.
pub const END_EVICTED: &str = "evicted";

fn valid_device(d: &str) -> bool {
    !d.is_empty() && d.len() <= 64 && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// Checks a hello and keeps what can be used of it.
pub fn clean_hello(mut h: Hello) -> Result<Hello, StreamError> {
    let bad = |what: String| Err(stream_err(400, CODE_BAD_HELLO, what));
    if h.v != STREAM_VERSION {
        return bad(format!("this server speaks version {STREAM_VERSION} of the stream"));
    }
    h.app = clip(&h.app, 64);
    if !h.device.is_empty() && !valid_device(&h.device) {
        return bad("device: up to 64 letters, digits, dots, dashes or underscores".to_string());
    }
    h.name = clip(&h.name.chars().filter(|c| !c.is_control()).collect::<String>(), 40);
    h.reached = reached_ip(&h.reached);
    h.video = known(&h.video, &["h264", "hevc", "av1", "vp8", "jpeg"]);
    h.audio = known(&h.audio, &["opus", "pcm"]);
    if let Some(seats) = &h.seats {
        let mut out: Vec<i32> = Vec::new();
        for &p in seats {
            if p < 0 || p >= MAX_PLAYERS as i32 {
                return bad(format!("seats: players are 0 to {}", MAX_PLAYERS - 1));
            }
            if !out.contains(&p) {
                out.push(p);
            }
        }
        h.seats = Some(out);
    }
    if h.display.hz < 10.0 || h.display.hz > 500.0 || h.display.hz.is_nan() {
        h.display.hz = 0.0;
    }
    h.display.width = h.display.width.clamp(0, 1 << 15);
    h.display.height = h.display.height.clamp(0, 1 << 15);
    match h.latency.as_str() {
        "" | "auto" | "fastest" | "balanced" | "steady" => {}
        _ => return bad("latency: auto, fastest, balanced or steady".to_string()),
    }
    h.max_kbps = h.max_kbps.clamp(0, 1_000_000);
    Ok(h)
}

/// Keeps the first n characters.
pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Keeps the names it knows, in order, once each, and at most eight of them.
fn known(list: &[String], names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in list {
        let n = n.to_lowercase();
        if names.contains(&n.as_str()) && !out.contains(&n) && out.len() < 8 {
            out.push(n);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hello_is_cleaned() {
        let h = Hello {
            v: STREAM_VERSION,
            name: "Liv\u{7}ing".into(),
            video: vec!["H264".into(), "bogus".into(), "h264".into()],
            ..Default::default()
        };
        let h = clean_hello(h).unwrap();
        assert_eq!(h.name, "Living");
        assert_eq!(h.video, vec!["h264"]);
        assert!(clean_hello(Hello { v: 1, ..Default::default() }).is_err());
    }

    /// A hello that can't be right is refused with the bad-hello code and a 400.
    #[test]
    fn the_hello_is_checked() {
        let base = || Hello { v: 2, ..Hello::default() };
        let bad = [
            Hello { v: 1, ..base() },
            Hello { v: 3, ..base() },
            Hello { device: "has spaces".into(), ..base() },
            Hello { device: "a".repeat(65), ..base() },
            Hello { seats: Some(vec![8]), ..base() },
            Hello { seats: Some(vec![-1]), ..base() },
            Hello { latency: "soon".into(), ..base() },
        ];
        for h in bad {
            let e = clean_hello(h.clone()).expect_err(&format!("{h:?} should be refused"));
            assert!(e.code == CODE_BAD_HELLO && e.status == 400, "{h:?}: {e:?}");
        }
        let h = clean_hello(Hello {
            name: format!("Living\nroom {}", "x".repeat(60)),
            video: ["H264", "mpeg2", "h264", "vp8"].map(String::from).to_vec(),
            audio: ["aac", "opus"].map(String::from).to_vec(),
            seats: Some(vec![1, 1, 0]),
            display: Display { hz: 1000.0, ..Display::default() },
            max_kbps: -5,
            ..base()
        })
        .unwrap();
        assert!(!h.name.contains('\n') && h.name.chars().count() == 40, "name {:?}: no control characters, at most 40", h.name);
        assert_eq!((h.video.join(","), h.audio.join(",")), ("h264,vp8".to_string(), "opus".to_string()), "known codecs, once, in order");
        assert_eq!(h.seats, Some(vec![1, 0]), "each seat once");
        assert!(h.display.hz == 0.0 && h.max_kbps == 0, "a refresh rate or a limit that can't be is none: {h:?}");
        // No seats may drive any player nobody holds; an empty list is a device that drives nobody.
        assert!(clean_hello(base()).unwrap().seats.is_none(), "no seats should stay none");
        assert_eq!(
            clean_hello(Hello { seats: Some(vec![]), ..base() }).unwrap().seats,
            Some(vec![]),
            "an empty list of seats should stay a list"
        );
    }
}
