// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `sweep`: plays one game through the path a real game takes: the session manager, the sandboxed
//! runner, the encoder and a WebSocket viewer. It says whether frames reached the viewer with time
//! advancing in the game, without needing a browser.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::process::Command;
use wittyplay_core::controls::pad_for;
use wittyplay_core::encrypted::refusal_for_core;
use wittyplay_core::threeds::{NEW_3DS_OPTION, NEW_3DS_VALUE, inspect_3ds};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;
use wittyplay_stream::hello::STREAM_VERSION;
use wittyplay_stream::wsv2::{WebSocket, WsKind, WsMessage, WsRead, WsWrite};
use wittyplay_stream::{Config, Hello, Manager, Options, Session};

use crate::flags::{Spec, parse};
use crate::game::{GAME_FLAGS, GameFlags, input_message, write_png};
use crate::gpuload::GpuLoad;
use crate::log::{TailLog, tail};
use crate::mem;
use crate::procs::{load_average, proc_cpu, sys_times};
use crate::results::append_line;
use crate::stats::median;

const SWEEP_FLAGS: &[Spec] = &[
    Spec::int("seconds", "30", "how long to play once it has loaded"),
    Spec::text("ffmpeg", "ffmpeg", "the FFmpeg program"),
    Spec::text("encoders", "h264_nvenc,libx264", "encoders to try, best first"),
    Spec::text("out", "", "add the result to this JSON lines file"),
    Spec::text("shots", "", "a folder for the last picture from the core and from the decoder"),
    Spec::time("load-limit", "5m", "how long it may take to load"),
    Spec::text("label", "", "a name for this run"),
    Spec::on("stamp", "false", "draw numbers into each picture, as the other measurements do"),
    Spec::on("exercise", "false", "also use what a player can: run-ahead, rewind, save slots, reset and fast forward"),
    Spec::on("frames-on-card", "true", "have frames converted for the encoder on the graphics card, as the server does by default"),
    Spec::text("state", "", "a save state to start from, as a game resumed where someone left it"),
];

/// How much video is kept to be decoded: enough to prove it decodes, and no more.
const KEEP_VIDEO: usize = 256 << 20;

/// The first byte of a WebSocket message that holds video: flags, frame number and timestamp, then
/// Annex B.
const WS_VIDEO: u8 = 0x11;
/// The first byte of one that holds sound as PCM, after four more bytes of header.
const WS_PCM: u8 = 3;

