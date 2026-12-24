// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Route tests: the actions of a running game, its
//! screenshots, accepting an invite to a running game, installing and removing a core, choosing a
//! console's core, the controller-profile routes and the picture behind the controller screen. Each
//! test calls the route's own handler over a host reached through a local socket, as the other route
//! tests do. Nothing here reaches the internet or makes a sound: a core is "downloaded" from a server
//! on this machine, and games run on the runner's built-in test core.

use super::background::{do_delete as background_delete, do_image, do_upload};
use super::cores::{do_console_core_get, do_console_core_put, do_install, do_install_progress, do_remove};
use super::games::{Req, do_play_game};
use super::invites::{do_invite_accept, do_invite_send, join_route};
use super::play::{do_get_play, do_play_action, do_play_screenshot, do_stop_play};
use super::profiles::{do_active, do_copy, do_create, do_delete, do_export, do_import, do_list, do_put};
use super::shots::{do_delete_shot, do_get_shot, do_keep_screenshot, list_shots};
use crate::app::App;
use crate::decide::preferred_cores;
use crate::engine::coretest::{Games, game as plain_game, put_cores, set_card, test_app};
use crate::play::game::ROUTE_BASE;
use crate::play::testkit::{archive_worker, game, run_games, setup, wait_for, who};
use crate::testhost::{Bare, serve};
use crate::web::{Done, Who};
use serde_json::{Value, json};
use sha2::Digest;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{HostApi, HostClient, NativeFile, NativePath, User};
use wittyplay_cores::{Builds, Fetch, FetchError, FetchRequest, Fetched, can_download, file_name};
use wittyplay_stream::gpu::GpuProbe;

pub(super) fn ok(d: Done) -> Value {
    let (s, v) = d.unwrap_or_else(|e| panic!("{e:?}"));
    assert!(s == 200 || s == 201, "{s} {v}");
    v
}

pub(super) fn status(d: Done) -> u16 {
    match d {
        Ok((s, _)) => s,
        Err(e) => e.status,
    }
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub(super) fn admin() -> Who {
    Who { id: 1, admin: true, profile: "adult".into(), ..Default::default() }
}

pub(super) fn plain() -> Who {
    Who { id: 2, profile: "adult".into(), ..Default::default() }
}

// ---------------------------------------------------------------- a running game

/// A server with one game on the runner's test core, and the accounts the online tests use.
struct Table {
    _data: tempfile::TempDir,
    _sock: tempfile::TempDir,
    _rom: tempfile::TempDir,
    app: Arc<App>,
    host: HostClient,
    owner: Who,
    alex: Who,
    sam: Who,
}

async fn table() -> Table {
    archive_worker();
    let rom = tempfile::tempdir().unwrap();
    let path = rom.path().join("Game.wittytest");
    std::fs::write(&path, b"a test game").unwrap();
    let (data, sock, app, host, live) = setup(vec![game(7, "wittytest", &path.to_string_lossy())]).await;
    run_games(&app);
    let (owner, alex, sam) = (who(1, "owner", "adult"), who(2, "alex", "adult"), who(3, "sam", "adult"));
    *live.0.users.lock().unwrap() =
        [&owner, &alex, &sam].iter().map(|p| User { id: p.id.to_string(), name: p.name.clone(), admin: p.admin, avatar: None }).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    for p in [&owner, &alex, &sam] {
        app.play.profiles.set(p.id, &p.profile, now);
    }
    Table { _data: data, _sock: sock, _rom: rom, app: Arc::new(app), host, owner, alex, sam }
}

impl Table {
    /// Sam starts game 7; the game's id.
    async fn start(&self) -> String {
        let (s, info) = do_play_game(&self.app, &self.host, &self.host, &self.sam, "7", b"{}", &Req::default()).await.unwrap();
        assert_eq!(s, 201, "{info}");
        info["id"].as_str().unwrap().to_string()
    }

    async fn act(&self, who: &Who, sid: &str, v: Value) -> Done {
        do_play_action(&self.app, who, sid, &bytes(&v)).await
    }
}

/// The disc, device, advance, option and pause actions each reach the game through the action route; a disc,
/// controller, option or value the core doesn't offer is refused with the reason, and only the host's own game
/// takes any of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_game_takes_disc_device_advance_option_and_pause_actions() {
    let t = table().await;
    let sid = t.start().await;
    let sess = t.app.play.manager.get(&sid).unwrap();

    // The test core says it comes on two discs: the second goes in, and the game is told which is in.
    assert_eq!(sess.info().discs, 2, "the core's discs");
    ok(t.act(&t.sam, &sid, json!({"type": "disc", "slot": 1})).await);
    wait_for(|| sess.info().disc == 1).await;
    for bad in [2, 255, -1] {
        let e = t.act(&t.sam, &sid, json!({"type": "disc", "slot": bad})).await.unwrap_err();
        assert!(e.status == 422 && e.message.contains("no such disc"), "disc {bad}: {e:?}");
    }

    // A kind of controller the core offered for the port is plugged in; one it didn't offer is refused.
    ok(t.act(&t.sam, &sid, json!({"type": "device", "port": 0, "device": 261})).await);
    assert_eq!(sess.info().devices[0].current, 261, "the controller now plugged in");
    let e = t.act(&t.sam, &sid, json!({"type": "device", "port": 0, "device": 9999})).await.unwrap_err();
    assert!(e.status == 422 && e.message.contains("no such kind of controller"), "{e:?}");
    assert_eq!(t.act(&t.sam, &sid, json!({"type": "device", "port": 5, "device": 1})).await.unwrap_err().status, 422, "a port with none");

    // A core option it lists is set, and the core says so; one it doesn't list, or a value it doesn't take, isn't.
    sess.wait_options().await;
    ok(t.act(&t.sam, &sid, json!({"type": "option", "key": "test_colours", "text": "inverted"})).await);
    wait_for(|| sess.core_options().iter().any(|o| o.key == "test_colours" && o.value == "inverted")).await;
    // The game's options list says what the running game has, next to what is saved for it.
    let listed = ok(crate::api::options::do_core_options(&t.app, &t.host, &t.sam, "7").await);
    assert_eq!(listed["running"]["test_colours"], "inverted", "{listed}");
    let idle = ok(crate::api::options::do_core_options(&t.app, &t.host, &t.alex, "7").await);
    assert_eq!(idle["running"], json!({}), "someone who isn't playing it: {idle}");
    for (key, text) in [("test_colours", "sepia"), ("no_such_option", "inverted")] {
        let e = t.act(&t.sam, &sid, json!({"type": "option", "key": key, "text": text})).await.unwrap_err();
        assert!(e.status == 422 && e.message.contains("doesn't offer"), "{key}={text}: {e:?}");
    }

    // Pausing and resuming take no more than the host asking; a paused game runs the frames it is told to,
    // at least one however few are asked for.
    ok(t.act(&t.sam, &sid, json!({"type": "pause", "on": true})).await);
    for n in [3.0, 0.0, 100_000.0] {
        ok(t.act(&t.sam, &sid, json!({"type": "advance", "value": n})).await);
    }
    wait_for(|| sess.screenshot().is_ok()).await;
    ok(t.act(&t.sam, &sid, json!({"type": "pause", "on": false})).await);

    // It is the host's game alone.
    for body in [json!({"type": "disc", "slot": 1}), json!({"type": "pause", "on": true}), json!({"type": "advance", "value": 1})] {
        assert_eq!(t.act(&t.alex, &sid, body).await.unwrap_err().status, 404, "someone else's game");
    }
    assert_eq!(do_stop_play(&t.app, &t.sam, &sid, None).await.unwrap().0, 200);
}

