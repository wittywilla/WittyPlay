// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests of the sources (Go's sdui_sources_test, sdui_store_test, rpc/sdui_test and ui_test).
//! A fake host answers as whoever is "on", and fakes of the other groups' hooks hold the rooms,
//! saves, consoles and cores.

use super::store::{Filtered, emulator_rows, found_consoles, percent, size_words, standing};
use super::{Ask, Ctx, Viewer, answer_for, thousands};
use crate::app::App;
use crate::hooks::*;
use crate::testhost::serve;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{
    GetItemParams, HostApi, HostClient, Item, ItemDetail, ItemPage, ItemWatched, Libraries, Library, ListItemsParams, User, Users,
};
use witty::module::SourceAnswer;

fn viewer(id: i64, admin: bool, kind: &str) -> Viewer {
    Viewer { id, admin, kind: kind.into(), cannot: vec![] }
}
fn owner() -> Viewer {
    viewer(1, true, "adult")
}
fn alex() -> Viewer {
    viewer(2, false, "adult")
}
fn sam() -> Viewer {
    viewer(3, false, "adult")
}
fn kit() -> Viewer {
    viewer(4, false, "kids")
}
fn gus() -> Viewer {
    viewer(6, false, "guest")
}

fn game(id: i64, title: &str, console: &str, year: i64) -> Item {
    Item {
        id: id.to_string(),
        library: "1".into(),
        kind: "game".into(),
        title: title.into(),
        year: Some(year),
        poster: Some("p".into()),
        fields: [("wittyplay.console".to_string(), json!(console))].into(),
        detail: Some(ItemDetail { score: Some(7.5), genres: vec!["Platform".into()], ..Default::default() }),
        ..Default::default()
    }
}

/// Games 7 (SNES, 3 hr 12 min played by user 2), 12 (SNES, not for Kids profiles) and 13 (NES).
#[derive(Clone)]
struct Fake {
    who: Arc<AtomicI64>,
}

impl Fake {
    fn items(&self) -> Vec<Item> {
        let who = self.who.load(Ordering::SeqCst);
        let mut seven = game(7, "Star Tide", "snes", 1993);
        seven.watched = vec![ItemWatched { person: 2, done: false, position: Some(3.0 * 3600.0 + 12.0 * 60.0), at: None }];
        let all = vec![seven, game(12, "Grown-up game", "snes", 1994), game(13, "Moth Racer", "nes", 1987)];
        all.into_iter().filter(|i| !(i.id == "12" && who == 4)).collect()
    }
}

impl HostApi for Fake {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
        self.items().into_iter().find(|i| i.id == id).ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
    }
    async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
        let ids: Option<Vec<String>> = q.ids.as_ref().map(|s| s.split(',').map(str::to_string).collect());
        let items = self.items().into_iter().filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id))).collect();
        Ok(ItemPage { items, next: None })
    }
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into() }] })
    }
    async fn list_users(&self, (): ()) -> Result<Users, Problem> {
        let u = |id, name: &str, admin| User { id, name: name.into(), admin, avatar: None };
        Ok(Users { users: vec![u(1, "owner", true), u(2, "alex", false), u(3, "sam", false), u(4, "kit", false), u(6, "gus", false)] })
    }
}

/// The play group's side: who is playing what, with whom.
#[derive(Default)]
struct Play {
    tables: Mutex<Vec<Table>>,
    saves: Mutex<Vec<SaveSlot>>,
    shots: Mutex<Vec<Shot>>,
    kids: Mutex<Vec<i64>>,
    playing_share: Mutex<(bool, bool)>,
}

impl PlayHooks for Play {
    fn friends(&self, user: i64, profile: &str) -> BoxFut<'_, Vec<Friend>> {
        let profile = profile.to_string();
        Box::pin(async move {
            let all = [(2, "alex"), (3, "sam"), (4, "kit")];
            all.iter()
                .filter(|(id, _)| *id != user)
                .filter(|(id, _)| profile != "guest" && (profile != "kids" || *id == 2))
                .map(|(id, n)| Friend { id: *id, name: n.to_string() })
                .collect()
        })
    }
    fn presence<'a>(&'a self, friends: &'a [i64]) -> BoxFut<'a, BTreeMap<i64, Presence>> {
        Box::pin(async move {
            let t = self.tables.lock().unwrap().clone();
            friends
                .iter()
                .map(|f| match t.iter().find(|t| t.host == *f) {
                    Some(t) => (*f, Presence { state: "playing".into(), item: t.game_item, game: t.game_title.clone() }),
                    None => (*f, Presence { state: "online".into(), ..Default::default() }),
                })
                .collect()
        })
    }
    fn tables(&self) -> Vec<Table> {
        self.tables.lock().unwrap().clone()
    }
    fn saves(&self, _user: i64, _item: i64) -> Vec<SaveSlot> {
        self.saves.lock().unwrap().clone()
    }
    fn shots(&self, _user: i64, _item: i64) -> Vec<Shot> {
        self.shots.lock().unwrap().clone()
    }
    fn kids_friends(&self, _kid: i64) -> BoxFut<'_, Vec<i64>> {
        Box::pin(async { self.kids.lock().unwrap().clone() })
    }
    fn own_presence<'a>(&'a self, _user: i64, profile: &'a str) -> BoxFut<'a, (bool, bool)> {
        Box::pin(async move { if profile == "guest" { (false, false) } else { *self.playing_share.lock().unwrap() } })
    }
    fn profile_kinds(&self) -> BoxFut<'_, BTreeMap<i64, String>> {
        Box::pin(async {
            [(1, "adult"), (2, "adult"), (3, "adult"), (4, "kids"), (6, "guest")].iter().map(|(i, k)| (*i, k.to_string())).collect()
        })
    }
}

