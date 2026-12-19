// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which hardware video encoders this machine's FFmpeg can really use, and which of them a game may use. The module
//! API gives a module the FFmpeg program but not a probe of it, so the module tries each hardware encoder once with
//! a tiny encode (Go's `hardwareEncoders`, `switchedOnEncoders` and `softwareEncoders` of api/decide.go).

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The `hwEncoders` setting until someone saves another: every hardware encoder found working may be used.
pub const HW_ENCODERS_AUTO: &str = "auto";

/// The hardware H.264 encoders worth trying, best first.
const KNOWN: [&str; 5] = ["h264_nvenc", "h264_videotoolbox", "h264_qsv", "h264_amf", "h264_vaapi"];

/// One hardware encoder as a test encode found it: whether it works, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// FFmpeg's name for it.
    pub name: String,
    /// It encoded a test picture.
    pub working: bool,
    /// Why not, when it didn't.
    pub reason: String,
}

/// What an FFmpeg program offers.
#[derive(Debug, Clone, Default)]
pub struct Probed {
    /// Every video encoder it was built with.
    pub have: HashSet<String>,
    /// The hardware encoders tried, in order.
    pub hardware: Vec<Found>,
}

/// The hardware encoders a game drawn by the processor may use (`hw`), those a game drawn on the graphics card uses
/// whatever the setting says (`card`), and what didn't work (`not_working`). The setting is "auto" for all that work,
/// or names separated by commas; empty is none, and the processor encodes.
pub fn switched_on(setting: &str, found: &[Found]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let all = setting.trim() == HW_ENCODERS_AUTO;
    let enabled: HashSet<&str> = setting.split(',').map(str::trim).collect();
    let (mut hw, mut card, mut bad) = (Vec::new(), Vec::new(), Vec::new());
    for e in found {
        if !e.working {
            bad.push(format!("{}: {}", e.name, e.reason));
            continue;
        }
        card.push(e.name.clone());
        if all || enabled.contains(e.name.as_str()) {
            hw.push(e.name.clone());
        }
    }
    (hw, card, bad)
}

/// The processor's video encoders in a set, for the log.
pub fn software_encoders(have: &HashSet<String>) -> String {
    ["libx264", "libopenh264", "libvpx"].into_iter().filter(|n| have.contains(*n)).collect::<Vec<_>>().join(",")
}

/// The encoder names in the text of `ffmpeg -encoders`: each line is flags, the name, then words about it.
pub fn parse_encoders(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut listing = false;
    for line in text.lines() {
        if line.trim() == "------" {
            listing = true;
            continue;
        }
        if !listing {
            continue;
        }
        let mut words = line.split_whitespace();
        if let (Some(flags), Some(name)) = (words.next(), words.next())
            && flags.len() == 6
            && flags.starts_with(['V', 'A', 'S'])
        {
            out.insert(name.to_string());
        }
    }
    out
}

/// Reads a pipe to its end on a thread of its own.
fn drain<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut b);
        }
        String::from_utf8_lossy(&b).into_owned()
    })
}

/// Runs a program for a while, answering its output when it exits well, or why not.
fn run(program: &str, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Both pipes are drained as it runs, so a talkative program is never stopped by a full one.
    let (o, e) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it took too long".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let (stdout, stderr) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    if status.success() {
        Ok(stdout)
    } else {
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it failed").trim().to_string();
        Err(last)
    }
}

/// Tries one hardware encoder on one small picture.
fn try_encoder(ffmpeg: &str, name: &str) -> Found {
    let mut args: Vec<&str> = vec!["-hide_banner", "-loglevel", "error"];
    let vaapi = name == "h264_vaapi";
    if vaapi {
        let node = "/dev/dri/renderD128";
        if !std::path::Path::new(node).exists() {
            return Found { name: name.into(), working: false, reason: "no graphics card render device".into() };
        }
        args.extend(["-init_hw_device", "vaapi=va:/dev/dri/renderD128", "-filter_hw_device", "va"]);
    }
    args.extend(["-f", "lavfi", "-i", "color=c=black:s=256x256:r=10:d=0.2"]);
    args.extend(["-vf", if vaapi { "format=nv12,hwupload" } else { "format=nv12" }]);
    args.extend(["-frames:v", "1", "-c:v", name, "-f", "null", "-"]);
    match run(ffmpeg, &args, Duration::from_secs(10)) {
        Ok(_) => Found { name: name.into(), working: true, reason: String::new() },
        Err(why) => Found { name: name.into(), working: false, reason: why },
    }
}

/// Asks an FFmpeg program what it has and what works, once for each program: the answer is kept.
pub fn probe(ffmpeg: &str) -> Arc<Probed> {
    static KEPT: Mutex<Option<(String, Arc<Probed>)>> = Mutex::new(None);
    if let Some((path, p)) = KEPT.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
        && path == ffmpeg
    {
        return p.clone();
    }
    let have = run(ffmpeg, &["-hide_banner", "-encoders"], Duration::from_secs(10)).map(|t| parse_encoders(&t)).unwrap_or_default();
    let hardware = KNOWN.iter().filter(|n| have.contains(**n)).map(|n| try_encoder(ffmpeg, n)).collect();
    let p = Arc::new(Probed { have, hardware });
    *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some((ffmpeg.to_string(), p.clone()));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, working: bool, why: &str) -> Found {
        Found { name: name.into(), working, reason: why.into() }
    }

    /// The graphics card encodes unless someone says otherwise: the setting as it comes ("auto") is every hardware
    /// encoder found working, a list is those named, and an empty one is none. A game drawn on the card gets every
    /// working one whatever the setting says (Go TestHardwareEncodersAreOnUntilTurnedOff).
    #[test]
    fn hardware_encoders_are_on_until_turned_off() {
        let all = [found("h264_nvenc", true, ""), found("h264_qsv", true, ""), found("h264_amf", false, "no such card")];
        for (setting, hw) in [
            (HW_ENCODERS_AUTO, "h264_nvenc,h264_qsv"),
            (" auto ", "h264_nvenc,h264_qsv"),
            ("h264_qsv", "h264_qsv"),
            ("h264_qsv, h264_amf", "h264_qsv"),
            ("", ""),
        ] {
            let (on, card, bad) = switched_on(setting, &all);
            assert_eq!(on.join(","), hw, "setting {setting:?}: the processor's games may use");
            assert_eq!(card.join(","), "h264_nvenc,h264_qsv", "setting {setting:?}: the card's games use");
            assert_eq!(bad.len(), 1, "setting {setting:?}: not working = {bad:?}");
            assert!(bad[0].contains("h264_amf"), "{bad:?}");
        }
    }

    /// FFmpeg's encoder list is read by its names, not by its headings or its flags' look-alikes.
    #[test]
    fn the_encoder_list_is_read() {
        let text = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n V....D libx264              libx264 H.264\n V....D h264_nvenc           NVIDIA NVENC\n A....D aac                  AAC\n";
        let have = parse_encoders(text);
        assert!(have.contains("libx264") && have.contains("h264_nvenc") && have.contains("aac"), "{have:?}");
        assert_eq!(have.len(), 3);
        assert_eq!(software_encoders(&have), "libx264");
    }

    /// A program that isn't there says so instead of hanging a game's start.
    #[test]
    fn a_missing_ffmpeg_finds_nothing() {
        let p = probe("/no/such/ffmpeg-for-wittyplay");
        assert!(p.have.is_empty() && p.hardware.is_empty());
    }
}
