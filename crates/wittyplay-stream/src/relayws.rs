// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A relayed game over a WebSocket, for a device with no WebRTC or a network that won't carry UDP to
//! the server. The messages are those of a core's game over a WebSocket (`wsv2`): the hello first, the
//! stream's description back, then frames of H.264 and packets of Opus, with the input coming the
//! other way. The emulator's own FFmpeg sent the picture as RTP, so its frames are put together again
//! here; nothing is encoded.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::connect::MAX_CLIENT_MESSAGE;
use crate::hello::{CODE_BAD_HELLO, CODE_NO_CODEC, CODE_NO_SESSION, Hello, StreamError, clean_hello, stream_err};
use crate::relay::{Relay, RelayViewer};
use crate::timing::{TIMING_PING, TIMING_PONG};
use crate::viewer::{WS_OPUS, WS_VIDEO, WsQueue};
use crate::wsv2::{WS_BINARY_BEFORE_HELLO, WS_HELLO_WAIT, WS_WRITE_TIMEOUT, WebSocket, WsKind, WsMessage, WsRead, WsWrite};

/// The largest frame put together: a host takes a message of a megabyte at most.
const MAX_FRAME: usize = 1000 << 10;
/// How often the queue's state is told to the bitrate, as often as a browser reports over WebRTC.
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// Frames later than this are a network that can't carry the bitrate, which counts as a loss.
const LATE: Duration = Duration::from_millis(400);
/// The loss a late network counts as: above what the ladder comes down for.
const LATE_LOSS: f64 = 0.2;

/// A whole frame of H.264 in Annex B.
pub(crate) struct Whole {
    /// It can be decoded with nothing before it.
    pub key: bool,
    /// The frame.
    pub data: Vec<u8>,
}

/// Puts frames of H.264 together from their RTP packets (RFC 6184: single units, STAP-A and FU-A, which
/// is what FFmpeg sends). A frame with a packet missing is dropped whole.
#[derive(Default)]
pub(crate) struct Frames {
    data: Vec<u8>,
    key: bool,
    broken: bool,
    in_unit: bool,
    time: Option<u32>,
    seq: Option<u16>,
}

impl Frames {
    fn start(&mut self, time: u32) {
        self.data.clear();
        self.key = false;
        self.broken = false;
        self.in_unit = false;
        self.time = Some(time);
    }

    fn begin_unit(&mut self, header: u8) {
        // 5 is a picture that stands alone; 7 is what a decoder needs to start.
        self.key |= header & 0x1f == 5;
        self.data.extend_from_slice(&[0, 0, 0, 1, header]);
    }

    fn unit(&mut self, unit: &[u8]) {
        if let Some((&header, rest)) = unit.split_first() {
            self.begin_unit(header);
            self.data.extend_from_slice(rest);
        }
    }

    /// Takes one packet, and gives the frame it finishes.
    pub fn push(&mut self, seq: u16, time: u32, marker: bool, p: &[u8]) -> Option<Whole> {
        let gap = self.seq.is_some_and(|last| last.wrapping_add(1) != seq);
        self.seq = Some(seq);
        if self.time != Some(time) {
            self.start(time);
        }
        self.broken |= gap;
        match p.first().map(|b| b & 0x1f) {
            Some(1..=23) => self.unit(p),
            Some(24) => {
                let mut rest = &p[1..];
                while let [a, b, more @ ..] = rest {
                    let n = usize::from(u16::from_be_bytes([*a, *b]));
                    let Some(unit) = more.get(..n) else {
                        self.broken = true;
                        break;
                    };
                    self.unit(unit);
                    rest = &more[n..];
                }
            }
            Some(28) if p.len() > 2 => {
                if p[1] & 0x80 != 0 {
                    self.begin_unit(p[0] & 0xe0 | p[1] & 0x1f);
                    self.in_unit = true;
                } else if !self.in_unit {
                    self.broken = true;
                }
                self.data.extend_from_slice(&p[2..]);
                if p[1] & 0x40 != 0 {
                    self.in_unit = false;
                }
            }
            _ => self.broken = true,
        }
        if self.data.len() > MAX_FRAME {
            self.broken = true;
            self.data.clear();
        }
        if !marker {
            return None;
        }
        self.time = None;
        let data = std::mem::take(&mut self.data);
        (!self.broken && !data.is_empty()).then_some(Whole { key: self.key, data })
    }
}

/// A viewer's side of its WebSocket.
pub(crate) struct WsSide {
    pub q: Arc<WsQueue>,
    watch: bool,
    sound: bool,
    wait_key: AtomicBool,
    /// How late the device says frames arrive, in milliseconds.
    late_ms: AtomicI64,
}

impl WsSide {
    /// One packet of Opus.
    pub fn sound(&self, clock: Duration, packet: &[u8]) {
        if !self.sound || packet.is_empty() {
            return;
        }
        let mut b = Vec::with_capacity(5 + packet.len());
        b.push(WS_OPUS);
        b.extend_from_slice(&((clock.as_micros() * 48 / 1000) as u32).to_le_bytes());
        b.extend_from_slice(packet);
        if !self.q.push_ctrl(WsKind::Binary, b) {
            self.q.close(""); // it can't keep up even with the sound
        }
    }