/// The cores group's side: eras and players for a few consoles, and what the store shows.
#[derive(Default)]
struct Cores {
    views: Vec<ConsoleView>,
    choices: CoreChoices,
    progress: Mutex<Option<(i64, i64)>>,
}

impl CoreHooks for Cores {
    fn console_traits(&self, console: &str) -> ConsoleTraits {
        match console {
            "snes" => ConsoleTraits { era: "16-bit".into(), ports: 2 },
            "nes" => ConsoleTraits { era: "8-bit".into(), ports: 2 },
            _ => ConsoleTraits::default(),
        }
    }
    fn console_standing<'a>(&'a self, console: &'a str) -> BoxFut<'a, (bool, String)> {
        Box::pin(async move { if console == "nes" { (true, "On Nestopia".into()) } else { (false, "Needs a core".into()) } })
    }
    fn console_views(&self, _user: i64) -> BoxFut<'_, Vec<ConsoleView>> {
        Box::pin(async { self.views.clone() })
    }
    fn core_choices<'a>(&'a self, _console: &'a str) -> BoxFut<'a, CoreChoices> {
        Box::pin(async { self.choices.clone() })
    }
    fn install_progress(&self, _core: &str) -> Option<(i64, i64)> {
        *self.progress.lock().unwrap()
    }
}

struct World {
    app: App,
    host: HostClient,
    who: Arc<AtomicI64>,
    play: Arc<Play>,
    _dir: tempfile::TempDir,
    _sock: tempfile::TempDir,
}

async fn world() -> World {
    world_with(Cores::default()).await
}

async fn world_with(cores: Cores) -> World {
    let who = Arc::new(AtomicI64::new(2));
    let (sock, host) = serve(Fake { who: who.clone() }).await;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(Some(dir.path().to_path_buf()));
    let play = Arc::new(Play { playing_share: Mutex::new((true, true)), ..Default::default() });
    app.hooks.play = play.clone();
    app.hooks.cores = Arc::new(cores);
    World { app, host, who, play, _dir: dir, _sock: sock }
}

impl World {
    async fn ask(&self, v: &Viewer, name: &str, params: Value) -> SourceAnswer {
        self.ask_page(v, name, params, 0, 0).await
    }
    async fn ask_page(&self, v: &Viewer, name: &str, params: Value, offset: usize, limit: usize) -> SourceAnswer {
        self.who.store(v.id, Ordering::SeqCst);
        let ask = Ask { params: params.as_object().cloned().unwrap_or_default(), offset, limit };
        let c = Ctx { app: &self.app, host: &self.host, who: v, ask: &ask };
        answer_for(&c, name).await.unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }
    async fn rows(&self, v: &Viewer, name: &str, params: Value) -> Vec<Value> {
        self.ask(v, name, params).await.items.into_iter().map(|r| serde_json::to_value(r).unwrap()).collect()
    }
}

fn table(session: &str, host: i64, host_name: &str, device: &str, item: i64, title: &str, open: bool) -> Table {
    Table {
        session: session.into(),
        host,
        host_name: host_name.into(),
        game_item: item,
        game_title: title.into(),
        game_players: 2,
        open,
        device: device.into(),
        ..Default::default()
    }
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

// ---------------------------------------------------------------- WittyPlay Online

#[tokio::test]
async fn online_sources_give_nothing_to_nobody_or_a_profile_without_games() {
    let w = world().await;
    let nobody = Viewer::default();
    let mut barred = alex();
    barred.cannot = vec!["games".into()];
    for name in super::NAMES.iter().filter(|n| **n != "wittyplay.consoles") {
        assert!(w.ask(&nobody, name, json!({})).await.items.is_empty(), "{name}: nobody");
        assert!(w.ask(&barred, name, json!({})).await.items.is_empty(), "{name}: a profile kept from games");
    }
}

#[tokio::test]
async fn friends_rooms_the_room_and_controllers() {
    let w = world().await;
    *w.play.kids.lock().unwrap() = vec![2];
    w.play.tables.lock().unwrap().push(table("s1", 3, "sam", "Living room", 99, "Lost Tide", false));
    let friends = w.rows(&alex(), "wittyplay.friends", json!({})).await;
    assert_eq!(friends.len(), 2, "{friends:?}");
    assert_eq!(
        (s(&friends[0], "kind"), s(&friends[0], "title"), friends[0]["badges"][0].as_str()),
        ("person".into(), "sam".into(), Some("Playing"))
    );
    assert!(friends[0].get("route").is_none());
    // Alex may not open item 99, so the game isn't named.
    assert_eq!(s(&friends[0], "subtitle"), "Playing");
    let kits = w.rows(&kit(), "wittyplay.friends", json!({})).await;
    assert_eq!(kits.len(), 1);
    assert_eq!(s(&kits[0], "title"), "alex");
    assert!(w.rows(&gus(), "wittyplay.friends", json!({})).await.is_empty(), "a guest's friends");

    // Not open yet: no rooms. Open, but of a game alex can't open: still none.
    assert!(w.rows(&alex(), "wittyplay.rooms", json!({})).await.is_empty());
    w.play.tables.lock().unwrap()[0].open = true;
    assert!(w.rows(&alex(), "wittyplay.rooms", json!({})).await.is_empty(), "a room of a game alex may not play");
    assert!(w.rows(&kit(), "wittyplay.rooms", json!({})).await.is_empty(), "a Kids profile was offered a room");

    // The host's room: the room, then a card for each player.
    w.play.tables.lock().unwrap()[0].code = "ABCD".into();
    let room = w.rows(&sam(), "wittyplay.room", json!({})).await;
    assert_eq!(room.len(), 3, "{room:?}");
    assert_eq!(
        (s(&room[0], "kind"), s(&room[0], "title"), s(&room[0], "tagline"), s(&room[0], "link")),
        ("view".into(), "Lost Tide".into(), "ABCD".into(), "/games?join=ABCD".into())
    );
    let ids: Vec<String> = room[0]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| format!("{}/{}/{}", s(a, "id"), s(a, "glyph"), s(&a["action"], "op")))
        .collect();
    // Opened above, so the third button closes it.
    assert_eq!(ids, ["play/a/", "invite/x/wittyplay.room.invite", "close/y/wittyplay.room.close"]);
    assert_eq!(room[0]["actions"][0]["action"], json!({"type": "play", "item": "99"}));
    assert_eq!(
        (s(&room[1], "kind"), s(&room[1], "title"), s(&room[1], "subtitle"), room[1]["badges"][0].as_str()),
        ("person".into(), "sam".into(), "Host".into(), Some("P1"))
    );
    assert_eq!(
        (s(&room[2], "title"), s(&room[2], "subtitle"), room[2]["badges"][0].as_str()),
        ("Waiting…".into(), "Free".into(), Some("Free"))
    );
    w.play.tables.lock().unwrap()[0].holders.push(Holder { user: 2, name: "alex".into(), seat: 1 });
    let room = w.rows(&alex(), "wittyplay.room", json!({})).await;
    assert_eq!(room.len(), 3);
    assert!(room[0].get("tagline").is_none() && room[0].get("link").is_none(), "alex saw the code");
    assert_eq!(s(&room[2], "title"), "alex");
    let a = room[0]["actions"].as_array().unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(
        (s(&a[0]["action"], "type"), s(&a[0]["action"], "to"), s(&a[0], "glyph")),
        ("navigate".into(), "/game/99?join=s1".into(), "a".into())
    );
    assert_eq!(
        (s(&a[1]["action"], "op"), s(&a[1], "glyph"), s(&a[1]["action"]["params"], "user")),
        ("wittyplay.room.leave".into(), "b".into(), "2".into())
    );
    let pads = w.rows(&alex(), "wittyplay.controllers", json!({})).await;
    assert_eq!((s(&pads[0], "subtitle"), s(&pads[1], "subtitle")), ("sam · Living room".into(), "alex".into()));
    let stranger = viewer(5, false, "kids");
    assert!(w.rows(&stranger, "wittyplay.room", json!({})).await.is_empty(), "a room kira isn't in");
    assert!(w.rows(&stranger, "wittyplay.controllers", json!({})).await.is_empty());
}

