// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The unpack cache, through the real worker process.

#[path = "../src/testutil.rs"]
mod testutil;

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime};

use testutil::*;
use tokio_util::sync::CancellationToken;
use wittyplay_archive::{
    Cache, ERR_ENCRYPTED, ERR_NO_SPACE, FREE_RESERVE, STATE_FAILED, STATE_READY, STATE_UNPACKING, STATE_WAITING, set_worker_program,
};
use wittyplay_core::{Console, by_id};

/// The cache's tests take turns. Each starts worker processes at below-normal priority, as the
/// Go did on Windows so that games come first; run all at once on a busy machine, the workers
/// starve and the tests time out.
async fn turn() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| set_worker_program(env!("CARGO_BIN_EXE_wittyplay-archive-worker")));
}

fn console(id: &str) -> Console {
    by_id(id).unwrap()
}

fn new_cache(base: &Path, limit: i64) -> Cache {
    setup();
    Cache::new(base.join("unpacked"), move || limit)
}

fn live() -> CancellationToken {
    CancellationToken::new()
}

fn manifest_age(c: &Cache, p: &Path, con: &Console, by: Duration) {
    let key = c.key_for(p, con, "").unwrap();
    let f = std::fs::File::options().write(true).open(c.dir().join(key).join("manifest.json")).unwrap();
    f.set_modified(SystemTime::now() - by).unwrap();
}

fn gone(c: &Cache, p: &Path, con: &Console) -> bool {
    !c.dir().join(c.key_for(p, con, "").unwrap()).exists()
}

fn listing(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn unpacks_a_disc_with_every_track() {
    let _turn = turn().await;
    for name in ["disc-solid.7z", "disc-notsolid.7z", "disc-solid.rar", "disc-nested.7z"] {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let p = copy_fixture(&src, name);
        let c = new_cache(tmp.path(), 1 << 30);
        let (rom, lease) = c.acquire(&live(), &p, &console("ps1")).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(rom.file_name().unwrap(), "Game.cue", "{name}");
        let dir = rom.parent().unwrap();
        for (f, size) in [("Game (Track 1).bin", 30000), ("Game (Track 2).bin", 20000)] {
            assert_eq!(std::fs::metadata(dir.join(f)).map(|m| m.len()).ok(), Some(size), "{name}: {f}");
        }
        assert!(!dir.join("readme.txt").exists(), "unpacked what the game doesn't need");
        assert_eq!(listing(&src).len(), 1, "wrote beside the archive");
        assert!(rom.starts_with(c.dir()), "not under the cache: {}", rom.display());
        lease.release();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn several_discs_become_a_playlist() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "discs.7z");
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, _l) = c.acquire(&live(), &p, &console("ps1")).await.unwrap();
    assert_eq!(rom.file_name().unwrap(), "game.m3u");
    assert_eq!(std::fs::read_to_string(&rom).unwrap(), "Game (Disc 1).cue\nGame (Disc 2).cue\n");
    for f in ["Game (Disc 1).bin", "Game (Disc 2).bin", "Game (Disc 1).cue", "Game (Disc 2).cue"] {
        assert!(rom.parent().unwrap().join(f).exists(), "{f}");
    }
}

