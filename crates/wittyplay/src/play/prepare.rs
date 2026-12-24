// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Getting a game's file ready for a core: an archive is unpacked, a game on several discs gets a playlist
//! with its discs beside it, and a 3DS file is checked and, when a core can't open it as it is, its program is
//! copied out.

use crate::app::App;
use crate::gameitem::Game;
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tokio_util::sync::CancellationToken;
use wittyplay_archive::{Lease, is_archive};
use wittyplay_core::consoles::Console;
use wittyplay_core::threeds::{ERR_ENCRYPTED_3DS, NEW_3DS_OPTION, NEW_3DS_VALUE, ThreeDsFile, inspect_3ds};

/// One thing to undo when the game has ended.
type Undo = Box<dyn FnOnce() + Send>;

/// What to do when the game has ended: lets the cache have the space back, removes what was made for it.
#[derive(Clone, Default)]
pub struct Held(Arc<Mutex<Vec<Undo>>>);

impl Held {
    /// Adds something to do at the end.
    pub fn then(&self, f: impl FnOnce() + Send + 'static) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(f));
    }

    /// Does it all, once.
    pub fn finish(&self) {
        let all = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        for f in all.into_iter().rev() {
            f();
        }
    }

    /// Whether there's anything to do.
    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }
}

/// One disc of a game on several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disc {
    /// Its number, from 1.
    pub disc: usize,
    /// Its file.
    pub path: String,
}

/// A game's discs, in order: the item's files, when the server names more than one (it sends each disc of a game
/// on several). Empty for a game on one disc.
pub fn item_discs(g: &Game) -> Vec<Disc> {
    if g.files.len() < 2 {
        return Vec::new();
    }
    g.files.iter().enumerate().map(|(i, f)| Disc { disc: i + 1, path: f.clone() }).collect()
}

/// The file a core should open for `path`: the file itself, or an archive unpacked (or already unpacked), waiting
/// for that. Which file of it goes by the order of regions of the game's library. `held` lets the cache have the space back once the game has ended.
pub async fn prepare_rom(
    app: &App,
    cancel: &CancellationToken,
    path: &str,
    console: &Console,
    entry: &str,
    library: i64,
    held: &Held,
) -> Result<PathBuf, String> {
    if !is_archive(path) {
        return Ok(PathBuf::from(path));
    }
    let cache = app.play.archives(app)?;
    let (rom, lease): (PathBuf, Lease) =
        cache.acquire_entry(cancel, Path::new(path), console, entry, library).await.map_err(|e| e.to_string())?;
    held.then(move || drop(lease));
    Ok(rom)
}

/// The file a core should open: one disc or cartridge, or a list of a game's discs. Those can be files, archives,
/// or some of each.
pub async fn prepare_game(
    app: &App,
    cancel: &CancellationToken,
    game: &Game,
    console: &Console,
    entry: &str,
    held: &Held,
) -> Result<PathBuf, String> {
    let discs = item_discs(game);
    if discs.len() < 2 || !console.accepts(".m3u") {
        return prepare_rom(app, cancel, game.path(), console, entry, game.library, held).await;
    }
    prepare_discs(app, cancel, &discs, console, game.library, held).await
}

