// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests of the sources.
//! A fake host answers as whoever is "on"; the rooms, invites, saves, friends and profiles are the
//! play group's real state in the app, and the consoles and cores are the real ones, with core files put where an
//! administrator would.

use super::emulators::{about, join_line, list, size_words, split_line};
use super::store::{percent, standing};
use super::{Ask, Ctx, Viewer, answer_for, thousands};
use crate::api::online::{Presence, set_kids_friends, set_presence};
use crate::app::App;
use crate::consoles::ConsoleView;
use crate::play::docker::Job;
use crate::play::docker::catalog::CatalogEntry;
use crate::play::invites::GameInvite;
use crate::play::seats::SeatGame;
use crate::testhost::serve;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use witty::Problem;
use witty::host::{GetItemParams, HostApi, HostClient, Item, ItemDetail, ItemPage, Libraries, Library, ListItemsParams, User, Users};
use witty::module::SourceAnswer;

fn viewer(id: i64, admin: bool, kind: &str) -> Viewer {
    Viewer { id, admin, kind: kind.into(), cannot: vec![], limited: kind == "kids", web: false }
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
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: title.into(),
        year: Some(year),
        pictures: Some(witty::host::ItemPictures { poster: Some("p".into()), ..Default::default() }),
        fields: [("wittyplay.console".to_string(), json!(console))].into(),
        detail: Some(ItemDetail { score: Some(7.5), genres: vec!["Platform".into()], ..Default::default() }),
        ..Default::default()
    }
}

/// Games 7 (SNES), 12 (SNES, not for Kids profiles) and 13 (NES).
#[derive(Clone)]
struct Fake {
    who: Arc<AtomicI64>,
}

impl Fake {
    fn items(&self) -> Vec<Item> {
        let who = self.who.load(Ordering::SeqCst);
        let all = vec![game(7, "Star Tide", "snes", 1993), game(12, "Grown-up game", "snes", 1994), game(13, "Moth Racer", "nes", 1987)];
        all.into_iter().filter(|i| !(i.id == "12" && who == 4)).collect()
    }
}

impl HostApi for Fake {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
        self.items().into_iter().find(|i| i.id == id).ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
    }
    async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
        // As a host does: what someone watched is only for a module that asked for it in witty.json.
        let asked: Value = serde_json::from_str(include_str!("../../../../witty.json")).unwrap();
        let may = asked["permissions"].as_array().unwrap().iter().any(|p| p["capability"] == "history.read");
        if q.watched_by.is_some() && !may {
            return Err(Problem::new(403, "WM2003", "The module may not do this", "watchedBy needs the capability history.read"));
        }
        let ids: Option<Vec<String>> = q.ids.as_ref().map(|s| s.split(',').map(str::to_string).collect());
        let items = self.items().into_iter().filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id))).collect();
        Ok(ItemPage { items, next: None })
    }
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() }] })
    }
    async fn list_users(&self, (): ()) -> Result<Users, Problem> {
        let u = |id: i64, name: &str, admin| User { id: id.to_string(), name: name.into(), admin, avatar: None };
        Ok(Users { users: vec![u(1, "owner", true), u(2, "alex", false), u(3, "sam", false), u(4, "kit", false), u(6, "gus", false)] })
    }
}

struct World {
    app: App,
    host: HostClient,
    module: HostClient,
    who: Arc<AtomicI64>,
    _dir: tempfile::TempDir,
    _socks: [tempfile::TempDir; 2],
}

async fn world() -> World {
    let who = Arc::new(AtomicI64::new(2));
    let (sock, host) = serve(Fake { who: who.clone() }).await;
    // asked as the module, the server gives every game
    let (own, module) = serve(Fake { who: Arc::new(AtomicI64::new(0)) }).await;
    let dir = tempfile::tempdir().unwrap();
    let app = crate::engine::coretest::test_app(dir.path());
    crate::engine::coretest::set_card(&app, wittyplay_stream::gpu::GpuProbe { name: "A test card".into(), ..Default::default() });
    // What the module has seen of the other profiles (the owner has not been here yet).
    for (id, kind) in [(2, "adult"), (3, "adult"), (4, "kids"), (6, "guest")] {
        app.play.profiles.set(id, kind, crate::api::online::now_s());
    }
    World { app, host, module, who, _dir: dir, _socks: [sock, own] }
}

