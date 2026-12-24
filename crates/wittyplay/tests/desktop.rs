// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game shown through its emulator's own desktop, from the page's sockets to the container: the built module program
//! under the SDK's host, a made-up Docker daemon, and in place of the container a desktop (KasmVNC's socket) and an
//! input agent on this machine. No container is started and nothing makes a sound.
#![cfg(unix)]

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path as File;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket, UnixListener};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{Request as Asked, Response as Answered};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use witty::host::ItemPatch;
use witty_host::{Options, SocketWanted, WittyHost, people};

const IMAGE: &str = "ghcr.io/wittywilla/wittyplay-emu-test:1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The Docker daemon: one container at most, whose desktop and input agent are ports of this machine.
#[derive(Clone)]
struct Daemon(Arc<Mutex<Machine>>, broadcast::Sender<()>);

struct Machine {
    made: Option<Value>,
    running: bool,
    desktop: u16,
    agent: u16,
}

impl Daemon {
    fn start(dir: &File, desktop: u16, agent: u16) -> (Daemon, String) {
        let at = dir.join("docker.sock");
        let l = UnixListener::bind(&at).unwrap();
        let d = Daemon(Arc::new(Mutex::new(Machine { made: None, running: false, desktop, agent })), broadcast::channel(4).0);
        let me = d.clone();
        let app = Router::new().fallback(move |r: Request<Body>| {
            let me = me.clone();
            async move { me.answer(r).await }
        });
        tokio::spawn(async move { axum::serve(l, app).await });
        (d, format!("unix://{}", at.display()))
    }

    /// The container's program ends.
    fn exit(&self) {
        self.0.lock().unwrap().running = false;
        let _ = self.1.send(());
    }

    fn made(&self) -> Value {
        self.0.lock().unwrap().made.clone().expect("a container was made")
    }

    async fn answer(&self, r: Request<Body>) -> Response {
        let method = r.method().to_string();
        let path = r.uri().path().trim_start_matches("/v1.45").to_string();
        let body = to_bytes(r.into_body(), 1 << 20).await.unwrap();
        let headers = [("Api-Version", "1.45"), ("Ostype", "linux"), ("Content-Type", "application/json")];
        let said = |code: u16, v: Value| (StatusCode::from_u16(code).unwrap(), headers, v.to_string()).into_response();
        let empty = |code: u16| (StatusCode::from_u16(code).unwrap(), headers).into_response();
        match (method.as_str(), path.as_str()) {
            ("GET", "/_ping") => (headers, "OK").into_response(),
            ("GET", "/info") => said(
                200,
                json!({"Architecture": "x86_64", "NCPU": 8, "MemTotal": 32u64 << 30, "SecurityOptions": ["name=seccomp", "name=rootless"]}),
            ),
            ("POST", "/images/create") => said(200, json!({"status": "Image is up to date"})),
            ("GET", "/containers/json") => said(200, json!([])),
            ("GET", p) if p.starts_with("/networks/") => said(
                200,
                json!({"Id": "n1", "Name": "wittyplay", "Internal": true, "IPAM": {"Config": [{"Subnet": "172.30.0.0/16", "Gateway": "172.30.0.1"}]}}),
            ),
            ("GET", p) if p.starts_with("/images/") => said(200, json!({"Id": "sha256:1"})),
            ("POST", "/containers/create") => {
                self.0.lock().unwrap().made = Some(serde_json::from_slice(&body).unwrap());
                said(201, json!({"Id": "c1"}))
            }
            ("POST", "/containers/c1/start") => {
                self.0.lock().unwrap().running = true;
                empty(204)
            }
            ("POST", "/containers/c1/stop" | "/containers/c1/kill") => {
                self.exit();
                empty(204)
            }
            ("POST", "/containers/c1/wait") => {
                let mut ended = self.1.subscribe();
                while self.0.lock().unwrap().running {
                    let _ = ended.recv().await;
                }
                said(200, json!({"StatusCode": 0}))
            }
            ("GET", "/containers/c1/json") => {
                let m = self.0.lock().unwrap();
                let on = |port: u16| json!([{"HostIp": "127.0.0.1", "HostPort": port.to_string()}]);
                said(
                    200,
                    json!({
                        "Id": "c1", "Name": "/c1", "Image": "sha256:1", "Created": "2026-01-01T00:00:00Z",
                        "Config": {"Labels": m.made.as_ref().map(|v| v["Labels"].clone())},
                        "State": {"Running": m.running, "Paused": false, "Status": if m.running { "running" } else { "exited" }},
                        "NetworkSettings": {"Networks": {}, "Ports": {"6901/tcp": on(m.desktop), "7000/tcp": on(m.agent)}},
                    }),
                )
            }
            ("GET", "/containers/c1/logs") => (headers, "").into_response(),
            ("DELETE", "/containers/c1") => empty(204),
            _ => said(500, json!({"message": format!("{method} {path} was not expected")})),
        }
    }
}

