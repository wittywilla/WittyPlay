// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playing a game in a standalone emulator, and the desktop socket of one shown through KasmVNC. The emulators
//! themselves are [`crate::play::docker`].

use super::AppState;
use super::docker::{docker_for, system_dir};
use super::games::{Req, item_entry};
use crate::app::App;
use crate::gameitem::{Game, personal_game, route_game};
use crate::personal::note_game_played;
use crate::play::docker::launch::{LaunchError, LaunchOptions};
use crate::play::game::{ROUTE_BASE, caller};
use crate::play::live::{BeginError, LiveGame, SESSION_REFUSED, abandon_session, begin_session, follow_session};
use crate::play::prepare::Held;
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use witty::host::HostClient;
use witty::web::{HeaderMap, IntoResponse, Path, Response, Router, post};
use witty::{Cx, Message, Problem, Socket};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/{id}/play/emulator", post(play_emulator))
}

/// Whether text is an emulator's id: lowercase letters and digits, then those and `-` or `_`, up to 64.
pub fn emulator_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().enumerate().all(|(i, c)| c.is_ascii_lowercase() || c.is_ascii_digit() || (i > 0 && (c == '-' || c == '_')))
}

/// POST /games/{id}/play/emulator: starts a game in a standalone emulator for the person. `module` is the host as the
/// module itself, which the game's session outlives the request with.
pub async fn do_play_game_emulator(
    app: &Arc<App>,
    host: &HostClient,
    module: &HostClient,
    who: &Who,
    id: &str,
    raw: &[u8],
    req: &Req,
) -> Done {
    let game: Game = personal_game(host, route_game(id)?).await?;
    if game.console == crate::play::game::RIG_CONSOLE {
        return Err(Fail::not_found("not found"));
    }
    let Some(console) = wittyplay_core::consoles::by_id(&game.console) else { return Err(Fail::not_found("not found")) };
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        emulator: String,
        device: String,
    }
    let b: B = body(raw, 4 << 10).map_err(|f| if f.status == 413 { Fail::bad("request body too large") } else { f })?;
    if !emulator_id(&b.emulator) {
        return Err(Fail::bad("emulator: which one?"));
    }
    let sys = system_dir(app);
    std::fs::create_dir_all(&sys).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    if let Err(e) = app.play.planner().configure(app, host).await {
        return Err(Fail::new(503, "PLAY503", e));
    }
    super::games::archive_settings(app, host).await;
    let docker = docker_for(app, &sys)?;
    let cancel = CancellationToken::new();
    let _gone = cancel.clone().drop_guard();
    let held = Held::default();
    let local = match crate::play::prepare::bring(app, host, module, &game, &held).await {
        Ok(l) => l,
        Err(e) => {
            held.finish();
            return Err(e.into());
        }
    };
    let entry = item_entry(app, &game);
    let rom = match crate::play::prepare::prepare_game(app, &cancel, &game, &local, &console, &entry, &held).await {
        Ok(r) => r,
        Err(e) => {
            held.finish();
            return Err(Fail::new(422, "PLAY422", e));
        }
    };
    let hid = match begin_session(host, app.person_id(who.id), &game.id.to_string(), &game.title).await {
        Ok(h) => h,
        Err(e) => {
            held.finish();
            return Err(match e {
                BeginError::Refused => Fail::new(403, "PLAY403", SESSION_REFUSED),
                BeginError::Failed(_) => Fail::new(503, "PLAY503", "This game could not start: the server didn't answer. Try again."),
            });
        }
    };
    let opts = LaunchOptions {
        user_id: who.id,
        item_id: game.id,
        title: game.title.clone(),
        console: console.id.clone(),
        rom,
        system_dir: sys,
        emulator: b.emulator.clone(),
    };
    let launched = tokio::time::timeout(Duration::from_secs(10 * 60), docker.launch(opts)).await;
    let ds = match launched {
        Ok(Ok(ds)) if !ds.id.is_empty() => ds,
        Ok(Ok(_)) => {
            held.finish();
            abandon_session(module, &hid).await;
            return Err(Fail::new(500, "PLAY500", "This game could not start: the emulator answered without a game."));
        }
        Ok(Err(LaunchError::Refused(no))) => {
            held.finish();
            abandon_session(module, &hid).await;
            tracing::warn!(cat = "emulators", item = game.id, console = %console.id, emulator = %b.emulator, code = %no.code, reason = %no.text, busy = no.busy, "wittyplay: an emulator refused to start a game");
            let status = if no.busy { 503 } else { 409 };
            return Ok((status, json!({"error": no.text, "code": no.code})));
        }
        Ok(Err(LaunchError::Failed(e))) => {
            held.finish();
            abandon_session(module, &hid).await;
            tracing::warn!(cat = "emulators", item = game.id, emulator = %b.emulator, err = %e, "wittyplay: could not start a game in an emulator");
            return Err(Fail::new(500, "PLAY500", format!("This game could not start. {e}")));
        }
        Err(_) => {
            held.finish();
            abandon_session(module, &hid).await;
            return Err(Fail::new(500, "PLAY500", "This game could not start. it took too long"));
        }
    };
    let sid = ds.id.clone();
    let ended = {
        let (ds, held) = (ds.clone(), held.clone());
        async move {
            ds.done().await;
            held.finish();
        }
    };
    let stop = {
        let (docker, sid) = (docker.clone(), sid.clone());
        Arc::new(move || {
            let (docker, sid) = (docker.clone(), sid.clone());
            tokio::spawn(async move {
                match tokio::time::timeout(Duration::from_secs(30), docker.stop(&sid)).await {
                    Ok(Err(e)) => {
                        tracing::warn!(cat = "emulators", session = %sid, err = %e, "wittyplay: could not stop a game in an emulator")
                    }
                    Err(_) => {
                        tracing::warn!(cat = "emulators", session = %sid, "wittyplay: could not stop a game in an emulator: it took too long")
                    }
                    Ok(Ok(())) => {}
                }
            });
        })
    };
    follow_session(app, module.clone(), LiveGame { host: hid, sid: sid.clone(), user: who.id, item: game.id, stop }, ended);
    if let Err(e) = note_game_played(app, who.id, game.id) {
        tracing::warn!(cat = "emulators", session = %sid, err = %e.message, "wittyplay: recording a play");
    }
    tracing::info!(cat = "emulators", session = %sid, item = game.id, console = %console.id, game = %game.title, emulator = %ds.emulator, backend = %ds.backend, device = %super::seats::device_name(&b.device, &req.user_agent), "wittyplay: a game started in an emulator");
    Ok((201, emulator_answer(&ds.to_json())))
}

