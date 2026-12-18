// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One running game runner and what it has said so far: the frames, the sound, the states and the
//! events, read on threads of their own, and the ways to press buttons and ask for a state.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{ChildStdin, ExitStatus};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use wittyplay_core::traits::{runner_args, traits};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;
use wittyplay_stream::runner::{Runner, kill_runner, start_runner};

use crate::config::Config;
use crate::result::{CheckResult, OUTCOME_OK};

/// Frames recorded to compare one stretch of a game with another.
pub(crate) const REPLAY_FRAMES: usize = 30;

/// Where to tap on a touch-screen game, for menus as much as anything: the middle, then either
/// side, then lower down, all on the lower screen.
pub(crate) const TAPS: [(i16, i16); 5] = [(0, 16000), (-16000, 16000), (16000, 16000), (0, 26000), (0, 6000)];

/// The buttons pressed to get past title screens and into the game.
const SCRIPT: [u16; 12] = [
    1 << engine::BUTTON_START,
    1 << engine::BUTTON_A,
    1 << engine::BUTTON_START,
    1 << engine::BUTTON_B,
    1 << engine::BUTTON_A,
    1 << engine::BUTTON_RIGHT,
    1 << engine::BUTTON_START,
    1 << engine::BUTTON_DOWN,
    1 << engine::BUTTON_A,
    1 << engine::BUTTON_UP,
    1 << engine::BUTTON_B,
    1 << engine::BUTTON_LEFT,
];

/// What the log of a core says when a disc is refused.
const DISC_REFUSED: &str = "That disc could not be loaded.";

