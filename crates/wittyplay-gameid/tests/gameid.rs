// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The checks on the older consoles, discs, 3DS files, sheets and names.

mod common;

use common::{Rng, sniff};
use wittyplay_gameid::fixture::{self, DiscFile};
use wittyplay_gameid::*;

#[test]
fn cartridges_are_proven_by_their_headers() {
    let cases: Vec<(&str, &str, &str, &str, Vec<u8>)> = vec![
        ("nes", "nes", "", "", fixture::nes()),
        ("snes", "snes", "MADE UP QUEST", "", fixture::snes("MADE UP QUEST")),
        ("n64", "n64", "MADE UP RACER", "NXXE", fixture::n64("MADE UP RACER", "NXXE")),
        ("n64 swapped", "n64", "MADE UP RACER", "NXXE", fixture::n64_swapped("MADE UP RACER", "NXXE")),
        ("gb", "gb", "MADE UP", "", fixture::gb("MADE UP")),
        ("gba", "gba", "MADE UP", "AXXE", fixture::gba("MADE UP", "AXXE")),
        ("nds", "nds", "MADE UP", "AYYE", fixture::nds("MADE UP", "AYYE")),
        ("md", "md", "MADE UP FIGHTER", "GM 000-00", fixture::mega_drive("MADE UP FIGHTER", "GM 000-00")),
        ("sms", "sms", "", "", fixture::master_system(false)),
        ("gg", "gg", "", "", fixture::master_system(true)),
    ];
    for (name, console, title, serial, data) in cases {
        let f = sniff(&data);
        assert!(f.console == console && f.kind == Kind::Game, "{name}: got {:?} {:?}, want {console}: {}", f.console, f.kind, f.proof);
        assert!(f.title == title && f.serial == serial, "{name}: got title {:?} serial {:?}, want {title:?} {serial:?}", f.title, f.serial);
        assert!(!f.proof.is_empty(), "{name}: it should say why");
    }
}

#[test]
fn discs_are_told_apart_by_whats_on_them() {
    let (ps1, ps2) = (fixture::ps1("SLUS_123.45"), fixture::ps2("SLUS_543.21"));
    let psp = fixture::psp("A Made Up Game", "ULUS10000");
    let cases: Vec<(&str, &str, &str, Vec<u8>)> = vec![
        ("ps1 iso", "ps1", "SLUS-12345", ps1.clone()),
        ("ps1 raw", "ps1", "SLUS-12345", fixture::raw(&ps1)),
        ("ps2 iso", "ps2", "SLUS-54321", ps2.clone()),
        ("ps2 raw", "ps2", "SLUS-54321", fixture::raw(&ps2)),
        ("psp iso", "psp", "ULUS-10000", psp.clone()),
        ("ps2 cso", "ps2", "SLUS-54321", fixture::cso(&ps2)),
        ("psp cso", "psp", "ULUS-10000", fixture::cso(&psp)),
        ("dreamcast", "dc", "", fixture::boot("SEGA SEGAKATANA")),
        ("saturn", SATURN, "", fixture::boot("SEGA SEGASATURN")),
        ("sega cd", SEGA_CD, "", fixture::boot("SEGADISCSYSTEM")),
    ];
    for (name, console, serial, data) in cases {
        let f = sniff(&data);
        assert_eq!(f.console, console, "{name}: {}", f.proof);
        assert_eq!(f.serial, serial, "{name}");
    }
    assert_eq!(sniff(&fixture::psp("A Made Up Game", "ULUS10000")).title, "A Made Up Game");
    // A plain data disc proves nothing, and says so.
    let f = sniff(&fixture::iso("LINUX", &[]));
    assert!(!f.proven() && !f.proof.is_empty(), "a plain disc: {f:?}");
    // A film disc isn't a game.
    let f = sniff(&fixture::iso("", &[DiscFile::new("VIDEO_TS", b"x")]));
    assert_eq!(f.kind, Kind::Other, "a film disc: {f:?}");
}

