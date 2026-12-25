// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How a running game is steered, and what it can report. Only the session's owner gets here, and
//! everything arriving is held to the limits the server set when the game started.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use wittyplay_ipc as ipc;

pub use crate::gpu::EncodeStats;

use crate::error::Error;
use crate::forgame::with_fixed;
use crate::session::{Session, read_limited, write_atomic};
use crate::truncate;
use wittyplay_core::folder::SafeDir;

/// The most a save slot number a person may use.
pub const MAX_SLOT: i32 = ipc::MAX_STATE_SLOT;
/// The state from before the last load.
pub const SLOT_UNDO: i32 = ipc::SLOT_UNDO;
/// The automatic save that the last "start over" would otherwise have lost.
pub const SLOT_PREV_AUTO: i32 = ipc::SLOT_PREV_AUTO;
/// The oldest of the automatic saves kept from starting over.
pub const SLOT_PREV_AUTO_LAST: i32 = ipc::SLOT_PREV_AUTO_LAST;
/// The first of the earlier battery (in-game) saves set aside, listed with the saves.
pub const SLOT_BATTERY_FIRST: i32 = 200;
/// The last of them: with all taken, the oldest makes way.
pub const SLOT_BATTERY_LAST: i32 = 209;

/// How much one account may keep for one game.
pub const MAX_SAVE_BYTES: u64 = 4 << 30;

/// The longest name a save state may have.
pub const MAX_SLOT_NAME_RUNES: usize = 80;

/// What the runner may say about its options is bounded: it can't be trusted on this any more than
/// on anything else, and these get stored and shown.
const MAX_OFFERED: usize = 1024;
const MAX_OFFERED_CHOICE: usize = 512;
const MAX_OFFERED_TEXT: usize = 300;
const MAX_OFFERED_INFO: usize = 1000;

#[derive(Default)]
pub(crate) struct StatSample {
    at: Option<Instant>,
    enc: i64,
    bytes: i64,
    enc_ns: i64,
    fps: f64,
    kbps: f64,
    enc_ms: f64,
}

pub(crate) struct CtlInner {
    pub speed: f64,
    /// What the settings last asked for.
    pub want: ipc::Control,
    pub options: Vec<ipc::CoreOption>,
    pub run: ipc::RunStats,
    prev: StatSample,
}

/// The session's side of the runner's controls.
pub(crate) struct ControlState {
    pub inner: Mutex<CtlInner>,
    /// Going backwards, which may mean no new pictures for a while.
    pub rewinding: AtomicBool,
    pub options_set: tokio::sync::watch::Sender<bool>,
    pub no_auto_save: AtomicBool,
    pub frames_in: AtomicI64,
    pub frames_fed: AtomicI64,
    pub dropped: AtomicI64,
    pub frame_pend: AtomicBool,
    pub bytes_out: AtomicI64,
    /// Things to tell whoever started it, found while starting.
    pub extra_notices: Mutex<Vec<String>>,
}

