// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The pages of `screens.json`, from the screen down: each test opens a page as an app does (the server's own
//! renderer, asking this module's sources with what the page gives them), reads what a person would see, presses what
//! they would press, and runs the command that names.

use super::{Ask, Ctx, NAMES, Viewer, answer_for};
use crate::api::commands;
use crate::app::App;
use crate::play::invites::GameInvite;
use crate::play::seats::SeatGame;
use crate::testhost::serve;
use crate::web::Who;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use witty::Problem;
use witty::host::{
    Allowed, AllowedRequest, GetItemParams, HostApi, HostClient, Item, ItemDetail, ItemPage, ItemPictures, Libraries, Library,
    ListItemsParams, User, Users,
};
use witty::module::CommandRequest;
use witty::web::IntoResponse;
use witty_screens::{
    Each, Facet, ModuleSet, ModuleUi, RenderContext, Resolver, SourceError, SourceRequest, SourceResult, profile_for, render,
    render_navigation, render_section,
};

const FORMS: [(&str, &str); 5] = [("web", "web"), ("tvos", "tv"), ("ios", "phone"), ("android", "tablet"), ("desktop", "desktop")];

fn viewer(id: i64, admin: bool, kind: &str) -> Viewer {
    Viewer { id, admin, kind: kind.into(), cannot: vec![], limited: kind == "kids", web: false }
}
fn owner() -> Viewer {
    viewer(1, true, "adult")
}
fn alex() -> Viewer {
    viewer(2, false, "adult")
}
fn kit() -> Viewer {
    viewer(4, false, "kids")
}

fn game(id: i64, title: &str, console: &str, year: i64, score: f64, genre: &str) -> Item {
    Item {
        id: id.to_string(),
        library: "1".into(),
        kind: "game".into(),
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: title.into(),
        year: Some(year),
        added: format!("2026-01-{id:02}T00:00:00Z").parse().ok(),
        pictures: Some(ItemPictures { poster: Some(format!("p{id}")), ..Default::default() }),
        fields: [("wittyplay.console".to_string(), json!(console))].into(),
        detail: Some(ItemDetail { score: Some(score), genres: vec![genre.into()], ..Default::default() }),
        ..Default::default()
    }
}

/// The server: five games of two consoles, one of them kept from Kids profiles. It counts what it is asked for.
#[derive(Clone)]
struct Server {
    who: Arc<AtomicI64>,
    lists: Arc<AtomicUsize>,
}

impl Server {
    fn items(&self) -> Vec<Item> {
        let all = vec![
            game(7, "Star Tide", "snes", 1993, 7.5, "Platform"),
            game(8, "Star Tide II", "snes", 1995, 8.5, "Platform"),
            game(12, "Grown-up Game", "snes", 1994, 9.0, "Action"),
            game(13, "Moth Racer", "nes", 1987, 6.0, "Racing"),
            game(14, "Ant Farmer", "nes", 1989, 5.0, "Platform"),
        ];
        all.into_iter().filter(|i| !(i.id == "12" && self.who.load(Ordering::SeqCst) == 4)).collect()
    }
}

impl HostApi for Server {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
        self.items().into_iter().find(|i| i.id == id).ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
    }
    async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        let ids: Option<Vec<String>> = q.ids.as_ref().map(|s| s.split(',').map(str::to_string).collect());
        let items = self.items().into_iter().filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id))).collect();
        Ok(ItemPage { items, next: None })
    }
    async fn items_allowed(&self, (): (), q: AllowedRequest) -> Result<Allowed, Problem> {
        let seen: Vec<String> = self.items().into_iter().map(|i| i.id).collect();
        Ok(Allowed { allowed: q.items.iter().map(|i| seen.contains(i)).collect() })
    }
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() }] })
    }
    async fn read_upload(&self, (): (), _: witty::web::HeaderMap, id: String) -> Result<witty::web::Response, Problem> {
        let long = vec![0u8; crate::api::background::MAX_BACKGROUND_BYTES + 1];
        match id.as_str() {
            "picture" => Ok(([("content-type", "image/png")], a_picture()).into_response()),
            "letter" => Ok(([("content-type", "text/plain")], "Dear reader").into_response()),
            "long" => Ok(([("content-type", "image/png")], long).into_response()),
            _ => Err(Problem::new(404, "WM4001", "no such upload", "")),
        }
    }
    async fn list_users(&self, (): ()) -> Result<Users, Problem> {
        let u = |id: i64, name: &str, admin| User { id: id.to_string(), name: name.into(), admin, avatar: None };
        Ok(Users { users: vec![u(1, "owner", true), u(2, "alex", false), u(3, "sam", false), u(4, "kit", false)] })
    }
}

fn a_picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(64, 48).write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

struct World {
    app: App,
    host: HostClient,
    module: HostClient,
    server: Server,
    ui: ModuleUi,
    _dirs: Vec<tempfile::TempDir>,
}

fn screens() -> ModuleUi {
    serde_json::from_str(include_str!("../../../../screens.json")).expect("screens.json is a module's screens")
}

async fn world() -> World {
    let server = Server { who: Arc::new(AtomicI64::new(2)), lists: Arc::default() };
    let (a, host) = serve(server.clone()).await;
    // asked as the module, the server gives every game
    let (b, module) = serve(Server { who: Arc::new(AtomicI64::new(0)), lists: Arc::default() }).await;
    let dir = tempfile::tempdir().unwrap();
    let app = crate::engine::coretest::test_app(dir.path());
    crate::engine::coretest::set_card(&app, wittyplay_stream::gpu::GpuProbe { name: "A test card".into(), ..Default::default() });
    for (id, kind) in [(2, "adult"), (3, "adult"), (4, "kids")] {
        app.play.profiles.set(id, kind, crate::api::online::now_s());
    }
    World { app, host, module, server, ui: screens(), _dirs: vec![dir, a, b] }
}

/// Someone at a page: what the server's renderer asks for is answered by this module's own sources.
struct At<'a> {
    app: &'a App,
    host: &'a HostClient,
    module: &'a HostClient,
    who: &'a Viewer,
    subject: Value,
}

