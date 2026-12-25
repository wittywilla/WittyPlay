// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's own file for one game: their saves with pictures, battery save, screenshots, settings, controller
//! layout, cheats and play time. It is a `.wittyplay` archive (the game's own part is under `mine/`), never holds the
//! game, a BIOS file or a key, and nothing is taken in before the person has seen what is in it.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write as _};
use std::path::Path as FsPath;
use std::sync::Arc;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Query, Response, Router, get, post};
use wittyplay_core::folder::SafeDir;
use wittyplay_stream::control::{MAX_SLOT, SlotMeta, slot_name};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::AppState;
use super::options::{game_layer, set_game_layer};
use super::play::{download_name, session_for};
use super::saves::{MAX_IMPORT_SRM, failed, file_reply, save_room};
use crate::app::App;
use crate::files::{account_game_room, growth, take_upload_slot};
use crate::gameitem::{Game, personal_game, route_game};
use crate::personal::{game_meta, set_game_meta_column};
use crate::play::game::{caller, only_looks};
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use wittyplay_core::settings::Layer;

/// The largest file taken in.
pub const MAX_GAME_FILE: usize = 96 << 20;
/// The most that goes into, or comes out of, one file.
const MAX_CONTENT: usize = 90 << 20;
const MANIFEST: &str = "manifest.json";
const MINE: &str = "wittyplay.mine";

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/{id}/mine/file", get(export))
        .route("/games/{id}/mine/look", post(look))
        .route("/games/{id}/mine/take", post(take))
}

/// What the file says about itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Mine {
    title: String,
    console: String,
    /// When it was made, in Unix seconds.
    made: i64,
    seconds: i64,
    plays: i64,
    #[serde(rename = "lastPlayed")]
    last_played: i64,
    favourite: bool,
    note: String,
    cheats: Vec<Value>,
    /// This person's settings for this game.
    settings: Option<Layer>,
    /// Their controller layout for the console: kind, key and data.
    layout: Vec<(String, String, String)>,
}

/// The file, read.
struct Read_ {
    mine: Mine,
    files: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Serialize)]
struct SaveSeen {
    slot: i32,
    name: String,
    at: i64,
    picture: bool,
    /// What happens to it: "new", "same" (already here) or "moved" (into another free slot).
    will: &'static str,
}

fn bad(msg: &str) -> Fail {
    Fail::new(422, "PLAY422", msg)
}