/// What one game did on one core, in terms that can be compared.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SweepResult {
    /// A name for the run.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The console.
    pub console: String,
    /// The core's id.
    pub core: String,
    /// The core's own name.
    #[serde(rename = "coreName", skip_serializing_if = "String::is_empty")]
    pub core_name: String,
    /// The game's file name.
    pub game: String,
    /// The game loaded.
    pub started: bool,
    /// How long it took.
    #[serde(rename = "loadSeconds")]
    pub load_seconds: f64,
    /// The frame rate it should run at.
    #[serde(rename = "targetFps")]
    pub target: f64,
    /// The median over the last two thirds.
    #[serde(rename = "gameFps")]
    pub game_fps: f64,
    /// The same, for the encoder.
    #[serde(rename = "encodedFps")]
    pub encoded_fps: f64,
    /// Different pictures among the samples.
    pub distinct: usize,
    /// Pictures looked at, one a second.
    pub samples: usize,
    /// Video frames that reached the viewer.
    pub delivered: i64,
    /// Of those, what a real decoder made pictures of.
    pub decoded: usize,
    /// Sound that reached the viewer.
    #[serde(rename = "audioBytes")]
    pub audio_bytes: i64,
    /// What the encoder is.
    pub encoder: String,
    /// The graphics card, for a game drawn on one.
    pub renderer: String,
    /// The picture, once it's running.
    pub size: String,
    /// The game went before the time was up.
    #[serde(rename = "endedEarly")]
    pub ended_early: bool,
    /// Its runner stopped when asked, without complaint.
    #[serde(rename = "cleanExit")]
    pub clean_exit: bool,
    /// Why it didn't start, or how it ended.
    pub error: String,
    /// `ok`, `ran-still`, `slow` or `failed`.
    pub verdict: String,
    /// The end of what the runner printed.
    #[serde(rename = "runnerSaid")]
    pub runner_said: String,
    /// What the numbers mean, when they're low.
    #[serde(rename = "speedNote")]
    pub speed_note: String,
    /// How busy this machine was.
    #[serde(rename = "loadAverage")]
    pub load_average: f64,
    /// The runner's processor time over the last two thirds, as a percentage of one thread.
    #[serde(rename = "runnerCpu")]
    pub runner_cpu: f64,
    /// This program's, the server's part.
    #[serde(rename = "serverCpu")]
    pub server_cpu: f64,
    /// How busy the whole machine was.
    #[serde(rename = "machineCpu")]
    pub machine_cpu: f64,
    /// A graphics card's load, or -1 when not sampled.
    pub gpu: f64,
    /// And its encoder's.
    #[serde(rename = "gpuEncoder")]
    pub gpu_encoder: f64,
    /// The core's time on a frame, read-back included.
    #[serde(rename = "coreMs")]
    pub core_ms: f64,
    /// And its 95th percentile.
    #[serde(rename = "coreMs95")]
    pub core_ms95: f64,
    /// The picture's way to the server.
    #[serde(rename = "transitMs")]
    pub transit_ms: f64,
    /// Between pictures, 99th percentile: stutters.
    #[serde(rename = "gapMs99")]
    pub gap_ms99: f64,
    /// And the longest.
    #[serde(rename = "gapMsMax")]
    pub gap_ms_max: f64,
    /// Gaps over twice the usual, in the whole time measured.
    pub hitches: i64,
    /// The encoder's time.
    #[serde(rename = "encodeMs")]
    pub encode_ms: f64,
}

/// What a result comes to.
pub fn sweep_verdict(r: &SweepResult) -> &'static str {
    if !r.started || r.delivered == 0 || r.game_fps <= 0.0 || r.ended_early {
        "failed"
    } else if r.distinct < 2 {
        "ran-still" // running, and showing one unchanging picture
    } else if r.game_fps < r.target * 0.9 {
        "slow"
    } else {
        "ok"
    }
}

/// Says whether the runner ended without complaint when it was asked to: the session said it ended
/// as stopped, it didn't have to be ended by force, and the runner's own end wasn't a failure.
pub fn clean_exit(said: &str) -> bool {
    said.lines().any(|l| l.contains("game session ended") && (l.contains("code=\"stopped\"") || l.contains("code=stopped")))
        && !said.contains("did not stop in time")
        && !said.lines().any(|l| l.contains("the runner ended") && l.contains("WARN"))
}

/// The core's id, from its file's name when it wasn't given: `foo_libretro.so` is `foo`.
pub fn core_id_of(core_id: &str, core: &str) -> String {
    if !core_id.is_empty() || core.is_empty() || core == ipc::TEST_CORE {
        return core_id.to_string();
    }
    let stem = Path::new(core).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    stem.strip_suffix("_libretro").map_or(stem.clone(), str::to_string)
}

/// Core options with the one a New 3DS game needs added.
pub fn with_new_3ds(options: &str) -> String {
    let all = format!("{options};{NEW_3DS_OPTION}={NEW_3DS_VALUE}");
    all.strip_prefix(';').unwrap_or(&all).to_string()
}

/// The button a person would press at this second, getting past a title screen, or none.
pub fn button_at(second: usize, resumed: bool) -> Option<u32> {
    const BUTTONS: [u32; 4] = [engine::BUTTON_START, engine::BUTTON_A, engine::BUTTON_START, engine::BUTTON_B];
    // A game resumed mid-play is left to play: Start would pause it.
    (second % 4 == 1 && !resumed).then(|| BUTTONS[(second / 4) % BUTTONS.len()])
}

