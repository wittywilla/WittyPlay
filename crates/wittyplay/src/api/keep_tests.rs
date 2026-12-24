// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person may bring in, change and delete from the pages, and what they may not: another person's things, a
//! game they may not open, what everyone starts with, and the server's BIOS files and libraries.

use super::*;
use crate::sources::{Ask, Ctx, Viewer, answer_for};
use crate::testhost::serve;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use witty::Problem;
use witty::host::{GetItemParams, HostApi, Item, ItemPage, Libraries, Library, ListItemsParams, Settings};
use witty::web::IntoResponse;

/// Game 7 is everyone's; game 12 is kept from person 4, a Kids profile.
#[derive(Clone)]
struct Server {
    who: Arc<AtomicI64>,
    library: &'static str,
}

fn game(id: i64) -> Item {
    Item {
        id: id.to_string(),
        library: "1".into(),
        kind: "game".into(),
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: format!("Game {id}"),
        fields: [("wittyplay.console".to_string(), json!("snes"))].into(),
        ..Default::default()
    }
}

impl HostApi for Server {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
        let hidden = id == "12" && self.who.load(Ordering::SeqCst) == 4;
        match id.as_str() {
            "7" | "12" if !hidden => Ok(game(id.parse().unwrap())),
            _ => Err(Problem::new(404, "WM404", "no such item", "")),
        }
    }
    async fn list_items(&self, (): (), _q: ListItemsParams) -> Result<ItemPage, Problem> {
        Ok(ItemPage { items: vec![game(7)], next: None })
    }
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() }] })
    }
    async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
        Ok(Settings { values: [(UPLOAD_LIBRARY_SETTING.to_string(), json!(self.library))].into(), ..Default::default() })
    }
    async fn read_upload(&self, (): (), _: witty::web::HeaderMap, id: String) -> Result<witty::web::Response, Problem> {
        match id.as_str() {
            "state" => Ok(([("content-type", "application/octet-stream")], "a plain state").into_response()),
            _ => Err(Problem::new(404, "WM4001", "no such upload", "")),
        }
    }
}

struct World {
    app: App,
    host: HostClient,
    who: Arc<AtomicI64>,
    _dirs: [tempfile::TempDir; 2],
}

async fn world(library: &'static str) -> World {
    let who = Arc::new(AtomicI64::new(2));
    let (sock, host) = serve(Server { who: who.clone(), library }).await;
    let dir = tempfile::tempdir().unwrap();
    World { app: crate::engine::coretest::test_app(dir.path()), host, who, _dirs: [dir, sock] }
}

fn person(id: i64, admin: bool, profile: &str) -> Who {
    Who { id, admin, profile: profile.into(), limited: profile == "kids", ..Default::default() }
}

impl World {
    async fn run(&self, who: &Who, name: &str, item: &str, params: Value) -> Result<Value, Fail> {
        self.who.store(who.id, Ordering::SeqCst);
        let r = CommandRequest {
            screen: "test".into(),
            item: Some(item.to_string()).filter(|i| !i.is_empty()),
            params: params.as_object().cloned().unwrap_or_default().into_iter().collect(),
            ..Default::default()
        };
        crate::api::commands::run(&self.app, &self.host, &self.host, who, name, &r).await.map(|a| json!(a))
    }
    async fn status(&self, who: &Who, name: &str, item: &str, params: Value) -> u16 {
        self.run(who, name, item, params).await.map_or_else(|f| f.status, |_| 200)
    }
    async fn rows(&self, who: &Who, name: &str, params: Value) -> Vec<Value> {
        self.who.store(who.id, Ordering::SeqCst);
        let v = Viewer { id: who.id, admin: who.admin, kind: who.profile.clone(), cannot: vec![], limited: who.limited, web: false };
        let ask = Ask { params: params.as_object().cloned().unwrap_or_default(), offset: 0, limit: 0 };
        let c = Ctx { app: &self.app, host: &self.host, module: &self.host, who: &v, ask: &ask };
        answer_for(&c, name).await.unwrap().items.into_iter().map(|r| json!(r)).collect()
    }
}

#[tokio::test]
async fn a_game_a_person_may_not_open_shows_nothing_and_takes_nothing() {
    let w = world("1").await;
    let kid = person(4, false, "kids");
    for name in ["gameLinks", "gameSaves", "achievements", "cheats", "patches", "gameNote", "playSettings", "coreOptions"] {
        let rows = w.rows(&kid, &format!("wittyplay.{name}"), json!({"item": "12", "group": "audio"})).await;
        assert!(rows.is_empty(), "{name}: {rows:?}");
    }
    for (name, params) in [
        ("state.upload", json!({"upload": "state"})),
        ("battery.upload", json!({"upload": "state"})),
        ("cheat.add", json!({"code": "ABCD"})),
        ("cheat.upload", json!({"upload": "state"})),
        ("patch.set", json!({"patch": "1", "value": true})),
        ("patch.remove", json!({"patch": "1"})),
        ("game.note", json!({"value": "x"})),
        ("setting.set", json!({"level": "game", "key": "audio.mute", "value": true})),
        ("setting.reset", json!({"level": "game"})),
        ("option.set", json!({"level": "game", "key": "k", "value": "v"})),
    ] {
        assert_eq!(w.status(&kid, name, "12", params).await, 404, "{name}");
    }
}

