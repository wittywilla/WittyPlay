// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Screenshots and short clips a person keeps of a game in its memories: looked at, named, shown to the house,
//! deleted, within a limit of space.

use super::AppState;
use super::play::session;
use crate::app::App;
use crate::gameitem::{game_number, item_console, personal_game};
use crate::play::game::{ROUTE_BASE, caller};
use crate::web::{Done, Fail, Who, done};
use bytes::Bytes;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;
use witty::{Cx, Problem};
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, header, post};
use wittyplay_core::folder::SafeDir;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/memories", get(memories))
        .route("/games/memories/space", get(space))
        .route("/games/{id}/clips", post(keep_clip))
        .route("/games/{id}/shots/{name}", get(get_shot).patch(change_shot).delete(delete_shot))
}

/// How many screenshots of one game a profile keeps; the oldest go first.
pub const SHOTS_KEPT: usize = 200;

/// The most one person's screenshots and clips take on the disk.
pub const MEMORY_LIMIT: u64 = 500 << 20;
/// The largest clip kept: a minute at a game's size is well under it.
pub const MAX_CLIP: usize = 32 << 20;
/// What is said about a game's memories: their names and who may see them.
const ABOUT: &str = "about.json";

/// A memory's name and whether the house may see it.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct About {
    /// The name the person gave it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Shown to everyone in the house.
    #[serde(default)]
    pub shared: bool,
    /// Whose it is, as the others are told.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
}

/// A kept clip's file name.
pub fn is_clip_name(n: &str) -> bool {
    [".webm", ".mp4"].iter().any(|e| n.strip_suffix(e).is_some_and(|d| (10..=19).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit())))
}

fn about(dir: &SafeDir) -> BTreeMap<String, About> {
    dir.read(ABOUT, 1 << 20).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn keep_about(dir: &SafeDir, all: &BTreeMap<String, About>) -> Result<(), Fail> {
    serde_json::to_vec(all).ok().and_then(|b| dir.write(ABOUT, &b).ok()).ok_or_else(|| Fail::new(500, "PLAY500", "That couldn’t be kept."))
}

/// The kept memories of one game: screenshots and clips, with their sizes.
fn kept_files(dir: &SafeDir) -> Vec<(String, u64)> {
    dir.files().into_iter().filter(|(n, _)| is_shot_name(n) || is_clip_name(n)).map(|(n, m)| (n, m.len())).collect()
}

/// The games a person has a folder of, with its shots folder.
fn shot_dirs(app: &App, user: i64) -> Vec<(i64, SafeDir)> {
    let Ok(root) = app.data_dir().map(|d| d.join("saves").join(format!("u{user}"))) else { return Vec::new() };
    let Ok(games) = std::fs::read_dir(&root) else { return Vec::new() };
    games
        .flatten()
        .filter_map(|e| {
            let item: i64 = e.file_name().to_str()?.strip_prefix('i')?.parse().ok().filter(|n| *n > 0)?;
            Some((item, SafeDir::open(&e.path()).ok()?.sub("shots").ok()?))
        })
        .collect()
}

/// What a person's screenshots and clips take, in bytes.
pub fn space_used(app: &App, user: i64) -> u64 {
    shot_dirs(app, user).iter().flat_map(|(_, d)| kept_files(d)).map(|(_, n)| n).sum()
}

fn room_for(app: &App, user: i64, more: usize) -> Result<(), Fail> {
    if space_used(app, user).saturating_add(more as u64) > MEMORY_LIMIT {
        return Err(Fail::new(409, "PLAY409", "Your memories are full (500 MB). Delete some in Memories and try again."));
    }
    Ok(())
}

/// The people other than this one who have saves here.
fn others(app: &App, user: i64) -> Vec<i64> {
    let Ok(d) = app.data_dir() else { return Vec::new() };
    let Ok(people) = std::fs::read_dir(d.join("saves")) else { return Vec::new() };
    people.flatten().filter_map(|e| e.file_name().to_str()?.strip_prefix('u')?.parse().ok()).filter(|n| *n != user).collect()
}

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

/// `GET /games/memories`: this person's screenshots, clips and saves, and what others in the house show, in every
/// game this person may still see, newest first.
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
    let shared: Vec<(i64, i64, SafeDir, BTreeMap<String, About>)> = others(app, who.id)
        .into_iter()
        .flat_map(|u| shot_dirs(app, u).into_iter().map(move |(item, dir)| (u, item, dir)))
        .filter_map(|(u, item, dir)| {
            let mut a = about(&dir);
            a.retain(|_, v| v.shared);
            (!a.is_empty()).then_some((u, item, dir, a))
        })
        .collect();
    let mut asked = games.clone();
    asked.extend(shared.iter().map(|s| s.1));
    asked.sort_unstable();
    asked.dedup();
    let seen = crate::sources::online::games_by_id(host, &asked).await?;
    let mut all: Vec<(i64, serde_json::Value)> = vec![];
    for (id, it) in &seen {
        if !games.contains(id) {
            continue;
        }
        let Ok(dir) = app.save_dir(who.id, *id) else { continue };
        let console = item_console(it);
        for s in super::saves::list_saves_in(&dir) {
            if (1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&s.slot) {
                let name = crate::sources::online::save_title(&s);
                all.push((s.updated_at, json!({"kind": "save", "item": id, "title": it.title, "console": console, "at": s.updated_at, "name": name, "slot": s.slot, "hasThumb": s.has_thumb})));
            }
        }
        let Ok(kept) = SafeDir::open(&dir).and_then(|d| d.sub("shots")) else { continue };
        let about = about(&kept);
        for (name, size) in kept_files(&kept) {
            let at = taken_at(&name);
            let a = about.get(&name).cloned().unwrap_or_default();
            all.push((at, json!({"kind": kind_of(&name), "item": id, "title": it.title, "console": console, "at": at, "name": name, "hasThumb": true, "called": a.title, "shared": a.shared, "size": size})));
        }
    }
    for (user, id, dir, about) in &shared {
        let Some(it) = seen.get(id) else { continue };
        for (name, size) in kept_files(dir) {
            let Some(a) = about.get(&name) else { continue };
            let at = taken_at(&name);
            all.push((at, json!({"kind": kind_of(&name), "item": id, "title": it.title, "console": item_console(it), "at": at, "name": name, "hasThumb": true, "called": a.title, "size": size, "of": user, "by": a.by})));
        }
    }
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Ok((200, all.into_iter().map(|(_, m)| m).collect::<Vec<_>>().into()))
}