#[test]
fn things_that_are_not_games() {
    let cases: Vec<(&str, Vec<u8>, Kind)> = vec![
        ("a readme called .md", b"# Notes\n\nMade up text about a game.\n".to_vec(), Kind::Other),
        ("a Windows program", [b"MZ".to_vec(), vec![0; 4096]].concat(), Kind::Other),
        ("a picture", [b"\x89PNG\r\n\x1a\n".to_vec(), vec![0; 64]].concat(), Kind::Other),
        ("chiptune", [b"NESM\x1a".to_vec(), vec![0; 256]].concat(), Kind::Audio),
    ];
    for (name, data, kind) in cases {
        let f = sniff(&data);
        assert!(f.kind == kind && !f.proven(), "{name}: {f:?}");
    }
    // Random bytes prove nothing at all.
    let mut rng = Rng::new(1);
    let b: Vec<u8> = (0..64 << 10).map(|_| rng.byte()).collect();
    let f = sniff(&b);
    assert!(!f.proven(), "noise proved {}: {}", f.console, f.proof);
    // Nor do zeros, or a very short file.
    let f = sniff(&vec![0; 64 << 10]);
    assert!(!f.proven(), "zeros proved {}: {}", f.console, f.proof);
    assert!(!sniff(b"x").proven(), "one byte proved a console");
}

#[test]
fn a_text_file_says_so_and_an_empty_one_is_other() {
    let f = sniff(b"just words\n");
    assert!(f.text && f.kind == Kind::Other);
    let f = sniff(b"");
    assert_eq!((f.kind, f.proof.as_str()), (Kind::Other, "The file is empty."));
}

#[test]
fn encryption_3ds_is_read_from_the_bytes() {
    const SIZE: usize = 1 << 16;
    let un = fixture::ncch_unflagged(SIZE);
    // (name, data, encrypted, kind, new_only)
    let cases: Vec<(&str, Vec<u8>, bool, Kind, bool)> = vec![
        ("plain program", fixture::ncch(true, false, SIZE), false, Kind::Game, false),
        ("encrypted program", fixture::ncch(false, false, SIZE), true, Kind::Game, false),
        ("decrypted without the flag", un.clone(), false, Kind::Game, false),
        ("decrypted without the flag, in a package", fixture::cia(&un, 0, 0x00040000), false, Kind::Game, false),
        ("plain New 3DS program", fixture::ncch(true, true, SIZE), false, Kind::Game, true),
        ("clear package", fixture::cia(&fixture::ncch(true, false, SIZE), 0, 0x00040000), false, Kind::Game, false),
        // Marked encrypted, but the program is plainly readable: the bytes win.
        ("wrongly flagged package", fixture::cia(&fixture::ncch(true, false, SIZE), 1, 0x00040000), false, Kind::Game, false),
        ("encrypted package", fixture::cia(&fixture::scrambled(SIZE), 1, 0x00040000), true, Kind::Game, false),
        ("scrambled, marked clear", fixture::cia(&fixture::scrambled(SIZE), 0, 0x00040000), true, Kind::Game, false),
        ("encrypted program in a clear package", fixture::cia(&fixture::ncch(false, false, SIZE), 0, 0x00040000), true, Kind::Game, false),
        ("update", fixture::cia(&fixture::ncch(true, false, SIZE), 0, 0x0004000E), false, Kind::Update, false),
        ("extra content", fixture::cia(&fixture::ncch(true, false, SIZE), 0, 0x0004008C), false, Kind::Dlc, false),
        ("system software", fixture::cia(&fixture::ncch(true, false, SIZE), 0, 0x00040010), false, Kind::Utility, false),
    ];
    for (name, data, encrypted, kind, new_only) in cases {
        let f = sniff(&data);
        assert_eq!(f.console, "3ds", "{name}");
        assert!(f.encrypted == encrypted && f.kind == kind && f.new_only == new_only, "{name}: {f:?}");
    }
}

