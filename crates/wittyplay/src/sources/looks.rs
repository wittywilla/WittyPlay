// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How games are pictured, for administrators alone (`wittyplay.looks`): for one game (`item`), for a console's games
//! (`console`), or with neither for every game, with the consoles to go to. Each row says what applies at that level.

use super::keep::download;
use super::{Ctx, Row, cmd_with, item};
use crate::api::library::pictures::{PICTURE_BY_ADMIN, game_picture_from, server_pictures};
use crate::consoles::console_known;
use crate::gameitem::visible_game;
use crate::web::Fail;
use serde_json::{Value, json};
use wittyplay_file::{CASE_STYLES, Look, MAX_SIZE};

/// What a case style is called: what it is, its colour, and whether it stands at an angle.
pub fn case_name(id: &str) -> String {
    let (id, angled) = match id.strip_suffix("-angled") {
        Some(rest) => (rest, true),
        None => (id, false),
    };
    let colours = ["gold", "dark", "clear", "wood", "red", "blue", "green", "white"];
    let (kind, colour) = match id.rsplit_once('-') {
        Some((kind, colour)) if colours.contains(&colour) => (kind, colour),
        _ => (id, ""),
    };
    let name = match kind {
        "cart-nes" => "8-bit cartridge",
        "cart-atari" => "Early cartridge",
        "cart-super" => "16-bit cartridge",
        "cart-64" => "64-bit cartridge",
        "cart-mega" => "Black 16-bit cartridge",
        "cart-pocket" => "Handheld cartridge",
        "cart-advance" => "Small handheld cartridge",
        "card-slim" => "Slim game card",
        "card-hu" => "Thin game card",
        "box-cart" => "Cartridge box",
        "box-cart-wide" => "Wide cartridge box",
        "box-small" => "Small box",
        "box-big" => "Big box",
        "box-tall" => "Tall box",
        "box-flip" => "Flip-top box",
        "case-clamshell" => "Clamshell case",
        "case-card" => "Game card case",
        "case-jewel" => "Jewel case",
        "case-keep" => "Tall disc case",
        "case-blu" => "High-definition disc case",
        "case-mini" => "Small disc case",
        "case-umd" => "Handheld disc case",
        "case-tape" => "Cassette case",
        "disc-bare" => "Disc",
        "disc-gd" => "High-density disc",
        "disc-mini" => "Small disc",
        "disc-bd" => "High-definition disc",
        "disc-sleeve" => "Disc in a sleeve",
        "disc-sleeve-gd" => "High-density disc in a sleeve",
        "umd-bare" => "Handheld disc",
        "disk-floppy" => "3.5-inch floppy disk",
        "disk-525" => "5.25-inch floppy disk",
        "tape-cassette" => "Cassette",
        "arcade-marquee" => "Arcade marquee",
        "arcade-cabinet" => "Arcade cabinet",
        "arcade-pcb" => "Arcade board",
        "digital-tile" => "Flat tile",
        "digital-poster" => "Flat poster",
        "digital-banner" => "Flat banner",
        "digital-window" => "Window",
        "generic-box" => "Plain box",
        other => other,
    };
    let mut out = name.to_string();
    if !colour.is_empty() {
        out = format!("{out}, {colour}");
    }
    if angled {
        out.push_str(", at an angle");
    }
    out
}

fn select(value: &str, usual: &str, options: impl IntoIterator<Item = (String, String)>) -> Value {
    let mut all = vec![json!({"value": "", "label": usual})];
    all.extend(options.into_iter().map(|(v, l)| json!({"value": v, "label": l})));
    json!({"type": "select", "value": value, "options": all})
}

/// The rows of one level's look.
fn look_rows(look: &Look, about: &str, level: &str) -> Vec<Row> {
    let usual = if level == "all" { "WittyPlay’s usual" } else { "As the level above" };
    let pairs = |p: &[(&str, &str)]| p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
    let row = |key: &str, title: &str, words: &str, icon: &str, control: Value| {
        item(format!("look-{key}"), "view", title)
            .icon(icon)
            .sub(words)
            .control(control)
            .action(cmd_with("wittyplay:look.set", about, json!({"level": level, "key": key})))
            .done()
    };
    let picture = select(
        &look.picture,
        usual,
        pairs(&[("fitted", "Box art, whole"), ("filled", "Box art, filling the tile"), ("case", "In a cartridge or case")]),
    );
    let case = select(&look.case, usual, CASE_STYLES.iter().map(|s| (s.to_string(), case_name(s))));
    let label = select(&look.label, usual, pairs(&[("boxart", "Box art"), ("logo", "The game’s logo"), ("title", "The title in type")]));
    vec![
        row("picture", "Picture", "How a game stands on a shelf.", "photo", picture),
        row("case", "Cartridge or case", "Which one, when games are drawn in one.", "disc", case),
        row("label", "Label", "What goes on the cartridge’s or case’s label.", "list", label),
    ]
}

/// Answers the source.
pub async fn rows(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let (game, console) = (c.ask.int("item"), c.ask.str("console"));
    if game > 0 {
        let g = match visible_game(c.host, game).await {
            Ok(g) => g,
            Err(f) if f.status == 404 => return Ok(vec![]),
            Err(f) => return Err(f),
        };
        let look = game_picture_from(c.app, g.id, PICTURE_BY_ADMIN)?;
        return Ok(look_rows(&look, &g.id.to_string(), "game"));
    }
    let doc = server_pictures(c.app);
    if !console.is_empty() {
        if !console_known(&console) {
            return Ok(vec![]);
        }
        let look = doc.consoles.get(&console).cloned().unwrap_or_default();
        return Ok(look_rows(&look, &console, "console"));
    }
    if !c.ask.str("item").is_empty() {
        return Ok(vec![]);
    }
    let mut out = look_rows(&doc.default.clone().unwrap_or_default(), "all", "all");
    let upload = json!({"type": "upload", "op": "wittyplay:look.import", "item": "all",
        "params": {"name": "wittyplay", "maxMb": MAX_SIZE >> 20, "accept": [".wittyplay"]}});
    out.push(
        item("export", "view", "Download every choice, to share")
            .icon("download")
            .action(download("/games/pictures/file", "server-game-pictures.wittyplay"))
            .done(),
    );
    out.push(item("import", "view", "Bring in a .wittyplay of looks").icon("plus").action(upload).done());
    for k in wittyplay_core::consoles::all().iter().filter(|k| !k.hidden) {
        let changed = if doc.consoles.contains_key(&k.id) { "Changed" } else { "" };
        out.push(
            item(format!("console-{}", k.id), "view", &k.name)
                .icon("game")
                .trailing(changed)
                .route(format!("/page/wittyplay-looks?of={}", k.id))
                .done(),
        );
    }
    Ok(out)
}