impl World {
    async fn ask(&self, v: &Viewer, name: &str, params: Value) -> SourceAnswer {
        self.ask_page(v, name, params, 0, 0).await
    }
    async fn ask_page(&self, v: &Viewer, name: &str, params: Value, offset: usize, limit: usize) -> SourceAnswer {
        self.who.store(v.id, Ordering::SeqCst);
        let ask = Ask { params: params.as_object().cloned().unwrap_or_default(), offset, limit };
        let c = Ctx { app: &self.app, host: &self.host, module: &self.module, who: v, ask: &ask };
        answer_for(&c, name).await.unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }
    async fn rows(&self, v: &Viewer, name: &str, params: Value) -> Vec<Value> {
        self.ask(v, name, params).await.items.into_iter().map(|r| serde_json::to_value(r).unwrap()).collect()
    }
}

/// Starts a game of two players for its host, as a seat book keeps it.
fn table(w: &World, session: &str, (host, host_name): (i64, &str), device: &str, (item, title): (i64, &str), open: bool) {
    let game = SeatGame { item, title: title.into(), console: String::new(), players: 2 };
    w.app.play.seats.started(session, host, host_name, device, game);
    if open {
        assert!(w.app.play.seats.set_open(session, host, true));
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
    for name in super::NAMES {
        assert!(w.ask(&nobody, name, json!({})).await.items.is_empty(), "{name}: nobody");
        assert!(w.ask(&barred, name, json!({})).await.items.is_empty(), "{name}: a profile kept from games");
    }
}

#[tokio::test]
async fn friends_rooms_the_room_and_controllers() {
    let w = world().await;
    set_kids_friends(&w.app, 4, &[2]).unwrap();
    table(&w, "s1", (3, "sam"), "Living room", (99, "Lost Tide"), false);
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
    assert!(w.app.play.seats.set_open("s1", 3, true));
    assert!(w.rows(&alex(), "wittyplay.rooms", json!({})).await.is_empty(), "a room of a game alex may not play");
    assert!(w.rows(&kit(), "wittyplay.rooms", json!({})).await.is_empty(), "a Kids profile was offered a room");

    // The host's room: the room, then a card for each player.
    let (code, _) = w.app.play.seats.invite("s1", 3).unwrap();
    let room = w.rows(&sam(), "wittyplay.room", json!({})).await;
    assert_eq!(room.len(), 3, "{room:?}");
    assert_eq!(
        (s(&room[0], "kind"), s(&room[0], "title"), s(&room[0], "tagline"), s(&room[0], "link")),
        ("view".into(), "Lost Tide".into(), code.clone(), format!("/games?join={code}"))
    );
    let ids: Vec<String> = room[0]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| format!("{}/{}/{}", s(a, "id"), s(a, "glyph"), s(&a["action"], "op")))
        .collect();
    // Opened above, so the third button closes it.
    assert_eq!(ids, ["play/a/", "invite/x/wittyplay:room.invite", "close/y/wittyplay:room.close"]);
    assert_eq!(room[0]["actions"][0]["action"], json!({"type": "play", "item": "99"}));
    assert_eq!(
        (s(&room[1], "kind"), s(&room[1], "title"), s(&room[1], "subtitle"), room[1]["badges"][0].as_str()),
        ("person".into(), "sam".into(), "Host".into(), Some("P1"))
    );
    assert_eq!(
        (s(&room[2], "title"), s(&room[2], "subtitle"), room[2]["badges"][0].as_str()),
        ("Waiting…".into(), "Free".into(), Some("Free"))
    );
    assert_eq!(w.app.play.seats.join_open("s1", 2, "alex").unwrap().seat, 1);
    // The host can move who joined, or take them out; alex has no such buttons.
    let host = w.rows(&sam(), "wittyplay.room", json!({})).await;
    let does: Vec<(String, Value)> =
        host[2]["actions"].as_array().unwrap().iter().map(|a| (s(a, "id"), a["action"]["params"].clone())).collect();
    assert_eq!(does, [("watch".into(), json!({"user": "2", "seat": -1})), ("remove".into(), json!({"user": "2"}))]);
    w.app.play.seats.assign("s1", 3, 2, -1).unwrap();
    let host = w.rows(&sam(), "wittyplay.room", json!({})).await;
    assert_eq!((s(&host[3], "title"), s(&host[3], "subtitle")), ("alex".into(), "Watching".into()));
    assert_eq!(host[3]["actions"][0]["action"]["params"], json!({"user": "2", "seat": 1}));
    w.app.play.seats.assign("s1", 3, 2, 1).unwrap();
    let room = w.rows(&alex(), "wittyplay.room", json!({})).await;
    assert_eq!(room.len(), 3);
    assert!(room[2].get("actions").is_none(), "alex could move people");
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
        ("wittyplay:room.leave".into(), "b".into(), "2".into())
    );
    let pads = w.rows(&alex(), "wittyplay.controllers", json!({})).await;
    assert_eq!((s(&pads[0], "subtitle"), s(&pads[1], "subtitle")), ("sam · Living room".into(), "alex".into()));
    let stranger = viewer(5, false, "kids");
    assert!(w.rows(&stranger, "wittyplay.room", json!({})).await.is_empty(), "a room kira isn't in");
    assert!(w.rows(&stranger, "wittyplay.controllers", json!({})).await.is_empty());
}

