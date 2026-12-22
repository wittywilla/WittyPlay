// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Controller profiles: named mappings for a controller, a console or one game, kept per person
//! (Go's api/profiles.go). No route takes a person's id: there is nothing to change to reach
//! someone else's.

use super::AppState;
use crate::app::App;
use crate::common::bool_int;
use crate::consoles::console_known;
use crate::gameitem::visible_game;
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use witty::host::{GetItemParams, HostClient};
use witty::web::{Path, Query, Response, Router, State, get, post};
use witty::{Cx, Problem};
use wittyplay_core::controls::Binding;
use wittyplay_core::layouts::known_controllers;
use wittyplay_core::profiles::{
    CONTROLLER_KEYBOARD, MAX_IMPORT_SIZE, MAX_PROFILE_SIZE, MAX_PROFILES, PROFILE_FORMAT, PROFILE_GAMEPAD, PROFILE_KEYBOARD, Profile,
    ProfileFile, ProfileOptions, clean_profile, effective_keys, effective_map, effective_options, parse_profile_file, resolve_profile,
    short_text,
};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/game-controllers", get(game_controllers))
        .route("/game-profiles", get(list).post(create))
        .route("/game-profiles/resolve", get(resolve))
        .route("/game-profiles/export", get(export))
        .route("/game-profiles/import", post(import))
        .route("/game-profiles/{id}", get(get_one).put(put_one).delete(delete_one))
        .route("/game-profiles/{id}/copy", post(copy))
        .route("/game-profiles/{id}/active", post(active))
}

const TOO_MANY: &str = "you have as many controller profiles as an account can keep; delete one first";

/// How a save failed.
enum Bad {
    NoProfile,
    TooMany,
    Other(Fail),
}

impl From<Fail> for Bad {
    fn from(f: Fail) -> Self {
        Bad::Other(f)
    }
}

impl From<rusqlite::Error> for Bad {
    fn from(e: rusqlite::Error) -> Self {
        Bad::Other(Fail::new(500, "PLAY500", e.to_string()))
    }
}

/// Go's profileError: no profile is 404, too many 409, anything else is logged and 500.
fn bad(b: Bad) -> Fail {
    match b {
        Bad::NoProfile => Fail::not_found("not found"),
        Bad::TooMany => Fail::new(409, "PLAY409", TOO_MANY),
        Bad::Other(f) => {
            tracing::warn!(cat = "games", err = %f.message, "could not save or read a game profile");
            Fail::new(500, "PLAY500", f.message)
        }
    }
}

/// GET /game-controllers: the controllers this server knows by vendor and product.
#[cfg(test)]
pub fn do_controllers() -> Done {
    Ok((200, json!(known_controllers())))
}

/// What a profile keeps in its `data` column.
#[derive(Serialize, Deserialize, Default)]
struct ProfileBody {
    #[serde(rename = "controllerName", default, skip_serializing_if = "String::is_empty")]
    controller_name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    map: BTreeMap<String, Option<Binding>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    keys: BTreeMap<String, String>,
    #[serde(default)]
    options: ProfileOptions,
}

const COLS: &str = "id, name, kind, controller, console, game_id, raw, active, data, updated_at";

fn scan(r: &Row) -> rusqlite::Result<Profile> {
    let data: String = r.get(8)?;
    let b: ProfileBody =
        serde_json::from_str(&data).map_err(|e| rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, Box::new(e)))?;
    let int_keys = |m: BTreeMap<String, Option<Binding>>| m.into_iter().filter_map(|(k, v)| k.parse().ok().map(|k| (k, v))).collect();
    Ok(Profile {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        controller: r.get(3)?,
        console: r.get(4)?,
        game: r.get(5)?,
        raw: r.get::<_, i64>(6)? != 0,
        active: r.get::<_, i64>(7)? != 0,
        updated_at: r.get(9)?,
        controller_name: b.controller_name,
        map: int_keys(b.map),
        keys: b.keys.into_iter().filter_map(|(k, v)| k.parse().ok().map(|k| (k, v))).collect(),
        options: b.options,
        ..Profile::default()
    })
}

/// Fills in the titles of the games profiles are for, from the server as the module: the title is
/// theirs to know, they chose it.
async fn titles(module: &HostClient, list: &mut [Profile]) {
    let mut seen: BTreeMap<i64, String> = BTreeMap::new();
    for p in list.iter_mut() {
        if p.game == 0 {
            continue;
        }
        if let std::collections::btree_map::Entry::Vacant(e) = seen.entry(p.game) {
            e.insert(module.get_item(&p.game.to_string(), &GetItemParams::default()).await.map(|i| i.title).unwrap_or_default());
        }
        p.game_title = seen[&p.game].clone();
    }
}

