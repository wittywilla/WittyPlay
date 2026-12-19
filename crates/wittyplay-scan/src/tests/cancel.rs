use std::sync::{Arc, Mutex};

use super::*;

fn four_games(root: &std::path::Path) {
    for (i, name) in ["Alpha Quest.sfc", "Bravo Racer.sfc", "Charlie Golf.sfc", "Delta Force Ten.sfc"].iter().enumerate() {
        std::fs::write(root.join(name), vec![i as u8 + 1; 512 << 10]).unwrap();
    }
}

/// A cancelled scan keeps what it really worked out, and nothing else: what it didn't get to isn't
/// taken for a file that isn't a game, now or in any scan after it.
#[test]
fn cancelling_a_scan_does_not_change_what_the_next_one_finds() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    four_games(root);
    let whole = |id: i64| {
        let mut ix = ArchiveIndex::new(Some(db.clone()), id);
        let c = ix.discover(root, "snes").unwrap();
        ix.close();
        c.len()
    };
    let want = whole(2);
    assert_eq!(want, 4, "found {want} of 4 to begin with");

    // Cancelled partway: it says so, rather than handing back a short list.
    let mut ix = ArchiveIndex::new(Some(db.clone()), 1);
    let found = ix.discover_with(&Cancel::after(2), root, "snes");
    ix.close();
    assert_eq!(found.err(), Some(ScanError::Cancelled));
    assert_eq!(whole(1), want, "after a cancelled scan");

    // Through a Scan: a batch that's stopped answers with the stop, and the next scan of the
    // library still finds everything.
    let lib = ScanLibrary { id: 9, facet: "snes".into(), paths: vec![s(root)] };
    let sc = Scan::begin(Some(db.clone()), "stopped", lib.clone(), None);
    assert_eq!(sc.add(&Cancel::after(1), &walk(root), 4), Err(ScanError::Cancelled));
    sc.close();
    assert_eq!(scan_library(&db, &lib).items.len(), want, "after a stopped scan");
}

/// A scan reports its progress as it moves: each batch's files, then finish's work, ending at its
/// total.
#[test]
fn scan_reports_as_it_moves() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["a.sfc", "b.sfc", "c.gba", "d/e.nes", "readme.txt"]);
    let lib = ScanLibrary { id: 1, facet: "auto".into(), paths: vec![s(root)] };
    let got: Arc<Mutex<Vec<(usize, usize)>>> = Arc::default();
    let g2 = got.clone();
    let sc = Scan::begin(Some(db), "report", lib, Some(Arc::new(move |done, total, _| g2.lock().unwrap().push((done, total)))));
    let files = walk(root);
    let c = Cancel::new();
    sc.add(&c, &files[..2], files.len()).unwrap();
    sc.add(&c, &files[2..], files.len()).unwrap();
    let adding = got.lock().unwrap().len();
    assert!(adding > 0 && got.lock().unwrap()[adding - 1] == (files.len(), files.len()), "adding reported {:?}", got.lock().unwrap());
    sc.finish(&c, &[]).unwrap();
    let got = got.lock().unwrap().clone();
    assert!(got.len() > adding, "finishing reported nothing");
    let last = got[got.len() - 1];
    assert!(last.0 == last.1 && last.1 != 0, "finishing ended at {last:?}");
    for i in 1..got.len() {
        assert!(!(got[i].0 < got[i - 1].0 && i != adding), "progress went back: {got:?}");
    }
}

/// While a scan's batches come in, it counts the games it has sorted for each console, and its
/// reports name the console it's on: the pages show consoles before the scan ends.
#[test]
fn scan_counts_consoles_as_it_sorts() {
    let (_d, db) = test_db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_files(root, &["a.sfc", "b.sfc", "c.gba", "readme.txt"]);
    let lib = ScanLibrary { id: 1, facet: "auto".into(), paths: vec![s(root)] };
    let said: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = said.clone();
    let sc = Scan::begin(Some(db), "found", lib, Some(Arc::new(move |_, _, c| s2.lock().unwrap().push(c.to_string()))));
    let (by, n) = sc.found();
    assert!(n == 0 && by.is_empty(), "found {by:?} before any file came");
    let files = walk(root);
    let c = Cancel::new();
    sc.add(&c, &files, files.len()).unwrap();
    let (by, n) = sc.found();
    assert!(n == 3 && by.get("snes") == Some(&2) && by.get("gba") == Some(&1), "found {by:?} ({n} in all)");
    {
        let said = said.lock().unwrap();
        assert!(!said.is_empty() && !said[said.len() - 1].is_empty(), "reports named no console: {said:?}");
    }
    let out = sc.finish(&c, &[]).unwrap();
    assert_eq!(out.items.len(), 3);
}
