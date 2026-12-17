// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ports of the Go `threeds_test.go`, `encrypted_test.go`, `libdragon_test.go` and the manifest test
//! of `ipc`.

use std::fs;
use std::path::{Path, PathBuf};

use wittyplay_core::encrypted::*;
use wittyplay_core::libdragon::is_libdragon;
use wittyplay_core::module::manifest;
use wittyplay_core::threeds::*;
use wittyplay_ipc as ipc;

const NCCH_FLAGS: usize = 0x188;
const NCCH_NO_CRYPTO: u8 = 0x04;
const NCCH_FIXED_KEY: u8 = 0x01;
const NCCH_SEED: u8 = 0x20;
const NCCH_EXH_SIZE: usize = 0x180;
const NCCH_PROG_ID: usize = 0x118;
const NCCH_EXH_AT: usize = 0x200;
const EXH_JUMP_ID: usize = 0x1C8;
const MEDIA_UNIT: usize = 0x200;
const CIA_ALIGN: usize = 64;

fn fake_ncch(plain: bool, size: usize) -> Vec<u8> {
    let mut b = vec![0u8; size];
    b[0x100..0x104].copy_from_slice(b"NCCH");
    if plain {
        b[NCCH_FLAGS + 7] = NCCH_NO_CRYPTO;
    }
    b
}

fn fake_unflagged(size: usize) -> Vec<u8> {
    let mut b = fake_ncch(false, size);
    b[NCCH_EXH_SIZE..NCCH_EXH_SIZE + 4].copy_from_slice(&0x400u32.to_le_bytes());
    b[NCCH_PROG_ID..NCCH_PROG_ID + 8].copy_from_slice(&0x000400000012AB00u64.to_le_bytes());
    b[NCCH_EXH_AT + EXH_JUMP_ID..NCCH_EXH_AT + EXH_JUMP_ID + 8].copy_from_slice(&0x000400000012AB00u64.to_le_bytes());
    b
}

fn scrambled(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 7 + 13) as u8).collect()
}

fn pad(mut b: Vec<u8>) -> Vec<u8> {
    while !b.len().is_multiple_of(CIA_ALIGN) {
        b.push(0);
    }
    b
}

fn fake_cia(content: &[u8], kind: u16) -> Vec<u8> {
    const CERT_LEN: usize = 0xA00;
    const TIK_LEN: usize = 0x350;
    const TMD_LEN: usize = 0xB64;
    let mut h = vec![0u8; 0x2020];
    h[0..4].copy_from_slice(&0x2020u32.to_le_bytes());
    h[8..12].copy_from_slice(&(CERT_LEN as u32).to_le_bytes());
    h[12..16].copy_from_slice(&(TIK_LEN as u32).to_le_bytes());
    h[16..20].copy_from_slice(&(TMD_LEN as u32).to_le_bytes());
    h[24..32].copy_from_slice(&(content.len() as u64).to_le_bytes());
    let mut out = pad(h);
    out.extend(vec![0u8; CERT_LEN]);
    out = pad(out);
    out.extend(vec![0u8; TIK_LEN]);
    out = pad(out);
    let mut tmd = vec![0u8; TMD_LEN];
    tmd[0..4].copy_from_slice(&0x10004u32.to_be_bytes()); // an RSA-2048 signature
    let rec = 4 + 0x100 + 0x3C + 0xC4 + 64 * 0x24;
    tmd[rec + 6..rec + 8].copy_from_slice(&kind.to_be_bytes());
    tmd[rec + 8..rec + 16].copy_from_slice(&(content.len() as u64).to_be_bytes());
    out.extend(tmd);
    out = pad(out);
    out.extend_from_slice(content);
    out
}

fn fake_cci(inner: &[u8]) -> Vec<u8> {
    const OFF: usize = 0x4000;
    let mut b = vec![0u8; OFF];
    b[0x100..0x104].copy_from_slice(b"NCSD");
    b[0x120..0x124].copy_from_slice(&((OFF / MEDIA_UNIT) as u32).to_le_bytes());
    b[0x124..0x128].copy_from_slice(&((inner.len() / MEDIA_UNIT) as u32).to_le_bytes());
    b.extend_from_slice(inner);
    b
}

