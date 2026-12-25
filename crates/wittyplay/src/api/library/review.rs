// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Everything about putting a games library right: the
//! list of files a scan wasn't sure about, how an import is going, and fixing one game. Files aren't
//! touched by any of it: each choice is kept in WittyPlay's own database, and the next scan goes by
//! it (the server is asked for one straight away).

use crate::api::AppState;
use crate::app::App;
use crate::consoles::console_known;
use crate::fetch::Local;
use crate::gameitem::{Game, item_console, path_base, visible_game};
use crate::play::prepare::wanted;
use crate::scans::LIBRARY_KIND;
use crate::web::{Done, Fail, Who, body, done, first, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use witty::host::{HostClient, Library, ListItemsParams};
use witty::web::{Path, Query, Response, Router, get, post, put};
use witty::{Cx, Problem};
use wittyplay_archive::Listing;
use wittyplay_core::Console;
use wittyplay_scan::ScanError;
use wittyplay_scan::store as scan;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/libraries/{id}/games/review", get(review))
        .route("/libraries/{id}/games/review/apply", post(review_apply))
        .route("/libraries/{id}/games/import", get(import))
        .route("/libraries/{id}/games/scan", witty::web::delete(scan_cancel))
        .route("/games/{id}/versions", get(versions))
        .route("/games/{id}/version", put(version_pick))
        .route("/games/{id}/split", post(split))
        .route("/games/{id}/console", put(console_fix))
        .route("/games/{id}/not-a-game", post(not_a_game))
        .route("/games/scanning", get(scanning))
        .route("/libraries/{id}/scan", get(scan_get).post(scan_start))
}

/// The server's code for a library that isn't the module's to stop a scan of.
const NOT_HELD: &str = "WM4009";

fn scan_fail(e: ScanError) -> Fail {
    Fail::failed("WittyPlay can't keep that", e)
}

/// The games libraries the person `host` asks for may see.
async fn games_libraries(host: &HostClient) -> Result<Vec<Library>, Fail> {
    let libs = host.list_libraries().await.map_err(|p| Fail::host(&p, 502, "PLAY502", "the server can't be reached right now"))?;
    Ok(libs.libraries.into_iter().filter(|l| l.kind == LIBRARY_KIND).collect())
}

/// The games library a route names, as the server has it: its id, or the refusal.
pub async fn games_library(host: &HostClient, id: i64) -> Result<i64, Fail> {
    let known = games_libraries(host).await?.iter().any(|l| l.id == id.to_string());
    if known { Ok(id) } else { Err(Fail::not_found("library not found")) }
}

/// Asks the server to scan a library again, after someone said what a file is.
pub async fn rescan(host: &HostClient, library: i64) {
    if let Err(p) = host.rescan_library(&library.to_string()).await {
        tracing::warn!(cat = "games", library, err = %p, "asking the server to scan a games library");
    }
}

fn int(q: &[(String, String)], name: &str, def: usize) -> usize {
    first(q, name).and_then(|v| v.parse::<i64>().ok()).map_or(def, |n| n.max(0) as usize)
}

/// GET /libraries/{id}/games/review?kind=needs|blocked|left|ignored|duplicate&limit=&offset=
pub async fn do_review(app: &App, host: &HostClient, who: &Who, library: i64, kind: &str, limit: usize, offset: usize) -> Done {
    who.admin_only()?;
    let lib = games_library(host, library).await?;
    if !matches!(kind, "" | "needs" | "blocked" | "left" | "ignored" | "duplicate") {
        return Err(Fail::bad("no such list"));
    }
    let db = app.db()?;
    let out = scan::review_list(&db, lib, kind, limit, offset).map_err(scan_fail)?;
    Ok((200, serde_json::to_value(out).unwrap_or(Value::Null)))
}

#[derive(Deserialize)]
struct ApplyBody {
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    action: String,
    #[serde(default)]
    console: String,
}

