// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A tiny game written in Rust: a square you move around a coloured field, a tone while a button is
//! held, and a counter kept in save memory. It needs no third-party core or ROM, so the whole path
//! from library to browser can be tested on any machine, including CI. A load of core
//! [`wittyplay_ipc::TEST_CORE`] runs it.

use std::collections::{BTreeMap, HashMap};

use wittyplay_engine::{
    self as engine, AvInfo, Cheats, Devices, Discs, Engine, EngineError, EngineOption, Handlers, MAX_PORTS, Options, Output, PadState,
    PortDevices, SystemInfo,
};

use crate::host::Player;

/// The picture's width.
pub const WIDTH: usize = 256;
/// The picture's height.
pub const HEIGHT: usize = 224;
/// The sound's sample rate.
pub const RATE: usize = 44100;
/// Frames a second.
pub const FPS: usize = 60;

/// How many discs the test game pretends to come on.
pub const DISCS: i32 = 2;

/// The test game.
pub struct TestCore {
    h: Handlers,
    seed: u32,
    frame: Vec<u8>,
    audio: Vec<i16>,
    /// The save memory: see [`TestCore::run`] for what each byte counts.
    saved: [u8; 16],

    // The machine state, everything a save state holds.
    x: i16,
    y: i16,
    tick: u32,
    phase: u32,
    last_pads: u16,

    // What the tests of input beyond one pad look at, outside the machine state.
    last_pad6: u16,
    motion_asked: bool,

    /// Which kind of controller is plugged in.
    device: u32,
    /// The disc in the drive: the game pretends to come on [`DISCS`].
    disc: i32,
    // The settings and cheats it takes, so that a test can see them arrive.
    inverted: bool,
    option_list: Vec<EngineOption>,
    cheats: HashMap<i32, String>,
    no_draw: bool,
    /// Every frame run.
    pub ran: u32,
    /// The frames it was asked to draw.
    pub drawn: u32,
}

impl TestCore {
    /// A core reporting to `h`.
    pub fn new(h: Handlers) -> TestCore {
        TestCore {
            h,
            seed: 0,
            frame: Vec::new(),
            audio: Vec::new(),
            saved: [0; 16],
            x: 0,
            y: 0,
            tick: 0,
            phase: 0,
            last_pads: 0,
            last_pad6: 0,
            motion_asked: false,
            device: 0,
            disc: 0,
            inverted: false,
            option_list: vec![
                EngineOption {
                    key: "test_colours".into(),
                    label: "Colours".into(),
                    category: "Picture".into(),
                    info: "Swaps the field's colours.".into(),
                    choices: vec!["normal".into(), "inverted".into()],
                    labels: vec!["Normal".into(), "Inverted".into()],
                    default: "normal".into(),
                    value: "normal".into(),
                    ..EngineOption::default()
                },
                EngineOption {
                    key: "test_speed".into(),
                    label: "Square speed".into(),
                    choices: vec!["2".into(), "4".into()],
                    default: "2".into(),
                    value: "2".into(),
                    ..EngineOption::default()
                },
            ],
            cheats: HashMap::new(),
            no_draw: false,
            ran: 0,
            drawn: 0,
        }
    }

    /// Sets what the runner was told at load: only what the core offers.
    pub fn apply_options(&mut self, values: &BTreeMap<String, String>) {
        for (k, v) in values {
            self.set_option(k, v);
        }
    }

