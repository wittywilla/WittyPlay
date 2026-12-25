// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The manager, and one running game: starting its runner, reading what the runner sends, and
//! saving and ending it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{Notify, mpsc, watch};
use wittyplay_ipc as ipc;

use crate::config::{Config, Options};
use crate::control::{ControlState, EncodeStats};
use crate::encoder::{AudioEncoder, JpegEncoder, TailWriter, VideoEncoder};
use crate::error::Error;
use crate::feedback::RateControl;
use crate::forgame::for_this_game;
use crate::haptics::MotionWant;
use crate::hello::{END_CRASHED, END_IDLE, END_QUIT, END_STOPPED};
use crate::modes::{ClientKind, Mode};
use crate::relay::Relay;
use crate::room::{Ask, Grant, Room, RoomControl};
use crate::rtc::UdpMux;
use crate::timing::{FrameTimesRing, FrameTrace, InputClock};
use crate::viewer::Viewer;
use crate::{MAX_PLAYERS, truncate, unix_nanos};
use wittyplay_core::folder::SafeDir;

/// How long a game may go with nobody watching, and with nobody playing, and without a frame.
pub(crate) const NO_VIEWER_LIMIT: Duration = Duration::from_secs(60);
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long the host is given to say how a room ended, once its channel has.
const ROOM_END_WAIT: Duration = Duration::from_secs(10);

/// How long what a runner already wrote gets to be read after it has ended, in milliseconds.
pub(crate) static PIPES_GRACE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(5000);
/// The longest a session waits, once its runner has gone, for what it wrote to be dealt with.
const PIPES_LIMIT: Duration = Duration::from_secs(120);

pub(crate) const STUCK_LIMIT: Duration = Duration::from_secs(30);

/// Info is what a browser needs to know about a session.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Info {
    /// The session's id.
    pub id: String,
    /// The game's id in the library.
    #[serde(rename = "itemId")]
    pub item_id: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// The core's name.
    pub core: String,
    /// The picture's width.
    pub width: i32,
    /// The picture's height.
    pub height: i32,
    /// Its aspect ratio.
    pub aspect: f64,
    /// Frames a second.
    pub fps: f64,
    /// The sound's sample rate.
    #[serde(rename = "sampleRate")]
    pub sample_rate: f64,
    /// The game started from the resume state.
    pub resumed: bool,
    /// The video encoder in use.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encoder: String,
    /// Quarter turns anticlockwise to draw the picture.
    #[serde(skip_serializing_if = "is_zero")]
    pub turns: i32,
    /// The disc in the drive, from 0.
    #[serde(skip_serializing_if = "is_zero")]
    pub disc: i32,
    /// How many discs the game has.
    #[serde(skip_serializing_if = "is_zero")]
    pub discs: i32,
    /// The graphics card, for a game drawn on one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub renderer: String,
    /// What this client can connect with, best first.
    pub modes: Vec<Mode>,
    /// The kinds of controller this game's core lets each port choose from.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<ipc::PortDevices>,
    /// Started with default settings, on request.
    #[serde(rename = "safeMode", skip_serializing_if = "std::ops::Not::not")]
    pub safe_mode: bool,
    /// The fastest this game may be made to run here.
    #[serde(rename = "maxSpeed")]
    pub max_speed: f64,
    /// Things worth telling the person, such as a patch that didn't apply.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// Holds a session's cleanup back until the session is known to have started, so that a failed
/// attempt doesn't remove what the next one needs.
pub struct KeptCleanup {
    st: Mutex<KeptState>,
}

struct KeptState {
    run: Option<Arc<dyn Fn() + Send + Sync>>,
    committed: bool,
    ended: bool,
}

impl KeptCleanup {
    pub(crate) fn new(run: Option<Arc<dyn Fn() + Send + Sync>>) -> Arc<KeptCleanup> {
        Arc::new(KeptCleanup { st: Mutex::new(KeptState { run, committed: false, ended: false }) })
    }

    pub(crate) fn on_end(&self) {
        let run = {
            let mut k = self.st.lock().unwrap_or_else(|e| e.into_inner());
            k.ended = true;
            if k.committed { k.run.take() } else { None }
        };
        if let Some(r) = run {
            r();
        }
    }

    pub(crate) fn commit(&self) {
        let run = {
            let mut k = self.st.lock().unwrap_or_else(|e| e.into_inner());
            k.committed = true;
            if k.ended { k.run.take() } else { None }
        };
        if let Some(r) = run {
            r();
        }
    }
}

/// Manager holds the running sessions.
#[derive(Clone)]
pub struct Manager {
    pub(crate) inner: Arc<ManagerInner>,
}

pub(crate) struct ManagerInner {
    pub cfg: Mutex<Config>,
    pub sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Encoders that failed to start here.
    pub bad_enc: Mutex<HashSet<String>>,
    pub janitor: OnceLock<()>,
    pub mux: tokio::sync::Mutex<Option<Arc<UdpMux>>>,
    /// Standalone emulators' streams (relay.rs).
    pub relays: Mutex<HashMap<String, Arc<Relay>>>,
    pub rt: OnceLock<tokio::runtime::Handle>,
}

impl Manager {
    /// Makes a manager; sessions start with [`Manager::start`].
    pub fn new(mut cfg: Config) -> Manager {
        if cfg.max_sessions == 0 {
            cfg.max_sessions = 2;
        }
        if cfg.memory_mb <= 0 {
            cfg.memory_mb = 2048;
        }
        if cfg.max_gpu == 0 {
            cfg.max_gpu = 2;
        }
        if cfg.gpu_memory_mb <= 0 {
            cfg.gpu_memory_mb = 8192;
        }
        Manager {
            inner: Arc::new(ManagerInner {
                cfg: Mutex::new(cfg),
                sessions: Mutex::new(HashMap::new()),
                bad_enc: Mutex::new(HashSet::new()),
                janitor: OnceLock::new(),
                mux: tokio::sync::Mutex::new(None),
                relays: Mutex::new(HashMap::new()),
                rt: OnceLock::new(),
            }),
        }
    }

