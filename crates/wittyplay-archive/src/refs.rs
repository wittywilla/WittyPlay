// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A .cue, .gdi or .m3u from an archive names other files. They have to be in the game's folder, or
//! the core fails with nothing useful to say, and a hostile one may name anything at all. So each
//! name is matched to a file that really arrived, and the list is rewritten if what it says isn't
//! exactly that: dumps made on Windows often differ in case, or keep a whole path, and that fails on
//! Linux.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::LazyLock;

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use regex::Regex;

use crate::error::{ERR_TOO_BIG, Error, Result};
use crate::names::{path_ext, slash_base};

/// The longest list that's read.
pub(crate) const MAX_DESCRIPTOR: usize = 1 << 20;

static CUE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^([\t\n\f\r ]*FILE[\t\n\f\r ]+)("[^"]+"|[^\t\n\f\r ]+)([\t\n\f\r ]+[A-Z0-9]+[\t\n\f\r ]*)$"#)
        .expect("a fixed pattern")
});
static GDI_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^([\t\n\f\r ]*[0-9]+[\t\n\f\r ]+[0-9]+[\t\n\f\r ]+[0-9]+[\t\n\f\r ]+[0-9]+[\t\n\f\r ]+)("[^"]+"|[^\t\n\f\r ]+)([\t\n\f\r ]+[0-9]+[\t\n\f\r ]*)$"#).expect("a fixed pattern")
});

type Parsed = Option<(String, String, String)>;

/// Checks the file the core opens and whatever it lists. `dir` is the game's folder, `files`
/// everything that arrived there.
pub(crate) fn check_references(dir: &Path, entry: &str, files: &[String]) -> Result<()> {
    match path_ext(entry).to_lowercase().as_str() {
        ".m3u" => {
            let discs = fix_list(dir, entry, files, &|line| {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    return None;
                }
                let (name, label) = t.split_once('|').unwrap_or((t, ""));
                let label = if label.is_empty() { String::new() } else { format!("|{label}") };
                Some((String::new(), name.to_string(), label))
            })?;
            for d in discs {
                // Never followed: one that names itself would go round until the server crashed.
                if path_ext(&d).eq_ignore_ascii_case(".m3u") {
                    return Err(Error::msg(format!(
                        "the m3u in this archive names another list, {:?}, and only discs can be listed",
                        slash_base(&d)
                    )));
                }
                check_references(dir, &d, files)?;
            }
            Ok(())
        }
        ".cue" => fix_list(dir, entry, files, &matcher(&CUE_LINE)).map(|_| ()),
        ".gdi" => fix_list(dir, entry, files, &matcher(&GDI_LINE)).map(|_| ()),
        _ => Ok(()),
    }
}

fn matcher(re: &'static Regex) -> impl Fn(&str) -> Parsed {
    move |line| re.captures(line).map(|m| (m[1].to_string(), m[2].to_string(), m[3].to_string()))
}

