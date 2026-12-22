// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The address a call reached the server by, and what kind of client asked. Shared by every route that
//! offers a stream.

use witty::web::HeaderMap;
use wittyplay_stream::ClientKind;
use wittyplay_stream::net::reached_ip;

/// The header the server puts the address the browser reached it by in.
pub const REACHED: &str = "x-witty-reached";
/// The IP address the device reached the server by, or empty when it reached it by a name.
pub fn reached(h: &HeaderMap) -> String {
    h.get(REACHED).and_then(|v| v.to_str().ok()).map(reached_ip).unwrap_or_default()
}

/// Only a browser says it is one, so a mode that needs a browser never reaches an app that hasn't heard of this
/// field.
pub fn client(v: &str) -> ClientKind {
    if v == "browser" { ClientKind::Browser } else { ClientKind::Native }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the word `browser` makes a browser; the address is read from the server's header.
    #[test]
    fn client_and_headers() {
        assert_eq!(client("browser"), ClientKind::Browser);
        assert_eq!(client(""), ClientKind::Native);
        assert_eq!(client("native"), ClientKind::Native);
        let mut h = HeaderMap::new();
        assert_eq!(reached(&h), "");
        h.insert(REACHED, "192.168.1.5:8080".parse().unwrap());
        assert_eq!(reached(&h), "192.168.1.5");
        h.insert(REACHED, "example.test".parse().unwrap());
        assert_eq!(reached(&h), "", "a name isn't an address");
    }
}
