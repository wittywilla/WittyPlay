// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The game being played:
//! what it is, stopping it, connecting to its stream (WebRTC, or the WebSocket), what a player does to it, its
//! numbers and a picture of it.
//!
//! docs/CLIENTS.md says what each answer and message is, for every app that plays games.

use super::AppState;
use crate::app::App;
use crate::consoles::ScreensNow;
use crate::play::game::caller;
use crate::play::reach;
use crate::play::seats::joined_seats;
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use witty::web::{HeaderMap, IntoResponse, Path, Query, Response, Router, State, StatusCode, get, header, post};
use witty::{Cx, Message, Problem, Socket};
use wittyplay_stream::connect::MAX_OFFER_SIZE;
use wittyplay_stream::control::{MAX_SLOT, clean_slot_name, name_slot};
use wittyplay_stream::hello::{Hello, STREAM_VERSION};
use wittyplay_stream::wsv2::{WebSocket, WsKind, WsMessage, WsRead, WsWrite};
use wittyplay_stream::{Error as StreamErr, Session};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/play/{sid}", get(get_play).delete(stop_play))
        .route("/play/{sid}/stream", post(offer_stream))
        .route("/play/{sid}/action", post(act_play))
        .route("/play/{sid}/stats", get(get_stats))
        .route("/play/{sid}/screenshot", get(get_screenshot).post(keep_screenshot))
        .route("/games/playing", get(games_playing))
}

// ---------------------------------------------------------------- finding a game being played

/// A game for the account that started it. To anyone else it doesn't exist.
pub fn session(app: &App, who: &Who, sid: &str) -> Option<Arc<Session>> {
    let s = app.play.manager.get(sid)?;
    (s.user_id() == who.id).then_some(s)
}

/// A game this account may watch and play: its own, or one it joined with a code. Everything else about a game
/// stays with its host.
pub fn watch_session(app: &App, who: &Who, sid: &str) -> Option<Arc<Session>> {
    if let Some(s) = session(app, who, sid) {
        return Some(s);
    }
    let s = app.play.manager.get(sid)?;
    app.play.seats.holds(s.id(), who.id).then_some(s)
}

/// The game a person is playing of an item now, if any.
pub fn session_for(app: &App, user: i64, item: i64) -> Option<Arc<Session>> {
    app.play.manager.for_user(user).filter(|s| s.item_id() == item)
}

// ---------------------------------------------------------------- the game being played

/// A game as a device is told of it: what it is, what it can do here, and how this device can connect.
pub(super) fn with_modes(app: &App, s: &Session, client: &str, reached: &str) -> Value {
    let mut info = s.info();
    info.modes = app.play.manager.modes_at(reach::client(client), reached);
    let mut out = serde_json::to_value(info).unwrap_or(Value::Null);
    if let Some(m) = crate::consoles::capabilities(&s.info().console).map(|c| c.media.memory_cards).filter(|n| *n > 0) {
        out["memoryCards"] = json!(m);
    }
    if let Some(n) = screens_now(s) {
        out["screens"] = json!(n);
    }
    out
}

/// How the game's core lays out a console's two screens, by its options.
fn screen_options(s: &Session) -> Option<(crate::consoles::ScreenOptions, Vec<&'static str>)> {
    let c = crate::consoles::capabilities(&s.info().console)?.screens;
    Some((c.options.get(s.core_id())?.clone(), c.layouts))
}

/// How a game's two screens are shown now: `None` for one screen, or a core that can't change it.
fn screens_now(s: &Session) -> Option<ScreensNow> {
    let (o, layouts) = screen_options(s)?;
    let set = s.core_options();
    let (layout, swapped) = o.now(|k| set.iter().find(|x| x.key == k).map(|x| x.value.clone()))?;
    Some(ScreensNow { layouts, layout, swapped })
}

/// Shows a game's two screens in another layout, or the other way round.
fn set_screens(s: &Session, layout: &str, swap: bool) -> Result<ScreensNow, StreamErr> {
    let cannot = || StreamErr::msg("this game's screens can't be moved here");
    let now = screens_now(s).ok_or_else(cannot)?;
    let (o, _) = screen_options(s).ok_or_else(cannot)?;
    let layout = if layout.is_empty() { now.layout } else { layout };
    for (k, v) in o.set(layout, now.swapped != swap).ok_or_else(|| StreamErr::msg("there is no such layout of the screens"))? {
        s.set_option(k, v)?;
    }
    screens_now(s).ok_or_else(cannot)
}

/// GET /play/{sid}: what the game is, and how a device can connect to it.
pub fn do_get_play(app: &App, who: &Who, sid: &str, client: &str, reached: &str) -> Done {
    let s = watch_session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    Ok((200, with_modes(app, &s, client, reached)))
}

