// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The person's games folders, as the library WittyHost gives the module.
//!
//! This is the one place the app works around WittyHost, which keeps made-up libraries and has no
//! library that is a folder on disk (see docs/port/wittyplay-app.md, "Asks of the SDK"). Until it has,
//! the games of the chosen folders are read here and handed to the host as items whose files hold
//! these bytes, which `readItemFile` then serves. The reading is held to a limit, so a folder of disc
//! images can't fill the memory of a weak computer, and what is left out is told to the person.
//! When WittyHost has a folder library, `scan` and `apply` are all that goes.

use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use witty_host::Options;

/// The library's id in the host, as a number: the module reads ids as numbers.
pub const LIBRARY: &str = "201";

/// What the kind of an item is, as the module names a game.
pub const GAME_KIND: &str = "game";

/// The biggest file read into the host, in bytes.
pub const MOST_FILE: u64 = 64 << 20;

/// The most bytes read into the host in all.
pub const MOST_ALL: u64 = 256 << 20;

/// How deep in a folder games are looked for.
pub const DEPTH: usize = 6;

/// A game read from a folder.
#[derive(Debug, Clone)]
pub struct Game {
    /// The item's id: a number that is the same for the same file every run.
    pub id: String,
    /// What it is called: the file's name without its extension.
    pub title: String,
    /// The file's name, which is its path inside the item.
    pub name: String,
    /// Where it is.
    pub path: PathBuf,
    /// What is in it.
    pub bytes: Vec<u8>,
}

/// A file that was found and not read, and why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Skipped {
    /// Its whole path.
    pub path: String,
    /// Why, in words for the person.
    pub why: String,
}

/// What a look through the folders found.
#[derive(Debug, Default)]
pub struct Scan {
    /// The games read.
    pub games: Vec<Game>,
    /// The files that were left out.
    pub skipped: Vec<Skipped>,
}

/// The id of the item for a file: a number above every id the host makes up, from the path, and
/// moved up when two paths give the same one.
fn id_for(path: &Path, taken: &BTreeSet<u64>) -> u64 {
    // FNV-1a, which is small and gives the same number on every system.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().replace('\\', "/").bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let mut id = (1 << 40) | (h & 0x7f_ffff_ffff);
    while taken.contains(&id) {
        id += 1;
    }
    id
}

/// The files of games in these folders, by their extensions (with the dot, in lower case), in the
/// order of their paths.
pub fn find(folders: &[PathBuf], extensions: &BTreeSet<String>) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    for root in folders {
        let mut stack = vec![(root.clone(), 0_usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                // Links aren't followed, so a link back up the folder can't go on for ever.
                let Ok(kind) = e.file_type() else { continue };
                if name.starts_with('.') {
                    continue;
                }
                if kind.is_dir() {
                    if depth < DEPTH {
                        stack.push((e.path(), depth + 1));
                    }
                } else if kind.is_file() {
                    let ext = Path::new(&name).extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase()));
                    if ext.is_some_and(|x| extensions.contains(&x)) {
                        out.push((e.path(), e.metadata().map_or(0, |m| m.len())));
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// Reads the games of the folders, within the limits.
pub fn scan(folders: &[PathBuf], extensions: &BTreeSet<String>) -> Scan {
    let mut s = Scan::default();
    let (mut used, mut taken) = (0_u64, BTreeSet::new());
    for (path, size) in find(folders, extensions) {
        let shown = path.to_string_lossy().into_owned();
        let skip = |s: &mut Scan, why: String| s.skipped.push(Skipped { path: shown.clone(), why });
        if size > MOST_FILE {
            skip(&mut s, format!("it is {} MB, and the app reads files up to {} MB for now", size >> 20, MOST_FILE >> 20));
            continue;
        }
        if used + size > MOST_ALL {
            skip(&mut s, format!("the games read so far fill the {} MB the app reads for now", MOST_ALL >> 20));
            continue;
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                used += bytes.len() as u64;
                let id = id_for(&path, &taken);
                taken.insert(id);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let title = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
                s.games.push(Game { id: id.to_string(), title, name, path, bytes });
            }
            Err(e) => skip(&mut s, e.to_string()),
        }
    }
    s
}

/// Gives the host its library: each game is an item with its file.
pub fn apply(mut o: Options, scan: &mut Scan) -> Options {
    for g in scan.games.drain(..) {
        o = o.item_files(&g.id, LIBRARY, GAME_KIND, &g.title, vec![(g.name, g.bytes)]);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exts() -> BTreeSet<String> {
        [".nes", ".gba"].map(String::from).into()
    }

    /// Games are found by their extensions, inside folders too, hidden ones are left, and the same
    /// file always has the same id.
    #[test]
    fn games_are_found_by_extension() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("sub/deeper")).unwrap();
        std::fs::create_dir_all(t.path().join(".hidden")).unwrap();
        for f in ["one.NES", "sub/two.gba", "sub/deeper/three.nes", "notes.txt", ".hidden/four.nes", ".five.nes"] {
            std::fs::write(t.path().join(f), b"game").unwrap();
        }
        let s = scan(&[t.path().to_path_buf()], &exts());
        let mut titles: Vec<&str> = s.games.iter().map(|g| g.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(titles, ["one", "three", "two"]);
        assert!(s.skipped.is_empty());
        let again = scan(&[t.path().to_path_buf()], &exts());
        let ids = |s: &Scan| s.games.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s), ids(&again));
        assert!(s.games.iter().all(|g| g.id.parse::<u64>().is_ok_and(|n| n > 1 << 40)));
        assert_eq!(s.games.iter().map(|g| g.id.clone()).collect::<BTreeSet<_>>().len(), 3);
    }

    /// A file over the limit is left out, and the person is told.
    #[test]
    fn a_big_file_is_left_out_and_said() {
        let t = tempfile::tempdir().unwrap();
        let big = std::fs::File::create(t.path().join("big.nes")).unwrap();
        big.set_len(MOST_FILE + 1).unwrap();
        std::fs::write(t.path().join("small.nes"), b"x").unwrap();
        let s = scan(&[t.path().to_path_buf()], &exts());
        assert_eq!(s.games.len(), 1);
        assert_eq!(s.skipped.len(), 1);
        assert!(s.skipped[0].path.ends_with("big.nes"), "{:?}", s.skipped);
    }
}
