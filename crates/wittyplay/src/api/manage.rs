// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The commands of the pages that put a library right: the review list, matching by hand, how games are pictured, a
//! game's `.wittyplay` file and the conversion. Every one is an administrator's: it is refused before anything is read,
//! an upload included.

use super::commands::{bytes, item, number, on, refreshed, text, uploaded};
use super::library::details::{do_match, do_rematch, do_unmatch};
use super::library::pictures::{
    PICTURE_BY_ADMIN, do_picture_put, do_pictures_put, game_picture_from, server_pictures, set_server_pictures,
};
use super::library::review::do_review_apply;
use super::{convert, sidecar};
use crate::app::App;
use crate::consoles::console_known;
use crate::sources::file::names_of;
use crate::web::{Done, Fail, Who};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use witty::Answer;
use witty::host::HostClient;
use witty::module::CommandRequest;
use wittyplay_file::{ARTWORK_ROLES, Look, MAX_FILE, MAX_IMAGE, MAX_SIZE};

/// Runs one of these commands. `None` when the name isn't one of them.
pub async fn run(
    app: &App,
    host: &HostClient,
    module: &HostClient,
    who: &Who,
    name: &str,
    r: &CommandRequest,
) -> Option<Result<Answer, Fail>> {
    let family = name.split('.').next().unwrap_or("");
    if !matches!(family, "review" | "match" | "look" | "file" | "convert") {
        return None;
    }
    Some(match who.admin_only() {
        Err(f) => Err(f),
        Ok(()) => dispatch(app, host, module, who, name, r).await,
    })
}

