// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's own file for one game: their saves with pictures, battery save, screenshots, settings, controller
//! layout, cheats and play time. It is a `.wittyplay` of version 2 (read and written by `witty-format`), never
//! holds the game, a BIOS file or a key, and nothing is taken in before the person has seen what is in it. Cheats, core
//! options, picture settings and saves are in the format's own fields; what is only this person's is under
//! `extensions["wittyplay.mine"]`.

use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Query, Response, Router, get, post};
use witty_format::{Package, WITTYPLAY};
use wittyplay_core::folder::SafeDir;
use wittyplay_stream::control::{MAX_SLOT, SlotMeta, keep_battery, slot_name};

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
/// The most screenshots in one file.
const MAX_SHOTS: usize = 100;
/// The battery save's member.
const BATTERY: &str = "saves/battery.srm";
const MINE: &str = "wittyplay.mine";

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/{id}/mine/file", get(export))
        .route("/games/{id}/mine/look", post(look))
        .route("/games/{id}/mine/take", post(take))
}

/// What is only this person's: the file's `extensions["wittyplay.mine"]`, left out of a copy to share.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Mine {
    seconds: i64,
    plays: i64,
    #[serde(rename = "lastPlayed")]
    last_played: i64,
    favourite: bool,
    note: String,
    /// Their settings for this game that the format has no field for.
    settings: Option<Layer>,
    /// Their controller layout for the console: kind, key and data.
    layout: Vec<(String, String, String)>,
    /// The members that hold their screenshots.
    shots: Vec<String>,
}

/// A save state of the file.
struct State {
    slot: i32,
    meta: SlotMeta,
    /// The member with the state.
    file: String,
    /// The member with its picture.
    image: Option<String>,
}

/// The file, read.
struct Read_ {
    title: String,
    console: String,
    /// When it was made, in Unix seconds.
    made: i64,
    mine: Mine,
    cheats: Vec<Value>,
    /// Their settings for this game, from the format's fields and their own.
    settings: Option<Layer>,
    /// In slot order.
    states: Vec<State>,
    battery: Option<String>,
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

/// Takes out of the settings what the format has its own `play` fields for.
fn to_play(layer: &mut Layer) -> Map<String, Value> {
    let mut play = Map::new();
    if let Some(on) = layer.values.get("display.integer").and_then(Value::as_bool) {
        layer.values.remove("display.integer");
        play.insert("integerScaling".into(), on.into());
    }
    if let Some(turn) = layer.values.get("display.rotate").and_then(Value::as_str).and_then(|t| t.parse::<u16>().ok()) {
        layer.values.remove("display.rotate");
        play.insert("rotation".into(), turn.into());
    }
    if let Some(Value::String(shape)) = layer.values.remove("display.aspect") {
        // The format's word for the shape the game itself says.
        play.insert("aspectRatio".into(), if shape == "original" { "core".into() } else { shape.into() });
    }
    // What the format can't hold stays with the rest of the settings.
    let mut options = Map::new();
    layer.core_options.retain(|k, v| {
        let fits = options.len() < 300 && v.chars().count() <= 200;
        if fits {
            options.insert(k.clone(), v.clone().into());
        }
        !fits
    });
    if !options.is_empty() {
        play.insert("coreOptions".into(), options.into());
    }
    play
}

/// Puts the `play` fields back among the settings.
fn from_play(play: Option<&Value>, layer: &mut Layer) {
    let Some(play) = play else { return };
    if let Some(on) = play["integerScaling"].as_bool() {
        layer.values.insert("display.integer".into(), on.into());
    }
    if let Some(turn) = play["rotation"].as_u64() {
        layer.values.insert("display.rotate".into(), turn.to_string().into());
    }
    if let Some(shape) = play["aspectRatio"].as_str() {
        layer.values.insert("display.aspect".into(), if shape == "core" { "original" } else { shape }.into());
    }
    for (k, v) in play["coreOptions"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            layer.core_options.insert(k.clone(), v.into());
        }
    }
}

fn moment(secs: i64) -> Option<String> {
    (secs > 0).then(|| jiff::Timestamp::from_second(secs).ok()).flatten().map(|t| t.to_string())
}

fn seconds_of(moment: &Value) -> i64 {
    moment.as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()).map_or(0, |t| t.as_second())
}

/// Adds a member if there is room left for it and the format takes it.
fn add(p: &mut Package, room: &mut usize, name: &str, data: Option<Vec<u8>>) -> bool {
    let Some(data) = data.filter(|d| d.len() <= *room) else { return false };
    let len = data.len();
    let added = p.add_file(name, data).is_ok();
    if added {
        *room -= len;
    }
    added
}

