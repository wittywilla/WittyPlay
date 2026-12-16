// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Run by hand with `WMS_GAME_FOLDER` set to a real folder of games, to see what each loose file proves:
//! `cargo test -p wittyplay-gameid --test real -- --ignored --nocapture`. It only reads. It names files, so its
//! output stays on this machine. With the variable unset it does nothing.

use std::collections::BTreeMap;
use std::path::Path;

use wittyplay_gameid::sniff_file;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, out),
            Ok(_) => out.push(p),
            Err(_) => {}
        }
    }
}

#[test]
#[ignore = "set WMS_GAME_FOLDER to a real folder of games to run this"]
fn real_folder() {
    let Some(root) = std::env::var_os("WMS_GAME_FOLDER").map(std::path::PathBuf::from) else {
        eprintln!("set WMS_GAME_FOLDER to run this");
        return;
    };
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for p in files {
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
        if matches!(ext.as_str(), ".jpg" | ".nfo" | ".png") {
            continue;
        }
        let rel = p.strip_prefix(&root).unwrap_or(&p);
        let dir = rel.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let res = sniff_file(&p);
        let f = res.as_ref().cloned().unwrap_or_default();
        let key = format!("{dir} -> {}/{}", f.console, f.kind);
        let n = tally.entry(key).or_default();
        *n += 1;
        if *n <= 6 {
            let err = res.as_ref().err().map(|e| format!(" ERROR {e}")).unwrap_or_default();
            println!(
                "{:<6} {:<7} {} serial={:?} title={:?} region={:?} enc={} new={} | {} | {}{err}",
                f.console,
                f.kind,
                f.proven(),
                f.serial,
                f.title,
                f.region,
                f.encrypted,
                f.new_only,
                rel.display(),
                f.proof
            );
        }
    }
    for (k, n) in tally {
        println!("{n:6} {k}");
    }
}