/// POST /libraries/{id}/games/review/apply {ids, action: add|ignore|forget, console}
///
/// `add` says these are games for `console`, `ignore` says they aren't games, and `forget` takes
/// back whatever was said. A scan follows, and it only has to read what changed.
pub async fn do_review_apply(app: &App, host: &HostClient, who: &Who, library: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let lib = games_library(host, library).await?;
    let mut b: ApplyBody = body(raw, 1 << 20)?;
    if b.ids.is_empty() || b.ids.len() > 5000 {
        return Err(Fail::bad("say which files, up to 5,000 at a time"));
    }
    match b.action.as_str() {
        "add" => {
            if !console_known(&b.console) {
                return Err(Fail::bad("no such console"));
            }
        }
        "ignore" | "forget" => b.console.clear(),
        _ => return Err(Fail::bad("the action is add, ignore or forget")),
    }
    let db = app.db()?;
    let mut applied = 0;
    for id in &b.ids {
        match scan::decide_reviewed(&db, lib, *id, &b.action, &b.console) {
            Ok(_) => applied += 1,
            Err(ScanError::NotFound) => {}
            Err(e) => return Err(scan_fail(e)),
        }
    }
    if applied > 0 {
        rescan(host, lib).await;
    }
    Ok((200, json!({"applied": applied})))
}

/// GET /libraries/{id}/games/import: how far a library's import has got, in one answer: the scan
/// going on (null when none is), the details still being looked up, and the files to look at.
pub async fn do_import(app: &App, host: &HostClient, module: &HostClient, who: &Who, library: i64) -> Done {
    who.admin_only()?;
    let lib = games_library(host, library).await?;
    let review = {
        let db = app.db()?;
        scan::review_counts(&db, lib).map_err(scan_fail)?
    };
    let mut games: BTreeMap<String, i64> = BTreeMap::new();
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
            .map_err(|p| Fail::host(&p, 502, "PLAY502", "the server can't be reached right now"))?;
        for it in &page.items {
            let c = item_console(it);
            if !c.is_empty() {
                *games.entry(c).or_default() += 1;
            }
        }
        match page.next {
            Some(n) if !n.is_empty() => cursor = Some(n),
            _ => break,
        }
    }
    let lookup = app.worker().map(|w| w.status());
    app.scans.catch_up(module).await;
    let scan = app.scans.of(&lib.to_string());
    Ok((200, json!({"scanning": scan.is_some(), "scan": scan, "lookup": lookup, "review": review, "games": games})))
}

/// DELETE /libraries/{id}/games/scan: stops the scan of a games library at its next file. What it
/// has added stays, and the next scan goes on from there.
pub async fn do_scan_cancel(app: &App, host: &HostClient, who: &Who, library: i64) -> Done {
    who.admin_only()?;
    let lib = games_library(host, library).await?.to_string();
    match host.cancel_library_scan(&lib).await {
        Ok(()) => {
            app.hooks.stopping(library);
            Ok((200, json!({"cancelled": true})))
        }
        Err(p) if p.status == 404 => {
            app.scans.forget(&lib);
            Err(Fail::not_found("this library isn't being scanned"))
        }
        Err(p) if p.code == NOT_HELD => {
            Err(Fail::new(403, "PLAY403", "the server lets this scan be stopped only from its own Libraries settings"))
        }
        Err(p) => Err(Fail::host(&p, 502, "PLAY502", "the server can't be reached right now")),
    }
}

/// A game a `/games/{id}/...` route names, if the person asking may see it, with the path the scan
/// tables are keyed by.
async fn game_at(app: &App, host: &HostClient, id: i64) -> Result<(Game, String), Fail> {
    let g = visible_game(host, id).await.map_err(|_| Fail::not_found("not found"))?;
    let p = crate::beside::scan_path(app, &g);
    if p.is_empty() {
        return Err(Fail::not_found("not found"));
    }
    Ok((g, p))
}

/// The largest archive a game's page brings here just to list what is inside. A set of versions is small; a bigger
/// one lists them once it has been played.
const PAGE_FETCH_MOST: i64 = 64 << 20;

/// A game's archive, brought here: `None` when it is bigger than `most` and isn't here yet.
async fn archive_here(app: &App, host: &HostClient, game: &Game, most: i64) -> Result<Option<Arc<Local>>, Fail> {
    crate::api::games::archive_settings(app, host).await;
    let want = wanted(app, host, game).await?;
    let all = app.play.fetched(app).map_err(|e| Fail::new(500, "PLAY500", e))?;
    if let Some(l) = all.here(&want) {
        return Ok(Some(Arc::new(l)));
    }
    if want.total() > most {
        return Ok(None);
    }
    Ok(Some(Arc::new(all.bring(host, &want).await.map_err(|e| Fail::new(422, "PLAY422", e))?)))
}