/// GET /games/{id}/mine/file: everything this person has of this game.
pub async fn do_export(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<(Vec<u8>, String), Fail> {
    let it = personal_game(host, route_game(id)?).await?;
    let meta = game_meta(app, who.id, it.id)?;
    let mut layer = game_layer(app, who.id, "", it.id).unwrap_or_default();
    let dir = app.save_dir(who.id, it.id)?;
    let mut p = Package::new(&WITTYPLAY);
    let mut room = MAX_CONTENT;
    let mut saves = Vec::new();
    if add(&mut p, &mut room, BATTERY, read_in(&dir, "save.srm", MAX_IMPORT_SRM as u64)) {
        saves.push(json!({"id": "battery", "kind": "battery", "file": BATTERY, "version": "v1"}));
    }
    for (slot, name) in slots() {
        let file = format!("saves/{name}.state");
        if !add(&mut p, &mut room, &file, read_in(&dir, &format!("{name}.state"), MAX_CONTENT as u64)) {
            continue;
        }
        let about: SlotMeta =
            read_in(&dir, &format!("{name}.json"), 4096).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut save = json!({"id": name, "kind": "state", "file": file, "version": "v1", "slot": slot});
        if !about.core.is_empty() {
            save["core"] = about.core.chars().take(200).collect::<String>().into();
        }
        if !about.name.is_empty() {
            save["label"] = about.name.chars().take(200).collect::<String>().into();
        }
        if let Some(at) = moment(about.at) {
            save["at"] = at.into();
        }
        let image = format!("images/states/{name}.png");
        if add(&mut p, &mut room, &image, read_in(&dir, &format!("{name}.png"), crate::api::saves::MAX_PICTURE)) {
            save["image"] = image.into();
        }
        saves.push(save);
    }
    let mut shots = Vec::new();
    if let Ok(found) = std::fs::read_dir(dir.join("shots")) {
        let mut names: Vec<String> = found.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".png")).collect();
        names.sort();
        let from = dir.join("shots");
        for n in names.into_iter().rev().take(MAX_SHOTS) {
            let member = format!("images/shots/{n}");
            if add(&mut p, &mut room, &member, read_in(&from, &n, crate::api::saves::MAX_PICTURE)) {
                shots.push(member);
            }
        }
    }
    let play = to_play(&mut layer);
    let mine = Mine {
        seconds: meta.seconds,
        plays: meta.plays,
        last_played: meta.last_played,
        favourite: meta.favourite,
        note: meta.note.clone(),
        settings: (!layer.is_empty()).then_some(layer),
        layout: layout_of(app, who.id, &it.console)?,
        shots,
    };
    let cheats: Vec<Value> = meta.cheats.iter().filter_map(|c| serde_json::to_value(c).ok()).collect();
    let fail = |e: &dyn std::fmt::Display| Fail::new(500, "PLAY500", e.to_string());
    let mine = serde_json::to_value(mine).map_err(|e| fail(&e))?;
    p.change(|m| {
        m.insert("work".into(), json!({"title": it.title.chars().take(200).collect::<String>()}));
        let mut record = json!({"makers": [{"id": "wittyplay", "kind": "program", "name": "WittyPlay"}]});
        if let Some(made) = moment(app.play.now() / 1000) {
            record["created"] = made.into();
        }
        m.insert("record".into(), record);
        m.insert("details".into(), json!({"console": it.console}));
        if !play.is_empty() {
            m.insert("play".into(), play.into());
        }
        if !cheats.is_empty() {
            m.insert("cheats".into(), cheats.into());
        }
        if !saves.is_empty() {
            m.insert("versions".into(), json!([{"id": "v1"}]));
            m.insert("saves".into(), saves.into());
        }
        m.insert("extensions".into(), json!({ MINE: mine }));
    })
    .map_err(|e| fail(&e))?;
    let out = p.to_bytes().map_err(|e| fail(&e))?;
    Ok((out, format!("{}.wittyplay", download_name(&it.title, "my-saves"))))
}