/// What a desktop was asked with, and what its page said.
type Desk = (Vec<(String, String)>, WebSocketStream<TcpStream>);

/// A desktop that takes a socket the way KasmVNC's web server does: it answers "400" to one that names no origin or no
/// protocol (websocket.c, parse_handshake).
async fn desktop() -> (u16, mpsc::Receiver<Desk>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel(4);
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let mut asked = Vec::new();
            #[allow(clippy::result_large_err)] // the library's own shape for a refusal
            let look = |r: &Asked, mut a: Answered| {
                asked = r.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
                asked.push(("path".into(), r.uri().to_string()));
                let has = |n: &str| r.headers().contains_key(n);
                if !has("origin") || !has("sec-websocket-protocol") {
                    return Err(http::Response::builder().status(400).body(None).unwrap());
                }
                a.headers_mut().insert("Sec-WebSocket-Protocol", "binary".parse().unwrap());
                Ok(a)
            };
            if let Ok(ws) = tokio_tungstenite::accept_hdr_async(s, look).await {
                let _ = tx.send((asked, ws)).await;
            }
        }
    });
    (port, rx)
}

/// An input agent: its secret, then each message it's sent.
async fn agent() -> (u16, mpsc::UnboundedReceiver<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                let mut secret = String::new();
                let _ = s.read_line(&mut secret).await;
                let _ = tx.send(secret.trim().as_bytes().to_vec());
                while let Ok(n) = s.read_u8().await {
                    let mut m = vec![0; n as usize];
                    if s.read_exact(&mut m).await.is_err() || tx.send(m).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, rx)
}

/// The module's folder as it is installed, with a stand-in page for each view.
fn module_folder() -> tempfile::TempDir {
    let root = File::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    for name in ["witty.json", "api.json", "settings.json", "screens.json", "native.json", "docs/description.md"] {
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

struct Rig {
    h: WittyHost,
    at: String,
    game: String,
}

impl Rig {
    async fn call(&self, person: usize, method: &str, path: &str, body: Value) -> (u16, Value) {
        let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
        let r = Request::builder().method(method).uri(path).header("content-type", "application/json").body(body);
        let a = self.h.request(people().get(person), r.unwrap()).await.unwrap_or_else(|p| panic!("{method} {path}: {p}"));
        let status = a.status().as_u16();
        let bytes = to_bytes(a.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn open(&self, person: usize, operation: &str, path: &[(&str, &str)]) -> WebSocketStream<TcpStream> {
        self.open_with(person, operation, path, &[]).await
    }

    async fn open_with(&self, person: usize, operation: &str, path: &[(&str, &str)], query: &[(&str, &str)]) -> WebSocketStream<TcpStream> {
        let wanted = SocketWanted {
            view: "player".into(),
            operation: operation.into(),
            path: path.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            query: query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        };
        let url = self.h.socket_url(&format!("http://{}", self.at), &people()[person], &wanted).unwrap();
        tokio_tungstenite::client_async(url, TcpStream::connect(&self.at).await.unwrap()).await.unwrap().0
    }
}

async fn soon<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), f).await.unwrap_or_else(|_| panic!("{what} never came"))
}

/// The next message that says something, or `None` once closed.
async fn next(ws: &mut WebSocketStream<TcpStream>) -> Option<Message> {
    soon("a message", async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(WsError::ConnectionClosed | WsError::Protocol(_) | WsError::Io(_))) | None => return None,
                Some(m) => return Some(m.unwrap()),
            }
        }
    })
    .await
}