impl Resolver for At<'_> {
    fn items(&self, req: &SourceRequest) -> Result<SourceResult, SourceError> {
        let name = req.source["type"].as_str().unwrap_or("").to_string();
        if !name.starts_with("wittyplay.") {
            return Ok(SourceResult::default());
        }
        assert!(NAMES.contains(&name.as_str()), "a page asks for {name}, which isn't answered");
        let mut params: Map<String, Value> = req.source.iter().filter(|(k, _)| *k != "type").map(|(k, v)| (k.clone(), v.clone())).collect();
        if !req.filter.is_empty() {
            params.insert("filter".into(), json!(req.filter));
        }
        let own = params.get("limit").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
        let ask = Ask { params, offset: req.offset, limit: req.limit.min(own) };
        let c = Ctx { app: self.app, host: self.host, module: self.module, who: self.who, ask: &ask };
        let got = tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(answer_for(&c, &name)));
        let got = got.map_err(|e| SourceError::Failed(format!("{name}: {}", e.message)))?;
        // an item with a field the screens don't have is refused here, as the server refuses it
        let items = got.items.into_iter().map(|r| serde_json::from_value(json!(r)).unwrap_or_else(|e| panic!("{name}: {e}: {r:?}")));
        Ok(SourceResult { items: items.collect(), more: got.next.is_some(), total: got.total.unwrap_or(0) as usize, ..Default::default() })
    }
    fn each(&self, _: &str, _: &[String], _: usize) -> Result<Vec<Each>, SourceError> {
        Ok(vec![])
    }
    fn subject(&self) -> Result<witty_screens::Item, SourceError> {
        serde_json::from_value(self.subject.clone()).map_err(|_| SourceError::NotFound)
    }
    fn seasons(&self, _: &str) -> Result<Vec<witty_screens::Item>, SourceError> {
        Ok(vec![])
    }
    fn facets(&self, _: &str, _: &[String]) -> Result<Vec<Facet>, SourceError> {
        Ok(vec![])
    }
}

/// Opens a route such as `/page/wittyplay-console?item=nes&name=NES` on a kind of device, with everything past its
/// first screens loaded too, and gives the page as the app gets it.
fn open_on(at: &At<'_>, ui: &ModuleUi, (platform, form): (&str, &str), route: &str) -> Value {
    let (path, query) = route.split_once('?').unwrap_or((route, ""));
    let mut params: BTreeMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.replace('+', " ").replace("%20", " ")))
        .collect();
    let mut vars = BTreeMap::new();
    for k in ["item", "name", "of"] {
        if let Some(v) = params.remove(k) {
            vars.insert(k.to_string(), v);
        }
    }
    // How this person chose to see the games, which the server keeps with their account.
    let view = params.remove("look").map(|way| ["all-games", "games"].map(|grid| (grid.to_string(), way.clone())).into());
    let part = path.rsplit('/').next().unwrap_or("").to_string();
    let id = match path.split('/').nth(1) {
        Some("item") => {
            vars.insert("item".into(), part);
            "wittyplay-game".to_string()
        }
        Some("library") => {
            vars.extend(
                [("library", part.as_str()), ("libraryKind", "games"), ("libraryName", "Games")].map(|(k, v)| (k.into(), v.into())),
            );
            "wittyplay-library".to_string()
        }
        _ => part,
    };
    let page = ui.pages.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no page {id}"));
    let set = ModuleSet::new(vec![ui.clone()]);
    let ctx = RenderContext {
        platform: platform.into(),
        profile: profile_for(form, ""),
        viewport: witty_screens::Viewport { width: if form == "phone" { 390 } else { 1280 }, ..Default::default() },
        profile_kind: at.who.kind.clone(),
        admin: at.who.admin,
        modules: vec!["wittyplay".into()],
        cannot: at.who.cannot.clone(),
        library_kinds: vec!["games".into()],
        vars,
        params,
        personal: view.map(|view| witty_screens::Personal { view, ..Default::default() }),
        can_personalise: true,
        resolver: Some(at),
        ui: Some(&set),
        ..Default::default()
    };
    let mut doc = json!(render(page, &ctx).unwrap_or_else(|e| panic!("{route} on {form}: {e}")));
    later(&mut doc, &mut |node| json!(render_section(page, node, 0, "", &ctx).unwrap_or_else(|e| panic!("{route}, {node}: {e}"))));
    doc
}

/// Loads the sections that wait until they are scrolled to, as an app does.
fn later(v: &mut Value, load: &mut dyn FnMut(&str) -> Value) {
    match v {
        Value::Object(m) => {
            if m.get("state") == Some(&json!("deferred")) {
                let got = load(m["id"].as_str().unwrap_or(""));
                m.insert("loaded".into(), got);
            }
            m.values_mut().for_each(|x| later(x, load));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| later(x, load)),
        _ => {}
    }
}

impl World {
    fn at<'a>(&'a self, who: &'a Viewer) -> At<'a> {
        self.server.who.store(who.id, Ordering::SeqCst);
        At {
            app: &self.app,
            host: &self.host,
            module: &self.module,
            who,
            subject: json!({"id": "7", "kind": "game", "title": "Star Tide"}),
        }
    }
    fn open(&self, who: &Viewer, route: &str) -> Value {
        open_on(&self.at(who), &self.ui, ("web", "web"), route)
    }
    async fn press(&self, who: &Viewer, action: &Value) -> Result<Value, crate::web::Fail> {
        self.server.who.store(who.id, Ordering::SeqCst);
        press(&self.app, &self.host, &self.ui, who, action).await
    }
}

