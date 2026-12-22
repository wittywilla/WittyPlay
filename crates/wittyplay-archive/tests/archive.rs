// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Listing and unpacking every format, through the real worker process. The fixture archives in
//! `testdata` were made by the real tools (7-Zip and RAR), since nothing here writes those.

#[path = "../src/testutil.rs"]
mod testutil;

use std::path::Path;
use std::sync::Once;

use testutil::*;
use tokio_util::sync::CancellationToken;
use wittyplay_archive::{
    ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNSAFE, Lister, Listing, MAX_ENTRIES, Want, list, set_worker_program, unpack,
};

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| set_worker_program(env!("CARGO_BIN_EXE_wittyplay-archive-worker")));
}

fn names(l: &Listing) -> String {
    let mut v: Vec<String> = l.entries.iter().map(|e| e.name.clone()).collect();
    v.sort();
    join(&v)
}

fn want(name: &str, out: &str) -> Want {
    Want { name: name.into(), out: out.into() }
}

fn run_unpack(path: &Path, dst: &Path, w: Vec<Want>, limit: i64) -> wittyplay_archive::Result<Vec<wittyplay_archive::Written>> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(unpack(&CancellationToken::new(), path, dst, &w, limit))
}

#[test]
fn lists_every_format() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let zp = d.join("a.zip");
    write_zip(&zp, &[ZipFile::new("Game.sfc", b"rom"), ZipFile::new("sub/", b""), ZipFile::new("__MACOSX/._Game.sfc", b"x")]);
    let tar = tar_bytes(&[TarFile::new("Game.sfc", b"rom"), TarFile::kind("folder", b'5', "")]);
    let cases: Vec<(std::path::PathBuf, &str)> = vec![
        (fixture("cart.7z"), "Game (USA).sfc | readme.txt"),
        (fixture("cart.rar"), "Game (USA).sfc | readme.txt"),
        (fixture("cart-solid.rar"), "Game (USA).sfc | readme.txt"),
        (fixture("disc-solid.7z"), "Game (Track 1).bin | Game (Track 2).bin | Game.cue | readme.txt"),
        (fixture("disc-nested.7z"), "inner/Game (Track 1).bin | inner/Game (Track 2).bin | inner/Game.cue"),
        (fixture("split.part1.rar"), "Game.sfc"),
        (zp, "Game.sfc"),
        (write(&d.join("a.tar"), &tar), "Game.sfc"),
        (write(&d.join("a.tar.gz"), &gz_bytes(&tar, "")), "Game.sfc"),
        (write(&d.join("a.tgz"), &gz_bytes(&tar, "")), "Game.sfc"),
        (write(&d.join("b.sfc.gz"), &gz_bytes(b"rom", "")), "b.sfc"),
        (write(&d.join("c.gz"), &gz_bytes(b"rom", "../../inner.smc")), "c.smc"),
    ];
    for (p, want) in cases {
        let l = list(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(names(&l), want, "{}", p.display());
    }
}

#[test]
fn every_compression_unpacks() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let rom = b"the game";
    let tar = tar_bytes(&[TarFile::new("Game.sfc", rom)]);
    let bz2_rom = std::fs::read(fixture("single.sfc.bz2")).unwrap();
    let bz2_tar = std::fs::read(fixture("cart.tar.bz2")).unwrap();
    let all: Vec<(&str, Vec<u8>)> = vec![
        ("a.sfc.xz", xz_bytes(rom)),
        ("a.tar.xz", xz_bytes(&tar)),
        ("a.txz", xz_bytes(&tar)),
        ("b.sfc.zst", zst_bytes(rom)),
        ("b.tar.zst", zst_bytes(&tar)),
        ("b.tzst", zst_bytes(&tar)),
        ("c.sfc.bz2", bz2_rom),
        ("c.tar.bz2", bz2_tar.clone()),
        ("c.tbz2", bz2_tar.clone()),
        ("c.tbz", bz2_tar),
    ];
    for (name, data) in all {
        let p = write(&d.join(name), &data);
        let l = list(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
        let entry = &l.entries[0];
        let out = d.join(format!("out-{name}"));
        std::fs::create_dir(&out).unwrap();
        run_unpack(&p, &out, vec![want(&entry.name, "game.sfc")], 1 << 30).unwrap_or_else(|e| panic!("{name}: {e}"));
        let got = std::fs::read(out.join("game.sfc")).unwrap();
        // The bzip2 files were made elsewhere, of random bytes.
        assert_eq!(name.starts_with("c."), got != rom, "{name}: {} bytes", got.len());
    }
    // Named one way, made another.
    let wrong = write(&d.join("wrong.sfc.gz"), &xz_bytes(rom));
    match list(&wrong) {
        Ok(l) => assert_eq!(names(&l), "wrong.sfc"),
        Err(e) => panic!("mislabelled: {e}"),
    }
    for name in ["rubbish.sfc.xz", "rubbish.tar.xz", "rubbish.sfc.zst", "rubbish.sfc.bz2"] {
        let p = write(&d.join(name), b"not compressed at all");
        let e = list(&p).unwrap_err();
        assert!(e.is(&ERR_DAMAGED), "{name}: {e}");
    }
    // A bomb stops at the limit however it was packed.
    let bomb = write(&d.join("bomb.sfc.zst"), &zst_bytes(&vec![0u8; 8 << 20]));
    let out = d.join("bomb-out");
    std::fs::create_dir(&out).unwrap();
    let e = run_unpack(&bomb, &out, vec![want("bomb.sfc", "game.sfc")], 1 << 20).unwrap_err();
    assert!(e.is(&ERR_TOO_BIG), "bomb: {e}");
}

