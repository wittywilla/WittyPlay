// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Unix other than Linux: a group of its own, and the group kill.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use super::Boxed;

pub(super) use super::unix_common::{games_playing, kill_tree, lock_down};

pub(super) fn confine_child(cmd: &mut Command, _want_private_shm: bool) -> Boxed {
    // In a group of its own, so that killing it reaches any children it made.
    cmd.process_group(0);
    Boxed::default()
}

pub(super) fn spawn(mut cmd: Command) -> io::Result<Child> {
    cmd.spawn()
}

pub(super) fn namespaces_allowed() -> bool {
    false
}
