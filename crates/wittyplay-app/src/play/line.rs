// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The line to a running game: pictures, sound and words one way, hands and words the other.

use super::sound::Sound;
use axum::body::Bytes;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::sync::{mpsc, watch};
use witty_app::App;
use zune_core::{colorspace::ColorSpace, options::DecoderOptions};

/// A picture of the game, opaque RGBA.
#[derive(Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub serial: u64,
}

/// The newest picture, which the window takes when it draws. Older ones it never had time for are gone.
pub type Newest = Arc<Mutex<Option<Arc<Frame>>>>;

/// What the line says.
#[derive(Debug)]
pub enum Heard {
    /// There is a new picture.
    Picture,
    /// Something in words, as JSON.
    Words(Value),
    /// The line is gone. Why, when it is known.
    Lost(String),
}

/// What goes to the game.
#[derive(Clone, Debug)]
pub enum Say {
    Words(String),
    Hands(Vec<u8>),
}

/// Turns a picture by quarters with the clock.
fn turned(pixels: Vec<u8>, (w, h): (usize, usize), quarters: i32) -> (Vec<u8>, usize, usize) {
    let quarters = quarters.rem_euclid(4);
    if quarters == 0 {
        return (pixels, w, h);
    }
    let (out_w, out_h) = if quarters == 2 { (w, h) } else { (h, w) };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..out_h {
        for x in 0..out_w {
            let (from_x, from_y) = match quarters {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (w - 1 - y, x),
            };
            let at = (from_y * w + from_x) * 4;
            out.extend_from_slice(&pixels[at..at + 4]);
        }
    }
    (out, out_w, out_h)
}

fn decode(jpeg: &[u8], quarters: i32, serial: u64) -> Option<Frame> {
    let options = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(8192).set_max_height(8192);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(zune_core::bytestream::ZCursor::new(jpeg), options);
    let pixels = decoder.decode().map_err(|e| log::debug!("A picture of the game can't be read: {e:?}")).ok()?;
    let (w, h) = decoder.dimensions()?;
    let (pixels, w, h) = (pixels.len() == w * h * 4).then(|| turned(pixels, (w, h), quarters))?;
    Some(Frame { width: w as u32, height: h as u32, pixels, serial })
}

/// Joins a game, says hello, and carries everything until the line or the window's end of it is gone.
/// `quarters` turns pictures with the clock.
pub async fn join(
    app: App,
    sid: String,
    hello: String,
    mut say: mpsc::UnboundedReceiver<Say>,
    (newest, sound): (Newest, Arc<Sound>),
    quarters: watch::Receiver<i32>,
    tell: impl Fn(Heard) + Clone + Send + Sync + 'static,
) {
    let mut socket = match socket::open(&app, "openPlayStreamSocket", BTreeMap::from([("sid".to_owned(), sid)])).await {
        Ok(s) => s,
        Err(e) => return tell(Heard::Lost(e)),
    };
    if let Err(e) = socket.send(socket::Message::Text(hello)).await {
        return tell(Heard::Lost(e));
    }
    // Only the newest picture is decoded, on a thread that may take its time.
    let (jpeg, mut jpegs) = watch::channel(Bytes::new());
    let draw = tell.clone();
    let decoding = tokio::spawn(async move {
        let mut serial = 0;
        while jpegs.changed().await.is_ok() {
            let bytes = jpegs.borrow_and_update().clone();
            serial += 1;
            let (n, quarters) = (serial, *quarters.borrow());
            let Ok(Some(frame)) = tokio::task::spawn_blocking(move || decode(&bytes[1..], quarters, n)).await else { continue };
            *newest.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(frame));
            draw(Heard::Picture);
        }
    });
    let why = loop {
        tokio::select! {
            said = say.recv() => {
                let message = match said {
                    Some(Say::Words(w)) => socket::Message::Text(w),
                    Some(Say::Hands(b)) => socket::Message::Binary(b.into()),
                    // The window let go of the game.
                    None => break None,
                };
                if let Err(e) = socket.send(message).await {
                    break Some(e);
                }
            }
            heard = socket.next() => match heard {
                Some(socket::Message::Binary(b)) => match b.first() {
                    Some(0x02) => _ = jpeg.send(b),
                    Some(0x03) if b.len() > 5 => sound.add(u32::from_le_bytes([b[1], b[2], b[3], b[4]]), &b[5..]),
                    _ => {}
                },
                Some(socket::Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str(&t) {
                        tell(Heard::Words(v));
                    }
                }
                None => break Some(String::new()),
            }
        }
    };
    decoding.abort();
    if let Some(why) = why {
        tell(Heard::Lost(why));
    }
}

/// A module's socket. The SDK gets one of its own, `App::socket`, in this very shape; until it is there the app
/// reaches the module's through an address of this computer that only the ticket opens.
mod socket {
    use axum::{
        Router,
        body::Bytes,
        extract::{Path, Query, ws::WebSocketUpgrade},
        routing::get,
    };
    use futures_util::{SinkExt, StreamExt};
    use std::collections::BTreeMap;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite};
    use witty_app::App;
    use witty_hostkit::socket::Wanted;

    pub enum Message {
        Text(String),
        Binary(Bytes),
    }

    pub struct Socket {
        line: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
        serving: tokio::task::JoinHandle<()>,
    }

    impl Drop for Socket {
        fn drop(&mut self) {
            self.serving.abort();
        }
    }

    pub async fn open(app: &App, operation: &str, path: BTreeMap<String, String>) -> Result<Socket, String> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
        let base = format!("http://{}", listener.local_addr().map_err(|e| e.to_string())?);
        let host = app.host().clone();
        let route = get(move |Path(operation): Path<String>, Query(q): Query<BTreeMap<String, String>>, ws: WebSocketUpgrade| {
            let host = host.clone();
            async move { host.accept_socket(ws, &operation, q.get("ticket").map_or("", String::as_str), None).await }
        });
        let routes = Router::new().route("/api/socket/{operation}", route);
        let serving = tokio::spawn(async move { drop(axum::serve(listener, routes).await) });
        let wanted = Wanted { view: "player".into(), operation: operation.into(), path, query: BTreeMap::new() };
        let url = app.host().socket_url(&base, app.person(), &wanted).map_err(|p| crate::work::said(&p))?;
        let (line, _) = tokio_tungstenite::connect_async(url).await.map_err(|e| e.to_string())?;
        Ok(Socket { line, serving })
    }

    impl Socket {
        pub async fn send(&mut self, m: Message) -> Result<(), String> {
            let m = match m {
                Message::Text(t) => tungstenite::Message::text(t),
                Message::Binary(b) => tungstenite::Message::binary(b),
            };
            self.line.send(m).await.map_err(|e| e.to_string())
        }

        pub async fn next(&mut self) -> Option<Message> {
            loop {
                match self.line.next().await? {
                    Ok(tungstenite::Message::Text(t)) => return Some(Message::Text(t.to_string())),
                    Ok(tungstenite::Message::Binary(b)) => return Some(Message::Binary(b)),
                    Ok(tungstenite::Message::Close(_)) | Err(_) => return None,
                    Ok(_) => {}
                }
            }
        }
    }
}
