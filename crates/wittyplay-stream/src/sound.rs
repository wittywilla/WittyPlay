// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The sound of a standalone emulator whose picture doesn't come through here: one shown through its own desktop.
//! [`Sound`] is a [`crate::relay::Relay`]'s sound without the rest: a port the container's FFmpeg sends RTP to, and
//! each packet handed on as the message a WebSocket player of a core's game gets.
//!
//! Nothing is encoded for nobody: the container is asked for sound when the first listener comes and told to stop when
//! the last one goes. While someone listens and nothing arrives it is asked again, as an input agent that lost its
//! connection stops the sound too.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use wittyplay_ipc::{RTP_OPUS, RTP_PCM, SOUND_RATE, SoundAs};

use crate::error::Error;
use crate::relay::{Source, parse_rtp, private_or_loopback};
use crate::viewer::{WS_OPUS, WS_PCM};

/// How many packets of 10 milliseconds wait for a listener that is slow; past that the oldest are lost, as late sound
/// is worth nothing in a game.
const WAITING: usize = 16;
/// How long nothing may arrive before the container is asked again.
const AGAIN: Duration = Duration::from_secs(1);

/// How many listen, by what they can play.
#[derive(Debug, Clone, Copy, Default)]
struct Listeners {
    opus: usize,
    pcm: usize,
}

impl Listeners {
    /// What suits everyone listening: anyone can play plain samples, and not everyone can decode Opus.
    fn wants(self) -> SoundAs {
        match self {
            Listeners { pcm: 1.., .. } => SoundAs::Pcm,
            Listeners { opus: 1.., .. } => SoundAs::Opus,
            _ => SoundAs::Off,
        }
    }
}

/// One emulator's sound. Dropping it closes the port, and ends every listener.
pub struct Sound {
    port: u16,
    source: Arc<Source>,
    out: broadcast::Sender<Arc<[u8]>>,
    listeners: Arc<watch::Sender<Listeners>>,
    tasks: [JoinHandle<()>; 2],
}

impl Sound {
    /// Opens the port on `bind`, which must be loopback or a private address. `ask` tells the container what to send.
    pub async fn open(bind: IpAddr, ask: impl Fn(SoundAs) + Send + Sync + 'static) -> Result<Sound, Error> {
        if !private_or_loopback(bind) {
            return Err(Error::msg("an emulator's sound only arrives on loopback or a private address"));
        }
        let sock = UdpSocket::bind(SocketAddr::new(bind, 0)).await?;
        let port = sock.local_addr()?.port();
        let source = Arc::new(Source::new(Some(bind)));
        let out = broadcast::channel(WAITING).0;
        let listeners = Arc::new(watch::channel(Listeners::default()).0);
        let heard = Arc::new(AtomicBool::new(false));
        let tasks = [
            tokio::spawn(take(sock, source.clone(), out.clone(), heard.clone())),
            tokio::spawn(keep_asking(listeners.subscribe(), heard, ask)),
        ];
        Ok(Sound { port, source, out, listeners, tasks })
    }

    /// Where the container sends its RTP.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Sets the one address sound is taken from: the container's, once it has started.
    pub fn allow_from(&self, a: IpAddr) {
        self.source.allow(a);
    }

