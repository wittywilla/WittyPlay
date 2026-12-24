// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What's known about games, and where it comes from. The work happens in the background (`crate::worker`); these routes show it and
//! steer it.

use super::serve_picture;
use crate::api::AppState;
use crate::app::App;
use crate::details::GameDetails;
use crate::gameitem::game_of;
use crate::meta_sources::{SourceSetting, TestFailure, source_order, source_views, test_source};
use crate::online::{do_online, do_put_online, needs_online};
use crate::web::{Done, Fail, Who, body, done, first, path_int};
use crate::worker::Worker;
use bytes::Bytes;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use witty::host::{HostClient, ListItemsParams};
use witty::web::{IntoResponse, Path, Query, Response, Router, get, post, put};
use witty::{Cx, Problem};
use wittyplay_meta::merge::RENAME_CONFIDENCE;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/facets", get(facets))
        .route("/games/{id}/metadata", get(metadata))
        .route("/games/{id}/art/{n}", get(art))
        .route("/games/{id}/metadata/search", get(search))
        .route("/games/{id}/metadata/match", put(match_put).delete(match_delete))
        .route("/games/{id}/metadata/refresh", post(game_refresh))
        .route("/gamemeta/status", get(meta_status))
        .route("/gamemeta/refetch", post(meta_refetch))
        .route("/gamemeta/online", get(online_get).put(online_put))
        .route("/gamemeta/sources", get(sources_get).put(sources_put))
        .route("/gamemeta/sources/{id}/test", post(source_test))
        .route("/libraries/{id}/details/refresh", post(library_refresh).get(library_refresh_get))
}

fn worker(app: &App) -> Result<Arc<Worker>, Fail> {
    app.worker().ok_or_else(Fail::unavailable)
}

fn not_game() -> Fail {
    Fail::not_found("game not found")
}

// ------------------------------------------------------------------ one game

/// GET /games/{id}/metadata: everything known about a game. Checksums, the serial and how its
/// console was worked out are for administrators.
pub async fn do_metadata(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    let g = game_of(host, id, "game not found").await?;
    let mut d: GameDetails = app.game_details_of(g.id)?;
    if !who.admin {
        d.crcs.clear();
        d.serial.clear();
        d.detected_by.clear();
        d.detect_why.clear();
        d.entry.clear();
        d.detect_sure = 0;
    }
    Ok((200, serde_json::to_value(d).unwrap_or(Value::Null)))
}

/// GET /games/{id}/art/{n}: where one of a game's screenshots is, fetched the first time anyone
/// looks, so a browser never talks to the source.
pub async fn do_art(app: &App, host: &HostClient, id: i64, n: &str) -> Result<std::path::PathBuf, Fail> {
    let g = game_of(host, id, "game not found").await?;
    let n: usize = n.parse().map_err(|_| Fail::bad("bad picture number"))?;
    let w = worker(app)?;
    let run = tokio::task::spawn_blocking(move || w.game_art_file(g.id, n));
    match tokio::time::timeout(std::time::Duration::from_secs(40), run).await {
        Ok(Ok(Ok(p))) => Ok(p),
        _ => Err(Fail::not_found("no such picture")),
    }
}

/// GET /games/{id}/metadata/search?q=: games this might be, from every source in use.
pub async fn do_search(app: &App, host: &HostClient, who: &Who, id: i64, q: Option<&str>) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let g = game_of(host, id, "game not found").await?;
    let mut q = q.unwrap_or("").trim().to_string();
    if q.is_empty() {
        q = g.title.clone();
    }
    if q.len() > 200 {
        q = crate::gameitem::clip_text(&q, 200);
    }
    let w = worker(app)?;
    let (console, query) = (g.console.clone(), q.clone());
    let (results, failed) =
        tokio::task::spawn_blocking(move || w.search(&console, &query)).await.map_err(|e| Fail::failed("the search stopped", e))?;
    Ok((200, json!({"query": q, "results": results, "failed": failed})))
}

#[derive(Deserialize)]
struct MatchPut {
    #[serde(default)]
    source: String,
    #[serde(default)]
    id: String,
    lock: Option<bool>,
}

