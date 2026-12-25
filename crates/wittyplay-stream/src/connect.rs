// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Connecting a viewer: its hello, its players (seats), the input it sends, the numbers it asks for,
//! and how the game is paced to its screen.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use wittyplay_ipc as ipc;

use crate::frames::{is_hardware, scale_for};
use crate::hello::{
    CODE_BAD_MSG, CODE_BAD_SEAT, CODE_FAILED, CODE_NO_CODEC, CODE_NO_SESSION, CODE_SEAT_TAKEN, CODE_TOO_LARGE, Connected, Hello, Seat,
    StreamInfo, clean_hello, stream_err,
};
use crate::hello::{STREAM_VERSION, StreamError};
use crate::session::{Session, ViewState};
use crate::timing::LatencyMode;
use crate::viewer::{FREE, SPECTATOR, Transport, Viewer};
use crate::{MAX_PLAYERS, frames};

/// How large an SDP offer may be; a real one is a few kilobytes.
pub const MAX_OFFER_SIZE: usize = 64 << 10;

/// The share of the full bitrate a device away from home starts at. It goes up from there within
/// seconds when the network carries it, and that's kinder than starting at what only a home network
/// carries and stalling.
pub const AWAY_START: f64 = 0.5;

/// How far a screen's rate may be from the game's for the game to run at it: 1% is a change of
/// pitch nobody hears, and more would be a game running at the wrong speed.
pub const PACE_LIMIT: f64 = ipc::DISPLAY_PACE_LIMIT;

/// What a client may say in one message at most.
pub const MAX_CLIENT_MESSAGE: usize = 4096;

/// What clients say on the events channel, or as text on a WebSocket.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ClientMessage {
    #[serde(rename = "type")]
    pub kind: String,
    pub ports: Vec<i32>,
    pub take: bool,
    pub on: bool,
    pub hz: f64,
    #[serde(rename = "rttMs")]
    pub rtt_ms: f64,
    /// Left out is no word on it, which isn't the same as none.
    #[serde(rename = "delayMs")]
    pub delay_ms: Option<f64>,
}

/// One connection's part of the stats event.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ConnStats {
    /// `webrtc` or `websocket`.
    pub transport: String,
    /// The video format.
    pub video: String,
    /// The sound format.
    pub audio: String,
    /// What's being sent.
    pub kbps: f64,
    /// The share of the full bitrate.
    pub share: f64,
    /// The round trip.
    #[serde(rename = "rttMs")]
    pub rtt_ms: f64,
    /// The share lost.
    pub lost: f64,
    /// How long frames wait.
    #[serde(rename = "queueMs")]
    pub queue_ms: f64,
    /// Frames dropped for waiting.
    pub dropped: i64,
    /// The players it holds.
    pub seats: Vec<i32>,
}

/// The rate a game of this rate runs at on a screen of that one: the screen's when they're within
/// [`PACE_LIMIT`] of each other, or 0 for the game's own.
pub fn pace_for(fps: f64, hz: f64) -> f64 {
    if fps > 0.0 && hz > 0.0 && (hz / fps - 1.0).abs() <= PACE_LIMIT { hz } else { 0.0 }
}

impl Session {
    /// Answers a connection over WebRTC. `away` says the server counts the device as away from
    /// home, which it starts lower for.
    pub async fn connect(self: &Arc<Self>, hello: Hello, offer: &str, away: bool) -> Result<Connected, StreamError> {
        let hello = clean_hello(hello)?;
        if offer.len() > MAX_OFFER_SIZE {
            return Err(stream_err(413, CODE_TOO_LARGE, "the connection offer is too large"));
        }
        if self.is_done() {
            return Err(stream_err(404, CODE_NO_SESSION, "this game has ended"));
        }
        let watch = hello.watching();
        let mut codec = String::new();
        if watch {
            let prefer = if hello.prefers("h264", "vp8") == "vp8" { "vp8" } else { "" };
            codec = self.pick_codec(offer, prefer).to_string();
            if codec.is_empty() {
                return Err(stream_err(415, CODE_NO_CODEC, "this device and this server have no video format in common"));
            }
        }
        let v = Viewer::new(self, hello, codec, Transport::Rtc { peer: std::sync::OnceLock::new() }, String::new());
        self.start_connection(&v, away);
        let sdp = self.peer(&v, offer).await.map_err(|e| if e.code.is_empty() { stream_err(500, CODE_FAILED, e.text) } else { e })?;
        Ok(Connected { stream: self.stream_info(&v), sdp })
    }

