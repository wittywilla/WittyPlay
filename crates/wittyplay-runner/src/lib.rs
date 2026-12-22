// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The program that runs one game: it reads commands on one stream, writes frames on another and
//! paces the engine at its own frame rate.
//!
//! [`host::run`] is what the stream and module crates call to play a game on a pair of pipes, with
//! an [`host::Open`] that makes the engine a load asks for. The `wittyplay-game-runner` binary
//! wraps it in a process, boxed in by `wittyplay-hostsandbox`; [`testcore::TestCore`] is the
//! built-in game tests and the probe tool play.

pub mod cli;
pub mod control;
pub mod host;
pub mod pads;
pub mod rewind;
pub mod runner;
pub mod sender;
pub mod stamp;
pub mod testcore;

pub use host::{Open, Player, RunError, frame_period, plug_in_devices, run};

#[cfg(test)]
mod tests;
