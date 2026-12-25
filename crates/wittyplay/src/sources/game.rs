// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's page: `wittyplay.game` (what someone can do with it now, or what it needs first), `wittyplay.gameHow`
//! (how it is played), `wittyplay.gameFacts` (what is known of it) and `wittyplay.gameVersions` (its other versions).
//! Every one takes the page's game (`item`) and answers nothing for a game the person may not open.
//!
//! Reading the page starts nothing: a game in an archive is unpacked when someone plays it
//! (`wittyplay:game.play`), and the page then says how far that has got.

use super::online::{Opening, auto_save, era_label, opening, play_route, save_thumb, saved_words, saves_of};
use super::{Ctx, Item, Row, button, cmd, cmd_with, item, nav, switch};
use crate::api::games::unpacking;
use crate::api::library::review::do_versions;
use crate::check::check_game;
use crate::gameindex_shape::shape;
use crate::gameitem::{Game, visible_game, visible_item};
use crate::personal::game_meta;
use crate::web::Fail;
use serde_json::{Value, json};

/// Answers one of a game's sources.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    let game = match visible_game(c.host, c.ask.int("item")).await {
        Ok(g) => g,
        Err(f) if f.status == 404 => return Ok(vec![]),
        Err(f) => return Err(f),
    };
    match name {
        "wittyplay.game" => play_rows(c, &game).await,
        "wittyplay.gameHow" => how_rows(c, &game).await,
        "wittyplay.gameFacts" => fact_rows(c, &game).await,
        "wittyplay.gameLinks" => {
            let mut rows = super::keep::links(c, &game)?;
            // After "How it plays", whose rows are the cores' and the player's.
            let at = rows.iter().position(|r| r["id"] == "to-options").map_or(rows.len(), |n| n + 1);
            rows.splice(at..at, super::consoles::emulator_options(c, &game.console, game.id).await);
            Ok(rows)
        }
        _ => version_rows(c, &game).await,
    }
}

/// The heading over why a game can't play here.
fn blocked_title(check: &Value) -> &'static str {
    let no_build = check["noBuild"] == json!(true);
    match check["reason"].as_str().unwrap_or("") {
        "encrypted" => "This copy is encrypted",
        "core" if !no_build => "This game needs one small download first",
        "core" | "gpu" => "Not on this server",
        "bios" => "This game needs a BIOS file",
        "emulator" => "This game needs a standalone emulator",
        _ => "This console can’t play here yet",
    }
}

/// Why a game can't play here, with what an administrator can do about it. Everyone else is told who can.
fn blocked_row(c: &Ctx<'_>, game: &Game, check: &Value) -> Row {
    let reason = check["reason"].as_str().unwrap_or("");
    let mut words = check["message"].as_str().unwrap_or("").to_string();
    let store =
        nav(format!("/page/wittyplay-store-console?item={}&name={}", game.console, enc(check["consoleName"].as_str().unwrap_or(""))));
    let fixable = matches!(reason, "core" | "bios" | "emulator") && check["noBuild"] != json!(true);
    let mut it = item("blocked", "view", blocked_title(check)).icon(if fixable { "download" } else { "warning" });
    if fixable && c.who.admin {
        let mut buttons = vec![];
        if let (Some(id), Some(name)) = (check["alternative"]["id"].as_str(), check["alternative"]["name"].as_str()) {
            let install = cmd("wittyplay:core.install", id);
            buttons.push(button("install", format!("Install {name}"), "a", install.clone()));
            it = it.action(install);
        } else {
            it = it.action(store.clone());
        }
        buttons.push(button("setup", "Set up this console", "y", store));
        it = it.actions(buttons);
    } else if fixable {
        // First, as a list shows only the start of a long text.
        words = format!("An administrator can set it up. {}", words.trim_start());
    }
    it.sub(words.trim()).done()
}

fn enc(s: &str) -> String {
    super::online::query_escape(s)
}