/// A person's profiles, most recently changed first.
pub async fn game_profiles(app: &App, module: &HostClient, user: i64) -> Result<Vec<Profile>, Fail> {
    let db = app.db()?;
    let mut out = {
        let c = db.lock();
        let mut st = c
            .prepare(&format!("SELECT {COLS} FROM wittyplay_profiles WHERE user_id = ? ORDER BY updated_at DESC, id DESC"))
            .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
        st.query_map([user], scan).and_then(|r| r.collect::<Result<Vec<_>, _>>()).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?
    };
    titles(module, &mut out).await;
    Ok(out)
}

async fn game_profile(app: &App, module: &HostClient, user: i64, id: i64) -> Result<Profile, Bad> {
    let db = app.db()?;
    let got = db
        .lock()
        .query_row(&format!("SELECT {COLS} FROM wittyplay_profiles WHERE user_id = ? AND id = ?"), params![user, id], scan)
        .optional()?;
    let mut l = vec![got.ok_or(Bad::NoProfile)?];
    titles(module, &mut l).await;
    Ok(l.remove(0))
}

/// Adds a profile, or replaces one of this person's when `p.id` is set. A profile made active takes
/// over from any other with the same scope.
async fn save_game_profile(app: &App, module: &HostClient, user: i64, mut p: Profile) -> Result<Profile, Bad> {
    let enc = |m: &BTreeMap<i32, Option<Binding>>| m.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let body = ProfileBody {
        controller_name: p.controller_name.clone(),
        map: enc(&p.map),
        keys: p.keys.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        options: p.options.clone(),
    };
    let data = serde_json::to_string(&body).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    {
        let db = app.db()?;
        let mut c = db.lock();
        let tx = c.transaction()?;
        if p.id == 0 {
            let n: i64 = tx.query_row("SELECT COUNT(*) FROM wittyplay_profiles WHERE user_id = ?", [user], |r| r.get(0))?;
            if n >= MAX_PROFILES as i64 {
                return Err(Bad::TooMany);
            }
            tx.execute(
                "INSERT INTO wittyplay_profiles(user_id, name, kind, controller, console, game_id, raw, active, data, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![user, p.name, p.kind, p.controller, p.console, p.game, bool_int(p.raw), bool_int(p.active), data, now],
            )?;
            p.id = tx.last_insert_rowid();
        } else {
            let n = tx.execute(
                "UPDATE wittyplay_profiles SET name = ?, kind = ?, controller = ?, console = ?, game_id = ?, raw = ?, active = ?, data = ?, updated_at = ? WHERE user_id = ? AND id = ?",
                params![p.name, p.kind, p.controller, p.console, p.game, bool_int(p.raw), bool_int(p.active), data, now, user, p.id],
            )?;
            if n == 0 {
                return Err(Bad::NoProfile);
            }
        }
        if p.active {
            tx.execute(
                "UPDATE wittyplay_profiles SET active = 0 WHERE user_id = ? AND kind = ? AND controller = ? AND console = ? AND game_id = ? AND id != ?",
                params![user, p.kind, p.controller, p.console, p.game, p.id],
            )?;
        }
        tx.commit()?;
    }
    game_profile(app, module, user, p.id).await
}

/// Checks a profile from a client, and that its game is one this person can see, on the console it
/// says.
async fn clean_game_profile(host: &HostClient, p: &Profile) -> Result<Profile, Fail> {
    let clean = clean_profile(p, console_known).map_err(Fail::bad)?;
    if clean.game != 0 {
        let ok = matches!(visible_game(host, clean.game).await, Ok(it) if it.console == clean.console);
        if !ok {
            return Err(Fail::bad("that game isn't in your libraries"));
        }
    }
    Ok(clean)
}

fn read_profile(b: &[u8]) -> Result<Profile, Fail> {
    crate::common::read_json(b, MAX_PROFILE_SIZE, "this profile can't be read")
}

/// GET /game-profiles?kind=&console=
pub async fn do_list(app: &App, module: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let list = game_profiles(app, module, who.id).await?;
    let (kind, console) = (first(q, "kind").unwrap_or(""), first(q, "console").unwrap_or(""));
    let out: Vec<_> = list
        .into_iter()
        .filter(|p| (kind.is_empty() || kind == p.kind) && (console.is_empty() || p.console.is_empty() || console == p.console))
        .collect();
    Ok((200, json!(out)))
}

