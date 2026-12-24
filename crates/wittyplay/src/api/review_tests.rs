// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Route tests of putting a games library right: the review list by kind, acting on it, and choosing
//! which file of a game's archive plays.

use super::library::review::{do_review, do_review_apply, do_version_pick, do_versions};
use crate::app::App;
use crate::play::testkit::{archive_worker, game, setup, who, write_zip_of};
use crate::testhost::serve;
use crate::web::Who;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{HostApi, Libraries, Library, ScanStarted};

/// A server with one games library, which notes the scans asked for.
#[derive(Clone, Default)]
struct Shelf {
    scans: Arc<Mutex<Vec<String>>>,
}

impl HostApi for Shelf {
    type Ctx = ();
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() }] })
    }
    async fn rescan_library(&self, (): (), id: String) -> Result<ScanStarted, Problem> {
        self.scans.lock().unwrap().push(id);
        Ok(ScanStarted { task: "t".into() })
    }
}

/// The review list filtered by each kind, then paged.
#[tokio::test]
async fn the_review_list_has_each_kind_of_file() {
    let (_h, host) = serve(Shelf::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(Some(dir.path().to_path_buf()));
    let admin = Who { id: 1, admin: true, ..Default::default() };
    let files = [("needs", "a.bin"), ("blocked", "b.bin"), ("bios", "c.bin"), ("ignored", "d.bin"), ("duplicate", "e.bin")];
    {
        let db = app.db().unwrap();
        let c = db.lock();
        for (kind, name) in files {
            c.execute(
                "INSERT INTO game_review(library, path, size, kind, reason, suggest) VALUES(1, ?, 3, ?, 'why', '[\"nes\"]')",
                rusqlite::params![format!("/games/{name}"), kind],
            )
            .unwrap();
        }
    }
    let names = |v: &Value| v["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    for (kind, want) in [
        ("needs", vec!["a.bin"]),
        ("blocked", vec!["b.bin"]),
        ("ignored", vec!["d.bin"]),
        ("duplicate", vec!["e.bin"]),
        // Everything left out, whatever it was left out as.
        ("left", vec!["c.bin", "e.bin", "d.bin"]),
    ] {
        let (_, v) = do_review(&app, &host, &admin, 1, kind, 10, 0).await.unwrap();
        let mut got = names(&v);
        got.sort();
        let mut want: Vec<String> = want.into_iter().map(String::from).collect();
        want.sort();
        assert_eq!(got, want, "{kind}");
        assert_eq!(v["total"], want.len(), "{kind}");
    }
    let (_, all) = do_review(&app, &host, &admin, 1, "", 10, 0).await.unwrap();
    assert_eq!(all["total"], 5);
    assert_eq!(all["counts"]["needs"], 1, "{all}");
    assert_eq!(all["items"][0]["suggest"][0]["console"], "nes", "{all}");
    let (_, page) = do_review(&app, &host, &admin, 1, "", 2, 4).await.unwrap();
    assert_eq!((names(&page).len(), page["total"].clone()), (1, json!(5)), "the last page: {page}");
}

/// What a person says about a listed file is kept for the next scan, which is asked for once.
#[tokio::test]
async fn add_ignore_and_forget_are_kept_and_ask_for_a_scan() {
    let shelf = Shelf::default();
    let (_h, host) = serve(shelf.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(Some(dir.path().to_path_buf()));
    let admin = Who { id: 1, admin: true, ..Default::default() };
    let db = app.db().unwrap();
    for name in ["a.bin", "b.bin"] {
        db.lock()
            .execute(
                "INSERT INTO game_review(library, path, size, kind, reason, suggest) VALUES(1, ?, 3, 'needs', 'why', '[]')",
                [format!("/games/{name}")],
            )
            .unwrap();
    }
    let id = |name: &str| -> i64 {
        db.lock().query_row("SELECT id FROM game_review WHERE path = ?", [format!("/games/{name}")], |r| r.get(0)).unwrap()
    };
    let (a, b) = (id("a.bin"), id("b.bin"));
    let said = || -> BTreeMap<String, (String, String)> {
        let c = db.lock();
        let mut st = c.prepare("SELECT path, action, console FROM game_decisions WHERE library = 1").unwrap();
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))).unwrap().map(Result::unwrap).collect()
    };
    let apply = async |body: Value| {
        do_review_apply(&app, &host, &admin, 1, &serde_json::to_vec(&body).unwrap()).await.unwrap().1["applied"].clone()
    };
    assert_eq!(apply(json!({"ids": [a, b, 9999], "action": "add", "console": "nes"})).await, 2, "a line that isn't there is passed over");
    assert_eq!(said()["/games/a.bin"], ("add".into(), "nes".into()));
    assert_eq!(apply(json!({"ids": [b], "action": "ignore", "console": "nes"})).await, 1);
    assert_eq!(said()["/games/b.bin"], ("ignore".into(), String::new()), "a file that isn't a game is for no console");
    assert_eq!(apply(json!({"ids": [a], "action": "forget"})).await, 1);
    assert!(!said().contains_key("/games/a.bin") && said().contains_key("/games/b.bin"));
    assert_eq!(shelf.scans.lock().unwrap().as_slice(), ["1", "1", "1"], "one scan after each");
}

