use wittyplay_gameid::fixture;

use super::*;
use crate::names::parse_game_name;

#[test]
fn discover_games_one_console() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["Hello.sfc", "sub/World.smc", "notes.txt", "other.gba", "bios/skip.sfc", ".hidden/skip.sfc"]);
    let got = discover_games(root, "snes");
    assert_eq!(names(&got), strs(&["Hello.sfc=snes", "sub/World.smc=snes"]));
}

#[test]
fn discover_games_auto() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["a.sfc", "b.gba", "mystery.bin", "readme.txt"]);
    put(root, "Sega Genesis/c.bin", &fixture::mega_drive("MADE UP", "GM 00000000-00"));
    put(root, "Atari 2600/d.bin", &vec![0; 4096]);
    let got = discover_games(root, "auto");
    assert_eq!(names(&got), strs(&["Atari 2600/d.bin=a2600", "Sega Genesis/c.bin=md", "a.sfc=snes", "b.gba=gba"]));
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
    assert_eq!(names(&got), strs(&["Set/Game.m3u=ps1", "Solo.bin=ps1"]));
    let set = got.iter().find(|g| g.path == "Set/Game.m3u").unwrap();
    assert_eq!(set.claim.parts, strs(&["Set/Disc 1.cue", "Set/Disc 1.bin", "Set/Disc 2.cue", "Set/Disc 2.bin"]));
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
    assert_eq!(names(&got), strs(&["good.zip=nes"]));
    let got = discover_games(root, "auto");
    assert_eq!(names(&got), strs(&["good.zip=nes"]), "auto");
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

/// A disc or a program kept as a folder is one game, named by its folder: the one file each dump
/// has. Nothing in its other folders is taken for a game.
#[test]
fn a_game_kept_as_a_folder_is_one_game() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sfb = [b".SFB\0\x01\0\0".to_vec(), vec![0; 1528]].concat();
    put(root, "PS3/Made Up Game (USA)/PS3_DISC.SFB", &sfb);
    put(root, "PS3/Made Up Game (USA)/PS3_GAME/USRDIR/data.bin", &fixture::raw(&fixture::ps1("SLUS_123.45")));
    put(root, "Wii U/Other Game/code/program.rpx", &fixture::rpx());
    put(root, "Wii U/Other Game/content/00000001.app", b"x");
    put(root, "Wii U/Other Game/meta/meta.xml", b"x");
    let got = discover_games(root, "auto");
    assert_eq!(names(&got), strs(&["PS3/Made Up Game (USA)/PS3_DISC.SFB=ps3", "Wii U/Other Game/code/program.rpx=wiiu"]));
    assert_eq!(got.iter().map(|g| g.claim.title.as_str()).collect::<Vec<_>>(), ["Made Up Game", "Other Game"]);
}

/// Someone who can put files in a library, aiming at the scan: a sheet that leads out of its
/// folder reads nothing there, and one that names itself or goes on for ever ends.
#[test]
fn hostile_sheets_read_nothing_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "secret.bin", &fixture::raw(&fixture::ps1("SLUS_123.45")));
    let secret = root.join("secret.bin");
    for (name, body) in [
        ("out.cue", "FILE \"../secret.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("back.cue", "FILE \"..\\secret.bin\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("abs.cue", format!("FILE \"{}\" BINARY\n  TRACK 01 MODE1/2352\n", secret.display())),
        ("self.cue", "FILE \"self.cue\" BINARY\n  TRACK 01 MODE1/2352\n".into()),
        ("list.m3u", "../secret.bin\n/dev/zero\nlist.m3u\n".into()),
        ("out.gdi", "1\n1 0 4 2352 \"../secret.bin\" 0\n".into()),
        ("long.cue", "REM x\n".repeat(200_000)),
    ] {
        put(root, &format!("games/{name}"), body.as_bytes());
    }
    let got = discover_games(root, "ps1");
    assert_eq!(names(&got), strs(&["secret.bin=ps1"]));
}