#[tokio::test]
async fn invites_come_with_accept_and_decline() {
    struct Invites(Play);
    impl PlayHooks for Invites {
        fn tables(&self) -> Vec<Table> {
            self.0.tables()
        }
        fn invites_to(&self, user: i64) -> Vec<Invite> {
            if user == 2 {
                vec![Invite {
                    id: "i1".into(),
                    from: 3,
                    from_name: "sam".into(),
                    to: 2,
                    session: "s1".into(),
                    item: 7,
                    title: "Star Tide".into(),
                }]
            } else {
                vec![]
            }
        }
    }
    let mut w = world().await;
    let inner = Play::default();
    inner.tables.lock().unwrap().push(table("s1", 3, "sam", "TV", 7, "Star Tide", false));
    w.app.hooks.play = Arc::new(Invites(inner));
    let rows = w.rows(&alex(), "wittyplay.invites", json!({})).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (s(&rows[0], "id"), s(&rows[0], "title"), s(&rows[0], "subtitle")),
        ("invite-i1".into(), "sam invites you to play".into(), "Star Tide".into())
    );
    assert_eq!(rows[0]["action"], json!({"type": "navigate", "to": "/game/7?invite=i1"}));
    assert_eq!(s(&rows[0]["actions"][1]["action"], "op"), "wittyplay.invite.decline");
    // An invite to a game that ended is no invite.
    let mut w2 = world().await;
    w2.app.hooks.play = Arc::new(Invites(Play::default()));
    assert!(w2.rows(&alex(), "wittyplay.invites", json!({})).await.is_empty());
}

#[tokio::test]
async fn memories_list_only_games_the_profile_may_see() {
    let w = world().await;
    let keep = |item: i64| std::fs::create_dir_all(w.app.person_game_dir(2, item).unwrap()).unwrap();
    w.play.shots.lock().unwrap().push(Shot { name: "1794460000000000000.png".into(), taken: 1_794_460_000 });
    keep(99);
    // Item 99 isn't a game alex may open, so it gives nothing.
    assert!(w.rows(&alex(), "wittyplay.memories", json!({})).await.is_empty());
    keep(7);
    let got = w.rows(&alex(), "wittyplay.memories", json!({})).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((s(&got[0], "kind"), s(&got[0], "title"), got[0]["badges"][0].as_str()), ("photo".into(), "Star Tide".into(), Some("Shot")));
    assert_eq!(got[0]["images"]["backdrop"], "/api/modules/wittyplay/games/7/shots/1794460000000000000.png");
    assert_eq!(
        got[0]["action"],
        json!({"type": "navigate", "to": "/page/wittyplay-memory?item=7&name=1794460000000000000.png", "as": "layer"})
    );
    assert!(w.rows(&sam(), "wittyplay.memories", json!({})).await.is_empty(), "alex's memories shown to sam");
}

