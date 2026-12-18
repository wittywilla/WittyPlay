// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playing one game on one core, and judging what happened.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use wittyplay_core::Console;
use wittyplay_core::encrypted::refusal_for_core;
use wittyplay_core::traits::start_options;
use wittyplay_ipc as ipc;

use crate::config::Config;
use crate::duration;
use crate::proc::{self, Proc, REPLAY_FRAMES, best_match};
use crate::result::*;
use crate::unpack;

/// A core to try: its id, and where its library is.
#[derive(Debug, Clone)]
pub(crate) struct CoreRef {
    pub id: String,
    pub path: String,
}

/// One piece of work: a game on a core, or (when `smoke`) a core with no game.
pub(crate) struct Job {
    pub console: Console,
    pub core: CoreRef,
    pub game: String,
    pub index: usize,
    pub smoke: bool,
}

/// A folder made for one check, and removed when it is dropped. It tries again for a moment,
/// because Windows holds a dead process's files open for a short while.
pub(crate) struct Work {
    dir: tempfile::TempDir,
}

impl Work {
    pub(crate) fn new(out: &Path, prefix: &str) -> std::io::Result<Work> {
        Ok(Work { dir: tempfile::Builder::new().prefix(prefix).tempdir_in(out)? })
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        for _ in 0..20 {
            if std::fs::remove_dir_all(self.dir.path()).is_ok() || !self.dir.path().exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// What the server starts this core with, plus any from `-options`.
pub(crate) fn game_options(c: &Config, j: &Job) -> std::collections::BTreeMap<String, String> {
    let mut out = start_options(&j.console.id, &j.core.id, "", &c.system_dir);
    out.extend(c.options.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

fn load_message(c: &Config, j: &Job, rom: &str, save_dir: &Path) -> Vec<u8> {
    let load = ipc::Load {
        core: j.core.path.clone(),
        rom: rom.to_string(),
        system: c.system_dir.to_string_lossy().into_owned(),
        save: save_dir.to_string_lossy().into_owned(),
        options: game_options(c, j),
        trace: c.trace,
        ..ipc::Load::default()
    };
    serde_json::to_vec(&load).unwrap_or_default()
}

/// Plays one game, as a session does, and says what happened.
pub(crate) fn check_game(c: &Config, j: &Job) -> CheckResult {
    let began = Instant::now();
    let mut r = CheckResult {
        console: j.console.id.clone(),
        core: j.core.id.clone(),
        file: j.game.clone(),
        index: j.index,
        outcome: OUTCOME_OK.into(),
        ..CheckResult::default()
    };
    play_game(c, j, &mut r);
    r.seconds = began.elapsed().as_secs_f64();
    r
}

fn play_game(c: &Config, j: &Job, r: &mut CheckResult) {
    let work = match Work::new(&c.out, "run-") {
        Ok(w) => w,
        Err(e) => return r.tool_error(e),
    };
    let unpacked = match unpack::unpack(&j.game, &j.console, &work.path().join("rom")) {
        Ok(u) => u,
        Err(e) => {
            r.outcome = OUTCOME_SKIPPED.into();
            r.reason = e;
            return;
        }
    };
    let rom = unpacked.rom.clone();
    let why = refusal_for_core(&rom, &j.console.id, &j.core.id);
    if !why.is_empty() {
        r.outcome = OUTCOME_REFUSED.into();
        r.reason = why;
        return;
    }

    let save_dir = work.path().join("save");
    let p = match proc::start(c, &save_dir, &j.core.id) {
        Ok(p) => p,
        Err(e) => return r.tool_error(e),
    };
    p.set_dual(wittyplay_core::controls::pad_for(&j.console.id).pointer);
    if c.trace
        && let Ok(f) = std::fs::File::create(c.out.join(format!("trace-{}-{}.log", j.core.id, j.index)))
    {
        p.set_trace(f);
    }
    let t0 = Instant::now();
    if let Err(e) = p.send(ipc::CMD_LOAD, &[&load_message(c, j, &rom, &save_dir)]) {
        r.tool_error(e);
        p.kill();
        return;
    }
    match p.wait_ready(c.load_timeout) {
        Some(Err(_)) => {
            p.wait_exit(Duration::from_secs(5));
            r.outcome = OUTCOME_LOAD_FAILED.into();
            r.reason = p.crash_reason();
            if r.reason.to_lowercase().contains("encrypted") {
                r.outcome = OUTCOME_REFUSED.into();
            }
            if r.reason.starts_with("the core crashed") {
                r.outcome = OUTCOME_CRASH.into();
                r.reason = format!("while loading: {}", r.reason);
            }
            p.fill(r);
            return;
        }
        None => {
            p.kill();
            r.outcome = OUTCOME_HANG.into();
            r.reason = format!("did not finish loading in {}", duration::show(c.load_timeout));
            p.fill(r);
            return;
        }
        Some(Ok(())) => {}
    }
    r.load_ms = i64::try_from(t0.elapsed().as_millis()).unwrap_or(i64::MAX);
    let Some(info) = p.ready() else {
        r.tool_error("the runner said it was ready and then said nothing about the game");
        p.kill();
        return;
    };
    r.core_name = info.name.clone();
    r.core_version = info.version.clone();
    r.target_fps = info.fps;
    r.sample_rate = info.sample_rate;
    let frame_time = if info.fps > 0.0 && info.fps < 1e6 { Duration::from_secs_f64(1.0 / info.fps) } else { Duration::from_millis(17) };

    let frames = (c.seconds * info.fps) as usize;
    let limit = Duration::from_secs((c.seconds * 4.0) as u64);
    let mut step = 0usize;
    let _ = p.pause(false);
    let mut hung = p.play(frames * 6 / 10, limit, &mut step);
    r.discs = info.discs;
    if info.discs > 1 && !hung && !p.ended() {
        // To the last disc and back, and the game must keep running.
        r.disc_change = "ok".into();
        for d in [info.discs - 1, info.disc] {
            let _ = p.send(ipc::CMD_DISC, &[&[d as u8]]);
            if p.capture(30, Duration::from_secs(15)).is_empty() || p.disc_refused() {
                r.disc_change = "failed".into();
                r.warn("disc-change-failed");
                break;
            }
        }
    }
    let mut run = proc::StateRun::default();
    if !hung && !p.ended() && !c.quick {
        run = p.state_check(r, frame_time);
        trace_picture(c, j, &p, "after-state");
        if let Some(e) = &run.err
            && !p.ended()
        {
            r.warn("state-failed");
            r.log.push(format!("state check: {e}"));
            hung = true;
        }
    }
    if !hung && !p.ended() {
        hung = p.play(frames * 4 / 10, limit, &mut step);
    }

    if c.shots {
        r.shot = write_shot(c, j, &p);
    }

    // Leave the way the server does, saving on the way out.
    if hung {
        let seen = p.frames();
        let peak = p.usage_mb();
        p.kill();
        r.outcome = OUTCOME_HANG.into();
        r.reason = format!("no frame for {} after {} frames", duration::show(c.hang), seen);
        r.peak_mb = peak;
        r.quit = "killed".into();
    } else if p.ended() {
        p.wait_exit(Duration::from_secs(5));
        if p.shut_down() {
            r.outcome = OUTCOME_SHUTDOWN.into();
            r.reason = "the game shut itself down".into();
        } else {
            r.outcome = OUTCOME_CRASH.into();
            r.reason = p.crash_reason();
        }
        r.quit = "already gone".into();
    } else {
        r.peak_mb = p.usage_mb();
        if p.send(ipc::CMD_QUIT, &[&[1]]).is_err() {
            r.warn("quit-send-failed");
        }
        let quit_at = Instant::now();
        if !p.wait_exit(c.hang) {
            p.kill();
            r.quit = "timeout".into();
            r.warn("quit-hung");
        } else if p.exit_failed() {
            r.quit = "crash".into();
            r.warn("quit-crash");
            r.log.push(format!("quit: {}", p.crash_reason()));
        } else {
            r.quit = "clean".into();
        }
        r.quit_ms = i64::try_from(quit_at.elapsed().as_millis()).unwrap_or(i64::MAX);
    }
    p.fill(r);

    if r.outcome == OUTCOME_OK {
        if r.frames < frames / 2 {
            // A game that has barely started hasn't had the chance to draw anything.
            r.outcome = OUTCOME_TOO_SLOW.into();
            r.reason = format!("only {} of {} frames ran in the time allowed", r.frames, frames);
        } else if r.frames == 0 {
            r.outcome = OUTCOME_BLANK.into();
            r.reason = "no frames at all".into();
        } else if r.max_colors <= 1 {
            r.outcome = OUTCOME_BLANK.into();
            r.reason = "every picture was a single colour".into();
        } else if r.changes <= 1 {
            r.outcome = OUTCOME_FROZEN.into();
            r.reason = "the picture never changed".into();
        }
    }
    if r.outcome == OUTCOME_OK || r.outcome == OUTCOME_BLANK || r.outcome == OUTCOME_FROZEN {
        classify(c, r);
        if !run.state.is_empty() && r.quit == "clean" {
            resume_check(c, j, &rom, &save_dir, &run, p.saved_ram(), r, frame_time);
        }
    }
}

/// Adds the warnings: the game ran, but something about it looks wrong.
fn classify(c: &Config, r: &mut CheckResult) {
    if r.frames > 0 && r.target_fps > 0.0 && r.fps < r.target_fps * 0.9 {
        r.warn("slow");
    }
    if let Some(s) = r.screens
        && (s[0] <= 1 || s[1] <= 1)
    {
        r.warn("one-screen-blank");
    }
    if r.audio_ratio == 0.0 {
        r.warn("no-audio");
    } else if r.audio_peak < 64 {
        r.warn("silent");
    } else if !(0.8..=1.25).contains(&r.audio_ratio) {
        r.warn("audio-rate");
    }
    if c.quick {
        return;
    }
    if r.state_size == 0 {
        r.warn("no-states");
    } else if !r.state_loaded {
        r.warn("state-load-failed");
    } else if r.state_replay < 0.9 {
        r.warn("state-inexact");
    }
    if r.state_replay >= 0.9 && r.input_reacts.is_empty() {
        r.warn("no-input-effect");
    }
}

/// Starts a new process and restores the way a session does: battery save, then state, both before
/// the first frame.
#[allow(clippy::too_many_arguments)]
fn resume_check(
    c: &Config,
    j: &Job,
    rom: &str,
    save_dir: &Path,
    run: &proc::StateRun,
    ram: Vec<u8>,
    r: &mut CheckResult,
    frame_time: Duration,
) {
    r.resume = "failed".into();
    let Ok(p) = proc::start(c, save_dir, &j.core.id) else { return };
    if p.send(ipc::CMD_LOAD, &[&load_message(c, j, rom, save_dir)]).is_err() {
        p.kill();
        return;
    }
    match p.wait_ready(c.load_timeout) {
        Some(Err(_)) => {
            p.wait_exit(Duration::from_secs(5));
            r.log.push(format!("resume: {}", p.crash_reason()));
            r.warn("resume-failed");
            return;
        }
        None => {
            p.kill();
            r.warn("resume-failed");
            return;
        }
        Some(Ok(())) => {}
    }
    if !ram.is_empty() {
        let _ = p.send(ipc::CMD_SAVE_RAM, &[&ram]);
    }
    let _ = p.send(ipc::CMD_STATE, &[&run.state]);
    let _ = p.pause(false);
    let again = p.capture(REPLAY_FRAMES, Duration::from_secs(10) + frame_time * (REPLAY_FRAMES as u32 * 4));
    // A new process may start a frame or two either side of where the state was taken, so the best
    // line-up of the two recordings is the fair one.
    r.resume_match = best_match(&run.after, &again, 5);
    let state_ok = p.failed_loads() == 0;
    trace_picture(c, j, &p, "after-resume");
    let more = p.capture(60, Duration::from_secs(10));
    let gone = p.ended();
    if gone {
        p.wait_exit(Duration::from_secs(5));
    } else {
        let _ = p.send(ipc::CMD_QUIT, &[&[0]]);
        if !p.wait_exit(Duration::from_secs(15)) {
            p.kill();
        }
    }
    if gone {
        r.warn("resume-crash");
        r.log.push(format!("resume: {}", p.crash_reason()));
        return;
    }
    if !state_ok {
        r.warn("resume-state-refused");
        return;
    }
    if again.is_empty() || more.is_empty() {
        r.warn("resume-no-frames");
        return;
    }
    r.resume = "ok".into();
    if r.state_replay >= 0.9 && r.resume_match < 0.7 {
        r.warn("resume-inexact");
    }
    if !ram.is_empty() {
        let back = p.saved_ram();
        let same = if back == ram { "ok" } else { "differs" };
        r.save_ram_back = same.to_string();
        if back[..back.len().min(16)] != ram[..ram.len().min(16)] && back.len() != ram.len() {
            r.warn("save-ram-size-changed");
        }
    }
}

/// Saves the last picture, or the most colourful one when the last is blank, as a file in the
/// report folder.
fn write_shot(c: &Config, j: &Job, p: &Proc) -> String {
    let pic = p.shot_picture();
    if pic.data.is_empty() {
        return String::new();
    }
    let dir: PathBuf = c.out.join("shots").join(&j.core.id);
    if std::fs::create_dir_all(&dir).is_err() {
        return String::new();
    }
    let path = dir.join(format!("{}.png", j.index));
    if write_png(&path, &pic).is_err() {
        return String::new();
    }
    path.to_string_lossy().into_owned()
}

fn write_png(path: &Path, pic: &proc::Picture) -> std::io::Result<()> {
    let bytes = wittyplay_stream::frames::encode_png(pic.hdr, &pic.data)?;
    std::fs::write(path, bytes)
}

/// Saves the current picture when tracing, so a state that restored the wrong thing can be seen.
fn trace_picture(c: &Config, j: &Job, p: &Proc, name: &str) {
    if !c.trace {
        return;
    }
    let pic = p.current_picture();
    if !pic.data.is_empty() {
        let _ = write_png(&c.out.join(format!("trace-{}-{}-{name}.png", j.core.id, j.index)), &pic);
    }
}
