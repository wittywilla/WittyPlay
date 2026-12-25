// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The protocol between the server and a game runner process: length-prefixed messages over the
//! runner's stdin and stdout.
//!
//! A runner is `wittyplay-game-runner`, or any other program that speaks this protocol. Talking
//! over pipes is what keeps a GPL runner a separate program from the AGPL-licensed server, so this
//! crate is the whole of what they share.
//!
//! The server treats everything a runner says as hostile. A core may have been taken over by a bad
//! ROM, so every message has a size limit, read here before any memory is set aside.
//!
//! A message is a five byte header (type, then a u32
//! little-endian length) and the payload.

use std::collections::BTreeMap;
use std::io::{self, Read, Write as IoWrite};

use serde::{Deserialize, Deserializer, Serialize};
use wittyplay_engine as engine;

/// Names this protocol, as the capability "ipc" in WittyPlay's manifest. The server's streaming
/// half and a downloaded runner are compiled apart, so the server refuses a runner whose manifest
/// names any other. The messages themselves have no version to read: raise this, and the manifest
/// with it, whenever one changes or a new one is added.
pub const VERSION: &str = "1";

// Messages from the host.

/// JSON: [`Ready`].
pub const MSG_READY: u8 = 1;
/// [`VideoHeader`] + tightly packed rows.
pub const MSG_VIDEO: u8 = 2;
/// The previous frame again.
pub const MSG_DUPE: u8 = 3;
/// s16le stereo.
pub const MSG_AUDIO: u8 = 4;
/// u32 request id + save state (empty: the core has none).
pub const MSG_STATE: u8 = 5;
/// Battery save.
pub const MSG_SAVE_RAM: u8 = 6;
/// JSON: [`Event`].
pub const MSG_EVENT: u8 = 7;
/// Text, then the host exits.
pub const MSG_ERROR: u8 = 8;
/// [`FRAME_TIMING_SIZE`] bytes: when the next picture was made. Optional.
pub const MSG_TIMING: u8 = 9;
/// JSON: [`Probe`], the answer to [`CMD_PROBE`].
pub const MSG_PROBE: u8 = 20;

// Commands to the host.

/// JSON: [`Load`].
pub const CMD_LOAD: u8 = 64;
/// JSON: [`InRoom`]. The first message to a runner in a room (`-in-room`): what it could only be
/// told after the room was made.
pub const CMD_ROOM: u8 = 99;
/// Battery save to restore; sent before the first unpause.
pub const CMD_SAVE_RAM: u8 = 65;
/// A save state to restore.
pub const CMD_STATE: u8 = 66;
/// [`INPUT_SIZE`] bytes (or the longer forms).
pub const CMD_INPUT: u8 = 67;
/// u32 request id.
pub const CMD_SAVE_STATE: u8 = 68;
/// Reset the game.
pub const CMD_RESET: u8 = 69;
/// One byte: 1 paused, 0 running.
pub const CMD_PAUSE: u8 = 70;
/// One byte: 1 sends a save state first; battery save is always sent.
pub const CMD_QUIT: u8 = 71;
/// One byte: the disc to change to, from 0.
pub const CMD_DISC: u8 = 72;
/// [`POINTER_SIZE`] bytes: a touch screen or mouse.
pub const CMD_POINTER: u8 = 73;
/// [`TOUCHES_MARK`], a count, then [`TOUCH_SIZE`] bytes a finger: every finger on a touch screen.
pub const CMD_TOUCHES: u8 = 74;
/// [`MOTION_SIZE`] bytes: one player's accelerometer and gyroscope.
pub const CMD_MOTION: u8 = 75;
/// [`DEVICE_SIZE`] bytes: plug a kind of controller into a port.
pub const CMD_DEVICE: u8 = 80;
/// JSON: [`Control`]; how the game runs.
pub const CMD_CONTROL: u8 = 96;
/// JSON: [`OptionSet`]; a core option, only ever one the core offered.
pub const CMD_OPTION: u8 = 97;
/// JSON: a list of [`Cheat`]; the whole list, replacing what was there.
pub const CMD_CHEATS: u8 = 98;
/// JSON: [`Load`]. Test-loads the core, answers [`MSG_PROBE`] and exits.
pub const CMD_PROBE: u8 = 90;

