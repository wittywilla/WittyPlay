// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's own index of the games in each games library: the few fields a listing sorts, filters and
//! searches by, and the game as the pages draw it, so `GET /games` and the home screen answer from SQL and
//! never ask the host to list every game again.
//!
//! Why a table in the module's database and not memory: a library may hold 20,000 games, and the shape of
//! each is about a kilobyte. In memory that is 20 MB held for as long as the module runs, on the hardware
//! that can least spare it; in the database it costs nothing while idle, survives a restart, and SQLite
//! sorts, filters and pages it without this process holding more than one page of games.
//!
//! What is in it is every game of the library as the module itself sees it (not as one person's profile
//! does): what a person may see is still the host's to say, and is asked of it for each call (see
//! `api/listing.rs`).
//!
//! Keeping it right, with no timer and no polling:
//! * a library is read from the host once, when a call first needs it, and again when the host says a scan
//!   finished (events can be missed while the module isn't running) and after a restart: a library is
//!   *warm* only once it has been read since the module started, and a scan's end makes it cold again;
//! * `library.item.added` and `library.item.changed` read that one item and replace its row (and drop it if it
//!   is no longer a game), `library.item.removed` drops the row, `library.removed` drops the library;
//! * what the module itself describes (scan hooks) is written into its row as it is described.
//!
//! What a lookup found (players, series) and what a person keeps (favourite, plays) are in tables of their
//! own that a listing joins, so they are never out of date here.

use crate::app::App;
use crate::gameindex_shape::{Row, row_of};
use crate::web::Fail;
use rusqlite::params;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use witty::Problem;
use witty::host::{GetItemParams, HostClient, Item, ListItemsParams};

/// The most games of one library that are read.
pub const READ_MOST: usize = 20_000;

/// What the index remembers in memory: which libraries are warm, and one reader at a time.
#[derive(Default)]
pub struct GameIndex {
    warm: Mutex<HashSet<String>>,
    reading: tokio::sync::Mutex<()>,
}

impl GameIndex {
    fn is_warm(&self, library: &str) -> bool {
        self.warm.lock().unwrap_or_else(PoisonError::into_inner).contains(library)
    }
    fn set_warm(&self, library: &str) {
        self.warm.lock().unwrap_or_else(PoisonError::into_inner).insert(library.to_string());
    }
    fn cool(&self, library: Option<&str>) {
        let mut w = self.warm.lock().unwrap_or_else(PoisonError::into_inner);
        match library {
            Some(l) => {
                w.remove(l);
            }
            None => w.clear(),
        }
    }
}

fn fail(e: rusqlite::Error) -> Fail {
    Fail::failed("WittyPlay can't read that", e)
}

/// Replaces what the index holds of a library.
fn replace_library(app: &App, library: &str, rows: &[Row]) -> Result<(), Fail> {
    let db = app.db()?;
    let c = db.lock();
    let tx = c.unchecked_transaction().map_err(fail)?;
    tx.execute("DELETE FROM wittyplay_game_index WHERE library_id = ?", [library.parse::<i64>().unwrap_or(0)]).map_err(fail)?;
    for r in rows {
        insert(&tx, r).map_err(fail)?;
    }
    tx.commit().map_err(fail)
}

fn insert(c: &rusqlite::Connection, r: &Row) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT OR REPLACE INTO wittyplay_game_index
         (item_id, library_id, console, title_key, names, genre_key, genres, collections, year, score, added, poster, shape)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )?
    .execute(params![
        r.id,
        r.library,
        r.console,
        r.title_key,
        r.names,
        r.genre_key,
        r.genres,
        r.collections,
        r.year,
        r.score,
        r.added,
        r.poster,
        r.shape
    ])
    .map(|_| ())
}

/// Reads a library from the host (as the module, so every game of it) when it is cold.
pub async fn ensure(app: &App, module: &HostClient, library: &str) -> Result<(), Problem> {
    if app.index.is_warm(library) {
        return Ok(());
    }
    let _one = app.index.reading.lock().await;
    if app.index.is_warm(library) {
        return Ok(());
    }
    let mut rows = vec![];
    let mut cursor = None;
    loop {
        let q = ListItemsParams {
            library: Some(library.into()),
            kind: Some(crate::gameitem::GAME_KIND.into()),
            limit: Some(500),
            cursor: cursor.clone(),
            detail: Some(true),
            ..Default::default()
        };
        let p = module.list_items(&q).await?;
        rows.extend(p.items.iter().filter_map(row_of));
        match p.next {
            Some(n) if !n.is_empty() && rows.len() < READ_MOST => cursor = Some(n),
            _ => break,
        }
    }
    replace_library(app, library, &rows).map_err(Problem::from)?;
    app.index.set_warm(library);
    Ok(())
}

/// Puts one game's row right, if its library is warm (a cold one is read whole when it is next needed).
pub fn note_item(app: &App, it: &Item) {
    if !app.index.is_warm(&it.library) {
        return;
    }
    let done = match row_of(it) {
        Some(r) => app.db().map_err(|e| e.message).and_then(|db| insert(&db.lock(), &r).map_err(|e| e.to_string())),
        None => remove_item(app, it.id.parse().unwrap_or(0)).map_err(|e| e.message),
    };
    if let Err(e) = done {
        tracing::warn!(cat = "games", err = %e, "the games index couldn't take a game");
        app.index.cool(Some(&it.library));
    }
}

fn remove_item(app: &App, id: i64) -> Result<(), Fail> {
    app.db()?.lock().execute("DELETE FROM wittyplay_game_index WHERE item_id = ?", [id]).map(|_| ()).map_err(fail)
}

