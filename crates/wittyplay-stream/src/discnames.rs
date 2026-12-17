// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Disc images come as a sheet (`.cue`, `.gdi`, or `.m3u` for several discs) naming the files that
//! hold the data, and those names were mostly written on systems where capitals don't matter.
//! "GAME.BIN" in a sheet beside "Game.bin" plays on Windows, and on Linux most cores can't open it.
//! The library belongs to its owner and stays as it is, so a game like that is given a folder of its
//! own with links under the names its sheet uses.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// How much of a sheet is read. Real ones are a few kilobytes.
const MAX_SHEET: u64 = 1 << 20;

/// The folder, under the save folder, that holds the links.
pub const DISC_FOLDER_NAME: &str = ".disc-names";

/// Returns the file to give a core: `rom` itself when every name in its sheet is right, or a copy of
/// the sheet in a folder under `save_dir` beside links to the real files.
pub fn disc_folder(rom: &str, save_dir: &Path) -> io::Result<String> {
    let folder = save_dir.join(DISC_FOLDER_NAME);
    let _ = fs::remove_dir_all(&folder); // whatever the last game left, if it was killed
    let mut links: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut sheets: Vec<PathBuf> = Vec::new();
    if let Err(e) = collect_names(Path::new(rom), 0, &mut links, &mut sheets) {
        return Err(e);
    }
    if links.is_empty() {
        return Ok(rom.to_string());
    }
    make_private_dir(&folder)?;
    for sheet in &sheets {
        let name = sheet.file_name().unwrap_or_default();
        copy_sheet(sheet, &folder.join(name))?;
    }
    for (name, real) in &links {
        let to = folder.join(name);
        if let Err(e) = symlink(real, &to)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
    }
    let base = Path::new(rom).file_name().unwrap_or_default();
    Ok(folder.join(base).to_string_lossy().into_owned())
}

fn make_private_dir(p: &Path) -> io::Result<()> {
    fs::create_dir_all(p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(unix)]
fn symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(windows)]
fn symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(from, to)
}

#[cfg(not(any(unix, windows)))]
fn symlink(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to).map(|_| ())
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

/// Finds the names a sheet uses that don't exist as written but do in other capitals, and every
/// sheet that has to move for them to be found. A name that doesn't exist in any capitals is left
/// for the core to report.
fn collect_names(sheet: &Path, depth: u32, links: &mut BTreeMap<String, PathBuf>, sheets: &mut Vec<PathBuf>) -> io::Result<()> {
    if depth > 2 {
        return Ok(());
    }
    let ext = ext_of(sheet);
    if ext != ".cue" && ext != ".gdi" && ext != ".m3u" {
        return Ok(());
    }
    let names = match sheet_names(sheet, &ext) {
        Ok(n) => n,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()), // whoever opens it says so
        Err(e) => return Err(e),
    };
    let dir = sheet.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mut entries: Option<Vec<String>> = None;
    let found = links.len();
    let mut moved: Vec<PathBuf> = Vec::new();
    for name in &names {
        // A name with a folder in it is left alone: it's the sheet's own layout.
        let base = Path::new(name).file_name().map(|b| b.to_string_lossy().into_owned());
        if base.as_deref() != Some(name.as_str()) || name == "." || name == ".." {
            continue;
        }
        let path = dir.join(name);
        if path.symlink_metadata().is_ok() && fs::metadata(&path).is_ok() {
            if ext == ".m3u" {
                moved.push(path);
            }
            continue;
        }
        if entries.is_none() {
            match fs::read_dir(&dir) {
                Ok(rd) => entries = Some(rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()),
                Err(_) => return Ok(()),
            }
        }
        for e in entries.as_deref().unwrap_or(&[]) {
            if e.to_lowercase() == name.to_lowercase() {
                links.insert(name.clone(), dir.join(e));
                if ext == ".m3u" {
                    moved.push(dir.join(e));
                }
                break;
            }
        }
    }
    for m in moved {
        let before = links.len();
        collect_names(&m, depth + 1, links, sheets)?;
        if links.len() == before {
            // This disc needs nothing changed, but it must still be found from the new folder.
            let base = m.file_name().unwrap_or_default().to_string_lossy().into_owned();
            links.insert(base, m);
        }
    }
    if links.len() > found {
        sheets.push(sheet.to_path_buf());
    }
    Ok(())
}

/// Reads the file names out of a sheet.
fn sheet_names(sheet: &Path, ext: &str) -> io::Result<Vec<String>> {
    let mut text = Vec::new();
    fs::File::open(sheet)?.take(MAX_SHEET).read_to_end(&mut text)?;
    let text = String::from_utf8_lossy(&text);
    let mut names = Vec::new();
    let mut first = true;
    for raw in text.split('\n') {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            first = false;
            continue;
        }
        match ext {
            ".m3u" => {
                if !line.starts_with('#') {
                    names.push(line.to_string());
                }
            }
            ".cue" => {
                if line.len() > 5 && line.is_char_boundary(5) && line[..5].eq_ignore_ascii_case("FILE ") {
                    names.push(first_field(&line[5..]));
                }
            }
            ".gdi" => {
                if !first {
                    // the first line says how many tracks there are
                    let f: Vec<&str> = line.split_whitespace().collect();
                    if f.len() >= 6 {
                        names.push(f[4..f.len() - 1].join(" ").trim_matches('"').to_string());
                    }
                }
            }
            _ => {}
        }
        first = false;
    }
    Ok(names)
}