impl ControlState {
    pub(crate) fn new() -> ControlState {
        ControlState {
            inner: Mutex::new(CtlInner {
                speed: 1.0,
                want: ipc::Control::default(),
                options: Vec::new(),
                run: ipc::RunStats::default(),
                prev: StatSample::default(),
            }),
            rewinding: AtomicBool::new(false),
            options_set: tokio::sync::watch::channel(false).0,
            no_auto_save: AtomicBool::new(false),
            frames_in: AtomicI64::new(0),
            frames_fed: AtomicI64::new(0),
            dropped: AtomicI64::new(0),
            frame_pend: AtomicBool::new(false),
            bytes_out: AtomicI64::new(0),
            extra_notices: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, CtlInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What the player's on-screen numbers show. Reading it does no work beyond a few counters, and
/// only a client that shows them asks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// Frames the game ran each second.
    #[serde(rename = "gameFps")]
    pub game_fps: f64,
    /// Frames the runner sent each second.
    #[serde(rename = "sentFps")]
    pub sent_fps: f64,
    /// Frames left out in the last second.
    pub skipped: i32,
    /// Frames the encoder finished each second.
    #[serde(rename = "encodedFps")]
    pub encoded_fps: f64,
    /// Time to encode a frame.
    #[serde(rename = "encodeMs")]
    pub encode_ms: f64,
    /// What's being sent, over the last second.
    pub kbps: f64,
    /// Frames an encoder never got, since the start.
    #[serde(rename = "droppedFrames")]
    pub dropped_frames: i64,
    /// The picture's width.
    pub width: i32,
    /// The picture's height.
    pub height: i32,
    /// The core's name.
    pub core: String,
    /// The encoder in use.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub encoder: String,
    /// How fast the game runs.
    pub speed: f64,
    /// Whether the game is paused.
    pub paused: bool,
    /// How much a rewind keeps.
    #[serde(rename = "rewindBytes", default, skip_serializing_if = "is_zero64")]
    pub rewind_bytes: i64,
    /// How many frames a rewind keeps.
    #[serde(rename = "rewindFrames", default, skip_serializing_if = "is_zero32")]
    pub rewind_frames: i32,
}

fn is_zero64(v: &i64) -> bool {
    *v == 0
}
fn is_zero32(v: &i32) -> bool {
    *v == 0
}

impl Session {
    pub(crate) fn note_frame(&self, size_changed: bool, hdr: ipc::VideoHeader) {
        self.ctl.frames_in.fetch_add(1, Ordering::Relaxed);
        if size_changed {
            // What's drawn on the viewer's device needs the game's real pixels, which aren't always
            // what the core first said, and the video may be scaled on its way there.
            let e = ipc::Event { kind: "frame".into(), width: hdr.width, height: hdr.height, ..ipc::Event::default() };
            if let Ok(b) = serde_json::to_vec(&e) {
                self.broadcast_event(&b);
            }
        }
        if self.ctl.frame_pend.swap(true, Ordering::AcqRel) {
            self.ctl.dropped.fetch_add(1, Ordering::Relaxed); // the last one was replaced before it reached the encoder
        }
    }

    /// Reports the session's numbers since the last time anyone asked.
    pub fn stats(&self) -> Stats {
        let mut c = self.ctl.lock();
        let now = Instant::now();
        let (enc, enc_ns, bytes) = (
            self.stats.all_frames.load(Ordering::Relaxed),
            self.stats.all_us.load(Ordering::Relaxed) * 1000,
            self.ctl.bytes_out.load(Ordering::Relaxed),
        );
        let p = &mut c.prev;
        if let Some(at) = p.at {
            let dt = now.duration_since(at).as_secs_f64();
            if dt >= 0.25 {
                p.fps = (enc - p.enc) as f64 / dt;
                p.kbps = (bytes - p.bytes) as f64 * 8.0 / 1000.0 / dt;
                if enc - p.enc > 0 {
                    p.enc_ms = (enc_ns - p.enc_ns) as f64 / (enc - p.enc) as f64 / 1e6;
                }
            }
        }
        p.at = Some(now);
        (p.enc, p.enc_ns, p.bytes) = (enc, enc_ns, bytes);
        let (fps, enc_ms, kbps) = (p.fps, p.enc_ms, p.kbps);
        let mut speed = c.speed;
        let mut run = c.run.clone();
        drop(c);
        let (mut w, mut h, paused, core, enc0) = {
            let v = self.view();
            (v.info.width, v.info.height, v.paused, v.info.name.clone(), v.enc_name.clone())
        };
        {
            let f = self.frames();
            if f.frame_hdr.width > 0 {
                (w, h) = (f.frame_hdr.width, f.frame_hdr.height);
            }
        }
        if speed == 0.0 {
            speed = 1.0;
        }
        if paused {
            // a paused runner reports nothing, and what it last said is out of date
            (run.ran, run.shown, run.skipped) = (0, 0, 0);
        }
        Stats {
            game_fps: run.ran as f64,
            sent_fps: run.shown as f64,
            skipped: run.skipped,
            encoded_fps: fps,
            encode_ms: enc_ms,
            kbps,
            dropped_frames: self.ctl.dropped.load(Ordering::Relaxed),
            width: w,
            height: h,
            core,
            encoder: enc0,
            speed,
            paused,
            rewind_bytes: run.rewind_bytes,
            rewind_frames: run.rewind_frames,
        }
    }

    /// How long a frame lasts on the wire: the real time since the last one. Frame skip and
    /// fast-forward change the rate, and a stream whose clock runs slow makes a browser's buffer grow.
    pub(crate) fn au_duration(&self, codec: &str) -> Duration {
        let last = if codec == "vp8" { &self.last_au_vp8 } else { &self.last_au_h264 };
        let now = crate::unix_nanos();
        let prev = last.swap(now, Ordering::Relaxed);
        let fps = self.view().info.fps;
        let nominal = Duration::from_secs_f64(if fps > 0.0 { 1.0 / fps } else { 1.0 / 60.0 });
        if prev == 0 {
            return nominal;
        }
        let d = Duration::from_nanos((now - prev).max(0) as u64);
        if d < Duration::from_millis(1) || d > Duration::from_millis(250) { nominal } else { d }
    }

    pub(crate) fn control(&self, c: &ipc::Control) -> Result<(), Error> {
        let b = serde_json::to_vec(c).map_err(|e| Error::Msg(e.to_string()))?;
        self.command(ipc::CMD_CONTROL, &[&b])
    }

    /// The fastest this session may run.
    pub(crate) fn max_speed(&self) -> f64 {
        if self.opt.max_speed >= 1.0 { self.opt.max_speed.min(ipc::SPEED_MAX) } else { 1.0 }
    }

    /// Changes how fast the game runs, and says what it was held to.
    pub fn set_speed(&self, v: f64) -> Result<f64, Error> {
        if v.is_nan() || v <= 0.0 {
            return Err(Error::msg("that isn't a speed"));
        }
        let v = v.max(ipc::SPEED_MIN).min(self.max_speed());
        self.ctl.lock().speed = v;
        self.control(&ipc::Control { speed: Some(v), ..ipc::Control::default() })?;
        Ok(v)
    }

    /// Goes backwards while on. It's refused when rewind isn't turned on, so that a button doing
    /// nothing can say why.
    pub fn set_rewinding(&self, on: bool) -> Result<(), Error> {
        let enabled = self.ctl.lock().want.rewind_bytes.is_some_and(|b| b > 0);
        if on && !enabled {
            return Err(Error::msg("rewind is off; turn it on in this game's settings"));
        }
        if on {
            self.set_battery_aside()?;
        }
        let r = self.control(&ipc::Control { rewinding: Some(on), ..ipc::Control::default() });
        self.ctl.rewinding.store(on && r.is_ok(), Ordering::Relaxed);
        r
    }

    /// Runs a paused game for a few frames.
    pub fn advance(&self, frames: i32) -> Result<(), Error> {
        let frames = frames.clamp(1, ipc::ADVANCE_MAX);
        self.control(&ipc::Control { advance: Some(frames), ..ipc::Control::default() })
    }

    /// Brings a running game into line with new settings. Only what differs from the last time is
    /// sent, and a safe-mode game takes nothing: it's running with defaults so that someone can get
    /// out of a mess.
    pub fn apply(&self, c: ipc::Control, core_options: &BTreeMap<String, String>) -> Result<(), Error> {
        if self.opt.safe_mode {
            return Ok(());
        }
        let c = self.run_ahead_for(c);
        let core_options = with_fixed(core_options, &self.opt.fixed_options);
        let (send, opts) = {
            let mut g = self.ctl.lock();
            let send = diff_control(&g.want, &c);
            g.want = c;
            (send, g.options.clone())
        };
        if send != ipc::Control::default() {
            self.control(&send)?;
        }
        // An option nobody sets any more goes back to the core's own default. One set to something
        // the core doesn't list is left as it is: it would be ignored anyway.
        for o in opts {
            let want = core_options.get(&o.key).cloned().unwrap_or_else(|| o.default.clone());
            if want != o.value && o.choices.contains(&want) {
                self.send_option(&o.key, &want)?;
            }
        }
        Ok(())
    }

    /// Settles what "automatic" means for this core, on this machine.
    fn run_ahead_for(&self, mut c: ipc::Control) -> ipc::Control {
        if c.run_ahead != Some(ipc::RUN_AHEAD_AUTO) {
            return c;
        }
        // The cores whose whole state saves in a fraction of a millisecond to a few milliseconds,
        // measured on real games, so running a frame ahead costs next to nothing. A frame is about
        // as much as all the rest of the path put together.
        const QUICK_STATES: &[&str] = &[
            "fceumm",
            "nestopia",
            "gambatte",
            "mgba",
            "vba_next",
            "smsplus",
            "mesen-s",
            "mednafen_pce_fast",
            "mednafen_wswan",
            "mednafen_ngp",
            "handy",
        ];
        let frames = i32::from(QUICK_STATES.contains(&self.opt.core_id.as_str()) && crate::frames::num_cpu() >= 4);
        c.run_ahead = Some(frames);
        c.quiet_ahead = Some(true);
        c
    }

    /// Says whether leaving writes the resume state.
    pub fn set_auto_save(&self, on: bool) {
        self.ctl.no_auto_save.store(!on, Ordering::Relaxed);
    }

    /// Changes one core option for this session. It's refused here when it can be, so that a client
    /// gets an answer. The runner checks again whatever it's sent.
    pub fn set_option(&self, key: &str, value: &str) -> Result<(), Error> {
        let ok = self.ctl.lock().options.iter().any(|o| o.key == key && o.choices.iter().any(|c| c == value));
        if !ok {
            return Err(Error::msg("this core doesn't offer that option or value"));
        }
        self.send_option(key, value)?;
        if let Some(o) = self.ctl.lock().options.iter_mut().find(|o| o.key == key) {
            o.value = value.to_string(); // the runner says the same in a moment
        }
        Ok(())
    }

    fn send_option(&self, key: &str, value: &str) -> Result<(), Error> {
        let b = serde_json::to_vec(&ipc::OptionSet { key: key.into(), value: value.into() }).map_err(|e| Error::Msg(e.to_string()))?;
        self.command(ipc::CMD_OPTION, &[&b])
    }

    /// Replaces the list of cheats.
    pub fn set_cheats(&self, list: &[ipc::Cheat]) -> Result<(), Error> {
        if self.opt.safe_mode {
            return Ok(());
        }
        let b = serde_json::to_vec(list).map_err(|e| Error::Msg(e.to_string()))?;
        self.command(ipc::CMD_CHEATS, &[&b])
    }

    /// What the core offers and what each is set to.
    pub fn core_options(&self) -> Vec<ipc::CoreOption> {
        self.ctl.lock().options.clone()
    }

    /// Says this game started with defaults, whatever its settings say.
    pub fn safe(&self) -> bool {
        self.opt.safe_mode
    }

    /// Waits a moment for the core's list, for a client asking right after a start.
    pub async fn wait_options(&self) {
        let mut a = self.ctl.options_set.subscribe();
        let mut d = self.done.subscribe();
        tokio::select! {
            _ = a.wait_for(|v| *v) => {}
            _ = d.wait_for(|v| *v) => {}
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }

    pub(crate) fn note_event(&self, e: &ipc::Event) -> bool {
        match e.kind.as_str() {
            "stats" => {
                if let Some(st) = &e.stats {
                    self.ctl.lock().run = st.clone();
                }
                true
            }
            "options" => {
                let list = clean_offered(e.options.clone());
                self.ctl.lock().options = list.clone();
                let _ = self.ctl.options_set.send_replace(true);
                if let Some(f) = self.opt.on_core_options.clone() {
                    let id = self.opt.core_id.clone();
                    std::thread::spawn(move || f(&id, &list));
                }
                true
            }
            "statefail" => {
                // What's in the resume state isn't what's running, so it has to be kept.
                self.resumed.store(false, Ordering::Release);
                let mut e = e.clone();
                e.text = "That saved state couldn\u{2019}t be loaded. The game is still as it was, or use Undo load.".into();
                e.kind = "message".into();
                if let Ok(b) = serde_json::to_vec(&e) {
                    self.broadcast_event(&b);
                }
                true
            }
            _ => false,
        }
    }

    /// Gives a runner what it should have from the first frame.
    pub(crate) fn send_start(&self) {
        self.ctl.no_auto_save.store(self.opt.no_auto_save, Ordering::Relaxed);
        if self.opt.safe_mode {
            return;
        }
        if let Some(c) = &self.opt.control {
            let c = self.run_ahead_for(c.clone());
            self.ctl.lock().want = c.clone();
            let _ = self.control(&c);
        }
        if !self.opt.cheats.is_empty() {
            let _ = self.set_cheats(&self.opt.cheats);
        }
    }

    /// Saves the game as it is now, so that a load can be taken back.
    pub(crate) async fn keep_undo(&self) {
        let Ok(b) = self.request_state(Duration::from_secs(10)).await else { return };
        if b.is_empty() || save_dir_size(Path::new(&self.opt.save_dir)) + b.len() as u64 > MAX_SAVE_BYTES {
            return;
        }
        let name = slot_name(SLOT_UNDO).unwrap_or_default();
        if write_atomic(&Path::new(&self.opt.save_dir).join(format!("{name}.state")), &b).is_ok() {
            self.write_thumb(&name);
        }
    }

    /// Goes back to before the last load, and the game as it stands becomes the undo, so pressing
    /// it again goes forward.
    pub async fn undo(&self) -> Result<(), Error> {
        let name = slot_name(SLOT_UNDO)?;
        let path = Path::new(&self.opt.save_dir).join(format!("{name}.state"));
        let b = read_limited(&path).map_err(|_| Error::msg("there's nothing to undo"))?;
        self.keep_undo().await;
        self.set_battery_aside()?;
        self.command(ipc::CMD_STATE, &[&b])
    }

    /// The current picture as a PNG, without any effects: those only exist on the device showing them.
    pub fn screenshot(&self) -> Result<Vec<u8>, Error> {
        let (hdr, data) = {
            let f = self.frames();
            if f.frame.is_empty() {
                return Err(Error::msg("there's no picture yet"));
            }
            (f.frame_hdr, f.frame.clone())
        };
        crate::frames::encode_png(hdr, &data).map_err(Error::from)
    }

    pub(crate) fn write_thumb(&self, name: &str) {
        let (hdr, data) = {
            let f = self.frames();
            if f.fresh { (f.frame_hdr, f.frame.clone()) } else { (f.shown_hdr, f.shown.as_ref().clone()) }
        };
        if data.is_empty() {
            return;
        }
        if let Ok(png) = crate::frames::encode_png(hdr, &data) {
            let _ = write_atomic(&Path::new(&self.opt.save_dir).join(format!("{name}.png")), &png);
        }
    }

    /// Writes a save slot, and a picture of the game beside it.
    pub async fn save_state(&self, slot: i32) -> Result<(), Error> {
        let name = slot_name(slot)?;
        let b = self.request_state(Duration::from_secs(20)).await?;
        if b.is_empty() {
            return Err(Error::msg("this core has no save states"));
        }
        if save_dir_size(Path::new(&self.opt.save_dir)) + b.len() as u64 > MAX_SAVE_BYTES {
            return Err(Error::SaveFull);
        }
        write_atomic(&Path::new(&self.opt.save_dir).join(format!("{name}.state")), &b)?;
        self.write_thumb(&name);
        self.write_slot_meta(&name);
        Ok(())
    }

    /// Writes the resume state now, before a game is stopped from somewhere else, so a failure is known while the game
    /// is still on. It does nothing where stopping keeps none (automatic saving off, or a core with no save states).
    pub async fn keep_for_leaving(&self) -> Result<(), Error> {
        if self.ctl.no_auto_save.load(Ordering::Relaxed) {
            return Ok(());
        }
        let b = self.request_state(Duration::from_secs(20)).await?;
        if b.is_empty() {
            return Ok(());
        }
        if save_dir_size(Path::new(&self.opt.save_dir)) + b.len() as u64 > MAX_SAVE_BYTES {
            return Err(Error::SaveFull);
        }
        self.keep_prev_auto();
        write_atomic(&Path::new(&self.opt.save_dir).join("auto.state"), &b)?;
        // What is there now is this game's own, so the state written on the way out takes its place.
        self.resumed.store(true, Ordering::Release);
        self.write_thumb("auto");
        self.write_slot_meta("auto");
        Ok(())
    }

    /// Restores a save slot.
    pub async fn load_state(&self, slot: i32) -> Result<(), Error> {
        let name = slot_name(slot)?;
        let b = read_limited(&Path::new(&self.opt.save_dir).join(format!("{name}.state"))).map_err(|_| Error::NoSlot)?;
        if slot != SLOT_UNDO {
            self.keep_undo().await;
        }
        self.set_battery_aside()?;
        self.command(ipc::CMD_STATE, &[&b])
    }

    /// An older state brings the battery save of its time with it, which is then written over the newer one.
    fn set_battery_aside(&self) -> Result<(), Error> {
        keep_battery(Path::new(&self.opt.save_dir)).map_err(|e| Error::msg(format!("the game's own save couldn't be kept first: {e}")))
    }

    pub(crate) async fn request_state(&self, ctx: Duration) -> Result<Vec<u8>, Error> {
        let id = self.state_next.fetch_add(1, Ordering::AcqRel) + 1;
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.state_wait.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let _guard = scopeguard_remove(self, id);
        self.command(ipc::CMD_SAVE_STATE, &[&id.to_le_bytes()])?;
        let mut done = self.done.subscribe();
        tokio::select! {
            b = rx => b.map_err(|_| Error::Stopped),
            _ = tokio::time::sleep(ctx.min(Duration::from_secs(20))) => Err(Error::msg("the game did not answer in time")),
            _ = done.wait_for(|v| *v) => Err(Error::Stopped),
        }
    }

    pub(crate) fn deliver_state(&self, id: u32, b: &[u8]) {
        if id == 0 {
            // the state sent on the way out
            if !b.is_empty() {
                self.keep_prev_auto();
                if let Err(e) = write_atomic(&Path::new(&self.opt.save_dir).join("auto.state"), b) {
                    tracing::warn!(session = %self.id, "writing the resume state: {e}");
                }
                self.write_thumb("auto");
                self.write_slot_meta("auto");
            }
            return;
        }
        let tx = self.state_wait.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        if let Some(tx) = tx {
            let _ = tx.send(b.to_vec()); // already answered, and reading the runner mustn't stop here
        }
    }

    fn write_slot_meta(&self, name: &str) {
        let core = self.view().info.name.clone();
        let m = SlotMeta { core, at: unix_secs(), name: String::new() };
        let _g = SLOT_META.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(b) = serde_json::to_vec(&m) {
            let _ = write_atomic(&Path::new(&self.opt.save_dir).join(format!("{name}.json")), &b);
        }
    }

    /// Moves a resume state out of the way when the session that's about to replace it didn't start
    /// from it, which would otherwise lose it for good. Ones moved before are kept too, each a place
    /// further back.
    fn keep_prev_auto(&self) {
        if self.resumed.load(Ordering::Acquire) {
            return;
        }
        let Ok(dir) = SafeDir::open(Path::new(&self.opt.save_dir)) else { return };
        let name = |n: i32| slot_name(n).unwrap_or_default();
        if !dir.has(&format!("{}.state", name(0))) {
            return;
        }
        let free = (SLOT_PREV_AUTO..SLOT_PREV_AUTO_LAST)
            .find(|n| !dir.has(&format!("{}.state", name(*n))))
            .unwrap_or(SLOT_PREV_AUTO_LAST);
        let back = |from: i32, to: i32| {
            for ext in [".state", ".png", ".json"] {
                let to = format!("{}{ext}", name(to));
                let _ = dir.remove_file(&to);
                let _ = dir.rename(&format!("{}{ext}", name(from)), &to);
            }
        };
        for n in (SLOT_PREV_AUTO..free).rev() {
            back(n, n + 1);
        }
        back(0, SLOT_PREV_AUTO);
    }
}

struct RemoveOnDrop<'a>(&'a Session, u32);

impl Drop for RemoveOnDrop<'_> {
    fn drop(&mut self) {
        self.0.state_wait.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

fn scopeguard_remove(s: &Session, id: u32) -> RemoveOnDrop<'_> {
    RemoveOnDrop(s, id)
}

fn unix_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn diff_control(a: &ipc::Control, b: &ipc::Control) -> ipc::Control {
    let mut d = ipc::Control::default();
    if b.frame_skip.is_some() && a.frame_skip != b.frame_skip {
        d.frame_skip = b.frame_skip;
    }
    if b.run_ahead.is_some() && a.run_ahead != b.run_ahead {
        d.run_ahead = b.run_ahead;
        d.quiet_ahead = b.quiet_ahead;
    }
    if b.rewind_bytes.is_some() && a.rewind_bytes != b.rewind_bytes {
        d.rewind_bytes = b.rewind_bytes;
    }
    if b.rewind_seconds.is_some() && a.rewind_seconds != b.rewind_seconds {
        d.rewind_seconds = b.rewind_seconds;
    }
    d
}

/// Keeps what a runner says about its options within reason.
pub(crate) fn clean_offered(mut list: Vec<ipc::CoreOption>) -> Vec<ipc::CoreOption> {
    list.truncate(MAX_OFFERED);
    let mut out = Vec::with_capacity(list.len());
    for mut o in list {
        if o.key.is_empty() || o.key.len() > ipc::MAX_OPTION_KEY || o.choices.is_empty() {
            continue;
        }
        o.choices.truncate(MAX_OFFERED_CHOICE);
        let mut clean = Vec::new();
        let mut names = Vec::new();
        for (i, c) in o.choices.iter().enumerate() {
            if c.len() <= ipc::MAX_OPTION_VALUE {
                clean.push(c.clone());
                let name = match o.labels.get(i) {
                    Some(l) if !l.is_empty() => truncate(l, MAX_OFFERED_TEXT),
                    _ => c.clone(),
                };
                names.push(name);
            }
        }
        if clean.is_empty() {
            continue;
        }
        o.choices = clean;
        o.labels = names;
        if !o.choices.contains(&o.default) {
            o.default = o.choices[0].clone();
        }
        o.label = truncate(&o.label, MAX_OFFERED_TEXT);
        o.info = truncate(&o.info, MAX_OFFERED_INFO);
        o.category = truncate(&o.category, MAX_OFFERED_TEXT);
        o.value = truncate(&o.value, ipc::MAX_OPTION_VALUE);
        out.push(o);
    }
    out
}

/// Adds up what's in this game's folder.
pub(crate) fn save_dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| !m.is_dir()).map(|m| m.len()).sum()
}

