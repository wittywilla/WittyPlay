// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Linux: fresh namespaces where the system allows them (no network interfaces except a dead
//! loopback, and no sight of other processes' shared memory), a group of its own and a kill signal
//! when the server goes, as Go's `SysProcAttr` gave (`Cloneflags`, `Pdeathsig`, `Setpgid`,
//! `AmbientCaps`). They are set in the child between `fork` and `exec` by
//! `wittyplay_hostsandbox::confine_child`, which `sandbox::command` calls. The runner then adds
//! seccomp and Landlock to itself (`wittyplay-hostsandbox`).
//!
//! Namespaces need unprivileged user namespaces, which some containers and distributions refuse, so
//! availability is tried rather than assumed.

use std::path::Path;

use super::Wrapped;

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("PATH".into(), "/usr/bin:/bin".into()), ("HOME".into(), "/nonexistent".into())]
}

pub(super) fn wrap(program: &str, args: &[String], _save_dir: &Path, _private_shm: bool) -> Wrapped {
    Wrapped { program: program.to_string(), args: args.to_vec(), env: Vec::new() }
}

pub(super) fn sandbox_strength() -> (String, bool) {
    (
        "namespaces where allowed, a seccomp filter and Landlock: no network, no new programs, and writing only to its save folder".into(),
        true,
    )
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
