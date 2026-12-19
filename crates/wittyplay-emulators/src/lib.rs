// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The list of standalone emulators WittyPlay knows, and what installs one.
//!
//! A standalone emulator is a desktop program, not a libretro core: PCSX2, Dolphin, RPCS3 and the
//! like. It never runs in the module's own process or the game runner. The list is built in
//! ([`builtin`]); each download is pinned to a SHA-256 and a size, and an entry whose hash nobody
//! has checked is refused at install time. Nothing here ever downloads a BIOS, firmware, keys or
//! games.
//!
//! - [`catalog`]: the list, its checks, and the safe-address rules.
//! - [`install`]: downloads (through a [`Fetcher`] the caller gives), checks and unpacks.
//! - [`mod@unpack`]: the archive readers, which hold every archive to the same safety rules.
//! - [`manual`] and [`own`]: emulators an administrator installs themselves.
//! - [`settings`] and [`schemas`]: each emulator's settings as data, and how they're written.
//! - [`configfile`]: reading and editing each emulator's own settings file formats.

pub mod catalog;
pub mod configfile;
pub mod error;
pub mod inputmap;
pub mod install;
pub mod manual;
pub mod own;
pub mod schemas;
pub mod settings;
pub mod unpack;
pub mod util;
pub mod version;

pub use catalog::*;
pub use error::{Error, Result};
pub use install::{Cancel, FetchRequest, FetchResponse, Fetcher, Installed, Installer, Progress, check_redirect, proxy_from_env};
pub use manual::{Identified, Manual, SOURCE_MANUAL, detect, identify, identify_for};
pub use own::{MAX_OWN, OWN_PREFIX, Own, check_own, load_own, own_id, own_list, save_own, set_own};
pub use schemas::{discover, full_schema, generated_settings, generated_version, sensitive, setting_key, setting_label};
pub use settings::{
    Applied, Apply, Choice, FileEdits, FileTarget, IniEdit, IniTarget, Setting, Store, Values, check_settings, clean_values, edit_ini,
    effective, offered, plan,
};

#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod tests;