/// A game in an archive holding several versions: they are listed with what their names say, one of
/// them plays, and an administrator may choose another, only from what the archive holds.
#[tokio::test(flavor = "multi_thread")]
async fn versions_inside_an_archive_are_listed_and_chosen() {
    archive_worker();
    let rom = tempfile::tempdir().unwrap();
    let path = rom.path().join("Game.zip");
    write_zip_of(&path, &["Game (Europe).sfc", "Game (USA).sfc", "Game (USA) [h1].sfc", "readme.txt"]);
    let (_data, _sock, app, host, _live) = setup(vec![game(7, "snes", &path.to_string_lossy())]).await;
    let admin = who(1, "owner", "adult");

    let inside = async || do_versions(&app, &host, 7).await.unwrap().1["inside"].clone();
    let plays = |v: &Value| v.as_array().unwrap().iter().find(|e| e["current"] == true).unwrap()["entry"].clone();
    let v = inside().await;
    let entries: Vec<&str> = v.as_array().unwrap().iter().map(|e| e["entry"].as_str().unwrap()).collect();
    assert_eq!(entries, ["Game (Europe).sfc", "Game (USA).sfc", "Game (USA) [h1].sfc"], "only what the console plays");
    assert_eq!(v[0]["label"], "Europe", "{v}");
    assert!(v[2]["altered"] == true && v[1].get("altered").is_none(), "{v}");
    assert_eq!(plays(&v), "Game (USA).sfc", "chosen by the usual order of regions");

    let pick = async |entry: &str| do_version_pick(&app, &host, &admin, 7, &serde_json::to_vec(&json!({"entry": entry})).unwrap()).await;
    for bad in ["readme.txt", "Game (Japan).sfc", "../Game (USA).sfc"] {
        assert_eq!(pick(bad).await.unwrap_err().message, "this game's archive has no such file", "{bad}");
    }
    assert_eq!(pick("Game (Europe).sfc").await.unwrap().1["entry"], "Game (Europe).sfc");
    assert_eq!(plays(&inside().await), "Game (Europe).sfc", "the chosen one plays");
    pick("").await.unwrap();
    assert_eq!(plays(&inside().await), "Game (USA).sfc", "back to choosing by itself");
}