async fn word(ws: &mut WebSocketStream<TcpStream>) -> Value {
    match next(ws).await {
        Some(Message::Text(t)) => serde_json::from_str(&t).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// One player's controller: its number, its buttons, and nothing else moved.
fn pad(port: u8, buttons: u16) -> Vec<u8> {
    let mut m = vec![0u8; 13];
    m[0] = port;
    m[1..3].copy_from_slice(&buttons.to_le_bytes());
    m
}

async fn rig(daemon: &str) -> (Rig, [tempfile::TempDir; 2]) {
    let dir = module_folder();
    let keep = tempfile::tempdir().unwrap();
    let emulator = keep.path().join("data/emulators/cemu/1");
    std::fs::create_dir_all(&emulator).unwrap();
    let record = json!({"cemu": {"id": "cemu", "version": "1", "dir": emulator, "entry": "Cemu.AppImage", "sha256": "0".repeat(64), "source": "", "installedAt": 0}});
    std::fs::write(keep.path().join("data/emulators/installed.json"), record.to_string()).unwrap();

    let checked = witty_manifest::check(dir.path(), None);
    let found: Vec<String> = checked.found.iter().map(ToString::to_string).collect();
    let manifest = checked.manifest.unwrap_or_else(|| panic!("{found:?}"));
    assert!(checked.routes.is_some(), "{found:?}");
    let run = ["/usr/bin/env".to_string(), format!("DOCKER_HOST={daemon}"), env!("CARGO_BIN_EXE_wittyplay").to_string()];
    let commands = manifest.processes.keys().map(|n| (n.clone(), run.to_vec())).collect();
    let mut o = Options::new(dir.path(), manifest, checked.routes, commands);
    o.keep = Some(keep.path().to_path_buf());
    std::fs::create_dir_all(keep.path().join("data/bios")).unwrap();
    std::fs::write(keep.path().join("data/bios/keys.txt"), "").unwrap();
    let rom = keep.path().join("Test game 1.wux");
    std::fs::write(&rom, b"a game").unwrap();
    let rom = rom.to_string_lossy().into_owned();
    let h = WittyHost::start(o.item_files("41", "7", "game", "Test game 1", vec![(rom, b"a game".to_vec())])).unwrap();
    let console = ItemPatch { fields: [("wittyplay.console".to_string(), json!("wiiu"))].into(), ..Default::default() };
    h.client(None).update_item("41", &console).await.unwrap();
    let served = h.clone();
    let app = Router::new().route(
        "/api/socket/{op}",
        get(move |Path(op): Path<String>, Query(q): Query<BTreeMap<String, String>>, ws: WebSocketUpgrade| {
            let h = served.clone();
            async move { h.accept_socket(ws, &op, q.get("ticket").map_or("", String::as_str), None).await }
        }),
    );
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(l, app).await });
    let r = Rig { h, at, game: "41".into() };
    let set = json!({"docker.enabled": true, "docker.runtime": "docker", "docker.publishLoopback": true, "docker.memoryMB": 8192, "docker.images": {"cemu": IMAGE}});
    let (status, said) = r.call(0, "PUT", "/docker/settings", set).await;
    assert_eq!(status, 200, "{said}");
    (r, [dir, keep])
}

