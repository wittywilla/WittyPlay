// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding the games to check, and the program and folders around them.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use wittyplay_archive::{is_archive, is_later_volume};
use wittyplay_core::Console;

/// The extension of a file name with its dot, in lower case: `.nes`. Empty when there is none.
pub(crate) fn ext_of(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.rfind('.').map(|i| base[i..].to_lowercase()).unwrap_or_default()
}

/// Reads the files a `.cue` or `.m3u` names, which hides them from the game list as a library
/// scan does.
fn listed_files(path: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    let text = String::from_utf8_lossy(&bytes);
    let m3u = ext_of(&path.to_string_lossy()) == ".m3u";
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if m3u {
            if !line.is_empty() && !line.starts_with('#') {
                out.push(line.to_string());
            }
            continue;
        }
        if line.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("FILE "))
            && let Some(a) = line.find('"')
            && let Some(b) = line.rfind('"')
            && b > a
        {
            out.push(line[a + 1..b].to_string());
        }
    }
    out
}

/// A path as a key for telling whether two names are the same file.
fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn walk(dir: &Path, cn: &Console, found: &mut Vec<PathBuf>, hidden: &mut HashSet<String>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type()?.is_dir() {
            let n = name.to_lowercase();
            if n != "bios" && n != "system" {
                walk(&path, cn, found, hidden)?;
            }
            continue;
        }
        let ext = ext_of(&name);
        // An installer is no use to a core, but people have them, and the report should say so
        // rather than pass over them.
        let wanted = cn.accepts(&ext) || (is_archive(&name) && !is_later_volume(&name)) || (cn.id == "3ds" && ext == ".cia");
        if !wanted {
            continue;
        }
        if ext == ".cue" || ext == ".m3u" {
            for n in listed_files(&path) {
                hidden.insert(norm(&dir.join(n.replace('\\', "/"))));
            }
        }
        found.push(path);
    }
    Ok(())
}

/// Expands folders and `@list` files into game files for this console.
pub(crate) fn find_games(args: &[String], cn: &Console) -> io::Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |p: &str| -> io::Result<()> {
        let abs = std::path::absolute(p)?;
        if !fs::metadata(&abs)?.is_dir() {
            out.push(abs.to_string_lossy().into_owned());
            return Ok(());
        }
        let mut hidden = HashSet::new();
        let mut found = Vec::new();
        let walked = walk(&abs, cn, &mut found, &mut hidden);
        for f in found {
            if !hidden.contains(&norm(&f)) {
                out.push(f.to_string_lossy().into_owned());
            }
        }
        walked
    };
    for a in args {
        if let Some(list) = a.strip_prefix('@') {
            for line in fs::read_to_string(list)?.lines() {
                let line = line.trim();
                if !line.is_empty() {
                    add(line)?;
                }
            }
            continue;
        }
        add(a)?;
    }
    out.sort();
    Ok(out)
}

/// Refuses a report folder inside a git checkout, because the report names games and they must not
/// be committed.
pub(crate) fn outside_repo(dir: &Path) -> Result<PathBuf, String> {
    let abs = std::path::absolute(dir).map_err(|e| e.to_string())?;
    for p in abs.ancestors() {
        if p.join(".git").exists() {
            return Err(format!(
                "{} is inside a git checkout ({}); the report names your games, so keep it elsewhere",
                abs.display(),
                p.display()
            ));
        }
    }
    Ok(abs)
}

/// The runner program, beside this one.
pub(crate) fn find_runner() -> Result<String, String> {
    let name = if cfg!(windows) { "wittyplay-game-runner.exe" } else { "wittyplay-game-runner" };
    if let Ok(me) = std::env::current_exe()
        && let Some(dir) = me.parent()
    {
        let p = dir.join(name);
        if p.exists() {
            return Ok(p.to_string_lossy().into_owned());
        }
    }
    Err(format!("{name} was not found beside this program; build it there or use -runner"))
}

pub(crate) fn file_exists(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| !m.is_dir())
}