// Size limits. MAX_VIDEO_FRAME is far above what a console produces (4K at four bytes a pixel),
// and MAX_BLOB holds the largest save states.

/// Largest video frame in bytes.
pub const MAX_VIDEO_FRAME: usize = 4096 * 2304 * 4;
/// Largest audio message.
pub const MAX_AUDIO: usize = 1 << 20;
/// Largest JSON message.
pub const MAX_JSON: usize = 1 << 20;
/// Largest save state or battery save.
pub const MAX_BLOB: usize = 512 << 20;
/// Largest picture width or height.
pub const MAX_DIMENSION: usize = 4096;

/// The size limit of a message type; 0 for an unknown type.
pub fn limit(t: u8) -> usize {
    match t {
        MSG_VIDEO => MAX_VIDEO_FRAME + VIDEO_HEADER_SIZE,
        MSG_AUDIO => MAX_AUDIO,
        MSG_READY | MSG_EVENT | MSG_ERROR | MSG_PROBE | CMD_LOAD | CMD_ROOM | CMD_PROBE | CMD_CONTROL | CMD_OPTION | CMD_CHEATS => MAX_JSON,
        MSG_STATE | MSG_SAVE_RAM | CMD_SAVE_RAM | CMD_STATE => MAX_BLOB,
        MSG_DUPE | CMD_SAVE_STATE | CMD_RESET | CMD_PAUSE | CMD_QUIT | CMD_DISC | CMD_POINTER | CMD_DEVICE => 16,
        CMD_INPUT => INPUT_SIZE_STAMPED,
        CMD_TOUCHES => 2 + MAX_TOUCHES * TOUCH_SIZE,
        CMD_MOTION => MOTION_SIZE,
        MSG_TIMING => FRAME_TIMING_SIZE,
        _ => 0,
    }
}

/// What can go wrong reading or parsing the protocol.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The pipe failed or ended.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// A message type nobody knows.
    #[error("ipc: unknown message type {0}")]
    UnknownType(u8),
    /// A message longer than its type allows.
    #[error("ipc: message type {0} of {1} bytes is over its limit")]
    OverLimit(u8, u32),
    /// A video message shorter than its header.
    #[error("ipc: short video message")]
    ShortVideo,
    /// A video header that can't be a real frame.
    #[error("ipc: bad video header {0:?}")]
    BadVideoHeader(VideoHeader),
    /// A video message whose size doesn't match its header.
    #[error("ipc: video frame size does not match its header")]
    VideoSizeMismatch,
}

/// Reads messages; the returned payload is valid until the next call.
pub struct Reader<R> {
    r: R,
    buf: Vec<u8>,
    big: Vec<u8>,
}

impl<R: Read> Reader<R> {
    /// Wrap a pipe.
    pub fn new(r: R) -> Self {
        Reader { r, buf: Vec::new(), big: Vec::new() }
    }

    /// Reads one message. An unknown type or an oversized message is an error, and the connection
    /// is finished then.
    pub fn read_message(&mut self) -> Result<(u8, &[u8]), Error> {
        self.big = Vec::new();
        let mut hdr = [0u8; 5];
        self.r.read_exact(&mut hdr)?;
        let t = hdr[0];
        let n = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]);
        let max = limit(t);
        if max == 0 {
            return Err(Error::UnknownType(t));
        }
        if n as usize > max {
            return Err(Error::OverLimit(t, n));
        }
        let n = n as usize;
        if n > self.buf.capacity() {
            // Blobs grow as they arrive, so a false length costs nothing.
            if n > MAX_VIDEO_FRAME + VIDEO_HEADER_SIZE {
                let mut b = Vec::new();
                (&mut self.r).take(n as u64).read_to_end(&mut b)?;
                if b.len() != n {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
                }
                self.big = b;
                return Ok((t, &self.big));
            }
            self.buf = vec![0; n];
        }
        self.buf.resize(n, 0);
        self.r.read_exact(&mut self.buf)?;
        Ok((t, &self.buf))
    }
}