async fn dispatch(
    app: &App,
    host: &HostClient,
    module: &HostClient,
    who: &Who,
    name: &str,
    r: &CommandRequest,
) -> Result<Answer, Fail> {
    match name {
        "review.add" => review(app, host, who, r, "add").await,
        "review.ignore" => review(app, host, who, r, "ignore").await,
        "review.forget" => review(app, host, who, r, "forget").await,
        "match.pick" => {
            let body = json!({"source": text(r, "source"), "id": text(r, "match"), "lock": true});
            if text(r, "source").is_empty() {
                return Err(Fail::bad("say which match"));
            }
            refreshed(do_match(app, host, who, number(r)?, &bytes(&body)).await)
        }
        "match.accept" => refreshed(do_match(app, host, who, number(r)?, &bytes(&json!({"lock": true}))).await),
        "match.lock" => refreshed(do_match(app, host, who, number(r)?, &bytes(&json!({"lock": on(r, "on")}))).await),
        "match.wrong" => refreshed(do_unmatch(app, host, who, number(r)?).await),
        "match.auto" => {
            refreshed(do_rematch(app, host, who, number(r)?).await)?;
            Ok(Answer::refresh().with_message("Looking the game up again", "info"))
        }

        "look.set" => set_look(app, host, who, r).await,
        "look.import" => {
            let file = uploaded(module, &text(r, "upload"), MAX_SIZE).await?;
            let (_, v) = do_pictures_put(app, module, who, &file.bytes).await?;
            let words = format!("Saved. {} games changed, {} not found here.", v["applied"], v["unmatched"]);
            Ok(Answer::refresh().with_message(words, "success"))
        }

        "file.save" => {
            let id = item(r)?;
            let mut doc = read_doc(app, host, who, id).await?;
            let params: Map<String, Value> = r.params.clone().into_iter().collect();
            apply_fields(&mut doc, &params)?;
            saved(sidecar::do_put(app, host, who, id, &bytes(&json!({"doc": doc}))).await)
        }
        "file.picture" => {
            let id = item(r)?;
            let role = text(r, "role");
            if role != "screenshot" && !ARTWORK_ROLES.contains(&role.as_str()) {
                return Err(Fail::bad("no such kind of picture"));
            }
            let doc = read_doc(app, host, who, id).await?;
            let file = uploaded(module, &text(r, "upload"), MAX_IMAGE).await?;
            let data = STANDARD.encode(&file.bytes);
            let body = if role == "screenshot" {
                json!({"doc": doc, "screenshots": [data]})
            } else {
                json!({"doc": doc, "add": {role: [data]}})
            };
            saved(sidecar::do_put(app, host, who, id, &bytes(&body)).await)
        }
        "file.pictureFirst" | "file.pictureRemove" => {
            let id = item(r)?;
            let (role, picture) = (text(r, "role"), text(r, "picture"));
            let mut doc = read_doc(app, host, who, id).await?;
            let slot = if role == "screenshot" {
                &mut doc["game"]["screenshots"]
            } else if ARTWORK_ROLES.contains(&role.as_str()) {
                &mut doc["game"]["artwork"][&role]
            } else {
                return Err(Fail::bad("no such kind of picture"));
            };
            let mut list = names_of(slot);
            let Some(at) = list.iter().position(|n| *n == picture) else {
                return Err(Fail::not_found("that picture isn’t in the file any more"));
            };
            let found = list.remove(at);
            if name == "file.pictureFirst" {
                list.insert(0, found);
            }
            if list.is_empty() {
                let parent = if role == "screenshot" { &mut doc["game"] } else { &mut doc["game"]["artwork"] };
                if let Some(m) = parent.as_object_mut() {
                    m.remove(if role == "screenshot" { "screenshots" } else { role.as_str() });
                }
            } else {
                *slot = json!(list);
            }
            saved(sidecar::do_put(app, host, who, id, &bytes(&json!({"doc": doc}))).await)
        }
        "file.import" => {
            let id = item(r)?;
            let file = uploaded(module, &text(r, "upload"), MAX_FILE).await?;
            let force = if on(r, "force") { vec![("force".to_string(), "1".to_string())] } else { vec![] };
            saved(sidecar::do_import(app, host, who, id, &force, &file.bytes).await)
        }
        "file.writeout" => {
            let body = json!({"overwrite": on(r, "overwrite")});
            let (status, v) = sidecar::do_writeout(app, host, who, item(r)?, &bytes(&body)).await?;
            let problem = v["error"].as_str().or_else(|| v["problem"].as_str()).unwrap_or("");
            if status >= 400 || !problem.is_empty() {
                return Err(Fail::new(409, "PLAY409", problem));
            }
            let written = v["files"].as_array().map_or(0, Vec::len);
            let kept = v["kept"].as_array().map_or(0, Vec::len);
            Ok(Answer::refresh().with_message(format!("{written} files written, {kept} of your own left as they were"), "success"))
        }

        "convert.stop" => refreshed(convert::do_stop(app, who)),
        _ => Err(Fail::not_found("no such command")),
    }
}

/// `convert.start`: `do_start` refuses anyone but an administrator, before anything is done.
pub async fn convert_start(app: &Arc<App>, module: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    if let Some(f) = super::refused(&who.limits) {
        return Err(f);
    }
    let body = json!({"direction": text(r, "direction"), "source": text(r, "source"), "overwrite": on(r, "overwrite")});
    refreshed(convert::do_start(app, module, who, &bytes(&body)).await)
}

/// One line of the review list, decided. A console chosen in a row's own list arrives as the control's value.
async fn review(app: &App, host: &HostClient, who: &Who, r: &CommandRequest, action: &str) -> Result<Answer, Fail> {
    let library = number(r)?;
    let id: i64 = text(r, "id").parse().map_err(|_| Fail::bad("say which file"))?;
    let console = if r.params.contains_key("console") { text(r, "console") } else { text(r, "value") };
    let body = json!({"ids": [id], "action": action, "console": console});
    let answer = refreshed(do_review_apply(app, host, who, library, &bytes(&body)).await)?;
    Ok(if on(r, "close") { answer.with_close() } else { answer })
}

