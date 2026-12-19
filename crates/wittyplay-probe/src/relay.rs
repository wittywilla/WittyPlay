// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A network that isn't this machine, for what goes over UDP: the browser is given this relay's
//! port instead of the server's, and everything between them goes through here to be delayed,
//! limited and lost.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::Instant as Tick;

use crate::impair::{Impairment, Link, Rng};

/// How many packets one browser's way back may have waiting.
const WAITING: usize = 4096;

/// Carries packets between browsers and the server's fixed UDP port.
pub struct UdpRelay {
    im: Impairment,
    front: UdpSocket,
    server: SocketAddr,
    backs: Mutex<HashMap<SocketAddr, Arc<UdpSocket>>>,
    /// While set, nothing goes either way: a network that has gone away.
    pub blocked: AtomicBool,
    link: Mutex<Link>,
    start: Instant,
    rng: Rng,
}

impl UdpRelay {
    /// Starts a relay on a port of its own, for a server listening on `server_port` at `bind`.
    pub async fn start(bind: IpAddr, server_port: u16, im: Impairment) -> io::Result<Arc<UdpRelay>> {
        let front = UdpSocket::bind(SocketAddr::new(bind, 0)).await?;
        let r = Arc::new(UdpRelay {
            im,
            front,
            server: SocketAddr::new(bind, server_port),
            backs: Mutex::new(HashMap::new()),
            blocked: AtomicBool::new(false),
            link: Mutex::new(Link::default()),
            start: Instant::now(),
            rng: Rng::new(),
        });
        tokio::spawn(r.clone().run());
        Ok(r)
    }

    /// The port browsers are to use.
    pub fn port(&self) -> u16 {
        self.front.local_addr().map_or(0, |a| a.port())
    }

    /// Takes what a browser sends and passes it on to the server, after half the delay.
    async fn run(self: Arc<Self>) {
        let mut buf = vec![0u8; 2048];
        loop {
            let (n, from) = match self.front.recv_from(&mut buf).await {
                Ok(got) => got,
                // Windows reports an earlier send that nobody was listening for here.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(_) => return,
            };
            if self.blocked.load(Ordering::Relaxed) {
                continue;
            }
            let Some(back) = self.back_for(from).await else { continue };
            let packet = buf[..n].to_vec();
            let wait = self.im.delay / 2;
            let server = self.server;
            tokio::spawn(async move {
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                let _ = back.send_to(&packet, server).await;
            });
        }
    }

    /// The socket the server sees one browser as, made the first time it is asked for, with the
    /// way back for what the server sends to it.
    async fn back_for(self: &Arc<Self>, from: SocketAddr) -> Option<Arc<UdpSocket>> {
        if let Some(b) = self.backs.lock().unwrap_or_else(|e| e.into_inner()).get(&from) {
            return Some(b.clone());
        }
        let back = Arc::new(UdpSocket::bind(SocketAddr::new(self.server.ip(), 0)).await.ok()?);
        self.backs.lock().unwrap_or_else(|e| e.into_inner()).insert(from, back.clone());
        // Jitter delays packets unevenly, but one path keeps them in order: a packet never
        // overtakes the one before it. Each is sent from a queue of its own, in order.
        let (tx, mut rx) = mpsc::channel::<(Tick, Vec<u8>)>(WAITING);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some((at, packet)) = rx.recv().await {
                tokio::time::sleep_until(at).await;
                let _ = me.front.send_to(&packet, from).await;
            }
        });
        let me = self.clone();
        let reader = back.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            let mut last = Tick::now();
            loop {
                let n = match reader.recv_from(&mut buf).await {
                    Ok((n, _)) => n,
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                    Err(_) => return,
                };
                if me.blocked.load(Ordering::Relaxed) || (me.im.loss > 0.0 && me.rng.unit() < me.im.loss) {
                    continue;
                }
                let mut wait = me.im.one_way(me.rng.unit());
                if me.im.kbps > 0 {
                    // A link of this speed with this much queue: what doesn't fit is lost.
                    let now = i64::try_from(me.start.elapsed().as_nanos()).unwrap_or(i64::MAX);
                    let sent = me.link.lock().unwrap_or_else(|e| e.into_inner()).send(now, n, me.im.kbps, Some(me.im.queue));
                    match sent {
                        Some(d) => wait += d,
                        None => continue,
                    }
                }
                let at = (Tick::now() + wait).max(last);
                last = at;
                let _ = tx.try_send((at, buf[..n].to_vec()));
            }
        });
        Some(back)
    }
}
