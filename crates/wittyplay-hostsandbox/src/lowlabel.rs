// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Marks a folder as writable by a low-integrity process on Windows: the one place a boxed-in game
//! runner or emulator may write. It has nothing to do on other systems.

#[cfg(windows)]
mod imp;
#[cfg(windows)]
pub use imp::folder;
