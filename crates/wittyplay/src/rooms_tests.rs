// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A host that stands in for the server's rooms: it takes `startRoom`, checks what was asked for,
//! and answers with a socket whose other end it plays itself.

use super::*;
use axum::serve::Listener as _;
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use witty::Problem;
use witty::host::{HostApi, RoomStarted, RoomSupport};

#[derive(Clone, Default)]
struct FakeRooms {
    missing: Vec<String>,
    address: Arc<Mutex<String>>,
    asked: Arc<Mutex<Option<RoomStart>>>,
    stopped: Arc<Mutex<Vec<String>>>,
}

impl HostApi for FakeRooms {
    type Ctx = ();

    async fn get_room_support(&self, (): ()) -> Result<RoomSupport, Problem> {
        Ok(RoomSupport { available: self.missing.is_empty(), missing: self.missing.clone(), ..RoomSupport::default() })
    }

    async fn start_room(&self, (): (), body: RoomStart) -> Result<RoomStarted, Problem> {
        let address = lock(&self.address).clone();
        let listener = witty::socket::Listener::bind(&address).map_err(|e| Problem::new(500, "WM0000", "no socket", e.to_string()))?;
        tokio::spawn(async move {
            // The program's end: whatever it is sent, it sends back.
            let mut listener = listener;
            let (mut s, _) = listener.accept().await;
            let mut buf = [0u8; 4096];
            while let Ok(n) = s.read(&mut buf).await {
                if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        });
        let read = (0..body.read.len()).map(|i| format!("/room/read/{i}")).collect();
        *lock(&self.asked) = Some(body);
        Ok(RoomStarted { id: "r1".into(), channel: address, read, write: Some("/room/write".into()) })
    }

    async fn stop_room(&self, (): (), id: String) -> Result<(), Problem> {
        lock(&self.stopped).push(id);
        Ok(())
    }
}

fn ask(data: &Path) -> Ask {
    Ask {
        args: vec!["-in-room".into()],
        read: vec![
            Grant::Native { name: "core".into(), path: "/n/core".into() },
            Grant::Item { item: "7".into(), file: 1, path: "/lib/game".into() },
            Grant::Data(data.join("system")),
        ],
        write: data.join("saves").join("1"),
        home: true,
        memory_mb: 2048,
        gpu: true,
        shared_memory: false,
    }
}

async fn rooms(dir: &Path, fake: FakeRooms) -> (tempfile::TempDir, Arc<HostRooms>) {
    *lock(&fake.address) = witty::socket::address(dir, "room");
    let (held, host) = crate::testhost::serve(fake).await;
    (held, Arc::new(HostRooms::new(host, dir.join("data"))))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_game_runs_in_the_room_the_server_makes() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let fake = FakeRooms::default();
    let (_host, r) = rooms(dir.path(), fake.clone()).await;
    let mut room = r.start(ask(&data)).await.unwrap();
    assert_eq!(room.read, ["/room/read/0", "/room/read/1", "/room/read/2"]);
    assert_eq!(room.write, "/room/write");

    let sent = lock(&fake.asked).clone().unwrap();
    assert_eq!(sent.room, RUNNER_ROOM);
    assert_eq!(sent.read[0].native.as_deref(), Some("core"));
    assert_eq!((sent.read[1].item.as_deref(), sent.read[1].file), (Some("7"), Some(1)));
    assert_eq!(sent.read[2].data.as_deref(), Some("system"));
    assert_eq!(sent.write.unwrap().data, "saves/1");
    assert_eq!((sent.home, sent.gpu, sent.jit, sent.shared_memory), (Some(true), Some(true), Some(true), None));

    let (mut input, mut output, ctl) = (std::mem::replace(&mut room.input, Box::new(std::io::sink())), room.output, room.ctl);
    let echoed = tokio::task::spawn_blocking(move || {
        input.write_all(b"frame").unwrap();
        input.flush().unwrap();
        let mut got = [0u8; 5];
        output.read_exact(&mut got).unwrap();
        got
    })
    .await
    .unwrap();
    assert_eq!(&echoed, b"frame");

    assert!(!ctl.ended());
    r.on_ended(&serde_json::json!({"id": "r1", "why": "memory", "log": "the last lines"}));
    let ended = ctl.wait(Duration::from_secs(5));
    assert!(ended.failed);
    assert!(ended.why.unwrap().contains("more memory"));
    assert_eq!(ended.log, "the last lines");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_outside_the_data_folder_is_asked_for_by_path() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let fake = FakeRooms::default();
    let (_host, r) = rooms(dir.path(), fake.clone()).await;
    for outside in [dir.path().join("elsewhere"), data.join("..").join("elsewhere"), data.clone()] {
        let mut a = ask(&data);
        a.read = vec![Grant::Data(outside)];
        assert!(r.start(a).await.is_err());
    }
    assert!(lock(&fake.asked).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_rooms_starts_nothing_and_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let fake = FakeRooms { missing: vec!["The system lacks a part.".into()], ..FakeRooms::default() };
    let (_host, r) = rooms(dir.path(), fake.clone()).await;
    let why = r.start(ask(&data)).await.err().unwrap();
    assert!(why.contains("closed room") && why.contains("The system lacks a part."), "{why}");
    assert_eq!(r.known_support(), Some(Err(why)));
    assert!(lock(&fake.asked).is_none());
}

#[test]
fn an_end_is_told_in_words() {
    let end = |why, code| RoomEnded { id: "r".into(), why, code, log: String::new() };
    assert!(!ended_as(Some(&end(RoomEndedWhy::Ended, Some(0))), false).failed);
    assert!(ended_as(Some(&end(RoomEndedWhy::Ended, Some(2))), false).failed);
    assert!(!ended_as(Some(&end(RoomEndedWhy::Stopped, None)), true).failed);
    assert!(ended_as(Some(&end(RoomEndedWhy::Crashed, None)), false).failed);
    for why in [RoomEndedWhy::Memory, RoomEndedWhy::Time, RoomEndedWhy::Module] {
        assert!(ended_as(Some(&end(why, None)), false).why.is_some());
    }
    assert!(ended_as(None, false).failed);
    assert!(!ended_as(None, true).failed);
}

/// The server's own rooms, as WittyHost makes them, behind the same calls.
#[derive(Clone)]
struct RealRooms {
    rooms: witty_hostkit::rooms::Rooms,
    owner: Arc<witty_hostkit::rooms::Owner>,
}

struct NothingElse;

impl witty_hostkit::rooms::Find for NothingElse {
    async fn item(&self, item: &str, _: i64) -> Result<PathBuf, Problem> {
        Err(Problem::new(404, "WM4001", "It isn't there", item))
    }

    async fn native(&self, name: &str) -> Result<(PathBuf, [u8; 32]), Problem> {
        Err(Problem::new(404, "WM4001", "It isn't there", name))
    }
}

impl HostApi for RealRooms {
    type Ctx = ();

    async fn get_room_support(&self, (): ()) -> Result<RoomSupport, Problem> {
        Ok(self.rooms.support())
    }

    async fn start_room(&self, (): (), body: RoomStart) -> Result<RoomStarted, Problem> {
        self.rooms.start(&self.owner, &NothingElse, body).await
    }

    async fn stop_room(&self, (): (), id: String) -> Result<(), Problem> {
        self.rooms.stop(&self.owner.module, &id)
    }
}

/// A core an administrator added is test-loaded by the real runner in a real room: only what
/// `startRoom` names is there, the runner checks the core against the hash it was approved with,
/// and the room's end comes back.
#[tokio::test(flavor = "multi_thread")]
async fn the_game_runner_loads_an_added_core_in_a_real_room() {
    use sha2::{Digest, Sha256};
    use wittyplay_stream::probe::{ProbeOptions, probe};

    let base = if cfg!(unix) { PathBuf::from("/tmp") } else { std::env::temp_dir() };
    let dir = tempfile::Builder::new().prefix("wproom").tempdir_in(base).unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (data, package) = (root.join("data"), root.join("package"));
    let bin = package.join("bin").join(witty_hostkit::process::platform());
    for d in [&bin, &data.join("system"), &data.join("cores")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let runner = wittyplay_testbins::program("wittyplay-runner", "wittyplay-game-runner");
    std::fs::copy(&runner, bin.join(runner.file_name().unwrap())).unwrap();
    let built = wittyplay_testbins::library("wittyplay-fakecore", "wittyplay_fakecore");
    let core = data.join("cores").join(built.file_name().unwrap());
    std::fs::copy(&built, &core).unwrap();
    let sha256: String = Sha256::digest(std::fs::read(&core).unwrap()).iter().map(|b| format!("{b:02x}")).collect();

    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../witty.json")).unwrap();
    let told: Arc<std::sync::OnceLock<Arc<HostRooms>>> = Arc::default();
    let tell = told.clone();
    let ends = Arc::new(Mutex::new(Vec::new()));
    let seen = ends.clone();
    let server = witty_hostkit::rooms::Rooms::new(
        root.join("rooms"),
        Arc::new(move |_: &str, e: RoomEnded| {
            lock(&seen).push(e.clone());
            if let Some(r) = tell.get() {
                r.on_ended(&serde_json::to_value(&e).unwrap());
            }
        }),
    )
    .unwrap();
    let owner = witty_hostkit::rooms::Owner {
        module: "wittyplay".into(),
        rooms: serde_json::from_value(manifest["rooms"].clone()).unwrap(),
        package,
        data: data.clone(),
        sandbox: None,
    };
    let (_held, host) = crate::testhost::serve(RealRooms { rooms: server, owner: Arc::new(owner) }).await;
    let rooms = Arc::new(HostRooms::new(host, data.clone()));
    let _ = told.set(rooms.clone());

    let test = |sha256: String| {
        probe(ProbeOptions {
            rooms: Some(rooms.clone()),
            core: core.to_string_lossy().into_owned(),
            core_sha256: sha256,
            system_dir: data.join("system").to_string_lossy().into_owned(),
            work_dir: data.join("tmp").join("box"),
            ..ProbeOptions::default()
        })
    };
    let answer = match test(sha256).await {
        Ok(a) => a,
        Err(e) => panic!("{e:?}: {:?}", lock(&ends)),
    };
    assert!(!answer.probe.name.is_empty(), "{:?}", lock(&ends));
    wait_until(|| !lock(&ends).is_empty()).await;
    // A file that isn't the one that was approved is not loaded.
    assert!(test("0".repeat(64)).await.is_err());
}

async fn wait_until(mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("it never came");
}