#[tokio::test]
async fn invites_come_with_accept_and_decline() {
    let w = world().await;
    table(&w, "s1", (3, "sam"), "TV", (7, "Star Tide"), false);
    let sent = w.app.play.invites.send(GameInvite {
        from: 3,
        from_name: "sam".into(),
        to: 2,
        session: "s1".into(),
        item: 7,
        title: "Star Tide".into(),
        ..Default::default()
    });
    let rows = w.rows(&alex(), "wittyplay.invites", json!({})).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (s(&rows[0], "id"), s(&rows[0], "title"), s(&rows[0], "subtitle")),
        (format!("invite-{}", sent.id), "sam invites you to play".into(), "Star Tide".into())
    );
    assert_eq!(rows[0]["action"], json!({"type": "command", "op": "wittyplay:invite.accept", "item": sent.id}));
    assert_eq!(s(&rows[0]["actions"][1]["action"], "op"), "wittyplay:invite.decline");
    // An invite to a game that ended is no invite.
    w.app.play.seats.ended("s1");
    assert!(w.rows(&alex(), "wittyplay.invites", json!({})).await.is_empty());
}

#[tokio::test]
async fn memories_list_only_games_the_profile_may_see() {
    let w = world().await;
    let keep = |item: i64| std::fs::create_dir_all(w.app.save_dir(2, item).unwrap()).unwrap();
    keep(99);
    // Item 99 isn't a game alex may open, so it gives nothing.
    assert!(w.rows(&alex(), "wittyplay.memories", json!({})).await.is_empty());
    keep(7);
    let shots = w.app.save_dir(2, 7).unwrap().join("shots"); // where do_keep_screenshot puts them
    std::fs::create_dir_all(&shots).unwrap();
    std::fs::write(shots.join("1794460000000000000.png"), b"png").unwrap();
    let got = w.rows(&alex(), "wittyplay.memories", json!({})).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((s(&got[0], "kind"), s(&got[0], "title"), got[0]["badges"][0].as_str()), ("photo".into(), "Star Tide".into(), Some("Shot")));
    assert_eq!(got[0]["images"]["backdrop"], "/api/v2/modules/wittyplay/games/7/shots/1794460000000000000.png");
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
        .execute("UPDATE wittyplay_game_meta SET plays = 3, last_played = 86400 WHERE user_id = 2 AND item_id = 7", [])
        .unwrap();
    let mem = w.rows(&alex(), "wittyplay.memories", json!({})).await;
    assert!(mem.is_empty(), "no folder for the game yet");
    // A save in slot 3, with its picture, in the person's own folder for the game.
    let dir = w.app.save_dir(2, 7).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let name = wittyplay_stream::control::slot_name(3).unwrap();
    std::fs::write(dir.join(format!("{name}.state")), b"state").unwrap();
    std::fs::write(dir.join(format!("{name}.png")), b"png").unwrap();
    let recent = w.rows(&alex(), "wittyplay.recent", json!({})).await;
    assert_eq!(recent.len(), 1, "{recent:?}");
    let r = &recent[0];
    assert_eq!(
        (s(r, "kind"), r["badges"][0].as_str(), s(r, "route"), s(r, "console")),
        ("game".into(), Some("16-bit"), "/game/7".into(), "SNES".into()),
        "one press plays it"
    );
    assert_eq!(r["images"]["poster"], "/api/v2/pictures/p");
    let last = super::online::saved_words(86400);
    assert_eq!(s(r, "subtitle"), format!("SNES · 16-bit classics · 1 to 2 players · Played 3 times, last {last} · Save state 3 ready"));
    assert_eq!(super::online::played_words(1, 0), "Played once");
    let acts = r["actions"].as_array().unwrap();
    assert_eq!(
        (s(&acts[0], "label"), s(&acts[0]["action"], "to"), s(&acts[1]["action"], "to")),
        ("Play".into(), "/game/7".into(), "/item/7".into()),
        "no automatic save to resume from"
    );
    // Nothing played: the classics, oldest era first, then by title.
    let classics = w.rows(&kit(), "wittyplay.recent", json!({})).await;
    assert_eq!(classics.len(), 2, "{classics:?}");
    assert_eq!(
        (s(&classics[0], "title"), s(&classics[1], "title"), s(&classics[0]["actions"][0], "label")),
        ("Moth Racer".into(), "Star Tide".into(), "Play".into())
    );
    assert_eq!(s(&classics[0], "subtitle"), "NES · 8-bit classics · 1 to 2 players");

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
    assert_eq!(saves[0]["images"]["backdrop"], "/api/v2/modules/wittyplay/games/7/saves/3/thumb");
    assert_eq!(w.rows(&alex(), "wittyplay.saveStates", json!({"item": 7})).await.len(), 1, "the item as a number");
    assert!(w.rows(&kit(), "wittyplay.saveStates", json!({"item": "12"})).await.is_empty(), "saves of a game kit may not see");

    // An open room of it, for the other adult to join with no code.
    table(&w, "room1", (2, "alex"), "TV", (7, "Star Tide"), true);
    let rooms = w.rows(&sam(), "wittyplay.rooms", json!({})).await;
    assert_eq!(rooms.len(), 1, "{rooms:?}");
    assert_eq!(
        (s(&rooms[0], "id"), s(&rooms[0], "title"), s(&rooms[0], "subtitle")),
        ("room1".into(), "Star Tide · 1 of 2".into(), "Shared · alex".into())
    );
    let a = rooms[0]["actions"].as_array().unwrap();
    assert_eq!(
        (a.len(), s(&a[0], "glyph"), s(&a[0]["action"], "op"), s(&a[0]["action"], "item")),
        (1, "a".into(), "wittyplay:room.join".into(), "room1".into())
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
    let w = world().await;
    set_kids_friends(&w.app, 4, &[2]).unwrap();
    table(&w, "s1", (2, "alex"), "TV", (7, "Star Tide"), false);
    let out = w.app.play.invites.send(GameInvite { from: 2, to: 4, session: "s1".into(), ..Default::default() });
    let f = w.rows(&alex(), "wittyplay.friends", json!({})).await;
    let by = |name: &str| f.iter().find(|r| s(r, "title") == name).unwrap().clone();
    let sam_row = by("sam");
    assert_eq!(s(&sam_row["actions"][0], "label"), "Invite to Star Tide");
    assert_eq!(sam_row["actions"][0]["action"], json!({"type": "command", "op": "wittyplay:friend.invite", "item": "3"}));
    let kit_row = by("kit");
    assert_eq!(s(&kit_row["actions"][0], "label"), "Cancel the invite");
    assert_eq!(s(&kit_row["actions"][0]["action"], "item"), out.id);
    assert!(kit_row["badges"].as_array().unwrap().contains(&json!("Invited")));
}

#[tokio::test]
async fn privacy_and_kids_friends() {
    let w = world().await;
    set_presence(&w.app, 2, Presence { playing: false, online: true }).unwrap();
    let rows = w.rows(&alex(), "wittyplay.privacy", json!({})).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (s(&rows[0]["control"], "name"), rows[0]["control"]["value"].clone(), rows[1]["control"]["value"].clone()),
        ("sharePlaying".into(), json!(false), json!(true))
    );
    assert!(rows[0]["control"].get("disabled").is_none());
    let rows = w.rows(&gus(), "wittyplay.privacy", json!({})).await;
    assert!(rows[0]["control"]["disabled"] == true && rows[0]["control"]["value"] == false && !s(&rows[0]["control"], "why").is_empty());

    set_kids_friends(&w.app, 4, &[2]).unwrap();
    let rows = w.rows(&owner(), "wittyplay.kidsFriends", json!({"user": "4"})).await;
    let by = |n: &str| rows.iter().find(|r| s(r, "title") == n).unwrap().clone();
    // Every profile but kit itself and the guest.
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        (s(&by("alex"), "trailing"), by("alex")["control"]["value"].clone(), s(&by("sam"), "trailing")),
        ("Approved".into(), json!(true), "Not approved".into())
    );
    let act = &by("sam")["action"];
    assert_eq!((s(act, "op"), s(act, "item")), ("wittyplay:kids.friends".into(), "4".into()));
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
    crate::engine::coretest::put_cores(&w.app, &["fceumm"]);
    let all = w.ask_page(&alex(), "wittyplay.consoles", json!({"only": "all"}), 0, 5).await;
    assert_eq!(all.items.len(), 5);
    assert_eq!(
        (all.items[0]["id"].as_str(), all.items[0]["subtitle"].as_str(), all.items[0]["route"].as_str()),
        (Some("nes"), Some("On FCEUmm · 1983 to 1995 · Cartridge"), Some("/settings/games-support"))
    );
    assert_eq!(all.items[1]["badges"][1], "Not yet", "after its era");
    assert!(all.next.is_some() && all.total.unwrap() > 5);
    let only = w.ask(&alex(), "wittyplay.consoles", json!({"only": "ready"})).await;
    assert_eq!(only.items.len(), 1);
}