/// The file of an earlier battery save set aside in this slot.
pub fn battery_copy_name(slot: i32) -> Option<String> {
    (SLOT_BATTERY_FIRST..=SLOT_BATTERY_LAST).contains(&slot).then(|| format!("battery-{slot}.srm"))
}

/// Keeps a copy of the battery save as it is now, before something writes a different or older one
/// over it. Nothing is added when there is none, or an earlier copy already holds the same.
pub fn keep_battery(dir: &Path) -> std::io::Result<()> {
    let Ok(folder) = SafeDir::open(dir) else { return Ok(()) };
    if !folder.has("save.srm") {
        return Ok(());
    }
    let data = folder.read("save.srm", ipc::MAX_BLOB as u64)?;
    if data.is_empty() {
        return Ok(());
    }
    let mut free = None;
    let mut oldest = None;
    for name in (SLOT_BATTERY_FIRST..=SLOT_BATTERY_LAST).filter_map(battery_copy_name) {
        let Ok(st) = folder.metadata(&name) else {
            free.get_or_insert(name);
            continue;
        };
        if folder.read(&name, ipc::MAX_BLOB as u64).is_ok_and(|b| b == data) {
            return Ok(());
        }
        let at = st.modified().ok().map(|t| t.into_std());
        if oldest.as_ref().is_none_or(|(o, _)| at < *o) {
            oldest = Some((at, name));
        }
    }
    match free.or(oldest.map(|(_, n)| n)) {
        Some(name) => folder.write(&name, &data),
        None => Ok(()),
    }
}

