// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Bringing a game's files to the module, against a server that only gives relative names and bytes.

use super::*;
use crate::app::App;
use crate::gameitem::Game;
use crate::play::prepare::{BringError, Held, bring, wanted};
use crate::play::testkit::{LiveHost, game_of, setup, wait_for};
use std::sync::atomic::Ordering;

/// A library folder holding these files, an app, and a server with one game (7) of them.
struct Rig {
    library: tempfile::TempDir,
    _data: tempfile::TempDir,
    _sock: tempfile::TempDir,
    app: App,
    host: HostClient,
    live: LiveHost,
}

async fn rig(files: &[(&str, &[u8])]) -> Rig {
    let library = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        put(library.path(), name, bytes);
    }
    let names: Vec<&str> = files.iter().map(|f| f.0).collect();
    let (_data, _sock, app, host, live) = setup(vec![game_of(7, "ps1", library.path(), &names)]).await;
    Rig { library, _data, _sock, app, host, live }
}

fn put(folder: &Path, name: &str, bytes: &[u8]) {
    let p = folder.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// Bytes that differ from place to place, so a piece in the wrong place shows.
fn noise(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 4096) as u8).collect()
}

impl Rig {
    async fn game(&self, id: i64) -> Game {
        crate::gameitem::visible_game(&self.host, id).await.unwrap()
    }

    async fn bring(&self, id: i64, held: &Held) -> Result<Arc<Local>, BringError> {
        bring(&self.app, &self.host, &self.host, &self.game(id).await, held).await
    }

    fn all(&self) -> Arc<Fetched> {
        self.app.play.fetched(&self.app).unwrap()
    }

    fn reads(&self) -> Vec<(String, String, u64)> {
        self.live.0.reads.lock().unwrap().clone()
    }

    /// Another game of one file.
    fn add(&self, id: i64, name: &str, bytes: &[u8]) {
        put(self.library.path(), name, bytes);
        let it = game_of(id, "ps1", self.library.path(), &[name]);
        self.live.0.items.lock().unwrap().insert(it.id.clone(), it);
    }

    async fn here(&self, id: i64) -> bool {
        let want = wanted(&self.app, &self.host, &self.game(id).await).await.unwrap();
        self.all().here(&want).is_some()
    }
}

/// A game's files arrive with their names and folders, so a sheet finds its track; what only says something about the
/// game stays in the library.
#[tokio::test]
async fn files_keep_their_names_and_folders() {
    let track = noise(5 << 20);
    let r = rig(&[
        ("Disc 1/a.cue", b"FILE \"a.bin\" BINARY\n"),
        ("Disc 1/a.bin", &track),
        ("Disc 1/a.nfo", b"about"),
        ("Disc 1/a-boxart.png", b"picture"),
    ])
    .await;
    let held = Held::default();
    let local = r.bring(7, &held).await.unwrap();
    assert!(local.path("Disc 1/a.cue").is_absolute());
    assert_eq!(std::fs::read(local.path("Disc 1/a.bin")).unwrap(), track);
    assert_eq!(crate::play::prepare::sheet_files(&local.path("Disc 1/a.cue")), [local.path("Disc 1/a.bin")]);
    assert!(!local.path("Disc 1/a.nfo").exists() && !local.path("Disc 1/a-boxart.png").exists());
    // Read in pieces, and only once.
    assert!(r.reads().iter().any(|x| x.2 == PIECE as u64), "{:?}", r.reads());
    let n = r.reads().len();
    r.bring(7, &held).await.unwrap();
    assert_eq!(r.reads().len(), n, "a game already here was fetched again");
}

/// Only names that stay in the game's folder are taken.
#[test]
fn only_names_inside_the_folder() {
    for good in ["a.bin", "Disc 1/a.cue", "a..b.rom", "Game (USA) [!].sfc"] {
        assert!(names_ok([good].into_iter()), "{good}");
    }
    for bad in
        ["", "..", "../a", "a/../../b", "/etc/a", "\\a", "a\\..\\b", "C:/a", "c:a", "a//b", "./a", "a/", ".part-0", "d/.part-1", "a\0"]
    {
        assert!(!names_ok([bad].into_iter()), "{bad:?}");
    }
    assert!(!names_ok(["A.bin", "a.bin"].into_iter()), "two names for one file");
    let mut it = game_of(7, "ps1", Path::new("/nowhere"), &["a.cue", "../b.bin"]);
    let g = Game::of(&it).unwrap();
    assert_eq!(Want::of(&it, &g).unwrap_err(), BAD_NAME);
    it.files.remove(1);
    assert!(Want::of(&it, &Game::of(&it).unwrap()).is_ok());
}

/// Two people starting one game share one fetch, and how far it has got can be asked meanwhile.
#[tokio::test]
async fn one_fetch_for_everyone() {
    let bytes = noise(1000);
    let r = rig(&[("a.rom", &bytes)]).await;
    r.live.0.held.store(true, Ordering::SeqCst);
    let game = r.game(7).await;
    let want = wanted(&r.app, &r.host, &game).await.unwrap();
    assert_eq!(r.all().status(&want), None, "nothing asked yet");
    let s = r.all().wait(&r.host, &want, Duration::ZERO).await;
    assert!(matches!(s.state.as_str(), "waiting" | "reading") && s.total == 1000, "{s:?}");
    assert!(r.all().busy());
    let (one, two) = (Held::default(), Held::default());
    let release = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        r.live.0.held.store(false, Ordering::SeqCst);
    };
    let (a, b, ()) = tokio::join!(r.bring(7, &one), r.bring(7, &two), release);
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(r.reads().len(), 1, "{:?}", r.reads());
    let s = r.all().status(&want).unwrap();
    assert_eq!((s.state.as_str(), s.done, s.total), ("ready", 1000, 1000));
    assert!(!r.all().busy());
}

