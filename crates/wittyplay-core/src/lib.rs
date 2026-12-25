// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's foundation: the console table, the settings, the controls and profiles, how cores
//! are run, and the checks on everything a person can hand the module (settings files, custom
//! consoles, cheats, BIOS files, game files). Everything else in WittyPlay builds on this.

pub mod bios;
pub mod cheats;
pub mod consoles;
pub mod controls;
pub mod corefixes;
pub mod coreoptions;
pub mod custom;
pub mod customconsoles;
pub mod encrypted;
pub mod folder;
pub mod internet;
pub mod layouts;
pub mod libdragon;
pub mod paths;
pub mod pins;
pub mod profiles;
pub mod satellaview;
pub mod settings;
pub mod terms;
pub mod threeds;
pub mod traits;
pub(crate) mod util;

pub use consoles::*;