/// PUT /games/{id}/metadata/match {source, id, lock}: this is the right game. With no source, only
/// changes whether the match is locked.
pub async fn do_match(app: &App, host: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let g = game_of(host, id, "game not found").await?;
    let b: MatchPut = body(raw, 1 << 20)?;
    let lock = b.lock.unwrap_or(true);
    let w = worker(app)?;
    if b.source.is_empty() {
        if b.lock.is_none() {
            return Err(Fail::bad("say which game this is, or whether to lock the match"));
        }
        let (w2, g2) = (w.clone(), g.clone());
        tokio::task::spawn_blocking(move || w2.set_locked(&g2, lock)).await.map_err(|e| Fail::failed("it stopped", e))??;
    } else {
        needs_online(app)?;
        let (w2, g2) = (w.clone(), g.clone());
        tokio::task::spawn_blocking(move || w2.choose(&g2, &b.source, &b.id, lock))
            .await
            .map_err(|e| Fail::failed("it stopped", e))?
            .map_err(|e| e.into_fail())?;
        w.kick();
    }
    Ok((200, serde_json::to_value(app.game_details_of(g.id)?).unwrap_or(Value::Null)))
}

/// DELETE /games/{id}/metadata/match: this match is wrong, and there's no right one.
pub async fn do_unmatch(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    who.admin_only()?;
    let g = game_of(host, id, "game not found").await?;
    let w = worker(app)?;
    tokio::task::spawn_blocking(move || w.clear_match(&g)).await.map_err(|e| Fail::failed("it stopped", e))??;
    Ok((200, json!({"ok": true})))
}

/// "Find it automatically again": a choice made by hand is forgotten, the match is unlocked, and the game is looked up
/// from its file as if nobody had said anything.
pub async fn do_rematch(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let g = game_of(host, id, "game not found").await?;
    app.ensure_row(&g)?;
    app.exec("DELETE FROM wittyplay_game_answers WHERE method = 'manual' AND item_id = ?", &[&g.id])?;
    app.exec(
        "UPDATE wittyplay_game_details SET locked = 0, query_title = '', match_source = '', match_id = '', match_method = '', confidence = 0 WHERE item_id = ?",
        &[&g.id],
    )?;
    do_game_refresh(app, host, who, id).await
}

/// POST /games/{id}/metadata/refresh: ask the sources about this game again.
pub async fn do_game_refresh(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let g = game_of(host, id, "game not found").await?;
    let w = worker(app)?;
    tokio::task::spawn_blocking(move || w.refresh(&g)).await.map_err(|e| Fail::failed("it stopped", e))?.map_err(|e| e.into_fail())?;
    Ok((202, json!({"started": true})))
}

// ------------------------------------------------------------------ how the work goes

/// GET /gamemeta/status: how the work is going. Administrators.
pub async fn do_meta_status(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    let w = worker(app)?;
    let mut st = tokio::task::spawn_blocking(move || {
        w.read_keys();
        let mut st = w.status();
        st["keysSet"] = json!(w.keys_set());
        st
    })
    .await
    .map_err(|e| Fail::failed("it stopped", e))?;
    if st.get("keysSet").is_none() {
        st["keysSet"] = json!(false);
    }
    Ok((200, st))
}

/// POST /gamemeta/refetch: forget what sources said about every game and ask again. Administrators.
pub async fn do_meta_refetch(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let w = worker(app)?;
    let w2 = w.clone();
    tokio::task::spawn_blocking(move || w2.refetch_all()).await.map_err(|e| Fail::failed("it stopped", e))??;
    w.kick();
    Ok((202, json!({"started": true})))
}

/// GET /gamemeta/sources: every source, in the owner's order. Administrators.
pub async fn do_sources(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    let w = worker(app)?;
    let sources = tokio::task::spawn_blocking(move || {
        let keys = w.read_keys();
        source_views(w.app(), &w.sources(), &keys)
    })
    .await
    .map_err(|e| Fail::failed("it stopped", e))?;
    Ok((200, json!({"sources": sources})))
}

#[derive(Deserialize)]
struct SourcesPut {
    #[serde(default)]
    sources: Vec<SourceSetting>,
}