fn text<'a>(data: &'a Value, k: &str) -> &'a str {
    data.get(k).and_then(Value::as_str).unwrap_or("")
}

/// `library.item.added` and `library.item.changed`: the item is read again and its row replaced.
pub async fn on_item_changed(app: &App, module: &HostClient, data: &Value) {
    let (library, id) = (text(data, "library"), text(data, "item"));
    if id.is_empty() || !app.index.is_warm(library) {
        return;
    }
    match module.get_item(id, &GetItemParams { detail: Some(true), ..Default::default() }).await {
        Ok(it) => note_item(app, &it),
        Err(e) if e.status == 404 => {
            let _ = remove_item(app, id.parse().unwrap_or(0));
        }
        // it couldn't be read: the library is read whole again when next needed
        Err(_) => app.index.cool(Some(library)),
    }
}

/// `library.item.removed`.
pub fn on_item_removed(app: &App, data: &Value) {
    if let Ok(id) = text(data, "item").parse::<i64>() {
        let _ = remove_item(app, id);
    }
}

/// `library.removed`.
pub fn on_library_removed(app: &App, data: &Value) {
    let l = text(data, "library");
    app.index.cool(Some(l));
    if let Ok(db) = app.db() {
        let id = l.parse::<i64>().unwrap_or(0);
        for t in ["wittyplay_game_index", "wittyplay_beside", "wittyplay_gamelists", "wittyplay_gamelist_games"] {
            let _ = db.lock().execute(&format!("DELETE FROM {t} WHERE library_id = ?"), [id]);
        }
        if let Err(e) = wittyplay_scan::store::forget_library(&db, id) {
            tracing::warn!(cat = "games", library = id, err = %e, "a library's scan couldn't be forgotten");
        }
    }
}

/// `library.scan.finished`: the library is read whole again when it is next needed.
pub fn on_scan_finished(app: &App, data: &Value) {
    let l = text(data, "library");
    app.index.cool((!l.is_empty()).then_some(l));
}

/// The games as the pages draw them (without what a person keeps), by number.
pub fn shapes(app: &App, ids: &[i64]) -> Result<HashMap<i64, Value>, Fail> {
    let mut out = HashMap::new();
    let db = app.db()?;
    let c = db.lock();
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut st = c.prepare(&format!("SELECT item_id, shape FROM wittyplay_game_index WHERE item_id IN ({marks})")).map_err(fail)?;
        let rows = st.query_map(rusqlite::params_from_iter(chunk), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(fail)?;
        for (id, s) in rows.flatten() {
            if let Ok(v) = serde_json::from_str(&s) {
                out.insert(id, v);
            }
        }
    }
    Ok(out)
}

/// What a person keeps about a game, as far as the pages draw it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mine {
    pub favourite: bool,
    pub plays: i64,
    pub last_played: i64,
}

/// A game as the pages draw it, with this person's own marks.
pub fn card(mut shape: Value, mine: &Mine) -> Value {
    if let Some(o) = shape.as_object_mut() {
        o.insert("favourite".into(), mine.favourite.into());
        o.insert("plays".into(), mine.plays.into());
        o.insert("lastPlayed".into(), mine.last_played.into());
    }
    shape
}

/// This person's favourites and plays, by game.
pub fn mine_of(app: &App, user: i64) -> Result<HashMap<i64, Mine>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st = c.prepare("SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ?").map_err(fail)?;
    let rows = st
        .query_map([user], |r| {
            Ok((r.get::<_, i64>(0)?, Mine { favourite: r.get::<_, i64>(1)? != 0, plays: r.get(2)?, last_played: r.get(3)? }))
        })
        .map_err(fail)?;
    Ok(rows.flatten().collect())
}

/// What the home screen cuts its shelves from.
#[derive(Debug, Clone)]
pub struct Light {
    pub id: i64,
    pub genres: Vec<String>,
    pub collections: Vec<String>,
    pub score: f64,
    pub year: Option<i64>,
    pub has_poster: bool,
}

/// A library's games, the most recently added first (at most `most`).
pub fn lights(app: &App, library: i64, most: usize) -> Result<Vec<Light>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st = c
        .prepare(
            "SELECT item_id, genres, collections, score, year, poster FROM wittyplay_game_index
             WHERE library_id = ? ORDER BY added IS NULL, added DESC, item_id LIMIT ?",
        )
        .map_err(fail)?;
    let split = |s: String| s.split('\n').filter(|x| !x.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let rows = st
        .query_map(params![library, most as i64], |r| {
            Ok(Light {
                id: r.get(0)?,
                genres: split(r.get(1)?),
                collections: split(r.get(2)?),
                score: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                year: r.get(4)?,
                has_poster: r.get::<_, i64>(5)? != 0,
            })
        })
        .map_err(fail)?;
    Ok(rows.flatten().collect())
}

/// The games, out of `ids`, that the person asking may see: the host answers for a call of `ids` (at most 500).
pub async fn visible(host: &HostClient, ids: &[i64]) -> Result<HashSet<i64>, Problem> {
    let mut out = HashSet::new();
    for chunk in ids.chunks(500) {
        let q = ListItemsParams {
            kind: Some(crate::gameitem::GAME_KIND.into()),
            ids: Some(chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",")),
            limit: Some(500),
            ..Default::default()
        };
        out.extend(host.list_items(&q).await?.items.iter().filter_map(|i| i.id.parse::<i64>().ok()));
    }
    Ok(out)
}
