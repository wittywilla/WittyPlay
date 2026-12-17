// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows. The Go server gave the runner a low-integrity token and put it in a job object (a
//! memory limit, no child processes, dying with the server). Both need calls that are `unsafe`,
//! which this crate may not make, so here the runner is started hidden at normal priority with its
//! save folder labelled for low integrity (`wittyplay_hostsandbox::lowlabel`), and the runner
//! applies what it can to itself. The token and job object are a gap, recorded in
//! `docs/port/wittyplay-stream.md`.

use std::path::Path;

use super::Wrapped;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("SystemRoot".into(), std::env::var("SystemRoot").unwrap_or_default())]
}

pub(super) fn wrap(program: &str, args: &[String], save_dir: &Path, _private_shm: bool) -> Wrapped {
    if let Err(e) = wittyplay_hostsandbox::lowlabel::folder(save_dir) {
        tracing::warn!("sandbox: the save folder could not be labelled, so the runner keeps normal integrity: {e}");
    }
    Wrapped { program: program.to_string(), args: args.to_vec(), env: Vec::new(), private_shm: false }
}

pub(super) fn sandbox_strength() -> (String, bool) {
    ("a labelled save folder; the job object and low-integrity token are not applied yet".into(), false)
}

pub(super) fn runner_flags(_for_probe: bool) -> u32 {
    // It keeps normal priority. Windows has nothing like a gentle nice: below-normal gets next to
    // nothing while other programs are busy.
    CREATE_NO_WINDOW
}

pub(super) fn encoder_flags() -> u32 {
    CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS
}

pub(super) fn path_too_long(folder: &str, file: &str) -> String {
    if folder.len() < 248 && file.len() < 260 {
        return String::new();
    }
    "The server's data folder is in too deep a folder for Windows to run a core from it. Move it somewhere with a shorter path.".into()
}

pub(super) fn games_playing(_n: usize) {
    // Raising this process's priority takes an unsafe call; the module host's own priority stands.
}