/// Reads a file someone gave. Only what the manifest names in the ways this knows is used.
fn open(raw: &[u8]) -> Result<Read_, Fail> {
    if raw.len() > MAX_GAME_FILE {
        return Err(Fail::new(413, "PLAY413", format!("this file is too large: {} MB at most", MAX_GAME_FILE >> 20)));
    }
    let mut p = Package::load(raw).map_err(|_| bad("this is not a WittyPlay game file, or it is damaged"))?;
    if p.doc.format != &WITTYPLAY {
        return Err(bad("this is not a WittyPlay game file"));
    }
    let files = std::mem::take(&mut p.files);
    if files.values().map(Vec::len).sum::<usize>() > MAX_CONTENT {
        return Err(bad("this file unpacks to too much"));
    }
    let doc = &p.doc;
    let mine = doc
        .manifest
        .get("extensions")
        .and_then(|e| e.get(MINE))
        .cloned()
        .ok_or_else(|| bad("this .wittyplay describes a game, not someone's saves: an administrator adds it on the game's page"))?;
    let mine: Mine = serde_json::from_value(mine).map_err(|_| bad("this file is damaged"))?;
    let text = |place: &str| doc.get(place).and_then(Value::as_str).unwrap_or_default().to_owned();
    let cheats = doc
        .entries("/cheats")
        .into_iter()
        .map(|(_, c)| {
            json!({
                "label": c.get("label").and_then(Value::as_str).unwrap_or_default(),
                "code": c.get("code").and_then(Value::as_str).unwrap_or_default(),
                "enabled": c.get("enabled").and_then(Value::as_bool).unwrap_or_default(),
            })
        })
        .collect();
    let mut settings = mine.settings.clone().unwrap_or_default();
    from_play(doc.get("/play"), &mut settings);
    let (mut states, mut battery) = (BTreeMap::new(), None);
    for (_, save) in doc.entries("/saves") {
        let of = |key: &str| save.get(key).and_then(Value::as_str);
        let Some(file) = of("file").filter(|f| files.contains_key(*f)) else { continue };
        match of("kind") {
            Some("battery") => {
                battery.get_or_insert_with(|| file.to_owned());
            }
            Some("state") => {
                let slot = save.get("slot").and_then(Value::as_u64).and_then(|n| i32::try_from(n).ok());
                let Some(slot) = slot.filter(|n| slot_name(*n).is_ok()) else { continue };
                let meta = SlotMeta {
                    core: of("core").unwrap_or_default().to_owned(),
                    at: save.get("at").map_or(0, seconds_of),
                    name: of("label").unwrap_or_default().to_owned(),
                };
                let image = of("image").filter(|i| files.contains_key(*i)).map(str::to_owned);
                states.entry(slot).or_insert(State { slot, meta, file: file.to_owned(), image });
            }
            _ => {}
        }
    }
    Ok(Read_ {
        title: text("/work/title"),
        console: text("/details/console"),
        made: doc.get("/record/created").map_or(0, seconds_of),
        mine,
        cheats,
        settings: (!settings.is_empty()).then_some(settings),
        states: states.into_values().collect(),
        battery,
        files,
    })
}

/// The slot each save of the file goes into: its own if free, else the first free numbered one.
fn placing<'a>(dir: &FsPath, f: &'a Read_) -> Vec<(&'a State, Option<String>, &'static str)> {
    let mut used: Vec<String> = slots().map(|(_, n)| n).filter(|n| dir.join(format!("{n}.state")).exists()).collect();
    let mut out = Vec::new();
    for state in &f.states {
        let Ok(name) = slot_name(state.slot) else { continue };
        let here = read_in(dir, &format!("{name}.state"), MAX_CONTENT as u64);
        let (dest, will) = if here.as_ref() == f.files.get(&state.file) {
            (None, "same")
        } else if !used.contains(&name) {
            (Some(name), "new")
        } else if let Some((_, free)) = slots().skip(1).find(|(_, n)| !used.contains(n)) {
            // The automatic save here is what Continue opens: it stays.
            (Some(free), "moved")
        } else {
            (None, "no room")
        };
        if let Some(d) = &dest {
            used.push(d.clone());
        }
        out.push((state, dest, will));
    }
    out
}

