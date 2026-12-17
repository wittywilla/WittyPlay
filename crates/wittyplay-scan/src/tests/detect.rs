use std::collections::HashMap;

use wittyplay_gameid::{self as gameid, Finding, Kind, fixture};

use super::*;
use crate::detect::{REVIEW_DUPLICATE, REVIEW_IGNORED, judge_file, proven};
use crate::store;

fn bios_fixture() -> Vec<u8> {
    let mut b = vec![0u8; 4 << 20];
    b[0x2740..0x2746].copy_from_slice(b"RESET\0");
    b
}

fn gc_fixture() -> Vec<u8> {
    let mut b = vec![0u8; 1 << 20];
    b[..6].copy_from_slice(b"GXXE01");
    b[0x1C..0x20].copy_from_slice(&[0xC2, 0x33, 0x9F, 0x3D]);
    b
}

/// The heart of it: what was indexed wrongly before, each with the file it was.
#[test]
fn non_games_are_not_games() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let dmg = [b"koly".to_vec(), vec![0; 64 << 10]].concat();
    // In a folder for a console that uses these extensions, but not games at all.
    put(root, "Sega Genesis/README.md", b"# Notes\n\nMade up text about these games.\n");
    put(root, "Sega Genesis/Real Game.md", &game_bytes("x.md"));
    put(root, "Game Boy/Installer.dmg", &dmg);
    put(root, "Virtual Boy/Program.vb", b"Module Program\n  Sub Main()\n  End Sub\nEnd Module\n");
    // With no console folder at all: only their contents could say, and they say no.
    put(root, "notes.md", b"# Plain text\n");
    put(root, "Setup.dmg", &dmg);
    put(root, "Source.vb", b"Imports System\n");
    put(root, "script.ws", b"WScript.Echo(1)\n");
    // A BIOS, by name and by its bytes, wherever it is.
    put(root, "Super Nintendo/Super Made Up BIOS (V1.0).sfc", &game_bytes("y.sfc"));
    put(root, "Playstation 2 (PS2)/SCPH-39001.bin", &bios_fixture());
    // Update and extra content for a 3DS game, told apart by their title ids.
    let ncch = fixture::ncch(true, false, 1 << 14);
    put(root, "Nintendo 3DS/Game Update.cia", &fixture::cia(&ncch, 0, 0x0004000E));
    put(root, "Nintendo 3DS/Game Extras.cia", &fixture::cia(&ncch, 0, 0x0004008C));
    put(root, "Nintendo 3DS/Game (USA).cia", &fixture::cia(&ncch, 0, 0x00040000));
    // A music CD's sheet, and a data track with no sheet.
    put(root, "Playstation/Album.bin", &vec![0; 4096]);
    put(root, "Playstation/Album.cue", b"FILE \"Album.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n");
    put(root, "Playstation/Lost (Track 02).bin", &vec![0; 4096]);

    let (got, notes) = discovered(root, "auto");
    assert_eq!(got, strs(&["Nintendo 3DS/Game (USA).cia=3ds", "Sega Genesis/Real Game.md=md"]));
    for (rel, kind) in [
        ("Sega Genesis/README.md", Kind::Other.as_str()),
        ("Game Boy/Installer.dmg", REVIEW_NEEDS),
        ("Virtual Boy/Program.vb", Kind::Other.as_str()),
        ("Super Nintendo/Super Made Up BIOS (V1.0).sfc", Kind::Bios.as_str()),
        ("Playstation 2 (PS2)/SCPH-39001.bin", Kind::Bios.as_str()),
        ("Nintendo 3DS/Game Update.cia", Kind::Update.as_str()),
        ("Nintendo 3DS/Game Extras.cia", Kind::Dlc.as_str()),
        ("Playstation/Album.cue", Kind::Audio.as_str()),
        ("Playstation/Lost (Track 02).bin", Kind::Data.as_str()),
    ] {
        match notes.get(rel) {
            Some(n) if n.kind == kind => assert!(!n.reason.is_empty(), "{rel}: no reason given"),
            n => panic!("{rel}: {n:?}, want {kind}"),
        }
    }
    assert!(!notes.contains_key("Playstation/Album.bin"), "a track its sheet names should be part of the sheet, not a file of its own");
}