    /// Does what a hello asks before anything flows: its players, and how fast to start.
    pub(crate) fn start_connection(&self, v: &Arc<Viewer>, away: bool) {
        v.away.store(away, Ordering::Relaxed);
        let (refused, released);
        {
            let mut st = self.view();
            (refused, released) = self.claim_seats_locked(&mut st, v, v.hello.seats.as_deref(), false);
            if away && v.watch && self.watchers_locked(&st) == 0 {
                self.rates.start_at(AWAY_START);
            }
        }
        self.release_pads(&released);
        for p in refused {
            v.queue_error(CODE_SEAT_TAKEN, p, &format!("Player {} is on another device.", p + 1));
        }
        if !v.hello.latency.is_empty() && v.hello.latency != "auto" {
            v.pending_latency.store(LatencyMode::named(&v.hello.latency) as u8 + 1, Ordering::Relaxed);
        }
    }

    /// Describes the stream as this viewer gets it.
    pub(crate) fn stream_info(&self, v: &Arc<Viewer>) -> StreamInfo {
        let info = self.info();
        let mut out = StreamInfo {
            kind: "stream".into(),
            v: STREAM_VERSION,
            conn: v.conn.clone(),
            transport: "webrtc".into(),
            video: v.codec.clone(),
            width: info.width,
            height: info.height,
            aspect: info.aspect,
            fps: info.fps,
            turns: info.turns,
            away: v.away.load(Ordering::Relaxed),
            ..StreamInfo::default()
        };
        if v.is_ws() {
            out.transport = "websocket".into();
        }
        if !v.watch {
            out.video.clear();
        }
        if !v.watch {
        } else if v.is_rtc() || v.audio_ws == "opus" {
            out.audio = "opus".into();
            out.rate = 48000;
        } else if v.audio_ws == "pcm" {
            out.audio = "pcm".into();
        }
        if v.codec == "h264" || v.codec == "vp8" {
            // Small pictures are doubled before they're encoded.
            let chain = self.chain(&v.codec);
            let hw = chain.first().is_some_and(|c| is_hardware(c));
            let sc = scale_for(info.width, hw);
            out.width = info.width * sc;
            out.height = info.height * sc;
            out.kbps = self.start_kbps(out.width, out.height);
        }
        let st = self.view();
        out.pace = st.pace;
        out.ports = self.ports_locked(&st);
        out.motion = st.motion_offered;
        out.motion_on = self.motion_want_locked(&st);
        out.leds = self.leds_locked(&st);
        if out.audio == "pcm" {
            out.rate = (self.pcm_rate_locked(&st) + 0.5) as i32;
        }
        out.seats = self.seats_locked(&st, Some(v));
        out
    }

    /// What the video will start at, for the stream's description.
    fn start_kbps(&self, w: i32, h: i32) -> i32 {
        let mut bps = frames::bitrate(&self.opt.quality, w, h) as f64 * self.rates.rate();
        let c = self.cap_bps();
        if c > 0 && bps > c as f64 {
            bps = c as f64;
        }
        (bps / 1000.0) as i32
    }

    // ---- seats ----

