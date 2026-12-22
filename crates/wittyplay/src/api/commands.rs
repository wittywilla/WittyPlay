// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's page commands (`screens.json` "commands"). A page or an item runs one as
//! `wittyplay:<name>`; the host posts it to the module's `uiCommand` with the name cut of its prefix,
//! and every command here answers 200 with an SDUI Answer: `{refresh: true}` when there is nothing more
//! to say, `errors` by control name for what someone typed that can't be kept, a Problem for a failure.
//!
//! Each command is a `do_*` function of a route group, called with what the command carries: the
//! item, and the params as the route's body. The routes keep answering their own JSON to the views.

use super::invites::join_route;
use super::{background, cores, docker, games, invites, library, online, performance, play, saves, seats, setup, shots};
use crate::app::App;
use crate::gameitem::{personal_game, route_game, visible_game};
use crate::personal::set_game_meta_column;
use crate::play::game::caller;
use crate::sources::game::start_route;
use crate::sources::games_off;
use crate::web::{Done, Fail, Who, path_int};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use witty::host::HostClient;
use witty::module::CommandRequest;
use witty::{Answer, Cx, Module, Problem};

/// The commands, by the names `screens.json` gives them without the `wittyplay:` prefix.
pub const NAMES: &[&str] = &[
    "core.install",
    "core.remove",
    "console.core",
    "emulator.install",
    "emulator.cancel",
    "emulator.remove",
    "setup.done",
    "setup.later",
    "library.refresh",
    "game.refresh",
    "consolePhotos.on",
    "consolePhotos.off",
    "performance.set",
    "friend.invite",
    "invite.accept",
    "invite.decline",
    "invite.cancel",
    "room.create",
    "room.close",
    "room.join",
    "room.invite",
    "room.leave",
    "controller.assign",
    "state.save",
    "state.load",
    "state.rename",
    "state.delete",
    "online.set",
    "online.share",
    "online.appear",
    "kids.friends",
    "screenshot.keep",
    "memory.delete",
    "game.play",
    "game.favourite",
    "game.version",
    "background.use",
    "background.upload",
    "background.fit",
    "background.dim",
    "background.remove",
];

/// How long `game.play` waits for a game to be unpacked before it says how far that has got: well inside the time the
/// server gives a command.
const PLAY_WAIT: Duration = Duration::from_secs(20);

/// Registers every command on the module.
pub fn register(m: Module, app: &Arc<App>) -> Module {
    let mut m = m;
    for name in NAMES {
        let app = app.clone();
        m = m.command(name, move |cx, req| answer(app.clone(), cx, name, req));
    }
    m
}

async fn answer(app: Arc<App>, cx: Cx, name: &'static str, req: CommandRequest) -> Result<Answer, Problem> {
    let who = caller(&app, &cx)?;
    // An upload is given to the module, which reads it as itself.
    let host = if name == "background.upload" { cx.host_as_module() } else { cx.host() };
    Ok(run(&app, host, &who, name, &req).await?)
}