fn write_temp(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

#[test]
fn inspect_3ds_cases() {
    const SIZE: usize = 0x2000;
    let cases: Vec<(&str, Vec<u8>, bool, bool)> = vec![
        ("plain.cci", fake_cci(&fake_ncch(true, SIZE)), false, false),
        ("plain.3ds", fake_cci(&fake_ncch(true, SIZE)), false, false),
        ("encrypted.3ds", fake_cci(&fake_ncch(false, SIZE)), true, false),
        ("plain.cxi", fake_ncch(true, SIZE), false, false),
        ("decrypted-unflagged.3ds", fake_cci(&fake_unflagged(SIZE)), false, false),
        ("decrypted-unflagged.cia", fake_cia(&fake_unflagged(SIZE), 0), false, false),
        ("encrypted.cxi", fake_ncch(false, SIZE), true, false),
        ("plain.cia", fake_cia(&fake_ncch(true, SIZE), 0), false, false),
        // A tool took the encryption off and changed nothing else: it's marked encrypted, and it
        // isn't. The bytes count.
        ("decrypted-still-marked.cia", fake_cia(&fake_ncch(true, SIZE), 1), false, false),
        ("title-key.cia", fake_cia(&scrambled(SIZE), 1), true, false),
        ("marked-plain-but-scrambled.cia", fake_cia(&scrambled(SIZE), 0), true, false),
        ("inner-crypto.cia", fake_cia(&fake_ncch(false, SIZE), 0), true, false),
        ("homebrew.3dsx", b"3DSX".to_vec(), false, false),
        ("junk.3ds", vec![0; 0x400], false, true),
        ("junk.cia", vec![0; 0x400], false, true),
        ("short.cia", b"no".to_vec(), false, true),
        ("short.cxi", b"no".to_vec(), false, true),
    ];
    for (name, data, encrypted, want_err) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp(dir.path(), name, &data);
        let got = inspect_3ds(&path);
        assert_eq!(got.is_err(), want_err, "{name}: error = {got:?}");
        if let Ok(info) = got {
            assert_eq!(info.encrypted, encrypted, "{name}: encrypted");
        }
    }
}

fn align_cia(n: usize) -> usize {
    (n + CIA_ALIGN - 1) & !(CIA_ALIGN - 1)
}

#[test]
fn inspect_cia_refuses_lies() {
    let good = fake_cia(&fake_ncch(true, 0x2000), 0);
    let sig_at = align_cia(align_cia(align_cia(0x2020) + 0xA00) + 0x350);
    type Change = Box<dyn Fn(&mut Vec<u8>)>;
    let changes: Vec<(&str, Change)> = vec![
        ("content larger than the file", Box::new(|b| b[24..32].copy_from_slice(&(1u64 << 40).to_le_bytes()))),
        ("negative content", Box::new(|b| b[24..32].copy_from_slice(&(1u64 << 63).to_le_bytes()))),
        ("table larger than the file", Box::new(|b| b[16..20].copy_from_slice(&(1u32 << 30).to_le_bytes()))),
        ("wrong header", Box::new(|b| b[0..4].copy_from_slice(&7u32.to_le_bytes()))),
        ("unknown signature", Box::new(move |b| b[sig_at..sig_at + 4].copy_from_slice(&9u32.to_be_bytes()))),
    ];
    for (name, change) in changes {
        let mut b = good.clone();
        change(&mut b);
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp(dir.path(), "x.cia", &b);
        assert!(inspect_3ds(&path).is_err(), "{name}: should be refused");
    }
}

