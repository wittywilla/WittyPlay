// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The picture behind a person's controller screen, and how it sits (Go's api/background.go). The
//! pictures live in the module's own folder.

use super::AppState;
use crate::app::App;
use crate::common::read_json;
use crate::files::{image_header, take_upload_slot, write_file_atomic};
use crate::web::{Done, Fail, Who, done};
use bytes::Bytes;
use image::{DynamicImage, ImageDecoder, ImageEncoder, imageops};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use witty::web::{IntoResponse, Response, Router, StatusCode, get, header};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/game-background", get(get_one).put(put_one).delete(delete_one))
        .route("/game-background/image", get(image).put(upload))
}

/// How a person's picture sits behind their controller screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameBackground {
    /// 0 when there's no picture; changes with each new one.
    pub version: i64,
    /// `cover` or `contain`.
    pub fit: String,
    /// Horizontal place, 0 to 100.
    pub x: i64,
    /// Vertical place, 0 to 100.
    pub y: i64,
    /// How much it is dimmed, 0 to 90.
    pub dim: i64,
}

impl Default for GameBackground {
    fn default() -> Self {
        Self { version: 0, fit: "cover".into(), x: 50, y: 50, dim: 50 }
    }
}

/// What's kept for a person, or the defaults.
pub fn get_background(app: &App, user: i64) -> Result<GameBackground, Fail> {
    let got = app
        .db()?
        .lock()
        .query_row("SELECT version, fit, x, y, dim FROM wittyplay_backgrounds WHERE user_id = ?", [user], |r| {
            Ok(GameBackground { version: r.get(0)?, fit: r.get(1)?, x: r.get(2)?, y: r.get(3)?, dim: r.get(4)? })
        })
        .optional()
        .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    Ok(got.unwrap_or_default())
}

fn set_background(app: &App, user: i64, b: &GameBackground) -> Result<(), Fail> {
    app.db()?
        .lock()
        .execute(
            "INSERT INTO wittyplay_backgrounds(user_id, version, fit, x, y, dim) VALUES(?,?,?,?,?,?)
             ON CONFLICT(user_id) DO UPDATE SET version = excluded.version, fit = excluded.fit, x = excluded.x, y = excluded.y, dim = excluded.dim",
            params![user, b.version, b.fit, b.x, b.y, b.dim],
        )
        .map(|_| ())
        .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))
}

/// A person's picture, in the module's own folder: built only from a number.
pub fn background_path(app: &App, user: i64) -> Result<PathBuf, Fail> {
    Ok(app.data_dir()?.join("backgrounds").join(format!("u{user}.jpg")))
}

/// GET /game-background
pub fn do_get(app: &App, who: &Who) -> Done {
    Ok((200, json!(get_background(app, who.id)?)))
}

/// PUT /game-background {fit, x, y, dim}
pub fn do_put(app: &App, who: &Who, body: &[u8]) -> Done {
    let mut b: GameBackground = read_json(body, 1 << 20, "this setting can't be read")?;
    if (b.fit != "cover" && b.fit != "contain") || !(0..=100).contains(&b.x) || !(0..=100).contains(&b.y) || !(0..=90).contains(&b.dim) {
        return Err(Fail::bad("this setting is out of range"));
    }
    b.version = get_background(app, who.id)?.version; // which picture it is isn't for a client to say
    set_background(app, who.id, &b)?;
    Ok((200, json!(b)))
}

/// Limits on an upload. Decoding an image takes far more memory than its file, so its size in
/// pixels is checked from its header first, and one is decoded at a time.
pub const MAX_BACKGROUND_BYTES: usize = 10 << 20;
const MAX_BACKGROUND_PIXELS: u64 = 24_000_000;
const MAX_BACKGROUND_SIDE: u32 = 8192;
const MIN_BACKGROUND_SIDE: u32 = 16;
/// What's kept: plenty for a screen, and small to send.
const BACKGROUND_OUT_SIDE: u32 = 2560;

const FORMAT_WORDS: &str = "use a PNG, JPEG or WebP image";

static DECODE: Mutex<()> = Mutex::new(());