    /// Gives `v` exactly these players, or as many of them as it can have, and says which it
    /// couldn't and which nobody holds any more. A player held by another device is refused unless
    /// `take` is set, or it's the same device connecting again.
    pub(crate) fn claim_seats_locked(
        &self,
        st: &mut ViewState,
        v: &Arc<Viewer>,
        ports: Option<&[i32]>,
        take: bool,
    ) -> (Vec<i32>, Vec<i32>) {
        let Some(ports) = ports else { return (Vec::new(), Vec::new()) };
        v.any_seat.store(false, Ordering::Relaxed);
        let mut released = Vec::new();
        let mut refused = Vec::new();
        for (p, seat) in st.seat_of.iter_mut().enumerate() {
            if seat.as_ref().is_some_and(|h| Arc::ptr_eq(h, v)) && !ports.contains(&(p as i32)) {
                *seat = None;
                released.push(p as i32);
            }
        }
        for &p in ports {
            let i = p as usize;
            let holder = st.seat_of[i].clone();
            let ok = match &holder {
                None => true,
                Some(h) if Arc::ptr_eq(h, v) => continue,
                Some(h) => take || h.closed.load(Ordering::Acquire) || (!v.hello.device.is_empty() && h.hello.device == v.hello.device),
            };
            if ok {
                st.seat_of[i] = Some(v.clone());
            } else {
                refused.push(p);
            }
        }
        self.seats_changed_locked(st);
        (refused, released)
    }

    /// Lets go of everything `v` holds, and says which players nobody holds now.
    pub(crate) fn release_seats_locked(&self, st: &mut ViewState, v: &Arc<Viewer>) -> Vec<i32> {
        let mut released = Vec::new();
        for (p, seat) in st.seat_of.iter_mut().enumerate() {
            if seat.as_ref().is_some_and(|h| Arc::ptr_eq(h, v)) {
                *seat = None;
                released.push(p as i32);
            }
        }
        if !released.is_empty() {
            self.seats_changed_locked(st);
        }
        released
    }

    /// Lets go of every button of these players, so nothing stays held down by a device that has gone.
    pub(crate) fn release_pads(&self, ports: &[i32]) {
        for &p in ports {
            let mut zero = [0u8; ipc::INPUT_SIZE_FULL];
            zero[0] = p as u8;
            let changed = {
                let mut st = self.view();
                let changed = st.last_pad[p as usize] != zero;
                st.last_pad[p as usize] = zero;
                changed
            };
            if changed {
                self.command_quiet(ipc::CMD_INPUT, &[&zero]);
            }
        }
    }

    /// Lists who holds each player, as `v` sees it.
    pub(crate) fn seats_locked(&self, st: &ViewState, v: Option<&Arc<Viewer>>) -> Vec<Seat> {
        let mut out = Vec::new();
        for (p, holder) in st.seat_of.iter().enumerate() {
            if let Some(h) = holder {
                out.push(Seat {
                    port: p as i32,
                    conn: h.conn.clone(),
                    name: h.hello.name.clone(),
                    you: v.is_some_and(|v| Arc::ptr_eq(v, h)),
                });
            }
        }
        out
    }

    /// Tells every viewer who has which player now.
    fn seats_changed_locked(&self, st: &mut ViewState) {
        for v in st.viewers.clone() {
            if let Ok(b) = serde_json::to_vec(&serde_json::json!({"type": "seats", "seats": self.seats_locked(st, Some(&v))})) {
                v.send_event(&b);
            }
        }
        self.update_pace_locked(st);
    }

    /// Says whether input from `v` may move this player.
    fn may_drive(&self, v: Option<&Arc<Viewer>>, port: i32) -> bool {
        if port < 0 || port as usize >= MAX_PLAYERS {
            return false;
        }
        let st = self.view();
        match &st.seat_of[port as usize] {
            None => v.is_none_or(|v| v.any_seat.load(Ordering::Relaxed)),
            Some(h) => v.is_some_and(|v| Arc::ptr_eq(h, v)),
        }
    }

