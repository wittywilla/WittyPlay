use std::path::Path;

use wittyplay_gameid::fixture;

use super::*;
use crate::index::dump_game;
use crate::names::parse_game_name;

#[test]
fn discover_games_one_console() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["Hello.sfc", "sub/World.smc", "notes.txt", "other.gba", "bios/skip.sfc", ".hidden/skip.sfc"]);
    let got = discover_games(root, "snes");
    assert_eq!(names(&got, root), strs(&["Hello.sfc=snes", "sub/World.smc=snes"]));
}

#[test]
fn discover_games_auto() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["a.sfc", "b.gba", "mystery.bin", "readme.txt"]);
    put(root, "Sega Genesis/c.bin", &fixture::mega_drive("MADE UP", "GM 00000000-00"));
    put(root, "Atari 2600/d.bin", &vec![0; 4096]);
    let got = discover_games(root, "auto");
    assert_eq!(names(&got, root), strs(&["Atari 2600/d.bin=a2600", "Sega Genesis/c.bin=md", "a.sfc=snes", "b.gba=gba"]));
}

#[test]
fn discover_games_multi_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["Game/Game (Track 2).bin", "Set/Disc 1.cue", "Set/Disc 2.cue"]);
    let raw = fixture::raw(&fixture::ps1("SLUS_123.45"));
    put(root, "Game/Game (Track 1).bin", &raw);
    put(root, "Solo.bin", &raw);
    put(root, "Set/Disc 1.bin", &fixture::raw(&fixture::ps1("SLUS_123.46")));
    put(root, "Set/Disc 2.bin", &fixture::raw(&fixture::ps1("SLUS_123.47")));
    put(root, "Game/Game.cue", b"FILE \"Game (Track 1).bin\" BINARY\n  TRACK 01 MODE2/2352\nFILE \"Game (Track 2).bin\" BINARY\n");
    put(root, "Set/Disc 1.cue", b"FILE \"Disc 1.bin\" BINARY\n  TRACK 01 MODE2/2352\n");
    put(root, "Set/Disc 2.cue", b"FILE \"Disc 2.bin\" BINARY\n  TRACK 01 MODE2/2352\n");
    put(root, "Set/Game.m3u", b"# discs\nDisc 1.cue\nDisc 2.cue\n../../outside.bin\n");
    let got = discover_games(root, "ps1");
    // Solo.bin is the same game as Game.cue: its checksum says so, so it isn't listed twice.
    assert_eq!(names(&got, root), strs(&["Game/Game.cue=ps1", "Set/Game.m3u=ps1"]));
}

#[test]
fn discover_games_zip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    if !archive_worker() {
        return;
    }
    put_zip(root, "good.zip", &[("game.nes", game_bytes("game.nes"))]);
    put_zip(root, "other.zip", &[("photo.jpg", game_bytes("photo.jpg"))]);
    let got = discover_games(root, "nes");
    assert_eq!(names(&got, root), strs(&["good.zip=nes"]));
    let got = discover_games(root, "auto");
    assert_eq!(names(&got, root), strs(&["good.zip=nes"]), "auto");
}

#[test]
fn parse_game_name_cases() {
    for (input, title, note) in [
        ("Mega Game (USA) (Rev 1) [!]", "Mega Game", "USA, Rev 1"),
        ("Mega Game, The (Europe)", "The Mega Game", "Europe"),
        ("Legend of Stuff, The - Part Two (Japan)", "The Legend of Stuff - Part Two", "Japan"),
        ("plain_name", "plain name", ""),
        ("(USA)", "(USA)", "USA"),
    ] {
        assert_eq!(parse_game_name(input), (title.to_string(), note.to_string()), "{input}");
    }
}

#[test]
fn skipped_game_files_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    if !archive_worker() {
        return;
    }
    for name in ["Playable.sfc", "Packed one.7z", "Packed two.7z", "notes.txt"] {
        put(root, &format!("Super Nintendo (SNES)/{name}"), b"x");
    }
    // Not really archives, whatever they're called: counted by that, not by extension.
    let got = skipped_game_files(root, "auto");
    assert!(got.get("damaged") == Some(&2) && got.len() == 1, "want only two damaged archives reported, got {got:?}");
}

