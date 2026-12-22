// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A [`Relay`] is a game that isn't run by a runner: a standalone emulator in a container, whose own
//! FFmpeg captures its display and sound and sends H.264 and Opus over RTP. The relay hands those
//! packets, as they are, to the same kind of WebRTC connection a libretro game has, with the same
//! data channels, so a client connects to either the same way. Input that arrives on the `input`
//! channel goes to [`RelayOptions::input`], which sends it to the container's input agent. A device that
//! can't use WebRTC gets the same over a WebSocket ([`Relay::serve_stream`]).
//!
//! Nothing is encoded here. The container keeps its keyframes close together (a GOP of a second), as
//! there's no way to ask its FFmpeg for one; a browser that joins waits at most that long.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use wittyplay_ipc as ipc;

use crate::MAX_PLAYERS;
use crate::error::Error;
use crate::hello::{
    CODE_FAILED, CODE_NO_SESSION, CODE_TOO_LARGE, Connected, Hello, STREAM_VERSION, StreamError, StreamInfo, clean_hello, stream_err,
};
use crate::ratelad::RateLadder;
use crate::relayws::{Frames, WsSide};
use crate::rtc::{PeerHandle, PeerHandler, PeerParams};
use crate::session::{Manager, new_id};
use crate::viewer::MAX_VIEWERS;
use crate::wsv2::WsKind;

/// Far more than a server runs at once: the limit that matters is the administrator's
/// (`docker.maxContainers`). This one only stops the map growing without end.
const MAX_RELAYS: usize = 32;

/// Starts a relay.
#[derive(Clone, Default)]
pub struct RelayOptions {
    /// The account that plays.
    pub user_id: i64,
    /// The game's id in the library.
    pub item_id: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// The emulator.
    pub emulator: String,
    /// The picture's width.
    pub width: i32,
    /// The picture's height.
    pub height: i32,
    /// Frames a second.
    pub fps: f64,
    /// The address the RTP arrives at: the host's address on WittyPlay's Docker network, or
    /// 127.0.0.1. Never an address anything outside this machine can reach.
    pub bind: Option<IpAddr>,
    /// The container's address. Packets from anywhere else are dropped. When it isn't known yet,
    /// nothing is passed on until [`Relay::allow_from`] says it, unless `bind` is loopback, where
    /// only this machine can send anyway (Docker Desktop, whose containers arrive from its own proxy).
    pub from: Option<IpAddr>,
    /// Receives each pad, pointer or touch message a viewer is allowed to send.
    pub input: Option<Arc<dyn Fn(Vec<u8>) + Send + Sync>>,
    /// Asks whatever encodes the picture for another bitrate, when what browsers report back says
    /// the connection can't carry this one, or can carry more again. Optional.
    pub set_bitrate: Option<Arc<dyn Fn(i32) + Send + Sync>>,
    /// The bitrate the picture starts at, and the most it's ever asked to be.
    pub kbps: i32,
}

pub(crate) struct RelayViewer {
    peer: OnceLock<PeerHandle>,
    /// What it is sent, for one on a WebSocket.
    pub(crate) ws: Option<WsSide>,
    conn: String,
    closed: tokio::sync::watch::Sender<bool>,
}

impl RelayViewer {
    fn close(&self) {
        if self.closed.send_replace(true) {
            return;
        }
        if let Some(p) = self.peer.get() {
            p.close();
        }
        if let Some(w) = &self.ws {
            w.q.close("");
        }
    }

    /// Turns true when it is closed.
    pub(crate) fn closed_signal(&self) -> tokio::sync::watch::Receiver<bool> {
        self.closed.subscribe()
    }
}

