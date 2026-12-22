// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Turns messages into key and pointer events.

use std::collections::BTreeSet;

use wittyplay_ipc as ipc;

use crate::keys::{BUTTONS, KeyMap, MAX_PLAYERS, default_keys};

/// The largest message: a touch message with every finger.
pub const MAX_FRAME: usize = 1 + 1 + ipc::MAX_TOUCHES * ipc::TOUCH_SIZE;

/// Starts a message that isn't input: this, then a bitrate in kbit/s as two bytes, low first. Its
/// length is no pad, pointer or touch message's.
pub const CONTROL_MARK: u8 = 0xB7;
/// The size of a control message.
pub const CONTROL_SIZE: usize = 3;

const STICK_THRESHOLD: i16 = 16384;

/// What can go wrong here.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A message the agent can't use, or a setting it can't read, in words for the owner.
    #[error("{0}")]
    Message(String),
    /// An I/O failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Asks the agent to have the picture encoded at `kbps` from now on. 1 to 65535.
pub fn bitrate_message(kbps: i32) -> Vec<u8> {
    let k = kbps.clamp(1, 65535) as u16;
    vec![CONTROL_MARK, k as u8, (k >> 8) as u8]
}

/// What the agent does with input. [`crate::XDoTool`] is the real one.
pub trait Sink: Send {
    /// Presses or lets go of a key by its X name.
    fn key(&mut self, name: &str, down: bool) -> Result<(), Error>;
    /// Moves the pointer, 0..1 across the display, and says whether the button is down.
    fn pointer(&mut self, x: f64, y: f64, pressed: bool) -> Result<(), Error>;
}

/// Turns messages into [`Sink`] calls, remembering what's held so it only sends changes.
pub struct Agent {
    /// Where the events go.
    pub sink: Box<dyn Sink>,
    /// The key map; the defaults if it was never set.
    pub keys: Option<KeyMap>,
    /// Hears a request to change the encoder's bitrate, if set.
    pub bitrate: Option<Box<dyn FnMut(i32) + Send>>,
    /// Hears how the sound is to be sent, if set. It is told to stop when a connection ends.
    pub sound: Option<Box<dyn FnMut(ipc::SoundAs) + Send>>,
    held: [BTreeSet<String>; MAX_PLAYERS],
}

impl Agent {
    /// An agent with the default keys and nothing hearing bitrate requests.
    pub fn new(sink: impl Sink + 'static) -> Self {
        Self::boxed(Box::new(sink))
    }

    /// [`Agent::new`] for a sink that's already boxed.
    pub fn boxed(sink: Box<dyn Sink>) -> Self {
        Agent { sink, keys: None, bitrate: None, sound: None, held: Default::default() }
    }

    /// Sets the key map.
    pub fn with_keys(mut self, keys: KeyMap) -> Self {
        self.keys = Some(keys);
        self
    }

    /// Sets who hears bitrate requests.
    pub fn with_bitrate(mut self, f: impl FnMut(i32) + Send + 'static) -> Self {
        self.bitrate = Some(Box::new(f));
        self
    }

    /// Sets who hears how the sound is to be sent.
    pub fn with_sound(mut self, f: impl FnMut(ipc::SoundAs) + Send + 'static) -> Self {
        self.sound = Some(Box::new(f));
        self
    }