#[tokio::test]
async fn what_everyone_has_is_an_administrators_to_change() {
    let w = world("1").await;
    let (owner, alex) = (person(1, true, "adult"), person(2, false, "adult"));
    for who in [&alex, &person(4, false, "kids"), &person(6, false, "guest")] {
        for (name, item) in [("bios.upload", ""), ("game.upload", "snes")] {
            assert_eq!(w.status(who, name, item, json!({"upload": "state"})).await, 403, "{name}");
        }
        for name in ["game.edit", "game.picture", "game.console", "game.core", "game.split", "game.leaveOut"] {
            let p = json!({"key": "title", "kind": "poster", "picture": "x", "value": "snes"});
            assert_eq!(w.status(who, name, "7", p).await, 403, "{name}");
        }
        for name in ["wittyplay.gameEdit", "wittyplay.gamePictures"] {
            assert!(w.rows(who, name, json!({"item": "7"})).await.is_empty(), "{name}");
        }
        for (level, item) in [("server", "all"), ("serverConsole", "snes")] {
            let p = json!({"level": level, "key": "audio.mute", "value": true});
            assert_eq!(w.status(who, "setting.set", item, p).await, 403, "{level}");
            assert_eq!(w.status(who, "setting.reset", item, json!({"level": level})).await, 403, "{level}");
        }
        assert!(w.rows(who, "wittyplay.playSettings", json!({"group": "audio", "for": "server"})).await.is_empty());
    }
    let p = json!({"level": "server", "key": "audio.mute", "value": true});
    assert_eq!(w.status(&owner, "setting.set", "all", p).await, 200);
    let rows = w.rows(&alex, "wittyplay.playSettings", json!({"group": "audio"})).await;
    let mute = rows.iter().find(|r| r["id"] == "set-audio.mute").unwrap();
    assert_eq!((mute["control"]["value"].clone(), mute["subtitle"].clone()), (json!(true), json!("Set for everyone on this server.")));
}

#[tokio::test]
async fn a_level_that_isnt_one_changes_nothing() {
    let w = world("1").await;
    let alex = person(2, false, "adult");
    for level in ["", "everyone", "Server"] {
        assert_eq!(w.status(&alex, "setting.set", "7", json!({"level": level, "key": "audio.mute", "value": true})).await, 400, "{level}");
    }
    let wrong = json!({"level": "person", "key": "audio.volume", "value": "loud"});
    assert_eq!(w.status(&alex, "setting.set", "all", wrong).await, 400);
}

#[tokio::test]
async fn a_guest_brings_nothing_in() {
    let w = world("1").await;
    let guest = person(6, false, "guest");
    for name in ["state.upload", "battery.upload", "patch.upload", "bezel.upload"] {
        assert_eq!(w.status(&guest, name, "7", json!({"upload": "state"})).await, 403, "{name}");
    }
    assert!(!w.app.save_dir(6, 7).unwrap().join("state-1.state").exists());
}

#[tokio::test]
async fn a_save_is_brought_in_named_and_deleted_for_its_person_alone() {
    let w = world("1").await;
    let (alex, sam) = (person(2, false, "adult"), person(3, false, "adult"));
    for who in [&alex, &sam] {
        assert_eq!(w.status(who, "state.upload", "7", json!({"upload": "state"})).await, 200);
    }
    // The next goes in the next slot, over nothing.
    assert_eq!(w.status(&alex, "state.upload", "7", json!({"upload": "state"})).await, 200);
    assert_eq!(w.rows(&alex, "wittyplay.gameSaves", json!({"item": "7"})).await.len(), 2);
    assert_eq!(w.status(&alex, "state.rename", "7", json!({"slot": 1, "value": "Before the end"})).await, 200);
    let one = w.rows(&alex, "wittyplay.gameSaves", json!({"item": "7", "slot": "1"})).await;
    assert!(one.iter().any(|r| r["id"] == "name" && r["control"]["value"] == "Before the end"), "{one:?}");
    assert_eq!(w.status(&alex, "state.delete", "7", json!({"slot": 1})).await, 200);
    assert!(w.rows(&alex, "wittyplay.gameSaves", json!({"item": "7", "slot": "1"})).await.is_empty());
    assert_eq!(w.rows(&sam, "wittyplay.gameSaves", json!({"item": "7"})).await.len(), 1, "the other person's is there still");
    assert_eq!(w.status(&alex, "state.upload", "7", json!({"upload": "gone"})).await, 404);
}