/// A running game's screenshot is a real PNG of what it draws, and keeping one puts it among the person's
/// memories of the game, where it is fetched, listed newest first and deleted; nobody else's reach it.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_games_screenshot_is_fetched_and_kept() {
    let t = table().await;
    let sid = t.start().await;
    let sess = t.app.play.manager.get(&sid).unwrap();
    // The game draws only for someone watching, or for the frames it is told to run.
    ok(t.act(&t.sam, &sid, json!({"type": "pause", "on": true})).await);
    ok(t.act(&t.sam, &sid, json!({"type": "advance", "value": 3})).await);
    wait_for(|| sess.screenshot().is_ok()).await;

    let (png_bytes, name) = do_play_screenshot(&t.app, &t.sam, &sid).unwrap();
    assert_eq!(name, "Game 7 screenshot");
    let info = png::Decoder::new(std::io::Cursor::new(&png_bytes)).read_info().expect("a PNG").info().clone();
    assert!(info.width > 0 && info.height > 0, "a picture with pixels");
    assert_eq!((info.width as i32, info.height as i32), (sess.info().width, sess.info().height), "the size the game draws at");
    assert_eq!(do_play_screenshot(&t.app, &t.alex, &sid).unwrap_err().status, 404, "someone else's game");

    // Keeping it: the answer says where it can be fetched, the file is the person's own, and it is the picture.
    let (s, kept) = do_keep_screenshot(&t.app, &t.sam, &sid).unwrap();
    assert_eq!(s, 201, "{kept}");
    let one = kept["name"].as_str().unwrap().to_string();
    assert_eq!((kept["itemId"].clone(), kept["url"].clone()), (json!(7), json!(format!("{ROUTE_BASE}/games/7/shots/{one}"))));
    let dir = t.app.save_dir(3, 7).unwrap().join("shots");
    assert!(dir.join(&one).is_file(), "the file was written");
    let got = do_get_shot(&t.app, &t.host, &t.sam, "7", &one).await.unwrap();
    assert_eq!(&got[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png::Decoder::new(std::io::Cursor::new(&got)).read_info().is_ok(), "the kept file is a whole PNG");
    assert_eq!(do_get_shot(&t.app, &t.host, &t.alex, "7", &one).await.unwrap_err().status, 404, "someone else's memory");
    assert_eq!(do_keep_screenshot(&t.app, &t.alex, &sid).unwrap_err().status, 404, "someone else's game");

    // A second one is listed before the first; deleting takes the file away.
    let (_, kept) = do_keep_screenshot(&t.app, &t.sam, &sid).unwrap();
    let two = kept["name"].as_str().unwrap().to_string();
    assert_ne!(one, two);
    assert_eq!(list_shots(&dir).iter().map(|s| s.name.clone()).collect::<Vec<_>>(), [two.clone(), one.clone()]);
    do_delete_shot(&t.app, &t.host, &t.sam, "7", &one).await.unwrap();
    assert!(!dir.join(&one).exists(), "the file stayed");
    assert_eq!(do_get_shot(&t.app, &t.host, &t.sam, "7", &one).await.unwrap_err().status, 404, "fetching it again");
    assert_eq!(do_stop_play(&t.app, &t.sam, &sid, None).await.unwrap().0, 200);
}

