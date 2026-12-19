// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What an engine's handlers reach: the output, the players' input, and the few things the loop and
//! the handlers share. Everything here but the `Arc`s lives on the one thread that runs the engine.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use wittyplay_engine::{self as engine, AvInfo, Handlers, MAX_PORTS, MotionState, PadState, PointerState};
use wittyplay_ipc as ipc;

use crate::pads::{Pads, lock, now_nanos};
use crate::sender::{FrameSender, Out};
use crate::stamp::stamp_frame;

/// A core may make sound at the speed of the chip it emulates, millions of samples a second.
/// Nothing after this point takes that, and nobody can hear it, so it's averaged down here.
pub const AUDIO_RATE_LIMIT: f64 = 192_000.0;

/// What the reader thread keeps for the core: a pointer, every finger, and each player's motion.
#[derive(Default)]
pub struct Point {
    /// The pointer.
    pub point: PointerState,
    /// Every finger.
    pub touches: Vec<PointerState>,
    /// Each player's motion.
    pub motion: [MotionState; MAX_PORTS],
}

/// What gates what the engine calls. A runner's write looks at these, so nothing gets out past them
/// whichever way a core delivers its frames.
#[derive(Default)]
pub struct Gates {
    /// This frame's pictures aren't wanted.
    pub drop_video: Cell<bool>,
    /// This frame's sound isn't wanted.
    pub drop_audio: Cell<bool>,
    /// Replaying: rumble doesn't count.
    pub quiet: Cell<bool>,
    /// Going backwards: nobody's buttons.
    pub rewinding: Cell<bool>,
}

#[derive(Default)]
struct Thin {
    step: usize,
    held: usize,
    sum_l: i64,
    sum_r: i64,
}

/// The state the handlers and the loop share.
pub struct Runner {
    pub(crate) out: Arc<Out>,
    pub(crate) frames: Arc<FrameSender>,
    pub(crate) pads: Arc<Pads>,
    pub(crate) point: Arc<Mutex<Point>>,
    pub(crate) gates: Gates,

    pub(crate) audio: RefCell<Vec<u8>>,
    video: RefCell<Vec<u8>>,
    /// The game shut itself down.
    pub(crate) stop: Cell<bool>,
    /// A new frame rate the game has asked for.
    pub(crate) fps: Cell<f64>,
    /// These frames are only to get a core ready, and nobody should see them.
    pub(crate) muted: Cell<bool>,
    leds: RefCell<HashMap<i32, i32>>,
    rumble: RefCell<HashMap<(i32, i32), i32>>,
    thin: RefCell<Thin>,
    /// Draw the frame and input numbers into each picture.
    pub(crate) stamp: Cell<bool>,
    frame_seq: Cell<u32>,
    pub(crate) run_start: Cell<i64>,
}

impl Runner {
    /// A runner that writes to `out`.
    pub fn new(out: Arc<Out>) -> Rc<Runner> {
        Rc::new(Runner {
            out,
            frames: Arc::new(FrameSender::default()),
            pads: Arc::new(Pads::default()),
            point: Arc::new(Mutex::new(Point::default())),
            gates: Gates::default(),
            audio: RefCell::new(Vec::new()),
            video: RefCell::new(Vec::new()),
            stop: Cell::new(false),
            fps: Cell::new(0.0),
            muted: Cell::new(false),
            leds: RefCell::new(HashMap::new()),
            rumble: RefCell::new(HashMap::new()),
            thin: RefCell::new(Thin { step: 1, ..Thin::default() }),
            stamp: Cell::new(false),
            frame_seq: Cell::new(0),
            run_start: Cell::new(0),
        })
    }

    /// Writes a message, unless the frame in hand says nobody wants it.
    pub fn write(&self, t: u8, parts: &[&[u8]]) {
        if (self.gates.drop_video.get() && (t == ipc::MSG_VIDEO || t == ipc::MSG_DUPE))
            || (self.gates.drop_audio.get() && t == ipc::MSG_AUDIO)
        {
            return;
        }
        self.out.send(t, parts);
    }

    /// Sends the sound the frame made and empties what's held.
    pub(crate) fn flush_audio(&self) {
        let mut a = self.audio.borrow_mut();
        if !a.is_empty() {
            self.write(ipc::MSG_AUDIO, &[&a]);
            a.clear();
        }
    }

    /// Says what a core's sample rate comes to, and sets up anything that takes.
    pub fn audio_rate(&self, rate: f64) -> f64 {
        let mut t = self.thin.borrow_mut();
        t.step = 1;
        if rate > AUDIO_RATE_LIMIT {
            t.step = (rate / 48000.0) as usize;
            return rate / t.step as f64;
        }
        rate
    }

    /// How many samples make one now.
    pub fn audio_step(&self) -> usize {
        self.thin.borrow().step
    }

