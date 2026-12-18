// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small file helpers shared by the routes that keep a person's files (Go's api/background.go `writeFileAtomic`,
//! api/patches.go `accountGameRoom` and api/cheats.go `takeUploadSlot`).

use crate::app::App;
use crate::web::Fail;
use std::path::Path;
use tokio::sync::OwnedSemaphorePermit;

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
pub fn take_upload_slot(app: &App) -> Result<OwnedSemaphorePermit, Fail> {
    app.play
        .imports
        .clone()
        .try_acquire_owned()
        .map_err(|_| Fail::new(503, "PLAY503", "other files are being imported right now. Try again in a moment"))
}