/// A fetch that fails says so, leaves no file under the game's name, and goes on from where it was.
#[tokio::test]
async fn a_failed_fetch_is_carried_on() {
    let bytes = noise(9 << 20);
    let r = rig(&[("a.rom", &bytes)]).await;
    *r.live.0.answers.lock().unwrap() = Some(1);
    let held = Held::default();
    let e = r.bring(7, &held).await.err().unwrap();
    assert!(matches!(&e, BringError::Failed(w) if w.contains("couldn't send")), "{e:?}");
    assert!(!r.here(7).await);
    let want = wanted(&r.app, &r.host, &r.game(7).await).await.unwrap();
    assert_eq!(r.all().status(&want).unwrap().state, "failed");
    *r.live.0.answers.lock().unwrap() = None;
    r.live.0.reads.lock().unwrap().clear();
    let local = r.bring(7, &held).await.unwrap();
    assert_eq!(std::fs::read(local.path("a.rom")).unwrap(), bytes);
    assert_eq!(r.reads().first().map(|x| x.2), Some(PIECE as u64), "started again from the beginning");
    assert_eq!(std::fs::read_dir(local.path("a.rom").parent().unwrap()).unwrap().count(), 1, "a temporary file was left");
}

/// A changed file is fetched anew, and the earlier copy goes.
#[tokio::test]
async fn a_changed_file_is_fetched_anew() {
    let r = rig(&[("a.rom", b"first")]).await;
    let old = {
        let held = Held::default();
        let l = r.bring(7, &held).await.unwrap();
        held.finish();
        l.path("a.rom")
    };
    r.add(7, "a.rom", b"second, longer");
    assert!(!r.here(7).await);
    let held = Held::default();
    let new = r.bring(7, &held).await.unwrap().path("a.rom");
    assert_eq!(std::fs::read(&new).unwrap(), b"second, longer");
    assert!(new != old && !old.exists());
}

/// The copies share the unpacked games' limit: the longest-unplayed goes, never one being played.
#[tokio::test]
async fn the_longest_unplayed_goes_first() {
    let r = rig(&[("a.rom", &[1; 400])]).await;
    r.add(8, "b.rom", &[2; 400]);
    r.add(9, "c.rom", &[3; 400]);
    r.add(10, "big.rom", &[4; 2000]);
    r.app.play.unpack_limit.store(1000, Ordering::Relaxed);
    let (a, b) = (Held::default(), Held::default());
    r.bring(7, &a).await.unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.bring(8, &b).await.unwrap();
    // The first is being played, so the second goes though it was played later.
    b.finish();
    let c = Held::default();
    r.bring(9, &c).await.unwrap();
    assert!(r.here(7).await && !r.here(8).await && r.here(9).await);
    assert_eq!(r.app.play.archives(&r.app).unwrap().used(), 800);
    a.finish();
    c.finish();
    let e = r.bring(10, &Held::default()).await.err().unwrap();
    assert!(matches!(&e, BringError::Failed(w) if w.contains("room for games")), "{e:?}");
    r.app.play.archives(&r.app).unwrap().clear();
    assert_eq!(r.app.play.archives(&r.app).unwrap().used(), 0);
}

/// Too little room on the disk is said before anything is read.
#[tokio::test]
async fn a_full_disk_is_said_first() {
    let r = rig(&[("a.rom", &[1; 400])]).await;
    r.app.play.archives(&r.app).unwrap().set_disk_free(|_| FREE_RESERVE + 100);
    let e = r.bring(7, &Held::default()).await.err().unwrap();
    assert!(matches!(&e, BringError::Failed(w) if w == NO_SPACE), "{e:?}");
    assert!(r.reads().is_empty());
}

/// A removed item's copy goes, at once or when its game ends; so does a removed library's.
#[tokio::test]
async fn removed_games_go() {
    let r = rig(&[("a.rom", b"one")]).await;
    r.add(8, "b.rom", b"two");
    let held = Held::default();
    let a = r.bring(7, &held).await.unwrap().path("a.rom");
    let other = Held::default();
    let b = r.bring(8, &other).await.unwrap().path("b.rom");
    other.finish();
    crate::lifecycle::item_removed(&r.app, &serde_json::json!({"item": "8"}));
    crate::lifecycle::item_removed(&r.app, &serde_json::json!({"item": "7"}));
    assert!(!b.exists() && a.exists(), "the one being played stays until it ends");
    held.finish();
    wait_for(|| !a.exists()).await;
}

/// A game the server no longer has a file for is missing, whatever is at the path here.
#[tokio::test]
async fn a_file_the_server_cant_give_is_missing() {
    let r = rig(&[("a.rom", b"one")]).await;
    std::fs::remove_file(r.library.path().join("a.rom")).unwrap();
    let e = r.bring(7, &Held::default()).await.err().unwrap();
    assert!(matches!(e, BringError::Missing), "{e:?}");
}
