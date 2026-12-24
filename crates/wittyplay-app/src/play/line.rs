// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The line to a running game: pictures, sound and words one way, hands and words the other.

use super::sound::Sound;
use crate::work::said;
use axum::body::Bytes;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::sync::{mpsc, watch};
use witty_app::{App, Message};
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
    let mut socket = match app.socket("openPlayStreamSocket", BTreeMap::from([("sid".to_owned(), sid)]), BTreeMap::new()).await {
        Ok(s) => s,
        Err(p) => return tell(Heard::Lost(said(&p))),
    };
    if let Err(p) = socket.send(Message::Text(hello)).await {
        return tell(Heard::Lost(said(&p)));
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
            words = say.recv() => {
                let message = match words {
                    Some(Say::Words(w)) => Message::Text(w),
                    Some(Say::Hands(b)) => Message::Binary(b.into()),
                    // The window let go of the game.
                    None => break None,
                };
                if let Err(p) = socket.send(message).await {
                    break Some(said(&p));
                }
            }
            heard = socket.next() => match heard {
                Some(Message::Binary(b)) => match b.first() {
                    Some(0x02) => _ = jpeg.send(b),
                    Some(0x03) if b.len() > 5 => sound.add(u32::from_le_bytes([b[1], b[2], b[3], b[4]]), &b[5..]),
                    _ => {}
                },
                Some(Message::Text(t)) => {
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
