// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Giving a core the file it should open. An archive is unpacked in the run's own folder by the
//! same cache and boxed-in worker the server uses (`wittyplay-archive`); the original folder is
//! only ever read.

use std::path::Path;

use tokio_util::sync::CancellationToken;
use wittyplay_archive::{Cache, Lease, MAX_UNPACKED, is_archive};
use wittyplay_core::Console;

/// The file to open, and what keeps it there.
pub(crate) struct Unpacked {
    pub rom: String,
    // Dropped in this order: the claim on the game, then the cache, then what ran it.
    _hold: Option<(Lease, Cache, tokio::runtime::Runtime)>,
}

/// Returns the file a core should open: the game itself, or what is chosen from inside an archive,
/// unpacked into `dir`.
pub(crate) fn unpack(path: &str, console: &Console, dir: &Path) -> Result<Unpacked, String> {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !is_archive(&name) {
        return Ok(Unpacked { rom: path.to_string(), _hold: None });
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().map_err(|e| e.to_string())?;
    let cache = Cache::new(dir, || MAX_UNPACKED);
    let cancel = CancellationToken::new();
    let (rom, lease) = rt.block_on(cache.acquire(&cancel, Path::new(path), console)).map_err(|e| e.to_string())?;
    Ok(Unpacked { rom: rom.to_string_lossy().into_owned(), _hold: Some((lease, cache, rt)) })
}
