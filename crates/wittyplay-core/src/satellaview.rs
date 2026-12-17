// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Satellaview games were broadcast to a receiver on the Super Famicom. Those dumped like
//! cartridges run on any SNES core. A `.bs` file holds only what was broadcast, so it runs from the
//! receiver's own cartridge, and only on this core.

pub use crate::consoles::SATELLAVIEW_BIOS;

/// The core Satellaview games run on.
pub const SATELLAVIEW_CORE: &str = "mesen-s";

/// Says whether a SNES file needs the receiver.
pub fn is_satellaview(path: &str) -> bool {
    path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(_, e)| e.eq_ignore_ascii_case("bs"))
}