/// What the page's buttons are: the state the game is in, then how to play it.
async fn play_rows(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let check = check_game(c.app, c.host, game).await;
    let ready = check["ready"] == json!(true);
    let saves = saves_of(c, game.id);
    let left = auto_save(&saves);
    let emulator = check["emulator"]["id"].as_str().zip(check["emulator"]["name"].as_str());
    let mut out = vec![];
    let archive = if ready && emulator.is_none() { unpacking(c.app, c.host, game).await } else { None };
    // A game not ready yet is got ready by the command, which goes on to the game once it is.
    let start = |resume: bool, safe: bool| {
        if archive.is_some() {
            return cmd_with("wittyplay:game.play", game.id.to_string(), json!({"resume": resume, "safe": safe}));
        }
        nav(start_route(game.id, resume, safe))
    };
    if !ready {
        out.push(blocked_row(c, game, &check));
        out.extend(needed_files(&check));
    } else if let Some((id, name)) = emulator {
        let to = nav(format!("/game/{}?emulator={}", game.id, enc(id)));
        out.push(
            item("play", "view", format!("Play with {name}")).icon("play").sub("In its own emulator, on this server.").action(to).done(),
        );
    } else {
        if let Some(st) = archive.as_ref().filter(|s| !matches!(s.state.as_str(), "" | "ready")) {
            let resume = left.is_some() && opening(c.app, c.who.id, &game.console, game.id) != Opening::Fresh;
            out.push(getting_ready(st, start(resume, false)));
        }
        // "When a game is opened": from the beginning leaves where the person left off one press further.
        let fresh = left.is_some() && opening(c.app, c.who.id, &game.console, game.id) == Opening::Fresh;
        let resume = left.is_some() && !fresh;
        let mut play = item("play", "view", if resume { "Resume" } else { "Play" }).icon("play").action(start(resume, false));
        if left.is_some() {
            let other = if fresh {
                button("resume", "Resume", "x", start(true, false))
            } else {
                button("restart", "Start over", "x", start(false, false))
            };
            play = play.actions(vec![other]);
        }
        out.push(play.done());
        // The place the game keeps by itself: its picture, when, and how long it has been played.
        if let Some(s) = left {
            let played = played_for(game_meta(c.app, c.who.id, game.id)?.seconds);
            let said: Vec<String> = [saved_words(s.updated_at), played].into_iter().filter(|w| !w.is_empty()).collect();
            let mut it = item("left", "view", "Where you left off").icon("history").sub(said.join(" · ")).action(start(true, false));
            if s.has_thumb {
                it = it.image("backdrop", save_thumb(game.id, s.slot));
            }
            out.push(it.done());
        }
        out.push(
            item("defaults", "view", "Start with default settings")
                .icon("shield")
                .sub("Your settings, cheats and patches for this game stay off this once.")
                .action(start(resume, true))
                .done(),
        );
    }
    let favourite = game_meta(c.app, c.who.id, game.id)?.favourite;
    out.push(
        item("favourite", "view", "Favorite")
            .icon("star")
            .sub("Favorites have a row of their own in the library.")
            .control(switch("", favourite))
            .action(cmd_with("wittyplay:game.favourite", game.id.to_string(), json!({"on": !favourite})))
            .done(),
    );
    Ok(out)
}

/// The files a console's games need that are missing, and those already here, with the folder they go in.
fn needed_files(check: &Value) -> Vec<Row> {
    if check["reason"] != "bios" {
        return vec![];
    }
    let shown = |b: &&Value| b["required"] == json!(true) || b["found"] == json!(true);
    let files: Vec<&Value> = check["bios"].as_array().into_iter().flatten().filter(shown).collect();
    if files.is_empty() {
        return vec![];
    }
    let folder = check["biosFolder"].as_str().unwrap_or("BIOS");
    let console = check["consoleName"].as_str().unwrap_or("console");
    let words = format!("From a console you own. Put each in a folder named {folder} inside your {console} games folder.");
    let mut out = vec![item("files", "view", "Files it needs").icon("disc").sub(words).done()];
    for b in files {
        let file = b["file"].as_str().unwrap_or("");
        let found = if b["found"] == json!(true) { "Found" } else { "Needed" };
        out.push(item(format!("bios-{file}"), "view", file).sub(b["for"].as_str().unwrap_or("")).trailing(found).done());
    }
    out
}