/// Rewrites one list so every line names a file that's there, and returns those.
fn fix_list(dir: &Path, list: &str, files: &[String], parse: &dyn Fn(&str) -> Parsed) -> Result<Vec<String>> {
    let root = Dir::open_ambient_dir(dir, ambient_authority())?;
    let native = |s: &str| s.replace('/', std::path::MAIN_SEPARATOR_STR);
    let mut raw = Vec::new();
    root.open(native(list))?.take(MAX_DESCRIPTOR as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > MAX_DESCRIPTOR {
        return Err(Error::Archive(ERR_TOO_BIG));
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.replace("\r\n", "\n").split('\n').map(str::to_string).collect();
    let mut named = Vec::new();
    let mut changed = false;
    let list_dir = list.rsplit_once('/').map_or(".", |(d, _)| d).to_string();
    for line in lines.iter_mut() {
        let Some((before, name, after)) = parse(line) else { continue };
        let quoted = name.len() >= 2 && name.starts_with('"') && name.ends_with('"');
        let bare = name.trim_matches('"').to_string();
        let found = find_file(&list_dir, &bare, files);
        if found.is_empty() {
            return Err(Error::msg(format!(
                "the {} in this archive names {:?}, which isn't in the archive",
                path_ext(list).to_lowercase(),
                slash_base(&bare.replace('\\', "/"))
            )));
        }
        let mut rel = relative_to(&list_dir, &found);
        named.push(found);
        if rel != bare {
            if quoted || rel.contains(' ') {
                rel = format!("\"{rel}\"");
            }
            *line = format!("{before}{rel}{after}");
            changed = true;
        }
    }
    if !changed {
        return Ok(named);
    }
    write_in_root(&root, list, lines.join(eol).as_bytes())?;
    Ok(named)
}

/// Matches a name in a list to a file that arrived: the exact one, the same ignoring case, or one
/// with the same name anywhere in the game's folder when the list holds a path from somewhere
/// else.
fn find_file(dir: &str, name: &str, files: &[String]) -> String {
    let joined = if dir == "." { name.replace('\\', "/") } else { format!("{dir}/{}", name.replace('\\', "/")) };
    let want = clean_path(&joined);
    let lower = want.to_lowercase();
    if let Some(f) = files.iter().find(|f| **f == want) {
        return f.clone();
    }
    if let Some(f) = files.iter().find(|f| f.to_lowercase() == lower) {
        return f.clone();
    }
    let base = slash_base(&name.replace('\\', "/")).to_lowercase();
    let mut found = String::new();
    for f in files {
        if slash_base(f).to_lowercase() == base {
            if !found.is_empty() {
                return String::new(); // more than one: it can't be known which
            }
            found = f.clone();
        }
    }
    found
}

/// A slash path with its `.`, `..` and doubled slashes folded, by its text alone.
fn clean_path(p: &str) -> String {
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let j = out.join("/");
    match (rooted, j.is_empty()) {
        (true, _) => format!("/{j}"),
        (false, true) => ".".to_string(),
        _ => j,
    }
}

fn relative_to(dir: &str, file: &str) -> String {
    if dir == "." {
        return file.to_string();
    }
    let d: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    let f: Vec<&str> = file.split('/').filter(|s| !s.is_empty()).collect();
    let common = d.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; d.len() - common];
    parts.extend(&f[common..]);
    parts.join("/")
}

fn write_in_root(root: &Dir, name: &str, data: &[u8]) -> Result<()> {
    let native = name.replace('/', std::path::MAIN_SEPARATOR_STR);
    let tmp = format!("{native}.tmp");
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    let mut f = root.open_with(&tmp, &o)?;
    let r = f.write_all(data).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = r {
        let _ = root.remove_file(&tmp);
        return Err(e.into());
    }
    root.rename(&tmp, root, &native)?;
    Ok(())
}

/// Writes the list a core opens for a set of discs.
pub(crate) fn write_playlist(dir: &Path, entry: &str, discs: &[String]) -> Result<()> {
    let root = Dir::open_ambient_dir(dir, ambient_authority())?;
    if root.metadata(entry.replace('/', std::path::MAIN_SEPARATOR_STR)).is_ok() {
        return Err(Error::msg("the playlist's name is taken"));
    }
    write_in_root(&root, entry, format!("{}\n", discs.join("\n")).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::write;

    fn read(p: &Path) -> String {
        String::from_utf8(std::fs::read(p).unwrap()).unwrap()
    }

    #[test]
    fn descriptors_are_checked_and_corrected() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        write(&dir.join("Game.bin"), b"x");
        write(&dir.join("sub").join("Track 2.bin"), b"x");
        let files: Vec<String> = vec!["Game.bin".into(), "sub/Track 2.bin".into(), "Game.cue".into()];
        let with = |extra: &str| -> Vec<String> {
            let mut v = files.clone();
            v.push(extra.to_string());
            v
        };
        let cue = "FILE \"GAME.BIN\" BINARY\r\n  TRACK 01 MODE1/2352\r\nFILE \"C:\\dumps\\Track 2.bin\" BINARY\r\n  TRACK 02 AUDIO\r\n";
        write(&dir.join("Game.cue"), cue.as_bytes());
        check_references(dir, "Game.cue", &files).unwrap();
        let got = read(&dir.join("Game.cue"));
        assert!(
            got.contains("FILE \"Game.bin\" BINARY") && got.contains("FILE \"sub/Track 2.bin\" BINARY") && got.contains("\r\n"),
            "got {got:?}"
        );

        write(&dir.join("Missing.cue"), b"FILE \"Gone.bin\" BINARY\n");
        let err = check_references(dir, "Missing.cue", &with("Missing.cue")).unwrap_err();
        assert!(err.to_string().contains("Gone.bin"), "missing track: {err}");

        // A list can't point at anything outside the game, with or without climbing.
        write(&dir.join("Evil.cue"), b"FILE \"../../../../secret.bin\" BINARY\n");
        assert!(check_references(dir, "Evil.cue", &with("Evil.cue")).is_err(), "a track outside the folder got through");
        write(&dir.join("Evil.gdi"), b"1\n1 0 4 2352 \"../secret.bin\" 0\n");
        assert!(check_references(dir, "Evil.gdi", &with("Evil.gdi")).is_err(), "a .gdi track outside the folder got through");
        write(&dir.join("Good.gdi"), b"1\n1 0 4 2352 game.bin 0\n");
        check_references(dir, "Good.gdi", &with("Good.gdi")).unwrap();
        assert!(read(&dir.join("Good.gdi")).contains("2352 Game.bin 0"));

        write(&dir.join("Set.m3u"), b"# discs\nGame.cue\n../outside.cue\n");
        assert!(check_references(dir, "Set.m3u", &with("Set.m3u")).is_err(), "a disc outside the folder got through");

        // A list that names a list: following it could go round for ever, which ends the server.
        write(&dir.join("Loop.m3u"), b"Loop.m3u\n");
        let err = check_references(dir, "Loop.m3u", &["Loop.m3u".to_string()]).unwrap_err();
        assert!(err.to_string().contains("Loop.m3u"), "a list naming itself: {err}");
        write(&dir.join("A.m3u"), b"B.M3U\n");
        write(&dir.join("B.M3U"), b"A.m3u\n");
        assert!(
            check_references(dir, "A.m3u", &["A.m3u".to_string(), "B.M3U".to_string()]).is_err(),
            "two lists naming each other got through"
        );

        // A list too long to be one.
        write(&dir.join("Huge.cue"), &b"REM x\n".repeat(MAX_DESCRIPTOR));
        let err = check_references(dir, "Huge.cue", &with("Huge.cue")).unwrap_err();
        assert!(err.is(&ERR_TOO_BIG), "huge: {err}");
    }

    /// The old fuzz test as fixed inputs: a game's own list of its parts, naming whatever it likes.
    #[test]
    fn check_references_survives_odd_lists() {
        let cases: [(&[u8], &str); 7] = [
            (b"FILE \"game.bin\" BINARY\n  TRACK 01 MODE1/2352", "game.cue"),
            (b"FILE \"../../etc/passwd\" BINARY", "game.cue"),
            (b"1 0 4 2352 ..\\x.bin 0\n", "game.gdi"),
            (b"a.cue\n../b.cue\n", "game.m3u"),
            (b"\xff\xfe\x00FILE", "game.cue"),
            (b"FILE \"\" BINARY\n", "game.cue"),
            (b"", "game.m3u"),
        ];
        for (b, entry) in cases {
            let d = tempfile::tempdir().unwrap();
            write(&d.path().join(entry), b);
            let _ = check_references(d.path(), entry, &[entry.to_string(), "game.bin".to_string()]);
        }
    }
}
