use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use super::*;
use crate::store;

/// Not a test of the code so much as of a real folder: run by hand with `WITTYPLAY_GAMES_FOLDER`
/// set, to see what a scan of it finds and how long it takes. It only reads that folder. Its
/// database is `WITTYPLAY_GAMES_DB` (a folder) or a temporary one, and it prints counts, never a
/// name. `WITTYPLAY_GAMES_OUT`, when set, is a file it writes every item's path and console to.
#[test]
#[ignore = "set WITTYPLAY_GAMES_FOLDER and run with --ignored"]
fn real_games_folder() {
    let Ok(root) = std::env::var("WITTYPLAY_GAMES_FOLDER") else {
        eprintln!("set WITTYPLAY_GAMES_FOLDER to run this");
        return;
    };
    archive_worker();
    let (_keep, db) = match std::env::var("WITTYPLAY_GAMES_DB") {
        Ok(d) if !d.is_empty() => {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(store::register);
            (None, std::sync::Arc::new(wittyplay_store::Db::open(Path::new(&d)).unwrap()))
        }
        _ => {
            let (d, db) = test_db();
            (Some(d), db)
        }
    };
    for round in 1..=2 {
        let start = Instant::now();
        let (games, tiles) = scan_library(&db, 1, "auto", Path::new(&root));
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut lines = Vec::new();
        for g in &games {
            *counts.entry(g.claim.console.clone()).or_default() += 1;
            lines.push(format!("{}\t{}", g.path, g.claim.console));
        }
        eprintln!("scan {round}: {} files, {tiles} tiles, in {:?}", games.len(), start.elapsed());
        for (k, n) in &counts {
            eprintln!("  {k:<8} {n}");
        }
        eprintln!("  review: {:?}", store::review_counts(&db, 1));
        if let Ok(p) = std::env::var("WITTYPLAY_GAMES_OUT")
            && round == 1
        {
            lines.sort();
            if let Some(parent) = Path::new(&p).parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        }
    }
}