pub(crate) fn truncate(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

pub(crate) fn first_line(s: &str) -> String {
    let line = s.split('\n').next().unwrap_or("");
    truncate(line.trim(), 200)
}

/// The part of what a runner said that explains its end: from the crash report on, when there is
/// one.
pub(crate) fn crash_text(s: &str) -> String {
    for mark in ["Exception 0x", "SIGSEGV", "SIGILL", "SIGABRT", "fatal error:", "panic:"] {
        if let Some(i) = s.find(mark) {
            return truncate(&s[i..], 1500);
        }
    }
    if s.len() > 1500 {
        let mut from = s.len() - 1500;
        while !s.is_char_boundary(from) {
            from += 1;
        }
        return s[from..].to_string();
    }
    s.to_string()
}

/// A fast hash of a picture, to tell whether it changed. It is not for anything else.
fn hash_bytes(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ data.len() as u64;
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        let v = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 32;
    }
    for &b in chunks.remainder() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Counts the colours in a sample of the pixels, up to 256.
pub(crate) fn count_colors(data: &[u8], bpp: usize) -> usize {
    const MAX_COUNT: usize = 256;
    let px = data.len() / bpp.max(1);
    let step = (px / 3000).max(1);
    let mut seen = BTreeSet::new();
    let mut i = 0;
    while i < px {
        let v = match bpp {
            4 => u32::from_le_bytes([data[i * 4], data[i * 4 + 1], data[i * 4 + 2], data[i * 4 + 3]]) & 0xff_ffff,
            2 => u32::from(u16::from_le_bytes([data[i * 2], data[i * 2 + 1]])),
            _ => u32::from(data[i]),
        };
        seen.insert(v);
        if seen.len() >= MAX_COUNT {
            break;
        }
        i += step;
    }
    seen.len()
}

/// Counts the colours on each screen of a two-screen picture. Consoles stack them unless the core
/// lays them out side by side, which makes a picture at least twice as wide as it is high.
pub(crate) fn screen_colors(hdr: ipc::VideoHeader, data: &[u8]) -> (usize, usize) {
    let bpp = engine::bytes_per_pixel(hdr.format);
    let (w, h) = (hdr.width.max(0) as usize, hdr.height.max(0) as usize);
    if w >= 2 * h {
        let mut left = Vec::with_capacity(data.len() / 2);
        let mut right = Vec::with_capacity(data.len() / 2);
        let half = w / 2 * bpp;
        for y in 0..h {
            let row = &data[y * w * bpp..(y + 1) * w * bpp];
            left.extend_from_slice(&row[..half]);
            right.extend_from_slice(&row[half..]);
        }
        return (count_colors(&left, bpp), count_colors(&right, bpp));
    }
    let mid = h / 2 * w * bpp;
    (count_colors(&data[..mid], bpp), count_colors(&data[mid..], bpp))
}

/// Everything the reader threads learn, behind one lock.
struct Inner {
    ready: Option<ipc::Ready>,
    /// The first of: the game loaded, its load answer was unreadable, or the runner's output ended.
    ready_state: Option<Result<(), String>>,
    err_text: String,
    stderr: Vec<u8>,
    frames: usize,
    /// Frames and time while simply playing, for the frame rate.
    play_frames: usize,
    play_time: Duration,
    dupes: usize,
    changes: usize,
    blank: usize,
    sampled: usize,
    max_colors: usize,
    /// Two screens in one picture, stacked or side by side.
    dual: bool,
    screens: [usize; 2],
    last_hash: u64,
    last_frame: Option<Instant>,
    max_gap: Duration,
    gap_from: Option<Instant>,
    hdr: ipc::VideoHeader,
    last: Vec<u8>,
    best: Vec<u8>,
    best_hdr: ipc::VideoHeader,
    best_colors: usize,
    formats: BTreeSet<i32>,
    sizes: BTreeSet<(i32, i32)>,
    audio_bytes: usize,
    audio_sum: f64,
    audio_min: i16,
    audio_max: i16,
    logs: Vec<String>,
    shutdown: bool,
    state_fail: usize,
    save_ram: Vec<u8>,
    cap_n: usize,
    capped: Vec<u64>,
    state: Option<Vec<u8>>,
    trace: Option<File>,
    /// The runner's output has ended.
    done: bool,
    /// The runner has gone, and how.
    exited: bool,
    exit: Option<ExitStatus>,
    cpu_percent: f64,
}

impl Inner {
    fn new() -> Inner {
        Inner {
            ready: None,
            ready_state: None,
            err_text: String::new(),
            stderr: Vec::new(),
            frames: 0,
            play_frames: 0,
            play_time: Duration::ZERO,
            dupes: 0,
            changes: 0,
            blank: 0,
            sampled: 0,
            max_colors: 0,
            dual: false,
            screens: [0; 2],
            last_hash: 0,
            last_frame: None,
            max_gap: Duration::ZERO,
            gap_from: None,
            hdr: ipc::VideoHeader::default(),
            last: Vec::new(),
            best: Vec::new(),
            best_hdr: ipc::VideoHeader::default(),
            best_colors: 0,
            formats: BTreeSet::new(),
            sizes: BTreeSet::new(),
            audio_bytes: 0,
            audio_sum: 0.0,
            audio_min: i16::MAX,
            audio_max: i16::MIN,
            logs: Vec::new(),
            shutdown: false,
            state_fail: 0,
            save_ram: Vec::new(),
            cap_n: 0,
            capped: Vec::new(),
            state: None,
            trace: None,
            done: false,
            exited: false,
            exit: None,
            cpu_percent: 0.0,
        }
    }

    /// Counts a frame, new or repeated.
    fn tick(&mut self, h: u64) {
        let now = Instant::now();
        if let Some(from) = self.gap_from {
            let g = now.saturating_duration_since(from);
            if g > self.max_gap {
                self.max_gap = g;
            }
        }
        self.gap_from = Some(now);
        self.last_frame = Some(now);
        self.frames += 1;
        self.last_hash = h;
        if self.cap_n > 0 {
            self.capped.push(h);
            if self.capped.len() >= self.cap_n {
                self.cap_n = 0;
            }
        }
    }
}

/// A runner process, as the check sees it.
pub(crate) struct Shared {
    m: Mutex<Inner>,
    cv: Condvar,
    stdin: Mutex<ChildStdin>,
    pid: u32,
    hang: Duration,
    started: Instant,
}

/// A runner and what it has said.
pub(crate) type Proc = Arc<Shared>;

/// A picture as the runner sent it.
pub(crate) struct Picture {
    pub hdr: ipc::VideoHeader,
    pub data: Vec<u8>,
}

/// The state a check saved and the pictures that followed it, for the restart check, and the
/// first thing that went wrong, if anything did.
#[derive(Default)]
pub(crate) struct StateRun {
    pub state: Vec<u8>,
    pub after: Vec<u64>,
    pub err: Option<String>,
}

fn es(e: io::Error) -> String {
    e.to_string()
}

/// Starts a runner as a session does, with the sandbox on.
pub(crate) fn start(c: &Config, save_dir: &Path, core_id: &str) -> io::Result<Proc> {
    std::fs::create_dir_all(save_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(save_dir, std::fs::Permissions::from_mode(0o700));
    }
    // As a session does: a graphics driver needs more than a software-rendered game.
    let args: Vec<String> = runner_args(core_id).into_iter().map(String::from).collect();
    let mut memory = c.memory_mb;
    if traits(core_id).gpu {
        memory = memory.max(8192);
    }
    let Runner { mut child, stdin, stdout, stderr, job } = start_runner(&c.runner, &args, save_dir, memory)?;
    let shared = Arc::new(Shared {
        m: Mutex::new(Inner::new()),
        cv: Condvar::new(),
        stdin: Mutex::new(stdin),
        pid: child.id(),
        hang: c.hang,
        started: Instant::now(),
    });
    let err_reader = {
        let s = shared.clone();
        thread::spawn(move || s.read_stderr(stderr))
    };
    let s = shared.clone();
    thread::spawn(move || {
        s.read_messages(stdout);
        let status = child.wait().ok();
        // What the runner said last is its crash report: give the error reader a moment to finish.
        let until = Instant::now() + Duration::from_secs(1);
        while !err_reader.is_finished() && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        job.close();
        let mut g = s.lock();
        g.exit = status;
        g.exited = true;
        drop(g);
        s.cv.notify_all();
    });
    Ok(shared)
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until `f` gives something, or the time is up.
    fn wait_for<T>(&self, timeout: Duration, mut f: impl FnMut(&mut Inner) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            if let Some(v) = f(&mut g) {
                return Some(v);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            g = self.cv.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn read_stderr(&self, mut pipe: impl Read) {
        const KEEP: usize = 1 << 15;
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut g = self.lock();
            // Keep the end: cores can be chatty, and a crash report comes last.
            g.stderr.extend_from_slice(&buf[..n]);
            if g.stderr.len() > KEEP {
                let over = g.stderr.len() - KEEP;
                g.stderr.drain(..over);
            }
        }
    }

    fn set_ready(&self, state: Result<(), String>) {
        let mut g = self.lock();
        if g.ready_state.is_none() {
            g.ready_state = Some(state);
        }
        drop(g);
        self.cv.notify_all();
    }

    fn read_messages(&self, stdout: impl Read) {
        let mut rd = ipc::Reader::new(stdout);
        loop {
            let (t, b) = match rd.read_message() {
                Ok(x) => x,
                Err(e) => {
                    if !matches!(e, ipc::Error::Io(_)) {
                        self.lock().err_text = format!("the runner sent something invalid: {e}");
                        kill_runner(self.pid);
                    }
                    self.set_ready(Err("exited".into()));
                    let mut g = self.lock();
                    g.done = true;
                    drop(g);
                    self.cv.notify_all();
                    return;
                }
            };
            match t {
                ipc::MSG_READY => match serde_json::from_slice::<ipc::Ready>(b) {
                    Ok(r) => {
                        self.lock().ready = Some(r);
                        self.set_ready(Ok(()));
                    }
                    Err(e) => self.set_ready(Err(e.to_string())),
                },
                ipc::MSG_VIDEO => match ipc::parse_video(b) {
                    Ok((hdr, data)) => self.video(hdr, data),
                    Err(e) => self.lock().err_text = e.to_string(),
                },
                ipc::MSG_DUPE => {
                    let mut g = self.lock();
                    g.dupes += 1;
                    let h = g.last_hash;
                    g.tick(h);
                    drop(g);
                    self.cv.notify_all();
                }
                ipc::MSG_AUDIO => self.audio(b),
                ipc::MSG_STATE => {
                    if b.len() < 4 {
                        continue;
                    }
                    // Number 0 is the one a quit sends on its own; nothing here asked for it.
                    if u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0 {
                        let mut g = self.lock();
                        if g.state.is_none() {
                            g.state = Some(b[4..].to_vec());
                        }
                        drop(g);
                        self.cv.notify_all();
                    }
                }
                ipc::MSG_SAVE_RAM => self.lock().save_ram = b.to_vec(),
                ipc::MSG_EVENT => {
                    let Ok(e) = serde_json::from_slice::<ipc::Event>(b) else { continue };
                    let mut g = self.lock();
                    match e.kind.as_str() {
                        "log" | "message" => {
                            if g.logs.len() < 12 {
                                g.logs.push(truncate(&e.text, 240));
                            }
                        }
                        "trace" => {
                            if let Some(f) = g.trace.as_mut() {
                                let _ = writeln!(f, "{}", e.text);
                            }
                        }
                        "shutdown" => g.shutdown = true,
                        "statefail" => g.state_fail += 1,
                        _ => {}
                    }
                    drop(g);
                    self.cv.notify_all();
                }
                ipc::MSG_ERROR => self.lock().err_text = truncate(&String::from_utf8_lossy(b), 400),
                _ => {}
            }
        }
    }

    /// Looks at one frame. It runs for every frame of every game, so colours are only counted on a
    /// sample of the pixels of some frames.
    fn video(&self, hdr: ipc::VideoHeader, data: &[u8]) {
        let h = hash_bytes(data);
        let mut g = self.lock();
        g.formats.insert(hdr.format);
        g.sizes.insert((hdr.width, hdr.height));
        g.hdr = hdr;
        g.last.clear();
        g.last.extend_from_slice(data);
        if h != g.last_hash {
            g.changes += 1;
        }
        if g.frames.is_multiple_of(10) {
            let colors = count_colors(data, engine::bytes_per_pixel(hdr.format));
            g.sampled += 1;
            if colors <= 1 {
                g.blank += 1;
            }
            if colors > g.max_colors {
                g.max_colors = colors;
            }
            if g.dual {
                let (top, bottom) = screen_colors(hdr, data);
                let [t, b] = g.screens;
                g.screens = [t.max(top), b.max(bottom)];
            }
            if colors > g.best_colors {
                g.best_colors = colors;
                g.best_hdr = hdr;
                g.best.clear();
                g.best.extend_from_slice(data);
            }
        }
        g.tick(h);
        drop(g);
        self.cv.notify_all();
    }

    fn audio(&self, b: &[u8]) {
        let mut g = self.lock();
        g.audio_bytes += b.len();
        for s in b.chunks_exact(2) {
            let v = i16::from_le_bytes([s[0], s[1]]);
            g.audio_min = g.audio_min.min(v);
            g.audio_max = g.audio_max.max(v);
            g.audio_sum += f64::from(v) * f64::from(v);
        }
    }

    pub(crate) fn set_dual(&self, dual: bool) {
        self.lock().dual = dual;
    }

    pub(crate) fn set_trace(&self, f: File) {
        self.lock().trace = Some(f);
    }

    /// What the runner said when the game loaded.
    pub(crate) fn ready(&self) -> Option<ipc::Ready> {
        self.lock().ready.clone()
    }

    /// Waits for the load to finish: `Some(Ok)` when the game is up, `Some(Err)` when it could not
    /// be, `None` when time ran out.
    pub(crate) fn wait_ready(&self, timeout: Duration) -> Option<Result<(), String>> {
        self.wait_for(timeout, |g| g.ready_state.clone())
    }

    pub(crate) fn send(&self, t: u8, parts: &[&[u8]]) -> io::Result<()> {
        let mut w = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        ipc::write(&mut *w, t, parts)?;
        w.flush()
    }

    pub(crate) fn pause(&self, on: bool) -> io::Result<()> {
        self.send(ipc::CMD_PAUSE, &[&[u8::from(on)]])
    }

    pub(crate) fn press(&self, buttons: u16) -> io::Result<()> {
        let mut m = [0u8; ipc::INPUT_SIZE];
        m[1..3].copy_from_slice(&buttons.to_le_bytes());
        self.send(ipc::CMD_INPUT, &[&m])
    }

    /// Presses or lifts the stylus. Positions run from -32767 to 32767 across the picture, and on
    /// two stacked screens the touch screen is the lower half.
    pub(crate) fn touch(&self, x: i16, y: i16, pressed: bool) -> io::Result<()> {
        let mut m = [0u8; ipc::POINTER_SIZE];
        m[0] = ipc::POINTER_MARK;
        m[1] = u8::from(pressed);
        m[2..4].copy_from_slice(&x.to_le_bytes());
        m[4..6].copy_from_slice(&y.to_le_bytes());
        self.send(ipc::CMD_POINTER, &[&m])
    }

    /// Returns the next `n` frames' hashes, stopping early when the game does.
    pub(crate) fn capture(&self, n: usize, timeout: Duration) -> Vec<u64> {
        {
            let mut g = self.lock();
            g.cap_n = n;
            g.capped = Vec::new();
        }
        let _ = self.wait_for(timeout, |g| (g.cap_n == 0 || g.done).then_some(()));
        let mut g = self.lock();
        g.cap_n = 0;
        std::mem::take(&mut g.capped)
    }

    /// Pauses and waits until the runner has finished its frame. Commands are handled in order, so
    /// the answer to a state request is the proof.
    pub(crate) fn quiesce(&self) -> Result<Vec<u8>, String> {
        self.pause(true).map_err(es)?;
        self.request_state()
    }

    fn request_state(&self) -> Result<Vec<u8>, String> {
        // An answer that arrived after its request timed out.
        self.lock().state = None;
        self.send(ipc::CMD_SAVE_STATE, &[&1u32.to_le_bytes()]).map_err(es)?;
        let got = self.wait_for(Duration::from_secs(20), |g| {
            if let Some(s) = g.state.take() {
                Some(Ok(s))
            } else if g.done {
                Some(Err("the game ended".to_string()))
            } else {
                None
            }
        });
        got.unwrap_or_else(|| Err("no answer in 20 seconds".to_string()))
    }

    /// Runs the game for a number of frames, pressing buttons, and stops early if it dies or
    /// hangs. Counting frames rather than seconds means a busy machine sees the same stretch of the
    /// game as an idle one, only more slowly; the wall-clock limit is there for a game too slow to
    /// ever get there. True means it hung.
    pub(crate) fn play(&self, frames: usize, limit: Duration, step: &mut usize) -> bool {
        let first = {
            let mut g = self.lock();
            g.last_frame = Some(Instant::now());
            g.gap_from = None;
            g.frames
        };
        let began = Instant::now();
        let hung = self.play_frames(frames, Instant::now() + limit, first, step);
        let mut g = self.lock();
        let ran = g.frames - first;
        g.play_frames += ran;
        g.play_time += began.elapsed();
        hung
    }

    fn play_frames(&self, frames: usize, deadline: Instant, first: usize, step: &mut usize) -> bool {
        const HOLD: usize = 12;
        const GAP: usize = 66; // in frames
        let dual = self.lock().dual;
        let mut pressed = false;
        let mut next_press = first;
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            let (now, quiet, done) = {
                let g = self.lock();
                (g.frames, g.last_frame.map_or(Duration::ZERO, |t| t.elapsed()), g.done)
            };
            if done {
                return false;
            }
            if now - first >= frames {
                break;
            }
            if now >= next_press {
                if pressed {
                    let _ = self.press(0);
                    if dual {
                        let t = TAPS[*step % TAPS.len()];
                        let _ = self.touch(t.0, t.1, false);
                    }
                    next_press = now + GAP;
                } else {
                    let _ = self.press(SCRIPT[*step % SCRIPT.len()]);
                    if dual && *step % 2 == 1 {
                        let t = TAPS[*step % TAPS.len()];
                        let _ = self.touch(t.0, t.1, true);
                    }
                    *step += 1;
                    next_press = now + HOLD;
                }
                pressed = !pressed;
            }
            if quiet > self.hang {
                return true;
            }
        }
        if pressed {
            let _ = self.press(0);
            if dual {
                let _ = self.touch(0, 0, false);
            }
        }
        false
    }

    /// Proves a state restores: it saves, records what follows, goes back and sees whether the same
    /// pictures come again. Then it replays with buttons held, which shows whether input reaches
    /// the game. It returns the state and the pictures that followed it, for the restart check.
    pub(crate) fn state_check(&self, r: &mut CheckResult, frame_time: Duration) -> StateRun {
        let timeout = Duration::from_secs(10) + frame_time * (REPLAY_FRAMES as u32 * 4);
        let _ = self.press(0);
        // A frame or two for the release to reach the game, or the replay starts with the buttons
        // in a different state from the recording.
        self.capture(2, timeout);
        let state = match self.quiesce() {
            Ok(s) => s,
            Err(e) => return StateRun { err: Some(e), ..StateRun::default() },
        };
        r.state_size = state.len();
        let _ = self.pause(false);
        if state.is_empty() {
            return StateRun::default();
        }
        let after = self.capture(REPLAY_FRAMES, timeout);
        let err = self.replay(r, &state, &after, timeout).err();
        StateRun { state, after, err }
    }

    fn replay(&self, r: &mut CheckResult, state: &[u8], after: &[u64], timeout: Duration) -> Result<(), String> {
        self.quiesce()?;
        let failed = self.failed_loads();
        self.send(ipc::CMD_STATE, &[state]).map_err(es)?;
        let _ = self.pause(false);
        let again = self.capture(REPLAY_FRAMES, timeout);
        r.state_loaded = self.failed_loads() == failed && !again.is_empty();
        r.state_replay = match_frames(after, &again);

        // The same stretch with a button held. Anything different on screen came from it.
        let tries: [(&str, u16); 6] = [
            ("start", 1 << engine::BUTTON_START),
            ("a", 1 << engine::BUTTON_A),
            ("right", 1 << engine::BUTTON_RIGHT),
            ("b", 1 << engine::BUTTON_B),
            ("down", 1 << engine::BUTTON_DOWN),
            ("up", 1 << engine::BUTTON_UP),
        ];
        for (name, buttons) in tries {
            if r.state_replay < 0.9 {
                break; // the game doesn't replay exactly, so a difference would prove nothing
            }
            self.quiesce()?;
            let _ = self.press(buttons);
            self.send(ipc::CMD_STATE, &[state]).map_err(es)?;
            let _ = self.pause(false);
            let held = self.capture(REPLAY_FRAMES, timeout);
            if !held.is_empty() && match_frames(after, &held) < 0.97 {
                r.input_reacts = name.to_string();
                break;
            }
        }
        if self.lock().dual && r.state_replay >= 0.9 {
            // And a press on the touch screen.
            self.quiesce()?;
            let _ = self.press(0);
            let _ = self.touch(TAPS[0].0, TAPS[0].1, true);
            self.send(ipc::CMD_STATE, &[state]).map_err(es)?;
            let _ = self.pause(false);
            let held = self.capture(REPLAY_FRAMES, timeout);
            r.touch_reacts = !held.is_empty() && match_frames(after, &held) < 0.97;
            let _ = self.touch(TAPS[0].0, TAPS[0].1, false);
        }
        self.quiesce()?;
        let _ = self.press(0);
        let _ = self.send(ipc::CMD_STATE, &[state]);
        let _ = self.pause(false);
        Ok(())
    }

    /// Whether the game's log has said a disc was refused.
    pub(crate) fn disc_refused(&self) -> bool {
        self.lock().logs.iter().any(|l| l == DISC_REFUSED)
    }

    pub(crate) fn failed_loads(&self) -> usize {
        self.lock().state_fail
    }

    pub(crate) fn frames(&self) -> usize {
        self.lock().frames
    }

    pub(crate) fn shut_down(&self) -> bool {
        self.lock().shutdown
    }

    /// Waits for the process, up to a limit.
    pub(crate) fn wait_exit(&self, d: Duration) -> bool {
        self.wait_for(d, |g| g.exited.then_some(())).is_some()
    }

    /// Whether the runner ended with a failure (it must have gone already).
    pub(crate) fn exit_failed(&self) -> bool {
        self.lock().exit.is_some_and(|s| !s.success())
    }

    /// Ends the runner and waits for it to be gone.
    pub(crate) fn kill(&self) {
        if !self.lock().exited {
            kill_runner(self.pid);
        }
        self.wait_exit(Duration::from_secs(60));
    }

    /// Whether the runner's output has ended: it has gone, or is going.
    pub(crate) fn ended(&self) -> bool {
        self.lock().done
    }

    pub(crate) fn saved_ram(&self) -> Vec<u8> {
        self.lock().save_ram.clone()
    }

    /// The most memory the runner has held so far, in MB, where this system says; and what it has
    /// used of the processor, which `fill` puts in the result.
    pub(crate) fn usage_mb(&self) -> f64 {
        let u = wittyplay_hostsandbox::peak::usage(self.pid);
        let total = self.started.elapsed().as_secs_f64();
        if total > 0.0 {
            self.lock().cpu_percent = 100.0 * u.cpu_seconds / total;
        }
        u.peak_mb
    }

    /// Turns how a runner ended into a sentence.
    pub(crate) fn crash_reason(&self) -> String {
        let g = self.lock();
        if !g.err_text.is_empty() {
            return g.err_text.clone();
        }
        let text = String::from_utf8_lossy(&g.stderr).into_owned();
        let has = |s: &str| text.contains(s);
        if has("Exception 0xc0000005") || has("SIGSEGV") || has("signal arrived during") {
            return "the core crashed: it touched memory it does not own".into();
        }
        if has("Exception 0xc00000fd") || has("stack overflow") {
            return "the core crashed: it ran out of stack".into();
        }
        if has("Exception 0xc000001d") || has("SIGILL") {
            return "the core crashed: an instruction this processor doesn't have".into();
        }
        if has("out of memory") {
            return "ran out of memory".into();
        }
        if let Some(i) = text.find("panic:") {
            return format!("the runner panicked: {}", first_line(&text[i..]));
        }
        match g.exit {
            Some(st) if !st.success() => format!("the runner ended: {st}"),
            _ => "the runner ended without saying why".into(),
        }
    }

    /// The last picture, or the most colourful one when the last is blank.
    pub(crate) fn shot_picture(&self) -> Picture {
        let g = self.lock();
        if g.last.is_empty() || count_colors(&g.last, engine::bytes_per_pixel(g.hdr.format)) <= 1 {
            return Picture { hdr: g.best_hdr, data: g.best.clone() };
        }
        Picture { hdr: g.hdr, data: g.last.clone() }
    }

    /// The picture on screen now.
    pub(crate) fn current_picture(&self) -> Picture {
        let g = self.lock();
        Picture { hdr: g.hdr, data: g.last.clone() }
    }

    /// Copies what the process said into the result.
    pub(crate) fn fill(&self, r: &mut CheckResult) {
        let g = self.lock();
        r.frames = g.frames;
        r.dupes = g.dupes;
        r.changes = g.changes;
        r.max_colors = g.max_colors;
        if g.dual {
            r.screens = Some(g.screens);
        }
        r.max_gap_ms = i64::try_from(g.max_gap.as_millis()).unwrap_or(i64::MAX);
        r.width = g.hdr.width;
        r.height = g.hdr.height;
        r.format = g.hdr.format;
        r.sizes = g.sizes.len();
        r.formats = g.formats.iter().copied().collect();
        if g.sampled > 0 {
            r.blank_percent = 100.0 * g.blank as f64 / g.sampled as f64;
        }
        if !g.play_time.is_zero() {
            r.fps = g.play_frames as f64 / g.play_time.as_secs_f64();
        }
        if r.sample_rate > 0.0 && g.frames > 0 && r.target_fps > 0.0 {
            // Sound per frame, so a slow machine doesn't look like a sound problem.
            r.audio_ratio = g.audio_bytes as f64 / 4.0 / (r.sample_rate * g.frames as f64 / r.target_fps);
        }
        if g.audio_bytes > 0 {
            r.audio_peak = i32::from(g.audio_max).max(-i32::from(g.audio_min));
            r.audio_rms = rms(g.audio_sum, (g.audio_bytes / 2) as i64);
        }
        r.save_ram = g.save_ram.len();
        r.log.extend(g.logs.iter().cloned());
        if r.outcome != OUTCOME_OK {
            r.stderr = crash_text(&String::from_utf8_lossy(&g.stderr));
        }
        if let Some(st) = g.exit {
            r.exit_code = st.code().unwrap_or(-1);
        }
        r.cpu_percent = g.cpu_percent;
    }
}

fn rms(sum: f64, n: i64) -> f64 {
    if n == 0 { 0.0 } else { (sum / n as f64).sqrt() }
}

/// How much of one recording of frames is the same as another, 0 to 1.
pub(crate) fn match_frames(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let same = a.iter().zip(b).filter(|(x, y)| x == y).count();
    same as f64 / a.len().max(b.len()) as f64
}

/// [`match_frames`] with one recording slid up to `n` frames against the other.
pub(crate) fn best_match(a: &[u64], b: &[u64], n: usize) -> f64 {
    let mut best = match_frames(a, b);
    for i in 1..=n {
        if i < a.len() {
            best = best.max(match_frames(&a[i..], b));
        }
        if i < b.len() {
            best = best.max(match_frames(a, &b[i..]));
        }
    }
    best
}