/// One thing a player might do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One frame of run-ahead.
    RunAhead,
    /// Rewind turned on.
    RewindOn,
    /// Going backwards.
    Rewinding,
    /// Going forwards again.
    Forwards,
    /// Save to slot 1.
    SaveSlot,
    /// Load slot 1.
    LoadSlot,
    /// Start over.
    Reset,
    /// Twice the speed.
    FastForward,
    /// Normal speed.
    NormalSpeed,
}

/// What is done at a given second of the game.
pub fn step_at(second: usize) -> Option<Step> {
    Some(match second {
        2 => Step::RunAhead,
        6 => Step::RewindOn,
        10 => Step::Rewinding,
        11 => Step::Forwards,
        12 => Step::SaveSlot,
        14 => Step::LoadSlot,
        16 => Step::Reset,
        18 => Step::FastForward,
        20 => Step::NormalSpeed,
        _ => return None,
    })
}

/// How a step is named when it fails.
pub fn step_name(s: Step) -> &'static str {
    match s {
        Step::RunAhead => "run-ahead",
        Step::RewindOn => "rewind on",
        Step::Rewinding | Step::Forwards => "rewinding",
        Step::SaveSlot => "save slot",
        Step::LoadSlot => "load slot",
        Step::Reset => "reset",
        Step::FastForward => "fast forward",
        Step::NormalSpeed => "normal speed",
    }
}

async fn do_step(sess: &Session, s: Step) -> Result<(), String> {
    let e = |e: wittyplay_stream::Error| e.to_string();
    let none = BTreeMap::new();
    match s {
        Step::RunAhead => sess.apply(ipc::Control { run_ahead: Some(1), ..ipc::Control::default() }, &none).map_err(e),
        Step::RewindOn => sess
            .apply(
                ipc::Control { run_ahead: Some(0), rewind_bytes: Some(64 << 20), rewind_seconds: Some(30), ..ipc::Control::default() },
                &none,
            )
            .map_err(e),
        Step::Rewinding => sess.set_rewinding(true).map_err(e),
        Step::Forwards => sess.set_rewinding(false).map_err(e),
        Step::SaveSlot => {
            tokio::time::timeout(Duration::from_secs(20), sess.save_state(1)).await.map_err(|_| "timed out".to_string())?.map_err(e)
        }
        Step::LoadSlot => sess.load_state(1).await.map_err(e),
        Step::Reset => sess.reset().map_err(e),
        Step::FastForward => sess.set_speed(2.0).map(|_| ()).map_err(e),
        Step::NormalSpeed => sess.set_speed(1.0).map(|_| ()).map_err(e),
    }
}

/// The share of one thread a process used over some time, in percent.
pub fn cpu_percent(from: f64, to: f64, wall: f64) -> f64 {
    if wall <= 0.0 { 0.0 } else { 100.0 * (to - from) / wall }
}

/// How busy the whole machine was between two readings of its idle and total time, in percent.
pub fn machine_percent(before: (f64, f64), after: (f64, f64)) -> f64 {
    if after.1 > before.1 { 100.0 * (1.0 - (after.0 - before.0) / (after.1 - before.1)) } else { 0.0 }
}

/// How many pictures a decoder made, from the lines it printed: each picture is a line, and the
/// header is `#` lines.
pub fn count_decoded(framecrc: &str) -> usize {
    framecrc.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).count()
}

/// Runs what the viewer received through a real decoder and counts the pictures, keeping the last
/// one.
async fn decoded_frames(ffmpeg: &str, video: &Path, shots: &str, label: &str) -> usize {
    if std::fs::metadata(video).map_or(true, |m| m.len() == 0) {
        return 0;
    }
    let mut args: Vec<String> = ["-hide_banner", "-v", "error", "-y", "-f", "h264", "-i"].iter().map(|s| s.to_string()).collect();
    args.push(video.to_string_lossy().into_owned());
    args.extend(["-map", "0:v", "-f", "framecrc", "-"].iter().map(|s| s.to_string()));
    if !shots.is_empty() {
        args.extend(["-map", "0:v", "-update", "1"].iter().map(|s| s.to_string()));
        args.push(Path::new(shots).join(format!("{label}-decoded.png")).to_string_lossy().into_owned());
    }
    let out = Command::new(ffmpeg).args(&args).stdin(Stdio::null()).stderr(Stdio::null()).output().await;
    out.map_or(0, |o| count_decoded(&String::from_utf8_lossy(&o.stdout)))
}

