// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which graphics card games would draw with, and how long frames spend in the encoder.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use serde::Serialize;

use crate::sandbox;
use crate::truncate;

/// Is in the error a runner gives when a game needs a graphics card and this server has none it
/// can use.
pub const NO_GPU_TEXT: &str = "no usable graphics card";

/// What a runner found when asked which graphics card it would use.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GpuProbe {
    /// The card.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The driver's maker.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    /// OpenGL's version, and the driver's.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// The card's own memory, where its driver says.
    #[serde(rename = "vramMb", skip_serializing_if = "is_zero")]
    pub vram_mb: i32,
    /// The card cores drawing with Vulkan get, or "none: " and why.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vulkan: String,
    /// Why there's no card.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// The answer isn't in yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub checking: bool,
    /// Says nothing about the card, so ask again later.
    #[serde(skip)]
    pub again: bool,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// Asks the runner which graphics card games would draw with, in the same sandbox a game gets, so
/// the answer is the one a game will see. A hidden window is the most it opens. The folder is made
/// writable to a sandboxed process, so it must be one with nothing else in it.
pub fn probe_gpu(runner: &str, dir: &Path) -> GpuProbe {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return GpuProbe { error: e.to_string(), ..GpuProbe::default() };
    }
    let args = vec!["-probe-gpu".to_string(), "-save".to_string(), dir.to_string_lossy().into_owned()];
    let w = sandbox::wrap(runner, &args, dir, false);
    let mut cmd = Command::new(&w.program);
    cmd.args(&w.args).current_dir(dir).env_clear();
    for (k, v) in sandbox::runner_env() {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return GpuProbe { error: format!("the runner could not check: {e}"), again: true, ..GpuProbe::default() },
    };
    let (Some(mut so), Some(mut se)) = (child.stdout.take(), child.stderr.take()) else {
        return GpuProbe { error: "the runner could not check".into(), again: true, ..GpuProbe::default() };
    };
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    // Long enough for a security scanner to hold the program's first start.
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let killer = std::thread::spawn(move || {
        if rx.recv_timeout(Duration::from_secs(120)).is_err() {
            crate::runner::kill_runner(pid);
        }
    });
    let mut out = String::new();
    let _ = so.read_to_string(&mut out);
    let status = child.wait();
    let _ = tx.send(());
    let _ = killer.join();
    let err_out = err_thread.join().unwrap_or_default();
    match status {
        Ok(st) if st.success() => parse_gpu_probe(&out),
        other => {
            let why = other.map_or_else(|e| e.to_string(), |s| s.to_string());
            // An answer given in full stands, however the runner ended after it: a graphics driver
            // that crashed on the way out said nothing about the card, and throwing the answer away
            // cost the server its card.
            if let Some(p) = answered_anyway(&out) {
                tracing::warn!("checking for a graphics card: the runner answered, then ended badly: {why}: {}", truncate(&err_out, 500));
                return p;
            }
            tracing::warn!("checking for a graphics card: {why}: {}", truncate(&err_out, 500));
            GpuProbe { error: format!("the runner could not check: {why}"), again: true, ..GpuProbe::default() }
        }
    }
}

/// What a runner that ended badly had already said, if it said all of it: a card, or "none: " and why.
fn answered_anyway(said: &str) -> Option<GpuProbe> {
    let p = parse_gpu_probe(said);
    if !p.name.is_empty() || (!p.error.is_empty() && said.trim().starts_with("none: ")) { Some(p) } else { None }
}

/// Reads what the runner said: `gpu: <name>` and what it knows about the card on lines of their
/// own, or `none: <why>`.
pub fn parse_gpu_probe(said: &str) -> GpuProbe {
    let said = said.trim();
    if let Some(why) = said.strip_prefix("none: ") {
        return GpuProbe { error: why.to_string(), ..GpuProbe::default() };
    }
    if !said.starts_with("gpu: ") {
        return GpuProbe { error: String::new(), ..GpuProbe::default() };
    }
    let mut p = GpuProbe::default();
    for line in said.split('\n') {
        let (k, v) = line.trim().split_once(": ").unwrap_or((line.trim(), ""));
        match k {
            "gpu" => p.name = v.to_string(),
            "vendor" => p.vendor = v.to_string(),
            "version" => p.version = v.to_string(),
            "vram-mb" => p.vram_mb = v.parse().unwrap_or(0),
            "vulkan" => p.vulkan = v.to_string(),
            _ => {}
        }
    }
    p
}