/// A standalone emulator's stream.
pub struct Relay {
    id: String,
    m: Manager,
    opt: RelayOptions,
    video: Arc<UdpSocket>,
    audio: Arc<UdpSocket>,
    viewers: Mutex<Vec<Arc<RelayViewer>>>,
    done: tokio::sync::watch::Sender<bool>,
    stopped: AtomicBool,
    last_input: AtomicI64,
    packets: AtomicI64,
    seq: AtomicU64,
    source: Source,
    /// Unix nanoseconds since nobody has been connected; 0 while someone is.
    unwatched: AtomicI64,
    rate: Mutex<RateLadder>,
    /// The picture's frames, put together only while someone is on a WebSocket.
    frames: Mutex<Frames>,
    number: AtomicU32,
    began: Instant,
}

fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// Where a container's packets may come from.
pub(crate) struct Source {
    loopback: bool,
    from: Mutex<Option<IpAddr>>,
}

impl Source {
    /// For a port on `bind`.
    pub(crate) fn new(bind: Option<IpAddr>) -> Self {
        Source { loopback: bind.is_some_and(|b| b.is_loopback()), from: Mutex::new(None) }
    }

    /// Sets the one address packets are taken from.
    pub(crate) fn allow(&self, a: IpAddr) {
        *self.from.lock().unwrap_or_else(|e| e.into_inner()) = Some(unmap(a));
    }

    /// Says whether a packet's source may send. Until it's known who may, only this machine can, on loopback.
    pub(crate) fn may_send(&self, from: IpAddr) -> bool {
        self.from.lock().unwrap_or_else(|e| e.into_inner()).map_or(self.loopback, |want| unmap(from) == want)
    }
}

pub(crate) fn private_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

impl Manager {
    /// Opens the two RTP ports for a container to send to. `video_port` and `audio_port` say where
    /// they are; the container is started with them after this.
    pub async fn start_relay(&self, opt: RelayOptions) -> Result<Arc<Relay>, Error> {
        let _ = self.inner.rt.set(tokio::runtime::Handle::current());
        let Some(bind) = opt.bind.filter(|b| private_or_loopback(*b)) else {
            return Err(Error::msg("a relay only listens on loopback or a private address"));
        };
        if self.inner.relays.lock().unwrap_or_else(|e| e.into_inner()).len() >= MAX_RELAYS {
            return Err(Error::Busy);
        }
        let vc = Arc::new(UdpSocket::bind(SocketAddr::new(bind, 0)).await?);
        let ac = Arc::new(UdpSocket::bind(SocketAddr::new(bind, 0)).await?);
        let now = crate::unix_nanos();
        let r = Arc::new(Relay {
            id: new_id(),
            m: self.clone(),
            video: vc.clone(),
            audio: ac.clone(),
            viewers: Mutex::new(Vec::new()),
            done: tokio::sync::watch::channel(false).0,
            stopped: AtomicBool::new(false),
            last_input: AtomicI64::new(now),
            packets: AtomicI64::new(0),
            seq: AtomicU64::new(0),
            source: Source::new(opt.bind),
            unwatched: AtomicI64::new(now),
            rate: Mutex::new(RateLadder::new(opt.kbps)),
            frames: Mutex::new(Frames::default()),
            number: AtomicU32::new(0),
            began: Instant::now(),
            opt: opt.clone(),
        });
        if let Some(f) = opt.from {
            r.allow_from(f);
        }
        self.inner.relays.lock().unwrap_or_else(|e| e.into_inner()).insert(r.id.clone(), r.clone());
        tokio::spawn(r.clone().pump(vc, true));
        tokio::spawn(r.clone().pump(ac, false));
        Ok(r)
    }

    /// Finds a relay.
    pub fn get_relay(&self, id: &str) -> Option<Arc<Relay>> {
        self.inner.relays.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }

    /// The FFmpeg the server gave the module, for what runs beside an emulator on this machine.
    pub fn ffmpeg_path(&self) -> String {
        self.config().ffmpeg
    }
}

