// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The row of consoles on the Games page and the two settings that shape it (`showConsoles` for the
//! server, `onlyPlayable` for each profile), with where the page declares them: the "Games" entry in the
//! navigation, the preset of the row, and the settings themselves.

use super::{Ask, Ctx, Viewer, answer_for};
use crate::app::App;
use crate::engine::coretest::{put_cores, set_card, test_app};
use crate::testhost::serve;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{HostApi, HostClient, Settings};
use wittyplay_stream::gpu::GpuProbe;

/// A server whose settings a test changes between questions: what is set for everyone, and for the
/// person asking.
#[derive(Clone, Default)]
struct Chosen {
    server: Arc<Mutex<BTreeMap<String, Value>>>,
    person: Arc<Mutex<BTreeMap<String, Value>>>,
}

impl HostApi for Chosen {
    type Ctx = ();
    async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
        Ok(Settings { values: self.server.lock().unwrap().clone(), person: self.person.lock().unwrap().clone(), ..Default::default() })
    }
}

struct World {
    app: App,
    host: HostClient,
    chosen: Chosen,
    _dir: tempfile::TempDir,
    _sock: tempfile::TempDir,
}

/// One console plays (the NES, on a core that is there), the rest don't yet.
async fn world() -> World {
    let chosen = Chosen::default();
    let (sock, host) = serve(chosen.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    set_card(&app, GpuProbe { name: "A test card".into(), ..Default::default() });
    put_cores(&app, &["fceumm"]);
    World { app, host, chosen, _dir: dir, _sock: sock }
}

impl World {
    /// The ids of the consoles the row shows for a person, and whether any carries "Not yet".
    async fn row(&self, only: &str, limit: usize) -> (Vec<String>, bool) {
        let ask = Ask { params: json!({"only": only}).as_object().cloned().unwrap(), offset: 0, limit };
        let who = Viewer { id: 2, admin: false, kind: "adult".into(), cannot: vec![], limited: false, web: false };
        let c = Ctx { app: &self.app, host: &self.host, module: &self.host, who: &who, ask: &ask };
        let got = answer_for(&c, "wittyplay.consoles").await.unwrap_or_else(|e| panic!("{e:?}"));
        let rows: Vec<Value> = got.items.into_iter().map(|r| serde_json::to_value(r).unwrap()).collect();
        let ids = rows.iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
        (ids, rows.iter().any(|r| r["badges"].as_array().is_some_and(|b| b.contains(&json!("Not yet")))))
    }

    fn set_server(&self, key: &str, v: Value) {
        self.chosen.server.lock().unwrap().insert(key.into(), v);
    }

    fn set_person(&self, key: &str, v: Value) {
        self.chosen.person.lock().unwrap().insert(key.into(), v);
    }
}

/// The page of what this server plays has two groups, and says once that a core is needed.
#[tokio::test]
async fn the_consoles_that_play_come_in_a_group_of_their_own() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await;
    wittyplay_core::consoles::set_custom_consoles(&[]);
    let w = world().await;
    let (playing, badged) = w.row("playing", 0).await;
    assert_eq!((playing, badged), (vec!["nes".to_string()], false));
    let (rest, badged) = w.row("rest", 0).await;
    assert!(rest.len() > 10 && !rest.contains(&"nes".to_string()) && !badged);
    w.set_server("showConsoles", json!(false));
    assert_eq!(w.row("playing", 0).await.0, ["nes"], "the page is not the Games row");
    w.set_person("onlyPlayable", json!(true));
    assert!(w.row("rest", 0).await.0.is_empty());
}

/// The Games page's row of what this server plays shows the consoles that play, and goes when an
/// administrator turns `showConsoles` off; the settings page's own list of every console is not that row.
#[tokio::test]
async fn the_row_of_consoles_goes_when_show_consoles_is_turned_off() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await; // the list must not change under it
    wittyplay_core::consoles::set_custom_consoles(&[]); // nor hold what an earlier test left
    let w = world().await;
    assert_eq!(w.row("ready", 40).await, (vec!["nes".to_string()], false), "on by default");
    w.set_server("showConsoles", json!(true));
    assert_eq!(w.row("ready", 40).await.0, ["nes"], "on");
    w.set_server("showConsoles", json!(false));
    assert!(w.row("ready", 40).await.0.is_empty(), "off: no row");
    let all = w.row("all", 0).await;
    assert!(all.0.len() > 5 && all.0[0] == "nes" && all.1, "the list of every console isn't the row: {all:?}");
    w.set_server("showConsoles", json!(true));
    assert_eq!(w.row("ready", 40).await.0, ["nes"], "turned on again");
}

