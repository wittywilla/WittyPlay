//! The files of one folder, judged together, and one scan of a library made of them.
//!
//! The server sends a library's files a folder at a time and wants an answer for each: is it a
//! game, what is it called, and which files beside it are part of it. [`Scan::folder`] says so. A
//! file is read through [`Source`], a piece at a time, only when it's new or has changed, and only
//! until the source says the time is up: what's left is taken by its name and folder, and judged
//! properly at the next scan. When the scan ends, [`Scan::finish`] puts versions of one game under
//! one tile and forgets files that have gone.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use wittyplay_archive::Lister;
use wittyplay_gameid::{self as gameid, Finding, Folder, Kind, ReadAt};
use wittyplay_store::Db;

use crate::ScanError;
use crate::detect::{
    GAME_JUDGE_VERSION, GameVerdict, HOW_CHOSEN, Judge, REVIEW_BLOCKED, REVIEW_DUPLICATE, REVIEW_IGNORED, accept, consoles, fresh_consoles,
    needs_look,
};
use crate::gopath;
use crate::names::{clean_name, title_case};
use crate::sets::{ListedGame, file_base_name, game_key, link_versions};
use crate::store::SavedDisc;

/// The most files the server sends of a folder at once. A call with this many may not be the whole
/// folder.
pub const MOST_FILES: usize = 512;
/// The most files one game may bring along.
const MOST_PARTS: usize = 64;
/// How much is read around a small read, so that a header's many fields take one trip.
const BLOCK: usize = 64 << 10;
/// The most one read of a source asks for.
pub const PIECE: usize = 1 << 20;

/// Where a library's files are read from.
pub trait Source {
    /// Reads up to `buf.len()` bytes (at most [`PIECE`]) of a file at `off`; 0 at its end.
    fn read_at(&self, path: &str, buf: &mut [u8], off: u64) -> io::Result<usize>;
    /// The size of a file that wasn't among those sent, when there is one by exactly this path.
    fn size(&self, path: &str) -> Option<i64>;
    /// How long there is left to answer in.
    fn time_left(&self) -> Duration;
}

/// The library a scan is of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanLibrary {
    /// The server's id for it.
    pub id: i64,
    /// The console it's held to, or "" for any.
    pub console: String,
    /// What its folder is called, when it has one: a library kept in a console's own folder.
    pub home: String,
}

/// A file the server sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanFile {
    /// Where it is, from the library's folder.
    pub path: String,
    /// Its size.
    pub size: i64,
    /// When it changed, as seconds since 1970.
    pub mtime: i64,
    /// Its CRC-32, or 0 when it isn't known.
    pub crc: u32,
}

/// A file that is a game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claim {
    /// What to call the game.
    pub title: String,
    /// Which console it's for.
    pub console: String,
    /// The files beside it that are part of it, in order: a sheet's tracks.
    pub parts: Vec<String>,
    /// The same for every disc of one game, and for nothing else.
    pub group: Option<String>,
}

/// The files of one folder, as sheets and readers see them.
pub(crate) struct Batch<'a> {
    source: &'a dyn Source,
    dir: String,
    files: HashMap<String, &'a ScanFile>,
    lower: HashMap<String, Vec<String>>,
    /// The folder may hold more than was sent.
    more: bool,
}

impl<'a> Batch<'a> {
    /// The other parts of the split archive whose first part this is, in order.
    fn volumes_of(&self, first: &str) -> Vec<String> {
        let name = gopath::base(first);
        let mut all: Vec<String> = self
            .files
            .values()
            .map(|f| &f.path)
            .filter(|p| gopath::dir(p) == gopath::dir(first) && wittyplay_archive::is_volume_of(&gopath::base(p), &name))
            .cloned()
            .collect();
        all.sort_by_key(|p| (p.len(), p.clone()));
        all
    }