/// The state file for a slot: 0 is the automatic save, 1 to `MAX_SLOT` the manual ones, and then
/// the two kept for mistakes. Paths are built only from this number.
pub fn slot_name(slot: i32) -> Result<String, Error> {
    match slot {
        0 => Ok("auto".into()),
        1..=MAX_SLOT => Ok(format!("state-{slot}")),
        SLOT_UNDO => Ok("undo".into()),
        SLOT_PREV_AUTO => Ok("autoprev".into()),
        n if n > SLOT_PREV_AUTO && n <= SLOT_PREV_AUTO_LAST => Ok(format!("autoprev-{}", n - SLOT_PREV_AUTO + 1)),
        _ => Err(Error::NoSlot),
    }
}

/// Written beside a save state: which core made it, and the name the person gave it. Every new
/// state in a slot writes a new one, so a name never outlives the state it was given to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotMeta {
    /// The core.
    pub core: String,
    /// When, in Unix seconds.
    pub at: i64,
    /// The person's name for it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// Keeps two renames of the same note from losing one of them.
static SLOT_META: Mutex<()> = Mutex::new(());

/// A name as it's kept: control characters (a line break, a tab) become spaces, runs of spaces
/// become one, and the ends are trimmed.
pub fn clean_slot_name(name: &str) -> Result<String, Error> {
    let name = name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    if name.chars().count() > MAX_SLOT_NAME_RUNES {
        return Err(Error::SlotNameTooLong);
    }
    Ok(name)
}