/// A small file must cost little to read, however it was compressed: this runs on servers with very
/// little memory. The real measure is the worker's memory limit; this checks they all decode.
#[test]
fn small_files_decode_whatever_the_compression() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let rom = b"the game".repeat(1024);
    for (name, data) in [("a.sfc.gz", gz_bytes(&rom, "")), ("a.sfc.xz", xz_bytes(&rom)), ("a.sfc.zst", zst_bytes(&rom))] {
        let p = write(&dir.path().join(name), &data);
        let out = dir.path().join(format!("o-{name}"));
        std::fs::create_dir(&out).unwrap();
        run_unpack(&p, &out, vec![want("a.sfc", "game.sfc")], 1 << 30).unwrap();
        assert_eq!(std::fs::read(out.join("game.sfc")).unwrap(), rom, "{name}");
    }
}

/// A 7z packed with zstd or brotli (the 7-Zip-zstd methods) opens, as it did in the Go. The fixtures were
/// made with py7zr.
#[test]
fn a_7z_packed_with_zstd_or_brotli_unpacks() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let rom = b"the game".repeat(4096);
    for name in ["zstd.7z", "brotli.7z"] {
        let p = copy_fixture(dir.path(), name);
        let l = list(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(names(&l), "Game.sfc", "{name}");
        let out = dir.path().join(format!("out-{name}"));
        std::fs::create_dir(&out).unwrap();
        run_unpack(&p, &out, vec![want("Game.sfc", "game.sfc")], 1 << 30).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(std::fs::read(out.join("game.sfc")).unwrap(), rom, "{name}");
    }
}

#[test]
fn split_7z_sets_open_through_the_first_part() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let first = copy_fixture(dir.path(), "split7.7z.001");
    copy_fixture(dir.path(), "split7.7z.002");
    copy_fixture(dir.path(), "split7.7z.003");
    let l = list(&first).unwrap();
    assert_eq!(names(&l), "Game.sfc");
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    run_unpack(&first, &out, vec![want("Game.sfc", "game.sfc")], 1 << 30).unwrap();
    assert_eq!(std::fs::metadata(out.join("game.sfc")).unwrap().len(), 300_000);
    // Without all its parts it says so, rather than playing part of a game.
    std::fs::remove_file(dir.path().join("split7.7z.003")).unwrap();
    let out2 = dir.path().join("out2");
    std::fs::create_dir(&out2).unwrap();
    assert!(run_unpack(&first, &out2, vec![want("Game.sfc", "game.sfc")], 1 << 30).is_err(), "played a set with a part missing");
}

#[test]
fn split_rar_sets_open_through_the_first_part() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let first = copy_fixture(dir.path(), "split.part1.rar");
    copy_fixture(dir.path(), "split.part2.rar");
    copy_fixture(dir.path(), "split.part3.rar");
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    run_unpack(&first, &out, vec![want("Game.sfc", "game.sfc")], 1 << 30).unwrap();
    assert_eq!(std::fs::metadata(out.join("game.sfc")).unwrap().len(), 300_000);
    std::fs::remove_file(dir.path().join("split.part3.rar")).unwrap();
    let out2 = dir.path().join("out2");
    std::fs::create_dir(&out2).unwrap();
    assert!(run_unpack(&first, &out2, vec![want("Game.sfc", "game.sfc")], 1 << 30).is_err(), "played a set with a part missing");
}

