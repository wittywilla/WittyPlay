// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WebRTC for viewers, on `str0m`: sans-IO, so a connection is one task that owns the protocol state
//! and is woken only by a packet, a command or its own next timer. Nothing polls.
//!
//! The browser makes the offer (receive-only video and audio, and the data channels `input`,
//! `events` and `timing`, whose order and reliability it chooses); this answers it, as Go's `pion`
//! peer did, and then sends video, sound and channel messages as the session gives them.
//!
//! The UDP sockets are shared by every connection ([`UdpMux`]): one per local address, on one port
//! picked inside the range the host granted (or any port when none was). A packet from an unknown
//! address is shown to every connection, and the one it belongs to takes it.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::stun;

/// How long a connection may be unreachable (ICE disconnected) before it's given up on. A
/// connection that has really gone should pause the game quickly, not run it unwatched for the half
/// minute the defaults allow.
pub const ICE_FAILED_AFTER: Duration = Duration::from_secs(3);

/// How long the first answer waits for the STUN servers before answering with what has been found.
const GATHER_WAIT: Duration = Duration::from_secs(6);

struct Datagram {
    source: SocketAddr,
    /// The local address it arrived at.
    local: SocketAddr,
    data: Vec<u8>,
}

struct PeerSlot {
    id: u64,
    tx: mpsc::Sender<Datagram>,
    known: HashSet<SocketAddr>,
}

struct MuxSock {
    local: SocketAddr,
    socket: Arc<UdpSocket>,
}

/// What a mux was made for; a different key means a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MuxKey {
    ports: Option<(u16, u16)>,
    loopback: bool,
    stun: Vec<String>,
}

impl MuxKey {
    pub(crate) fn of(cfg: &Config, loopback: bool) -> MuxKey {
        MuxKey { ports: cfg.udp_ports, loopback, stun: cfg.stun.clone() }
    }
}

/// The sockets every WebRTC connection shares.
pub(crate) struct UdpMux {
    key: MuxKey,
    socks: Vec<MuxSock>,
    port: u16,
    peers: Mutex<Vec<PeerSlot>>,
    /// Which socket sends from which advertised address.
    sources: Mutex<HashMap<SocketAddr, usize>>,
    srflx: Mutex<Vec<(SocketAddr, SocketAddr)>>,
    tids: Mutex<HashMap<[u8; 12], SocketAddr>>,
    pending: AtomicU32,
    gathered: Notify,
    gathered_at: Mutex<Option<Instant>>,
    next_id: AtomicU64,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

fn usable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified(),
        IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unspecified() && (v6.segments()[0] & 0xffc0) != 0xfe80,
    }
}

