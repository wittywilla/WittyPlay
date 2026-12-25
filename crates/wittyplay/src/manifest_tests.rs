// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module declares (witty.json, screens.json, settings.json, api.json and native.json),
//! ability by ability: the server does these from the declaration alone, so the declaration is what
//! there is to test. `witty check --strict` says the files are well formed; this says they still
//! offer each thing.

use serde_json::{Value, json};

struct Docs {
    witty: Value,
    screens: Value,
    settings: Value,
    api: Value,
    native: Value,
}

fn docs() -> Docs {
    let read = |name: &str, text: &str| serde_json::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
    Docs {
        witty: read("witty.json", include_str!("../../../witty.json")),
        screens: read("screens.json", include_str!("../../../screens.json")),
        settings: read("settings.json", include_str!("../../../settings.json")),
        api: read("api.json", include_str!("../../../api.json")),
        native: read("native.json", include_str!("../../../native.json")),
    }
}

/// The member of a list with this `id` (or, for a permission, this `capability`).
fn one<'a>(list: &'a Value, id: &str) -> &'a Value {
    let found = list.as_array().into_iter().flatten().find(|v| v["id"] == id || v["capability"] == id);
    found.unwrap_or(&Value::Null)
}

fn strings(list: &Value) -> Vec<&str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn page<'a>(d: &'a Docs, id: &str) -> &'a Value {
    one(&d.screens["pages"], id)
}

