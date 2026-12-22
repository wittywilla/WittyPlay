use std::time::Duration;

use wittyplay_gameid::fixture;

use super::*;
use crate::store;

/// What a scan learns of a file is kept for its details page and the sources: checksums (with a
/// copier's header and without), its serial, and what it calls itself.
#[test]
fn checksums_and_headers_are_kept() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rom = game_bytes("Alpha.sfc");
    let headed = [vec![0; 512], rom.clone()].concat();
    put(root, "SNES/Alpha (USA).smc", &headed);
    let disc = fixture::raw(&fixture::ps1("SLUS_123.45"));
    put(root, "PS1/Beta.bin", &disc);
    put(root, "PS1/Beta.cue", b"FILE \"BETA.BIN\" BINARY\n  TRACK 01 MODE2/2352\n");
    let (got, _) = scan_library(&db, 1, "auto", root);
    assert_eq!(names(&got), strs(&["PS1/Beta.cue=ps1", "SNES/Alpha (USA).smc=snes"]));
    assert_eq!(got[0].claim.parts, strs(&["PS1/Beta.bin"]), "the file's real name");
    let v = store::verdict(&db, 1, "SNES/Alpha (USA).smc").unwrap();
    assert_eq!(v.crcs, [crc32fast::hash(&headed), crc32fast::hash(&rom)]);
    let v = store::verdict(&db, 1, "PS1/Beta.cue").unwrap();
    assert_eq!((v.crcs.as_slice(), v.payload), (&[crc32fast::hash(&disc)][..], disc.len() as i64));
    assert!(v.serial.contains("123"), "{v:?}");
}

/// With no time left, files go by their names and folders, and the next scan looks at them again.
#[test]
fn out_of_time_goes_by_name_until_the_next_scan() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "NES/Real (USA).nes", &game_bytes("Real.nes"));
    put(root, "NES/Not One.nes", &vec![0; 64 << 10]);
    put(root, "NES/Packed.zip", b"not an archive");
    let files = walk(root).remove(0).1;
    let mut hurried = Scan::new(Some(db.clone()), library(1, "auto"));
    let late = OnDisk { left: Duration::ZERO, ..OnDisk::new(root) };
    let claims = hurried.folder(&late, "NES", &files).unwrap();
    assert!(claims.iter().all(|c| c.as_ref().is_some_and(|c| c.console == "nes")), "{claims:?}");
    hurried.finish(true).unwrap();
    if !archive_worker() {
        return;
    }
    assert_eq!(names(&scan_library(&db, 1, "auto", root).0), strs(&["NES/Real (USA).nes=nes"]));
}

/// A folder too big for one call: what a sheet names is found though it comes in another, and
/// nothing of the folder is forgotten.
#[test]
fn a_big_folder_comes_in_pieces() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "PS1/A.cue", b"FILE \"Z.bin\" BINARY\n  TRACK 01 MODE2/2352\n");
    put(root, "PS1/Z.bin", &fixture::raw(&fixture::ps1("SLUS_123.45")));
    for i in 0..crate::MOST_FILES {
        put(root, &format!("PS1/note {i:04}.txt"), b"x");
    }
    let files = walk(root).remove(0).1;
    let mut scan = Scan::new(Some(db.clone()), library(1, "auto"));
    let mut got = Vec::new();
    for part in files.chunks(crate::MOST_FILES) {
        got.extend(scan.folder(&OnDisk::new(root), "PS1", part).unwrap().into_iter().flatten());
    }
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].parts, strs(&["PS1/Z.bin"]));
    assert_eq!(scan.finish(true).unwrap(), 1);
    // A folder that goes is forgotten, once a whole scan has gone without it.
    std::fs::remove_dir_all(root.join("PS1")).unwrap();
    put(root, "PS2/Other.bin", &fixture::raw(&fixture::ps1("SLUS_123.46")));
    let mut stopped = Scan::new(Some(db.clone()), library(1, "auto"));
    feed(&mut stopped, root);
    assert_eq!(stopped.finish(false).unwrap(), 2, "a stopped scan forgot a folder it didn't get to");
    assert_eq!(scan_library(&db, 1, "auto", root).1, 1);
    assert!(store::listed_game(&db, 1, "PS1/A.cue").is_err());
}

/// A library kept in a console's own folder goes by that folder's name.
#[test]
fn the_librarys_own_folder_names_a_console() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Game.bin", &vec![0; 4096]);
    let at = |home: &str| {
        let lib = ScanLibrary { id: 1, console: String::new(), home: home.into() };
        names(&feed(&mut Scan::new(None, lib), dir.path()))
    };
    assert_eq!(at("a2600"), strs(&["Game.bin=a2600"]));
    assert!(at("Games").is_empty());
}
