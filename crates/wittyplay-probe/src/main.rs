// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Command wittyplay-probe measures and inspects game streaming. `docs/GAMING.md` explains how to
//! use it.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match wittyplay_probe::run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        // Asked for what a command takes: that's an answer, not a failure.
        Err(e) if e.starts_with("Usage of ") => {
            println!("{e}");
            ExitCode::SUCCESS
        }
        Err(e) if args.is_empty() || e.contains("Usage of ") => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("wittyplay-probe: {e}");
            ExitCode::FAILURE
        }
    }
}
