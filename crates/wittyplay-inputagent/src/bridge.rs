// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The bridge is for the sandbox without Docker (the local one), which has no network: only a
//! loopback of its own that nothing outside can reach. One Unix socket in a folder both sides can
//! see carries everything instead. The agent, inside, connects to it, says the session's secret,
//! and then:
//!
//! - sends up what the sandbox's encoder sent to its loopback, a packet at a time: a kind byte
//!   (`v` or `a`), the packet's length as two bytes, high first, then the RTP packet;
//! - reads down the same frames [`crate::serve`] reads from TCP: a length byte and a message.
//!
//! The emulator can reach that socket too. Without the secret, which it's never given, it gets
//! nothing; and what the secret unlocks is only what it could do anyway, since the picture is its
//! own.
//!
//! Unix sockets only: the sandboxes this serves run on Linux.

/// A video packet.
pub const KIND_VIDEO: u8 = b'v';
/// An audio packet.
pub const KIND_AUDIO: u8 = b'a';

/// The largest RTP packet carried. The encoder is told to keep them to 1200 bytes.
pub const MAX_PACKET: usize = 1500;

#[cfg(unix)]
pub use unix::{Host, bridge};

#[cfg(unix)]
mod unix {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{UdpSocket, UnixListener, UnixStream};
    use tokio::sync::Mutex;
    use tokio_util::sync::CancellationToken;

    use super::{KIND_AUDIO, KIND_VIDEO, MAX_PACKET};
    use crate::agent::{Agent, Error, MAX_FRAME};
    use crate::serve::{frames, read_secret};

    type OnPacket = Arc<dyn Fn(u8, &[u8]) + Send + Sync>;

    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

    struct Conn {
        id: u64,
        write: tokio::net::unix::OwnedWriteHalf,
        end: CancellationToken,
    }

    /// WittyPlay's end of the bridge.
    pub struct Host {
        secret: String,
        on_packet: OnPacket,
        conn: Arc<Mutex<Option<Conn>>>,
        stop: CancellationToken,
    }

    impl Host {
        /// A host that says nothing to anyone without `secret` (32 characters or more), and hands
        /// each RTP packet to `on_packet`. The slice is only good until it returns.
        pub fn new(secret: impl Into<String>, on_packet: impl Fn(u8, &[u8]) + Send + Sync + 'static) -> Host {
            Host { secret: secret.into(), on_packet: Arc::new(on_packet), conn: Arc::new(Mutex::new(None)), stop: CancellationToken::new() }
        }

        /// Starts the host's end on a Unix socket at `path`, which must not exist yet. Needs a
        /// tokio runtime.
        pub fn listen(&self, path: &Path) -> Result<(), Error> {
            if self.secret.len() < 32 {
                return Err(Error::Message("the bridge needs a secret of 32 characters or more".into()));
            }
            let l = UnixListener::bind(path)?;
            let (secret, on_packet, conn, stop) = (self.secret.clone(), self.on_packet.clone(), self.conn.clone(), self.stop.clone());
            tokio::spawn(async move {
                loop {
                    let c = tokio::select! {
                        () = stop.cancelled() => return,
                        r = l.accept() => match r { Ok((c, _)) => c, Err(_) => return },
                    };
                    tokio::spawn(serve_host(c, secret.clone(), on_packet.clone(), conn.clone(), stop.clone()));
                }
            });
            Ok(())
        }

        /// Passes one input message down. Input that can't be sent is dropped.
        pub async fn send(&self, p: &[u8]) {
            if p.is_empty() || p.len() > MAX_FRAME {
                return;
            }
            let mut g = self.conn.lock().await;
            let Some(c) = g.as_mut() else { return };
            let mut frame = Vec::with_capacity(p.len() + 1);
            frame.push(p.len() as u8);
            frame.extend_from_slice(p);
            let ok = matches!(tokio::time::timeout(Duration::from_millis(100), c.write.write_all(&frame)).await, Ok(Ok(())));
            if !ok && let Some(c) = g.take() {
                c.end.cancel();
            }
        }

        /// Ends the bridge.
        pub async fn close(&self) {
            self.stop.cancel();
            if let Some(c) = self.conn.lock().await.take() {
                c.end.cancel();
            }
        }
    }

