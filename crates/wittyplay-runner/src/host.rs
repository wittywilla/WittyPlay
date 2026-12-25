// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The program that runs one game: it reads commands on one stream, writes frames on another and
//! paces the engine at its own frame rate. `wittyplay-game-runner` wraps it in a process; tests run
//! it directly.

use std::io::{self, Read, Write};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use wittyplay_engine::{self as engine, Engine, Handlers, MAX_PORTS, PadState, PointerState};
use wittyplay_ipc as ipc;

use crate::control::Control;
use crate::pads::{Pads, lock};
use crate::runner::{Point, Runner};
use crate::sender::Out;

/// How often a battery save is looked at. It's a comparison of a few hundred KB at most and is
/// written only if it changed, and whatever hasn't been written when a machine dies is lost.
pub const SAVE_RAM_EVERY: Duration = Duration::from_secs(5);

/// A state can't always be restored before a core has run. Some cores say so, some refuse, and some
/// accept it and then start the game from the beginning on the first frame anyway. So a state that
/// arrives before the first frame waits for a couple of frames, which nobody sees.
const EARLY_STATE_FRAMES: i32 = 2;

/// An engine the runner can play: [`Engine`], plus what a runner asks of it that the engine trait
/// has no place for.
pub trait Player: Engine {
    /// The graphics card a game draws with, or empty.
    fn renderer(&self) -> String {
        String::new()
    }
}

/// Makes the engine a load asks for. The error is what the module is told.
pub type Open<'a> = dyn FnMut(ipc::Load, Handlers) -> Result<Box<dyn Player>, String> + 'a;

/// Why a run ended.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The module closed its end.
    #[error("EOF")]
    Eof,
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

impl From<ipc::Error> for RunError {
    fn from(e: ipc::Error) -> RunError {
        match e {
            ipc::Error::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof => RunError::Eof,
            e => RunError::Other(e.to_string()),
        }
    }
}

enum Msg {
    Cmd(u8, Vec<u8>),
    End(RunError),
}

/// Plays until told to quit or until `input` closes. What goes wrong is told to the module on
/// `out` too, unless it is the module closing its end.
pub fn run<R, W>(input: R, out: W, open: &mut Open) -> Result<(), RunError>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let out = Out::new(Box::new(out));
    let r = Runner::new(Arc::clone(&out));
    let mut ctl = Control::new(Rc::clone(&r));
    let res = session(&r, &mut ctl, input, open);
    if let Err(RunError::Other(text)) = &res {
        out.send(ipc::MSG_ERROR, &[text.as_bytes()]);
    }
    out.close();
    res
}

/// What the module may say with no wait: the newest state is all that matters, so none of it
/// queues.
fn read_commands<R: Read>(input: R, pads: &Pads, point: &Mutex<Point>, tx: &SyncSender<Msg>) {
    let mut rd = ipc::Reader::new(input);
    loop {
        let (t, p) = match rd.read_message() {
            Ok(m) => m,
            Err(e) => {
                let _ = tx.send(Msg::End(e.into()));
                return;
            }
        };
        match t {
            ipc::CMD_INPUT => {
                if let Some(i) = ipc::parse_input(p).filter(|i| (i.port as usize) < MAX_PORTS) {
                    let (l2, r2) = ipc::parse_triggers(p);
                    pads.set(
                        i.port as usize,
                        PadState { buttons: i.buttons, lx: i.lx, ly: i.ly, rx: i.rx, ry: i.ry, l2, r2 },
                        ipc::input_stamp(p),
                    );
                }
            }
            ipc::CMD_POINTER => {
                if let Some((x, y, pressed)) = ipc::parse_pointer(p) {
                    let mut pt = lock(point);
                    pt.point = PointerState { x, y, pressed };
                    pt.touches.clear();
                    if pressed {
                        let first = pt.point;
                        pt.touches.push(first);
                    }
                }
            }
            ipc::CMD_TOUCHES => {
                if let Some(list) = ipc::parse_touches(p) {
                    let mut pt = lock(point);
                    pt.touches.clear();
                    for f in list.iter().filter(|f| f.pressed) {
                        pt.touches.push(PointerState { x: f.x, y: f.y, pressed: true });
                    }
                    // The pointer stays where the first finger is, or was.
                    if let Some(first) = pt.touches.first().copied() {
                        pt.point = first;
                    } else {
                        pt.point.pressed = false;
                    }
                }
            }
            ipc::CMD_MOTION => {
                if let Some(m) = ipc::parse_motion(p).filter(|m| (m.port as usize) < MAX_PORTS) {
                    lock(point).motion[m.port as usize] = engine::MotionState { accel: m.accel, gyro: m.gyro };
                }
            }
            _ => {
                if tx.send(Msg::Cmd(t, p.to_vec())).is_err() {
                    return;
                }
            }
        }
    }
}

