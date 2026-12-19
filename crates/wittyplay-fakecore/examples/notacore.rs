// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A shared library that is not a libretro core: it has none of the functions a core has. For the
//! test of what a test-load says to that.
#![allow(missing_docs)]
#![allow(unsafe_code)]

#[unsafe(no_mangle)]
pub extern "C" fn something_else() -> u32 {
    7
}