fn layout_of(app: &App, user: i64, console: &str) -> Result<Vec<(String, String, String)>, Fail> {
    let db = app.db()?;
    let conn = db.lock();
    let fail = |e: rusqlite::Error| Fail::new(500, "PLAY500", e.to_string());
    let mut q = conn
        .prepare("SELECT kind, key, data FROM wittyplay_controls WHERE user_id = ? AND console = ? ORDER BY kind, key")
        .map_err(fail)?;
    let rows = q.query_map(params![user, console], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(fail)?;
    rows.collect::<Result<_, _>>().map_err(fail)
}

/// The file names a slot has beside each other, and whether it is a numbered or the automatic one.
fn slots() -> impl Iterator<Item = (i32, String)> {
    (0..=MAX_SLOT).filter_map(|n| slot_name(n).ok().map(|name| (n, name)))
}

fn read_in(dir: &FsPath, name: &str, max: u64) -> Option<Vec<u8>> {
    SafeDir::open(dir).ok()?.read(name, max).ok()
}

/// GET /games/{id}/mine/file: everything this person has of this game.
pub async fn do_export(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<(Vec<u8>, String), Fail> {
    let it = personal_game(host, route_game(id)?).await?;
    let meta = game_meta(app, who.id, it.id)?;
    let layer = game_layer(app, who.id, "", it.id).unwrap_or_default();
    let mine = Mine {
        title: it.title.clone(),
        console: it.console.clone(),
        made: app.play.now() / 1000,
        seconds: meta.seconds,
        plays: meta.plays,
        last_played: meta.last_played,
        favourite: meta.favourite,
        note: meta.note.clone(),
        cheats: meta.cheats.iter().filter_map(|c| serde_json::to_value(c).ok()).collect(),
        settings: (!layer.is_empty()).then_some(layer),
        layout: layout_of(app, who.id, &it.console)?,
    };
    let dir = app.save_dir(who.id, it.id)?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut room = MAX_CONTENT;
    let mut add = |name: String, data: Option<Vec<u8>>| {
        if let Some(d) = data.filter(|d| d.len() <= room) {
            room -= d.len();
            files.push((name, d));
        }
    };
    add("mine/save.srm".into(), read_in(&dir, "save.srm", MAX_IMPORT_SRM as u64));
    for (_, name) in slots() {
        let state = read_in(&dir, &format!("{name}.state"), MAX_CONTENT as u64);
        if state.is_none() {
            continue;
        }
        add(format!("mine/saves/{name}.state"), state);
        add(format!("mine/saves/{name}.json"), read_in(&dir, &format!("{name}.json"), 4096));
        add(format!("mine/saves/{name}.png"), read_in(&dir, &format!("{name}.png"), crate::api::saves::MAX_PICTURE));
    }
    if let Ok(shots) = std::fs::read_dir(dir.join("shots")) {
        let mut names: Vec<String> = shots.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".png")).collect();
        names.sort();
        let shots = dir.join("shots");
        for n in names.into_iter().rev().take(100) {
            add(format!("mine/shots/{n}"), read_in(&shots, &n, crate::api::saves::MAX_PICTURE));
        }
    }
    let manifest = json!({
        "wittyplay": 2,
        "name": format!("{}: my saves", it.title.chars().take(150).collect::<String>()),
        "generator": "WittyPlay",
        "extensions": { MINE: mine },
    });
    let fail = |e: &dyn std::fmt::Display| Fail::new(500, "PLAY500", e.to_string());
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in std::iter::once((MANIFEST.to_string(), serde_json::to_vec(&manifest).map_err(|e| fail(&e))?)).chain(files) {
        z.start_file(name, opts).map_err(|e| fail(&e))?;
        z.write_all(&data).map_err(|e| fail(&e))?;
    }
    let out = z.finish().map_err(|e| fail(&e))?.into_inner();
    Ok((out, format!("{}.wittyplay", download_name(&it.title, "my-saves"))))
}

/// Reads a file someone gave, keeping only the members this knows.
fn open(raw: &[u8]) -> Result<Read_, Fail> {
    if raw.len() > MAX_GAME_FILE {
        return Err(Fail::new(413, "PLAY413", format!("this file is too large: {} MB at most", MAX_GAME_FILE >> 20)));
    }
    let mut z = ZipArchive::new(Cursor::new(raw)).map_err(|_| bad("this is not a WittyPlay game file"))?;
    if z.len() > 700 {
        return Err(bad("this file holds too much to be a game file"));
    }
    let (mut manifest, mut files, mut total) = (None, BTreeMap::new(), 0usize);
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|_| bad("this file is damaged"))?;
        let Ok(name) = f.name().map(|n| n.into_owned()) else { continue };
        let known = name == MANIFEST
            || name == "mine/save.srm"
            || slots().any(|(_, s)| ["state", "json", "png"].iter().any(|x| name == format!("mine/saves/{s}.{x}")))
            || name.strip_prefix("mine/shots/").is_some_and(|n| n.ends_with(".png") && !n.contains(['/', '\\']) && !n.starts_with('.'));
        if !known {
            continue;
        }
        let mut b = Vec::new();
        (&mut f).take((MAX_CONTENT - total) as u64 + 1).read_to_end(&mut b).map_err(|_| bad("this file is damaged"))?;
        total += b.len();
        if total > MAX_CONTENT {
            return Err(bad("this file unpacks to too much"));
        }
        if name == MANIFEST {
            manifest = Some(b);
        } else {
            files.insert(name, b);
        }
    }
    let doc: Value = serde_json::from_slice(&manifest.ok_or_else(|| bad("this is not a WittyPlay game file"))?)
        .map_err(|_| bad("this file is damaged"))?;
    let mine = doc["extensions"].get(MINE).cloned().ok_or_else(|| {
        bad("this .wittyplay describes a game, not someone's saves: an administrator adds it on the game's page")
    })?;
    let mine: Mine = serde_json::from_value(mine).map_err(|_| bad("this file is damaged"))?;
    Ok(Read_ { mine, files })
}