fn taken_at(name: &str) -> i64 {
    name.split('.').next().and_then(|d| d.parse::<i64>().ok()).unwrap_or(0) / 1_000_000_000
}

fn kind_of(name: &str) -> &'static str {
    if is_clip_name(name) { "clip" } else { "shot" }
}

/// POST /games/{id}/clips: keeps a short recording of the game in the person's memories.
pub async fn do_keep_clip(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    let it = personal_game(host, game_number(id).ok_or_else(|| Fail::not_found("not found"))?).await?;
    let ext = match raw {
        [0x1a, 0x45, 0xdf, 0xa3, ..] => "webm",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "mp4",
        _ => return Err(Fail::new(422, "PLAY422", "That isn’t a clip that can be kept.")),
    };
    if raw.len() > MAX_CLIP {
        return Err(Fail::new(413, "PLAY413", "That clip is too long to keep. Record a shorter one."));
    }
    room_for(app, who.id, raw.len())?;
    let kept = || Fail::new(500, "PLAY500", "The clip couldn’t be kept.");
    let folder = SafeDir::create(&app.save_dir(who.id, it.id)?).and_then(|s| s.create_sub("shots")).map_err(|_| kept())?;
    let name = format!("{}.{ext}", wittyplay_stream::unix_nanos());
    folder.write(&name, raw).map_err(|_| kept())?;
    Ok((201, json!({"name": name, "itemId": it.id})))
}

/// PATCH /games/{id}/shots/{name}: names one of the person's own memories, or shows it to the house.
pub async fn do_change_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str, body: &serde_json::Value) -> Done {
    let dir = shot_folder(app, host, who, id, name, None).await.ok_or_else(|| Fail::not_found("not found"))?;
    let mut all = about(&dir);
    let a = all.entry(name.to_owned()).or_default();
    if let Some(t) = body["title"].as_str() {
        a.title = t.trim().chars().take(80).collect();
    }
    if let Some(on) = body["shared"].as_bool() {
        a.shared = on;
    }
    a.by = who.name.clone();
    keep_about(&dir, &all)?;
    Ok((200, json!({})))
}

async fn space(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(Ok((200, json!({"used": space_used(&app, who.id), "limit": MEMORY_LIMIT})))))
}

async fn keep_clip(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_keep_clip(&app, cx.host(), &who, &id, &raw).await))
}

