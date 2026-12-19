// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! FreeBSD: an emulator with a display of its own and nothing else between it and the machine.

use std::path::Path;

use wittyplay_docker::{CONTAINER_APP_RUN, CONTAINER_EMU_HOME, Error, Spec, check, clean_path};

use crate::local::TOOL_DIR;

/// The command for an emulator with a display of its own and nothing else between it and the machine: FreeBSD,
/// which has no bubblewrap, and whose jails need root. The entrypoint and the emulator see this machine's paths:
/// every container path the spec names (the game, the saves, the BIOS folder, the emulator, its home, /tmp, the
/// socket's folder) is turned into a folder of this session's own, or the real one it was mounted from.
/// FreeBSD's `limits(1)` holds it to the spec's memory. It isn't a sandbox, and the settings say so.
///
/// `display` is the X display number this session's Xvfb takes: on a machine with no namespaces it shares the
/// display numbers with every other program, so each session has its own.
pub fn args_limits_only(s: &Spec, entrypoint: &str, agent: &str, work: &str, display: i64) -> Result<Vec<String>, Error> {
    let _ = (entrypoint, agent);
    check(s)?;
    if !s.local {
        return Err(Error::msg("this spec is for Docker, not the local sandbox"));
    }
    if !Path::new(work).is_absolute() {
        return Err(Error::msg("the session's folder must be a full path"));
    }
    let join = |a: &str, b: &str| clean_path(&format!("{a}/{b}"));
    let mut paths: Vec<(String, String)> =
        vec![("/tmp".into(), join(work, "tmp")), (CONTAINER_EMU_HOME.into(), join(work, "home")), (TOOL_DIR.into(), join(work, "tools"))];
    if s.tmpfs.contains_key(CONTAINER_APP_RUN) {
        paths.push((CONTAINER_APP_RUN.into(), join(work, "app")));
    }
    for m in &s.mounts {
        paths.push((m.target.clone(), m.source.clone()));
    }
    paths.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    fn local(paths: &[(String, String)], v: &str) -> String {
        for (from, to) in paths {
            if v == from {
                return to.clone();
            }
            if let Some(rest) = v.strip_prefix(&format!("{from}/")) {
                return clean_path(&format!("{to}/{rest}"));
            }
            if let Some(i) = v.find(&format!("={from}")) {
                let end = i + 1 + from.len();
                if v.len() == end || v.as_bytes()[end] == b'/' {
                    return format!("{}{}{}", &v[..i + 1], to, &v[end..]);
                }
            }
        }
        if let Some(rest) = v.strip_prefix("unix:") {
            return format!("unix:{}", local(paths, rest));
        }
        v.to_string()
    }
    let tools = join(work, "tools");
    let mut a: Vec<String> = vec![
        "limits".into(),
        "-m".into(),
        s.memory_bytes.to_string(),
        "env".into(),
        "-i".into(),
        format!("PATH={tools}:/usr/local/bin:/usr/bin:/bin"),
    ];
    if display <= 0 {
        return Err(Error::msg("a session needs a display number of its own"));
    }
    for kv in &s.env {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v = match k {
            "DISPLAY" => format!(":{display}"),
            // The encoder hands RTP to the agent on loopback; with no network namespace of its own that's
            // everyone's loopback, so each session's ports are its own too.
            "WITTYPLAY_RTP_VIDEO" => (40000 + display * 4).to_string(),
            "WITTYPLAY_RTP_AUDIO" => (40000 + display * 4 + 2).to_string(),
            _ => v.to_string(),
        };
        a.push(format!("{k}={}", local(&paths, &v)));
    }
    a.push(join(&tools, "wittyplay-entrypoint"));
    for c in &s.cmd {
        a.push(local(&paths, c));
    }
    Ok(a)
}

/// Makes the session's folders, and puts the entrypoint and the agent where the command above looks for them.
#[cfg(unix)]
pub(crate) fn prepare_limits_only(work: &Path, entrypoint: &Path, agent: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    for d in ["tmp", "home", "tools", "app"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(work.join(d))?;
    }
    for (name, from) in [("wittyplay-entrypoint", entrypoint), ("wittyplay-input-agent", agent)] {
        let to = work.join("tools").join(name);
        let _ = std::fs::remove_file(&to);
        std::os::unix::fs::symlink(from, &to)?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn prepare_limits_only(_: &Path, _: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("the limits-only sandbox is for FreeBSD"))
}
