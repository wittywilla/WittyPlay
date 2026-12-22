// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The page commands an administrator sets the server up with: standalone emulators and how they run, programs of
//! their own, custom cores and consoles, encoders and the room unpacked games take. One of them, an emulator's
//! settings, is also each person's own.
//!
//! Each hands what it was given to the module's own routes, which check it and who asks. Nothing here puts a new
//! program on the server without the route that takes the password for it (`api/custom.rs`).

use super::commands::{bytes, flag, item, on, refreshed, text, whole, wrong};
use super::{cores, custom, docker, gaming_settings};
use crate::app::App;
use crate::custom::custom_core_row;
use crate::web::{Done, Fail, Who};
use serde_json::{Map, Value, json};
use witty::Answer;
use witty::host::HostClient;
use witty::module::CommandRequest;
use wittyplay_emulators::Own;
use wittyplay_emulators::settings::{SCOPE_ADMIN, SCOPE_GAME};

/// The commands of this file.
pub const NAMES: &[&str] = &[
    "emulators.set",
    "emulator.add",
    "emulator.setting",
    "emulatorProgram.save",
    "emulatorProgram.remove",
    "emulatorGame.stop",
    "customCores.off",
    "customCore.set",
    "customCore.remove",
    "customCore.approve",
    "customCore.cancel",
    "customConsole.save",
    "customConsole.remove",
    "encoder.set",
    "unpacked.empty",
];

/// Runs one of these commands. `None` when the name isn't one of them.
pub async fn run(app: &App, host: &HostClient, who: &Who, name: &str, r: &CommandRequest) -> Option<Result<Answer, Fail>> {
    if !NAMES.contains(&name) {
        return None;
    }
    // Everything here is an administrator's but the settings of an emulator, which its route sorts out by level.
    if name != "emulator.setting"
        && let Err(f) = who.admin_only()
    {
        return Some(Err(f));
    }
    Some(match name {
        "emulators.set" => set_host(app, who, r).await,
        "emulator.add" => add_by_hand(app, who, r),
        "emulator.setting" => set_emulator(app, host, who, r).await,
        "emulatorProgram.save" => save_program(app, who, r),
        "emulatorProgram.remove" => remove_program(app, who, r),
        "emulatorGame.stop" => match item(r) {
            Ok(sid) => refreshed(docker::do_stop_session(app, who, sid).await).map(|a| a.with_message("Stopped", "success")),
            Err(f) => Err(f),
        },
        "customCores.off" => refreshed(custom::do_enable(app, host, who, br#"{"enabled":false}"#).await),
        "customCore.set" => set_core(app, host, who, r).await,
        "customCore.remove" => match item(r) {
            Ok(id) => leave(custom::do_core_delete(app, host, who, id).await, "Removed", "/page/wittyplay-custom"),
            Err(f) => Err(f),
        },
        "customCore.approve" => approve(app, host, who, r).await,
        "customCore.cancel" => match item(r) {
            Ok(token) => leave(custom::do_stage_cancel(app, who, token), "Thrown away", "/page/wittyplay-custom"),
            Err(f) => Err(f),
        },
        "customConsole.save" => save_console(app, host, who, r).await,
        "customConsole.remove" => match item(r) {
            Ok(id) => refreshed(custom::do_console_delete(app, host, who, id).await).map(|a| a.with_message("Removed", "success")),
            Err(f) => Err(f),
        },
        "encoder.set" => set_encoder(app, host, who, r).await,
        _ => refreshed(cores::do_unpacked_clear(app, who)).map(|a| a.with_message("Emptied, apart from the games being played", "success")),
    })
}

/// Done, and the page it was done on is gone: the app goes to the list.
fn leave(d: Done, note: &str, to: &str) -> Result<Answer, Fail> {
    refreshed(d)?;
    Ok(super::commands::go(to)?.with_message(note, "success"))
}

/// A value as a described setting of this kind takes it.
fn typed(kind: &str, r: &CommandRequest) -> Result<Value, Fail> {
    Ok(match kind {
        "toggle" => json!(flag(r)),
        "number" => {
            let n: f64 = text(r, "value").trim().parse().map_err(|_| Fail::bad("that isn't a number"))?;
            if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) }
        }
        _ => json!(text(r, "value").trim()),
    })
}

/// The setting a command names, from a schema.
fn described<'a>(schema: &'a Value, key: &str) -> Result<&'a Value, Fail> {
    let found = schema.as_array().into_iter().flatten().find(|f| f["key"] == key);
    found.ok_or_else(|| Fail::not_found("There is no setting by that name."))
}