    /// Plays a frame. The save memory records what tests need to see arrive: bytes 0-3 count presses
    /// of Start by the first player and 4-7 by the sixth; byte 8 is the most fingers seen on the
    /// screen at once; bytes 10-11 the first player's accelerometer X, in hundredths of a metre a
    /// second squared. Select lights LED 0, and A rumbles the first player's strong motor while
    /// held.
    fn step(&mut self) {
        let (mut pad, mut pad6) = (PadState::default(), PadState::default());
        if let Some(input) = self.h.input.as_mut() {
            let all: [PadState; MAX_PORTS] = input();
            pad = all[0];
            pad6 = all[5];
        }
        let pressed6 = pad6.buttons & !self.last_pad6;
        if pressed6 & (1 << engine::BUTTON_START) != 0 {
            let n = u32::from_le_bytes([self.saved[4], self.saved[5], self.saved[6], self.saved[7]]).wrapping_add(1);
            self.saved[4..8].copy_from_slice(&n.to_le_bytes());
        }
        self.last_pad6 = pad6.buttons;
        if let Some(touches) = self.h.touches.as_mut() {
            let n = touches().len().min(255) as u8;
            self.saved[8] = self.saved[8].max(n);
        }
        if !self.motion_asked && self.h.motion_wanted.is_some() {
            self.motion_asked = true;
            if let Some(offered) = self.h.motion_offered.as_mut() {
                offered();
            }
            if let Some(wanted) = self.h.motion_wanted.as_mut() {
                wanted(0, true, true, 60);
            }
        }
        if let Some(motion) = self.h.motion.as_mut() {
            let ax = motion(0).accel[0];
            if ax != 0.0 {
                let v = (ax * 100.0) as i16 as u16;
                self.saved[10..12].copy_from_slice(&v.to_le_bytes());
            }
        }
        let changed = pad.buttons ^ self.last_pads;
        if changed & (1 << engine::BUTTON_SELECT) != 0
            && let Some(led) = self.h.led.as_mut()
        {
            led(0, ((pad.buttons >> engine::BUTTON_SELECT) & 1) as i32);
        }
        const SPEED: i16 = 2;
        let (w, h) = (WIDTH as i16, HEIGHT as i16);
        if pad.buttons & (1 << engine::BUTTON_LEFT) != 0 && self.x >= SPEED {
            self.x -= SPEED;
        }
        if pad.buttons & (1 << engine::BUTTON_RIGHT) != 0 && self.x < w - 16 - SPEED {
            self.x += SPEED;
        }
        if pad.buttons & (1 << engine::BUTTON_UP) != 0 && self.y >= SPEED {
            self.y -= SPEED;
        }
        if pad.buttons & (1 << engine::BUTTON_DOWN) != 0 && self.y < h - 16 - SPEED {
            self.y += SPEED;
        }
        let pressed = pad.buttons & !self.last_pads;
        if pressed & (1 << engine::BUTTON_START) != 0 {
            let n = u32::from_le_bytes([self.saved[0], self.saved[1], self.saved[2], self.saved[3]]).wrapping_add(1);
            self.saved[0..4].copy_from_slice(&n.to_le_bytes());
        }
        let a = 1u16 << engine::BUTTON_A;
        if let Some(rumble) = self.h.rumble.as_mut() {
            if pad.buttons & a != 0 && self.last_pads & a == 0 {
                rumble(0, 0, 0xffff);
            }
            if pad.buttons & a == 0 && self.last_pads & a != 0 {
                rumble(0, 0, 0);
            }
        }
        self.last_pads = pad.buttons;
        self.tick = self.tick.wrapping_add(1);
        for code in self.cheats.values() {
            if let Some(n) = code.strip_prefix("x=")
                && let Ok(v) = n.parse::<i64>()
                && v >= 0
                && v < (WIDTH - 16) as i64
            {
                self.x = v as i16;
            }
        }
        self.ran += 1;
        if !self.no_draw {
            self.drawn += 1;
            self.draw(pad);
        }
        if let Some(video) = self.h.video.as_mut() {
            video(&self.frame, WIDTH as i32, HEIGHT as i32, (WIDTH * 4) as i32, engine::FORMAT_XRGB8888);
        }
        self.tone(pad);
        if let Some(audio) = self.h.audio.as_mut() {
            audio(&self.audio);
        }
    }

    fn draw(&mut self, pad: PadState) {
        let (r0, g0, b0) = (self.seed as u8, (self.seed >> 8) as u8, (self.seed >> 16) as u8);
        for y in 0..HEIGHT {
            let band = ((y + self.tick as usize) / 8) as u8;
            let row = &mut self.frame[y * WIDTH * 4..(y + 1) * WIDTH * 4];
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                p[0] = (b0 / 2).wrapping_add(band);
                p[1] = (g0 / 2).wrapping_add((x / 8) as u8);
                p[2] = r0 / 2;
                p[3] = 0xff;
                if self.inverted {
                    p[0] = !p[0];
                    p[1] = !p[1];
                    p[2] = !p[2];
                }
            }
        }
        // One box per RetroPad button along the top, lit while held, so a test can see which
        // buttons arrived.
        for b in 0..16usize {
            let on = pad.buttons & (1 << b) != 0;
            self.rect(4 + b * 15, 4, 12, 8, on, 0x40);
        }
        self.rect(self.x as usize, self.y as usize, 16, 16, true, 0xff);
        // A cross where the pointer is pressed, so a test can see that a touch arrived and at which
        // place.
        if let Some(pointer) = self.h.pointer.as_mut() {
            let p = pointer();
            if p.pressed {
                let x = ((p.x as i64 + 32767) * WIDTH as i64 / 65535) as usize;
                let y = ((p.y as i64 + 32767) * HEIGHT as i64 / 65535) as usize;
                self.rect(x.saturating_sub(6), y.saturating_sub(1), 12, 3, true, 0xff);
                self.rect(x.saturating_sub(1), y.saturating_sub(6), 3, 12, true, 0xff);
            }
        }
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, on: bool, off: u8) {
        let v = if on { 0xff } else { off };
        for j in y..(y + h).min(HEIGHT) {
            for i in x..(x + w).min(WIDTH) {
                let p = &mut self.frame[(j * WIDTH + i) * 4..];
                p[0] = v;
                p[1] = v;
                p[2] = v;
            }
        }
    }

    /// A square wave while any button is held, silence otherwise.
    fn tone(&mut self, pad: PadState) {
        let period = (RATE / 440) as u32;
        for pair in self.audio.as_chunks_mut::<2>().0 {
            let mut s = 0i16;
            if pad.buttons != 0 {
                s = if self.phase % period < period / 2 { -6000 } else { 6000 };
            }
            self.phase = self.phase.wrapping_add(1);
            pair[0] = s;
            pair[1] = s;
        }
    }
}