/// The local addresses WebRTC is offered at.
fn local_ips(loopback_only: bool) -> Vec<IpAddr> {
    if loopback_only {
        return vec![IpAddr::from([127, 0, 0, 1])];
    }
    let mut out: Vec<IpAddr> = Vec::new();
    if let Ok(list) = if_addrs::get_if_addrs() {
        for i in list {
            let ip = i.ip();
            if usable(ip) && !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    if out.is_empty() {
        out.push(IpAddr::from([127, 0, 0, 1]));
    }
    out
}

impl UdpMux {
    /// Opens the sockets and starts reading them.
    pub(crate) async fn bind(key: MuxKey) -> std::io::Result<Arc<UdpMux>> {
        let ips = local_ips(key.loopback);
        let mut socks: Vec<MuxSock> = Vec::new();
        let mut port = 0u16;
        // The first address picks the port; the rest take the same one where they can.
        let first = ips[0];
        let candidates: Vec<u16> = match key.ports {
            Some((a, b)) if a <= b => {
                let span = u32::from(b - a) + 1;
                let mut seed = [0u8; 4];
                let _ = getrandom::fill(&mut seed);
                let start = u32::from_le_bytes(seed) % span;
                (0..span).map(|i| a + ((start + i) % span) as u16).collect()
            }
            _ => vec![0],
        };
        let mut last_err = None;
        for p in candidates {
            match UdpSocket::bind(SocketAddr::new(first, p)).await {
                Ok(s) => {
                    let local = s.local_addr()?;
                    port = local.port();
                    socks.push(MuxSock { local, socket: Arc::new(s) });
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        if socks.is_empty() {
            return Err(last_err.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no UDP port in the range")));
        }
        for ip in ips.iter().skip(1) {
            if let Ok(s) = UdpSocket::bind(SocketAddr::new(*ip, port)).await {
                socks.push(MuxSock { local: s.local_addr()?, socket: Arc::new(s) });
            }
        }
        let sources = socks.iter().enumerate().map(|(i, s)| (s.local, i)).collect();
        let mux = Arc::new(UdpMux {
            key: key.clone(),
            socks,
            port,
            peers: Mutex::new(Vec::new()),
            sources: Mutex::new(sources),
            srflx: Mutex::new(Vec::new()),
            tids: Mutex::new(HashMap::new()),
            pending: AtomicU32::new(0),
            gathered: Notify::new(),
            gathered_at: Mutex::new(None),
            next_id: AtomicU64::new(1),
            tasks: Mutex::new(Vec::new()),
        });
        let mut tasks = Vec::new();
        for i in 0..mux.socks.len() {
            let m = mux.clone();
            tasks.push(tokio::spawn(async move { m.read_loop(i).await }));
        }
        let m = mux.clone();
        tasks.push(tokio::spawn(async move { m.ask_stun().await }));
        *mux.tasks.lock().unwrap_or_else(|e| e.into_inner()) = tasks;
        Ok(mux)
    }

    pub(crate) fn key(&self) -> &MuxKey {
        &self.key
    }

    /// Stops reading; connections on it end.
    pub(crate) fn close(&self) {
        for t in self.tasks.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            t.abort();
        }
        self.peers.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    async fn read_loop(self: Arc<Self>, i: usize) {
        let sock = self.socks[i].socket.clone();
        let local = self.socks[i].local;
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok((n, source)) = sock.recv_from(&mut buf).await else {
                // A reset from a closed port isn't the end of the socket.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let data = &buf[..n];
            if let Some((tid, mapped)) = stun::parse_binding_success(data) {
                let base = self.tids.lock().unwrap_or_else(|e| e.into_inner()).remove(&tid);
                if let Some(base) = base {
                    self.srflx.lock().unwrap_or_else(|e| e.into_inner()).push((mapped, base));
                    if self.pending.fetch_sub(1, Ordering::AcqRel) == 1 {
                        self.finish_gathering();
                    }
                    continue;
                }
            }
            let dg = Datagram { source, local, data: data.to_vec() };
            let peers = self.peers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = peers.iter().find(|p| p.known.contains(&source)) {
                let _ = p.tx.try_send(dg);
            } else if stun::looks_like_stun(&dg.data) {
                // First contact: the connection it is for says so by taking it.
                for p in peers.iter() {
                    let _ = p.tx.try_send(Datagram { source, local, data: dg.data.clone() });
                }
            }
        }
    }

    fn finish_gathering(&self) {
        *self.gathered_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        self.gathered.notify_waiters();
    }

    /// Asks each STUN server which address it sees this machine at, from the socket media uses.
    async fn ask_stun(self: Arc<Self>) {
        let mut targets: Vec<SocketAddr> = Vec::new();
        for url in &self.key.stun {
            if let Some((host, port)) = stun::parse_server(url)
                && let Ok(addrs) = tokio::net::lookup_host((host.as_str(), port)).await
            {
                targets.extend(addrs.filter(|a| a.is_ipv4()).take(1));
            }
        }
        // The first socket with a public-looking route is the one a server sees.
        let Some(sock_i) = self.socks.iter().position(|s| s.local.is_ipv4() && !s.local.ip().is_loopback()) else {
            self.finish_gathering();
            return;
        };
        if targets.is_empty() {
            self.finish_gathering();
            return;
        }
        let base = self.socks[sock_i].local;
        let sock = self.socks[sock_i].socket.clone();
        self.pending.store(targets.len() as u32, Ordering::Release);
        for t in &targets {
            let mut tid = [0u8; 12];
            let _ = getrandom::fill(&mut tid);
            self.tids.lock().unwrap_or_else(|e| e.into_inner()).insert(tid, base);
            for wait in [0u64, 250, 500] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if !self.tids.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&tid) {
                    break;
                }
                let _ = sock.send_to(&stun::binding_request(tid), t).await;
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        self.finish_gathering();
    }

    /// Waits for what the STUN servers have to say, as long as the first answer will (afterwards it
    /// is known).
    async fn gather(&self) {
        if self.key.stun.is_empty() {
            return;
        }
        let waiting = self.gathered.notified();
        if self.gathered_at.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return;
        }
        let _ = tokio::time::timeout(GATHER_WAIT, waiting).await;
    }

    /// How many connections are using the sockets now.
    #[cfg(test)]
    pub(crate) fn peer_count(&self) -> usize {
        self.peers.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Takes a slot for a new connection.
    fn register(&self, tx: mpsc::Sender<Datagram>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.peers.lock().unwrap_or_else(|e| e.into_inner()).push(PeerSlot { id, tx, known: HashSet::new() });
        id
    }

    fn learn(&self, id: u64, source: SocketAddr) {
        let mut peers = self.peers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = peers.iter_mut().find(|p| p.id == id) {
            p.known.insert(source);
        }
    }

    fn remove(&self, id: u64) {
        self.peers.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p.id != id);
    }

    async fn send(&self, source: SocketAddr, dest: SocketAddr, data: &[u8]) {
        let i = self.sources.lock().unwrap_or_else(|e| e.into_inner()).get(&source).copied();
        let sock = match i {
            Some(i) => &self.socks[i],
            None => match self.socks.iter().find(|s| s.local.is_ipv4() == dest.is_ipv4()) {
                Some(s) => s,
                None => return,
            },
        };
        let _ = sock.socket.send_to(data, dest).await;
    }
}

/// What a connection tells whoever owns it.
pub(crate) trait PeerHandler: Send + Sync + 'static {
    /// ICE and DTLS are up.
    fn connected(&self);
    /// The connection has failed or closed.
    fn closed(&self);
    /// A data channel the browser made has opened; returns the texts to send on it now.
    fn channel_open(&self, label: &str) -> Vec<String>;
    /// A message arrived on a channel. A binary answer goes back on the same channel.
    fn channel_message(&self, label: &str, binary: bool, data: &[u8]) -> Option<Vec<u8>>;
    /// The browser asks for a keyframe.
    fn keyframe_request(&self);
    /// The browser's report on the video: the share lost (0 to 1) and the round trip.
    fn report(&self, lost: f64, rtt: Option<Duration>);
}

enum Cmd {
    /// One RTP packet, as a container's FFmpeg made it (see [`PeerParams::rtp_mode`]).
    Rtp {
        video: bool,
        seq: u16,
        time: u32,
        marker: bool,
        payload: Arc<[u8]>,
    },
    Video {
        data: Arc<[u8]>,
        rtp: u32,
    },
    Audio {
        data: Arc<[u8]>,
        rtp: u32,
    },
    Text {
        label: &'static str,
        text: String,
    },
    Binary {
        label: &'static str,
        data: Vec<u8>,
    },
}

struct Shared {
    closing: AtomicBool,
    wake: Notify,
    /// The playout delay the browser may hold frames for, in 10 ms: `min << 16 | max`; all ones for
    /// none.
    playout: AtomicU32,
    /// Open data channels, by label, so the session knows what it can send on.
    open: Mutex<HashSet<String>>,
}

/// The session's end of one connection.
pub(crate) struct PeerHandle {
    tx: mpsc::Sender<Cmd>,
    shared: Arc<Shared>,
}

impl PeerHandle {
    /// Queues a frame; false when the connection can't keep up (it's dropped).
    pub(crate) fn send_video(&self, data: Arc<[u8]>, rtp: u32) -> bool {
        self.tx.try_send(Cmd::Video { data, rtp }).is_ok()
    }

    /// Queues one RTP packet, for a connection made with [`PeerParams::rtp_mode`].
    pub(crate) fn send_rtp(&self, video: bool, seq: u16, time: u32, marker: bool, payload: Arc<[u8]>) -> bool {
        self.tx.try_send(Cmd::Rtp { video, seq, time, marker, payload }).is_ok()
    }

    /// Queues a packet of sound.
    pub(crate) fn send_audio(&self, data: Arc<[u8]>, rtp: u32) -> bool {
        self.tx.try_send(Cmd::Audio { data, rtp }).is_ok()
    }

    /// Sends text on a channel.
    pub(crate) fn send_text(&self, label: &'static str, text: String) -> bool {
        self.tx.try_send(Cmd::Text { label, text }).is_ok()
    }

    /// Sends bytes on a channel.
    pub(crate) fn send_binary(&self, label: &'static str, data: Vec<u8>) -> bool {
        self.tx.try_send(Cmd::Binary { label, data }).is_ok()
    }

    /// Whether a channel is open.
    pub(crate) fn is_open(&self, label: &str) -> bool {
        self.shared.open.lock().unwrap_or_else(|e| e.into_inner()).contains(label)
    }

    /// Says how long the browser may hold frames from now on.
    pub(crate) fn set_playout(&self, limits: Option<(u16, u16)>) {
        let v = limits.map_or(u32::MAX, |(a, b)| u32::from(a) << 16 | u32::from(b));
        self.shared.playout.store(v, Ordering::Relaxed);
    }

    /// Ends the connection.
    pub(crate) fn close(&self) {
        self.shared.closing.store(true, Ordering::Release);
        self.shared.wake.notify_one();
    }
}

/// What the answer is made for.
pub(crate) struct PeerParams {
    /// `h264`, `vp8`, or "" for a viewer that only drives.
    pub codec: String,
    /// Offer these addresses instead of the machine's own.
    pub public_ips: Vec<String>,
    /// RTP packets are passed through as they are (a relay), rather than frames being packetized.
    pub rtp_mode: bool,
}

fn rtc_error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Answers an offer: builds the connection, starts its task, and returns the handle and the SDP.
pub(crate) async fn accept(
    mux: &Arc<UdpMux>,
    p: PeerParams,
    offer: &str,
    handler: Arc<dyn PeerHandler>,
) -> Result<(PeerHandle, String), String> {
    let mut b = Rtc::builder().clear_codecs().enable_opus(true, false).set_stats_interval(Some(Duration::from_secs(1)));
    match p.codec.as_str() {
        "vp8" => b = b.enable_vp8(true),
        _ => b.codec_config().add_h264(Pt::new_with_value(102), None, true, 0x42e01f),
    }
    if p.rtp_mode {
        b = b.set_rtp_mode(true);
    }
    let mut rtc = b.build(Instant::now());

    mux.gather().await;
    // The candidates: this machine's addresses (or the ones it is to be reached at), and what the
    // STUN servers saw.
    let mut dest_map: HashMap<SocketAddr, SocketAddr> = HashMap::new();
    let public: Vec<IpAddr> = p.public_ips.iter().filter_map(|s| s.parse().ok()).collect();
    if public.is_empty() {
        for s in &mux.socks {
            if let Ok(c) = Candidate::host(s.local, "udp") {
                rtc.add_local_candidate(c);
            }
        }
    } else {
        for ip in &public {
            let Some(i) = mux
                .socks
                .iter()
                .position(|s| s.local.is_ipv4() == ip.is_ipv4() && !s.local.ip().is_loopback())
                .or_else(|| mux.socks.iter().position(|s| s.local.is_ipv4() == ip.is_ipv4()))
            else {
                continue;
            };
            let adv = SocketAddr::new(*ip, mux.port);
            mux.sources.lock().unwrap_or_else(|e| e.into_inner()).insert(adv, i);
            dest_map.insert(mux.socks[i].local, adv);
            if let Ok(c) = Candidate::host(adv, "udp") {
                rtc.add_local_candidate(c);
            }
        }
    }
    for (mapped, base) in mux.srflx.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        if public.is_empty()
            && let Ok(c) = Candidate::server_reflexive(*mapped, *base, "udp")
        {
            rtc.add_local_candidate(c);
        }
    }

    let offer = SdpOffer::from_sdp_string(offer).map_err(rtc_error)?;
    let answer = rtc.sdp_api().accept_offer(offer).map_err(rtc_error)?;
    let sdp = answer.to_sdp_string();

    let (dg_tx, dg_rx) = mpsc::channel(512);
    let id = mux.register(dg_tx);
    let (tx, rx) = mpsc::channel(128);
    let shared = Arc::new(Shared {
        closing: AtomicBool::new(false),
        wake: Notify::new(),
        playout: AtomicU32::new(u32::MAX),
        open: Mutex::new(HashSet::new()),
    });
    let actor = Actor {
        rtp_state: [RtpState::default(), RtpState::default()],
        rtc,
        mux: mux.clone(),
        id,
        dg_rx,
        rx,
        shared: shared.clone(),
        handler,
        dest_map,
        video: None,
        audio: None,
        channels: HashMap::new(),
        by_label: HashMap::new(),
        fail_at: None,
        connected: false,
        rtp_mode: p.rtp_mode,
    };
    tokio::spawn(actor.run());
    Ok((PeerHandle { tx, shared }, sdp))
}

/// Carries the 16-bit sequence numbers of a passed-through stream into the extended numbers a
/// stream is written with.
#[derive(Default)]
struct RtpState {
    last: Option<u16>,
    roc: u64,
    ssrc: Option<str0m::rtp::Ssrc>,
}

impl RtpState {
    fn extend(&mut self, seq: u16) -> u64 {
        if let Some(l) = self.last
            && seq < l
            && l - seq > 0x8000
        {
            self.roc += 1;
        }
        self.last = Some(seq);
        (self.roc << 16) | u64::from(seq)
    }
}

struct Actor {
    /// Video and sound, for a connection in RTP mode.
    rtp_state: [RtpState; 2],
    rtc: Rtc,
    mux: Arc<UdpMux>,
    id: u64,
    dg_rx: mpsc::Receiver<Datagram>,
    rx: mpsc::Receiver<Cmd>,
    shared: Arc<Shared>,
    handler: Arc<dyn PeerHandler>,
    dest_map: HashMap<SocketAddr, SocketAddr>,
    video: Option<(Mid, Pt)>,
    audio: Option<(Mid, Pt)>,
    channels: HashMap<ChannelId, String>,
    by_label: HashMap<String, ChannelId>,
    fail_at: Option<Instant>,
    connected: bool,
    /// Passed-through RTP: the frame writer must not be asked for (str0m refuses it).
    rtp_mode: bool,
}

impl Actor {
    async fn run(mut self) {
        loop {
            let mut deadline = self.drain().await;
            if !self.rtc.is_alive() || self.shared.closing.load(Ordering::Acquire) {
                break;
            }
            if let Some(f) = self.fail_at {
                if Instant::now() >= f {
                    break;
                }
                deadline = deadline.min(f);
            }
            let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline));
            tokio::select! {
                _ = self.shared.wake.notified() => {}
                dg = self.dg_rx.recv() => {
                    let Some(dg) = dg else { break };
                    self.receive(dg);
                }
                cmd = self.rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    self.command(cmd);
                }
                _ = sleep => {
                    if self.rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = self.rtc.close();
        // Let the goodbye out.
        let mut spins = 0;
        while spins < 8 {
            spins += 1;
            match self.rtc.poll_output() {
                Ok(Output::Transmit(t)) => self.mux.send(t.source, t.destination, &t.contents).await,
                Ok(Output::Event(_)) => {}
                _ => break,
            }
        }
        self.mux.remove(self.id);
        self.shared.open.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.handler.closed();
    }

    fn receive(&mut self, dg: Datagram) {
        let destination = self.dest_map.get(&dg.local).copied().unwrap_or(dg.local);
        let Ok(contents) = dg.data.as_slice().try_into() else { return };
        let recv = Receive { proto: Protocol::Udp, source: dg.source, destination, contents };
        let input = Input::Receive(Instant::now(), recv);
        if !self.rtc.accepts(&input) {
            return;
        }
        self.mux.learn(self.id, dg.source);
        let _ = self.rtc.handle_input(input);
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Rtp { video, seq, time, marker, payload } => {
                let Some((mid, pt)) = (if video { self.video } else { self.audio }) else { return };
                let st = &mut self.rtp_state[usize::from(!video)];
                let seq_no = st.extend(seq);
                let mut api = self.rtc.direct_api();
                // The stream the answer announced for this media line (its SSRC is in the SDP, so the
                // viewer knows it before the first packet). A second stream must not be declared
                // beside it: str0m finds a line's stream by searching a hash map, so with two, the
                // packets went to whichever it happened to find, and now and then a viewer got
                // nothing at all. Only a line with no announced stream gets one of its own.
                let write = str0m::rtp::RtpWrite::new(pt, seq_no.into(), time, Instant::now(), payload).marker(marker);
                if let Some(stream) = api.stream_tx_by_mid(mid, None) {
                    stream.write_rtp(write);
                } else {
                    let ssrc = *st.ssrc.get_or_insert_with(|| {
                        let mut b = [0u8; 4];
                        let _ = getrandom::fill(&mut b);
                        str0m::rtp::Ssrc::from(u32::from_le_bytes(b))
                    });
                    api.declare_stream_tx(ssrc, None, mid, None).write_rtp(write);
                }
            }
            Cmd::Video { data, rtp } => {
                let Some((mid, pt)) = self.video else { return };
                let Some(mut w) = self.rtc.writer(mid) else { return };
                let v = self.shared.playout.load(Ordering::Relaxed);
                if v != u32::MAX {
                    let ten = |n: u32| MediaTime::new(u64::from(n) * 10, Frequency::MILLIS);
                    w = w.playout_delay(ten(v >> 16), ten(v & 0xffff));
                }
                let _ = w.write(pt, Instant::now(), MediaTime::new(u64::from(rtp), Frequency::NINETY_KHZ), data);
            }
            Cmd::Audio { data, rtp } => {
                let Some((mid, pt)) = self.audio else { return };
                if let Some(w) = self.rtc.writer(mid) {
                    let _ = w.write(pt, Instant::now(), MediaTime::new(u64::from(rtp), Frequency::FORTY_EIGHT_KHZ), data);
                }
            }
            Cmd::Text { label, text } => self.write_channel(label, false, text.as_bytes()),
            Cmd::Binary { label, data } => self.write_channel(label, true, &data),
        }
    }

    fn write_channel(&mut self, label: &str, binary: bool, data: &[u8]) {
        if let Some(id) = self.by_label.get(label).copied()
            && let Some(mut ch) = self.rtc.channel(id)
        {
            let _ = ch.write(binary, data);
        }
    }

    /// Sends what's waiting and takes what has happened; returns when the next timer is.
    async fn drain(&mut self) -> Instant {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => return t,
                Ok(Output::Transmit(t)) => self.mux.send(t.source, t.destination, &t.contents).await,
                Ok(Output::Event(e)) => self.event(e),
                Err(_) => {
                    self.rtc.disconnect();
                    return Instant::now();
                }
            }
        }
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Connected if !self.connected => {
                self.connected = true;
                self.handler.connected();
            }
            Event::IceConnectionStateChange(s) => match s {
                IceConnectionState::Disconnected => {
                    if self.fail_at.is_none() {
                        self.fail_at = Some(Instant::now() + ICE_FAILED_AFTER);
                    }
                }
                _ => self.fail_at = None,
            },
            Event::MediaAdded(m) => {
                let rtp_mode = self.rtp_mode;
                let mut want = |codec: Codec| -> Option<Pt> {
                    if rtp_mode {
                        // There is no frame writer in this mode: the payload type is the one the
                        // negotiation settled on.
                        return self.rtc.codec_config().params().iter().find(|p| p.spec().codec == codec).map(|p| p.pt());
                    }
                    self.rtc.writer(m.mid)?.payload_params().find(|p| p.spec().codec == codec).map(|p| p.pt())
                };
                match m.kind {
                    MediaKind::Video => {
                        let pt = want(Codec::H264).or_else(|| want(Codec::Vp8));
                        self.video = pt.map(|pt| (m.mid, pt));
                    }
                    MediaKind::Audio => {
                        let pt = want(Codec::Opus);
                        self.audio = pt.map(|pt| (m.mid, pt));
                    }
                }
            }
            Event::ChannelOpen(id, label) => {
                self.channels.insert(id, label.clone());
                self.by_label.insert(label.clone(), id);
                let first = self.handler.channel_open(&label);
                self.shared.open.lock().unwrap_or_else(|e| e.into_inner()).insert(label);
                if let Some(mut ch) = self.rtc.channel(id) {
                    for t in first {
                        let _ = ch.write(false, t.as_bytes());
                    }
                }
            }
            Event::ChannelData(d) => {
                let Some(label) = self.channels.get(&d.id).cloned() else { return };
                if let Some(reply) = self.handler.channel_message(&label, d.binary, &d.data)
                    && let Some(mut ch) = self.rtc.channel(d.id)
                {
                    let _ = ch.write(true, &reply);
                }
            }
            Event::ChannelClose(id) => {
                if let Some(label) = self.channels.remove(&id) {
                    self.by_label.remove(&label);
                    self.shared.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&label);
                }
            }
            Event::KeyframeRequest(r) if self.video.is_some_and(|(m, _)| m == r.mid) => {
                self.handler.keyframe_request();
            }
            Event::MediaEgressStats(s) => {
                if self.video.is_some_and(|(m, _)| m == s.mid)
                    && let Some(loss) = s.loss
                {
                    self.handler.report(f64::from(loss), s.rtt);
                }
            }
            Event::Closed => self.rtc.disconnect(),
            _ => {}
        }
    }
}