/// Puts what a command carries into the settings `at` (a map's one key when it names a `sub`), or takes it out. False:
/// nothing is left of a map, so the setting itself goes.
fn put(f: &Value, at: &mut Map<String, Value>, r: &CommandRequest) -> Result<bool, Fail> {
    let word = |k: &str| f[k].as_str().unwrap_or("");
    let (key, clear) = (word("key").to_string(), on(r, "clear"));
    if word("kind") != "map" {
        if clear {
            at.remove(&key);
            return Ok(false);
        }
        at.insert(key, typed(word("kind"), r)?);
        return Ok(true);
    }
    let sub = text(r, "sub");
    if !f["mapKeys"].as_array().into_iter().flatten().any(|k| k["value"] == sub.as_str()) {
        return Err(Fail::not_found("There is no setting by that name."));
    }
    let mut map = at.get(&key).and_then(Value::as_object).cloned().unwrap_or_default();
    let value = if clear { Value::Null } else { typed(word("mapOf"), r)? };
    if value.is_null() || value == json!("") {
        map.remove(&sub);
    } else {
        map.insert(sub, value);
    }
    let some = !map.is_empty();
    if some {
        at.insert(key, Value::Object(map));
    } else {
        at.remove(&key);
    }
    Ok(some)
}

/// How emulators run on this server: one setting changed, and all of them checked and kept together.
async fn set_host(app: &App, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let (_, v) = docker::do_get_settings(app, who)?;
    let f = described(&v["schema"], &text(r, "key"))?;
    let mut now = v["settings"].as_object().cloned().unwrap_or_default();
    put(f, &mut now, r)?;
    refreshed(docker::do_put_settings(app, who, &bytes(&Value::Object(now))).await)
}

/// An emulator that is installed by hand: looked for where it usually is, or at the program named.
fn add_by_hand(app: &App, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let program = text(r, "value"); // the row's path; a row that only looks for it has none
    let done = docker::do_add_manual(app, who, item(r)?, &bytes(&json!({"program": program.trim()})));
    refreshed(done).map(|a| a.with_message("Added", "success"))
}

/// One setting of an emulator, at the level the page shows.
async fn set_emulator(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let (id, scope) = (item(r)?, text(r, "scope"));
    let game = if scope == SCOPE_GAME { whole(r, "game")? } else { 0 };
    if scope == SCOPE_GAME {
        crate::gameitem::visible_game(host, game).await?;
    }
    let (_, v) = docker::do_get_emulator_settings(app, who, id, Some(&game.to_string()))?;
    let key = text(r, "key");
    let f = described(&v["schema"], &key)?;
    let layer = if scope == SCOPE_ADMIN { "admin" } else { scope.as_str() };
    let mut own = v[layer].as_object().cloned().unwrap_or_default();
    let some = put(f, &mut own, r)?;
    let value = if some { own.remove(&key).unwrap_or_default() } else { Value::Null };
    let body = json!({"scope": scope, "game": game, "values": {(key): value}});
    refreshed(docker::do_put_emulator_settings(app, who, id, &bytes(&body)))
}

// ---------------------------------------------------------------- an administrator's own programs

fn own(app: &App, who: &Who) -> Result<Vec<Own>, Fail> {
    let (_, v) = docker::do_get_own(app, who)?;
    serde_json::from_value(v["own"].clone()).map_err(|e| Fail::failed("your programs couldn't be read", e))
}

/// The ids of the switches of a form that are on: `console.snes` with `console` is `snes`.
fn chosen(r: &CommandRequest, what: &str) -> Vec<String> {
    let start = format!("{what}.");
    r.params.keys().filter(|k| on(r, k)).filter_map(|k| k.strip_prefix(&start)).map(String::from).collect()
}

fn save_program(app: &App, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let mut all = own(app, who)?;
    let id = r.item.clone().unwrap_or_default();
    let at = all.iter().position(|p| p.id == id);
    if at.is_none() && !id.is_empty() {
        return Err(Fail::not_found("That program isn't here any more."));
    }
    let mut p = at.map(|n| all[n].clone()).unwrap_or_default();
    p.name = text(r, "name").trim().into();
    p.program = text(r, "program").trim().into();
    p.like = text(r, "like");
    p.args = crate::sources::emulators::split_line(&text(r, "args"));
    p.systems = chosen(r, "console");
    match at {
        Some(n) => all[n] = p,
        None => all.push(p),
    }
    match docker::do_put_own(app, who, &bytes(&json!(all))) {
        Err(f) if f.status == 400 => Ok(wrong(if f.message.contains("name") { "name" } else { "program" }, f)),
        done => refreshed(done).map(|a| a.with_close().with_message("Saved", "success")),
    }
}

