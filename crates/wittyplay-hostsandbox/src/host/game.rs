// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One game: a running emulator with its capture and encoder.

use std::fs::File;
use std::io::Write;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::io::AsyncWrite;
use tokio::process::Command;
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;
use wittyplay_docker::Error;
use wittyplay_inputagent::{Agent, CONTROL_MARK, CONTROL_SIZE, Sink, parse_keys};

use super::encoder::encoder_args;
use super::plan::Plan;
use super::platform::{self, BoxGuard, Capture, CaptureError, Window};
use super::runtime::{PERM_SCREEN_RECORDING, Permission, log_permissions};

/// How long an emulator has to show its window.
pub(crate) const WINDOW_WAIT: Duration = Duration::from_secs(45);

/// How soon after starting an encoder's end counts as never having worked.
pub(crate) const EARLY_END: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The game's log file, shared by what writes into it.
#[derive(Clone)]
pub(crate) struct LogFile(Arc<Mutex<File>>);

impl LogFile {
    pub(crate) fn new(f: File) -> Self {
        LogFile(Arc::new(Mutex::new(f)))
    }

    /// Writes one line of this program's own.
    pub(crate) fn line(&self, s: &str) {
        let _ = writeln!(lock(&self.0), "{s}");
    }

    /// Another handle on the same file, for a child's output.
    pub(crate) fn stdio(&self) -> std::io::Result<Stdio> {
        Ok(Stdio::from(lock(&self.0).try_clone()?))
    }
}

/// Says a graphics card's encoder stopped by itself straight after starting: a card or a driver that can't
/// encode after all, which FFmpeg only finds out once it runs. `asked`: it was stopped on purpose (the game
/// ended, or the bitrate changed).
pub(crate) fn ended_at_once(encoder: &str, ran: Duration, asked: bool) -> bool {
    !encoder.is_empty() && encoder != "x264" && !asked && ran < EARLY_END
}

/// Has the rest of a game encoded by the processor. Says whether it changed anything: a game that was already
/// on the processor has nothing to fall back to.
pub(crate) fn fall_back_to_processor(p: &mut Plan) -> bool {
    if p.encoder.is_empty() || p.encoder == "x264" {
        return false;
    }
    p.encoder = "x264".into();
    true
}

/// Hands an input agent a sink that exists only once the window does.
struct LateSink {
    slot: Arc<Mutex<Option<Box<dyn Sink>>>>,
}

impl Sink for LateSink {
    fn key(&mut self, name: &str, down: bool) -> Result<(), wittyplay_inputagent::Error> {
        match lock(&self.slot).as_mut() {
            Some(s) => s.key(name, down),
            None => Ok(()),
        }
    }

    fn pointer(&mut self, x: f64, y: f64, pressed: bool) -> Result<(), wittyplay_inputagent::Error> {
        match lock(&self.slot).as_mut() {
            Some(s) => s.pointer(x, y, pressed),
            None => Ok(()),
        }
    }
}

struct State {
    kbps: i64,
    stopped: bool,
    /// Something here asked it to stop: not a crash.
    asked: bool,
    enc: Option<Arc<Encoder>>,
    exit_code: Option<i32>,
}

/// A running emulator with its capture and encoder.
pub(crate) struct Game {
    plan: Mutex<Plan>,
    ff: String,
    log: LogFile,
    tag: (String, String),
    pub(crate) pid: u32,
    boxed: Arc<BoxGuard>,
    done: watch::Sender<bool>,
    state: Mutex<State>,
    slot: Arc<Mutex<Option<Box<dyn Sink>>>>,
    sink_ready: AtomicBool,
    agent: Mutex<Agent>,
    cancel: CancellationToken,
}