    /// One frame. After one that had to be dropped, nothing goes until the next that stands alone.
    pub fn picture(&self, clock: Duration, number: u32, f: &Whole) {
        if !self.watch {
            return;
        }
        if self.wait_key.load(Ordering::Acquire) && !f.key {
            self.q.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut b = Vec::with_capacity(10 + f.data.len());
        b.push(WS_VIDEO);
        b.push(u8::from(f.key));
        b.extend_from_slice(&number.to_le_bytes());
        b.extend_from_slice(&((clock.as_micros() * 90 / 1000) as u32).to_le_bytes());
        b.extend_from_slice(&f.data);
        let sent = self.q.push_video(b, f.key, Instant::now());
        self.wait_key.store(!sent, Ordering::Release);
    }
}

/// What a device says as text while it plays. What only a core's game has is left alone.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Said {
    r#type: String,
    #[serde(rename = "delayMs")]
    delay_ms: Option<f64>,
}

async fn refuse<W: WsWrite>(wr: &mut W, e: &StreamError) {
    let b = serde_json::json!({"type": "error", "code": e.code, "text": e.text}).to_string().into_bytes();
    let _ = tokio::time::timeout(Duration::from_secs(1), wr.send(WsMessage { kind: WsKind::Text, data: b })).await;
    wr.close(&e.code, true).await;
}

/// The hello: the first text, within a few seconds. Input an app queued while its socket opened is skipped.
async fn first_hello<R: WsRead>(rd: &mut R) -> Result<Hello, StreamError> {
    let first = tokio::time::timeout(WS_HELLO_WAIT, async {
        let mut skipped = 0;
        loop {
            match rd.recv().await {
                Some(m) if m.kind == WsKind::Binary && skipped < WS_BINARY_BEFORE_HELLO => skipped += 1,
                other => return other,
            }
        }
    })
    .await;
    let Some(WsMessage { kind: WsKind::Text, data }) = first.ok().flatten() else {
        return Err(stream_err(400, CODE_BAD_HELLO, "the first message must be the hello, as text"));
    };
    match serde_json::from_slice::<Hello>(&data) {
        Ok(h) if h.kind.is_empty() || h.kind == "hello" => clean_hello(h),
        _ => Err(stream_err(400, CODE_BAD_HELLO, "the hello couldn't be read")),
    }
}

impl Relay {
    /// Serves one device over a WebSocket until it goes or the game ends. The picture is H.264 and the
    /// sound Opus, as that is what the emulator's FFmpeg sends: a device that takes neither is told so.
    pub async fn serve_stream<S: WebSocket>(self: &Arc<Self>, ws: S) {
        let (mut rd, mut wr) = ws.split();
        let hello = match first_hello(&mut rd).await {
            Ok(h) if h.watching() && !h.video.is_empty() && !h.video.iter().any(|v| v == "h264") => {
                refuse(&mut wr, &stream_err(415, CODE_NO_CODEC, "this game's picture is H.264, which this device doesn't take")).await;
                return;
            }
            Ok(h) => h,
            Err(e) => {
                refuse(&mut wr, &e).await;
                return;
            }
        };
        if self.is_done() {
            refuse(&mut wr, &stream_err(404, CODE_NO_SESSION, "this game has ended")).await;
            return;
        }
        let watch = hello.watching();
        let sound = watch && (hello.audio.is_empty() || hello.audio.iter().any(|a| a == "opus"));
        let q = Arc::new(WsQueue::default());
        let side =
            WsSide { q: q.clone(), watch, sound, wait_key: AtomicBool::new(true), late_ms: AtomicI64::new(0) };
        let v = self.new_viewer(Some(side));
        let mut info = self.stream_info(&v, watch);
        info.transport = "websocket".into();
        if !sound {
            info.audio.clear();
            info.rate = 0;
        }
        q.push_ctrl(WsKind::Text, serde_json::to_vec(&info).unwrap_or_default());
        self.attach(&v);
        let writer = tokio::spawn(write(self.clone(), v.clone(), q.clone(), wr));
        let mut closed = v.closed_signal();
        loop {
            let m = tokio::select! {
                m = rd.recv() => m,
                _ = closed.wait_for(|c| *c) => None,
            };
            let Some(m) = m.filter(|m| m.data.len() <= MAX_CLIENT_MESSAGE) else { break };
            match m.kind {
                WsKind::Text => {
                    let said: Said = serde_json::from_slice(&m.data).unwrap_or_default();
                    if said.r#type == "report"
                        && let (Some(d), Some(side)) = (said.delay_ms, &v.ws)
                    {
                        side.late_ms.store(d.clamp(0.0, 10_000.0) as i64, Ordering::Relaxed);
                    }
                }
                WsKind::Binary if m.data.first() == Some(&TIMING_PING) && m.data.len() == 9 => {
                    let mut b = Vec::with_capacity(17);
                    b.push(TIMING_PONG);
                    b.extend_from_slice(&m.data[1..]);
                    b.extend_from_slice(&crate::unix_nanos().to_le_bytes());
                    q.push_ctrl(WsKind::Binary, b);
                }
                WsKind::Binary => self.input(&m.data),
            }
        }
        self.drop_viewer(&v);
        let _ = writer.await;
    }
}

