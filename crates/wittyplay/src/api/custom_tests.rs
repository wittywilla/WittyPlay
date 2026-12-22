// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores through their routes, with a real core (the fake core's shared library) that the real
//! runner test-loads: added by upload, by address and from the server's folder, then approved, cancelled,
//! replaced, rolled back and approved again after its file changed.

use super::custom::{
    do_approve, do_enable, do_get, do_reapprove, do_rollback, do_stage_cancel, do_stage_placed, do_stage_upload, do_stage_url,
};
use crate::app::App;
use crate::engine::coretest::{Games, test_app};
use crate::testhost::serve;
use crate::web::Who;
use bytes::Bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use witty::host::HostClient;
use wittyplay_cores::{Fetch, FetchError, FetchRequest, Fetched};

/// Where cargo put the fake core: beside the test program or in `deps` above it.
fn fake_core() -> Vec<u8> {
    let exe = std::env::current_exe().unwrap();
    let name = format!("{}wittyplay_fakecore{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let at: PathBuf = exe
        .ancestors()
        .skip(1)
        .flat_map(|d| [d.join(&name), d.join("deps").join(&name)])
        .find(|p| p.exists())
        .unwrap_or_else(|| panic!("the fake core isn't built above {}", exe.display()));
    std::fs::read(at).unwrap()
}

/// The fake core with a little more on its end: the same program under another checksum.
fn version(n: u8) -> Vec<u8> {
    let mut b = fake_core();
    b.extend_from_slice(&[n; 16]);
    b
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The internet: one address, which answers with whatever it is holding.
struct Net(Arc<Mutex<Vec<u8>>>);

impl Fetch for Net {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let body = self.0.lock().unwrap().clone();
        let length = Some(body.len() as u64);
        Ok(Fetched { status: 200, final_url: req.url.into(), content_length: length, body: Box::new(std::io::Cursor::new(body)) })
    }
}

struct Server {
    _data: tempfile::TempDir,
    _sock: tempfile::TempDir,
    app: App,
    host: HostClient,
    net: Arc<Mutex<Vec<u8>>>,
    games: Games,
}

fn admin() -> Who {
    Who { id: 1, admin: true, profile: "adult".into(), ..Default::default() }
}

/// Custom cores on, the real runner for test loads. `None`, with a word, where it isn't built.
async fn server() -> Option<Server> {
    let runner = match crate::play::testkit::runner() {
        Ok(r) => r.clone(),
        Err(e) => {
            eprintln!("SKIPPED: no runner: {e}");
            return None;
        }
    };
    let data = tempfile::tempdir().unwrap();
    let games = Games::of(vec![]);
    let (sock, host) = serve(games.clone()).await;
    let mut app = test_app(data.path());
    let net = Arc::new(Mutex::new(Vec::new()));
    (app.options.native_allowed, app.options.custom_locked) = (Some(true), Some(false));
    app.options.runner = Some(runner);
    app.options.fetch = Some(Arc::new(Net(net.clone())));
    let (s, _) = do_enable(&app, &host, &admin(), br#"{"enabled":true}"#).await.unwrap();
    assert_eq!(s, 200);
    Some(Server { _data: data, _sock: sock, app, host, net, games })
}

impl Server {
    /// The token of a stage that passed its test load.
    fn staged(done: crate::web::Done, bytes: &[u8]) -> String {
        let (s, v) = done.unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((s, v["report"]["sha256"].as_str()), (201, Some(sha(bytes).as_str())), "{v}");
        v["token"].as_str().unwrap().to_string()
    }

    async fn upload(&self, bytes: &[u8], replaces: &str) -> String {
        let done = do_stage_upload(&self.app, &self.host, &admin(), "mine_libretro.so", replaces, "", Bytes::copy_from_slice(bytes)).await;
        Self::staged(done, bytes)
    }

    async fn approve(&self, token: &str, body: Value) -> Value {
        let (s, v) =
            do_approve(&self.app, &self.host, &admin(), token, body.to_string().as_bytes()).await.unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(s, 200, "{v}");
        v
    }

    fn file(&self, id: &str, sum: &str) -> PathBuf {
        self.app.engine().unwrap().custom.store.core_path(id, sum)
    }

    async fn listed(&self) -> Value {
        do_get(&self.app, &self.host, &admin()).await.unwrap().1
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_uploaded_core_is_test_loaded_then_approved_or_cancelled() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await; // approving publishes the consoles
    let Some(s) = server().await else { return };
    let core = version(1);
    let token = s.upload(&core, "").await;

    // It is the stage of whoever made it, and approval needs the warning read.
    let other = Who { id: 9, ..admin() };
    assert_eq!(do_approve(&s.app, &s.host, &other, &token, br#"{"acknowledged":true}"#).await.unwrap_err().status, 404);
    assert_eq!(do_stage_cancel(&s.app, &other, &token).unwrap_err().status, 404);
    assert_eq!(do_approve(&s.app, &s.host, &admin(), &token, br#"{"id":"mine"}"#).await.unwrap_err().status, 400);

    let made = s
        .approve(
            &token,
            json!({"id": "mine", "acknowledged": true, "name": "Mine", "license": "MIT", "note": "built here", "consoles": ["nes"], "defaultFor": ["nes"]}),
        )
        .await;
    assert_eq!(
        (made["id"].as_str(), made["name"].as_str(), made["sha256"].as_str()),
        (Some("mine"), Some("Mine"), Some(sha(&core).as_str()))
    );
    assert_eq!(std::fs::read(s.file("mine", &sha(&core))).unwrap(), core, "kept");
    let v = s.listed().await;
    assert_eq!((v["cores"][0]["state"]["state"].as_str(), &v["cores"][0]["defaultFor"]), (Some("ok"), &json!(["nes"])), "{v}");
    assert!(s.games.audited("test-load-passed") && s.games.audited("added"));
    assert_eq!(do_approve(&s.app, &s.host, &admin(), &token, br#"{"acknowledged":true}"#).await.unwrap_err().status, 404, "used up");

    // One that is cancelled is gone.
    let token = s.upload(&version(2), "mine").await;
    assert_eq!(do_stage_cancel(&s.app, &admin(), &token).unwrap().0, 200);
    assert_eq!(do_stage_cancel(&s.app, &admin(), &token).unwrap_err().status, 404);
    assert_eq!(do_approve(&s.app, &s.host, &admin(), &token, br#"{"acknowledged":true}"#).await.unwrap_err().status, 404);
    assert!(!s.file("mine", &sha(&version(2))).exists());
    assert_eq!(s.listed().await["cores"][0]["sha256"], sha(&core), "as it was");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_core_fetched_from_an_address_replaces_one_which_can_be_rolled_back_and_approved_again() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await; // approving publishes the consoles
    let Some(s) = server().await else { return };
    let (first, second) = (version(1), version(2));
    let token = s.upload(&first, "").await;
    s.approve(&token, json!({"id": "mine", "acknowledged": true, "consoles": ["nes"]})).await;

    *s.net.lock().unwrap() = second.clone();
    let address = "https://93.184.216.34/mine_libretro.so";
    let wrong = json!({"url": address, "replaces": "mine", "sha256": sha(&first)}).to_string();
    let e = do_stage_url(&s.app, &s.host, &admin(), wrong.as_bytes()).await.unwrap_err();
    assert!(e.status == 422 && e.message.contains(&sha(&second)), "{} {}", e.status, e.message);
    let right = json!({"url": address, "replaces": "mine", "sha256": sha(&second)}).to_string();
    let token = Server::staged(do_stage_url(&s.app, &s.host, &admin(), right.as_bytes()).await, &second);
    let made = s.approve(&token, json!({"acknowledged": true})).await;
    assert_eq!((made["sha256"].as_str(), made["sourceUrl"].as_str()), (Some(sha(&second).as_str()), Some(address)), "{made}");
    assert!(s.games.audited("replaced"));

    // Back to the first, which is kept, and forward again: nothing was thrown away.
    for (to, bytes) in [(sha(&first), &first), (sha(&second), &second), (sha(&first), &first)] {
        let body = json!({ "sha256": to }).to_string();
        let (status, v) = do_rollback(&s.app, &s.host, &admin(), "mine", body.as_bytes()).await.unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((status, v["sha256"].as_str()), (200, Some(to.as_str())), "{v}");
        assert_eq!(&std::fs::read(s.file("mine", &to)).unwrap(), bytes);
    }
    assert!(s.games.audited("rolled-back"));

    // Its file changes under it: listed as changed until it passes a test load and is approved again.
    let changed = version(3);
    std::fs::write(s.file("mine", &sha(&first)), &changed).unwrap();
    assert_eq!(s.listed().await["cores"][0]["state"]["state"], "changed");
    let (status, v) = do_reapprove(&s.app, &s.host, &admin(), "mine").await.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((status, v["sha256"].as_str()), (200, Some(sha(&changed).as_str())), "{v}");
    assert_eq!(s.listed().await["cores"][0]["state"]["state"], "ok");
    assert!(s.games.audited("reapproved"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_put_in_the_servers_folder_is_staged_and_approved() {
    let _turn = crate::custom::CONSOLES_TURN.lock().await; // approving publishes the consoles
    let Some(s) = server().await else { return };
    let core = version(4);
    let folder = s.app.engine().unwrap().cores.dir.clone();
    std::fs::create_dir_all(&folder).unwrap();
    let placed = folder.join(format!("placed_libretro{}", std::env::consts::DLL_SUFFIX));
    std::fs::write(&placed, &core).unwrap();
    let v = s.listed().await;
    let key = v["placed"][0]["key"].as_str().unwrap_or_else(|| panic!("not listed: {v}")).to_string();
    let body = json!({ "key": key }).to_string();
    let token = Server::staged(do_stage_placed(&s.app, &s.host, &admin(), body.as_bytes()).await, &core);
    s.approve(&token, json!({"id": "placed", "acknowledged": true})).await;
    assert_eq!(std::fs::read(s.file("placed", &sha(&core))).unwrap(), core);
    assert!(!placed.exists(), "it moved");
}