/// Makes a folder holding a playlist of a game's discs, and copies of the discs. A core reads a playlist's
/// names relative to itself, and its room has only real files of this module's own, never links.
pub async fn prepare_discs(
    app: &App,
    cancel: &CancellationToken,
    discs: &[Disc],
    console: &Console,
    library: i64,
    held: &Held,
) -> Result<PathBuf, String> {
    let dir = staging_folder(app, held)?;
    // Every disc is made ready at once: unpacking is what takes the time, and the cache unpacks two at a time.
    let got = futures_util::future::join_all(discs.iter().map(|d| prepare_rom(app, cancel, &d.path, console, "", library, held))).await;
    let mut list = String::new();
    for (d, one) in discs.iter().zip(got) {
        let one = one?;
        let sub = format!("disc{}", d.disc);
        std::fs::create_dir(dir.join(&sub)).map_err(|e| e.to_string())?;
        let (disc, into) = (one.clone(), dir.join(&sub));
        tokio::task::spawn_blocking(move || {
            let mut files = vec![disc.clone()];
            files.extend(sheet_files(&disc));
            for f in files {
                let name = f.file_name().ok_or("a disc has no name")?;
                copy_beside(&f, &into.join(name)).map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        })
        .await
        .map_err(|e| e.to_string())??;
        list.push_str(&format!("{sub}/{}\n", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    }
    let m3u = dir.join("game.m3u");
    std::fs::write(&m3u, list).map_err(|e| e.to_string())?;
    Ok(m3u)
}

/// A new folder for one game's files, which goes when the game has ended.
fn staging_folder(app: &App, held: &Held) -> Result<PathBuf, String> {
    let tmp_root = app.data_dir().map_err(|f| f.message)?.join("tmp");
    std::fs::create_dir_all(&tmp_root).map_err(|e| e.to_string())?;
    let mut r = [0u8; 8];
    getrandom::fill(&mut r).map_err(|e| e.to_string())?;
    let dir = tmp_root.join(format!("rom-{}", r.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let gone = dir.clone();
    held.then(move || {
        let _ = std::fs::remove_dir_all(gone);
    });
    Ok(dir)
}

/// A playlist or a disc's sheet: what it names is beside it.
fn is_sheet(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "m3u" | "cue" | "gdi" | "ccd" | "toc")
}

/// The most files of one item a room is given. A room takes 64 entries in all, and the game needs some of
/// them for other things.
const MOST_GRANTED: usize = 48;

/// What the game's room is given for a game's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Staged {
    /// This file: the one there was, or a sheet copied with what it names into a folder of this module's.
    File(PathBuf),
    /// The sheet where it lies in the library, and each of these beside it: all files of the game's item,
    /// which a room is given where they are.
    InPlace(Vec<PathBuf>),
}

/// What the game's room is to be given for `rom`. A room sees only what it is given: a sheet and
/// what it names have to be together, with the names the sheet uses. `item` is the files of the game's
/// item: when they cover the sheet and all it names, nothing is copied. Any other file is given as it is.
pub async fn stage_for_room(app: &App, rom: &Path, item: Vec<PathBuf>, held: &Held) -> Result<Staged, String> {
    if !is_sheet(rom) || !rom.is_file() {
        return Ok(Staged::File(rom.to_path_buf()));
    }
    // Opening the cache of unpacked games first: the first time, it empties `tmp`.
    app.play.archives(app)?;
    let data = app.data_dir().map_err(|f| f.message)?.to_path_buf();
    let dir = staging_folder(app, held)?;
    let rom = rom.to_path_buf();
    // Windows' rooms copy small files elsewhere, which would part them: there the game is copied.
    let in_place = !cfg!(windows);
    tokio::task::spawn_blocking(move || stage_into(&rom, &data, &dir, &item, in_place)).await.map_err(|e| e.to_string())?
}

/// The choosing and copying of [`stage_for_room`].
fn stage_into(rom: &Path, data: &Path, dir: &Path, item: &[PathBuf], in_place: bool) -> Result<Staged, String> {
    let renamed = wittyplay_stream::discnames::disc_folder(&rom.to_string_lossy(), dir).map_err(|e| e.to_string())?;
    if Path::new(&renamed) != rom {
        return Ok(Staged::File(PathBuf::from(renamed)));
    }
    if rom.starts_with(data) {
        return Ok(Staged::File(rom.to_path_buf()));
    }
    let beside = rom.parent().ok_or("the game has no folder")?;
    let mut files = vec![rom.to_path_buf()];
    for named in playlist_files(rom) {
        files.push(named.clone());
        files.extend(sheet_files(&named));
    }
    files.extend(sheet_files(rom));
    for one in files.clone() {
        for ext in ["sbi", "sub"] {
            let extra = one.with_extension(ext);
            if extra.is_file() {
                files.push(extra);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(f.clone()));
    if in_place && files.len() <= MOST_GRANTED && files.iter().all(|f| item.contains(f)) {
        files.remove(0); // the sheet itself
        return Ok(Staged::InPlace(files));
    }
    for f in files {
        let Ok(below) = f.strip_prefix(beside) else { continue };
        let to = dir.join(below);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        copy_beside(&f, &to).map_err(|e| e.to_string())?;
    }
    Ok(Staged::File(dir.join(rom.file_name().ok_or("the game has no name")?)))
}

/// The files a playlist names in its own folder or below it. At most 1 MB is read.
fn playlist_files(path: &Path) -> Vec<PathBuf> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u")) {
        return Vec::new();
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let Ok(f) = std::fs::File::open(path) else { return Vec::new() };
    let mut text = Vec::new();
    if f.take(1 << 20).read_to_end(&mut text).is_err() {
        return Vec::new();
    }
    String::from_utf8_lossy(&text)
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim().replace('\\', "/"))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| Path::new(l).components().all(|c| matches!(c, std::path::Component::Normal(_))))
        .map(|l| dir.join(l))
        .filter(|p| p.is_file())
        .collect()
}

/// A copy of a file, unless one is there. Never a link: a room is given none. Where the drive can
/// share the bytes between the two, it does.
fn copy_beside(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Ok(()); // a track two sheets name
    }
    std::fs::copy(from, to).map(|_| ())
}

/// The name a sheet line gives: quoted, or a word.
fn name_and_rest(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if let Some(r) = s.strip_prefix('"') {
        let end = r.find('"')?;
        return Some((&r[..end], &r[end + 1..]));
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    if end == 0 { None } else { Some((&s[..end], &s[end..])) }
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The file a sheet line names, if it's one that names a file.
fn sheet_line(ext: &str, line: &str) -> Option<String> {
    match ext {
        "cue" => {
            let head = line.get(..4)?;
            if !head.eq_ignore_ascii_case("FILE") {
                return None;
            }
            let rest = line[4..].strip_prefix(char::is_whitespace)?;
            let (name, after) = name_and_rest(rest)?;
            let kind = after.trim();
            (!kind.is_empty() && kind.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| name.to_string())
        }
        "gdi" => {
            let mut rest = line;
            for _ in 0..4 {
                let (n, after) = name_and_rest(rest)?;
                if !is_number(n) {
                    return None;
                }
                rest = after;
            }
            let (name, after) = name_and_rest(rest)?;
            is_number(after.trim()).then(|| name.to_string())
        }
        "toc" => {
            let upper = line.to_ascii_uppercase();
            let skip = if upper.starts_with("DATAFILE") {
                8
            } else if upper.starts_with("FILE") {
                4
            } else {
                return None;
            };
            let r = line[skip..].trim_start().strip_prefix('"')?;
            Some(r[..r.find('"')?].to_string())
        }
        _ => None,
    }
}

/// The files a disc's sheet (`.cue`, `.gdi`, `.ccd`, `.toc`) names in its own folder: the tracks that go beside it.
/// Names leading out of the folder, and files that aren't there, are left out. At most 1 MB and 2,000 lines are
/// read.
pub fn sheet_files(path: &Path) -> Vec<PathBuf> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    let mut add = |raw: &str| {
        let rel = raw.replace('\\', "/");
        let mut full = dir.to_path_buf();
        for part in rel.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    // Leading out of the folder.
                    if !full.pop() || !full.starts_with(dir) {
                        return;
                    }
                }
                p => full.push(p),
            }
        }
        if !full.starts_with(dir) {
            return;
        }
        if !std::fs::metadata(&full).is_ok_and(|m| m.is_file()) {
            match same_ignoring_case(&full) {
                Some(found) => full = found,
                None => return,
            }
        }
        out.push(full);
    };
    match ext.as_str() {
        "ccd" => {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            add(&format!("{stem}.img"));
            return out;
        }
        "cue" | "gdi" | "toc" => {}
        _ => return Vec::new(),
    }
    let Ok(f) = std::fs::File::open(path) else { return Vec::new() };
    let rd = std::io::BufReader::new(f.take(1 << 20));
    for (n, line) in rd.split(b'\n').enumerate() {
        let Ok(line) = line else { break };
        if n >= 2000 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let line = text.trim_start_matches('\u{feff}').trim();
        if let Some(name) = sheet_line(&ext, line) {
            add(&name);
        }
    }
    out
}

