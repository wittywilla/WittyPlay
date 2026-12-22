// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A browser's side of a WebRTC connection, for tests: a second `str0m` peer on a loopback UDP
//! socket, in the same process as the module's side. It asks for receive-only video and audio and
//! opens data channels as a browser does, counts what arrives, and sends what a test tells it to.
//! Every socket is on 127.0.0.1, so nothing leaves the machine and no firewall asks.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// What a test peer has seen.
#[derive(Default)]
pub(crate) struct Seen {
    /// ICE and DTLS are up.
    pub connected: AtomicBool,
    /// Video frames (or, in RTP mode, packets) that arrived.
    pub video: AtomicU64,
    /// Their bytes.
    pub video_bytes: AtomicU64,
    /// Audio frames (or packets).
    pub audio: AtomicU64,
    /// Video codecs the media came in, by name.
    pub codecs: Mutex<Vec<String>>,
    /// The RTP timestamps of the video frames that arrived (the low 32 bits).
    pub rtp_times: Mutex<HashSet<u32>>,
    /// Labels of the data channels that are open.
    pub open: Mutex<HashSet<String>>,
    /// Text messages by channel label.
    pub texts: Mutex<Vec<(String, String)>>,
    /// Binary messages by channel label.
    pub binaries: Mutex<Vec<(String, Vec<u8>)>>,
}

enum Cmd {
    Send { label: String, binary: bool, data: Vec<u8> },
    Close,
}

/// An offer made, waiting for the answer.
pub(crate) struct Offered {
    rtc: Rtc,
    pending: SdpPendingOffer,
    socket: UdpSocket,
    seen: Arc<Seen>,
    rtp: bool,
    /// The offer, to hand to the module.
    pub sdp: String,
}

/// A running test peer.
pub(crate) struct TestPeer {
    /// What it has seen.
    pub seen: Arc<Seen>,
    tx: mpsc::UnboundedSender<Cmd>,
}

/// Which media and channels the peer asks for.
pub(crate) struct Ask {
    pub video: bool,
    pub audio: bool,
    /// `(label, ordered, max retransmits)` of each data channel.
    pub channels: Vec<(&'static str, bool, Option<u16>)>,
    /// RTP packets are given as they come (for a relay) rather than depacketized frames.
    pub rtp: bool,
}

impl Ask {
    /// What a browser asks of a game: both media, and the three channels.
    pub(crate) fn browser() -> Ask {
        Ask {
            video: true,
            audio: true,
            channels: vec![("input", false, Some(0)), ("events", true, None), ("timing", true, None)],
            rtp: false,
        }
    }
}

impl TestPeer {
    /// Makes the offer.
    pub(crate) async fn offer(ask: Ask) -> Offered {
        let mut b = Rtc::builder().clear_codecs().enable_opus(true, false);
        b.codec_config().add_h264(Pt::new_with_value(102), None, true, 0x42e01f);
        if ask.rtp {
            b = b.set_rtp_mode(true);
        }
        let mut rtc = b.build(Instant::now());
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("a loopback socket");
        let local = socket.local_addr().expect("its address");
        rtc.add_local_candidate(Candidate::host(local, "udp").expect("a host candidate"));
        let mut api = rtc.sdp_api();
        if ask.video {
            api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        }
        if ask.audio {
            api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
        }
        for (label, ordered, retransmits) in &ask.channels {
            let reliability = retransmits.map_or(Reliability::Reliable, |retransmits| Reliability::MaxRetransmits { retransmits });
            api.add_channel_with_config(ChannelConfig {
                label: (*label).into(),
                ordered: *ordered,
                reliability,
                ..ChannelConfig::default()
            });
        }
        let (offer, pending) = api.apply().expect("there is something to offer");
        Offered { rtc, pending, socket, seen: Arc::new(Seen::default()), rtp: ask.rtp, sdp: offer.to_sdp_string() }
    }
}

impl Offered {
    /// Takes the module's answer and starts running.
    pub(crate) fn answered(mut self, answer: &str) -> TestPeer {
        let answer = SdpAnswer::from_sdp_string(answer).expect("the answer parses");
        self.rtc.sdp_api().accept_answer(self.pending, answer).expect("the answer is accepted");
        let (tx, rx) = mpsc::unbounded_channel();
        let seen = self.seen.clone();
        tokio::spawn(run(self.rtc, self.socket, rx, self.seen, self.rtp));
        TestPeer { seen, tx }
    }
}

impl TestPeer {
    /// Sends a message on a data channel.
    pub(crate) fn send(&self, label: &str, binary: bool, data: &[u8]) {
        let _ = self.tx.send(Cmd::Send { label: label.into(), binary, data: data.to_vec() });
    }

