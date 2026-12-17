// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A [`Spec`] turned into this machine's paths and numbers.

use std::path::{Component, Path, PathBuf};

use wittyplay_docker::{
    CONTAINER_BIOS, CONTAINER_PROGRAM, CONTAINER_ROM, CONTAINER_SAVES, Error, Spec, check,
};

/// A [`Spec`] turned into this machine's paths and numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// The emulator's program.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Only what the emulator itself was given by its settings.
    pub env: Vec<String>,
    /// The person's save folder: the only place it may write.
    pub save_dir: String,
    /// The game file.
    pub rom: String,
    /// The BIOS folder, if any.
    pub bios_dir: String,
    /// The installed emulator's folder.
    pub app_dir: String,
    /// The stream's width.
    pub width: i64,
    /// The stream's height.
    pub height: i64,
    /// The stream's frame rate.
    pub fps: i64,
    /// The starting bitrate.
    pub kbps: i64,
    /// Where the encoder sends video RTP.
    pub rtp_video: i64,
    /// Where the encoder sends audio RTP.
    pub rtp_audio: i64,
    /// The encoder: empty or `x264`, or one of the system's own.
    pub encoder: String,
    /// The key map JSON.
    pub keys: String,
    /// Memory limit in MB.
    pub memory_mb: i64,
    /// Process limit.
    pub pids: i64,
    /// Processor limit.
    pub cpus: f64,
}

/// The variables Build sets for a container's entrypoint, which say how to stream rather than anything for the
/// emulator. The rest came from the emulator's settings.
fn settings_env(k: &str) -> bool {
    k.starts_with("WITTYPLAY_")
        || ["HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "DISPLAY", "PULSE_SERVER", "APPIMAGE_EXTRACT_AND_RUN", "TMPDIR"]
            .contains(&k)
}

fn from_slash(s: &str) -> String {
    if cfg!(windows) { s.replace('/', "\\") } else { s.to_string() }
}

/// Lexically cleans a path (Go's `filepath.Clean`).
pub(crate) fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() { PathBuf::from(".") } else { out }
}

fn join(to: &str, rest: &str) -> String {
    clean(&Path::new(to).join(from_slash(rest.trim_start_matches('/')))).to_string_lossy().into_owned()
}

/// Says `path` is inside `dir`.
pub(crate) fn within(dir: &str, path: &str) -> bool {
    match clean(Path::new(path)).strip_prefix(clean(Path::new(dir))) {
        Ok(rel) => rel.components().all(|c| !matches!(c, Component::ParentDir)),
        Err(_) => false,
    }
}

/// Checks a spec and turns it into this machine's terms.
pub fn plan_for(s: &Spec) -> Result<Plan, Error> {
    check(s)?;
    if !s.host {
        return Err(Error::msg("this spec isn't for an emulator on this machine"));
    }
    let mut p = Plan::default();
    // Container paths to this machine's, longest first so /game/x beats /game.
    let mut paths: Vec<(String, String)> = Vec::new();
    let rom_prefix = format!("{CONTAINER_ROM}/");
    for m in &s.mounts {
        if m.target == CONTAINER_SAVES {
            p.save_dir = m.source.clone();
        } else if m.target == CONTAINER_BIOS {
            p.bios_dir = m.source.clone();
        } else if m.target == CONTAINER_PROGRAM {
            p.app_dir = m.source.clone();
        } else if m.target.starts_with(&rom_prefix) {
            p.rom = m.source.clone();
        }
        paths.push((m.target.clone(), m.source.clone()));
    }
    if p.save_dir.is_empty() || p.rom.is_empty() {
        return Err(Error::msg("a game needs its file and a save folder"));
    }
    paths.sort_by_key(|x| std::cmp::Reverse(x.0.len()));
    let local = |arg: &str| -> String {
        for (from, to) in &paths {
            if arg == from {
                return to.clone();
            }
            if let Some(rest) = arg.strip_prefix(&format!("{from}/")) {
                return join(to, rest);
            }
            // An argument such as --config=/saves/config.
            if let Some(i) = arg.find(&format!("={from}")) {
                let end = i + 1 + from.len();
                if arg.len() == end || arg.as_bytes()[end] == b'/' {
                    return format!("{}{}", &arg[..i + 1], join(to, arg[end..].trim_start_matches('/')));
                }
            }
        }
        arg.to_string()
    };
    if s.cmd.is_empty() {
        return Err(Error::msg("an emulator on this machine needs its program: there's no image to bring one"));
    }
    p.program = local(&s.cmd[0]);
    if p.app_dir.is_empty() || !within(&p.app_dir, &p.program) {
        return Err(Error::msg("the program isn't inside the installed emulator's folder"));
    }
    p.args = s.cmd[1..].iter().map(|a| local(a)).collect();
    let num = |v: &str| v.parse::<i64>().unwrap_or(0);
    for kv in &s.env {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "WITTYPLAY_WIDTH" => p.width = num(v),
            "WITTYPLAY_HEIGHT" => p.height = num(v),
            "WITTYPLAY_FPS" => p.fps = num(v),
            "WITTYPLAY_KBPS" => p.kbps = num(v),
            "WITTYPLAY_RTP_VIDEO" => p.rtp_video = num(v),
            "WITTYPLAY_RTP_AUDIO" => p.rtp_audio = num(v),
            "WITTYPLAY_RTP_HOST" => {
                if v != "127.0.0.1" {
                    return Err(Error::msg("an emulator on this machine streams to loopback only"));
                }
            }
            "WITTYPLAY_ENCODER" => p.encoder = v.to_string(),
            "WITTYPLAY_KEYS" => p.keys = v.to_string(),
            _ => {}
        }
        if !settings_env(k) {
            p.env.push(format!("{k}={}", local(v)));
        }
    }
    if p.rtp_video <= 0 || p.rtp_audio <= 0 || p.width <= 0 || p.height <= 0 || p.fps <= 0 || p.kbps <= 0 {
        return Err(Error::msg("the stream's size, rate or ports are missing"));
    }
    p.memory_mb = s.memory_bytes >> 20;
    p.pids = s.pids_limit;
    p.cpus = s.nano_cpus as f64 / 1e9;
    Ok(p)
}