/// Folders and extensions make a guess, and a file's bytes settle it.
#[test]
fn console_comes_from_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // In the wrong folder: the file wins.
    put(root, "Playstation/Really a PS2 Game.iso", &fixture::ps2("SLUS_543.21"));
    put(root, "Playstation Portable/Really a PS1 Game.iso", &fixture::ps1("SLUS_123.45"));
    put(root, "Playstation 2/Really a PSP Game.cso", &fixture::cso(&fixture::psp("Made Up", "ULUS10000")));
    put(root, "Super Nintendo/Really an N64 Game.bin", &fixture::n64("MADE UP", "NXXE"));
    // In no folder at all: the file says.
    put(root, "Mystery PS2.iso", &fixture::ps2("SLUS_100.00"));
    put(root, "Mystery PSP.iso", &fixture::psp("Made Up Two", "ULUS10001"));
    put(root, "Mystery Raw PS1.bin", &fixture::raw(&fixture::ps1("SLUS_200.00")));
    put(root, "Mystery Dreamcast.iso", &fixture::boot("SEGA SEGAKATANA"));
    put(root, "Mystery Mega Drive.bin", &fixture::mega_drive("MADE UP", "GM 00000000-00"));
    // A console this server can't play gets named, and left for a person.
    put(root, "Mystery Saturn.iso", &fixture::boot("SEGA SEGASATURN"));
    // The GameCube is one it plays, so its disc is a game.
    put(root, "Mystery GameCube.iso", &gc_fixture());
    // A disc with nothing to say, and a folder that's no help.
    put(root, "Plain Disc.iso", &fixture::iso("LINUX", &[]));
    // A folder says one thing, and nothing in the file backs it up.
    put(root, "Playstation 2/Not a Disc.iso", &vec![0; 64 << 10]);
    put(root, "NES/Not a Cartridge.nes", &vec![0; 64 << 10]);
    // A dump with no header isn't nothing, if it could be a cartridge's memory.
    let mut headerless = vec![0u8; 64 << 10];
    headerless[0] = 0x78;
    put(root, "NES/Plain Dump.nes", &headerless);

    let (got, notes) = discovered(root, "auto");
    assert_eq!(
        got,
        strs(&[
            "Mystery Dreamcast.iso=dc",
            "Mystery GameCube.iso=gc",
            "Mystery Mega Drive.bin=md",
            "Mystery PS2.iso=ps2",
            "Mystery PSP.iso=psp",
            "Mystery Raw PS1.bin=ps1",
            "NES/Plain Dump.nes=nes",
            "Playstation 2/Really a PSP Game.cso=psp",
            "Playstation Portable/Really a PS1 Game.iso=ps1",
            "Playstation/Really a PS2 Game.iso=ps2",
            "Super Nintendo/Really an N64 Game.bin=n64",
        ])
    );
    for rel in ["Mystery Saturn.iso", "Plain Disc.iso", "Playstation 2/Not a Disc.iso", "NES/Not a Cartridge.nes"] {
        let n = notes.get(rel).unwrap_or_else(|| panic!("{rel}: no note"));
        assert!(n.kind == REVIEW_NEEDS && !n.reason.is_empty(), "{rel}: {n:?}");
    }
    assert!(notes["Mystery Saturn.iso"].reason.contains("Saturn"), "it should say what it found: {:?}", notes["Mystery Saturn.iso"].reason);
    assert!(!notes["Playstation 2/Not a Disc.iso"].suggest.is_empty(), "the folder's console should be offered as the fix");
}