/// Sends one message made of the given parts. Small messages go out in a single write.
pub fn write<W: IoWrite>(w: &mut W, t: u8, parts: &[&[u8]]) -> io::Result<()> {
    let n: usize = parts.iter().map(|p| p.len()).sum();
    let mut hdr = [0u8; 5];
    hdr[0] = t;
    hdr[1..].copy_from_slice(&(n as u32).to_le_bytes());
    if n <= 512 {
        let mut buf = Vec::with_capacity(5 + n);
        buf.extend_from_slice(&hdr);
        for p in parts {
            buf.extend_from_slice(p);
        }
        return w.write_all(&buf);
    }
    w.write_all(&hdr)?;
    for p in parts {
        w.write_all(p)?;
    }
    Ok(())
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// JSON `null` is the empty value.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// The payload of [`CMD_ROOM`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InRoom {
    /// The one folder the runner may write, as the room has it; empty for none.
    pub save: String,
}

/// What a runner needs to start a game. Core [`TEST_CORE`] is the built-in test core and any other
/// value is a shared library path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Load {
    /// The core.
    pub core: String,
    /// The game file.
    pub rom: String,
    /// The system.
    pub system: String,
    /// The save directory.
    pub save: String,
    /// Core options to start with.
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub options: BTreeMap<String, String>,
    /// Send everything the core says as log events; for the check tool.
    #[serde(skip_serializing_if = "is_default")]
    pub trace: bool,
    /// Names the controller to plug in, by words in its name, best first.
    #[serde(rename = "preferDevices", skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub prefer_devices: Vec<String>,
    /// Asks only which options the core offers: the runner sends them and exits without a game.
    /// `rom` is empty then.
    #[serde(skip_serializing_if = "is_default")]
    pub probe: bool,
    /// Support files of its own, if it has any.
    #[serde(skip_serializing_if = "is_default")]
    pub assets: String,
    /// Draws each frame's number and the newest input it saw into the picture, for measuring a
    /// whole path by looking at what arrives. Only the probe tool asks for it.
    #[serde(skip_serializing_if = "is_default")]
    pub stamp: bool,
}

/// The `Load.core` value for the built-in test core.
pub const TEST_CORE: &str = "builtin:test";

/// Says a game has loaded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ready {
    /// The core's name.
    pub name: String,
    /// The core's version.
    pub version: String,
    /// Picture width.
    pub width: i32,
    /// Picture height.
    pub height: i32,
    /// Aspect ratio.
    pub aspect: f64,
    /// Frames a second.
    pub fps: f64,
    /// Audio sample rate.
    #[serde(rename = "sampleRate")]
    pub sample_rate: f64,
    /// The disc in the drive, from 0.
    #[serde(skip_serializing_if = "is_default")]
    pub disc: i32,
    /// How many discs the game has; 0 or 1 is nothing to choose.
    #[serde(skip_serializing_if = "is_default")]
    pub discs: i32,
    /// The graphics card, for a game drawn on one.
    #[serde(skip_serializing_if = "is_default")]
    pub renderer: String,
    /// The kinds of controller this core offers, when it offers a choice.
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub devices: Vec<PortDevices>,
}

/// Lists what can be plugged into one port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortDevices {
    /// The port.
    pub port: i32,
    /// The kinds on offer.
    #[serde(deserialize_with = "null_default")]
    pub types: Vec<DeviceType>,
    /// The device id plugged in now.
    pub current: u32,
}

/// One kind of controller.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceType {
    /// Libretro device id.
    pub id: u32,
    /// Its name.
    pub name: String,
}