/// Runs the command a button names, as the server passes it on, and gives its answer.
async fn press(app: &App, host: &HostClient, ui: &ModuleUi, who: &Viewer, action: &Value) -> Result<Value, crate::web::Fail> {
    let op = action["op"].as_str().unwrap_or_else(|| panic!("not a command: {action}"));
    assert!(ui.commands.iter().any(|c| c.op == op), "{op} isn't declared");
    let r = CommandRequest {
        screen: "test".into(),
        item: action["item"].as_str().map(str::to_string),
        params: action["params"].as_object().cloned().unwrap_or_default().into_iter().collect(),
        ..Default::default()
    };
    let who = Who {
        id: who.id,
        admin: who.admin,
        profile: who.kind.clone(),
        limits: who.cannot.clone(),
        limited: who.limited,
        ..Default::default()
    };
    commands::run(app, host, host, &who, op.strip_prefix("wittyplay:").unwrap(), &r).await.map(|a| json!(a))
}

/// Every object of the page.
fn walk<'a>(v: &'a Value, f: &mut dyn FnMut(&'a Map<String, Value>)) {
    match v {
        Value::Object(m) => {
            f(m);
            m.values().for_each(|x| walk(x, f));
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, f)),
        _ => {}
    }
}

/// The section with this id.
fn section<'a>(page: &'a Value, id: &str) -> Option<&'a Value> {
    match page {
        Value::Object(m) if m.get("id").and_then(Value::as_str) == Some(id) && m.contains_key("type") => Some(page),
        Value::Object(m) => m.values().find_map(|v| section(v, id)),
        Value::Array(a) => a.iter().find_map(|v| section(v, id)),
        _ => None,
    }
}

/// The titles of the cards and rows of a section, in order; none when the page left it out.
fn titles(page: &Value, id: &str) -> Vec<String> {
    let mut out = vec![];
    if let Some(s) = section(page, id) {
        walk(s, &mut |m| {
            if m.get("type").and_then(Value::as_str).is_some_and(|t| t.ends_with("Card") || t == "ListItem" || t == "Card")
                && let Some(t) = m["props"]["title"].as_str()
            {
                out.push(t.to_string());
            }
        });
    }
    out
}

/// The row or card with this title.
fn row<'a>(page: &'a Value, title: &str) -> &'a Map<String, Value> {
    let mut found = None;
    walk(page, &mut |m| {
        if found.is_none() && m.contains_key("type") && m.get("props").is_some_and(|p| p["title"] == title) {
            found = Some(m);
        }
    });
    found.unwrap_or_else(|| panic!("nobody sees {title:?} on {page:#}"))
}

fn sees(page: &Value, words: &str) -> bool {
    page.to_string().contains(words)
}

/// A button of a row, by its label.
fn button<'a>(row: &'a Map<String, Value>, label: &str) -> &'a Value {
    let all = row["props"]["actions"].as_array().unwrap_or_else(|| panic!("no buttons on {row:?}"));
    &all.iter().find(|b| b["label"] == label).unwrap_or_else(|| panic!("no {label} in {all:?}"))["action"]
}

/// Everything a person can press or change has words an assistive tool can read.
fn labelled(page: &Value, place: &str) {
    walk(page, &mut |m| {
        if m.contains_key("action") || m.get("control").is_some_and(Value::is_object) {
            let p = m.get("props").and_then(Value::as_object).unwrap_or(m);
            let said = ["title", "label", "text", "alt"].iter().any(|k| p.get(*k).and_then(Value::as_str).is_some_and(|s| !s.is_empty()));
            assert!(said, "{place}: something to press has no words: {m:?}");
        }
    });
}

fn favourite(w: &World, user: i64, item: i64) {
    crate::personal::set_game_meta_column(&w.app, user, item, "favourite", &1).unwrap();
}

fn played(w: &World, user: i64, item: i64, plays: i64, last: i64) {
    crate::personal::set_game_meta_column(&w.app, user, item, "note", &"").unwrap();
    let sql = "UPDATE wittyplay_game_meta SET plays = ?, last_played = ? WHERE user_id = ? AND item_id = ?";
    w.app.db().unwrap().lock().execute(sql, [plays, last, user, item]).unwrap();
}

/// A save in a slot (0: the automatic one) of a person's own.
fn save(w: &World, user: i64, item: i64, slot: i32) {
    let dir = w.app.save_dir(user, item).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{}.state", wittyplay_stream::control::slot_name(slot).unwrap())), b"state").unwrap();
}

fn details(w: &World, item: i64, title: &str, set: &str) {
    let g = crate::details::Enqueued {
        item_id: item,
        library_id: 1,
        console: "snes".into(),
        title: title.into(),
        files: vec![format!("snes/{item}.sfc")],
        ..Default::default()
    };
    w.app.enqueue_game(&g).unwrap();
    let sql = format!("UPDATE wittyplay_game_details SET status = 'done', {set} WHERE item_id = {item}");
    w.app.db().unwrap().lock().execute(&sql, []).unwrap();
}

// ---------------------------------------------------------------- the library (PLAY-201, PLAY-674)

