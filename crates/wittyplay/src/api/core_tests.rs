// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Route tests of installing cores (the action an app runs, a core with no build here, progress and
//! the time limit) and of the cache of unpacked games.

use super::commands;
use super::cores::{do_install, do_install_progress, do_unpacked_clear};
use super::games::{Req, do_play_game};
use super::play::do_stop_play;
use super::route_tests::ViaLocal;
use super::route_tests::{Places, admin, download_server, installer, ok, plain};
use crate::engine::coretest::{set_card, test_app};
use crate::play::testkit::{archive_worker, game, run_games, setup, wait_for, who, write_zip};
use crate::testhost::serve;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use witty::module::CommandRequest;
use wittyplay_cores::{Builds, Fetch, FetchError, FetchRequest, Fetched, can_download, file_name};
use wittyplay_stream::gpu::GpuProbe;

fn zip_of(name: &str, body: &[u8]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(body).unwrap();
    z.finish().unwrap().into_inner()
}

/// The app action "Install the core" downloads the core of the item it is about, and run again
/// downloads it again, which is how a core is updated. It is an administrator's.
#[tokio::test(flavor = "multi_thread")]
async fn the_install_action_downloads_a_core_and_updates_it() {
    if !can_download() {
        return;
    }
    let server = download_server(200, zip_of(&file_name("fceumm"), b"a core's library"));
    let dir = tempfile::tempdir().unwrap();
    let (app, host, _sock) = installer(dir.path(), &server).await;
    let action =
        |item: Option<&str>| CommandRequest { screen: "wittyplay-store".into(), item: item.map(str::to_string), ..Default::default() };

    let refused = commands::run(&app, &host, &host, &plain(), "core.install", &action(Some("fceumm"))).await.unwrap_err();
    assert_eq!(refused.status, 403);
    assert_eq!(commands::run(&app, &host, &host, &admin(), "core.install", &action(None)).await.unwrap_err().status, 400, "which core?");
    assert!(server.asked.lock().unwrap().is_empty());

    for times in 1..=2 {
        let a = commands::run(&app, &host, &host, &admin(), "core.install", &action(Some("fceumm"))).await.unwrap();
        assert_eq!(json!(a), json!({"refresh": true}), "the page is asked for again");
        assert_eq!(server.asked.lock().unwrap().len(), times, "downloaded each time it is run");
    }
    assert!(app.engine().unwrap().cores.find("fceumm").is_some(), "installed");
}

/// A core that isn't published for this system is refused before anything is asked of the download
/// server, in words that name another core that plays the console here.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_with_no_build_here_is_refused_with_an_alternative() {
    let server = download_server(200, Vec::new());
    let dir = tempfile::tempdir().unwrap();
    // The system is chosen before the engine starts.
    let mut app = test_app(dir.path());
    app.options.host_os = Some("darwin".into());
    app.options.fetch = Some(Arc::new(ViaLocal(server.at)));
    let (_sock, host) = serve(Places { data: dir.path().to_path_buf(), native: dir.path().join("native") }).await;
    let (status, v) = do_install(&app, &host, &admin(), "mednafen_supafaust").await.unwrap();
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["noBuild"], true, "{v}");
    let alt = v["alternative"]["name"].as_str().unwrap_or_else(|| panic!("no alternative: {v}"));
    assert!(v["error"].as_str().unwrap().contains(alt), "{v}");
    assert!(server.asked.lock().unwrap().is_empty(), "nothing was downloaded");
}

/// A download server that sends half of its answer and waits to be told to send the rest.
struct Slow {
    at: std::net::SocketAddr,
    go: mpsc::Sender<()>,
}

fn slow_server(body: Vec<u8>) -> Slow {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let (go, wait) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let Ok((mut s, _)) = listener.accept() else { return };
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        let half = body.len() / 2;
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = s.write_all(&body[..half]);
        let _ = s.flush();
        if wait.recv().is_ok() {
            let _ = s.write_all(&body[half..]);
        }
    });
    Slow { at, go }
}

/// The download read as it comes, unlike [`super::route_tests::ViaLocal`], which takes it whole.
struct Streamed(std::net::SocketAddr);

impl Fetch for Streamed {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let err = |e: std::io::Error| FetchError::Other(e.to_string());
        let mut s = TcpStream::connect(self.0).map_err(err)?;
        s.write_all(b"GET /core.zip HTTP/1.1\r\nConnection: close\r\n\r\n").map_err(err)?;
        let mut head = Vec::new();
        let mut one = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut one).map_err(err)?;
            head.push(one[0]);
        }
        let head = String::from_utf8_lossy(&head).to_string();
        let length = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|n| n.parse().ok());
        Ok(Fetched { status: 200, final_url: req.url.into(), content_length: length, body: Box::new(s) })
    }
}