    /// Replaces the settings new sessions use.
    pub fn configure(&self, update: impl FnOnce(&mut Config)) {
        update(&mut self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// The hardware encoders found working here and switched on, best first: what a game drawn by
    /// the processor is encoded with before the processor's own encoders.
    pub fn switched_on_encoders(&self) -> Vec<String> {
        self.config().hw_encoders
    }

    /// A copy of the settings.
    pub fn config(&self) -> Config {
        self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Finds a session.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }

    /// Finds the game an account is playing. An account plays one at a time.
    pub fn for_user(&self, user_id: i64) -> Option<Arc<Session>> {
        self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().find(|s| s.opt.user_id == user_id).cloned()
    }

    /// Says how many games are running.
    pub fn count(&self) -> usize {
        self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Ends every session, saving each one. Used at shutdown.
    pub async fn stop_all(&self) {
        let all: Vec<Arc<Session>> = self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
        let mut tasks = Vec::new();
        for s in all {
            tasks.push(tokio::spawn(async move { s.stop().await }));
        }
        for t in tasks {
            let _ = t.await;
        }
    }

    /// Launches a game. An account plays one game at a time: starting another saves and ends the
    /// first, on any device.
    pub async fn start(&self, opt: Options) -> Result<Arc<Session>, Error> {
        let _ = self.inner.rt.set(tokio::runtime::Handle::current());
        if self.inner.janitor.set(()).is_ok() {
            self.start_sweeper();
        }
        let mine: Vec<Arc<Session>> = self
            .inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|s| s.opt.user_id == opt.user_id)
            .cloned()
            .collect();
        for s in mine {
            s.stop().await;
        }

        let more = !opt.fallbacks.is_empty();
        let (r, failed) = self.start_on(opt.clone(), more).await;
        let err = match r {
            Ok(s) => return Ok(s),
            Err(Error::Busy) => return Err(Error::Busy),
            Err(Error::GpuBusy) => return Err(Error::GpuBusy),
            Err(Error::Replaced) => {
                if more && let Some(c) = &opt.cleanup {
                    c(); // held back for a next core that won't have a turn
                }
                return Err(Error::Replaced);
            }
            Err(e) => e,
        };
        // What the core they would have chosen said is the error worth showing.
        let first = err.clone();
        let mut err = err;
        for (i, next) in opt.fallbacks.iter().enumerate() {
            tracing::info!(game = %opt.title, session = %failed, next = %next.core_id, err = %err, "the game would not load; trying the next core");
            let mut attempt = opt.clone();
            attempt.core = next.core.clone();
            attempt.core_options = next.options.clone();
            attempt.gpu = next.gpu;
            attempt.runner_args = next.runner_args.clone();
            attempt.core_id = next.core_id.clone();
            attempt.core_sha256 = String::new(); // only a core of native.json is ever tried next
            let last = i == opt.fallbacks.len() - 1;
            let (r, _) = self.start_on(attempt, !last).await;
            match r {
                Ok(s) => return Ok(s),
                Err(e @ (Error::Busy | Error::GpuBusy | Error::Replaced)) => {
                    if !last && let Some(c) = &opt.cleanup {
                        c();
                    }
                    return Err(e);
                }
                Err(e) => err = e,
            }
        }
        Err(first)
    }

    /// Starts a game on one core. With more cores to try, a failure leaves the unpacked game in
    /// place for the next. The id is the session that was tried, for the log, or "".
    async fn start_on(&self, opt: Options, more_to_try: bool) -> (Result<Arc<Session>, Error>, String) {
        let mut opt = for_this_game(opt);
        if !opt.no_picture.is_empty() {
            if !more_to_try && let Some(c) = &opt.cleanup {
                c();
            }
            return (Err(Error::NoPicture(opt.no_picture.clone())), String::new());
        }
        let core_id = if opt.core_id.is_empty() { opt.core.clone() } else { opt.core_id.clone() };
        let why = wittyplay_core::encrypted::refusal_for_core(&opt.rom, &opt.console, &core_id);
        if !why.is_empty() {
            if !more_to_try && let Some(c) = &opt.cleanup {
                c();
            }
            return (Err(Error::Msg(why)), String::new());
        }
        let cfg = self.config();
        let id = new_id();
        let (s, n) = loop {
            // Two devices starting at once would both get past the stop in `start`, and two games would write one
            // folder. So it's looked at again in the same step that adds this one.
            let other =
                self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().find(|s| s.opt.user_id == opt.user_id).cloned();
            if let Some(other) = other {
                other.stop().await;
                tokio::task::yield_now().await; // one that failed to load is taken off the list a moment later
                continue;
            }
            let mut sessions = self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if sessions.values().any(|s| s.opt.user_id == opt.user_id) {
                continue;
            }
            if sessions.len() >= cfg.max_sessions {
                return (Err(Error::Busy), String::new());
            }
            if opt.gpu {
                let n = sessions.values().filter(|o| o.opt.gpu).count();
                let max_gpu = if cfg.max_gpu == 0 { 2 } else { cfg.max_gpu };
                if n >= max_gpu {
                    return (Err(Error::GpuBusy), String::new());
                }
            }
            if more_to_try {
                let kept = KeptCleanup::new(opt.cleanup.take());
                let k2 = kept.clone();
                opt.cleanup = Some(Arc::new(move || k2.on_end()));
                opt.keep = Some(kept);
            }
            let s = Session::new(self.inner.clone(), id.clone(), opt.clone(), cfg);
            sessions.insert(id.clone(), s.clone());
            let n = sessions.len();
            break (s, n);
        };
        crate::machine::games_playing(n);
        match s.start().await {
            Ok(()) => {
                if let Some(k) = &opt.keep {
                    k.commit();
                }
                (Ok(s), id)
            }
            Err(e) => {
                self.remove(&s);
                s.cleanup();
                if s.stop_asked.load(Ordering::Acquire) {
                    return (Err(Error::Replaced), id);
                }
                (Err(e), id)
            }
        }
    }

    pub(crate) fn remove(&self, s: &Session) {
        let n = {
            let mut m = self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner());
            m.remove(&s.id);
            m.len()
        };
        crate::machine::games_playing(n);
    }

    /// Ends games nobody is watching or playing, because an abandoned tab must not keep a low-end
    /// server busy. It sleeps until a session exists, and only wakes each ten seconds while one does.
    fn start_sweeper(&self) {
        let weak = Arc::downgrade(&self.inner);
        let Some(rt) = self.inner.rt.get() else { return };
        rt.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let Some(inner) = weak.upgrade() else { return };
                let all: Vec<Arc<Session>> = inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
                drop(inner);
                for s in all {
                    if s.idle_too_long() {
                        tracing::info!(session = %s.id, "stopping an unattended game");
                        s.end_with(END_IDLE);
                        let s2 = s.clone();
                        tokio::spawn(async move { s2.stop().await });
                    } else if s.stuck() {
                        tracing::warn!(session = %s.id, "the game has stopped making frames; ending it");
                        s.set_exit_err_if_none("The emulator stopped responding while running this game. Another core may work; you can choose one in Settings, Consoles & cores.");
                        s.end_with(END_CRASHED);
                        s.kill();
                    }
                }
            }
        });
    }
}

pub(crate) fn new_id() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The newest picture from the runner, and the one the encoders were last given.
#[derive(Default)]
pub(crate) struct Frames {
    /// The newest frame from the runner, when `fresh`.
    pub frame: Vec<u8>,
    pub frame_hdr: ipc::VideoHeader,
    pub fresh: bool,
    /// The game has said the last picture stands for this frame too.
    pub dupe: bool,
    /// The frame last given to the encoders; the video loop swaps these.
    pub shown: Arc<Vec<u8>>,
    pub shown_hdr: ipc::VideoHeader,
    /// The journey so far of the newest frame.
    pub trace: FrameTrace,
}