// ---------------------------------------------------------------- the store

fn view(id: &str, name: &str) -> ConsoleView {
    let console = wittyplay_core::consoles::Console { id: id.into(), name: name.into(), short: name.into(), ..Default::default() };
    ConsoleView { console, ..Default::default() }
}

fn core(id: &str, name: &str) -> wittyplay_cores::Core {
    wittyplay_cores::Core { id: id.into(), name: name.into(), ..Default::default() }
}

#[test]
fn a_console_says_whether_it_plays_here() {
    let mut v = view("nes", "NES");
    v.ready = true;
    v.installed = vec![core("nestopia", "Nestopia")];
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
    assert_eq!(standing(&view("y", "Y")), ("Needs a download".into(), "One small free program plays its games. Set it up once.".into()));
    assert_eq!((percent(42, 100), percent(500, 100), percent(1, 0)), ("42%".into(), "99%".into(), "Downloading".into()));
    assert_eq!((size_words(0), size_words(5 << 20)), (String::new(), "A 5 MB download. ".into()));
    assert_eq!(thousands(2292), "2,292");
}

#[tokio::test]
async fn the_consoles_rows_say_where_each_stands() {
    let w = world().await;
    crate::engine::coretest::put_cores(&w.app, &["fceumm"]);
    let all = w.rows(&owner(), "wittyplay.storeConsoles", json!({})).await;
    let at = |id: &str| all.iter().find(|r| s(r, "id") == id).unwrap_or_else(|| panic!("no row {id}"));
    assert_eq!(
        (s(&all[0], "id"), s(&all[1], "id")),
        ("console-snes".into(), "console-nes".into()),
        "the consoles with the most games first"
    );
    assert_eq!(s(&all[0], "trailing"), "Needs a download");
    assert!(s(&all[0], "subtitle").starts_with("2 games · "), "{}", all[0]);
    let nes = at("console-nes");
    assert_eq!(s(nes, "trailing"), "Plays here");
    assert!(s(nes, "subtitle").starts_with("1 game · Plays with "), "{nes}");
    assert!(s(&nes["action"], "to").starts_with("/page/wittyplay-store-console?item=nes&name="));
    assert_eq!(s(all.last().unwrap(), "id"), "custom");
}

