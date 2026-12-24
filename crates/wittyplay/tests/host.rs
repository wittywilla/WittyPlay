// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The built module program under the SDK's host, as a server runs it: it starts and says hello,
//! answers a route, takes a socket, hears an event and stops when told to.

mod patient;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query};
use axum::http::Request;
use axum::response::Response;
use axum::routing::get;
use futures_util::StreamExt;
use patient::patient;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path as File, PathBuf};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use witty_host::{Kind, Options, SocketWanted, WittyHost, people};

/// The module's folder as it is installed: its declarations, and a stand-in page for each view (the pages
/// are built by the web tools, and the host only serves them).
fn module_folder() -> tempfile::TempDir {
    let root = File::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    for name in ["witty.json", "icon.svg", "api.json", "settings.json", "screens.json", "native.json", "docs/description.md"] {
        let to = dir.path().join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root.join(name), to).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(root.join("witty.json")).unwrap()).unwrap();
    for view in manifest["views"].as_object().unwrap().values() {
        let at = dir.path().join(view["root"].as_str().unwrap());
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("index.html"), "<!doctype html><title>view</title>").unwrap();
    }
    dir
}

fn start(dir: &File) -> WittyHost {
    let checked = witty_manifest::check(dir, None);
    let found: Vec<String> = checked.found.iter().map(ToString::to_string).collect();
    // Shown with a failure: a host that answers nothing is most often a manifest with errors.
    eprintln!("manifest check: {found:#?}");
    let manifest = checked.manifest.unwrap_or_else(|| panic!("{found:?}"));
    let commands = manifest.processes.keys().map(|n| (n.clone(), vec![env!("CARGO_BIN_EXE_wittyplay").to_string()])).collect();
    WittyHost::start(patient(Options::new(dir, manifest, checked.routes, commands))).unwrap()
}

async fn call(h: &WittyHost, person: usize, method: &str, path: &str, body: &str) -> (u16, Value) {
    let r = Request::builder().method(method).uri(path).header("content-type", "application/json").body(Body::from(body.to_string()));
    let a = h.request(people().get(person), r.unwrap()).await.unwrap_or_else(|p| panic!("{method} {path}: {p}"));
    let status = a.status().as_u16();
    let bytes = to_bytes(a.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// What a host's own web server does for a socket, on a port of this machine.
async fn web(h: &WittyHost) -> String {
    let h = h.clone();
    let app = Router::new().route(
        "/api/socket/{op}",
        get(move |Path(op): Path<String>, Query(q): Query<BTreeMap<String, String>>, ws: WebSocketUpgrade| {
            let h = h.clone();
            async move {
                let r: Response = h.accept_socket(ws, &op, q.get("ticket").map_or("", String::as_str), None).await;
                r
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(l, app).await });
    at
}

/// The first file under `dir` whose name ends so.
fn find(dir: &File, ending: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(found) = find(&p, ending) {
                return Some(found);
            }
        } else if p.to_string_lossy().ends_with(ending) {
            return Some(p);
        }
    }
    None
}

async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} never came");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_module_starts_answers_takes_a_socket_hears_events_and_stops() {
    let dir = module_folder();
    let h = start(dir.path());

    // The first call starts the program; it says hello and then answers the route.
    let (status, controllers) = call(&h, 1, "GET", "/game-controllers", "").await;
    assert_eq!(status, 200, "{controllers}");
    assert!(controllers.is_object(), "{controllers}");
    let pid = h.processes()["main"].pid().expect("the module runs");

    // A socket reaches the module's own handler, which says there is no such game.
    let at = web(&h).await;
    let wanted = SocketWanted {
        view: "player".into(),
        operation: "openPlayStreamSocket".into(),
        path: [("sid".to_string(), "nothing".to_string())].into(),
        query: BTreeMap::new(),
    };
    let url = h.socket_url(&format!("http://{at}"), &people()[1], &wanted).unwrap();
    let stream = tokio::net::TcpStream::connect(&at).await.unwrap();
    let (mut socket, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
    let said = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match socket.next().await.expect("closed without a word").unwrap() {
                Message::Text(t) => return t.to_string(),
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("{other:?}"),
            }
        }
    })
    .await
    .expect("an answer in time");
    assert!(said.contains("No such game is being played."), "{said}");
    drop(socket);

    // A picture uploaded on a page is read from the host by the module, and stands behind that person's controllers.
    let mut png = std::io::Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(64, 48).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let id = h.upload(png.into_inner(), "beach.png", "image/png");
    let said = h.upload_command(people().get(1), "background.upload", "wittyplay-background", &id).await.unwrap();
    assert!(!said.message.is_empty(), "{said:?}");
    let (_, kept) = call(&h, 1, "GET", "/game-background", "").await;
    assert!(kept["version"].as_i64().unwrap() > 0, "{kept}");
    let (_, other) = call(&h, 2, "GET", "/game-background", "").await;
    assert_eq!(other["version"], 0, "{other}");

    // An event is delivered and acted on: what a person kept goes when they do.
    let profile = json!({"name": "Mine", "kind": "gamepad", "console": "snes"}).to_string();
    let (status, made) = call(&h, 2, "POST", "/game-profiles", &profile).await;
    assert_eq!(status, 201, "{made}");
    let database = find(h.data(), wittyplay_store::FILE).expect("the module's database");
    let person = people()[2].id.clone();
    let named = person.clone();
    let kept = move || -> i64 {
        let db = rusqlite::Connection::open(&database).unwrap();
        db.query_row(
            "SELECT COUNT(*) FROM wittyplay_profiles JOIN wittyplay_people p ON p.id = user_id WHERE p.person = ?",
            [&named],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(kept(), 1);
    h.delete_person(&person);
    wait_for("the person's things going", || kept() == 0).await;
    let entries = h.record().since(0);
    assert!(entries.iter().any(|e| e.kind == Kind::Event && e.data["type"] == "user.deleted"), "{entries:?}");

    // Told to stop, it does, by itself.
    h.stop().await;
    let entries = h.record().since(0);
    let complaints: Vec<&Value> = entries
        .iter()
        .filter(|e| e.kind == Kind::Log)
        .map(|e| &e.data)
        .filter(|d| {
            let text = d.to_string();
            text.contains("the host ended this process") || text.contains("panicked") || text.contains("wasn't handled")
        })
        .collect();
    assert!(complaints.is_empty(), "{complaints:?}");
    assert!(!File::new(&format!("/proc/{pid}/exe")).exists() || !cfg!(target_os = "linux"), "still running");
}