/// A profile that turns `onlyPlayable` on is shown only the consoles that play here, in every list, and
/// nobody else's choice (nor the server's) makes it so.
#[tokio::test]
async fn a_profile_that_wants_only_playable_consoles_sees_only_those() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await; // the list must not change under it
    wittyplay_core::consoles::set_custom_consoles(&[]); // nor hold what an earlier test left
    let w = world().await;
    let (everything, not_yet) = w.row("all", 0).await;
    assert!(everything.len() > 5 && not_yet, "every console, those that don't play marked: {everything:?}");
    // It's the profile's own choice: the same key set for the whole server changes nothing.
    w.set_server("onlyPlayable", json!(true));
    assert_eq!(w.row("all", 0).await.0, everything, "the server's value isn't the profile's");
    w.set_person("onlyPlayable", json!(false));
    assert_eq!(w.row("all", 0).await.0, everything);
    w.set_person("onlyPlayable", json!(true));
    assert_eq!(w.row("all", 0).await, (vec!["nes".to_string()], false), "only what plays, and nothing marked as not yet");
    w.set_person("onlyPlayable", json!(false));
    assert_eq!(w.row("all", 0).await.0, everything, "turned off again");
}

fn screens() -> Value {
    serde_json::from_str(include_str!("../../../../screens.json")).expect("screens.json")
}

/// The Games entry of the app's navigation opens the first page of the games, in the primary places on a phone and a
/// tablet and under "more" everywhere else.
#[test]
fn the_games_entry_is_in_the_navigation_by_device() {
    let d = screens();
    let nav = d["navigation"].as_array().unwrap();
    assert_eq!(nav.len(), 1, "one entry");
    let games = &nav[0];
    assert_eq!(
        (games["id"].as_str(), games["label"].as_str(), games["type"].as_str(), games["page"].as_str()),
        (Some("wittyplay-games"), Some("Games"), Some("page"), Some("wittyplay-couch"))
    );
    assert_eq!(
        games["placement"],
        json!({"desktop": "more", "headset": "more", "phone": "primary", "tablet": "primary", "web": "more"}),
        "where it sits on each device"
    );
    assert!(d["pages"].as_array().unwrap().iter().any(|p| p["id"] == "wittyplay-couch"), "the page it opens is declared");
}

/// The preset of the consoles row asks for at most 40 consoles, the ones that play, from the consoles
/// source; and the row on the Games page is that preset.
#[tokio::test]
async fn the_consoles_preset_asks_for_forty_ready_consoles() {
    let d = screens();
    let presets = d["presets"].as_array().unwrap();
    let preset = presets.iter().find(|p| p["id"] == "wittyplay-consoles").expect("the preset");
    let section = &preset["section"];
    assert_eq!(section["component"], "Shelf");
    assert_eq!(section["source"], json!({"type": "wittyplay.consoles", "only": "ready", "limit": 40}));
    let inserted =
        d["inserts"].as_array().unwrap().iter().find(|i| i["section"]["id"] == "wittyplay-consoles").expect("the Games page row");
    assert_eq!((inserted["page"].as_str(), &inserted["section"]["source"]), (Some("games"), &section["source"]), "the row is the preset");

    // What that source answers with those parameters: ready consoles only, no more than it was asked for.
    let w = world().await;
    let ask = section["source"]["limit"].as_u64().unwrap() as usize;
    let (ids, not_yet) = w.row("ready", ask).await;
    assert!(!ids.is_empty() && ids.len() <= ask && !not_yet, "{ids:?}");
    assert_eq!(w.row("ready", 1).await.0.len(), 1, "a smaller limit is kept to");
}

fn settings() -> Value {
    serde_json::from_str(include_str!("../../../../settings.json")).expect("settings.json")
}

/// `showConsoles` is on unless an administrator turns it off, and is the server's; `onlyPlayable` is off
/// unless a profile turns it on, and is the profile's.
#[test]
fn the_two_settings_are_declared_with_their_defaults_and_scopes() {
    let s = settings();
    let p = &s["properties"];
    assert_eq!((p["showConsoles"]["type"].as_str(), &p["showConsoles"]["default"]), (Some("boolean"), &json!(true)));
    assert!(p["showConsoles"].get("x-witty-scope").is_none(), "for the server");
    assert_eq!((p["onlyPlayable"]["type"].as_str(), &p["onlyPlayable"]["default"]), (Some("boolean"), &json!(false)));
    assert_eq!(p["onlyPlayable"]["x-witty-scope"], "person", "each profile chooses its own");
}
