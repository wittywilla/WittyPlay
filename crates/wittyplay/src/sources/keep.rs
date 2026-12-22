// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person keeps for one game, and changes from its pages: `wittyplay.gameSaves` (its saves, or one of them),
//! `wittyplay.achievements`, `wittyplay.cheats`, `wittyplay.patches` and `wittyplay.gameNote`. Every one takes the
//! page's game (`item`) and answers nothing for a game the person may not open. All of it is the person's own.

use super::online::{query_escape, save_thumb, save_title, saved_words, saves_of, slot_route};
use super::{Ctx, Row, button, cmd, cmd_confirm, cmd_with, item, nav, switch};
use crate::api::saves::SaveSlot;
use crate::gameitem::{Game, visible_game};
use crate::personal::game_meta;
use crate::play::game::ROUTE_BASE;
use crate::web::Fail;
use serde_json::{Value, json};
use std::time::Duration;

/// How long the page waits for a game's achievements. Working out which game a large disc is takes longer than a page
/// may; what was read is kept, so asking again goes on from there.
const ACHIEVEMENTS_WAIT: Duration = Duration::from_secs(8);

/// Answers one of a game's own sources.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    let game = match visible_game(c.host, c.ask.int("item")).await {
        Ok(g) => g,
        Err(f) if f.status == 404 => return Ok(vec![]),
        Err(f) => return Err(f),
    };
    match name {
        "wittyplay.gameSaves" => {
            let saves = saves_of(c, game.id);
            let slot = c.ask.str("slot");
            if slot.is_empty() {
                return all_saves(c, &game, &saves);
            }
            Ok(saves.iter().find(|s| s.slot.to_string() == slot).map(|s| one_save(&game, s)).unwrap_or_default())
        }
        "wittyplay.achievements" => achievements(c, &game).await,
        "wittyplay.cheats" if c.ask.str("show") == "add" => Ok(cheat_form()),
        "wittyplay.cheats" => cheats(c, &game),
        "wittyplay.patches" => patches(c, &game),
        _ => note(c, &game),
    }
}

/// An action that saves a file of the module's on the person's device.
pub fn download(path: &str, filename: &str) -> Value {
    json!({"type": "download", "url": format!("{ROUTE_BASE}{path}"), "params": {"filename": filename}})
}

/// A command that asks first, with parameters.
fn asked(op: &str, item: String, params: Value, confirm: &str) -> Value {
    let mut a = cmd_confirm(op, item, confirm);
    a["params"] = params;
    a
}

/// Whether a save is one the person made in a slot, which has a name of its own and can be brought in from a file.
fn own_slot(slot: i32) -> bool {
    (1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&slot)
}

/// A game's title as a file name: letters, digits, spaces and dashes.
fn file_name(title: &str, end: &str) -> String {
    let kept: String = title.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(80).collect();
    let kept = kept.trim();
    format!("{}{end}", if kept.is_empty() { "game" } else { kept })
}

/// Every save of a game, newest first, then its battery save.
fn all_saves(c: &Ctx<'_>, game: &Game, saves: &[SaveSlot]) -> Result<Vec<Row>, Fail> {
    let mut list: Vec<&SaveSlot> = saves.iter().collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    let mut out: Vec<Row> = list
        .into_iter()
        .map(|s| {
            let mut it = item(format!("save-{}", s.slot), "view", save_title(s)).sub(saved_words(s.updated_at)).icon("history");
            if s.has_thumb {
                it = it.image("backdrop", save_thumb(game.id, s.slot));
            }
            it.action(nav(format!("/page/wittyplay-save?item={}&name={}", game.id, s.slot)))
                .actions(vec![button("play", "Play from here", "a", nav(slot_route(game.id, s.slot)))])
                .done()
        })
        .collect();
    if game_meta(c.app, c.who.id, game.id)?.has_battery {
        out.push(
            item("battery", "view", "The game’s own save")
                .icon("download")
                .sub("What the game itself saved to its cartridge or memory card. Download it to keep it, or to use it elsewhere.")
                .action(download(&format!("/games/{}/battery", game.id), &file_name(&game.title, ".srm")))
                .done(),
        );
    }
    Ok(out)
}