#[tokio::test]
async fn a_game_played_is_in_the_recent_row() {
    let w = world().await;
    crate::personal::set_game_meta_column(&w.app, 2, 7, "favourite", &0).unwrap();
    w.app
        .db()
        .unwrap()
        .lock()
        .execute("UPDATE wittyplay_game_meta SET plays = 1, last_played = 5 WHERE user_id = 2 AND item_id = 7", [])
        .unwrap();
    *w.play.saves.lock().unwrap() = vec![SaveSlot { slot: 3, updated_at: 100, has_thumb: true, name: String::new() }];
    let recent = w.rows(&alex(), "wittyplay.recent", json!({})).await;
    assert_eq!(recent.len(), 1, "{recent:?}");
    let r = &recent[0];
    assert_eq!(
        (s(r, "kind"), r["badges"][0].as_str(), s(r, "route"), s(r, "console")),
        ("game".into(), Some("16-bit"), "/game/7".into(), "SNES".into())
    );
    assert_eq!(r["runtimeSec"], 3.0 * 3600.0 + 12.0 * 60.0);
    assert_eq!(r["images"]["poster"], "/api/items/7/poster");
    assert_eq!(s(r, "subtitle"), "16-bit classics · 1 to 2 players · Played 3 hr 12 min · Save state 3 ready");
    let acts = r["actions"].as_array().unwrap();
    assert_eq!(
        (s(&acts[0], "label"), s(&acts[0]["action"], "to"), s(&acts[1]["action"], "to")),
        ("Resume".into(), "/game/7".into(), "/item/7".into())
    );
    // Nothing played: the classics, oldest era first, then by title.
    let classics = w.rows(&kit(), "wittyplay.recent", json!({})).await;
    assert_eq!(classics.len(), 2, "{classics:?}");
    assert_eq!(
        (s(&classics[0], "title"), s(&classics[1], "title"), s(&classics[0]["actions"][0], "label")),
        ("Moth Racer".into(), "Star Tide".into(), "Play".into())
    );
    assert_eq!(s(&classics[0], "subtitle"), "8-bit classics · 1 to 2 players");

    let eras = w.rows(&alex(), "wittyplay.collections", json!({})).await;
    assert_eq!((s(&eras[0], "id"), s(&eras[1], "id"), eras[1]["count"].as_i64()), ("era-8-bit".into(), "era-16-bit".into(), Some(2)));
    assert_eq!(
        (s(&eras[1], "kind"), s(&eras[1], "subtitle"), s(&eras[1], "route")),
        ("collection".into(), "2 games".into(), "/games?era=16-bit".into())
    );
    let k = w.rows(&kit(), "wittyplay.collections", json!({})).await;
    assert_eq!((k.len(), k[1]["count"].as_i64(), s(&k[1], "subtitle")), (2, Some(1), "1 game".into()));
    let sixteen = w.rows(&alex(), "wittyplay.collections", json!({"era": "16-bit"})).await;
    assert_eq!(
        (sixteen.len(), s(&sixteen[0], "kind"), s(&sixteen[0], "title"), sixteen[0]["badges"][0].as_str()),
        (2, "game".into(), "Grown-up game".into(), Some("16-bit"))
    );
    assert!(w.rows(&alex(), "wittyplay.collections", json!({"era": "pocket"})).await.is_empty(), "handheld games");

    let saves = w.rows(&alex(), "wittyplay.saveStates", json!({"item": "7"})).await;
    assert_eq!((saves.len(), s(&saves[0], "id"), s(&saves[0], "title")), (1, "slot-3".into(), "Save state 3".into()));
    assert_eq!(saves[0]["images"]["backdrop"], "/api/modules/wittyplay/games/7/saves/3/thumb");
    assert_eq!(w.rows(&alex(), "wittyplay.saveStates", json!({"item": 7})).await.len(), 1, "the item as a number");
    assert!(w.rows(&kit(), "wittyplay.saveStates", json!({"item": "12"})).await.is_empty(), "saves of a game kit may not see");
    let mem = w.rows(&alex(), "wittyplay.memories", json!({})).await;
    assert!(mem.is_empty(), "no folder for the game yet");

    // An open room of it, for the other adult to join with no code.
    w.play.tables.lock().unwrap().push(table("room1", 2, "alex", "TV", 7, "Star Tide", true));
    let rooms = w.rows(&sam(), "wittyplay.rooms", json!({})).await;
    assert_eq!(rooms.len(), 1, "{rooms:?}");
    assert_eq!(
        (s(&rooms[0], "id"), s(&rooms[0], "title"), s(&rooms[0], "subtitle")),
        ("room1".into(), "Star Tide · 1 of 2".into(), "Shared · alex".into())
    );
    let a = rooms[0]["actions"].as_array().unwrap();
    assert_eq!(
        (a.len(), s(&a[0], "glyph"), s(&a[0]["action"], "op"), s(&a[0]["action"], "item")),
        (1, "a".into(), "wittyplay.room.join".into(), "room1".into())
    );
    assert!(w.rows(&alex(), "wittyplay.rooms", json!({})).await.is_empty(), "the host was offered its own room");
    assert!(w.rows(&kit(), "wittyplay.rooms", json!({})).await.is_empty(), "a Kids profile was offered a room");
    // A friend who may see the game is told its name; a friend in a room can be joined.
    let f = w.rows(&sam(), "wittyplay.friends", json!({})).await;
    assert_eq!((s(&f[0], "title"), s(&f[0], "subtitle")), ("alex".into(), "Playing Star Tide".into()));
    assert_eq!(s(&f[0]["actions"][0], "label"), "Join");
}

#[tokio::test]
async fn a_host_can_invite_a_friend_and_take_it_back() {
    struct Hosting(Play);
    impl PlayHooks for Hosting {
        fn friends(&self, u: i64, p: &str) -> BoxFut<'_, Vec<Friend>> {
            self.0.friends(u, p)
        }
        fn tables(&self) -> Vec<Table> {
            self.0.tables()
        }
        fn invites_from(&self, user: i64) -> Vec<Invite> {
            if user == 2 { vec![Invite { id: "i9".into(), from: 2, to: 4, session: "s1".into(), ..Default::default() }] } else { vec![] }
        }
    }
    let mut w = world().await;
    let inner = Play::default();
    inner.tables.lock().unwrap().push(table("s1", 2, "alex", "TV", 7, "Star Tide", false));
    w.app.hooks.play = Arc::new(Hosting(inner));
    let f = w.rows(&alex(), "wittyplay.friends", json!({})).await;
    let by = |name: &str| f.iter().find(|r| s(r, "title") == name).unwrap().clone();
    let sam_row = by("sam");
    assert_eq!(s(&sam_row["actions"][0], "label"), "Invite to Star Tide");
    assert_eq!(sam_row["actions"][0]["action"], json!({"type": "command", "op": "wittyplay.friend.invite", "item": "3"}));
    let kit_row = by("kit");
    assert_eq!(s(&kit_row["actions"][0], "label"), "Cancel the invite");
    assert_eq!(s(&kit_row["actions"][0]["action"], "item"), "i9");
    assert!(kit_row["badges"].as_array().unwrap().contains(&json!("Invited")));
}