impl Engine for TestCore {
    fn system_info(&self) -> SystemInfo {
        SystemInfo {
            name: "WittyPlay test core".into(),
            version: "1".into(),
            extensions: vec!["wittytest".into()],
            ..SystemInfo::default()
        }
    }

    /// Reads the "ROM". Any non-empty file works: its checksum picks the colours, so two test games
    /// can be told apart.
    fn load_game(&mut self, path: &str) -> Result<AvInfo, EngineError> {
        let b = std::fs::read(path).map_err(|e| EngineError(format!("open {path}: {e}")))?;
        if b.is_empty() {
            return Err(EngineError("the game file is empty".into()));
        }
        self.seed = crc32fast::hash(&b);
        self.frame = vec![0; WIDTH * HEIGHT * 4];
        self.audio = vec![0; RATE / FPS * 2];
        self.x = (WIDTH / 2) as i16;
        self.y = (HEIGHT / 2) as i16;
        // Said as a core says it, at a warning's level, so that tests see what a core says arrive.
        if let Some(log) = self.h.log.as_mut() {
            log(2, "test game: loaded");
        }
        Ok(AvInfo {
            base_width: WIDTH as i32,
            base_height: HEIGHT as i32,
            max_width: WIDTH as i32,
            max_height: HEIGHT as i32,
            aspect: 4.0 / 3.0,
            fps: FPS as f64,
            sample_rate: RATE as f64,
        })
    }

    fn run(&mut self) {
        self.step();
    }

    fn reset(&mut self) {
        self.x = (WIDTH / 2) as i16;
        self.y = (HEIGHT / 2) as i16;
        self.tick = 0;
    }

    fn save_state(&mut self) -> Vec<u8> {
        let mut b = Vec::with_capacity(32);
        b.extend_from_slice(&(self.x as u16).to_le_bytes());
        b.extend_from_slice(&(self.y as u16).to_le_bytes());
        b.extend_from_slice(&self.tick.to_le_bytes());
        b.extend_from_slice(&self.saved);
        b
    }

    fn load_state(&mut self, b: &[u8]) -> bool {
        if b.len() != 8 + self.saved.len() {
            return false;
        }
        self.x = u16::from_le_bytes([b[0], b[1]]) as i16;
        self.y = u16::from_le_bytes([b[2], b[3]]) as i16;
        self.tick = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        self.saved.copy_from_slice(&b[8..]);
        true
    }

    fn save_ram(&mut self) -> Option<Vec<u8>> {
        Some(self.saved.to_vec())
    }

    fn load_save_ram(&mut self, b: &[u8]) -> bool {
        let n = b.len().min(self.saved.len());
        self.saved[..n].copy_from_slice(&b[..n]);
        true
    }

    fn close(&mut self) {}

    fn devices(&mut self) -> Option<&mut dyn Devices> {
        Some(self)
    }

    fn discs(&mut self) -> Option<&mut dyn Discs> {
        Some(self)
    }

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

impl Player for TestCore {}

impl Devices for TestCore {
    /// Offers a choice of controller, as many real cores do.
    fn controller_ports(&self) -> Vec<PortDevices> {
        let cur = if self.device == 0 { 1 } else { self.device };
        vec![PortDevices {
            port: 0,
            current: cur,
            types: vec![
                engine::DeviceType { id: 1, name: "Plain pad".into() },
                engine::DeviceType { id: 261, name: "Pad with sticks".into() },
            ],
        }]
    }

    fn set_device(&mut self, _port: i32, id: u32) {
        self.device = id;
    }
}

impl Discs for TestCore {
    fn disc(&self) -> (i32, i32) {
        (self.disc, DISCS)
    }

    /// Takes a disc the game has and nothing else.
    fn change_disc(&mut self, index: i32) -> bool {
        if !(0..DISCS).contains(&index) {
            return false;
        }
        self.disc = index;
        true
    }
}

impl Options for TestCore {
    fn options(&self) -> Vec<EngineOption> {
        self.option_list.clone()
    }

    /// Takes a value it listed and nothing else.
    fn set_option(&mut self, key: &str, value: &str) -> bool {
        let Some(o) = self.option_list.iter_mut().find(|o| o.key == key) else { return false };
        if !o.choices.iter().any(|c| c == value) {
            return false;
        }
        o.value = value.to_string();
        if key == "test_colours" {
            self.inverted = value == "inverted";
        }
        true
    }
}

impl Cheats for TestCore {
    fn cheat_reset(&mut self) {
        self.cheats.clear();
    }

    /// Takes codes of the form `x=N`, which hold the square at that place.
    fn cheat_set(&mut self, index: i32, enabled: bool, code: &str) {
        if enabled {
            self.cheats.insert(index, code.to_string());
        } else {
            self.cheats.remove(&index);
        }
    }
}

impl Output for TestCore {
    /// Told what the next frame needs.
    fn set_output(&mut self, video: bool, _audio: bool, _fast_forward: bool) {
        self.no_draw = !video;
    }
}
