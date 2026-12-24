// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The libretro cores on this machine: finding them, installing the ones this server offers,
//! reading their `.info` files, and the custom cores an administrator brings.
//!
//! A core is someone else's native code, so downloads are held to one host, one list of names and
//! one file, and a build is installed only if the release's `native.json` lists it. The network and
//! the host are behind the small traits in [`fetch`], so tests use fixtures and the module plugs in
//! its own client and the host's `POST /v1/native/verify`.

pub mod binfmt;
pub mod builds;
pub mod coreinfo;
pub mod custom;
pub mod fetch;
pub mod manager;
mod util;

#[cfg(test)]
mod testutil;

pub use binfmt::{Binary, parse_binary, read_binary};
pub use builds::{Build, Builds};
pub use coreinfo::{Firmware, Info, MAX_INFO_SIZE, clean_extensions, clean_probe, clean_text, parse_info};
pub use custom::{
    CoreFileState, CustomStore, DEFAULT_LIMITS, FETCH_IDLE, Limits, PlacedFile, SOURCE_CUSTOM, Staged, avoid_table_id, check_fetch_url,
    check_file_name, hash_file, suggest_id, valid_custom_id,
};
pub use fetch::{Fetch, FetchError, FetchRequest, Fetched, NativeVerify, RedirectCheck};
pub use manager::{CHANGED_AT_SOURCE, Core, CustomList, DOWNLOAD_TIMEOUT, Manager, can_download, download_url, offered};
pub use util::{Error, Result, file_name, hex, library_ext, valid_id};