#[tokio::test]
async fn privacy_and_kids_friends() {
    let w = world().await;
    *w.play.playing_share.lock().unwrap() = (false, true);
    let rows = w.rows(&alex(), "wittyplay.privacy", json!({})).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (s(&rows[0]["control"], "name"), rows[0]["control"]["value"].clone(), rows[1]["control"]["value"].clone()),
        ("sharePlaying".into(), json!(false), json!(true))
    );
    assert!(rows[0]["control"].get("disabled").is_none());
    let rows = w.rows(&gus(), "wittyplay.privacy", json!({})).await;
    assert!(rows[0]["control"]["disabled"] == true && rows[0]["control"]["value"] == false && !s(&rows[0]["control"], "why").is_empty());

    *w.play.kids.lock().unwrap() = vec![2];
    let rows = w.rows(&owner(), "wittyplay.kidsFriends", json!({"user": "4"})).await;
    let by = |n: &str| rows.iter().find(|r| s(r, "title") == n).unwrap().clone();
    // Every profile but kit itself and the guest.
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        (s(&by("alex"), "trailing"), by("alex")["control"]["value"].clone(), s(&by("sam"), "trailing")),
        ("Approved".into(), json!(true), "Not approved".into())
    );
    let act = &by("sam")["action"];
    assert_eq!((s(act, "op"), s(act, "item")), ("wittyplay.kids.friends".into(), "4".into()));
    assert_eq!(act["params"]["friends"], json!([2, 3]));
    assert_eq!(by("alex")["action"]["params"]["friends"], json!([]));
    assert!(w.rows(&alex(), "wittyplay.kidsFriends", json!({"user": "4"})).await.is_empty(), "not an administrator");
    assert!(w.rows(&owner(), "wittyplay.kidsFriends", json!({"user": "2"})).await.is_empty(), "an adult's chosen friends");
}

#[tokio::test]
async fn answers_are_paged_and_held_to_the_sources_limit() {
    let w = world().await;
    let one = w.ask_page(&alex(), "wittyplay.collections", json!({"era": "16-bit"}), 0, 1).await;
    assert_eq!((one.items.len(), one.next.as_deref(), one.total), (1, Some("1"), Some(2)));
    let second = w.ask_page(&alex(), "wittyplay.collections", json!({"era": "16-bit"}), 1, 20).await;
    assert_eq!((second.items.len(), second.next, second.items[0]["title"].as_str()), (1, None, Some("Star Tide")));
}

#[tokio::test]
async fn the_consoles_come_ready_first() {
    let w = world().await;
    let all = w.ask_page(&alex(), "wittyplay.consoles", json!({"only": "all"}), 0, 5).await;
    assert_eq!(all.items.len(), 5);
    assert_eq!(
        (all.items[0]["id"].as_str(), all.items[0]["subtitle"].as_str(), all.items[0]["route"].as_str()),
        (Some("nes"), Some("On Nestopia"), Some("/settings/games-support"))
    );
    assert_eq!(all.items[1]["badges"], json!(["Not yet"]));
    assert!(all.next.is_some() && all.total.unwrap() > 5);
    let only = w.ask(&alex(), "wittyplay.consoles", json!({"only": "ready"})).await;
    assert_eq!(only.items.len(), 1);
}

// ---------------------------------------------------------------- the store

fn view(id: &str, name: &str) -> ConsoleView {
    ConsoleView { id: id.into(), name: name.into(), short: name.into(), ..Default::default() }
}

#[test]
fn a_console_says_whether_it_plays_here() {
    let mut v = view("nes", "NES");
    v.ready = true;
    v.installed = vec![Named { id: "nestopia".into(), name: "Nestopia".into() }];
    assert_eq!(standing(&v), ("Plays here".into(), "Plays with Nestopia".into()));
    v.software = true;
    assert_eq!(standing(&v).1, "Plays with Nestopia, drawn by the processor");
    let mut g = view("n64", "N64");
    g.reason = "gpu".into();
    assert_eq!(standing(&g).0, "Needs a graphics card");
    let mut b = view("ps1", "PS1");
    b.bios_missing = "scph1001.bin".into();
    assert_eq!(standing(&b), ("Needs a BIOS".into(), "Needs your own BIOS file, such as scph1001.bin.".into()));
    let mut e = view("x", "X");
    e.reason = "emulator".into();
    assert_eq!(standing(&e).0, "Needs an emulator");
    assert_eq!(standing(&view("y", "Y")), ("Needs a core".into(), "Install a core, the free program that plays its games.".into()));
    assert_eq!((percent(42, 100), percent(500, 100), percent(1, 0)), ("42%".into(), "99%".into(), "Downloading".into()));
    assert_eq!((size_words(0), size_words(5 << 20)), (String::new(), "A 5 MB download. ".into()));
    assert_eq!(thousands(2292), "2,292");
}

#[tokio::test]
async fn the_store_is_for_administrators() {
    let w = world().await;
    let mut barred = owner();
    barred.cannot = vec!["games".into()];
    for name in [
        "wittyplay.storeConsoles",
        "wittyplay.storeEmulators",
        "wittyplay.setup",
        "wittyplay.refresh",
        "wittyplay.consolePhotos",
        "wittyplay.performance",
    ] {
        for (who, v) in [
            ("not an administrator", alex()),
            ("nobody", Viewer { admin: true, ..Default::default() }),
            ("kept from games", barred.clone()),
        ] {
            assert!(w.ask(&v, name, json!({})).await.items.is_empty(), "{name} for {who}");
            assert!(w.ask(&v, name, json!({"console": "nes"})).await.items.is_empty(), "{name} about the NES for {who}");
        }
    }
}

