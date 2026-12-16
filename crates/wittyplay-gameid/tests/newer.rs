// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The checks on the consoles from the GameCube on.

mod common;

use std::collections::BTreeMap;

use common::{Rng, sniff};
use wittyplay_gameid::fixture::{self, Sparse, flat};
use wittyplay_gameid::*;

struct Case {
    name: &'static str,
    console: &'static str,
    title: &'static str,
    serial: &'static str,
    region: &'static str,
    kind: Kind,
    encrypted: bool,
    data: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn case(
    name: &'static str,
    console: &'static str,
    title: &'static str,
    serial: &'static str,
    region: &'static str,
    kind: Kind,
    encrypted: bool,
    data: Vec<u8>,
) -> Case {
    Case { name, console, title, serial, region, kind, encrypted, data }
}

#[test]
fn newer_consoles_are_proven_by_their_bytes() {
    let gc = fixture::nintendo_disc("GXXE01", "Made Up Racer", false);
    let wii = fixture::nintendo_disc("RXXP01", "Made Up Party", true);
    let g = Kind::Game;
    let cases = vec![
        case("gamecube disc", "gc", "Made Up Racer", "GXXE01", "USA", g, false, gc.clone()),
        case("wii disc", "wii", "Made Up Party", "RXXP01", "Europe", g, false, wii.clone()),
        case("gamecube ciso", "gc", "Made Up Racer", "GXXE01", "USA", g, false, fixture::dolphin_ciso(&gc)),
        case("gamecube gcz", "gc", "Made Up Racer", "GXXE01", "USA", g, false, fixture::gcz(&gc)),
        case("wii gcz", "wii", "Made Up Party", "RXXP01", "Europe", g, false, fixture::gcz(&wii)),
        case("wii wia", "wii", "Made Up Party", "RXXP01", "Europe", g, false, fixture::wia(&wii[..0x80], 2, false)),
        case("gamecube rvz", "gc", "Made Up Racer", "GXXE01", "USA", g, false, fixture::wia(&gc[..0x80], 1, true)),
        case("rvz with no header", "wii", "", "", "", g, false, fixture::wia(&[], 2, true)),
        case("wbfs", "wii", "Made Up Party", "RXXP01", "Europe", g, false, fixture::wbfs(&wii[..0x100])),
        case("gamecube dol", "gc", "", "", "", g, false, fixture::dol(false)),
        case("wii dol", "wii", "", "", "", g, false, fixture::dol(true)),
        case("wiiware wad", "wii", "", "WXXE", "USA", g, false, fixture::wad(0x00010001, "WXXE")),
        case("system wad", "wii", "", "", "", Kind::Utility, false, fixture::wad(0x00000001, "\x00\x00\x00\x02")),
        case("wii u disc", "wiiu", "", "AXXE", "USA", g, true, fixture::wud("AXXE")),
        case("wii u wux", "wiiu", "", "AXXJ", "Japan", g, true, fixture::wux("AXXJ")),
        case("wii u program", "wiiu", "", "", "", g, false, fixture::rpx()),
        case("cemu archive", "wiiu", "", "", "", g, false, fixture::wua()),
        case("ps3 disc", "ps3", "A Made Up Game", "BLUS-30000", "USA", g, false, fixture::ps3("A Made Up Game", "BLUS30000")),
        case("ps3 pkg", "ps3", "", "NPEB-00000", "Europe", g, false, fixture::pkg(1, "EP0000-NPEB00000_00-MADEUPGAME000000")),
        case("xbox xbe", "xbox", "Made Up Fighter", "MS-004", "USA", g, false, fixture::xbe("Made Up Fighter", 0x4D530004)),
        case(
            "xbox xiso",
            "xbox",
            "Made Up Fighter",
            "MS-004",
            "USA",
            g,
            false,
            flat(&fixture::xiso(0, "Made Up Fighter", 0x4D530004), 0x20000),
        ),
        case(
            "switch nsp",
            "switch",
            "",
            "0100000000010000",
            "",
            g,
            true,
            fixture::nsp(&["0100000000010000000000000000000a.tik", "00112233445566778899aabbccddeeff.nca"]),
        ),
        case("switch nsz", "switch", "", "", "", g, true, fixture::nsp(&["00112233445566778899aabbccddeeff.ncz"])),
        case(
            "switch update",
            "switch",
            "",
            "0100000000010800",
            "",
            Kind::Update,
            true,
            fixture::nsp(&["0100000000010800000000000000000a.tik", "00112233445566778899aabbccddeeff.nca"]),
        ),
        case(
            "switch dlc",
            "switch",
            "",
            "0100000000011001",
            "",
            Kind::Dlc,
            true,
            fixture::nsp(&["0100000000011001000000000000000a.tik", "00112233445566778899aabbccddeeff.nca"]),
        ),
        case("switch xci", "switch", "", "", "", g, true, fixture::xci()),
        case("switch homebrew", "switch", "Made Up Homebrew", "", "", g, false, fixture::nro("Made Up Homebrew")),
    ];
    for c in cases {
        let f = sniff(&c.data);
        assert!(
            f.console == c.console && f.kind == c.kind,
            "{}: got {:?} {:?}, want {:?} {:?}: {}",
            c.name,
            f.console,
            f.kind,
            c.console,
            c.kind,
            f.proof
        );
        assert!(
            f.title == c.title && f.serial == c.serial && f.region == c.region,
            "{}: got title {:?} serial {:?} region {:?}, want {:?} {:?} {:?}",
            c.name,
            f.title,
            f.serial,
            f.region,
            c.title,
            c.serial,
            c.region
        );
        assert!(
            f.encrypted == c.encrypted && f.needs_keys == c.encrypted,
            "{}: encrypted {}, needs keys {}, want {}",
            c.name,
            f.encrypted,
            f.needs_keys,
            c.encrypted
        );
        if c.encrypted && c.kind == Kind::Game {
            assert!(f.proof.contains("keys"), "{}: an encrypted file should say it needs keys: {}", c.name, f.proof);
        }
        assert!(!f.proof.is_empty(), "{}: it should say why", c.name);
    }
}

#[test]
fn xbox_discs_are_found_wherever_the_game_starts() {
    // A full disc image has its video partition first, and is far too big to make.
    const BASE: usize = 0x1830_0000;
    let disc = Sparse { size: BASE as i64 + 0x100000, parts: fixture::xiso(BASE, "Made Up Fighter", 0x4D530004) };
    let f = sniff_sparse(&disc);
    assert!(f.console == "xbox" && f.title == "Made Up Fighter" && f.serial == "MS-004", "{f:?}");
    // Cut off before the game partition, it's nothing.
    let short = Sparse { size: BASE as i64, parts: fixture::xiso(BASE, "x", 0) };
    let f = sniff_sparse(&short);
    assert!(!f.proven(), "a cut-off image proved {}", f.console);
}

fn sniff_sparse(s: &Sparse) -> Finding {
    wittyplay_gameid::sniff(s, s.size)
}

#[test]
fn newer_lookalikes_prove_nothing() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        // A PSP's install package isn't a PS3 game.
        ("psp pkg", fixture::pkg(2, "UP0000-ULUS00000_00-MADEUPGAME000000")),
        // A Switch file system with no contents.
        ("bare pfs0", fixture::nsp(&["main", "main.npdm"])),
        // HEAD where a Switch card has it, with no card size.
        ("head with no card size", [vec![0; 0x100], b"HEAD".to_vec(), vec![0; 0x400]].concat()),
        // An empty .wbfs.
        ("empty wbfs", [b"WBFS\x00\x00\x00\x00\x09\x15".to_vec(), vec![0; 0x400]].concat()),
    ];
    for (name, data) in cases {
        let f = sniff(&data);
        assert!(!f.proven(), "{name}: proved {}: {}", f.console, f.proof);
    }
    // The PSP's .cso still reads as one, though it starts like Dolphin's .ciso.
    let f = sniff(&fixture::cso(&fixture::psp("A Made Up Game", "ULUS10000")));
    assert_eq!(f.console, "psp", "a PSP cso: {f:?}");
}