/// An archive with no console folder used to go to whichever console first claimed any extension in
/// it, however small: a readme.md made it a Mega Drive game.
#[test]
fn archives_are_not_sorted_by_small_files() {
    if !archive_worker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let readme = b"# Read me\n".to_vec();
    put_zip(root, "A PC Game.zip", &[("readme.md", readme.clone()), ("game.exe", [b"MZ".to_vec(), vec![0; 1 << 20]].concat())]);
    put_zip(root, "A Real Game.zip", &[("readme.md", readme), ("game.z64", fixture::n64("MADE UP", "NXXE"))]);
    put_zip(root, "A PS2 Game.zip", &[("game.iso", fixture::ps2("SLUS_543.21"))]);
    put_zip(root, "Super Nintendo/Holds a NES Game.zip", &[("game.nes", fixture::nes())]);
    let (got, notes) = discovered(root, "auto");
    assert_eq!(got, strs(&["A PS2 Game.zip=ps2", "A Real Game.zip=n64", "Super Nintendo/Holds a NES Game.zip=nes"]));
    if let Some(n) = notes.get("A PC Game.zip") {
        assert!(n.kind != REVIEW_NEEDS, "a program with a readme is nothing to look at: {n:?}");
    }
}

#[test]
fn sets_of_cartridges() {
    if !archive_worker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let snes = |rel: &str, names: &[&str]| {
        let files: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (*n, game_bytes(n))).collect();
        put_zip(root, &format!("Super Nintendo/{rel}"), &files);
    };
    snes("Copier BIOS Set.zip", &["Made Up V1 BIOS.smc", "Made Up V2 BIOS [o1].smc"]);
    snes("Cheat Device.zip", &["Game Genie (U).smc"]);
    snes("Public Domain.zip", &["Intro One (PD).smc", "Intro Two (PD).smc", "Demo Three (PD).smc"]);
    snes("Fan Hacks.zip", &["Alpha (Made Up Hack).smc", "Beta (Made Up Hack).smc", "Gamma (Made Up Hack).smc", "Delta (Made Up Hack).smc"]);
    snes(
        "Grab Bag.zip",
        &["One (U).smc", "Two (U).smc", "Three (U).smc", "Four (U).smc", "Five (U).smc", "Six (U).smc", "Seven (U).smc", "Eight (U).smc"],
    );
    snes(
        "Made Up Quest.zip",
        &[
            "Made Up Quest (U) [!].smc",
            "Made Up Quest (U) [b1].smc",
            "Made Up Quest (U) [T+Fre].smc",
            "Made Up Quest (E).smc",
            "Other Name (J).smc",
            "Made Up Quest (Made Up Hack).smc",
        ],
    );
    snes(
        "Made Up Generations.zip",
        &[
            "Made Up Generation A (ST).smc",
            "Made Up Generation B (ST).smc",
            "Made Up Generation C (ST).smc",
            "Made Up Generation D (ST).smc",
            "Made Up Generation E (ST).smc",
            "Made Up Generation F (ST).smc",
            "Made Up Generation G (ST).smc",
            "Made Up Generation H (ST).smc",
        ],
    );
    snes(
        "Legend of Stuff, The.zip",
        &[
            "Legend of Stuff, The (U).smc",
            "Side Story One (J).smc",
            "Side Story Two (J).smc",
            "Side Story Three (J).smc",
            "Side Story Four (J).smc",
            "Side Story Five (J).smc",
            "Side Story Six (J).smc",
            "Side Story Seven (J).smc",
            "Side Story Eight (J).smc",
        ],
    );
    snes("With a BIOS Inside.zip", &["With a BIOS Inside + ST BIOS (ST) [h1].smc"]);
    let (got, notes) = discovered(root, "auto");
    assert_eq!(
        got,
        strs(&[
            "Super Nintendo/Legend of Stuff, The.zip=snes",
            "Super Nintendo/Made Up Generations.zip=snes",
            "Super Nintendo/Made Up Quest.zip=snes",
            "Super Nintendo/With a BIOS Inside.zip=snes"
        ])
    );
    for (rel, kind) in [
        ("Super Nintendo/Copier BIOS Set.zip", Kind::Bios.as_str()),
        ("Super Nintendo/Cheat Device.zip", Kind::Utility.as_str()),
        ("Super Nintendo/Public Domain.zip", REVIEW_NEEDS),
        ("Super Nintendo/Fan Hacks.zip", REVIEW_NEEDS),
        ("Super Nintendo/Grab Bag.zip", REVIEW_NEEDS),
    ] {
        let n = notes.get(rel);
        assert!(n.is_some_and(|n| n.kind == kind), "{rel}: {n:?}, want {kind}");
    }
}

