// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The worker and the routes that steer it, with a fake server, fake sources and a fake network:
//! nothing here reaches the internet, plays a sound or touches a real game.

use crate::api::library::details::*;
use crate::app::App;
use crate::details::Enqueued;
use crate::meta_sources::{Builder, Built};
use crate::testhost::serve;
use crate::web::Who;
use crate::worker::{Worker, backoff, fetch_order};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{GetItemParams, HostApi, Item, ItemFile, ItemPage, ItemPatch, PictureMade, Secret};
use witty::web::HeaderMap;
use wittyplay_meta::http::Response;
use wittyplay_meta::http::mock::MockHttp;
use wittyplay_meta::types::{About, Candidate, Info, Source};
use wittyplay_meta::{Ctx, Error as MetaError};

mod game_refresh;

/// What the fake server was told.
#[derive(Default)]
struct Told {
    patches: Vec<(String, ItemPatch)>,
    images: Vec<(String, String, usize)>,
    /// The status a rating is refused with, or 0.
    refuses_rating: u16,
}

#[derive(Clone)]
struct Server {
    told: Arc<Mutex<Told>>,
    keys: Arc<Mutex<BTreeMap<String, String>>>,
    tasks: crate::tasks::tests::Page,
}

fn item(id: &str, title: &str, file: &str, console: &str) -> Item {
    let mut it = Item {
        id: id.into(),
        library: "1".into(),
        kind: "game".into(),
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: title.into(),
        ..Default::default()
    };
    it.files.push(ItemFile { path: file.into(), ..Default::default() });
    it.fields.insert(crate::gameitem::FIELD_CONSOLE.into(), console.into());
    it
}

impl HostApi for Server {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
        match id.as_str() {
            "5" => Ok(item("5", "Alpha Quest", "snes/Alpha Quest (USA).sfc", "snes")),
            "6" => Ok(item("6", "Beta Run", "snes/Beta Run.sfc", "snes")),
            _ => Err(Problem::new(404, "WM404", "no", "")),
        }
    }
    async fn list_items(&self, (): (), q: witty::host::ListItemsParams) -> Result<ItemPage, Problem> {
        let all = [item("5", "Alpha Quest", "snes/Alpha Quest (USA).sfc", "snes"), item("6", "Beta Run", "snes/Beta Run.sfc", "snes")];
        let ids: Option<Vec<String>> = q.ids.map(|s| s.split(',').map(str::to_string).collect());
        Ok(ItemPage { items: all.into_iter().filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id))).collect(), next: None })
    }
    async fn create_task(&self, (): (), body: witty::host::TaskNew) -> Result<witty::host::TaskMade, Problem> {
        Ok(self.tasks.make(body))
    }
    async fn patch_task(&self, (): (), id: String, body: witty::host::TaskPatch) -> Result<(), Problem> {
        self.tasks.patch(&id, body);
        Ok(())
    }
    async fn update_item(&self, (): (), id: String, body: ItemPatch) -> Result<Item, Problem> {
        let mut told = self.told.lock().unwrap();
        let refused = told.refuses_rating;
        let rates = body.rating.is_some();
        told.patches.push((id.clone(), body));
        if rates && refused != 0 {
            return Err(Problem::new(refused, "WM4069", "no", ""));
        }
        Ok(item(&id, "x", "x", "snes"))
    }
    async fn put_item_picture(&self, (): (), _: HeaderMap, id: String, kind: String, data: Vec<u8>) -> Result<PictureMade, Problem> {
        let made = format!("{id}-{kind}");
        self.told.lock().unwrap().images.push((id, kind, data.len()));
        Ok(PictureMade { id: made })
    }
    async fn get_secret(&self, (): (), name: String) -> Result<Secret, Problem> {
        match self.keys.lock().unwrap().get(&name) {
            Some(v) => Ok(Secret { name, value: v.clone() }),
            None => Err(Problem::new(404, "WM404", "no", "")),
        }
    }
}

/// A source that knows one game, and says what it's told to say about the others.
struct Fake {
    asked: Mutex<Vec<String>>,
    mode: Mutex<Mode>,
}

#[derive(Clone)]
enum Mode {
    Knows,
    /// Knows it, with two boards' ratings.
    Rated,
    Down,
    Wait,
    Key,
}