/// Accepting an invite to a game that is running gives the friend the next seat and says where to play it; the
/// invite is used up, a second friend takes the seat after, and an invite is only ever the invited one's.
#[tokio::test(flavor = "multi_thread")]
async fn accepting_an_invite_to_a_running_game_takes_a_seat() {
    let t = table().await;
    let sid = t.start().await;

    let (s, sent) = do_invite_send(&t.app, &t.host, &t.sam, "2").await.unwrap();
    assert_eq!(s, 201, "{sent}");
    let first = sent["id"].as_str().unwrap().to_string();
    assert_eq!(do_invite_accept(&t.app, &t.host, &t.owner, &first).await.unwrap_err().status, 404, "an invite for someone else");
    let (s, v) = do_invite_accept(&t.app, &t.host, &t.alex, &first).await.unwrap();
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        (v["sid"].clone(), v["seat"].clone(), v["itemId"].clone(), v["console"].clone(), v["host"].clone(), v["route"].clone()),
        (json!(sid), json!(1), json!(7), json!("wittytest"), json!("sam"), json!(join_route(7, &sid))),
        "{v}"
    );
    assert_eq!(v["userId"], json!(t.alex.id), "who took the seat: {v}");
    assert!(t.app.play.seats.holds(&sid, t.alex.id), "alex holds the seat");
    assert_eq!(do_get_play(&t.app, &t.alex, &sid, "", "").unwrap().0, 200, "the game can be watched from that seat");
    assert_eq!(do_invite_accept(&t.app, &t.host, &t.alex, &first).await.unwrap_err().status, 404, "an invite is used once");

    // The seat taken stays taken: the next friend is given the one after it.
    let (_, sent) = do_invite_send(&t.app, &t.host, &t.sam, "1").await.unwrap();
    let second = sent["id"].as_str().unwrap().to_string();
    let (s, v) = do_invite_accept(&t.app, &t.host, &t.owner, &second).await.unwrap();
    assert!(s == 200 && v["seat"] == 2 && v["sid"] == json!(sid), "{v}");
    assert_eq!(v["userId"], json!(t.owner.id), "{v}");
    assert_eq!(do_stop_play(&t.app, &t.sam, &sid, None).await.unwrap().0, 200);
}

/// A game that was running when games were turned off for its player can still be stopped by them.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_game_can_be_stopped_after_games_are_turned_off() {
    let t = table().await;
    let sid = t.start().await;
    let off = Who { limits: vec!["games".into()], limited: true, ..t.sam.clone() };
    assert_eq!(do_stop_play(&t.app, &off, &sid, None).await.unwrap().0, 200);
    assert_eq!(status(do_get_play(&t.app, &t.sam, &sid, "", "")), 404, "the game is over");
}

// ---------------------------------------------------------------- installing and removing a core

/// What a core download looks like from the server's side: a program on this machine that answers
/// every request with one status and body, and notes what was asked for.
pub(super) struct Download {
    pub(super) at: SocketAddr,
    pub(super) asked: Arc<Mutex<Vec<String>>>,
}

pub(super) fn download_server(status: u16, body: Vec<u8>) -> Download {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => req.extend_from_slice(&buf[..n]),
                }
            }
            let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
            noted.lock().unwrap().push(line.split(' ').nth(1).unwrap_or("").to_string());
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    Download { at, asked }
}

/// Reaches the core download host by way of the server on this machine. It holds to what the real client
/// holds to: only the download host, over https.
pub(super) struct ViaLocal(pub(super) SocketAddr);

