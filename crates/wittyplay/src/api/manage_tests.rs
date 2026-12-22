// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Who may run the commands and see the rows that put a library right: an administrator alone, and never a profile
//! with games turned off. Each is refused before anything is read, an upload included.

use super::commands;
use super::route_tests::{Places, admin, plain};
use crate::engine::coretest::test_app;
use crate::sources::{Ask, Ctx, Viewer, answer_for};
use crate::testhost::serve;
use crate::web::Who;
use serde_json::json;
use witty::module::CommandRequest;

const COMMANDS: &[&str] = &[
    "review.add",
    "review.ignore",
    "review.forget",
    "match.pick",
    "match.accept",
    "match.lock",
    "match.wrong",
    "match.auto",
    "look.set",
    "look.import",
    "file.save",
    "file.picture",
    "file.pictureFirst",
    "file.pictureRemove",
    "file.import",
    "file.writeout",
    "convert.stop",
];

const SOURCES: &[&str] = &[
    "wittyplay.review",
    "wittyplay.reviewFile",
    "wittyplay.matches",
    "wittyplay.looks",
    "wittyplay.file",
    "wittyplay.convert",
];

fn request() -> CommandRequest {
    let params = json!({"upload": "u1", "id": "1", "role": "boxfront", "level": "all", "key": "picture", "value": "case"});
    CommandRequest {
        screen: "wittyplay-file".into(),
        item: Some("7".into()),
        params: serde_json::from_value(params).unwrap(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_with_games_on_puts_a_library_right() {
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    let (_sock, host) = serve(Places { data: dir.path().to_path_buf(), native: dir.path().join("native") }).await;
    let kid = Who { id: 3, profile: "kids".into(), limited: true, ..Default::default() };
    let off = Who { limits: vec!["games".into()], ..admin() };
    for who in [plain(), kid, off] {
        for name in COMMANDS {
            let e = commands::run(&app, &host, &host, &who, name, &request()).await.unwrap_err();
            assert_eq!(e.status, 403, "{name} for {who:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn their_rows_are_given_to_an_administrator_alone() {
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    let (_sock, host) = serve(Places { data: dir.path().to_path_buf(), native: dir.path().join("native") }).await;
    let params = json!({"item": "7", "library": "1", "line": "1"});
    let ask = Ask { params: params.as_object().cloned().unwrap(), offset: 0, limit: 0 };
    let adult = Viewer { id: 2, kind: "adult".into(), ..Default::default() };
    let off = Viewer { id: 1, admin: true, cannot: vec!["games".into()], ..Default::default() };
    for who in [adult, off, Viewer::default()] {
        let ctx = Ctx { app: &app, host: &host, module: &host, who: &who, ask: &ask };
        for name in SOURCES {
            assert!(answer_for(&ctx, name).await.unwrap().items.is_empty(), "{name} for {who:?}");
        }
    }
}
