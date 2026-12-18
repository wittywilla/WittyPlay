// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server says of where a call came from, and what kind of client asked. Shared by every route that
//! offers a stream (Go's `reachedIP`, `gameClient` and `awayFromHome`, which were in api/consoles.go and
//! api/sessions.go).

use witty::web::HeaderMap;
use wittyplay_stream::ClientKind;
use wittyplay_stream::net::reached_ip;

/// The header the server puts the address the browser reached it by in.
pub const REACHED: &str = "x-witty-reached";
/// The header the server puts its word on a device being away from home in.
pub const AWAY: &str = "x-witty-away";

/// The IP address the device reached the server by, or empty when it reached it by a name (Go's `reachedIP`).
pub fn reached(h: &HeaderMap) -> String {
    h.get(REACHED).and_then(|v| v.to_str().ok()).map(reached_ip).unwrap_or_default()
}

/// Whether the server counts the device as away from home, which a stream starts lower for: the server's word,
/// never the address's (Go's `awayFromHome`).
pub fn away(h: &HeaderMap) -> bool {
    h.get(AWAY).and_then(|v| v.to_str().ok()).is_some_and(|v| matches!(v.trim(), "1" | "true"))
}

/// Only a browser says it is one, so a mode that needs a browser never reaches an app that hasn't heard of this
/// field (Go's `gameClient`).
pub fn client(v: &str) -> ClientKind {
    if v == "browser" { ClientKind::Browser } else { ClientKind::Native }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the word `browser` makes a browser; the server's word on away and the address are read from its
    /// headers.
    #[test]
    fn client_and_headers() {
        assert_eq!(client("browser"), ClientKind::Browser);
        assert_eq!(client(""), ClientKind::Native);
        assert_eq!(client("native"), ClientKind::Native);
        let mut h = HeaderMap::new();
        assert!(!away(&h));
        assert_eq!(reached(&h), "");
        h.insert(AWAY, "1".parse().unwrap());
        h.insert(REACHED, "192.168.1.5:8080".parse().unwrap());
        assert!(away(&h));
        assert_eq!(reached(&h), "192.168.1.5");
        h.insert(REACHED, "example.test".parse().unwrap());
        assert_eq!(reached(&h), "", "a name isn't an address");
    }
}