impl Fetch for ViaLocal {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let path = req
            .url
            .strip_prefix("https://buildbot.libretro.com")
            .ok_or_else(|| FetchError::Other("the download tried to go somewhere else".into()))?;
        let mut s = TcpStream::connect(self.0).map_err(|e| FetchError::Other(e.to_string()))?;
        write!(s, "GET {path} HTTP/1.1\r\nHost: buildbot.libretro.com\r\nConnection: close\r\n\r\n")
            .map_err(|e| FetchError::Other(e.to_string()))?;
        let mut all = Vec::new();
        s.read_to_end(&mut all).map_err(|e| FetchError::Other(e.to_string()))?;
        let cut = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| FetchError::Other("no answer".into()))?;
        let head = String::from_utf8_lossy(&all[..cut]).to_string();
        let status = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        let body = all[cut + 4..].to_vec();
        Ok(Fetched {
            status,
            final_url: req.url.into(),
            content_length: Some(body.len() as u64),
            body: Box::new(std::io::Cursor::new(body)),
        })
    }
}

/// The host as it places and removes a core: files go from the module's data folder into its native folder.
pub(super) struct Places {
    pub(super) data: PathBuf,
    pub(super) native: PathBuf,
}

impl HostApi for Places {
    type Ctx = ();

    async fn verify_native(&self, (): (), b: NativeFile) -> Result<NativePath, Problem> {
        let from = self.data.join(&b.file);
        let to = self.native.join(from.file_name().unwrap());
        std::fs::create_dir_all(&self.native).map_err(|e| Problem::new(500, "WM500", "no folder", e.to_string()))?;
        std::fs::rename(&from, &to).map_err(|e| Problem::new(500, "WM500", "not placed", e.to_string()))?;
        Ok(NativePath { path: to.to_string_lossy().into_owned() })
    }

    async fn remove_native(&self, (): (), name: String) -> Result<(), Problem> {
        std::fs::remove_file(self.native.join(name)).map_err(|e| Problem::new(404, "WM404", "no such file", e.to_string()))
    }
}

/// A `native.json` that lists only `fceumm` for this system, with this body.
pub(super) fn listed(body: &[u8]) -> wittyplay_core::pins::Pins {
    let sha: String = sha2::Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
    let one = json!([{"name": file_name("fceumm"), "sha256": sha, "size": body.len(), "kind": "library",
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH}]);
    wittyplay_core::pins::Pins::parse(&one.to_string()).unwrap()
}

/// An app that downloads from `server` and a host that places what it downloads.
pub(super) async fn installer(dir: &Path, server: &Download) -> (App, HostClient, tempfile::TempDir) {
    installer_pinned(dir, server, None).await
}

/// As [`installer`], with a catalogue of its own: a stand-in build of `fceumm` for this system, pinned to
/// the hash and size of `lib` when given, so the test doesn't depend on `builds.json`.
async fn installer_pinned(dir: &Path, server: &Download, lib: Option<&[u8]>) -> (App, HostClient, tempfile::TempDir) {
    let native = dir.join("native");
    let mut app = test_app(dir);
    let (os, arch) = wittyplay_cores::builds::platform().expect("a system with cores");
    let (sha, size) =
        lib.map(|l| (sha2::Sha256::digest(l).iter().map(|b| format!("{b:02x}")).collect::<String>(), l.len())).unwrap_or_default();
    app.options.builds = Some(
        Builds::parse(&format!(
            r#"{{"builds":[{{"name":"fceumm","os":"{os}","arch":"{arch}","kind":"core","sha256":"{sha}","size":{size}}}]}}"#
        ))
        .unwrap(),
    );
    app.options.pins = Some(listed(lib.unwrap_or(b"a core's library")));
    app.options.native = Some(native.clone());
    app.options.fetch = Some(Arc::new(ViaLocal(server.at)));
    set_card(&app, GpuProbe { name: "A test card".into(), ..GpuProbe::default() });
    let (sock, host) = serve(Places { data: dir.to_path_buf(), native }).await;
    (app, host, sock)
}