/// One save: play from it, name it, keep it as a file, delete it.
fn one_save(game: &Game, s: &SaveSlot) -> Vec<Row> {
    let id = game.id.to_string();
    let mut play =
        item("play", "view", "Play from here").icon("play").sub(saved_words(s.updated_at)).action(nav(slot_route(game.id, s.slot)));
    if s.has_thumb {
        play = play.image("backdrop", save_thumb(game.id, s.slot));
    }
    let mut out = vec![play.done()];
    if own_slot(s.slot) {
        let field = json!({"type": "field", "name": "name", "value": s.name, "placeholder": save_title(s),
            "maxLength": wittyplay_stream::control::MAX_SLOT_NAME_RUNES});
        out.push(
            item("name", "view", "Name")
                .icon("history")
                .sub("What this save is called. Empty it to go back to its number.")
                .control(field)
                .action(cmd_with("wittyplay:state.rename", &id, json!({"slot": s.slot})))
                .done(),
        );
    }
    let mut keep =
        item("export", "view", "Download it").icon("download").sub("A file that can be brought back in here, or on another server.");
    if !s.core.is_empty() {
        keep = keep.trailing(&s.core);
    }
    out.push(keep.action(download(&format!("/games/{id}/saves/{}/file", s.slot), &file_name(&game.title, ".wpstate"))).done());
    out.push(
        item("delete", "view", "Delete this save")
            .icon("close")
            .sub("It can’t be brought back.")
            .action(asked("wittyplay:state.delete", id, json!({"slot": s.slot}), "Delete this save?"))
            .done(),
    );
    out
}

/// The achievements a game has, or why they can't be listed.
async fn achievements(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let said = |id: &str, title: &str, words: &str| vec![item(id, "view", title).icon("info").sub(words).done()];
    let id = game.id.to_string();
    let asked = tokio::time::timeout(ACHIEVEMENTS_WAIT, crate::api::achievements::do_list(c.app, c.host, &id)).await;
    let Ok(got) = asked else {
        return Ok(said(
            "wait",
            "Still working out which game this is",
            "A large game takes a while the first time. Open this again in a moment.",
        ));
    };
    let (_, v) = got?;
    let list = v["achievements"].as_array().cloned().unwrap_or_default();
    if v["state"] != json!("ok") {
        return Ok(said("none", "No achievements to show", v["message"].as_str().unwrap_or("")));
    }
    if list.is_empty() {
        return Ok(said("none", "This game has no achievements", ""));
    }
    Ok(list
        .iter()
        .map(|a| {
            let points = a["points"].as_i64().unwrap_or(0);
            let mut it = item(format!("achievement-{}", a["id"]), "view", a["title"].as_str().unwrap_or(""))
                .icon("sparkles")
                .sub(a["description"].as_str().unwrap_or(""))
                .trailing(format!("{points} {}", super::plural(points, "point", "points")));
            if let Some(b) = a["badge"].as_str().filter(|b| !b.is_empty()) {
                it = it.image("square", b);
            }
            it.done()
        })
        .collect())
}

/// The person's cheats, each a switch.
fn cheats(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let id = game.id.to_string();
    let list = game_meta(c.app, c.who.id, game.id)?.cheats;
    Ok(list
        .iter()
        .enumerate()
        .map(|(n, k)| {
            // The code goes with its number, so that a list changed elsewhere meanwhile isn't changed in the wrong place.
            let which = json!({"at": n, "code": k.code});
            let remove = asked("wittyplay:cheat.remove", id.clone(), which.clone(), "Remove this cheat?");
            item(format!("cheat-{n}"), "view", if k.label.is_empty() { &k.code } else { &k.label })
                .icon("sparkles")
                .sub(if k.label.is_empty() { "" } else { k.code.as_str() })
                .control(switch("", k.enabled))
                .action(cmd_with("wittyplay:cheat.set", &id, which))
                .actions(vec![button("remove", "Remove", "x", remove)])
                .done()
        })
        .collect())
}

/// What a new cheat is made of: the fields of the page's form.
fn cheat_form() -> Vec<Row> {
    let field =
        |name: &str, hint: &str, most: usize| json!({"type": "field", "name": name, "value": "", "placeholder": hint, "maxLength": most});
    let mut code = field("code", "As it is written in a list of codes", wittyplay_core::cheats::MAX_CHEAT_CODE);
    code["required"] = json!(true);
    vec![
        item("label", "view", "What it does").control(field("label", "Extra lives", 80)).done(),
        item("code", "view", "Code").control(code).done(),
    ]
}