/// What the page is told of a started game: the paths the session names, under the module's routes where a client
/// reaches them.
pub fn emulator_answer(v: &Value) -> Value {
    let mut out = v.clone();
    for key in ["connect", "socket", "stop", "pause", "resume"] {
        if let Some(p) = v.get(key).and_then(Value::as_str) {
            out[key] = json!(if p.starts_with('/') { format!("{ROUTE_BASE}{p}") } else { String::new() });
        }
    }
    out
}

async fn play_emulator(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, h: HeaderMap, raw: Bytes) -> Response {
    let who = match caller(&app, &cx) {
        Ok(w) => w,
        Err(f) => return f.into_response(),
    };
    done(do_play_game_emulator(&app, cx.host(), cx.host_as_module(), &who, &id, &raw, &Req::of(&h)).await)
}

// ---------------------------------------------------------------- the stream on a WebSocket

/// The stream of an emulator's game on a WebSocket (`openDockerSessionSocket`), for a device with no WebRTC or a
/// network that won't carry it: the messages a core's game has there. Only the player's own.
pub async fn docker_stream_socket(app: Arc<App>, cx: Cx, socket: Socket) -> Result<(), Problem> {
    let who = caller(&app, &cx)?;
    if let Some(f) = super::refused(&who.limits) {
        return Err(f.into());
    }
    let sid = socket.path("sid").unwrap_or("").to_string();
    let mine = app.play.docker(&app).ok().and_then(|d| d.session(&sid)).filter(|s| s.user_id == who.id);
    let Some(relay) = mine.and_then(|s| s.relay().cloned()) else {
        say(&socket, "error", "no-session", "No such game is being played.").await;
        return Ok(());
    };
    let Some(_place) = app.play.peers.socket(&sid, app.play.now()) else {
        say(&socket, "error", "busy", "Too many connections to this game. Try again in a minute.").await;
        return Ok(());
    };
    relay.serve_stream(super::play::HostSocket(socket)).await;
    Ok(())
}

// ---------------------------------------------------------------- a desktop