    /// Listens until what this answers is dropped. `pcm` is for a page that can't decode Opus.
    pub fn listen(&self, pcm: bool) -> Listener {
        let l = Listener { rx: self.out.subscribe(), listeners: self.listeners.clone(), pcm };
        l.count(|n| *n += 1);
        l
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Someone listening.
pub struct Listener {
    rx: broadcast::Receiver<Arc<[u8]>>,
    listeners: Arc<watch::Sender<Listeners>>,
    pcm: bool,
}

impl Listener {
    fn count(&self, f: impl FnOnce(&mut usize)) {
        self.listeners.send_modify(|l| f(if self.pcm { &mut l.pcm } else { &mut l.opus }));
    }

    /// The next message for the page. It never comes when there is no sound.
    pub async fn next(&mut self) -> Arc<[u8]> {
        loop {
            match self.rx.recv().await {
                Ok(m) => return m,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.count(|n| *n = n.saturating_sub(1));
    }
}

/// One RTP packet as a page takes it: Opus with its timestamp, or samples with their rate.
fn message(p: &[u8]) -> Option<Arc<[u8]>> {
    let (kind, _, time, _, payload) = parse_rtp(p)?;
    if payload.is_empty() {
        return None;
    }
    let mut m = Vec::with_capacity(5 + payload.len());
    match kind {
        RTP_OPUS => {
            m.push(WS_OPUS);
            m.extend_from_slice(&time.to_le_bytes());
            m.extend_from_slice(payload);
        }
        RTP_PCM => {
            m.push(WS_PCM);
            m.extend_from_slice(&SOUND_RATE.to_le_bytes());
            // RTP has a sample's high byte first, and a page takes the low one first.
            for [high, low] in payload.as_chunks().0 {
                m.extend_from_slice(&[*low, *high]);
            }
        }
        _ => return None,
    }
    Some(m.into())
}

async fn take(sock: UdpSocket, source: Arc<Source>, out: broadcast::Sender<Arc<[u8]>>, heard: Arc<AtomicBool>) {
    let mut buf = vec![0u8; 1500];
    while let Ok((n, from)) = sock.recv_from(&mut buf).await {
        if !source.may_send(from.ip()) {
            continue;
        }
        if let Some(m) = message(&buf[..n]) {
            heard.store(true, Ordering::Relaxed);
            let _ = out.send(m);
        }
    }
}

async fn keep_asking(mut listeners: watch::Receiver<Listeners>, heard: Arc<AtomicBool>, ask: impl Fn(SoundAs)) {
    let mut asked = SoundAs::Off;
    loop {
        let want = listeners.borrow_and_update().wants();
        let quiet = !heard.swap(false, Ordering::Relaxed);
        if want != asked || (want != SoundAs::Off && quiet) {
            ask(want);
            asked = want;
        }
        let changed = if want == SoundAs::Off {
            listeners.changed().await
        } else {
            tokio::select! {
                c = listeners.changed() => c,
                () = tokio::time::sleep(AGAIN) => Ok(()),
            }
        };
        if changed.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::sync::mpsc;

    fn rtp(kind: u8, time: u32, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x80, kind, 0, 1];
        p.extend_from_slice(&time.to_be_bytes());
        p.extend_from_slice(&[0, 0, 0, 9]);
        p.extend_from_slice(payload);
        p
    }

    async fn soon<T>(what: &str, f: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(10), f).await.unwrap_or_else(|_| panic!("{what} never came"))
    }

    async fn sound() -> (Sound, mpsc::UnboundedReceiver<SoundAs>, UdpSocket) {
        let (tx, asked) = mpsc::unbounded_channel();
        let ask = move |want| {
            let _ = tx.send(want);
        };
        let s = Sound::open(Ipv4Addr::LOCALHOST.into(), ask).await.unwrap();
        let container = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        container.connect(("127.0.0.1", s.port())).await.unwrap();
        (s, asked, container)
    }

    /// Sound is asked for when the first listener comes, in a form all of them can play, and stopped with the last.
    #[tokio::test]
    async fn sound_is_asked_for_only_while_someone_listens() {
        let (s, mut asked, container) = sound().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(asked.try_recv().is_err(), "nothing is asked for with nobody there");

        let mut one = s.listen(false);
        assert_eq!(soon("being asked", asked.recv()).await, Some(SoundAs::Opus));
        container.send(&rtp(RTP_OPUS, 480, b"packet")).await.unwrap();
        assert_eq!(&*soon("a packet", one.next()).await, b"\x12\xe0\x01\0\0packet");

        let two = s.listen(true);
        while soon("samples being asked for", asked.recv()).await != Some(SoundAs::Pcm) {}
        container.send(&rtp(RTP_PCM, 0, &[0x12, 0x34, 0xff, 0xfe])).await.unwrap();
        assert_eq!(&*soon("samples", one.next()).await, &[3, 0x80, 0xbb, 0, 0, 0x34, 0x12, 0xfe, 0xff]);

        drop(two);
        while soon("Opus being asked for", asked.recv()).await != Some(SoundAs::Opus) {}
        drop(one);
        while soon("being told to stop", asked.recv()).await != Some(SoundAs::Off) {}
        tokio::time::sleep(AGAIN + Duration::from_millis(200)).await;
        assert!(asked.try_recv().is_err(), "nothing more is asked for");
    }

    /// While nothing arrives the container is asked again, and not while it does.
    #[tokio::test]
    async fn a_container_that_went_quiet_is_asked_again() {
        let (s, mut asked, container) = sound().await;
        let _one = s.listen(false);
        for _ in 0..2 {
            assert_eq!(soon("being asked", asked.recv()).await, Some(SoundAs::Opus));
        }
        for _ in 0..30 {
            container.send(&rtp(RTP_OPUS, 0, b"x")).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(asked.try_recv().is_err(), "it was asked again while it sent");
    }

    /// Only the container may send, only what it was asked for is passed on, and only a private address takes it.
    #[tokio::test]
    async fn only_the_containers_sound_is_passed_on() {
        let (s, _asked, container) = sound().await;
        let mut one = s.listen(false);
        s.allow_from("127.0.0.9".parse().unwrap());
        container.send(&rtp(RTP_OPUS, 0, b"someone else")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.allow_from(Ipv4Addr::LOCALHOST.into());
        for p in [b"not rtp".to_vec(), rtp(102, 0, b"a picture"), rtp(RTP_OPUS, 0, b""), rtp(RTP_OPUS, 0, b"sound")] {
            container.send(&p).await.unwrap();
        }
        assert_eq!(&*soon("the sound", one.next()).await, b"\x12\0\0\0\0sound");
        assert!(Sound::open("203.0.113.1".parse().unwrap(), |_| ()).await.is_err(), "a public address");
    }
}