/// DELETE /play/{sid}: ends a game. It answers once the game has saved and gone. `?save=false` is Quit without
/// saving: the resume state isn't written, so the game starts next time from wherever it was last saved. The
/// game's own battery save is kept either way.
pub async fn do_stop_play(app: &App, who: &Who, sid: &str, save: Option<&str>) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    match save.unwrap_or("") {
        "" | "true" => {}
        "false" => s.set_auto_save(false),
        _ => return Err(Fail::bad("save is true or false")),
    }
    s.stop().await;
    Ok((200, json!({"ok": true})))
}

/// What a refused connection says: docs/CLIENTS.md, Refusals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The status.
    pub status: u16,
    /// What a client can act on.
    pub code: String,
    /// The words for a person.
    pub text: String,
    /// Seconds to wait, as `Retry-After`.
    pub retry_after: Option<u32>,
}

impl Refused {
    fn new(status: u16, code: &str, text: &str) -> Self {
        Self { status, code: code.into(), text: text.into(), retry_after: None }
    }

    /// The answer.
    pub fn into_response(self) -> Response {
        let mut r = crate::web::reply(self.status, &json!({"error": self.text, "code": self.code}));
        if let Some(s) = self.retry_after
            && let Ok(v) = s.to_string().parse()
        {
            r.headers_mut().insert(header::RETRY_AFTER, v);
        }
        r
    }
}

/// What the hello and offer of a WebRTC connection come in.
#[derive(Debug, Default, Deserialize)]
struct Offer {
    #[serde(default)]
    hello: Hello,
    #[serde(default)]
    sdp: String,
}

/// The players someone has: the seat the starter gave them, or none for one who only watches. `None` for the
/// starter at player 1, whose devices choose.
fn guest_seats(app: &App, who: &Who, s: &Session) -> Option<Vec<i32>> {
    let seat = if s.user_id() == who.id {
        match app.play.seats.host_seat(s.id()) {
            0 => return None,
            n => n,
        }
    } else {
        app.play.seats.seat_of(s.id(), who.id).unwrap_or(-1)
    };
    Some(joined_seats(seat).into_iter().map(|n| n as i32).collect())
}

/// POST /play/{sid}/stream: connects a device over WebRTC: its hello and its offer in, what it gets and the
/// answer out.
pub async fn do_offer_stream(app: &App, who: &Who, sid: &str, raw: &[u8], reached: &str, away: bool) -> Result<Value, Refused> {
    let Some(s) = watch_session(app, who, sid) else {
        return Err(Refused::new(404, "no-session", "No such game is being played."));
    };
    if !app.play.peers.offer(s.id(), app.play.now()) {
        let mut r = Refused::new(429, "busy", "Too many connections to this game. Try again in a minute.");
        r.retry_after = Some(60);
        return Err(r);
    }
    if raw.len() > MAX_OFFER_SIZE + (8 << 10) {
        return Err(Refused::new(413, "too-large", "The connection offer is too large."));
    }
    let Ok(Offer { mut hello, sdp }) = serde_json::from_slice::<Offer>(raw) else {
        return Err(Refused::new(400, "bad-hello", "The body must be {\"hello\": {...}, \"sdp\": \"...\"}."));
    };
    if hello.v != STREAM_VERSION {
        return Err(Refused::new(400, "bad-hello", &format!("This server speaks version {STREAM_VERSION} of the stream.")));
    }
    // Someone who joined with a code drives the seat it gave them (seats).
    if let Some(seats) = guest_seats(app, who, &s) {
        hello.guest_of(seats);
    }
    hello.reached = reached.to_string(); // the server's word, never the device's
    hello.person = who.id;
    match s.connect(hello, &sdp, away).await {
        Ok(got) => Ok(serde_json::to_value(got).unwrap_or(Value::Null)),
        Err(e) if (400..600).contains(&e.status) => Err(Refused { status: e.status, code: e.code, text: e.text, retry_after: None }),
        Err(e) => {
            tracing::warn!(cat = "games", session = %s.id(), err = %e, "could not connect to a game");
            Err(Refused::new(500, "failed", &e.text))
        }
    }
}

/// What a player does to a game.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Action {
    r#type: String,
    slot: i32,
    name: String,
    on: bool,
    value: f64,
    key: String,
    text: String,
    port: i32,
    device: u32,
}

