// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests of the runner's loop. They run it on in-memory pipes, with built-in engines, so they
//! need no network, no sound, no graphics card and no game.

mod control;
mod harness;
mod host;
mod input;
mod pace;
mod pipe;
mod stamp;
mod virtualpad;
