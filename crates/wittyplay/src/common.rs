// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small things the settings and page routes share: the places for files being read in, files
//! written whole or not at all, a person's own folders, and the game a route names.

use crate::app::App;
use crate::web::Fail;
use serde::Serializer;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use witty::host::{GetItemParams, HostClient, Item};

/// How many files may be read in at once (Go's importSlots).
static IMPORT_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));

/// Takes one of the places for a file being read in, or refuses with 503 when they're all taken.
pub fn take_upload_slot() -> Result<OwnedSemaphorePermit, Fail> {
    IMPORT_SLOTS
        .clone()
        .try_acquire_owned()
        .map_err(|_| Fail::new(503, "PLAY503", "other files are being imported right now. Try again in a moment"))
}

/// Writes a file whole or not at all: a `.part` beside it, then a rename.
pub fn write_file_atomic(dst: &Path, b: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, dst).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// A person's file name made safe to show: only ever a label, as files are kept under numbers.
pub fn clean_upload_name(name: &str, fallback: &str) -> String {
    let name = name.replace('\\', "/");
    let base = name.rsplit('/').next().unwrap_or("");
    let kept: String = base.chars().filter(|c| c.is_alphanumeric() || " ._()[]-".contains(*c)).collect();
    let mut name = kept.trim().to_string();
    if name.len() > 120 {
        let mut n = 120;
        while !name.is_char_boundary(n) {
            n -= 1;
        }
        name.truncate(n);
    }
    if name.is_empty() || name == "." { fallback.to_string() } else { name }
}

/// Reads a JSON body of at most `most` bytes; anything else is 400 with `msg` (as Go's readJSON on
/// a capped body).
pub fn read_json<T: DeserializeOwned>(b: &[u8], most: usize, msg: &str) -> Result<T, Fail> {
    if b.len() > most {
        return Err(Fail::bad(msg));
    }
    serde_json::Deserializer::from_slice(b).into_iter::<T>().next().and_then(Result::ok).ok_or_else(|| Fail::bad(msg))
}

/// A float written as Go's encoding/json does: a whole number has no decimal point.
pub fn go_f64<S: Serializer>(f: &f64, s: S) -> Result<S::Ok, S::Error> {
    if f.fract() == 0.0 && f.abs() < 1e15 { s.serialize_i64(*f as i64) } else { s.serialize_f64(*f) }
}

/// 1 or 0.
pub fn bool_int(v: bool) -> i64 {
    i64::from(v)
}

/// The console a game item is for (Go's itemConsole): the `console` facet the scan filled in.
pub fn item_console(it: &Item) -> String {
    ["wittyplay.console", "console"].iter().find_map(|k| it.fields.get(*k).and_then(|v| v.as_str())).unwrap_or("").to_string()
}

/// A game the person asking may see, from the server (Go's visibleGame).
pub async fn visible_game(host: &HostClient, id: i64) -> Result<Item, Fail> {
    let it = host.get_item(&id.to_string(), &GetItemParams::default()).await?;
    if it.kind != "game" {
        return Err(Fail::not_found("not a game"));
    }
    Ok(it)
}

/// A game's number, which the server gave as text.
pub fn item_number(it: &Item) -> i64 {
    it.id.parse().unwrap_or(0)
}

/// The consoles this server plays (Go's console): a hidden one (the test core's) only when testing.
pub fn console_known(id: &str) -> bool {
    match wittyplay_core::consoles::by_id(id) {
        Some(c) => !c.hidden || testing_games(),
        None => false,
    }
}

/// Whether the test console is offered.
pub fn testing_games() -> bool {
    std::env::var("WMS_GAMING_TESTCORE").as_deref() == Ok("1")
}

impl App {
    /// The module's data folder, or 503.
    pub fn data_dir(&self) -> Result<&Path, Fail> {
        self.dir.as_deref().ok_or_else(Fail::unavailable)
    }

    /// One account's folder for one game: built only from numbers (Go's personGameDir). Saves, the
    /// battery save and the person's patches live in it.
    pub fn person_game_dir(&self, user: i64, item: i64) -> Result<PathBuf, Fail> {
        Ok(self.data_dir()?.join("saves").join(format!("u{user}")).join(format!("i{item}")))
    }
}

/// The game a `/games/{id}/...` route names, if the person may see it (Go's personalGame).
pub async fn personal_game(host: &HostClient, id: i64) -> Result<Item, Fail> {
    visible_game(host, id).await.map_err(|_| Fail::not_found("not found"))
}

/// What a picture someone sent is, read from its header before any pixel is decoded.
pub struct Header {
    /// `png`, `jpeg` or `webp`.
    pub format: image::ImageFormat,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Reads a picture's header: its format and size, or `None` when it isn't a PNG, JPEG or WebP.
pub fn image_header(b: &[u8]) -> Option<Header> {
    let r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?;
    let format = r.format()?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP) {
        return None;
    }
    let (width, height) = r.into_dimensions().ok()?;
    Some(Header { format, width, height })
}