#[tokio::test]
async fn the_consoles_rows_say_where_each_stands() {
    let mut nes = view("nes", "NES");
    nes.ready = true;
    nes.total_games = 12;
    nes.installed = vec![Named { id: "nestopia".into(), name: "Nestopia".into() }];
    nes.default_core = "nestopia".into();
    nes.cores = vec!["nestopia".into()];
    let mut ps1 = view("ps1", "PS1");
    ps1.total_games = 3;
    let none = view("gb", "Game Boy");
    let w = world_with(Cores { views: vec![none, ps1, nes], ..Default::default() }).await;
    let all = w.rows(&owner(), "wittyplay.storeConsoles", json!({})).await;
    assert_eq!(
        (s(&all[0], "id"), s(&all[1], "id")),
        ("console-nes".into(), "console-ps1".into()),
        "the consoles with the most games first"
    );
    assert_eq!((s(&all[0], "trailing"), s(&all[0], "subtitle")), ("Plays here".into(), "12 games · Plays with Nestopia".into()));
    assert!(s(&all[0]["action"], "to").starts_with("/page/wittyplay-store-console?item=nes&name=NES"));
    assert_eq!(s(all.last().unwrap(), "id"), "computer-custom");
}

#[tokio::test]
async fn one_consoles_rows_hold_its_cores_and_bios() {
    let mut nes = view("nes", "NES");
    nes.short = "NES".into();
    nes.bios = vec![
        BiosFile { file: "disksys.rom".into(), for_: "Famicom Disk System".into(), required: false },
        BiosFile { file: "need.rom".into(), for_: "Boot".into(), required: true },
    ];
    nes.bios_found = vec!["disksys.rom".into()];
    let choices = CoreChoices {
        effective: "nestopia".into(),
        choice: String::new(),
        can_download: true,
        choices: vec![
            CoreChoice {
                id: "nestopia".into(),
                name: "Nestopia".into(),
                installed: true,
                source: "installed".into(),
                license: "GPL-2.0".into(),
                ..Default::default()
            },
            CoreChoice {
                id: "fceumm".into(),
                name: "FCEUmm".into(),
                license: "GPL-2.0".into(),
                can_install: true,
                recommended: true,
                ..Default::default()
            },
            CoreChoice { id: "mine".into(), name: "Mine".into(), installed: true, source: "custom".into(), ..Default::default() },
        ],
    };
    let w = world_with(Cores { views: vec![nes], choices, ..Default::default() }).await;
    let rows = w.rows(&owner(), "wittyplay.storeConsoles", json!({"console": "nes"})).await;
    let ids: Vec<String> = rows.iter().map(|r| s(r, "id")).collect();
    assert_eq!(
        ids,
        [
            "standing",
            "plays-with",
            "core-nestopia",
            "update-nestopia",
            "remove-nestopia",
            "core-fceumm",
            "install-fceumm",
            "core-mine",
            "bios-disksys.rom",
            "bios-need.rom",
            "bios-how",
            "computer-custom-nes"
        ]
    );
    let sel = &rows[1]["control"];
    assert_eq!(sel["type"], "select");
    assert_eq!(sel["options"][0], json!({"value": "", "label": "Automatically (Nestopia now)"}));
    assert_eq!(sel["options"].as_array().unwrap().len(), 3, "automatic and the two installed");
    assert_eq!(rows[1]["action"], json!({"type": "command", "op": "wittyplay.console.core", "item": "nes"}));
    assert_eq!(s(&rows[2], "trailing"), "Installed");
    assert_eq!(rows[5]["badges"], json!(["Recommended"]));
    assert_eq!(s(&rows[6], "title"), "Accept GPL-2.0 and install FCEUmm");
    assert_eq!(rows[6]["action"], json!({"type": "command", "op": "wittyplay.core.install", "item": "fceumm"}));
    assert_eq!((s(&rows[7], "trailing"), rows[7]["badges"][0].as_str()), ("Ready".into(), Some("Custom")));
    assert_eq!(
        (s(&rows[8], "trailing"), s(&rows[9], "trailing"), s(&rows[9], "icon")),
        ("Found".into(), "Needed".into(), "warning".into())
    );
    assert!(s(&rows[10], "subtitle").contains("folder named BIOS beside your NES games"));
}

#[tokio::test]
async fn a_download_shows_its_progress() {
    let mut nes = view("nes", "NES");
    nes.cores = vec!["fceumm".into()];
    let cores = Cores { views: vec![nes], progress: Mutex::new(Some((25, 100))), ..Default::default() };
    let w = world_with(cores).await;
    let all = w.rows(&owner(), "wittyplay.storeConsoles", json!({})).await;
    assert_eq!(s(&all[0], "trailing"), "Installing 25%");
}

fn emulator(id: &str) -> EmulatorEntry {
    EmulatorEntry {
        id: id.into(),
        name: format!("Emu {id}"),
        systems: vec!["snes".into(), "nes".into()],
        license: "GPL-3.0".into(),
        installable: true,
        version: "2.0".into(),
        download_bytes: 40 << 20,
        ..Default::default()
    }
}