/// What the session keeps under its view lock: who watches, who has which player, and the encoders.
pub(crate) struct ViewState {
    pub info: ipc::Ready,
    pub rate: f64,
    pub turns: i32,
    pub viewers: Vec<Arc<Viewer>>,
    /// WebRTC peers that haven't connected yet.
    pub pending: Vec<Arc<Viewer>>,
    pub view_seq: u64,
    /// What the runner was last told; it starts paused.
    pub paused: bool,
    /// Someone has a menu open.
    pub menu_paused: bool,
    pub no_viewer_since: Instant,
    pub last_input: Instant,
    pub last_pad: [[u8; ipc::INPUT_SIZE_FULL]; MAX_PLAYERS],
    pub h264: Option<Arc<VideoEncoder>>,
    pub vp8: Option<Arc<VideoEncoder>>,
    /// Starting, to take over from `h264` at its first keyframe.
    pub h264_next: Option<Arc<VideoEncoder>>,
    pub vp8_next: Option<Arc<VideoEncoder>>,
    pub opus: Option<Arc<AudioEncoder>>,
    pub jpeg: Option<Arc<JpegEncoder>>,
    pub enc_name: String,
    /// How many times each has gone away during this game.
    pub enc_lost: HashMap<String, u32>,
    /// When a viewer last asked for a keyframe.
    pub last_key_ask: Option<Instant>,
    pub video_starts: u32,
    pub opus_lost: u32,
    pub last_shift: Option<Instant>,
    pub last_no_enc: Option<Instant>,
    pub seat_of: [Option<Arc<Viewer>>; MAX_PLAYERS],
    pub pace: f64,
    pub rumbling: HashMap<(i32, i32), i32>,
    pub motion_offered: bool,
    pub motion_want: BTreeMap<i32, MotionWant>,
    pub leds: BTreeMap<i32, i32>,
    pub opus_ts: u32,
}

/// One running game.
pub struct Session {
    pub(crate) id: String,
    pub(crate) m: Arc<ManagerInner>,
    pub(crate) opt: Options,
    pub(crate) cfg: Config,
    pub(crate) began: Instant,
    pub(crate) began_unix: i64,
    pub(crate) me: OnceLock<Weak<Session>>,

    /// A runner has been started, or never will be.
    pub(crate) spawned: watch::Sender<bool>,
    pub(crate) runner_pid: AtomicU32,
    /// The runner has ended, so its number may already be another program's.
    runner_gone: AtomicBool,
    /// Since when the runner's messages have been waited for; `None` while one is being dealt with,
    /// such as a save on its way to the disk.
    quiet_since: Mutex<Option<Instant>>,
    pub(crate) stdin: Mutex<Option<Box<dyn Write + Send>>>,
    room: Mutex<Option<Arc<dyn RoomControl>>>,
    /// The game has ended.
    pub(crate) done: watch::Sender<bool>,
    pub(crate) done_flag: AtomicBool,
    pub(crate) resumed: AtomicBool,
    /// The game has loaded, and from here nobody watching counts.
    pub(crate) loaded: AtomicBool,
    /// Stop was called, by whatever replaced this game.
    pub(crate) stop_asked: AtomicBool,
    /// Stop was called, so the runner ending is no surprise.
    pub(crate) stopping: AtomicBool,
    pub(crate) stop_once: AtomicBool,
    pub(crate) clean_once: AtomicBool,
    pub(crate) exit_err: Mutex<Option<String>>,
    pub(crate) died: AtomicBool,
    pub(crate) end_code: Mutex<Option<&'static str>>,
    pub(crate) runner_said: TailWriter,
    pub(crate) stderr: TailWriter,
    pub(crate) release_system: Mutex<Option<crate::ownsystem::OwnSystem>>,

    pub(crate) frames: Mutex<Frames>,
    pub(crate) frame_ready: Notify,
    pub(crate) inputs: InputClock,
    pub(crate) view: Mutex<ViewState>,
    pub(crate) wake_view: Notify,
    pub(crate) last_key: AtomicI64,
    pub(crate) last_frame: AtomicI64,
    pub(crate) opus_started: AtomicI64,
    pub(crate) audio_tx: mpsc::Sender<Vec<u8>>,
    pub(crate) audio_rx: Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    pub(crate) opus_tx: mpsc::Sender<Vec<u8>>,
    pub(crate) opus_rx: Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    pub(crate) rates: RateControl,
    pub(crate) stats: EncodeStats,
    pub(crate) frame_times: FrameTimesRing,
    pub(crate) ctl: ControlState,
    pub(crate) conn_seq: AtomicU64,
    pub(crate) stats_once: AtomicBool,
    pub(crate) rumble_once: AtomicBool,
    pub(crate) rumble_wake: Notify,
    pub(crate) state_wait: Mutex<HashMap<u32, tokio::sync::oneshot::Sender<Vec<u8>>>>,
    pub(crate) state_next: AtomicU32,
    pub(crate) last_au_h264: AtomicI64,
    pub(crate) last_au_vp8: AtomicI64,
}

fn tokio_watch() -> watch::Sender<bool> {
    watch::channel(false).0
}

impl Session {
    /// A session that has not started: no runner, no viewers.
    pub(crate) fn new(m: Arc<ManagerInner>, id: String, opt: Options, cfg: Config) -> Arc<Session> {
        let (audio_tx, audio_rx) = mpsc::channel(32);
        let (opus_tx, opus_rx) = mpsc::channel(32);
        let now = Instant::now();
        let s = Arc::new(Session {
            id,
            m,
            opt,
            cfg,
            began: now,
            began_unix: unix_nanos(),
            me: OnceLock::new(),
            spawned: tokio_watch(),
            runner_pid: AtomicU32::new(0),
            runner_gone: AtomicBool::new(false),
            quiet_since: Mutex::new(Some(Instant::now())),
            stdin: Mutex::new(None),
            room: Mutex::new(None),
            done: tokio_watch(),
            done_flag: AtomicBool::new(false),
            resumed: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
            stop_asked: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            stop_once: AtomicBool::new(false),
            clean_once: AtomicBool::new(false),
            exit_err: Mutex::new(None),
            died: AtomicBool::new(false),
            end_code: Mutex::new(None),
            runner_said: TailWriter::new(16 << 10),
            stderr: TailWriter::new(1 << 16),
            release_system: Mutex::new(None),
            frames: Mutex::new(Frames::default()),
            frame_ready: Notify::new(),
            inputs: InputClock::default(),
            view: Mutex::new(ViewState {
                info: ipc::Ready::default(),
                rate: 0.0,
                turns: 0,
                viewers: Vec::new(),
                pending: Vec::new(),
                view_seq: 0,
                paused: true,
                menu_paused: false,
                no_viewer_since: now,
                last_input: now,
                last_pad: [[0; ipc::INPUT_SIZE_FULL]; MAX_PLAYERS],
                h264: None,
                vp8: None,
                h264_next: None,
                vp8_next: None,
                opus: None,
                jpeg: None,
                enc_name: String::new(),
                enc_lost: HashMap::new(),
                last_key_ask: None,
                video_starts: 0,
                opus_lost: 0,
                last_shift: None,
                last_no_enc: None,
                seat_of: Default::default(),
                pace: 0.0,
                rumbling: HashMap::new(),
                motion_offered: false,
                motion_want: BTreeMap::new(),
                leds: BTreeMap::new(),
                opus_ts: 0,
            }),
            wake_view: Notify::new(),
            last_key: AtomicI64::new(0),
            last_frame: AtomicI64::new(0),
            opus_started: AtomicI64::new(0),
            audio_tx,
            audio_rx: Mutex::new(Some(audio_rx)),
            opus_tx,
            opus_rx: Mutex::new(Some(opus_rx)),
            rates: RateControl::default(),
            stats: EncodeStats::default(),
            frame_times: FrameTimesRing::default(),
            ctl: ControlState::new(),
            conn_seq: AtomicU64::new(0),
            stats_once: AtomicBool::new(false),
            rumble_once: AtomicBool::new(false),
            rumble_wake: Notify::new(),
            state_wait: Mutex::new(HashMap::new()),
            state_next: AtomicU32::new(0),
            last_au_h264: AtomicI64::new(0),
            last_au_vp8: AtomicI64::new(0),
        });
        let _ = s.me.set(Arc::downgrade(&s));
        s
    }

