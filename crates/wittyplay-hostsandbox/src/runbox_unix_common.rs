// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What every Unix does the same: the group kill, and nothing for the job or the priority.

use std::io;

use super::Job;

/// Kills the group `pid` leads, and `pid` itself in case it never led one.
pub(super) fn kill_tree(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return };
    if pid <= 1 {
        return; // 0 is our own group and 1 is init: never the target
    }
    // SAFETY: kill takes two integers; a negative pid names the group led by that process, and pid
    // is above 1, so neither call can reach every process or this program's own group.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
        libc::kill(pid, libc::SIGKILL);
    }
}

pub(super) fn lock_down(_pid: u32, _memory_mb: i64) -> (Job, Vec<io::Error>) {
    (Job::default(), Vec::new())
}

pub(super) fn games_playing(_n: usize) {}
