// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Linux: fresh namespaces where the system allows them (no network interfaces except a dead
//! loopback, and no sight of other processes' shared memory), started with `unshare`. The runner
//! then adds seccomp and Landlock to itself (`wittyplay-hostsandbox`).
//!
//! Namespaces need unprivileged user namespaces, which some containers and distributions refuse, so
//! availability is tried rather than assumed.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::Wrapped;

pub(super) fn runner_env() -> Vec<(String, String)> {
    vec![("PATH".into(), "/usr/bin:/bin".into()), ("HOME".into(), "/nonexistent".into())]
}

fn ids() -> Option<(u32, u32)> {
    let m = std::fs::metadata("/proc/self").ok()?;
    Some((m.uid(), m.gid()))
}

fn unshare_args(uid: u32, gid: u32, private_shm: bool) -> Vec<String> {
    let mut a = vec!["--user".to_string(), format!("--map-user={uid}"), format!("--map-group={gid}"), "--net".into(), "--ipc".into()];
    if private_shm {
        // A mount namespace of its own, and the capability to mount in it, which the runner makes
        // its private folder with and then gives up (it starts itself again without it).
        a.push("--mount".into());
        a.push("--keep-caps".into());
    }
    a.push("--".into());
    a
}

/// Tries a user namespace once, because the settings that control this differ between kernels and a
/// container's seccomp profile can refuse it regardless.
fn user_namespaces_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        let Some((uid, gid)) = ids() else { return false };
        let mut args = unshare_args(uid, gid, false);
        args.push("true".into());
        Command::new("unshare")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

pub(super) fn wrap(program: &str, args: &[String], _save_dir: &Path, private_shm: bool) -> Wrapped {
    if !user_namespaces_allowed() {
        tracing::info!("sandbox: user namespaces are unavailable here; relying on seccomp and Landlock");
        return Wrapped { program: program.to_string(), args: args.to_vec(), env: Vec::new(), private_shm: false };
    }
    let (uid, gid) = ids().unwrap_or((0, 0));
    let mut all = unshare_args(uid, gid, private_shm);
    all.push(program.to_string());
    all.extend(args.iter().cloned());
    let env = if private_shm { vec![(wittyplay_hostsandbox::PRIVATE_SHARED_MEMORY_ENV.to_string(), "1".to_string())] } else { Vec::new() };
    Wrapped { program: "unshare".into(), args: all, env, private_shm }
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
pub(super) fn games_playing(_n: usize) {}