/// A one-file game's name doesn't depend on the archive or the cache, as a core may name its saves
/// after it.
#[tokio::test(flavor = "multi_thread")]
async fn cartridge_name_is_stable() {
    let _turn = turn().await;
    for name in ["cart.7z", "cart.rar", "cart-solid.rar"] {
        let tmp = tempfile::tempdir().unwrap();
        let p = copy_fixture(&tmp.path().join("src"), name);
        let c = new_cache(tmp.path(), 1 << 30);
        let (rom, _l) = c.acquire(&live(), &p, &console("snes")).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(rom.file_name().unwrap(), "game.sfc", "{name}");
    }
    // A split RAR comes together through its first part.
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let first = copy_fixture(&src, "split.part1.rar");
    copy_fixture(&src, "split.part2.rar");
    copy_fixture(&src, "split.part3.rar");
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, _l) = c.acquire(&live(), &first, &console("snes")).await.unwrap();
    assert_eq!(std::fs::metadata(&rom).unwrap().len(), 300_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn split_7z_through_the_cache_and_a_missing_part() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let first = copy_fixture(&src, "split7.7z.001");
    copy_fixture(&src, "split7.7z.002");
    copy_fixture(&src, "split7.7z.003");
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, l) = c.acquire(&live(), &first, &console("snes")).await.unwrap();
    assert_eq!(std::fs::metadata(&rom).unwrap().len(), 300_000);
    l.release();
    std::fs::remove_file(src.join("split7.7z.003")).unwrap();
    // The archive changed, so it's a new game: and a part is missing.
    let f = std::fs::File::options().write(true).open(&first).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
    assert!(c.acquire(&live(), &first, &console("snes")).await.is_err(), "played a set with a part missing");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_other_format_plays() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join("src");
    let rom = b"the game";
    let tar = tar_bytes(&[TarFile::new("Game.sfc", rom)]);
    let zp = d.join("z.zip");
    std::fs::create_dir_all(&d).unwrap();
    write_zip(&zp, &[ZipFile::new("Game.sfc", rom)]);
    let all: Vec<PathBuf> = vec![
        zp,
        write(&d.join("t.tar"), &tar),
        write(&d.join("t.tar.gz"), &gz_bytes(&tar, "")),
        write(&d.join("t.tgz"), &gz_bytes(&tar, "")),
        write(&d.join("g.sfc.gz"), &gz_bytes(rom, "")),
    ];
    for p in all {
        let base = tempfile::tempdir().unwrap();
        let c = new_cache(base.path(), 1 << 30);
        let (got, l) = c.acquire(&live(), &p, &console("snes")).await.unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(std::fs::read(&got).unwrap(), rom, "{}", p.display());
        assert_eq!(got.file_name().unwrap(), "game.sfc");
        l.release();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn renamed_archives_still_open() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = write(&tmp.path().join("src").join("really a 7z.zip"), &std::fs::read(fixture("cart.7z")).unwrap());
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, _l) = c.acquire(&live(), &p, &console("snes")).await.unwrap();
    assert_eq!(rom.file_name().unwrap(), "game.sfc");
}

#[tokio::test(flavor = "multi_thread")]
async fn reused_and_not_unpacked_twice() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "disc-solid.7z");
    let c = new_cache(tmp.path(), 1 << 30);
    let ps1 = console("ps1");
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let (c, p, ps1) = (c.clone(), p.clone(), ps1.clone());
        tasks.push(tokio::spawn(async move { c.acquire(&CancellationToken::new(), &p, &ps1).await }));
    }
    let mut roms = Vec::new();
    for t in tasks {
        let (rom, lease) = t.await.unwrap().unwrap();
        roms.push(rom);
        lease.release();
    }
    assert!(roms.iter().all(|r| *r == roms[0]));
    assert_eq!(c.builds(), 1, "unpacked more than once");
    let (again, _l) = c.acquire(&live(), &p, &ps1).await.unwrap();
    assert!(again == roms[0] && c.builds() == 1, "the second play unpacked again");
    // A new cache on the same folder, as after a restart.
    let c2 = Cache::new(c.dir(), || 1 << 30);
    assert_eq!(c2.prepare(&p, &ps1).state, STATE_READY, "after a restart");
    // A changed archive isn't the same game any more.
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
    assert_ne!(c2.prepare(&p, &ps1).state, STATE_READY, "reused what a changed archive held");
}