/// A file with no proof goes on the list, with the fix one click away, and that click sticks.
/// Nothing about it is forgotten at the next scan.
#[test]
fn needs_a_look_flow() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lib = ScanLibrary { id: 7, facet: "auto".into(), paths: vec![s(root)] };
    let headerless = s(&put(root, "NES/Odd Dump (USA).nes", &vec![0; 64 << 10]));
    put(root, "NES/Good (USA).nes", &game_bytes("Good.nes"));
    let bios = s(&put(root, "NES/Made Up BIOS.nes", &game_bytes("Bios.nes")));
    let listed =
        || -> HashMap<String, crate::ScanItem> { scan_library(&db, &lib).items.into_iter().map(|it| (it.files[0].clone(), it)).collect() };
    listed();
    let r = store::review_list(&db, lib.id, &lib.paths, "", 100, 0).unwrap();
    assert!(r.counts.get(REVIEW_NEEDS) == Some(&1) && r.counts.get(Kind::Bios.as_str()) == Some(&1), "counts: {:?}", r.counts);
    let needs = r.items.iter().find(|i| i.kind == REVIEW_NEEDS).expect("a line that needs a look");
    assert!(
        needs.path == "NES/Odd Dump (USA).nes"
            && !needs.reason.is_empty()
            && !needs.suggest.is_empty()
            && needs.suggest[0].console == "nes",
        "{needs:?}"
    );
    // One click: it's a NES game.
    store::decide_reviewed(&db, lib.id, needs.id, "add", "nes").unwrap();
    let l = listed();
    let it = l.get(&headerless).expect("listed after the click");
    assert!(it.facets.get("console").map(String::as_str) == Some("nes") && it.title == "Odd Dump", "{it:?}");
    let r = store::review_list(&db, lib.id, &lib.paths, REVIEW_NEEDS, 100, 0).unwrap();
    assert_eq!(r.total, 0, "it should have left the list: {:?}", r.items);
    // And a person can say a game isn't one: ignored, and it stays that way.
    let r = store::review_list(&db, lib.id, &lib.paths, "left", 100, 0).unwrap();
    assert_eq!(r.total, 1, "left out: {r:?}");
    store::decide_reviewed(&db, lib.id, r.items[0].id, "add", "nes").unwrap();
    assert!(listed().contains_key(&bios), "overruled a left-out file, and it isn't listed");
    store::decide(&db, lib.id, &bios, "ignore", "").unwrap();
    assert!(!listed().contains_key(&bios), "ignored, and still listed");
    let r = store::review_list(&db, lib.id, &lib.paths, REVIEW_IGNORED, 100, 0).unwrap();
    assert_eq!(r.total, 1, "ignored list: {r:?}");
}

