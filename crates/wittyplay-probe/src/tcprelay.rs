// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The same network as the UDP relay, for what goes over TCP: the page, its offer and answer, and
//! the WebSocket modes. Loss can't be made on a TCP connection from outside the kernel, so it's
//! modelled the way TCP behaves after a loss: the lost segment arrives late, after a
//! retransmission, and everything behind it waits for it, because TCP hands over bytes only in
//! order (see [`crate::impair::loss_wait`]).

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::Instant as Tick;

use crate::impair::{Impairment, Link, Rng, loss_wait, round_trip, segments};

/// How many segments one way may have waiting.
const WAITING: usize = 4096;

struct Shared {
    im: Impairment,
    start: Instant,
    link: Mutex<Link>,
    rng: Rng,
}

/// Starts a relay in front of a server at `back`, on a port of its own at `bind`; the address
/// browsers are to use comes back.
pub async fn start(bind: IpAddr, back: SocketAddr, im: Impairment) -> io::Result<SocketAddr> {
    let ln = TcpListener::bind(SocketAddr::new(bind, 0)).await?;
    let addr = ln.local_addr()?;
    let shared = Arc::new(Shared { im, start: Instant::now(), link: Mutex::new(Link::default()), rng: Rng::new() });
    tokio::spawn(async move {
        while let Ok((front, _)) = ln.accept().await {
            tokio::spawn(carry(shared.clone(), front, back));
        }
    });
    Ok(addr)
}

/// Joins one browser connection to the server, each way through its own pipe. A way that ends
/// closes the other side of its pipe once everything it held has been sent.
async fn carry(shared: Arc<Shared>, front: TcpStream, back: SocketAddr) {
    let Ok(back) = TcpStream::connect(back).await else { return };
    let (front_read, front_write) = front.into_split();
    let (back_read, back_write) = back.into_split();
    tokio::join!(pipe(shared.clone(), front_read, back_write, false), pipe(shared, back_read, front_write, true));
}

/// Copies one direction. Toward the browser it adds jitter, the link's speed and loss; the other
/// way, only delay.
async fn pipe(shared: Arc<Shared>, mut from: OwnedReadHalf, mut to: OwnedWriteHalf, down: bool) {
    let im = shared.im;
    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, Tick)>(WAITING);
    let writer = tokio::spawn(async move {
        while let Some((bytes, at)) = rx.recv().await {
            tokio::time::sleep_until(at).await;
            if to.write_all(&bytes).await.is_err() {
                while rx.recv().await.is_some() {}
                return;
            }
        }
        let _ = to.shutdown().await;
    });
    let rtt = round_trip(im.delay);
    // TCP hands over bytes in order: nothing goes before what's ahead of it.
    let mut last = Tick::now();
    let mut buf = vec![0u8; 64 << 10];
    'read: loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let now = Tick::now();
        let cuts = segments(n);
        let count = cuts.len();
        for (i, (a, b)) in cuts.into_iter().enumerate() {
            let mut at = now + im.delay / 2;
            if down {
                at += im.jitter.mul_f64(shared.rng.unit());
                if im.kbps > 0 {
                    let elapsed = i64::try_from(shared.start.elapsed().as_nanos()).unwrap_or(i64::MAX);
                    at += shared.link.lock().unwrap_or_else(|e| e.into_inner()).send(elapsed, b - a, im.kbps, None).unwrap_or_default();
                }
                if im.loss > 0.0 && shared.rng.unit() < im.loss {
                    at += loss_wait(count - i, rtt);
                }
            }
            let at = at.max(last);
            last = at;
            if tx.send((buf[a..b].to_vec(), at)).await.is_err() {
                break 'read;
            }
        }
        // A full link pushes back on the sender, as TCP's window would, rather than queueing
        // without end: the server sees its writes wait.
        if down && im.kbps > 0 {
            let ahead = last.saturating_duration_since(Tick::now()).saturating_sub(im.delay / 2 + im.queue);
            if ahead > Duration::ZERO {
                tokio::time::sleep(ahead).await;
            }
        }
    }
    drop(tx);
    let _ = writer.await;
}