fn next_msg(rx: &Receiver<Msg>) -> Result<(u8, Vec<u8>), RunError> {
    match rx.recv() {
        Ok(Msg::Cmd(t, p)) => Ok((t, p)),
        Ok(Msg::End(e)) => Err(e),
        Err(_) => Err(RunError::Eof),
    }
}

fn session<R>(r: &Rc<Runner>, ctl: &mut Control, input: R, open: &mut Open) -> Result<(), RunError>
where
    R: Read + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel::<Msg>(64);
    {
        let pads = Arc::clone(&r.pads);
        let point = Arc::clone(&r.point);
        thread::Builder::new()
            .name("commands".into())
            .spawn(move || read_commands(input, &pads, &point, &tx))
            .map_err(|e| RunError::Other(e.to_string()))?;
    }
    // The first command says what to play. No core is loaded before this, so the server has had
    // time to box this process in.
    let (t, p) = next_msg(&rx)?;
    if t == ipc::CMD_PROBE {
        return probe(r, &p, open);
    }
    if t != ipc::CMD_LOAD {
        return Err(RunError::Other(format!("expected a load command, got {t}")));
    }
    let load: ipc::Load = serde_json::from_slice(&p).map_err(|e| RunError::Other(e.to_string()))?;
    r.stamp.set(load.stamp);
    let mut h = r.handlers();
    if load.trace {
        let rt = Rc::clone(r);
        h.trace =
            Some(Box::new(move |text: &str| rt.event(ipc::Event { kind: "trace".into(), text: text.into(), ..ipc::Event::default() })));
    }
    let mut eng = open(load.clone(), h).map_err(RunError::Other)?;
    let res = play(r, ctl, eng.as_mut(), &load, &rx);
    r.frames.stop();
    eng.close();
    res
}

/// Gives each port the kind of controller the console prefers, when the core offers it, and returns
/// the choices for the player to show.
pub fn plug_in_devices(eng: &mut dyn Engine, prefer: &[String]) -> Vec<ipc::PortDevices> {
    let Some(d) = eng.devices() else { return Vec::new() };
    let mut out = Vec::new();
    for port in d.controller_ports() {
        let mut p = ipc::PortDevices {
            port: port.port,
            current: port.current,
            types: port.types.iter().map(|t| ipc::DeviceType { id: t.id, name: t.name.clone() }).collect(),
        };
        'search: for want in prefer {
            for t in &port.types {
                if t.name.to_lowercase().contains(want.as_str()) {
                    p.current = t.id;
                    d.set_device(port.port, t.id);
                    break 'search;
                }
            }
        }
        out.push(p);
    }
    out
}

/// How long a frame lasts, for a game of this rate shown on a screen of that one: the screen's, when
/// it's within [`ipc::DISPLAY_PACE_LIMIT`] of the game's own.
pub fn frame_period(game_fps: f64, display_hz: f64) -> Duration {
    let game_fps = if game_fps <= 0.0 { 60.0 } else { game_fps };
    let mut rate = game_fps;
    if display_hz > 0.0 && (display_hz / game_fps - 1.0).abs() <= ipc::DISPLAY_PACE_LIMIT {
        rate = display_hz;
    }
    Duration::from_nanos((1e9 / rate) as u64)
}

