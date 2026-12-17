// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Any other system: the host sets its own resource limits and priority, and that's all it gets.

use std::path::Path;

use super::Wrapped;

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("PATH".into(), "/usr/bin:/bin".into()), ("HOME".into(), "/nonexistent".into())]
}

pub(super) fn wrap(program: &str, args: &[String], _save_dir: &Path, _private_shm: bool) -> Wrapped {
    tracing::info!("sandbox: this platform has resource limits only");
    Wrapped { program: program.to_string(), args: args.to_vec(), env: Vec::new(), private_shm: false }
}

pub(super) fn sandbox_strength() -> (String, bool) {
    ("resource limits only".into(), false)
}

pub(super) fn runner_flags(_for_probe: bool) -> u32 {
    0
}
pub(super) fn encoder_flags() -> u32 {
    0
}
pub(super) fn path_too_long(_folder: &str, _file: &str) -> String {
    String::new()
}
pub(super) fn games_playing(_n: usize) {}
