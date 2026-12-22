// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! FFmpeg's command line, and the sound pacing a capture needs.

use std::time::Duration;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::platform;

/// FFmpeg's command line for a game on this machine: the same encoding a container's entrypoint uses
/// (`docker/images/base/entrypoint.sh`), from whatever inputs this system's capture gives. What keeps the delay
/// down: no input buffering, no B-frames, no lookahead, a keyframe a second, a rate buffer a quarter of a second
/// deep, 10 ms Opus frames.
pub fn encoder_args(inputs: &[String], encoder: &str, fps: i64, kbps: i64, rtp_video: i64, rtp_audio: i64) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-nostdin", "-fflags", "nobuffer", "-flags", "low_delay"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(inputs.iter().cloned());
    a.extend(["-map".into(), "0:v".into()]);
    let v: &[&str] = match encoder {
        "videotoolbox" => &["-c:v", "h264_videotoolbox", "-realtime", "1", "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-bf", "0"],
        "nvenc" => &["-c:v", "h264_nvenc", "-preset", "p1", "-tune", "ull", "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-bf", "0"],
        "qsv" => {
            &["-vf", "format=nv12", "-c:v", "h264_qsv", "-preset", "veryfast", "-profile:v", "baseline", "-bf", "0", "-low_power", "1"]
        }
        "amf" => {
            &["-c:v", "h264_amf", "-usage", "ultralowlatency", "-profile:v", "constrained_baseline", "-pix_fmt", "yuv420p", "-bf", "0"]
        }
        _ => &[
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-profile:v",
            "baseline",
            "-pix_fmt",
            "yuv420p",
            "-bf",
            "0",
        ],
    };
    a.extend(v.iter().map(|s| s.to_string()));
    let k = format!("{kbps}k");
    a.extend([
        "-g".to_string(),
        fps.to_string(),
        "-keyint_min".into(),
        fps.to_string(),
        "-b:v".into(),
        k.clone(),
        "-maxrate".into(),
        k,
        "-bufsize".into(),
        format!("{}k", (kbps / 4).max(100)),
        "-f".into(),
        "rtp".into(),
        "-payload_type".into(),
        "102".into(),
        format!("rtp://127.0.0.1:{rtp_video}?pkt_size=1200"),
        "-map".into(),
        "1:a".into(),
        "-c:a".into(),
        "libopus".into(),
        "-b:a".into(),
        "128k".into(),
        "-application".into(),
        "lowdelay".into(),
        "-frame_duration".into(),
        "10".into(),
        "-f".into(),
        "rtp".into(),
        "-payload_type".into(),
        "111".into(),
        format!("rtp://127.0.0.1:{rtp_audio}?pkt_size=1200"),
    ]);
    a
}

/// The encoder choices on this system, for the emulator's `stream.encoder` setting.
pub fn encoders() -> Vec<&'static str> {
    platform::encoders()
}

/// Writes sound to FFmpeg in 10 ms pieces at the rate it plays, as signed 16-bit samples, filling with silence
/// when the emulator makes none. A capture only has sound while something plays; FFmpeg waiting on a silent pipe
/// would hold the picture back with it.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] // only the desktop capture paths pace sound
pub(crate) async fn pace_audio(
    cancel: CancellationToken,
    mut input: mpsc::Receiver<Vec<u8>>,
    mut out: impl AsyncWrite + Unpin,
    rate: usize,
    channels: usize,
) {
    let piece = rate / 100 * channels * 2;
    let mut pending: Vec<u8> = Vec::new();
    let mut t = tokio::time::interval(Duration::from_millis(10));
    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = t.tick() => {}
        }
        while pending.len() < piece {
            match input.try_recv() {
                Ok(b) => pending.extend_from_slice(&b),
                Err(_) => break,
            }
        }
        // Never more than a quarter of a second behind: older sound is dropped.
        let most = piece * 25;
        if pending.len() > most {
            pending.drain(..pending.len() - most);
        }
        let mut chunk = vec![0u8; piece];
        let n = pending.len().min(piece);
        chunk[..n].copy_from_slice(&pending[..n]);
        pending.drain(..n);
        if out.write_all(&chunk).await.is_err() {
            return;
        }
    }
}