    /// Applies input from one viewer, if it holds the player it's for. Someone seated by the starter
    /// drives that player whatever their own device calls it.
    pub(crate) fn input_from(&self, v: Option<&Arc<Viewer>>, p: &[u8]) {
        let Some(&first) = p.first() else { return };
        let seat = v.map_or(FREE, |v| v.fixed.load(Ordering::Acquire));
        if seat == SPECTATOR {
            return;
        }
        let port = |own: i32| if seat == FREE { own } else { seat };
        if p.len() == ipc::POINTER_SIZE && first == ipc::POINTER_MARK {
            // A touch screen is the first player's.
            if self.may_drive(v, 0) {
                self.input(p);
            }
        } else if first == ipc::TOUCHES_MARK {
            // Several fingers on the first player's touch screen.
            if ipc::parse_touches(p).is_some() && self.may_drive(v, 0) {
                self.view().last_input = Instant::now();
                self.command_quiet(ipc::CMD_TOUCHES, &[p]);
            }
        } else if first == ipc::MOTION_MARK {
            // A player's motion, for a core that reads it. It isn't someone playing: a device lying
            // on a table sends it too.
            if let Some(m) = ipc::parse_motion(p)
                && self.may_drive(v, port(m.port))
            {
                let mut q = p.to_vec();
                q[1] = port(m.port) as u8;
                self.command_quiet(ipc::CMD_MOTION, &[&q]);
            }
        } else if self.may_drive(v, port(i32::from(first))) {
            let mut q = p.to_vec();
            q[0] = port(i32::from(first)) as u8;
            self.input(&q);
        }
    }

    /// Gives every device of one person the player the starter chose (`None`: their own choice again),
    /// while they play.
    pub fn reseat(&self, person: i64, seat: Option<i32>) {
        let mut released = Vec::new();
        {
            let mut st = self.view();
            let theirs: Vec<_> = st.viewers.iter().filter(|v| v.hello.person == person).cloned().collect();
            for v in theirs {
                // Someone whose seat didn't change keeps their controllers as they arranged them.
                let want = seat.unwrap_or(FREE);
                if v.fixed.swap(want, Ordering::AcqRel) == want {
                    continue;
                }
                let ports: Vec<i32> = match seat {
                    Some(n) if n < 0 => Vec::new(),
                    Some(n) => vec![n],
                    None => vec![0],
                };
                let (_, gone) = self.claim_seats_locked(&mut st, &v, Some(&ports), true);
                v.any_seat.store(seat.is_none(), Ordering::Relaxed);
                released.extend(gone);
            }
            released.retain(|&p| st.seat_of[p as usize].is_none());
        }
        self.release_pads(&released);
    }

    /// Acts on one text message from a client.
    pub(crate) fn client_text(self: &Arc<Self>, v: &Arc<Viewer>, b: &[u8]) {
        if b.len() > MAX_CLIENT_MESSAGE {
            v.queue_error(CODE_BAD_MSG, -1, "That message is too long.");
            return;
        }
        let Ok(m) = serde_json::from_slice::<ClientMessage>(b) else {
            v.queue_error(CODE_BAD_MSG, -1, "That message couldn't be read.");
            return;
        };
        match m.kind.as_str() {
            "seats" => {
                let mut ports: Vec<i32> = Vec::new();
                for &p in &m.ports {
                    if p < 0 || p as usize >= MAX_PLAYERS {
                        v.queue_error(CODE_BAD_SEAT, p, &format!("Players are 1 to {MAX_PLAYERS}."));
                        return;
                    }
                    let fixed = v.fixed.load(Ordering::Acquire);
                    if fixed != FREE && p != fixed {
                        // A device says which of its own players it holds as a matter of course;
                        // only trying to take someone's is an error.
                        if m.take {
                            v.queue_error(CODE_BAD_SEAT, p, "Whoever started the game chooses your player.");
                        }
                        return;
                    }
                    if !ports.contains(&p) {
                        ports.push(p);
                    }
                }
                let (refused, released) = {
                    let mut st = self.view();
                    self.claim_seats_locked(&mut st, v, Some(&ports), m.take)
                };
                self.release_pads(&released);
                for p in refused {
                    v.queue_error(CODE_SEAT_TAKEN, p, &format!("Player {} is on another device.", p + 1));
                }
            }
            "stats" => {
                v.stats_on.store(m.on, Ordering::Relaxed);
                if m.on && !self.stats_once.swap(true, Ordering::AcqRel) {
                    let s = self.clone();
                    self.rt().spawn(async move { s.stats_loop().await });
                }
            }
            "report" => {
                if (10.0..=500.0).contains(&m.hz) && v.hz() != m.hz {
                    v.hz.store(m.hz.to_bits(), Ordering::Relaxed);
                    let mut st = self.view();
                    self.update_pace_locked(&mut st);
                }
                if let Some(d) = m.delay_ms
                    && d >= 0.0
                    && v.queue().is_some()
                {
                    // Taken with the queue's own state at each look, as one report: two sources
                    // taking turns would each undo what the other said.
                    v.client_delay.store((d.min(10_000.0) * 1e6) as i64, Ordering::Relaxed);
                    v.client_delay_at.store(crate::unix_nanos(), Ordering::Relaxed);
                }
                if m.rtt_ms > 0.0 && m.rtt_ms < 60_000.0 {
                    v.reported_rtt.store((m.rtt_ms * 1e6) as i64, Ordering::Relaxed);
                }
            }
            _ => {} // anything else is from a newer client, and is left alone
        }
    }

