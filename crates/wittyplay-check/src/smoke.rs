// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The check for a core with no game to try.

use std::time::{Duration, Instant};

use wittyplay_ipc as ipc;

use crate::check::{Job, Work};
use crate::config::Config;
use crate::proc;
use crate::result::*;

/// Runs the core in the sandboxed runner on a small file of junk: that opens the library, runs
/// `retro_init` and makes the core say what it thinks of the file. A core that refuses it cleanly,
/// or takes it, has passed. A crash or a failure to open has not.
pub(crate) fn smoke_check(c: &Config, j: &Job) -> CheckResult {
    let began = Instant::now();
    let mut r =
        CheckResult { console: j.console.id.clone(), core: j.core.id.clone(), outcome: OUTCOME_OK.into(), ..CheckResult::default() };
    smoke(c, j, &mut r);
    r.seconds = began.elapsed().as_secs_f64();
    r
}

fn smoke(c: &Config, j: &Job, r: &mut CheckResult) {
    let work = match Work::new(&c.out, "smoke-") {
        Ok(w) => w,
        Err(e) => return r.tool_error(e),
    };
    let ext = j.console.extensions.first().map_or(".bin", |e| e.as_str());
    let junk = work.path().join(format!("junk{ext}"));
    if let Err(e) = std::fs::write(&junk, vec![0u8; 64 << 10]) {
        return r.tool_error(e);
    }
    let save_dir = work.path().join("save");
    let p = match proc::start(c, &save_dir, &j.core.id) {
        Ok(p) => p,
        Err(e) => return r.tool_error(e),
    };
    let load = ipc::Load {
        core: j.core.path.clone(),
        rom: junk.to_string_lossy().into_owned(),
        system: c.system_dir.to_string_lossy().into_owned(),
        save: save_dir.to_string_lossy().into_owned(),
        ..ipc::Load::default()
    };
    let _ = p.send(ipc::CMD_LOAD, &[&serde_json::to_vec(&load).unwrap_or_default()]);
    match p.wait_ready(c.load_timeout) {
        Some(Ok(())) => {
            // It took the junk; ask it to leave.
            let _ = p.send(ipc::CMD_QUIT, &[&[0]]);
            r.reason = "the core opened and accepted a junk file".into();
        }
        Some(Err(_)) => {}
        None => {
            r.outcome = OUTCOME_HANG.into();
            r.reason = "the core did not answer".into();
        }
    }
    if !p.wait_exit(Duration::from_secs(10)) {
        p.kill();
    }
    let reason = p.crash_reason();
    if r.outcome == OUTCOME_OK {
        if reason.contains("opening core") || reason.contains("not a libretro core") || reason.contains("API version") {
            r.outcome = OUTCOME_LOAD_FAILED.into();
            r.reason = reason;
        } else if reason.starts_with("the core crashed") || reason.starts_with("the runner panicked") {
            r.outcome = OUTCOME_CRASH.into();
            r.reason = reason;
        } else if r.reason.is_empty() {
            r.reason = format!("the core opened and refused a junk file: {reason}");
        }
    }
    p.fill(r);
}