/// Sends what is queued, the sound and the module's words first, and once a second tells the bitrate how
/// the connection is doing.
async fn write<W: WsWrite>(r: Arc<Relay>, v: Arc<RelayViewer>, q: Arc<WsQueue>, mut wr: W) {
    let mut tick = tokio::time::interval(REPORT_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut worst, mut dropped0, mut sent0) = (Duration::ZERO, 0i64, 0i64);
    let mut last = Instant::now();
    loop {
        if last.elapsed() >= REPORT_EVERY {
            last = Instant::now();
            let (d, n) = (q.dropped.load(Ordering::Relaxed), q.sent.load(Ordering::Relaxed));
            let all = (d - dropped0) + (n - sent0);
            let lost = if all > 0 { (d - dropped0) as f64 / all as f64 } else { 0.0 };
            (dropped0, sent0) = (d, n);
            let said = v.ws.as_ref().map_or(0, |s| s.late_ms.load(Ordering::Relaxed));
            let late = worst.max(Duration::from_millis(said.max(0) as u64)) > LATE;
            worst = Duration::ZERO;
            if all > 0 {
                r.report_loss(if late { lost.max(LATE_LOSS) } else { lost });
            }
        }
        let Some((m, frame_at)) = q.next() else {
            if q.is_closed() {
                wr.close(&q.reason(), false).await;
                return;
            }
            tokio::select! {
                _ = q.wake.notified() => {}
                _ = tick.tick() => {}
            }
            continue;
        };
        if !matches!(tokio::time::timeout(WS_WRITE_TIMEOUT, wr.send(m)).await, Ok(Ok(()))) {
            q.close("");
            r.drop_viewer(&v);
            return;
        }
        if let Some(at) = frame_at {
            q.sent.fetch_add(1, Ordering::Relaxed);
            worst = worst.max(at.elapsed());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Single units, units sent together and a unit in pieces come out as one frame, each unit with its mark.
    #[test]
    fn frames_are_put_together() {
        let mut f = Frames::default();
        assert!(f.push(10, 5, false, &[24, 0, 2, 0x67, 1, 0, 2, 0x68, 2]).is_none());
        assert!(f.push(11, 5, false, &[0x7c, 0x85, 3, 4]).is_none());
        assert!(f.push(12, 5, false, &[0x7c, 0x05, 5]).is_none());
        let w = f.push(13, 5, true, &[0x7c, 0x45, 6]).expect("a frame");
        assert!(w.key);
        assert_eq!(w.data, [0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 3, 4, 5, 6]);
        let w = f.push(14, 6, true, &[0x41, 9]).expect("the next");
        assert!(!w.key && w.data == [0, 0, 0, 1, 0x41, 9]);
    }

    /// A frame with a packet missing is dropped, and the one after it isn't.
    #[test]
    fn a_frame_with_a_hole_is_dropped() {
        let mut f = Frames::default();
        assert!(f.push(1, 5, false, &[0x7c, 0x85, 3]).is_none());
        assert!(f.push(3, 5, true, &[0x7c, 0x45, 6]).is_none(), "one was lost");
        assert!(f.push(4, 6, true, &[0x41, 9]).is_some());
        assert!(f.push(5, 7, true, &[24, 0, 9, 1]).is_none(), "a length past the packet");
        assert!(f.push(6, 8, true, &[]).is_none(), "nothing in it");
    }

    /// After a frame that couldn't wait, nothing goes until one that stands alone.
    #[test]
    fn a_slow_connection_starts_again_at_a_whole_picture() {
        let q = Arc::new(WsQueue::default());
        let s = WsSide { q: q.clone(), watch: true, sound: true, wait_key: AtomicBool::new(true), late_ms: AtomicI64::new(0) };
        let at = Duration::from_secs(1);
        let (key, other) = (Whole { key: true, data: vec![1] }, Whole { key: false, data: vec![2] });
        s.picture(at, 1, &other);
        assert!(q.next().is_none(), "a picture nothing can start from was sent");
        s.picture(at, 2, &key);
        s.picture(at, 3, &other);
        s.picture(at, 4, &other);
        assert!(s.wait_key.load(Ordering::Relaxed), "a third had to go");
        let (m, _) = q.next().unwrap();
        assert_eq!(m.data[..2], [WS_VIDEO, 1]);
        assert_eq!(m.data[6..10], 90_000u32.to_le_bytes());
        s.sound(at, &[7, 7]);
        let (m, frame) = q.next().unwrap();
        assert!(frame.is_none() && m.data[0] == WS_OPUS && m.data[1..5] == 48_000u32.to_le_bytes(), "sound goes first");
    }
}
