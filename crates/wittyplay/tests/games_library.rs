// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay itself, started by the SDK's test host as a server starts it, with a games library.

mod patient;

use patient::patient;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use witty_api::module::{Describe, DoctorCheckStatus};
use witty_host::{Options, TaskState, WittyHost, people};
use wittyplay_gameid::fixture;

const LIBRARY: &str = "90";
const GAME: &str = "Made Up Quest (USA).sfc";

fn png() -> Vec<u8> {
    let mut b = Vec::new();
    let mut e = png::Encoder::new(&mut b, 2, 3);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&[120; 18]).unwrap();
    b
}

async fn call(h: &WittyHost, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
    let r = http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let r = h.request(Some(&people()[0]), r).await.unwrap();
    let status = r.status().as_u16();
    let b = axum::body::to_bytes(r.into_body(), 4 << 20).await.unwrap();
    (status, serde_json::from_slice(&b).unwrap_or_default())
}

/// Waits for something the module does in its own time.
async fn until(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if ok().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

/// A library is scanned with its progress shown, its game is known by its header and gets what is beside it, and the doctor
/// answers.
#[tokio::test]
async fn a_library_is_scanned_and_written_beside() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    // The web views are built separately, so what the check says of them doesn't matter here.
    let project = witty_manifest::check(&repo, None);
    let commands = BTreeMap::from([("main".to_string(), vec![env!("CARGO_BIN_EXE_wittyplay").to_string()])]);
    let rom = fixture::snes("MADE UP QUEST");
    let nfo: &[u8] = b"<game><title>By the NFO</title><plot>A plot.</plot></game>";
    let art = "Made Up Quest (USA)-boxart.png";
    let files = vec![(GAME.into(), rom.clone()), ("Made Up Quest (USA).nfo".into(), nfo.to_vec()), (art.into(), png())];
    // The host makes the library with the kind of the first item given to it.
    let o = Options::new(&repo, project.manifest.unwrap(), project.routes, commands)
        .item_files("900", LIBRARY, "games", "Nothing", vec![])
        .item_files("901", LIBRARY, "game", "Made Up Quest", files);
    let h = WittyHost::start(patient(o)).unwrap();

    // The scan, as far as it has got.
    h.scan_started(LIBRARY).unwrap();
    let boxed = png();
    let sent: [(&str, &[u8]); 3] =
        [("SNES/Made Up Quest (USA).sfc", &rom), ("SNES/Made Up Quest (USA).nfo", nfo), ("SNES/Made Up Quest (USA)-boxart.png", &boxed)];
    let got = h.scan_identify(LIBRARY, "games", &sent).await.unwrap();
    assert_eq!(got.iter().map(|r| r.claim).collect::<Vec<_>>(), [true, false, false], "{got:?}");
    assert_eq!(got[0].module_kind.as_deref(), Some("game"));
    assert_eq!(got[0].artwork.as_ref().and_then(|a| a.poster.as_deref()), Some(art));
    assert_eq!(h.artwork().len(), 1, "the server took no box art in");
    h.scan_progress(LIBRARY, 3, 1).unwrap();
    until("the scan shows", async || {
        let (_, v) = call(&h, "GET", "/games/scanning", "").await;
        v.to_string().contains("\"snes\":1")
    })
    .await;

    h.scan_finished(LIBRARY).unwrap();
    until("the scan ends", async || !call(&h, "GET", "/games/scanning", "").await.1.to_string().contains("snes")).await;

    // Whether standalone emulators can run here: an answer, whatever this machine has.
    let doctor = h.doctor().await.unwrap();
    assert!(!doctor.checks.is_empty());
    assert!(
        doctor.checks.iter().all(|c| c.status == DoctorCheckStatus::Pass || c.fix.as_ref().is_some_and(|f| !f.is_empty())),
        "{doctor:?}"
    );
    h.stop().await;
}