/// A PS3 disc or a Wii U game kept as a folder is found by the one file each dump has, and the
/// folder of games around them isn't mistaken for one.
#[test]
fn dump_game_finds_the_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(
        root,
        &[
            "PS3/Some Game/PS3_DISC.SFB",
            "PS3/Some Game/PS3_GAME/USRDIR/EBOOT.BIN",
            "PS3/Some Game/PS3_GAME/USRDIR/data.bin",
            "Wii U/Other/code/game.rpx",
            "Wii U/Other/code/lib.rpl",
            "Wii U/Other/content/00000001.app",
            "Wii U/Other/meta/meta.xml",
            "Wii U/NotADump/code/game.rpx",
            "PS3/Loose/PS3_DISC.SFB",
        ],
    );
    for (d, want) in [
        ("PS3/Some Game", "PS3/Some Game/PS3_DISC.SFB"),
        ("Wii U/Other", "Wii U/Other/code/game.rpx"),
        ("Wii U/NotADump", ""), // no meta folder: not a dump's root
        ("PS3/Loose", ""),      // no PS3_GAME beside it
        ("PS3", ""),
        ("PS3/Some Game/PS3_GAME", ""),
    ] {
        let got = dump_game(&s(&root.join(d)));
        let want = if want.is_empty() { String::new() } else { crate::gopath::clean(&s(&root.join(want))) };
        assert_eq!(got, want, "{d}");
    }
    let _ = Path::new("");
}

/// Someone who can put files in a library, aiming at the scan: a sheet that leads out of its
/// folder, or at a pipe or a device, must neither hang it nor read what's out there.
#[cfg(unix)]
#[test]
fn hostile_game_files_dont_hang_a_scan() {
    use std::os::unix::fs::symlink;
    use std::sync::mpsc;
    use std::time::Duration;

    use crate::detect::judge_file;
    use crate::sets::{crc_of_file, main_file_of, size_of};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lib = root.join("games");
    std::fs::create_dir_all(&lib).unwrap();
    let secret = root.join("secret.bin");
    std::fs::write(&secret, b"not for the scan").unwrap();
    for name in ["pipe.bin", "pipe.nes"] {
        let ok = std::process::Command::new("mkfifo").arg(lib.join(name)).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            eprintln!("skipped: no pipes here");
            return;
        }
    }
    symlink("/dev/zero", lib.join("zero.bin")).unwrap();
    symlink("/dev/zero", lib.join("zero.nes")).unwrap();
    let sec = s(&secret);
    let sheets: Vec<(&str, String)> = vec![
        ("out.cue", "FILE \"../secret.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("back.cue", "FILE \"..\\secret.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("abs.cue", format!("FILE \"{sec}\" BINARY\n  TRACK 01 MODE1/2352\n")),
        ("pipe.cue", "FILE \"pipe.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("zero.cue", "FILE \"zero.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("device.cue", "FILE \"/dev/zero\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("self.cue", "FILE \"self.cue\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("list.m3u", "../secret.bin\n/dev/zero\npipe.bin\nlist.m3u\n".into()),
        ("out.gdi", "1\n1 0 4 2352 \"../secret.bin\" 0\n".into()),
        ("long.cue", "REM x\n".repeat(200000)),
    ];
    let mut paths: Vec<String> = Vec::new();
    for (name, body) in &sheets {
        paths.push(s(&put(&lib, name, body.as_bytes())));
    }
    paths.push(s(&lib.join("pipe.nes")));
    paths.push(s(&lib.join("zero.nes")));
    for p in paths {
        let name = crate::gopath::file_base(&p);
        let (tx, rx) = mpsc::channel();
        let (p2, name2) = (p.clone(), name.clone());
        std::thread::spawn(move || {
            let main = main_file_of(&p2);
            let mut errs = Vec::new();
            if name2 != "self.cue" && main.ends_with("secret.bin") {
                errs.push(format!("{name2} led the scan to a file outside its folder"));
            }
            let regular = std::fs::metadata(&main).map(|m| m.is_file()).unwrap_or(false);
            if !regular && main != p2 {
                errs.push(format!("{name2} named {main}, which isn't a file"));
            }
            let _ = crc_of_file(&main);
            let _ = size_of(&main);
            let _ = judge_file(&p2, &name2, "", 1 << 20);
            let _ = tx.send(errs);
        });
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(errs) => assert!(errs.is_empty(), "{errs:?}"),
            Err(_) => panic!("{name} hung the scan"),
        }
    }
}
