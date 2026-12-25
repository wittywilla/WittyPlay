// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Seats and rooms: who joined a game and where. See [`crate::play::seats`] for the rules.

use super::AppState;
use super::online::may_join_room;
use super::play::{session, watch_session};
use crate::app::App;
use crate::gameitem::visible_game;
use crate::play::game::caller;
use crate::play::seats::SeatErr;
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, header, post, put};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/play/join", post(join_play))
        .route("/play/{sid}/invite", post(invite_play))
        .route("/play/{sid}/room", post(open_room))
        .route("/play/{sid}/seats", witty::web::get(list_seats))
        .route("/play/{sid}/seats/{user}", put(move_seat).delete(leave_seat))
}

/// The name a profile goes by, from the server's list of accounts; empty when the server can't say.
pub async fn person_name(app: &App, host: &HostClient, user: i64) -> String {
    let user = app.person_id(user);
    match host.list_users().await {
        Ok(u) => u.users.into_iter().find(|x| x.id == user).map(|x| x.name).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// How the device that started a game is named, for "Continue here": what the app calls itself, or else the
/// browser and system its address reveals (the server's `deviceName`).
pub fn device_name(device: &str, user_agent: &str) -> String {
    let device = if device.starts_with("Mozilla/") || device.is_empty() { browser_name(user_agent) } else { device.to_string() };
    let mut d: String = device.chars().filter(|c| (*c as u32) >= 32 && *c as u32 != 127).collect();
    if d.len() > 80 {
        let mut end = 80;
        while !d.is_char_boundary(end) {
            end -= 1;
        }
        d.truncate(end);
    }
    d
}

/// The browser and system a user agent names.
pub fn browser_name(ua: &str) -> String {
    let has = |s: &str| ua.contains(s);
    let browser = if has("Edg/") {
        "Edge"
    } else if has("OPR/") {
        "Opera"
    } else if has("Firefox/") {
        "Firefox"
    } else if has("Chrome/") {
        "Chrome"
    } else if has("Safari/") {
        "Safari"
    } else {
        ""
    };
    let system = if has("Android") {
        "Android"
    } else if has("iPhone") || has("iPad") {
        "iOS"
    } else if has("Windows") {
        "Windows"
    } else if has("Mac OS X") {
        "macOS"
    } else if has("Linux") {
        "Linux"
    } else {
        ""
    };
    match (browser, system) {
        ("", "") => "Unknown device".into(),
        (b, "") => b.into(),
        ("", s) => s.into(),
        (b, s) => format!("{b} on {s}"),
    }
}

/// POST /play/join: joins a game with its code, or an open room with no code (a friend of its host who may).
pub async fn do_play_join(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        code: String,
        room: String,
    }
    let b: B = body(raw, 4 << 10)?;
    let name = person_name(app, host, who.id).await;
    let joined = if !b.room.is_empty() {
        let host_id = app.play.seats.tables_now().into_iter().find(|t| t.session == b.room && t.open).map(|t| t.host);
        match host_id {
            Some(h) if h == who.id || may_join_room(app, host, who, h).await => app.play.seats.join_open(&b.room, who.id, &name),
            _ => return Err(Fail::not_found(SeatErr::RoomClosed.text())),
        }
    } else {
        app.play.seats.join(&b.code, who.id, &name)
    };
    let j = match joined {
        Ok(j) => j,
        Err(SeatErr::Tries) => return Err(Fail::new(429, "PLAY429", SeatErr::Tries.text())),
        Err(e) => return Err(Fail::not_found(e.text())),
    };
    let Some(sess) = app.play.manager.get(&j.sid) else {
        app.play.seats.ended(&j.sid);
        return Err(Fail::not_found(SeatErr::Code.text()));
    };
    let info = sess.info();
    // Someone whose limits wouldn't let them open this game can't join it either: the server answers for this
    // profile.
    if !j.host && visible_game(host, info.item_id).await.is_err() {
        app.play.seats.leave(&j.sid, who.id, who.id);
        return Err(Fail::new(403, "PLAY403", "This game isn’t one this profile can play."));
    }
    let host_name = app.play.seats.view(&j.sid, false).map(|v| v.host.name).unwrap_or_default();
    Ok((
        200,
        json!({"sid": j.sid, "userId": who.id, "seat": j.seat, "itemId": info.item_id, "title": info.title, "console": info.console, "host": host_name, "yours": j.host}),
    ))
}

/// POST /play/{sid}/invite: a new code for the game. Only its host's.
pub fn do_play_invite(app: &App, who: &Who, sid: &str) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let (code, expires) = app.play.seats.invite(s.id(), who.id).ok_or_else(|| Fail::not_found("not found"))?;
    Ok((200, json!({"code": code, "expiresAt": expires / 1000})))
}

/// Whose seat a route names: a person by their number, or `me` for whoever is asking.
fn seat_person(user: &str, who: &Who) -> Option<i64> {
    if user == "me" { Some(who.id) } else { path_int(user, "user").ok() }
}

/// GET /play/{sid}/seats: who holds which seat, and for the host the code.
pub fn do_play_seats(app: &App, who: &Who, sid: &str) -> Done {
    let s = watch_session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let v = app.play.seats.view(s.id(), s.user_id() == who.id).ok_or_else(|| Fail::not_found("not found"))?;
    Ok((200, serde_json::to_value(v).unwrap_or(Value::Null)))
}

