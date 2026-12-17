// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the host needs from something that runs a game: a libretro core in production, a small
//! built-in core in tests.
//!
//! The Go package used interface assertions for the optional abilities (discs, options, cheats and
//! so on). Here the same abilities are optional methods on [`Engine`] that return `None` by
//! default, so a host asks `engine.options()` and gets the ability or nothing.

use std::time::Duration;

/// Pixel format `0RGB1555`, numbered as libretro numbers it.
pub const FORMAT_0RGB1555: i32 = 0;
/// Pixel format `XRGB8888`.
pub const FORMAT_XRGB8888: i32 = 1;
/// Pixel format `RGB565`.
pub const FORMAT_RGB565: i32 = 2;
/// A frame converted on the graphics card for the encoder: a plane of luma, a byte a pixel, then a
/// plane of chroma at half the size each way, U and V interleaved; BT.709, limited range. Its width
/// is a multiple of 4 and its height is even; its rows are packed. Libretro doesn't have it.
pub const FORMAT_NV12: i32 = 3;

/// Bytes per pixel for a pixel format; for NV12, of its luma plane.
pub fn bytes_per_pixel(format: i32) -> usize {
    match format {
        FORMAT_XRGB8888 => 4,
        FORMAT_NV12 => 1,
        _ => 2,
    }
}

/// How many bytes a packed frame of this format and size takes.
pub fn frame_size(format: i32, width: usize, height: usize) -> usize {
    if format == FORMAT_NV12 {
        return width * height + width * (height / 2);
    }
    width * height * bytes_per_pixel(format)
}

/// Whether a frame of this format can have this size.
pub fn valid_size(format: i32, width: usize, height: usize) -> bool {
    if format == FORMAT_NV12 {
        return width.is_multiple_of(4) && height.is_multiple_of(2);
    }
    true
}

/// How many players the protocol carries input for.
pub const MAX_PORTS: usize = 8;

/// RetroPad button B, as a bit number in [`PadState::buttons`].
pub const BUTTON_B: u32 = 0;
/// RetroPad button Y.
pub const BUTTON_Y: u32 = 1;
/// RetroPad Select.
pub const BUTTON_SELECT: u32 = 2;
/// RetroPad Start.
pub const BUTTON_START: u32 = 3;
/// RetroPad D-pad up.
pub const BUTTON_UP: u32 = 4;
/// RetroPad D-pad down.
pub const BUTTON_DOWN: u32 = 5;
/// RetroPad D-pad left.
pub const BUTTON_LEFT: u32 = 6;
/// RetroPad D-pad right.
pub const BUTTON_RIGHT: u32 = 7;
/// RetroPad button A.
pub const BUTTON_A: u32 = 8;
/// RetroPad button X.
pub const BUTTON_X: u32 = 9;
/// RetroPad left shoulder.
pub const BUTTON_L: u32 = 10;
/// RetroPad right shoulder.
pub const BUTTON_R: u32 = 11;
/// RetroPad left trigger button.
pub const BUTTON_L2: u32 = 12;
/// RetroPad right trigger button.
pub const BUTTON_R2: u32 = 13;
/// RetroPad left stick click.
pub const BUTTON_L3: u32 = 14;
/// RetroPad right stick click.
pub const BUTTON_R3: u32 = 15;

/// One player's input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PadState {
    /// Bit set of `BUTTON_*`.
    pub buttons: u16,
    /// Left stick X.
    pub lx: i16,
    /// Left stick Y.
    pub ly: i16,
    /// Right stick X.
    pub rx: i16,
    /// Right stick Y.
    pub ry: i16,
    /// How far the left analog trigger is held; 0 when only its button is known.
    pub l2: u8,
    /// How far the right analog trigger is held; 0 when only its button is known.
    pub r2: u8,
}

/// A touch screen or mouse. X and Y run from -32767 to 32767 across the picture, as libretro
/// counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PointerState {
    /// Horizontal position.
    pub x: i16,
    /// Vertical position.
    pub y: i16,
    /// Whether it is pressed.
    pub pressed: bool,
}

/// One player's motion: accelerometer in metres a second squared, gyroscope in radians a second,
/// X, Y and Z, as libretro's cores take them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MotionState {
    /// Accelerometer.
    pub accel: [f32; 3],
    /// Gyroscope.
    pub gyro: [f32; 3],
}

/// A video callback: data, width, height, stride, format.
pub type VideoFn = Box<dyn FnMut(&[u8], i32, i32, i32, i32)>;

/// What an engine says about its output.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AvInfo {
    /// Base picture width.
    pub base_width: i32,
    /// Base picture height.
    pub base_height: i32,
    /// Largest picture width.
    pub max_width: i32,
    /// Largest picture height.
    pub max_height: i32,
    /// Display aspect ratio.
    pub aspect: f64,
    /// Frames a second.
    pub fps: f64,
    /// Audio sample rate.
    pub sample_rate: f64,
}