/// Flips some bytes of each seed and cuts some short, as a damaged or hostile file would be. Nothing may panic.
#[test]
fn mangled_files_do_not_panic_or_prove_anything() {
    let mut rng = Rng::new(2);
    let seeds = vec![
        fixture::ps1("SLUS_123.45"),
        fixture::psp("Made Up", "ULUS10000"),
        fixture::cso(&fixture::ps2("SLUS_543.21")),
        fixture::cia(&fixture::ncch(true, false, 1 << 14), 0, 0x00040000),
        fixture::sfo(&[("TITLE", "x")]),
    ];
    for seed in &seeds {
        for i in 0..300 {
            let mut b = seed.clone();
            for _ in 0..12 {
                let k = rng.below(b.len());
                b[k] = rng.byte();
            }
            if i % 5 == 0 {
                let n = rng.below(b.len());
                b.truncate(n);
            }
            let _ = sniff(&b);
        }
    }
}

fn write(dir: &std::path::Path, name: &str, data: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, data).unwrap();
    p
}

#[test]
fn sheets() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write(dir, "Game (Track 1).bin", &fixture::raw(&fixture::ps1("SLUS_123.45")));
    write(dir, "Game (Track 2).bin", &vec![0; 2352]);
    let good = write(
        dir,
        "Game.cue",
        b"FILE \"Game (Track 1).bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\nFILE \"Game (Track 2).bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n",
    );
    let f = sniff_file(&good).unwrap();
    assert!(f.console == "ps1" && f.serial == "SLUS-12345", "{f:?}");
    let music = write(dir, "Album.cue", b"FILE \"Game (Track 2).bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n");
    assert_eq!(sniff_file(&music).unwrap().kind, Kind::Audio, "a music CD");
    let missing = write(dir, "Lost.cue", b"FILE \"Gone.bin\" BINARY\n  TRACK 01 MODE2/2352\n");
    let f = sniff_file(&missing).unwrap();
    assert!(f.kind == Kind::Data && f.proof.contains("Gone.bin"), "a sheet with its file missing: {f:?}");
    // A name can't lead out of the folder, however it's written.
    let escape = write(dir, "Bad.cue", b"FILE \"../outside.bin\" BINARY\n  TRACK 01 MODE2/2352\nFILE \"..\\outside.bin\" BINARY\n");
    let s = read_sheet(&escape).unwrap();
    assert!(s.files.is_empty() && s.data.is_none(), "{s:?}");
    // A different case in the name still finds the file.
    let cased = write(dir, "Cased.cue", b"FILE \"GAME (TRACK 1).BIN\" BINARY\n  TRACK 01 MODE2/2352\n");
    assert_eq!(sniff_file(&cased).unwrap().console, "ps1", "a name in another case");
}

#[test]
fn names() {
    let kinds = [
        ("Super Made Up BIOS (V1.0) [!]", Kind::Bios),
        ("[BIOS] Made Up (USA)", Kind::Bios),
        ("SCPH-39001", Kind::Bios),
        ("Bios Quest (Japan)", Kind::Unknown),                 // a game with the word in its name
        ("Made Up Battle + ST BIOS (ST) [h1]", Kind::Unknown), // a game that comes with one
        ("Game Genie (USA) (Unl)", Kind::Utility),
        ("Pro Action Replay Mk2", Kind::Utility),
        ("Controller Test Cartridge (J) [!]", Kind::Utility),
        ("Super Game Boy (JU) (V1.1) [!]", Kind::Utility),
        ("Made Up (USA) (Update 1.02)", Kind::Update),
        ("Made Up [Update]", Kind::Update),
        ("Made Up (USA) (DLC)", Kind::Dlc),
        ("Made Up: The Update (USA)", Kind::Unknown), // only tags say so
        ("Made Up (USA) (Rev 1)", Kind::Unknown),
        ("Made Up - Data Pack 2 (J)", Kind::Dlc),
        ("X-Terminator 2 Made Up (J) [!]", Kind::Utility),
    ];
    for (name, kind) in kinds {
        assert_eq!(classify_name(name).0, kind, "{name:?}");
    }
    let discs = [
        ("Mega Game (Disc 2 of 3)", 2, 3, "Mega Game"),
        ("Mega Game Disc 1", 1, 0, "Mega Game"),
        ("mega-game-disc1of3-u-scus-94163-", 1, 3, "mega-game u-scus-94163-"),
        ("Mega Game [CD2]", 2, 0, "Mega Game"),
        ("Mega Game", 0, 0, "Mega Game"),
        ("Sega CD Classics", 0, 0, "Sega CD Classics"),
    ];
    for (input, disc, total, rest) in discs {
        assert_eq!(disc_in(input), (disc, total, rest.to_string()), "disc_in({input:?})");
    }
    assert_eq!(serial_in("mega-game-disc1of3-u-scus-94163-"), "SCUS-94163");
    assert_eq!(unslug("mega-game-u-scus-94163-"), "mega game");
    let qualities = [
        ("Game (U) [!].smc", Quality::Clean),
        ("Game (U).smc", Quality::Clean),
        ("Game (Beta).smc", Quality::Prerelease),
        ("Game (U) [b1].smc", Quality::Altered),
        ("Game (U) [T+Fre1.00_Someone].smc", Quality::Translated),
        ("Game (SMW1 Hack).smc", Quality::Hack),
        ("Intro by Someone (PD).smc", Quality::PublicDomain),
    ];
    for (input, want) in qualities {
        assert_eq!(quality_of(input), want, "{input:?}");
    }
}