fn same_ignoring_case(full: &Path) -> Option<PathBuf> {
    let (dir, want) = (full.parent()?, full.file_name()?.to_string_lossy().to_lowercase());
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().to_lowercase() == want && e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
}

/// Why a 3DS file can't play: it's encrypted (nothing here decrypts or looks for keys).
pub fn encrypted_message() -> String {
    format!("{}. A copy you decrypted yourself, from a console you own, will play.", ERR_ENCRYPTED_3DS.trim_end_matches(['.', ' ']))
}

/// What checking a 3DS file ended in.
#[derive(Debug)]
pub enum Checked3ds {
    /// Play this file; `new_only` says it needs a New 3DS.
    Ready {
        /// What to open.
        rom: PathBuf,
        /// It needs a New 3DS.
        new_only: bool,
    },
    /// An encrypted file.
    Encrypted,
    /// Anything else wrong.
    Failed(String),
}

/// Checks a 3DS file before a core sees it. An encrypted one is refused. An unencrypted install package holds the
/// game as a plain program, which is copied out because the cores can't open a package.
pub fn prepare_3ds(app: &App, rom: PathBuf, console: &Console) -> Checked3ds {
    if console.id != "3ds" {
        return Checked3ds::Ready { rom, new_only: false };
    }
    let info = match inspect_3ds(&rom) {
        Ok(i) => i,
        Err(e) => return Checked3ds::Failed(e),
    };
    if info.encrypted {
        return Checked3ds::Encrypted;
    }
    if !info.package && !info.unflagged {
        return Checked3ds::Ready { rom, new_only: info.new_only };
    }
    match package_program(app, &rom, &info) {
        Ok(out) => Checked3ds::Ready { rom: out, new_only: info.new_only },
        Err(e) => Checked3ds::Failed(e),
    }
}