#[tokio::test]
async fn one_consoles_rows_hold_its_cores_and_bios() {
    let w = world().await;
    crate::engine::coretest::put_cores(&w.app, &["fceumm"]);
    let rows = w.rows(&owner(), "wittyplay.storeConsoles", json!({"console": "nes"})).await;
    let ids: Vec<String> = rows.iter().map(|r| s(r, "id")).collect();
    assert_eq!(ids[..2], ["standing", "plays-with"]);
    assert_eq!(ids.last().map(String::as_str), Some("custom"));
    for want in ["core-fceumm", "update-fceumm", "remove-fceumm"] {
        assert!(ids.iter().any(|i| i == want), "{want} in {ids:?}");
    }
    let sel = &rows[1]["control"];
    assert_eq!(sel["type"], "select");
    assert!(s(&sel["options"][0], "label").starts_with("Automatically ("), "{sel}");
    assert_eq!(rows[1]["action"], json!({"type": "command", "op": "wittyplay:console.core", "item": "nes"}));
    let fceumm = rows.iter().find(|r| s(r, "id") == "core-fceumm").unwrap();
    assert_eq!(s(fceumm, "trailing"), "Installed");
    assert!(rows.iter().any(|r| s(r, "id").starts_with("bios-") == (s(r, "id") != "bios-how")), "BIOS rows are real");
    assert!(w.rows(&owner(), "wittyplay.storeConsoles", json!({"console": "nosuch"})).await.is_empty());
}