/// POST /play/{sid}/action: what a player does to the game (save, load, reset, pause, disc, device, speed,
/// rewind, advance, undo, option, swap, screens). Only the host's own.
pub async fn do_play_action(app: &App, who: &Who, sid: &str, raw: &[u8]) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let b: Action = body(raw, 64 << 10)?;
    let r: Result<(), StreamErr> = match b.r#type.as_str() {
        "save" => {
            let name = clean_slot_name(&b.name).map_err(|e| Fail::bad(e.to_string()))?;
            if b.slot < 1 || b.slot > MAX_SLOT {
                Err(StreamErr::NoSlot) // the automatic slot is written on stop
            } else {
                match s.save_state(b.slot).await {
                    Ok(()) if !name.is_empty() => name_slot(&app.save_dir(s.user_id(), s.item_id())?, b.slot, &name),
                    r => r,
                }
            }
        }
        "keep" => s.keep_for_leaving().await,
        "load" => s.load_state(b.slot).await,
        "reset" => s.reset(),
        "pause" => s.pause(b.on),
        "disc" => s.change_disc(b.slot),
        "device" => s.set_device(b.port, b.device),
        "speed" => match s.set_speed(b.value) {
            Ok(held) => return Ok((200, json!({"ok": true, "speed": held}))),
            Err(e) => Err(e),
        },
        "rewind" => s.set_rewinding(b.on),
        "advance" => s.advance((b.value as i32).max(1)),
        "undo" => s.undo().await,
        "option" => s.set_option(&b.key, &b.text),
        "swap" | "screens" => match set_screens(&s, if b.r#type == "swap" { "" } else { &b.text }, b.r#type == "swap") {
            Ok(now) => return Ok((200, json!({"ok": true, "screens": now}))),
            Err(e) => Err(e),
        },
        _ => return Err(Fail::bad("unknown action")),
    };
    r.map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    Ok((200, json!({"ok": true})))
}

/// GET /play/{sid}/stats: the game's numbers: frames, bitrate, speed.
pub fn do_play_stats(app: &App, who: &Who, sid: &str) -> Done {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let stats = s.stats();
    // How close to full speed it runs, for the offer of lighter settings. Nothing while paused or at another speed.
    let fps = s.info().fps;
    let share = (!stats.paused && fps > 0.0 && stats.game_fps > 0.0 && (stats.speed - 1.0).abs() < 0.01).then(|| stats.game_fps / fps);
    let mut v = serde_json::to_value(stats).unwrap_or(Value::Null);
    if let (Some(o), Some(share)) = (v.as_object_mut(), share) {
        o.insert("share".into(), serde_json::json!(share));
    }
    Ok((200, v))
}

/// A file name for a download: the game's title, made safe, and what it is.
pub fn download_name(title: &str, part: &str) -> String {
    let kept: String = title.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-')).collect();
    let mut t = kept.trim().to_string();
    t.truncate(80);
    if t.is_empty() {
        t = "game".into();
    }
    format!("{t} {part}")
}

/// A picture of the game, as a PNG, with the name it is downloaded as.
pub fn do_play_screenshot(app: &App, who: &Who, sid: &str) -> Result<(Vec<u8>, String), Fail> {
    let s = session(app, who, sid).ok_or_else(|| Fail::not_found("not found"))?;
    let b = s.screenshot().map_err(|e| Fail::new(409, "PLAY409", e.to_string()))?;
    Ok((b, download_name(&s.info().title, "screenshot")))
}

/// GET /games/playing: what this account is playing now, and where: what a device needs to offer "Continue
/// here". An empty object (here: `None`) when nothing.
pub fn do_games_playing(app: &App, who: &Who) -> Option<Value> {
    let s = app.play.manager.for_user(who.id)?;
    let info = s.info();
    let mut out = json!({"id": info.id, "itemId": info.item_id, "title": info.title, "console": info.console});
    if let Some(v) = app.play.seats.view(s.id(), true) {
        out["device"] = json!(v.host.device);
        out["startedAt"] = json!(v.host.started_at);
        out["seats"] = serde_json::to_value(v.seats).unwrap_or(Value::Null);
    }
    Some(out)
}

// ---------------------------------------------------------------- the axum handlers

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn get_play(
    State(app): AppState,
    cx: Cx,
    Path(sid): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    let who = signed_in!(app, cx);
    let client = q.get("client").map_or("", String::as_str);
    done(do_get_play(&app, &who, &sid, client, &reach::reached(&h)))
}

async fn stop_play(State(app): AppState, cx: Cx, Path(sid): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let who = signed_in!(app, cx);
    done(do_stop_play(&app, &who, &sid, q.get("save").map(String::as_str)).await)
}

async fn offer_stream(State(app): AppState, cx: Cx, Path(sid): Path<String>, h: HeaderMap, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    match do_offer_stream(&app, &who, &sid, &raw, &reach::reached(&h), cx.away()).await {
        Ok(v) => crate::web::reply(200, &v),
        Err(r) => r.into_response(),
    }
}

