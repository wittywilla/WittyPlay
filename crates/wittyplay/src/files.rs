// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! File helpers shared by the routes that keep a person's files: files written whole or not at all, the places for
//! a file being read in, the room an account has left, the name of an upload and the header of a picture (Go's
//! api/background.go `writeFileAtomic`, api/patches.go `accountGameRoom` and api/cheats.go `takeUploadSlot`).

use crate::app::App;
use crate::web::Fail;
use std::path::Path;
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::LazyLock;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many files may be read in at once, across every route that takes an upload (Go's `importSlots`).
const IMPORT_SLOTS: usize = 2;

/// The places for a file being read in: one set for the whole process.
#[cfg(not(test))]
static IMPORTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(IMPORT_SLOTS)));

// Each test runs on a thread of its own, so each has its own places and tests that fill them don't meet.
#[cfg(test)]
thread_local! {
    static IMPORTS: Arc<Semaphore> = Arc::new(Semaphore::new(IMPORT_SLOTS));
}

/// What one account's imports and patches can bring the files it keeps for its games up to, across all of them.
pub const MAX_ACCOUNT_GAME_BYTES: u64 = 10 << 30;

/// Writes a file whole or not at all: to `<name>.part`, then renamed over the old one.
pub fn write_file_atomic(dst: &Path, b: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, dst).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// How much more a file written over the one at `path` adds: all of it for a new file.
pub fn growth(path: &Path, size: u64) -> i128 {
    match std::fs::metadata(path) {
        Ok(m) if !m.is_dir() => i128::from(size) - i128::from(m.len()),
        _ => i128::from(size),
    }
}

fn tree_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => tree_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Says whether an account has space for `size` more bytes of what it keeps for its games (409 when not).
pub fn account_game_room(app: &App, user: i64, size: i128) -> Result<(), Fail> {
    let dir = app.data_dir()?.join("saves").join(format!("u{user}"));
    let n = i128::from(tree_size(&dir)) + size;
    let limit = app.play.account_limit.load(std::sync::atomic::Ordering::Relaxed);
    if n <= i128::from(limit) {
        return Ok(());
    }
    Err(Fail::new(
        409,
        "PLAY409",
        format!("your saved games and patches have reached the {} GB this server allows for each person. Delete some first", limit >> 30),
    ))
}

/// Takes one of the places for a file being read in, or answers 503 (with a `Retry-After` of 10 seconds, which the
/// route adds) when they're all taken.
pub fn take_upload_slot() -> Result<OwnedSemaphorePermit, Fail> {
    #[cfg(not(test))]
    let slots = IMPORTS.clone();
    #[cfg(test)]
    let slots = IMPORTS.with(Arc::clone);
    slots
        .try_acquire_owned()
        .map_err(|_| Fail::new(503, "PLAY503", "other files are being imported right now. Try again in a moment"))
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