struct Opts {
    seconds: i64,
    ffmpeg: String,
    encoders: String,
    shots: String,
    load_limit: Duration,
    label: String,
    state: String,
    stamp: bool,
    exercise: bool,
    frames_on_card: bool,
}

/// Plays a game through the whole path to a viewer in this program.
pub fn sweep(args: &[String]) -> Result<(), String> {
    let p = parse("sweep", &[GAME_FLAGS, SWEEP_FLAGS], args)?;
    let mut g = GameFlags::from_parsed(&p);
    let o = Opts {
        seconds: p.int("seconds"),
        ffmpeg: p.text("ffmpeg"),
        encoders: p.text("encoders"),
        shots: p.text("shots"),
        load_limit: p.time("load-limit"),
        label: p.text("label"),
        state: p.text("state"),
        stamp: p.is_on("stamp"),
        exercise: p.is_on("exercise"),
        frames_on_card: p.is_on("frames-on-card"),
    };
    let out = p.text("out");
    let mut r = SweepResult {
        label: o.label.clone(),
        console: g.console.clone(),
        core: g.core_id.clone(),
        game: Path::new(&g.rom).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        ..SweepResult::default()
    };
    let rt = crate::runtime()?;
    if let Err(e) = rt.block_on(play(&mut g, &mut r, &o)) {
        r.error = e;
    }
    r.verdict = sweep_verdict(&r).to_string();
    r.load_average = load_average();
    let line = serde_json::to_string(&r).map_err(|e| e.to_string())?;
    println!("{line}");
    if !out.is_empty() {
        append_line(&out, &line)?;
    }
    Ok(())
}

async fn play(g: &mut GameFlags, r: &mut SweepResult, o: &Opts) -> Result<(), String> {
    std::fs::create_dir_all(&g.save).map_err(|e| format!("{}: {e}", g.save))?;
    if !o.state.is_empty() {
        let b = std::fs::read(&o.state).map_err(|e| format!("{}: {e}", o.state))?;
        std::fs::write(Path::new(&g.save).join("auto.state"), b).map_err(|e| e.to_string())?;
    }
    let core_id = core_id_of(&g.core_id, &g.core);
    let why = refusal_for_core(&g.rom, &g.console, &core_id);
    if !why.is_empty() {
        return Err(why);
    }
    // A 3DS game is prepared as the server prepares it.
    let work = tempfile::Builder::new().prefix("wittyplay-sweep-").tempdir().map_err(|e| e.to_string())?;
    if g.console == "3ds" {
        let t = inspect_3ds(&g.rom)?;
        if t.new_only {
            g.options = with_new_3ds(&g.options);
        }
        if t.needs_copy() {
            let out = work.path().join("game.cxi");
            t.copy_program(&g.rom, &out)?;
            g.rom = out.to_string_lossy().into_owned();
        }
    }
    let names: Vec<String> = o.encoders.split(',').map(str::to_string).collect();
    let hw: Vec<String> = names.iter().filter(|n| n.starts_with("h264_")).cloned().collect();
    let said = TailLog::default();
    crate::log::init(tracing::Level::INFO, Some(&said));
    let mgr = Manager::new(Config {
        frames_on_card: o.frames_on_card,
        rooms: Some(wittyplay_stream::direct::DirectRooms::new(g.runner.clone())),
        ffmpeg: o.ffmpeg.clone(),
        hw_encoders: hw.clone(),
        gpu_encoders: hw,
        have_encoder: Arc::new(move |n: &str| names.iter().any(|x| x == n)),
        ..Config::default()
    });
    let (load, runner_args) = g.load();
    let began = Instant::now();
    let mut opt = Options::default();
    opt.control = Some(ipc::Control { run_ahead: Some(ipc::RUN_AHEAD_AUTO), ..ipc::Control::default() });
    opt.resume = !o.state.is_empty();
    opt.user_id = 1;
    opt.item_id = 1;
    opt.title = Path::new(&g.rom).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    opt.console = g.console.clone();
    opt.core = g.core.clone();
    opt.rom = g.rom.clone();
    opt.system_dir = g.system.clone();
    opt.save_dir = g.save.clone();
    opt.gpu = g.on_card();
    opt.runner_args = runner_args;
    opt.core_id = g.core_id.clone();
    opt.core_options = load.options;
    opt.core_assets = load.assets;
    opt.load_limit = Some(o.load_limit);
    opt.no_auto_save = true;
    opt.stamp = o.stamp;
    opt.prefer_devices = pad_for(&g.console).prefer_devices;
    let sess = match mgr.start(opt).await {
        Ok(s) => s,
        Err(e) => {
            r.runner_said = tail(&said.text(), 3000);
            return Err(e.to_string());
        }
    };
    sess.set_auto_save(false);
    r.started = true;
    r.load_seconds = began.elapsed().as_secs_f64();
    let result = measure(&sess, g, r, o, &said, work.path()).await;
    sess.stop().await;
    result
}