/// PLAY-561: a library's own order of regions is an administrator's to set, falls back to the server's, sends the
/// library to be gone over again only when it changes, and is forgotten with the library.
#[tokio::test]
async fn a_library_has_its_own_order_of_regions_or_the_servers() {
    if !crate::testhost::alone() {
        return;
    }
    use super::library::regions::{do_get, do_put, forget_library};
    let shelf = Shelf::default();
    let (_h, host) = serve(shelf.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(Some(dir.path().to_path_buf()));
    let admin = Who { id: 1, admin: true, ..Default::default() };
    let first = |library| {
        let tags = ["USA", "Japan", "Europe"];
        wittyplay_archive::in_library(library, || tags.into_iter().min_by_key(|t| wittyplay_archive::rank_region(t)).unwrap())
    };
    let (_, v) = do_get(&app, &host, &admin, 1).await.unwrap();
    assert_eq!(v, json!({"order": null, "server": []}));

    let put = async |raw: &str| do_put(&app, &host, &admin, 1, raw.as_bytes()).await;
    let (_, v) = put(r#"{"order":["japan","europe"]}"#).await.unwrap();
    assert_eq!(v["order"], json!(["japan", "europe"]));
    assert_eq!((first(1), first(2)), ("Japan", "USA"), "only that library's");
    put(r#"{"order":["japan","europe"]}"#).await.unwrap();
    assert_eq!(shelf.scans.lock().unwrap().as_slice(), ["1"], "the same order again changes nothing");
    for bad in
        [r#"{"order":["mars"]}"#, r#"{"order":["usa","usa"]}"#, r#"{"order":["usa,japan"]}"#, r#"{"order":[]}"#, r#"{"order":"usa"}"#, "{}"]
    {
        assert_eq!(put(bad).await.unwrap_err().status, 400, "{bad}");
    }
    let plain = Who { id: 2, ..Default::default() };
    assert_eq!(do_get(&app, &host, &plain, 1).await.unwrap_err().status, 403);
    assert_eq!(do_put(&app, &host, &plain, 1, br#"{"order":null}"#).await.unwrap_err().status, 403);
    assert_eq!(do_put(&app, &host, &admin, 9, br#"{"order":null}"#).await.unwrap_err().status, 404);

    let (_, v) = put(r#"{"order":null}"#).await.unwrap();
    assert_eq!((v["order"].clone(), first(1)), (Value::Null, "USA"));
    put(r#"{"order":["europe"]}"#).await.unwrap();
    forget_library(&app, 1);
    assert_eq!(do_get(&app, &host, &admin, 1).await.unwrap().1["order"], Value::Null);
}

/// A library's console: an administrator chooses a known one for a games library, and it goes with the library.
#[tokio::test]
async fn only_an_administrator_chooses_a_librarys_console_and_only_a_known_one() {
    use super::library::console_choice::{console_of, do_get, do_put, forget_library};
    let shelf = Shelf::default();
    let (_h, host) = serve(shelf.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(Some(dir.path().to_path_buf()));
    let admin = Who { id: 1, admin: true, ..Default::default() };
    let plain = Who { id: 2, ..Default::default() };
    assert_eq!(do_get(&app, &host, &admin, 1).await.unwrap().1["console"], "auto");
    assert_eq!(do_put(&app, &host, &plain, 1, br#"{"console":"snes"}"#).await.unwrap_err().status, 403);
    for bad in [r#"{"console":"made-up"}"#, r#"{"console":""}"#, "{}"] {
        assert_eq!(do_put(&app, &host, &admin, 1, bad.as_bytes()).await.unwrap_err().status, 400, "{bad}");
    }
    assert_eq!(do_put(&app, &host, &admin, 9, br#"{"console":"snes"}"#).await.unwrap_err().status, 404);
    let (_, v) = do_put(&app, &host, &admin, 1, br#"{"console":"snes"}"#).await.unwrap();
    assert_eq!((v["console"].as_str(), v["scanning"].as_bool()), (Some("snes"), Some(true)));
    do_put(&app, &host, &admin, 1, br#"{"console":"snes"}"#).await.unwrap();
    assert_eq!(shelf.scans.lock().unwrap().as_slice(), ["1"], "the same console again changes nothing");
    forget_library(&app, 1);
    assert_eq!(console_of(&app, 1), "auto");
}
