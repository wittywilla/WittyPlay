// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's cheats for a game (Go's api/cheats.go). They are kept with the rest of what a person
//! keeps about the game (`personal.rs`); a cheat file someone brings is read and said, not kept
//! until they save the list.

use super::AppState;
use crate::app::App;
use crate::common::{personal_game, read_json, take_upload_slot};
use crate::personal::{game_meta, set_game_meta_column};
use crate::web::{Done, Fail, Who, done, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{Path, Response, Router, State, get, post};
use witty::{Cx, Problem};
use wittyplay_core::cheats::{Cheat, MAX_CHEAT_FILE, cheats_for_core, clean_cheats, parse_cheat_file};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/{id}/cheats", get(list).put(put)).route("/games/{id}/cheats/import", post(import))
}

fn game_id(s: &str) -> Result<i64, Fail> {
    path_int(s, "id").map_err(|_| Fail::not_found("not found"))
}

/// GET /games/{id}/cheats
pub async fn do_get(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let it = personal_game(host, game_id(id)?).await?;
    let m = game_meta(app, who.id, crate::common::item_number(&it))?;
    Ok((200, json!(m.cheats)))
}

/// PUT /games/{id}/cheats {cheats}: the list is checked whole; the game being played takes it at once.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, id: &str, body: &[u8]) -> Done {
    let it = personal_game(host, game_id(id)?).await?;
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        cheats: Vec<Cheat>,
    }
    let b: B = read_json(body, MAX_CHEAT_FILE, "this list can't be read")?;
    let clean = clean_cheats(&b.cheats).map_err(Fail::bad)?;
    let raw = serde_json::to_string(&clean).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let item = crate::common::item_number(&it);
    set_game_meta_column(app, who.id, item, "cheats", &raw)?;
    // The game they're playing takes them at once.
    if let Some(sess) = app.hooks.running.for_user(who.id, item)
        && sess.item_id() == item
    {
        let _ = sess.set_cheats(&cheats_for_core(&clean));
    }
    Ok((200, json!(clean)))
}

/// POST /games/{id}/cheats/import: a person's own cheat file, read and said. Nothing is kept until
/// they save the list.
pub async fn do_import(host: &HostClient, id: &str, body: &[u8]) -> Done {
    personal_game(host, game_id(id)?).await?;
    let _slot = take_upload_slot()?;
    if body.len() > MAX_CHEAT_FILE {
        return Err(Fail::new(413, "PLAY413", "this file is too large to be a cheat list"));
    }
    let (list, skipped) = parse_cheat_file(body).map_err(|e| Fail::new(422, "PLAY422", e))?;
    Ok((200, json!({"cheats": list, "skipped": skipped})))
}

async fn list(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&cx)?, &id).await))
}
async fn put(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, cx.host(), &Who::of(&cx)?, &id, &body).await))
}
async fn import(cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(do_import(cx.host(), &id, &body).await))
}