/// A game on several discs is one game, in whichever of the ways it's kept. The same disc twice
/// isn't listed twice, and its checksums prove it.
#[test]
fn discs_and_duplicates() {
    if !archive_worker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let disc = |serial: &str| fixture::raw(&fixture::ps1(serial));
    let cue = |bin: &str| format!("FILE \"{bin}\" BINARY\n  TRACK 01 MODE2/2352\n").into_bytes();
    put(root, "PS1/Made Up Game Disc 1.bin", &disc("SLUS_100.01"));
    put(root, "PS1/Made Up Game Disc 1.cue", &cue("Made Up Game Disc 1.bin"));
    // The same disc again, in an archive named for a web address, and the other two only there.
    put_zip(
        root,
        "PS1/made-up-game-disc1of3-u-slus-10001-.zip",
        &[("Made Up Game Disc 1.bin", disc("SLUS_100.01")), ("Made Up Game Disc 1.cue", cue("Made Up Game Disc 1.bin"))],
    );
    put_zip(
        root,
        "PS1/made-up-game-disc2of3-u-slus-10002-.zip",
        &[("Made Up Game Disc 2.bin", disc("SLUS_100.02")), ("Made Up Game Disc 2.cue", cue("Made Up Game Disc 2.bin"))],
    );
    put_zip(
        root,
        "PS1/made-up-game-disc3of3-u-slus-10003-.zip",
        &[("Made Up Game Disc 3.bin", disc("SLUS_100.03")), ("Made Up Game Disc 3.cue", cue("Made Up Game Disc 3.bin"))],
    );
    // Discs in folders of their own.
    put(root, "PS1/Other Game/Disc 1/game.bin", &disc("SLUS_200.01"));
    put(root, "PS1/Other Game/Disc 2/game.bin", &disc("SLUS_200.02"));
    // A plain copy under another name, in another folder.
    put(root, "NES/Game (USA).nes", &game_bytes("Game (USA).nes"));
    put(root, "NES/Favourites/Game Copy.nes", &game_bytes("Game (USA).nes"));

    let mut ix = ArchiveIndex::new(None, 0);
    let found = ix.discover(root, "auto").unwrap();
    let by_name: HashMap<String, &crate::sets::Candidate> = found.iter().map(|c| (crate::gopath::file_base(&c.path), c)).collect();
    assert_eq!(found.len(), 3, "got {:?}", names(&found, root));
    let set = by_name["Made Up Game Disc 1.cue"];
    assert!(set.discs.len() == 3 && set.discs[0].disc == 1 && set.discs[2].disc == 3, "discs: {:?}", set.discs);
    assert_eq!(by_name["game.bin"].discs.len(), 2, "discs in folders");
    let dups: Vec<&GameFileNote> = ix.notes.iter().filter(|n| n.kind == REVIEW_DUPLICATE).collect();
    for n in &dups {
        assert!(n.reason.contains("checksums"), "why? {:?}", n.reason);
    }
    assert_eq!(dups.len(), 2, "{} duplicates: {:?}", dups.len(), ix.notes);
    ix.close();
}

#[test]
fn versions_of_one_game_share_a_tile() {
    let _g = region_lock();
    wittyplay_archive::set_region_order("");
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lib = ScanLibrary { id: 3, facet: "nes".into(), paths: vec![s(root)] };
    for name in [
        "Mega Game (Japan).nes",
        "Mega Game (USA).nes",
        "Mega Game (USA) (Rev 1).nes",
        "Mega Game (USA) (Beta).nes",
        "Other Game (USA).nes",
    ] {
        put(root, name, &game_bytes(name));
    }
    // tiles are the games standing on their own; under, the versions under each, by path.
    let scan = || {
        let mut tiles = Vec::new();
        let mut under: HashMap<String, Vec<crate::ScanItem>> = HashMap::new();
        for it in scan_library(&db, &lib).items {
            if it.version_of.is_empty() {
                tiles.push(it);
            } else {
                under.entry(it.version_of.clone()).or_default().push(it);
            }
        }
        (tiles, under)
    };
    let (tiles, under) = scan();
    assert_eq!(tiles.len(), 2, "got {} tiles", tiles.len());
    let head = tiles.iter().find(|t| t.title == "Mega Game").unwrap().clone();
    assert_eq!(head.tagline, "USA, Rev 1", "the best version should head them: {head:?}");
    assert_eq!(under[&head.files[0]].len(), 3, "versions");
    for v in &under[&head.files[0]] {
        assert!(!v.version_label.is_empty(), "a version with nothing to say which: {v:?}");
    }
    // The same version stays at the head, as saves belong to it, even if a better one arrives.
    put(root, "Mega Game (World) (Rev 2).nes", &game_bytes("newer.nes"));
    let (tiles, under) = scan();
    assert!(tiles.len() == 2 && under[&head.files[0]].len() == 4, "the head changed: {} tiles, {under:?}", tiles.len());
    // Someone splits one off: it stays split.
    let japan = s(&root.join("Mega Game (Japan).nes"));
    store::decide(&db, lib.id, &japan, "own", "").unwrap();
    assert_eq!(scan().0.len(), 3, "after a split");
    // What the routes read back.
    let l = store::listed_game(&db, lib.id, &japan).unwrap();
    assert!(l.version_of.is_empty(), "a split came back: {l:?}");
    let vs = store::versions_of(&db, lib.id, &head.files[0]).unwrap();
    assert_eq!(vs.len(), 3, "versions kept: {vs:?}");
}