/// Sleeps until the next frame is due. A button pressed in the meantime ends the wait, because the
/// next frame is the one that will show it, and every moment spent here is delay nobody can get
/// back. Frames stay on the same schedule afterwards, so the game keeps its speed: this frame comes
/// a little early, and the gap after it is that much longer. Once a frame has come early, nothing
/// brings the one after it forward as well.
pub fn wait_for_frame(pads: &Pads, ctl: &Control, d: Duration, step: Duration) {
    if ctl.no_early || d > step || ctl.pace() != 1.0 {
        thread::sleep(d);
        return;
    }
    pads.wait_pressed(d);
}

/// `t` moved by a signed number of nanoseconds.
fn add_ns(t: Instant, ns: i64) -> Instant {
    if ns >= 0 { t + Duration::from_nanos(ns as u64) } else { t.checked_sub(Duration::from_nanos(ns.unsigned_abs())).unwrap_or(t) }
}

/// What the loop keeps between commands and frames.
struct Play {
    /// Waiting to be restored: a state that came before the first frame.
    held_state: Option<Vec<u8>>,
    /// A battery save that came after the held state: it goes in again once the state has, so that the state's
    /// own older copy doesn't stand.
    held_ram: Option<Vec<u8>>,
    settle: i32,
    frames_run: i32,
    /// Until the server has a viewer.
    paused: bool,
    last_save: Vec<u8>,
    next: Instant,
    /// A battery save was sent that the core couldn't take, so what the core holds isn't the
    /// player's and must never be written over it.
    save_unapplied: bool,
}

impl Play {
    /// A state still waiting to be restored is where the game really is. Saving the freshly started
    /// machine instead would overwrite someone's progress when they leave before the first frame.
    fn snapshot(&self, eng: &mut dyn Engine) -> Vec<u8> {
        match &self.held_state {
            Some(s) => s.clone(),
            None => eng.save_state(),
        }
    }

    /// Puts a battery save into the core.
    fn put_ram(&mut self, eng: &mut dyn Player, p: &[u8]) {
        if let Some(mut ram) = eng.save_ram() {
            let n = ram.len().min(p.len());
            ram[..n].copy_from_slice(&p[..n]);
            if eng.load_save_ram(&ram) {
                self.last_save = ram;
            } else {
                self.save_unapplied = true;
            }
        }
    }

    /// Handles one command; true when it was a quit.
    fn handle(&mut self, r: &Rc<Runner>, ctl: &mut Control, eng: &mut dyn Player, t: u8, p: &[u8]) -> bool {
        match t {
            ipc::CMD_SAVE_RAM => {
                if self.held_state.is_some() {
                    self.held_ram = Some(p.to_vec());
                }
                self.put_ram(eng, p);
            }
            ipc::CMD_STATE => {
                if self.frames_run < EARLY_STATE_FRAMES {
                    self.held_state = Some(p.to_vec());
                    self.settle = EARLY_STATE_FRAMES - self.frames_run;
                    r.muted.set(true);
                } else if !eng.load_state(p) {
                    r.event(ipc::Event { kind: "statefail".into(), ..ipc::Event::default() });
                }
                ctl.state_changed();
            }
            ipc::CMD_SAVE_STATE => {
                let s = self.snapshot(eng);
                r.write(ipc::MSG_STATE, &[p, &s]);
            }
            ipc::CMD_RESET => {
                eng.reset();
                ctl.state_changed();
            }
            ipc::CMD_DISC => {
                if !p.is_empty()
                    && let Some(d) = eng.discs()
                {
                    if !d.change_disc(p[0] as i32) {
                        r.event(ipc::Event {
                            kind: "message".into(),
                            text: "That disc could not be loaded.".into(),
                            ..ipc::Event::default()
                        });
                    }
                    let (index, count) = d.disc();
                    r.event(ipc::Event { kind: "disc".into(), index, count, ..ipc::Event::default() });
                }
            }
            ipc::CMD_CONTROL | ipc::CMD_OPTION | ipc::CMD_CHEATS => ctl.command(eng, t, p),
            ipc::CMD_PAUSE => {
                self.paused = !p.is_empty() && p[0] != 0;
                self.next = Instant::now();
            }
            ipc::CMD_DEVICE => {
                if let Some(d) = eng.devices()
                    && p.len() == ipc::DEVICE_SIZE
                {
                    d.set_device(p[0] as i32, u32::from_le_bytes([p[1], p[2], p[3], p[4]]));
                }
            }
            ipc::CMD_QUIT => {
                if !p.is_empty() && p[0] != 0 {
                    let s = self.snapshot(eng);
                    r.write(ipc::MSG_STATE, &[&[0u8; 4], &s]);
                }
                self.send_ram(r, eng);
                return true;
            }
            _ => {}
        }
        false
    }