#[test]
fn mangled_newer_files_do_not_panic() {
    let mut rng = Rng::new(3);
    let gc = fixture::nintendo_disc("GXXE01", "Made Up", false);
    let seeds = vec![
        fixture::gcz(&gc),
        fixture::dolphin_ciso(&gc),
        fixture::wia(&gc[..0x80], 1, true),
        fixture::wbfs(&gc[..0x100]),
        fixture::dol(false),
        fixture::wad(0x00010001, "WXXE"),
        fixture::wux("AXXE"),
        fixture::wua(),
        fixture::ps3("Made Up", "BLUS30000"),
        fixture::pkg(1, "UP0000-BLUS00000_00-X"),
        fixture::xbe("Made Up", 1),
        flat(&fixture::xiso(0, "Made Up", 1), 0x20000),
        fixture::nsp(&["a.nca", "0100000000010000000000000000000a.tik"]),
        fixture::xci(),
        fixture::nro("Made Up"),
    ];
    for seed in &seeds {
        for i in 0..300 {
            let mut b = seed.clone();
            for j in 0..12 {
                // Mostly in the headers, where the numbers that say where to look are.
                let k = if j % 3 == 0 { rng.below(b.len()) } else { rng.below(b.len().min(0x400)) };
                b[k] = rng.byte();
            }
            if i % 5 == 0 {
                let n = rng.below(b.len());
                b.truncate(n);
            }
            let _ = sniff(&b);
            let s = Sparse { size: 1 << 40, parts: BTreeMap::from([(0, b)]) };
            let _ = sniff_sparse(&s);
        }
    }
}

#[test]
fn ps3_disc_folder_file() {
    let mut b = vec![0u8; 0x400];
    b[..4].copy_from_slice(b".SFB");
    b[0x220..0x229].copy_from_slice(b"BLUS30443");
    let f = sniff(&b);
    assert!(f.console == PS3 && f.kind == Kind::Game && f.serial == "BLUS-30443", "{f:?}");
    // Only a small file is one: anything larger starting so is something else.
    let mut big = vec![0u8; 128 << 10];
    big[..4].copy_from_slice(b".SFB");
    assert_ne!(sniff(&big).console, PS3, "a large file was taken for PS3_DISC.SFB");
}

#[test]
fn nup_package() {
    let mut b = vec![0u8; 0x200];
    b[..4].copy_from_slice(b"NUP\x01");
    let f = sniff(&b);
    assert!(f.console == "switch2" && f.kind == Kind::Game && !f.encrypted, "{f:?}");
}