/// Something a player should be told about. `type` is one of: rumble, message, geometry, rotation,
/// log, shutdown, avinfo, options, stats, statefail, frame, trace, disc.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    /// The kind of event.
    #[serde(rename = "type")]
    pub kind: String,
    /// Player port.
    #[serde(skip_serializing_if = "is_default")]
    pub port: i32,
    /// Rumble effect.
    #[serde(skip_serializing_if = "is_default")]
    pub effect: i32,
    /// Rumble strength.
    #[serde(skip_serializing_if = "is_default")]
    pub strength: i32,
    /// Message or log text.
    #[serde(skip_serializing_if = "is_default")]
    pub text: String,
    /// Log level.
    #[serde(skip_serializing_if = "is_default")]
    pub level: i32,
    /// Picture width.
    #[serde(skip_serializing_if = "is_default")]
    pub width: i32,
    /// Picture height.
    #[serde(skip_serializing_if = "is_default")]
    pub height: i32,
    /// Aspect ratio.
    #[serde(skip_serializing_if = "is_default")]
    pub aspect: f64,
    /// Quarter turns.
    #[serde(skip_serializing_if = "is_default")]
    pub turns: i32,
    /// Frames a second.
    #[serde(skip_serializing_if = "is_default")]
    pub fps: f64,
    /// Sample rate.
    #[serde(skip_serializing_if = "is_default")]
    pub rate: f64,
    /// Index (disc, light).
    #[serde(skip_serializing_if = "is_default")]
    pub index: i32,
    /// Count (discs).
    #[serde(skip_serializing_if = "is_default")]
    pub count: i32,
    /// For "motion": the game wants this player's accelerometer now.
    #[serde(skip_serializing_if = "is_default")]
    pub accel: bool,
    /// For "motion": the game wants this player's gyroscope now.
    #[serde(skip_serializing_if = "is_default")]
    pub gyro: bool,
    /// For "motion": how often.
    #[serde(skip_serializing_if = "is_default")]
    pub hz: i32,
    /// For "motion": the core can read motion at all.
    #[serde(skip_serializing_if = "is_default")]
    pub offered: bool,
    /// For "led": the light's state.
    #[serde(skip_serializing_if = "is_default")]
    pub state: i32,
    /// Every option the core offers, for "options".
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub options: Vec<CoreOption>,
    /// Comes once a second while a game runs, for "stats".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<RunStats>,
}

/// One setting a core offers. The first choice is the core's default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreOption {
    /// Key.
    pub key: String,
    /// Label.
    pub label: String,
    /// A longer description.
    #[serde(skip_serializing_if = "is_default")]
    pub info: String,
    /// The heading it belongs under.
    #[serde(skip_serializing_if = "is_default")]
    pub category: String,
    /// Allowed values.
    #[serde(deserialize_with = "null_default")]
    pub choices: Vec<String>,
    /// The name of each choice, when it has one.
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub labels: Vec<String>,
    /// Default value.
    #[serde(skip_serializing_if = "is_default")]
    pub default: String,
    /// Current value.
    pub value: String,
    /// The core says it doesn't apply just now.
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,
}

/// Changes one option. A runner ignores a key the core didn't offer or a value it didn't list, so
/// this can't reach anything else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OptionSet {
    /// Key.
    pub key: String,
    /// Value.
    pub value: String,
}

/// One code as a core's cheat interface takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cheat {
    /// The code.
    pub code: String,
    /// Whether it is on.
    pub enabled: bool,
}