/// The library's front page has a row for each way in, each with the right games in the right order.
#[tokio::test(flavor = "multi_thread")]
async fn the_library_opens_on_what_you_were_playing_and_what_there_is() {
    let w = world().await;
    played(&w, 2, 7, 3, 100);
    played(&w, 2, 13, 9, 50);
    save(&w, 2, 7, 0);
    favourite(&w, 2, 14);
    details(&w, 8, "Star Tide II", "players = 2");
    let page = w.open(&alex(), "/library/1");
    assert_eq!(titles(&page, "playing"), ["Star Tide", "Moth Racer"], "the last one played first");
    assert_eq!(titles(&page, "consoles-row"), ["NES", "SNES"]);
    assert_eq!(titles(&page, "added"), ["Ant Farmer", "Moth Racer", "Grown-up Game", "Star Tide II", "Star Tide"]);
    assert_eq!(titles(&page, "favourites"), ["Ant Farmer"]);
    assert_eq!(titles(&page, "most-played"), ["Moth Racer", "Star Tide"], "by how often");
    assert_eq!(titles(&page, "two"), ["Star Tide II"]);
    // One press goes on where they left off; a game never saved starts.
    // The setting asks by default, so the card opens the page that offers both.
    assert_eq!(row(section(&page, "playing").unwrap(), "Star Tide")["action"]["to"], "/item/7");
    assert_eq!(row(section(&page, "playing").unwrap(), "Moth Racer")["action"]["to"], "/game/13");
    // Anywhere else a game opens its page.
    assert_eq!(row(section(&page, "favourites").unwrap(), "Ant Farmer")["action"]["to"], "/item/14");
    labelled(&page, "the library");
    // Another profile's rows are its own.
    let page = w.open(&kit(), "/library/1");
    assert!(titles(&page, "playing").is_empty() && titles(&page, "favourites").is_empty());
    assert_eq!(titles(&page, "added").len(), 4, "without the game kit may not see");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shelf_for_each_console_and_a_page_for_each() {
    let w = world().await;
    let page = w.open(&alex(), "/library/1?tab=consoles");
    assert_eq!(titles(&page, "c-snes"), ["Grown-up Game", "Star Tide", "Star Tide II"]);
    assert_eq!(titles(&page, "c-nes"), ["Ant Farmer", "Moth Racer"]);
    assert!(titles(&page, "c-gba").is_empty(), "a console with no games has no shelf");
    // The console's tile opens its page, which holds its games alone.
    let home = w.open(&alex(), "/library/1");
    let to = row(&home, "NES")["action"]["to"].as_str().unwrap().to_string();
    assert!(to.starts_with("/page/wittyplay-console?item=nes&name=") && to.ends_with("&of=1"), "{to}");
    let page = w.open(&alex(), &to);
    assert_eq!(titles(&page, "games"), ["Ant Farmer", "Moth Racer"]);
    assert!(sees(&page, "1983 to 1995") && sees(&page, "Cartridge"), "what the console was: {page:#}");
    labelled(&page, "a console's page");
    let page = w.open(&kit(), "/page/wittyplay-console?item=snes&name=SNES&of=1");
    assert_eq!(titles(&page, "games"), ["Star Tide", "Star Tide II"], "what kit may see");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_game_can_be_searched_filtered_and_put_in_order() {
    let w = world().await;
    let all = |q: &str| titles(&w.open(&alex(), &format!("/library/1?tab=all{q}")), "all-games");
    assert_eq!(all(""), ["Ant Farmer", "Grown-up Game", "Moth Racer", "Star Tide", "Star Tide II"]);
    assert_eq!(all("&sort=title&desc=1")[0], "Star Tide II");
    assert_eq!(all("&sort=newest")[0], "Star Tide II");
    assert_eq!(all("&sort=newest&desc=1")[0], "Star Tide II");
    assert_eq!(all("&sort=oldest")[0], "Moth Racer");
    assert_eq!(all("&sort=oldest&desc=0")[0], "Moth Racer");
    assert_eq!(all("&sort=rating&desc=1")[..2], ["Grown-up Game", "Star Tide II"]);
    assert_eq!(all("&sort=added&desc=1")[0], "Ant Farmer");
    assert_eq!(all("&search=star"), ["Star Tide", "Star Tide II"]);
    assert_eq!(all("&genre=Platform&minRating=7"), ["Star Tide", "Star Tide II"]);
    assert_eq!(all("&decade=1980"), ["Ant Farmer", "Moth Racer"]);
    assert_eq!(all("&year=1994"), ["Grown-up Game"]);
    let none = w.open(&alex(), "/library/1?tab=all&search=zzz");
    assert!(titles(&none, "all-games").is_empty() && sees(&none, "No games match"));
    let page = w.open(&alex(), "/library/1?tab=all");
    for words in ["Search these games", "Newest first", "Oldest first"] {
        assert!(sees(&page, words), "{words}");
    }
    labelled(&page, "every game");
}

/// Each person sees the games as covers, cases, cartridges or spines, as they choose with the page's View button, and
/// jumps to a letter while the games go by name.
#[tokio::test(flavor = "multi_thread")]
async fn games_stand_as_cases_cartridges_or_spines_and_a_letter_is_jumped_to() {
    let w = world().await;
    for (route, grid) in [("/library/1?tab=all", "all-games"), ("/page/wittyplay-console?item=snes&name=SNES&of=1", "games")] {
        let style = |look: &str| {
            let page = w.open(&alex(), &format!("{route}{look}"));
            assert!(!titles(&page, grid).is_empty(), "{route}{look}");
            section(&page, grid).unwrap()["props"]["cardStyle"].as_str().unwrap_or("").to_string()
        };
        assert_eq!(["", "&look=cases", "&look=carts", "&look=spines"].map(style), ["game", "case", "cart", "spine"], "{route}");
        let page = w.open(&alex(), route);
        for (label, control) in [("View", "view"), ("Jump to a letter", "jump")] {
            let mut opens = None;
            walk(&page, &mut |m| {
                if m.get("props").is_some_and(|p| p["label"] == label) {
                    opens = m.get("action").cloned();
                }
            });
            let opens = opens.unwrap_or_else(|| panic!("{route}: no {label}"));
            assert_eq!(opens["params"], json!({"control": control, "target": grid}), "{opens}");
        }
        assert!(!sees(&w.open(&alex(), &format!("{route}&sort=rating")), "Jump to a letter"), "letters mean nothing by rating");
    }
}

/// With no games: words that say so, and for an administrator a button that looks for some.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_library_says_what_to_do() {
    let w = world().await;
    let empty = |who: &Viewer| {
        let at = w.at(who);
        open_on(&at, &w.ui, ("web", "web"), "/library/2")
    };
    let page = empty(&owner());
    assert!(sees(&page, "No games here yet") && sees(&page, "Look for new games") && sees(&page, "library.scan"), "{page:#}");
    let page = empty(&alex());
    assert!(sees(&page, "No games here yet") && !sees(&page, "library.scan"));
}

/// A large library costs a page of it: nothing is asked of the server about the games, and the answer is one page.
#[tokio::test(flavor = "multi_thread")]
async fn a_library_of_twenty_thousand_games_answers_a_page() {
    let w = world().await;
    let _ = w.open(&alex(), "/library/1"); // the index is read once
    {
        let db = w.app.db().unwrap();
        let c = db.lock();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1000 UNION ALL SELECT i + 1 FROM n WHERE i < 20999)
             INSERT INTO wittyplay_game_index(item_id, library_id, console, title_key, names, year, score, added, shape)
             SELECT i, 1, 'snes', printf('game %05d', i), printf('game %05d', i), 1990 + i % 10, i % 10, i,
                    printf('{\"id\":%d,\"title\":\"Game %d\",\"console\":\"snes\"}', i, i) FROM n;",
        )
        .unwrap();
    }
    w.server.lists.store(0, Ordering::SeqCst);
    let who = alex();
    let ask = Ask { params: json!({"library": "1", "show": "all"}).as_object().cloned().unwrap(), offset: 10_000, limit: 40 };
    let c = Ctx { app: &w.app, host: &w.host, module: &w.module, who: &who, ask: &ask };
    let got = answer_for(&c, "wittyplay.library").await.unwrap();
    assert_eq!((got.items.len(), got.next.as_deref(), got.total), (40, Some("10040"), Some(20_005)));
    let page = w.open(&who, "/library/1");
    assert!(sees(&page, "20,003 games"), "the console's count");
    assert_eq!(w.server.lists.load(Ordering::SeqCst), 0, "the server was asked for games");
}