async fn act_play(State(app): AppState, cx: Cx, Path(sid): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_action(&app, &who, &sid, &raw).await)
}

async fn get_stats(State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_stats(&app, &who, &sid))
}

async fn get_screenshot(State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    match do_play_screenshot(&app, &who, &sid) {
        Ok((b, name)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png".to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.png\"")),
            ],
            b,
        )
            .into_response(),
        Err(f) => f.into_response(),
    }
}

async fn keep_screenshot(State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(super::shots::do_keep_screenshot(&app, &who, &sid))
}

async fn games_playing(State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    match do_games_playing(&app, &who) {
        Some(v) => crate::web::reply(200, &v),
        None => crate::web::reply(200, &json!({})),
    }
}

// ---------------------------------------------------------------- the socket

/// The socket the host gives a view, as the stream's WebSocket.
pub(super) struct HostSocket(pub(super) Socket);

pub(super) struct HostReader {
    socket: Socket,
    first: bool,
}

pub(super) struct HostWriter(witty::Sender);

impl WebSocket for HostSocket {
    type Reader = HostReader;
    type Writer = HostWriter;
    fn split(self) -> (HostReader, HostWriter) {
        let w = HostWriter(self.0.sender());
        (HostReader { socket: self.0, first: true }, w)
    }
}

impl WsRead for HostReader {
    async fn recv(&mut self) -> Option<WsMessage> {
        let m = self.socket.recv().await?;
        Some(match m {
            Message::Text(t) => {
                let t = if std::mem::take(&mut self.first) { scrub_hello(&t) } else { t };
                WsMessage { kind: WsKind::Text, data: t.into_bytes() }
            }
            Message::Binary(b) => WsMessage { kind: WsKind::Binary, data: b },
        })
    }
}

impl WsWrite for HostWriter {
    async fn send(&mut self, m: WsMessage) -> std::io::Result<()> {
        let msg = match m.kind {
            WsKind::Text => Message::Text(String::from_utf8_lossy(&m.data).into_owned()),
            WsKind::Binary => Message::Binary(m.data),
        };
        self.0.send(msg).await.map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e.to_string()))
    }

    async fn close(&mut self, _reason: &str, _policy_violation: bool) {
        // The SDK closes the socket when the handler returns.
    }
}

/// The hello a device sends can't name the address it reached the server by: that is the server's word, which a
/// WebSocket the host opens for the module doesn't carry, so what a device says of it is dropped.
pub fn scrub_hello(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(mut o)) => {
            o.remove("reached");
            Value::Object(o).to_string()
        }
        _ => text.to_string(),
    }
}

async fn refuse(socket: &Socket, r: &Refused) {
    let _ = socket.send(json!({"type": "error", "code": r.code, "text": r.text}).to_string()).await;
}

/// The stream's fallback: the same messages on a WebSocket (`openPlayStreamSocket`). Someone who joined with a
/// code may connect here too, for the seat it gave them.
pub async fn play_socket(app: Arc<App>, cx: Cx, socket: Socket) -> Result<(), Problem> {
    let who = caller(&app, &cx)?;
    if let Some(f) = super::refused(&who.limits) {
        return Err(f.into());
    }
    let Some(sid) = socket.path("sid").map(str::to_string) else { return Ok(()) };
    let Some(s) = watch_session(&app, &who, &sid) else {
        refuse(&socket, &Refused::new(404, "no-session", "No such game is being played.")).await;
        return Ok(());
    };
    let Some(_place) = app.play.peers.socket(s.id(), app.play.now()) else {
        refuse(&socket, &Refused::new(429, "busy", "Too many connections to this game. Try again in a minute.")).await;
        return Ok(());
    };
    s.serve_stream(HostSocket(socket), cx.away(), guest_seats(&app, &who, &s), who.id).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A download name keeps letters, digits and a few marks, never more than 80 characters, and says what it is.
    #[test]
    fn download_names_are_safe() {
        assert_eq!(download_name("Star Tide: Part 2/3", "screenshot"), "Star Tide Part 23 screenshot");
        assert_eq!(download_name("???", "save"), "game save");
        assert_eq!(download_name(&"a".repeat(200), "x").len(), 82);
    }

    /// What a device says it reached the server by is dropped from its hello.
    #[test]
    fn the_hello_loses_its_reached_address() {
        let out: Value = serde_json::from_str(&scrub_hello(r#"{"type":"hello","v":2,"reached":"10.0.0.1"}"#)).unwrap();
        assert!(out.get("reached").is_none() && out["v"] == 2);
        assert_eq!(scrub_hello("not json"), "not json");
    }
}
