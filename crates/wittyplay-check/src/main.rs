// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The `wittyplay-check` program: see the library for what it does.

fn main() -> std::process::ExitCode {
    // Started again with the archive worker's argument, this program is the worker and never gets
    // further: it is how a game inside an archive is unpacked in a box of its own.
    wittyplay_archive::worker_main();
    let args: Vec<String> = std::env::args().skip(1).collect();
    wittyplay_check::main_with(&args)
}