/// A download of a console's core is placed by the host and then plays that console; taking it away again
/// removes the file and the record of the install, and a second removal says there is nothing to remove.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_is_installed_from_the_download_server_and_removed_again() {
    if !can_download() {
        return;
    }
    let lib = b"a core's library".to_vec();
    let zip = {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file(file_name("fceumm"), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(&lib).unwrap();
        z.finish().unwrap().into_inner()
    };
    let server = download_server(200, zip);
    let dir = tempfile::tempdir().unwrap();
    let (app, host, _sock) = installer_pinned(dir.path(), &server, Some(&lib)).await;
    let e = app.engine().unwrap();
    assert!(e.cores.find("fceumm").is_none(), "nothing installed yet");

    let (s, v) = do_install(&app, &host, &admin(), "fceumm").await.unwrap();
    assert_eq!(s, 200, "{v}");
    assert!(v["id"] == "fceumm" && v["source"] == "installed" && !v["sha256"].as_str().unwrap_or("").is_empty(), "the core: {v}");
    let asked = server.asked.lock().unwrap().clone();
    assert!(asked.len() == 1 && asked[0].contains("fceumm_libretro") && asked[0].ends_with(".zip"), "what was asked for: {asked:?}");
    let placed = dir.path().join("native").join(file_name("fceumm"));
    assert_eq!(std::fs::read(&placed).unwrap(), lib, "the host placed the library as it came");
    assert!(!dir.path().join("cores").join(file_name("fceumm")).exists(), "the download is moved, not copied");
    assert_eq!(do_install_progress(&app, &admin(), "fceumm").unwrap().1["installing"], false, "nothing is installing now");
    let (_, picker) = do_console_core_get(&app, &host, &admin(), "nes").await.unwrap();
    let fceumm = picker["choices"].as_array().unwrap().iter().find(|c| c["id"] == "fceumm").unwrap().clone();
    assert!(fceumm["installed"] == true && fceumm["source"] == "installed", "the picker sees it: {fceumm}");

    // Taking it away: the host removes the library, and the record of the install goes with it.
    assert_eq!(do_remove(&app, &host, &plain(), "fceumm").await.unwrap_err().status, 403, "only an administrator");
    let (s, v) = do_remove(&app, &host, &admin(), "fceumm").await.unwrap();
    assert!(s == 200 && v["ok"] == true, "{v}");
    assert!(!placed.exists(), "the library stayed");
    assert!(e.cores.find("fceumm").is_none(), "the core is still listed");
    assert!(!dir.path().join("cores").join("fceumm.core.json").exists(), "the record of the install stayed");
    assert_eq!(do_remove(&app, &host, &admin(), "fceumm").await.unwrap_err().status, 404, "nothing left to remove");
}

/// A core whose file at the source was replaced isn't installed, says so, and names a core that is here and plays the same
/// console, but none that would only have to be fetched too.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_replaced_at_its_source_is_not_installed_and_one_that_is_here_is_named() {
    if !can_download() {
        return;
    }
    let zip = {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file(file_name("fceumm"), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"a newer library").unwrap();
        z.finish().unwrap().into_inner()
    };
    let server = download_server(200, zip);
    for here in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, host, _sock) = installer_pinned(dir.path(), &server, Some(b"a core's library")).await;
        let pin = |id: &str| {
            json!({"name": file_name(id), "sha256": "0".repeat(64), "size": 1, "kind": "library",
                "os": std::env::consts::OS, "arch": std::env::consts::ARCH})
        };
        app.options.pins = wittyplay_core::pins::Pins::parse(&json!([pin("fceumm"), pin("nestopia")]).to_string());
        if here {
            std::fs::create_dir_all(dir.path().join("native")).unwrap();
            std::fs::write(dir.path().join("native").join(file_name("nestopia")), b"x").unwrap();
        }
        let (s, v) = do_install(&app, &host, &admin(), "fceumm").await.unwrap();
        let said = v["error"].as_str().unwrap();
        assert!(s == 502 && said.contains("no longer the one that was checked; nothing was installed"), "{v}");
        assert_eq!((v["alternative"]["id"] == "nestopia", said.contains("already here")), (here, here), "{v}");
        assert!(app.engine().unwrap().cores.find("fceumm").is_none(), "nothing was installed");
    }
}

/// A download server that has no such build says so in words, a download that isn't the zip it should be is
/// thrown away, and nothing is left behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_that_cannot_be_downloaded_leaves_nothing_behind() {
    if !can_download() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let gone = download_server(404, b"not here".to_vec());
    let (app, host, _sock) = installer(dir.path(), &gone).await;
    let (s, v) = do_install(&app, &host, &admin(), "fceumm").await.unwrap();
    assert_eq!(s, 502, "{v}");
    assert!(v["error"].as_str().unwrap().contains("isn't on the download server"), "{v}");
    assert_eq!(do_install(&app, &host, &admin(), "snes9x").await.unwrap_err().status, 404, "a core this server doesn't offer");
    assert_eq!(do_install(&app, &host, &plain(), "fceumm").await.unwrap_err().status, 403);

    let dir = tempfile::tempdir().unwrap();
    let junk = download_server(200, b"this is not a zip".to_vec());
    let (app, host, _sock) = installer(dir.path(), &junk).await;
    let (s, v) = do_install(&app, &host, &admin(), "fceumm").await.unwrap();
    assert_eq!(s, 502, "{v}");
    assert!(app.engine().unwrap().cores.find("fceumm").is_none(), "a bad download was installed");
    assert!(!dir.path().join("native").exists() && !dir.path().join("cores").join(file_name("fceumm")).exists(), "files were left");
}

// ---------------------------------------------------------------- a console's core