static PROGRAMS: Mutex<()> = Mutex::new(());

/// The program out of a 3DS package, or out of a file decrypted without its NoCrypto flag, as a file of its own. A
/// big game's copy takes a long while and as much room as the game, so it stays for next time rather than being
/// made at every start. Only the last one stays, unless a game is running that may still be using another.
fn package_program(app: &App, rom: &Path, info: &ThreeDsFile) -> Result<PathBuf, String> {
    let st = std::fs::metadata(rom).map_err(|e| e.to_string())?;
    let dir = app.data_dir().map_err(|f| f.message)?.join("tmp").join("3ds");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let sum = Sha256::digest(format!("{}|{}|{}", rom.display(), st.len(), mtime).as_bytes());
    let name: String = sum[..8].iter().map(|b| format!("{b:02x}")).collect();
    let out = dir.join(format!("{name}.cxi"));
    let _g = PROGRAMS.lock().unwrap_or_else(PoisonError::into_inner);
    if std::fs::metadata(&out).is_ok_and(|m| m.len() as i64 == info.program_len) {
        return Ok(out);
    }
    if app.play.manager.count() == 0
        && let Ok(rd) = std::fs::read_dir(&dir)
    {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let part = dir.join(format!("{name}.cxi.part"));
    if let Err(e) = info.copy_program(rom, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &out).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })?;
    Ok(out)
}

/// A copy of `options` with one more.
pub fn with_option(
    options: &std::collections::BTreeMap<String, String>,
    key: &str,
    value: &str,
) -> std::collections::BTreeMap<String, String> {
    let mut out = options.clone();
    out.insert(key.to_string(), value.to_string());
    out
}

