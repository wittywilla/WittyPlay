// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Game sessions on the server: starts a runner process, reads its raw frames, encodes them with
//! FFmpeg and sends them to viewers over WebRTC or a WebSocket.
//!
//! The way in is a [`Manager`]: [`Manager::start`] launches a game and gives a [`Session`];
//! [`Session::connect`] answers a viewer's WebRTC offer, and [`Session::serve_stream`] serves one
//! over any [`wsv2::WebSocket`]; [`Session::stop`] saves and ends it.

pub mod config;
pub mod connect;
pub mod control;
#[cfg(any(test, feature = "direct"))]
pub mod direct;
pub mod discnames;
pub mod encoder;
pub mod error;
pub mod feedback;
pub mod forgame;
pub mod frames;
pub mod gpu;
pub mod haptics;
pub mod hello;
pub mod machine;
pub mod modes;
pub mod net;
pub mod ownsystem;
pub mod probe;
pub mod ratelad;
pub mod relay;
mod relayws;
pub mod room;
pub mod rtc;
pub mod session;
pub mod sound;
pub mod stun;
pub mod timing;
pub mod viewer;
pub mod wsv2;

pub use config::{Config, CoreChoice, ItemFile, Options};
pub use error::Error;
pub use hello::{Connected, Hello, Seat, StreamError, StreamInfo};
pub use modes::{ClientKind, Mode};
pub use session::{Info, Manager, Session};

/// How many players a game takes input for: as many as a core with a multitap can have, through
/// libretro's ports: the runner's `MAX_PORTS`, which a test holds this to. The stream says how many
/// this game has.
pub const MAX_PLAYERS: usize = 8;

/// The time now in nanoseconds since 1970.
pub fn unix_nanos() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64)
}

/// Keeps the first `n` bytes of text, on a character boundary.
pub(crate) fn truncate(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod connect_tests;
#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod docker_tests;
#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod peer_kit;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod webrtc_tests;