fn emulator(id: &str) -> CatalogEntry {
    CatalogEntry {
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
    let c = Ctx { app: &w.app, host: &w.host, module: &w.module, who: &who, ask: &ask };
    let mut have = emulator("b");
    have.installed = Some(crate::play::docker::catalog::InstalledJson { version: "1.0".into(), ..Default::default() });
    have.update_available = true;
    let mut running = emulator("c");
    running.job = Some(Job { state: "running".into(), got: 50, total: 100, phase: "downloading".into(), ..Default::default() });
    let mut failed = emulator("d");
    failed.job = Some(Job { state: "failed".into(), error: "no space".into(), ..Default::default() });
    let mut manual = emulator("e");
    manual.installable = false;
    manual.manual = Some(crate::play::docker::catalog::ManualSummary { download: "example.org".into(), notes: String::new() });
    let all = [emulator("a"), have, running, failed, manual];
    let ids = |rows: &[super::Row]| -> Vec<String> { rows.iter().map(|r| r["id"].as_str().unwrap_or("").into()).collect() };
    let rows = list(&c, &all);
    assert_eq!(ids(&rows), ["emulator-a", "emulator-b", "emulator-c", "emulator-d", "emulator-e", "host", "programs"]);
    assert_eq!(rows[0]["subtitle"], "Plays SNES, NES. License: GPL-3.0.");
    let ends: Vec<&str> = rows[..5].iter().map(|r| r["trailing"].as_str().unwrap()).collect();
    assert_eq!(ends, ["Not installed", "Update to 2.0", "50%", "Didn't install", "Add it yourself"]);

    let one = |n: usize| about(&c, &all[n]);
    assert_eq!(ids(&one(0)), ["emulator-a", "install-a"]);
    assert_eq!(ids(&one(1)), ["emulator-b", "update-b", "remove-b", "settings-b"]);
    assert_eq!(ids(&one(2)), ["emulator-c", "cancel-c"]);
    assert_eq!(ids(&one(3)), ["emulator-d", "install-d"]);
    assert_eq!(ids(&one(4)), ["emulator-e", "get-e", "program-e", "find-e"]);
    let action = one(0)[1]["action"].clone();
    assert_eq!((&action["op"], &action["params"]), (&json!("wittyplay:emulator.install"), &json!({"license": "GPL-3.0"})));
    // What it is and its license are read before any download, a first one or an update.
    for asked in [&action["confirm"], &one(1)[1]["action"]["confirm"]] {
        let asked = asked.as_str().unwrap();
        assert!(asked.contains("License: GPL-3.0.") && asked.contains("your own use"), "{asked}");
    }
    assert!(one(3)[0]["subtitle"].as_str().unwrap().ends_with("no space"));
}

/// A command line keeps its words, whatever is in them, when it is shown and read back.
#[test]
fn a_command_line_reads_back() {
    let args: Vec<String> = ["--fullscreen", "{game}", "a b", "it's", ""].map(String::from).to_vec();
    assert_eq!(split_line(&join_line(&args)), args);
    assert_eq!(split_line("  a   \"b c\" "), ["a", "b c"]);
}

/// How emulators run, programs of an administrator's own and custom cores are nobody else's to see.
#[tokio::test]
async fn setting_the_server_up_is_an_administrators() {
    let w = world().await;
    for name in super::NAMES.iter().filter(|n| super::STORE.contains(n)) {
        for show in ["", "form", "settings", "playing", "consoles"] {
            assert!(w.rows(&kit(), name, json!({"show": show})).await.is_empty(), "{name} {show}");
        }
    }
    assert!(w.rows(&kit(), "wittyplay.emulatorSettings", json!({"item": "a", "for": "server"})).await.is_empty());
}

#[tokio::test]
async fn the_library_source_lists_games_and_consoles() {
    let w = world().await;
    let snes = w.rows(&alex(), "wittyplay.library", json!({"library": "1", "console": "snes"})).await;
    assert_eq!(snes.len(), 2, "{snes:?}");
    assert_eq!(
        (s(&snes[0], "title"), s(&snes[0], "kind"), s(&snes[0], "route")),
        ("Grown-up game".into(), "game".into(), "/item/12".into())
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
        (Some(1), "/page/wittyplay-console?item=nes&name=Nintendo+Entertainment+System".into(), "view".into())
    );
    assert_eq!(tiles[1]["count"], 2);
    for who in [Viewer::default(), Viewer { cannot: vec!["games".into()], ..alex() }] {
        assert!(w.rows(&who, "wittyplay.library", json!({"library": "1", "console": "nes"})).await.is_empty());
    }
}

#[tokio::test]
async fn setup_refresh_photos_and_performance_rows() {
    let w = world().await;
    // Two games of library 1 wait for their details; the real worker's state says so.
    for (id, file) in [(7, "snes/a.sfc"), (12, "snes/b.sfc")] {
        w.app
            .enqueue_game(&crate::details::Enqueued {
                item_id: id,
                library_id: 1,
                console: "snes".into(),
                title: format!("Game {id}"),
                files: vec![file.into()],
                ..Default::default()
            })
            .unwrap();
    }
    crate::api::library::photos::set_console_photos(&w.app, true, 1).unwrap();
    w.app.set_config("wikidata", Some(&false)).unwrap();
    let setup = w.rows(&owner(), "wittyplay.setup", json!({})).await;
    assert_eq!((s(&setup[0], "id"), s(&setup[1], "id")), ("done".into(), "later".into()));
    // Done waits for the choice about looking games up online, which its own rows ask for.
    assert!(setup[0].get("action").is_none() && setup[1].get("action").is_some(), "{setup:?}");
    let choice = w.rows(&owner(), "wittyplay.onlineLookups", json!({"choose": true})).await;
    assert_eq!(choice.iter().map(|r| s(r, "id")).collect::<Vec<_>>(), ["online-yes", "online-no"]);
    crate::online::set_online(&w.app, false).unwrap();
    assert_eq!(w.rows(&owner(), "wittyplay.onlineLookups", json!({"choose": true})).await.len(), 1, "then the switch");
    let setup = w.rows(&owner(), "wittyplay.setup", json!({})).await;
    for (row, op) in setup.iter().zip(["setup.done", "setup.skip"]) {
        assert_eq!(row["action"], json!({"type": "command", "op": op, "params": {"module": "wittyplay", "step": "games"}}));
    }

    let off = w.rows(&owner(), "wittyplay.refresh", json!({"library": "1"})).await;
    assert_eq!((s(&off[1], "trailing"), off[1].get("action")), ("Off".into(), None));
    crate::online::set_online(&w.app, true).unwrap();
    let lib = w.rows(&owner(), "wittyplay.refresh", json!({"library": "1"})).await;
    assert_eq!((lib.len(), s(&lib[0], "id"), s(&lib[1], "id")), (2, "review".into(), "refresh".into()));
    assert_eq!(s(&lib[1], "subtitle"), "All 2 games: titles, art, logos and details again. Edits stay.");
    assert_eq!((s(&lib[1], "trailing"), s(&lib[1]["action"], "op")), ("Looking up 0 of 2".into(), "wittyplay:library.refresh".into()));
    assert!(lib[1]["action"]["confirm"].is_string());
    let none = w.rows(&owner(), "wittyplay.refresh", json!({"library": "2"})).await;
    assert_eq!((none.len(), s(&none[0], "id")), (1, "review".into()), "without games there is nothing to look up");
    let one = w.rows(&owner(), "wittyplay.refresh", json!({"item": "7"})).await;
    assert_eq!(
        (s(&one[0], "trailing"), s(&one[0]["action"], "op"), s(&one[0]["action"], "item")),
        ("Looking it up".into(), "wittyplay:game.refresh".into(), "7".into())
    );
    assert!(w.rows(&owner(), "wittyplay.refresh", json!({"item": "8"})).await.is_empty(), "a game WittyPlay doesn't know");

    let photos = w.rows(&owner(), "wittyplay.consolePhotos", json!({})).await;
    assert_eq!(photos.len(), 2, "the switch, and why it does nothing");
    assert_eq!(
        (photos[0]["control"]["value"].clone(), s(&photos[0], "trailing"), s(&photos[0]["action"], "op")),
        (json!(true), "On".into(), "wittyplay:consolePhotos.off".into())
    );
    assert!(photos[0]["action"]["confirm"].is_string());
    assert_eq!(s(&photos[1], "id"), "wikidata-off");
    let profiles = w.rows(&owner(), "wittyplay.performance", json!({})).await;
    let ids: Vec<String> = profiles.iter().map(|r| s(r, "id")).collect();
    assert_eq!((ids.first().map(String::as_str), ids.last().map(String::as_str)), (Some("profile-lightest"), Some("profile-why")));
    assert_eq!(profiles.iter().filter(|r| s(r, "trailing").starts_with("In use")).count(), 1, "one is in use");
    assert_eq!(profiles[0]["action"], json!({"type": "command", "op": "wittyplay:performance.set", "item": "lightest"}));
}

// ---------------------------------------------------------------- the screens file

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
    // Every command is run by the module's own uiCommand: none names a route or a body.
    let mut commands: Vec<String> = Vec::new();
    for c in d["commands"].as_array().unwrap() {
        let op = c["op"].as_str().unwrap();
        for k in ["call", "method", "path", "body"] {
            assert!(c.get(k).is_none(), "{op} has a {k}");
        }
        commands.push(op.strip_prefix("wittyplay:").unwrap_or_else(|| panic!("{op} is not wittyplay:<name>")).to_string());
    }
    commands.sort();
    let mut registered: Vec<String> = crate::api::commands::NAMES.iter().map(|s| s.to_string()).collect();
    registered.sort();
    assert_eq!(commands, registered, "screens.json and the commands registered differ");
}