/// The option that tells a core to be a New 3DS, and its value.
pub const NEW_3DS: (&str, &str) = (NEW_3DS_OPTION, NEW_3DS_VALUE);

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet names the files that go beside it; names leading out of its folder and files that aren't there are
    /// left out.
    #[test]
    fn sheets_name_their_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("a.bin"), b"x").unwrap();
        std::fs::write(p("TRACK 2.BIN"), b"x").unwrap();
        std::fs::write(
            p("a.cue"),
            "\u{feff}FILE \"a.bin\" BINARY\n  TRACK 01 MODE2/2352\nFILE \"track 2.bin\" BINARY\nFILE \"../outside.bin\" BINARY\nFILE \"gone.bin\" BINARY\nfile a.bin binary\n",
        )
        .unwrap();
        let got = sheet_files(&p("a.cue"));
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got[0].ends_with("a.bin") && got[1].to_string_lossy().to_lowercase().ends_with("track 2.bin"), "{got:?}");
        std::fs::write(p("g.gdi"), "2\n1 0 4 2352 \"a.bin\" 0\n2 600 0 2352 track.raw 0\n").unwrap();
        assert_eq!(sheet_files(&p("g.gdi")).len(), 1);
        std::fs::write(p("t.toc"), "TRACK AUDIO\nDATAFILE \"a.bin\" 0\nFILE \"a.bin\" 0\n").unwrap();
        assert_eq!(sheet_files(&p("t.toc")).len(), 2);
        std::fs::write(p("d.ccd"), "x").unwrap();
        std::fs::write(p("d.img"), "x").unwrap();
        assert_eq!(sheet_files(&p("d.ccd")).len(), 1);
        assert!(sheet_files(&p("a.bin")).is_empty());
    }

    /// Only a game the server names more than one file of is on several discs.
    #[test]
    fn discs_are_the_items_files() {
        use crate::gameitem::Game;
        let f = |p: &str| p.to_string();
        let g = |files| Game { id: 1, library: 0, title: String::new(), console: String::new(), files };
        assert!(item_discs(&g(vec![f("/a")])).is_empty());
        assert_eq!(item_discs(&g(vec![f("/a"), f("/b")])), vec![Disc { disc: 1, path: "/a".into() }, Disc { disc: 2, path: "/b".into() }]);
    }

    /// The words for an encrypted file say what would play.
    #[test]
    fn encrypted_words() {
        assert!(encrypted_message().ends_with("will play."));
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;

    /// A folder with a sheet, its track and its subchannel file, the files of the item, and where copies go.
    fn disc(tracks: usize) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        let (library, tmp) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut sheet = String::new();
        let mut files = vec![library.path().join("game.cue"), library.path().join("game.sbi")];
        for n in 0..tracks {
            sheet.push_str(&format!("FILE \"t{n}.bin\" BINARY\n"));
            files.push(library.path().join(format!("t{n}.bin")));
        }
        for f in &files[1..] {
            std::fs::write(f, "data").unwrap();
        }
        std::fs::write(&files[0], sheet).unwrap();
        let rom = files[0].clone();
        (library, tmp, rom, files)
    }

    fn staged(tmp: &tempfile::TempDir, rom: &Path, item: &[PathBuf], in_place: bool) -> Staged {
        stage_into(rom, Path::new("/nowhere"), tmp.path(), item, in_place).unwrap()
    }

    /// Files that are all the item's are given where they are; nothing is copied.
    #[test]
    fn a_disc_of_the_items_own_files_is_not_copied() {
        let (_library, tmp, rom, files) = disc(2);
        let Staged::InPlace(mut beside) = staged(&tmp, &rom, &files, true) else { panic!("copied") };
        beside.sort();
        let mut want = files[1..].to_vec();
        want.sort();
        assert_eq!(beside, want);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    /// A file that isn't the item's, a system that parts files, or too many of them: the disc is copied.
    #[test]
    fn a_disc_is_copied_when_it_cant_be_given_in_place() {
        for (tracks, item_has, in_place) in [(2, 3, true), (2, 4, false), (MOST_GRANTED - 1, MOST_GRANTED + 1, true)] {
            let (_library, tmp, rom, files) = disc(tracks);
            let got = staged(&tmp, &rom, &files[..item_has], in_place);
            assert_eq!(got, Staged::File(tmp.path().join("game.cue")), "{tracks} {item_has} {in_place}");
            assert!(tmp.path().join("game.sbi").is_file() && tmp.path().join("t0.bin").is_file());
        }
        // As many as are allowed are given in place.
        let (_library, tmp, rom, files) = disc(MOST_GRANTED - 2);
        assert!(matches!(staged(&tmp, &rom, &files, true), Staged::InPlace(b) if b.len() == MOST_GRANTED - 1));
    }
}