/// Receivers for what an engine produces. All are called on the thread running
/// [`Engine::run`], and slices are only valid during the call. Any may be `None`.
#[derive(Default)]
#[allow(clippy::type_complexity)]
pub struct Handlers {
    /// A frame: data, width, height, stride, format.
    pub video: Option<VideoFn>,
    /// [`Handlers::video`] for a frame whose first row in memory is the bottom of the picture, as
    /// OpenGL reads them.
    pub video_flipped: Option<VideoFn>,
    /// [`Handlers::video`] for a frame the engine has already decided someone will see: one from a
    /// graphics card, which can arrive after the next frame has begun. `None` means `video`.
    pub video_ready: Option<VideoFn>,
    /// The previous frame again.
    pub dupe: Option<Box<dyn FnMut()>>,
    /// Stereo interleaved samples.
    pub audio: Option<Box<dyn FnMut(&[i16])>>,
    /// Input, once a frame.
    pub input: Option<Box<dyn FnMut() -> [PadState; MAX_PORTS]>>,
    /// Pointer, once a frame.
    pub pointer: Option<Box<dyn FnMut() -> PointerState>>,
    /// Every finger on a touch screen, once a frame; the first is the pointer's.
    pub touches: Option<Box<dyn FnMut() -> Vec<PointerState>>>,
    /// Says the engine can read motion at all.
    pub motion_offered: Option<Box<dyn FnMut()>>,
    /// The game wants motion from this player now, or no longer: port, accel, gyro, how often.
    pub motion_wanted: Option<Box<dyn FnMut(i32, bool, bool, i32)>>,
    /// A player's motion.
    pub motion: Option<Box<dyn FnMut(i32) -> MotionState>>,
    /// A light the game turns on or off, or to a brightness: index, state.
    pub led: Option<Box<dyn FnMut(i32, i32)>>,
    /// Rumble: port, effect, strength.
    pub rumble: Option<Box<dyn FnMut(i32, i32, i32)>>,
    /// A message for the player.
    pub message: Option<Box<dyn FnMut(&str)>>,
    /// A log line: level, text.
    pub log: Option<Box<dyn FnMut(i32, &str)>>,
    /// The picture geometry changed: width, height, aspect.
    pub geometry: Option<Box<dyn FnMut(i32, i32, f64)>>,
    /// The picture rotation, in quarter turns.
    pub rotation: Option<Box<dyn FnMut(i32)>>,
    /// The output description changed.
    pub av_info: Option<Box<dyn FnMut(AvInfo)>>,
    /// The game shut itself down.
    pub shutdown: Option<Box<dyn FnMut()>>,
    /// Everything a core says and is refused; only set when testing.
    pub trace: Option<Box<dyn FnMut(&str)>>,
}

/// An engine's description of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// Name.
    pub name: String,
    /// Version.
    pub version: String,
    /// File extensions it loads.
    pub extensions: Vec<String>,
    /// It needs a path, not the bytes.
    pub need_full_path: bool,
    /// It wants an archive left packed.
    pub block_extract: bool,
}

/// A kind of controller a game can have plugged in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceType {
    /// Libretro device id.
    pub id: u32,
    /// Its name.
    pub name: String,
}

/// What can be plugged into one player's port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortDevices {
    /// The port.
    pub port: i32,
    /// The kinds on offer.
    pub types: Vec<DeviceType>,
    /// The id plugged in now.
    pub current: u32,
}

/// One setting an engine offers. The first choice is its default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineOption {
    /// Key.
    pub key: String,
    /// Label.
    pub label: String,
    /// A longer description.
    pub info: String,
    /// The heading it belongs under.
    pub category: String,
    /// Allowed values.
    pub choices: Vec<String>,
    /// The name of each choice, when the core gives them.
    pub labels: Vec<String>,
    /// Default value.
    pub default: String,
    /// Current value.
    pub value: String,
    /// The core says it doesn't apply just now.
    pub hidden: bool,
}

/// What a test-load finds out beyond [`SystemInfo`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeDetails {
    /// It can run with no game.
    pub no_game: bool,
    /// It already asked for a graphics card.
    pub hw_render: bool,
    /// How many options it offered.
    pub options: i32,
}

/// An engine that can change discs: the game may ask for the next one, and the player has to be
/// able to put it in.
pub trait Discs {
    /// The disc in the drive (from 0) and how many there are.
    fn disc(&self) -> (i32, i32);
    /// Put in another disc; false if it can't.
    fn change_disc(&mut self, index: i32) -> bool;
}

/// An engine that offers a choice of controller for its ports.
pub trait Devices {
    /// What each port takes.
    fn controller_ports(&self) -> Vec<PortDevices>;
    /// Plug a kind of controller into a port.
    fn set_device(&mut self, port: i32, id: u32);
}