/// PUT /gamemeta/sources {sources: [{id, on}]}: their order is the order they're believed in. Keys
/// aren't taken here: they're the server's secrets for WittyPlay.
pub async fn do_put_sources(app: &App, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let b: SourcesPut = body(raw, 1 << 20)?;
    let w = worker(app)?;
    let clean = source_order(&b.sources, crate::meta_sources::wikidata_on(app));
    app.set_config(crate::meta_sources::CFG_GAME_SOURCES, Some(&clean))?;
    let w2 = w.clone();
    tokio::task::spawn_blocking(move || w2.requeue_all()).await.map_err(|e| Fail::failed("it stopped", e))??;
    w.kick();
    do_sources(app, who).await
}

#[derive(Deserialize, Default)]
struct TestBody {
    #[serde(default)]
    fields: BTreeMap<String, String>,
}

/// POST /gamemeta/sources/{id}/test {fields}: does this work? A field left out, or sent back
/// masked, uses what's saved. Nothing is saved here.
pub async fn do_source_test(app: &App, who: &Who, id: &str, raw: &[u8]) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let b: TestBody = body(raw, 1 << 20)?;
    let w = worker(app)?;
    let id = id.to_string();
    let r = tokio::task::spawn_blocking(move || {
        let keys = w.read_keys();
        test_source(w.app(), &keys, w.builder(), &id, &b.fields)
    })
    .await
    .map_err(|e| Fail::failed("it stopped", e))?;
    match r {
        Ok(message) => Ok((200, json!({"ok": true, "message": message}))),
        Err(TestFailure::NoSuchSource) => Err(Fail::not_found("no such source")),
        Err(TestFailure::Said(error)) => Ok((200, json!({"ok": false, "error": error}))),
    }
}

// ------------------------------------------------------------------ a library's refresh

/// When each library being refreshed was asked to be, by its id. Kept, so a refresh a restart interrupted is still one.
const CFG_REFRESHING: &str = "librariesRefreshing";

/// One start or end of a refresh at a time.
static REFRESHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn refreshing(app: &App) -> Result<BTreeMap<i64, i64>, Fail> {
    Ok(app.config(CFG_REFRESHING)?.unwrap_or_default())
}

/// POST /libraries/{id}/details/refresh: looks a library's games up again from the start. Every
/// source is asked again (what each said before is forgotten), and every picture is downloaded
/// again. What people chose stays. While one is still going, nothing is started and the answer says how far it has got.
/// Administrators.
pub async fn do_library_refresh(app: &App, who: &Who, library: i64) -> Done {
    who.admin_only()?;
    needs_online(app)?;
    let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = library_refresh_state(app, library)?;
    if state["running"] == true && state["since"] != 0 {
        // One an administrator cancelled goes on from where it was.
        if let Some(w) = app.worker() {
            w.kick();
        }
        state["started"] = json!(false);
        return Ok((200, state));
    }
    let ids = app.library_game_ids(library)?;
    if ids.is_empty() {
        return Err(Fail::not_found("WittyPlay knows no games in this library yet. Scan it first."));
    }
    let mut now = refreshing(app)?;
    now.insert(library, crate::worker::unix_now());
    app.set_config(CFG_REFRESHING, Some(&now))?;
    app.refresh_details(&ids, false)?;
    tracing::info!(cat = "games", library, games = ids.len(), by = who.id, "wittyplay: refreshing game details");
    let mut state = library_refresh_state(app, library)?;
    state["started"] = json!(true);
    Ok((202, state))
}

/// The worker has nothing left to do for now: refreshes with nothing left to ask or download are over.
pub fn refreshes_done(app: &App) -> Result<(), Fail> {
    let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
    let was = refreshing(app)?;
    let mut now = was.clone();
    for library in was.keys() {
        if library_refresh_state(app, *library)?["running"] != true {
            now.remove(library);
        }
    }
    if now != was { app.set_config(CFG_REFRESHING, Some(&now)) } else { Ok(()) }
}