    pub fn new(source: &'a dyn Source, folder: &str, files: &'a [ScanFile], more: bool) -> Batch<'a> {
        let mut b = Batch {
            source,
            dir: gopath::clean(folder),
            files: HashMap::with_capacity(files.len()),
            lower: HashMap::with_capacity(files.len()),
            more,
        };
        for f in files {
            b.lower.entry(f.path.to_lowercase()).or_default().push(f.path.clone());
            b.files.insert(f.path.clone(), f);
        }
        b
    }

    pub fn file(&self, path: &str) -> Option<&'a ScanFile> {
        self.files.get(path).copied()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn time_left(&self) -> Duration {
        self.source.time_left()
    }

    fn size_of(&self, path: &str) -> Option<i64> {
        self.file(path).map(|f| f.size).or_else(|| if self.more { self.source.size(path) } else { None })
    }

    /// Reads a whole piece of a file into `buf`: fewer bytes only at its end.
    pub fn read_full(&self, path: &str, buf: &mut [u8], off: u64) -> io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            let end = buf.len().min(n + PIECE);
            match self.source.read_at(path, &mut buf[n..end], off + n as u64)? {
                0 => break,
                k => n += k,
            }
        }
        Ok(n)
    }
}

impl Folder for Batch<'_> {
    fn find(&self, path: &Path) -> Option<PathBuf> {
        let p = gopath::clean(&path.to_string_lossy().replace('\\', "/"));
        if gopath::dir(&p) != self.dir {
            return None; // only a file's own folder can be read
        }
        if self.files.contains_key(&p) {
            return Some(p.into());
        }
        match self.lower.get(&p.to_lowercase()).map(Vec::as_slice) {
            Some([one]) => Some(one.into()),
            Some(_) => None,
            None => self.size_of(&p).map(|_| p.into()),
        }
    }

    fn open(&self, path: &Path) -> io::Result<(Box<dyn ReadAt + '_>, i64)> {
        let path = path.to_string_lossy().replace('\\', "/");
        if self.time_left().is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let size = self.size_of(&path).ok_or(io::ErrorKind::NotFound)?;
        Ok((Box::new(Opened { batch: self, path, size, block: RefCell::default() }), size))
    }
}

struct Opened<'a> {
    batch: &'a Batch<'a>,
    path: String,
    size: i64,
    block: RefCell<(u64, Vec<u8>)>,
}

impl ReadAt for Opened<'_> {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        let left = (self.size.max(0) as u64).saturating_sub(off);
        let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        if want == 0 {
            return Ok(0);
        }
        if want > BLOCK {
            return self.batch.read_full(&self.path, &mut buf[..want], off);
        }
        let mut b = self.block.borrow_mut();
        let has = |b: &(u64, Vec<u8>)| off >= b.0 && off + want as u64 <= b.0 + b.1.len() as u64;
        if !has(&b) {
            let mut data = vec![0; BLOCK.min(left as usize)];
            let n = self.batch.read_full(&self.path, &mut data, off)?;
            data.truncate(n);
            *b = (off, data);
        }
        let at = (off - b.0) as usize;
        let n = want.min(b.1.len().saturating_sub(at));
        buf[..n].copy_from_slice(&b.1[at..at + n]);
        Ok(n)
    }
}

/// Folders that belong to an emulator rather than to games, and the insides of a game kept as a
/// folder.
fn skipped_dir(n: &str) -> bool {
    n.starts_with(['.', '$', '@'])
        || matches!(
            n.to_lowercase().as_str(),
            "bios"
                | "system"
                | "saves"
                | "savestates"
                | "states"
                | "screenshots"
                | "boxart"
                | "covers"
                | "cover"
                | "images"
                | "media"
                | "manuals"
                | "__macosx"
                | "ps3_game"
                | "ps3_update"
                | "content"
                | "meta"
        )
}

fn is_sheet(path: &str) -> bool {
    matches!(gopath::file_ext(path).to_lowercase().as_str(), ".cue" | ".gdi" | ".ccd" | ".toc" | ".m3u")
}

/// What a person can do with an encrypted game: nothing here decrypts one, or looks for keys, but
/// a copy they decrypted themselves plays like any other game.
pub const DECRYPTED_COPY_PLAYS: &str = "A copy you decrypted yourself, from a console you own, will play.";

/// Says why a game can't play as it is, from what the scan found (`encrypted`).
pub fn problem_text(problem: &str, proof: &str) -> String {
    match problem {
        "encrypted" => format!(
            "This game file is encrypted, as it came from the console or the store. It can't be played here, and this server won't decrypt it. {DECRYPTED_COPY_PLAYS}"
        ),
        _ => proof.to_string(),
    }
}

