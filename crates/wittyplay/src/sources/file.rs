// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's own `.wittyplay` file and the conversion of a library to and from them, for administrators alone:
//! `wittyplay.file` (one game's file, a part at a time) and `wittyplay.convert`.

use super::keep::download;
use super::{Ctx, Row, button, cmd, cmd_with, item, nav};
use crate::api::convert::{DIRECTION_GATHER, DIRECTION_WRITEOUT, SOURCE_FILES, SOURCE_LIBRARY, do_counts};
use crate::api::sidecar::do_get;
use crate::web::Fail;
use serde_json::{Value, json};
use witty::module::SourceAnswer;
use wittyplay_file::{ARTWORK_ROLES, MAX_FILE, MAX_IMAGE};

/// What a picture's role is called.
pub fn role_name(role: &str) -> &str {
    match role {
        "boxfront" => "Box front",
        "boxback" => "Box back",
        "boxspine" => "Box spine",
        "boxfull" => "Whole box",
        "media" => "Cartridge or disc",
        "logo" => "Logo",
        "marquee" => "Marquee",
        "banner" => "Banner",
        "titlescreen" => "Title screen",
        "fanart" => "Fan art",
        "snapshot" => "Snapshot",
        "icon" => "Icon",
        "screenshot" => "Screenshot",
        other => other,
    }
}

/// The names a role has in the document: one, or a list.
pub fn names_of(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => vec![],
    }
}

/// Cheat codes as lines: `Name = code`, with `*` in front of one that is on.
pub fn cheat_lines(v: &Value) -> String {
    let lines: Vec<String> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|k| {
            let on = if k["enabled"] == json!(true) { "*" } else { "" };
            format!("{on}{} = {}", k["label"].as_str().unwrap_or(""), k["code"].as_str().unwrap_or(""))
        })
        .collect();
    lines.join("\n")
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A field of the form.
fn field(name: &str, title: &str, value: String, most: usize) -> Row {
    let control = json!({"type": "field", "name": name, "value": value, "maxLength": most});
    item(name, "view", title).control(control).done()
}

fn number(name: &str, title: &str, value: &Value) -> Row {
    let control = json!({"type": "field", "input": "number", "name": name, "value": text(value), "maxLength": 12});
    item(name, "view", title).control(control).done()
}

fn lines(name: &str, title: &str, words: &str, value: String, most: usize) -> Row {
    let control = json!({"type": "field", "name": name, "value": value, "multiline": true, "maxLength": most});
    item(name, "view", title).sub(words).control(control).done()
}

fn choice(name: &str, title: &str, value: &str, options: &[(&str, &str)]) -> Row {
    let mut all: Vec<Value> = options.iter().map(|(v, l)| json!({"value": v, "label": l})).collect();
    // A value WittyPlay doesn't offer is shown, and kept.
    if !options.iter().any(|(v, _)| *v == value) {
        all.push(json!({"value": value, "label": value}));
    }
    item(name, "view", title).control(json!({"type": "select", "value": value, "options": all})).done()
}

fn details(doc: &Value) -> Vec<Row> {
    let d = &doc["game"]["details"];
    let list = |k: &str| names_of(&d[k]).join(", ");
    let ages: Vec<String> = d["ageRatings"].as_object().into_iter().flatten().map(|(k, v)| format!("{k}: {}", text(v))).collect();
    vec![
        field("title", "Title", text(&d["title"]), 500),
        field("sortTitle", "Title to sort by", text(&d["sortTitle"]), 500),
        field("originalTitle", "Title in its own script", text(&d["originalTitle"]), 500),
        number("year", "Year", &d["year"]),
        field("releaseDate", "Release date (year-month-day)", text(&d["releaseDate"]), 10),
        lines("overview", "About it", "", text(&d["overview"]), 20_000),
        field("genres", "Genres, with commas between them", list("genres"), 1000),
        field("developer", "Developer", text(&d["developer"]), 300),
        field("publisher", "Publisher", text(&d["publisher"]), 300),
        field("series", "Series", text(&d["series"]), 300),
        number("playersMin", "Fewest players", &d["players"]["min"]),
        number("playersMax", "Most players", &d["players"]["max"]),
        number("rating", "Score out of 10", &d["rating"]),
        field("ageRatings", "Age ratings (board: rating, …)", ages.join(", "), 500),
    ]
}

fn playing(doc: &Value) -> Vec<Row> {
    let p = &doc["game"]["play"];
    let integer = match p["integerScaling"].as_bool() {
        Some(true) => "on",
        Some(false) => "off",
        None => "",
    };
    let rotation = text(&p["rotation"]);
    vec![
        field("emulator", "Emulator (libretro, or a standalone one)", text(&p["emulator"]), 80),
        field("core", "Core", text(&p["core"]), 80),
        field("shader", "Picture effect", text(&p["shader"]), 80),
        choice(
            "aspectRatio",
            "Shape of the picture",
            &text(&p["aspectRatio"]),
            &[("", "Not said"), ("core", "As the core says"), ("4:3", "4:3"), ("8:7", "8:7"), ("stretch", "Stretched")],
        ),
        choice("integerScaling", "Whole-number scale", integer, &[("", "Not said"), ("on", "On"), ("off", "Off")]),
        choice("rotation", "Turned", &rotation, &[("", "Not said"), ("90", "90°"), ("180", "180°"), ("270", "270°")]),
        choice("videoStandard", "Video standard", &text(&p["videoStandard"]), &[("", "Not said"), ("ntsc", "NTSC"), ("pal", "PAL")]),
        number("disc", "Disc to start with", &p["disc"]),
    ]
}