/// DELETE /play/{sid}/seats/{user}: frees a seat. The host may free anyone's, and anyone may leave.
pub fn do_leave_seat(app: &App, who: &Who, sid: &str, user: &str) -> Result<(), Fail> {
    let s = watch_session(app, who, sid);
    let user = seat_person(user, who);
    let (Some(s), Some(user)) = (s, user) else { return Err(Fail::not_found("not found")) };
    if app.play.seats.leave(s.id(), who.id, user) { Ok(()) } else { Err(Fail::not_found("not found")) }
}

/// POST /play/{sid}/room: the host opens its game to the friends who may see it, or closes it. It answers the
/// code that lets anyone it's given to join, which a phone's QR code carries.
pub fn do_play_room(app: &App, who: &Who, sid: &str, raw: &[u8]) -> Done {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        open: Option<bool>,
    }
    let b: B = body(raw, 64 << 10)?;
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let open = b.open.unwrap_or(true);
    if open && (who.profile == "kids" || who.profile == "guest") {
        return Err(Fail::new(
            403,
            "PLAY403",
            "This profile’s games can’t be opened to others. Give a code to the people you want instead.",
        ));
    }
    if !app.play.seats.set_open(s.id(), who.id, open) {
        return Err(Fail::not_found("not found"));
    }
    let mut out = json!({"sid": s.id(), "open": open});
    match app.play.seats.view(s.id(), true) {
        Some(v) if !v.code.is_empty() => {
            out["code"] = json!(v.code);
            out["expiresAt"] = json!(v.expires_at);
        }
        _ => {
            if let Some((code, expires)) = app.play.seats.invite(s.id(), who.id) {
                out["code"] = json!(code);
                out["expiresAt"] = json!(expires / 1000);
            }
        }
    }
    tracing::info!(cat = "games", session = %s.id(), open, "a game room opened or closed");
    Ok((200, out))
}

/// PUT /play/{sid}/seats/{user}: the host moves someone who joined to another player, or to watching (seat -1).
/// A seat someone else holds is swapped.
pub fn do_move_seat(app: &App, who: &Who, sid: &str, user: &str, raw: &[u8]) -> Done {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        seat: i64,
    }
    let b: B = body(raw, 64 << 10)?;
    let s = session(app, who, sid);
    let user = seat_person(user, who);
    let (Some(s), Some(user)) = (s, user) else { return Err(Fail::not_found("not found")) };
    if let Err(e) = app.play.seats.assign(s.id(), who.id, user, b.seat) {
        let status = if matches!(e, SeatErr::Nobody | SeatErr::NotHost) { 404 } else { 400 };
        return Err(Fail::new(status, if status == 404 { "PLAY404" } else { "PLAY400" }, e.text()));
    }
    // It takes effect at once on every device that is connected.
    for (person, seat) in app.play.seats.seating(s.id()) {
        s.reseat(person, seat.map(|n| n as i32));
    }
    let v = app.play.seats.view(s.id(), true);
    Ok((200, serde_json::to_value(v).unwrap_or(Value::Null)))
}

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn join_play(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    let joined = do_play_join(&app, cx.host(), &who, &raw).await;
    // Whether this device is out of the house is the server's word: a phone at home starts as a controller only.
    let mut r = done(joined.map(|(status, mut v)| {
        v["away"] = json!(cx.away());
        (status, v)
    }));
    if r.status() == StatusCode::TOO_MANY_REQUESTS {
        r.headers_mut().insert(header::RETRY_AFTER, "600".parse().expect("a number"));
    }
    r
}

async fn invite_play(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_invite(&app, &who, &sid))
}

async fn open_room(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_room(&app, &who, &sid, &raw))
}

async fn list_seats(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_seats(&app, &who, &sid))
}

async fn move_seat(witty::web::State(app): AppState, cx: Cx, Path((sid, user)): Path<(String, String)>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_move_seat(&app, &who, &sid, &user, &raw))
}

async fn leave_seat(witty::web::State(app): AppState, cx: Cx, Path((sid, user)): Path<(String, String)>) -> Response {
    let who = signed_in!(app, cx);
    match do_leave_seat(&app, &who, &sid, &user) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(f) => f.into_response(),
    }
}

/// Tells the seats a game began, and forgets it (and its invites) when the game ends.
pub fn note_game_started(
    app: &Arc<App>,
    sess: &Arc<wittyplay_stream::Session>,
    host: i64,
    host_name: &str,
    device: &str,
    game: crate::play::seats::SeatGame,
) {
    crate::weak::watch(app.clone(), sess.clone(), game.console.clone());
    app.play.seats.started(sess.id(), host, host_name, device, game);
    let (app, sess) = (app.clone(), sess.clone());
    tokio::spawn(async move {
        sess.done().await;
        app.play.seats.ended(sess.id());
        app.play.invites.ended(sess.id());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device is named by what the app calls itself, else by the browser and system, with control characters
    /// removed and at most 80 bytes.
    #[test]
    fn devices_are_named() {
        let ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 Chrome/120.0 Safari/537.36";
        assert_eq!(device_name("", ua), "Chrome on macOS");
        assert_eq!(device_name("Mozilla/5.0 x", "Mozilla/5.0 (Windows NT 10.0) Firefox/121.0"), "Firefox on Windows");
        assert_eq!(device_name("Living room\u{7}TV", ua), "Living roomTV");
        assert_eq!(device_name("", "curl/8"), "Unknown device");
        assert_eq!(device_name(&"x".repeat(200), "").len(), 80);
        assert_eq!(browser_name("Mozilla/5.0 (iPhone) Safari/604"), "Safari on iOS");
        assert_eq!(browser_name("Edg/1 (Android)"), "Edge on Android");
    }
}
