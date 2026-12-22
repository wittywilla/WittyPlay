// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's log topics: what each feature writes names its topic, so an administrator who turns
//! the topic on gets those records, at the level a module runs at. The `capture` topic is the stream
//! crate's (`a_watched_game_reports_its_frame_rate_and_encoding_time`).

use super::games::{Req, do_play_game};
use super::play::do_stop_play;
use crate::log;
use crate::play::testkit::{archive_worker, game, run_games, setup, wait_for, who};
use crate::stderr_log::capture;
use serde_json::Value;
use std::sync::Arc;

/// A game run to its end writes what its core said (`core`) and how its runner ended (`runner`).
#[tokio::test(flavor = "multi_thread")]
async fn a_games_core_and_runner_are_logged_under_their_topics() {
    let seen = capture();
    if !archive_worker() {
        return;
    }
    let rom = tempfile::tempdir().unwrap();
    let path = rom.path().join("Game.wittytest");
    std::fs::write(&path, b"a test game").unwrap();
    let (_data, _sock, app, host, _live) = setup(vec![game(7, "wittytest", &path.to_string_lossy())]).await;
    if !run_games(&app) {
        return;
    }
    let app = Arc::new(app);
    let sam = who(3, "sam", "adult");
    let (status, info) = do_play_game(&app, &host, &host, &sam, "7", b"{}", &Req::default()).await.unwrap();
    assert_eq!(status, 201, "{info}");
    let sid = info["id"].as_str().unwrap().to_string();
    let of = |topic: &str| {
        let topic = topic.to_string();
        let sid = sid.clone();
        seen.lock().unwrap().iter().find(|r| r["topic"] == topic.as_str() && r["session"] == sid.as_str()).cloned()
    };
    wait_for(|| of(log::CORE).is_some()).await;
    assert_eq!(of(log::CORE).unwrap()["text"], "test game: loaded");
    assert!(of(log::RUNNER).is_none(), "not ended yet");
    do_stop_play(&app, &sam, &sid, None).await.unwrap();
    wait_for(|| of(log::RUNNER).is_some()).await;
    let ended: Value = of(log::RUNNER).unwrap();
    assert_eq!((ended["message"].as_str(), ended["level"].as_str()), (Some("the runner ended"), Some("DEBUG")), "{ended}");
}