#[test]
fn links_are_never_listed() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let zp = d.join("a.zip");
    write_zip(&zp, &[ZipFile::new("Game.sfc", b"rom"), ZipFile::with_mode("evil.sfc", b"/etc/passwd", 0o120777)]);
    let tp = write(
        &d.join("a.tar"),
        &tar_bytes(&[
            TarFile::new("Game.sfc", b"rom"),
            TarFile::kind("evil.sfc", b'2', "/etc/passwd"),
            TarFile::kind("hard.sfc", b'1', "../../x"),
        ]),
    );
    for p in [fixture("link.7z"), fixture("link.rar"), zp, tp] {
        let l = list(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(names(&l), "Game.sfc", "{}", p.display());
    }
}

#[test]
fn password_protected_archives_are_said_to_be() {
    setup();
    for n in ["locked-names.7z", "locked-names.rar", "locked-content.rar", "locked.zip"] {
        let e = list(&fixture(n)).unwrap_err();
        assert!(e.is(&ERR_ENCRYPTED), "{n}: got {e}");
    }
    // A 7z can keep its names readable and lock only its contents. That can't be seen from its
    // headers, so it is listed like any other and says so when played.
    list(&fixture("locked-content.7z")).expect("locked contents list");
}

#[test]
fn names_that_climb_out_are_refused() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let evil = [
        "../evil.sfc",
        "..\\evil.sfc",
        "a/../../evil.sfc",
        "/etc/evil.sfc",
        "C:\\evil.sfc",
        "C:/evil.sfc",
        "a\0b.sfc",
        "\\\\server\\share\\evil.sfc",
    ];
    for (i, name) in evil.iter().enumerate() {
        let zp = dir.path().join(format!("z{i}.zip"));
        write_zip(&zp, &[ZipFile::new("good.sfc", b"x"), ZipFile::new(name, b"x")]);
        let e = list(&zp).unwrap_err();
        assert!(e.is(&ERR_UNSAFE), "zip {name:?}: got {e}");
        if name.contains('\0') {
            continue; // a tar can't even be written with one
        }
        let tp = write(&dir.path().join(format!("t{i}.tar")), &tar_bytes(&[TarFile::new(name, b"x")]));
        let e = list(&tp).unwrap_err();
        assert!(e.is(&ERR_UNSAFE), "tar {name:?}: got {e}");
    }
}

#[test]
fn too_many_entries() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let many = MAX_ENTRIES + 1;
    let zp = dir.path().join("a.zip");
    let entries: Vec<RawEntry> = (0..many)
        .map(|i| RawEntry { name: format!("{i}.sfc").into_bytes(), method: 0, crc: 0, packed: Vec::new(), size: 0, mode: None })
        .collect();
    std::fs::write(&zp, zip_bytes_raw(&entries, b"")).unwrap();
    let e = list(&zp).unwrap_err();
    assert!(e.is(&ERR_TOO_MANY), "got {e}");
    let files: Vec<TarFile> = (0..many).map(|i| TarFile::new(&format!("{i}.sfc"), b"")).collect();
    let e = list(&write(&dir.path().join("a.tar"), &tar_bytes(&files))).unwrap_err();
    assert!(e.is(&ERR_TOO_MANY), "tar: got {e}");
}

#[test]
fn absurd_declared_sizes() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    // A tar header promising more than anything could hold, with nothing behind it.
    let mut f = TarFile::new("big.sfc", b"");
    f.size = Some(wittyplay_archive::MAX_UNPACKED as u64 + 1);
    let mut b = tar_bytes(&[f]);
    b.truncate(512);
    let e = list(&write(&dir.path().join("big.tar"), &b)).unwrap_err();
    assert!(e.is(&ERR_TOO_BIG), "declared size: got {e}");
}