// ---------------------------------------------------------------- consoles (PLAY-675)

#[tokio::test(flavor = "multi_thread")]
async fn a_console_says_its_era_its_years_and_what_its_games_came_on() {
    let w = world().await;
    let who = alex();
    let rows = async |name: &str, params: Value| {
        let ask = Ask { params: params.as_object().cloned().unwrap(), offset: 0, limit: 0 };
        let c = Ctx { app: &w.app, host: &w.host, module: &w.module, who: &who, ask: &ask };
        answer_for(&c, name).await.unwrap().items
    };
    let all = rows("wittyplay.consoles", json!({})).await;
    for k in wittyplay_core::consoles::all().iter().filter(|k| !k.hidden) {
        let Some(t) = crate::consoles::traits_for(k) else { continue };
        let r = all.iter().find(|r| r["id"] == k.id).unwrap_or_else(|| panic!("no {}", k.id));
        let line = r["subtitle"].as_str().unwrap();
        assert!(line.contains(&t.launched.to_string()), "{}: {line}", k.id);
        assert!(["Cartridge", "Handheld cartridge", "Disc"].iter().any(|m| line.ends_with(m)), "{}: {line}", k.id);
        assert!(r["badges"].as_array().is_some_and(|b| !b.is_empty()) && r["year"] == t.launched, "{r:?}");
    }
    let one = rows("wittyplay.consoles", json!({"console": "nes"})).await;
    assert_eq!((one.len(), one[0]["badges"][0].clone()), (1, json!("8-bit")));
    let tiles = rows("wittyplay.library", json!({"library": "1"})).await;
    assert_eq!(tiles[0]["subtitle"], "2 games · 1983 to 1995 · Cartridge");
    // The page of what this server plays shows them.
    let page = w.open(&who, "/page/wittyplay");
    assert!(sees(&page, "1983 to 1995 · Cartridge") && sees(&page, "8-bit"));
}

// ---------------------------------------------------------------- a game's page (PLAY-672)

