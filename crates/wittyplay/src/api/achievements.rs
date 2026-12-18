// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's achievements to show with the game (Go's api/achievements.go). Nothing is earned or
//! tracked: every achievement is shown greyed out. The library group's worker finds the game by its
//! file's checksum and holds the key (`LibraryHooks::achievements`); badges come through this
//! module, so a browser never contacts the service and the key never leaves this machine.

use super::AppState;
use crate::app::App;
use crate::common::{item_number, visible_game};
use crate::hooks::AchievementsAnswer;
use crate::web::{Done, Fail, done, path_int};
use serde_json::json;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, State, StatusCode, get, header};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/items/{id}/achievements", get(list)).route("/items/{id}/achievements/badge/{badge}", get(badge))
}

fn game_id(s: &str) -> Result<i64, Fail> {
    path_int(s, "id").map_err(|_| Fail::not_found("not found"))
}

/// GET /items/{id}/achievements: the answer is always 200; the state says what is wrong.
pub async fn do_list(app: &App, host: &HostClient, id: &str) -> Done {
    let it = visible_game(host, game_id(id)?).await?;
    let mut ans: AchievementsAnswer = app.hooks.library.achievements(&it).await;
    let n = item_number(&it);
    for a in &mut ans.achievements {
        if !a.badge.is_empty() && !a.badge.contains('/') {
            a.badge = format!("/api/modules/wittyplay/items/{n}/achievements/badge/{}", a.badge);
        }
    }
    Ok((200, json!(ans)))
}

/// GET /items/{id}/achievements/badge/{badge}: one of the game's achievement pictures, greyed out.
pub async fn do_badge(app: &App, host: &HostClient, id: &str, badge: &str) -> Result<Response, Fail> {
    let it = visible_game(host, game_id(id)?).await?;
    if !wittyplay_meta::retroachievements::valid_badge(badge) {
        return Err(Fail::bad("bad badge name"));
    }
    let b = app.hooks.library.achievement_badge(&it, badge).await.ok_or_else(|| Fail::not_found("no such badge"))?;
    let h = [
        (header::CONTENT_TYPE, "image/png".to_string()),
        (header::CACHE_CONTROL, "private, max-age=604800".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ];
    Ok((StatusCode::OK, h, b).into_response())
}

async fn list(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    crate::web::Who::of(&cx)?;
    Ok(done(do_list(&app, cx.host(), &id).await))
}
async fn badge(State(app): AppState, cx: Cx, Path((id, b)): Path<(String, String)>) -> Result<Response, Problem> {
    crate::web::Who::of(&cx)?;
    Ok(do_badge(&app, cx.host(), &id, &b).await.unwrap_or_else(IntoResponse::into_response))
}