/// POST /game-profiles
pub async fn do_create(app: &App, host: &HostClient, module: &HostClient, who: &Who, body: &[u8]) -> Done {
    let mut p = read_profile(body)?;
    p.id = 0;
    let clean = clean_game_profile(host, &p).await?;
    let saved = save_game_profile(app, module, who.id, clean).await.map_err(bad)?;
    Ok((201, json!(saved)))
}

async fn own(app: &App, module: &HostClient, who: &Who, id: &str) -> Result<Profile, Fail> {
    let id = id.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| Fail::not_found("not found"))?;
    game_profile(app, module, who.id, id).await.map_err(bad)
}

/// GET /game-profiles/{id}
pub async fn do_get(app: &App, module: &HostClient, who: &Who, id: &str) -> Done {
    Ok((200, json!(own(app, module, who, id).await?)))
}

/// PUT /game-profiles/{id}
pub async fn do_put(app: &App, host: &HostClient, module: &HostClient, who: &Who, id: &str, body: &[u8]) -> Done {
    let cur = own(app, module, who, id).await?;
    let mut p = read_profile(body)?;
    p.id = cur.id;
    let clean = clean_game_profile(host, &p).await?;
    Ok((200, json!(save_game_profile(app, module, who.id, clean).await.map_err(bad)?)))
}

/// DELETE /game-profiles/{id}
pub fn do_delete(app: &App, who: &Who, id: &str) -> Done {
    let id = id.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| Fail::not_found("not found"))?;
    let n = app
        .db()?
        .lock()
        .execute("DELETE FROM wittyplay_profiles WHERE user_id = ? AND id = ?", params![who.id, id])
        .map_err(|e| bad(e.into()))?;
    if n == 0 {
        return Err(bad(Bad::NoProfile));
    }
    Ok((200, json!({"ok": true})))
}

/// A copy's name: the name and " copy", cut so it fits.
pub fn copy_name(name: &str) -> String {
    const SUFFIX: &str = " copy";
    let max = 60 - SUFFIX.len();
    let r: Vec<char> = name.chars().collect();
    let kept: String = if r.len() > max { r[..max].iter().collect() } else { name.to_string() };
    kept + SUFFIX
}

/// POST /game-profiles/{id}/copy
pub async fn do_copy(app: &App, module: &HostClient, who: &Who, id: &str) -> Done {
    let mut p = own(app, module, who, id).await?;
    p.id = 0;
    p.active = false;
    p.name = copy_name(&p.name);
    Ok((201, json!(save_game_profile(app, module, who.id, p).await.map_err(bad)?)))
}

/// POST /game-profiles/{id}/active {active}
pub async fn do_active(app: &App, module: &HostClient, who: &Who, id: &str, body: &[u8]) -> Done {
    let mut p = own(app, module, who, id).await?;
    #[derive(Deserialize)]
    struct B {
        #[serde(default)]
        active: bool,
    }
    let b: B = serde_json::from_slice(body).map_err(|e| Fail::bad(e.to_string()))?;
    p.active = b.active;
    Ok((200, json!(save_game_profile(app, module, who.id, p).await.map_err(bad)?)))
}

/// GET /game-profiles/resolve?kind=&controller=&console=&game=&raw=1: what a client should use for
/// this controller here.
pub async fn do_resolve(app: &App, host: &HostClient, module: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let c = first(q, "console").unwrap_or("");
    if !console_known(c) {
        return Err(Fail::not_found("not found"));
    }
    let kind = first(q, "kind").filter(|k| !k.is_empty()).unwrap_or(PROFILE_GAMEPAD);
    if kind != PROFILE_GAMEPAD && kind != PROFILE_KEYBOARD {
        return Err(Fail::bad("a profile is for a gamepad or a keyboard"));
    }
    let mut game: i64 = first(q, "game").and_then(|g| g.parse().ok()).unwrap_or(0);
    if game != 0 && visible_game(host, game).await.is_err() {
        game = 0; // a game this person can't see counts as no game
    }
    let list = game_profiles(app, module, who.id).await?;
    let controller = if kind == PROFILE_KEYBOARD { CONTROLLER_KEYBOARD } else { first(q, "controller").unwrap_or("") };
    let p = resolve_profile(&list, kind, controller, c, game, first(q, "raw") == Some("1"));
    let mut out = json!({"profile": p, "options": effective_options(c, p)});
    if kind == PROFILE_KEYBOARD {
        out["keys"] = json!(effective_keys(c, p).iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<_, _>>());
    } else {
        out["map"] = json!(effective_map(c, p).iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<_, _>>());
    }
    Ok((200, out))
}