#[tokio::test]
async fn a_cheat_is_changed_only_where_the_page_saw_it() {
    let w = world("1").await;
    let alex = person(2, false, "adult");
    for code in ["AAAA", "BBBB"] {
        assert_eq!(w.status(&alex, "cheat.add", "7", json!({"label": code, "code": code})).await, 200);
    }
    let bad = w.run(&alex, "cheat.add", "7", json!({"code": "<no>"})).await.unwrap();
    assert!(bad["errors"]["code"].is_string(), "{bad}");
    assert_eq!(w.status(&alex, "cheat.remove", "7", json!({"at": 0, "code": "BBBB"})).await, 409, "the list changed meanwhile");
    assert_eq!(w.status(&alex, "cheat.remove", "7", json!({"at": 0, "code": "AAAA"})).await, 200);
    let left = w.rows(&alex, "wittyplay.cheats", json!({"item": "7"})).await;
    assert_eq!(left.iter().map(|r| r["title"].clone()).collect::<Vec<_>>(), [json!("BBBB")]);
}

#[tokio::test]
async fn a_controller_profile_is_its_persons_alone() {
    let w = world("1").await;
    let (alex, sam) = (person(2, false, "adult"), person(3, false, "adult"));
    assert_eq!(w.status(&alex, "profile.new", "", json!({"name": "Mine", "kind": "gamepad", "console": "snes"})).await, 200);
    let rows = w.rows(&alex, "wittyplay.controllerProfiles", json!({})).await;
    let id = rows[0]["id"].as_str().unwrap().strip_prefix("profile-").unwrap().to_string();
    assert!(w.rows(&sam, "wittyplay.controllerProfiles", json!({})).await.is_empty());
    assert!(w.rows(&sam, "wittyplay.controllerProfiles", json!({"profile": id})).await.is_empty());
    assert!(w.rows(&sam, "wittyplay.profileButtons", json!({"profile": id})).await.is_empty());
    for (name, params) in [
        ("profile.use", json!({"value": false})),
        ("profile.copy", json!({})),
        ("profile.option", json!({"key": "name", "value": "Taken"})),
        ("profile.button", json!({"target": 0, "value": "b1"})),
        ("profile.remove", json!({})),
    ] {
        assert_eq!(w.status(&sam, name, &id, params).await, 404, "{name}");
    }
    assert_eq!(w.status(&alex, "profile.button", &id, json!({"target": 0, "value": "b1"})).await, 200);
    assert_eq!(w.status(&alex, "profile.button", &id, json!({"target": 0, "value": "b99"})).await, 400);
    let rows = w.rows(&alex, "wittyplay.profileButtons", json!({"profile": id})).await;
    assert_eq!(rows.iter().find(|r| r["id"] == "button-0").unwrap()["control"]["value"], "b1");
    assert_eq!(w.status(&alex, "profile.remove", &id, json!({})).await, 200);
}

#[tokio::test]
async fn a_game_goes_only_into_the_library_chosen_for_it() {
    let owner = person(1, true, "adult");
    for (library, item, status) in [("", "snes", 409), ("99", "snes", 409), ("1", "no-such-console", 404), ("1", "snes", 404)] {
        let w = world(library).await;
        assert_eq!(w.status(&owner, "game.upload", item, json!({"upload": "gone"})).await, status, "{library:?} {item}");
    }
}

#[test]
fn a_games_file_has_a_plain_name() {
    for (given, want) in [
        ("Star Tide (USA).sfc", Some("Star Tide (USA).sfc")),
        ("Tom & Pat's Day!.sfc", Some("Tom & Pat's Day!.sfc")),
        ("../../etc/x.sfc", Some("x.sfc")),
        (r"C:\games\y.sfc", Some("y.sfc")),
        ("a<b>:c.sfc", Some("abc.sfc")),
        ("..", None),
        ("", None),
        (".sfc", None),
        ("no end", None),
    ] {
        assert_eq!(library_file_name(given).as_deref(), want, "{given}");
    }
}

/// Every console a scan can tell apart has a folder that a scan reads as that console.
#[test]
fn an_uploaded_game_goes_where_a_scan_knows_its_console() {
    let mut without = BTreeMap::new();
    for c in wittyplay_core::consoles::all().iter().filter(|c| !c.hidden && !c.aliases.is_empty()) {
        let Some(ext) = c.extensions.first().or(c.shared.first()) else { continue };
        match game_path(c, &format!("game{ext}")) {
            Some(p) => assert_eq!(wittyplay_core::consoles::detect(&p), c.id, "{p}"),
            None => drop(without.insert(c.id.clone(), ext.clone())),
        }
    }
    assert!(without.is_empty(), "{without:?}");
}
