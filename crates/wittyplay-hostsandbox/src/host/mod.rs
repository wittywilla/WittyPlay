// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Runs a standalone emulator on this machine's own desktop, boxed in by the system's own sandbox, and streams it
//! the way a container's is: its window and its sound are captured, FFmpeg encodes them to H.264 and Opus and
//! sends RTP to WittyPlay's relay on loopback, and the player's input becomes key presses sent to that one
//! program.
//!
//! Each system does it its own way (`platform/`):
//!
//! - macOS: the emulator runs under `sandbox-exec` (no network, writing only to its own settings and saves),
//!   ScreenCaptureKit captures its window and its sound, and `CGEventPostToPid` sends it keys. The server needs
//!   Screen Recording and Accessibility permission, which only the Mac's owner can give, in System Settings,
//!   Privacy & Security.
//! - Windows: a job object holds it to memory and process limits and ends it with the module, and it runs at low
//!   integrity, so it can write only to its own folder. Desktop Duplication (FFmpeg's `ddagrab`) captures the
//!   screen where its window is, WASAPI's loopback the sound, and `SendInput` sends it keys while its window is in
//!   front. It needs a signed-in desktop: a service has none.
//! - Linux has bubblewrap and a virtual X display of its own (`wittyplay-local`), which is better than this, so
//!   this isn't used there. FreeBSD uses that crate too, without bubblewrap.
//!
//! It's a [`wittyplay_docker::Runtime`], so the lifecycle, limits and session code are the ones containers use. A
//! spec for it is built with [`wittyplay_docker::Request::host`] set: the paths a container would see (`/game`,
//! `/saves`, `/bios`, `/opt/emulator`) are turned back into this machine's own here.

mod encoder;
mod game;
mod plan;
mod platform;
mod runtime;

pub use encoder::{encoder_args, encoders};
pub use plan::{Plan, plan_for};
#[cfg(target_os = "macos")]
pub use platform::profile;
pub use runtime::{Host, PERM_ACCESSIBILITY, PERM_SCREEN_RECORDING, Permission};

#[cfg(test)]
mod tests;

#[cfg(all(test, target_os = "macos"))]
mod profile_tests;