    /// Averages each run of stereo samples into one and hands each to `sink`. It can be given part of
    /// a run, and carries the rest over to the next call.
    pub fn thin_audio(&self, s: &[i16], mut sink: impl FnMut(i16)) {
        let mut t = self.thin.borrow_mut();
        for pair in s.as_chunks::<2>().0 {
            t.sum_l += pair[0] as i64;
            t.sum_r += pair[1] as i64;
            t.held += 1;
            if t.held == t.step {
                let n = t.step as i64;
                sink((t.sum_l / n) as i16);
                sink((t.sum_r / n) as i16);
                t.sum_l = 0;
                t.sum_r = 0;
                t.held = 0;
            }
        }
    }

    /// Describes the picture that's just been finished.
    pub fn timing(&self) -> ipc::FrameTiming {
        self.frame_seq.set(self.frame_seq.get().wrapping_add(1));
        let (input_seq, input_at) = self.pads.seen();
        ipc::FrameTiming { seq: self.frame_seq.get(), input_seq, input_at, run_start: self.run_start.get(), run_end: now_nanos() }
    }

    /// Tells the module something.
    pub fn event(&self, e: ipc::Event) {
        if let Ok(b) = serde_json::to_vec(&e) {
            self.write(ipc::MSG_EVENT, &[&b]);
        }
    }

    /// Sends a picture. NV12 comes packed, its planes one after the other.
    pub fn video_frame(&self, data: &[u8], w: i32, h: i32, stride: i32, format: i32) {
        if self.muted.get() || w <= 0 || h <= 0 || !engine::valid_size(format, w as usize, h as usize) {
            return;
        }
        let (wu, hu, su) = (w as usize, h as usize, stride.max(0) as usize);
        let mut v = self.video.borrow_mut();
        v.clear();
        *v = ipc::VideoHeader { width: w, height: h, format }.append(std::mem::take(&mut *v));
        if format == engine::FORMAT_NV12 {
            let n = engine::frame_size(format, wu, hu);
            if data.len() < n {
                return;
            }
            v.extend_from_slice(&data[..n]);
        } else {
            let row = wu * engine::bytes_per_pixel(format);
            if row > su || data.len() < su * hu {
                return;
            }
            for y in 0..hu {
                v.extend_from_slice(&data[y * su..y * su + row]);
            }
        }
        let tm = self.timing();
        if self.stamp.get() && format != engine::FORMAT_NV12 {
            stamp_frame(&mut v[ipc::VIDEO_HEADER_SIZE..], wu, hu, format, &tm);
        }
        self.out.send_frame(ipc::MSG_VIDEO, tm, &v);
    }

    /// A frame from a graphics card, bottom row first.
    fn video_flipped(&self, data: &[u8], w: i32, h: i32, stride: i32, format: i32) {
        // No check of drop_video here: a frame from a graphics card can arrive during the next
        // frame, and the engine has already left out any it was told nobody would see.
        if w <= 0 || h <= 0 || stride < 0 {
            return;
        }
        let (wu, hu, su) = (w as usize, h as usize, stride as usize);
        let row = wu * engine::bytes_per_pixel(format);
        if self.muted.get() || row > su || data.len() < su * hu {
            return;
        }
        let tm = self.timing();
        let stamp = self.stamp.get();
        self.frames.offer(&self.out, tm, |buf| {
            let mut buf = ipc::VideoHeader { width: w, height: h, format }.append(buf);
            for y in (0..hu).rev() {
                buf.extend_from_slice(&data[y * su..y * su + row]);
            }
            if stamp {
                stamp_frame(&mut buf[ipc::VIDEO_HEADER_SIZE..], wu, hu, format, &tm);
            }
            buf
        });
    }