    /// Sends the game's own memory, unless it isn't the player's.
    fn send_ram(&self, r: &Runner, eng: &mut dyn Player) {
        if self.save_unapplied {
            return;
        }
        if let Some(ram) = eng.save_ram() {
            r.write(ipc::MSG_SAVE_RAM, &[&ram]);
        }
    }
}

fn play(r: &Rc<Runner>, ctl: &mut Control, eng: &mut dyn Player, load: &ipc::Load, rx: &Receiver<Msg>) -> Result<(), RunError> {
    if load.probe {
        ctl.send_options(eng);
        return write_result(r);
    }
    let mut av = eng.load_game(&load.rom).map_err(|e| RunError::Other(e.0))?;
    if av.fps <= 0.0 || av.fps > 240.0 {
        av.fps = 60.0;
    }
    av.sample_rate = r.audio_rate(av.sample_rate);
    let info = eng.system_info();
    let renderer = eng.renderer();
    let (disc, discs) = eng.discs().map_or((0, 0), |d| d.disc());
    let ready = ipc::Ready {
        name: info.name,
        version: info.version,
        width: av.base_width,
        height: av.base_height,
        aspect: av.aspect,
        fps: av.fps,
        sample_rate: av.sample_rate,
        disc,
        discs,
        renderer,
        devices: plug_in_devices(eng, &load.prefer_devices),
    };
    let ready = serde_json::to_vec(&ready).map_err(|e| RunError::Other(e.to_string()))?;
    ctl.send_options(eng);
    r.write(ipc::MSG_READY, &[&ready]);

    let mut game_fps = av.fps;
    let mut frame = frame_period(game_fps, ctl.display_hz);
    ctl.frame_time = frame;
    let mut p = Play {
        held_state: None,
        held_ram: None,
        settle: 0,
        frames_run: 0,
        paused: true,
        last_save: Vec::new(),
        next: Instant::now(),
        save_unapplied: false,
    };
    let mut last_save_at = Instant::now();

    while !r.stop.get() {
        if let Some(e) = r.out.write_err() {
            return Err(RunError::Other(e.to_string()));
        }
        if p.paused && !ctl.wants_frame() {
            let (t, pl) = next_msg(rx)?;
            if p.handle(r, ctl, eng, t, &pl) {
                return Ok(());
            }
            continue;
        }
        loop {
            match rx.try_recv() {
                Ok(Msg::Cmd(t, pl)) => {
                    if p.handle(r, ctl, eng, t, &pl) {
                        return Ok(());
                    }
                }
                Ok(Msg::End(e)) => return Err(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(RunError::Eof),
            }
        }
        if p.paused && !ctl.wants_frame() {
            continue;
        }
        r.pads.looked();
        r.run_start.set(crate::pads::now_nanos());
        ctl.run_frame(eng);
        p.frames_run += 1;
        r.pads.frame_done();
        if p.settle > 0 {
            p.settle -= 1;
            if p.settle == 0 {
                let held = p.held_state.take().unwrap_or_default();
                if !eng.load_state(&held) {
                    r.event(ipc::Event { kind: "statefail".into(), ..ipc::Event::default() });
                }
                if let Some(ram) = p.held_ram.take() {
                    p.put_ram(eng, &ram);
                }
                r.muted.set(false);
                r.audio.borrow_mut().clear();
            }
        }
        let fps = r.fps.get();
        if fps > 0.0 && fps <= 240.0 {
            game_fps = fps;
            r.fps.set(0.0);
        }
        // The game's own rate, or the screen's when it's close: see `frame_period`.
        let f = frame_period(game_fps, ctl.display_hz);
        if f != frame {
            frame = f;
            ctl.frame_time = frame;
        }
        r.flush_audio();
        if last_save_at.elapsed() > SAVE_RAM_EVERY {
            last_save_at = Instant::now();
            if !p.save_unapplied
                && let Some(ram) = eng.save_ram()
                && ram != p.last_save
            {
                r.write(ipc::MSG_SAVE_RAM, &[&ram]);
                p.last_save = ram;
            }
        }
        let mut now = Instant::now();
        if p.paused {
            // A frame advanced by hand keeps to no schedule.
            if let Some(f) = eng.frame_finisher() {
                f.finish_frame(Duration::from_secs(1));
            }
            p.next = now;
            continue;
        }
        let step = Duration::from_secs_f64(frame.as_secs_f64() / ctl.pace());
        p.next = add_ns(p.next, step.as_nanos() as i64 + ctl.shift_ns);
        ctl.shift_ns = 0;
        ctl.lag = Duration::ZERO;
        // A picture the graphics card is still finishing goes out in the time before the next frame
        // is due, rather than holding the game up straight after its frame.
        if let Some(fin) = eng.frame_finisher()
            && p.next > now
        {
            fin.finish_frame(p.next - now);
            now = Instant::now();
        }
        if p.next > now {
            wait_for_frame(&r.pads, ctl, p.next - now, step);
        } else {
            let behind = now - p.next;
            ctl.lag = behind;
            if behind > 5 * frame {
                // Too far behind to catch up: the machine is overloaded.
                p.next = now;
            }
        }
    }
    // The game asked to shut down, so nothing should be lost.
    p.send_ram(r, eng);
    write_result(r)
}

fn write_result(r: &Runner) -> Result<(), RunError> {
    match r.out.write_err() {
        Some(e) => Err(RunError::Other(e.to_string())),
        None => Ok(()),
    }
}

/// Test-loads a core and says what it reports, for a server deciding whether to accept it. No game
/// is involved. The answer goes out before the core is closed, so one that can't shut down cleanly
/// has still answered.
fn probe(r: &Rc<Runner>, p: &[u8], open: &mut Open) -> Result<(), RunError> {
    let load: ipc::Load = serde_json::from_slice(p).map_err(|e| RunError::Other(e.to_string()))?;
    let mut eng = open(load, Handlers::default()).map_err(RunError::Other)?;
    let info = eng.system_info();
    let mut out = ipc::Probe {
        name: info.name,
        version: info.version,
        extensions: info.extensions,
        need_full_path: info.need_full_path,
        block_extract: info.block_extract,
        ..ipc::Probe::default()
    };
    if let Some(d) = eng.prober() {
        let more = d.probe_details();
        out.no_game = more.no_game;
        out.hw_render = more.hw_render;
        out.options = more.options;
    }
    let res = match serde_json::to_vec(&out) {
        Ok(b) => {
            r.write(ipc::MSG_PROBE, &[&b]);
            write_result(r)
        }
        Err(e) => Err(RunError::Other(e.to_string())),
    };
    eng.close();
    res
}