    // ---- stats ----

    /// Sends stats once a second to every viewer that asked for them, until none does.
    async fn stats_loop(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        let mut prev: HashMap<String, i64> = HashMap::new();
        let mut done = self.done.subscribe();
        loop {
            tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                _ = tick.tick() => {}
            }
            let asking: Vec<Arc<Viewer>> = self.snapshot_viewers().into_iter().filter(|v| v.stats_on.load(Ordering::Relaxed)).collect();
            if asking.is_empty() {
                // Nobody wants them: nothing wakes until someone asks again.
                self.stats_once.store(false, Ordering::Release);
                if self.snapshot_viewers().iter().any(|v| v.stats_on.load(Ordering::Relaxed))
                    && !self.stats_once.swap(true, Ordering::AcqRel)
                {
                    continue;
                }
                return;
            }
            let st = self.stats();
            let (pace, seats) = {
                let g = self.view();
                let mut seats: HashMap<String, Vec<i32>> = HashMap::new();
                for (p, h) in g.seat_of.iter().enumerate() {
                    if let Some(h) = h {
                        seats.entry(h.conn.clone()).or_default().push(p as i32);
                    }
                }
                (g.pace, seats)
            };
            let share = self.rates.rate();
            for v in &asking {
                let sent = v.sent.load(Ordering::Relaxed);
                let before = prev.insert(v.conn.clone(), sent).unwrap_or(0);
                let mut c = ConnStats {
                    transport: "webrtc".into(),
                    video: v.codec.clone(),
                    kbps: (sent - before) as f64 * 8.0 / 1000.0,
                    share,
                    rtt_ms: v.rtt.load(Ordering::Relaxed) as f64 / 1e6,
                    lost: f64::from(v.lost.load(Ordering::Relaxed)) / 256.0,
                    seats: seats.get(&v.conn).cloned().unwrap_or_default(),
                    ..ConnStats::default()
                };
                if let Some(q) = v.queue() {
                    c.transport = "websocket".into();
                    c.audio = v.audio_ws.clone();
                    c.queue_ms = q.delay.load(Ordering::Relaxed) as f64 / 1e6;
                    c.dropped = q.dropped.load(Ordering::Relaxed);
                    let r = v.reported_rtt.load(Ordering::Relaxed);
                    if r > 0 {
                        c.rtt_ms = r as f64 / 1e6;
                    }
                } else if v.watch {
                    c.audio = "opus".into();
                }
                if !v.watch {
                    c.video.clear();
                    c.audio.clear();
                }
                let mut j = serde_json::to_value(&st).unwrap_or_default();
                if let Some(o) = j.as_object_mut() {
                    o.insert("type".into(), "stats".into());
                    o.insert("pace".into(), pace.into());
                    o.insert("conn".into(), serde_json::to_value(&c).unwrap_or_default());
                }
                if let Ok(b) = serde_json::to_vec(&j) {
                    v.send_event(&b);
                }
            }
            prev.retain(|conn, _| asking.iter().any(|v| &v.conn == conn) || self.snapshot_viewers().iter().any(|v| &v.conn == conn));
        }
    }

    // ---- pacing ----

    /// Runs the game at the refresh rate of the screen that matters most, when it's close enough:
    /// the one showing the first player, or else the first watching. A NES game runs at 60.0988
    /// frames a second, so on a 60 Hz screen it otherwise drops a frame every ten seconds.
    pub(crate) fn update_pace_locked(&self, st: &mut ViewState) {
        let fps = st.info.fps;
        let primary: Option<Arc<Viewer>> = match &st.seat_of[0] {
            Some(h) if h.watch && h.hz() > 0.0 => Some(h.clone()),
            _ => st.viewers.iter().filter(|v| v.watch && v.hz() > 0.0).min_by_key(|v| v.seq.load(Ordering::Relaxed)).cloned(),
        };
        let pace = primary.map_or(0.0, |p| pace_for(fps, p.hz()));
        if pace == st.pace {
            return;
        }
        st.pace = pace;
        tracing::info!(session = %self.id, game = fps, screen = pace, "pacing the game to a screen");
        let s = self.me();
        std::thread::spawn(move || {
            let _ = s.control(&ipc::Control { display_hz: Some(pace), ..ipc::Control::default() });
        });
        // The sound's rate follows: the same samples now take a little more or less time.
        if st.opus.is_some() {
            self.stop_opus_locked(st);
            self.start_opus_locked(st);
        }
    }

    /// The sound's real rate: the core's own, or what it becomes at the screen's pace.
    pub(crate) fn pcm_rate_locked(&self, st: &ViewState) -> f64 {
        if st.pace > 0.0 && st.info.fps > 0.0 { st.rate * st.pace / st.info.fps } else { st.rate }
    }

    // ---- rate ----

    /// The lowest limit any watching device has asked for, or 0.
    pub(crate) fn cap_bps(&self) -> i64 {
        self.cap_bps_locked(&self.view())
    }

    pub(crate) fn cap_bps_locked(&self, st: &ViewState) -> i64 {
        let mut cap = 0i64;
        for v in &st.viewers {
            if v.watch && v.max_kbps > 0 && (cap == 0 || i64::from(v.max_kbps) * 1000 < cap) {
                cap = i64::from(v.max_kbps) * 1000;
            }
        }
        cap
    }

    /// Takes how long a WebSocket viewer's frames are waiting, and how many it lost to waiting, as
    /// a WebRTC report's round trip and loss. A queue that keeps growing is a network that's full,
    /// the same as a round trip that keeps growing.
    pub(crate) fn note_ws_delay(&self, v: &Arc<Viewer>, delay: Duration, lost: f64) {
        let now = Instant::now();
        if v.connected_at().elapsed() < crate::feedback::RATE_SETTLE {
            return;
        }
        // A frame that waits behind others is late by that much: as a round trip, the base is the
        // network's and the rest is the queue. Unlike a round trip a busy machine answers late, a
        // long one here is a real queue, so it's kept under what the rate takes for a stall.
        let rtt = delay.min(crate::feedback::RATE_RTT_SANE - Duration::from_millis(1)) + Duration::from_millis(1);
        if self.rates.note(lost, rtt, now) {
            tracing::info!(session = %self.id, share = self.rates.rate(), lost, waiting = ?delay, "matching the video to a WebSocket");
            let mut st = self.view();
            self.replace_encoder_locked(&mut st, &v.codec, now, false);
        }
    }

    /// Takes a browser's report on its video: the share lost (0 to 1) and the round trip. Only the
    /// video's counts: sound is too little to fill a network.
    pub(crate) fn note_report(&self, v: &Arc<Viewer>, lost: f64, mut rtt: Duration) {
        let now = Instant::now();
        if rtt > Duration::from_secs(10) {
            rtt = Duration::ZERO; // a clock problem, not a network
        }
        // This connection's own numbers, for its stats.
        v.lost.store((lost.clamp(0.0, 0.996) * 256.0) as u32, Ordering::Relaxed);
        if !rtt.is_zero() {
            v.rtt.store(rtt.as_nanos() as i64, Ordering::Relaxed);
        }
        if self.rates.note(lost, rtt, now) {
            tracing::info!(session = %self.id, share = self.rates.rate(), lost, rtt = ?rtt, "matching the video to the network");
            let mut st = self.view();
            self.replace_encoder_locked(&mut st, &v.codec, now, false);
        }
    }

    /// Gets a keyframe out soon, from another encoder (see `replace_encoder_locked`), at the
    /// asking of a browser, which would otherwise be looking at a broken or frozen picture until
    /// the next one comes round.
    pub(crate) fn keyframe_asked(&self, codec: &str) {
        let mut st = self.view();
        let now = Instant::now();
        if st.last_key_ask.is_some_and(|t| now.duration_since(t) < crate::feedback::KEY_MIN_GAP) {
            return;
        }
        st.last_key_ask = Some(now);
        // Another encoder is work, so if a keyframe is due about now anyway, that will do.
        let last = self.last_key.load(Ordering::Relaxed);
        if last != 0 {
            let due = last + 1_000_000_000;
            let until = due - crate::unix_nanos();
            if until < crate::feedback::KEY_DUE_SOON.as_nanos() as i64 {
                return;
            }
        }
        self.replace_encoder_locked(&mut st, codec, now, false);
    }

    /// Moves when frames are made, to land them just before a viewer's display wants them. It's
    /// only for a game with one viewer, whose display is the only one that counts, and it's limited
    /// to a few times a second however often it's asked.
    pub(crate) fn shift_frames(&self, ms: f64) {
        let (one, allowed);
        {
            let mut st = self.view();
            one = self.watchers_locked(&st) == 1;
            let now = Instant::now();
            allowed = st.last_shift.is_none_or(|t| now.duration_since(t) > Duration::from_millis(200));
            if one && allowed {
                st.last_shift = Some(now);
            }
        }
        if one && allowed {
            let _ = self.control(&ipc::Control { shift_ms: Some(ms), ..ipc::Control::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::WsQueue;
    use crate::wsv2::WsKind;

    /// A frame keeps to the screen when it's close; the runner's side is in the host, this decides
    /// when and says so in `pace`.
    #[test]
    fn a_frame_keeps_to_the_screen_when_its_close() {
        for (game, screen, want) in
            [(60.0988, 60.0, true), (59.8261, 59.94, true), (50.007, 60.0, false), (60.0, 0.0, false), (60.0, 120.0, false)]
        {
            let pace = pace_for(game, screen);
            let got = pace != 0.0;
            assert!(got == want && (!got || pace == screen), "game {game} on a {screen} Hz screen: pace {pace}");
        }
    }

    /// A WebSocket's queue drops rather than waits.
    #[test]
    fn a_web_socket_queue_drops_rather_than_waits() {
        let q = WsQueue::default();
        let now = Instant::now();
        assert!(q.push_video(vec![1], true, now) && q.push_video(vec![2], false, now), "two frames may wait");
        assert!(!q.push_video(vec![3], false, now), "a third must be dropped, not queued");
        q.push_ctrl(WsKind::Text, b"event".to_vec());
        let (m, f) = q.next().unwrap();
        assert!(f.is_none() && m.data == b"event", "sound and events go before frames");
        assert!(q.push_video(vec![4], true, now), "a keyframe is always taken");
        let (m, f) = q.next().unwrap();
        assert!(f.is_some() && m.data == [4], "a keyframe replaces the frames waiting before it, which nothing needs any more");
        assert_eq!(q.dropped.load(Ordering::Relaxed), 3);
    }
}