    /// What an engine is given to report to: the runner's, with the control's gates around them.
    pub fn handlers(self: &Rc<Self>) -> Handlers {
        let r = Rc::clone(self);
        let video = move |data: &[u8], w: i32, h: i32, stride: i32, format: i32| {
            // No point copying what won't be sent.
            if !r.gates.drop_video.get() {
                r.video_frame(data, w, h, stride, format);
            }
        };
        let r = Rc::clone(self);
        // A frame from a graphics card can arrive during the next frame, and the engine has already
        // left out any it was told nobody would see.
        let video_ready = move |data: &[u8], w: i32, h: i32, stride: i32, format: i32| r.video_frame(data, w, h, stride, format);
        let r = Rc::clone(self);
        let video_flipped = move |data: &[u8], w: i32, h: i32, stride: i32, format: i32| r.video_flipped(data, w, h, stride, format);
        let r = Rc::clone(self);
        let dupe = move || {
            if !r.muted.get() && !r.gates.drop_video.get() {
                r.out.send_frame(ipc::MSG_DUPE, r.timing(), &[]);
            }
        };
        let r = Rc::clone(self);
        let audio = move |s: &[i16]| {
            let mut a = r.audio.borrow_mut();
            if r.audio_step() > 1 {
                r.thin_audio(s, |v| a.extend_from_slice(&(v as u16).to_le_bytes()));
            } else {
                a.reserve(s.len() * 2);
                for v in s {
                    a.extend_from_slice(&(*v as u16).to_le_bytes());
                }
            }
        };
        let r = Rc::clone(self);
        let input =
            move || -> [PadState; MAX_PORTS] { if r.gates.rewinding.get() { [PadState::default(); MAX_PORTS] } else { r.pads.poll() } };
        let point = Arc::clone(&self.point);
        let pointer = move || lock(&point).point;
        let point = Arc::clone(&self.point);
        let touches = move || lock(&point).touches.clone();
        let r = Rc::clone(self);
        let motion_offered = move || r.event(ipc::Event { kind: "motion".into(), port: -1, offered: true, ..ipc::Event::default() });
        let r = Rc::clone(self);
        let motion_wanted = move |port: i32, accel: bool, gyro: bool, hz: i32| {
            r.event(ipc::Event { kind: "motion".into(), port, accel, gyro, hz: hz.clamp(0, 1000), offered: true, ..ipc::Event::default() });
        };
        let point = Arc::clone(&self.point);
        let motion = move |port: i32| -> MotionState {
            if port < 0 || port as usize >= MAX_PORTS {
                return MotionState::default();
            }
            lock(&point).motion[port as usize]
        };
        let r = Rc::clone(self);
        let led = move |index: i32, state: i32| {
            // As rumble: cores may say it every frame, and only a change is news. A frame run again
            // to look ahead isn't news either.
            if r.gates.quiet.get() {
                return;
            }
            let mut leds = r.leds.borrow_mut();
            if (leds.get(&index) == Some(&state)) || !(0..=255).contains(&index) {
                return;
            }
            leds.insert(index, state);
            drop(leds);
            r.event(ipc::Event { kind: "led".into(), index, state, ..ipc::Event::default() });
        };
        let r = Rc::clone(self);
        let rumble = move |port: i32, effect: i32, strength: i32| {
            if r.gates.quiet.get() {
                return;
            }
            // Cores repeat this every frame, and most of it says nothing new. A motor never told
            // anything is at 0.
            let mut m = r.rumble.borrow_mut();
            let old = m.insert((port, effect), strength).unwrap_or(0);
            drop(m);
            if old == strength {
                return;
            }
            r.event(ipc::Event { kind: "rumble".into(), port, effect, strength, ..ipc::Event::default() });
        };
        let r = Rc::clone(self);
        let message = move |text: &str| r.event(ipc::Event { kind: "message".into(), text: text.into(), ..ipc::Event::default() });
        let r = Rc::clone(self);
        let log = move |level: i32, text: &str| {
            if level >= 2 {
                r.event(ipc::Event { kind: "log".into(), level, text: text.into(), ..ipc::Event::default() });
            }
        };
        let r = Rc::clone(self);
        let geometry = move |width: i32, height: i32, aspect: f64| {
            r.event(ipc::Event { kind: "geometry".into(), width, height, aspect, ..ipc::Event::default() });
        };
        let r = Rc::clone(self);
        let rotation = move |turns: i32| r.event(ipc::Event { kind: "rotation".into(), turns, ..ipc::Event::default() });
        let r = Rc::clone(self);
        let av_info = move |a: AvInfo| {
            r.fps.set(a.fps);
            let rate = r.audio_rate(a.sample_rate);
            r.event(ipc::Event {
                kind: "avinfo".into(),
                width: a.base_width,
                height: a.base_height,
                aspect: a.aspect,
                fps: a.fps,
                rate,
                ..ipc::Event::default()
            });
        };
        let r = Rc::clone(self);
        let shutdown = move || {
            r.event(ipc::Event { kind: "shutdown".into(), ..ipc::Event::default() });
            r.stop.set(true);
        };
        Handlers {
            video: Some(Box::new(video)),
            video_flipped: Some(Box::new(video_flipped)),
            video_ready: Some(Box::new(video_ready)),
            dupe: Some(Box::new(dupe)),
            audio: Some(Box::new(audio)),
            input: Some(Box::new(input)),
            pointer: Some(Box::new(pointer)),
            touches: Some(Box::new(touches)),
            motion_offered: Some(Box::new(motion_offered)),
            motion_wanted: Some(Box::new(motion_wanted)),
            motion: Some(Box::new(motion)),
            led: Some(Box::new(led)),
            rumble: Some(Box::new(rumble)),
            message: Some(Box::new(message)),
            log: Some(Box::new(log)),
            geometry: Some(Box::new(geometry)),
            rotation: Some(Box::new(rotation)),
            av_info: Some(Box::new(av_info)),
            shutdown: Some(Box::new(shutdown)),
            trace: None,
        }
    }
}