/// Changes how a game runs. Only what is present changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Control {
    /// 1 is normal; [`SPEED_MIN`] to [`SPEED_MAX`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// [`FRAME_SKIP_AUTO`], 0 for none, or how many to skip after each shown.
    #[serde(rename = "frameSkip", skip_serializing_if = "Option::is_none")]
    pub frame_skip: Option<i32>,
    /// Memory rewind may use; 0 turns it off.
    #[serde(rename = "rewindBytes", skip_serializing_if = "Option::is_none")]
    pub rewind_bytes: Option<i64>,
    /// How far back to keep.
    #[serde(rename = "rewindSeconds", skip_serializing_if = "Option::is_none")]
    pub rewind_seconds: Option<i32>,
    /// Going backwards now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rewinding: Option<bool>,
    /// Frames; 0 to [`RUN_AHEAD_MAX`].
    #[serde(rename = "runAhead", skip_serializing_if = "Option::is_none")]
    pub run_ahead: Option<i32>,
    /// Frames to run while paused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<i32>,
    /// Early input lets a new press start the next frame straight away, rather than waiting for its
    /// turn. It's on unless this says otherwise.
    #[serde(rename = "noEarlyInput", skip_serializing_if = "Option::is_none")]
    pub no_early_input: Option<bool>,
    /// Run-ahead wasn't anyone's choice, so turning itself off isn't worth a message.
    #[serde(rename = "quietAhead", skip_serializing_if = "Option::is_none")]
    pub quiet_ahead: Option<bool>,
    /// Moves when frames start, once, by this many milliseconds, to land them just before a
    /// viewer's display wants them. Later is positive.
    #[serde(rename = "shiftMs", skip_serializing_if = "Option::is_none")]
    pub shift_ms: Option<f64>,
    /// The refresh rate of the screen the game is shown on. When it's within
    /// [`DISPLAY_PACE_LIMIT`] of the game's own rate, frames come at the screen's rate instead, so
    /// that none is dropped or shown twice. 0 goes back to the game's own.
    #[serde(rename = "displayHz", skip_serializing_if = "Option::is_none")]
    pub display_hz: Option<f64>,
}

/// How far a screen's rate may be from a game's for the game to keep to the screen: 1% changes the
/// pitch of its sound by less than anyone hears.
pub const DISPLAY_PACE_LIMIT: f64 = 0.01;

/// The highest save slot a person has.
pub const MAX_STATE_SLOT: i32 = 99;
/// What was running before the last load.
pub const SLOT_UNDO: i32 = 100;
/// The automatic save that starting over would have replaced.
pub const SLOT_PREV_AUTO: i32 = 101;
/// The oldest of the automatic saves kept from starting over: each new one moves the others up to here.
pub const SLOT_PREV_AUTO_LAST: i32 = 105;

/// Longest option key.
pub const MAX_OPTION_KEY: usize = 128;
/// Longest option value.
pub const MAX_OPTION_VALUE: usize = 128;

/// Slowest speed a runner takes.
pub const SPEED_MIN: f64 = 0.1;
/// Fastest speed a runner takes.
pub const SPEED_MAX: f64 = 16.0;
/// Frame skip chosen by the runner.
pub const FRAME_SKIP_AUTO: i32 = -1;
/// Most frames to skip.
pub const FRAME_SKIP_MAX: i32 = 8;
/// Most run-ahead frames.
pub const RUN_AHEAD_MAX: i32 = 3;
/// From a setting: whatever suits this core. A runner is never sent it.
pub const RUN_AHEAD_AUTO: i32 = -1;
/// Most memory rewind may use.
pub const REWIND_BYTES_MAX: i64 = 512 << 20;
/// Most frames to advance while paused.
pub const ADVANCE_MAX: i32 = 60;

/// What a runner did over the last second.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunStats {
    /// Frames the game ran.
    pub ran: i32,
    /// Of those, how many were sent.
    pub shown: i32,
    /// Left out to keep up or on request.
    pub skipped: i32,
    /// Memory rewind holds.
    #[serde(rename = "rewindBytes", skip_serializing_if = "is_default")]
    pub rewind_bytes: i64,
    /// Steps back it holds.
    #[serde(rename = "rewindFrames", skip_serializing_if = "is_default")]
    pub rewind_frames: i32,
}