    async fn serve_host(c: UnixStream, secret: String, on_packet: OnPacket, slot: Arc<Mutex<Option<Conn>>>, stop: CancellationToken) {
        let (read, write) = c.into_split();
        let mut r = BufReader::with_capacity(4096, read);
        if !read_secret(&mut r, &secret).await {
            return;
        }
        let end = stop.child_token();
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut g = slot.lock().await;
            if let Some(old) = g.take() {
                old.end.cancel(); // the agent started again: the newest one is the one to talk to
            }
            *g = Some(Conn { id, write, end: end.clone() });
        }
        let mut head = [0u8; 3];
        let mut buf = [0u8; MAX_PACKET];
        loop {
            let ok = tokio::select! {
                () = end.cancelled() => false,
                r = r.read_exact(&mut head) => r.is_ok(),
            };
            if !ok {
                break;
            }
            let n = usize::from(u16::from_be_bytes([head[1], head[2]]));
            if n == 0 || n > MAX_PACKET || (head[0] != KIND_VIDEO && head[0] != KIND_AUDIO) {
                break;
            }
            let ok = tokio::select! {
                () = end.cancelled() => false,
                r = r.read_exact(&mut buf[..n]) => r.is_ok(),
            };
            if !ok {
                break;
            }
            on_packet(head[0], &buf[..n]);
        }
        let mut g = slot.lock().await;
        // an older connection's end must not clear a newer one
        if g.as_ref().is_some_and(|c| c.id == id) {
            *g = None;
        }
    }

    /// The agent's end: connects to the socket at `path`, sends up what arrives on the two UDP
    /// ports of its own loopback, and applies the input that comes down. Returns when the
    /// connection ends or `stop` is cancelled.
    pub async fn bridge(
        stop: &CancellationToken,
        path: &Path,
        secret: &str,
        video_port: u16,
        audio_port: u16,
        mut agent: Agent,
    ) -> Result<(), Error> {
        let c = match tokio::time::timeout(Duration::from_secs(5), UnixStream::connect(path)).await {
            Ok(r) => r?,
            Err(_) => return Err(Error::Message("timed out connecting to the host".into())),
        };
        let (read, mut write) = c.into_split();
        write.write_all(format!("{secret}\n").as_bytes()).await?;
        let stop = stop.child_token();
        let write = Arc::new(Mutex::new(write));
        for (kind, port) in [(KIND_VIDEO, video_port), (KIND_AUDIO, audio_port)] {
            let u = UdpSocket::bind(("127.0.0.1", port)).await?;
            let (write, stop) = (write.clone(), stop.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 3 + MAX_PACKET];
                loop {
                    let n = tokio::select! {
                        () = stop.cancelled() => return,
                        n = u.recv(&mut buf[3..]) => match n { Ok(n) => n, Err(_) => break },
                    };
                    buf[0] = kind;
                    buf[1..3].copy_from_slice(&(n as u16).to_be_bytes());
                    let mut w = write.lock().await;
                    let ok = matches!(tokio::time::timeout(Duration::from_secs(1), w.write_all(&buf[..3 + n])).await, Ok(Ok(())));
                    if !ok {
                        break;
                    }
                }
                stop.cancel();
            });
        }
        let mut r = BufReader::with_capacity(512, read);
        let result = frames(&stop, &mut r, &mut agent).await;
        agent.release();
        let ended = stop.is_cancelled();
        stop.cancel();
        match result {
            Err(e) if !ended => Err(e.into()),
            _ => Ok(()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::testutil::{RecordingSink, pad};
        use std::sync::mpsc;
        use std::time::Instant;

        fn free_udp() -> u16 {
            std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
        }

        /// The local sandbox's one socket carries RTP up and input down, and gives nothing to a
        /// connection without the secret.
        #[tokio::test(flavor = "multi_thread")]
        async fn the_bridge_carries_rtp_up_and_input_down() {
            let secret = "s".repeat(32);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("host.sock");
            let (tx, rx) = mpsc::channel::<(u8, Vec<u8>)>();
            let tx = std::sync::Mutex::new(tx);
            let host = Host::new(secret.clone(), move |k, p| {
                let _ = tx.lock().unwrap().send((k, p.to_vec()));
            });
            host.listen(&path).unwrap();

            // A stranger on the socket is hung up on, and nothing it sends is taken.
            let mut c = UnixStream::connect(&path).await.unwrap();
            c.write_all(format!("{}\nv\x00\x03abc", "x".repeat(32)).as_bytes()).await.unwrap();
            let mut one = [0u8; 1];
            let r = tokio::time::timeout(Duration::from_secs(2), c.read(&mut one)).await.expect("a stranger was kept on the line");
            assert!(matches!(r, Ok(0) | Err(_)), "a stranger got an answer");
            drop(c);
            assert!(rx.try_recv().is_err(), "a stranger's packet was taken");

            let (video, audio) = (free_udp(), free_udp());
            let stop = CancellationToken::new();
            let s = RecordingSink::default();
            let task = {
                let (stop, path, secret, s) = (stop.clone(), path.clone(), secret.clone(), s.clone());
                tokio::spawn(async move { bridge(&stop, &path, &secret, video, audio, Agent::new(s)).await })
            };
            let u = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let first = loop {
                let _ = u.send_to(b"picture", ("127.0.0.1", video)).await;
                if let Ok(p) = rx.recv_timeout(Duration::from_millis(50)) {
                    break p;
                }
                assert!(Instant::now() < deadline, "nothing came up the bridge");
            };
            assert_eq!((first.0, first.1.as_slice()), (KIND_VIDEO, &b"picture"[..]));
            u.send_to(b"sound", ("127.0.0.1", audio)).await.unwrap();
            loop {
                let p = rx.recv_timeout(Duration::from_secs(2)).expect("the sound didn't come up");
                if p.0 == KIND_AUDIO {
                    assert_eq!(p.1, b"sound");
                    break;
                }
            }
            host.send(&pad(0, 1 << 8, 0)).await;
            let mut got = Vec::new();
            while Instant::now() < deadline && got.is_empty() {
                got = s.take();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(got, ["x down"], "input didn't come down the bridge");
            stop.cancel();
            task.await.unwrap().unwrap();
            host.close().await;
        }

        #[tokio::test]
        async fn the_host_wants_a_long_secret() {
            let dir = tempfile::tempdir().unwrap();
            let host = Host::new("short", |_, _| {});
            assert!(host.listen(&dir.path().join("h.sock")).is_err());
        }
    }
}