    /// Applies one message. Each of four players has keys of their own.
    pub fn handle(&mut self, p: &[u8]) -> Result<(), Error> {
        let keymap = self.keys.get_or_insert_with(default_keys).clone();
        if p.len() == CONTROL_SIZE && p[0] == CONTROL_MARK {
            if let Some(f) = self.bitrate.as_mut() {
                f(i32::from(p[1]) | i32::from(p[2]) << 8);
            }
            return Ok(());
        }
        if let Some(want) = ipc::parse_sound(p) {
            if let Some(f) = self.sound.as_mut() {
                f(want);
            }
            return Ok(());
        }
        if p.len() == ipc::POINTER_SIZE && p[0] == ipc::POINTER_MARK {
            let Some((x, y, pressed)) = ipc::parse_pointer(p) else { return Err(Error::Message("bad pointer".into())) };
            return self.sink.pointer((f64::from(x) + 32767.0) / 65534.0, (f64::from(y) + 32767.0) / 65534.0, pressed);
        }
        if !p.is_empty() && p[0] == ipc::TOUCHES_MARK {
            let Some(t) = ipc::parse_touches(p) else { return Err(Error::Message("bad touches".into())) };
            let Some(first) = t.first() else { return Ok(()) };
            return self.sink.pointer((f64::from(first.x) + 32767.0) / 65534.0, (f64::from(first.y) + 32767.0) / 65534.0, first.pressed);
        }
        let Some(input) = ipc::parse_input(p) else { return Err(Error::Message("not a message this agent knows".into())) };
        if input.port < 0 || input.port as usize >= MAX_PLAYERS {
            return Ok(());
        }
        let port = input.port as usize;
        let keys = &keymap[port];
        let mut want: BTreeSet<String> = BTreeSet::new();
        let mut press = |button: &str| {
            if let Some(k) = keys.get(button).filter(|k| !k.is_empty()) {
                want.insert(k.clone());
            }
        };
        for (bit, name) in BUTTONS.iter().enumerate().take(16) {
            if input.buttons & (1 << bit) != 0 {
                press(name);
            }
        }
        let sticks: [(i16, [&str; 2]); 4] =
            [(input.ly, ["lup", "ldown"]), (input.lx, ["lleft", "lright"]), (input.ry, ["rup", "rdown"]), (input.rx, ["rleft", "rright"])];
        for (v, names) in sticks {
            if v < -STICK_THRESHOLD {
                press(names[0]);
            }
            if v > STICK_THRESHOLD {
                press(names[1]);
            }
        }
        let mut first_error: Option<Error> = None;
        let held = &mut self.held[port];
        let let_go: Vec<String> = held.iter().filter(|k| !want.contains(*k)).cloned().collect();
        for key in let_go {
            if let Err(e) = self.sink.key(&key, false) {
                first_error.get_or_insert(e);
            }
            held.remove(&key);
        }
        for key in want {
            if !held.contains(&key) {
                if let Err(e) = self.sink.key(&key, true) {
                    first_error.get_or_insert(e);
                }
                held.insert(key);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Lets go of everything and stops the sound, when a connection ends.
    pub fn release(&mut self) {
        if let Some(f) = self.sound.as_mut() {
            f(ipc::SoundAs::Off);
        }
        for held in &mut self.held {
            for key in std::mem::take(held) {
                let _ = self.sink.key(&key, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{RecordingSink, pad};

    #[test]
    fn the_agent_sends_only_changes() {
        let s = RecordingSink::default();
        let mut a = Agent::new(s.clone());
        a.handle(&pad(0, 1 << 8 | 1 << 3, 0)).unwrap(); // A and Start
        assert_eq!(s.take(), ["Return down", "x down"]);
        a.handle(&pad(0, 1 << 8, 0)).unwrap(); // Start let go
        assert_eq!(s.take(), ["Return up"]);
        a.handle(&pad(0, 1 << 8, -30000)).unwrap(); // stick left
        assert_eq!(s.take(), ["j down"]);
        a.handle(&pad(1, 1 << 8, 0)).unwrap(); // the second player's A is a key of its own
        assert_eq!(s.take(), ["KP_3 down"]);
        a.handle(&pad(7, 0xffff, 0)).unwrap(); // there's no eighth player
        assert!(s.take().is_empty());
        a.release();
        assert_eq!(s.take(), ["KP_3 up", "j up", "x up"]);
        assert!(a.handle(&[1, 2]).is_err(), "garbage accepted");
    }

    #[test]
    fn the_agent_uses_the_map_its_given() {
        let km = crate::parse_keys(r#"[{"a":"c","b":""},{},{"start":"F13"}]"#).unwrap();
        let s = RecordingSink::default();
        let mut a = Agent::new(s.clone()).with_keys(km);
        a.handle(&pad(0, 1 << 8 | 1, 0)).unwrap(); // A and B: B has no key now
        assert_eq!(s.take(), ["c down"]);
    }

    #[test]
    fn the_bitrate_message() {
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let mut a = Agent::new(RecordingSink::default()).with_bitrate(move |k| g.lock().unwrap().push(k));
        a.handle(&bitrate_message(4200)).unwrap();
        assert_eq!(*got.lock().unwrap(), [4200]);
        // It can't be mistaken for input, and input can't be mistaken for it.
        assert!(bitrate_message(1).len() != ipc::INPUT_SIZE && bitrate_message(1).len() != ipc::POINTER_SIZE);
        let _ = a.handle(&pad(0, 0xB7, 0));
        assert_eq!(got.lock().unwrap().len(), 1, "a pad message changed the bitrate");
        assert_eq!(bitrate_message(0), [CONTROL_MARK, 1, 0]);
        assert_eq!(bitrate_message(100_000), [CONTROL_MARK, 255, 255]);
    }

    #[test]
    fn the_sound_message() {
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let mut a = Agent::new(RecordingSink::default()).with_sound(move |s| g.lock().unwrap().push(s));
        a.handle(&ipc::sound_message(ipc::SoundAs::Opus)).unwrap();
        a.handle(&ipc::sound_message(ipc::SoundAs::Pcm)).unwrap();
        assert!(a.handle(&[ipc::SOUND_MARK, 9]).is_err(), "no such way of sending it");
        a.release();
        assert_eq!(*got.lock().unwrap(), [ipc::SoundAs::Opus, ipc::SoundAs::Pcm, ipc::SoundAs::Off], "it stops with the connection");
    }

    #[test]
    fn pointers_and_touches_move_the_pointer() {
        let s = RecordingSink::default();
        let mut a = Agent::new(s.clone());
        a.handle(&[ipc::POINTER_MARK, 1, 0, 0, 0, 0]).unwrap();
        assert_eq!(s.take(), ["pointer"]);
        a.handle(&[ipc::TOUCHES_MARK, 0]).unwrap();
        assert!(s.take().is_empty(), "no fingers, no movement");
        assert!(a.handle(&[ipc::TOUCHES_MARK, 3]).is_err());
    }
}