/// The files an archive holds, read in a worker of their own.
async fn archive_listing(path: std::path::PathBuf) -> Result<Listing, Fail> {
    tokio::task::spawn_blocking(move || wittyplay_archive::list(&path))
        .await
        .map_err(|e| Fail::failed("the archive couldn't be read", e))?
        .map_err(|e| Fail::new(422, "PLAY422", e.to_string()))
}

/// The files of a game's archive its console can play.
fn playable<'a>(l: &'a Listing, c: &'a Console) -> impl Iterator<Item = &'a wittyplay_archive::Entry> {
    l.entries.iter().filter(|e| c.accepts(&wittyplay_core::paths::ext(&e.name).to_lowercase()))
}

/// The versions inside a set: each file the console can play, with what its name's tags say, whether
/// it is altered (a hack, a bad dump), and which one plays. None when there is no choice to make.
async fn versions_inside(app: &App, host: &HostClient, it: &Game, p: &str) -> Option<Vec<Value>> {
    if !wittyplay_archive::is_archive(p) {
        return None;
    }
    let console = wittyplay_core::by_id(&it.console)?;
    // A damaged archive has no list to offer; playing it says what is wrong with it.
    let local = archive_here(app, host, it, PAGE_FETCH_MOST).await.ok()??;
    let l = archive_listing(local.path(it.path())).await.ok()?;
    let files: Vec<&wittyplay_archive::Entry> = playable(&l, &console).collect();
    if files.len() < 2 {
        return None;
    }
    // Which one plays goes by the library's order of regions.
    crate::api::games::archive_settings(app, host).await;
    let pinned = crate::api::games::item_entry(app, it);
    let plays = match wittyplay_archive::in_library(it.library, || wittyplay_archive::choose_entry(&l, &console, path_base(p), &pinned)) {
        Ok(plan) if plan.want.len() == 1 => plan.want[0].name.clone(),
        Ok(plan) => plan.entry,
        Err(_) => String::new(),
    };
    Some(
        files
            .iter()
            .map(|e| {
                let stem = wittyplay_scan::names::game_base_name(path_base(&e.name));
                let (title, tags) = wittyplay_scan::names::parse_game_name(&stem);
                let mut v = json!({"entry": e.name, "label": if tags.is_empty() { title } else { tags }});
                if wittyplay_archive::altered(&e.name) {
                    v["altered"] = json!(true);
                }
                if e.name == plays {
                    v["current"] = json!(true);
                }
                v
            })
            .collect(),
    )
}

/// GET /games/{id}/versions: its other versions, in files of their own, the files inside its archive,
/// and its discs.
pub async fn do_versions(app: &App, host: &HostClient, id: i64) -> Done {
    let (it, p) = game_at(app, host, id).await?;
    let db = app.db()?;
    let listed = scan::listed_game(&db, it.library, &p).unwrap_or_else(|_| scan::Listed {
        library: it.library,
        path: p.clone(),
        ..Default::default()
    });
    let head = if listed.version_of.is_empty() { p.clone() } else { listed.version_of.clone() };
    let kids = scan::versions_of(&db, it.library, &head).unwrap_or_default();
    // Which of them the person may see: the server says, for the ones whose ids are known.
    let head_id = if head == p { it.id } else { scan::item_at(&db, it.library, &head) };
    let mut ids: Vec<i64> = Vec::new();
    if head_id > 0 {
        ids.push(head_id);
    }
    ids.extend(kids.iter().map(|k| k.item).filter(|i| *i > 0));
    let mut visible = std::collections::BTreeSet::from([it.id]);
    if ids.len() > 1
        && let Ok(v) = crate::api::library::pictures::visible_ids(host, &ids).await
    {
        visible.extend(v);
    }
    let mut versions: Vec<Value> = Vec::new();
    if head != p {
        if head_id > 0 && visible.contains(&head_id) {
            let label = scan::listed_game(&db, it.library, &head).map(|h| h.tagline).unwrap_or_default();
            versions.push(json!({"id": head_id, "label": label}));
        }
    } else {
        versions.push(json!({"id": it.id, "label": listed.tagline, "current": true}));
    }
    for k in &kids {
        if k.item <= 0 || !visible.contains(&k.item) {
            continue;
        }
        let label = if k.label.is_empty() { k.tagline.clone() } else { k.label.clone() };
        let mut v = json!({"id": k.item, "label": label});
        if k.item == it.id {
            v["current"] = json!(true);
        }
        versions.push(v);
    }
    let mut out = json!({"versions": versions});
    if let Some(inside) = versions_inside(app, host, &it, &p).await {
        out["inside"] = Value::Array(inside);
    }
    if !listed.discs.is_empty() {
        out["discs"] = serde_json::to_value(&listed.discs).unwrap_or(Value::Null);
    }
    Ok((200, out))
}

