// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The way in to a container's KasmVNC. The module's own socket carries a desktop between the page and the container,
//! and asks here first: only that session's ticket opens it, and what it is given is where the container is and the
//! password it was started with. The container's port is never published beyond 127.0.0.1, and the browser never
//! learns the password.
//!
//! The ticket is a random 256-bit secret made for one session, given only to the person who started it, and gone when
//! the game ends. Nothing a container serves is ever shown as a page: a container is treated as something that may
//! have been taken over, and the page that draws its desktop is WittyPlay's.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use hyper::Uri;

use crate::Error;

const KASM_USER: &str = "wittyplay";

struct Target {
    authority: String,
    password: String,
    ticket: String,
    expires: Instant,
}

/// Makes desktops reachable, by session and ticket.
#[derive(Default)]
pub struct KasmProxy {
    targets: Mutex<HashMap<String, Arc<Target>>>,
}

/// Makes a random secret, 32 bytes as hex.
pub fn new_secret() -> String {
    let mut b = [0u8; 32];
    // The system's randomness is gone; nothing is safe to hand out.
    getrandom::fill(&mut b).expect("the system's random numbers are unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What the proxy adds, for a test or a health check.
pub fn basic_auth_header(password: &str) -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{KASM_USER}:{password}")))
}

/// A published KasmVNC port on this machine.
pub fn loopback_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Says a host is loopback or a private address: where a container can be.
fn is_private(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_loopback() || a.is_private(),
        Ok(IpAddr::V6(a)) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

fn bad_addr() -> Error {
    Error::msg("bad KasmVNC address")
}

impl KasmProxy {
    fn targets(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Target>>> {
        self.targets.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes a session's desktop reachable. `upstream` is the container's KasmVNC (`http://host:port`):
    /// its address on WittyPlay's network, or 127.0.0.1 and its published port. `password` is the secret the
    /// container was started with. It returns the ticket for the browser. Only plain HTTP is spoken to a
    /// container: KasmVNC's port inside WittyPlay's own network has no TLS.
    pub fn register(&self, session: &str, upstream: &str, password: &str, ttl: Duration) -> Result<String, Error> {
        let uri: Uri = upstream.parse().map_err(|_| bad_addr())?;
        if uri.scheme_str() != Some("http") {
            return Err(bad_addr());
        }
        let host = uri.host().ok_or_else(bad_addr)?;
        if !is_private(host) {
            return Err(Error::msg("KasmVNC is only ever reached on loopback or WittyPlay's own network"));
        }
        if password.len() < 32 {
            return Err(Error::msg("KasmVNC needs a per-session secret"));
        }
        let authority = uri.authority().map(|a| a.as_str().to_string()).ok_or_else(bad_addr)?;
        let authority = if uri.port().is_none() { format!("{authority}:80") } else { authority };
        let t = Target { authority, password: password.to_string(), ticket: new_secret(), expires: Instant::now() + ttl };
        let ticket = t.ticket.clone();
        self.targets().insert(session.to_string(), Arc::new(t));
        Ok(ticket)
    }

    /// Closes a session's way in.
    pub fn forget(&self, session: &str) {
        self.targets().remove(session);
    }

    /// A session's ticket, for the server to hand to the person playing.
    pub fn ticket(&self, session: &str) -> Option<String> {
        let g = self.targets();
        let t = g.get(session)?;
        if Instant::now() > t.expires { None } else { Some(t.ticket.clone()) }
    }

    /// Where a session's desktop is, its `host:port`, and the password to give it. Only for the ticket the session was
    /// given, compared in constant time; anything else is `None`, as is a ticket that ran out.
    pub fn upstream(&self, session: &str, ticket: &str) -> Option<(String, String)> {
        let t = self.targets().get(session).cloned()?;
        let ok = constant_time_eq(ticket.as_bytes(), t.ticket.as_bytes());
        (ok && Instant::now() <= t.expires).then(|| (t.authority.clone(), t.password.clone()))
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    /// Only a session's own ticket gives its desktop, while the game is on; and only something that can be a container
    /// is ever one.
    #[test]
    fn only_a_sessions_own_ticket_opens_its_desktop() {
        let password = new_secret();
        let p = KasmProxy::default();
        let ticket = p.register("sess1", "http://127.0.0.1:6901", &password, HOUR).unwrap();
        let other = p.register("sess2", "http://172.30.0.2", &password, HOUR).unwrap();
        assert_eq!(ticket.len(), 64, "a ticket of {} characters", ticket.len());
        assert_ne!(ticket, other);
        assert_eq!(p.ticket("sess1"), Some(ticket.clone()));
        assert_eq!(p.upstream("sess1", &ticket), Some(("127.0.0.1:6901".to_string(), password.clone())));
        assert_eq!(p.upstream("sess2", &other).unwrap().0, "172.30.0.2:80");
        for (session, given) in
            [("sess1", ""), ("sess1", &ticket[..63]), ("sess1", &other), ("sess1", &password), ("sess2", &ticket), ("nobody", &ticket)]
        {
            assert_eq!(p.upstream(session, given), None, "{session} with {given:?}");
        }

        for (address, secret) in [
            ("http://203.0.113.5:6901", &*password),
            ("https://127.0.0.1:6901", &password),
            ("http://localhost:6901", &password),
            ("http://127.0.0.1:6901", "short"),
        ] {
            assert!(p.register("x", address, secret, HOUR).is_err(), "{address} was accepted");
        }
        p.forget("sess1");
        assert_eq!(p.upstream("sess1", &ticket), None, "after the game");
        let old = p.register("sess3", "http://127.0.0.1:6901", &password, Duration::ZERO).unwrap();
        assert_eq!((p.upstream("sess3", &old), p.ticket("sess3")), (None, None), "a ticket that has run out");
    }

    #[test]
    fn only_loopback_and_private_addresses_can_be_a_container() {
        assert!(is_private("127.0.0.1") && is_private("172.30.0.2") && is_private("[::1]") && is_private("fd00::1"));
        assert!(!is_private("8.8.8.8") && !is_private("localhost") && !is_private("2001:db8::1"));
    }
}
