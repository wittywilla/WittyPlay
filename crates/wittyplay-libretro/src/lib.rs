// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The libretro loader. It runs inside the sandboxed game-runner process: it opens a libretro core
//! as a shared library, answers the core's callbacks (environment, video, audio, input, log,
//! options, devices, sensors), gives it a graphics context when it asks for one (OpenGL on Windows,
//! Linux and macOS, Vulkan where a card can make a device), and implements the traits of
//! `wittyplay-engine` so the runner can drive it.
//!
//! This crate calls C by address, as the Go it was ported from did through `purego`, so it uses
//! `unsafe` throughout; each block says why it holds. No callback from C unwinds: a panic inside an
//! `extern "C"` function aborts the process (the language guarantees it), which is the only safe
//! answer once C frames are on the stack.
//!
//! There is one core per process: the callbacks C calls have no pointer of ours to carry, so the
//! state they need is found through a global.
#![allow(unsafe_code)]

mod core;
mod devices;
mod dl;
#[cfg(any(target_os = "linux", test))]
mod elfstack;
mod error;
#[cfg(target_os = "linux")]
mod execstack;
mod ffi;
mod flags;
mod gl;
mod hw;
#[cfg(target_os = "linux")]
mod keep;
mod logformat;
mod options;
mod sensorbar;
mod thread;
mod vk;

#[cfg(test)]
mod tests_support;

pub use crate::core::{Core, Paths};
pub use crate::error::Error;
pub use crate::flags::{allow_processor_gl, fix_cores, trace_vulkan, want_nv12};
pub use crate::hw::{GpuInfo, allow_vulkan, probe_gpu};
pub use crate::thread::on_core_thread;