/// Reads a title from a file's name. A disc's number isn't part of its title, and neither is the
/// way a web address writes it. What's inside says more than the archive's name does about its
/// region, as sets name archives after the game alone.
fn title_of(stem: &str, v: &GameVerdict) -> (String, String) {
    let (disc, _, mut rest) = gameid::disc_in(stem);
    if gameid::is_slug(stem) {
        rest = title_case(&gameid::unslug(&rest));
    }
    let (title, mut tags) = clean_name(&rest);
    if tags.is_empty() && !v.entry.is_empty() {
        let b = gopath::base(&v.entry);
        tags = clean_name(&b[..b.len() - gopath::ext(&b).len()]).1;
    }
    if tags.is_empty() {
        tags = v.region.clone();
    }
    if disc > 0 && tags.is_empty() {
        tags = format!("Disc {disc}");
    }
    (title, tags)
}

/// One line for the review list.
#[derive(Debug, Clone)]
pub(crate) struct Note {
    pub path: String,
    pub size: i64,
    pub kind: String,
    pub reason: String,
    pub suggest: Vec<String>,
    pub console: String,
}

/// A game among a folder's files.
struct Found {
    path: String,
    size: i64,
    v: GameVerdict,
    disc: i32,
    /// The disc set it's in: its console, folder and title.
    set: String,
}

/// One scan of one library, from its first folder to its end.
pub struct Scan {
    library: ScanLibrary,
    db: Option<Arc<Db>>,
    lister: Option<Lister>,
    /// Every file sent.
    seen: HashSet<String>,
    /// Folders too big for one call: part of each came in an earlier one.
    parted: HashSet<String>,
    /// Every folder sent whole.
    whole: HashSet<String>,
    /// What sheets named, in lower case.
    named: HashSet<String>,
    /// Main files' console, size and checksum, and the game each is in.
    payloads: HashMap<(String, i64, u32), String>,
    /// The discs of each set.
    sets: HashMap<String, BTreeMap<i32, String>>,
    /// Archives really opened.
    #[cfg(test)]
    pub(crate) opened: Vec<String>,
    #[cfg(test)]
    pub(crate) notes: Vec<Note>,
}

impl Scan {
    /// Starts a scan of a library. With no `db` nothing is remembered past the scan.
    pub fn new(db: Option<Arc<Db>>, library: ScanLibrary) -> Scan {
        fresh_consoles(); // someone may have added one since the last scan
        Scan {
            library,
            db,
            lister: None,
            seen: HashSet::new(),
            parted: HashSet::new(),
            whole: HashSet::new(),
            named: HashSet::new(),
            payloads: HashMap::new(),
            sets: HashMap::new(),
            #[cfg(test)]
            opened: Vec::new(),
            #[cfg(test)]
            notes: Vec::new(),
        }
    }

    /// The library it's of.
    pub fn library(&self) -> &ScanLibrary {
        &self.library
    }

    fn console(&self) -> String {
        if self.library.console.is_empty() { wittyplay_core::AUTO.into() } else { self.library.console.clone() }
    }