/// Runs one command for a person (the part the tests call with their own host).
pub async fn run(app: &App, host: &HostClient, who: &Who, name: &str, r: &CommandRequest) -> Result<Answer, Fail> {
    if games_off(&who.limits) {
        return Err(Fail::new(403, "PLAY403", "Games are turned off for this profile."));
    }
    match name {
        "core.install" => refreshed(cores::do_install(app, host, who, item(r)?).await),
        "core.remove" => refreshed(cores::do_remove(app, host, who, item(r)?).await),
        "console.core" => {
            let body = json!({"core": text(r, "value")});
            refreshed(cores::do_console_core_put(app, host, who, item(r)?, &bytes(&body)).await)
        }
        "emulator.install" => {
            let body = json!({"license": text(r, "license")});
            refreshed(docker::do_install(app, who, item(r)?, &bytes(&body)).await)
        }
        "emulator.cancel" => refreshed(docker::do_cancel_install(app, who, item(r)?)),
        "emulator.remove" => refreshed(docker::do_uninstall(app, who, item(r)?)),
        "setup.done" => refreshed(setup::do_setup(app, who, br#"{"skip":false}"#)),
        "setup.later" => refreshed(setup::do_setup(app, who, br#"{"skip":true}"#)),
        "library.refresh" => {
            let lib = path_int(item(r)?, "id").map_err(|_| Fail::not_found("no such library"))?;
            let (_, v) = library::details::do_library_refresh(app, who, lib).await?;
            let a = Answer::refresh();
            Ok(if v["started"] == true {
                a
            } else {
                a.with_message(format!("Still refreshing. {}", library::details::refresh_words(&v)), "info")
            })
        }
        "game.refresh" => {
            let id = path_int(item(r)?, "id").map_err(|_| Fail::not_found("no such game"))?;
            refreshed(library::details::do_game_refresh(app, host, who, id).await)
        }
        "consolePhotos.on" => refreshed(library::photos::do_photos_put(app, who, br#"{"enabled":true}"#)),
        "consolePhotos.off" => refreshed(library::photos::do_photos_put(app, who, br#"{"enabled":false}"#)),
        "performance.set" => refreshed(performance::do_profile_put(app, host, who, item(r)?).await),

        "friend.invite" => refreshed(invites::do_invite_send(app, host, who, item(r)?).await),
        "invite.accept" => joined(invites::do_invite_accept(app, host, who, item(r)?).await),
        "invite.decline" | "invite.cancel" => refreshed(invites::do_invite_drop(app, who, item(r)?).map(|()| (200, Value::Null))),

        "room.create" => coded(seats::do_play_room(app, who, item(r)?, br#"{"open":true}"#)),
        "room.close" => refreshed(seats::do_play_room(app, who, item(r)?, br#"{"open":false}"#)),
        "room.join" => {
            let given = r.item.as_deref().filter(|i| !i.is_empty());
            let body = match given {
                Some(room) => json!({"room": room}),
                None => json!({"code": text(r, "code")}),
            };
            match seats::do_play_join(app, host, who, &bytes(&body)).await {
                // A code that isn't one is the field's mistake: the form stays open.
                Err(f) if given.is_none() && matches!(f.status, 404 | 429) => Ok(wrong("code", f)),
                done => joined(done),
            }
        }
        "room.invite" => coded(seats::do_play_invite(app, who, item(r)?)),
        "room.leave" => {
            let user = if r.params.contains_key("user") { text(r, "user") } else { who.id.to_string() };
            refreshed(seats::do_leave_seat(app, who, item(r)?, &user).map(|()| (200, Value::Null)))
        }
        "controller.assign" => {
            let body = json!({"seat": whole(r, "seat")?});
            refreshed(seats::do_move_seat(app, who, item(r)?, &text(r, "user"), &bytes(&body)))
        }

        "state.save" => {
            let mut body = json!({"type": "save", "slot": whole(r, "slot")?});
            if r.params.contains_key("name") {
                body["name"] = json!(text(r, "name"));
            }
            refreshed(play::do_play_action(app, who, item(r)?, &bytes(&body)).await)
        }
        "state.load" => {
            let body = json!({"type": "load", "slot": whole(r, "slot")?});
            refreshed(play::do_play_action(app, who, item(r)?, &bytes(&body)).await)
        }
        "state.rename" => {
            let body = json!({"name": text(r, "name")});
            match saves::do_rename_save(app, host, who, item(r)?, &text(r, "slot"), &bytes(&body)).await {
                Err(f) if f.status == 400 => Ok(wrong("name", f)),
                done => refreshed(done),
            }
        }
        "state.delete" => refreshed(saves::do_delete_save(app, host, who, item(r)?, &text(r, "slot")).await),

        "online.set" => refreshed(online::do_online_me_put(app, who, &bytes(&json!(r.params)))),
        "online.share" => refreshed(online::do_online_me_put(app, who, &bytes(&json!({"sharePlaying": flag(r)})))),
        "online.appear" => refreshed(online::do_online_me_put(app, who, &bytes(&json!({"appearOnline": flag(r)})))),
        "kids.friends" => {
            let body = json!({"friends": r.params.get("friends").cloned().unwrap_or_else(|| json!([]))});
            refreshed(online::do_kids_friends_put(app, host, who, item(r)?, &bytes(&body)).await)
        }

        "screenshot.keep" => closed(shots::do_keep_screenshot(app, who, item(r)?), "Kept in Memories"),
        "memory.delete" => {
            closed(shots::do_delete_shot(app, host, who, item(r)?, &text(r, "name")).await.map(|()| (200, Value::Null)), "Deleted")
        }

        "game.play" => play_game(app, host, who, item(r)?, on(r, "resume"), on(r, "safe")).await,
        "game.favourite" => {
            let game = visible_game(host, number(r)?).await?;
            let on = on(r, "on");
            set_game_meta_column(app, who.id, game.id, "favourite", &i64::from(on))?;
            Ok(Answer::refresh().with_message(if on { "Added to your favourites" } else { "Taken out of your favourites" }, "success"))
        }
        "game.version" => {
            let body = json!({"entry": text(r, "entry")});
            refreshed(library::review::do_version_pick(app, host, who, number(r)?, &bytes(&body)).await)
        }

        "background.use" => {
            let shot = shots::do_get_shot(app, host, who, item(r)?, &text(r, "name")).await?;
            background::do_upload(app, who, &shot)?;
            Ok(Answer::refresh().with_message("This is now behind your controller screen", "success"))
        }
        "background.upload" => {
            let picture = uploaded(host, &text(r, "upload"), background::MAX_BACKGROUND_BYTES).await?;
            background::do_upload(app, who, &picture)?;
            Ok(Answer::refresh().with_message("Your picture is now behind your controller screen", "success"))
        }
        "background.fit" => {
            let mut b = background::get_background(app, who.id)?;
            b.fit = text(r, "value");
            refreshed(background::do_put(app, who, &bytes(&json!(b))))
        }
        "background.dim" => {
            let mut b = background::get_background(app, who.id)?;
            b.dim = whole(r, "value")?;
            refreshed(background::do_put(app, who, &bytes(&json!(b))))
        }
        "background.remove" => {
            background::do_delete(app, who)?;
            Ok(Answer::refresh().with_message("The controller screen is back to its usual look", "success"))
        }
        other => Err(Fail::not_found(format!("WittyPlay has no command {other}"))),
    }
}

/// The file a person uploaded for a command, of at most `most` bytes: a longer one is refused without reading the rest.
async fn uploaded(host: &HostClient, id: &str, most: usize) -> Result<Vec<u8>, Fail> {
    if id.is_empty() {
        return Err(Fail::bad("choose a picture first"));
    }
    let too_big = || Fail::new(413, "PLAY413", "the picture must be 10 MB or smaller");
    let mut file = host.upload(id).await.map_err(|e| match Fail::from(e) {
        f if f.status == 404 => Fail::not_found("That upload is gone. Choose the picture again."),
        f => f,
    })?;
    if file.length.is_some_and(|n| n > most as u64) {
        return Err(too_big());
    }
    let mut out = vec![];
    while let Some(piece) = file.next().await {
        let piece = piece?;
        if out.len() + piece.len() > most {
            return Err(too_big());
        }
        out.extend_from_slice(&piece);
    }
    Ok(out)
}

/// The item the command is about, which every command that needs one is given.
fn item(r: &CommandRequest) -> Result<&str, Fail> {
    r.item.as_deref().filter(|i| !i.is_empty()).ok_or_else(|| Fail::bad("this command needs the item it is about"))
}

/// The game or library the command is about, as a number.
fn number(r: &CommandRequest) -> Result<i64, Fail> {
    path_int(item(r)?, "id").map_err(|_| Fail::not_found("no such game"))
}

/// Plays a game: goes to it when it can start at once. One in an archive is unpacked first; the command waits for that,
/// and if it takes long answers with how far it has got, which the page then shows.
async fn play_game(app: &App, host: &HostClient, who: &Who, id: &str, resume: bool, safe: bool) -> Result<Answer, Fail> {
    let game = personal_game(host, route_game(id)?).await?;
    let (status, v) = games::get_ready(app, host, who, &game, PLAY_WAIT).await?;
    if status != 200 {
        return Err(Fail::new(status, "PLAY409", v["error"].as_str().unwrap_or("This game can't be played here.")));
    }
    if v["state"] == "ready" {
        return go(&start_route(game.id, resume, safe));
    }
    let (done, total) = (v["done"].as_i64().unwrap_or(0), v["total"].as_i64().unwrap_or(0));
    let far = if total > 0 { format!(" {}% done.", (done * 100 / total).clamp(0, 99)) } else { String::new() };
    Ok(Answer::refresh().with_message(format!("Still getting {} ready.{far}", game.title), "info"))
}

/// The app goes there.
fn go(to: &str) -> Result<Answer, Fail> {
    // `witty` doesn't hand out its Action, so the follow-up is read from its wire form
    serde_json::from_value(json!({"go": {"type": "navigate", "to": to}})).map_err(|e| Fail::bad(e.to_string()))
}

/// A param as text, whether the page wrote it as a string or a number ("" when it has none).
fn text(r: &CommandRequest, key: &str) -> String {
    match r.params.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// A param that must be a whole number.
fn whole(r: &CommandRequest, key: &str) -> Result<i64, Fail> {
    text(r, key).parse().map_err(|_| Fail::bad(format!("{key} is a number")))
}

/// The control's value, on or off.
fn flag(r: &CommandRequest) -> bool {
    on(r, "value")
}

/// A param that is on or off.
fn on(r: &CommandRequest, key: &str) -> bool {
    match r.params.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_default()
}

/// Nothing more to say: the app asks for the page again. A route that answers a failure of its own is one here too.
fn refreshed(d: Done) -> Result<Answer, Fail> {
    match d? {
        (status, v) if status >= 400 => Err(Fail::new(status, "PLAY409", v["error"].as_str().unwrap_or("That didn't work. Try again."))),
        _ => Ok(Answer::refresh()),
    }
}

/// What someone typed that can't be kept: said under its control, with the form left open.
fn wrong(control: &str, f: Fail) -> Answer {
    Answer::errors([(control, f.message)])
}

/// A command from a layer: the page is asked for again and the layer closes, with a note.
fn closed(d: Done, note: &str) -> Result<Answer, Fail> {
    d.map(|_| Answer::refresh().with_close().with_message(note, "success"))
}

/// A room or an invite: the join code is the note.
fn coded(d: Done) -> Result<Answer, Fail> {
    let (_, v) = d?;
    let a = Answer::refresh();
    Ok(match v["code"].as_str().filter(|c| !c.is_empty()) {
        Some(code) => a.with_message(format!("Join code {code}"), "info"),
        None => a,
    })
}

/// A seat taken: the app goes where that game is played.
fn joined(d: Done) -> Result<Answer, Fail> {
    let (_, v) = d?;
    let (Some(item), Some(sid)) = (v["itemId"].as_i64(), v["sid"].as_str()) else {
        return Ok(Answer::refresh());
    };
    go(&join_route(item, sid))
}