/// What comes out may be far more than the headers said.
#[test]
fn lying_archives_stop_at_the_limit() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let zeros = vec![0u8; 8 << 20];
    let gp = write(&d.join("a.sfc.gz"), &gz_bytes(&zeros, ""));
    let dst = d.join("dst");
    std::fs::create_dir(&dst).unwrap();
    let e = run_unpack(&gp, &dst, vec![want("a.sfc", "game.sfc")], 1 << 20).unwrap_err();
    assert!(e.is(&ERR_TOO_BIG), "gz bomb: got {e}");
    if let Ok(m) = std::fs::metadata(dst.join("game.sfc")) {
        assert!(m.len() <= 2 << 20, "wrote {} bytes past the limit", m.len());
    }
    // A zip whose headers say 100 bytes for a file of 8 MB.
    let zp = d.join("lie.zip");
    let e = RawEntry { name: b"lie.sfc".to_vec(), method: 8, crc: crc32fast::hash(&zeros), packed: deflate(&zeros), size: 100, mode: None };
    std::fs::write(&zp, zip_bytes_raw(&[e], b"")).unwrap();
    let dst2 = d.join("dst2");
    std::fs::create_dir(&dst2).unwrap();
    // Which of the two checks catches it first doesn't matter.
    let e = run_unpack(&zp, &dst2, vec![want("lie.sfc", "game.sfc")], 1 << 30).unwrap_err();
    assert!(e.is(&ERR_TOO_BIG) || e.is(&ERR_DAMAGED), "lying zip: got {e}");
}

/// A 7z with a valid checksum around any header.
fn seven_zip_header(next: &[u8]) -> Vec<u8> {
    let mut start = Vec::new();
    start.extend_from_slice(&0u64.to_le_bytes());
    start.extend_from_slice(&(next.len() as u64).to_le_bytes());
    start.extend_from_slice(&crc32fast::hash(next).to_le_bytes());
    let mut b = vec![b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c, 0, 4];
    b.extend_from_slice(&crc32fast::hash(&start).to_le_bytes());
    b.extend_from_slice(&start);
    b.extend_from_slice(next);
    b
}

/// A header that claims billions of files makes a decoder ask for more memory than exists. That
/// must only ever end a worker.
#[test]
fn an_archive_that_kills_the_worker_only_kills_the_worker() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let mut huge = vec![0x01, 0x05, 0xff];
    huge.extend_from_slice(&0xffff_fff0u64.to_le_bytes());
    let bad = write(&dir.path().join("bad.7z"), &seven_zip_header(&huge));
    // Where the address-space limit is enforced the decoder dies at once; elsewhere (macOS) it
    // spends its memory first, so the wait is cut short: either way the worker is what ends.
    let mut l = Lister::new().with_timeout(std::time::Duration::from_secs(5));
    let e = l.list(&bad, 0).unwrap_err();
    assert!(e.is(&ERR_DAMAGED), "got {e}");
    // The short wait was for the bad archive. The next one starts a new worker, which on a busy
    // machine (and at the worker's lower priority on Windows) can take longer than that to answer.
    l.set_timeout(std::time::Duration::from_secs(60));
    let got = l.list(&fixture("cart.7z"), 0).expect("the next archive should work");
    assert_eq!(got.entries.len(), 2);
}

#[test]
fn the_lister_works_through_many_and_survives_rubbish() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let rubbish = write(&dir.path().join("rubbish.7z"), b"not an archive at all");
    let empty = write(&dir.path().join("empty.rar"), b"");
    let mut l = Lister::new();
    for _ in 0..3 {
        let e = l.list(&rubbish, 0).unwrap_err();
        assert!(e.is(&ERR_DAMAGED) && !e.transient(), "rubbish: {e}");
        assert!(l.list(&empty, 0).unwrap_err().is(&ERR_DAMAGED));
        assert!(l.list(&dir.path().join("missing.7z"), 0).is_err());
        l.list(&fixture("cart.rar"), 0).unwrap();
    }
}

#[test]
fn the_scan_budget_stops_at_a_glance() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let first = [1u8, 2, 3, 4].repeat(1 << 18);
    let t = tar_bytes(&[TarFile::new("a.iso", &first), TarFile::new("b.cue", b"x")]);
    let p = write(&dir.path().join("a.tar.gz"), &gz_bytes(&t, ""));
    let mut l = Lister::new();
    let got = l.list(&p, 1024).unwrap();
    assert!(got.partial && names(&got) == "a.iso", "got {got:?}");
    let got = l.list(&p, 0).unwrap();
    assert!(!got.partial && names(&got) == "a.iso | b.cue", "got {got:?}");
}

#[test]
fn peeking_reads_the_start_of_a_file() {
    setup();
    let dir = tempfile::tempdir().unwrap();
    let zp = dir.path().join("a.zip");
    write_zip(&zp, &[ZipFile::new("Game.cue", b"FILE \"x.bin\" BINARY")]);
    let mut l = Lister::new();
    assert_eq!(l.peek(&zp, "Game.cue").unwrap(), b"FILE \"x.bin\" BINARY");
}