    /// Judges the files of one folder: for each, in order, the game it is, or `None`. A file that's
    /// part of a game (a track, a playlist's disc) is `None`, and in that game's `parts`.
    pub fn folder(&mut self, source: &dyn Source, folder: &str, files: &[ScanFile]) -> Result<Vec<Option<Claim>>, ScanError> {
        let mut out: Vec<Option<Claim>> = vec![None; files.len()];
        if folder.split('/').any(|n| !n.is_empty() && n != "." && skipped_dir(n)) {
            return Ok(out);
        }
        self.seen.extend(files.iter().map(|f| f.path.clone()));
        let here = gopath::clean(folder);
        let full = files.len() >= MOST_FILES;
        let more = full || self.parted.contains(&here);
        if full {
            self.parted.insert(here)
        } else {
            self.whole.insert(here)
        };
        let batch = Batch::new(source, folder, files, more);
        let known = self.known(files)?;
        let mut notes: Vec<Note> = Vec::new();
        let mut fresh: Vec<(usize, GameVerdict, bool)> = Vec::new();
        let mut verdicts: Vec<Option<GameVerdict>> = vec![None; files.len()];

        // Sheets first: what they name is part of what they describe, whatever else it might be.
        let mut order: Vec<usize> = (0..files.len()).filter(|&i| !gopath::base(&files[i].path).starts_with(['.', '$'])).collect();
        order.sort_by_key(|&i| !is_sheet(&files[i].path));
        for i in order {
            let f = &files[i];
            if self.named.contains(&f.path.to_lowercase()) && !is_sheet(&f.path) {
                continue;
            }
            let k = &known[i];
            if k.action == "ignore" {
                notes.push(note(f, REVIEW_IGNORED, "You said this isn't a game.", "", &[]));
                continue;
            }
            let v = match &k.verdict {
                Some(v) => v.clone(),
                None => {
                    let (v, sure) = self.judge(&batch, f);
                    fresh.push((i, v.clone(), sure));
                    v
                }
            };
            for p in &v.parts {
                self.named.insert(p.to_lowercase());
            }
            verdicts[i] = Some(match k.action.as_str() {
                "add" if consoles().by_id(&k.console).is_some() => GameVerdict {
                    parts: v.parts,
                    payload: v.payload,
                    crc: v.crc,
                    crcs: v.crcs,
                    ..accept(&k.console, HOW_CHOSEN, 100, "You said what this is.")
                },
                _ => v,
            });
        }

        let mut found: Vec<Found> = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let Some(v) = &verdicts[i] else { continue };
            if self.named.contains(&f.path.to_lowercase()) {
                continue; // a playlist's own sheet
            }
            if !v.is_game() {
                if !v.left.is_empty() {
                    notes.push(note(f, &v.left, &v.why, "", &v.suggest));
                }
                continue;
            }
            if !v.problem.is_empty() {
                let why = format!("{} {}", problem_text(&v.problem, &v.proof), v.proof);
                notes.push(note(f, REVIEW_BLOCKED, &why, &v.console, &[]));
            }
            let dir = gopath::dir(&f.path);
            let (mut key, mut disc, _) = game_key(&file_base_name(&f.path, v));
            let mut home = dir.clone();
            if disc == 0 {
                // Discs are often kept in folders of their own: Game/Disc 2/game.cue.
                let (d, _, rest) = gameid::disc_in(&gopath::base(&dir));
                if d > 0 {
                    disc = d;
                    home = gopath::dir(&dir);
                    key = game_key(&rest).0;
                }
            }
            found.push(Found { path: f.path.clone(), size: f.size, v: v.clone(), disc, set: format!("{}|{home}|{key}", v.console) });
        }
        let found = self.drop_copies(found, &mut notes);
        let found = self.drop_repeated_discs(found, &mut notes)?;

