// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One browser (or app) watching a session: how it's counted in and out, what is sent to it, and its
//! WebRTC connection.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use wittyplay_ipc as ipc;

use crate::encoder::VideoEncoder;
use crate::frames::Au;
use crate::hello::{END_EVICTED, Hello, StreamError, stream_err};
use crate::rtc::{PeerHandle, PeerHandler, PeerParams, UdpMux};
use crate::session::{Manager, Session, ViewState};
use crate::timing::{
    FrameTrace, LatencyMode, TIMING_DIRECT, TIMING_KEYFRAME, TIMING_LATENCY, TIMING_PING, TIMING_PONG, TIMING_SHIFT, TIMING_SUBSCRIBE,
    TRACE_RECORD_SIZE,
};
use crate::wsv2::{WsKind, WsMessage};

/// How many browsers one game takes watching. Each offer costs a peer connection, with its sockets
/// and tasks, whether or not anything ever connects, and anyone allowed to see a game can send as
/// many as they like. Over either limit the oldest goes, so a reload or another device simply
/// carries on.
pub const MAX_VIEWERS: usize = 8;
/// How many offered peers may wait to connect.
pub const MAX_PENDING_VIEWERS: usize = 4;

/// What a WebSocket viewer receives; the first byte says which.
pub(crate) const WS_JPEG: u8 = 2;
/// Sound as PCM: then a u32 sample rate, then s16le stereo.
pub(crate) const WS_PCM: u8 = 3;
/// Video: u8 flags (bit 0: keyframe), u32 frame number, u32 90 kHz timestamp, the frame.
pub(crate) const WS_VIDEO: u8 = 0x11;
/// Sound as Opus: u32 48 kHz timestamp, one Opus packet.
pub(crate) const WS_OPUS: u8 = 0x12;

/// Frames that may wait to be sent over a WebSocket; past that one is dropped.
pub(crate) const WS_VIDEO_QUEUE: usize = 2;
/// Sound, events and timing that may wait; past that the connection is hopeless.
pub(crate) const WS_CTRL_QUEUE: usize = 512;

/// How packets of sound are paced: a game's frame of sound can be 2 of them at 60 frames a second,
/// and 4 at 30, so this many may wait before sending stops being paced. And how long after an
/// encoder starts what it gives is dropped.
pub(crate) const OPUS_BACKLOG: usize = 6;
pub(crate) const OPUS_SETTLE: Duration = Duration::from_millis(300);

struct QueuedFrame {
    b: Vec<u8>,
    at: Instant,
}

#[derive(Default)]
struct QueueInner {
    ctrl: VecDeque<WsMessage>,
    video: VecDeque<QueuedFrame>,
    closed: bool,
    reason: String,
}

/// What a WebSocket has to send: sound, events and timing first, never dropped, then at most
/// [`WS_VIDEO_QUEUE`] frames.
pub struct WsQueue {
    st: Mutex<QueueInner>,
    pub(crate) wake: Notify,
    /// How long the last frame waited, in nanoseconds.
    pub(crate) delay: AtomicI64,
    /// Frames dropped for waiting, since it connected.
    pub(crate) dropped: AtomicI64,
    /// Frames sent.
    pub(crate) sent: AtomicI64,
}

impl Default for WsQueue {
    fn default() -> Self {
        WsQueue { st: Mutex::default(), wake: Notify::new(), delay: AtomicI64::new(0), dropped: AtomicI64::new(0), sent: AtomicI64::new(0) }
    }
}

