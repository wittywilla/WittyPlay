// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How a runner is boxed in, per system: what the server can do from outside before a core is
//! loaded. The runner then adds its own limits to itself (`wittyplay-hostsandbox`).
//!
//! A [`Wrapped`] is the program and arguments to start in place of the runner's own, with the
//! environment it gets.

use std::path::Path;

mod profile;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "macos")]
use darwin as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod other;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use other as imp;

pub use profile::{real_path, runner_profile, sbpl_string};

/// What to start in place of the runner, and with what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped {
    /// The program.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Environment to add: the one that tells the runner it has a private shared memory folder.
    pub env: Vec<(String, String)>,
    /// The runner has a mount namespace of its own for a private shared memory folder.
    pub private_shm: bool,
}

/// All a runner gets of the environment.
pub fn runner_env() -> Vec<(String, String)> {
    imp::runner_env()
}

/// Boxes a runner in, as far as the server can from outside: namespaces on Linux, a
/// `sandbox-exec` profile on a Mac, a labelled save folder on Windows.
pub fn wrap(program: &str, args: &[String], save_dir: &Path, want_private_shm: bool) -> Wrapped {
    imp::wrap(program, args, save_dir, want_private_shm)
}

/// Says what boxes a core in on this platform, for people deciding whether to allow custom cores.
pub fn sandbox_strength() -> (String, bool) {
    imp::sandbox_strength()
}

/// Extra process creation flags for a runner (Windows), or 0.
pub fn runner_flags(for_probe: bool) -> u32 {
    imp::runner_flags(for_probe)
}

/// Extra process creation flags for an encoder (above-normal priority on Windows, so a frame
/// waiting for it is not a frame late), and hiding its window.
pub fn encoder_flags() -> u32 {
    imp::encoder_flags()
}

/// Says when Windows can't run a core from where it is: a new process can't start in a folder with
/// a path of 248 characters or more, and a library can't load from a path of 260 or more. "" when
/// there is nothing to say.
pub fn path_too_long(folder: &str, file: &str) -> String {
    imp::path_too_long(folder, file)
}

/// Told how many games are playing now (Windows raises this process's priority while any is).
pub fn games_playing(n: usize) {
    imp::games_playing(n);
}
