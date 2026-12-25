// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The WebSocket fallback: the same messages as over WebRTC, on a WebSocket, for a network that
//! won't carry UDP to the server. TCP never loses anything, so what it does with a network that's
//! too slow is queue, and every queued frame is delay. So only two frames may wait: past that a
//! frame is dropped, the next keyframe is waited for, and the video comes down to fit.
//!
//! The socket itself is whatever the module host gives, through [`WebSocket`].

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::connect::MAX_CLIENT_MESSAGE;
use crate::frames::Au;
use crate::hello::{CODE_BAD_HELLO, CODE_NO_SESSION, Hello, StreamError, clean_hello, stream_err};
use crate::session::Session;
use crate::timing::FrameTrace;
use crate::viewer::{Transport, Viewer, WS_VIDEO, WsQueue};

/// How long a client has to say hello.
pub const WS_HELLO_WAIT: Duration = Duration::from_secs(5);
/// How many binary messages are skipped while waiting for the hello.
pub const WS_BINARY_BEFORE_HELLO: usize = 64;
/// How often the queue's state reaches the rate.
pub const WS_REPORT_EVERY: Duration = Duration::from_millis(250);
/// How long one message may take to send.
pub const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The Host the browser reached the server by. The server sets it on every signed-in request it
/// passes on, and drops any the browser sent under that name.
pub const REACHED_HEADER: &str = "X-Witty-Reached";

/// Text or binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsKind {
    /// A text message.
    Text,
    /// A binary message.
    Binary,
}

/// One message on a WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsMessage {
    /// Text or binary.
    pub kind: WsKind,
    /// What it holds; text is UTF-8.
    pub data: Vec<u8>,
}

/// The receiving half of a WebSocket.
pub trait WsRead: Send + 'static {
    /// The next message, or `None` when the socket has closed or failed.
    fn recv(&mut self) -> impl Future<Output = Option<WsMessage>> + Send;
}

/// The sending half of a WebSocket.
pub trait WsWrite: Send + 'static {
    /// Sends one message.
    fn send(&mut self, m: WsMessage) -> impl Future<Output = io::Result<()>> + Send;
    /// Closes with a reason: a normal close, or a policy violation.
    fn close(&mut self, reason: &str, policy_violation: bool) -> impl Future<Output = ()> + Send;
}

/// A WebSocket the host has accepted. The host checks the page it came from with [`same_origin`]
/// before accepting, and lets no message through that is over [`MAX_CLIENT_MESSAGE`] (it closes
/// the socket instead).
pub trait WebSocket: Send + 'static {
    /// The receiving half.
    type Reader: WsRead;
    /// The sending half.
    type Writer: WsWrite;
    /// Splits it.
    fn split(self) -> (Self::Reader, Self::Writer);
}