#[tokio::test(flavor = "multi_thread")]
async fn a_game_can_be_played_resumed_or_started_over() {
    let w = world().await;
    crate::engine::coretest::put_cores(&w.app, &["bsnes"]);
    let page = w.open(&alex(), "/item/7");
    assert_eq!(row(&page, "Play")["action"]["to"], "/game/7");
    assert_eq!(row(&page, "Start with default settings")["action"]["to"], "/game/7?safe=1");
    assert!(sees(&page, "No save states yet."));
    labelled(&page, "a game's page");
    save(&w, 2, 7, 0);
    save(&w, 2, 7, 3);
    let page = w.open(&alex(), "/item/7");
    let resume = row(&page, "Resume");
    assert_eq!(resume["action"]["to"], "/game/7?resume=1");
    assert_eq!(button(resume, "Start over")["to"], "/game/7", "{resume:?}");
    assert!(resume["props"]["subtitle"].as_str().unwrap().starts_with("You left off today"), "{resume:?}");
    assert_eq!(row(&page, "Start with default settings")["action"]["to"], "/game/7?safe=1&resume=1");
    assert_eq!(row(section(&page, "saves").unwrap(), "Save state 3")["action"]["to"], "/game/7?slot=3");
    // "When a game is opened": each choice changes what Play does.
    for (choice, play, to, other) in [("never", "Play", "/game/7", "Resume"), ("always", "Resume", "/game/7?resume=1", "Start over")] {
        let me = crate::web::Who { id: 2, ..Default::default() };
        let body = json!({"level": "person", "settings": {"states.resume": choice}}).to_string();
        crate::api::options::do_put(&w.app, &w.host, &me, body.as_bytes()).await.unwrap();
        let page = w.open(&alex(), "/item/7");
        assert_eq!(row(&page, play)["action"]["to"], to, "{choice}");
        button(row(&page, play), other);
    }
    // The page of a game someone may not open shows none of it.
    let page = w.open(&kit(), "/item/12");
    assert!(titles(&page, "play").is_empty() && titles(&page, "about").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_favourite_is_made_on_its_page_and_shows_in_the_library() {
    let w = world().await;
    let page = w.open(&alex(), "/item/7");
    let star = row(&page, "Favourite");
    assert_eq!(star["props"]["control"]["value"], false, "{star:?}");
    let said = w.press(&alex(), &star["action"]).await.unwrap();
    assert_eq!((said["refresh"].clone(), said["message"].is_null()), (json!(true), false));
    let page = w.open(&alex(), "/item/7");
    assert_eq!(row(&page, "Favourite")["props"]["control"]["value"], true);
    assert_eq!(titles(&w.open(&alex(), "/library/1"), "favourites"), ["Star Tide"]);
    w.press(&alex(), &row(&page, "Favourite")["action"]).await.unwrap();
    assert!(titles(&w.open(&alex(), "/library/1"), "favourites").is_empty());
    let at = json!({"op": "wittyplay:game.favourite", "item": "12", "params": {"on": true}});
    assert_eq!(w.press(&kit(), &at).await.unwrap_err().status, 404, "a game kit may not see");
}

/// What a game needs first, said above everything; an administrator gets the button that gets it.
#[tokio::test(flavor = "multi_thread")]
async fn a_game_that_cannot_play_says_what_it_needs() {
    let w = world().await;
    let page = w.open(&owner(), "/item/7");
    let need = row(&page, "This game needs one small download first");
    assert_eq!(need["action"]["op"], "wittyplay:core.install", "{need:?}");
    assert!(titles(&page, "play").iter().all(|t| t != "Play" && t != "Resume"));
    let install = need["action"].clone();
    assert_eq!(w.press(&alex(), &install).await.unwrap_err().status, 403);
    let page = w.open(&alex(), "/item/7");
    let need = row(&page, "This game needs one small download first");
    let says = need["props"]["subtitle"].as_str().unwrap();
    assert!(need.get("action").is_none() && says.starts_with("An administrator can set it up. No core"), "{need:?}");
    labelled(&page, "a game that can't play");
    // With it installed, the game plays.
    crate::engine::coretest::put_cores(&w.app, &["bsnes"]);
    assert_eq!(row(&w.open(&alex(), "/item/7"), "Play")["action"]["to"], "/game/7");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_game_says_what_is_known_of_it_and_what_else_there_is() {
    let w = world().await;
    crate::engine::coretest::put_cores(&w.app, &["bsnes"]);
    let known = "released = '1993-03-14', developer = 'Tidal Works', publisher = 'Harbour Games', franchise = 'Star Tide', players = 2";
    details(&w, 7, "Star Tide", known);
    details(&w, 8, "Star Tide II", "franchise = 'Star Tide', players = 1");
    let page = w.open(&alex(), "/item/7");
    let fact = |label: &str| row(section(&page, "about").unwrap(), label)["props"]["subtitle"].as_str().unwrap().to_string();
    assert_eq!(
        ["Released", "Developer", "Publisher", "Players", "Series", "Genres"].map(fact),
        ["14 March 1993", "Tidal Works", "Harbour Games", "1 to 2 players", "Star Tide", "Platform"]
    );
    assert!(titles(&page, "play").contains(&"Made for two".to_string()));
    assert_eq!(titles(&page, "alike"), ["Star Tide II", "Ant Farmer"], "the best rated first, without the game itself");
    assert!(titles(&page, "versions").is_empty(), "a game with one version has no list of them");
    // The administrator can have it looked up again.
    assert_eq!(row(&w.open(&owner(), "/item/7"), "Refresh game details")["action"]["op"], "wittyplay:game.refresh");
    assert!(titles(&page, "details").is_empty(), "nobody else can");
}

/// A friend's game of this one shows on its page, to accept or to join; one of another game doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn a_friends_game_is_joined_from_the_games_page() {
    let w = world().await;
    let table = |session: &str, item: i64, title: &str| {
        let g = SeatGame { item, title: title.into(), console: String::new(), players: 2 };
        w.app.play.seats.started(session, 3, "sam", "TV", g);
        assert!(w.app.play.seats.set_open(session, 3, true));
    };
    table("s1", 7, "Star Tide");
    let sent = w.app.play.invites.send(GameInvite {
        from: 3,
        from_name: "sam".into(),
        to: 2,
        session: "s1".into(),
        item: 7,
        title: "Star Tide".into(),
        ..Default::default()
    });
    let page = w.open(&alex(), "/item/7");
    assert_eq!(
        row(section(&page, "friends").unwrap(), "sam invites you to play")["action"],
        json!({"type": "command", "op": "wittyplay:invite.accept", "item": sent.id})
    );
    let room = row(section(&page, "rooms").unwrap(), "Star Tide · 1 of 2");
    // Where that goes is shown with a real game by crate::api::games' playing_a_game.
    assert_eq!(button(room, "Join"), &json!({"type": "command", "op": "wittyplay:room.join", "item": "s1"}));
    let other = w.open(&alex(), "/item/13");
    assert!(titles(&other, "friends").is_empty() && titles(&other, "rooms").is_empty());
}

// ---------------------------------------------------------------- getting ready (PLAY-673)

/// A game in an archive: opening its page unpacks nothing; Play unpacks it, waits for that, and goes to the game.
#[tokio::test(flavor = "multi_thread")]
async fn a_game_in_an_archive_is_got_ready_when_it_is_played() {
    use crate::play::testkit;
    testkit::archive_worker();
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("Packed.zip");
    testkit::write_zip(&packed, "Packed.sfc", &[0; 1024]);
    let app = crate::engine::coretest::test_app(dir.path());
    crate::engine::coretest::put_cores(&app, &["bsnes"]);
    let (_d, _s, _, host, _live) = testkit::setup(vec![testkit::game(8, "snes", &packed.to_string_lossy())]).await;
    let ui = screens();
    let who = alex();
    let at = At { app: &app, host: &host, module: &host, who: &who, subject: json!({"id": "8", "kind": "game", "title": "Game 8"}) };
    let look = || open_on(&at, &ui, ("web", "web"), "/item/8");
    let page = look();
    let play = row(&page, "Play")["action"].clone();
    assert_eq!(play["op"], "wittyplay:game.play", "{play}");
    assert_eq!(row(&look(), "Play")["action"], play, "looking at the page started something");
    // Held in the queue, where it can be looked at: Play is pressed, and the page says how far it has got.
    let slots = app.play.archives(&app).unwrap().hold_slots().await;
    let pressed = press(&app, &host, &ui, &who, &play);
    let looked = async {
        let mut page = look();
        while !sees(&page, "Getting this game ready") {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            page = look();
        }
        let wait = row(&page, "Getting this game ready");
        assert_eq!(button(wait, "Play when it’s ready")["op"], "wittyplay:game.play", "{wait:?}");
        labelled(&page, "a game being got ready");
        drop(slots);
    };
    let both = async { tokio::join!(pressed, looked) };
    let (said, ()) = tokio::time::timeout(std::time::Duration::from_secs(30), both).await.expect("the page never said so");
    let said = said.unwrap();
    assert_eq!(said["go"]["to"], "/game/8", "the command waited for it, then went to the game: {said}");
    // Ready now: the page's Play goes straight in.
    assert_eq!(row(&look(), "Play")["action"]["to"], "/game/8");
}

/// An archive with several versions of a game: its page lists them and says which plays; an administrator presses
/// another, and that one plays.
#[tokio::test(flavor = "multi_thread")]
async fn a_games_versions_are_listed_and_an_administrator_chooses() {
    use crate::play::testkit;
    testkit::archive_worker();
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("Game.zip");
    testkit::write_zip_of(&packed, &["Game (Europe).sfc", "Game (USA).sfc", "readme.txt"]);
    let app = crate::engine::coretest::test_app(dir.path());
    let (_d, _s, _, host, _live) = testkit::setup(vec![testkit::game(8, "snes", &packed.to_string_lossy())]).await;
    let ui = screens();
    let look = |who: &Viewer| {
        let at = At { app: &app, host: &host, module: &host, who, subject: json!({"id": "8", "kind": "game", "title": "Game 8"}) };
        open_on(&at, &ui, ("web", "web"), "/item/8")
    };
    let plays = |page: &Value, title: &str| row(section(page, "versions").unwrap(), title)["props"]["badges"] == json!(["Plays"]);
    let page = look(&owner());
    assert_eq!(titles(&page, "versions"), ["Europe", "USA"]);
    assert!(plays(&page, "USA") && !plays(&page, "Europe"));
    let choose = row(section(&page, "versions").unwrap(), "Europe")["action"].clone();
    assert!(row(section(&look(&alex()), "versions").unwrap(), "Europe").get("action").is_none(), "only an administrator chooses");
    assert_eq!(press(&app, &host, &ui, &alex(), &choose).await.unwrap_err().status, 403);
    press(&app, &host, &ui, &owner(), &choose).await.unwrap();
    let page = look(&owner());
    assert!(plays(&page, "Europe") && !plays(&page, "USA"));
}

// ---------------------------------------------------------------- behind the controller screen (PLAY-676)

#[tokio::test(flavor = "multi_thread")]
async fn the_picture_behind_the_controller_screen_is_chosen_and_removed() {
    let w = world().await;
    let page = w.open(&alex(), "/page/wittyplay-background");
    assert!(sees(&page, "The usual look") && sees(&page, "No screenshots yet"));
    // where keeping a screenshot puts it
    let shots = w.app.save_dir(2, 7).unwrap().join("shots");
    std::fs::create_dir_all(&shots).unwrap();
    std::fs::write(shots.join("1794460000000000000.png"), a_picture()).unwrap();
    let page = w.open(&alex(), "/page/wittyplay-background");
    labelled(&page, "the background page");
    let shot = row(section(&page, "choose").unwrap(), "Star Tide")["action"].clone();
    assert_eq!(shot["op"], "wittyplay:background.use");
    w.press(&alex(), &shot).await.unwrap();
    let page = w.open(&alex(), "/page/wittyplay-background");
    assert!(sees(&page, "Your picture") && sees(&page, "/game-background/image?v="));
    // Fit and darkness: the row's own command, with the value the person chose.
    for (title, value) in [("How it fits", json!("contain")), ("How dark it is", json!(70))] {
        let mut a = row(&page, title)["action"].clone();
        a["params"] = json!({"value": value});
        w.press(&alex(), &a).await.unwrap();
    }
    let kept = crate::api::background::get_background(&w.app, 2).unwrap();
    assert_eq!((kept.fit.as_str(), kept.dim), ("contain", 70));
    let mut bad = row(&page, "How dark it is")["action"].clone();
    bad["params"] = json!({"value": 500});
    assert_eq!(w.press(&alex(), &bad).await.unwrap_err().status, 400);
    let remove = row(&page, "Go back to the usual look")["action"].clone();
    assert!(remove["confirm"].is_string(), "it asks first");
    w.press(&alex(), &remove).await.unwrap();
    assert!(sees(&w.open(&alex(), "/page/wittyplay-background"), "The usual look"));
    assert_eq!(crate::api::background::get_background(&w.app, 2).unwrap().version, 0);
}

/// A picture of one's own: the page's button asks for the file, the app uploads it, and the command is given its ID. What
/// isn't a picture, is too big or has gone changes nothing and says so. A guest has no button.
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_is_uploaded_to_stand_behind_the_controller_screen() {
    let w = world().await;
    let route = "/page/wittyplay-background";
    let page = w.open(&alex(), route);
    let button = section(&page, "upload").expect("a button to upload with");
    assert_eq!(button["props"]["label"], "Upload a picture");
    let action = &button["action"];
    assert_eq!((&action["type"], &action["params"]["name"]), (&json!("upload"), &json!("picture")), "{action}");
    assert_eq!(action["params"]["maxMb"].as_u64().unwrap() << 20, crate::api::background::MAX_BACKGROUND_BYTES as u64);
    // what the app does with it once the file is sent
    let with = |id: &str| {
        let mut a = action.clone();
        a["params"]["upload"] = json!(id);
        a
    };
    for (id, status) in [("", 400), ("letter", 400), ("long", 413), ("gone", 404)] {
        assert_eq!(w.press(&alex(), &with(id)).await.unwrap_err().status, status, "{id}");
        assert_eq!(crate::api::background::get_background(&w.app, 2).unwrap().version, 0, "{id}");
    }
    let said = w.press(&alex(), &with("picture")).await.unwrap();
    assert!(said["refresh"] == true && said["message"] != "", "{said}");
    assert!(sees(&w.open(&alex(), route), "Your picture"));
    assert!(sees(&w.open(&owner(), route), "The usual look"), "it is one person's own");
    let guest = Viewer { kind: "guest".into(), ..alex() };
    assert!(section(&w.open(&guest, route), "upload").is_none());
    assert_eq!(w.press(&guest, &with("picture")).await.unwrap_err().status, 403);
}

// ---------------------------------------------------------------- games turned off (PLAY-677)

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_with_games_off_has_no_games_tab_no_pages_no_rows_and_no_commands() {
    let w = world().await;
    let off = Viewer { cannot: vec!["games".into()], ..alex() };
    let nav = |v: &Viewer| {
        let set = ModuleSet::new(vec![w.ui.clone()]);
        let ctx = RenderContext { cannot: v.cannot.clone(), modules: vec!["wittyplay".into()], ui: Some(&set), ..Default::default() };
        let menu = witty_screens::Navigation { items: w.ui.navigation.clone() };
        json!(render_navigation(&menu, &|id| set.page(id), &[], &ctx))
    };
    assert!(sees(&nav(&alex()), "wittyplay-games"), "{:#}", nav(&alex()));
    assert!(!sees(&nav(&off), "wittyplay-games"), "the Games tab: {:#}", nav(&off));
    for p in w.ui.pages.iter().filter(|p| p.slot.is_empty() && !p.id.contains("store") && p.id != "wittyplay-setup") {
        // An administrator's own page tells anyone else so, and shows and offers nothing more.
        if p.sections.iter().any(|s| s.id == "admins") {
            let page = w.open(&off, &format!("/page/{}?item=7&name=x", p.id));
            assert!(sees(&page, "administrator") && !sees(&page, "Star Tide") && !sees(&page, "wittyplay:"), "{}: {page:#}", p.id);
            continue;
        }
        let route = match p.id.as_str() {
            "wittyplay-game" => "/item/7".to_string(),
            "wittyplay-library" => "/library/1".to_string(),
            id => format!("/page/{id}?item=7&name=x"),
        };
        let page = w.open(&off, &route);
        assert!(sees(&page, "Games are turned off for this profile"), "{route}");
        assert!(!sees(&page, "Star Tide") || p.id == "wittyplay-game", "{route} shows a game");
        assert!(section(&page, "play").is_none() && section(&page, "views").is_none(), "{route}");
    }
    for name in NAMES {
        let ask = Ask { params: json!({"item": "7", "console": "nes"}).as_object().cloned().unwrap(), offset: 0, limit: 0 };
        let c = Ctx { app: &w.app, host: &w.host, module: &w.module, who: &off, ask: &ask };
        assert!(answer_for(&c, name).await.unwrap().items.is_empty(), "{name}");
    }
    for c in &w.ui.commands {
        let e = w.press(&off, &json!({"op": c.op, "item": "7"})).await.unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, "Games are turned off for this profile."), "{}", c.op);
    }
}