    pub(crate) fn me(&self) -> Arc<Session> {
        self.me.get().and_then(Weak::upgrade).expect("a session is always held by its manager or a caller while in use")
    }

    pub(crate) fn rt(&self) -> tokio::runtime::Handle {
        self.m.rt.get().cloned().unwrap_or_else(tokio::runtime::Handle::current)
    }

    pub(crate) fn manager(&self) -> Manager {
        Manager { inner: self.m.clone() }
    }

    /// The session's unguessable name.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The account that started it.
    pub fn user_id(&self) -> i64 {
        self.opt.user_id
    }

    /// The game being played.
    pub fn item_id(&self) -> i64 {
        self.opt.item_id
    }

    /// The core this session started with.
    pub fn core_id(&self) -> &str {
        &self.opt.core_id
    }

    /// Says whether the game has ended.
    pub fn is_done(&self) -> bool {
        self.done_flag.load(Ordering::Acquire)
    }

    /// Waits until the game has ended.
    pub async fn done(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    pub(crate) fn view(&self) -> std::sync::MutexGuard<'_, ViewState> {
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn frames(&self) -> std::sync::MutexGuard<'_, Frames> {
        self.frames.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Names a session to a server, which reaches it by that name.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "id": self.id })
    }

    /// Describes the session for a browser.
    pub fn info(&self) -> Info {
        let frame = self.frames().frame_hdr;
        let v = self.view();
        let (mut width, mut height) = (v.info.width, v.info.height);
        if frame.width > 0 {
            // what the core really draws, once it has
            (width, height) = (frame.width, frame.height);
        }
        Info {
            id: self.id.clone(),
            item_id: self.opt.item_id,
            title: self.opt.title.clone(),
            console: self.opt.console.clone(),
            modes: self.manager().modes(ClientKind::Native),
            core: v.info.name.clone(),
            width,
            height,
            aspect: v.info.aspect,
            fps: v.info.fps,
            sample_rate: v.rate,
            resumed: self.resumed.load(Ordering::Relaxed),
            encoder: v.enc_name.clone(),
            turns: v.turns,
            disc: v.info.disc,
            discs: v.info.discs,
            renderer: v.info.renderer.clone(),
            devices: v.info.devices.clone(),
            safe_mode: self.opt.safe_mode,
            max_speed: self.max_speed(),
            notices: self.opt.notices.clone(),
        }
    }

    pub(crate) async fn start(self: &Arc<Self>) -> Result<(), Error> {
        let enc = self.cfg.hw_encoders.first().cloned().unwrap_or_else(|| "software".into());
        tracing::info!(session = %self.id, core = %self.opt.core_id, console = %self.opt.console, gpu = self.opt.gpu, encoder = %enc, resume = self.opt.resume, game = %self.opt.title, "game session started");
        // With no runner, anyone stopping this has nothing to wait for.
        let no_runner = |e: Error| {
            let _ = self.spawned.send_replace(true);
            self.mark_done();
            e
        };
        let save_dir = PathBuf::from(&self.opt.save_dir);
        if let Err(e) = std::fs::create_dir_all(&save_dir) {
            return Err(no_runner(e.into()));
        }
        make_private(&save_dir);
        // The session is shared from here on, so what start() would change in its options is
        // worked out first, in `prepare`.
        let prep = self.prepare();
        let mut args_all = {
            let mut a = self.cfg.runner_args.clone();
            a.extend(self.opt.runner_args.iter().cloned());
            // Not while frame stamps are drawn: they're colours a viewer reads back, drawn on the
            // processor's copy of the frame.
            if self.cfg.frames_on_card && !self.opt.stamp {
                a.push("-nv12".into());
            }
            a
        };
        let mut memory = self.cfg.memory_mb;
        if self.opt.gpu || args_all.iter().any(|a| a == "-processor-gl") {
            // A graphics driver needs what a software-rendered game never should, and OpenGL the
            // processor runs is a graphics driver too.
            memory = self.cfg.gpu_memory_mb;
        }
        args_all.extend(["-memory-mb".into(), memory.to_string()]);
        let plan = self.room_plan(&prep, &save_dir, args_all, memory);
        let Some(rooms) = self.cfg.rooms.clone() else {
            prep.system.release();
            return Err(no_runner(Error::msg("the game runner is missing from this install")));
        };
        let rn = match crate::room::enter(rooms.as_ref(), plan.ask.clone()).await {
            Ok(r) => r,
            Err(e) => {
                prep.system.release();
                return Err(no_runner(Error::Msg(e)));
            }
        };
        let load = plan.load(&self.opt, &rn);
        let room = rn.ctl.clone();
        self.runner_pid.store(room.pid(), Ordering::Release);
        *self.room.lock().unwrap_or_else(|e| e.into_inner()) = Some(room.clone());
        *self.stdin.lock().unwrap_or_else(|e| e.into_inner()) = Some(rn.input);
        *self.release_system.lock().unwrap_or_else(|e| e.into_inner()) = Some(prep.system);
        let started = Instant::now();

        // Give up on a game that won't load, however it fails.
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), Error>>();
        // The reader holds a sender and drops it when it ends, so the waiting thread learns that
        // the channel has been read to its end.
        let (pipes_tx, pipes_rx) = std::sync::mpsc::channel::<()>();
        let reader_thread = {
            let s = self.clone();
            let output = rn.output;
            std::thread::Builder::new().name("runner-reader".into()).spawn(move || {
                let _held = pipes_tx;
                s.clone().read_runner(output, ready_tx);
                s.set_quiet(true);
            })
        };
        self.spawn_loops();
        {
            let s = self.clone();
            let _ = std::thread::Builder::new().name("runner-wait".into()).spawn(move || {
                use std::sync::mpsc::RecvTimeoutError::{Disconnected, Timeout};
                let mut over = false;
                while !over {
                    match pipes_rx.recv_timeout(Duration::from_millis(100)) {
                        Err(Disconnected) => break,
                        Ok(()) | Err(Timeout) => over = room.ended(),
                    }
                }
                // What the runner wrote before it ended is read, and written where it goes, however
                // slow the disk is: that may be the game's save. Only once nothing has come for a
                // while is whatever still holds the channel something that outlived the runner,
                // with nothing more to say: the reader is left, or the session would never end.
                if over {
                    let grace = Duration::from_millis(PIPES_GRACE_MS.load(Ordering::Relaxed));
                    let end = Instant::now();
                    let mut wait = grace;
                    while let Err(Timeout) = pipes_rx.recv_timeout(wait) {
                        let quiet = s.quiet_since.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.max(end).elapsed());
                        if quiet.is_some_and(|q| q >= grace) || end.elapsed() >= PIPES_LIMIT {
                            tracing::warn!(session = %s.id, "something still holds the runner's channel; not waiting for it");
                            break;
                        }
                        wait = quiet.map_or(Duration::from_millis(100), |q| grace - q);
                    }
                }
                let ended = room.wait(ROOM_END_WAIT);
                s.runner_gone.store(true, Ordering::Release);
                drop(reader_thread);
                s.stderr.write(ended.log.as_bytes());
                s.runner_said.write(ended.log.as_bytes());
                if let Some(why) = &ended.why
                    && !s.stopping.load(Ordering::Acquire)
                {
                    s.set_exit_err_if_none(why);
                    s.died.store(true, Ordering::Release);
                }
                if ended.failed && s.exit_err.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                    *s.exit_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(describe_exit(&s.stderr.string()));
                    s.died.store(true, Ordering::Release);
                }
                if ended.failed && !s.stopping.load(Ordering::Acquire) {
                    tracing::warn!(session = %s.id, topic = "runner", stderr = %s.runner_said.string(), ran = ?started.elapsed(), "the runner ended");
                } else {
                    tracing::debug!(session = %s.id, topic = "runner", ran = ?started.elapsed(), "the runner ended");
                }
                if let Some(o) = s.release_system.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    o.release();
                }
                s.finish();
                s.mark_done();
            });
        }

        let load = serde_json::to_vec(&load).unwrap_or_default();
        let sent = self.command(ipc::CMD_LOAD, &[&load]);
        // Everything to restore goes right behind the load, ahead of anything that could tell the runner to quit:
        // a game left while still loading (another device started one) would otherwise write a blank battery save
        // and a fresh state over the person's own. The runner starts paused, so it's all in before the first frame.
        if sent.is_ok() {
            self.restore(&save_dir);
        }
        let _ = self.spawned.send_replace(true);
        if let Err(e) = sent {
            self.kill();
            return Err(e);
        }
        let began = Instant::now();
        // The larger consoles build caches and start whole operating systems. A security scanner
        // may also hold a program's first start for half a minute.
        let mut load_limit = if self.opt.gpu { Duration::from_secs(120) } else { Duration::from_secs(60) };
        if let Some(l) = self.opt.load_limit {
            load_limit = l;
        }
        match tokio::time::timeout(load_limit, ready_rx).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(e))) => {
                self.kill();
                self.done().await;
                let said = self.exit_err.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(v) = said {
                    // it knows why by now
                    if self.died.load(Ordering::Acquire) {
                        return Err(Error::RunnerDied(v));
                    }
                    return Err(Error::Msg(v));
                }
                return Err(e);
            }
            Ok(Err(_)) => {
                self.kill();
                self.done().await;
                return Err(Error::Stopped);
            }
            Err(_) => {
                tracing::warn!(session = %self.id, "the game took too long to load; stopping it");
                self.stopping.store(true, Ordering::Release);
                self.kill();
                self.done().await;
                return Err(Error::msg("the game took too long to load"));
            }
        }

        tracing::info!(session = %self.id, seconds = began.elapsed().as_secs_f64(), "game loaded");
        // However long that took, whoever started it has only now got a game to watch.
        self.view().no_viewer_since = Instant::now();
        self.loaded.store(true, Ordering::Release);
        self.send_start();
        Ok(())
    }

    /// Sends the runner the battery save and, when resuming, the automatic save.
    fn restore(&self, save_dir: &Path) {
        let Ok(dir) = SafeDir::open(save_dir) else { return };
        let ram = dir.read("save.srm", ipc::MAX_BLOB as u64).ok().filter(|b| !b.is_empty());
        if let Some(b) = &ram {
            self.command_quiet(ipc::CMD_SAVE_RAM, &[b]);
        }
        if !self.opt.resume {
            return;
        }
        let Ok(state) = read_limited(&save_dir.join("auto.state")) else { return };
        if state.is_empty() {
            return;
        }
        self.resumed.store(true, Ordering::Release); // first: a core that can't take it says so straight away
        self.command_quiet(ipc::CMD_STATE, &[&state]);
        // A battery save written after the state (left without saving, a crash, an upload) is the newer one: the
        // state must not put the old one back, so it goes in again after it.
        let changed = |name: &str| dir.metadata(name).and_then(|m| m.modified()).ok();
        if let Some(b) = &ram
            && changed("save.srm") > changed("auto.state")
        {
            self.command_quiet(ipc::CMD_SAVE_RAM, &[b]);
        }
    }

    /// Works out what a start needs before the session is shared: the system folder.
    fn prepare(&self) -> Prepared {
        let (system, err) =
            crate::ownsystem::own_system(&self.opt.core_id, &self.opt.system_dir, &self.opt.save_dir, &self.opt.core_options);
        if let Err(e) = err {
            // It can still be played, and saved with save slots.
            tracing::warn!(session = %self.id, "no folder of its own for memory cards: {e}");
            self.notices_add("Memory cards won't work in this game this time, because the server couldn't set up a folder for them. Save slots still work.");
        }
        Prepared { system }
    }

    /// What this game's room is asked for, and where each thing is in it afterwards.
    fn room_plan(&self, prep: &Prepared, save_dir: &Path, mut args: Vec<String>, memory_mb: i64) -> RoomPlan {
        let has = |a: &[String], f: &str| a.iter().any(|x| x == f);
        let gpu = self.opt.gpu || has(&args, "-gpu");
        let (home, shared_memory) = (has(&args, "-own-home"), has(&args, "-shared-memory"));
        let mut read = Vec::new();
        let core = (self.opt.core != ipc::TEST_CORE).then(|| {
            read.push(crate::room::core_grant(&self.opt.core, &self.opt.core_sha256, &mut args));
            Place::granted(read.len() - 1, None)
        });
        let rom = Path::new(&self.opt.rom);
        // What a sheet names is beside it, so the room gets their folder.
        let rom = if rom.is_file() && is_sheet(rom) {
            rom.parent().map(|dir| {
                read.push(Grant::Data(dir.to_path_buf()));
                Place::granted(read.len() - 1, rom.file_name().map(PathBuf::from))
            })
        } else {
            rom.exists().then(|| {
                read.push(Grant::Data(rom.to_path_buf()));
                Place::granted(read.len() - 1, None)
            })
        };
        let mut folder = |dir: &str| {
            if dir.is_empty() {
                return None;
            }
            let dir = Path::new(dir);
            if let Ok(below) = dir.strip_prefix(save_dir) {
                return Some(Place::Written(below.to_path_buf()));
            }
            dir.is_dir().then(|| {
                read.push(Grant::Data(dir.to_path_buf()));
                Place::granted(read.len() - 1, None)
            })
        };
        let system = folder(&prep.system.dir);
        let assets = folder(&self.opt.core_assets);
        let ask = Ask { args, read, write: save_dir.to_path_buf(), home, memory_mb, gpu, shared_memory };
        RoomPlan { ask, core, rom, system, assets }
    }

    fn notices_add(&self, text: &str) {
        self.ctl.extra_notices.lock().unwrap_or_else(|e| e.into_inner()).push(text.to_string());
    }

    fn set_quiet(&self, quiet: bool) {
        *self.quiet_since.lock().unwrap_or_else(|e| e.into_inner()) = quiet.then(Instant::now);
    }

    fn mark_done(&self) {
        self.done_flag.store(true, Ordering::Release);
        let _ = self.done.send_replace(true);
    }

    /// Sends a runner one message.
    pub(crate) fn command(&self, t: u8, parts: &[&[u8]]) -> Result<(), Error> {
        let mut g = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(w) = g.as_mut() else { return Err(Error::Stopped) };
        ipc::write(w, t, parts).map_err(|e| Error::Msg(e.to_string()))?;
        w.flush().map_err(|e| Error::Msg(e.to_string()))
    }

    /// Sends a command nobody waits for the answer to; an error here is the runner having gone.
    pub(crate) fn command_quiet(&self, t: u8, parts: &[&[u8]]) {
        let _ = self.command(t, parts);
    }

    pub(crate) fn exit_error(&self) -> Error {
        match self.exit_err.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(m) => Error::Msg(m),
            None => Error::Stopped,
        }
    }

    pub(crate) fn set_exit_err_if_none(&self, text: &str) {
        let mut e = self.exit_err.lock().unwrap_or_else(|e| e.into_inner());
        if e.is_none() {
            *e = Some(text.to_string());
        }
    }

    /// Handles everything the runner sends. Nothing here may block for long, or the game itself
    /// stalls behind the pipe.
    fn read_runner(self: Arc<Self>, stdout: Box<dyn Read + Send>, ready: tokio::sync::oneshot::Sender<Result<(), Error>>) {
        let mut ready = Some(ready);
        let mut is_ready = false;
        let mut timing = ipc::FrameTiming::default();
        let fail = |ready: &mut Option<tokio::sync::oneshot::Sender<Result<(), Error>>>, is_ready: &mut bool, e: Error| {
            if !*is_ready {
                if let Some(r) = ready.take() {
                    let _ = r.send(Err(e));
                }
                *is_ready = true;
            }
        };
        let mut rd = ipc::Reader::new(stdout);
        loop {
            self.set_quiet(true);
            let message = rd.read_message();
            self.set_quiet(false);
            let (t, p) = match message {
                Ok((t, p)) => (t, p),
                Err(ipc::Error::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    fail(&mut ready, &mut is_ready, self.exit_error());
                    return;
                }
                Err(e) => {
                    tracing::warn!(session = %self.id, "the runner sent something invalid; stopping it: {e}");
                    fail(&mut ready, &mut is_ready, Error::Msg(e.to_string()));
                    self.kill();
                    return;
                }
            };
            match t {
                ipc::MSG_READY => {
                    if is_ready {
                        continue; // once is what it's for
                    }
                    let mut info: ipc::Ready = match serde_json::from_slice(p) {
                        Ok(i) => i,
                        Err(_) => {
                            fail(&mut ready, &mut is_ready, Error::msg("the runner described the game in a way that makes no sense"));
                            self.kill();
                            return;
                        }
                    };
                    if info.fps.is_nan()
                        || info.fps <= 0.0
                        || info.fps > 240.0
                        || info.sample_rate < 0.0
                        || info.sample_rate > 384000.0
                        || info.sample_rate.is_nan()
                    {
                        fail(&mut ready, &mut is_ready, Error::msg("the runner described the game in a way that makes no sense"));
                        self.kill();
                        return;
                    }
                    info.devices = clean_devices(info.devices);
                    {
                        let mut v = self.view();
                        v.rate = info.sample_rate;
                        v.info = info;
                    }
                    is_ready = true;
                    if let Some(r) = ready.take() {
                        let _ = r.send(Ok(()));
                    }
                }
                ipc::MSG_TIMING => {
                    timing = ipc::parse_frame_timing(p).unwrap_or_default();
                }
                ipc::MSG_VIDEO => {
                    let now = unix_nanos();
                    let (hdr, data) = match ipc::parse_video(p) {
                        Ok(x) => x,
                        Err(e) => {
                            tracing::warn!(session = %self.id, "bad video from the runner: {e}");
                            continue;
                        }
                    };
                    let changed;
                    {
                        let mut f = self.frames();
                        f.frame.clear();
                        f.frame.extend_from_slice(data);
                        changed = hdr.width != f.frame_hdr.width || hdr.height != f.frame_hdr.height;
                        f.frame_hdr = hdr;
                        f.fresh = true;
                        f.trace = FrameTrace {
                            timing,
                            input_server: self.inputs.when(timing.input_seq),
                            server_in: now,
                            ..FrameTrace::default()
                        };
                    }
                    if timing.run_start > 0 && timing.run_end >= timing.run_start {
                        self.frame_times.add(
                            (timing.run_end - timing.run_start) as f64 / 1e6,
                            (now - timing.run_end) as f64 / 1e6,
                            timing.run_end,
                        );
                    }
                    self.last_frame.store(now, Ordering::Relaxed);
                    self.stats.made.fetch_add(1, Ordering::Relaxed);
                    self.note_frame(changed, hdr);
                    self.signal_frame();
                }
                ipc::MSG_DUPE => {
                    let now = unix_nanos();
                    {
                        let mut f = self.frames();
                        f.trace = FrameTrace {
                            timing,
                            input_server: self.inputs.when(timing.input_seq),
                            server_in: now,
                            ..FrameTrace::default()
                        };
                        f.dupe = true;
                    }
                    self.last_frame.store(now, Ordering::Relaxed);
                    self.stats.made.fetch_add(1, Ordering::Relaxed);
                    self.signal_frame();
                }
                ipc::MSG_AUDIO if p.len() % 4 == 0 => {
                    // a stalled encoder drops sound rather than the game
                    let _ = self.audio_tx.try_send(p.to_vec());
                }
                ipc::MSG_STATE if p.len() >= 4 => {
                    let id = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    self.deliver_state(id, &p[4..]);
                }
                ipc::MSG_SAVE_RAM => {
                    if let Err(e) = write_battery(Path::new(&self.opt.save_dir), p) {
                        tracing::warn!(session = %self.id, "writing battery save: {e}");
                    }
                }
                ipc::MSG_EVENT => self.handle_event(p),
                ipc::MSG_ERROR => {
                    let msg = truncate(&String::from_utf8_lossy(p), 500);
                    *self.exit_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
                    tracing::warn!(session = %self.id, "the runner failed: {msg}");
                    fail(&mut ready, &mut is_ready, Error::Msg(msg));
                }
                _ => {}
            }
        }
    }

    pub(crate) fn signal_frame(&self) {
        self.frame_ready.notify_one();
    }

    fn handle_event(&self, p: &[u8]) {
        let Ok(mut e) = serde_json::from_slice::<ipc::Event>(p) else { return };
        if self.note_event(&e) {
            return;
        }
        match e.kind.as_str() {
            "log" => {
                tracing::debug!(session = %self.id, topic = "core", text = %truncate(&e.text, 300));
                return;
            }
            "shutdown" => {
                tracing::info!(session = %self.id, "the game shut itself down");
                self.end_with(END_QUIT);
                let s = self.me();
                self.rt().spawn(async move { s.stop().await });
            }
            "geometry" => self.note_geometry(&e),
            "rotation" => {
                // Cores say this while loading, before anyone is watching.
                self.view().turns = e.turns & 3;
            }
            "disc" => {
                let mut v = self.view();
                v.info.disc = e.index;
                v.info.discs = e.count;
            }
            "avinfo" => {
                self.note_geometry(&e);
                if e.fps > 0.0 && e.fps <= 240.0 {
                    // A game that changes its own rate may now be close to a screen's, or no longer.
                    let mut v = self.view();
                    if v.info.fps != e.fps {
                        v.info.fps = e.fps;
                        self.update_pace_locked(&mut v);
                    }
                }
                if e.rate > 0.0 && e.rate <= 384000.0 {
                    let mut v = self.view();
                    if v.rate != e.rate {
                        v.rate = e.rate;
                        self.stop_opus_locked(&mut v);
                        if self.any_opus_locked(&v) {
                            self.start_opus_locked(&mut v);
                        }
                    }
                }
            }
            _ => {}
        }
        match e.kind.as_str() {
            "rumble" => {
                self.note_rumble(e.port, e.effect, e.strength);
                return;
            }
            "motion" => {
                self.note_motion(&e);
                return;
            }
            "led" => {
                self.note_led(e.index, e.state);
                return;
            }
            _ => {}
        }
        e.text = truncate(&e.text, 300);
        if let Ok(b) = serde_json::to_vec(&e) {
            self.broadcast_event(&b);
        }
    }

    /// Keeps the picture's shape up to date for whoever connects next.
    fn note_geometry(&self, e: &ipc::Event) {
        if e.width <= 0 || e.height <= 0 || e.width as usize > ipc::MAX_DIMENSION || e.height as usize > ipc::MAX_DIMENSION {
            return;
        }
        let mut v = self.view();
        v.info.width = e.width;
        v.info.height = e.height;
        v.info.aspect = e.aspect;
    }

    /// Applies a message from a viewer: an 11-byte pad state or a pointer state. Malformed ones and
    /// players beyond what the player offers are ignored.
    pub fn input(&self, p: &[u8]) {
        if p.len() == ipc::POINTER_SIZE {
            if ipc::parse_pointer(p).is_some() {
                self.view().last_input = Instant::now();
                self.command_quiet(ipc::CMD_POINTER, &[p]);
            }
            return;
        }
        let Some(inp) = ipc::parse_input(p) else { return };
        if inp.port < 0 || inp.port as usize >= MAX_PLAYERS {
            return;
        }
        // Clients repeat their state now and then, so that a lost packet heals. A repeat isn't
        // someone playing, so it doesn't hold off the idle limit, and the runner already has it.
        self.inputs.note(ipc::input_stamp(p));
        let mut full = [0u8; ipc::INPUT_SIZE_FULL];
        let n = p.len().min(full.len());
        full[..n].copy_from_slice(&p[..n]); // a state with no triggers has them let go
        let changed = {
            let mut v = self.view();
            let changed = full != v.last_pad[inp.port as usize];
            if changed {
                v.last_pad[inp.port as usize] = full;
                v.last_input = Instant::now();
            }
            changed
        };
        if changed {
            self.command_quiet(ipc::CMD_INPUT, &[p]);
        }
    }

    /// Plugs a kind of controller into a port, if the core offered that kind.
    pub fn set_device(&self, port: i32, id: u32) -> Result<(), Error> {
        let mut v = self.view();
        for d in v.info.devices.iter_mut() {
            if d.port != port {
                continue;
            }
            if d.types.iter().any(|t| t.id == id) {
                d.current = id;
                let mut p = [0u8; ipc::DEVICE_SIZE];
                p[0] = port as u8;
                p[1..].copy_from_slice(&id.to_le_bytes());
                return self.command(ipc::CMD_DEVICE, &[&p]);
            }
        }
        Err(Error::NoDevice)
    }

    /// The console's reset button.
    pub fn reset(&self) -> Result<(), Error> {
        self.command(ipc::CMD_RESET, &[])
    }

    /// Swaps the disc in a game that has several.
    pub fn change_disc(&self, index: i32) -> Result<(), Error> {
        let count = self.view().info.discs;
        if index < 0 || index >= count || index > 255 {
            return Err(Error::msg("this game has no such disc"));
        }
        self.command(ipc::CMD_DISC, &[&[index as u8]])
    }

    /// Stops or restarts the game, as a menu does.
    pub fn pause(&self, on: bool) -> Result<(), Error> {
        let mut v = self.view();
        v.menu_paused = on;
        self.apply_pause_locked(&mut v);
        Ok(())
    }

    /// Saves the game and ends it. It returns once everything is written.
    pub async fn stop(&self) {
        if !self.stop_once.swap(true, Ordering::AcqRel) {
            tracing::info!(session = %self.id, ran = ?self.began.elapsed(), "stopping the game");
            self.stop_asked.store(true, Ordering::Release);
            self.stopping.store(true, Ordering::Release);
            // a runner may be on its way, and this needs its pipes
            let mut sp = self.spawned.subscribe();
            let _ = sp.wait_for(|v| *v).await;
            if self.room.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                let keep: u8 = if self.ctl.no_auto_save.load(Ordering::Relaxed) { 0 } else { 1 };
                // Not waited for: a runner that has stopped reading would hold this forever.
                let s = self.me();
                std::thread::spawn(move || {
                    if s.command(ipc::CMD_QUIT, &[&[keep]]).is_err() {
                        s.kill();
                    }
                });
                // The larger consoles have more to save, and a save is worth waiting for.
                let limit = if self.opt.gpu { Duration::from_secs(45) } else { Duration::from_secs(15) };
                if tokio::time::timeout(limit, self.done()).await.is_err() {
                    tracing::warn!(session = %self.id, "the runner did not stop in time; ending it");
                    self.kill();
                }
                *self.stdin.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        self.done().await;
    }

    pub(crate) fn kill(&self) {
        if self.runner_gone.load(Ordering::Acquire) {
            return;
        }
        if let Some(room) = self.room.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            room.stop();
        }
    }

    /// Runs once the runner has gone. If nobody asked it to go, viewers are told why before their
    /// connections close, or they would only see a lost connection.
    fn finish(&self) {
        self.manager().remove(self);
        let mut why = "This game was stopped and saved. It may have been started on another device.".to_string();
        if let Some(v) = self.exit_err.lock().unwrap_or_else(|e| e.into_inner()).clone()
            && !self.stopping.load(Ordering::Acquire)
        {
            why = v;
        }
        let code = self.end_code_now();
        let enc = self.view().enc_name.clone();
        if self.stopping.load(Ordering::Acquire) {
            tracing::info!(session = %self.id, ran = ?self.began.elapsed(), code, why = %truncate(&why, 300), encoder = %enc, "game session ended");
        } else {
            tracing::warn!(session = %self.id, ran = ?self.began.elapsed(), code, why = %truncate(&why, 300), encoder = %enc, "game session ended");
        }
        let had_viewers = !self.snapshot_viewers().is_empty();
        if had_viewers && let Ok(b) = serde_json::to_vec(&serde_json::json!({"type": "ended", "code": code, "text": truncate(&why, 300)})) {
            self.broadcast_event(&b);
            std::thread::sleep(Duration::from_millis(300));
        }
        let vs = {
            let mut v = self.view();
            let vs = v.viewers.clone();
            self.stop_encoders_locked(&mut v);
            vs
        };
        for v in vs {
            v.close();
        }
        self.cleanup();
    }

    pub(crate) fn cleanup(&self) {
        if self.clean_once.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(save) = SafeDir::open(Path::new(&self.opt.save_dir)) {
            let _ = save.remove_all(crate::discnames::DISC_FOLDER_NAME);
        }
        if let Some(c) = &self.opt.cleanup {
            c();
        }
    }

    /// Says whether a running game has stopped making frames. Its process is alive, so nothing else
    /// would notice, and the player would show one still picture.
    pub(crate) fn stuck(&self) -> bool {
        if self.view().paused || self.ctl.rewinding.load(Ordering::Relaxed) {
            return false; // held at the start of what's kept, a rewind shows the same picture
        }
        let last = self.last_frame.load(Ordering::Relaxed);
        last != 0 && Duration::from_nanos((unix_nanos() - last).max(0) as u64) > STUCK_LIMIT
    }

    pub(crate) fn idle_too_long(&self) -> bool {
        if !self.loaded.load(Ordering::Acquire) {
            return false; // nobody can be watching yet, and loading has its own limit
        }
        let v = self.view();
        if self.watchers_locked(&v) == 0 {
            return v.no_viewer_since.elapsed() > NO_VIEWER_LIMIT;
        }
        v.last_input.elapsed() > IDLE_LIMIT
    }

    /// Notes why the game is ending, for the "ended" event. The first reason given stands.
    pub(crate) fn end_with(&self, code: &'static str) {
        let mut c = self.end_code.lock().unwrap_or_else(|e| e.into_inner());
        if c.is_none() {
            *c = Some(code);
        }
    }

    pub(crate) fn end_code_now(&self) -> &'static str {
        if let Some(c) = *self.end_code.lock().unwrap_or_else(|e| e.into_inner()) {
            return c;
        }
        if self.stopping.load(Ordering::Acquire) { END_STOPPED } else { END_CRASHED }
    }

    /// The runner's process, for measuring what it uses; 0 when there's none.
    pub fn runner_pid(&self) -> u32 {
        self.runner_pid.load(Ordering::Acquire)
    }

    /// Takes how long the runner took per frame, and starts counting again.
    pub fn frame_times(&self) -> crate::timing::FrameTimes {
        self.frame_times.take()
    }

    /// Says what's running for this game right now. Anything not running is 0.
    pub fn processes(&self) -> ProcessIds {
        let v = self.view();
        ProcessIds {
            runner: self.runner_pid(),
            video: v.h264.as_ref().map_or(0, |e| e.pid()),
            audio: v.opus.as_ref().map_or(0, |e| e.pid()),
            video_starts: v.video_starts,
        }
    }

    /// A copy of the newest picture to leave the core, for comparing with what a viewer sees.
    pub fn raw_frame(&self) -> (ipc::VideoHeader, Vec<u8>) {
        let f = self.frames();
        if f.fresh { (f.frame_hdr, f.frame.clone()) } else { (f.shown_hdr, f.shown.as_ref().clone()) }
    }

    /// The encode counters, for measuring.
    pub fn encode_stats(&self) -> &EncodeStats {
        &self.stats
    }
}