/// A time played as people say it: "2 h 5 min played". Nothing under a minute.
fn played_for(seconds: i64) -> String {
    if seconds <= 60 {
        return String::new();
    }
    let (hours, minutes) = (seconds / 3600, (seconds % 3600) / 60);
    if hours > 0 { format!("{hours} h {minutes} min played") } else { format!("{minutes} min played") }
}

/// The route a game starts by.
pub fn start_route(id: i64, resume: bool, safe: bool) -> String {
    match (safe, resume) {
        (false, _) => play_route(id, resume),
        (true, false) => format!("/game/{id}?safe=1"),
        (true, true) => format!("/game/{id}?safe=1&resume=1"),
    }
}

/// A size as people say it: "340 MB", "1.2 GB".
fn bytes_words(n: i64) -> String {
    if n >= 1 << 30 { format!("{:.1} GB", n as f64 / (1u64 << 30) as f64) } else { format!("{} MB", (n >> 20).max(1)) }
}

/// After how many seconds the page is asked for again while a game is being got ready.
pub const READY_AGAIN: i64 = 2;

/// Whether a game is being got ready now: its row is there, and says how far it is rather than why it stopped.
pub fn still_getting_ready(rows: &[Row]) -> bool {
    rows.iter().any(|r| r.get("id") == Some(&json!("ready")) && r.contains_key("actions"))
}

/// How far getting a game ready has got, or why it stopped.
fn getting_ready(st: &wittyplay_archive::Status, again: Value) -> Row {
    if st.state == "failed" {
        return item("ready", "view", "This game couldn’t be got ready").icon("warning").sub(&st.error).done();
    }
    let mut it = item("ready", "view", "Getting this game ready").icon("clock");
    let copying = st.state == "reading" && st.total > 0;
    if st.state == "waiting" && st.total > 0 {
        it = it.sub("Waiting for another game to be got ready.");
    } else if st.total > 0 {
        let part = (st.done as f64 / st.total as f64).clamp(0.0, 1.0);
        it = it
            .sub(format!("{}: {} of {}", if copying { "Copying" } else { "Unpacking" }, bytes_words(st.done), bytes_words(st.total)))
            .trailing(format!("{}%", (part * 100.0) as i64))
            .set("progress", json!(part));
    } else {
        it = it.sub(if st.state == "waiting" { "Waiting for another game to unpack." } else { "Reading its archive." });
    }
    it.actions(vec![button("when", "Play when it’s ready", "a", again)]).done()
}

