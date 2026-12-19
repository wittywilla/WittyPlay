// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The app without a window: the host starts with the module and answers, the first run's folder is
//! kept and used, and stopping stops everything.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use std::path::{Path, PathBuf};
use tower::ServiceExt;
use witty_api::host::ListItemsParams;
use wittyplay_app::{
    core::{Core, Settings, owner},
    library, paths, server,
};

/// The module's folder: this repository.
fn module_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// The module's program, built if the test run hasn't built it.
pub fn module_program() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    if let Some(p) = paths::module_program(None, &exe) {
        return p;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = std::process::Command::new(cargo).args(["build", "-q", "-p", "wittyplay"]).current_dir(module_dir()).status().unwrap();
    assert!(built.success(), "the module's program didn't build");
    paths::module_program(None, &exe).expect("the module's program is beside the test's")
}

fn settings(data: &Path) -> Settings {
    Settings { data: data.to_path_buf(), module_dir: module_dir(), module_program: module_program(), downloads: data.join("downloads") }
}

/// Whether a program with this id is running.
pub fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).split_whitespace().any(|w| w == pid.to_string())
    } else {
        std::process::Command::new("kill").args(["-0", &pid.to_string()]).output().is_ok_and(|o| o.status.success())
    }
}

/// The host starts with the module in it, says hello, and the module answers a route as the owner.
/// Stopping the app ends the module's program, and nothing of it is left running.
#[tokio::test]
async fn the_host_starts_with_the_module_and_stops_it() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(settings(data.path())).await.unwrap();
    assert!(core.first_run());
    let health = core.health().await.unwrap();
    assert_eq!(health["route"], 200, "{health}");
    assert_eq!(health["host"]["module"], "wittyplay", "{health}");
    let pid = health["module"].as_u64().expect("the module's program runs") as u32;
    assert!(alive(pid));
    core.stop().await;
    assert!(core.host().is_none());
    for _ in 0..50 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the module's program {pid} still runs after stop");
}

/// The first run has no folder. The folder chosen is kept in the app's folder, is the library of the
/// host, and is used again when the app is started the next time.
#[tokio::test]
async fn the_chosen_folder_is_kept_and_used() {
    let data = tempfile::tempdir().unwrap();
    let games = tempfile::tempdir().unwrap();
    std::fs::write(games.path().join("Alpha Quest.nes"), b"NES\x1a-alpha").unwrap();
    std::fs::write(games.path().join("readme.txt"), b"not a game").unwrap();
    let listed = |core: &Core| {
        let host = core.host().unwrap();
        let client = host.client(Some(&owner()));
        async move { client.list_items(&ListItemsParams { library: Some(library::LIBRARY.into()), ..Default::default() }).await.unwrap().items }
    };

    let core = Core::start(settings(data.path())).await.unwrap();
    assert!(core.first_run());
    assert!(listed(&core).await.is_empty());
    core.set_folders(&[games.path().to_string_lossy().into_owned()]).await.unwrap();
    assert!(!core.first_run());
    let items = listed(&core).await;
    assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Alpha Quest"]);
    assert_eq!(items[0].kind, "game");
    core.stop().await;
    assert!(data.path().join("config.json").is_file());

    let again = Core::start(settings(data.path())).await.unwrap();
    assert!(!again.first_run());
    assert_eq!(again.folders().len(), 1);
    assert_eq!(listed(&again).await.len(), 1);
    // Changing it later: another folder replaces the first.
    let other = tempfile::tempdir().unwrap();
    again.set_folders(&[other.path().to_string_lossy().into_owned()]).await.unwrap();
    assert!(listed(&again).await.is_empty());
    again.stop().await;
}

/// A folder that isn't there is refused, and the folders stay as they were.
#[tokio::test]
async fn a_folder_that_is_not_there_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(settings(data.path())).await.unwrap();
    assert!(core.set_folders(&[data.path().join("nope").to_string_lossy().into_owned()]).await.is_err());
    assert!(core.first_run());
    core.stop().await;
}

/// Only the window that was given the key gets in, the name of the request must be the app's own,
/// and a view's files need the view's key.
#[tokio::test]
async fn only_the_window_with_the_key_gets_in() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(settings(data.path())).await.unwrap();
    let host = "127.0.0.1:4321".to_owned();
    let door = server::Door::new(core.clone(), host.clone());
    let app = server::router(door.clone());
    let get = |uri: String, cookie: Option<String>, host: String| {
        let mut r = Request::builder().method("GET").uri(uri).header(header::HOST, host);
        if let Some(c) = cookie {
            r = r.header(header::COOKIE, c);
        }
        app.clone().oneshot(r.body(Body::empty()).unwrap())
    };
    // No cookie.
    assert_eq!(get("/_app/state".into(), None, host.clone()).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    // Another name for this computer (a site pointing its own name here).
    assert_eq!(
        get("/_app/state".into(), Some(door.cookie()), "evil.example".into()).await.unwrap().status(),
        StatusCode::MISDIRECTED_REQUEST
    );
    // The key opens the window and gives it the cookie.
    let key = door.url().split_once('?').unwrap().1.to_owned();
    let r = get(format!("/?{key}"), None, host.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert!(r.headers()[header::SET_COOKIE].to_str().unwrap().starts_with(&door.cookie()));
    // With the cookie: the state, which says it is a first run.
    let r = get("/_app/state".into(), Some(door.cookie()), host.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(body["firstRun"], true);
    assert_eq!(body["module"], "wittyplay");
    // A view's files need its key.
    assert_eq!(get("/view/wrong/games/index.html".into(), None, host).await.unwrap().status(), StatusCode::NOT_FOUND);
    core.stop().await;
}

/// The window's folder chooser: the folder is kept through the page's own route, and a request that
/// says it comes from another site is refused.
#[tokio::test]
async fn the_page_chooses_the_folder() {
    let data = tempfile::tempdir().unwrap();
    let games = tempfile::tempdir().unwrap();
    let core = Core::start(settings(data.path())).await.unwrap();
    let host = "127.0.0.1:4322".to_owned();
    let door = server::Door::new(core.clone(), host.clone());
    let app = server::router(door.clone());
    let put = |origin: &str| {
        Request::builder()
            .method("PUT")
            .uri("/_app/folders")
            .header(header::HOST, &host)
            .header(header::COOKIE, door.cookie())
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::json!({ "folders": [games.path()] }).to_string()))
            .unwrap()
    };
    assert_eq!(app.clone().oneshot(put("http://evil.example")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert!(core.first_run());
    assert_eq!(app.clone().oneshot(put(&format!("http://{host}"))).await.unwrap().status(), StatusCode::OK);
    assert!(!core.first_run());
    core.stop().await;
}
