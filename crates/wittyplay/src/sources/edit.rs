// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Putting a game right, for administrators alone: `wittyplay.gameEdit` (its details, its console, the core it plays
//! on, and what it is) and `wittyplay.gamePictures` (the pictures there are to choose from).

use super::{Ctx, Row, cmd, cmd_confirm, cmd_with, item};
use crate::api::cores::do_game_core_get;
use crate::api::library::edit::do_artwork;
use crate::api::library::review::do_versions;
use crate::gameindex_shape::shape;
use crate::gameitem::{Game, visible_item};
use crate::play::game::ROUTE_BASE;
use crate::web::{Fail, Who};
use serde_json::{Value, json};
use std::time::Duration;

/// How long the page waits for the sources of pictures. What they found is kept, so asking again goes on from there.
const PICTURES_WAIT: Duration = Duration::from_secs(12);

/// Answers one of the sources. Only an administrator is asked for here (`super::STORE`).
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    let it = match visible_item(c.host, c.ask.int("item")).await {
        Ok(it) => it,
        Err(f) if f.status == 404 => return Ok(vec![]),
        Err(f) => return Err(f),
    };
    let Some(game) = Game::of(&it) else { return Ok(vec![]) };
    let who = Who { id: c.who.id, admin: c.who.admin, profile: c.who.kind.clone(), ..Default::default() };
    if name == "wittyplay.gamePictures" {
        return pictures(c, &who, &game).await;
    }
    let id = game.id.to_string();
    let now = shape(&it);
    let mut out = details(&id, &now);

    let mut consoles: Vec<Value> = vec![];
    if game.console.is_empty() {
        consoles.push(json!({"value": "", "label": "Not known"}));
    }
    let known = wittyplay_core::consoles::all();
    consoles.extend(known.iter().filter(|k| !k.hidden || k.id == game.console).map(|k| json!({"value": k.id, "label": k.name})));
    out.push(
        item("console", "view", "Console")
            .icon("game")
            .sub("When its file was taken for another console’s. The library is read again after.")
            .control(json!({"type": "select", "value": game.console, "options": consoles}))
            .action(cmd("wittyplay:game.console", &id))
            .done(),
    );
    let (_, cores) = do_game_core_get(c.app, c.host, &who, &id).await?;
    let mut options = vec![json!({"value": "", "label": "The console’s"})];
    options.extend(cores["options"].as_array().into_iter().flatten().map(|k| {
        let name = k["name"].as_str().unwrap_or("");
        let label = if k["best"] == json!(true) { format!("{name} (has done best)") } else { name.to_string() };
        json!({"value": k["id"], "label": label})
    }));
    out.push(
        item("core", "view", "Plays with")
            .icon("disc")
            .sub("The core this game starts on, for everyone.")
            .control(json!({"type": "select", "value": cores["choice"], "options": options}))
            .action(cmd("wittyplay:game.core", &id))
            .done(),
    );

    // A game that is a version of another can be made one of its own. The first of the list is the game itself.
    let versions = do_versions(c.app, c.host, game.id).await.map(|(_, v)| v["versions"].clone()).unwrap_or_default();
    if versions.as_array().is_some_and(|v| v.iter().skip(1).any(|g| g["current"] == json!(true))) {
        out.push(
            item("split", "view", "Make it a game of its own")
                .icon("plus")
                .sub("It is listed as a version of another game now.")
                .action(cmd("wittyplay:game.split", &id))
                .done(),
        );
    }
    out.push(
        item("not-a-game", "view", "This isn’t a game")
            .icon("close")
            .sub("Takes it off the library. Its file stays where it is, and an administrator can bring it back.")
            .action(cmd_confirm("wittyplay:game.leaveOut", &id, "Take this off the library?"))
            .done(),
    );
    Ok(out)
}

/// What is known of a game, each a field. What an administrator writes stays when details are looked up again.
fn details(id: &str, now: &Value) -> Vec<Row> {
    let field = |key: &str, title: &str, value: String, most: usize| {
        item(key, "view", title)
            .control(json!({"type": "field", "name": key, "value": value, "maxLength": most, "multiline": key == "overview"}))
            .action(cmd_with("wittyplay:game.edit", id, json!({"key": key})))
    };
    let text = |k: &str| now[k].as_str().unwrap_or("").to_string();
    let genres: Vec<&str> = now["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let year = now["year"].as_i64().filter(|y| *y > 0).map(|y| y.to_string()).unwrap_or_default();
    vec![
        field("title", "Title", text("title"), 500).icon("game").done(),
        field("year", "Year", year, 4).icon("calendar").done(),
        field("genres", "Genres", genres.join(", "), 1000).icon("list").sub("With commas between them.").done(),
        field("contentRating", "Age rating", text("contentRating"), 40).icon("kids").done(),
        field("overview", "About it", text("overview"), 20_000).icon("info").done(),
    ]
}

/// The pictures there are for a game, the one in use first.
async fn pictures(c: &Ctx<'_>, who: &Who, game: &Game) -> Result<Vec<Row>, Fail> {
    let kind = if c.ask.str("kind") == "backdrop" { "backdrop" } else { "poster" };
    let Ok(got) = tokio::time::timeout(PICTURES_WAIT, do_artwork(c.app, c.host, who, game.id, kind)).await else {
        return Ok(vec![item("wait", "view", "Still looking for pictures").icon("clock").sub("Open this again in a moment.").done()]);
    };
    let (_, v) = got?;
    let from = |s: &str| match s {
        "current" => "In use".to_string(),
        "local" => "Beside the game".to_string(),
        other => other.to_string(),
    };
    Ok(v["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(n, p)| {
            let (url, source) = (p["url"].as_str().unwrap_or(""), p["source"].as_str().unwrap_or(""));
            let mut it = item(format!("{kind}-{n}"), "photo", from(source)).image(kind, format!("{ROUTE_BASE}{url}"));
            if source == "current" {
                it = it.badge("In use");
            } else {
                it = it.action(cmd_with("wittyplay:game.picture", game.id.to_string(), json!({"kind": kind, "picture": url})));
            }
            it.done()
        })
        .collect())
}
