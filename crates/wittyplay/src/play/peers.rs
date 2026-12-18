// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How many connections one game session may have (Go's api/peers.go).
//!
//! A connection to a game session holds sockets, tasks and memory, and a WebRTC offer holds them for half a
//! minute whether or not anything comes of it. A session is one person's game, so it only ever needs a few: a
//! page that reloaded, a new network, a second tab. These limits keep anyone allowed to see a game from running
//! the machine out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Offers at once, then one more each [`OFFER_EVERY_MS`]. The player tries WebRTC once before falling back to a
/// socket, so this is many reloads in a row.
pub const OFFER_BURST: i32 = 8;
/// How often one more offer is allowed, in milliseconds.
pub const OFFER_EVERY_MS: i64 = 60_000;
/// How many WebSocket viewers a session can have.
pub const SOCKETS_AT_ONCE: i32 = 4;
/// More than can run at once. The rest is forgotten, oldest first.
pub const SESSIONS_KEPT: usize = 64;

#[derive(Debug)]
struct Entry {
    offers: i32,
    refill: i64,
    sockets: i32,
    last: i64,
}

/// The limits on connections, by session.
#[derive(Debug, Default)]
pub struct PeerLimits {
    m: Mutex<HashMap<String, Entry>>,
}

impl PeerLimits {
    fn entry<'a>(m: &'a mut HashMap<String, Entry>, id: &str, now: i64) -> &'a mut Entry {
        if !m.contains_key(id) {
            if m.len() >= SESSIONS_KEPT {
                forget_oldest(m);
            }
            m.insert(id.to_string(), Entry { offers: OFFER_BURST, refill: now, sockets: 0, last: now });
        }
        let e = m.get_mut(id).expect("just put there");
        e.last = now;
        e
    }

    /// Says whether a session may make another WebRTC offer now.
    pub fn offer(&self, id: &str, now: i64) -> bool {
        let mut m = self.m.lock().unwrap_or_else(PoisonError::into_inner);
        let e = Self::entry(&mut m, id, now);
        let n = (now - e.refill) / OFFER_EVERY_MS;
        if n > 0 {
            e.offers = (e.offers as i64 + n).min(OFFER_BURST as i64) as i32;
            e.refill += n * OFFER_EVERY_MS;
        }
        if e.offers == 0 {
            return false;
        }
        if e.offers == OFFER_BURST {
            e.refill = now;
        }
        e.offers -= 1;
        true
    }

    /// Takes one of a session's places for a WebSocket viewer, until the guard is dropped.
    pub fn socket(self: &Arc<Self>, id: &str, now: i64) -> Option<SocketPlace> {
        let mut m = self.m.lock().unwrap_or_else(PoisonError::into_inner);
        let e = Self::entry(&mut m, id, now);
        if e.sockets >= SOCKETS_AT_ONCE {
            return None;
        }
        e.sockets += 1;
        Some(SocketPlace { limits: self.clone(), id: id.to_string() })
    }

    /// How many sessions are kept.
    pub fn kept(&self) -> usize {
        self.m.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// How many sockets a session has now.
    pub fn sockets(&self, id: &str) -> Option<i32> {
        self.m.lock().unwrap_or_else(PoisonError::into_inner).get(id).map(|e| e.sockets)
    }
}

fn forget_oldest(m: &mut HashMap<String, Entry>) {
    let old = m.iter().filter(|(_, e)| e.sockets == 0).min_by_key(|(_, e)| e.last).map(|(k, _)| k.clone());
    if let Some(k) = old {
        m.remove(&k);
    }
}

/// A WebSocket viewer's place in a session; giving it back (dropping it) happens once.
#[derive(Debug)]
pub struct SocketPlace {
    limits: Arc<PeerLimits>,
    id: String,
}

impl SocketPlace {
    /// Gives the place back, once. Dropping it does the same.
    pub fn release(self) {}
}

impl Drop for SocketPlace {
    fn drop(&mut self) {
        let mut m = self.limits.m.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(e) = m.get_mut(&self.id) {
            e.sockets = (e.sockets - 1).max(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Offers refill a minute at a time, one session never touches another, sessions come and go without the
    /// list growing, and a socket's place is given back once.
    #[test]
    fn peer_limits_refill_and_forget() {
        let p = Arc::new(PeerLimits::default());
        let now = 1_000_000;
        for _ in 0..OFFER_BURST {
            assert!(p.offer("a", now), "within the burst");
        }
        assert!(!p.offer("a", now), "past the burst");
        assert!(p.offer("b", now), "another session isn't touched");
        assert!(!p.offer("a", now + OFFER_EVERY_MS - 1000), "too soon");
        assert!(p.offer("a", now + OFFER_EVERY_MS), "one more after the wait");
        assert!(!p.offer("a", now + OFFER_EVERY_MS), "only one more");
        // Sessions come and go, and the list doesn't keep them.
        for i in 0..SESSIONS_KEPT * 3 {
            p.offer(&i.to_string(), now + i as i64 * 1000);
        }
        assert!(p.kept() <= SESSIONS_KEPT, "{} kept", p.kept());
        let place = p.socket("x", now).expect("first socket");
        assert_eq!(p.sockets("x"), Some(1));
        place.release();
        assert_eq!(p.sockets("x"), Some(0));
    }

    /// A session has only so many WebSocket viewers.
    #[test]
    fn only_so_many_sockets_at_once() {
        let p = Arc::new(PeerLimits::default());
        let held: Vec<_> = (0..SOCKETS_AT_ONCE).map(|_| p.socket("s", 0).expect("a place")).collect();
        assert!(p.socket("s", 0).is_none());
        drop(held);
        assert!(p.socket("s", 0).is_some());
    }
}