/// Whether text is a name made of lowercase hexadecimal digits, of a length from `least` to `most`.
pub fn kasm_name(v: &str, least: usize, most: usize) -> bool {
    v.len() >= least && v.len() <= most && v.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The most of a desktop's bytes in one message to the page: a host takes at most a megabyte.
const DESKTOP_CHUNK: usize = 512 << 10;
/// How long a desktop has to answer before the page is told it didn't.
const DESKTOP_ANSWER: Duration = Duration::from_secs(10);
/// How long a desktop that closed may take to have ended, so the page hears that rather than a lost connection.
const DESKTOP_ENDING: Duration = Duration::from_secs(5);
/// How often its container is looked at meanwhile.
const DESKTOP_LOOK: Duration = Duration::from_millis(500);

async fn say(socket: &Socket, kind: &str, code: &str, text: &str) {
    let _ = socket.send(json!({"type": kind, "code": code, "text": text}).to_string()).await;
}

async fn refuse(socket: &Socket) {
    say(socket, "ended", "no-session", "").await;
}

/// Whether a message of the page's is someone pressing, moving or typing (RFB's KeyEvent, PointerEvent, and the
/// extended key event), rather than the page asking for the next picture.
fn is_playing(m: &[u8]) -> bool {
    matches!(m.first(), Some(4 | 5 | 255))
}

/// The request KasmVNC takes for its socket: its web server refuses one that names no origin or no protocol.
fn desktop_request(authority: &str, password: &str) -> Option<tokio_tungstenite::tungstenite::handshake::client::Request> {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue};
    let url = format!("ws://{authority}/websockify");
    let mut request = url.as_str().into_client_request().ok()?;
    let h = request.headers_mut();
    h.insert("Authorization", HeaderValue::from_str(&wittyplay_docker::basic_auth_header(password)).ok()?);
    h.insert("Origin", HeaderValue::from_str(&format!("http://{authority}")).ok()?);
    h.insert("Sec-WebSocket-Protocol", HeaderValue::from_static("binary"));
    Some(request)
}

/// The socket of a desktop an emulator is shown through (`kasmSocket`): what KasmVNC says goes to the person's page
/// and what the page says goes to KasmVNC, as messages. Who is asking isn't looked at: the session's ticket is the way
/// in, and the proxy checks it. The module's own words to the page are text, which the desktop's protocol never is:
/// `{"type":"ended"}` when the game is over, `{"type":"error"}` when the desktop didn't answer.
pub async fn kasm_socket(app: Arc<App>, _cx: Cx, mut socket: Socket) -> Result<(), Problem> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as Ws;
    let (Some(sid), Some(ticket)) = (socket.path("sid").map(str::to_string), socket.path("ticket").map(str::to_string)) else {
        return Ok(());
    };
    if !kasm_name(&sid, 8, 64) || !kasm_name(&ticket, 64, 64) {
        refuse(&socket).await;
        return Ok(());
    }
    let Ok(docker) = app.play.docker(&app) else {
        refuse(&socket).await;
        return Ok(());
    };
    let live = docker.session(&sid).filter(|s| s.backend == wittyplay_docker::Backend::DockerKasmVNC && app.play.live.has(&sid));
    let (Some(session), Some((authority, password))) = (live, docker.proxy.upstream(&sid, &ticket)) else {
        refuse(&socket).await;
        return Ok(());
    };
    let _watching = session.watchers.enter();
    docker.touch(&sid);
    let connected = async {
        let request = desktop_request(&authority, &password)?;
        let tcp = tokio::net::TcpStream::connect(&authority).await.ok()?;
        let _ = tcp.set_nodelay(true);
        tokio_tungstenite::client_async(request, tcp).await.ok()
    };
    let Ok(Some((upstream, _))) = tokio::time::timeout(DESKTOP_ANSWER, connected).await else {
        say(&socket, "error", "bad-gateway", "The emulator's screen didn't answer.").await;
        return Ok(());
    };
    let (mut up_tx, mut up_rx) = upstream.split();
    let down = socket.sender();
    let closed_there = 'relay: loop {
        tokio::select! {
            m = socket.recv() => {
                let Some(m) = m else { break false };
                let Message::Binary(b) = m else { continue };
                if is_playing(&b) {
                    docker.touch(&sid);
                }
                if up_tx.send(Ws::Binary(b.into())).await.is_err() { break true }
            }
            m = up_rx.next() => {
                match m {
                    Some(Ok(Ws::Binary(b))) => {
                        for part in b.chunks(DESKTOP_CHUNK) {
                            if down.send(part).await.is_err() { break 'relay false }
                        }
                    }
                    Some(Ok(Ws::Close(_)) | Err(_)) | None => break true,
                    Some(Ok(_)) => {}
                }
            }
        }
    };
    let ending = async {
        // The desktop goes a moment before its container does.
        let mut every = tokio::time::interval(DESKTOP_LOOK);
        loop {
            tokio::select! {
                () = session.done() => return,
                _ = every.tick() => docker.check(&sid).await,
            }
        }
    };
    if closed_there && tokio::time::timeout(DESKTOP_ENDING, ending).await.is_ok() {
        say(&socket, "ended", "no-session", session.ended()).await;
    }
    let _ = up_tx.close().await;
    Ok(())
}