/// What's running for a game, for tools that watch or test it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ProcessIds {
    /// The runner.
    pub runner: u32,
    /// The video encoder.
    pub video: u32,
    /// The sound encoder.
    pub audio: u32,
    /// How many times a video encoder has been started in this game.
    #[serde(rename = "videoStarts")]
    pub video_starts: u32,
}

struct Prepared {
    system: crate::ownsystem::OwnSystem,
}

/// Where something of a game is inside its room.
enum Place {
    /// An entry of what it reads, or a name under it.
    Granted(usize, Option<PathBuf>),
    /// Under the folder it writes.
    Written(PathBuf),
}

impl Place {
    fn granted(at: usize, below: Option<PathBuf>) -> Place {
        Place::Granted(at, below)
    }

    fn inside(&self, room: &Room) -> String {
        let (base, below) = match self {
            Place::Granted(at, below) => (room.read.get(*at).cloned().unwrap_or_default(), below.as_deref()),
            Place::Written(below) => (room.write.clone(), Some(below.as_path())),
        };
        match below {
            Some(b) if !b.as_os_str().is_empty() => Path::new(&base).join(b).to_string_lossy().into_owned(),
            _ => base,
        }
    }
}

struct RoomPlan {
    ask: Ask,
    core: Option<Place>,
    rom: Option<Place>,
    system: Option<Place>,
    assets: Option<Place>,
}