impl WsQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, QueueInner> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues something that's never dropped. It says false when the connection can't keep up even
    /// with that, and should go.
    pub fn push_ctrl(&self, kind: WsKind, data: Vec<u8>) -> bool {
        {
            let mut q = self.lock();
            if q.closed || q.ctrl.len() >= WS_CTRL_QUEUE {
                return false;
            }
            q.ctrl.push_back(WsMessage { kind, data });
        }
        self.wake.notify_one();
        true
    }

    /// Queues a frame, unless two are already waiting. A keyframe replaces whatever is waiting, as
    /// nothing before it is needed any more.
    pub fn push_video(&self, b: Vec<u8>, key: bool, at: Instant) -> bool {
        {
            let mut q = self.lock();
            if q.closed {
                return false;
            }
            if key && !q.video.is_empty() {
                self.dropped.fetch_add(q.video.len() as i64, Ordering::Relaxed);
                q.video.clear();
            }
            if q.video.len() >= WS_VIDEO_QUEUE {
                drop(q);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            q.video.push_back(QueuedFrame { b, at });
        }
        self.wake.notify_one();
        true
    }

    /// Takes what's to be sent next: sound and events first. A frame comes with when it was queued.
    pub(crate) fn next(&self) -> Option<(WsMessage, Option<Instant>)> {
        let mut q = self.lock();
        if let Some(m) = q.ctrl.pop_front() {
            return Some((m, None));
        }
        q.video.pop_front().map(|f| (WsMessage { kind: WsKind::Binary, data: f.b }, Some(f.at)))
    }

    pub(crate) fn close(&self, reason: &str) {
        {
            let mut q = self.lock();
            if q.closed {
                return;
            }
            q.closed = true;
            q.reason = reason.to_string();
        }
        self.wake.notify_waiters();
        self.wake.notify_one();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub(crate) fn reason(&self) -> String {
        self.lock().reason.clone()
    }
}

/// How a viewer is connected.
pub(crate) enum Transport {
    /// WebRTC; the peer is set once its offer is answered.
    Rtc { peer: OnceLock<PeerHandle> },
    /// A WebSocket, with what it still has to send.
    Ws { q: Arc<WsQueue> },
}

/// A viewer that drives nobody.
pub(crate) const SPECTATOR: i32 = -1;
/// A viewer that drives whichever players it claims.
pub(crate) const FREE: i32 = i32::MIN;

/// One browser watching a session.
pub(crate) struct Viewer {
    pub s: Weak<Session>,
    /// `h264`, `vp8` or `jpeg`; "" for a controller only.
    pub codec: String,
    pub transport: Transport,
    pub wait_key: AtomicBool,
    pub want_timing: AtomicBool,
    /// It decodes frames itself, and asks for keyframes itself.
    pub direct: AtomicBool,
    pub connected: Mutex<Instant>,
    /// The RTP clock of the video this viewer is sent, from a random start.
    pub rtp_clock: AtomicU32,
    /// Order of attaching; the oldest gives way.
    pub seq: AtomicU64,
    pub closed: AtomicBool,
    pub evicted: AtomicBool,
    /// Its id in seats.
    pub conn: String,
    pub hello: Hello,
    /// It's shown the game; a controller only isn't.
    pub watch: bool,
    /// It may drive any player nobody holds; under the session's view lock.
    pub any_seat: AtomicBool,
    /// The one player it drives ([`SPECTATOR`]: none, [`FREE`]: whichever it claims); set by the seats.
    pub fixed: AtomicI32,
    /// Over a WebSocket: "opus", "pcm" or "".
    pub audio_ws: String,
    pub away: AtomicBool,
    pub max_kbps: i32,
    /// Asked for in the hello, applied once it's connected: a `LatencyMode` byte plus one, or 0.
    pub pending_latency: AtomicU8,
    pub stats_on: AtomicBool,
    /// Bytes of picture and sound sent to it.
    pub sent: AtomicI64,
    /// Its screen's refresh rate, as float64 bits.
    pub hz: AtomicU64,
    /// From WebRTC's reports, in nanoseconds.
    pub rtt: AtomicI64,
    /// From its own reports, in nanoseconds.
    pub reported_rtt: AtomicI64,
    /// The arrival delay it last reported, in nanoseconds.
    pub client_delay: AtomicI64,
    /// When, in Unix nanoseconds.
    pub client_delay_at: AtomicI64,
    /// The last share lost, in 256ths.
    pub lost: AtomicU32,
    /// Events for it before its channel for them has opened.
    pub early: Mutex<Vec<Vec<u8>>>,
    /// Closed once.
    pub close_once: std::sync::Once,
}

impl Viewer {
    pub(crate) fn new(s: &Arc<Session>, hello: Hello, codec: String, transport: Transport, audio_ws: String) -> Arc<Viewer> {
        let conn = format!("k{}", radix36(s.conn_seq.fetch_add(1, Ordering::AcqRel) + 1));
        let mut seed = [0u8; 4];
        let _ = getrandom::fill(&mut seed);
        let watch = hello.watching();
        Arc::new(Viewer {
            s: Arc::downgrade(s),
            codec,
            transport,
            wait_key: AtomicBool::new(false),
            want_timing: AtomicBool::new(false),
            direct: AtomicBool::new(false),
            connected: Mutex::new(Instant::now()),
            rtp_clock: AtomicU32::new(u32::from_le_bytes(seed)),
            seq: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            evicted: AtomicBool::new(false),
            conn,
            watch,
            any_seat: AtomicBool::new(hello.seats.is_none()),
            fixed: AtomicI32::new(if hello.guest { hello.seats.as_ref().and_then(|s| s.first().copied()).unwrap_or(SPECTATOR) } else { FREE }),
            audio_ws,
            away: AtomicBool::new(false),
            max_kbps: hello.max_kbps,
            pending_latency: AtomicU8::new(0),
            stats_on: AtomicBool::new(false),
            sent: AtomicI64::new(0),
            hz: AtomicU64::new(hello.display.hz.to_bits()),
            rtt: AtomicI64::new(0),
            reported_rtt: AtomicI64::new(0),
            client_delay: AtomicI64::new(0),
            client_delay_at: AtomicI64::new(0),
            lost: AtomicU32::new(0),
            early: Mutex::new(Vec::new()),
            close_once: std::sync::Once::new(),
            hello,
        })
    }

    pub(crate) fn queue(&self) -> Option<&Arc<WsQueue>> {
        match &self.transport {
            Transport::Ws { q } => Some(q),
            Transport::Rtc { .. } => None,
        }
    }

    pub(crate) fn peer(&self) -> Option<&PeerHandle> {
        match &self.transport {
            Transport::Rtc { peer } => peer.get(),
            Transport::Ws { .. } => None,
        }
    }

    pub(crate) fn is_ws(&self) -> bool {
        matches!(self.transport, Transport::Ws { .. })
    }

    pub(crate) fn is_rtc(&self) -> bool {
        matches!(self.transport, Transport::Rtc { .. })
    }

    pub(crate) fn hz(&self) -> f64 {
        f64::from_bits(self.hz.load(Ordering::Relaxed))
    }

    pub(crate) fn connected_at(&self) -> Instant {
        *self.connected.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Says whether this viewer is sent Opus.
    pub(crate) fn wants_opus(&self) -> bool {
        self.watch && ((self.is_rtc()) || self.audio_ws == "opus")
    }

    /// Sends one event to one viewer, however it's connected.
    pub(crate) fn send_event(&self, b: &[u8]) {
        if let Some(p) = self.peer() {
            if p.is_open("events") {
                p.send_text("events", String::from_utf8_lossy(b).into_owned());
                return;
            }
        } else if let Some(q) = self.queue() {
            q.push_ctrl(WsKind::Text, b.to_vec());
            return;
        }
        // Its events channel isn't open yet: kept until it is.
        {
            let mut e = self.early.lock().unwrap_or_else(|e| e.into_inner());
            if e.len() < 64 {
                e.push(b.to_vec());
            }
        }
        // It may have opened since.
        if let Some(p) = self.peer()
            && p.is_open("events")
        {
            for e in self.take_early() {
                p.send_text("events", String::from_utf8_lossy(&e).into_owned());
            }
        }
    }

    pub(crate) fn take_early(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.early.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Tells one viewer its connection is ending, and why.
    pub(crate) fn ended_for(&self, code: &str, text: &str) {
        if let Ok(b) = serde_json::to_vec(&serde_json::json!({"type": "ended", "code": code, "text": text})) {
            self.send_event(&b);
        }
    }

    /// Tells one viewer it was refused something.
    pub(crate) fn queue_error(&self, code: &str, port: i32, text: &str) {
        let mut m = serde_json::json!({"type": "error", "code": code, "text": text});
        if port >= 0 {
            m["port"] = port.into();
        }
        if let Ok(b) = serde_json::to_vec(&m) {
            self.send_event(&b);
        }
    }

    pub(crate) fn close(self: &Arc<Self>) {
        let me = self.clone();
        self.close_once.call_once(move || {
            me.closed.store(true, Ordering::Release);
            if let Some(s) = me.s.upgrade() {
                s.detach(&me);
                let released = {
                    let mut v = s.view();
                    s.release_seats_locked(&mut v, &me)
                };
                s.release_pads(&released);
            }
            if let Some(p) = me.peer() {
                p.close();
            }
            if let Some(q) = me.queue() {
                let reason =
                    if me.evicted.load(Ordering::Acquire) { "too many people are watching this game" } else { "the game has ended" };
                q.close(reason);
            }
        });
    }

    /// Gives a viewer that wants it this frame's record.
    pub(crate) fn send_timing(&self, t: &FrameTrace) {
        if !self.want_timing.load(Ordering::Relaxed) {
            return;
        }
        let b = t.append_record(Vec::with_capacity(TRACE_RECORD_SIZE));
        if let Some(p) = self.peer() {
            if p.is_open("timing") {
                p.send_binary("timing", b);
            }
            return;
        }
        if let Some(q) = self.queue() {
            q.push_ctrl(WsKind::Binary, b); // before the frame it describes, which waits behind it
        }
    }

    /// Applies a person's choice between speed and steadiness.
    pub(crate) fn set_latency(&self, mode: LatencyMode) {
        if let Some(p) = self.peer() {
            p.set_playout(mode.playout_limits());
        }
        if let Some(s) = self.s.upgrade() {
            let off = mode == LatencyMode::Steady;
            let _ = s.control(&ipc::Control { no_early_input: Some(off), ..ipc::Control::default() });
        }
    }

    /// Answers what a client says about timing, and says whether that's what it was. `reply` is how
    /// an answer gets back.
    pub(crate) fn timing_message(&self, p: &[u8], reply: &mut dyn FnMut(Vec<u8>)) -> bool {
        let Some(&first) = p.first() else { return false };
        match first {
            TIMING_PING => {
                if p.len() != 9 {
                    return true;
                }
                // The f64 goes back as it came: it means something only to the client.
                let mut out = Vec::with_capacity(17);
                out.push(TIMING_PONG);
                out.extend_from_slice(&p[1..9]);
                out.extend_from_slice(&(crate::unix_nanos() as u64).to_le_bytes());
                reply(out);
                true
            }
            TIMING_SUBSCRIBE => {
                if p.len() == 2 {
                    self.want_timing.store(p[1] == 1, Ordering::Relaxed);
                }
                true
            }
            TIMING_LATENCY => {
                if p.len() == 2
                    && let Some(m) = LatencyMode::from_byte(p[1])
                {
                    self.set_latency(m);
                }
                true
            }
            TIMING_SHIFT => {
                if p.len() == 3
                    && let Some(s) = self.s.upgrade()
                {
                    s.shift_frames(f64::from(i16::from_le_bytes([p[1], p[2]])) / 10.0);
                }
                true
            }
            TIMING_KEYFRAME => {
                if let Some(s) = self.s.upgrade() {
                    s.keyframe_asked(&self.codec);
                }
                true
            }
            TIMING_DIRECT => {
                self.direct.store(true, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }
}

fn radix36(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

impl Session {
    /// Counts a viewer in and wakes the game up if it was the first.
    pub(crate) fn attach(&self, v: &Arc<Viewer>) {
        let (n, oldest);
        {
            let mut st = self.view();
            drop_pending_locked(&mut st, v);
            if v.closed.load(Ordering::Acquire) {
                return; // let go while it was connecting
            }
            st.view_seq += 1;
            v.seq.store(st.view_seq, Ordering::Relaxed);
            st.viewers.push(v.clone());
            self.update_pace_locked(&mut st);
            // Taken off the list here, under the lock: two viewers arriving together must not both
            // pick the same one to let go.
            oldest = if st.viewers.len() > MAX_VIEWERS {
                let i = (0..st.viewers.len()).min_by_key(|&i| st.viewers[i].seq.load(Ordering::Relaxed));
                i.map(|i| st.viewers.remove(i))
            } else {
                None
            };
            st.last_input = Instant::now();
            // A running encoder's next keyframe may be a second away, and this viewer can show
            // nothing until then. Another one starts with one, and everyone else's picture carries
            // on meanwhile; this viewer is sent nothing before it.
            v.wait_key.store(true, Ordering::Release);
            if v.codec == "h264" || v.codec == "vp8" {
                self.replace_encoder_locked(&mut st, &v.codec, Instant::now(), true);
            }
            if v.wants_opus() {
                self.start_opus_locked(&mut st);
            }
            self.apply_pause_locked(&mut st);
            n = st.viewers.len();
        }
        tracing::info!(session = %self.id, conn = %v.conn, codec = %v.codec, watch = v.watch, viewers = n, "viewer connected");
        let pl = v.pending_latency.load(Ordering::Relaxed);
        if pl != 0 {
            v.set_latency(LatencyMode::from_byte(pl - 1).unwrap_or(LatencyMode::Fastest));
        }
        if let Some(o) = oldest {
            o.evicted.store(true, Ordering::Release);
            o.ended_for(END_EVICTED, "Too many devices are connected to this game, so the one connected longest was let go.");
            o.close();
        }
        // A paused game makes no new frames, but a new viewer still needs a picture.
        self.signal_frame();
        self.wake_view.notify_one();
    }

    /// Notes a peer that isn't connected yet, and lets the oldest go over the limit.
    pub(crate) fn hold_pending(&self, v: &Arc<Viewer>) {
        let oldest = {
            let mut st = self.view();
            st.pending.push(v.clone());
            if st.pending.len() > MAX_PENDING_VIEWERS { Some(st.pending.remove(0)) } else { None }
        };
        if let Some(o) = oldest {
            o.close();
        }
    }

    /// Tells the runner whether to run: only with someone watching, and not while a menu has paused
    /// it. It says so only when that has changed.
    pub(crate) fn apply_pause_locked(&self, st: &mut ViewState) {
        let paused = st.menu_paused || self.watchers_locked(st) == 0;
        if paused == st.paused {
            return;
        }
        st.paused = paused;
        let b = if paused {
            1u8
        } else {
            if self.last_frame.load(Ordering::Relaxed) != 0 {
                self.last_frame.store(crate::unix_nanos(), Ordering::Relaxed);
            }
            0u8
        };
        self.command_quiet(ipc::CMD_PAUSE, &[&[b]]);
        if !paused {
            self.wake_view.notify_one();
            self.rumble_wake.notify_one();
        }
    }

    /// Counts a viewer out; with none left the game pauses and encoders stop.
    pub(crate) fn detach(&self, v: &Arc<Viewer>) {
        let n;
        {
            let mut st = self.view();
            drop_pending_locked(&mut st, v);
            let Some(i) = st.viewers.iter().position(|o| Arc::ptr_eq(o, v)) else { return };
            st.viewers.remove(i);
            if self.watchers_locked(&st) == 0 {
                st.no_viewer_since = Instant::now();
                self.stop_encoders_locked(&mut st);
            } else if !self.any_opus_locked(&st) {
                self.stop_opus_locked(&mut st);
            }
            self.apply_pause_locked(&mut st);
            self.update_pace_locked(&mut st);
            n = st.viewers.len();
        }
        tracing::info!(session = %self.id, conn = %v.conn, evicted = v.evicted.load(Ordering::Relaxed), viewers = n, "viewer disconnected");
    }

    /// Says whether anyone is listening to Opus: over WebRTC, or a WebSocket that asked for it.
    pub(crate) fn any_opus_locked(&self, st: &ViewState) -> bool {
        st.viewers.iter().any(|v| v.wants_opus())
    }

    /// Counts the viewers being shown the game. Controllers don't count: with only them, nobody
    /// can see it, so it waits, and it ends after a minute as with nobody at all.
    pub(crate) fn watchers_locked(&self, st: &ViewState) -> usize {
        st.viewers.iter().filter(|v| v.watch).count()
    }

    pub(crate) fn snapshot_viewers(&self) -> Vec<Arc<Viewer>> {
        self.view().viewers.clone()
    }

    pub(crate) fn deliver_video(&self, codec: &str, au: Au, tr: &mut FrameTrace) {
        let dur = self.au_duration(codec);
        self.ctl.bytes_out.fetch_add(au.data.len() as i64, Ordering::Relaxed);
        tr.size = au.data.len() as i32;
        tr.key = au.key;
        let data: Arc<[u8]> = Arc::from(au.data.as_slice());
        let ticks = (dur.as_secs_f64() * 90_000.0) as u32;
        for v in self.snapshot_viewers() {
            if v.codec != codec {
                continue;
            }
            if let Some(p) = v.peer() {
                if v.wait_key.load(Ordering::Acquire) && !au.key {
                    continue; // it has just arrived, and can't use this
                }
                v.wait_key.store(false, Ordering::Release);
                // A frame's first packet carries the timestamp the clock was at.
                let ts = v.rtp_clock.fetch_add(ticks, Ordering::Relaxed);
                p.send_video(data.clone(), ts);
                tr.rtp = ts;
                tr.sent = crate::unix_nanos();
                v.sent.fetch_add(data.len() as i64, Ordering::Relaxed);
                v.send_timing(tr);
                continue;
            }
            if v.queue().is_some() {
                self.deliver_video_ws(&v, &au, tr);
            }
        }
    }

    pub(crate) fn deliver_jpeg(&self, b: &[u8]) {
        self.ctl.bytes_out.fetch_add(b.len() as i64, Ordering::Relaxed);
        for v in self.snapshot_viewers() {
            let Some(q) = v.queue() else { continue };
            if v.codec != "jpeg" || !v.watch {
                continue;
            }
            let mut msg = Vec::with_capacity(b.len() + 1);
            msg.push(WS_JPEG);
            msg.extend_from_slice(b);
            v.sent.fetch_add(msg.len() as i64, Ordering::Relaxed);
            q.push_video(msg, true, Instant::now());
        }
    }

    /// Queues a packet of sound for sending. Sound comes from a game in lumps, a frame's worth at a
    /// time, and a browser takes lumps for an uneven network and holds back enough to cover them:
    /// over 100 ms. Sent evenly, it holds a fraction of that.
    pub(crate) fn deliver_opus(&self, p: Vec<u8>) {
        let _ = self.opus_tx.try_send(p); // something has stuck, and the sound is better for losing a moment than for lagging
    }

    /// Sends sound evenly, as fast as it plays. A backlog is sent as it comes, so that delay can't
    /// grow. The lump an encoder gives when it starts is dropped, as a browser would only hold on
    /// to it and be that much later for good.
    pub(crate) async fn opus_sender(self: Arc<Self>) {
        const PACKET: Duration = Duration::from_millis(10);
        let Some(mut rx) = self.opus_rx.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let mut next: Option<tokio::time::Instant> = None;
        let mut done = self.done.subscribe();
        loop {
            let p = tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                p = rx.recv() => match p { Some(p) => p, None => return },
            };
            let started = self.opus_started.load(Ordering::Relaxed);
            if Duration::from_nanos((crate::unix_nanos() - started).max(0) as u64) < OPUS_SETTLE {
                continue;
            }
            // A steady schedule, not a gap after each: timers run late, and sound mustn't.
            let now = tokio::time::Instant::now();
            // After a gap, the sound's own clock has to jump over it. A game that stalls for a
            // second otherwise looks like a network that held a packet up for a second, and a
            // browser then holds back up to a second of sound for half a minute, in case.
            let mut gap: u16 = 0;
            let late = next.map_or(Duration::MAX, |n| now.saturating_duration_since(n));
            if next.is_none_or(|n| now > n && late > 3 * PACKET) {
                if next.is_some() {
                    gap = (late.as_millis() / 10).min(60000) as u16;
                }
                next = Some(now);
            }
            let due = next.unwrap_or(now);
            if due > now && rx.len() < OPUS_BACKLOG {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = tokio::time::sleep_until(due) => {}
                }
            }
            next = Some(due + PACKET);
            // One clock for the sound, in 48 kHz samples, which also jumps over gaps.
            let ts = {
                let mut st = self.view();
                st.opus_ts = st.opus_ts.wrapping_add(u32::from(gap) * 480);
                let ts = st.opus_ts;
                st.opus_ts = st.opus_ts.wrapping_add(480);
                ts
            };
            let shared: Arc<[u8]> = Arc::from(p.as_slice());
            let mut ws: Option<Vec<u8>> = None;
            for v in self.snapshot_viewers() {
                if let Some(peer) = v.peer() {
                    if v.watch {
                        peer.send_audio(shared.clone(), ts);
                        v.sent.fetch_add(p.len() as i64, Ordering::Relaxed);
                    }
                } else if let Some(q) = v.queue()
                    && v.audio_ws == "opus"
                    && v.watch
                {
                    let msg = ws.get_or_insert_with(|| {
                        let mut m = Vec::with_capacity(5 + p.len());
                        m.push(WS_OPUS);
                        m.extend_from_slice(&ts.to_le_bytes());
                        m.extend_from_slice(&p);
                        m
                    });
                    v.sent.fetch_add(msg.len() as i64, Ordering::Relaxed);
                    q.push_ctrl(WsKind::Binary, msg.clone());
                }
            }
        }
    }

    pub(crate) fn deliver_pcm(&self, b: &[u8]) {
        let mut msg: Option<Vec<u8>> = None;
        for v in self.snapshot_viewers() {
            let Some(q) = v.queue() else { continue };
            if !v.watch || v.audio_ws != "pcm" {
                continue;
            }
            let m = msg.get_or_insert_with(|| {
                let rate = (self.pcm_rate_locked(&self.view()) + 0.5) as u32;
                let mut m = Vec::with_capacity(5 + b.len());
                m.push(WS_PCM);
                m.extend_from_slice(&rate.to_le_bytes());
                m.extend_from_slice(b);
                m
            });
            v.sent.fetch_add(m.len() as i64, Ordering::Relaxed);
            q.push_ctrl(WsKind::Binary, m.clone());
        }
    }

    pub(crate) fn broadcast_event(&self, b: &[u8]) {
        for v in self.snapshot_viewers() {
            v.send_event(b);
        }
    }

    /// Picks the video format a WebRTC offer and this server have in common.
    pub(crate) fn pick_codec(&self, offer: &str, prefer: &str) -> &'static str {
        let has_h264 = offer.contains("H264/90000") && !self.chain("h264").is_empty();
        let has_vp8 = offer.contains("VP8/90000") && !self.chain("vp8").is_empty();
        if prefer == "vp8" && has_vp8 {
            "vp8"
        } else if has_h264 {
            "h264"
        } else if has_vp8 {
            "vp8"
        } else {
            ""
        }
    }
}

fn drop_pending_locked(st: &mut ViewState, v: &Arc<Viewer>) {
    if let Some(i) = st.pending.iter().position(|o| Arc::ptr_eq(o, v)) {
        st.pending.remove(i);
    }
}

impl Manager {
    /// The sockets WebRTC uses, bound once and kept while the settings that decide them stay.
    pub(crate) async fn udp_mux(&self) -> std::io::Result<Arc<UdpMux>> {
        let cfg = self.config();
        let key = crate::rtc::MuxKey::of(&cfg, cfg.loopback_only);
        let mut g = self.inner.mux.lock().await;
        if let Some(m) = g.as_ref() {
            if *m.key() == key {
                return Ok(m.clone());
            }
            m.close();
            *g = None;
        }
        let m = UdpMux::bind(key).await?;
        *g = Some(m.clone());
        Ok(m)
    }
}

/// What a viewer's connection tells its session.
struct ViewerPeer {
    v: Weak<Viewer>,
}

impl ViewerPeer {
    fn parts(&self) -> Option<(Arc<Viewer>, Arc<Session>)> {
        let v = self.v.upgrade()?;
        let s = v.s.upgrade()?;
        Some((v, s))
    }
}

impl PeerHandler for ViewerPeer {
    fn connected(&self) {
        if let Some((v, s)) = self.parts() {
            *v.connected.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
            s.attach(&v);
        }
    }

    fn closed(&self) {
        if let Some(v) = self.v.upgrade() {
            v.close();
        }
    }

    fn channel_open(&self, label: &str) -> Vec<String> {
        let Some((v, s)) = self.parts() else { return Vec::new() };
        if label != "events" {
            return Vec::new();
        }
        // The first event says what it's getting, and who has which player.
        let mut out = Vec::new();
        if let Ok(b) = serde_json::to_string(&s.stream_info(&v)) {
            out.push(b);
        }
        for e in v.take_early() {
            out.push(String::from_utf8_lossy(&e).into_owned());
        }
        out
    }

    fn channel_message(&self, label: &str, binary: bool, data: &[u8]) -> Option<Vec<u8>> {
        let (v, s) = self.parts()?;
        match (label, binary) {
            ("input", true) => {
                // Timing may come this way too, and its answers go back the same way.
                let mut out = None;
                if v.timing_message(data, &mut |b| out = Some(b)) {
                    return out;
                }
                s.input_from(Some(&v), data);
                None
            }
            ("events", false) => {
                s.client_text(&v, data);
                None
            }
            ("timing", true) => {
                let mut out = None;
                v.timing_message(data, &mut |b| out = Some(b));
                out
            }
            _ => None,
        }
    }

    fn keyframe_request(&self) {
        if let Some((v, s)) = self.parts()
            && !v.direct.load(Ordering::Relaxed)
        {
            s.keyframe_asked(&v.codec);
        }
    }

    fn report(&self, lost: f64, rtt: Option<Duration>) {
        if let Some((v, s)) = self.parts() {
            // What was sent before the browser had finished connecting counts as lost, so the first
            // reports say nothing about the network.
            if v.connected_at().elapsed() < crate::feedback::RATE_SETTLE {
                return;
            }
            s.note_report(&v, lost, rtt.unwrap_or_default());
        }
    }
}

impl Session {
    /// Makes the server's side of a WebRTC connection for a viewer, and answers its offer. A viewer
    /// that isn't watching gets no picture or sound, only the data channels.
    pub(crate) async fn peer(&self, v: &Arc<Viewer>, offer: &str) -> Result<String, StreamError> {
        let failed = |e: String| stream_err(500, crate::hello::CODE_FAILED, e);
        let mux = self.manager().udp_mux().await.map_err(|e| failed(format!("the WebRTC UDP port is unavailable: {e}")))?;
        let codec = if v.codec.is_empty() { "h264".to_string() } else { v.codec.clone() };
        let cfg = self.manager().config();
        let params = PeerParams { codec, public_ips: cfg.offered_ips(&v.hello.reached), rtp_mode: false };
        *v.connected.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.hold_pending(v);
        let handler = Arc::new(ViewerPeer { v: Arc::downgrade(v) });
        let (handle, sdp) = match crate::rtc::accept(&mux, params, offer, handler).await {
            Ok(x) => x,
            Err(e) => {
                v.close();
                return Err(failed(e));
            }
        };
        if let Transport::Rtc { peer } = &v.transport {
            let _ = peer.set(handle);
        }
        if let Some(p) = v.peer() {
            p.set_playout(LatencyMode::Fastest.playout_limits());
        }
        // A browser that never connects must not hold this forever.
        let (v2, s2) = (v.clone(), self.me());
        self.rt().spawn(async move {
            let mut done = s2.done.subscribe();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(30)) => {
                    let connected = s2.view().viewers.iter().any(|o| Arc::ptr_eq(o, &v2));
                    if !connected {
                        v2.close();
                    }
                }
                _ = done.wait_for(|d| *d) => v2.close(),
            }
        });
        Ok(sdp)
    }
}

/// Keeps `VideoEncoder` in this module's namespace for the delivery code's docs.
#[allow(dead_code)]
type _EncoderUsed = VideoEncoder;
