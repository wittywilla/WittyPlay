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
    for _ in 0..50 {
        if r.net.count() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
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