#[tokio::test]
async fn emulator_rows_offer_what_can_be_done() {
    let w = world().await;
    let who = owner();
    let ask = Ask { params: Default::default(), offset: 0, limit: 0 };
    let c = Ctx { app: &w.app, host: &w.host, who: &who, ask: &ask };
    let mut have = emulator("b");
    have.installed = Some("1.0".into());
    have.update_available = true;
    let mut running = emulator("c");
    running.job = Some(EmulatorJob { state: "running".into(), got: 50, total: 100, phase: "downloading".into(), error: String::new() });
    let mut failed = emulator("d");
    failed.job = Some(EmulatorJob { state: "failed".into(), error: "no space".into(), ..Default::default() });
    let mut manual = emulator("e");
    manual.installable = false;
    manual.manual = Some("example.org".into());
    let rows = emulator_rows(&c, &[emulator("a"), have, running, failed, manual]);
    let ids: Vec<String> = rows.iter().map(|r| s(&serde_json::to_value(r).unwrap(), "id")).collect();
    assert_eq!(
        ids,
        [
            "emulator-a",
            "install-a",
            "emulator-b",
            "update-b",
            "remove-b",
            "emulator-c",
            "cancel-c",
            "emulator-d",
            "install-d",
            "emulator-e",
            "computer-emulator-e",
            "computer-emulators"
        ]
    );
    let r = |i: usize| serde_json::to_value(&rows[i]).unwrap();
    assert_eq!(s(&r(0), "subtitle"), "Plays SNES, NES. Licence: GPL-3.0.");
    assert_eq!(
        r(1)["action"],
        json!({"type": "command", "op": "wittyplay.emulator.install", "item": "a", "params": {"license": "GPL-3.0"}})
    );
    assert_eq!(s(&r(1), "subtitle"), "A 40 MB download. It is its authors' work, under its own licence, and runs as a separate program.");
    assert_eq!(
        (s(&r(2), "trailing"), s(&r(5), "trailing"), s(&r(7), "trailing")),
        ("Update to 2.0".into(), "50%".into(), "Didn't install".into())
    );
    assert!(s(&r(7), "subtitle").ends_with("no space"));
    assert_eq!(r(9)["trailing"], "Can't install here");
}

#[tokio::test]
async fn the_library_source_lists_games_and_consoles() {
    let w = world().await;
    let snes = w.rows(&alex(), "wittyplay.library", json!({"library": "1", "console": "snes"})).await;
    assert_eq!(snes.len(), 2, "{snes:?}");
    assert_eq!(
        (s(&snes[0], "title"), s(&snes[0], "kind"), s(&snes[0], "route")),
        ("Grown-up game".into(), "game".into(), "/game/12".into())
    );
    assert!(snes[0]["actions"].as_array().is_some_and(|a| !a.is_empty()));
    assert_eq!(w.rows(&kit(), "wittyplay.library", json!({"library": 1.0, "console": "snes"})).await.len(), 1, "only what kit may see");
    assert!(w.rows(&alex(), "wittyplay.library", json!({"library": "1", "console": "nosuch"})).await.is_empty());
    let page = w.ask_page(&alex(), "wittyplay.library", json!({"library": "1", "console": "snes"}), 0, 1).await;
    assert_eq!((page.items.len(), page.next.as_deref()), (1, Some("1")));
    let tiles = w.rows(&alex(), "wittyplay.library", json!({})).await;
    assert_eq!((s(&tiles[0], "id"), s(&tiles[1], "id")), ("nes".into(), "snes".into()), "in the console list's order");
    assert_eq!(
        (tiles[0]["count"].as_i64(), s(&tiles[0], "route"), s(&tiles[0], "kind")),
        (Some(1), "/library/1?tab=consoles".into(), "view".into())
    );
    assert_eq!(tiles[1]["count"], 2);
    for who in [Viewer::default(), Viewer { cannot: vec!["games".into()], ..alex() }] {
        assert!(w.rows(&who, "wittyplay.library", json!({"library": "1", "console": "nes"})).await.is_empty());
    }
}

#[tokio::test]
async fn a_scan_going_on_shows_before_the_host_keeps_the_games() {
    struct Scan;
    impl LibraryHooks for Scan {
        fn finding_games(&self, _user: i64) -> BoxFut<'_, Vec<GamesFinding>> {
            Box::pin(async {
                vec![GamesFinding { library: "1".into(), name: "Games".into(), found: 2, consoles: [("gba".to_string(), 2)].into() }]
            })
        }
    }
    let mut w = world().await;
    w.app.hooks.library = Arc::new(Scan);
    let tiles = w.rows(&alex(), "wittyplay.library", json!({})).await;
    let gba = tiles.iter().find(|t| s(t, "id") == "gba").expect("a console the scan has sorted games into");
    assert_eq!(
        (gba["count"].as_i64(), s(gba, "subtitle"), s(gba, "route")),
        (Some(2), "Finding games: 2 so far".into(), "/library/1?tab=consoles".into())
    );
    let cards = super::online::finding_items(&[GamesFinding { library: "1".into(), name: "Games".into(), found: 2, ..Default::default() }]);
    assert_eq!(
        (s(&json!(cards[0]), "title"), s(&json!(cards[0]), "subtitle"), s(&json!(cards[0]), "route")),
        ("Finding your games".into(), "2 found so far in Games".into(), "/library/1".into())
    );
    let (count, home) = found_consoles(&[
        GamesFinding { library: "1".into(), consoles: [("gba".to_string(), 2)].into(), ..Default::default() },
        GamesFinding { library: "2".into(), consoles: [("gba".to_string(), 5)].into(), ..Default::default() },
    ]);
    assert_eq!((count["gba"], home["gba"].as_str()), (7, "2"));
}

