// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay-game-runner`: runs one game for WittyMediaServer. See [`wittyplay_runner::cli`].

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(wittyplay_runner::cli::main(args));
}