/// A look with one of its three choices set; "" takes the choice away.
fn set_choice(look: &mut Look, key: &str, value: String) -> Result<(), Fail> {
    match key {
        "picture" => look.picture = value,
        "case" => look.case = value,
        "label" => look.label = value,
        _ => return Err(Fail::bad("no such choice")),
    }
    Ok(())
}

async fn set_look(app: &App, host: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    let (level, key, value) = (text(r, "level"), text(r, "key"), text(r, "value"));
    match level.as_str() {
        "game" => {
            let id = number(r)?;
            let mut look = game_picture_from(app, id, PICTURE_BY_ADMIN)?;
            set_choice(&mut look, &key, value)?;
            refreshed(do_picture_put(app, host, who, id, &bytes(&json!(look))).await)
        }
        "all" | "console" => {
            let mut doc = server_pictures(app);
            let console = item(r)?.to_string();
            let mut look = if level == "all" {
                doc.default.clone().unwrap_or_default()
            } else {
                if !console_known(&console) {
                    return Err(Fail::not_found("no such console"));
                }
                doc.consoles.get(&console).cloned().unwrap_or_default()
            };
            set_choice(&mut look, &key, value)?;
            let empty = look == Look::default();
            if level == "all" {
                doc.default = (!empty).then_some(look);
            } else if empty {
                doc.consoles.remove(&console);
            } else {
                doc.consoles.insert(console, look);
            }
            set_server_pictures(app, &doc)?;
            Ok(Answer::refresh())
        }
        _ => Err(Fail::bad("no such level")),
    }
}