fn remove_program(app: &App, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let id = item(r)?;
    let mut all = own(app, who)?;
    let before = all.len();
    all.retain(|p| p.id != id);
    if all.len() == before {
        return Err(Fail::not_found("That program isn't here any more."));
    }
    refreshed(docker::do_put_own(app, who, &bytes(&json!(all)))).map(|a| a.with_message("Removed", "success"))
}

// ---------------------------------------------------------------- custom cores and consoles

/// One thing about a core: what it is called, its licence, a note, a console it is for, or one it is the usual core of.
async fn set_core(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let id = item(r)?;
    let key = text(r, "key");
    let toggle = |mut list: Vec<String>| {
        let console = text(r, "console");
        list.retain(|c| *c != console);
        if flag(r) {
            list.push(console);
        }
        list
    };
    let now = custom_core_row(app, id).ok_or_else(|| Fail::not_found("That core isn't here any more."))?;
    let body = match key.as_str() {
        "name" | "license" | "note" => json!({(key.clone()): text(r, "value")}),
        "console" => json!({"consoles": toggle(now.consoles)}),
        "default" => {
            let usual = crate::decide::preferred_cores(app);
            json!({"defaultFor": toggle(usual.into_iter().filter(|(_, c)| c == id).map(|(console, _)| console).collect())})
        }
        _ => return Err(Fail::bad("There is nothing by that name to change.")),
    };
    match custom::do_core_put(app, host, who, id, &bytes(&body)).await {
        Err(f) if key == "name" && f.status == 400 => Ok(wrong("name", f)),
        done => refreshed(done),
    }
}

async fn approve(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    if !on(r, "acknowledged") {
        return Ok(wrong("acknowledged", Fail::bad("Turn this on first: a core runs as code on this server.")));
    }
    let mut body = json!({"acknowledged": true, "name": text(r, "name"), "id": text(r, "id"), "consoles": chosen(r, "console")});
    let licence = text(r, "license");
    if !licence.trim().is_empty() {
        body["license"] = json!(licence.trim());
    }
    match custom::do_approve(app, host, who, item(r)?, &bytes(&body)).await {
        Err(f) if f.message.contains("name") && matches!(f.status, 400 | 409) => {
            Ok(wrong(if r.params.contains_key("id") { "id" } else { "name" }, f))
        }
        done => leave(done, "Added", "/page/wittyplay-custom"),
    }
}

/// A console's BIOS files from the lines [`crate::sources::custom::bios_lines`] writes.
pub fn read_bios(lines: &str) -> Vec<Value> {
    lines
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut parts = l.split('|').map(str::trim);
            let (file, what) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            json!({"file": file, "for": what, "required": parts.next().is_some_and(|w| w.eq_ignore_ascii_case("required"))})
        })
        .collect()
}

async fn save_console(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let words = |key: &str, cut: fn(char) -> bool| -> Vec<String> {
        text(r, key).split(cut).map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    let extensions: Vec<String> = words("extensions", |c| c.is_whitespace() || c == ',')
        .into_iter()
        .map(|e| if e.starts_with('.') { e.to_lowercase() } else { format!(".{}", e.to_lowercase()) })
        .collect();
    let mut body = json!({
        "name": text(r, "name").trim(), "short": text(r, "short").trim(), "extensions": extensions,
        "aliases": words("aliases", |c| c == ','), "padLike": text(r, "padLike"),
        "bios": read_bios(&text(r, "bios")), "cores": chosen(r, "core"),
    });
    let done = match r.item.as_deref().filter(|i| !i.is_empty()) {
        Some(id) => {
            body["id"] = json!(id);
            custom::do_console_put(app, host, who, id, &bytes(&body)).await
        }
        None => custom::do_console_post(app, host, who, &bytes(&body)).await,
    };
    match done {
        Err(f) if f.status == 400 => Ok(wrong("name", f)),
        done => refreshed(done).map(|a| a.with_close().with_message("Saved", "success")),
    }
}

// ---------------------------------------------------------------- the server

/// Whether games may use one of the server's hardware encoders. All of them is `auto`, so one added later is used too.
async fn set_encoder(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let name = item(r)?;
    let all = crate::encoders::encoders(app, host).await.map_err(|e| Fail::new(503, "PLAY503", e.to_string()))?.hardware;
    if !all.iter().any(|e| e.name == name) {
        return Err(Fail::not_found("This server has no encoder by that name."));
    }
    let used: Vec<&str> = all.iter().filter(|e| if e.name == name { flag(r) } else { e.on }).map(|e| e.name.as_str()).collect();
    let value = match used.len() {
        0 => "none".to_string(),
        n if n == all.len() => "auto".into(),
        _ => used.join(","),
    };
    let body = json!({(crate::encoders::SETTING): value});
    refreshed(gaming_settings::do_put(app, host, who, &bytes(&body)).await)
}
