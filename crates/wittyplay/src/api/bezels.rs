// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's own images for around the game's picture, bezels (Go's api/bezels.go). Listed in
//! `wittyplay_bezels`, the files in the module's own folder (`bezels/u<user>/b<n>.png`).
//!
//! A person's image is a hostile file until it has been decoded and written out again. Only the
//! decoded pixels are kept, as a PNG made here, under a number. An SVG, or anything else with
//! instructions in it, never gets past the decoder.

use super::AppState;
use crate::app::App;
use crate::files::{clean_upload_name, image_header, take_upload_slot, write_file_atomic};
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use rusqlite::params;
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use witty::web::{IntoResponse, Path, Query, Response, Router, State, StatusCode, get, header};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/game-bezels", get(list).post(add)).route("/game-bezels/{bezel}", get(image).delete(delete))
}

/// The most an upload may be.
pub const MAX_BEZEL_UPLOAD: usize = 16 << 20;
const MAX_BEZEL_PIXELS: u64 = 16 << 20;
const MAX_BEZEL_SIDE: u32 = 8192;
/// How many images a person keeps.
pub const MAX_BEZELS: usize = 16;

/// Decoding one at a time keeps a burst of big images from using up a small server.
static DECODE: Mutex<()> = Mutex::new(());

/// An image of a person's own for around the picture.
#[derive(Debug, Clone, Serialize)]
pub struct GameBezel {
    /// Its number.
    pub id: i64,
    /// What it's called.
    pub name: String,
    /// Width in pixels.
    pub width: i64,
    /// Height in pixels.
    pub height: i64,
    /// Bytes kept.
    pub size: i64,
    /// When it was added.
    #[serde(rename = "createdAt")]
    pub created_at: i64,
}

fn fail(e: impl std::fmt::Display) -> Fail {
    Fail::new(500, "PLAY500", e.to_string())
}

/// A person's folder of images.
pub fn bezel_dir(app: &App, user: i64) -> Result<PathBuf, Fail> {
    Ok(app.data_dir()?.join("bezels").join(format!("u{user}")))
}

fn bezel_file(app: &App, user: i64, id: i64) -> Result<PathBuf, Fail> {
    Ok(bezel_dir(app, user)?.join(format!("b{id}.png")))
}

/// A person's images.
pub fn game_bezels(app: &App, user: i64) -> Result<Vec<GameBezel>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st =
        c.prepare("SELECT id, name, width, height, size, created_at FROM wittyplay_bezels WHERE user_id = ? ORDER BY id").map_err(fail)?;
    st.query_map([user], |r| {
        Ok(GameBezel { id: r.get(0)?, name: r.get(1)?, width: r.get(2)?, height: r.get(3)?, size: r.get(4)?, created_at: r.get(5)? })
    })
    .and_then(|r| r.collect())
    .map_err(fail)
}

/// Decodes what a person sent and returns a clean PNG of it, with its size. Its size is checked
/// from the header before any pixel is decoded, so a small file claiming enormous pixels is refused.
pub fn reencode_image(b: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let h = image_header(b).ok_or("use a PNG, JPEG or WebP image")?;
    if h.width < 1
        || h.height < 1
        || h.width > MAX_BEZEL_SIDE
        || h.height > MAX_BEZEL_SIDE
        || u64::from(h.width) * u64::from(h.height) > MAX_BEZEL_PIXELS
    {
        return Err(format!("this image is too large: {} megapixels at most", MAX_BEZEL_PIXELS >> 20));
    }
    let _one_at_a_time = DECODE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(b), h.format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    r.limits(limits);
    let img = r.decode().map_err(|_| "this image is damaged".to_string())?;
    let rgba = img.to_rgba8();
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image_rgba(&rgba)
    .map_err(|e| e.to_string())?;
    Ok((out, h.width, h.height))
}

trait WriteRgba {
    fn write_image_rgba(self, img: &image::RgbaImage) -> image::ImageResult<()>;
}

impl<W: std::io::Write> WriteRgba for image::codecs::png::PngEncoder<W> {
    fn write_image_rgba(self, img: &image::RgbaImage) -> image::ImageResult<()> {
        use image::ImageEncoder;
        self.write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
    }
}

