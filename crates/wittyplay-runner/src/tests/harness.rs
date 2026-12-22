// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A machine whose whole state is a frame number, and a host run on pipes that collects what it
//! says.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wittyplay_engine::{self as engine, AvInfo, Cheats, Engine, EngineError, EngineOption, Handlers, Options, Output, SystemInfo};
use wittyplay_ipc as ipc;

use super::pipe::{PipeWriter, pipe};
use crate::host::{Player, run};

/// What the test chooses before the game starts.
#[derive(Default, Clone)]
pub struct Cfg {
    pub fail_load: bool,
    /// The frame rate the core reports; 0 is 120.
    pub fps: f64,
    pub no_states: bool,
    pub big: usize,
}

/// What the game's thread writes while the test looks.
#[derive(Default)]
pub struct Live {
    pub option: String,
    pub cheats: HashMap<i32, String>,
    pub slow_state: Duration,
}

#[derive(Default)]
pub struct Shared {
    pub cfg: Cfg,
    pub live: Mutex<Live>,
}

impl Shared {
    pub fn new(cfg: Cfg, option: &str) -> Arc<Shared> {
        Arc::new(Shared { cfg, live: Mutex::new(Live { option: option.into(), ..Live::default() }) })
    }
}

/// The counter draws its frame number as the first four bytes of its picture. It makes what a
/// control did easy to see.
pub struct Counter {
    pub h: Handlers,
    pub n: u32,
    pub shared: Arc<Shared>,
    pub drawn: u32,
    pub video_off: bool,
}

impl Counter {
    pub fn new(h: Handlers, shared: Arc<Shared>) -> Counter {
        Counter { h, n: 0, shared, drawn: 0, video_off: false }
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Live> {
        self.shared.live.lock().unwrap()
    }
}

impl Engine for Counter {
    fn system_info(&self) -> SystemInfo {
        SystemInfo { name: "counter".into(), ..SystemInfo::default() }
    }
    fn load_game(&mut self, _path: &str) -> Result<AvInfo, EngineError> {
        Ok(AvInfo {
            base_width: 2,
            base_height: 1,
            fps: if self.shared.cfg.fps > 0.0 { self.shared.cfg.fps } else { 120.0 },
            sample_rate: 44100.0,
            ..AvInfo::default()
        })
    }
    fn run(&mut self) {
        if let Some(i) = self.h.input.as_mut() {
            i();
        }
        self.n += 1;
        if !self.video_off {
            self.drawn += 1;
        }
        let mut f = [0u8; 8];
        f[..4].copy_from_slice(&self.n.to_le_bytes());
        if let Some(v) = self.h.video.as_mut() {
            v(&f, 2, 1, 8, engine::FORMAT_XRGB8888);
        }
        if let Some(a) = self.h.audio.as_mut() {
            a(&[1, 1]);
        }
    }
    fn reset(&mut self) {
        self.n = 0;
    }
    fn save_state(&mut self) -> Vec<u8> {
        if self.shared.cfg.no_states {
            return Vec::new();
        }
        let slow = self.live().slow_state;
        thread::sleep(slow);
        let mut b = vec![0u8; 4 + self.shared.cfg.big];
        b[..4].copy_from_slice(&self.n.to_le_bytes());
        b
    }
    fn load_state(&mut self, b: &[u8]) -> bool {
        if self.shared.cfg.fail_load || b.len() < 4 {
            return false;
        }
        self.n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        true
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        None
    }
    fn close(&mut self) {}
    fn options(&mut self) -> Option<&mut dyn Options> {
        Some(self)
    }
    fn cheats(&mut self) -> Option<&mut dyn Cheats> {
        Some(self)
    }
    fn output(&mut self) -> Option<&mut dyn Output> {
        Some(self)
    }
}

impl Player for Counter {}

impl Options for Counter {
    fn options(&self) -> Vec<EngineOption> {
        let v = self.live().option.clone();
        vec![EngineOption {
            key: "k".into(),
            label: "K".into(),
            choices: vec!["a".into(), "b".into()],
            value: v,
            ..EngineOption::default()
        }]
    }
    fn set_option(&mut self, key: &str, value: &str) -> bool {
        if key == "k" && (value == "a" || value == "b") {
            self.live().option = value.into();
            return true;
        }
        false
    }
}

impl Cheats for Counter {
    fn cheat_reset(&mut self) {
        self.live().cheats = HashMap::new();
    }
    fn cheat_set(&mut self, i: i32, on: bool, code: &str) {
        if on {
            self.live().cheats.insert(i, code.into());
        }
    }
}

impl Output for Counter {
    fn set_output(&mut self, video: bool, _audio: bool, _ff: bool) {
        self.video_off = !video;
    }
}

/// What the host has said so far.
#[derive(Default)]
pub struct Seen {
    pub frames: Vec<u32>,
    pub audio: usize,
    pub events: Vec<ipc::Event>,
    pub ready: bool,
    pub ended: bool,
}

/// Runs a host on pipes, collecting what it says.
pub struct Harness {
    pub inw: Option<PipeWriter>,
    pub seen: Arc<Mutex<Seen>>,
    reader: Option<JoinHandle<()>>,
}

pub fn wait_until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    f()
}