fn same_console(f: &Read_, it: &Game) -> Result<(), Fail> {
    if f.console != it.console {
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
        .map(|(s, _, will)| SaveSeen { slot: s.slot, name: s.meta.name.clone(), at: s.meta.at, picture: s.image.is_some(), will })
        .collect();
    let mut warnings = Vec::new();
    if f.title != it.title {
        let t: String = f.title.chars().take(80).collect();
        warnings.push(format!("This was saved from {t}. If that is a different game, its saves will not load."));
    }
    Ok((
        200,
        json!({
            "title": f.title, "made": f.made, "saves": saves,
            "battery": f.battery.is_some(),
            "shots": shots_of(&f).count(),
            "cheats": f.cheats.len(),
            "settings": f.settings.is_some(),
            "layout": !f.mine.layout.is_empty(),
            "seconds": f.mine.seconds, "plays": f.mine.plays,
            "warnings": warnings,
        }),
    ))
}

/// The screenshots of the file, each with the name it is kept under.
fn shots_of(f: &Read_) -> impl Iterator<Item = (&str, &Vec<u8>)> {
    f.mine.shots.iter().take(MAX_SHOTS).filter_map(|member| {
        let name = member.strip_prefix("images/shots/").filter(|n| n.ends_with(".png") && !n.contains('/') && !n.starts_with('.'))?;
        Some((name, f.files.get(member)?))
    })
}

/// POST /games/{id}/mine/take?parts=saves,battery,shots,settings,layout,cheats,time: takes in the parts asked for.
/// Saves already here are never written over; the battery save replaced is listed with the saves.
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
        for (state, dest, _) in placing(&dir, &f) {
            let Some(dest) = dest else { continue };
            let Some(data) = f.files.get(&state.file) else { continue };
            if dest == "auto" {
                // Continue now opens this state, which brings an in-game save of its own with it.
                keep_battery(&dir).map_err(io)?;
            }
            put(&format!("{dest}.state"), data)?;
            let about = &state.meta;
            if about.core.is_empty() && about.name.is_empty() && about.at == 0 {
                let _ = folder.remove_file(&format!("{dest}.json"));
            } else {
                let about = serde_json::to_vec(about).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
                put(&format!("{dest}.json"), &about)?;
            }
            match state.image.as_ref().and_then(|i| f.files.get(i)) {
                Some(b) => put(&format!("{dest}.png"), b)?,
                None => {
                    let _ = folder.remove_file(&format!("{dest}.png"));
                }
            }
            *taken.entry("saves").or_default() += 1;
        }
    }
    if has("battery")
        && let Some(b) = f.battery.as_ref().and_then(|m| f.files.get(m)).filter(|b| !b.is_empty() && b.len() <= MAX_IMPORT_SRM)
    {
        keep_battery(&dir).map_err(io)?;
        put("save.srm", b)?;
        taken.insert("battery", 1);
    }
    if has("shots") {
        let shots = SafeDir::create(&dir.join("shots")).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
        for (name, data) in shots_of(&f) {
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
        && let Some(layer) = f.settings.clone()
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
    if has("cheats") && !f.cheats.is_empty() {
        let body = json!({"cheats": f.cheats}).to_string();
        super::cheats::do_put(app, host, who, id, body.as_bytes()).await?;
        taken.insert("cheats", f.cheats.len());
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
        std::fs::write(dir.join("state-1.json"), br#"{"core":"snes9x","at":1700000000,"name":"Cave"}"#).unwrap();
        let mut set = Layer::default();
        set.values.insert("display.aspect".into(), json!("original"));
        set.values.insert("display.integer".into(), json!(true));
        set.values.insert("display.rotate".into(), json!("90"));
        set_game_layer(&app, 3, "", 7, &set).unwrap();
        let (file, name) = do_export(&app, &host, &ann, "7").await.unwrap();
        assert!(name.ends_with(".wittyplay"), "{name}");

        let theirs = app.save_dir(4, 7).unwrap();
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("state-1.state"), b"ben's state").unwrap();
        let (_, seen) = do_look(&app, &host, &ben, "7", &file).await.unwrap();
        assert!(seen["battery"] == true && seen["saves"][0]["will"] == "moved", "{seen}");
        assert!(!theirs.join("save.srm").exists(), "looking changed something");
        assert!(seen["saves"][0]["name"] == "Cave" && seen["saves"][0]["at"] == 1_700_000_000_i64 && seen["settings"] == true, "{seen}");
        let shared = Package::load(&file).unwrap();
        assert!(shared.doc.report.problems.is_empty() && shared.doc.report.hints.is_empty(), "{:?}", shared.doc.report);
        assert_eq!(shared.doc.manifest["play"], json!({"integerScaling": true, "rotation": 90, "aspectRatio": "core"}));

        let q = [("parts".to_string(), "saves,battery,settings,time".to_string())];
        let (_, took) = do_take(&app, &host, &ben, "7", &q, &file).await.unwrap();
        assert_eq!(took["taken"]["saves"], 1, "{took}");
        assert_eq!(std::fs::read(theirs.join("state-1.state")).unwrap(), b"ben's state");
        assert_eq!(std::fs::read(theirs.join("state-2.state")).unwrap(), b"ann's state");
        assert_eq!(std::fs::read(theirs.join("save.srm")).unwrap(), b"ann's battery");
        let about: SlotMeta = serde_json::from_slice(&std::fs::read(theirs.join("state-2.json")).unwrap()).unwrap();
        assert_eq!((about.core.as_str(), about.name.as_str(), about.at), ("snes9x", "Cave", 1_700_000_000));
        assert_eq!(game_layer(&app, 4, "", 7).unwrap().values, set.values);

        assert_eq!(do_look(&app, &host, &ben, "8", &file).await.unwrap_err().status, 422, "another console");
        assert_eq!(do_look(&app, &host, &ben, "7", b"not a file").await.unwrap_err().status, 422);
    }
}