/// Decodes an upload and draws it again as a new JPEG, so that all that survives is pixels:
/// nothing the file carried beyond its picture, whatever it says it is. Its header is read before
/// anything else, and refused if it's too big to decode.
pub fn clean_background(b: &[u8]) -> Result<Vec<u8>, String> {
    let h = image_header(b).ok_or(FORMAT_WORDS)?;
    if h.width < MIN_BACKGROUND_SIDE || h.height < MIN_BACKGROUND_SIDE {
        return Err(format!("the picture must be at least {MIN_BACKGROUND_SIDE} pixels on each side"));
    }
    if h.width > MAX_BACKGROUND_SIDE || h.height > MAX_BACKGROUND_SIDE || u64::from(h.width) * u64::from(h.height) > MAX_BACKGROUND_PIXELS {
        return Err("the picture has too many pixels: use one of up to 24 megapixels".into());
    }
    let _one_at_a_time = DECODE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(b), h.format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    r.limits(limits);
    let mut dec = r.into_decoder().map_err(|_| FORMAT_WORDS)?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(|_| FORMAT_WORDS)?;
    let (w, hgt) = (img.width(), img.height());
    let long = w.max(hgt);
    if long > BACKGROUND_OUT_SIDE {
        let (nw, nh) = ((w * BACKGROUND_OUT_SIDE / long).max(1), (hgt * BACKGROUND_OUT_SIDE / long).max(1));
        img = img.resize_exact(nw, nh, imageops::FilterType::Triangle);
    }
    // transparency becomes black
    let rgba = img.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = u32::from(p[3]);
        rgb.put_pixel(x, y, image::Rgb([0, 1, 2].map(|i| (u32::from(p[i]) * a / 255) as u8)));
    }
    let mut out = DynamicImage::ImageRgb8(rgb);
    out.apply_orientation(orientation);
    let rgb = out.to_rgb8();
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85)
        .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

/// PUT /game-background/image: the picture itself. A guest only looks.
pub fn do_upload(app: &App, who: &Who, body: &[u8]) -> Done {
    if !who.admin && who.profile == "guest" {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    let _slot = take_upload_slot()?;
    if body.len() > MAX_BACKGROUND_BYTES {
        return Err(Fail::new(413, "PLAY413", "the picture must be 10 MB or smaller"));
    }
    let clean = clean_background(body).map_err(Fail::bad)?;
    write_file_atomic(&background_path(app, who.id)?, &clean).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let mut cur = get_background(app, who.id)?;
    cur.version = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as i64);
    set_background(app, who.id, &cur)?;
    Ok((200, json!(cur)))
}

/// DELETE /game-background: the picture goes and the choices go back to the defaults.
pub fn do_delete(app: &App, who: &Who) -> Done {
    if let Err(e) = std::fs::remove_file(background_path(app, who.id)?)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(Fail::new(500, "PLAY500", e.to_string()));
    }
    app.db()?
        .lock()
        .execute("DELETE FROM wittyplay_backgrounds WHERE user_id = ?", [who.id])
        .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    Ok((200, json!(GameBackground::default())))
}

/// Takes an account's picture away with the account.
pub fn forget_user(app: &App, user: i64) {
    if let Ok(p) = background_path(app, user) {
        let _ = std::fs::remove_file(p);
    }
}

/// What a person with no picture of their own is shown: plain black, which is what the controller screen
/// is without one, so the route always has a picture to answer and a client never meets a hole.
fn plain_black() -> &'static [u8] {
    static BLACK: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BLACK.get_or_init(|| {
        let mut buf = Vec::new();
        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85).write_image(
            &[0u8; (MIN_BACKGROUND_SIDE * MIN_BACKGROUND_SIDE * 3) as usize],
            MIN_BACKGROUND_SIDE,
            MIN_BACKGROUND_SIDE,
            image::ExtendedColorType::Rgb8,
        );
        buf
    })
}

/// GET /game-background/image: only ever the person asking's own, or plain black when there is none (its
/// `version` in GET /game-background is 0 then).
pub fn do_image(app: &App, who: &Who) -> Result<Response, Fail> {
    let (b, cache) = match std::fs::read(background_path(app, who.id)?) {
        Ok(b) => (b, "private, max-age=86400"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (plain_black().to_vec(), "private, no-cache"),
        Err(e) => return Err(Fail::new(500, "PLAY500", e.to_string())),
    };
    let h = [(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, cache), (header::CONTENT_DISPOSITION, "inline")];
    Ok((StatusCode::OK, h, b).into_response())
}

async fn get_one(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_get(&app, &Who::of(&cx)?)))
}
async fn put_one(witty::web::State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, &Who::of(&cx)?, &body)))
}
async fn delete_one(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_delete(&app, &Who::of(&cx)?)))
}
async fn image(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(do_image(&app, &Who::of(&cx)?).unwrap_or_else(IntoResponse::into_response))
}
async fn upload(witty::web::State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_upload(&app, &Who::of(&cx)?, &body)))
}