/// Reads a name that may be in quotes, from a line that goes on after it.
fn first_field(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"') {
        return match rest.find('"') {
            Some(end) => rest[..end].to_string(),
            None => s.trim_matches('"').to_string(),
        };
    }
    match s.find([' ', '\t']) {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

fn copy_sheet(from: &Path, to: &Path) -> io::Result<()> {
    let mut b = Vec::new();
    fs::File::open(from)?.take(MAX_SHEET).read_to_end(&mut b)?;
    fs::write(to, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_disc_files(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            fs::write(dir.path().join(name), body).unwrap();
        }
        dir
    }

    /// Skips a test where the folder ignores capitals (macOS's and Windows' usual filesystems):
    /// there a sheet's name in other capitals is found as written, so `disc_folder` rightly has
    /// nothing to do, and what it does on Linux can't be seen.
    fn need_capitals(dir: &Path) -> bool {
        let p = dir.join("capitals-probe");
        fs::write(&p, b"").unwrap();
        let ignores = dir.join("CAPITALS-PROBE").exists();
        let _ = fs::remove_file(&p);
        if ignores {
            eprintln!("skipped: this filesystem ignores capitals, so no link is needed");
        }
        !ignores
    }

    const CUE: &str = "FILE \"GAME DISC 1.BIN\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n";

    #[test]
    fn disc_folder_the_sheets_name_is_in_other_capitals() {
        let dir = write_disc_files(&[("Game Disc 1.cue", CUE), ("Game Disc 1.bin", "data")]);
        if !need_capitals(dir.path()) {
            return;
        }
        let save = tempfile::tempdir().unwrap();
        let got = disc_folder(&dir.path().join("Game Disc 1.cue").to_string_lossy(), save.path()).unwrap();
        let got = PathBuf::from(got);
        assert_eq!(got.parent().unwrap(), save.path().join(DISC_FOLDER_NAME));
        assert_eq!(got.file_name().unwrap(), "Game Disc 1.cue");
        assert_eq!(fs::read_to_string(save.path().join(DISC_FOLDER_NAME).join("GAME DISC 1.BIN")).unwrap(), "data");
        assert_eq!(fs::read_to_string(&got).unwrap(), CUE);
        // The library is left exactly as it was.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn disc_folder_nothing_to_do() {
        let dir = write_disc_files(&[("game.cue", "FILE \"game.bin\" BINARY"), ("game.bin", "data")]);
        let rom = dir.path().join("game.cue").to_string_lossy().into_owned();
        assert_eq!(disc_folder(&rom, tempfile::tempdir().unwrap().path()).unwrap(), rom);
    }

    #[test]
    fn disc_folder_a_name_that_isnt_there_at_all() {
        let dir = write_disc_files(&[("game.cue", "FILE \"other.bin\" BINARY")]);
        let rom = dir.path().join("game.cue").to_string_lossy().into_owned();
        assert_eq!(disc_folder(&rom, tempfile::tempdir().unwrap().path()).unwrap(), rom);
    }

    #[test]
    fn disc_folder_a_dreamcast_track_list() {
        let gdi = "3\n1 0 4 2352 TRACK01.BIN 0\n2 756 0 2352 \"Track 02.raw\" 0\n3 45000 4 2352 track03.bin 0\n";
        let dir = write_disc_files(&[("game.gdi", gdi), ("track01.bin", "a"), ("track 02.raw", "b"), ("track03.bin", "c")]);
        if !need_capitals(dir.path()) {
            return;
        }
        let save = tempfile::tempdir().unwrap();
        let got = PathBuf::from(disc_folder(&dir.path().join("game.gdi").to_string_lossy(), save.path()).unwrap());
        for name in ["TRACK01.BIN", "Track 02.raw"] {
            assert!(got.parent().unwrap().join(name).exists(), "{name}");
        }
    }

    #[test]
    fn disc_folder_several_discs_one_with_the_wrong_capitals() {
        let dir = write_disc_files(&[
            ("game.m3u", "#EXTM3U\nDisc 1.cue\nDisc 2.cue\n"),
            ("Disc 1.cue", "FILE \"DISC 1.BIN\" BINARY"),
            ("Disc 1.bin", "one"),
            ("Disc 2.cue", "FILE \"Disc 2.bin\" BINARY"),
            ("Disc 2.bin", "two"),
        ]);
        if !need_capitals(dir.path()) {
            return;
        }
        let save = tempfile::tempdir().unwrap();
        let got = PathBuf::from(disc_folder(&dir.path().join("game.m3u").to_string_lossy(), save.path()).unwrap());
        let folder = got.parent().unwrap();
        assert!(folder.ends_with(DISC_FOLDER_NAME), "gave {}", got.display());
        for want in ["game.m3u", "Disc 1.cue", "DISC 1.BIN", "Disc 2.cue"] {
            assert!(folder.join(want).exists(), "{want}");
        }
    }

    #[test]
    fn disc_folder_a_name_cant_climb_out_of_the_folder() {
        let dir = write_disc_files(&[("game.cue", "FILE \"../../etc/passwd\" BINARY")]);
        let rom = dir.path().join("game.cue").to_string_lossy().into_owned();
        assert_eq!(disc_folder(&rom, tempfile::tempdir().unwrap().path()).unwrap(), rom);
    }

    #[test]
    fn disc_folder_what_an_earlier_game_left_goes() {
        let dir = write_disc_files(&[("game.cue", "FILE \"game.bin\" BINARY"), ("game.bin", "data")]);
        let save = tempfile::tempdir().unwrap();
        let stale = save.path().join(DISC_FOLDER_NAME);
        fs::create_dir_all(&stale).unwrap();
        disc_folder(&dir.path().join("game.cue").to_string_lossy(), save.path()).unwrap();
        assert!(!stale.exists(), "it's still there");
    }
}