#[derive(Deserialize, Default)]
struct EntryBody {
    #[serde(default)]
    entry: String,
}

/// PUT /games/{id}/version {entry}: which file in an archive to play. Empty goes back to choosing by
/// itself; anything else has to be a file the archive holds and the game's console can play.
pub async fn do_version_pick(app: &App, host: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let (it, p) = game_at(app, host, id).await?;
    let b: EntryBody = body(raw, 8192)?;
    if !b.entry.is_empty() {
        let none = || Fail::bad("this game's archive has no such file");
        if !wittyplay_archive::is_archive(&p) {
            return Err(none());
        }
        let console = wittyplay_core::by_id(&it.console).ok_or_else(none)?;
        let local = archive_here(app, host, &it, i64::MAX).await?.ok_or_else(none)?;
        let l = archive_listing(local.path(it.path())).await?;
        if !playable(&l, &console).any(|e| e.name == b.entry) {
            return Err(none());
        }
    }
    let db = app.db()?;
    scan::pin_entry(&db, it.library, &p, &b.entry).map_err(scan_fail)?;
    // That's a different file, so what's known about it is worked out again.
    let _ = app.exec("UPDATE wittyplay_game_details SET chosen_entry = ?, file_size = -1 WHERE item_id = ?", &[&b.entry, &it.id]);
    Ok((200, json!({"entry": b.entry})))
}

/// POST /games/{id}/split: a version becomes a game of its own, and stays one.
pub async fn do_split(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    who.admin_only()?;
    let (it, p) = game_at(app, host, id).await?;
    scan::decide(&*app.db()?, it.library, &p, "own", "").map_err(scan_fail)?;
    rescan(host, it.library).await;
    Ok((200, json!({"ok": true})))
}

/// PUT /games/{id}/console {console}: this file is really for another console.
pub async fn do_console_fix(app: &App, host: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let (it, p) = game_at(app, host, id).await?;
    #[derive(Deserialize, Default)]
    struct B {
        #[serde(default)]
        console: String,
    }
    let b: B = body(raw, 1 << 20)?;
    if !console_known(&b.console) {
        return Err(Fail::bad("no such console"));
    }
    scan::decide(&*app.db()?, it.library, &p, "add", &b.console).map_err(scan_fail)?;
    rescan(host, it.library).await;
    Ok((200, json!({"console": b.console})))
}

/// POST /games/{id}/not-a-game: this isn't a game. Its file stays where it is, and it goes to the
/// list of what's been left out, from where it can be brought back.
pub async fn do_not_a_game(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    who.admin_only()?;
    let (it, p) = game_at(app, host, id).await?;
    scan::decide(&*app.db()?, it.library, &p, "ignore", "").map_err(scan_fail)?;
    rescan(host, it.library).await;
    Ok((200, json!({"ok": true})))
}

macro_rules! id_of {
    ($id:expr, $msg:expr) => {
        match path_int(&$id, "id") {
            Ok(i) => i,
            Err(_) => return Ok(done(Err(Fail::bad($msg)))),
        }
    };
}

async fn review(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_review(&app, cx.host(), &who, lib, first(&q, "kind").unwrap_or(""), int(&q, "limit", 200), int(&q, "offset", 0)).await))
}

async fn review_apply(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_review_apply(&app, cx.host(), &who, lib, &raw).await))
}