/// Starts a [`MSG_VIDEO`] payload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoHeader {
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
    /// Pixel format, one of the engine's `FORMAT_*`.
    pub format: i32,
}

/// The encoded size of a [`VideoHeader`].
pub const VIDEO_HEADER_SIZE: usize = 5;

impl VideoHeader {
    /// Adds the header to `b`.
    pub fn append(&self, mut b: Vec<u8>) -> Vec<u8> {
        b.extend_from_slice(&(self.width as u16).to_le_bytes());
        b.extend_from_slice(&(self.height as u16).to_le_bytes());
        b.push(self.format as u8);
        b
    }
}

/// Checks a [`MSG_VIDEO`] payload: the sizes must add up exactly, so what goes on to the encoder is
/// always a whole frame of the size it was told to expect.
pub fn parse_video(p: &[u8]) -> Result<(VideoHeader, &[u8]), Error> {
    if p.len() < VIDEO_HEADER_SIZE {
        return Err(Error::ShortVideo);
    }
    let h = VideoHeader {
        width: u16::from_le_bytes([p[0], p[1]]) as i32,
        height: u16::from_le_bytes([p[2], p[3]]) as i32,
        format: p[4] as i32,
    };
    if h.width == 0
        || h.height == 0
        || h.width as usize > MAX_DIMENSION
        || h.height as usize > MAX_DIMENSION
        || h.format > engine::FORMAT_NV12
        || !engine::valid_size(h.format, h.width as usize, h.height as usize)
    {
        return Err(Error::BadVideoHeader(h));
    }
    if p.len() - VIDEO_HEADER_SIZE != engine::frame_size(h.format, h.width as usize, h.height as usize) {
        return Err(Error::VideoSizeMismatch);
    }
    Ok((h, &p[VIDEO_HEADER_SIZE..]))
}

/// Says when a picture was made, as Unix nanoseconds on the machine's clock. A runner sends it just
/// before the picture it describes. It's for measuring and nothing else, so a runner may leave it
/// out, and nothing depends on a value being sensible.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameTiming {
    /// Counts frames from the start of the game.
    pub seq: u32,
    /// The newest numbered input this frame could have seen.
    pub input_seq: u32,
    /// When that input reached the runner.
    pub input_at: i64,
    /// When the core began this frame.
    pub run_start: i64,
    /// When the picture was ready.
    pub run_end: i64,
}

/// The encoded size of a [`FrameTiming`].
pub const FRAME_TIMING_SIZE: usize = 32;

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(p[i..i + 4].try_into().expect("four bytes"))
}
fn u64_at(p: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(p[i..i + 8].try_into().expect("eight bytes"))
}
fn i16_at(p: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([p[i], p[i + 1]])
}

impl FrameTiming {
    /// Adds the timing to `b`.
    pub fn append(&self, mut b: Vec<u8>) -> Vec<u8> {
        b.extend_from_slice(&self.seq.to_le_bytes());
        b.extend_from_slice(&self.input_seq.to_le_bytes());
        b.extend_from_slice(&(self.input_at as u64).to_le_bytes());
        b.extend_from_slice(&(self.run_start as u64).to_le_bytes());
        b.extend_from_slice(&(self.run_end as u64).to_le_bytes());
        b
    }
}

/// Reads a [`MSG_TIMING`] payload.
pub fn parse_frame_timing(p: &[u8]) -> Option<FrameTiming> {
    if p.len() != FRAME_TIMING_SIZE {
        return None;
    }
    Some(FrameTiming {
        seq: u32_at(p, 0),
        input_seq: u32_at(p, 4),
        input_at: u64_at(p, 8) as i64,
        run_start: u64_at(p, 16) as i64,
        run_end: u64_at(p, 24) as i64,
    })
}

