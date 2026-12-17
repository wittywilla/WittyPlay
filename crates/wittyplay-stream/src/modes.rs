// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The ways a client can receive a game.

use serde::{Deserialize, Serialize};

use crate::{Manager, hello::STREAM_VERSION};

/// Mode is a way a client can receive a game. The server says which ones it has, so a client never
/// has to guess, and new modes can appear without breaking old clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    /// `webrtc`, `ws-h264` or `ws-jpeg`.
    pub id: String,
    /// Codecs, best first.
    pub video: Vec<String>,
    /// `opus` or `pcm`.
    pub audio: String,
    /// `datachannel` or `websocket`.
    pub input: String,
    /// What a client must have, in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub needs: String,
    /// A mode only a web browser can use, left out of the answer for native clients. None exists:
    /// every game runs on the server and is streamed.
    #[serde(default, rename = "browserOnly", skip_serializing_if = "std::ops::Not::not")]
    pub browser_only: bool,
    /// The version of the stream this mode is reached through.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stream: i32,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// The kinds of client a server can be asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    /// A web browser.
    Browser,
    /// A native app.
    Native,
}

impl ClientKind {
    /// Reads the module's word for it: `native`, anything else is a browser.
    pub fn parse(s: &str) -> ClientKind {
        if s == "native" { ClientKind::Native } else { ClientKind::Browser }
    }
}

impl Manager {
    /// Lists what this server can do for a kind of client, best first.
    pub fn modes(&self, client: ClientKind) -> Vec<Mode> {
        self.modes_at(client, "")
    }

    /// Is [`Manager::modes`] for a device that reached the server at `reached` (see
    /// `reached_ip`): in a container on its own network, that address is what lets WebRTC be
    /// offered.
    pub fn modes_at(&self, client: ClientKind, reached: &str) -> Vec<Mode> {
        let cfg = self.config();
        let have = |names: &[&str]| names.iter().any(|n| (cfg.have_encoder)(n));
        let mut codecs: Vec<String> = Vec::new();
        let h264 = !cfg.hw_encoders.is_empty() || have(&["libx264", "libopenh264"]);
        if h264 {
            codecs.push("h264".into());
        }
        if have(&["libvpx"]) {
            codecs.push("vp8".into());
        }
        let mut out = Vec::new();
        if !codecs.is_empty() && cfg.web_rtc_reachable(reached) {
            out.push(Mode {
                id: "webrtc".into(),
                video: codecs,
                audio: "opus".into(),
                input: "datachannel".into(),
                needs: "A WebRTC stack with a data channel".into(),
                browser_only: false,
                stream: STREAM_VERSION,
            });
        }
        if h264 {
            out.push(Mode {
                id: "ws-h264".into(),
                video: vec!["h264".into()],
                audio: "pcm".into(),
                input: "websocket".into(),
                needs: "A WebSocket and an H.264 decoder that accepts Annex B".into(),
                browser_only: false,
                stream: STREAM_VERSION,
            });
        }
        // JPEG is encoded here, so it works even with no usable FFmpeg encoder.
        out.push(Mode {
            id: "ws-jpeg".into(),
            video: vec!["jpeg".into()],
            audio: "pcm".into(),
            input: "websocket".into(),
            needs: "A WebSocket and a JPEG decoder".into(),
            browser_only: false,
            stream: STREAM_VERSION,
        });
        if client == ClientKind::Native {
            out.retain(|m| !m.browser_only);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Config;

    fn manager(have: impl Fn(&str) -> bool + Send + Sync + 'static) -> Manager {
        Manager::new(Config { have_encoder: Arc::new(have), behind_bridge: Some(false), ..Config::default() })
    }

    #[test]
    fn modes() {
        let m = manager(|n| n == "libvpx");
        let got = m.modes(ClientKind::Native);
        assert!(got.len() == 2 && got[0].id == "webrtc" && got[0].video[0] == "vp8" && got[1].id == "ws-jpeg", "with only VP8: {got:?}");
        let m = manager(|_| false);
        let got = m.modes(ClientKind::Browser);
        assert!(got.len() == 1 && got[0].id == "ws-jpeg", "with no encoder at all, JPEG still works: {got:?}");
        let m = manager(|n| n == "libx264");
        let got = m.modes(ClientKind::Browser);
        assert!(got.len() == 3 && got[0].video[0] == "h264", "with H.264: {got:?}");
    }
}