async fn change_shot(
    witty::web::State(app): AppState,
    cx: Cx,
    Path((id, name)): Path<(String, String)>,
    raw: Bytes,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let body = serde_json::from_slice(&raw).unwrap_or_default();
    Ok(done(do_change_shot(&app, cx.host(), &who, &id, &name, &body).await))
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
    room_for(app, who.id, b.len())?;
    let folder = SafeDir::create(&save).and_then(|s| s.create_sub("shots")).map_err(|_| kept())?;
    let name = format!("{}.png", wittyplay_stream::unix_nanos());
    folder.write(&name, &b).map_err(|_| kept())?;
    for old in list_shots(&dir).into_iter().skip(SHOTS_KEPT) {
        let _ = folder.remove_file(&old.name);
    }
    // The address a client asks for it at, under the module's routes.
    Ok((201, json!({"name": name, "itemId": item, "url": format!("{ROUTE_BASE}/games/{item}/shots/{name}")})))
}

/// The folder holding a memory this person may look at: their own, or with `of` one that person shows the house.
async fn shot_folder(app: &App, host: &HostClient, who: &Who, id: &str, name: &str, of: Option<i64>) -> Option<SafeDir> {
    let it = personal_game(host, game_number(id)?).await.ok()?;
    if !is_shot_name(name) && !is_clip_name(name) {
        return None;
    }
    let owner = of.filter(|u| *u > 0).unwrap_or(who.id);
    let shots = SafeDir::open(&app.save_dir(owner, it.id).ok()?).ok()?.sub("shots").ok()?;
    if owner != who.id && !about(&shots).get(name).is_some_and(|a| a.shared) {
        return None;
    }
    shots.has(name).then_some(shots)
}

/// GET /games/{id}/shots/{name}: the picture or the clip.
pub async fn do_get_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str, of: Option<i64>) -> Result<Vec<u8>, Fail> {
    let dir = shot_folder(app, host, who, id, name, of).await.ok_or_else(|| Fail::not_found("not found"))?;
    let most = if is_clip_name(name) { MAX_CLIP as u64 } else { super::saves::MAX_PICTURE };
    dir.read(name, most).map_err(|_| Fail::not_found("not found"))
}

/// DELETE /games/{id}/shots/{name}: one of the person's own.
pub async fn do_delete_shot(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<(), Fail> {
    let dir = shot_folder(app, host, who, id, name, None).await.ok_or_else(|| Fail::not_found("not found"))?;
    dir.remove_file(name).map_err(|_| Fail::new(500, "PLAY500", "It couldn’t be deleted."))?;
    let mut all = about(&dir);
    if all.remove(name).is_some() {
        keep_about(&dir, &all)?;
    }
    Ok(())
}

async fn get_shot(
    witty::web::State(app): AppState,
    cx: Cx,
    Path((id, name)): Path<(String, String)>,
    witty::web::Query(q): witty::web::Query<Vec<(String, String)>>,
) -> Response {
    let who = match caller(&app, &cx) {
        Ok(w) => w,
        Err(f) => return f.into_response(),
    };
    let of = q.iter().find(|(k, _)| k == "of").and_then(|(_, v)| v.parse().ok());
    let kind = match name.rsplit('.').next() {
        Some("webm") => "video/webm",
        Some("mp4") => "video/mp4",
        _ => "image/png",
    };
    match do_get_shot(&app, cx.host(), &who, &id, &name, of).await {
        Ok(b) => {
            (StatusCode::OK, [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=86400")], b).into_response()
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

    #[test]
    fn clip_names_and_what_is_said() {
        assert!(is_clip_name("1800000000000000000.webm") && is_clip_name("1800000000.mp4"));
        assert!(!is_clip_name("1800000000.png") && !is_clip_name("../800000000.webm"));
        let d = tempfile::tempdir().unwrap();
        let dir = SafeDir::open(d.path()).unwrap();
        for n in ["1800000000.png", "1800000001.webm", "notes.txt"] {
            dir.write(n, b"12345").unwrap();
        }
        let mut all = BTreeMap::new();
        all.insert("1800000000.png".to_owned(), About { title: "The door".into(), shared: true, by: "Robin".into() });
        keep_about(&dir, &all).map_err(|f| f.message).unwrap();
        assert_eq!(about(&dir)["1800000000.png"].title, "The door");
        assert_eq!(kept_files(&dir).iter().map(|(_, n)| n).sum::<u64>(), 10);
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