        let index: HashMap<&str, usize> = files.iter().enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
        let mut rows = Vec::new();
        for g in &found {
            let (title, tagline) = title_of(&file_base_name(&g.path, &g.v), &g.v);
            let mut parts = Vec::new();
            for p in &g.v.parts {
                parts.push(p.clone());
                // A playlist's sheets bring their own tracks.
                if let Some(v) = index.get(p.as_str()).and_then(|&i| verdicts[i].as_ref()) {
                    parts.extend(v.parts.iter().cloned());
                }
            }
            let mut had = HashSet::from([g.path.clone()]);
            parts.retain(|p| had.insert(p.clone()));
            parts.truncate(MOST_PARTS);
            out[index[g.path.as_str()]] =
                Some(Claim { title, console: g.v.console.clone(), parts, group: (g.disc > 0).then(|| g.set.clone()) });
            rows.push((g, tagline));
        }
        self.save(files, &fresh, &notes, &rows)?;
        #[cfg(test)]
        self.notes.extend(notes);
        Ok(out)
    }

    /// Works out what a file is. `false`: it went by its name, as it couldn't be read, or not in
    /// time, so the next scan is to look again.
    fn judge(&mut self, batch: &Batch<'_>, f: &ScanFile) -> (GameVerdict, bool) {
        let console = self.console();
        // The library's own folder may be the one named for a console.
        let rel = gopath::join(&self.library.home, &f.path);
        let mut j = Judge::new(batch, &mut self.lister);
        let mut v = j.judge(&f.path, &rel, &console, f.size);
        let sure = j.sure;
        #[cfg(test)]
        if j.opened {
            self.opened.push(gopath::base(&f.path));
        }
        if is_sheet(&f.path)
            && let Ok(s) = gameid::read_sheet_in(batch, Path::new(&f.path))
        {
            let path = |p: &PathBuf| p.to_string_lossy().replace('\\', "/");
            v.parts = s.files.iter().map(path).filter(|p| *p != f.path).collect();
            if v.is_game() && sure && v.parts.is_empty() {
                return (needs_look("None of the tracks it names are beside it.", &[&v.console]), sure);
            }
            // What belongs to an image without a sheet saying so.
            let stem = f.path[..f.path.len() - gopath::file_ext(&f.path).len()].to_string();
            for x in [".sub", ".sbi"] {
                if let Some(p) = batch.find(Path::new(&format!("{stem}{x}"))) {
                    v.parts.push(path(&p));
                }
            }
            let main = s.data.as_ref().map(path).and_then(|d| main_track(batch, &d)).unwrap_or_default();
            (v.payload, v.crc) = batch.file(&main).map_or((0, 0), |m| (m.size, m.crc));
            if v.crc != 0 {
                v.crcs = vec![v.crc];
            }
        } else if v.payload == 0 {
            (v.payload, v.crc) = (f.size, f.crc);
            if f.crc != 0 {
                v.crcs = vec![f.crc];
                v.crcs.extend(self::without_header(batch, f));
            }
        }
        if v.is_game() {
            v.parts.extend(batch.volumes_of(&f.path));
        }
        // A game kept as a folder is named by it.
        let (base, dir) = (gopath::base(&f.path).to_lowercase(), gopath::dir(&f.path));
        if base == "ps3_disc.sfb" && dir != "." {
            v.name = gopath::base(&dir);
        } else if base.ends_with(".rpx") && gopath::base(&dir).eq_ignore_ascii_case("code") && gopath::dir(&dir) != "." {
            v.name = gopath::base(&gopath::dir(&dir));
        }
        (v, sure)
    }

    /// Leaves out files with the same contents as another: checksums settle it, however they're
    /// named. The one that needs no unpacking stays, then the one named more plainly; one found in
    /// an earlier folder stays before either.
    fn drop_copies(&mut self, found: Vec<Found>, notes: &mut Vec<Note>) -> Vec<Found> {
        let key = |g: &Found| (g.v.console.clone(), g.v.payload, g.v.crc);
        let mut order: Vec<usize> = (0..found.len()).filter(|&i| found[i].v.payload > 0 && found[i].v.crc != 0).collect();
        order.sort_by_key(|&i| {
            let p = &found[i].path;
            (wittyplay_archive::is_archive(&gopath::base(p)), gopath::base(p).len(), i)
        });
        let mut copy_of: HashMap<usize, String> = HashMap::new();
        for i in order {
            let g = &found[i];
            let keep = self.payloads.entry(key(g)).or_insert_with(|| g.path.clone());
            if *keep != g.path {
                copy_of.insert(i, keep.clone());
            }
        }
        let mut out = Vec::new();
        for (i, g) in found.into_iter().enumerate() {
            match copy_of.get(&i) {
                None => out.push(g),
                Some(keep) => notes.push(Note {
                    reason: format!("This is the same game as {}: their checksums match.", gopath::base(keep)),
                    path: g.path,
                    size: g.size,
                    kind: REVIEW_DUPLICATE.into(),
                    suggest: Vec::new(),
                    console: g.v.console,
                }),
            }
        }
        out
    }

    /// Keeps one of each disc of a set: the unpacked one first.
    fn drop_repeated_discs(&mut self, mut found: Vec<Found>, notes: &mut Vec<Note>) -> Result<Vec<Found>, ScanError> {
        let mut order: Vec<usize> = (0..found.len()).filter(|&i| found[i].disc > 0).collect();
        order.sort_by_key(|&i| (wittyplay_archive::is_archive(&gopath::base(&found[i].path)), i));
        let mut gone = HashSet::new();
        for i in order {
            let g = &found[i];
            if !self.sets.contains_key(&g.set) {
                let had = self.earlier_discs(&g.path)?;
                self.sets.insert(g.set.clone(), had);
            }
            let set = self.sets.entry(g.set.clone()).or_default();
            // What an earlier scan put there counts only once this one has sent it.
            match set.get(&g.disc) {
                Some(p) if *p != g.path && self.seen.contains(p) => {
                    notes.push(Note {
                        reason: format!("This is another copy of disc {} of {}.", g.disc, gopath::base(p)),
                        path: g.path.clone(),
                        size: g.size,
                        kind: REVIEW_DUPLICATE.into(),
                        suggest: Vec::new(),
                        console: g.v.console.clone(),
                    });
                    gone.insert(i);
                }
                _ => {
                    set.insert(g.disc, g.path.clone());
                }
            }
        }
        let mut i = 0;
        found.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        Ok(found)
    }

    /// The discs an earlier scan listed with this one.
    fn earlier_discs(&self, path: &str) -> Result<BTreeMap<i32, String>, ScanError> {
        let Some(db) = &self.db else { return Ok(BTreeMap::new()) };
        let quoted = serde_json::to_string(path).unwrap_or_default();
        let raw: Option<String> = db
            .lock()
            .query_row(
                "SELECT discs FROM game_items WHERE library = ? AND discs <> '' AND instr(discs, ?) > 0",
                params![self.library.id, quoted],
                |r| r.get(0),
            )
            .optional()?;
        let discs: Vec<SavedDisc> = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
        Ok(discs.into_iter().map(|d| (d.disc, d.path)).collect())
    }

    /// What's known of each file already: its verdict, while it hasn't changed, and what a person
    /// said about it.
    fn known(&self, files: &[ScanFile]) -> Result<Vec<Known>, ScanError> {
        let mut out = Vec::with_capacity(files.len());
        let Some(db) = &self.db else {
            out.resize_with(files.len(), Known::default);
            return Ok(out);
        };
        let (c, console) = (db.lock(), self.console());
        let mut verdict = c.prepare(
            "SELECT verdict FROM game_files WHERE library = ? AND path = ? AND console = ? AND size = ? AND mtime = ? AND version = ?",
        )?;
        let mut said = c.prepare("SELECT action, console FROM game_decisions WHERE library = ? AND path = ?")?;
        for f in files {
            let raw: Option<String> = verdict
                .query_row(params![self.library.id, f.path, console, f.size, f.mtime, GAME_JUDGE_VERSION], |r| r.get(0))
                .optional()?;
            let (action, console) =
                said.query_row(params![self.library.id, f.path], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or_default();
            out.push(Known { verdict: raw.and_then(|r| serde_json::from_str(&r).ok()), action, console });
        }
        Ok(out)
    }

    /// Keeps what came of one folder.
    fn save(
        &self,
        files: &[ScanFile],
        fresh: &[(usize, GameVerdict, bool)],
        notes: &[Note],
        games: &[(&Found, String)],
    ) -> Result<(), ScanError> {
        let Some(db) = &self.db else { return Ok(()) };
        let lib = self.library.id;
        let console = self.console();
        let mut c = db.lock();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO game_files(library, path, console, size, mtime, version, verdict) VALUES(?,?,?,?,?,?,?)
                 ON CONFLICT(library, path) DO UPDATE SET console = excluded.console, size = excluded.size, mtime = excluded.mtime, version = excluded.version, verdict = excluded.verdict",
            )?;
            for (i, v, sure) in fresh {
                let f = &files[*i];
                let raw = serde_json::to_string(v).map_err(|e| ScanError::Store(e.to_string()))?;
                st.execute(params![lib, f.path, console, f.size, f.mtime, if *sure { GAME_JUDGE_VERSION } else { 0 }, raw])?;
            }
            let mut st = tx.prepare("DELETE FROM game_review WHERE library = ? AND path = ? AND ? = 0")?;
            let noted: HashSet<&str> = notes.iter().map(|n| n.path.as_str()).collect();
            for f in files {
                st.execute(params![lib, f.path, noted.contains(f.path.as_str())])?;
            }
            // A line keeps its id while it's about the same file.
            let mut st = tx.prepare(
                "INSERT INTO game_review(library, path, size, kind, reason, suggest, console) VALUES(?,?,?,?,?,?,?)
                 ON CONFLICT(library, path) DO UPDATE SET size = excluded.size, kind = excluded.kind, reason = excluded.reason, suggest = excluded.suggest, console = excluded.console",
            )?;
            for n in notes {
                let suggest = serde_json::to_string(&n.suggest).unwrap_or_else(|_| "[]".into());
                st.execute(params![lib, n.path, n.size, n.kind, n.reason, suggest, n.console])?;
            }
            // A game is known by its first disc.
            let mut heads: BTreeMap<String, (&Found, &str, String)> = BTreeMap::new();
            let mut under: HashSet<&str> = HashSet::new();
            for (g, tagline) in games {
                let Some(set) = self.sets.get(&g.set).filter(|s| g.disc > 0 && s.len() > 1) else {
                    heads.insert(g.path.clone(), (g, tagline, String::new()));
                    continue;
                };
                let list: Vec<SavedDisc> = set.iter().map(|(d, p)| SavedDisc { disc: *d, path: p.clone() }).collect();
                let head = list[0].path.clone();
                under.extend(set.values().filter(|p| **p != head).map(String::as_str));
                let discs = serde_json::to_string(&list).unwrap_or_default();
                heads.entry(head).or_insert((g, tagline, discs));
            }
            let mut st = tx.prepare(
                "INSERT INTO game_items(library, path, console, tagline, discs) VALUES(?,?,?,?,?)
                 ON CONFLICT(library, path) DO UPDATE SET console = excluded.console, tagline = excluded.tagline, discs = excluded.discs",
            )?;
            let mut serial = tx.prepare(
                "INSERT INTO game_serials(library, path, serial) VALUES(?,?,?) ON CONFLICT(library, path) DO UPDATE SET serial = excluded.serial",
            )?;
            for (path, (g, tagline, discs)) in &heads {
                st.execute(params![lib, path, g.v.console, tagline, discs])?;
                if !g.v.serial.is_empty() && *path == g.path {
                    serial.execute(params![lib, path, g.v.serial])?;
                }
            }
            let mut st = tx.prepare("DELETE FROM game_items WHERE library = ? AND path = ?")?;
            for f in files.iter().map(|f| f.path.as_str()).filter(|p| !heads.contains_key(*p)) {
                if under.contains(f) || !self.sets.values().any(|s| s.values().next().is_some_and(|h| h == f)) {
                    st.execute(params![lib, f])?;
                }
            }
            for p in under {
                st.execute(params![lib, p])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Ends the scan: files that have gone are forgotten, and versions of one game go under one
    /// tile. How many games the library has, counting versions once. `complete` says the whole
    /// library was sent, so a folder that wasn't is gone.
    pub fn finish(mut self, complete: bool) -> Result<usize, ScanError> {
        if let Some(mut l) = self.lister.take() {
            l.close();
        }
        let Some(db) = self.db.clone() else { return Ok(0) };
        let lib = self.library.id;
        let mut c = db.lock();
        let tx = c.transaction()?;
        for table in ["game_files", "game_review", "game_items"] {
            let gone: Vec<String> = {
                let mut st = tx.prepare(&format!("SELECT path FROM {table} WHERE library = ?"))?;
                let all = st.query_map([lib], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                all.into_iter().filter(|p| !self.seen.contains(p) && (complete || self.whole.contains(&gopath::dir(p)))).collect()
            };
            let mut st = tx.prepare(&format!("DELETE FROM {table} WHERE library = ? AND path = ?"))?;
            for p in gone {
                st.execute(params![lib, p])?;
            }
        }
        let own: HashSet<String> = {
            let mut st = tx.prepare("SELECT path FROM game_decisions WHERE library = ? AND action = 'own'")?;
            let rows = st.query_map([lib], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut games: Vec<ListedGame> = {
            let mut st = tx.prepare("SELECT path, console, version_of, label FROM game_items WHERE library = ? ORDER BY path")?;
            let rows = st.query_map([lib], |r| {
                Ok(ListedGame { path: r.get(0)?, console: r.get(1)?, version_of: r.get(2)?, version_label: r.get(3)? })
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let before: Vec<(String, String)> = games.iter().map(|g| (g.version_of.clone(), g.version_label.clone())).collect();
        let heads: HashSet<String> = games.iter().map(|g| g.version_of.clone()).filter(|h| !h.is_empty()).collect();
        link_versions(&mut games, &own, &heads);
        {
            let mut st = tx.prepare("UPDATE game_items SET version_of = ?, label = ? WHERE library = ? AND path = ?")?;
            for (g, was) in games.iter().zip(&before) {
                if (&g.version_of, &g.version_label) != (&was.0, &was.1) {
                    st.execute(params![g.version_of, g.version_label, lib, g.path])?;
                }
            }
        }
        tx.commit()?;
        Ok(games.iter().filter(|g| g.version_of.is_empty()).count())
    }
}

#[derive(Default)]
struct Known {
    verdict: Option<GameVerdict>,
    action: String,
    console: String,
}

fn note(f: &ScanFile, kind: &str, reason: &str, console: &str, suggest: &[String]) -> Note {
    Note {
        path: f.path.clone(),
        size: f.size,
        kind: kind.into(),
        reason: reason.into(),
        suggest: suggest.to_vec(),
        console: console.into(),
    }
}

/// The file with a sheet's first data track: the sheet's own, or that of the first sheet a playlist
/// names.
fn main_track(batch: &Batch<'_>, data: &str) -> Option<String> {
    if !is_sheet(data) {
        return Some(data.into());
    }
    let s = gameid::read_sheet_in(batch, Path::new(data)).ok()?;
    s.data.map(|d| d.to_string_lossy().replace('\\', "/")).filter(|d| !is_sheet(d))
}

/// The biggest cartridge dump read again for its checksum without a copier's header.
const MOST_STRIPPED: i64 = 32 << 20;

/// A cartridge dump's checksum without the header a copier put before it: catalogues list some
/// dumps with it and some without.
fn without_header(batch: &Batch<'_>, f: &ScanFile) -> Option<u32> {
    let ext = gopath::file_ext(&f.path).to_lowercase();
    if f.size > MOST_STRIPPED || !matches!(ext.as_str(), ".nes" | ".fds" | ".a78" | ".lnx" | ".smc" | ".sfc" | ".fig" | ".swc") {
        return None;
    }
    let (r, _) = batch.open(Path::new(&f.path)).ok()?;
    let mut head = [0; 128];
    let n = r.read_at(&mut head, 0).ok()?;
    let mut at = u64::try_from(wittyplay_meta::identify::copier_header(f.size, &ext, &head[..n])).ok().filter(|s| *s > 0)?;
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0; PIECE];
    loop {
        if batch.time_left().is_zero() {
            return None;
        }
        match batch.read_full(&f.path, &mut buf, at).ok()? {
            0 => return Some(h.finalize()),
            n => {
                h.update(&buf[..n]);
                at += n as u64;
            }
        }
    }
}

/// What a file is, by its own bytes: for a caller with the file in hand.
pub(crate) fn sniff(batch: &Batch<'_>, path: &str) -> io::Result<Finding> {
    match gameid::sniff_in(batch, Path::new(path)) {
        Ok(f) if f.kind == Kind::Data && gopath::file_ext(path).eq_ignore_ascii_case(".m3u") && elsewhere(batch, path) => {
            let proof = "This playlist names discs in folders of their own, which are listed by themselves.".into();
            Ok(Finding { kind: Kind::Other, proof, ..Default::default() })
        }
        r => r,
    }
}

/// Whether a playlist names files in other folders.
fn elsewhere(batch: &Batch<'_>, path: &str) -> bool {
    let mut b = vec![0; BLOCK];
    let n = batch.read_full(path, &mut b, 0).unwrap_or(0);
    String::from_utf8_lossy(&b[..n]).lines().map(str::trim).any(|l| !l.starts_with('#') && l.trim_start_matches("./").contains(['/', '\\']))
}