// ---------------------------------------------------------------- every page

/// Every page opens on every kind of device with the same sections, and everything on it that can be pressed says what
/// it is.
#[tokio::test(flavor = "multi_thread")]
async fn every_page_is_the_same_page_on_every_device() {
    let w = world().await;
    crate::engine::coretest::put_cores(&w.app, &["bsnes"]);
    let raw: Value = serde_json::from_str(include_str!("../../../../screens.json")).unwrap();
    walk(&raw["pages"], &mut |m| {
        if let Some(when) = m.get("when") {
            let words = when.to_string();
            assert!(!words.contains("platform") && !words.contains("formFactor"), "one look for every device: {words}");
        }
    });
    let who = owner();
    for p in &w.ui.pages {
        let route = match p.id.as_str() {
            "wittyplay-game" => "/item/7".to_string(),
            "wittyplay-library" => "/library/1".to_string(),
            "wittyplay-console" | "wittyplay-store-console" => format!("/page/{}?item=snes&name=SNES", p.id),
            id => format!("/page/{id}?item=7&name=x"),
        };
        let mut first: Option<Vec<String>> = None;
        for form in FORMS {
            let page = open_on(&w.at(&who), &w.ui, form, &route);
            labelled(&page, &format!("{route} on {}", form.1));
            let mut ids = vec![];
            walk(&page, &mut |m| {
                if let (Some(id), Some(t)) = (m.get("id").and_then(Value::as_str), m.get("type").and_then(Value::as_str))
                    && ["Shelf", "Grid", "List", "Tab", "Notice", "DetailHeader"].contains(&t)
                {
                    ids.push(id.to_string());
                }
            });
            match &first {
                None => first = Some(ids),
                Some(f) => assert_eq!(f, &ids, "{route} on {}", form.1),
            }
        }
    }
}