/// The page that opened this WebSocket is the server's own, or it isn't a browser (an app sends no
/// Origin). A browser's request always comes through the server, which names the address it was
/// reached by (`reached`, from [`REACHED_HEADER`]); one without that didn't, and is refused. Then the
/// browser's own `Sec-Fetch-Site`, which a page can't set, decides when it's there; otherwise the
/// Origin has to name the address the server was reached by.
pub fn same_origin(origin: &str, reached: &str, sec_fetch_site: &str) -> bool {
    if origin.is_empty() {
        return true;
    }
    if reached.is_empty() {
        return false;
    }
    match sec_fetch_site {
        "same-origin" => return true,
        "cross-site" | "same-site" => return false,
        _ => {}
    }
    // The host part of the origin: after the scheme, up to the path.
    let Some((_, rest)) = origin.split_once("://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    !host.is_empty() && host.eq_ignore_ascii_case(reached)
}

impl Session {
    /// Queues one frame for a WebSocket viewer.
    pub(crate) fn deliver_video_ws(&self, v: &Arc<Viewer>, au: &Au, tr: &mut FrameTrace) {
        let Some(q) = v.queue() else { return };
        if !v.watch {
            return;
        }
        if v.wait_key.load(Ordering::Acquire) && !au.key {
            q.dropped.fetch_add(1, Ordering::Relaxed); // as lost to it as one dropped from the queue
            return;
        }
        let mut msg = Vec::with_capacity(10 + au.data.len());
        msg.push(WS_VIDEO);
        msg.push(u8::from(au.key));
        msg.extend_from_slice(&tr.timing.seq.to_le_bytes());
        msg.extend_from_slice(&self.clock_90k(tr.server_in).to_le_bytes());
        msg.extend_from_slice(&au.data);
        tr.sent = crate::unix_nanos();
        v.send_timing(tr);
        let len = msg.len() as i64;
        if q.push_video(msg, au.key, Instant::now()) {
            v.wait_key.store(false, Ordering::Release);
            v.sent.fetch_add(len, Ordering::Relaxed);
            return;
        }
        // Dropped: what follows can't be decoded without it, so wait for a keyframe, and ask for
        // one sooner than the regular one.
        v.wait_key.store(true, Ordering::Release);
        self.keyframe_asked(&v.codec);
    }

    /// A moment as the WebSocket's video clock has it: 90 kHz from when the game began.
    fn clock_90k(&self, unix_nano: i64) -> u32 {
        let t = if unix_nano == 0 { crate::unix_nanos() } else { unix_nano };
        ((t - self.began_unix).max(0) as u64 * 9 / 100_000) as u32
    }

    /// Serves the stream's WebSocket: the hello comes first, as text, and the stream's description
    /// goes back. `away` is the server's word on where the device is, and `guest` the players of someone
    /// who joined with a code. It returns when the viewer
    /// has gone.
    pub async fn serve_stream<S: WebSocket>(self: &Arc<Self>, ws: S, away: bool, guest: Option<Vec<i32>>, person: i64) {
        let (mut rd, mut wr) = ws.split();
        async fn refuse<W: WsWrite>(wr: &mut W, e: &StreamError) {
            let b = serde_json::to_vec(&serde_json::json!({"type": "error", "code": e.code, "text": e.text})).unwrap_or_default();
            let _ = tokio::time::timeout(Duration::from_secs(1), wr.send(WsMessage { kind: WsKind::Text, data: b })).await;
            wr.close(&e.code, true).await;
        }
        // The hello is the first text message. Binary ones before it are skipped, not refused: a
        // pad state or a keyframe request an app queued while its socket was still opening (slow,
        // from away) used to arrive first, and the stream never started. A few at most, within the
        // same five seconds.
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
            refuse(&mut wr, &stream_err(400, CODE_BAD_HELLO, "the first message must be the hello, as text")).await;
            return;
        };
        let hello: Hello = match serde_json::from_slice(&data) {
            Ok(h) if matches!(&h, Hello { kind, .. } if kind.is_empty() || kind == "hello") => h,
            _ => {
                refuse(&mut wr, &stream_err(400, CODE_BAD_HELLO, "the hello couldn't be read")).await;
                return;
            }
        };
        let hello = match clean_hello(hello) {
            Ok(mut h) => {
                h.person = person;
                if let Some(seats) = guest {
                    h.guest_of(seats);
                }
                h
            }
            Err(e) => {
                refuse(&mut wr, &e).await;
                return;
            }
        };
        if self.is_done() {
            refuse(&mut wr, &stream_err(404, CODE_NO_SESSION, "this game has ended")).await;
            return;
        }
        let q = Arc::new(WsQueue::default());
        let (mut codec, mut audio_ws) = (String::new(), String::new());
        if hello.watching() {
            // H.264 when this server can encode it and the device didn't put JPEG first.
            codec = "jpeg".into();
            if !self.chain("h264").is_empty() && (hello.video.is_empty() || hello.prefers("h264", "jpeg") == "h264") {
                codec = "h264".into();
            }
            // Opus unless the device can't take it, or this FFmpeg can't make it.
            audio_ws = "pcm".into();
            if (self.cfg.have_encoder)("libopus") && (hello.audio.is_empty() || hello.audio[0] == "opus") {
                audio_ws = "opus".into();
            }
        }
        let v = Viewer::new(self, hello, codec, Transport::Ws { q: q.clone() }, audio_ws);
        if v.watch {
            v.wait_key.store(true, Ordering::Release);
        }
        self.start_connection(&v, away);
        // The description goes first, then anything a hello was refused.
        let desc = serde_json::to_vec(&self.stream_info(&v)).unwrap_or_default();
        let early = v.take_early();
        q.push_ctrl(WsKind::Text, desc);
        for e in early {
            q.push_ctrl(WsKind::Text, e);
        }
        let writer = {
            let (s, v, q) = (self.clone(), v.clone(), q.clone());
            tokio::spawn(async move { s.write_stream(wr, v, q).await })
        };
        self.attach(&v);
        let mut done = self.done.subscribe();
        loop {
            let m = tokio::select! {
                m = rd.recv() => m,
                _ = done.wait_for(|d| *d) => None,
                _ = q_closed(&q) => None,
            };
            let Some(m) = m else { break };
            if m.data.len() > MAX_CLIENT_MESSAGE {
                break; // the read limit: the connection ends
            }
            match m.kind {
                WsKind::Text => self.client_text(&v, &m.data),
                WsKind::Binary => {
                    let mut out = None;
                    if v.timing_message(&m.data, &mut |b| out = Some(b)) {
                        if let Some(b) = out {
                            q.push_ctrl(WsKind::Binary, b);
                        }
                    } else {
                        self.input_from(Some(&v), &m.data);
                    }
                }
            }
        }
        v.close();
        let _ = writer.await;
    }

    /// Sends what's queued, sound and events first, and says how long frames are waiting. A
    /// connection that can't take a message in five seconds has gone.
    async fn write_stream<W: WsWrite>(self: Arc<Self>, mut wr: W, v: Arc<Viewer>, q: Arc<WsQueue>) {
        let mut tick = tokio::time::interval(WS_REPORT_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        let mut worst = Duration::ZERO;
        let (mut dropped0, mut sent0) = (0i64, 0i64);
        loop {
            let Some((m, frame_at)) = q.next() else {
                if q.is_closed() {
                    wr.close(&q.reason(), false).await;
                    return;
                }
                tokio::select! {
                    _ = q.wake.notified() => {}
                    _ = tick.tick() => self.report_queue(&v, &q, &mut worst, &mut dropped0, &mut sent0),
                }
                continue;
            };
            match tokio::time::timeout(WS_WRITE_TIMEOUT, wr.send(m)).await {
                Ok(Ok(())) => {}
                _ => {
                    q.close("");
                    v.close();
                    return;
                }
            }
            if let Some(at) = frame_at {
                let waited = at.elapsed();
                q.delay.store(waited.as_nanos() as i64, Ordering::Relaxed);
                q.sent.fetch_add(1, Ordering::Relaxed);
                worst = worst.max(waited);
            }
            if tick.tick().now_or_never_ready() {
                self.report_queue(&v, &q, &mut worst, &mut dropped0, &mut sent0);
            }
        }
    }

    /// Passes how the queue has been doing to the rate, as a WebRTC report would.
    pub(crate) fn report_queue(&self, v: &Arc<Viewer>, q: &WsQueue, worst: &mut Duration, dropped0: &mut i64, sent0: &mut i64) {
        if !v.watch || v.codec != "h264" {
            return;
        }
        let (d, n) = (q.dropped.load(Ordering::Relaxed), q.sent.load(Ordering::Relaxed));
        let all = (d - *dropped0) + (n - *sent0);
        let lost = if all > 0 { (d - *dropped0) as f64 / all as f64 } else { 0.0 };
        (*dropped0, *sent0) = (d, n);
        // How late frames are: the worst of what waited here and what the client saw arrive late,
        // which includes every queue on the way that this side can't see. Over TCP that's nearly all
        // of it: the system's buffers take a second of video before a write here ever waits. The
        // client's word stands until it says something else, or for a second: it reports twice a
        // second, and this looks four times.
        let at = v.client_delay_at.load(Ordering::Relaxed);
        let said = if at != 0 && Duration::from_nanos((crate::unix_nanos() - at).max(0) as u64) < Duration::from_secs(1) {
            Duration::from_nanos(v.client_delay.load(Ordering::Relaxed).max(0) as u64)
        } else {
            Duration::ZERO
        };
        self.note_ws_delay(v, (*worst).max(said), lost);
        *worst = Duration::ZERO;
    }
}

/// Resolves when a queue has been closed.
async fn q_closed(q: &WsQueue) {
    loop {
        if q.is_closed() {
            return;
        }
        q.wake.notified().await;
        if q.is_closed() {
            return;
        }
        // Woken for something queued, not for the end: this isn't the writer, so pass the wake on.
        tokio::task::yield_now().await;
    }
}

/// `Future::now_or_never` for the interval's next tick, without a dependency.
trait NowOrNever {
    fn now_or_never_ready(self) -> bool;
}

impl<F: Future> NowOrNever for F {
    fn now_or_never_ready(self) -> bool {
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = std::pin::pin!(self);
        f.as_mut().poll(&mut cx).is_ready()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of the server's own, or no page at all (an app), is let in; anything else isn't.
    #[test]
    fn same_origin_lets_in_the_servers_own_pages() {
        assert!(same_origin("", "", ""), "an app sends no origin");
        assert!(
            !same_origin("https://x.example", "", ""),
            "a browser's request without the reached address didn't come through the server"
        );
        assert!(same_origin("https://x.example", "x.example", "same-origin"));
        assert!(!same_origin("https://x.example", "x.example", "cross-site"));
        assert!(!same_origin("https://x.example", "x.example", "same-site"));
        assert!(same_origin("https://X.example:8443", "x.example:8443", ""));
        assert!(!same_origin("https://evil.example", "x.example", ""));
        assert!(!same_origin("not a url", "x.example", ""));
    }
}
