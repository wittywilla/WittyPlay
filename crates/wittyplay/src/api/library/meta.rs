// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person keeps about each game: a favourite mark, a note, how often and when they last
//! played it, and their cheats. The rows are in the module's own
//! `wittyplay_game_meta` table.

use crate::api::AppState;
use crate::app::App;
use crate::gameitem::{game_of, visible_game};
use crate::personal::{game_list, game_meta, set_game_meta_column};
use crate::web::{Done, Fail, Who, body, done, first, path_int};
use bytes::Bytes;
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
        let Ok(it) = host.get_item(&e.item_id.to_string(), &Default::default()).await else { continue };
        if !crate::gameitem::is_game(&it) {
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
    Ok((200, json!(game_meta(app, who.id, id)?)))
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
        set_game_meta_column(app, who.id, id, "favourite", &i64::from(f))?;
    }
    if let Some(n) = b.note {
        set_game_meta_column(app, who.id, id, "note", &n)?;
    }
    Ok((200, json!(game_meta(app, who.id, id)?)))
}

async fn recent(witty::web::State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let limit = first(&q, "limit").and_then(|v| v.parse().ok());
    Ok(done(do_recent(&app, cx.host(), &who, first(&q, "favourites") == Some("1"), limit).await))
}

async fn get_meta(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("not found")))) };
    Ok(done(do_get_meta(&app, cx.host(), &who, id).await))
}

async fn put_meta(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("not found")))) };
    Ok(done(do_put_meta(&app, cx.host(), &who, id, &raw).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::note_game_played;
    use crate::testhost::serve;
    use witty::Problem;
    use witty::host::{HostApi, Item};

    struct Games;

    impl HostApi for Games {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: witty::host::GetItemParams) -> Result<Item, Problem> {
            match id.as_str() {
                "5" | "6" => Ok(Item {
                    id,
                    kind: "game".into(),
                    module: Some("wittyplay".into()),
                    module_kind: Some("game".into()),
                    title: "A game".into(),
                    library: "1".into(),
                    ..Default::default()
                }),
                _ => Err(Problem::new(404, "WM404", "no", "")),
            }
        }
    }

    fn app() -> (tempfile::TempDir, App) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        (d, a)
    }

    /// Each person's favourite mark and note are their own.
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
    /// is left out.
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
        assert_eq!(game_list(&app, 1, false, true, 10).unwrap()[0].item_id, 5);
        let (_, none) = do_recent(&app, &host, &ann, true, Some(5)).await.unwrap();
        assert!(none.as_array().unwrap().is_empty());

        // The favourites are the games the person marked, played or not: not another's, and none that
        // are gone from the server.
        do_put_meta(&app, &host, &ann, 6, br#"{"favourite":true}"#).await.unwrap();
        app.db().unwrap().lock().execute("UPDATE wittyplay_game_meta SET favourite = 1 WHERE user_id = 1 AND item_id = 77", []).unwrap();
        let (_, fav) = do_recent(&app, &host, &ann, true, None).await.unwrap();
        let ids: Vec<&Value> = fav.as_array().unwrap().iter().map(|g| &g["item"]["id"]).collect();
        assert_eq!(ids, [&json!("6")], "{fav}");
        let bo = Who { id: 2, ..Default::default() };
        assert!(do_recent(&app, &host, &bo, true, None).await.unwrap().1.as_array().unwrap().is_empty());
    }
}
