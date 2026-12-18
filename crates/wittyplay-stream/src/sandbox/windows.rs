// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows. As in the Go server, the save folder is labelled for low integrity
//! (`wittyplay_hostsandbox::lowlabel`) and the runner then lives in a job object (a memory limit, no
//! child processes, dying with the server), made by `wittyplay_hostsandbox::lock_down` after the start.
//! The low-integrity token is the runner's own: the standard library can't start a process with a
//! given token, so the server sets `LOW_INTEGRITY_ENV` and the runner lowers its own token first
//! thing, before any core is loaded (`wittyplay_hostsandbox::apply`). If the folder can't be
//! labelled the runner keeps normal integrity, as in Go, and the job still applies.

use std::path::Path;

use super::Wrapped;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("SystemRoot".into(), std::env::var("SystemRoot").unwrap_or_default())]
}

pub(super) fn wrap(program: &str, args: &[String], save_dir: &Path, _private_shm: bool) -> Wrapped {
    let mut env = Vec::new();
    match wittyplay_hostsandbox::lowlabel::folder(save_dir) {
        Ok(()) => env.push((wittyplay_hostsandbox::LOW_INTEGRITY_ENV.to_string(), "1".to_string())),
        Err(e) => tracing::warn!("sandbox: the save folder could not be labelled, so the runner keeps normal integrity: {e}"),
    }
    Wrapped { program: program.to_string(), args: args.to_vec(), env }
}

pub(super) fn sandbox_strength() -> (String, bool) {
    ("a job object and a low-integrity token: no child processes, a memory limit, and writing only to its save folder".into(), true)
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