#[tokio::test(flavor = "multi_thread")]
async fn partly_unpacked_is_never_used() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "disc-solid.7z");
    let ps1 = console("ps1");
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, l) = c.acquire(&live(), &p, &ps1).await.unwrap();
    l.release();
    let key = c.key_for(&p, &ps1, "").unwrap();
    let track = rom.parent().unwrap().join("Game (Track 1).bin");
    // A crash mid-unpack leaves only a temporary folder, which is ignored and cleared.
    let leftover = c.dir().join(format!(".tmp-{key}-123"));
    write(&leftover.join("game").join("Game (Track 1).bin"), b"partial");
    // A crash during an eviction leaves a folder with no manifest.
    let half = c.dir().join("0123456789abcdef");
    write(&half.join("game").join("x.bin"), b"partial");
    let c2 = Cache::new(c.dir(), || 1 << 30);
    assert_eq!(c2.prepare(&p, &ps1).state, STATE_READY);
    for g in [&leftover, &half] {
        assert!(!g.exists(), "still there: {}", g.display());
    }
    // A file that lost its end, or vanished, is unpacked again.
    std::fs::File::options().write(true).open(&track).unwrap().set_len(100).unwrap();
    let (rom2, _l2) = c2.acquire(&live(), &p, &ps1).await.unwrap();
    assert_eq!(std::fs::metadata(rom2.parent().unwrap().join("Game (Track 1).bin")).unwrap().len(), 30000);
    assert_eq!(c2.builds(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn oldest_go_first_and_playing_stays() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join("src");
    std::fs::create_dir_all(&d).unwrap();
    let snes = console("snes");
    let mk = |name: &str| {
        let p = d.join(format!("{name}.zip"));
        write_zip(&p, &[ZipFile::new(&format!("{name}.sfc"), name.repeat(100).as_bytes())]);
        p
    };
    let (a, b, c3, dd) = (mk("aaaa"), mk("bbbb"), mk("cccc"), mk("dddd"));
    let c = new_cache(tmp.path(), 1000); // room for two
    let hour = Duration::from_secs(3600);
    let (_, l) = c.acquire(&live(), &a, &snes).await.unwrap();
    l.release();
    manifest_age(&c, &a, &snes, 3 * hour);
    let (_, l) = c.acquire(&live(), &b, &snes).await.unwrap();
    l.release();
    manifest_age(&c, &b, &snes, 2 * hour);
    let (_, l) = c.acquire(&live(), &c3, &snes).await.unwrap(); // a goes
    l.release();
    manifest_age(&c, &c3, &snes, hour);
    assert!(gone(&c, &a, &snes) && !gone(&c, &b, &snes) && !gone(&c, &c3, &snes));
    // Playing b makes it the newest, and it can't be evicted while it's being played.
    let (rom_b, lb) = c.acquire(&live(), &b, &snes).await.unwrap();
    manifest_age(&c, &b, &snes, 5 * hour);
    let (_, ld) = c.acquire(&live(), &dd, &snes).await.unwrap(); // b is oldest, but in use: c goes
    assert!(!gone(&c, &b, &snes) && gone(&c, &c3, &snes));
    assert!(rom_b.exists());
    drop((lb, ld));
}

#[tokio::test(flavor = "multi_thread")]
async fn clear_gives_the_space_back() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join("src");
    std::fs::create_dir_all(&d).unwrap();
    let snes = console("snes");
    let mk = |name: &str| {
        let p = d.join(format!("{name}.zip"));
        write_zip(&p, &[ZipFile::new(&format!("{name}.sfc"), name.as_bytes())]);
        p
    };
    let (played, idle) = (mk("played"), mk("idle"));
    let c = new_cache(tmp.path(), 1 << 30);
    let (rom, _held) = c.acquire(&live(), &played, &snes).await.unwrap();
    let (_, r2) = c.acquire(&live(), &idle, &snes).await.unwrap();
    r2.release();
    let before = c.used();
    c.clear();
    assert!(c.used() < before && c.used() != 0, "{before}, then {}", c.used());
    assert!(rom.exists(), "emptied a game being played");
    assert_eq!(c.prepare(&played, &snes).state, STATE_READY);
    // It comes back when played.
    let builds = c.builds();
    let (_, r3) = c.acquire(&live(), &idle, &snes).await.unwrap();
    r3.release();
    assert_eq!(c.builds(), builds + 1, "wasn't unpacked again");
}