/// Starts the emulator and, in the background, what streams it.
pub(crate) fn start_game(cancel: CancellationToken, pl: Plan, ff: String, log: LogFile, tag: (String, String)) -> Result<Arc<Game>, Error> {
    for d in [pl.save_dir.clone(), format!("{}/home", pl.save_dir), format!("{}/tmp", pl.save_dir), format!("{}/config", pl.save_dir)] {
        let d = std::path::PathBuf::from(d.replace('/', std::path::MAIN_SEPARATOR_STR));
        make_private_dir(&d)?;
    }
    let keys = match parse_keys(&pl.keys) {
        Ok(k) => k,
        Err(e) => {
            log.line(&format!("wittyplay: the key map is unreadable, so the default one is used: {e}"));
            wittyplay_inputagent::default_keys()
        }
    };
    let spawned = platform::spawn_emulator(&pl, lock(&log.0).try_clone()?).map_err(|e| e.context("boxing the emulator in"))?;
    let (done, _) = watch::channel(false);
    let slot: Arc<Mutex<Option<Box<dyn Sink>>>> = Arc::default();
    let kbps = pl.kbps;
    let g = Arc::new_cyclic(|w: &std::sync::Weak<Game>| {
        let weak = w.clone();
        let agent = Agent::new(LateSink { slot: slot.clone() }).with_keys(keys).with_bitrate(move |k| {
            if let Some(g) = weak.upgrade() {
                g.set_bitrate(i64::from(k));
            }
        });
        Game {
            plan: Mutex::new(pl),
            ff,
            log,
            tag,
            pid: spawned.pid,
            boxed: spawned.boxed.clone(),
            done,
            state: Mutex::new(State { kbps, stopped: false, asked: false, enc: None, exit_code: None }),
            slot,
            sink_ready: AtomicBool::new(false),
            agent: Mutex::new(agent),
            cancel: cancel.clone(),
        }
    });
    let g2 = g.clone();
    let wait = spawned.wait;
    tokio::spawn(async move {
        let code = wait.await;
        let enc = {
            let mut st = lock(&g2.state);
            st.stopped = true;
            st.exit_code = Some(code);
            st.enc.take()
        };
        if let Some(e) = enc {
            e.close();
        }
        g2.boxed.close();
        g2.done.send_replace(true);
    });
    let g3 = g.clone();
    tokio::spawn(async move { g3.stream().await });
    Ok(g)
}

fn make_private_dir(d: &std::path::Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(d)
}

impl Game {
    fn info(&self, msg: &str) {
        tracing::info!(session = self.tag.0, emulator = self.tag.1, "{msg}");
    }

    fn warn(&self, msg: &str) {
        tracing::warn!(session = self.tag.0, emulator = self.tag.1, "{msg}");
    }

    /// Whether something here asked it to stop.
    pub(crate) fn asked(&self) -> bool {
        lock(&self.state).asked
    }

    /// The emulator's exit code, once it has gone.
    pub(crate) fn exit_code(&self) -> Option<i32> {
        lock(&self.state).exit_code
    }