/// The size of a [`CMD_INPUT`] payload: port, buttons, then the left and right sticks' X and Y. A
/// browser sends the same bytes.
pub const INPUT_SIZE: usize = 11;
/// [`INPUT_SIZE`] plus how far the L2 and R2 triggers are held, 0 to 255, for clients that can
/// tell.
pub const INPUT_SIZE_FULL: usize = 13;
/// [`INPUT_SIZE_FULL`] plus a u32 that names this state, so that the picture it first affects can
/// be found.
pub const INPUT_SIZE_STAMPED: usize = 17;

/// Reads the analog triggers of a state, which are 0 when it has none.
pub fn parse_triggers(p: &[u8]) -> (u8, u8) {
    if p.len() != INPUT_SIZE_FULL && p.len() != INPUT_SIZE_STAMPED {
        return (0, 0);
    }
    (p[11], p[12])
}

/// Reads the number of a stamped state, which is 0 when it has none.
pub fn input_stamp(p: &[u8]) -> u32 {
    if p.len() != INPUT_SIZE_STAMPED {
        return 0;
    }
    u32_at(p, 13)
}

/// The size of a [`CMD_DEVICE`] payload: port, then a u32 device type.
pub const DEVICE_SIZE: usize = 5;

/// One player's input state as [`parse_input`] reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Input {
    /// The player, 0 to 255.
    pub port: i32,
    /// Button bits.
    pub buttons: u16,
    /// Left stick X.
    pub lx: i16,
    /// Left stick Y.
    pub ly: i16,
    /// Right stick X.
    pub rx: i16,
    /// Right stick Y.
    pub ry: i16,
}

/// Reads one player's state.
pub fn parse_input(p: &[u8]) -> Option<Input> {
    if p.len() != INPUT_SIZE && p.len() != INPUT_SIZE_FULL && p.len() != INPUT_SIZE_STAMPED {
        return None;
    }
    Some(Input {
        port: p[0] as i32,
        buttons: u16::from_le_bytes([p[1], p[2]]),
        lx: i16_at(p, 3),
        ly: i16_at(p, 5),
        rx: i16_at(p, 7),
        ry: i16_at(p, 9),
    })
}

/// The size of a pointer message.
pub const POINTER_SIZE: usize = 6;
/// A pointer message's first byte, which can't begin a pad message, so a client sends both down the
/// same channel. Then come flags, X and Y. X and Y run from -32767 to 32767 across the picture, the
/// way libretro counts them.
pub const POINTER_MARK: u8 = 0xFF;

/// Marks a message of several fingers at once: this, a count up to [`MAX_TOUCHES`], then for each
/// finger an id of the client's choosing, flags (bit 0: pressed), X and Y as a pointer has them.
pub const TOUCHES_MARK: u8 = 0xFE;
/// Bytes a finger takes.
pub const TOUCH_SIZE: usize = 6;
/// Most fingers.
pub const MAX_TOUCHES: usize = 10;

/// One finger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Touch {
    /// The client's id for the finger.
    pub id: u8,
    /// Whether it is down.
    pub pressed: bool,
    /// X.
    pub x: i16,
    /// Y.
    pub y: i16,
}

/// Reads every finger on a touch screen. The list may be empty: nothing touching.
pub fn parse_touches(p: &[u8]) -> Option<Vec<Touch>> {
    if p.len() < 2 || p[0] != TOUCHES_MARK || p[1] as usize > MAX_TOUCHES || p.len() != 2 + p[1] as usize * TOUCH_SIZE {
        return None;
    }
    let mut out = Vec::with_capacity(p[1] as usize);
    for i in 0..p[1] as usize {
        let b = &p[2 + i * TOUCH_SIZE..];
        out.push(Touch { id: b[0], pressed: b[1] & 1 != 0, x: i16_at(b, 2), y: i16_at(b, 4) });
    }
    Some(out)
}

/// Starts a message that has a container's sound sent, or stopped: this, then a [`SoundAs`]. Its length is no pad,
/// pointer, touch or motion message's.
pub const SOUND_MARK: u8 = 0xB8;
/// The size of a sound message.
pub const SOUND_SIZE: usize = 2;
/// The RTP payload type of a container's sound as Opus.
pub const RTP_OPUS: u8 = 111;
/// The RTP payload type of a container's sound as samples: 16 bits, stereo, the high byte first.
pub const RTP_PCM: u8 = 112;
/// Samples a second of a container's sound.
pub const SOUND_RATE: u32 = 48_000;