/// One RTP packet, taken apart: payload type, sequence number, timestamp, marker, and the payload.
pub(crate) fn parse_rtp(b: &[u8]) -> Option<(u8, u16, u32, bool, &[u8])> {
    if b.len() < 12 || b[0] >> 6 != 2 {
        return None;
    }
    let cc = usize::from(b[0] & 0x0f);
    let mut at = 12 + cc * 4;
    if b[0] & 0x10 != 0 {
        if b.len() < at + 4 {
            return None;
        }
        at += 4 + usize::from(u16::from_be_bytes([b[at + 2], b[at + 3]])) * 4;
    }
    let mut end = b.len();
    if b[0] & 0x20 != 0 {
        end = end.checked_sub(usize::from(*b.last()?))?;
    }
    if at > end {
        return None;
    }
    Some((b[1] & 0x7f, u16::from_be_bytes([b[2], b[3]]), u32::from_be_bytes([b[4], b[5], b[6], b[7]]), b[1] & 0x80 != 0, &b[at..end]))
}

impl Relay {
    /// The relay's unguessable name.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Names a relay to a server.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "id": self.id })
    }

    /// Where the container sends video RTP.
    pub fn video_port(&self) -> u16 {
        self.video.local_addr().map_or(0, |a| a.port())
    }

    /// Where the container sends sound RTP.
    pub fn audio_port(&self) -> u16 {
        self.audio.local_addr().map_or(0, |a| a.port())
    }

    /// Sets the one address RTP is taken from: the container's, once it has started.
    pub fn allow_from(&self, a: IpAddr) {
        self.source.allow(a);
    }

    /// Waits until the relay has stopped.
    pub async fn done(&self) {
        let _ = self.done.subscribe().wait_for(|v| *v).await;
    }

    /// Says whether the relay has stopped.
    pub fn is_done(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// When someone last pressed something, in nanoseconds since 1970, for the container's idle limit.
    pub fn last_input(&self) -> i64 {
        self.last_input.load(Ordering::Relaxed)
    }

    /// Counts RTP packets passed on, for a health check.
    pub fn packets(&self) -> i64 {
        self.packets.load(Ordering::Relaxed)
    }

    /// Closes the ports and every viewer.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.done.send_replace(true);
        let vs = std::mem::take(&mut *self.viewers.lock().unwrap_or_else(|e| e.into_inner()));
        for v in vs {
            v.close();
        }
        self.m.inner.relays.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
    }

    /// Passes RTP from one port to the connections, as it comes. Each connection gives the packets
    /// the payload type and SSRC it agreed on.
    async fn pump(self: Arc<Self>, sock: Arc<UdpSocket>, video: bool) {
        let mut buf = vec![0u8; 1500];
        let mut done = self.done.subscribe();
        loop {
            let (n, from) = tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                r = sock.recv_from(&mut buf) => match r { Ok(x) => x, Err(_) => return },
            };
            if !self.source.may_send(from.ip()) {
                continue; // only the container may send
            }
            self.push_packet(video, &buf[..n]);
        }
    }

    fn push_packet(&self, video: bool, p: &[u8]) {
        let Some((_, seq, time, marker, payload)) = parse_rtp(p) else { return };
        self.packets.fetch_add(1, Ordering::Relaxed);
        let viewers = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
        if viewers.iter().any(|v| v.ws.is_some()) {
            // Both clocks count from when the game began, so a device can line the sound up with the picture.
            let clock = self.began.elapsed();
            let whole = if video { self.frames.lock().unwrap_or_else(|e| e.into_inner()).push(seq, time, marker, payload) } else { None };
            let number = if whole.is_some() { self.number.fetch_add(1, Ordering::Relaxed) } else { 0 };
            for w in viewers.iter().filter_map(|v| v.ws.as_ref()) {
                match &whole {
                    Some(f) => w.picture(clock, number, f),
                    None if !video => w.sound(clock, payload),
                    None => {}
                }
            }
        }
        let payload: Arc<[u8]> = Arc::from(payload);
        for v in viewers.iter() {
            if let Some(peer) = v.peer.get() {
                peer.send_rtp(video, seq, time, marker, payload.clone());
            }
        }
    }

    /// Hands the relay one RTP packet that didn't come over UDP: the sandbox without Docker has no
    /// network, and its packets arrive through a socket instead. `video` says which track it's for.
    pub fn push(&self, video: bool, p: &[u8]) {
        if self.is_done() {
            return;
        }
        self.push_packet(video, p);
    }

    /// Tells everyone connected the game has ended and why, then stops the relay. `reason` is one of
    /// the `END_*` constants; `text` is a sentence for the player, or "".
    pub async fn end(&self, reason: &str, text: &str) {
        let mut j = serde_json::json!({"type": "ended", "code": reason});
        if !text.is_empty() {
            j["text"] = text.into();
        }
        let b = serde_json::to_string(&j).unwrap_or_default();
        let vs: Vec<Arc<RelayViewer>> = self.viewers.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for v in &vs {
            if let Some(p) = v.peer.get()
                && p.is_open("events")
            {
                p.send_text("events", b.clone());
            }
            if let Some(w) = &v.ws {
                w.q.push_ctrl(WsKind::Text, b.clone().into_bytes());
            }
        }
        if !vs.is_empty() {
            tokio::time::sleep(Duration::from_millis(150)).await; // let the words leave before the connection does
        }
        self.stop();
    }

    /// How long nobody has been connected; 0 while someone is.
    pub fn unwatched(&self) -> Duration {
        let since = self.unwatched.load(Ordering::Relaxed);
        if since == 0 {
            return Duration::ZERO;
        }
        // Never 0 here: a clock that hasn't ticked yet (Windows' wall clock moves in steps of a few
        // milliseconds) or one set back would read as "someone is watching".
        Duration::from_nanos((crate::unix_nanos() - since).max(1) as u64)
    }

    fn watched_locked(&self, n: usize) {
        if n > 0 {
            self.unwatched.store(0, Ordering::Relaxed);
        } else if self.unwatched.load(Ordering::Relaxed) == 0 {
            self.unwatched.store(crate::unix_nanos(), Ordering::Relaxed);
        }
    }

    /// Hears how much of the picture one browser says it lost, and asks for another bitrate when
    /// the ladder says to.
    pub(crate) fn report_loss(&self, loss: f64) {
        let Some(f) = &self.opt.set_bitrate else { return };
        let (kbps, changed) = self.rate.lock().unwrap_or_else(|e| e.into_inner()).report(loss, Instant::now());
        if changed {
            tracing::info!(relay = %self.id, kbps, loss, "the stream's bitrate changed");
            f(kbps);
        }
    }

    /// A client's WebRTC connection, as `Session::connect` is for a game: the same hello, the same
    /// answer, the same data channels. Video is always H.264 and sound Opus, whatever the client
    /// prefers, as that's what the container sends.
    pub async fn connect(self: &Arc<Self>, hello: Hello, offer: &str) -> Result<Connected, StreamError> {
        let hello = clean_hello(hello)?;
        if offer.len() > crate::connect::MAX_OFFER_SIZE {
            return Err(stream_err(413, CODE_TOO_LARGE, "the connection offer is too large"));
        }
        if self.is_done() {
            return Err(stream_err(404, CODE_NO_SESSION, "this game has ended"));
        }
        let failed = |e: String| stream_err(500, CODE_FAILED, e);
        let mux = self.m.udp_mux().await.map_err(|e| failed(format!("the WebRTC UDP port is unavailable: {e}")))?;
        let cfg = self.m.config();
        let v = self.new_viewer(None);
        let info = self.stream_info(&v, hello.watching());
        let handler = Arc::new(RelayPeer { r: Arc::downgrade(self), v: Arc::downgrade(&v), info: info.clone() });
        let params = PeerParams { codec: "h264".into(), public_ips: cfg.offered_ips(&hello.reached), rtp_mode: true };
        let (handle, sdp) = crate::rtc::accept(&mux, params, offer, handler).await.map_err(failed)?;
        let _ = v.peer.set(handle);
        self.attach(&v);
        Ok(Connected { stream: info, sdp })
    }

    /// A viewer, not counted in yet.
    pub(crate) fn new_viewer(&self, ws: Option<WsSide>) -> Arc<RelayViewer> {
        Arc::new(RelayViewer {
            peer: OnceLock::new(),
            ws,
            conn: format!("k{}", self.seq.fetch_add(1, Ordering::AcqRel) + 1),
            closed: tokio::sync::watch::channel(false).0,
        })
    }

    /// Counts a viewer in. Past the most a game takes, the oldest goes.
    pub(crate) fn attach(&self, v: &Arc<RelayViewer>) {
        let (oldest, n) = {
            let mut vs = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
            vs.push(v.clone());
            let oldest = if vs.len() > MAX_VIEWERS { Some(vs.remove(0)) } else { None };
            (oldest, vs.len())
        };
        self.watched_locked(n);
        tracing::info!(relay = %self.id, conn = %v.conn, viewers = n, "viewer connected");
        if let Some(o) = oldest {
            o.close();
        }
        if self.is_done() {
            self.drop_viewer(v); // it ended while this one was joining
        }
    }

    pub(crate) fn stream_info(&self, v: &RelayViewer, watch: bool) -> StreamInfo {
        let mut out = StreamInfo {
            kind: "stream".into(),
            v: STREAM_VERSION,
            conn: v.conn.clone(),
            transport: "webrtc".into(),
            width: self.opt.width,
            height: self.opt.height,
            fps: self.opt.fps,
            ..StreamInfo::default()
        };
        if self.opt.height > 0 {
            out.aspect = f64::from(self.opt.width) / f64::from(self.opt.height);
        }
        if watch {
            out.video = "h264".into();
            out.audio = "opus".into();
            out.rate = 48000;
        }
        out
    }

    /// Passes on what the input agent understands: pad states, a pointer, touches. Anything else is
    /// dropped here, so the agent only ever parses fixed shapes.
    pub(crate) fn input(&self, p: &[u8]) {
        let ok = if p.len() == ipc::POINTER_SIZE && p[0] == ipc::POINTER_MARK {
            ipc::parse_pointer(p).is_some()
        } else if !p.is_empty() && p[0] == ipc::TOUCHES_MARK {
            ipc::parse_touches(p).is_some()
        } else {
            ipc::parse_input(p).is_some_and(|i| i.port >= 0 && (i.port as usize) < MAX_PLAYERS)
        };
        let Some(f) = &self.opt.input else { return };
        if !ok {
            return;
        }
        self.last_input.store(crate::unix_nanos(), Ordering::Relaxed);
        f(p.to_vec());
    }

    pub(crate) fn drop_viewer(&self, v: &Arc<RelayViewer>) {
        let (was, n) = {
            let mut vs = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
            let before = vs.len();
            vs.retain(|o| !Arc::ptr_eq(o, v));
            (vs.len() != before, vs.len())
        };
        self.watched_locked(n);
        if was {
            tracing::info!(relay = %self.id, conn = %v.conn, viewers = n, "viewer disconnected");
        }
        v.close();
    }

    /// Counts connections.
    pub fn viewers(&self) -> usize {
        self.viewers.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

struct RelayPeer {
    r: Weak<Relay>,
    v: Weak<RelayViewer>,
    info: StreamInfo,
}

impl PeerHandler for RelayPeer {
    fn connected(&self) {}

    fn closed(&self) {
        if let (Some(r), Some(v)) = (self.r.upgrade(), self.v.upgrade()) {
            r.drop_viewer(&v);
        }
    }

    fn channel_open(&self, label: &str) -> Vec<String> {
        if label == "events" { serde_json::to_string(&self.info).into_iter().collect() } else { Vec::new() }
    }

    fn channel_message(&self, label: &str, binary: bool, data: &[u8]) -> Option<Vec<u8>> {
        if label == "input"
            && binary
            && let Some(r) = self.r.upgrade()
        {
            r.input(data);
        }
        None
    }

    fn keyframe_request(&self) {}

    fn report(&self, lost: f64, _rtt: Option<Duration>) {
        if let Some(r) = self.r.upgrade() {
            r.report_loss(lost);
        }
    }
}