/// While a core downloads, how far it has got can be asked; it is done off the request's thread, and
/// one that outlasts the time an install may take is given up and leaves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_install_says_how_far_it_is_and_is_given_up_after_its_time() {
    if !can_download() {
        return;
    }
    let lib = vec![7u8; 1 << 20];
    let zip = zip_of(&file_name("fceumm"), &lib);
    let total = zip.len() as i64;

    for limit in [None, Some(Duration::from_millis(300))] {
        let server = slow_server(zip.clone());
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path());
        // The core is listed for this system, with no checksum of its own to hold it to.
        let (os, arch) = wittyplay_cores::builds::platform().expect("a system with cores");
        let listed = format!(r#"{{"builds":[{{"name":"fceumm","os":"{os}","arch":"{arch}","kind":"core","sha256":"","size":0}}]}}"#);
        app.options.builds = Some(Builds::parse(&listed).unwrap());
        app.options.pins = Some(super::route_tests::listed(&lib));
        app.options.native = Some(dir.path().join("native"));
        app.options.fetch = Some(Arc::new(Streamed(server.at)));
        app.options.install_limit = limit;
        set_card(&app, GpuProbe { name: "A test card".into(), ..GpuProbe::default() });
        let (_sock, host) = serve(Places { data: dir.path().to_path_buf(), native: dir.path().join("native") }).await;
        let app = Arc::new(app);
        let (a, h) = (app.clone(), host.clone());
        let install = tokio::spawn(async move { do_install(&a, &h, &admin(), "fceumm").await });

        if limit.is_none() {
            wait_for(|| {
                let p = do_install_progress(&app, &admin(), "fceumm").unwrap().1;
                p["installing"] == true && p["total"] == total && p["received"].as_i64().unwrap() > 0
            })
            .await;
            assert!(do_install_progress(&app, &admin(), "fceumm").unwrap().1["received"].as_i64().unwrap() < total);
            server.go.send(()).unwrap();
            let (status, v) = install.await.unwrap().unwrap();
            assert_eq!(status, 200, "{v}");
        } else {
            let (status, v) = install.await.unwrap().unwrap();
            assert!(status == 502 && v["error"].as_str().unwrap().contains("took too long"), "{status} {v}");
            // What was being read ends when the server goes on, and nothing is kept.
            server.go.send(()).unwrap();
            wait_for(|| do_install_progress(&app, &admin(), "fceumm").unwrap().1["installing"] == false).await;
            assert!(app.engine().unwrap().cores.find("fceumm").is_none());
        }
    }
}

/// Emptying the unpacked games cache keeps what a running game is using and says how much is still
/// held; once the game has ended, its copy can go too.
#[tokio::test(flavor = "multi_thread")]
async fn emptying_the_unpacked_games_keeps_only_what_is_being_played() {
    archive_worker();
    let rom = tempfile::tempdir().unwrap();
    let zip = rom.path().join("Game.zip");
    write_zip(&zip, "Game.wittytest", b"a test game");
    let (_data, _sock, app, host, _live) = setup(vec![game(7, "wittytest", &zip.to_string_lossy())]).await;
    run_games(&app);
    let app = Arc::new(app);
    let sam = who(3, "sam", "adult");
    let (status, info) = do_play_game(&app, &host, &host, &sam, "7", b"{}", &Req::default()).await.unwrap();
    assert_eq!(status, 201, "{info}");
    let used = || app.play.archives(&app).unwrap().used();
    assert!(used() > 0, "the game was unpacked");

    let cleared = ok(do_unpacked_clear(&app, &admin()));
    assert!(cleared["unpackedBytes"].as_i64().unwrap() > 0 && cleared["unpackedBytes"] == json!(used()), "in use, so kept: {cleared}");

    do_stop_play(&app, &sam, info["id"].as_str().unwrap(), None).await.unwrap();
    wait_for(|| ok(do_unpacked_clear(&app, &admin()))["unpackedBytes"] == json!(0)).await;
    assert_eq!(used(), 0);
}

/// What an earlier run left in the temporary folder is removed as the module starts using it, and the
/// folder made for a game on several discs is gone when the game ends.
#[tokio::test(flavor = "multi_thread")]
async fn temporary_copies_go_at_start_and_when_the_game_ends() {
    archive_worker();
    let roms = tempfile::tempdir().unwrap();
    for n in 1..=2 {
        let p = roms.path().join(format!("Game (Disc {n}).zip"));
        write_zip(&p, &format!("Game (Disc {n}).chd"), b"a disc");
    }
    let (data, _sock, app, _host, _live) = setup(vec![]).await;
    let left = data.path().join("tmp").join("rom-left-by-a-crash");
    std::fs::create_dir_all(&left).unwrap();
    app.play.archives(&app).unwrap();
    assert!(!left.exists(), "removed at the start");

    let names = (1..=2).map(|n| format!("Game (Disc {n}).zip")).collect();
    let g = crate::gameitem::Game { id: 7, console: "ps1".into(), files: names, ..Default::default() };
    let local = crate::fetch::Local::at(roms.path());
    let console = wittyplay_core::by_id("ps1").unwrap();
    let held = crate::play::prepare::Held::default();
    let cancel = Default::default();
    let list = crate::play::prepare::prepare_game(&app, &cancel, &g, &local, &console, "", &held).await.unwrap();
    let folder = list.parent().unwrap().to_path_buf();
    assert!(folder.starts_with(data.path().join("tmp")) && list.is_file(), "{list:?}");
    assert_eq!(std::fs::read_to_string(&list).unwrap().lines().count(), 2);
    held.finish();
    assert!(!folder.exists(), "the folder went with the game");
    assert_eq!(ok(do_unpacked_clear(&app, &admin()))["unpackedBytes"], json!(0), "and nothing holds the unpacked discs");
}