/// The slot each save of the file goes into: its own if free, else the first free numbered one.
fn placing(dir: &FsPath, f: &Read_) -> Vec<(i32, String, Option<String>, &'static str)> {
    let mut used: Vec<String> = slots().map(|(_, n)| n).filter(|n| dir.join(format!("{n}.state")).exists()).collect();
    let mut out = Vec::new();
    for (slot, name) in slots() {
        let Some(data) = f.files.get(&format!("mine/saves/{name}.state")) else { continue };
        let here = read_in(dir, &format!("{name}.state"), MAX_CONTENT as u64);
        let (dest, will) = if here.as_ref() == Some(data) {
            (None, "same")
        } else if !used.contains(&name) {
            (Some(name.clone()), "new")
        } else if let Some((_, free)) = slots().skip(1).find(|(_, n)| !used.contains(n)) {
            // The automatic save here is what Continue opens: it stays.
            (Some(free), "moved")
        } else {
            (None, "no room")
        };
        if let Some(d) = &dest {
            used.push(d.clone());
        }
        out.push((slot, name, dest, will));
    }
    out
}

fn same_console(f: &Read_, it: &Game) -> Result<(), Fail> {
    if f.mine.console != it.console {
        return Err(bad("this file is from a game of another console"));
    }
    Ok(())
}

/// POST /games/{id}/mine/look: what a file holds and what taking it in would do. Nothing changes.
pub async fn do_look(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    let it = personal_game(host, route_game(id)?).await?;
    let _slot = take_upload_slot()?;
    let f = open(raw)?;
    same_console(&f, &it)?;
    let dir = app.save_dir(who.id, it.id)?;
    let saves: Vec<SaveSeen> = placing(&dir, &f)
        .into_iter()
        .map(|(slot, name, _, will)| {
            let meta: SlotMeta =
                f.files.get(&format!("mine/saves/{name}.json")).and_then(|b| serde_json::from_slice(b).ok()).unwrap_or_default();
            SaveSeen { slot, name: meta.name, at: meta.at, picture: f.files.contains_key(&format!("mine/saves/{name}.png")), will }
        })
        .collect();
    let mut warnings = Vec::new();
    if f.mine.title != it.title {
        let t: String = f.mine.title.chars().take(80).collect();
        warnings.push(format!("This was saved from {t}. If that is a different game, its saves will not load."));
    }
    let settings = f.mine.settings.as_ref().and_then(|s| serde_json::to_value(s).ok());
    Ok((
        200,
        json!({
            "title": f.mine.title, "made": f.mine.made, "saves": saves,
            "battery": f.files.contains_key("mine/save.srm"),
            "shots": f.files.keys().filter(|k| k.starts_with("mine/shots/")).count(),
            "cheats": f.mine.cheats.len(),
            "settings": settings.is_some(),
            "layout": !f.mine.layout.is_empty(),
            "seconds": f.mine.seconds, "plays": f.mine.plays,
            "warnings": warnings,
        }),
    ))
}

