// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The stream behind the server's proxy and Docker's bridge. Opening the WebSocket (and refusing it
//! with a 403) is the module host's; what it asks of this crate is `wsv2::same_origin`.

use std::sync::Arc;

use crate::Config;
use crate::modes::ClientKind;
use crate::session::Manager;
use crate::wsv2::same_origin;

/// The server passes the stream on with the helper's own address as the Host, so a browser's Origin
/// never matches it. That has to be let through, or the WebSocket never works; a page on another
/// site still isn't.
#[test]
fn stream_through_the_servers_proxy() {
    assert!(same_origin("http://192.168.1.20:9797", "192.168.1.20:9797", ""), "the server's own page was refused");
    assert!(!same_origin("https://elsewhere.example", "192.168.1.20:9797", ""), "a page on another site was let in");
}

/// Behind Docker's bridge, with no address set for browsers, WebRTC isn't offered: it can't get
/// through, and trying it first only kept the picture away.
#[test]
fn no_web_rtc_behind_a_bridge() {
    let enc: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|n| n == "libx264");
    let bridged = Config { have_encoder: enc, behind_bridge: Some(true), ..Config::default() };
    let got = Manager::new(bridged.clone()).modes(ClientKind::Browser);
    assert!(got.len() == 2 && got[0].id == "ws-h264", "behind a bridge: {got:?}");
    let with_address = Config { public_ips: vec!["192.168.1.20".into()], udp_ports: Some((9798, 9798)), ..bridged.clone() };
    assert_eq!(Manager::new(with_address).modes(ClientKind::Browser)[0].id, "webrtc", "with the address set");
    let no_port = Config { public_ips: vec!["192.168.1.20".into()], ..bridged.clone() };
    assert_eq!(Manager::new(no_port).modes(ClientKind::Browser)[0].id, "ws-h264", "an address but any port, which nobody published");
    let host = Config { behind_bridge: Some(false), ..bridged };
    assert_eq!(Manager::new(host).modes(ClientKind::Browser)[0].id, "webrtc", "on the host's network");
}

/// What the helper lets open a game's WebSocket, as the server passes it on: Host is always the
/// helper's own address, and `X-Witty-Reached` is what the browser reached the server by.
#[test]
fn stream_origin_check() {
    for (name, origin, fetch, reached, ok) in [
        ("an app sends no Origin", "", "", "nas:9797", true),
        ("the server's own page", "http://nas:9797", "", "nas:9797", true),
        (
            "the browser says same-origin (a proxy in front changed Host)",
            "https://media.example.com",
            "same-origin",
            "127.0.0.1:9797",
            true,
        ),
        ("another site", "https://evil.example", "", "nas:9797", false),
        ("another site, the browser says so", "https://evil.example", "cross-site", "nas:9797", false),
        ("a sibling site claiming same Origin is still told by the browser", "http://nas:9797", "same-site", "nas:9797", false),
        ("a sandboxed page", "null", "", "nas:9797", false),
        ("no Reached: another site", "https://evil.example", "", "", false),
        // Every 0.9 server sets X-Witty-Reached, so a browser's request without it didn't come
        // through the server and is refused, even when Origin names the helper's own address.
        ("no Reached, Origin is this Host", "http://127.0.0.1:46773", "", "", false),
        ("no Reached, the browser says same-origin", "http://127.0.0.1:46773", "same-origin", "", false),
        // Only "same-origin" lets a browser through on its word; anything else is checked by address.
        ("Sec-Fetch-Site none, another site", "https://evil.example", "none", "nas:9797", false),
        ("Sec-Fetch-Site none, the server's own page", "http://nas:9797", "none", "nas:9797", true),
        ("an unknown Sec-Fetch-Site, another site", "https://evil.example", "same-origin-ish", "nas:9797", false),
        ("no Sec-Fetch-Site, Origin not Reached though it is Host", "http://127.0.0.1:46773", "", "nas:9797", false),
    ] {
        assert_eq!(same_origin(origin, reached, fetch), ok, "{name}");
    }
}