#[test]
fn track_numbers_and_slugs() {
    assert_eq!(track_number("Game (Track 2)"), 2);
    assert_eq!(track_number("Game (Track 02)"), 2);
    assert_eq!(track_number("Game"), 0);
    assert_eq!(track_number("Game (Track 123)"), 0);
    assert!(is_slug("mega-game-u-scus-94163-"));
    assert!(!is_slug("Mega Game-1-2"));
}

/// A WonderSwan program of one 64 KB bank, as homebrew and test programs are built, is a cartridge when it ends
/// with the start-up jump; the same size without the jump isn't.
#[test]
fn check_for_takes_a_one_bank_wonderswan_program() {
    let mut rom = vec![0u8; 64 << 10];
    let n = rom.len();
    rom[n - 16] = 0xEA;
    let (fits, why) = check_for("ws", &rom, n as i64);
    assert!(fits, "a 64 KB program ending in the jump was refused: {why}");
    rom[n - 16] = 0;
    assert!(!check_for("ws", &rom, n as i64).0, "64 KB without the start-up jump was taken for a cartridge");
    assert!(!check_for("ws", &&rom[..32 << 10], 32 << 10).0, "half a bank was taken for a cartridge");
}

#[test]
fn check_for_the_headerless_consoles() {
    let rom = [1u8, 2, 3, 4].repeat(8 << 10);
    assert!(check_for("nes", &rom, rom.len() as i64).0);
    let same = vec![7u8; 32 << 10];
    assert!(!check_for("nes", &same, same.len() as i64).0);
    assert!(check_for("a2600", &rom, 4 << 10).0);
    assert!(!check_for("a2600", &rom, 5000).0);
    assert!(check_for("pce", &rom, 8192 + 512).0);
    assert!(check_for("vb", &rom, 1 << 20).0 && !check_for("vb", &rom, 3 << 20).0);
    assert_eq!(check_for("somethingelse", &rom, 1), (true, String::new()));
}

/// A PSP program built with the open kit carries the kit's stand-in DISC_ID, which is a real game's. On a
/// memory-stick program it's left out, so the program keeps its own title and isn't looked up as that game; a
/// disc with the same ID, and a memory-stick program with one of its own, keep theirs.
#[test]
fn a_psp_kit_program_isnt_the_game_its_stand_in_id_names() {
    const KIT: &str = "UCJS10041";
    let f = sniff(&fixture::pbp("A Made Up Homebrew", KIT, "MG"));
    assert!(f.console == "psp" && f.title == "A Made Up Homebrew" && f.serial.is_empty(), "homebrew with the kit's ID: {f:?}");
    let f = sniff(&fixture::pbp("A Made Up Homebrew", "HOME12345", "MG"));
    assert_eq!(f.serial, "HOME-12345", "a memory-stick program with an ID of its own");
    let f = sniff(&fixture::psp("The Real Game", KIT));
    assert_eq!(f.serial, "UCJS-10041", "a disc with that ID");
    assert_eq!(f.serial, PSP_KIT_SERIAL);
}

