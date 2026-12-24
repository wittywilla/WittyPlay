// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes what the app is made with, and every licence: `cargo run --example credits -- <folder>`. It stops when one
//! has no licence text, so that the app is never packed without.

use witty_credits::{Collect, Credits, Policy, Why};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args_os().nth(1).ok_or("give the folder to write to")?;
    let manifest_path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").into();
    let credits = Credits::collect(&Collect { manifest_path, ..Collect::default() })?;
    let report = credits.check(&Policy::default());
    let missing: Vec<String> = report.problems.iter().filter(|p| p.why == Why::NoText).map(ToString::to_string).collect();
    if !missing.is_empty() {
        return Err(missing.join("\n").into());
    }
    credits.write(folder.as_ref())?;
    Ok(())
}
