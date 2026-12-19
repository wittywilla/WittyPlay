// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Looks at what the browser actually puts on the screen, through its debugging connection, and
//! counts black pictures shown once a game had been: what a person would see as a black flash,
//! whichever part of the way made it. The page's own count only sees frames the decoder gave it,
//! not a picture taken away before the next was ready.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

/// A picture this dark in its middle is black.
const BLACK_BELOW: f64 = 12.0;

/// What has been seen on the screen.
#[derive(Default)]
pub struct ScreenWatch {
    /// Pictures the browser composited.
    pub frames: AtomicI64,
    /// Of those, black ones after the game had shown something.
    pub black: AtomicI64,
    /// Separate black flashes.
    pub runs: AtomicI64,
    lit: AtomicBool,
    in_run: AtomicBool,
    err: Mutex<String>,
}

impl ScreenWatch {
    /// Says what has been seen, and why watching stopped if it did.
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} shown, {} black in {} flashes",
            self.frames.load(Ordering::Relaxed),
            self.black.load(Ordering::Relaxed),
            self.runs.load(Ordering::Relaxed)
        );
        let err = self.err.lock().unwrap_or_else(|e| e.into_inner());
        if !err.is_empty() {
            s.push_str(&format!(" ({err})"));
        }
        s
    }

    fn fail(&self, why: impl std::fmt::Display) {
        *self.err.lock().unwrap_or_else(|e| e.into_inner()) = why.to_string();
    }

    /// Counts one picture shown, dark or not. Black before the game has shown anything isn't a flash.
    pub fn note(&self, dark: bool) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        if !dark {
            self.lit.store(true, Ordering::Relaxed);
            self.in_run.store(false, Ordering::Relaxed);
            return;
        }
        if !self.lit.load(Ordering::Relaxed) {
            return;
        }
        self.black.fetch_add(1, Ordering::Relaxed);
        if !self.in_run.swap(true, Ordering::Relaxed) {
            self.runs.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Follows one browser started with `--remote-debugging-port=0` and the profile in `dir`, until
    /// it is stopped (the task is ended). The page is the first one open at `page_url`.
    pub async fn watch(&self, dir: &Path, page_url: &str) {
        let port = match dev_tools_port(dir).await {
            Ok(p) => p,
            Err(e) => return self.fail(e),
        };
        let mut target = None;
        for _ in 0..100 {
            if let Some(t) = find_target(port, page_url).await {
                target = Some(t);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let Some(target) = target else { return self.fail("the page never appeared to the debugger") };
        let (ws, _) = match connect_async(target.as_str()).await {
            Ok(c) => c,
            Err(e) => return self.fail(e),
        };
        let (mut tx, mut rx) = ws.split();
        let start = serde_json::json!({"id": 1, "method": "Page.startScreencast", "params": {"format": "jpeg", "quality": 40, "maxWidth": 480, "maxHeight": 360, "everyNthFrame": 1}});
        if let Err(e) = tx.send(Message::Text(start.to_string().into())).await {
            return self.fail(e);
        }
        let mut id = 1;
        while let Some(Ok(m)) = rx.next().await {
            let Message::Text(t) = m else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(t.as_str()) else { continue };
            if v["method"] != "Page.screencastFrame" {
                continue;
            }
            id += 1;
            let ack = serde_json::json!({"id": id, "method": "Page.screencastFrameAck", "params": {"sessionId": v["params"]["sessionId"]}});
            let _ = tx.send(Message::Text(ack.to_string().into())).await;
            let Some(data) = v["params"]["data"].as_str() else { continue };
            let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(data) else { continue };
            let Ok(img) = image::load_from_memory_with_format(&raw, image::ImageFormat::Jpeg) else { continue };
            self.note(middle_luma(&img.to_rgb8()) < BLACK_BELOW);
        }
    }
}

/// The mean brightness of the middle of a picture, out of 255: where the game is, away from the
/// status line in a corner.
pub fn middle_luma(img: &image::RgbImage) -> f64 {
    let (w, h) = img.dimensions();
    let (x0, x1, y0, y1) = (w / 4, w - w / 4, h / 4, h - h / 4);
    let (mut sum, mut n) = (0.0, 0u32);
    for y in (y0..y1).step_by(4) {
        for x in (x0..x1).step_by(4) {
            let [r, g, b] = img.get_pixel(x, y).0;
            sum += 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            n += 1;
        }
    }
    if n == 0 { 0.0 } else { sum / f64::from(n) }
}

/// Reads the port a browser chose for its debugger, which it writes to its profile.
async fn dev_tools_port(dir: &Path) -> Result<u16, String> {
    let file = dir.join("DevToolsActivePort");
    for _ in 0..300 {
        if let Ok(text) = tokio::fs::read_to_string(&file).await
            && let Some(port) = parse_port_file(&text)
        {
            return Ok(port);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("the browser never said where its debugger is".into())
}

/// The port from a `DevToolsActivePort` file: its first line.
pub fn parse_port_file(text: &str) -> Option<u16> {
    text.lines().next()?.trim().parse().ok()
}

/// Asks the debugger's own address for what it is showing, and finds the page.
async fn find_target(port: u16, page_url: &str) -> Option<String> {
    let body = tokio::time::timeout(Duration::from_secs(2), get_local(port, "/json/list")).await.ok()?.ok()?;
    pick_target(&body, page_url)
}

/// A plain GET from the debugger. HTTP/1.0 keeps the answer from being sent in chunks.
async fn get_local(port: u16, path: &str) -> std::io::Result<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).await?;
    let mut got = Vec::new();
    s.read_to_end(&mut got).await?;
    let text = String::from_utf8_lossy(&got).into_owned();
    Ok(text.split_once("\r\n\r\n").map_or(String::new(), |(_, body)| body.to_string()))
}

/// Picks, from what the debugger lists, the first page that is at the address (ignoring its query),
/// and gives the address to debug it at.
pub fn pick_target(list: &str, page_url: &str) -> Option<String> {
    let items: Vec<serde_json::Value> = serde_json::from_str(list).ok()?;
    let base = page_url.split('?').next().unwrap_or(page_url);
    items
        .iter()
        .find(|t| t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.starts_with(base)))
        .and_then(|t| t["webSocketDebuggerUrl"].as_str())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(w: u32, h: u32, v: u8) -> image::RgbImage {
        image::RgbImage::from_pixel(w, h, image::Rgb([v, v, v]))
    }

    #[test]
    fn a_black_picture_is_dark_and_a_lit_middle_is_not() {
        assert!(middle_luma(&grey(64, 48, 0)) < BLACK_BELOW);
        assert!((middle_luma(&grey(64, 48, 200)) - 200.0).abs() < 1.0);
        // White only at the edges, where the status line is: the middle is black.
        let mut img = grey(64, 48, 0);
        for x in 0..64 {
            img.put_pixel(x, 0, image::Rgb([255, 255, 255]));
            img.put_pixel(x, 47, image::Rgb([255, 255, 255]));
        }
        assert!(middle_luma(&img) < BLACK_BELOW);
    }

    #[test]
    fn only_black_after_the_game_showed_something_counts_and_runs_are_flashes() {
        let w = ScreenWatch::default();
        w.note(true); // before anything: the page loading
        w.note(false);
        w.note(true);
        w.note(true);
        w.note(false);
        w.note(true);
        assert_eq!(w.frames.load(Ordering::Relaxed), 6);
        assert_eq!(w.black.load(Ordering::Relaxed), 3);
        assert_eq!(w.runs.load(Ordering::Relaxed), 2);
        assert_eq!(w.summary(), "6 shown, 3 black in 2 flashes");
        w.fail("lost the debugger");
        assert!(w.summary().ends_with("(lost the debugger)"));
    }

    #[test]
    fn the_port_is_the_first_line_of_the_file() {
        assert_eq!(parse_port_file("40123\n/devtools/browser/abc"), Some(40123));
        assert_eq!(parse_port_file(""), None);
        assert_eq!(parse_port_file("\n"), None);
        assert_eq!(parse_port_file("x"), None);
    }

    #[test]
    fn the_page_is_the_listed_one_at_the_probe_address() {
        let list = r#"[
            {"type":"service_worker","url":"http://127.0.0.1:5000/","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/sw"},
            {"type":"page","url":"about:blank","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/blank"},
            {"type":"page","url":"http://127.0.0.1:5000/?seconds=30&kind=webrtc","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/probe"}
        ]"#;
        assert_eq!(pick_target(list, "http://127.0.0.1:5000/?seconds=30").as_deref(), Some("ws://127.0.0.1:1/devtools/page/probe"));
        assert_eq!(pick_target(list, "http://127.0.0.1:9999/"), None);
        assert_eq!(pick_target("not json", "http://x/"), None);
    }
}