impl RoomPlan {
    /// The load command, in the room's own paths.
    fn load(&self, opt: &Options, room: &Room) -> ipc::Load {
        let at = |p: &Option<Place>, or: &str| p.as_ref().map_or_else(|| or.to_string(), |p| p.inside(room));
        ipc::Load {
            core: at(&self.core, &opt.core),
            rom: at(&self.rom, &opt.rom),
            system: at(&self.system, ""),
            save: room.write.clone(),
            options: opt.core_options.clone(),
            assets: at(&self.assets, ""),
            prefer_devices: opt.prefer_devices.clone(),
            stamp: opt.stamp,
            ..ipc::Load::default()
        }
    }
}

/// A file that names others beside it.
fn is_sheet(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "m3u" | "cue" | "gdi" | "ccd" | "toc")
}

fn make_private(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = p;
}

/// Reads as the player's own file, up to what a message may hold.
pub(crate) fn read_limited(path: &Path) -> Result<Vec<u8>, Error> {
    let (dir, name) = in_folder(path)?;
    let dir = SafeDir::open(dir)?;
    if dir.metadata(name)?.len() > ipc::MAX_BLOB as u64 {
        return Err(Error::msg("the save state is too large"));
    }
    Ok(dir.read(name, ipc::MAX_BLOB as u64)?)
}