/// The person's patches, each a switch, in the order they are applied.
fn patches(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let id = game.id.to_string();
    let list = crate::api::patches::game_patches(c.app, c.who.id, game.id)?;
    Ok(list
        .iter()
        .map(|p| {
            let which = json!({"patch": p.id.to_string()});
            let remove = asked("wittyplay:patch.remove", id.clone(), which.clone(), "Remove this patch?");
            item(format!("patch-{}", p.id), "view", &p.name)
                .icon("plug")
                .sub(format!("{} patch, {} KB", p.kind.to_uppercase(), (p.size >> 10).max(1)))
                .control(switch("", p.enabled))
                .action(cmd_with("wittyplay:patch.set", &id, which))
                .actions(vec![button("remove", "Remove", "x", remove)])
                .done()
        })
        .collect())
}

/// The person's note about the game.
fn note(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let field = json!({"type": "field", "name": "note", "value": game_meta(c.app, c.who.id, game.id)?.note, "multiline": true,
        "placeholder": "Passwords, where you got to, what to try next", "maxLength": 2000});
    Ok(vec![
        item("note", "view", "Your note")
            .icon("book")
            .sub("Only you see it.")
            .control(field)
            .action(cmd("wittyplay:game.note", game.id.to_string()))
            .done(),
    ])
}

/// The rows of a game's page that lead to these pages.
pub fn links(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let (id, name) = (game.id, query_escape(&game.title));
    let mine = game_meta(c.app, c.who.id, game.id)?;
    let saves = saves_of(c, id).len() as i64;
    let on = mine.cheats.iter().filter(|k| k.enabled).count() as i64;
    let patched = crate::api::patches::game_patches(c.app, c.who.id, id)?.iter().filter(|p| p.enabled).count() as i64;
    let count = |n: i64, words: &str| if n == 0 { String::new() } else { format!("{n} {words}") };
    let to = |row: &str, title: &str, sub: &str, icon: &str, end: String, route: String| {
        item(format!("to-{row}"), "view", title).icon(icon).sub(sub).trailing(end).route(route).done()
    };
    let page = |p: &str| format!("/page/wittyplay-{p}?item={id}&name={name}");
    let mut out = vec![
        to(
            "saves",
            "Saves",
            "Name, download, bring in or delete them",
            "history",
            count(saves, "kept"),
            format!("/page/wittyplay-saves?item={id}"),
        ),
        to("achievements", "Achievements", "What there is to earn in it", "sparkles", String::new(), page("achievements")),
        to(
            "options",
            "How it plays",
            "Picture, sound, speed, shortcuts and the core’s own options, for this game alone",
            "settings",
            String::new(),
            page("options"),
        ),
        to(
            "cheats",
            "Cheats and patches",
            "Codes to turn on, and changes to the game itself",
            "plug",
            count(on + patched, "on"),
            page("cheats"),
        ),
        to("note", "Note", "Only you see it", "book", if mine.note.is_empty() { String::new() } else { "Written".into() }, page("note")),
        to(
            "together",
            "Play it together",
            "Your room, invites and friends’ rooms of this game",
            "users",
            String::new(),
            format!("/page/wittyplay-online?tab=together&of={id}"),
        ),
        to(
            "memories",
            "Memories of it",
            "Its saves and screenshots",
            "photo",
            String::new(),
            format!("/page/wittyplay-online?tab=memories&of={id}"),
        ),
    ];
    if c.who.admin {
        out.push(to(
            "edit",
            "Edit this game",
            "Its details, pictures, console and core, for everyone",
            "settings",
            String::new(),
            page("edit"),
        ));
        out.push(to(
            "match",
            "Match it by hand",
            "Which game it is, when its details are wrong or missing",
            "search",
            String::new(),
            page("match"),
        ));
        out.push(to("looks", "How it’s pictured", "Box art, or a cartridge or case, and its label", "photo", String::new(), page("looks")));
        out.push(to(
            "file",
            "Its .wittyplay file",
            "Everything about it in one file, to edit, bring in or share",
            "list",
            String::new(),
            page("file"),
        ));
    }
    Ok(out)
}