/// GET /game-bezels
pub fn do_list(app: &App, who: &Who) -> Done {
    Ok((200, json!(game_bezels(app, who.id)?)))
}

/// POST /game-bezels?name=: a picture. A Kids profile may bring its own images; a guest only looks.
pub fn do_add(app: &App, who: &Who, q: &[(String, String)], body: &[u8]) -> Done {
    if !who.admin && who.profile == "guest" {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    if game_bezels(app, who.id)?.len() >= MAX_BEZELS {
        return Err(Fail::new(409, "PLAY409", format!("you can keep {MAX_BEZELS} images at most; remove one first")));
    }
    let _slot = take_upload_slot()?;
    if body.len() > MAX_BEZEL_UPLOAD {
        return Err(Fail::new(413, "PLAY413", format!("this image is too large: {} MB at most", MAX_BEZEL_UPLOAD >> 20)));
    }
    let (clean, width, height) = reencode_image(body).map_err(|e| Fail::new(422, "PLAY422", e))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let name = clean_upload_name(first(q, "name").unwrap_or(""), "Image");
    let bid = {
        let db = app.db()?;
        let c = db.lock();
        c.execute(
            "INSERT INTO wittyplay_bezels(user_id, name, width, height, size, created_at) VALUES(?,?,?,?,?,?)",
            params![who.id, name, width, height, clean.len() as i64, now],
        )
        .map_err(fail)?;
        c.last_insert_rowid()
    };
    if let Err(e) = write_file_atomic(&bezel_file(app, who.id, bid)?, &clean) {
        let _ = app.db()?.lock().execute("DELETE FROM wittyplay_bezels WHERE id = ?", [bid]);
        return Err(fail(e));
    }
    Ok((201, json!({"id": bid, "bezels": game_bezels(app, who.id).unwrap_or_default()})))
}

/// GET /game-bezels/{bezel}: only ever the person's own.
pub fn do_image(app: &App, who: &Who, bezel: &str) -> Result<Response, Fail> {
    let bid = crate::web::path_int(bezel, "bezel").map_err(|_| Fail::not_found("not found"))?;
    let has =
        app.db()?.lock().query_row("SELECT 1 FROM wittyplay_bezels WHERE id = ? AND user_id = ?", params![bid, who.id], |_| Ok(())).is_ok();
    if !has {
        return Err(Fail::not_found("not found"));
    }
    let b = std::fs::read(bezel_file(app, who.id, bid)?).map_err(|_| Fail::not_found("not found"))?;
    let h = [
        (header::CONTENT_TYPE, "image/png"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        (header::CACHE_CONTROL, "private, max-age=3600"),
    ];
    Ok((StatusCode::OK, h, b).into_response())
}

/// DELETE /game-bezels/{bezel}
pub fn do_delete(app: &App, who: &Who, bezel: &str) -> Done {
    let bid = crate::web::path_int(bezel, "bezel").map_err(|_| Fail::not_found("not found"))?;
    let n = app.db()?.lock().execute("DELETE FROM wittyplay_bezels WHERE id = ? AND user_id = ?", params![bid, who.id]).map_err(fail)?;
    if n == 0 {
        return Err(Fail::not_found("not found"));
    }
    let _ = std::fs::remove_file(bezel_file(app, who.id, bid)?);
    super::options::forget_bezel(app, who.id, bid)?;
    Ok((200, json!({"ok": true})))
}

/// Takes an account's images away with the account.
pub fn forget_user(app: &App, user: i64) {
    if let Ok(d) = bezel_dir(app, user) {
        let _ = std::fs::remove_dir_all(d);
    }
}

async fn list(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_list(&app, &Who::of(&app, &cx)?)))
}
async fn add(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_add(&app, &Who::of(&app, &cx)?, &q, &body)))
}
async fn image(State(app): AppState, cx: Cx, Path(b): Path<String>) -> Result<Response, Problem> {
    Ok(do_image(&app, &Who::of(&app, &cx)?, &b).unwrap_or_else(IntoResponse::into_response))
}
async fn delete(State(app): AppState, cx: Cx, Path(b): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_delete(&app, &Who::of(&app, &cx)?, &b)))
}