/// Counts frames through the encoder: how long they spend in it, and how many come out. What the
/// settings and a log reader need in order to tell whether a game is keeping up.
#[derive(Debug, Default)]
pub struct EncodeStats {
    /// Frames the game made, repeats included.
    pub(crate) made: AtomicI64,
    frames: AtomicI64,
    total_us: AtomicI64,
    max_us: AtomicI64,
    /// The same two, never reset: the player's numbers are taken as differences from these, and a
    /// log line taking the others mid-way made them go negative.
    pub(crate) all_frames: AtomicI64,
    pub(crate) all_us: AtomicI64,
}

impl EncodeStats {
    pub(crate) fn encoded(&self, took: Duration) {
        let us = took.as_micros() as i64;
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.total_us.fetch_add(us, Ordering::Relaxed);
        self.all_frames.fetch_add(1, Ordering::Relaxed);
        self.all_us.fetch_add(us, Ordering::Relaxed);
        self.max_us.fetch_max(us, Ordering::Relaxed);
    }

    /// Returns frames encoded, the mean and the worst time from going in to coming out, in
    /// milliseconds, since it was last asked.
    pub fn take(&self) -> (i64, f64, f64) {
        let frames = self.frames.swap(0, Ordering::Relaxed);
        let total = self.total_us.swap(0, Ordering::Relaxed);
        let max_ms = self.max_us.swap(0, Ordering::Relaxed) as f64 / 1000.0;
        let mean = if frames > 0 { total as f64 / frames as f64 / 1000.0 } else { 0.0 };
        (frames, mean, max_ms)
    }
}

impl crate::session::Session {
    /// Writes a line every half minute while a game is being watched, so a slow graphics card or
    /// encoder shows up in the server's log.
    pub(crate) fn spawn_log_stats(self: &std::sync::Arc<Self>) {
        let s = self.clone();
        self.rt().spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            let mut last = std::time::Instant::now();
            let mut done = s.done.subscribe();
            loop {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = tick.tick() => {}
                }
                let (frames, mean, worst) = s.stats.take();
                let made = s.stats.made.swap(0, Ordering::Relaxed);
                if frames > 0 {
                    let el = last.elapsed().as_secs_f64();
                    let (game_fps, fps) = (made as f64 / el, frames as f64 / el);
                    let (paused, want, renderer, enc) = {
                        let v = s.view();
                        (v.paused, v.info.fps, v.info.renderer.clone(), v.enc_name.clone())
                    };
                    // Quiet while all is well; a game falling well behind its own rate, or an
                    // encoder slower than a frame, is worth a warning.
                    if want > 0.0 && !paused && (game_fps < want * 0.8 || mean > 1000.0 / want) {
                        tracing::warn!(session = %s.id, encoder = %enc, game_fps, fps, encode_ms = mean, worst_ms = worst, renderer = %renderer, "streaming");
                    } else {
                        tracing::debug!(session = %s.id, topic = "capture", encoder = %enc, game_fps, fps, encode_ms = mean, worst_ms = worst, renderer = %renderer, "streaming");
                    }
                }
                last = std::time::Instant::now();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gpu_probe_reads_a_card_and_a_refusal() {
        let p = parse_gpu_probe("gpu: Some Card\nvendor: A Maker\nversion: 4.6\nvram-mb: 8192\nvulkan: Some Card\n");
        assert_eq!(
            (p.name.as_str(), p.vendor.as_str(), p.version.as_str(), p.vram_mb, p.vulkan.as_str()),
            ("Some Card", "A Maker", "4.6", 8192, "Some Card")
        );
        let n = parse_gpu_probe("none: no usable graphics card");
        assert_eq!(n.error, "no usable graphics card");
        assert!(parse_gpu_probe("").name.is_empty());
    }

    #[test]
    fn answered_anyway_needs_a_whole_answer() {
        assert!(answered_anyway("gpu: A\nvendor: B").is_some());
        assert!(answered_anyway("none: nothing here").is_some());
        assert!(answered_anyway("crashed").is_none());
    }
}
