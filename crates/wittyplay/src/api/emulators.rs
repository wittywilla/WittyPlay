// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playing a game in a standalone emulator, and the desktop socket of one shown through KasmVNC (Go's
//! api/emulators.go and api/docker_routes.go). The emulators themselves are [`crate::play::docker`].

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
    if !std::fs::metadata(game.path()).is_ok_and(|m| !m.is_dir()) {
        return Err(Fail::not_found("the game file is missing"));
    }
    if let Err(e) = app.play.planner().configure(app, host).await {
        return Err(Fail::new(503, "PLAY503", e));
    }
    let docker = docker_for(app, &sys)?;
    let cancel = CancellationToken::new();
    let _gone = cancel.clone().drop_guard();
    let held = Held::default();
    let rom = match crate::play::prepare::prepare_game(app, &cancel, &game, &console, &item_entry(app, &game), &held).await {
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
    follow_session(app, module.clone(), LiveGame { host: hid, sid: sid.clone(), item: game.id, stop }, ended);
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
    for key in ["connect", "kasmUrl", "stop", "pause", "resume"] {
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

// ---------------------------------------------------------------- a desktop

/// Whether text is a name made of lowercase hexadecimal digits, of a length from `least` to `most`.
pub fn kasm_name(v: &str, least: usize, most: usize) -> bool {
    v.len() >= least && v.len() <= most && v.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

async fn refuse(socket: &Socket) {
    let _ = socket.send(json!({"type": "error", "code": "not-found", "text": "not found"}).to_string()).await;
}

/// The socket of a desktop an emulator is shown through (`kasmSocket`): what KasmVNC says goes to the person's page
/// and what the page says goes to KasmVNC, as messages. Who is asking isn't looked at: the session's ticket is the way
/// in, and the proxy checks it. Every message counts as someone playing, for the idle limit.
pub async fn kasm_socket(app: Arc<App>, _cx: Cx, mut socket: Socket) -> Result<(), Problem> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message as Ws, client::IntoClientRequest, http::HeaderValue};
    let (Some(sid), Some(ticket)) = (socket.path("sid").map(str::to_string), socket.path("ticket").map(str::to_string)) else {
        return Ok(());
    };
    let rest = socket.path("rest").unwrap_or("").to_string();
    if !kasm_name(&sid, 8, 64) || !kasm_name(&ticket, 64, 64) {
        refuse(&socket).await;
        return Ok(());
    }
    let Ok(docker) = app.play.docker(&app) else {
        refuse(&socket).await;
        return Ok(());
    };
    let live = docker.session(&sid).is_some_and(|s| s.backend == wittyplay_docker::Backend::DockerKasmVNC);
    let Some((authority, password)) = docker.proxy.upstream(&sid, &ticket).filter(|_| live && app.play.live.has(&sid)) else {
        refuse(&socket).await;
        return Ok(());
    };
    let touch = {
        let docker = docker.clone();
        let sid = sid.clone();
        move || {
            let lc = crate::play::docker::lock(&docker.st).lc.clone();
            if let Some(lc) = lc {
                lc.touch(&sid);
            }
        }
    };
    touch();
    let url = format!("ws://{authority}/{}", rest.trim_start_matches('/'));
    let Ok(mut request) = url.as_str().into_client_request() else {
        refuse(&socket).await;
        return Ok(());
    };
    if let Ok(v) = HeaderValue::from_str(&wittyplay_docker::basic_auth_header(&password)) {
        request.headers_mut().insert("Authorization", v);
    }
    let Ok(Ok(tcp)) = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(&authority)).await else {
        let _ = socket.send(json!({"type": "error", "code": "bad-gateway", "text": "the desktop didn't answer"}).to_string()).await;
        return Ok(());
    };
    let Ok((upstream, _)) = tokio_tungstenite::client_async(request, tcp).await else {
        let _ = socket.send(json!({"type": "error", "code": "bad-gateway", "text": "the desktop didn't answer"}).to_string()).await;
        return Ok(());
    };
    let (mut up_tx, mut up_rx) = upstream.split();
    let down = socket.sender();
    loop {
        tokio::select! {
            m = socket.recv() => {
                let Some(m) = m else { break };
                touch();
                let out = match m {
                    Message::Text(t) => Ws::Text(t.into()),
                    Message::Binary(b) => Ws::Binary(b.into()),
                };
                if up_tx.send(out).await.is_err() { break }
            }
            m = up_rx.next() => {
                let Some(Ok(m)) = m else { break };
                touch();
                let out = match m {
                    Ws::Text(t) => Message::Text(t.to_string()),
                    Ws::Binary(b) => Message::Binary(b.to_vec()),
                    Ws::Close(_) => break,
                    _ => continue,
                };
                if down.send(out).await.is_err() { break }
            }
        }
    }
    let _ = up_tx.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An emulator's id is a short name of lowercase letters, digits, dashes and underscores (Go's emulatorID).
    #[test]
    fn emulator_ids() {
        for ok in ["dolphin", "rpcs3", "own-my_emu", "a"] {
            assert!(emulator_id(ok), "{ok}");
        }
        for bad in ["", "-x", "_x", "Dolphin", "a b", "a/b", &"a".repeat(65)] {
            assert!(!emulator_id(bad), "{bad}");
        }
    }

    /// A desktop's session and ticket are hexadecimal names of the right length (Go's kasmName).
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
        assert!(a.get("kasmUrl").is_none() && a["notices"] == json!([]));
    }
}