#[tokio::test(flavor = "multi_thread")]
async fn too_large_for_the_cache() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "disc-solid.7z");
    let c = new_cache(tmp.path(), 1000);
    let e = c.acquire(&live(), &p, &console("ps1")).await.err().expect("an error");
    assert!(e.to_string().contains("Settings"), "got {e}");
    assert!(listing(c.dir()).is_empty(), "left {:?}", listing(c.dir()));
}

/// A compressed file doesn't say how large it is, so the room left on the disk has to hold while
/// it unpacks.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_sizes_keep_to_the_free_space() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = write(&tmp.path().join("src").join("Game.sfc.gz"), &gz_bytes(&vec![0u8; 1 << 20], "Game.sfc"));
    let c = new_cache(tmp.path(), 1 << 30);
    c.set_disk_free(|_| FREE_RESERVE + 1000);
    let e = c.acquire(&live(), &p, &console("snes")).await.err().expect("an error");
    assert!(e.is(&ERR_NO_SPACE), "got {e}");
    assert!(listing(c.dir()).is_empty(), "left {:?}", listing(c.dir()));
    let c2 = new_cache(&tmp.path().join("two"), 1 << 30);
    c2.set_disk_free(|_| FREE_RESERVE + (2 << 20));
    let (rom, _l) = c2.acquire(&live(), &p, &console("snes")).await.unwrap();
    assert!(rom.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn clear_answers_for_what_cant_be_played() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join("src");
    std::fs::create_dir_all(&d).unwrap();
    let snes = console("snes");
    let zp = d.join("other.zip");
    write_zip(&zp, &[ZipFile::new("Game.gba", b"x")]);
    let c = new_cache(tmp.path(), 1 << 30);
    // The failures are read back below. The real 30 seconds can pass first on a busy machine.
    c.set_failure_memory(Duration::from_secs(24 * 3600));
    let e = c.acquire(&live(), &zp, &snes).await.err().expect("an error");
    assert!(e.to_string().contains("no game for Super Nintendo"), "wrong console: {e}");
    let e = c.acquire(&live(), &fixture("locked-names.7z"), &snes).await.err().expect("an error");
    assert!(e.is(&ERR_ENCRYPTED), "encrypted: {e}");
    let e = c.acquire(&live(), &fixture("locked-content.7z"), &snes).await.err().expect("an error");
    assert!(e.is(&ERR_ENCRYPTED), "encrypted contents: {e}");
    assert!(c.acquire(&live(), &d.join("gone.7z"), &snes).await.is_err(), "missing file");
    let st = c.prepare(&fixture("locked-names.7z"), &snes);
    assert!(st.state == STATE_FAILED && !st.error.is_empty(), "a poller should read the same error: {st:?}");
    // Failures leave nothing behind.
    assert!(listing(c.dir()).is_empty(), "left {:?}", listing(c.dir()));
}

