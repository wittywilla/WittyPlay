// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay Online's invites (Go's api/invites.go, docs/GAMING-API.md, Playing together). The books are in
//! [`crate::play::invites`]; these are the routes.

use super::AppState;
use super::online::play_friends;
use super::seats::person_name;
use crate::app::App;
use crate::play::game::{caller, visible_game};
use crate::play::invites::{GameInvite, InviteView};
use crate::play::seats::{SeatErr, TableView};
use crate::web::{Done, Fail, Who, done, path_int};
use serde_json::{Value, json};
use std::sync::Arc;
use witty::Cx;
use witty::host::{AllowedRequest, HostClient};
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, post};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/online/invites", get(list_invites))
        .route("/games/online/friends/{user}/invite", post(send_invite))
        .route("/games/online/invites/{id}/accept", post(accept_invite))
        .route("/games/online/invites/{id}", witty::web::delete(drop_invite))
}

/// Says whether an invite's game is still being played.
pub fn live_invite(app: &App, i: &GameInvite) -> bool {
    app.play.seats.tables_now().iter().any(|t| t.session == i.session)
}

/// The game a profile is playing now as its host.
pub fn hosted_table(app: &App, user: i64) -> Option<TableView> {
    app.play.seats.tables_now().into_iter().find(|t| t.host == user)
}

/// Where someone who joined a game plays it: the game's page with the session it joined, which every app's
/// player opens as a seat in that game rather than a game of its own.
pub fn join_route(item: i64, sid: &str) -> String {
    format!("/game/{item}?join={sid}")
}

/// Where accepting an invite leads: the game's page with the invite, which every app's player accepts
/// (`POST /games/online/invites/{id}/accept`) and then plays as [`join_route`] would.
pub fn invite_route(item: i64, id: &str) -> String {
    format!("/game/{item}?invite={id}")
}

/// GET /games/online/invites: the invites this profile was sent (received) and has out (sent), newest first, of
/// games still being played.
pub fn do_invites(app: &App, who: &Who) -> Done {
    let received: Vec<InviteView> = app.play.invites.to(who.id).iter().filter(|i| live_invite(app, i)).map(InviteView::from).collect();
    let sent: Vec<InviteView> = app.play.invites.from(who.id).iter().filter(|i| live_invite(app, i)).map(InviteView::from).collect();
    Ok((200, json!({"received": received, "sent": sent})))
}

/// POST /games/online/friends/{user}/invite: invites a friend to the game this profile is playing as its host.
/// Sending it again sends a new one in its place.
pub async fn do_invite_send(app: &App, host: &HostClient, who: &Who, user: &str) -> Done {
    let to = path_int(user, "user").map_err(|_| Fail::not_found("not found"))?;
    let t = hosted_table(app, who.id).ok_or_else(|| Fail::new(409, "PLAY409", "Start a game first, then invite a friend to it."))?;
    let friends =
        play_friends(app, host, who).await.map_err(|_| Fail::new(502, "PLAY502", "the server's profiles can't be read right now"))?;
    let Some(friend) = friends.iter().find(|f| f.id == to) else {
        return Err(Fail::not_found("That profile isn’t one of your friends."));
    };
    if t.holders.iter().any(|h| h.user_id == to) {
        return Err(Fail::new(409, "PLAY409", format!("{} is already in this game.", friend.name)));
    }
    // A friend who couldn't open the game themselves can't be asked to join it.
    let can = host
        .items_allowed(&AllowedRequest { person: to, items: vec![t.game.item.to_string()] })
        .await
        .ok()
        .and_then(|a| a.allowed.first().copied())
        .unwrap_or(false);
    if !can {
        return Err(Fail::new(403, "PLAY403", format!("{} can’t play this game.", friend.name)));
    }
    let mut sent = app.play.invites.send(GameInvite {
        from: who.id,
        from_name: t.host_name.clone(),
        to,
        session: t.session.clone(),
        item: t.game.item,
        title: t.game.title.clone(),
        console: t.game.console.clone(),
        ..Default::default()
    });
    if sent.from_name.is_empty() {
        sent.from_name = person_name(host, who.id).await;
    }
    tracing::info!(cat = "games", session = %t.session, to, "a friend was invited to a game");
    Ok((201, serde_json::to_value(InviteView::from(&sent)).unwrap_or(Value::Null)))
}

/// POST /games/online/invites/{id}/accept: takes a seat in the game an invite is for, as a code would: the lowest
/// player free, or watching when every one is taken. It answers what joining answers, and where the game is
/// played.
pub async fn do_invite_accept(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let gone = || Fail::not_found("That invite has run out, or the game has ended.");
    let inv = app.play.invites.take(id, who.id).filter(|i| live_invite(app, i)).ok_or_else(gone)?;
    let sess = app.play.manager.get(&inv.session).ok_or_else(gone)?;
    if visible_game(host, &inv.item.to_string()).await.is_err() {
        return Err(Fail::new(403, "PLAY403", "This game isn’t one this profile can play."));
    }
    let name = person_name(host, who.id).await;
    let j = app.play.seats.join_invited(&inv.session, who.id, &name).map_err(|e: SeatErr| Fail::not_found(e.text()))?;
    let info = sess.info();
    Ok((
        200,
        json!({"sid": j.sid, "seat": j.seat, "itemId": info.item_id, "title": info.title, "console": info.console,
               "host": inv.from_name, "yours": j.host, "route": join_route(info.item_id, &j.sid)}),
    ))
}

/// DELETE /games/online/invites/{id}: the friend declines an invite, or the one who sent it takes it back.
pub fn do_invite_drop(app: &App, who: &Who, id: &str) -> Result<(), Fail> {
    if app.play.invites.drop(id, who.id) { Ok(()) } else { Err(Fail::not_found("not found")) }
}

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn list_invites(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    done(do_invites(&app, &who))
}

async fn send_invite(witty::web::State(app): AppState, cx: Cx, Path(user): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_invite_send(&app, cx.host(), &who, &user).await)
}

async fn accept_invite(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_invite_accept(&app, cx.host(), &who, &id).await)
}

async fn drop_invite(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    match do_invite_drop(&app, &who, &id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(f) => f.into_response(),
    }
}