    /// Waits for the emulator to have gone.
    pub(crate) async fn wait(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    /// Waits for the emulator's window, then captures and encodes it until the game ends. The encoder starts
    /// again at a new bitrate when asked, and after anything else stops it.
    async fn stream(self: Arc<Self>) {
        let win = match platform::find_window(self.pid, &self.boxed, WINDOW_WAIT).await {
            Ok(w) => w,
            Err(e) => {
                self.log.line(&format!("wittyplay: the emulator's window never appeared: {e}"));
                tracing::warn!(session = self.tag.0, emulator = self.tag.1, waited = ?WINDOW_WAIT, err = e, "the emulator's window never appeared; ending it");
                self.stop(true);
                return;
            }
        };
        self.info("found the emulator's window");
        let (w, h) = {
            let p = lock(&self.plan);
            (p.width, p.height)
        };
        if let Some(sink) = platform::new_sink(self.pid, &win, w, h) {
            *lock(&self.slot) = Some(sink);
        }
        self.sink_ready.store(true, Ordering::SeqCst);
        let mut done = self.done.subscribe();
        while !self.cancel.is_cancelled() {
            let kbps = {
                let st = lock(&self.state);
                if st.stopped {
                    return;
                }
                st.kbps
            };
            let plan = lock(&self.plan).clone();
            match start_encoder(&self.cancel, &self.ff, &plan, kbps, &win, &self.log).await {
                Err(e) => {
                    self.log.line(&format!("wittyplay: the encoder wouldn't start: {e}"));
                    if let CaptureError::NoPermission(_) = e {
                        // Each game refused says so, as nothing else will tell its owner.
                        let mut perms = platform::permissions();
                        if perms.is_empty() {
                            perms = vec![Permission { name: PERM_SCREEN_RECORDING.into(), granted: false }];
                        }
                        log_permissions(&perms);
                        tracing::warn!(session = self.tag.0, emulator = self.tag.1, err = %e, "the system refused to let the server capture the emulator; ending it");
                        self.stop(true);
                        return;
                    }
                    tracing::warn!(session = self.tag.0, emulator = self.tag.1, kbps, encoder = plan.encoder, err = %e, "the encoder wouldn't start");
                    self.processor_encodes("it wouldn't start");
                }
                Ok(enc) => {
                    tracing::info!(session = self.tag.0, emulator = self.tag.1, kbps, encoder = plan.encoder, "encoder started");
                    let started = Instant::now();
                    lock(&self.state).enc = Some(enc.clone());
                    enc.wait().await;
                    let asked = {
                        let st = lock(&self.state);
                        st.stopped || st.kbps != kbps
                    };
                    if ended_at_once(&plan.encoder, started.elapsed(), asked) {
                        self.processor_encodes("it ended as soon as it started");
                    }
                }
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return,
                _ = done.wait_for(|v| *v) => return,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
    }

    /// Has the rest of this game encoded by the processor, after the graphics card's encoder failed: the next
    /// try in the stream loop uses it.
    pub(crate) fn processor_encodes(&self, why: &str) {
        let mut p = lock(&self.plan);
        let was = p.encoder.clone();
        if fall_back_to_processor(&mut p) {
            tracing::warn!(
                session = self.tag.0,
                emulator = self.tag.1,
                encoder = was,
                why,
                "the graphics card's encoder failed, so the processor encodes this game"
            );
        }
    }

    /// Changes the bitrate; the loop in `stream` starts the encoder again at the new rate, with a keyframe.
    pub(crate) fn set_bitrate(&self, kbps: i64) {
        let kbps = kbps.clamp(800, 50000);
        let (old, enc) = {
            let mut st = lock(&self.state);
            if kbps == st.kbps {
                return;
            }
            let old = st.kbps;
            st.kbps = kbps;
            (old, st.enc.clone())
        };
        tracing::info!(session = self.tag.0, emulator = self.tag.1, kbps, was = old, "the stream's bitrate changed");
        if let Some(e) = enc {
            e.close();
        }
    }

    /// Passes one message from the player to the emulator: keys, the pointer, or a request for another bitrate.
    pub(crate) fn input(&self, msg: &[u8]) -> Result<(), Error> {
        if !self.sink_ready.load(Ordering::SeqCst) {
            // The window isn't up yet: only a bitrate request means anything.
            if msg.len() == CONTROL_SIZE && msg[0] == CONTROL_MARK {
                let kbps = i64::from(msg[1]) | i64::from(msg[2]) << 8;
                lock(&self.state).kbps = kbps.clamp(800, 50000);
            }
            return Ok(());
        }
        lock(&self.agent).handle(msg).map_err(|e| Error::Message(e.to_string()))
    }

    /// Lets go of every key held, when the player goes.
    pub(crate) fn release(&self) {
        if self.sink_ready.load(Ordering::SeqCst) {
            lock(&self.agent).release();
        }
    }

    /// Freezes or thaws the emulator.
    pub(crate) fn suspend(&self, paused: bool) -> Result<(), Error> {
        platform::suspend(self.pid, &self.boxed, paused)
    }

    /// Ends the emulator: politely, or now.
    pub(crate) fn stop(&self, now: bool) {
        let enc = {
            let mut st = lock(&self.state);
            st.stopped = true;
            st.asked = true;
            st.enc.clone()
        };
        if let Some(e) = enc {
            e.close();
        }
        let _ = platform::suspend(self.pid, &self.boxed, false);
        if now {
            platform::kill(self.pid, &self.boxed);
        } else {
            platform::terminate(self.pid, &self.boxed);
        }
    }

    pub(crate) fn logger_note(&self, msg: &str) {
        self.info(msg);
    }

    pub(crate) fn warn_note(&self, msg: &str) {
        self.warn(msg);
    }
}

/// FFmpeg, with what feeds it.
pub(crate) struct Encoder {
    feed: Arc<dyn Capture>,
    closed: AtomicBool,
    kill: Notify,
    done: watch::Sender<bool>,
}

impl Encoder {
    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.feed.close();
            self.kill.notify_one();
        }
    }

    async fn wait(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }
}

#[cfg(unix)]
fn audio_pipe(cmd: &mut Command) -> std::io::Result<(Box<dyn AsyncWrite + Send + Unpin>, std::os::fd::OwnedFd)> {
    use std::os::fd::AsRawFd;
    let (tx, rx) = tokio::net::unix::pipe::pipe()?;
    let rx_fd = rx.into_blocking_fd()?;
    let raw = rx_fd.as_raw_fd();
    // SAFETY: the closure runs in the child between fork and exec, so it may only call async-signal-safe
    // functions: dup2 and fcntl are. It makes FFmpeg's descriptor 3 a copy of the pipe's read end, with
    // close-on-exec off, which is how `-i pipe:3` finds it.
    unsafe {
        cmd.pre_exec(move || {
            if raw == 3 {
                if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(raw, 3) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok((Box::new(tx), rx_fd))
}

async fn start_encoder(
    cancel: &CancellationToken,
    ff: &str,
    pl: &Plan,
    kbps: i64,
    win: &Window,
    log: &LogFile,
) -> Result<Arc<Encoder>, CaptureError> {
    let feed: Arc<dyn Capture> = Arc::from(platform::new_capture(win, pl.width, pl.height, pl.fps)?);
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut inputs = feed.inputs();
    let other = |e: std::io::Error| {
        feed.close();
        CaptureError::Other(e.to_string())
    };
    let want_video = inputs.iter().any(|i| i == "pipe:0");
    let want_audio = inputs.iter().any(|i| i == "pipe:3");
    // Windows has no descriptor 3 to give FFmpeg: the sound goes through a named pipe it opens by name.
    #[cfg(windows)]
    let mut named = None;
    #[cfg(windows)]
    if want_audio {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = format!(r"\\.\pipe\wittyplay-audio-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let server = tokio::net::windows::named_pipe::ServerOptions::new()
            .first_pipe_instance(true)
            .access_inbound(false)
            .access_outbound(true)
            .create(&name)
            .map_err(other)?;
        for i in &mut inputs {
            if i == "pipe:3" {
                *i = name.clone();
            }
        }
        named = Some(server);
    }
    let args = encoder_args(&inputs, &pl.encoder, pl.fps, kbps, pl.rtp_video, pl.rtp_audio);
    let mut cmd = Command::new(ff);
    cmd.args(&args).stdout(log.stdio().map_err(other)?).stderr(log.stdio().map_err(other)?).kill_on_drop(true);
    platform::hide_console(&mut cmd);
    cmd.stdin(if want_video { Stdio::piped() } else { Stdio::null() });
    let mut audio: Option<Box<dyn AsyncWrite + Send + Unpin>> = None;
    #[cfg(unix)]
    let mut keep_fd: Option<std::os::fd::OwnedFd> = None;
    #[cfg(unix)]
    if want_audio {
        let (w, fd) = audio_pipe(&mut cmd).map_err(other)?;
        audio = Some(w);
        keep_fd = Some(fd);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            feed.close();
            return Err(CaptureError::Other(e.to_string()));
        }
    };
    #[cfg(unix)]
    drop(keep_fd); // FFmpeg has its own copy
    #[cfg(windows)]
    if let Some(server) = named {
        // FFmpeg opens the pipe as it starts.
        match tokio::time::timeout(Duration::from_secs(10), server.connect()).await {
            Ok(Ok(())) => audio = Some(Box::new(server)),
            _ => {
                let _ = child.start_kill();
                feed.close();
                return Err(CaptureError::Other("FFmpeg didn't open the sound pipe".into()));
            }
        }
    }
    let video: Option<Box<dyn AsyncWrite + Send + Unpin>> = child.stdin.take().map(|s| Box::new(s) as _);
    let (done, _) = watch::channel(false);
    let e = Arc::new(Encoder { feed: feed.clone(), closed: AtomicBool::new(false), kill: Notify::new(), done });
    let cctx = cancel.child_token();
    let c2 = cctx.clone();
    let log2 = log.clone();
    tokio::spawn(async move {
        if let Err(err) = feed.run(c2.clone(), video, audio).await
            && !c2.is_cancelled()
        {
            log2.line(&format!("wittyplay: capture stopped: {err}"));
        }
    });
    let e2 = e.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = child.wait() => {}
            _ = e2.kill.notified() => {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
        }
        cctx.cancel();
        e2.close();
        e2.done.send_replace(true);
    });
    Ok(e)
}