#[test]
fn the_filter_bar_narrows_and_sorts() {
    let f = |pairs: &[(&str, &str)]| Filtered::of(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
    let want = |sort, desc, genre: &str, min| Filtered { genre: genre.into(), min_rating: min, sort, desc };
    assert_eq!(f(&[]), want("title", false, "", 0.0));
    assert_eq!(f(&[("sort", "added")]), want("added", true, "", 0.0));
    assert_eq!(f(&[("sort", "rating"), ("genre", "Platform"), ("minRating", "7")]), want("rating", true, "Platform", 7.0));
    assert_eq!(f(&[("sort", "oldest"), ("minRating", "11")]), want("oldest", false, "", 0.0));
    assert_eq!(f(&[("sort", "newest")]), want("title", false, "", 0.0));
}

#[tokio::test]
async fn setup_refresh_photos_and_performance_rows() {
    struct Lib;
    impl LibraryHooks for Lib {
        fn refresh_state<'a>(&'a self, library: &'a str) -> BoxFut<'a, Option<RefreshState>> {
            let l = library.to_string();
            Box::pin(async move { (l == "1").then(|| RefreshState { games: 2292, words: "Up to date".into() }) })
        }
        fn game_refresh_words(&self, item: i64) -> BoxFut<'_, Option<String>> {
            Box::pin(async move { (item == 7).then(|| "Looking it up".to_string()) })
        }
        fn console_photos_on(&self) -> BoxFut<'_, bool> {
            Box::pin(async { true })
        }
        fn wikidata_on(&self) -> BoxFut<'_, bool> {
            Box::pin(async { false })
        }
    }
    let mut w = world().await;
    w.app.hooks.library = Arc::new(Lib);
    let setup = w.rows(&owner(), "wittyplay.setup", json!({})).await;
    assert_eq!((s(&setup[0], "id"), s(&setup[1], "id")), ("done".into(), "later".into()));
    assert_eq!(setup[0]["action"], json!({"type": "command", "op": "wittyplay.setup.done"}));
    w.app.set_config("setupDone", Some(&true)).unwrap();
    let setup = w.rows(&owner(), "wittyplay.setup", json!({})).await;
    assert_eq!((setup.len(), s(&setup[0], "id"), setup[0]["action"].clone()), (1, "finished".into(), json!({"type": "back"})));

    let lib = w.rows(&owner(), "wittyplay.refresh", json!({"library": "1"})).await;
    assert_eq!(s(&lib[0], "subtitle"), "All 2,292 games: titles, art, logos and details again. Edits stay.");
    assert_eq!((s(&lib[0], "trailing"), s(&lib[0]["action"], "op")), ("Up to date".into(), "wittyplay.library.refresh".into()));
    assert!(lib[0]["action"]["confirm"].is_string());
    assert!(w.rows(&owner(), "wittyplay.refresh", json!({"library": "2"})).await.is_empty());
    let one = w.rows(&owner(), "wittyplay.refresh", json!({"item": "7"})).await;
    assert_eq!(
        (s(&one[0], "trailing"), s(&one[0]["action"], "op"), s(&one[0]["action"], "item")),
        ("Looking it up".into(), "wittyplay.game.refresh".into(), "7".into())
    );
    assert!(w.rows(&owner(), "wittyplay.refresh", json!({"item": "8"})).await.is_empty());

    let photos = w.rows(&owner(), "wittyplay.consolePhotos", json!({})).await;
    assert_eq!(photos.len(), 2, "the switch, and why it does nothing");
    assert_eq!(
        (photos[0]["control"]["value"].clone(), s(&photos[0], "trailing"), s(&photos[0]["action"], "op")),
        (json!(true), "On".into(), "wittyplay.consolePhotos.off".into())
    );
    assert!(photos[0]["action"]["confirm"].is_string());
    assert_eq!(s(&photos[1], "id"), "wikidata-off");
    assert!(w.rows(&owner(), "wittyplay.performance", json!({})).await.is_empty());
}

// ---------------------------------------------------------------- the screens file (Go's ui_test)

fn screens() -> Value {
    serde_json::from_str(include_str!("../../../../screens.json")).expect("screens.json")
}

#[test]
fn screens_declare_every_source_and_command_that_is_answered() {
    let d = screens();
    let declared: Vec<String> = d["sources"].as_array().unwrap().iter().map(|s| s["type"].as_str().unwrap().to_string()).collect();
    let mut want: Vec<String> = super::NAMES.iter().map(|s| s.to_string()).collect();
    want.sort();
    let mut have = declared.clone();
    have.sort();
    assert_eq!(have, want, "screens.json and the sources registered differ");
    let routes: serde_json::Value = serde_json::from_str(include_str!("../../../../api.json")).unwrap();
    let ops: Vec<&str> = routes["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|m| m.as_object().unwrap().values())
        .filter_map(|o| o["operationId"].as_str())
        .collect();
    for c in d["commands"].as_array().unwrap() {
        let call = c["call"].as_str().unwrap();
        assert!(ops.contains(&call), "{}: no route {call}", c["op"]);
    }
}

#[test]
fn the_recent_row_is_drawn_by_device() {
    let d = screens();
    let page = d["pages"].as_array().unwrap().iter().find(|p| p["id"] == "wittyplay-online").expect("the online page");
    let tabs = page["sections"][0]["children"].as_array().unwrap();
    let recent = tabs.iter().find(|t| t["id"] == "recent").expect("the recent tab");
    let shelves: Vec<&Value> = recent["children"].as_array().unwrap().iter().filter(|c| c["component"] == "Shelf").collect();
    assert_eq!(shelves.len(), 2, "one row for a phone and one for the rest");
    let (phone, rest): (Vec<_>, Vec<_>) =
        shelves.into_iter().partition(|s| s["when"].to_string().contains("phone") && !s["when"].to_string().contains("not"));
    assert_eq!((phone.len(), rest.len()), (1, 1), "{phone:?} {rest:?}");
    for s in phone.iter().chain(rest.iter()) {
        assert_eq!(s["source"]["type"], "wittyplay.recent");
    }
    let props = |s: &Value| s["props"].to_string();
    assert!(!props(phone[0]).contains("focusGrow") && !props(phone[0]).contains("detail"), "the phone's row has no detail panel");
    assert!(props(rest[0]).contains("focusGrow") && props(rest[0]).contains("detail"), "the other row has both");
}