/// What a scan reads from a games library: the numbers in these say where to look next, so what matters is that
/// looking ends soon and doesn't panic. Each seed is run as it is and with fixed mutations.
#[test]
fn sniff_survives_the_fuzz_seeds_and_their_mutations() {
    let mut seeds: Vec<Vec<u8>> = vec![
        fixture::ps1("SLUS_123.45"),
        fixture::psp("Made Up", "ULUS10000"),
        fixture::cso(&fixture::ps2("SLUS_543.21")),
        fixture::cia(&fixture::ncch(true, false, 1 << 14), 0, 0x00040000),
        fixture::sfo(&[("TITLE", "x")]),
        b"CISO".to_vec(),
        b"NCSD".to_vec(),
        fixture::gcz(&fixture::nintendo_disc("GXXE01", "x", false)),
        fixture::wia(&[], 2, true),
        fixture::wux("AXXE"),
        fixture::xbe("x", 1),
        fixture::nsp(&["a.nca"]),
        fixture::nro("x"),
        fixture::pkg(1, "UP0000-BLUS00000_00-X"),
    ];
    for s in &mut seeds {
        s.truncate(1 << 16);
    }
    let mut rng = Rng::new(7);
    let start = std::time::Instant::now();
    for seed in &seeds {
        for i in 0..40 {
            let mut b = seed.clone();
            if i > 0 {
                for _ in 0..8 {
                    let k = rng.below(b.len().min(0x400));
                    b[k] = rng.byte();
                }
            }
            sniff_run(&b);
        }
    }
    assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
}

fn sniff_run(b: &[u8]) {
    let _ = sniff_bytes(b);
    let _ = sniff_head(b, b.len() as i64);
    let _ = wittyplay_gameid::sniff(&b, 1 << 45); // a file can say it's far larger than it is
    for console in ["nes", "snes", "gb", "gba", "n64", "genesis", "ds"] {
        let _ = check_for(console, &b, b.len() as i64);
    }
}

/// What a sheet names has to stay in its folder, whatever it says.
#[test]
fn what_a_sheet_names_stays_in_its_folder() {
    let seeds: Vec<(&str, String)> = vec![
        (".cue", "FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        (".cue", "FILE \"../../etc/passwd\" BINARY".into()),
        (".gdi", "1\n1 0 4 2352 ../x.bin 0\n".into()),
        (".m3u", "../a.chd\n/etc/passwd\n..\\b.cue\n".into()),
        (".toc", "DATAFILE \"a.bin\"".into()),
        (".ccd", "[CloneCD]\n".into()),
        (".cue", "FILE \"a/../../b.bin\" BINARY\nFILE \"./c.bin\" BINARY\nFILE \"\\\\x\\..\\..\\y.bin\" BINARY\n".into()),
        (".m3u", "../\n..\n.\n\n/\n".into()),
    ];
    let root = std::path::PathBuf::from("/lib/games");
    let root_text = root.to_string_lossy().to_string();
    let mut rng = Rng::new(9);
    let start = std::time::Instant::now();
    for (ext, text) in &seeds {
        for i in 0..60 {
            let mut input = text.clone().into_bytes();
            if i > 0 && !input.is_empty() {
                for _ in 0..4 {
                    let k = rng.below(input.len());
                    input[k] = b"./\\\" \n-a"[rng.below(8)];
                }
            }
            let s = parse_sheet(ext, &format!("game{ext}"), &input[..], &root, &|_| true).unwrap();
            for p in &s.files {
                let p = p.to_string_lossy();
                assert!(p == root_text || p.starts_with(&format!("{root_text}{}", std::path::MAIN_SEPARATOR)), "{text:?} leads to {p}");
            }
        }
    }
    assert!(start.elapsed().as_secs() < 30);
}