/// The sound of a game shown through its desktop (`desktopSoundSocket`), as the messages a core's game sends over a
/// WebSocket. The desktop's ticket is the way in, as for its picture. The container encodes it only while one of these is
/// open, so a page that is muted or paused closes its own.
pub async fn desktop_sound_socket(app: Arc<App>, _cx: Cx, mut socket: Socket) -> Result<(), Problem> {
    let session = match (socket.path("sid"), socket.path("ticket"), app.play.docker(&app)) {
        (Some(sid), Some(ticket), Ok(docker)) if kasm_name(sid, 8, 64) && kasm_name(ticket, 64, 64) => {
            docker.proxy.upstream(sid, ticket).and_then(|_| docker.session(sid)).filter(|_| app.play.live.has(sid))
        }
        _ => None,
    };
    let Some((session, sound)) = session.as_ref().and_then(|s| s.sound.as_ref().map(|sound| (s, sound))) else {
        refuse(&socket).await;
        return Ok(());
    };
    let mut listener = sound.listen(socket.query("as") == Some("pcm"));
    let down = socket.sender();
    loop {
        tokio::select! {
            m = socket.recv() => if m.is_none() { break },
            m = listener.next() => if down.send(&*m).await.is_err() { break },
            () = session.done() => {
                say(&socket, "ended", "no-session", session.ended()).await;
                break;
            }
        }
    }
    Ok(())
}

/// The controllers of a game shown through its desktop (`desktopInputSocket`): the same messages a streamed game's input
/// takes, for the input agent beside the emulator. Only the player's own; what's held is let go when the page leaves.
pub async fn desktop_input_socket(app: Arc<App>, cx: Cx, mut socket: Socket) -> Result<(), Problem> {
    let who = caller(&app, &cx)?;
    if let Some(f) = super::refused(&who.limits) {
        return Err(f.into());
    }
    let sid = socket.path("sid").unwrap_or("").to_string();
    let mine = app.play.docker(&app).ok().and_then(|d| d.session(&sid).map(|s| (d, s)));
    let Some((docker, session)) = mine.filter(|(_, s)| s.user_id == who.id && s.relay().is_none()) else {
        refuse(&socket).await;
        return Ok(());
    };
    loop {
        tokio::select! {
            m = socket.recv() => {
                let Some(m) = m else { break };
                let Message::Binary(p) = m else { continue };
                // The page says each second or so how things stand; only something pressed is someone playing.
                if session.input(&p) && p[1..].iter().any(|b| *b != 0) {
                    docker.touch(&sid);
                }
            }
            () = session.done() => break,
        }
    }
    session.release_input();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An emulator's id is a short name of lowercase letters, digits, dashes and underscores.
    #[test]
    fn emulator_ids() {
        for ok in ["dolphin", "rpcs3", "own-my_emu", "a"] {
            assert!(emulator_id(ok), "{ok}");
        }
        for bad in ["", "-x", "_x", "Dolphin", "a b", "a/b", &"a".repeat(65)] {
            assert!(!emulator_id(bad), "{bad}");
        }
    }

    /// KasmVNC's web server refuses a socket that names no origin or no protocol, and one without its password.
    #[test]
    fn the_desktop_is_asked_the_way_it_takes() {
        let r = desktop_request("127.0.0.1:6901", &"a".repeat(64)).unwrap();
        assert_eq!(r.uri().to_string(), "ws://127.0.0.1:6901/websockify");
        let h = |n: &str| r.headers()[n].to_str().unwrap().to_string();
        assert_eq!((h("origin").as_str(), h("sec-websocket-protocol").as_str()), ("http://127.0.0.1:6901", "binary"));
        assert_eq!(h("authorization"), wittyplay_docker::basic_auth_header(&"a".repeat(64)));
        assert!(is_playing(&[4, 1]) && is_playing(&[5]) && is_playing(&[255, 0]), "keys and the pointer");
        assert!(!is_playing(&[3, 1]) && !is_playing(&[]), "asking for a picture isn't playing");
    }

    /// A desktop's session and ticket are hexadecimal names of the right length.
    #[test]
    fn desktop_names() {
        assert!(kasm_name(&"a1".repeat(16), 8, 64) && kasm_name(&"f".repeat(64), 64, 64));
        assert!(!kasm_name("abc", 8, 64) && !kasm_name(&"g".repeat(32), 8, 64) && !kasm_name(&"A".repeat(32), 8, 64));
    }

    /// The paths a started game is told of are under the module's routes.
    #[test]
    fn answers_are_under_the_routes() {
        let a = emulator_answer(&json!({"id": "x", "stop": "/docker/sessions/x", "connect": "/docker/sessions/x/connect", "notices": []}));
        assert_eq!(a["stop"], format!("{ROUTE_BASE}/docker/sessions/x"));
        assert_eq!(a["connect"], format!("{ROUTE_BASE}/docker/sessions/x/connect"));
        assert!(a.get("desktop").is_none() && a["notices"] == json!([]));
    }
}