/// How it is played: its console and era, what runs it, what to hold and how many can.
async fn how_rows(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let Some(console) = wittyplay_core::consoles::by_id(&game.console) else { return Ok(vec![]) };
    let check = check_game(c.app, c.host, game).await;
    let ready = check["ready"] == json!(true);
    let mut out = vec![];
    let name = crate::consoles::shown_console(c.app, console.clone()).name;
    let era = era_label(crate::consoles::era_and_ports(&game.console).0).map(|(badge, _)| badge);
    let line: Vec<&str> = std::iter::once(name.as_str()).chain(era).collect();
    out.push(item("console", "view", line.join(" · ")).icon("game").done());
    if ready {
        let emulator = check["emulator"]["name"].as_str();
        let words = match emulator {
            Some(name) => format!("In {name}, on your server. The picture and sound are sent to this device."),
            None => "The game runs there, and its picture and sound are sent to this device.".into(),
        };
        out.push(item("runs", "view", "Runs on your server").icon("play").sub(words).done());
        if let Some(core) = check["core"]["name"].as_str() {
            let license = check["core"]["license"].as_str().filter(|l| !l.is_empty()).unwrap_or("not known");
            let words = format!("The core that plays it, on the server. License: {license}.");
            out.push(item("core", "view", core).icon("info").sub(words).done());
        }
        let core = check["core"]["id"].as_str().unwrap_or("");
        let said = crate::weak::speed(c.app, &console, core, check["software"] == json!(true));
        out.push(item("speed", "view", said.title).icon("info").sub(&said.text).done());
        if check["software"] == json!(true) {
            let words = check["notice"].as_str().unwrap_or("");
            out.push(item("draws", "view", "Drawn by the server’s processor").icon("info").sub(words).done());
        } else if check["needsGpu"] == json!(true) {
            out.push(item("draws", "view", "Uses the server’s graphics card").icon("info").done());
        }
    }
    let buttons: Vec<String> = wittyplay_core::controls::controls(&game.console).into_iter().map(|b| b.label).collect();
    let words = format!("{}. A game controller works best; on a touch screen the buttons appear over the game.", buttons.join(", "));
    out.push(item("controls", "view", "Controls").icon("devices").sub(words).done());
    let players = c.app.game_details_of(game.id)?.players;
    if players >= 2 {
        let title = if players == 2 { "Made for two".to_string() } else { format!("Made for up to {players} players") };
        out.push(item("players", "view", title).icon("users").sub("Play it, then open your room or invite a friend.").done());
    }
    Ok(out)
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A release date in words: `1993-03-14` is "14 March 1993", `1993-03` "March 1993", `1993` "1993".
fn released_words(d: &str) -> String {
    let mut p = d.split('-');
    let year = p.next().unwrap_or("");
    let month = p.next().and_then(|m| m.parse::<usize>().ok()).and_then(|m| MONTHS.get(m.wrapping_sub(1)));
    match (month, p.next().and_then(|n| n.parse::<u32>().ok())) {
        (Some(m), Some(day)) => format!("{day} {m} {year}"),
        (Some(m), None) => format!("{m} {year}"),
        _ => year.to_string(),
    }
}

/// What is known of a game, a row for each thing.
async fn fact_rows(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let d = c.app.game_details_of(game.id)?;
    let it = shape(&visible_item(c.host, game.id).await?);
    let genres: Vec<&str> = it["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let first = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { a.to_string() };
    let players = match d.players {
        0 => String::new(),
        1 => "1 player".into(),
        n => format!("1 to {n} players"),
    };
    let console = wittyplay_core::consoles::by_id(&game.console).map(|k| crate::consoles::shown_console(c.app, k).name).unwrap_or_default();
    // a date says the year; the year alone stands in for one
    let year = if d.released.is_empty() {
        it["year"].as_i64().filter(|y| *y > 0).map(|y| y.to_string()).unwrap_or_default()
    } else {
        String::new()
    };
    let facts = [
        ("released", "Released", released_words(&d.released)),
        ("year", "Year", year),
        ("developer", "Developer", first(&d.developer, it["studio"].as_str().unwrap_or(""))),
        ("publisher", "Publisher", d.publisher.clone()),
        ("players", "Players", players),
        ("series", "Series", d.franchise.clone()),
        ("genres", "Genres", genres.join(", ")),
        ("console", "Console", console),
    ];
    let mut out: Vec<Row> =
        facts.into_iter().filter(|(_, _, v)| !v.is_empty()).map(|(id, label, v)| item(id, "view", label).sub(v).done()).collect();
    if d.status == crate::details::PENDING {
        out.push(item("pending", "view", "Still being looked up").icon("search").sub("More shows here once it is found.").done());
    }
    // Who to thank for what is known of it, a line each.
    for (n, credit) in d.credits.iter().enumerate() {
        let first = if credit.text.is_empty() { &credit.name } else { &credit.text };
        let parts: Vec<&str> = [first, &credit.site, &credit.license].into_iter().map(String::as_str).filter(|w| !w.is_empty()).collect();
        if !parts.is_empty() {
            out.push(item(format!("credit-{n}"), "view", "Credit").sub(parts.join(" · ")).done());
        }
    }
    Ok(out)
}

/// A game's other versions, and the files inside its archive. The one on this page is marked; another version opens its
/// own page; an administrator chooses which file of an archive is played.
async fn version_rows(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let (_, v) = do_versions(c.app, c.host, game.id).await?;
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let (versions, inside) = (list("versions"), list("inside"));
    let marked = |it: Item, on: bool, word: &str| if on { it.badge(word) } else { it };
    let mut out = vec![];
    if versions.len() > 1 {
        for g in &versions {
            let id = g["id"].as_i64().unwrap_or(0);
            let label = g["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("The usual version");
            let here = g["current"] == json!(true);
            let mut it = marked(item(format!("version-{id}"), "view", label).icon("game"), here, "This one");
            if !here {
                it = it.action(nav(format!("/item/{id}")));
            }
            out.push(it.done());
        }
    }
    if inside.len() > 1 {
        for e in &inside {
            let entry = e["entry"].as_str().unwrap_or("");
            let here = e["current"] == json!(true);
            let label = e["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(entry);
            let mut it = marked(item(format!("file-{entry}"), "view", label).icon("disc"), here, "Plays");
            if e["altered"] == json!(true) {
                it = it.sub("Changed from the original");
            }
            if !here && c.who.admin {
                it = it.action(cmd_with("wittyplay:game.version", game.id.to_string(), json!({"entry": entry})));
            }
            out.push(it.done());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_date_is_said_as_far_as_it_is_known() {
        assert_eq!(["1993-03-14", "1993-03", "1993", ""].map(released_words), ["14 March 1993", "March 1993", "1993", ""]);
    }

    #[test]
    fn getting_ready_says_how_far_it_has_got() {
        let st =
            |state: &str, done, total, error: &str| wittyplay_archive::Status { state: state.into(), done, total, error: error.into() };
        let half = getting_ready(&st("unpacking", 50, 200, ""), json!({}));
        assert_eq!((half["progress"].clone(), half["trailing"].clone()), (json!(0.25), json!("25%")));
        assert_eq!(getting_ready(&st("waiting", 0, 0, ""), json!({}))["subtitle"], json!("Waiting for another game to unpack."));
        assert!(still_getting_ready(&[half]));
        let failed = getting_ready(&st("failed", 0, 0, "It is damaged."), json!({}));
        assert_eq!(failed["subtitle"], json!("It is damaged."));
        assert!(!still_getting_ready(&[failed]), "the page isn't asked for again once it stopped");
    }

    #[test]
    fn missing_console_files_are_listed_with_their_folder() {
        let check = json!({"reason": "bios", "biosFolder": "BIOS", "consoleName": "Made Up", "bios": [
            {"file": "boot.bin", "for": "Starting it", "required": true, "found": false},
            {"file": "extra.bin", "required": false, "found": false}]});
        let rows = needed_files(&check);
        assert_eq!(rows.iter().map(|r| r["title"].clone()).collect::<Vec<_>>(), [json!("Files it needs"), json!("boot.bin")]);
        assert_eq!(rows[1]["trailing"], json!("Needed"));
        assert!(needed_files(&json!({"reason": "core"})).is_empty());
        assert_eq!([30, 300, 7500].map(played_for), ["", "5 min played", "2 h 5 min played"]);
    }

    #[test]
    fn a_blocked_game_has_a_heading_for_every_reason() {
        for (reason, no_build, want) in [
            ("core", false, "This game needs one small download first"),
            ("core", true, "Not on this server"),
            ("gpu", false, "Not on this server"),
            ("bios", false, "This game needs a BIOS file"),
            ("encrypted", false, "This copy is encrypted"),
            ("emulator", false, "This game needs a standalone emulator"),
            ("unavailable", false, "This console can’t play here yet"),
        ] {
            assert_eq!(blocked_title(&json!({"reason": reason, "noBuild": no_build})), want);
        }
    }
}