/// POST /games/{id}/mine/take?parts=saves,battery,shots,settings,layout,cheats,time: takes in the parts asked for.
/// Saves already here are never written over; a battery save is kept beside the new one.
pub async fn do_take(app: &App, host: &HostClient, who: &Who, id: &str, q: &[(String, String)], raw: &[u8]) -> Done {
    if only_looks(who) {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    let it = personal_game(host, route_game(id)?).await?;
    if session_for(app, who.id, it.id).is_some() {
        return Err(Fail::new(409, "PLAY409", "leave the game first: it would write over this"));
    }
    let _slot = take_upload_slot()?;
    let f = open(raw)?;
    same_console(&f, &it)?;
    let parts: Vec<&str> = first(q, "parts").unwrap_or("").split(',').collect();
    let has = |p: &str| parts.contains(&p);
    let dir = app.save_dir(who.id, it.id)?;
    let folder = SafeDir::create(&dir).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let io = |e: std::io::Error| Fail::new(500, "PLAY500", e.to_string());
    // Writes one file of the save folder, inside this person's room.
    let put = |name: &str, data: &[u8]| -> Result<(), Fail> {
        let path = dir.join(name);
        if !save_room(&dir, data.len() as u64, &path) {
            return Err(Fail::new(409, "PLAY409", wittyplay_stream::Error::SaveFull.to_string()));
        }
        account_game_room(app, who.id, growth(&path, data.len() as u64))?;
        folder.write(name, data).map_err(io)
    };
    let mut taken = BTreeMap::<&str, usize>::new();
    if has("saves") {
        for (_, name, dest, _) in placing(&dir, &f) {
            let Some(dest) = dest else { continue };
            let Some(data) = f.files.get(&format!("mine/saves/{name}.state")) else { continue };
            put(&format!("{dest}.state"), data)?;
            for ext in ["json", "png"] {
                match f.files.get(&format!("mine/saves/{name}.{ext}")) {
                    Some(b) => put(&format!("{dest}.{ext}"), b)?,
                    None => {
                        let _ = folder.remove_file(&format!("{dest}.{ext}"));
                    }
                }
            }
            *taken.entry("saves").or_default() += 1;
        }
    }
    if has("battery")
        && let Some(b) = f.files.get("mine/save.srm").filter(|b| !b.is_empty() && b.len() <= MAX_IMPORT_SRM)
    {
        if let Ok(old) = folder.read("save.srm", MAX_IMPORT_SRM as u64)
            && old != *b
        {
            let _ = folder.write("save.srm.bak", &old);
        }
        put("save.srm", b)?;
        taken.insert("battery", 1);
    }
    if has("shots") {
        let shots = SafeDir::create(&dir.join("shots")).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
        for (name, data) in f.files.iter().filter_map(|(k, v)| Some((k.strip_prefix("mine/shots/")?, v))) {
            let path = dir.join("shots").join(name);
            if path.exists() || !data.starts_with(b"\x89PNG") {
                continue;
            }
            account_game_room(app, who.id, growth(&path, data.len() as u64))?;
            shots.write(name, data).map_err(io)?;
            *taken.entry("shots").or_default() += 1;
        }
    }
    if has("settings")
        && let Some(layer) = f.mine.settings.clone()
    {
        // Through the same checks a change on the settings page passes.
        let mut kept = Layer::default();
        let all = serde_json::to_value(&layer).unwrap_or(Value::Null);
        let values: BTreeMap<String, Value> = serde_json::from_value(all["settings"].clone()).unwrap_or_default();
        let options: BTreeMap<String, Option<String>> = serde_json::from_value(all["coreOptions"].clone()).unwrap_or_default();
        let _ = kept.patch(&values, &options);
        set_game_layer(app, who.id, "", it.id, &kept).map_err(|e| Fail::new(500, "PLAY500", e.message))?;
        taken.insert("settings", 1);
    }
    if has("layout") && !f.mine.layout.is_empty() {
        for (kind, key, data) in &f.mine.layout {
            // Each row as the controls page would send it, so that it is checked the same way. A touch layout is
            // kept under "device/orientation".
            let data: Value = serde_json::from_str(data).map_err(|_| bad("the controller layout is damaged"))?;
            let (key, orientation) = key.split_once('/').unwrap_or((key, ""));
            let body = json!({"kind": kind, "key": key, "orientation": orientation, "data": data}).to_string();
            super::controls::do_put(app, who, &it.console, body.as_bytes())?;
        }
        taken.insert("layout", f.mine.layout.len());
    }
    if has("cheats") && !f.mine.cheats.is_empty() {
        let body = json!({"cheats": f.mine.cheats}).to_string();
        super::cheats::do_put(app, host, who, id, body.as_bytes()).await?;
        taken.insert("cheats", f.mine.cheats.len());
    }
    if has("time") {
        // The larger of the two, so that taking a file in twice doesn't count the time twice.
        set_game_meta_column(app, who.id, it.id, "favourite", &(f.mine.favourite || game_meta(app, who.id, it.id)?.favourite))?;
        let db = app.db()?;
        db.lock()
            .execute(
                "UPDATE wittyplay_game_meta SET seconds = MAX(seconds, ?), plays = MAX(plays, ?), last_played = MAX(last_played, ?)
                 WHERE user_id = ? AND item_id = ?",
                params![f.mine.seconds.max(0), f.mine.plays.max(0), f.mine.last_played.clamp(0, app.play.now() / 1000), who.id, it.id],
            )
            .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
        if !f.mine.note.is_empty() && game_meta(app, who.id, it.id)?.note.is_empty() {
            let note: String = f.mine.note.chars().take(2000).collect();
            set_game_meta_column(app, who.id, it.id, "note", &note)?;
        }
        taken.insert("time", 1);
    }
    Ok((200, json!({"taken": taken})))
}

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn export(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    match do_export(&app, cx.host(), &who, &id).await {
        Ok((b, name)) => file_reply(b, &name),
        Err(f) => failed(f),
    }
}

async fn look(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_look(&app, cx.host(), &who, &id, &raw).await)
}

