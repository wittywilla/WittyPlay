// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The route that looks one game up again (`POST /games/{id}/metadata/refresh`), on the rig the
//! parent's tests share: a fake server, a fake source and a fake network.

use super::*;

/// Refreshing one game forgets what the sources said and the pictures kept, sends it to be looked up again
/// from the start, and the next round asks the sources again and fetches the picture again; only an
/// administrator may, and only for a game the server has.
#[tokio::test]
async fn refreshing_one_game_looks_it_up_again_from_the_start() {
    let r = rig().await;
    let host = r.worker_host();
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    work(&r).await;
    assert_eq!((r.app.game_row(5).unwrap().unwrap().status.as_str(), r.source.asked.lock().unwrap().len()), ("done", 1));
    assert_eq!(r.net.count(), 1, "the picture came once");
    assert_eq!(r.told.lock().unwrap().patches.len(), 1);

    let plain = Who { id: 2, ..Default::default() };
    assert_eq!(do_game_refresh(&r.app, &host, &plain, 5).await.unwrap_err().status, 403, "only an administrator");
    assert_eq!(do_game_refresh(&r.app, &host, &admin(), 99).await.unwrap_err().message, "game not found");
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "done", "a refusal changed nothing");

    let (s, v) = do_game_refresh(&r.app, &host, &admin(), 5).await.unwrap();
    assert_eq!((s, v), (202, json!({"started": true})));
    let row = r.app.game_row(5).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.tries), ("pending", 0), "waiting to be looked up again");
    let answers: i64 =
        r.app.db().unwrap().lock().query_row("SELECT COUNT(*) FROM wittyplay_game_answers WHERE item_id = 5", [], |x| x.get(0)).unwrap();
    assert_eq!(answers, 0, "what the sources said is forgotten");

    work(&r).await;
    assert_eq!(r.app.game_row(5).unwrap().unwrap().status, "done", "looked up again");
    assert_eq!(r.source.asked.lock().unwrap().len(), 2, "the source was asked again");
    let art: (String, String, i64) = r
        .app
        .db()
        .unwrap()
        .lock()
        .query_row("SELECT poster_ref, poster_url, art_wanted FROM wittyplay_game_details WHERE item_id = 5", [], |x| {
            Ok((x.get(0)?, x.get(1)?, x.get(2)?))
        })
        .unwrap();
    assert_eq!(r.net.count(), 2, "the picture was fetched again (poster_ref, poster_url, art_wanted: {art:?})");
}

/// A network that keeps how long each request was given, answering with a picture.
struct Timed(Asked);

/// Each address asked for, and the time it was given.
type Asked = Arc<Mutex<Vec<(String, Option<std::time::Duration>)>>>;

impl wittyplay_meta::http::Http for Timed {
    fn send(&self, ctx: &Ctx, req: &wittyplay_meta::http::Request, _: usize) -> Result<Response, String> {
        self.0.lock().unwrap().push((req.url.clone(), ctx.remaining()));
        Ok(Response { status: 200, headers: vec![], body: png() })
    }
}

/// A game's screenshot is fetched by WittyPlay the first time anyone looks, given no more than a
/// minute, kept on the server and served from there after that; a number with no picture, a game
/// that isn't there and an address that isn't a web one answer "no such picture".
#[tokio::test(flavor = "multi_thread")]
async fn a_games_art_is_fetched_once_and_served_from_the_server() {
    let told = Arc::new(Mutex::new(Told::default()));
    let (_dir, host) = serve(Server { told, keys: Arc::default(), tasks: Default::default() }).await;
    let data = tempfile::tempdir().unwrap();
    let app = Arc::new(App::new(Some(data.path().to_path_buf())));
    let asked = Arc::default();
    let builder: Builder = Arc::new(|_| -> Built { (vec![], None) });
    let worker =
        Worker::new(app.clone(), host.clone(), tokio::runtime::Handle::current(), Arc::new(Timed(Arc::clone(&asked))), Some(builder));
    worker.hold();
    app.worker_slot().set(worker).ok();
    queue(&app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    let art = r#"[{"ref":"https://pictures.example.org/shot.png","kind":"screenshot"},{"ref":"file:///etc/passwd","kind":"screenshot"}]"#;
    app.exec("UPDATE wittyplay_game_details SET art = ? WHERE item_id = 5", &[&art]).unwrap();

    let first = do_art(&app, &host, 5, "0").await.unwrap();
    assert!(first.starts_with(app.game_images_dir()), "{first:?}");
    assert_eq!(std::fs::read(&first).unwrap(), png());
    assert_eq!(do_art(&app, &host, 5, "0").await.unwrap(), first);
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "fetched once: {asked:?}");
        let (url, given) = &asked[0];
        assert_eq!(url, "https://pictures.example.org/shot.png");
        let given = given.expect("the fetch has a time limit");
        assert!(given <= std::time::Duration::from_secs(60), "{given:?}");
    }
    for (id, n) in [(5, "1"), (5, "2"), (99, "0")] {
        assert_eq!(do_art(&app, &host, id, n).await.unwrap_err().status, 404, "game {id}, picture {n}");
    }
    assert_eq!(do_art(&app, &host, 5, "x").await.unwrap_err().status, 400);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// Refreshing a library of more games than one batch holds sends every one of them to be looked up
