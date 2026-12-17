use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::params;
use wittyplay_gameid::fixture;

use super::*;
use crate::names::{game_base_name, parse_game_name};

fn copy_archive(name: &str, to: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../wittyplay-archive/testdata").join(name);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(from, to).unwrap();
}

/// An archive holding a disc that's really a disc.
fn disc_zip(root: &Path, rel: &str) {
    put_zip(
        root,
        rel,
        &[
            ("Game.bin", fixture::raw(&fixture::ps1("SLUS_123.45"))),
            ("Game.cue", b"FILE \"Game.bin\" BINARY\n  TRACK 01 MODE2/2352\n".to_vec()),
        ],
    );
}

#[test]
fn discover_games_in_every_kind_of_archive() {
    if !archive_worker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy_archive("cart.tar.bz2", &root.join("Super Nintendo (SNES)/A Game (USA).tar.bz2"));
    copy_archive("cart.rar", &root.join("SNES/B Game (Europe).rar"));
    disc_zip(root, "Playstation (PSX)/C Game.zip");
    copy_archive("disc-solid.7z", &root.join("Playstation (PSX)/Not Really.7z"));
    copy_archive("cart.7z", &root.join("Unsorted/D Game.7z")); // sorted by what's inside
    copy_archive("disc-solid.7z", &root.join("Unsorted/E Game.7z"));
    copy_archive("locked-names.7z", &root.join("SNES/F Locked.7z"));
    copy_archive("split.part1.rar", &root.join("SNES/G Split.part1.rar"));
    copy_archive("split.part2.rar", &root.join("SNES/G Split.part2.rar"));
    copy_archive("split.part3.rar", &root.join("SNES/G Split.part3.rar"));
    copy_archive("split7.7z.001", &root.join("SNES/H Split.7z.001"));
    copy_archive("split7.7z.002", &root.join("SNES/H Split.7z.002"));
    copy_archive("split7.7z.003", &root.join("SNES/H Split.7z.003"));
    write_files(root, &["SNES/backup.001"]); // not an archive, whatever folder it's in
    let got = discover_games(root, "auto");
    assert_eq!(
        names(&got, root),
        strs(&[
            "Playstation (PSX)/C Game.zip=ps1",
            "SNES/B Game (Europe).rar=snes",
            "SNES/G Split.part1.rar=snes",
            "SNES/H Split.7z.001=snes",
            "Super Nintendo (SNES)/A Game (USA).tar.bz2=snes",
            "Unsorted/D Game.7z=snes",
        ])
    );
    let skipped = skipped_game_files(root, "auto");
    // E Game holds only a .cue and .bin, which say nothing without a folder to go by, and the same
    // disc beside the PlayStation games doesn't have what a PlayStation disc has.
    assert!(skipped.get("encrypted") == Some(&1) && skipped.get(".7z") == Some(&2) && skipped.len() == 2, "skipped: {skipped:?}");

    // A library of one console: anything in it holding a game for that console.
    let got = discover_games(&root.join("Playstation (PSX)"), "ps1");
    assert_eq!(got.len(), 1, "one console: {:?}", names(&got, root));
    // In a library set to a console, a game for another one wants a look. It isn't quietly left
    // out, and it isn't quietly listed.
    let mut ix = ArchiveIndex::new(None, 0);
    let got = ix.discover(&root.join("Playstation (PSX)"), "snes").unwrap();
    assert!(got.is_empty(), "a disc isn't a Super Nintendo game");
    assert!(!ix.notes.is_empty(), "nothing was said about it");
    ix.close();
}

#[test]
fn archive_titles_keep_their_tags() {
    // Needs no worker: names only.
    for (input, want) in [
        ("Mega Game, The (USA) (Rev 1) [!].7z", "Mega Game, The (USA) (Rev 1) [!]"),
        ("Game (USA).tar.gz", "Game (USA)"),
        ("Game (USA).sfc.7z", "Game (USA)"),
        ("Game (Japan).part1.rar", "Game (Japan)"),
        ("Game (Japan).7z.001", "Game (Japan)"),
        ("Game (Japan).sfc.xz", "Game (Japan)"),
        ("Game.sfc.gz", "Game"),
        ("Game.sfc", "Game"),
        ("Dr. Game.zip", "Dr. Game"),
    ] {
        assert_eq!(game_base_name(input), want, "{input}");
    }
    let (title, note) = parse_game_name(&game_base_name("Mega Game, The (USA) (Rev 1) [!].7z"));
    assert!(title == "The Mega Game" && note == "USA, Rev 1", "{title:?}, {note:?}");
}

/// Scanning an unchanged archive doesn't open it.
#[test]
fn scan_remembers_what_archives_hold() {
    if !archive_worker() {
        return;
    }
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    const LIB: i64 = 5;
    let game = root.join("Game (USA).7z");
    copy_archive("cart.7z", &game);
    let gone = root.join("Gone.rar");
    copy_archive("cart.rar", &gone);
    std::fs::write(root.join("Rubbish.7z"), b"not an archive").unwrap();
    // How many games were found, and whether anything had to be read to find them: a lister only
    // exists once something did.
    let scan = || {
        let mut ix = ArchiveIndex::new(Some(db.clone()), LIB);
        let c = ix.discover(root, "snes").unwrap();
        ix.save(true);
        let read = ix.has_read();
        ix.close();
        (c.len(), read)
    };
    assert_eq!(scan(), (2, true), "first scan");
    // The scan's progress hears about each archive it really opens, and only those.
    let mut ix = ArchiveIndex::new(Some(db.clone()), LIB);
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let t2 = told.clone();
    ix.reading = Some(Arc::new(move |p: &str| t2.lock().unwrap().push(crate::gopath::file_base(p))));
    let fresh = root.join("Fresh.7z");
    copy_archive("cart.7z", &fresh);
    ix.discover(root, "snes").unwrap();
    ix.close();
    assert_eq!(*told.lock().unwrap(), vec!["Fresh.7z".to_string()]);
    std::fs::remove_file(&fresh).unwrap();
    assert_eq!(scan(), (2, false), "second scan");
    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&game).unwrap().set_modified(future).unwrap();
    assert_eq!(scan(), (2, true), "a changed file wasn't read");
    std::fs::remove_file(&gone).unwrap();
    assert_eq!(scan(), (1, false), "after removing one");
    let rows: i64 = db.lock().query_row("SELECT COUNT(*) FROM game_files WHERE library = ?", params![LIB], |r| r.get(0)).unwrap();
    assert_eq!(rows, 2, "Game (USA).7z, and that Rubbish.7z is rubbish");
}