/// PLAY-342, PLAY-500: the player's page has the desktop's picture, keys and pointer, and its controllers, until the
/// game ends, and nobody else has any of it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "the SDK's test host can't yet say an item's moduleKind, so it has no game of this module's"]
async fn a_desktop_is_played_through_the_module() {
    let sockets = tempfile::tempdir().unwrap();
    let (desktop_port, mut desktops) = desktop().await;
    let (agent_port, mut pads) = agent().await;
    let (daemon, address) = Daemon::start(sockets.path(), desktop_port, agent_port);
    let (r, _folders) = rig(&address).await;

    let (status, s) = r.call(1, "POST", &format!("/games/{}/play/emulator", r.game), json!({"emulator": "cemu"})).await;
    assert_eq!(status, 201, "{s}");
    assert_eq!(s["backend"], "docker+kasmvnc", "{s}");
    let (sid, ticket) = (s["id"].as_str().unwrap(), s["desktop"].as_str().unwrap());
    let env = daemon.made()["Env"].clone();
    let env_of =
        |k: &str| env.as_array().unwrap().iter().find_map(|v| v.as_str()?.strip_prefix(k)?.strip_prefix('=').map(str::to_string)).unwrap();

    // Without the ticket there is nothing there.
    let mut wrong = r.open(1, "kasmSocket", &[("sid", sid), ("ticket", &"0".repeat(64))]).await;
    assert_eq!(word(&mut wrong).await["code"], "no-session");

    // With it, the desktop is asked with its own password, in the way it takes, and what each side says reaches the other.
    let mut page = r.open(1, "kasmSocket", &[("sid", sid), ("ticket", ticket)]).await;
    let (asked, mut desk) = soon("the desktop being asked", desktops.recv()).await.unwrap();
    let asked: BTreeMap<_, _> = asked.into_iter().collect();
    assert_eq!(asked["authorization"], wittyplay_docker::basic_auth_header(&env_of("WITTYPLAY_KASM_TOKEN")));
    assert_eq!((asked["path"].as_str(), asked["sec-websocket-protocol"].as_str()), ("/websockify", "binary"));
    assert!(!asked.contains_key("cookie"), "{asked:?}");
    desk.send(Message::Binary(b"RFB 003.008\n".to_vec().into())).await.unwrap();
    assert_eq!(next(&mut page).await, Some(Message::Binary(b"RFB 003.008\n".to_vec().into())));
    page.send(Message::Binary(vec![4, 1, 0, 0, 0, 0, 0, 0x61].into())).await.unwrap();
    assert_eq!(next(&mut desk).await, Some(Message::Binary(vec![4, 1, 0, 0, 0, 0, 0, 0x61].into())), "a key press");
    // A picture larger than a host lets one message be comes whole, in parts.
    let picture: Vec<u8> = (0..1_500_000u32).map(|i| (i % 251) as u8).collect();
    desk.send(Message::Binary(picture.clone().into())).await.unwrap();
    let mut came = Vec::new();
    while came.len() < picture.len() {
        let Some(Message::Binary(b)) = next(&mut page).await else { panic!("the picture stopped at {}", came.len()) };
        came.extend_from_slice(&b);
    }
    assert!(came == picture, "the picture is the same");
    let (_, list) = r.call(1, "GET", "/docker/sessions", Value::Null).await;
    assert_eq!(list[0]["viewers"], 1, "{list}");

    // The controllers go beside it: only the player's, only for players there are, and let go of when the page leaves.
    let mut other = r.open(2, "desktopInputSocket", &[("sid", sid)]).await;
    assert_eq!(word(&mut other).await["code"], "no-session", "someone else's controller");
    let mut hands = r.open(1, "desktopInputSocket", &[("sid", sid)]).await;
    for m in [pad(3, 1), vec![1, 2, 3], pad(0, 1 << 8)] {
        hands.send(Message::Binary(m.into())).await.unwrap();
    }
    assert_eq!(soon("the agent's secret", pads.recv()).await.unwrap(), env_of("WITTYPLAY_INPUT_TOKEN").into_bytes());
    assert_eq!(soon("a button", pads.recv()).await.unwrap(), pad(0, 1 << 8), "the only message for a player there is");
    drop(hands);
    assert!(soon("letting go", pads.recv()).await.unwrap().iter().all(|b| *b == 0), "nothing is held");

    // A connection that drops while the game runs is simply opened again.
    drop(desk);
    drop(page);
    let mut page = r.open(1, "kasmSocket", &[("sid", sid), ("ticket", ticket)]).await;
    let (_, desk) = soon("the desktop being asked again", desktops.recv()).await.unwrap();

    // The emulator closes: the page is told so, in words, and there's no way back in.
    daemon.exit();
    drop(desk);
    let last = word(&mut page).await;
    assert_eq!((last["type"].as_str(), last["text"].as_str()), (Some("ended"), Some("The emulator closed.")), "{last}");
    let mut late = r.open(1, "kasmSocket", &[("sid", sid), ("ticket", ticket)]).await;
    assert_eq!(word(&mut late).await["code"], "no-session");
    r.h.stop().await;
}