/// The settings drawn on a settings page: their names and their scope (the server's unless said).
fn on_page<'a>(d: &'a Docs, id: &str) -> Vec<(&'a str, &'a str)> {
    let first = d.witty["settingsPages"][0]["id"].as_str().unwrap_or_default();
    d.settings["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, s)| s["x-witty-page"].as_str().unwrap_or(first) == id)
        .map(|(k, s)| (k.as_str(), s["x-witty-scope"].as_str().unwrap_or("server")))
        .collect()
}

type Ability = (&'static str, &'static str, fn(&Docs) -> Value, Value);

/// Each row of the parity list that a declaration answers: what it is, what the files say and what
/// they must say.
fn abilities() -> Vec<Ability> {
    vec![
        (
            "PLAY-250",
            "Games is in the navigation, placed for each kind of device, and opens the first page of the games",
            |d| {
                let n = one(&d.screens["navigation"], "wittyplay-games");
                json!([n["label"], n["type"], n["page"], n["placement"], page(d, "wittyplay-couch")["id"]])
            },
            json!([
                "Games",
                "page",
                "wittyplay-couch",
                {"desktop": "more", "headset": "more", "phone": "primary", "tablet": "primary", "web": "more"},
                "wittyplay-couch"
            ]),
        ),
        (
            "PLAY-254",
            "the Games settings say where consoles are set up, and that page is in the menu",
            |d| {
                let note = &one(&d.witty["settingsPages"], "gaming")["notes"][0];
                let menu = one(&d.witty["extends"]["menus"], "gaming");
                json!([note["label"], note["text"].as_str().is_some_and(|t| t.contains("Games & emulators")), menu["run"], menu["admin"]])
            },
            json!(["Setting up consoles", true, {"page": "wittyplay-store"}, true]),
        ),
        (
            "PLAY-255",
            "the player may take the whole screen, and the views are those a page or a menu opens",
            |d| {
                let views: Vec<&String> = d.witty["views"].as_object().unwrap().keys().collect();
                json!([strings(&d.witty["views"]["player"]["features"]).contains(&"fullscreen"), views])
            },
            json!([true, ["world", "player", "mapping", "custom-cores", "metadata"]]),
        ),
        (
            "PLAY-259",
            "a game's page is drawn in the world of games, without the server's bars",
            |d| {
                let p = page(d, "wittyplay-game");
                json!([p["kind"], p["match"], p["world"], one(&p["sections"], "play")["source"]["type"]])
            },
            json!(["detail", {"mediaKind": "game"}, "games", "wittyplay.game"]),
        ),
        (
            "PLAY-261",
            "a games library is offered whole on a television",
            |d| {
                let p = page(d, "wittyplay-library");
                json!([p["kind"], p["match"], p["tv"]])
            },
            json!(["library", {"libraryKind": "games"}, "full"]),
        ),
        ("PLAY-262", "a game's page is offered whole on a television", |d| page(d, "wittyplay-game")["tv"].clone(), json!("full")),
        (
            "PLAY-264",
            "a settings page for games and emulators, after channels, found by these words, the server's settings only",
            |d| {
                let p = one(&d.witty["settingsPages"], "gaming");
                let on = on_page(d, "gaming");
                json!([p["title"], p["after"], p["keywords"], on.len() > 15, on.iter().all(|(_, scope)| *scope == "server")])
            },
            json!([
                "Games & emulators",
                "channels",
                ["cores", "BIOS", "region order", "custom cores", "game streaming", "firmware", "emulators", "standalone emulators"],
                true,
                true
            ]),
        ),
        (
            "PLAY-265",
            "a settings page for game details, after metadata, found by these words, the server's settings only",
            |d| {
                let p = one(&d.witty["settingsPages"], "game-metadata");
                let on = on_page(d, "game-metadata");
                json!([p["title"], p["after"], p["keywords"], !on.is_empty(), on.iter().all(|(_, scope)| *scope == "server")])
            },
            json!([
                "Game metadata",
                "metadata",
                ["game details", "game keys", "box art", "age ratings", "achievements", "scores"],
                true,
                true
            ]),
        ),
        (
            "PLAY-266",
            "a settings page of each person's own game settings, after appearance",
            |d| {
                let p = one(&d.witty["settingsPages"], "games");
                let on = on_page(d, "games");
                let menu = one(&d.witty["extends"]["menus"], "games");
                json!([p["title"], p["after"], !on.is_empty(), on.iter().all(|(_, s)| *s == "person"), menu["menu"], menu["admin"]])
            },
            json!(["My game settings", "appearance", true, true, "account", null]),
        ),
        (
            "PLAY-267",
            "a first-run step for games, version 2, which can be left for later, on a page of its own",
            |d| {
                let s = one(&d.witty["extends"]["setup"], "games");
                let at = s["run"]["page"].as_str().unwrap_or_default();
                json!([s["label"], s["version"], s["later"], at, page(d, at)["id"], d.api["paths"]["/setup/games"].is_object()])
            },
            json!(["Games", 2, "Settings, Game metadata", "wittyplay-setup", "wittyplay-setup", true]),
        ),
        (
            "PLAY-268",
            "a games library opens on WittyPlay's page in place of the server's own",
            |d| {
                let p = page(d, "wittyplay-library");
                let kind = one(&d.witty["declares"]["libraryKinds"], "games");
                json!([kind["label"], p["match"]["libraryKind"], p["scope"], one(&p["sections"], "views")["component"]])
            },
            json!(["Games", "games", "wittyplay", "Tabs"]),
        ),
        (
            "PLAY-269",
            "a game has a card with its picture, a page of its own and a player",
            |d| {
                json!([
                    d.screens["cardStyles"]["games"],
                    d.witty["extends"]["scan"]["describe"],
                    page(d, "wittyplay-game")["match"]["mediaKind"],
                    d.witty["extends"]["players"],
                    one(&d.witty["declares"]["mediaKinds"], "game")["label"],
                ])
            },
            json!(["case", true, "game", [{"mediaKinds": ["game"], "view": "player"}], "Game"]),
        ),
        (
            "PLAY-270",
            "games libraries are reached through the Games entry, with none of their own",
            |d| one(&d.screens["navigation"], "wittyplay-games")["folds"].clone(),
            json!(["games"]),
        ),
        (
            "PLAY-282",
            "the module keeps data of its own, and a backup takes the saves",
            |d| {
                let data = one(&d.witty["permissions"], "data");
                json!([!data.is_null(), d.witty["data"]["format"], d.witty["data"]["backup"], d.witty["data"]["personal"]])
            },
            json!([true, 1, "saves", true]),
        ),
        ("PLAY-283", "uninstalling asks whether to keep the module's data", |d| d.witty["data"]["uninstall"].clone(), json!("ask")),
        (
            "PLAY-284",
            "every game details source's key is one of the server's secrets, and Wikidata can be turned off",
            |d| {
                let p = &d.settings["properties"];
                let keys = [
                    "igdbClientId",
                    "igdbClientSecret",
                    "rawgKey",
                    "tgdbKey",
                    "ssUser",
                    "ssPassword",
                    "ssDevId",
                    "ssDevPassword",
                    "retroAchievementsKey",
                ];
                let open: Vec<&str> =
                    keys.into_iter().filter(|k| p[k]["x-witty-secret"] != true || p[k]["x-witty-scope"] == "person").collect();
                json!([open, p["wikidata"]["type"], one(&d.witty["permissions"], "secrets").is_null()])
            },
            json!([[], "boolean", false]),
        ),
        (
            "PLAY-289",
            "a new controller profile's body is 32 KB at most",
            |d| d.api["paths"]["/game-profiles"]["post"]["x-witty-max-body"].clone(),
            json!(32 << 10),
        ),
        (
            "PLAY-341",
            "the list of an administrator's own programs is theirs alone, 256 KB at most",
            |d| {
                let r = &d.api["paths"]["/docker/own"]["put"];
                json!([r["x-witty-auth"], r["x-witty-max-body"]])
            },
            json!(["admin", 256 << 10]),
        ),
        (
            "PLAY-596",
            "it runs as its own program with these permissions, starting FFmpeg and the game runner, with cores from a list by hash",
            |d| {
                let w = &d.witty;
                let has = |c: &str| !one(&w["permissions"], c).is_null();
                let programs = strings(&one(&w["permissions"], "programs")["programs"]);
                let cores = d.native.as_array().into_iter().flatten().filter(|b| b["kind"] == "library");
                let by_hash = cores.clone().count() > 10 && cores.into_iter().all(|b| b["sha256"].as_str().is_some_and(|s| s.len() == 64));
                json!([
                    w["build"]["main"],
                    w["processes"]["main"]["run"],
                    w["server"],
                    [has("network"), has("programs"), has("devices"), has("data"), has("native.run")],
                    programs.contains(&"tool:ffmpeg") && w["rooms"]["runner"]["program"]["package"] == "wittyplay-game-runner",
                    w["native"],
                    by_hash,
                    page(d, "wittyplay-emulators")["id"],
                ])
            },
            json!([
                {"kind": "rust", "main": "wittyplay"},
                "on-demand",
                ">=0.10.0-alpha <0.11.0",
                [true, true, true, true, true],
                true,
                "native.json",
                true,
                "wittyplay-emulators"
            ]),
        ),
    ]
}

#[test]
fn every_rows_ability_is_declared() {
    let docs = docs();
    let wrong: Vec<String> = abilities()
        .into_iter()
        .filter_map(|(row, what, says, want)| {
            let got = says(&docs);
            (got != want).then(|| format!("{row}: {what}\n  declared: {got}\n  wanted:   {want}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every kind of file a console plays, every archive, the sheets that describe a disc and what is read
/// beside a game are named to the server: a scan is sent only these.
#[test]
fn every_kind_of_game_file_is_sent_to_a_scan() {
    let d = docs();
    let listed: std::collections::BTreeSet<&str> = strings(&d.witty["extends"]["scan"]["extensions"]).into_iter().collect();
    let mut wanted: std::collections::BTreeSet<String> = wittyplay_core::consoles::CONSOLES
        .iter()
        .filter(|c| !c.hidden)
        .flat_map(|c| c.extensions.iter().chain(&c.shared).cloned())
        .collect();
    let archives = [".7z", ".001", ".zip", ".rar", ".tar", ".gz", ".tgz", ".bz2", ".tbz2", ".tbz", ".xz", ".txz", ".zst", ".tzst"];
    let sheets = [".cue", ".gdi", ".m3u", ".ccd", ".toc"];
    // What is read beside a game, and BIOS files.
    let beside = [".nfo", ".xml", ".wittyplay", ".png", ".jpg", ".jpeg", ".webp", ".sub", ".sbi", ".rom", ".dat"];
    wanted.extend(archives.iter().chain(&sheets).chain(&beside).map(|s| (*s).to_string()));
    // The later parts of a split 7-Zip archive.
    wanted.extend((2..100).map(|n| format!(".{n:03}")));
    let missing: Vec<&String> = wanted.iter().filter(|x| !listed.contains(x.as_str())).collect();
    assert!(missing.is_empty(), "witty.json's extends.scan.extensions lacks {}", json!(missing));
}

/// A module's page inside the app has no bar of its own: nothing of it is drawn at the window's edges.
#[test]
fn no_page_draws_a_bar_of_its_own() {
    for p in docs().screens["pages"].as_array().unwrap() {
        let variants = p["variants"].as_array().into_iter().flatten();
        assert!(std::iter::once(p).chain(variants).all(|v| v.get("regions").is_none()), "{}", p["id"]);
    }
}

/// The server passes on only declared routes: the headset's racks ask for these pictures.
#[test]
fn a_persons_own_pictures_of_a_game_are_declared_for_players() {
    let route = &docs().api["paths"]["/games/{id}/own-art/{role}"]["get"];
    assert_eq!((route["x-witty-auth"].as_str(), route["x-witty-item"].as_str()), (Some("user"), Some("id")));
}