#[test]
fn copy_program_out_of_package() {
    let mut inner = fake_ncch(true, 0x2000);
    inner[0x1000..0x1000 + 20].copy_from_slice(b"the game's own bytes");
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(dir.path(), "plain.cia", &fake_cia(&inner, 0));
    let info = inspect_3ds(&path).unwrap();
    assert!(!info.encrypted && info.package, "{info:?}");
    let out = dir.path().join("game.cxi");
    info.copy_program(&path, &out).unwrap();
    assert_eq!(fs::read(&out).unwrap(), inner, "the program didn't come out whole");
    let again = inspect_3ds(&out).unwrap();
    assert!(!again.encrypted, "{again:?}");
    let encrypted = ThreeDsFile { package: true, encrypted: true, program_len: 1, ..ThreeDsFile::default() };
    assert!(encrypted.copy_program(&path, dir.path().join("game.cxi.2")).is_err(), "an encrypted program must not be copied out");
}

#[test]
fn copy_unflagged_program() {
    let mut inner = fake_unflagged(0x2000);
    inner[NCCH_FLAGS + 3] = 0x01; // the crypto method a 7.x key would use
    inner[NCCH_FLAGS + 7] = NCCH_FIXED_KEY | NCCH_SEED; // and key bits a decrypting tool clears
    inner[0x1000..0x1000 + 20].copy_from_slice(b"the game's own bytes");
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(dir.path(), "game.3ds", &fake_cci(&inner));
    let info = inspect_3ds(&path).unwrap();
    assert!(!info.encrypted && !info.package && info.unflagged && info.needs_copy(), "{info:?}");
    let out = dir.path().join("game.cxi");
    info.copy_program(&path, &out).unwrap();
    let got = fs::read(&out).unwrap();
    assert_eq!(got.len(), inner.len(), "the program didn't come out whole");
    assert!(got[NCCH_FLAGS + 3] == 0 && got[NCCH_FLAGS + 7] == NCCH_NO_CRYPTO, "flags {:x?}", &got[NCCH_FLAGS..NCCH_FLAGS + 8]);
    let mut want = inner.clone();
    want[NCCH_FLAGS..NCCH_FLAGS + 8].copy_from_slice(&got[NCCH_FLAGS..NCCH_FLAGS + 8]);
    assert_eq!(got, want, "something besides the flags changed");
    let again = inspect_3ds(&out).unwrap();
    assert!(!again.encrypted && !again.unflagged && !again.needs_copy(), "{again:?}");
    let plain = write_temp(dir.path(), "plain.3ds", &fake_cci(&fake_ncch(true, 0x2000)));
    assert!(!inspect_3ds(&plain).unwrap().needs_copy());
}

fn refusal_of(dir: &Path, name: &str, console: &str, data: &[u8]) -> String {
    refusal(write_temp(dir, name, data).to_str().unwrap(), console)
}