/// An engine with settings of its own.
pub trait Options {
    /// Every option on offer.
    fn options(&self) -> Vec<EngineOption>;
    /// Change one; refuses (false) a key or a value the engine didn't offer.
    fn set_option(&mut self, key: &str, value: &str) -> bool;
    /// Whether the options changed on their own since last asked, for an engine whose can.
    fn options_changed(&mut self) -> bool {
        false
    }
}

/// An engine that takes cheat codes.
pub trait Cheats {
    /// Remove every code.
    fn cheat_reset(&mut self);
    /// Set one code.
    fn cheat_set(&mut self, index: i32, enabled: bool, code: &str);
}

/// Tells an engine what's wanted from the next frame, so one which can skip drawing or mixing
/// saves the work.
pub trait Output {
    /// Video wanted, audio wanted, fast forwarding.
    fn set_output(&mut self, video: bool, audio: bool, fast_forward: bool);
}

/// An engine whose pictures can still be on their way when `run` returns: drawn on a graphics
/// card and read back from it.
pub trait FrameFinisher {
    /// Hands over what has arrived within `wait` and says whether anything is still to come.
    /// Called when there's time to spare.
    fn finish_frame(&mut self, wait: Duration) -> bool;
}

/// An engine that can save a state into a buffer it's given, for taking one every frame without
/// making garbage.
pub trait StateInto {
    /// Save into `buf`, reusing it; `None` when it can't.
    fn save_state_into(&mut self, buf: Vec<u8>) -> Option<Vec<u8>>;
}

/// An engine that noticed more while loading than [`SystemInfo`] says.
pub trait Prober {
    /// What the load found out.
    fn probe_details(&self) -> ProbeDetails;
}

/// Why a game didn't load.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct EngineError(pub String);

/// Runs one game. Every method is called from one locked OS thread.
pub trait Engine {
    /// What the engine is.
    fn system_info(&self) -> SystemInfo;
    /// Load a game.
    fn load_game(&mut self, path: &str) -> Result<AvInfo, EngineError>;
    /// Run one frame.
    fn run(&mut self);
    /// Reset the game.
    fn reset(&mut self);
    /// Save a state; empty when the core has none.
    fn save_state(&mut self) -> Vec<u8>;
    /// Restore a state.
    fn load_state(&mut self, b: &[u8]) -> bool;
    /// The engine's own memory; `None` when the game has none.
    fn save_ram(&mut self) -> Option<Vec<u8>>;
    /// Puts a battery save into the game's memory, as many bytes as fit; false when the engine
    /// can't take one, or the game has none. An engine that can't never has a save given back to it.
    fn load_save_ram(&mut self, _b: &[u8]) -> bool {
        false
    }
    /// Release everything.
    fn close(&mut self);

    /// Disc changing, if the engine has it.
    fn discs(&mut self) -> Option<&mut dyn Discs> {
        None
    }
    /// Controller choice, if the engine has it.
    fn devices(&mut self) -> Option<&mut dyn Devices> {
        None
    }
    /// Settings, if the engine has them.
    fn options(&mut self) -> Option<&mut dyn Options> {
        None
    }
    /// Cheats, if the engine takes them.
    fn cheats(&mut self) -> Option<&mut dyn Cheats> {
        None
    }
    /// Output control, if the engine has it.
    fn output(&mut self) -> Option<&mut dyn Output> {
        None
    }
    /// Late frames, if the engine has them.
    fn frame_finisher(&mut self) -> Option<&mut dyn FrameFinisher> {
        None
    }
    /// Allocation-free state saving, if the engine has it.
    fn state_into(&mut self) -> Option<&mut dyn StateInto> {
        None
    }
    /// Probe details, if the engine has them.
    fn prober(&mut self) -> Option<&mut dyn Prober> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_sizes() {
        assert_eq!(frame_size(FORMAT_XRGB8888, 2, 2), 16);
        assert_eq!(frame_size(FORMAT_RGB565, 2, 2), 8);
        assert_eq!(frame_size(FORMAT_0RGB1555, 3, 1), 6);
        assert_eq!(frame_size(FORMAT_NV12, 8, 4), 48);
        assert_eq!(bytes_per_pixel(FORMAT_NV12), 1);
    }

    #[test]
    fn nv12_sizes() {
        assert!(valid_size(FORMAT_NV12, 8, 4));
        assert!(!valid_size(FORMAT_NV12, 6, 4));
        assert!(!valid_size(FORMAT_NV12, 8, 3));
        assert!(valid_size(FORMAT_RGB565, 7, 3));
    }

    #[test]
    fn button_bits_follow_retropad() {
        assert_eq!(BUTTON_B, 0);
        assert_eq!(BUTTON_A, 8);
        assert_eq!(BUTTON_R3, 15);
        assert_eq!(MAX_PORTS, 8);
    }
}