/// Gives the save state in a slot of a game's folder a name; an empty name takes it away.
/// `NoSlot` when the slot holds no state.
pub fn name_slot(dir: &Path, slot: i32, name: &str) -> Result<(), Error> {
    let file = slot_name(slot)?;
    if !(1..=MAX_SLOT).contains(&slot) {
        return Err(Error::NoSlot);
    }
    let name = clean_slot_name(name)?;
    let _g = SLOT_META.lock().unwrap_or_else(|e| e.into_inner());
    let folder = SafeDir::open(dir).map_err(|_| Error::NoSlot)?;
    if !folder.has(&format!("{file}.state")) {
        return Err(Error::NoSlot);
    }
    let mut m = SlotMeta::default();
    if let Ok(b) = folder.read(&format!("{file}.json"), 4096)
        && let Ok(old) = serde_json::from_slice(&b)
    {
        m = old;
    }
    m.name = name;
    let b = serde_json::to_vec(&m).map_err(|e| Error::Msg(e.to_string()))?;
    write_atomic(&dir.join(format!("{file}.json")), &b)?;
    Ok(())
}

impl crate::session::Manager {
    /// Lists a core's settings without a game. Most cores say as soon as they load; a core that only
    /// says with a game loaded gives an empty list, and the list comes at the next play. The runner
    /// runs in a room as it always does, with a throwaway folder made under `tmp`. `sha256` is
    /// the hash a core an administrator added was approved with, and empty for any other.
    pub async fn probe_options(&self, core: &str, sha256: &str, system_dir: &str, tmp: &Path) -> Result<Vec<ipc::CoreOption>, Error> {
        let cfg = self.config();
        let Some(rooms) = cfg.rooms.clone() else {
            return Err(Error::msg("the game runner is missing from this install"));
        };
        std::fs::create_dir_all(tmp)?;
        let dir = tempfile::Builder::new().prefix("probe-").tempdir_in(tmp)?;
        let memory = if cfg.memory_mb <= 0 { 2048 } else { cfg.memory_mb };
        let mut args = cfg.runner_args.clone();
        args.extend(["-memory-mb".into(), memory.to_string()]);
        let mut read = vec![crate::room::core_grant(core, sha256, &mut args)];
        let system = Path::new(system_dir);
        if system.is_dir() {
            read.push(crate::room::Grant::Data(system.to_path_buf()));
        }
        let ask =
            crate::room::Ask { args, read, write: dir.path().to_path_buf(), home: true, memory_mb: memory, ..crate::room::Ask::default() };
        let room = crate::room::enter(rooms.as_ref(), ask).await.map_err(Error::Msg)?;
        let load = serde_json::to_vec(&ipc::Load {
            core: room.read.first().cloned().unwrap_or_default(),
            system: room.read.get(1).cloned().unwrap_or_default(),
            save: room.write.clone(),
            probe: true,
            ..ipc::Load::default()
        })
        .unwrap_or_default();
        let ctl = room.ctl;
        let mut stdin = room.input;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let stdout = room.output;
        std::thread::spawn(move || {
            let mut rd = ipc::Reader::new(stdout);
            let out = loop {
                match rd.read_message() {
                    Err(_) => break Err(Error::msg("the core could not be started to ask for its options")),
                    Ok((ipc::MSG_EVENT, p)) => {
                        if let Ok(e) = serde_json::from_slice::<ipc::Event>(p)
                            && e.kind == "options"
                        {
                            break Ok(clean_offered(e.options));
                        }
                    }
                    Ok((ipc::MSG_ERROR, p)) => break Err(Error::msg(truncate(&String::from_utf8_lossy(p), 300))),
                    Ok(_) => {}
                }
            };
            let _ = tx.send(out);
        });
        let sent = ipc::write(&mut stdin, ipc::CMD_LOAD, &[&load]);
        let result = match sent {
            Err(e) => Err(Error::msg(e.to_string())),
            Ok(()) => match tokio::time::timeout(Duration::from_secs(10), rx).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err(Error::msg("the core could not be started to ask for its options")),
                Err(_) => Err(Error::msg("the core could not be started to ask for its options")),
            },
        };
        drop(stdin);
        ctl.stop();
        let _ = tokio::task::spawn_blocking(move || ctl.wait(Duration::from_secs(10))).await;
        result
    }
}