/// What the viewer in this program has seen.
struct Viewer {
    delivered: Arc<AtomicI64>,
    audio: Arc<AtomicI64>,
    reader: tokio::task::JoinHandle<()>,
}

/// Connects a viewer over a WebSocket that goes nowhere, asking for H.264 and PCM, which go
/// straight into files FFmpeg reads.
async fn connect_viewer(sess: &Arc<Session>, video: &Path) -> Result<(Viewer, mem::MemWrite), String> {
    let (server_end, viewer_end) = mem::pair();
    let s = sess.clone();
    tokio::spawn(async move { s.serve_stream(server_end, false, None, 0).await });
    let (mut rd, mut wr) = viewer_end.split();
    let hello = Hello {
        kind: "hello".into(),
        v: STREAM_VERSION,
        app: "wittyplay-probe".into(),
        video: vec!["h264".into()],
        audio: vec!["pcm".into()],
        ..Hello::default()
    };
    let data = serde_json::to_vec(&hello).map_err(|e| e.to_string())?;
    wr.send(WsMessage { kind: WsKind::Text, data }).await.map_err(|e| e.to_string())?;
    let mut file = std::fs::File::create(video).map_err(|e| format!("{}: {e}", video.display()))?;
    let delivered = Arc::new(AtomicI64::new(0));
    let audio = Arc::new(AtomicI64::new(0));
    let (d, a) = (delivered.clone(), audio.clone());
    let reader = tokio::spawn(async move {
        let mut written = 0usize;
        while let Some(m) = rd.recv().await {
            if m.kind != WsKind::Binary || m.data.len() < 2 {
                continue;
            }
            match m.data[0] {
                WS_VIDEO if m.data.len() >= 10 => {
                    d.fetch_add(1, Ordering::Relaxed);
                    if written < KEEP_VIDEO && file.write_all(&m.data[10..]).is_ok() {
                        written += m.data.len() - 10;
                    }
                }
                WS_PCM => {
                    a.fetch_add(m.data.len() as i64 - 5, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    });
    Ok((Viewer { delivered, audio, reader }, wr))
}

struct CpuFrom {
    at: Instant,
    runner: f64,
    me: f64,
    machine: (f64, f64),
}

async fn measure(sess: &Arc<Session>, g: &GameFlags, r: &mut SweepResult, o: &Opts, said: &TailLog, work: &Path) -> Result<(), String> {
    let video = work.join("video.h264");
    let (viewer, _keep_open) = connect_viewer(sess, &video).await?;

    let resumed = !o.state.is_empty();
    let (mut games, mut encoded) = (Vec::<f64>::new(), Vec::<f64>::new());
    let (mut enc_ms, mut core_ms, mut core_ms95, mut gap99) = (Vec::<f64>::new(), Vec::<f64>::new(), Vec::<f64>::new(), Vec::<f64>::new());
    let mut gap_max = 0.0f64;
    let mut seen: HashSet<[u8; 32]> = HashSet::new();
    let mut samples = 0usize;
    let started = Instant::now();
    let limit = Duration::from_secs(u64::try_from(o.seconds).unwrap_or(0));
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(1), Duration::from_secs(1));
    let _ = sess.stats();
    let gl = GpuLoad::start();
    let mut cpu: Option<CpuFrom> = None;
    let mut i = 0usize;
    loop {
        tokio::select! {
            () = sess.done() => {
                r.ended_early = true;
                break;
            }
            _ = tick.tick() => {}
        }
        let el = started.elapsed();
        if el >= limit {
            break;
        }
        if let Some(b) = button_at(i, resumed) {
            sess.input(&input_message(ipc::INPUT_SIZE, 1 << b));
            let s = sess.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                s.input(&input_message(ipc::INPUT_SIZE, 0));
            });
        }
        if o.exercise
            && let Some(step) = step_at(i)
            && let Err(e) = do_step(sess, step).await
        {
            r.speed_note.push_str(&format!("{}: {e}; ", step_name(step)));
        }
        let st = sess.stats();
        r.size = format!("{}x{}", st.width, st.height);
        r.encoder = st.encoder.clone();
        if el > limit / 3 {
            // The first third is for caches and first-launch stalls.
            if cpu.is_none() {
                cpu = Some(CpuFrom {
                    at: Instant::now(),
                    runner: proc_cpu(sess.runner_pid()),
                    me: proc_cpu(std::process::id()),
                    machine: sys_times(),
                });
                gl.reset();
                let _ = sess.frame_times();
            }
            games.push(st.game_fps);
            encoded.push(st.encoded_fps);
            if st.encode_ms > 0.0 {
                enc_ms.push(st.encode_ms);
            }
            // Every second, as the times kept cover only the last few hundred frames.
            let ft = sess.frame_times();
            if ft.frames > 0 && cpu.as_ref().is_some_and(|c| c.at.elapsed() > Duration::from_millis(500)) {
                core_ms.push(ft.core_p50);
                core_ms95.push(ft.core_p95);
                gap99.push(ft.gap_p99);
                gap_max = gap_max.max(ft.gap_max);
                r.hitches += i64::from(ft.hitches);
            }
        }
        let (_, raw) = sess.raw_frame();
        if !raw.is_empty() {
            samples += 1;
            let mut d = [0u8; 32];
            d.copy_from_slice(&Sha256::digest(&raw));
            seen.insert(d);
        }
        i += 1;
    }
    if let Some(c) = &cpu {
        let wall = c.at.elapsed().as_secs_f64();
        r.runner_cpu = cpu_percent(c.runner, proc_cpu(sess.runner_pid()), wall);
        r.server_cpu = cpu_percent(c.me, proc_cpu(std::process::id()), wall);
        r.machine_cpu = machine_percent(c.machine, sys_times());
        let ft = sess.frame_times();
        r.transit_ms = ft.transit_p50;
        if ft.frames > 0 {
            core_ms.push(ft.core_p50);
            core_ms95.push(ft.core_p95);
            gap99.push(ft.gap_p99);
            gap_max = gap_max.max(ft.gap_max);
            r.hitches += i64::from(ft.hitches);
        }
        // The median second's median, the worst second's 95th and 99th percentiles, the longest gap.
        r.core_ms = median(&core_ms);
        r.gap_ms_max = gap_max;
        if !core_ms95.is_empty() {
            r.core_ms95 = crate::stats::largest(&core_ms95);
            r.gap_ms99 = crate::stats::largest(&gap99);
        }
    }
    (r.gpu, r.gpu_encoder) = gl.stop();
    r.encode_ms = median(&enc_ms);
    let info = sess.info();
    r.core_name = info.core;
    r.target = info.fps;
    r.renderer = info.renderer;
    r.game_fps = median(&games);
    r.encoded_fps = median(&encoded);
    r.distinct = seen.len();
    r.samples = samples;
    r.delivered = viewer.delivered.load(Ordering::Relaxed);
    r.audio_bytes = viewer.audio.load(Ordering::Relaxed);
    if r.ended_early {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let mut label = o.label.clone();
    if !o.shots.is_empty() {
        let _ = std::fs::create_dir_all(&o.shots);
        if label.is_empty() {
            label = g.core_id.clone();
        }
        let (hdr, raw) = sess.raw_frame();
        if !raw.is_empty() {
            let _ = write_png(&Path::new(&o.shots).join(format!("{label}-core.png")), hdr, &raw);
        }
    }
    sess.stop().await;
    // The viewer's end closes with the session; what it has written is all there is.
    let _ = tokio::time::timeout(Duration::from_secs(5), viewer.reader).await;
    r.decoded = decoded_frames(&o.ffmpeg, &video, &o.shots, &label).await;
    tokio::time::sleep(Duration::from_millis(100)).await; // the runner's last words reach the log just after it's done
    r.clean_exit = clean_exit(&said.text());
    r.runner_said = tail(&said.text(), 3000);
    if r.ended_early {
        return Err(format!("the game ended by itself after {}s", started.elapsed().as_secs_f64().round() as i64));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> SweepResult {
        SweepResult { started: true, delivered: 100, game_fps: 60.0, target: 60.0, distinct: 20, ..SweepResult::default() }
    }

    #[test]
    fn a_game_that_runs_well_is_ok() {
        assert_eq!(sweep_verdict(&good()), "ok");
    }

    #[test]
    fn what_is_wrong_decides_the_verdict_in_order() {
        let mut r = good();
        r.started = false;
        assert_eq!(sweep_verdict(&r), "failed");
        let mut r = good();
        r.delivered = 0;
        assert_eq!(sweep_verdict(&r), "failed");
        let mut r = good();
        r.game_fps = 0.0;
        assert_eq!(sweep_verdict(&r), "failed");
        let mut r = good();
        r.ended_early = true;
        r.distinct = 1;
        assert_eq!(sweep_verdict(&r), "failed", "a game that ended is failed before it is still");
        let mut r = good();
        r.distinct = 1;
        r.game_fps = 10.0;
        assert_eq!(sweep_verdict(&r), "ran-still");
        let mut r = good();
        r.game_fps = 53.9;
        assert_eq!(sweep_verdict(&r), "slow");
        r.game_fps = 54.0;
        assert_eq!(sweep_verdict(&r), "ok", "nine tenths of the target is enough");
    }

    #[test]
    fn a_result_is_written_with_the_names_a_comparison_reads() {
        let r = SweepResult { label: "a".into(), console: "x".into(), core_name: "Core".into(), game_fps: 59.5, ..good() };
        let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        for k in [
            "label",
            "console",
            "core",
            "coreName",
            "game",
            "started",
            "loadSeconds",
            "targetFps",
            "gameFps",
            "encodedFps",
            "distinct",
            "samples",
            "delivered",
            "decoded",
            "audioBytes",
            "encoder",
            "renderer",
            "size",
            "endedEarly",
            "cleanExit",
            "error",
            "verdict",
            "runnerSaid",
            "speedNote",
            "loadAverage",
            "runnerCpu",
            "serverCpu",
            "machineCpu",
            "gpu",
            "gpuEncoder",
            "coreMs",
            "coreMs95",
            "transitMs",
            "gapMs99",
            "gapMsMax",
            "hitches",
            "encodeMs",
        ] {
            assert!(v.get(k).is_some(), "{k} is missing");
        }
        assert_eq!(v["gameFps"], 59.5);
        let bare: serde_json::Value = serde_json::from_str(&serde_json::to_string(&good()).unwrap()).unwrap();
        assert!(bare.get("label").is_none() && bare.get("coreName").is_none(), "an empty label and core name are left out");
    }

    #[test]
    fn a_clean_exit_is_one_the_session_says_was_stopped() {
        let said = "INFO game session ended session=ab ran=3s code=\"stopped\" why=\"saved\" encoder=\"x264\"\n";
        assert!(clean_exit(said));
        assert!(clean_exit(&said.replace("\"stopped\"", "stopped")));
        assert!(!clean_exit(&said.replace("stopped", "crashed")));
        assert!(!clean_exit("nothing yet"));
        assert!(!clean_exit(&format!("WARN the runner did not stop in time; ending it\n{said}")));
        assert!(!clean_exit(&format!("WARN topic=\"runner\" the runner ended err=Ok(1)\n{said}")));
    }

    #[test]
    fn a_core_without_an_id_is_named_by_its_file() {
        assert_eq!(core_id_of("", "/cores/foo_libretro.so"), "foo");
        assert_eq!(core_id_of("", "/cores/bar.dll"), "bar");
        assert_eq!(core_id_of("given", "/cores/foo_libretro.so"), "given");
        assert_eq!(core_id_of("", ""), "");
        assert_eq!(core_id_of("", ipc::TEST_CORE), "");
    }

    #[test]
    fn the_new_console_option_is_added_to_what_is_there() {
        assert_eq!(with_new_3ds(""), format!("{NEW_3DS_OPTION}={NEW_3DS_VALUE}"));
        assert_eq!(with_new_3ds("a=b"), format!("a=b;{NEW_3DS_OPTION}={NEW_3DS_VALUE}"));
    }

    #[test]
    fn buttons_are_pressed_on_the_second_after_every_fourth_and_not_in_a_resumed_game() {
        assert_eq!(button_at(0, false), None);
        assert_eq!(button_at(1, false), Some(engine::BUTTON_START));
        assert_eq!(button_at(5, false), Some(engine::BUTTON_A));
        assert_eq!(button_at(9, false), Some(engine::BUTTON_START));
        assert_eq!(button_at(13, false), Some(engine::BUTTON_B));
        assert_eq!(button_at(17, false), Some(engine::BUTTON_START), "it goes round again");
        assert_eq!(button_at(1, true), None);
    }

    #[test]
    fn exercise_steps_come_at_their_seconds_and_each_has_a_name() {
        let all: Vec<(usize, Step)> = (0..30).filter_map(|s| step_at(s).map(|st| (s, st))).collect();
        assert_eq!(all.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![2, 6, 10, 11, 12, 14, 16, 18, 20]);
        assert_eq!(all[0].1, Step::RunAhead);
        assert_eq!(all[8].1, Step::NormalSpeed);
        assert_eq!(step_name(Step::Rewinding), step_name(Step::Forwards));
        assert_eq!(step_name(Step::FastForward), "fast forward");
    }

    #[test]
    fn processor_use_is_a_share_of_one_thread_and_the_machine_a_share_of_all() {
        assert_eq!(cpu_percent(1.0, 4.0, 6.0), 50.0);
        assert_eq!(cpu_percent(1.0, 4.0, 0.0), 0.0);
        assert_eq!(machine_percent((100.0, 400.0), (150.0, 500.0)), 50.0);
        assert_eq!(machine_percent((100.0, 400.0), (100.0, 400.0)), 0.0, "no time has passed");
    }

    #[test]
    fn decoded_pictures_are_the_lines_that_are_not_the_header() {
        let out = "#format: frame checksums\n#version: 2\n#tb 0: 1/60\n0, 0, 0, 1, 100, 0x1234\n\n0, 1, 1, 1, 100, 0x5678\n";
        assert_eq!(count_decoded(out), 2);
        assert_eq!(count_decoded(""), 0);
    }
}