async fn import(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_import(&app, cx.host(), cx.host_as_module(), &who, lib).await))
}

async fn scan_cancel(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_scan_cancel(&app, cx.host(), &who, lib).await))
}

async fn versions(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    let id = id_of!(id, "bad id");
    Ok(done(do_versions(&app, cx.host(), id).await))
}

async fn version_pick(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = id_of!(id, "bad id");
    Ok(done(do_version_pick(&app, cx.host(), &who, id, &raw).await))
}

async fn split(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = id_of!(id, "bad id");
    Ok(done(do_split(&app, cx.host(), &who, id).await))
}

async fn console_fix(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = id_of!(id, "bad id");
    Ok(done(do_console_fix(&app, cx.host(), &who, id, &raw).await))
}

async fn not_a_game(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = id_of!(id, "bad id");
    Ok(done(do_not_a_game(&app, cx.host(), &who, id).await))
}

/// GET /games/scanning: the games libraries being scanned now that the person may see, how far each
/// has got, and the games found in it so far.
pub async fn do_scanning(app: &App, host: &HostClient, module: &HostClient) -> Done {
    app.scans.catch_up(module).await;
    if app.scans.idle() {
        return Ok((200, json!({"scanning": []})));
    }
    let list: Vec<Value> = games_libraries(host)
        .await?
        .iter()
        .filter_map(|l| {
            let s = app.scans.of(&l.id)?;
            Some(json!({"library": l.id.parse::<i64>().ok()?, "name": l.name, "found": s.found, "consoles": s.consoles, "files": s.files, "items": s.items}))
        })
        .collect();
    Ok((200, json!({"scanning": list})))
}

async fn scanning(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    Ok(done(do_scanning(&app, cx.host(), cx.host_as_module()).await))
}

/// GET /libraries/{id}/scan: whether a games library is being scanned, and how far it has got, for
/// whoever may see the library.
pub async fn do_scan_state(app: &App, host: &HostClient, module: &HostClient, library: i64) -> Done {
    let id = library.to_string();
    let lib = games_libraries(host).await?.into_iter().find(|l| l.id == id).ok_or_else(|| Fail::not_found("library not found"))?;
    app.scans.catch_up(module).await;
    let at = app.scans.of(&id);
    if at.is_none() && !lib.scanning {
        return Ok((200, json!({"scanning": false, "progress": null})));
    }
    // A library the server lists as being scanned with no scan of it running waits behind another.
    let waiting = at.is_none() && module.get_library_scan(&id).await.is_ok_and(|s| !s.running);
    let at = at.unwrap_or_default();
    let mode = if app.scans.is_full(&id) { "full" } else { "changes" };
    let mut progress = json!({"done": at.files, "items": at.items, "games": at.found, "mode": mode});
    if waiting {
        progress["phase"] = json!("waiting");
    }
    Ok((200, json!({"scanning": true, "progress": progress})))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScanBody {
    mode: String,
}

/// POST /libraries/{id}/scan {mode?: changes|full}: asks the server to scan a games library.
/// `full` first forgets what the scan store decided about each file, so every one is read again;
/// what an administrator said a file is stays. `started` is false when a scan is already going.
pub async fn do_scan_start(app: &App, host: &HostClient, who: &Who, library: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let id = library.to_string();
    let lib = games_libraries(host).await?.into_iter().find(|l| l.id == id).ok_or_else(|| Fail::not_found("library not found"))?;
    let b: ScanBody = if raw.is_empty() { ScanBody::default() } else { crate::web::body(raw, 1024)? };
    let mode = match b.mode.as_str() {
        "" | "changes" => "changes",
        "full" => "full",
        _ => return Err(Fail::bad("mode is changes or full")),
    };
    if lib.scanning || app.scans.of(&id).is_some() {
        return Ok((200, json!({"started": false, "mode": mode})));
    }
    if mode == "full" {
        let db = app.db()?;
        scan::reread_all(&db, library).map_err(scan_fail)?;
    }
    match host.rescan_library(&id).await {
        Ok(_) => {}
        Err(p) if p.status == 409 => return Ok((200, json!({"started": false, "mode": mode}))),
        Err(p) => return Err(Fail::host(&p, 502, "PLAY502", "the server can't scan the library right now")),
    }
    if mode == "full" {
        app.scans.note_full(&id);
    }
    Ok((200, json!({"started": true, "mode": mode})))
}

async fn scan_get(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_scan_state(&app, cx.host(), cx.host_as_module(), lib).await))
}

