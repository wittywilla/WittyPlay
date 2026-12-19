// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay-check` plays real games headlessly and says what happened. It starts the real runner
//! with its sandbox on, exactly as the server does, loads each game with a real core, presses
//! buttons, and records whether the game loaded, stayed up, drew moving pictures, made sound, kept
//! up with its frame rate, and could save and restore a state, including across a restart.
//!
//! The report goes in a folder of your choosing, which must be outside the repository: it names
//! your games. Output on the terminal uses numbers only. `docs/GAMING.md` explains how to use it.

use std::process::ExitCode;

mod check;
mod config;
mod duration;
mod games;
mod install;
mod proc;
mod report;
mod result;
mod run;
mod smoke;
#[cfg(test)]
mod tests;
mod unpack;

/// Runs the tool with the arguments after the program's name, and gives its exit code.
pub fn main_with(args: &[String]) -> ExitCode {
    match config::parse(args) {
        Ok(config::Parsed::Help) => {
            print!("{}", config::USAGE);
            ExitCode::SUCCESS
        }
        Ok(config::Parsed::Run(mut c, games)) => match run::run(&mut c, &games) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("wittyplay-check: {e}");
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("{e}");
            eprint!("{}", config::USAGE);
            ExitCode::from(2)
        }
    }
}
