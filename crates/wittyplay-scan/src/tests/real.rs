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
    let lib = ScanLibrary { id: 1, facet: "auto".into(), paths: vec![root.clone()] };
    for round in 1..=2 {
        let start = Instant::now();
        let files = walk(Path::new(&root));
        let c = Cancel::new();
        let sc = Scan::begin(Some(db.clone()), &format!("real-{round}"), lib.clone(), None);
        for batch in files.chunks(256) {
            sc.add(&c, batch, 0).unwrap();
        }
        let out = sc.finish(&c, &[]).unwrap();
        sc.close();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut versions = 0;
        let mut lines = Vec::new();
        for it in &out.items {
            *counts.entry(it.facets.get("console").cloned().unwrap_or_default()).or_default() += 1;
            if !it.version_of.is_empty() {
                versions += 1;
            }
            lines.push(format!("{}\t{}\t{}", it.files[0], it.facets.get("console").cloned().unwrap_or_default(), it.version_of));
        }
        eprintln!(
            "scan {round}: {} items ({versions} of them versions under another) in {:?}; {}",
            out.items.len(),
            start.elapsed(),
            out.result
        );
        for (k, n) in &counts {
            eprintln!("  {k:<8} {n}");
        }
        eprintln!("  review: {:?}", store::review_counts(&db, lib.id));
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