/// The tone the page's own tests decode and measure (web/browser/desktop.test.mjs), as Opus packets.
fn tone() -> Vec<Vec<u8>> {
    use base64::Engine;
    let at = File::new(env!("CARGO_MANIFEST_DIR")).join("../../web/browser/fixtures/tone.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(at).unwrap()).unwrap();
    let decode = |p: &Value| base64::engine::general_purpose::STANDARD.decode(p.as_str().unwrap()).unwrap();
    v["packets"].as_array().unwrap().iter().map(decode).collect()
}

/// Sends the tone the way the container's FFmpeg does, and checks that the page gets each packet whole.
async fn plays(tone: &[Vec<u8>], port: &str, page: &mut WebSocketStream<TcpStream>) {
    let container = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for (n, packet) in tone.iter().enumerate() {
        let time = u32::try_from(n).unwrap() * 480;
        let mut rtp = vec![0x80, wittyplay_ipc::RTP_OPUS, 0, n as u8];
        rtp.extend_from_slice(&time.to_be_bytes());
        rtp.extend_from_slice(&[0, 0, 0, 1]);
        rtp.extend_from_slice(packet);
        container.send_to(&rtp, format!("127.0.0.1:{port}")).await.unwrap();
        let mut want = vec![0x12];
        want.extend_from_slice(&time.to_le_bytes());
        want.extend_from_slice(packet);
        assert_eq!(next(page).await, Some(Message::Binary(want.into())), "packet {n}");
    }
}

/// The next time the container is asked for its sound some other way than `was`.
async fn asked_other_than(was: u8, pads: &mut mpsc::UnboundedReceiver<Vec<u8>>) -> u8 {
    soon("the sound being asked for", async {
        loop {
            let m = pads.recv().await.expect("the agent is there");
            if let [0xB8, how] = m[..]
                && how != was
            {
                return how;
            }
        }
    })
    .await
}

/// A desktop's sound reaches its page as the packets the container encoded. The container is asked for it only while a
/// page listens, again after the page or the input agent's connection went, and never by someone without the ticket.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "the SDK's test host can't yet say an item's moduleKind, so it has no game of this module's"]
async fn a_desktops_sound_is_encoded_only_while_someone_listens() {
    let sockets = tempfile::tempdir().unwrap();
    let (desktop_port, _desktops) = desktop().await;
    let (agent_port, mut pads) = agent().await;
    let (daemon, address) = Daemon::start(sockets.path(), desktop_port, agent_port);
    let (r, _folders) = rig(&address).await;
    let (status, s) = r.call(1, "POST", &format!("/games/{}/play/emulator", r.game), json!({"emulator": "cemu"})).await;
    assert_eq!(status, 201, "{s}");
    let (sid, ticket) = (s["id"].as_str().unwrap(), s["desktop"].as_str().unwrap());
    let made = daemon.made();
    let env: BTreeMap<&str, &str> = made["Env"].as_array().unwrap().iter().filter_map(|v| v.as_str()?.split_once('=')).collect();
    assert_eq!(env["WITTYPLAY_RTP_HOST"], "host.docker.internal");
    let port = env["WITTYPLAY_RTP_AUDIO"];

    let mut wrong = r.open(1, "desktopSoundSocket", &[("sid", sid), ("ticket", &"0".repeat(64))]).await;
    assert_eq!(word(&mut wrong).await["code"], "no-session");
    let _picture = r.open(1, "kasmSocket", &[("sid", sid), ("ticket", ticket)]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pads.try_recv().is_err(), "nothing is asked for while only the picture is watched");

    let tone = tone();
    let at = [("sid", sid), ("ticket", ticket)];
    let mut page = r.open(1, "desktopSoundSocket", &at).await;
    assert_eq!(asked_other_than(0, &mut pads).await, 1, "Opus");
    plays(&tone, port, &mut page).await;
    // Muted: the page closes it, and the container stops.
    drop(page);
    assert_eq!(asked_other_than(1, &mut pads).await, 0, "off");
    let mut page = r.open(1, "desktopSoundSocket", &at).await;
    assert_eq!(asked_other_than(0, &mut pads).await, 1, "Opus again");
    plays(&tone, port, &mut page).await;
    // A page that can't decode Opus.
    drop(page);
    assert_eq!(asked_other_than(1, &mut pads).await, 0, "off");
    let mut page = r.open_with(1, "desktopSoundSocket", &at, &[("as", "pcm")]).await;
    assert_eq!(asked_other_than(0, &mut pads).await, 2, "samples");

    daemon.exit();
    let last = word(&mut page).await;
    assert_eq!((last["type"].as_str(), last["code"].as_str()), (Some("ended"), Some("no-session")), "{last}");
    r.h.stop().await;
}
