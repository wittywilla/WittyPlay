// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person keeps about each game: a favourite mark, a note, how often and when they last
//! played it, and their cheats (Go's api/gamemeta.go). The rows are in the module's own
//! `wittyplay_game_meta` table.

use crate::api::AppState;
use crate::app::App;
use crate::gameitem::{game_of, person_game_dir, visible_game};
use crate::web::{Done, Fail, Who, body, done, first, path_int};
use bytes::Bytes;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, get};
use witty::{Cx, Problem};

/// How long a person's note about a game may be.
pub const MAX_GAME_NOTE: usize = 8 << 10;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/recent", get(recent)).route("/games/{id}/meta", get(get_meta).put(put_meta))
}

/// What a person keeps about one game, with whether there's a battery save to download.
pub fn game_meta(app: &App, user: i64, item: i64) -> Result<Value, Fail> {
    let db = app.db()?;
    let row: Option<(i64, String, i64, i64, String)> = db
        .lock()
        .query_row(
            "SELECT favourite, note, plays, last_played, cheats FROM wittyplay_game_meta WHERE user_id = ? AND item_id = ?",
            params![user, item],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    let (fav, note, plays, last, cheats) = row.unwrap_or_default();
    let cheats = if cheats.is_empty() {
        json!([])
    } else {
        serde_json::from_str::<Value>(&cheats).ok().filter(Value::is_array).unwrap_or(json!([]))
    };
    let battery = app.dir.as_ref().is_some_and(|d| person_game_dir(d, user, item).join("save.srm").exists());
    Ok(json!({"favourite": fav != 0, "note": note, "plays": plays, "lastPlayed": last, "cheats": cheats, "hasBattery": battery}))
}

/// Keeps one column of a person's data about a game.
fn set_column(app: &App, user: i64, item: i64, column: &str, v: rusqlite::types::Value) -> Result<(), Fail> {
    if !matches!(column, "favourite" | "note" | "cheats") {
        return Err(Fail::failed("WittyPlay can't keep that", "not a column of a game's own data"));
    }
    let db = app.db()?;
    let sql = format!(
        "INSERT INTO wittyplay_game_meta(user_id, item_id, {column}) VALUES(?,?,?) ON CONFLICT(user_id, item_id) DO UPDATE SET {column} = excluded.{column}"
    );
    db.lock().execute(&sql, params![user, item, v]).map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
    Ok(())
}

/// Counts a game being started (for the group that starts games).
pub fn note_game_played(app: &App, user: i64, item: i64) -> Result<(), Fail> {
    let db = app.db()?;
    db.lock()
        .execute(
            "INSERT INTO wittyplay_game_meta(user_id, item_id, plays, last_played) VALUES(?,?,1,strftime('%s','now'))
             ON CONFLICT(user_id, item_id) DO UPDATE SET plays = plays + 1, last_played = excluded.last_played",
            params![user, item],
        )
        .map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
    Ok(())
}

/// One row of a person's recent or favourite games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListEntry {
    /// The item.
    pub item: i64,
    /// A favourite.
    pub favourite: bool,
    /// How often played.
    pub plays: i64,
    /// When last (seconds).
    pub last_played: i64,
}

/// A person's most recently played games, or their favourites, newest first (or those played most).
/// Whether they can still see each one is the caller's to check.
pub fn game_list(app: &App, user: i64, favourites: bool, most_played: bool, limit: i64) -> Result<Vec<ListEntry>, Fail> {
    let q = if favourites {
        "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND favourite != 0 ORDER BY last_played DESC, item_id DESC LIMIT ?"
    } else if most_played {
        "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND plays > 0 ORDER BY plays DESC, last_played DESC LIMIT ?"
    } else {
        "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND last_played > 0 ORDER BY last_played DESC, item_id DESC LIMIT ?"
    };
    let db = app.db()?;
    let c = db.lock();
    let mut st = c.prepare(q).map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    let rows = st
        .query_map(params![user, limit], |r| {
            Ok(ListEntry { item: r.get(0)?, favourite: r.get::<_, i64>(1)? != 0, plays: r.get(2)?, last_played: r.get(3)? })
        })
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| Fail::failed("WittyPlay can't read that", e))
}

/// GET /games/recent: a person's recently played games, or their favourites (`favourites=1`), each
/// as the server describes it, as far as they may still see it.
pub async fn do_recent(app: &App, host: &HostClient, who: &Who, favourites: bool, limit: Option<i64>) -> Done {
    let limit = limit.unwrap_or(24).clamp(1, 200);
    let rows = game_list(app, who.id, favourites, false, limit * 2)?;
    let mut out = Vec::new();
    for e in rows {
        if out.len() as i64 >= limit {
            break;
        }
        let Ok(it) = host.get_item(&e.item.to_string(), &Default::default()).await else { continue };
        if it.kind != crate::gameitem::GAME_KIND {
            continue;
        }
        let mut it = it;
        it.files.clear(); // where it lives on disk is nobody's business here
        out.push(json!({"item": it, "favourite": e.favourite, "plays": e.plays, "lastPlayed": e.last_played}));
    }
    Ok((200, Value::Array(out)))
}