async fn scan_start(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let lib = id_of!(id, "bad id");
    Ok(done(do_scan_start(&app, cx.host(), &who, lib, &raw).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::serve;
    use std::sync::Mutex;
    use witty::host::{GetItemParams, HostApi, Item, ItemFile, Libraries, Library, ScanStarted};

    struct Server {
        scans: Arc<Mutex<Vec<String>>>,
    }

    fn item(id: &str, file: &str) -> Item {
        let mut it = Item {
            id: id.into(),
            library: "1".into(),
            kind: "game".into(),
            module: Some("wittyplay".into()),
            module_kind: Some("game".into()),
            title: "T".into(),
            ..Default::default()
        };
        it.files.push(ItemFile { path: file.into(), ..Default::default() });
        it.fields.insert(crate::gameitem::FIELD_CONSOLE.into(), "snes".into());
        it
    }

    impl HostApi for Server {
        type Ctx = ();
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            Ok(Libraries {
                libraries: vec![
                    Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() },
                    Library { id: "2".into(), name: "Movies".into(), kind: "movies".into(), ..Default::default() },
                    Library { id: "3".into(), name: "More games".into(), kind: "games".into(), ..Default::default() },
                ],
            })
        }
        async fn rescan_library(&self, (): (), id: String) -> Result<ScanStarted, Problem> {
            self.scans.lock().unwrap().push(id);
            Ok(ScanStarted { task: "t".into() })
        }
        async fn cancel_library_scan(&self, (): (), id: String) -> Result<(), Problem> {
            match id.as_str() {
                "1" => {
                    self.scans.lock().unwrap().push("cancel 1".into());
                    Ok(())
                }
                "3" => Err(Problem::new(403, NOT_HELD, "Not this module's library", "")),
                _ => Err(Problem::new(404, "WM4001", "It isn't there", "")),
            }
        }
        async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
            if id == "5" { Ok(item("5", "snes/a.sfc")) } else { Err(Problem::new(404, "WM404", "no", "")) }
        }
        async fn list_items(&self, (): (), _: ListItemsParams) -> Result<witty::host::ItemPage, Problem> {
            Ok(witty::host::ItemPage { items: vec![item("5", "snes/a.sfc"), item("6", "snes/b.sfc")], next: None })
        }
    }

    fn fresh() -> (tempfile::TempDir, App) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        (d, a)
    }

    /// Fixing games: only administrators, only a known console, and a scan is asked for after.
    #[tokio::test]
    async fn fixing_games_asks_for_a_scan() {
        let scans = Arc::new(Mutex::new(vec![]));
        let (_h, host) = serve(Server { scans: scans.clone() }).await;
        let (_d, app) = fresh();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let plain = Who { id: 2, ..Default::default() };
        assert_eq!(do_review(&app, &host, &plain, 1, "", 10, 0).await.unwrap_err().status, 403);
        assert_eq!(do_review(&app, &host, &admin, 2, "", 10, 0).await.unwrap_err().message, "library not found");
        assert_eq!(do_review(&app, &host, &admin, 1, "nonsense", 10, 0).await.unwrap_err().message, "no such list");
        let (_, v) = do_review(&app, &host, &admin, 1, "needs", 10, 0).await.unwrap();
        assert_eq!(v["total"], 0);
        assert_eq!(
            do_review_apply(&app, &host, &admin, 1, br#"{"ids":[],"action":"add"}"#).await.unwrap_err().message,
            "say which files, up to 5,000 at a time"
        );
        assert_eq!(
            do_review_apply(&app, &host, &admin, 1, br#"{"ids":[1],"action":"add","console":"nope"}"#).await.unwrap_err().message,
            "no such console"
        );
        assert_eq!(
            do_review_apply(&app, &host, &admin, 1, br#"{"ids":[1],"action":"x"}"#).await.unwrap_err().message,
            "the action is add, ignore or forget"
        );
        let (_, v) = do_review_apply(&app, &host, &admin, 1, br#"{"ids":[1],"action":"ignore"}"#).await.unwrap();
        assert_eq!(v["applied"], 0, "no such file in the list");
        assert!(scans.lock().unwrap().is_empty());
        assert_eq!(do_console_fix(&app, &host, &admin, 5, br#"{"console":"nope"}"#).await.unwrap_err().message, "no such console");
        let (_, v) = do_console_fix(&app, &host, &admin, 5, br#"{"console":"nes"}"#).await.unwrap();
        assert_eq!(v["console"], "nes");
        do_not_a_game(&app, &host, &admin, 5).await.unwrap();
        do_split(&app, &host, &admin, 5).await.unwrap();
        assert_eq!(scans.lock().unwrap().as_slice(), ["1", "1", "1"]);
        assert_eq!(do_not_a_game(&app, &host, &plain, 5).await.unwrap_err().status, 403);
        assert_eq!(do_split(&app, &host, &admin, 99).await.unwrap_err().message, "not found");
    }

    /// The versions of a game, the import's counts, and an archive entry.
    #[tokio::test]
    async fn versions_import_and_entry() {
        let (_h, host) = serve(Server { scans: Arc::new(Mutex::new(vec![])) }).await;
        let (_d, app) = fresh();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let (_, v) = do_versions(&app, &host, 5).await.unwrap();
        assert_eq!(v["versions"][0]["id"], 5);
        assert_eq!(v["versions"][0]["current"], true);
        let (_, i) = do_import(&app, &host, &host, &admin, 1).await.unwrap();
        assert_eq!((i["scanning"].clone(), i["games"]["snes"].clone()), (json!(false), json!(2)));
        // A game that isn't an archive has nothing inside to choose.
        assert!(v.get("inside").is_none(), "{v}");
        for body in [br#"{"entry":"../x"}"#.as_slice(), br#"{"entry":"disc/a.sfc"}"#] {
            assert_eq!(do_version_pick(&app, &host, &admin, 5, body).await.unwrap_err().message, "this game's archive has no such file");
        }
        assert_eq!(do_version_pick(&app, &host, &admin, 5, br#"{"entry":""}"#).await.unwrap().1["entry"], "");
    }

    /// Which games libraries are being scanned, how far, and what they hold so far; the import of
    /// one says the same; and an administrator can stop one.
    #[tokio::test]
    async fn a_scan_is_seen_and_stopped() {
        let calls = Arc::new(Mutex::new(vec![]));
        let (_h, host) = serve(Server { scans: calls.clone() }).await;
        let (_d, app) = fresh();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        assert_eq!(do_scanning(&app, &host, &host).await.unwrap().1, json!({"scanning": []}));
        assert_eq!(do_import(&app, &host, &host, &admin, 1).await.unwrap().1["scan"], Value::Null);

        app.scans.on_progress(&json!({"library": "1", "scan": "s1"}));
        app.scans.on_progress(&json!({"library": "2", "scan": "s2"})); // a library of films
        app.scans.note_games("1", ["snes", "nes", "snes"]);
        app.scans.on_progress(&json!({"library": "1", "scan": "s1", "done": 30, "found": 2}));
        let one = json!({"library": 1, "name": "Games", "found": 3, "consoles": {"nes": 1, "snes": 2}, "files": 30, "items": 2});
        assert_eq!(do_scanning(&app, &host, &host).await.unwrap().1, json!({"scanning": [one]}));
        let (_, i) = do_import(&app, &host, &host, &admin, 1).await.unwrap();
        assert_eq!((&i["scanning"], &i["scan"]["files"], &i["scan"]["found"]), (&json!(true), &json!(30), &json!(3)), "{i}");

        let plain = Who { id: 2, ..Default::default() };
        assert_eq!(do_scan_cancel(&app, &host, &plain, 1).await.unwrap_err().status, 403);
        assert_eq!(do_scan_cancel(&app, &host, &admin, 2).await.unwrap_err().message, "library not found");
        assert_eq!(do_scan_cancel(&app, &host, &admin, 1).await.unwrap().1, json!({"cancelled": true}));
        assert_eq!(calls.lock().unwrap().as_slice(), ["cancel 1"]);
        let refused = do_scan_cancel(&app, &host, &admin, 3).await.unwrap_err();
        assert!(refused.status == 403 && refused.message.contains("Libraries settings"), "{refused:?}");
        app.scans.on_finished(&json!({"library": "1", "scan": "s1"}));
        assert_eq!(do_scanning(&app, &host, &host).await.unwrap().1, json!({"scanning": []}));
    }

    /// The state of a scan is for whoever may see the library, and says how far it has got.
    #[tokio::test]
    async fn scan_state_says_how_far_a_scan_has_got() {
        let server = Server { scans: Default::default() };
        let (_h, host) = serve(server).await;
        let (_d, app) = fresh();
        let (s, v) = do_scan_state(&app, &host, &host, 1).await.unwrap();
        assert_eq!((s, v), (200, json!({"scanning": false, "progress": null})));
        app.scans.on_progress(&json!({"library": "1", "scan": "a", "done": 40, "found": 12}));
        app.scans.note_games("1", ["snes"]);
        let (_, v) = do_scan_state(&app, &host, &host, 1).await.unwrap();
        assert_eq!(v, json!({"scanning": true, "progress": {"done": 40, "items": 12, "games": 1, "mode": "changes"}}));
        assert_eq!(do_scan_state(&app, &host, &host, 2).await.unwrap_err().status, 404, "not a games library");
    }

    /// Only an administrator starts a scan; a second is not started while one goes on.
    #[tokio::test]
    async fn scan_start_asks_the_server() {
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let (_h, host) = serve(Server { scans: asked.clone() }).await;
        let (_d, app) = fresh();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let other = Who { id: 2, ..Default::default() };
        assert_eq!(do_scan_start(&app, &host, &other, 1, b"").await.unwrap_err().status, 403);
        assert_eq!(do_scan_start(&app, &host, &admin, 2, b"").await.unwrap_err().status, 404);
        assert_eq!(do_scan_start(&app, &host, &admin, 1, br#"{"mode":"all"}"#).await.unwrap_err().status, 400);
        assert!(asked.lock().unwrap().is_empty());
        let (_, v) = do_scan_start(&app, &host, &admin, 1, b"").await.unwrap();
        assert_eq!(v, json!({"started": true, "mode": "changes"}));
        // A full scan forgets what was decided about each file, and keeps what an administrator said.
        let db = app.db().unwrap();
        db.lock()
            .execute("INSERT INTO game_files(library, path, console, size, mtime, version, verdict) VALUES(1,'a','snes',1,1,7,'{}')", [])
            .unwrap();
        scan::decide(&db, 1, "a", "ignore", "").unwrap();
        let (_, v) = do_scan_start(&app, &host, &admin, 1, br#"{"mode":"full"}"#).await.unwrap();
        assert_eq!(v, json!({"started": true, "mode": "full"}));
        let count = |sql: &str| db.lock().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT version FROM game_files WHERE library = 1"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM game_decisions WHERE library = 1"), 1);
        assert!(app.scans.is_full("1"));
        assert_eq!(asked.lock().unwrap().len(), 2);
        app.scans.on_progress(&json!({"library": "1", "scan": "a"}));
        let (_, v) = do_scan_start(&app, &host, &admin, 1, b"").await.unwrap();
        assert_eq!(v["started"], false);
        assert_eq!(asked.lock().unwrap().len(), 2);
    }

    struct Queued;

    impl HostApi for Queued {
        type Ctx = ();
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            Ok(Libraries { libraries: vec![Library { id: "1".into(), kind: "games".into(), scanning: true, ..Default::default() }] })
        }
        async fn get_library_scan(&self, (): (), _: String) -> Result<witty::host::LibraryScan, Problem> {
            Ok(witty::host::LibraryScan::default())
        }
    }

    /// A library that waits its turn says so.
    #[tokio::test]
    async fn a_scan_that_waits_says_so() {
        let (_h, host) = serve(Queued).await;
        let (_d, app) = fresh();
        let (_, v) = do_scan_state(&app, &host, &host, 1).await.unwrap();
        assert_eq!((v["scanning"].clone(), v["progress"]["phase"].clone()), (json!(true), json!("waiting")));
    }
}
