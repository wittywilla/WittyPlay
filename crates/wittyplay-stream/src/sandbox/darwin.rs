// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A Mac: `sandbox-exec`, Apple's own tool, with a profile of no network and writing only to the
//! save folder. Apple has marked the tool deprecated, but it still ships; if it is ever removed,
//! games don't start.

use std::path::Path;

use super::{Wrapped, profile};

const TOOL: &str = "/usr/bin/sandbox-exec";

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("PATH".into(), "/usr/bin:/bin".into()), ("HOME".into(), "/nonexistent".into())]
}

pub(super) fn wrap(program: &str, args: &[String], save_dir: &Path, _private_shm: bool) -> Wrapped {
    // Always through the tool: where it is missing the runner fails to start, and no core runs.
    if !Path::new(TOOL).exists() {
        tracing::error!("sandbox: sandbox-exec is missing, so games don't start on this Mac");
    }
    let prof = profile::runner_profile(&profile::real_path(program), &profile::real_path(&save_dir.to_string_lossy()));
    let mut all = vec!["-p".to_string(), prof, program.to_string()];
    all.extend(args.iter().cloned());
    Wrapped { program: TOOL.into(), args: all, env: Vec::new() }
}

pub(super) fn sandbox_strength() -> (String, bool) {
    if !Path::new(TOOL).exists() {
        return ("nothing, because sandbox-exec is missing".into(), false);
    }
    ("a sandbox-exec profile: no network, no new programs, and writing only to its save folder".into(), true)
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
