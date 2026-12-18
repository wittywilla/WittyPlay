// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Screenshots a person keeps of a game in its memories (Go's api/rooms.go: `handlePlayScreenshotKeep`,
//! `handleGameShot`, `handleGameShotDelete`).

use super::AppState;
use super::play::session;
use crate::app::App;
use crate::gameitem::{game_number, personal_game};
use crate::play::game::{ROUTE_BASE, caller};
use crate::web::{Done, Fail, Who};
use serde_json::json;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, header};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/{id}/shots/{name}", get(get_shot).delete(delete_shot))
}

/// How many screenshots of one game a profile keeps; the oldest go first.
pub const SHOTS_KEPT: usize = 200;

/// A kept screenshot's file name: the moment it was taken, and its extension.
pub fn is_shot_name(n: &str) -> bool {
    n.strip_suffix(".png").is_some_and(|d| (10..=19).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
}

/// One kept screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptShot {
    /// Its file name.
    pub name: String,
    /// When it was taken, in seconds.
    pub taken: i64,
}

/// A game's kept screenshots, newest first (Go's `listShots`).
pub fn list_shots(dir: &FsPath) -> Vec<KeptShot> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<KeptShot> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_shot_name(n))
        .map(|n| {
            let taken = n.trim_end_matches(".png").parse::<i64>().unwrap_or(0) / 1_000_000_000;
            KeptShot { name: n, taken }
        })
        .collect();
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

/// POST /play/{sid}/screenshot: keeps a screenshot of the host's game in its memories.
pub fn do_keep_screenshot(app: &App, who: &Who, sid: &str) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let b = s.screenshot().map_err(|e| Fail::new(409, "PLAY409", e.to_string()))?;
    if png::Decoder::new(std::io::Cursor::new(&b)).read_info().is_err() {
        return Err(Fail::new(409, "PLAY409", "The game gave no picture to keep."));
    }
    let item = s.info().item_id;
    let dir = app.save_dir(who.id, item)?.join("shots");
    let kept = || Fail::new(500, "PLAY500", "The screenshot couldn’t be kept.");
    std::fs::create_dir_all(&dir).map_err(|_| kept())?;
    let name = format!("{}.png", wittyplay_stream::unix_nanos());
    write_private(&dir.join(&name), &b).map_err(|_| kept())?;
    for old in list_shots(&dir).into_iter().skip(SHOTS_KEPT) {
        let _ = std::fs::remove_file(dir.join(old.name));
    }
    // The address a client asks for it at, under the module's routes.
    Ok((201, json!({"name": name, "itemId": item, "url": format!("{ROUTE_BASE}/games/{item}/shots/{name}")})))
}

fn write_private(path: &FsPath, b: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(b)
}

/// One of the profile's kept screenshots of a game it may see, or `None` (Go's `shotPath`).
async fn shot_path(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Option<PathBuf> {
    let it = personal_game(host, game_number(id)?).await.ok()?;
    if !is_shot_name(name) {
        return None;
    }
    let p = app.save_dir(who.id, it.id).ok()?.join("shots").join(name);
    p.is_file().then_some(p)
}

/// GET /games/{id}/shots/{name}: the picture.
pub async fn do_get_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<Vec<u8>, Fail> {
    let p = shot_path(app, host, who, id, name).await.ok_or_else(|| Fail::not_found("not found"))?;
    std::fs::read(p).map_err(|_| Fail::not_found("not found"))
}

/// DELETE /games/{id}/shots/{name}.
pub async fn do_delete_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<(), Fail> {
    let p = shot_path(app, host, who, id, name).await.ok_or_else(|| Fail::not_found("not found"))?;
    std::fs::remove_file(p).map_err(|_| Fail::new(500, "PLAY500", "The screenshot couldn’t be deleted."))
}

async fn get_shot(witty::web::State(app): AppState, cx: Cx, Path((id, name)): Path<(String, String)>) -> Response {
    let who = match caller(&app, &cx) {
        Ok(w) => w,
        Err(f) => return f.into_response(),
    };
    match do_get_shot(&app, cx.host(), &who, &id, &name).await {
        Ok(b) => {
            (StatusCode::OK, [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=86400")], b).into_response()
        }
        Err(f) => f.into_response(),
    }
}

async fn delete_shot(witty::web::State(app): AppState, cx: Cx, Path((id, name)): Path<(String, String)>) -> Response {
    let who = match caller(&app, &cx) {
        Ok(w) => w,
        Err(f) => return f.into_response(),
    };
    match do_delete_shot(&app, cx.host(), &who, &id, &name).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(f) => f.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a moment's digits and `.png` name a kept screenshot.
    #[test]
    fn shot_names() {
        assert!(is_shot_name("1800000000000000000.png"));
        assert!(is_shot_name("1800000000.png"));
        assert!(!is_shot_name("180000000.png"), "too short");
        assert!(!is_shot_name("1800000000.jpg"));
        assert!(!is_shot_name("../1800000000.png"));
        assert!(!is_shot_name("18000000000000000000.png"), "too long");
    }

    /// Kept screenshots are listed newest first, with when each was taken, and only real names count.
    #[test]
    fn shots_listed_newest_first() {
        let d = tempfile::tempdir().unwrap();
        for n in ["1700000000000000000.png", "1800000000000000000.png", "notes.txt", "12.png"] {
            std::fs::write(d.path().join(n), b"x").unwrap();
        }
        let l = list_shots(d.path());
        assert_eq!(l.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["1800000000000000000.png", "1700000000000000000.png"]);
        assert_eq!(l[0].taken, 1_800_000_000);
        assert!(list_shots(&d.path().join("nothing")).is_empty());
    }
}