#[test]
fn refusal_cases() {
    const SIZE: usize = 0x400;
    let cases: Vec<(&str, &str, Vec<u8>, &str)> = vec![
        ("game.3ds", "3ds", fake_cci(&fake_ncch(false, SIZE)), "encrypted"),
        ("game.3ds", "3ds", fake_cci(&fake_ncch(true, SIZE)), ""),
        ("game.cci", "3ds", fake_cci(&fake_ncch(false, SIZE)), "encrypted"),
        ("game.cxi", "3ds", fake_ncch(false, SIZE), "encrypted"),
        ("game.cxi", "3ds", fake_ncch(true, SIZE), ""),
        ("game.cia", "3ds", fake_cia(&fake_ncch(true, SIZE), 1), ""),
        ("game.cia", "3ds", fake_cia(&scrambled(SIZE), 1), "encrypted"),
        ("game.cia", "3ds", fake_cia(&scrambled(SIZE), 0), "encrypted"),
        ("game.cia", "3ds", fake_cia(&fake_ncch(true, SIZE), 0), ""),
        ("game.3ds", "3ds", b"too short to say".to_vec(), ""),
        ("game.3dsx", "3ds", b"homebrew".to_vec(), ""),
        ("game.3ds", "nds", fake_cci(&fake_ncch(false, SIZE)), ""),
    ];
    for (name, console, data, want) in cases {
        let dir = tempfile::tempdir().unwrap();
        let got = refusal_of(dir.path(), name, console, &data);
        assert!(want.is_empty() == got.is_empty() && got.contains(want), "{name} on {console}: {got:?}, want {want:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(refusal(dir.path().join("missing.3ds").to_str().unwrap(), "3ds"), "", "a missing file is a different problem");
}

#[test]
fn refusal_for_core_cases() {
    let dir = tempfile::tempdir().unwrap();
    let bin = write_temp(dir.path(), "game.bin", b"ps2 bin data");
    let bin = bin.to_str().unwrap();
    let got = refusal_for_core(bin, "ps2", "play");
    assert!(got.contains("single .bin") && got.contains("LRPS2"), "lone bin on play core: {got:?}");
    assert!(refusal_for_core(bin, "ps2", "play_libretro").contains("single .bin"));
    assert_eq!(refusal_for_core(bin, "ps2", "pcsx2"), "", "lone bin on pcsx2 should be allowed");
    let iso = write_temp(dir.path(), "game.iso", b"ps2 iso data");
    assert_eq!(refusal_for_core(iso.to_str().unwrap(), "ps2", "play"), "");
    assert_eq!(refusal_for_core(dir.path().join("missing.bin").to_str().unwrap(), "ps2", "play"), "");
    assert_eq!(refusal_for_core(bin, "ps2", ""), "");
    assert_eq!(refusal(bin, "ps2"), "");
    let cue_dir = tempfile::tempdir().unwrap();
    let cue_bin = write_temp(cue_dir.path(), "game.bin", b"bin data");
    write_temp(cue_dir.path(), "game.cue", br#"FILE "game.bin" BINARY"#);
    assert!(refusal_for_core(cue_bin.to_str().unwrap(), "ps2", "play").contains(".cue sheet"));
}

fn rom_with(boot: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x1000];
    b[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
    b[0x500..0x500 + boot.len()].copy_from_slice(boot.as_bytes());
    b
}

fn write_rom(dir: &Path, b: &[u8]) -> PathBuf {
    write_temp(dir, "game.z64", b)
}

#[test]
fn libdragon_is_found_in_every_byte_order() {
    let big = rom_with("Libdragon IPL3  Coded by someone");
    let mut swapped = big.clone();
    let mut reversed = big.clone();
    for i in (0..big.len() - 3).step_by(4) {
        swapped[i..i + 4].copy_from_slice(&[big[i + 1], big[i], big[i + 3], big[i + 2]]);
        reversed[i..i + 4].copy_from_slice(&[big[i + 3], big[i + 2], big[i + 1], big[i]]);
    }
    for (name, b) in [("big-endian", big), ("byte-swapped", swapped), ("little-endian", reversed)] {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_libdragon(write_rom(dir.path(), &b)), "{name}: not found");
    }
}

#[test]
fn other_files_are_not_libdragon() {
    let mut later = rom_with("");
    later.extend_from_slice(b"Libdragon IPL3"); // past the boot code, so only a game's own data
    let mut not_n64 = rom_with("Libdragon IPL3");
    not_n64[0] = 0x12;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("a commercial boot", rom_with("nothing of note")),
        ("the words after the boot code", later),
        ("not a Nintendo 64 file", not_n64),
        ("too short", vec![0x80]),
        ("empty", vec![]),
    ];
    for (name, b) in cases {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_libdragon(write_rom(dir.path(), &b)), "{name}: taken for libdragon");
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(!is_libdragon(dir.path().join("missing.z64")), "a missing file was taken for libdragon");
}

#[test]
fn a_real_libdragon_file() {
    // Needs a file of the owner's; skipped without one, as in the Go test.
    let Ok(p) = std::env::var("WITTYPLAY_LIBDRAGON_ROM") else { return };
    assert!(is_libdragon(&p), "{p}: not found");
}

/// The Go `ipc` test `TestManifestNamesThisProtocol`: the manifest says which protocol versions the
/// module speaks, and the runner protocol's is one of them.
#[test]
fn manifest_names_this_protocol() {
    let m = manifest().unwrap();
    assert_eq!(m.capabilities.ipc, vec![ipc::VERSION.to_string()], "capabilities.ipc");
}