impl Source for Fake {
    fn about(&self) -> About {
        About {
            id: "igdb".into(),
            name: "Fake DB".into(),
            site: "https://example.org".into(),
            credit: "Data from Fake DB".into(),
            license: "free".into(),
            ..Default::default()
        }
    }
    fn lookup(&self, _: &Ctx, q: &wittyplay_meta::types::Query) -> wittyplay_meta::error::Result<Info> {
        self.asked.lock().unwrap().push(q.title.clone());
        let mode = self.mode.lock().unwrap().clone();
        let boards: &[(&str, &str)] = if matches!(mode, Mode::Rated) { &[("ESRB", "T"), ("PEGI", "16")] } else { &[] };
        match mode {
            Mode::Down => Err(MetaError::other("the service is down")),
            Mode::Wait => Err(MetaError::RateLimited(wittyplay_meta::error::RateLimited {
                until: std::time::SystemTime::now() + std::time::Duration::from_secs(600),
                why: "slow down".into(),
            })),
            Mode::Key => Err(MetaError::Key),
            Mode::Knows | Mode::Rated if q.title.to_lowercase().contains("alpha") => Ok(Info {
                id: "42".into(),
                title: "Alpha Quest".into(),
                description: "A fine game.".into(),
                released: "1994-05-01".into(),
                developer: "Studio X".into(),
                genres: vec!["Action".into()],
                players: 2,
                poster: "https://example.org/poster.png".into(),
                method: "name".into(),
                confidence: 95,
                url: "https://example.org/g/42".into(),
                ages: boards.iter().filter_map(|(board, value)| wittyplay_meta::ages::new_age(board, value)).collect(),
                ..Default::default()
            }),
            Mode::Knows | Mode::Rated => Err(MetaError::NotFound),
        }
    }
    fn search(&self, _: &Ctx, _: &str, title: &str) -> wittyplay_meta::error::Result<Vec<Candidate>> {
        Ok(vec![Candidate { source: "igdb".into(), id: "42".into(), title: format!("{title} (found)"), score: 90, ..Default::default() }])
    }
    fn fetch(&self, _: &Ctx, _: &str, id: &str) -> wittyplay_meta::error::Result<Info> {
        if id == "42" {
            self.lookup(&Ctx::background(), &wittyplay_meta::types::Query { title: "alpha".into(), ..Default::default() })
        } else {
            Err(MetaError::NotFound)
        }
    }
    fn test(&self, _: &Ctx) -> wittyplay_meta::error::Result<String> {
        Ok("Fake DB answered".into())
    }
}

fn png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    b.extend_from_slice(&[0; 64]);
    b
}

struct Rig {
    _dir: tempfile::TempDir,
    _data: tempfile::TempDir,
    app: Arc<App>,
    worker: Arc<Worker>,
    host: witty::host::HostClient,
    told: Arc<Mutex<Told>>,
    keys: Arc<Mutex<BTreeMap<String, String>>>,
    source: Arc<Fake>,
    net: Arc<MockHttp>,
    tasks: crate::tasks::tests::Page,
}

async fn rig() -> Rig {
    let r = running_rig().await;
    r.worker.hold(); // asking for work kicks the worker; the tests run it themselves, by `work`
    r
}

/// A rig whose worker has its own thread, as in the module: it starts when it is first kicked.
async fn running_rig() -> Rig {
    let told = Arc::new(Mutex::new(Told::default()));
    let keys = Arc::new(Mutex::new(BTreeMap::new()));
    let tasks = crate::tasks::tests::Page::default();
    let (dir, host) = serve(Server { told: told.clone(), keys: keys.clone(), tasks: tasks.clone() }).await;
    let data = tempfile::tempdir().unwrap();
    let app = Arc::new(App::new(Some(data.path().to_path_buf())));
    let source = Arc::new(Fake { asked: Mutex::new(vec![]), mode: Mutex::new(Mode::Knows) });
    let s = source.clone();
    let builder: Builder = Arc::new(move |_| -> Built { (vec![s.clone() as Arc<dyn Source>], None) });
    let net = Arc::new(MockHttp::new(|_| Response { status: 200, headers: vec![], body: png() }));
    let worker = Worker::new(app.clone(), host.clone(), tokio::runtime::Handle::current(), net.clone(), Some(builder));
    app.worker_slot().set(worker.clone()).ok();
    Rig { _dir: dir, _data: data, app, worker, host, told, keys, source, net, tasks }
}