/// How a container sends its sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundAs {
    /// Not at all.
    Off,
    /// As Opus.
    Opus,
    /// As plain samples, for a browser that can't decode Opus (one that reached the server without HTTPS).
    Pcm,
}

/// Asks a container for its sound.
pub fn sound_message(want: SoundAs) -> [u8; SOUND_SIZE] {
    [SOUND_MARK, want as u8]
}

/// Reads a sound message.
pub fn parse_sound(p: &[u8]) -> Option<SoundAs> {
    match p {
        [SOUND_MARK, 0] => Some(SoundAs::Off),
        [SOUND_MARK, 1] => Some(SoundAs::Opus),
        [SOUND_MARK, 2] => Some(SoundAs::Pcm),
        _ => None,
    }
}

/// Marks a motion message: this, the player, then the accelerometer's X, Y and Z in 1/4096 g and
/// the gyroscope's X, Y and Z in 1/16 of a degree a second, each an i16. Axes are a device's own,
/// held as the console's controller: X to the right, Y up, Z towards the player.
pub const MOTION_MARK: u8 = 0xE1;
/// The size of a motion message.
pub const MOTION_SIZE: usize = 14;

/// One player's motion in libretro's units.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Motion {
    /// The player.
    pub port: i32,
    /// Metres a second squared.
    pub accel: [f32; 3],
    /// Radians a second.
    pub gyro: [f32; 3],
}

/// Reads one player's motion, in the units libretro's cores take: metres a second squared and
/// radians a second, as RetroArch passes on a phone's sensors.
#[allow(clippy::approx_constant)] // the wire format's own value of pi, which both ends must agree on
pub fn parse_motion(p: &[u8]) -> Option<Motion> {
    if p.len() != MOTION_SIZE || p[0] != MOTION_MARK {
        return None;
    }
    let mut m = Motion { port: p[1] as i32, ..Motion::default() };
    let g = 9.80665_f32;
    let deg = (3.14159265_f64 / 180.0) as f32;
    for i in 0..3 {
        m.accel[i] = i16_at(p, 2 + 2 * i) as f32 / 4096.0 * g;
        m.gyro[i] = i16_at(p, 8 + 2 * i) as f32 / 16.0 * deg;
    }
    Some(m)
}

/// Reads a touch screen or mouse state: x, y, pressed.
pub fn parse_pointer(p: &[u8]) -> Option<(i16, i16, bool)> {
    if p.len() != POINTER_SIZE || p[0] != POINTER_MARK {
        return None;
    }
    Some((i16_at(p, 2), i16_at(p, 4), p[1] & 1 != 0))
}

/// What a core says about itself when test-loaded. It comes from code nobody has vouched for, so
/// the server cleans it before showing it to anyone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Probe {
    /// Name.
    pub name: String,
    /// Version.
    pub version: String,
    /// Extensions it loads.
    #[serde(deserialize_with = "null_default")]
    pub extensions: Vec<String>,
    /// It needs a path.
    #[serde(rename = "needFullPath", skip_serializing_if = "is_default")]
    pub need_full_path: bool,
    /// It wants archives left packed.
    #[serde(rename = "blockExtract", skip_serializing_if = "is_default")]
    pub block_extract: bool,
    /// It can run with no game.
    #[serde(rename = "noGame", skip_serializing_if = "is_default")]
    pub no_game: bool,
    /// It already asked for a graphics card.
    #[serde(rename = "hwRender", skip_serializing_if = "is_default")]
    pub hw_render: bool,
    /// How many settings it offered.
    #[serde(skip_serializing_if = "is_default")]
    pub options: i32,
}

#[cfg(test)]
mod tests;