/// A file's folder and name.
fn in_folder(path: &Path) -> std::io::Result<(&Path, &str)> {
    match (path.parent(), path.file_name().and_then(|n| n.to_str())) {
        (Some(dir), Some(name)) => Ok((dir, name)),
        _ => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

/// Says in plain words why a runner ended by itself, from what it left on its error stream.
pub fn describe_exit(stderr: &str) -> String {
    if stderr.contains("out of memory") || stderr.contains("cannot allocate memory") {
        return "The emulator ran out of memory running this game.".into();
    }
    if stderr.contains("Exception 0xc000001d") || stderr.contains("SIGILL") {
        return "The emulator crashed: it needs something this processor doesn't have. Another core may work; you can choose one in Settings, Consoles & cores.".into();
    }
    "The emulator crashed while running this game. Another core may work; you can choose one in Settings, Consoles & cores.".into()
}

/// Keeps what a runner says about controllers within reason: it's text that reaches a page, from a
/// process that may have been taken over.
pub(crate) fn clean_devices(input: Vec<ipc::PortDevices>) -> Vec<ipc::PortDevices> {
    input
        .into_iter()
        .take(8)
        .filter(|p| p.port >= 0 && (p.port as usize) < MAX_PLAYERS)
        .map(|p| ipc::PortDevices {
            port: p.port,
            current: p.current,
            types: p.types.into_iter().take(32).map(|t| ipc::DeviceType { id: t.id, name: truncate(&t.name, 64) }).collect(),
        })
        .collect()
}

/// Writes the game's own battery save. An unchanged one is left alone, so that its time says when it last
/// changed. One of another size (another core) or wiped blank has the old one set aside first.
fn write_battery(dir: &Path, new: &[u8]) -> std::io::Result<()> {
    let old = SafeDir::open(dir).and_then(|d| d.read("save.srm", ipc::MAX_BLOB as u64)).ok();
    if let Some(old) = old {
        if old == new {
            return Ok(());
        }
        let blank = |b: &[u8]| b.iter().all(|x| *x == 0) || b.iter().all(|x| *x == 0xff);
        if old.len() != new.len() || (blank(new) && !blank(&old)) {
            crate::control::keep_battery(dir)?;
        }
    }
    write_atomic(&dir.join("save.srm"), new)
}

/// Replaces a file in one step, so a crash leaves the old save whole.
pub(crate) fn write_atomic(path: &Path, b: &[u8]) -> std::io::Result<()> {
    let (dir, name) = in_folder(path)?;
    // A test's way of having a disk that takes its time.
    #[cfg(test)]
    if dir.join(".slow-disk").exists() {
        std::thread::sleep(Duration::from_secs(6));
    }
    SafeDir::open(dir)?.write(name, b)
}