/// The game's document as it stands (or the draft gathered from beside it), to change a part of.
async fn read_doc(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<Value, Fail> {
    let (status, v) = sidecar::do_get(app, host, who, id).await?;
    if status != 200 {
        return Err(Fail::new(status, "PLAY422", v["error"].as_str().unwrap_or("This game’s file can’t be read.")));
    }
    let mut doc = v["doc"].clone();
    if !doc["game"].is_object() {
        doc["game"] = json!({});
    }
    Ok(doc)
}

/// A save's answer: the first thing wrong with the document is said as it is.
fn saved(d: Done) -> Result<Answer, Fail> {
    let (status, v) = d?;
    if status < 400 {
        return Ok(Answer::refresh().with_message("Saved beside the game", "success"));
    }
    let first = &v["problems"][0];
    let words = match (first["where"].as_str(), first["what"].as_str()) {
        (Some(w), Some(t)) => format!("{w}: {t}"),
        _ => v["error"].as_str().unwrap_or("That didn’t work. Try again.").to_string(),
    };
    Err(Fail::new(status, "PLAY409", words))
}

/// Where each field of the editor's forms lives, under "game".
const TEXTS: &[(&str, &[&str])] = &[
    ("title", &["details", "title"]),
    ("sortTitle", &["details", "sortTitle"]),
    ("originalTitle", &["details", "originalTitle"]),
    ("releaseDate", &["details", "releaseDate"]),
    ("overview", &["details", "overview"]),
    ("developer", &["details", "developer"]),
    ("publisher", &["details", "publisher"]),
    ("series", &["details", "series"]),
    ("emulator", &["play", "emulator"]),
    ("core", &["play", "core"]),
    ("shader", &["play", "shader"]),
    ("aspectRatio", &["play", "aspectRatio"]),
    ("videoStandard", &["play", "videoStandard"]),
    ("savesKind", &["saves", "kind"]),
    ("memoryCard", &["saves", "memoryCard"]),
    ("savesNotes", &["saves", "notes"]),
    ("notes", &["notes"]),
];

const NUMBERS: &[(&str, &[&str])] = &[
    ("year", &["details", "year"]),
    ("playersMin", &["details", "players", "min"]),
    ("playersMax", &["details", "players", "max"]),
    ("rating", &["details", "rating"]),
    ("rotation", &["play", "rotation"]),
    ("disc", &["play", "disc"]),
    ("blocks", &["saves", "blocks"]),
];

/// Puts the fields a form sent into the document. A field the form didn't send is left as it is, as is everything
/// WittyPlay has no field for; an empty one takes its value out.
fn apply_fields(doc: &mut Value, params: &Map<String, Value>) -> Result<(), Fail> {
    let game = &mut doc["game"];
    let said = |k: &str| {
        params.get(k).map(|v| match v {
            Value::String(s) => s.trim().to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
    };
    for (name, path) in TEXTS {
        if let Some(v) = said(name) {
            set(game, path, (!v.is_empty()).then(|| json!(v)));
        }
    }
    for (name, path) in NUMBERS {
        let Some(v) = said(name) else { continue };
        let value = if v.is_empty() {
            None
        } else if *name == "rating" {
            Some(json!(v.parse::<f64>().map_err(|_| Fail::bad("the score is a number"))?))
        } else {
            Some(json!(v.parse::<i64>().map_err(|_| Fail::bad(format!("{name} is a whole number")))?))
        };
        set(game, path, value);
    }
    if let Some(v) = said("genres") {
        let list: Vec<&str> = v.split(',').map(str::trim).filter(|g| !g.is_empty()).collect();
        set(game, &["details", "genres"], (!list.is_empty()).then(|| json!(list)));
    }
    if let Some(v) = said("ageRatings") {
        let mut ages = Map::new();
        for part in v.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (board, rating) = part.split_once(':').ok_or_else(|| Fail::bad("write age ratings as board: rating"))?;
            ages.insert(board.trim().to_string(), json!(rating.trim()));
        }
        set(game, &["details", "ageRatings"], (!ages.is_empty()).then(|| Value::Object(ages)));
    }
    if let Some(v) = said("integerScaling") {
        set(game, &["play", "integerScaling"], (!v.is_empty()).then(|| json!(v == "on")));
    }
    if let Some(v) = said("cheats") {
        let old = game["cheats"].clone();
        let list = cheats_of(&v, &old)?;
        set(game, &["cheats"], (!list.is_empty()).then(|| json!(list)));
    }
    Ok(())
}

/// Sets or takes away one value under `at`, making the objects on the way and dropping one left empty.
fn set(at: &mut Value, path: &[&str], value: Option<Value>) {
    let Some((first, rest)) = path.split_first() else { return };
    let Some(m) = at.as_object_mut() else { return };
    if rest.is_empty() {
        match value {
            Some(v) => m.insert(first.to_string(), v),
            None => m.remove(*first),
        };
        return;
    }
    if value.is_none() && !m.contains_key(*first) {
        return;
    }
    let child = m.entry(first.to_string()).or_insert_with(|| json!({}));
    set(child, rest, value);
    if child.as_object().is_some_and(Map::is_empty) {
        m.remove(*first);
    }
}

/// Cheats from the lines of the editor. One that was there before keeps its id and whatever else it had.
fn cheats_of(text: &str, old: &Value) -> Result<Vec<Value>, Fail> {
    let old: Vec<&Map<String, Value>> = old.as_array().into_iter().flatten().filter_map(Value::as_object).collect();
    let mut out = vec![];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (on, line) = match line.strip_prefix('*') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (label, code) = line.split_once('=').ok_or_else(|| Fail::bad("write each cheat as Name = code"))?;
        let (label, code) = (label.trim(), code.trim());
        let mut c = old.iter().find(|c| c.get("code").and_then(Value::as_str) == Some(code)).map(|c| (*c).clone()).unwrap_or_default();
        if !c.contains_key("id") {
            c.insert("id".into(), json!(format!("cheat-{}", out.len() + 1)));
        }
        c.insert("label".into(), json!(label));
        c.insert("code".into(), json!(code));
        c.insert("enabled".into(), json!(on));
        out.push(Value::Object(c));
    }
    Ok(out)
}