impl Harness {
    pub fn new(shared: Arc<Shared>) -> Harness {
        let (in_r, in_w) = pipe();
        let (out_r, out_w) = pipe();
        thread::spawn(move || {
            let _ = run(in_r, out_w, &mut |_l, hd| Ok(Box::new(Counter::new(hd, shared.clone()))));
        });
        let seen = Arc::new(Mutex::new(Seen::default()));
        let s2 = seen.clone();
        let reader = thread::spawn(move || {
            let mut rd = ipc::Reader::new(out_r);
            while let Ok((m, p)) = rd.read_message() {
                let mut s = s2.lock().unwrap();
                match m {
                    ipc::MSG_READY => s.ready = true,
                    ipc::MSG_VIDEO => {
                        if let Ok((_, d)) = ipc::parse_video(p) {
                            s.frames.push(u32::from_le_bytes([d[0], d[1], d[2], d[3]]));
                        }
                    }
                    ipc::MSG_AUDIO => s.audio += 1,
                    ipc::MSG_EVENT => {
                        if let Ok(e) = serde_json::from_slice::<ipc::Event>(p) {
                            s.events.push(e);
                        }
                    }
                    _ => {}
                }
            }
            s2.lock().unwrap().ended = true;
        });
        let mut h = Harness { inw: Some(in_w), seen, reader: Some(reader) };
        h.send(ipc::CMD_LOAD, &ipc::Load { core: "x".into(), ..ipc::Load::default() });
        assert!(wait_until(5, || h.seen.lock().unwrap().ready), "no ready message");
        h
    }

    pub fn send<T: serde::Serialize>(&mut self, t: u8, v: &T) {
        let b = serde_json::to_vec(v).unwrap();
        self.send_raw(t, &b);
    }

    pub fn send_raw(&mut self, t: u8, b: &[u8]) {
        ipc::write(self.inw.as_mut().unwrap(), t, &[b]).expect("the host stopped listening");
    }

    pub fn pause(&mut self, on: bool) {
        self.send_raw(ipc::CMD_PAUSE, &[on as u8]);
    }

    /// Lets the game run for a while and returns the frames shown and the audio messages.
    pub fn run_for(&self, d: Duration) -> (Vec<u32>, usize) {
        {
            let mut s = self.seen.lock().unwrap();
            s.frames.clear();
            s.audio = 0;
        }
        thread::sleep(d);
        let s = self.seen.lock().unwrap();
        (s.frames.clone(), s.audio)
    }

    /// Waits for some frames, however busy the machine is, and returns them with how many lots of
    /// sound came with them.
    pub fn collect(&self, n: usize) -> (Vec<u32>, usize) {
        {
            let mut s = self.seen.lock().unwrap();
            s.frames.clear();
            s.audio = 0;
        }
        wait_until(20, || self.seen.lock().unwrap().frames.len() >= n);
        let s = self.seen.lock().unwrap();
        (s.frames.clone(), s.audio)
    }

    pub fn wait_event(&self, kind: &str) -> Option<ipc::Event> {
        wait_until(20, || self.find_event(kind).is_some());
        self.find_event(kind)
    }

    pub fn wait_frame(&self, want: impl Fn(u32) -> bool) {
        assert!(wait_until(3, || self.seen.lock().unwrap().frames.iter().any(|f| want(*f))), "that frame never came");
    }

    pub fn find_event(&self, kind: &str) -> Option<ipc::Event> {
        self.seen.lock().unwrap().events.iter().rev().find(|e| e.kind == kind).cloned()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(w) = self.inw.as_mut() {
            let _ = ipc::write(w, ipc::CMD_QUIT, &[&[0u8]]);
        }
        let seen = self.seen.clone();
        let stopped = wait_until(5, || seen.lock().unwrap().ended);
        self.inw = None;
        if let Some(r) = self.reader.take()
            && stopped
        {
            let _ = r.join();
        }
        if !thread::panicking() {
            assert!(stopped, "the host didn't stop");
        }
    }
}