fn extras(doc: &Value) -> Vec<Row> {
    let g = &doc["game"];
    let s = &g["saves"];
    vec![
        lines("cheats", "Cheats", "One a line, as Name = code. Start a line with * to have it on.", cheat_lines(&g["cheats"]), 100_000),
        choice(
            "savesKind",
            "How it saves",
            &text(&s["kind"]),
            &[
                ("", "Not said"),
                ("battery", "On its cartridge"),
                ("memorycard", "On a memory card"),
                ("password", "Passwords"),
                ("none", "It doesn’t"),
            ],
        ),
        choice(
            "memoryCard",
            "Memory card",
            &text(&s["memoryCard"]),
            &[("", "Not said"), ("shared", "Shared with other games"), ("game", "Its own")],
        ),
        number("blocks", "Blocks a save takes", &s["blocks"]),
        lines("savesNotes", "About its saves", "", text(&s["notes"]), 2000),
        lines("notes", "Notes", "", text(&g["notes"]), 20_000),
    ]
}

/// Every picture of the file, and a row to add one for each role.
fn pictures(id: &str, v: &Value) -> Vec<Row> {
    let doc = &v["doc"];
    let shown = &v["pictures"];
    let mb = MAX_IMAGE >> 20;
    let mut out = vec![];
    let one = |role: &str, n: usize, name: &str| {
        let mut it = item(format!("{role}-{n}"), "photo", role_name(role)).icon("photo").sub(name);
        // A draft's pictures come as their bytes, which a page has no use for.
        if let Some(url) = shown[name].as_str().filter(|u| !u.starts_with("data:")) {
            it = it.image("square", url);
        }
        let which = json!({"role": role, "picture": name});
        let mut buttons = vec![];
        if n > 0 && role != "screenshot" {
            buttons.push(button("first", "Show this one", "a", cmd_with("wittyplay:file.pictureFirst", id, which.clone())));
        }
        let mut remove = cmd_with("wittyplay:file.pictureRemove", id, which);
        remove["confirm"] = json!("Take this picture out of the file?");
        buttons.push(button("remove", "Remove", "x", remove));
        it.actions(buttons).done()
    };
    for role in ARTWORK_ROLES.iter().copied().chain(["screenshot"]) {
        let list = if role == "screenshot" { names_of(&doc["game"]["screenshots"]) } else { names_of(&doc["game"]["artwork"][role]) };
        out.extend(list.iter().enumerate().map(|(n, name)| one(role, n, name)));
    }
    for role in ARTWORK_ROLES.iter().copied().chain(["screenshot"]) {
        let add = json!({"type": "upload", "op": "wittyplay:file.picture", "item": id,
            "params": {"name": "picture", "maxMb": mb, "accept": [".png", ".jpg", ".jpeg", ".webp"], "role": role}});
        out.push(item(format!("add-{role}"), "view", format!("Add: {}", role_name(role))).icon("plus").action(add).done());
    }
    out
}

/// The file itself: whether it is there, and sharing it.
fn about(id: &str, v: &Value) -> Vec<Row> {
    let name = v["name"].as_str().unwrap_or("");
    let exists = v["exists"] == json!(true);
    let words = if !exists {
        "Not saved yet. What is shown was gathered from the files beside the game; saving writes the file."
    } else if v["verdict"] == json!("other") {
        "It was made for another copy of this game: its size or checksum differs."
    } else if v["newer"] == json!(true) {
        "It follows a later version of the format. What WittyPlay doesn’t know of it is kept."
    } else {
        "Saved beside the game."
    };
    let upload = |force: bool| {
        json!({"type": "upload", "op": "wittyplay:file.import", "item": id,
            "params": {"name": "wittyplay", "maxMb": MAX_FILE >> 20, "accept": [".wittyplay"], "force": force}})
    };
    let mut out = vec![
        item("state", "view", name).icon("info").sub(words).done(),
        item("download", "view", "Download it, to share")
            .icon("download")
            .action(download(&format!("/games/{id}/wittyplay/download"), name))
            .done(),
        item("import", "view", "Bring in a .wittyplay").icon("plus").sub("Checked before it is kept.").action(upload(false)).done(),
        item("force", "view", "Bring one in made for another copy")
            .icon("warning")
            .sub("Keeps it even though its size or checksum differs from this game’s file.")
            .action(upload(true))
            .done(),
    ];
    if exists {
        let mut over = cmd_with("wittyplay:file.writeout", id, json!({"overwrite": true}));
        over["confirm"] = json!("Replace the files WittyPlay wrote earlier?");
        out.push(
            item("writeout", "view", "Write it out as standard files")
                .icon("list")
                .sub("A list entry, an info file and pictures beside the game, for other programs. Your own files stay.")
                .action(cmd_with("wittyplay:file.writeout", id, json!({"overwrite": false})))
                .actions(vec![button("replace", "Replace earlier ones", "y", over)])
                .done(),
        );
    }
    out
}