fn queue(app: &App, id: i64, title: &str, file: &str) {
    app.enqueue_game(&Enqueued {
        item_id: id,
        library_id: 1,
        console: "snes".into(),
        title: title.into(),
        files: vec![file.into()],
        ..Default::default()
    })
    .unwrap();
}

async fn work(r: &Rig) {
    let w = r.worker.clone();
    tokio::task::spawn_blocking(move || w.work()).await.unwrap();
}

fn admin() -> Who {
    Who { id: 1, admin: true, ..Default::default() }
}

/// A game queued is asked about, what is found goes to the server's item, and its picture is
/// downloaded once and given to the server.
#[tokio::test]
async fn finds_details_and_sets_the_item() {
    let r = rig().await;
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    work(&r).await;
    let row = r.app.game_row(5).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.tries), ("done", 0));
    {
        let told = r.told.lock().unwrap();
        let (id, p) = told.patches.first().expect("the item was updated");
        assert_eq!(id, "5");
        assert_eq!(p.year, Some(1994));
        assert_eq!(p.fields["wittyplay.overview"], "A fine game.");
        assert_eq!(p.fields["wittyplay.studio"], "Studio X");
        assert_eq!(p.fields["wittyplay.genres"], json!(["Action"]));
        assert_eq!(p.fields["wittyplay.provider"], "game:igdb");
        assert_eq!(told.images, vec![("5".to_string(), "poster".to_string(), png().len())]);
    }
    assert_eq!(r.net.count(), 1, "the picture is downloaded once");
    let d = r.app.game_details_of(5).unwrap();
    assert_eq!((d.match_source.as_str(), d.confidence, d.players, d.released.as_str()), ("igdb", 95, 2, "1994-05-01"));
    assert_eq!(d.credits.len(), 1);
    // a second round asks nobody
    r.app.exec("UPDATE wittyplay_game_details SET status = 'pending' WHERE item_id = 5", &[]).unwrap();
    work(&r).await;
    assert_eq!(r.source.asked.lock().unwrap().len(), 1, "an answer is kept, not asked for again");
    assert_eq!(r.net.count(), 1);
}

/// A game's age goes to the server before anything else about it, by the strictest board, so the server can hold
/// people's age limits to it. One the server doesn't take keeps nothing else back, and a server that fails is told again.
#[tokio::test]
async fn the_server_is_told_a_games_age_first() {
    for (says, status) in [(0, "done"), (409, "done"), (403, "done"), (500, "pending")] {
        let r = rig().await;
        *r.source.mode.lock().unwrap() = Mode::Rated;
        r.told.lock().unwrap().refuses_rating = says;
        queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
        work(&r).await;
        let told = r.told.lock().unwrap();
        let (id, first) = told.patches.first().expect("the item was updated");
        let rating = first.rating.as_ref().expect("the age comes first");
        assert_eq!((id.as_str(), rating.system.as_str(), rating.value.as_str()), ("5", "age", "16"), "{says}");
        assert!(first.fields.is_empty() && first.title.is_none(), "on its own: {first:?}");
        let rest = told.patches.iter().any(|(_, p)| p.fields.get("wittyplay.contentRating") == Some(&json!("PEGI 16")));
        assert_eq!((rest, r.app.game_row(5).unwrap().unwrap().status.as_str()), (says != 500, status), "{says}");
        if says != 500 {
            continue;
        }
        // It waits before it tells the server again, and then nobody is asked again.
        assert_eq!((told.patches.len(), r.app.game_row(5).unwrap().unwrap().tries), (1, 1));
        drop(told);
        r.told.lock().unwrap().refuses_rating = 0;
        r.app.exec("UPDATE wittyplay_game_details SET next_try = 0 WHERE item_id = 5", &[]).unwrap();
        work(&r).await;
        assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "done");
        assert_eq!(r.source.asked.lock().unwrap().len(), 1);
    }
}

