// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Screenshots a person keeps of a game in its memories.

use super::AppState;
use super::play::session;
use crate::app::App;
use crate::gameitem::{game_number, item_console, personal_game};
use crate::play::game::{ROUTE_BASE, caller};
use crate::web::{Done, Fail, Who, done};
use serde_json::json;
use std::path::Path as FsPath;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, header};
use witty::{Cx, Problem};
use wittyplay_core::folder::SafeDir;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/memories", get(memories)).route("/games/{id}/shots/{name}", get(get_shot).delete(delete_shot))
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

/// A game's kept screenshots, newest first.
pub fn list_shots(dir: &FsPath) -> Vec<KeptShot> {
    let Ok(dir) = SafeDir::open(dir) else { return Vec::new() };
    let mut out: Vec<KeptShot> = dir
        .files()
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| is_shot_name(n))
        .map(|n| {
            let taken = n.trim_end_matches(".png").parse::<i64>().unwrap_or(0) / 1_000_000_000;
            KeptShot { name: n, taken }
        })
        .collect();
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

/// `GET /games/memories`: this person's kept screenshots and saves, in every game they may still see, newest first.
pub async fn do_memories(app: &App, host: &HostClient, who: &Who) -> Done {
    let games: Vec<i64> = app
        .data_dir()
        .ok()
        .and_then(|d| std::fs::read_dir(d.join("saves").join(format!("u{}", who.id))).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix('i')?.parse::<i64>().ok())
        .filter(|n| *n > 0)
        .collect();
    let seen = crate::sources::online::games_by_id(host, &games).await?;
    let mut all: Vec<(i64, serde_json::Value)> = vec![];
    for (id, it) in &seen {
        let Ok(dir) = app.save_dir(who.id, *id) else { continue };
        let console = item_console(it);
        for s in super::saves::list_saves_in(&dir) {
            if (1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&s.slot) {
                let name = crate::sources::online::save_title(&s);
                all.push((s.updated_at, json!({"kind": "save", "item": id, "title": it.title, "console": console, "at": s.updated_at, "name": name, "slot": s.slot, "hasThumb": s.has_thumb})));
            }
        }
        for s in list_shots(&dir.join("shots")) {
            all.push((
                s.taken,
                json!({"kind": "shot", "item": id, "title": it.title, "console": console, "at": s.taken, "name": s.name, "hasThumb": true}),
            ));
        }
    }
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Ok((200, all.into_iter().map(|(_, m)| m).collect::<Vec<_>>().into()))
}

async fn memories(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_memories(&app, cx.host(), &who).await))
}

/// POST /play/{sid}/screenshot: keeps a screenshot of the host's game in its memories.
pub fn do_keep_screenshot(app: &App, who: &Who, sid: &str) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let b = s.screenshot().map_err(|e| Fail::new(409, "PLAY409", e.to_string()))?;
    if png::Decoder::new(std::io::Cursor::new(&b)).read_info().is_err() {
        return Err(Fail::new(409, "PLAY409", "The game gave no picture to keep."));
    }
    let item = s.info().item_id;
    let save = app.save_dir(who.id, item)?;
    let dir = save.join("shots");
    let kept = || Fail::new(500, "PLAY500", "The screenshot couldn’t be kept.");
    let folder = SafeDir::create(&save).and_then(|s| s.create_sub("shots")).map_err(|_| kept())?;
    let name = format!("{}.png", wittyplay_stream::unix_nanos());
    folder.write(&name, &b).map_err(|_| kept())?;
    for old in list_shots(&dir).into_iter().skip(SHOTS_KEPT) {
        let _ = folder.remove_file(&old.name);
    }
    // The address a client asks for it at, under the module's routes.
    Ok((201, json!({"name": name, "itemId": item, "url": format!("{ROUTE_BASE}/games/{item}/shots/{name}")})))
}

/// One of the profile's kept screenshots of a game it may see, or `None`.
async fn shot_folder(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Option<SafeDir> {
    let it = personal_game(host, game_number(id)?).await.ok()?;
    if !is_shot_name(name) {
        return None;
    }
    let shots = SafeDir::open(&app.save_dir(who.id, it.id).ok()?).ok()?.sub("shots").ok()?;
    shots.has(name).then_some(shots)
}

/// GET /games/{id}/shots/{name}: the picture.
pub async fn do_get_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<Vec<u8>, Fail> {
    let dir = shot_folder(app, host, who, id, name).await.ok_or_else(|| Fail::not_found("not found"))?;
    dir.read(name, super::saves::MAX_PICTURE).map_err(|_| Fail::not_found("not found"))
}

/// DELETE /games/{id}/shots/{name}.
pub async fn do_delete_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<(), Fail> {
    let dir = shot_folder(app, host, who, id, name).await.ok_or_else(|| Fail::not_found("not found"))?;
    dir.remove_file(name).map_err(|_| Fail::new(500, "PLAY500", "The screenshot couldn’t be deleted."))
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