/// How far refreshing a library's games has got, and what came back.
pub fn library_refresh_state(app: &App, library: i64) -> Result<Value, Fail> {
    let since = refreshing(app)?.get(&library).copied().unwrap_or(0);
    let db = app.db()?;
    let c = db.lock();
    let now = crate::worker::unix_now();
    let e = |e: rusqlite::Error| Fail::failed("WittyPlay can't read that", e);
    let (games, waiting, later, pictures, logos): (i64, i64, i64, i64, i64) = c
        .query_row(
            "SELECT COUNT(*), IFNULL(SUM(status = 'pending' AND next_try <= ?), 0), IFNULL(SUM(status = 'pending' AND next_try > ?), 0),
             IFNULL(SUM(art_wanted = 1), 0), IFNULL(SUM(art LIKE '%\"kind\":\"logo\"%'), 0)
             FROM wittyplay_game_details WHERE library_id = ? AND path <> ''",
            rusqlite::params![now, now, library],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(e)?;
    let (native, english): (i64, i64) = c
        .query_row(
            "SELECT IFNULL(SUM(n), 0), IFNULL(SUM(e), 0) FROM (
               SELECT MAX(json_extract(s.data, '$.native') <> '') AS n, MAX(json_extract(s.data, '$.english') <> '') AS e
               FROM wittyplay_game_answers s JOIN wittyplay_game_details d ON d.item_id = s.item_id
               WHERE d.library_id = ? AND d.path <> '' AND s.data <> '' AND s.confidence >= ? GROUP BY s.item_id)",
            rusqlite::params![library, RENAME_CONFIDENCE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(e)?;
    Ok(json!({"games": games, "waiting": waiting, "later": later, "pictures": pictures, "running": waiting > 0 || pictures > 0,
        "native": native, "english": english, "logos": logos, "since": since}))
}

/// What one game's details refresh is doing, in words; `None` when WittyPlay knows no such game.
pub fn game_refresh_words(app: &App, item: i64) -> Result<Option<String>, Fail> {
    let db = app.db()?;
    let row: Option<(String, i64)> = db
        .lock()
        .query_row("SELECT status, art_wanted FROM wittyplay_game_details WHERE item_id = ? AND path <> ''", [item], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    Ok(row.map(|(status, art)| {
        match (status.as_str(), art) {
            ("pending", _) => "Looking it up",
            (_, 1) => "Downloading pictures",
            _ => "Up to date",
        }
        .to_string()
    }))
}

/// The state in a few words, for a row's end and a status line.
pub fn refresh_words(s: &Value) -> String {
    let n = |k: &str| s[k].as_i64().unwrap_or(0);
    if n("waiting") > 0 {
        format!(
            "Looking up {} of {}",
            crate::gameitem::thousands(n("games") - n("waiting") - n("later")),
            crate::gameitem::thousands(n("games"))
        )
    } else if n("pictures") > 0 {
        format!("Downloading pictures: {} to go", crate::gameitem::thousands(n("pictures")))
    } else if n("later") > 0 {
        format!("{} waiting for a source", crate::gameitem::thousands(n("later")))
    } else {
        "Up to date".into()
    }
}

// ------------------------------------------------------------------ facets

/// A choice in a filter, with how many games have it.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Facet {
    /// The choice.
    pub value: String,
    /// How many.
    pub count: i64,
}

/// What a library's games can be filtered by, as far as this account can see. One console narrows
/// it. The items and what the server knows of them come from the server; players and series are
/// WittyPlay's.
pub async fn do_facets(app: &App, host: &HostClient, library: Option<&str>, console: &str) -> Done {
    let lib: i64 = library.and_then(|l| l.parse().ok()).filter(|l| *l > 0).ok_or_else(|| Fail::not_found("library not found"))?;
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let page = host
            .list_items(&ListItemsParams {
                library: Some(lib.to_string()),
                limit: Some(500),
                cursor: cursor.clone(),
                ..crate::gameitem::games()
            })
            .await
            .map_err(|p| {
                if matches!(p.status, 403 | 404) {
                    Fail::not_found("library not found")
                } else {
                    Fail::host(&p, 502, "PLAY502", "the server couldn't list the games")
                }
            })?;
        items.extend(page.items);
        match page.next {
            Some(n) if !n.is_empty() => cursor = Some(n),
            _ => break,
        }
    }
    if !console.is_empty() {
        items.retain(|i| crate::gameitem::item_console(i) == console);
    }
    let mut genres: BTreeMap<String, i64> = BTreeMap::new();
    let mut decades: BTreeMap<i64, i64> = BTreeMap::new();
    let mut letters: BTreeMap<String, i64> = BTreeMap::new();
    let (mut rated, mut ids) = (0, Vec::new());
    for it in &items {
        if let Ok(id) = it.id.parse::<i64>() {
            ids.push(id);
        }
        if let Some(gs) = it.fields.get("wittyplay.genres").and_then(Value::as_array) {
            for g in gs.iter().filter_map(Value::as_str).filter(|g| !g.is_empty()) {
                *genres.entry(g.to_string()).or_default() += 1;
            }
        }
        if let Some(y) = it.year.filter(|y| *y > 0) {
            *decades.entry(y / 10 * 10).or_default() += 1;
        }
        if it.fields.get("wittyplay.rating").is_some_and(|v| !v.is_null()) {
            rated += 1;
        }
        if let Some(c) = it.title.chars().next() {
            *letters.entry(c.to_uppercase().collect()).or_default() += 1;
        }
    }
    let (mut players, mut series): (BTreeMap<i64, i64>, BTreeMap<String, i64>) = Default::default();
    {
        let db = app.db()?;
        let c = db.lock();
        for chunk in ids.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let args: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|i| i as &dyn rusqlite::ToSql).collect();
            let mut st = c
                .prepare(&format!("SELECT players, franchise FROM wittyplay_game_details WHERE item_id IN ({marks})"))
                .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
            let rows = st
                .query_map(args.as_slice(), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
            for (p, f) in rows.flatten() {
                if p > 0 {
                    *players.entry(p).or_default() += 1;
                }
                if !f.is_empty() {
                    *series.entry(f).or_default() += 1;
                }
            }
        }
    }
    let by_count = |m: BTreeMap<String, i64>| {
        let mut v: Vec<Facet> = m.into_iter().map(|(value, count)| Facet { value, count }).collect();
        v.sort_by(|a, b| {
            b.count.cmp(&a.count).then_with(|| a.value.to_lowercase().cmp(&b.value.to_lowercase())).then_with(|| a.value.cmp(&b.value))
        });
        v
    };
    let mut genres = by_count(genres);
    genres.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
    let decades: Vec<Facet> = decades.into_iter().map(|(d, count)| Facet { value: d.to_string(), count }).collect();
    let mut letters: Vec<Facet> = letters.into_iter().map(|(value, count)| Facet { value, count }).collect();
    letters.sort_by_key(|a| a.value.to_lowercase());
    let players: Vec<Facet> = players.into_iter().map(|(p, count)| Facet { value: p.to_string(), count }).collect();
    let mut series = by_count(series);
    series.truncate(200);
    Ok((200, json!({"genres": genres, "decades": decades, "players": players, "rated": rated, "series": series, "letters": letters})))
}