/// The owner's order of regions decides which version leads a game, once the scan is told the
/// order changed.
#[test]
fn the_owners_region_order_decides_what_comes_first() {
    let _g = region_lock();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            wittyplay_archive::set_region_order("");
        }
    }
    let _reset = Reset;
    wittyplay_archive::set_region_order("");
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lib = ScanLibrary { id: 4, facet: "nes".into(), paths: vec![s(root)] };
    for name in ["Mega Game (Japan).nes", "Mega Game (USA).nes", "Other Game (Japan).nes", "Other Game (USA).nes"] {
        put(root, name, &game_bytes(name));
    }
    let heads = || -> HashMap<String, String> {
        scan_library(&db, &lib).items.into_iter().filter(|it| it.version_of.is_empty()).map(|it| (it.title, it.tagline)).collect()
    };
    let first = heads();
    assert!(first.len() == 2 && first["Mega Game"] == "USA" && first["Other Game"] == "USA", "usual order: {first:?}");
    wittyplay_archive::set_region_order("japan");
    let after = heads();
    assert_eq!(after["Mega Game"], "USA", "a head keeps its place until the order is said to have changed: {after:?}");
    store::regions_changed(&db, lib.id).unwrap();
    let after = heads();
    assert!(after.len() == 2 && after["Mega Game"] == "Japan" && after["Other Game"] == "Japan", "the new order: {after:?}");
}

/// Encrypted 3DS files can't play here. Switch and Wii U games are encrypted as a rule, and play in
/// a standalone emulator with the owner's keys: they're games, not problems.
#[test]
fn files_that_need_the_owners_keys_are_games() {
    let f = Finding { console: "3ds".into(), kind: Kind::Game, encrypted: true, ..Default::default() };
    assert_eq!(proven(&f, "").problem, "encrypted", "an encrypted 3DS file");
    let f = Finding { needs_keys: true, ..f };
    assert_eq!(proven(&f, "").problem, "", "a file that needs the owner's keys");
}

/// A Switch game's file in a Switch 2 folder or library is a Switch 2 game: the file can't say, so
/// the folder does, and it isn't sent to Needs a look as a game for another console.
#[test]
fn switch2_by_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let nsp = fixture::nsp(&["0100000000010000.nca", "0100000000010000.tik"]);
    for rel in ["Switch 2/game.nsp", "Switch/game.nsp"] {
        put(root, rel, &nsp);
    }
    let size = nsp.len() as i64;
    let v = judge_file(&s(&root.join("Switch 2/game.nsp")), "Switch 2/game.nsp", wittyplay_core::AUTO, size);
    assert!(verdict_ok(&v, "switch2"), "in a Switch 2 folder: {v:?}");
    let v = judge_file(&s(&root.join("Switch 2/game.nsp")), "Switch 2/game.nsp", "switch2", size);
    assert!(verdict_ok(&v, "switch2"), "in a Switch 2 library: {v:?}");
    let v = judge_file(&s(&root.join("Switch/game.nsp")), "Switch/game.nsp", wittyplay_core::AUTO, size);
    assert_eq!(v.console, "switch", "in a Switch folder: {v:?}");
    let _ = gameid::SWITCH;
}
