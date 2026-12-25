// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's saves of a game: its save states, their pictures, and its battery save, all in the person's folder for
//! it.

use super::AppState;
use super::play::{download_name, session_for};
use crate::app::App;
use crate::files::{account_game_room, growth, take_upload_slot};
use crate::gameitem::{personal_game, route_game};
use crate::play::game::{caller, only_looks};
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path as FsPath;
use std::sync::Arc;
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, header};
use wittyplay_core::folder::SafeDir;
use wittyplay_stream::Error as StreamError;
use wittyplay_stream::control::{
    MAX_SAVE_BYTES, MAX_SLOT, SLOT_BATTERY_FIRST, SLOT_BATTERY_LAST, SLOT_PREV_AUTO_LAST, SlotMeta, battery_copy_name, keep_battery,
    name_slot, slot_name,
};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/{id}/saves", get(list_saves))
        .route("/games/{id}/saves/{slot}", witty::web::patch(rename_save).delete(delete_save))
        .route("/games/{id}/saves/{slot}/thumb", get(save_thumb))
        .route("/games/{id}/saves/{slot}/use", witty::web::post(use_save))
        .route("/games/{id}/saves/{slot}/file", get(export_save).put(import_save))
        .route("/games/{id}/battery", get(export_battery).put(import_battery))
}

/// A save state of a game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveSlot {
    /// Its slot.
    pub slot: i32,
    /// When it was written, in Unix seconds.
    #[serde(rename = "updatedAt")]
    pub updated_at: i64,
    /// Its size.
    pub size: u64,
    /// There is a picture of it.
    #[serde(rename = "hasThumb")]
    pub has_thumb: bool,
    /// The core that made it, when known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub core: String,
    /// The name the person gave it, if they did.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// "battery" for an earlier battery (in-game) save set aside; empty for a save state.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

/// The largest picture of a save or a screenshot that is read back.
pub const MAX_PICTURE: u64 = 32 << 20;

/// A game's saves in a profile's folder: one look at the folder, rather than asking after every slot there could be.
pub fn list_saves_in(dir: &FsPath) -> Vec<SaveSlot> {
    let found: HashMap<String, _> = SafeDir::open(dir).map(|d| d.files().into_iter().collect()).unwrap_or_default();
    let mut out = Vec::new();
    for slot in 0..=SLOT_PREV_AUTO_LAST {
        let Ok(name) = slot_name(slot) else { continue };
        let Some(st) = found.get(&format!("{name}.state")) else { continue };
        let meta = slot_meta(dir, &name);
        let updated =
            st.modified().ok().and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        out.push(SaveSlot {
            slot,
            updated_at: updated,
            size: st.len(),
            has_thumb: found.contains_key(&format!("{name}.png")),
            core: meta.core,
            name: meta.name,
            kind: String::new(),
        });
    }
    out
}

/// The earlier battery saves set aside in a game's folder.
pub fn list_battery_copies(dir: &FsPath) -> Vec<SaveSlot> {
    let Ok(folder) = SafeDir::open(dir) else { return Vec::new() };
    (SLOT_BATTERY_FIRST..=SLOT_BATTERY_LAST)
        .filter_map(|slot| {
            let st = folder.metadata(&battery_copy_name(slot)?).ok()?;
            let at = st.modified().ok().and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok());
            Some(SaveSlot {
                slot,
                updated_at: at.map_or(0, |d| d.as_secs() as i64),
                size: st.len(),
                has_thumb: false,
                core: String::new(),
                name: String::new(),
                kind: "battery".into(),
            })
        })
        .collect()
}

/// The note beside a save: the core that made it and the name it was given.
pub fn slot_meta(dir: &FsPath, name: &str) -> SlotMeta {
    match SafeDir::open(dir).and_then(|d| d.read(&format!("{name}.json"), 4096)) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(_) => SlotMeta::default(),
    }
}

/// A route's `{slot}` as a slot's file name; `None` for anything that isn't one.
fn slot_of(s: &str) -> Option<String> {
    s.parse::<i32>().ok().and_then(|n| slot_name(n).ok())
}

fn slot_in_range(s: &str) -> Option<i32> {
    s.parse::<i32>().ok().filter(|n| (1..=MAX_SLOT).contains(n))
}