// ------------------------------------------------------------------ handlers

macro_rules! game_id {
    ($id:expr) => {
        match path_int(&$id, "id") {
            Ok(i) => i,
            Err(_) => return Ok(done(Err(not_game()))),
        }
    };
}

async fn facets(witty::web::State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    Ok(done(do_facets(&app, cx.host(), first(&q, "library"), first(&q, "console").unwrap_or("")).await))
}

async fn metadata(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_metadata(&app, cx.host(), &who, id).await))
}

async fn art(witty::web::State(app): AppState, cx: Cx, Path((id, n)): Path<(String, String)>) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(match do_art(&app, cx.host(), id, &n).await {
        Ok(p) => serve_picture(&p, "private, max-age=604800"),
        Err(f) => f.into_response(),
    })
}

async fn search(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_search(&app, cx.host(), &who, id, first(&q, "q")).await))
}

async fn match_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_match(&app, cx.host(), &who, id, &raw).await))
}

async fn match_delete(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_unmatch(&app, cx.host(), &who, id).await))
}

async fn game_refresh(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_game_refresh(&app, cx.host(), &who, id).await))
}

async fn meta_status(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_meta_status(&app, &who).await))
}

async fn meta_refetch(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_meta_refetch(&app, &who).await))
}

async fn online_get(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_online(&app, &who)))
}

async fn online_put(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_put_online(&app, &who, &raw)))
}

async fn sources_get(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_sources(&app, &who).await))
}

async fn sources_put(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_put_sources(&app, &who, &raw).await))
}

async fn source_test(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_source_test(&app, &who, &id, &raw).await))
}

async fn library_refresh(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(lib) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("no such library")))) };
    Ok(done(do_library_refresh(&app, &who, lib).await))
}

async fn library_refresh_get(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    who.admin_only()?;
    let Ok(lib) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("no such library")))) };
    Ok(done(library_refresh_state(&app, lib).map(|v| (200, v))))
}