    /// Hangs up.
    pub(crate) fn close(&self) {
        let _ = self.tx.send(Cmd::Close);
    }

    /// Whether the channel is open.
    pub(crate) fn is_open(&self, label: &str) -> bool {
        self.seen.open.lock().unwrap_or_else(|e| e.into_inner()).contains(label)
    }
}

impl Drop for TestPeer {
    fn drop(&mut self) {
        self.close();
    }
}

async fn run(mut rtc: Rtc, socket: UdpSocket, mut rx: mpsc::UnboundedReceiver<Cmd>, seen: Arc<Seen>, rtp: bool) {
    let local: SocketAddr = socket.local_addr().expect("its address");
    let mut labels: HashMap<ChannelId, String> = HashMap::new();
    let mut by_label: HashMap<String, ChannelId> = HashMap::new();
    let mut buf = vec![0u8; 2000];
    'outer: loop {
        let deadline = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => break t,
                Ok(Output::Transmit(t)) => {
                    let _ = socket.send_to(&t.contents, t.destination).await;
                }
                Ok(Output::Event(e)) => match e {
                    Event::Connected => seen.connected.store(true, Ordering::Release),
                    Event::MediaData(d) => {
                        let codec = d.params.spec().codec;
                        let kind = if codec == Codec::Opus { MediaKind::Audio } else { MediaKind::Video };
                        count(&seen, Some(kind), d.data.len());
                        if kind == MediaKind::Video {
                            seen.rtp_times.lock().unwrap_or_else(|e| e.into_inner()).insert(d.time.numer() as u32);
                        }
                        let codec = format!("{codec:?}");
                        let mut c = seen.codecs.lock().unwrap_or_else(|e| e.into_inner());
                        if !c.contains(&codec) {
                            c.push(codec);
                        }
                    }
                    Event::RtpPacket(p) if rtp => {
                        // Only video is sent to a peer in RTP mode by the tests.
                        count(&seen, Some(MediaKind::Video), p.payload.len());
                    }
                    Event::ChannelOpen(id, label) => {
                        seen.open.lock().unwrap_or_else(|e| e.into_inner()).insert(label.clone());
                        labels.insert(id, label.clone());
                        by_label.insert(label, id);
                    }
                    Event::ChannelClose(id) => {
                        if let Some(l) = labels.remove(&id) {
                            by_label.remove(&l);
                            seen.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&l);
                        }
                    }
                    Event::ChannelData(d) => {
                        let label = labels.get(&d.id).cloned().unwrap_or_default();
                        if d.binary {
                            seen.binaries.lock().unwrap_or_else(|e| e.into_inner()).push((label, d.data));
                        } else {
                            seen.texts
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push((label, String::from_utf8_lossy(&d.data).into_owned()));
                        }
                    }
                    _ => {}
                },
                Err(_) => break 'outer,
            }
        };
        let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline));
        tokio::select! {
            got = socket.recv_from(&mut buf) => {
                let Ok((n, source)) = got else { break };
                let Ok(contents) = buf[..n].try_into() else { continue };
                let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents });
                if rtc.accepts(&input) && rtc.handle_input(input).is_err() {
                    break;
                }
            }
            cmd = rx.recv() => match cmd {
                Some(Cmd::Send { label, binary, data }) => {
                    if let Some(id) = by_label.get(&label)
                        && let Some(mut ch) = rtc.channel(*id)
                    {
                        let _ = ch.write(binary, &data);
                    }
                }
                Some(Cmd::Close) | None => break,
            },
            _ = sleep => {
                if rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
                    break;
                }
            }
        }
    }
    let _ = rtc.close();
    // Let the goodbye out.
    for _ in 0..8 {
        match rtc.poll_output() {
            Ok(Output::Transmit(t)) => {
                let _ = socket.send_to(&t.contents, t.destination).await;
            }
            Ok(Output::Event(_)) => {}
            _ => break,
        }
    }
}

fn count(seen: &Seen, kind: Option<MediaKind>, len: usize) {
    match kind {
        Some(MediaKind::Video) => {
            seen.video.fetch_add(1, Ordering::Relaxed);
            seen.video_bytes.fetch_add(len as u64, Ordering::Relaxed);
        }
        Some(MediaKind::Audio) => {
            seen.audio.fetch_add(1, Ordering::Relaxed);
        }
        None => {}
    }
}

/// Waits (up to `within`) until `ok` says so; says what it waited for when it didn't happen.
pub(crate) async fn wait_for(within: Duration, what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + within;
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