/// GET /games/{id}/meta.
pub async fn do_get_meta(app: &App, host: &HostClient, who: &Who, id: i64) -> Done {
    visible_game(host, id).await.map_err(|_| Fail::not_found("not found"))?;
    Ok((200, game_meta(app, who.id, id)?))
}

#[derive(Deserialize)]
struct MetaPut {
    favourite: Option<bool>,
    note: Option<String>,
}

/// PUT /games/{id}/meta {favourite?, note?}.
pub async fn do_put_meta(app: &App, host: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    game_of(host, id, "not found").await?;
    let b: MetaPut = body(raw, MAX_GAME_NOTE * 2).map_err(|_| Fail::bad("this can't be read"))?;
    if b.note.as_ref().is_some_and(|n| n.len() > MAX_GAME_NOTE) {
        return Err(Fail::bad("a note can be 8 KB at most"));
    }
    if let Some(f) = b.favourite {
        set_column(app, who.id, id, "favourite", (f as i64).into())?;
    }
    if let Some(n) = b.note {
        set_column(app, who.id, id, "note", n.into())?;
    }
    Ok((200, game_meta(app, who.id, id)?))
}

async fn recent(witty::web::State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    let limit = first(&q, "limit").and_then(|v| v.parse().ok());
    Ok(done(do_recent(&app, cx.host(), &who, first(&q, "favourites") == Some("1"), limit).await))
}

async fn get_meta(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("not found")))) };
    Ok(done(do_get_meta(&app, cx.host(), &who, id).await))
}

async fn put_meta(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("not found")))) };
    Ok(done(do_put_meta(&app, cx.host(), &who, id, &raw).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::serve;
    use witty::Problem;
    use witty::host::{HostApi, Item};

    struct Games;

    impl HostApi for Games {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: witty::host::GetItemParams) -> Result<Item, Problem> {
            match id.as_str() {
                "5" | "6" => Ok(Item { id, kind: "game".into(), title: "A game".into(), library: "1".into(), ..Default::default() }),
                _ => Err(Problem::new(404, "WM404", "no", "")),
            }
        }
    }

    fn app() -> (tempfile::TempDir, App) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        (d, a)
    }

    /// Each person's favourite mark and note are their own (Go TestGameMetaIsEachPersonsOwn).
    #[tokio::test]
    async fn game_meta_is_each_persons_own() {
        let (_h, host) = serve(Games).await;
        let (_d, app) = app();
        let (ann, bo) = (Who { id: 1, ..Default::default() }, Who { id: 2, ..Default::default() });
        let (s, v) = do_put_meta(&app, &host, &ann, 5, br#"{"favourite":true,"note":"hello"}"#).await.unwrap();
        assert_eq!((s, v["favourite"].clone(), v["note"].clone()), (200, json!(true), json!("hello")));
        assert_eq!(v["cheats"], json!([]));
        let (_, mine) = do_get_meta(&app, &host, &bo, 5).await.unwrap();
        assert_eq!((mine["favourite"].clone(), mine["note"].clone()), (json!(false), json!("")));
        assert_eq!(do_get_meta(&app, &host, &ann, 99).await.unwrap_err().status, 404);
        let long = format!(r#"{{"note":"{}"}}"#, "x".repeat(MAX_GAME_NOTE + 1));
        assert_eq!(do_put_meta(&app, &host, &ann, 5, long.as_bytes()).await.unwrap_err().message, "a note can be 8 KB at most");
        assert_eq!(do_put_meta(&app, &host, &ann, 5, b"nope").await.unwrap_err().status, 400);
    }

    /// Plays are counted, recent games come newest first, and a game the person can no longer see
    /// is left out (Go TestPlayCountsAndRecentGames).
    #[tokio::test]
    async fn play_counts_and_recent_games() {
        let (_h, host) = serve(Games).await;
        let (_d, app) = app();
        let ann = Who { id: 1, ..Default::default() };
        note_game_played(&app, 1, 5).unwrap();
        note_game_played(&app, 1, 5).unwrap();
        note_game_played(&app, 1, 77).unwrap(); // gone from the server
        let (_, v) = do_recent(&app, &host, &ann, false, None).await.unwrap();
        let list = v.as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["plays"], 2);
        assert_eq!(game_list(&app, 1, false, true, 10).unwrap()[0].item, 5);
        let (_, none) = do_recent(&app, &host, &ann, true, Some(5)).await.unwrap();
        assert!(none.as_array().unwrap().is_empty());
    }
}