/// A page or an item runs only commands that are WittyPlay's own and declared.
#[test]
fn every_command_a_page_uses_is_declared() {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if k == "op"
                        && let Some(s) = x.as_str()
                    {
                        out.push(s.to_string());
                    }
                    walk(x, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let d = screens();
    let mut used = Vec::new();
    for k in ["pages", "inserts", "presets", "navigation"] {
        walk(&d[k], &mut used);
    }
    let declared: Vec<&str> = d["commands"].as_array().unwrap().iter().map(|c| c["op"].as_str().unwrap()).collect();
    for op in used {
        assert!(["refresh", "selectTab", "library.scan"].contains(&op.as_str()) || declared.contains(&op.as_str()), "{op} is not declared");
    }
}

/// A console's page says, for each BIOS file, what it is for and whether a game starts without it.
#[tokio::test]
async fn a_consoles_bios_rows_say_what_each_file_is_for() {
    let w = world().await;
    let mut seen = 0;
    for console in ["nes", "ps1", "gba"] {
        let c = wittyplay_core::consoles::by_id(console).unwrap();
        let rows = w.rows(&owner(), "wittyplay.storeConsoles", json!({ "console": console })).await;
        for b in &c.bios {
            let row = rows.iter().find(|r| s(r, "id") == format!("bios-{}", b.file)).unwrap_or_else(|| panic!("no row for {}", b.file));
            assert_eq!(s(row, "title"), format!("BIOS: {}", b.file));
            assert_eq!(s(row, "subtitle"), format!("Not found yet. {}", b.for_), "{}", b.file);
            assert!(!b.for_.is_empty(), "{}", b.file);
            assert_eq!(s(row, "trailing"), if b.required { "Needed" } else { "Optional" }, "{}", b.file);
            seen += 1;
        }
    }
    assert!(seen > 3, "{seen}");
}

/// A page with no game to list yet says how far the scan has got, and nothing once it has ended.
#[tokio::test]
async fn a_scan_shows_until_there_are_games() {
    let w = world().await;
    let v = Viewer { id: 3, kind: "adult".into(), ..Default::default() };
    w.app.scans.on_progress(&json!({"library": "1", "scan": "s"}));
    w.app.scans.note_games("1", ["snes", "nes"]);
    let rows = w.rows(&v, "wittyplay.recent", json!({})).await;
    assert!(rows.iter().all(|r| r["kind"] == "game"), "with games to show, the scan isn't said: {rows:?}");
    let ask = Ask { params: Default::default(), offset: 0, limit: 0 };
    let c = Ctx { app: &w.app, host: &w.host, module: &w.module, who: &v, ask: &ask };
    let rows = super::scanning_cards(&c, "").await.unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!((&rows[0]["title"], &rows[0]["subtitle"]), (&json!("Scanning Games"), &json!("2 games found so far")));
    // A console with nothing listed yet shows with what is found so far.
    w.app.scans.note_games("1", ["gba", "gba"]);
    let rows = w.rows(&v, "wittyplay.library", json!({})).await;
    let gba = rows.iter().find(|r| r["id"] == "gba").unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!(gba["subtitle"], "2 games so far · 2001 to 2010 · Handheld cartridge");
    assert!(rows.iter().all(|r| r["id"] == "gba" || !r["subtitle"].as_str().unwrap().contains("so far")), "{rows:?}");
    w.app.scans.on_finished(&json!({"library": "1", "scan": "s"}));
    assert!(w.rows(&v, "wittyplay.library", json!({})).await.iter().all(|r| r["id"] != "gba"));
}

#[tokio::test]
async fn series_shelves_and_what_a_person_keeps() {
    let w = world().await;
    let all = w.rows(&alex(), "wittyplay.library", json!({"show": "seriesList"})).await;
    for series in all {
        let games = w.rows(&alex(), "wittyplay.library", json!({"show": "ofSeries", "series": series["id"]})).await;
        assert!(games.len() > 1, "a series shelf holds at least two games");
    }
    assert!(w.rows(&alex(), "wittyplay.library", json!({"show": "ofSeries"})).await.is_empty());
}