/// GET /games/{id}/saves.
pub async fn do_list_saves(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let it = personal_game(host, route_game(id)?).await?;
    let dir = app.save_dir(who.id, it.id)?;
    let mut list = list_saves_in(&dir);
    list.extend(list_battery_copies(&dir));
    Ok((200, serde_json::to_value(list).unwrap_or_default()))
}

/// GET /games/{id}/saves/{slot}/thumb: the picture kept with a save state.
pub async fn do_save_thumb(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str) -> Result<Vec<u8>, Fail> {
    let it = personal_game(host, route_game(id)?).await?;
    let name = slot_of(slot).ok_or_else(|| Fail::not_found("not found"))?;
    SafeDir::open(&app.save_dir(who.id, it.id)?)
        .and_then(|d| d.read(&format!("{name}.png"), MAX_PICTURE))
        .map_err(|_| Fail::not_found("not found"))
}

/// PATCH /games/{id}/saves/{slot}: names a save state, or takes its name away: `{"name": "..."}`.
pub async fn do_rename_save(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str, raw: &[u8]) -> Done {
    let it = personal_game(host, route_game(id)?).await?;
    let Some(slot) = slot_in_range(slot) else {
        return Err(Fail::bad(format!("only slots 1 to {MAX_SLOT} can be named")));
    };
    #[derive(Deserialize)]
    struct B {
        name: Option<String>,
    }
    let b: B = body(raw, 1 << 20).map_err(|_| Fail::bad(r#"the body must be {"name": "..."}"#))?;
    let Some(name) = b.name else { return Err(Fail::bad(r#"the body must be {"name": "..."}"#)) };
    let dir = app.save_dir(who.id, it.id)?;
    match name_slot(&dir, slot, &name) {
        Ok(()) => {}
        Err(StreamError::NoSlot) => return Err(Fail::not_found("there's no save in that slot")),
        Err(e @ StreamError::SlotNameTooLong) => return Err(Fail::bad(e.to_string())),
        Err(e) => return Err(Fail::new(500, "PLAY500", e.to_string())),
    }
    list_saves_in(&dir)
        .into_iter()
        .find(|s| s.slot == slot)
        .map(|s| (200, serde_json::to_value(s).unwrap_or_default()))
        .ok_or_else(|| Fail::not_found("there's no save in that slot"))
}

/// DELETE /games/{id}/saves/{slot}.
pub async fn do_delete_save(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str) -> Done {
    let it = personal_game(host, route_game(id)?).await?;
    let dir = app.save_dir(who.id, it.id)?;
    let dir = SafeDir::open(&dir).map_err(|_| Fail::not_found("not found"))?;
    if let Some(copy) = slot.parse().ok().and_then(battery_copy_name) {
        dir.remove_file(&copy).map_err(|_| Fail::not_found("not found"))?;
        return Ok((200, json!({"ok": true})));
    }
    let name = slot_of(slot).ok_or_else(|| Fail::not_found("not found"))?;
    let _ = dir.remove_file(&format!("{name}.png"));
    let _ = dir.remove_file(&format!("{name}.json"));
    dir.remove_file(&format!("{name}.state")).map_err(|_| Fail::not_found("not found"))?;
    Ok((200, json!({"ok": true})))
}

// ---------------------------------------------------------------- a state out and back in

/// A state file on its way out carries a header saying where it came from, so an import can check it arrived
/// whole. Plain state files from elsewhere are accepted too: a state is only ever read by a core in its sandbox.
pub const STATE_FILE_MAGIC: &[u8] = b"WPSTATE1";
/// The largest state file an import takes.
pub const MAX_IMPORT_STATE: usize = 256 << 20;
/// The largest battery save an import takes.
pub const MAX_IMPORT_SRM: usize = 64 << 20;
/// The largest header of a state file.
pub const MAX_STATE_HEADER: usize = 4 << 10;

/// What a state file says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateHeader {
    /// The console of the game it was saved from.
    pub console: String,
    /// The core that made it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub core: String,
    /// The game's title.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When, in Unix seconds.
    pub at: i64,
    /// The state's size.
    pub size: i64,
    /// Its CRC-32.
    pub crc32: u32,
}

/// Reads an exported state, checking everything it says. A file without the header is taken as a plain state,
/// which no header could vouch for anyway.
pub fn parse_state_file(b: &[u8]) -> Result<(&[u8], Option<StateHeader>), String> {
    let Some(rest) = b.strip_prefix(STATE_FILE_MAGIC) else { return Ok((b, None)) };
    if rest.len() < 4 {
        return Err("this state file is cut short".into());
    }
    let n = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
    if n > MAX_STATE_HEADER || n > rest.len() - 4 {
        return Err("this state file's header is damaged".into());
    }
    let h: StateHeader = serde_json::from_slice(&rest[4..4 + n]).map_err(|_| "this state file's header is damaged".to_string())?;
    let body = &rest[4 + n..];
    if body.len() as i64 != h.size {
        return Err("this state file is cut short".into());
    }
    if crc32fast::hash(body) != h.crc32 {
        return Err("this state file is damaged: its checksum doesn't match".into());
    }
    Ok((body, Some(h)))
}

/// Says whether a person has space for a file in a game's folder. `replacing` is the file this one takes the
/// place of: it's counted only for what it adds.
pub fn save_room(dir: &FsPath, size: u64, replacing: &FsPath) -> bool {
    let add = growth(replacing, size);
    let Ok(rd) = std::fs::read_dir(dir) else { return true };
    let n: u64 = rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| !m.is_dir()).map(|m| m.len()).sum();
    i128::from(n) + add <= i128::from(MAX_SAVE_BYTES)
}

/// GET /games/{id}/saves/{slot}/file: a state to keep, with its header; and the name it is downloaded as.
pub async fn do_export_save(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str) -> Result<(Vec<u8>, String), Fail> {
    let it = personal_game(host, route_game(id)?).await?;
    let dir = app.save_dir(who.id, it.id)?;
    let folder = SafeDir::open(&dir).map_err(|_| Fail::not_found("not found"))?;
    if let Some(copy) = slot.parse().ok().and_then(battery_copy_name) {
        let data = folder.read(&copy, MAX_IMPORT_SRM as u64).map_err(|_| Fail::not_found("not found"))?;
        return Ok((data, format!("{}.srm", download_name(&it.title, "earlier-save"))));
    }
    let name = slot_of(slot).ok_or_else(|| Fail::not_found("not found"))?;
    let file = format!("{name}.state");
    let st = folder.metadata(&file).map_err(|_| Fail::not_found("not found"))?;
    let data = folder.read(&file, wittyplay_ipc::MAX_BLOB as u64).map_err(|_| Fail::not_found("not found"))?;
    let at = st.modified().ok().and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    let h = serde_json::to_vec(&StateHeader {
        console: it.console.clone(),
        core: slot_meta(&dir, &name).core,
        title: it.title.clone(),
        at,
        size: data.len() as i64,
        crc32: crc32fast::hash(&data),
    })
    .map_err(|e| Fail::failed("WittyPlay can't write that", e))?;
    let mut out = Vec::with_capacity(STATE_FILE_MAGIC.len() + 4 + h.len() + data.len());
    out.extend_from_slice(STATE_FILE_MAGIC);
    out.extend_from_slice(&(h.len() as u32).to_le_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(&data);
    Ok((out, format!("{}.wpstate", download_name(&it.title, &name))))
}

fn too_large(mb: usize) -> Fail {
    Fail::new(413, "PLAY413", format!("this file is too large: {mb} MB at most"))
}

/// PUT /games/{id}/saves/{slot}/file: puts a state from a file into a slot.
pub async fn do_import_save(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str, raw: &[u8]) -> Done {
    if only_looks(who) {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    let it = personal_game(host, route_game(id)?).await?;
    let Some(slot) = slot_in_range(slot) else {
        return Err(Fail::bad(format!("a state can be imported into slots 1 to {MAX_SLOT}")));
    };
    let name = slot_name(slot).map_err(|e| Fail::bad(e.to_string()))?;
    let _slot = take_upload_slot()?;
    if raw.len() > MAX_IMPORT_STATE {
        return Err(too_large(MAX_IMPORT_STATE >> 20));
    }
    let (data, hdr) = parse_state_file(raw).map_err(|e| Fail::new(422, "PLAY422", e))?;
    if data.is_empty() {
        return Err(Fail::new(422, "PLAY422", "this file is empty"));
    }
    let mut warning = String::new();
    match &hdr {
        None => warning = "This file has no header to check. If it came from a different core or game, it won’t load.".into(),
        Some(h) if h.console != it.console => return Err(Fail::new(422, "PLAY422", "this state is from another console's game")),
        Some(h) if h.title != it.title => {
            let t: String = h.title.chars().take(80).collect();
            warning = format!("This state was saved from {t}. If that’s a different game, it won’t load.");
        }
        Some(_) => {}
    }
    let dir = app.save_dir(who.id, it.id)?;
    let folder = SafeDir::create(&dir).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let file = dir.join(format!("{name}.state"));
    if !save_room(&dir, data.len() as u64, &file) {
        return Err(Fail::new(409, "PLAY409", StreamError::SaveFull.to_string()));
    }
    account_game_room(app, who.id, growth(&file, data.len() as u64))?;
    folder.write(&format!("{name}.state"), data).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let _ = folder.remove_file(&format!("{name}.png")); // the old picture isn't of this
    let core = hdr.map(|h| h.core).unwrap_or_default();
    if let Ok(meta) = serde_json::to_vec(&SlotMeta { core, ..SlotMeta::default() }) {
        let _ = folder.write(&format!("{name}.json"), &meta);
    }
    Ok((200, json!({"ok": true, "warning": warning})))
}

// ---------------------------------------------------------------- the battery save

/// GET /games/{id}/battery: the battery save, and the name it is downloaded as.
pub async fn do_export_battery(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<(Vec<u8>, String), Fail> {
    let it = personal_game(host, route_game(id)?).await?;
    let data = SafeDir::open(&app.save_dir(who.id, it.id)?)
        .and_then(|d| d.read("save.srm", MAX_IMPORT_SRM as u64))
        .map_err(|_| Fail::not_found("this game has no battery save yet"))?;
    Ok((data, format!("{}.srm", download_name(&it.title, "save"))))
}

/// PUT /games/{id}/battery: replaces a game's battery save. It's refused while that person is playing it, because
/// the running game would write over it anyway. The old one is set aside, listed with the saves.
pub async fn do_import_battery(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    if only_looks(who) {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    let it = personal_game(host, route_game(id)?).await?;
    if session_for(app, who.id, it.id).is_some() {
        return Err(Fail::new(409, "PLAY409", "leave the game first: it would write over this"));
    }
    let _slot = take_upload_slot()?;
    if raw.len() > MAX_IMPORT_SRM {
        return Err(too_large(MAX_IMPORT_SRM >> 20));
    }
    if raw.is_empty() {
        return Err(Fail::new(422, "PLAY422", "this file is empty"));
    }
    let dir = app.save_dir(who.id, it.id)?;
    let folder = SafeDir::create(&dir).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let path = dir.join("save.srm");
    if !save_room(&dir, raw.len() as u64, &path) {
        return Err(Fail::new(409, "PLAY409", StreamError::SaveFull.to_string()));
    }
    account_game_room(app, who.id, growth(&path, raw.len() as u64))?;
    put_battery(&dir, &folder, raw)?;
    Ok((200, json!({"ok": true})))
}

/// Writes a battery save in place of the one there, which is set aside first.
fn put_battery(dir: &FsPath, folder: &SafeDir, data: &[u8]) -> Result<(), Fail> {
    let fail = |e: std::io::Error| Fail::new(500, "PLAY500", e.to_string());
    keep_battery(dir).map_err(fail)?;
    folder.write("save.srm", data).map_err(fail)
}

/// POST /games/{id}/saves/{slot}/use: goes back to an earlier battery save. The one in use is set aside.
pub async fn do_use_save(app: &App, host: &HostClient, who: &Who, id: &str, slot: &str) -> Done {
    if only_looks(who) {
        return Err(Fail::new(403, "PLAY403", "a guest can only look"));
    }
    let it = personal_game(host, route_game(id)?).await?;
    if session_for(app, who.id, it.id).is_some() {
        return Err(Fail::new(409, "PLAY409", "leave the game first: it would write over this"));
    }
    let copy =
        slot.parse().ok().and_then(battery_copy_name).ok_or_else(|| Fail::bad("only an earlier in-game save can be used this way"))?;
    let dir = app.save_dir(who.id, it.id)?;
    let folder = SafeDir::open(&dir).map_err(|_| Fail::not_found("not found"))?;
    let data = folder.read(&copy, MAX_IMPORT_SRM as u64).map_err(|_| Fail::not_found("not found"))?;
    put_battery(&dir, &folder, &data)?;
    Ok((200, json!({"ok": true})))
}

// ---------------------------------------------------------------- the handlers

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

/// A failure as a response: a 503 asks to be tried again in 10 seconds.
pub(super) fn failed(f: Fail) -> Response {
    let retry = f.status == 503;
    let mut r = f.into_response();
    if retry {
        r.headers_mut().insert(header::RETRY_AFTER, "10".parse().expect("a number"));
    }
    r
}

pub(super) fn file_reply(b: Vec<u8>, name: &str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        b,
    )
        .into_response()
}

async fn list_saves(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_list_saves(&app, cx.host(), &who, &id).await)
}

async fn rename_save(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_rename_save(&app, cx.host(), &who, &id, &slot, &raw).await)
}

async fn delete_save(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>) -> Response {
    let who = signed_in!(app, cx);
    done(do_delete_save(&app, cx.host(), &who, &id, &slot).await)
}

async fn save_thumb(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>) -> Response {
    let who = signed_in!(app, cx);
    match do_save_thumb(&app, cx.host(), &who, &id, &slot).await {
        Ok(b) => (StatusCode::OK, [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, no-cache")], b).into_response(),
        Err(f) => f.into_response(),
    }
}

async fn use_save(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>) -> Response {
    let who = signed_in!(app, cx);
    match do_use_save(&app, cx.host(), &who, &id, &slot).await {
        Ok((s, v)) => crate::web::reply(s, &v),
        Err(f) => failed(f),
    }
}

async fn export_save(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>) -> Response {
    let who = signed_in!(app, cx);
    match do_export_save(&app, cx.host(), &who, &id, &slot).await {
        Ok((b, name)) => file_reply(b, &name),
        Err(f) => f.into_response(),
    }
}

async fn import_save(witty::web::State(app): AppState, cx: Cx, Path((id, slot)): Path<(String, String)>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    match do_import_save(&app, cx.host(), &who, &id, &slot, &raw).await {
        Ok((s, v)) => crate::web::reply(s, &v),
        Err(f) => failed(f),
    }
}

async fn export_battery(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    match do_export_battery(&app, cx.host(), &who, &id).await {
        Ok((b, name)) => file_reply(b, &name),
        Err(f) => f.into_response(),
    }
}

async fn import_battery(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    match do_import_battery(&app, cx.host(), &who, &id, &raw).await {
        Ok((s, v)) => crate::web::reply(s, &v),
        Err(f) => failed(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::testkit::{game, setup};
    use std::sync::atomic::Ordering;

    fn person(id: i64) -> Who {
        Who { id, profile: "adult".into(), ..Default::default() }
    }

    fn state_file(console: &str, body: &[u8]) -> Vec<u8> {
        let h = serde_json::to_vec(&StateHeader {
            console: console.into(),
            title: "Other".into(),
            size: body.len() as i64,
            crc32: crc32fast::hash(body),
            ..Default::default()
        })
        .unwrap();
        let mut b = STATE_FILE_MAGIC.to_vec();
        b.extend_from_slice(&(h.len() as u32).to_le_bytes());
        b.extend_from_slice(&h);
        b.extend_from_slice(body);
        b
    }

    /// Saves are listed, shown, exported with a header, imported whole, named, deleted; the battery save comes and
    /// goes with the old one kept; each is held to what it may be.
    #[tokio::test]
    async fn saves_and_battery() {
        let (_d, _s, app, host, _live) = setup(vec![game(7, "snes", "/games/a.sfc")]).await;
        let me = person(3);
        let dir = app.save_dir(3, 7).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let name = slot_name(1).unwrap();
        std::fs::write(dir.join(format!("{name}.state")), b"state one").unwrap();
        std::fs::write(dir.join(format!("{name}.png")), b"png").unwrap();
        std::fs::write(dir.join(format!("{name}.json")), br#"{"core":"snes9x","at":0}"#).unwrap();

        let (s, v) = do_list_saves(&app, &host, &me, "7").await.unwrap();
        assert_eq!(s, 200);
        assert_eq!(
            (v.as_array().unwrap().len(), v[0]["slot"].clone(), v[0]["hasThumb"].clone(), v[0]["core"].clone()),
            (1, 1.into(), true.into(), "snes9x".into())
        );
        let (_, other) = do_list_saves(&app, &host, &person(4), "7").await.unwrap();
        assert_eq!(other.to_string(), "[]", "someone else's saves");
        assert_eq!(do_list_saves(&app, &host, &me, "8").await.unwrap_err().status, 404, "a game that isn't there");
        assert_eq!(do_save_thumb(&app, &host, &me, "7", "1").await.unwrap(), b"png");
        assert_eq!(do_save_thumb(&app, &host, &me, "7", "99999").await.unwrap_err().status, 404, "no such slot");

        // Out with a header, and back in to another slot.
        let (exported, file) = do_export_save(&app, &host, &me, "7", "1").await.unwrap();
        assert!(exported.starts_with(STATE_FILE_MAGIC) && file.contains("Game 7"), "{file}");
        let guest = Who { id: 3, profile: "guest".into(), ..Default::default() };
        assert_eq!(do_import_save(&app, &host, &guest, "7", "2", &exported).await.unwrap_err().status, 403, "a guest brought a save");
        assert_eq!(do_import_save(&app, &host, &me, "7", "0", &exported).await.unwrap_err().status, 400, "into the automatic slot");
        let (s, v) = do_import_save(&app, &host, &me, "7", "2", &exported).await.unwrap();
        assert_eq!((s, v["warning"].as_str()), (200, Some("")));
        let two = slot_name(2).unwrap();
        assert_eq!(std::fs::read(dir.join(format!("{two}.state"))).unwrap(), b"state one");
        // Damaged, and from another console's game.
        let mut bad = exported.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(do_import_save(&app, &host, &me, "7", "2", &bad).await.unwrap_err().status, 422, "damaged");
        assert_eq!(
            do_import_save(&app, &host, &me, "7", "2", &state_file("nes", b"x")).await.unwrap_err().status,
            422,
            "another console's"
        );
        // What each account may keep is held to.
        app.play.account_limit.store(10, Ordering::Relaxed);
        assert_eq!(do_import_save(&app, &host, &me, "7", "3", b"plain state").await.unwrap_err().status, 409, "over the account's room");
        app.play.account_limit.store(crate::files::MAX_ACCOUNT_GAME_BYTES, Ordering::Relaxed);

        // Naming a save: kept in the note beside it, only the person's own, and taken away with an empty name.
        let named = |n: &str| serde_json::to_vec(&json!({"name": n})).unwrap();
        let (s, v) = do_rename_save(&app, &host, &me, "7", "1", &named("Castle, second floor")).await.unwrap();
        assert_eq!((s, v["name"].as_str(), v["core"].as_str()), (200, Some("Castle, second floor"), Some("snes9x")));
        assert!(std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap().contains(r#""name":"Castle, second floor""#));
        let (_, v) = do_list_saves(&app, &host, &me, "7").await.unwrap();
        assert!(v.to_string().contains(r#""name":"Castle, second floor""#), "the list after renaming");
        assert_eq!(
            do_rename_save(&app, &host, &person(4), "7", "1", &named("mine now")).await.unwrap_err().status,
            404,
            "someone else renamed a save"
        );
        assert_eq!(
            do_rename_save(&app, &host, &me, "7", "9", &named("nothing there")).await.unwrap_err().status,
            404,
            "renaming an empty slot"
        );
        assert_eq!(do_rename_save(&app, &host, &me, "7", "0", &named("auto")).await.unwrap_err().status, 400, "the automatic save");
        assert_eq!(do_rename_save(&app, &host, &me, "7", "1", b"{}").await.unwrap_err().status, 400, "a rename without a name");
        assert_eq!(do_rename_save(&app, &host, &me, "7", "1", &named(&"é".repeat(81))).await.unwrap_err().status, 400, "a name too long");
        let (s, v) = do_rename_save(&app, &host, &me, "7", "1", &named("  ")).await.unwrap();
        assert!(s == 200 && v.get("name").is_none(), "taking the name away: {v}");

        assert_eq!(do_delete_save(&app, &host, &me, "7", "2").await.unwrap().0, 200);
        assert_eq!(do_delete_save(&app, &host, &me, "7", "2").await.unwrap_err().status, 404, "delete again");

        // The battery save.
        assert_eq!(do_export_battery(&app, &host, &me, "7").await.unwrap_err().status, 404, "no battery yet");
        assert_eq!(do_import_battery(&app, &host, &me, "7", b"").await.unwrap_err().status, 422, "empty");
        assert_eq!(do_import_battery(&app, &host, &me, "7", b"sram").await.unwrap().0, 200);
        assert_eq!(do_import_battery(&app, &host, &me, "7", b"sram 2").await.unwrap().0, 200);
        assert_eq!(do_export_battery(&app, &host, &me, "7").await.unwrap().0, b"sram 2");
        // The old one is listed with the saves, and can be gone back to; the one in use is then listed instead.
        let (_, v) = do_list_saves(&app, &host, &me, "7").await.unwrap();
        let kept: Vec<_> = v.as_array().unwrap().iter().filter(|s| s["kind"] == "battery").collect();
        assert_eq!((kept.len(), kept[0]["slot"].clone()), (1, 200.into()), "{v}");
        assert_eq!(do_export_save(&app, &host, &me, "7", "200").await.unwrap().0, b"sram");
        assert_eq!(do_use_save(&app, &host, &person(4), "7", "200").await.unwrap_err().status, 404, "someone else's");
        assert_eq!(do_use_save(&app, &host, &me, "7", "1").await.unwrap_err().status, 400, "a state");
        assert_eq!(do_use_save(&app, &host, &me, "7", "200").await.unwrap().0, 200);
        assert_eq!(do_export_battery(&app, &host, &me, "7").await.unwrap().0, b"sram");
        assert_eq!(do_export_save(&app, &host, &me, "7", "201").await.unwrap().0, b"sram 2", "the one in use was kept");
        assert_eq!(do_delete_save(&app, &host, &me, "7", "201").await.unwrap().0, 200);
        assert_eq!(do_export_save(&app, &host, &me, "7", "201").await.unwrap_err().status, 404);
        assert_eq!(do_import_battery(&app, &host, &me, "7", &vec![0; MAX_IMPORT_SRM + 1]).await.unwrap_err().status, 413, "too large");
    }

    /// Only two files are read in at once; the third waits for a try later (503).
    #[tokio::test]
    async fn uploads_wait_their_turn() {
        let (_d, _s, app, host, _live) = setup(vec![game(7, "snes", "/games/a.sfc")]).await;
        let _a = take_upload_slot().unwrap();
        let _b = take_upload_slot().unwrap();
        let e = do_import_battery(&app, &host, &person(3), "7", b"sram").await.unwrap_err();
        assert_eq!(e.status, 503);
    }

    /// Bringing a state into a slot that has one counts only what it adds, so near the limit a state that only
    /// replaces another isn't refused as "full".
    #[test]
    fn replacing_a_save_counts_only_what_it_adds() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("1.state");
        // Sparse: the folder is nearly full without writing gigabytes.
        let f = std::fs::File::create(&old).unwrap();
        if f.set_len(MAX_SAVE_BYTES - 1000).is_err() {
            return;
        }
        assert!(save_room(dir.path(), 5000, &old), "replacing a slot with a slightly larger state was refused");
        assert!(!save_room(dir.path(), 5000, &dir.path().join("2.state")), "a new slot past the limit was let in");
        assert_eq!(growth(&old, 5000), 5000 - i128::from(MAX_SAVE_BYTES - 1000));
        assert_eq!(growth(&dir.path().join("none"), 5000), 5000);
    }

    /// A state file says what it is, and nothing but a whole one is taken.
    #[test]
    fn state_files_are_checked() {
        let f = state_file("snes", b"abc");
        let (body, h) = parse_state_file(&f).unwrap();
        assert_eq!((body, h.unwrap().console.as_str()), (&b"abc"[..], "snes"));
        assert_eq!(parse_state_file(b"plain").unwrap(), (&b"plain"[..], None));
        assert!(parse_state_file(&f[..f.len() - 1]).is_err(), "cut short");
        assert!(parse_state_file(STATE_FILE_MAGIC).is_err());
    }
}