async fn take(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    raw: Bytes,
) -> Response {
    let who = signed_in!(app, cx);
    done(do_take(&app, cx.host(), &who, &id, &q, &raw).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::testkit::{game, setup};

    fn person(id: i64) -> Who {
        Who { id, profile: "adult".into(), ..Default::default() }
    }

    /// One person's file goes to another: they see it first, nothing of theirs is written over, and a file of another
    /// console or one that isn't a game file is refused.
    #[tokio::test]
    async fn a_game_file_goes_from_one_person_to_another() {
        let (_d, _s, app, host, _live) = setup(vec![game(7, "snes", "/games/a.sfc"), game(8, "nes", "/games/b.nes")]).await;
        let (ann, ben) = (person(3), person(4));
        let dir = app.save_dir(3, 7).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state-1.state"), b"ann's state").unwrap();
        std::fs::write(dir.join("save.srm"), b"ann's battery").unwrap();
        let (file, name) = do_export(&app, &host, &ann, "7").await.unwrap();
        assert!(name.ends_with(".wittyplay"), "{name}");

        let theirs = app.save_dir(4, 7).unwrap();
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("state-1.state"), b"ben's state").unwrap();
        let (_, seen) = do_look(&app, &host, &ben, "7", &file).await.unwrap();
        assert!(seen["battery"] == true && seen["saves"][0]["will"] == "moved", "{seen}");
        assert!(!theirs.join("save.srm").exists(), "looking changed something");

        let q = [("parts".to_string(), "saves,battery,time".to_string())];
        let (_, took) = do_take(&app, &host, &ben, "7", &q, &file).await.unwrap();
        assert_eq!(took["taken"]["saves"], 1, "{took}");
        assert_eq!(std::fs::read(theirs.join("state-1.state")).unwrap(), b"ben's state");
        assert_eq!(std::fs::read(theirs.join("state-2.state")).unwrap(), b"ann's state");
        assert_eq!(std::fs::read(theirs.join("save.srm")).unwrap(), b"ann's battery");

        assert_eq!(do_look(&app, &host, &ben, "8", &file).await.unwrap_err().status, 422, "another console");
        assert_eq!(do_look(&app, &host, &ben, "7", b"not a file").await.unwrap_err().status, 422);
    }
}