/// Games of no console the list knows still fill the front page: no row there says the library is empty.
#[tokio::test(flavor = "multi_thread")]
async fn games_of_no_known_console_leave_out_the_console_row() {
    let w = world().await;
    w.open(&alex(), "/library/1");
    w.app.db().unwrap().lock().execute("UPDATE wittyplay_game_index SET console = ''", []).unwrap();
    let page = w.open(&alex(), "/library/1");
    assert!(!titles(&page, "added").is_empty());
    assert!(section(&page, "consoles-row").is_none() && !sees(&page, "No games here yet"), "{page:#}");
    // "By console" says why it has no rows, and an administrator how to change that.
    let page = w.open(&alex(), "/library/1?tab=consoles");
    let line = section(&page, "unsorted").expect("a line under By console").to_string();
    assert!(line.contains("which console") && !line.contains("Settings"), "{line}");
    let line = section(&w.open(&owner(), "/library/1?tab=consoles"), "unsorted").unwrap().to_string();
    assert!(line.contains("Games libraries") && line.contains("/page/wittyplay-settings"), "{line}");
}

/// A narrow window keeps search and the online page at the top and the rest behind "More"; no button there is a main one.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_keeps_the_lesser_buttons_behind_more() {
    let w = world().await;
    let viewer = alex();
    for (form, more) in [("phone", true), ("web", false)] {
        let at = w.at(&viewer);
        let page = open_on(&at, &w.ui, ("web", form), "/library/1");
        let row = section(&page, "quick").unwrap().to_string();
        assert_eq!((row.contains("\"More\""), row.contains("\"Couch mode\"")), (more, !more), "{form}: {row}");
        assert!(!row.contains("primary"), "{row}");
    }
}