/// An administrator's choice of core for a console is kept and used in place of the first on the list, and
/// choosing nothing puts it back to automatic.
#[tokio::test]
async fn a_console_plays_on_the_core_an_administrator_chose() {
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    set_card(&app, GpuProbe { name: "A test card".into(), ..GpuProbe::default() });
    put_cores(&app, &["fceumm", "nestopia"]);
    let games = Games::of(vec![plain_game(7, 1, "nes")]);
    let (_sock, host) = serve(games.clone()).await;
    let effective = || async { do_console_core_get(&app, &host, &admin(), "nes").await.unwrap().1 };

    let v = effective().await;
    assert!(v["choice"] == "" && v["effective"] == "fceumm", "automatic picks the console's first core: {v}");

    let (s, v) = do_console_core_put(&app, &host, &admin(), "nes", br#"{"core":"nestopia"}"#).await.unwrap();
    assert!(s == 200 && v["core"] == "nestopia", "{v}");
    assert_eq!(preferred_cores(&app)["nes"], "nestopia", "kept in the settings");
    assert!(games.audited("console-default"), "written to the audit log");
    let v = effective().await;
    assert!(v["choice"] == "nestopia" && v["effective"] == "nestopia", "the chosen core plays: {v}");

    let (s, v) = do_console_core_put(&app, &host, &admin(), "nes", br#"{"core":""}"#).await.unwrap();
    assert!(s == 200 && v["core"] == "", "{v}");
    assert!(!preferred_cores(&app).contains_key("nes"), "automatic is no entry at all");
    let v = effective().await;
    assert!(v["choice"] == "" && v["effective"] == "fceumm", "back to automatic: {v}");
}

// ---------------------------------------------------------------- controller profiles

/// A server with a game on SNES, the module's own folder, and the profile routes' two hosts (they are the
/// same here).
async fn profile_world() -> (tempfile::TempDir, tempfile::TempDir, App, HostClient) {
    let (data, sock, app, host, _live) = setup(vec![game(7, "snes", "/games/a.sfc")]).await;
    (data, sock, app, host)
}

fn pad(name: &str, console: &str) -> Value {
    json!({"name": name, "kind": "gamepad", "controller": "045e:028e", "console": console})
}

/// Controller profiles are listed with the kind and console filters, exported whole or by id, imported
/// untrusted with each bad one said why, changed, copied, made active among those of their scope and deleted,
/// and each person only ever reaches their own.
#[tokio::test]
async fn controller_profiles_are_listed_exported_imported_changed_copied_and_deleted() {
    let (_d, _s, app, host) = profile_world().await;
    let (sam, alex) = (who(3, "sam", "adult"), who(2, "alex", "adult"));
    let make = |who: &Who, v: Value| {
        let (app, host, who) = (&app, &host, who.clone());
        async move { do_create(app, host, host, &who, &bytes(&v)).await }
    };
    let mut a = pad("Pad A", "snes");
    a["active"] = json!(true);
    let a = make(&sam, a).await.unwrap().1;
    let b = make(&sam, pad("Pad B", "snes")).await.unwrap().1;
    let keys = make(&sam, json!({"name": "Keys", "kind": "keyboard", "keys": {"0": "KeyZ"}, "active": true})).await.unwrap().1;
    let (a_id, b_id) = (a["id"].as_i64().unwrap().to_string(), b["id"].as_i64().unwrap().to_string());

    // Listing: newest first, filtered by kind and console; a profile with no console shows for any console.
    let names = |v: Value| v.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let list = |who: &Who, q: &[(&str, &str)]| {
        let (app, host, who, q) = (&app, &host, who.clone(), query(q));
        async move { names(ok(do_list(app, host, &who, &q).await)) }
    };
    let mut all = list(&sam, &[]).await;
    all.sort();
    assert_eq!(all, ["Keys", "Pad A", "Pad B"]);
    assert_eq!(list(&sam, &[("kind", "keyboard")]).await, ["Keys"]);
    assert_eq!(list(&sam, &[("kind", "gamepad")]).await.len(), 2);
    let mut snes = list(&sam, &[("console", "snes")]).await;
    snes.sort();
    assert_eq!(snes, ["Keys", "Pad A", "Pad B"], "a profile for any console is for snes too");
    assert_eq!(list(&sam, &[("console", "nes")]).await, ["Keys"], "the snes pads are not for nes");
    assert!(list(&alex, &[]).await.is_empty(), "sam's profiles are sam's");

    // Exporting: the whole list, or the ones asked for; the file carries no ids, and nothing in use.
    let file = ok(do_export(&app, &host, &sam, &[]).await);
    assert_eq!(file["format"], "wittyplay-controller-profiles");
    assert_eq!(file["profiles"].as_array().unwrap().len(), 3);
    assert!(file["profiles"].as_array().unwrap().iter().all(|p| p["id"] == 0 && p["active"] == false), "{file}");
    let one = ok(do_export(&app, &host, &sam, &query(&[("id", &b_id)])).await);
    assert_eq!(names(one["profiles"].clone()), ["Pad B"]);
    assert!(ok(do_export(&app, &host, &alex, &[]).await)["profiles"].as_array().unwrap().is_empty(), "alex has none to export");

    // Importing the file: alex gets all three; the first of each scope is the one in use.
    let r = ok(do_import(&app, &host, &host, &alex, &bytes(&file)).await);
    assert_eq!(r["rejected"], json!([]), "{r}");
    let imported = r["imported"].as_array().unwrap();
    assert_eq!(imported.len(), 3, "{r}");
    let active: Vec<_> = imported.iter().map(|p| (p["name"].as_str().unwrap(), p["active"].as_bool().unwrap())).collect();
    assert_eq!(active, [("Keys", true), ("Pad B", true), ("Pad A", false)], "newest first, and only one of a scope is in use");
    assert_eq!(list(&alex, &[]).await.len(), 3);
    // Each bad profile is listed with why, the good ones around it are kept; a game that isn't here becomes the
    // whole console's.
    let mixed = json!({"format": "wittyplay-controller-profiles", "version": 1, "profiles": [
        {"name": "", "kind": "gamepad"},
        {"name": "Other server's game", "kind": "gamepad", "console": "snes", "game": 999, "gameTitle": "Something else"},
        {"name": "Odd", "kind": "wheel"},
        {"name": "Good", "kind": "gamepad", "console": "nes"},
    ]});
    let r = ok(do_import(&app, &host, &host, &sam, &bytes(&mixed)).await);
    let rejected: Vec<_> =
        r["rejected"].as_array().unwrap().iter().map(|x| (x["index"].as_i64().unwrap(), x["error"].as_str().unwrap())).collect();
    assert_eq!(rejected, [(0, "a profile needs a name"), (2, "a profile is for a gamepad or a keyboard")], "{r}");
    assert_eq!(names(r["imported"].clone()), ["Other server's game", "Good"]);
    assert_eq!(r["imported"][0]["game"].as_i64().unwrap_or(0), 0, "now for the whole console: {r}");
    assert_eq!(r["notes"].as_array().unwrap().len(), 1, "{r}");
    // Untrusted input: not a profile file, too large, too many.
    assert_eq!(status(do_import(&app, &host, &host, &sam, b"{\"format\":\"something else\"}").await), 400);
    assert_eq!(status(do_import(&app, &host, &host, &sam, b"not json").await), 400);
    assert_eq!(status(do_import(&app, &host, &host, &sam, &vec![b' '; (256 << 10) + 1]).await), 413);
    let many: Vec<Value> = (0..101).map(|i| json!({"name": format!("p{i}"), "kind": "gamepad"})).collect();
    let too_many = json!({"format": "wittyplay-controller-profiles", "version": 1, "profiles": many});
    assert_eq!(status(do_import(&app, &host, &host, &sam, &bytes(&too_many)).await), 400, "101 entries");

    // Changing one: the whole profile is sent again; what is wrong with it is refused; another person's is not there.
    let change = |who: &Who, id: &str, v: Value| {
        let (app, host, who, id) = (&app, &host, who.clone(), id.to_string());
        async move { do_put(app, host, host, &who, &id, &bytes(&v)).await }
    };
    let mut edited = pad("Pad A, tuned", "snes");
    edited["active"] = json!(true);
    edited["options"] = json!({"deadzone": 0.3, "turboHz": 10});
    let v = ok(change(&sam, &a_id, edited.clone()).await);
    assert!(v["id"].as_i64().unwrap().to_string() == a_id && v["name"] == "Pad A, tuned" && v["options"]["deadzone"] == 0.3, "{v}");
    assert_eq!(list(&sam, &[("kind", "gamepad")]).await.iter().filter(|n| n.starts_with("Pad A")).count(), 1, "changed, not added");
    edited["options"] = json!({"deadzone": 0.9});
    assert_eq!(status(change(&sam, &a_id, edited.clone()).await), 400, "a dead zone out of range");
    edited["options"] = json!({});
    edited["game"] = json!(999);
    assert_eq!(status(change(&sam, &a_id, edited.clone()).await), 400, "a game that isn't there");
    assert_eq!(status(change(&alex, &a_id, pad("Mine now", "snes")).await), 404, "someone else's profile");
    assert_eq!(status(change(&sam, "999999", pad("Nobody's", "snes")).await), 404);
    assert_eq!(status(change(&sam, "x", pad("Nobody's", "snes")).await), 404);

    // Copying: a new profile named for the one it came from, never in use.
    let c = do_copy(&app, &host, &sam, &a_id).await.unwrap();
    assert_eq!(c.0, 201);
    assert!(c.1["name"] == "Pad A, tuned copy" && c.1["active"] == false && c.1["id"].as_i64().unwrap().to_string() != a_id, "{}", c.1);
    assert_eq!(c.1["options"]["deadzone"], 0.3, "the copy carries what the original had");
    let long = ok(make(&sam, pad(&"n".repeat(60), "snes")).await);
    let lc = do_copy(&app, &host, &sam, &long["id"].as_i64().unwrap().to_string()).await.unwrap().1;
    assert_eq!(lc["name"].as_str().unwrap().chars().count(), 60, "a copy's name still fits: {lc}");
    assert_eq!(status(do_copy(&app, &host, &alex, &a_id).await), 404, "someone else's profile");

    // Being in use: switching on another of the scope takes it from the one that had it; switching off leaves none.
    let in_use = |id: &str| {
        let (app, host, id) = (&app, &host, id.to_string());
        let sam = sam.clone();
        async move {
            let l = ok(do_list(app, host, &sam, &[]).await);
            l.as_array().unwrap().iter().find(|p| p["id"].as_i64().unwrap().to_string() == id).unwrap()["active"].as_bool().unwrap()
        }
    };
    assert!(in_use(&a_id).await && !in_use(&b_id).await);
    let v = ok(do_active(&app, &host, &sam, &b_id, br#"{"active":true}"#).await);
    assert_eq!(v["active"], true);
    assert!(in_use(&b_id).await && !in_use(&a_id).await, "one of a scope at a time");
    let keys_id = keys["id"].as_i64().unwrap().to_string();
    assert!(in_use(&keys_id).await, "another scope is left alone");
    ok(do_active(&app, &host, &sam, &b_id, br#"{"active":false}"#).await);
    assert!(!in_use(&b_id).await && !in_use(&a_id).await, "switched off, none is in use");
    assert_eq!(status(do_active(&app, &host, &sam, &b_id, b"nonsense").await), 400);
    assert_eq!(status(do_active(&app, &host, &alex, &b_id, br#"{"active":true}"#).await), 404, "someone else's profile");

    // Deleting: only your own, once.
    assert_eq!(status(do_delete(&app, &alex, &b_id)), 404, "someone else's profile");
    assert_eq!(ok(do_delete(&app, &sam, &b_id)), json!({"ok": true}));
    assert_eq!(status(do_delete(&app, &sam, &b_id)), 404, "already gone");
    assert_eq!(status(do_delete(&app, &sam, "0")), 404);
    assert_eq!(status(do_delete(&app, &sam, "abc")), 404);
    assert!(!list(&sam, &[]).await.contains(&"Pad B".to_string()));
    assert!(list(&alex, &[]).await.contains(&"Pad B".to_string()), "alex's copy of it is still there");
}

// ---------------------------------------------------------------- the picture behind the controller screen

fn a_png(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![];
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(w, h))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// A person's own background picture is what is fetched back: a JPEG at the size sent, kept private, nobody
/// else's to see, and gone when it is deleted.
#[tokio::test]
async fn a_person_fetches_their_own_background_picture() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(Some(dir.path().to_path_buf()));
    let (alex, sam) = (plain(), Who { id: 3, profile: "adult".into(), ..Default::default() });
    assert_eq!(do_image(&app, &alex).unwrap_err().status, 404, "nothing sent yet");
    ok(do_upload(&app, &alex, &a_png(64, 48)));

    let res = do_image(&app, &alex).unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "image/jpeg");
    assert_eq!(res.headers()["cache-control"], "private, max-age=86400");
    let body = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    assert_eq!(image::guess_format(&body).unwrap(), image::ImageFormat::Jpeg);
    let pic = image::load_from_memory(&body).unwrap();
    assert_eq!((pic.width(), pic.height()), (64, 48), "the picture sent");
    assert_eq!(do_image(&app, &sam).unwrap_err().status, 404, "alex's picture is alex's alone");

    // Sending another one replaces it.
    ok(do_upload(&app, &alex, &a_png(32, 32)));
    let body = axum::body::to_bytes(do_image(&app, &alex).unwrap().into_body(), usize::MAX).await.unwrap();
    assert_eq!(image::load_from_memory(&body).unwrap().width(), 32, "the new picture");
    ok(background_delete(&app, &alex));
    assert_eq!(do_image(&app, &alex).unwrap_err().status, 404, "deleted");
}

/// Routes that depend on a call the server doesn't offer yet answer 501 PLAY501, not a failure.
#[tokio::test]
async fn routes_answer_501_when_the_server_doesnt_offer_their_call() {
    let (_dir, host) = serve(Bare).await;
    let data = tempfile::tempdir().unwrap();
    let app = App::new(Some(data.path().to_path_buf()));
    let who = Who { id: 1, admin: true, profile: "adult".into(), ..Default::default() };
    let none: [(String, String); 0] = [];
    let got = [
        ("/games", super::listing::do_list(&app, &host, &host, &who, &none).await.unwrap_err()),
        ("/libraries", super::listing::do_libraries(&app, &host, &host, &who).await.unwrap_err()),
        ("/games/home", super::home::do_home(&app, &host, &host, &who, &none).await.unwrap_err()),
        ("/gaming/settings", super::gaming_settings::do_get(&app, &host, &who).await.unwrap_err()),
        ("/games/online/friends", super::online::friend_views(&app, &host, &who).await.unwrap_err()),
    ];
    for (route, f) in got {
        assert_eq!((f.status, f.code), (501, "PLAY501"), "{route}: {f:?}");
    }
}