/// A round of work is one row in the server's Tasks, with its parts and how far each has got. A
/// round with nothing to do makes none, and cancelling the row leaves the rest of the games for
/// later.
#[tokio::test]
async fn a_round_is_a_task_that_can_be_cancelled() {
    let r = rig().await;
    work(&r).await;
    assert!(r.tasks.0.lock().unwrap().is_empty(), "a row was made with nothing to do");
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    queue(&r.app, 6, "Beta Run", "snes/Beta Run.sfc");
    work(&r).await;
    let all = r.tasks.0.lock().unwrap().clone();
    assert_eq!((all.len(), all[0].0.as_str()), (1, "Finding out about games"));
    let said: Vec<String> = all[0].1.iter().filter_map(|p| p.detail.clone()).collect();
    for want in ["Identifying games: 0 of 2", "Finding details: 0 of 2", "Fetching pictures: 0 of 1"] {
        assert!(said.iter().any(|s| s == want), "{want} is not in {said:?}");
    }
    assert_eq!(r.tasks.ended(0).0, Some(witty::host::TaskPatchState::Done));

    r.worker.requeue_all().unwrap();
    r.app.exec("DELETE FROM wittyplay_game_answers", &[]).unwrap();
    let asked = r.source.asked.lock().unwrap().len();
    r.app.tasks.on_cancelled(&json!({"id": "t2"}));
    work(&r).await;
    assert_eq!(r.source.asked.lock().unwrap().len(), asked, "a cancelled round went on");
    assert!(r.tasks.ended(1).1.starts_with("Stopped."));
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "pending");
    work(&r).await;
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "done", "the next round takes up what was left");
}

/// A source that fails is asked again later, with a longer wait each time; one that asks to wait is
/// left alone until then; a bad key pauses it for an hour.
#[tokio::test]
async fn failing_sources_back_off() {
    let r = rig().await;
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    *r.source.mode.lock().unwrap() = Mode::Down;
    work(&r).await;
    let row = r.app.game_row(5).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.tries), ("pending", 1));
    let next: i64 =
        r.app.db().unwrap().lock().query_row("SELECT next_try FROM wittyplay_game_details WHERE item_id = 5", [], |x| x.get(0)).unwrap();
    assert!(next > crate::worker::unix_now() + 200, "waits five minutes or so: {next}");
    assert_eq!(backoff(0).as_secs(), 300);
    assert_eq!(backoff(1).as_secs(), 600);
    assert_eq!(backoff(20).as_secs(), 76_800, "five minutes doubled eight times");
    // asked to wait: nothing is asked meanwhile, and nothing counts as a failure
    r.app.exec("UPDATE wittyplay_game_details SET status = 'pending', next_try = 0, tries = 0 WHERE item_id = 5", &[]).unwrap();
    *r.source.mode.lock().unwrap() = Mode::Wait;
    work(&r).await;
    let asked = r.source.asked.lock().unwrap().len();
    r.app.exec("UPDATE wittyplay_game_details SET next_try = 0 WHERE item_id = 5", &[]).unwrap();
    work(&r).await;
    assert_eq!(r.source.asked.lock().unwrap().len(), asked, "left alone until it said it could be asked");
    assert_eq!(r.app.game_row(5).unwrap().unwrap().tries, 0);
    let st = r.worker.status();
    assert_eq!(st["paused"][0]["source"], "igdb");
    // a key it doesn't accept
    r.app.exec("UPDATE wittyplay_game_details SET status = 'pending', next_try = 0 WHERE item_id = 5", &[]).unwrap();
    *r.source.mode.lock().unwrap() = Mode::Key;
    r.worker.requeue_all().unwrap();
    work(&r).await;
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "pending");
}

