// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay-emuschema`: see the library for what it does.

use std::process::ExitCode;

fn main() -> ExitCode {
    wittyplay_emuschema::cli(std::env::args().skip(1))
}