/// GET /game-profiles/export?id=&id=
pub async fn do_export(app: &App, module: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let list = game_profiles(app, module, who.id).await?;
    let want: BTreeSet<&str> = q.iter().filter(|(k, _)| k == "id").map(|(_, v)| v.as_str()).collect();
    let mut f = ProfileFile { format: PROFILE_FORMAT.into(), version: 1, profiles: vec![] };
    for mut p in list {
        if !want.is_empty() && !want.contains(p.id.to_string().as_str()) {
            continue;
        }
        p.id = 0;
        p.updated_at = 0;
        p.active = false;
        f.profiles.push(p);
    }
    Ok((200, json!(f)))
}

/// POST /game-profiles/import: a file from export, entirely untrusted. Good profiles are kept and
/// each bad one is said why; a profile takes effect only if nothing else with its scope is in use.
pub async fn do_import(app: &App, host: &HostClient, module: &HostClient, who: &Who, body: &[u8]) -> Done {
    if body.len() > MAX_IMPORT_SIZE {
        return Err(Fail::new(413, "PLAY413", "this file is too large"));
    }
    let entries = parse_profile_file(body).map_err(Fail::bad)?;
    let existing = game_profiles(app, module, who.id).await?;
    let scope = |p: &Profile| format!("{}\0{}\0{}\0{}", p.kind, p.controller, p.console, p.game);
    let mut in_use: BTreeSet<String> = existing.iter().filter(|p| p.active).map(scope).collect();
    let (mut imported, mut rejected, mut notes) = (vec![], vec![], vec![]);
    for (i, mut e) in entries.into_iter().enumerate() {
        e.id = 0;
        if e.game != 0 {
            // another server's numbers: only the same title is the same game
            let same = matches!(visible_game(host, e.game).await, Ok(it) if it.console == e.console && it.title == e.game_title);
            if !same {
                e.game = 0;
                notes.push(format!("“{}” was for a game that isn't here, so it now applies to the whole console.", short_text(&e.name)));
            }
        }
        let clean = match clean_game_profile(host, &e).await {
            Ok(c) => c,
            Err(f) => {
                rejected.push(json!({"index": i, "name": short_text(&e.name), "error": f.message}));
                continue;
            }
        };
        let mut clean = clean;
        clean.active = !in_use.contains(&scope(&clean));
        match save_game_profile(app, module, who.id, clean.clone()).await {
            Ok(saved) => {
                if saved.active {
                    in_use.insert(scope(&saved));
                }
                imported.push(saved);
            }
            Err(Bad::TooMany) => rejected.push(json!({"index": i, "name": clean.name, "error": TOO_MANY})),
            Err(b) => return Err(bad(b)),
        }
    }
    Ok((200, json!({"imported": imported, "rejected": rejected, "notes": notes})))
}

/// A person's profiles in use for a console and game, whichever controller they're for: what the
/// controls route sends.
pub fn active_profiles_for(list: &[Profile], console: &str, game: i64) -> Vec<Profile> {
    list.iter().filter(|p| p.active && (p.console.is_empty() || p.console == console) && (p.game == 0 || p.game == game)).cloned().collect()
}

async fn game_controllers() -> Response {
    let mut r = crate::web::reply(200, &known_controllers());
    r.headers_mut().insert("cache-control", "private, max-age=3600".parse().expect("header"));
    r
}

async fn list(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_list(&app, cx.host_as_module(), &who, &q).await))
}

async fn create(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_create(&app, cx.host(), cx.host_as_module(), &who, &body).await))
}

async fn resolve(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_resolve(&app, cx.host(), cx.host_as_module(), &who, &q).await))
}

async fn export(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let mut r = done(do_export(&app, cx.host_as_module(), &who, &q).await);
    r.headers_mut().insert("content-disposition", "attachment; filename=\"wittyplay-controller-profiles.json\"".parse().expect("header"));
    Ok(r)
}

async fn import(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_import(&app, cx.host(), cx.host_as_module(), &who, &body).await))
}

async fn get_one(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_get(&app, cx.host_as_module(), &who, &id).await))
}

async fn put_one(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_put(&app, cx.host(), cx.host_as_module(), &who, &id, &body).await))
}

async fn delete_one(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_delete(&app, &who, &id)))
}

async fn copy(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_copy(&app, cx.host_as_module(), &who, &id).await))
}

async fn active(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_active(&app, cx.host_as_module(), &who, &id, &body).await))
}