/// Choosing a match, locking it and clearing it.
#[tokio::test]
async fn matches_are_chosen_locked_and_cleared() {
    let r = rig().await;
    let host = r.worker_host();
    let plain = Who { id: 2, ..Default::default() };
    assert_eq!(do_search(&r.app, &host, &plain, 5, None).await.unwrap_err().status, 403);
    let (_, s) = do_search(&r.app, &host, &admin(), 5, Some("  zelda  ")).await.unwrap();
    assert_eq!((s["query"].clone(), s["results"][0]["title"].clone()), (json!("zelda"), json!("zelda (found)")));
    assert_eq!(s["failed"], json!([]));
    let (_, s) = do_search(&r.app, &host, &admin(), 5, None).await.unwrap();
    assert_eq!(s["query"], "Alpha Quest");
    assert_eq!(
        do_match(&r.app, &host, &admin(), 5, b"{}").await.unwrap_err().message,
        "say which game this is, or whether to lock the match"
    );
    assert_eq!(do_match(&r.app, &host, &admin(), 5, br#"{"source":"igdb","id":"nope"}"#).await.unwrap_err().status, 404);
    let (_, d) = do_match(&r.app, &host, &admin(), 5, br#"{"source":"igdb","id":"42"}"#).await.unwrap();
    assert_eq!((d["locked"].clone(), d["matchMethod"].clone(), d["confidence"].clone()), (json!(true), json!("manual"), json!(100)));
    let (_, d) = do_match(&r.app, &host, &admin(), 5, br#"{"lock":false}"#).await.unwrap();
    assert_eq!(d["locked"], false);
    let (_, d) = do_unmatch(&r.app, &host, &admin(), 5)
        .await
        .map(|(s, _)| (s, serde_json::to_value(r.app.game_details_of(5).unwrap()).unwrap()))
        .unwrap();
    assert_eq!((d["locked"].clone(), d["matchSource"].clone(), d["confidence"].clone()), (json!(true), json!(""), json!(0)));
    assert_eq!(do_unmatch(&r.app, &host, &plain, 5).await.unwrap_err().status, 403);
    assert_eq!(do_metadata(&r.app, &host, &admin(), 99).await.unwrap_err().message, "game not found");
}

/// What only an administrator may see is left out of a game's details for anyone else.
#[tokio::test]
async fn details_hide_files_from_people() {
    let r = rig().await;
    let host = r.worker_host();
    r.app
        .exec("INSERT INTO wittyplay_game_details(item_id, crcs, serial, chosen_entry) VALUES(5, 'deadbeef', 'SLUS-1', 'a.sfc')", &[])
        .unwrap();
    let (_, a) = do_metadata(&r.app, &host, &admin(), 5).await.unwrap();
    assert_eq!((a["crcs"].clone(), a["serial"].clone(), a["entry"].clone()), (json!("deadbeef"), json!("SLUS-1"), json!("a.sfc")));
    let (_, p) = do_metadata(&r.app, &host, &Who { id: 2, ..Default::default() }, 5).await.unwrap();
    assert!(p.get("crcs").is_none() && p.get("serial").is_none() && p.get("entry").is_none());
}

/// Sources are listed in the owner's order with no key shown, a test says what happened and saves
/// nothing, and new keys ask games again.
#[tokio::test]
async fn sources_keys_and_tests() {
    let r = rig().await;
    let plain = Who { id: 2, ..Default::default() };
    assert_eq!(do_sources(&r.app, &plain).await.unwrap_err().status, 403);
    let (_, v) = do_sources(&r.app, &admin()).await.unwrap();
    assert_eq!(v["sources"][0]["id"], "igdb");
    assert_eq!((v["sources"][0]["on"].clone(), v["sources"][0]["ready"].clone()), (json!(true), json!(true)));
    let (_, v) = do_put_sources(&r.app, &admin(), br#"{"sources":[{"id":"igdb","on":false},{"id":"nonsense","on":true}]}"#).await.unwrap();
    assert_eq!(v["sources"][0]["on"], false);
    let (_, t) = do_source_test(&r.app, &admin(), "igdb", br#"{"fields":{"igdbClientId":"abc"}}"#).await.unwrap();
    assert_eq!((t["ok"].clone(), t["message"].clone()), (json!(true), json!("Fake DB answered")));
    assert_eq!(do_source_test(&r.app, &admin(), "nope", b"{}").await.unwrap_err().status, 404);
    assert_eq!(do_source_test(&r.app, &plain, "igdb", b"{}").await.unwrap_err().status, 403);
    // a game looked up is asked again when a key changes
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    r.app.exec("UPDATE wittyplay_game_details SET status = 'done' WHERE item_id = 5", &[]).unwrap();
    let w = r.worker.clone();
    tokio::task::spawn_blocking(move || w.read_keys()).await.unwrap();
    r.keys.lock().unwrap().insert("rawgKey".into(), "k1".into());
    let w = r.worker.clone();
    tokio::task::spawn_blocking(move || w.read_keys()).await.unwrap();
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "pending");
    let (_, st) = do_meta_status(&r.app, &admin()).await.unwrap();
    assert_eq!((st["keysSet"].clone(), st["total"].clone(), st["pending"].clone()), (json!(true), json!(1), json!(1)));
    assert_eq!(do_meta_refetch(&r.app, &admin()).await.unwrap().0, 202);
}

/// Refreshing a library sends its games to be looked up again and says how far it has got.
#[tokio::test]
async fn library_refresh_counts() {
    let r = rig().await;
    assert_eq!(
        do_library_refresh(&r.app, &admin(), 1).await.unwrap_err().message,
        "WittyPlay knows no games in this library yet. Scan it first."
    );
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    queue(&r.app, 6, "Beta Run", "snes/Beta Run.sfc");
    work(&r).await;
    let (s, v) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, v["games"].clone()), (202, json!(2)));
    assert_eq!(do_library_refresh(&r.app, &Who { id: 2, ..Default::default() }, 1).await.unwrap_err().status, 403);
    let st = library_refresh_state(&r.app, 1).unwrap();
    assert_eq!((st["games"].clone(), st["waiting"].clone(), st["running"].clone()), (json!(2), json!(2), json!(true)));
    assert!(st["since"].as_i64().unwrap() > 0);
    assert_eq!(refresh_words(&st), "Looking up 0 of 2");
}

/// Questions go to free local sources first, and facets count what a library's games hold.
#[tokio::test]
async fn order_and_facets() {
    assert_eq!(
        fetch_order(&["igdb".into(), "wikidata".into(), "libretro".into(), "screenscraper".into()]),
        vec!["libretro".to_string(), "wikidata".into(), "screenscraper".into(), "igdb".into()]
    );
    let r = rig().await;
    let host = r.worker_host();
    r.app.exec("INSERT INTO wittyplay_game_details(item_id, players, franchise) VALUES(5, 2, 'Quest'), (6, 2, 'Quest')", &[]).unwrap();
    let (_, f) = do_facets(&r.app, &host, Some("1"), "").await.unwrap();
    assert_eq!(f["players"], json!([{"value": "2", "count": 2}]));
    assert_eq!(f["series"], json!([{"value": "Quest", "count": 2}]));
    assert_eq!(f["letters"], json!([{"value": "A", "count": 1}, {"value": "B", "count": 1}]));
    assert_eq!(do_facets(&r.app, &host, Some("0"), "").await.unwrap_err().message, "library not found");
    assert_eq!(do_facets(&r.app, &host, None, "").await.unwrap_err().status, 404);
    let (_, f) = do_facets(&r.app, &host, Some("1"), "nes").await.unwrap();
    assert_eq!(f["letters"], json!([]));
}

/// Games the server no longer has are forgotten.
#[tokio::test]
async fn prune_forgets_gone_games() {
    let r = rig().await;
    queue(&r.app, 5, "Alpha Quest", "x.sfc");
    queue(&r.app, 77, "Gone", "y.sfc");
    r.app.exec("INSERT INTO wittyplay_game_pictures(item_id, source, look, updated_at) VALUES(77, 'admin', '{}', 0)", &[]).unwrap();
    let w = r.worker.clone();
    tokio::task::spawn_blocking(move || w.prune_games()).await.unwrap();
    assert!(r.app.game_row(5).unwrap().is_some());
    assert!(r.app.game_row(77).unwrap().is_none());
    assert!(r.app.game_ids("SELECT item_id FROM wittyplay_game_pictures", &[]).unwrap().is_empty());
}

impl Rig {
    fn worker_host(&self) -> witty::host::HostClient {
        self.host.clone()
    }
}

/// With looking things up online turned off, no source is asked and nothing is fetched; turned on, the game that
/// waited is looked up.
#[tokio::test]
async fn nothing_is_asked_while_online_lookups_are_off() {
    let r = rig().await;
    crate::online::set_online(&r.app, false).unwrap();
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    work(&r).await;
    assert_eq!((r.source.asked.lock().unwrap().len(), r.net.count()), (0, 0));
    crate::online::set_online(&r.app, true).unwrap();
    work(&r).await;
    assert_eq!((r.source.asked.lock().unwrap().len(), r.net.count()), (1, 1));
}
