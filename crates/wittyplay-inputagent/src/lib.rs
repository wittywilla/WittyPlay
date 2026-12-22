// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Carries a player's input into a standalone emulator's container. WittyPlay sends the same pad,
//! pointer and touch messages a game runner gets ([`wittyplay_ipc`]) over TCP to a small agent
//! inside the container, which turns them into key and mouse events on the container's X display
//! with `xdotool`.
//!
//! Why keys and `xdotool`, not uinput: a virtual pad through `/dev/uinput` needs that device in the
//! container, which the hardening refuses, and a program that reads raw pads would see the host's
//! too. Every desktop emulator takes the keyboard, and its own settings map keys to the console's
//! buttons. Each of four players has keys of their own ([`KeyMap`]), which an administrator can
//! change; an image sets the emulator's settings to match. Analogue sticks become their directions'
//! keys past a threshold, which is enough for menus and most games and is the known limit of this
//! agent. There's no way back for rumble: a keyboard has none.
//!
//! The protocol: the client sends the session's secret and a newline, then frames of one length
//! byte and that many bytes. The agent closes a connection whose first line is wrong, and takes one
//! connection at a time.
//!
//! The host's end ([`Forwarder`], [`Host`]) and the container's end ([`serve`], [`bridge`]) are both
//! here. [`Forwarder`] is plain blocking code, since a caller sends input from wherever it is; the
//! agent's end is async on tokio.

mod agent;
mod bridge;
mod encoder;
mod forwarder;
mod keys;
mod serve;
mod xdotool;

pub use agent::{Agent, CONTROL_MARK, CONTROL_SIZE, Error, MAX_FRAME, Sink, bitrate_message};
#[cfg(unix)]
pub use bridge::{Host, bridge};
pub use bridge::{KIND_AUDIO, KIND_VIDEO, MAX_PACKET};
pub use encoder::SoundEncoder;
pub use forwarder::Forwarder;
pub use keys::{BUTTONS, KeyMap, MAX_PLAYERS, default_keys, key_name_ok, parse_keys};
pub use serve::{serve, serve_with};
pub use xdotool::XDoTool;

/// The longest line the secret may be sent in, newline included.
pub(crate) const MAX_SECRET_LINE: usize = 512;

/// Compares two byte strings without stopping at the first difference. Lengths differ: no match.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
pub(crate) mod testutil {
    //! A sink that writes down what happens to it.
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Records every event, sorted when taken.
    #[derive(Clone, Default)]
    pub struct RecordingSink(pub Arc<Mutex<Vec<String>>>);

    impl Sink for RecordingSink {
        fn key(&mut self, name: &str, down: bool) -> Result<(), Error> {
            self.0.lock().unwrap().push(format!("{name} {}", if down { "down" } else { "up" }));
            Ok(())
        }

        fn pointer(&mut self, _x: f64, _y: f64, _pressed: bool) -> Result<(), Error> {
            self.0.lock().unwrap().push("pointer".into());
            Ok(())
        }
    }

    impl RecordingSink {
        /// What happened since last time, sorted.
        pub fn take(&self) -> Vec<String> {
            let mut out = std::mem::take(&mut *self.0.lock().unwrap());
            out.sort();
            out
        }
    }

    /// A pad message for a player.
    pub fn pad(port: u8, buttons: u16, lx: i16) -> Vec<u8> {
        let mut p = vec![0u8; wittyplay_ipc::INPUT_SIZE];
        p[0] = port;
        p[1..3].copy_from_slice(&buttons.to_le_bytes());
        p[3..5].copy_from_slice(&lx.to_le_bytes());
        p
    }
}