/// A game of a library is described, and its details are written beside it as a task of the server's.
#[tokio::test]
async fn a_game_is_described_and_written_beside() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    // The web views are built separately, so what the check says of them doesn't matter here.
    let project = witty_manifest::check(&repo, None);
    let commands = BTreeMap::from([("main".to_string(), vec![env!("CARGO_BIN_EXE_wittyplay").to_string()])]);
    let rom = fixture::snes("MADE UP QUEST");
    let nfo: &[u8] = b"<game><title>By the NFO</title><plot>A plot.</plot></game>";
    let art = "Made Up Quest (USA)-boxart.png";
    let files = vec![(GAME.into(), rom.clone()), ("Made Up Quest (USA).nfo".into(), nfo.to_vec()), (art.into(), png())];
    // The host makes the library with the kind of the first item given to it.
    let o = Options::new(&repo, project.manifest.unwrap(), project.routes, commands)
        .item_files("900", LIBRARY, "games", "Nothing", vec![])
        .item_files("901", LIBRARY, "game", "Made Up Quest", files)
        .identified_as("901", "game");
    let h = WittyHost::start(patient(o)).unwrap();

    // The scan knows it first.
    h.scan_started(LIBRARY).unwrap();
    let boxed = png();
    let sent: [(&str, &[u8]); 3] =
        [("SNES/Made Up Quest (USA).sfc", &rom), ("SNES/Made Up Quest (USA).nfo", nfo), ("SNES/Made Up Quest (USA)-boxart.png", &boxed)];
    assert!(h.scan_identify(LIBRARY, "games", &sent).await.unwrap()[0].claim);

    // What the game is.
    let process = h.process("").unwrap().acquire().await.unwrap();
    let module = process.client(&h.asked(None, "main", Duration::from_secs(30))).unwrap();
    let d = module
        .scan_describe(&Describe {
            item: "901".into(),
            library: LIBRARY.into(),
            kind: "games".into(),
            path: "SNES/Made Up Quest (USA).sfc".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(d.fields["console"], "snes");
    // Its .wittyplay, gathered from what is beside it, written beside it by the server.
    let (status, v) = call(&h, "POST", "/convert", r#"{"direction":"gather"}"#).await;
    assert_eq!(status, 202, "{v}");
    let written = h.item_folder("901").unwrap().join("Made Up Quest (USA).wittyplay");
    until("the file is written", async || written.exists()).await;
    let doc = wittyplay_file::Doc::parse(&std::fs::read(&written).unwrap()).unwrap();
    let game = doc.game.unwrap();
    assert_eq!(game.details.unwrap().overview, "A plot.");
    assert_eq!(game.identity.unwrap().crc32, format!("{:08x}", crc32fast::hash(&rom)));
    until("the task ends", async || h.tasks().iter().any(|t| t.state == TaskState::Done)).await;

    drop((module, process));
    h.stop().await;
}

/// A folder of games, of which a scan is sent only the kinds of file witty.json names: archives of every kind, archives
/// in parts and discs of several files are each one game, with every part of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_of_archives_and_discs_becomes_its_games() {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let packed =
        |name: &str| std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../wittyplay-archive/testdata").join(name)).unwrap();
    files.push(("PS1/Disc/Disc.bin".into(), fixture::raw(&fixture::ps1("SLUS_123.45"))));
    let sheet = b"FILE \"Disc.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n";
    files.push(("PS1/Disc/Disc.cue".into(), sheet.to_vec()));
    files.push(("SNES/A Game (USA).tar.bz2".into(), packed("cart.tar.bz2")));
    files.push(("SNES/B Game (Europe).rar".into(), packed("cart.rar")));
    for n in 1..=3 {
        files.push((format!("SNES/G Split.part{n}.rar"), packed(&format!("split.part{n}.rar"))));
    }
    for n in 1..=3 {
        files.push((format!("SNES/H Split.7z.00{n}"), packed(&format!("split7.7z.00{n}"))));
    }
    files.push(("SNES/readme.txt".into(), b"not a game".to_vec()));

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let project = witty_manifest::check(&repo, None);
    let manifest = project.manifest.unwrap();
    let endings = manifest.extends.scan.as_ref().unwrap().extensions.clone();
    files.retain(|(p, _)| endings.iter().any(|e| p.to_lowercase().ends_with(e.as_str())));
    assert_eq!(files.len(), 10, "every file but the readme is sent");
    let commands = BTreeMap::from([("main".to_string(), vec![env!("CARGO_BIN_EXE_wittyplay").to_string()])]);
    let o = Options::new(&repo, manifest, project.routes, commands).item_files("900", LIBRARY, "games", "Nothing", vec![]);
    let h = WittyHost::start(patient(o)).unwrap();
    h.scan_started(LIBRARY).unwrap();
    let sent: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let got = h.scan_identify(LIBRARY, "games", &sent).await.unwrap();
    let games: Vec<(&str, Vec<&str>)> =
        sent.iter().zip(&got).filter(|(_, r)| r.claim).map(|((p, _), r)| (*p, r.files.iter().map(String::as_str).collect())).collect();
    let want = [
        ("PS1/Disc/Disc.cue", vec!["PS1/Disc/Disc.bin"]),
        ("SNES/A Game (USA).tar.bz2", vec![]),
        ("SNES/B Game (Europe).rar", vec![]),
        ("SNES/G Split.part1.rar", vec!["SNES/G Split.part2.rar", "SNES/G Split.part3.rar"]),
        ("SNES/H Split.7z.001", vec!["SNES/H Split.7z.002", "SNES/H Split.7z.003"]),
    ];
    assert_eq!(games, want);
    h.scan_finished(LIBRARY).unwrap();
    h.stop().await;
}