/// Answers `wittyplay.file`.
pub async fn file(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let id = c.ask.str("item");
    let (status, v) = match do_get(c.app, c.host, &c.asker(), &id).await {
        Ok(got) => got,
        Err(f) if f.status == 404 => {
            return Ok(vec![item("none", "view", "This game’s file isn’t known").icon("info").sub(f.message).done()]);
        }
        Err(f) => return Err(f),
    };
    let part = c.ask.str("part");
    if status != 200 {
        // A file that can't be read isn't offered to be written over, field by field. It can still be replaced.
        let why = v["error"].as_str().unwrap_or("This file can’t be read.");
        let mut out = vec![item("broken", "view", "The file beside this game can’t be read").icon("warning").sub(why).done()];
        if part == "about" {
            out.extend(about(&id, &v["view"]).into_iter().filter(|r| r["id"] == "import" || r["id"] == "force"));
        }
        return Ok(out);
    }
    Ok(match part.as_str() {
        "details" => details(&v["doc"]),
        "play" => playing(&v["doc"]),
        "extras" => extras(&v["doc"]),
        "pictures" => pictures(&id, &v),
        _ => about(&id, &v),
    })
}

/// Answers `wittyplay.convert`: the counts, the ways to convert, and the one running.
pub async fn convert(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let (_, v) = do_counts(c.app, &c.asker(), &[]).await?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let status = &v["status"];
    let running = status["state"] == json!("running");
    let mut out =
        vec![item("count", "view", format!("{} games, {} with a .wittyplay", n("games"), n("withWittyplay"))).icon("info").done()];
    if running {
        let (done, total) = (status["done"].as_u64().unwrap_or(0), status["total"].as_u64().unwrap_or(0));
        let part = if total == 0 { 0.0 } else { done as f64 / total as f64 };
        out.push(
            item("running", "view", "Converting")
                .icon("clock")
                .sub(format!("{done} of {total} games. {} written.", status["written"].as_u64().unwrap_or(0)))
                .set("progress", json!(part))
                .actions(vec![button("stop", "Stop", "x", cmd("wittyplay:convert.stop", "all"))])
                .done(),
        );
    } else {
        let start = |direction: &str, source: &str, overwrite: bool| {
            cmd_with("wittyplay:convert.start", "all", json!({"direction": direction, "source": source, "overwrite": overwrite}))
        };
        let way = |id: &str, title: &str, words: &str, count: u64, direction: &str, source: &str| {
            let mut over = start(direction, source, true);
            over["confirm"] = json!("Do them all again, replacing what WittyPlay wrote before?");
            item(id, "view", title)
                .icon("history")
                .sub(words)
                .trailing(format!("{count} to do"))
                .action(start(direction, source, false))
                .actions(vec![button("all", "Do them all again", "y", over)])
                .done()
        };
        out.push(way(
            "gather",
            "Make .wittyplay files from the files beside games",
            "List entries, info files, pictures and input settings.",
            n("toGather"),
            DIRECTION_GATHER,
            SOURCE_FILES,
        ));
        out.push(way(
            "library",
            "Make them with what WittyPlay knows too",
            "For every game without one.",
            n("toGatherLibrary"),
            DIRECTION_GATHER,
            SOURCE_LIBRARY,
        ));
        out.push(way(
            "writeout",
            "Write .wittyplay files out as standard files",
            "For other programs. Your own files stay.",
            n("toWriteOut"),
            DIRECTION_WRITEOUT,
            SOURCE_FILES,
        ));
    }
    if let Some(finished) = status["state"].as_str().filter(|s| matches!(*s, "done" | "stopped" | "failed")) {
        let words = format!(
            "{} written, {} with nothing to do, {} failed.",
            status["written"].as_u64().unwrap_or(0),
            status["skipped"].as_u64().unwrap_or(0),
            status["failed"].as_u64().unwrap_or(0)
        );
        out.push(item("last", "view", format!("The last one: {finished}")).icon("history").sub(words).done());
        for (i, e) in status["errors"].as_array().into_iter().flatten().enumerate() {
            let id = e["item"].as_i64().unwrap_or(0);
            out.push(
                item(format!("error-{i}"), "view", e["title"].as_str().unwrap_or("A game"))
                    .icon("warning")
                    .sub(e["error"].as_str().unwrap_or(""))
                    .action(nav(format!("/page/wittyplay-file?item={id}")))
                    .done(),
            );
        }
    }
    let refresh_sec = running.then_some(2);
    Ok(SourceAnswer { refresh_sec, ..super::page(out, c.ask.offset, c.ask.limit) })
}