/// again, forgets the pictures kept for them, and asking again while it runs queues none twice.
#[tokio::test]
async fn a_library_larger_than_one_batch_is_refreshed_whole() {
    let r = rig().await;
    let games = i64::try_from(crate::details::REFRESH_CHUNK * 2 + 100).unwrap();
    for id in 1..=games {
        queue(&r.app, id, &format!("Game {id}"), &format!("snes/Game {id}.sfc"));
    }
    let kept = r.app.game_images_dir();
    std::fs::create_dir_all(&kept).unwrap();
    // One picture in each batch, and one nothing refers to.
    let pictured = [1, 401, games];
    for id in pictured {
        let reference = format!("https://pictures.example.org/{id}.png");
        r.app
            .exec("UPDATE wittyplay_game_details SET status = 'done', tries = 3, poster_ref = ? WHERE item_id = ?", &[&reference, &id])
            .unwrap();
        std::fs::write(kept.join(crate::details::image_name(&reference, ".png")), png()).unwrap();
    }
    std::fs::write(kept.join("game-other.png"), png()).unwrap();

    for status in [202, 200] {
        let (s, v) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
        assert_eq!((s, v["games"].clone()), (status, json!(games)));
    }
    let st = library_refresh_state(&r.app, 1).unwrap();
    assert_eq!((st["games"].clone(), st["waiting"].clone(), st["running"].clone()), (json!(games), json!(games), json!(true)));
    let fresh: i64 = r
        .app
        .db()
        .unwrap()
        .lock()
        .query_row("SELECT COUNT(*) FROM wittyplay_game_details WHERE status = 'pending' AND tries = 0 AND poster_ref = ''", [], |x| {
            x.get(0)
        })
        .unwrap();
    assert_eq!(fresh, games);
    let left: Vec<_> = std::fs::read_dir(&kept).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(left, ["game-other.png"], "the refreshed games' pictures are gone");
}

/// PLAY-565: a library asked to be refreshed while its refresh is still going answers with how far that has got, and
/// what has been looked up since stays looked up, after a restart too. Once it is over, asking starts another.
#[tokio::test]
async fn a_library_still_being_refreshed_is_not_queued_again() {
    let r = rig().await;
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    queue(&r.app, 6, "Beta Run", "snes/Beta Run.sfc");
    work(&r).await;
    let (s, v) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, v["started"].clone(), v["waiting"].clone()), (202, json!(true), json!(2)));

    // One of the two is done.
    r.app.exec("UPDATE wittyplay_game_details SET status = 'done', poster_ref = 'kept' WHERE item_id = 5", &[]).unwrap();
    let (s, again) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, again["started"].clone(), again["running"].clone()), (200, json!(false), json!(true)));
    assert_eq!((again["games"].clone(), again["waiting"].clone(), again["since"].clone()), (json!(2), json!(1), v["since"].clone()));
    let first = r.app.game_row(5).unwrap().unwrap();
    assert_eq!(first.status, "done", "what was looked up is not asked for again");

    // The module that starts next knows of it.
    let next = crate::app::App::new(r.app.dir.clone());
    assert_eq!(do_library_refresh(&next, &admin(), 1).await.unwrap().0, 200);
    // Another library isn't held up by it.
    assert_eq!(do_library_refresh(&next, &admin(), 2).await.unwrap_err().status, 404);

    // The worker finishes it, and the next ask starts from the beginning.
    r.app.exec("UPDATE wittyplay_game_details SET poster_ref = '' WHERE item_id = 5", &[]).unwrap();
    work(&r).await;
    assert_eq!(library_refresh_state(&r.app, 1).unwrap()["since"], 0);
    let (s, v) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, v["waiting"].clone()), (202, json!(2)));
}

/// Waits for something the worker's own thread does.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let by = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < by, "waited for {what}");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// PLAY-565: a library's refresh an administrator cancelled in Tasks waits, and asking for it again carries it on from
/// where it was, by the worker's own thread, without starting another.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_library_refresh_carries_on_when_asked_again() {
    let r = running_rig().await;
    queue(&r.app, 5, "Alpha Quest", "snes/Alpha Quest (USA).sfc");
    queue(&r.app, 6, "Beta Run", "snes/Beta Run.sfc");
    r.app.tasks.on_cancelled(&json!({"id": "t1"}));
    let (s, first) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, first["waiting"].clone()), (202, json!(2)));
    until("the cancelled round to end", || r.tasks.0.lock().unwrap().len() == 1 && r.tasks.ended(0).1.starts_with("Stopped.")).await;
    until("the worker to rest", || !r.worker.busy()).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let st = library_refresh_state(&r.app, 1).unwrap();
    assert_eq!((st["running"].clone(), st["waiting"].clone()), (json!(true), json!(2)), "it waits where it was");
    assert!(r.source.asked.lock().unwrap().is_empty(), "nothing is asked while it is cancelled");

    let (s, again) = do_library_refresh(&r.app, &admin(), 1).await.unwrap();
    assert_eq!((s, again["started"].clone(), again["since"].clone()), (200, json!(false), first["since"].clone()));
    until("the refresh to be over", || library_refresh_state(&r.app, 1).unwrap()["since"] == 0).await;
    for id in [5, 6] {
        assert_ne!(r.app.game_row(id).unwrap().unwrap().status, "pending", "game {id} was looked up");
    }
    assert_eq!(r.source.asked.lock().unwrap().len(), 2, "each game was asked about once");
    r.worker.stop();
}