#[tokio::test(flavor = "multi_thread")]
async fn prepare_follows_the_unpack() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "disc-solid.7z");
    let c = new_cache(tmp.path(), 1 << 30);
    let ps1 = console("ps1");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let st = c.prepare(&p, &ps1);
        if st.state == STATE_READY {
            assert!(st.total != 0 && st.done == st.total, "got {st:?}");
            break;
        }
        assert_ne!(st.state, STATE_FAILED, "{}", st.error);
        assert!(std::time::Instant::now() < deadline, "still {st:?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(c.builds(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn giving_up_leaves_the_unpack_running() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = copy_fixture(&tmp.path().join("src"), "disc-solid.7z");
    let c = new_cache(tmp.path(), 1 << 30);
    let ps1 = console("ps1");
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let e = c.acquire(&cancelled, &p, &ps1).await.err().expect("an error");
    assert!(matches!(e, wittyplay_archive::Error::Cancelled), "got {e}");
    let (rom, l) = c.acquire(&live(), &p, &ps1).await.unwrap();
    l.release();
    assert!(rom.file_name().unwrap() == "Game.cue" && c.builds() == 1, "{}, {}", rom.display(), c.builds());
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_stops_an_unpack() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    // Random data, so this takes long enough to be stopped halfway.
    let mut x = 0x2545F491u32;
    let big: Vec<u8> = (0..64usize << 20)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect();
    let p = write(&tmp.path().join("src").join("big.tar"), &tar_bytes(&[TarFile::new("big.sfc", &big)]));
    let c = new_cache(tmp.path(), 1 << 30);
    let snes = console("snes");
    c.prepare(&p, &snes);
    c.close();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while c.jobs() != 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_ne!(c.prepare(&p, &snes).state, STATE_UNPACKING);
    // Nothing half-made is left to be taken for the game.
    let key = c.key_for(&p, &snes, "").unwrap();
    if c.dir().join(&key).join("manifest.json").exists() {
        // It may have finished before close got there, which is fine, if it's whole.
        let c2 = Cache::new(c.dir(), || 1 << 30);
        assert_eq!(c2.prepare(&p, &snes).state, STATE_READY);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn abandoned_unpacks_stop() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let p = write(&tmp.path().join("src").join("big.tar"), &tar_bytes(&[TarFile::new("big.sfc", &vec![0u8; 1 << 20])]));
    let c = new_cache(tmp.path(), 1 << 30);
    c.set_abandon_in(Duration::from_millis(80));
    // Holds the job in its queue, where it can be seen to give up.
    let slots = c.hold_slots().await;
    assert_eq!(c.prepare(&p, &console("snes")).state, STATE_WAITING);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while c.jobs() != 0 {
        assert!(std::time::Instant::now() < deadline, "still waiting, with nobody asking");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(slots);
}

/// A panic while unpacking comes back as an error, and whoever is waiting hears about it.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_while_unpacking_ends_only_that_game() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let zp = tmp.path().join("src").join("game.zip");
    std::fs::create_dir_all(zp.parent().unwrap()).unwrap();
    write_zip(&zp, &[ZipFile::new("Game.sfc", b"rom")]);
    let c = new_cache(tmp.path(), 1 << 30);
    c.set_before_build(|| panic!("a bug in a parser"));
    let r = tokio::time::timeout(Duration::from_secs(20), c.acquire(&live(), &zp, &console("snes")))
        .await
        .expect("the job never said it was done");
    assert!(r.is_err(), "it says it unpacked");
    // The next try gets a clean start.
    c.clear_before_build();
    c.clear_failed();
    let (_, l) = c.acquire(&live(), &zp, &console("snes")).await.unwrap();
    l.release();
}

/// Asking how a game is going starts nothing. Waiting for it ends when the time is up, with how far it has got, or as
/// soon as it is unpacked.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_a_game_ends_when_it_is_ready_or_the_time_is_up() {
    let _turn = turn().await;
    let tmp = tempfile::tempdir().unwrap();
    let zp = tmp.path().join("src").join("game.zip");
    std::fs::create_dir_all(zp.parent().unwrap()).unwrap();
    write_zip(&zp, &[ZipFile::new("Game.sfc", b"rom")]);
    let c = new_cache(tmp.path(), 1 << 30);
    let snes = console("snes");
    assert_eq!(c.status_entry(&zp, &snes, "", 0), None);
    assert_eq!(c.jobs(), 0, "asking started it");
    let slots = c.hold_slots().await;
    let st = c.wait_entry(&zp, &snes, "", 0, Duration::from_millis(50)).await;
    assert_eq!(st.state, STATE_WAITING, "the time is up");
    assert_eq!(c.status_entry(&zp, &snes, "", 0).map(|s| s.state).as_deref(), Some(STATE_WAITING));
    let started = std::time::Instant::now();
    let (st, ()) = tokio::join!(c.wait_entry(&zp, &snes, "", 0, Duration::from_secs(60)), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(slots);
    });
    assert_eq!(st.state, STATE_READY);
    assert!(started.elapsed() < Duration::from_secs(30), "it waited for the time, not the game");
    assert_eq!(c.status_entry(&zp, &snes, "", 0).map(|s| s.state).as_deref(), Some(STATE_READY));
}
