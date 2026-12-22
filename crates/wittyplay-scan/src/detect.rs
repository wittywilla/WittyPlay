//! Deciding what a file in a games library is. A file's name is where the question starts, not
//! where it ends: a folder and an extension make a guess, and the file's own bytes settle it (see
//! `wittyplay-gameid`). A verdict says how sure it is, and why. A file that can't be shown to be a
//! game doesn't become one: it goes on the "needs a look" list with a reason and a suggestion, so
//! one click settles it. What's plainly not a game goes on the "left out" list, where it can be
//! looked at and overruled.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use wittyplay_archive::{Entry, Lister, Listing, SCAN_BUDGET};
use wittyplay_core::Console;
use wittyplay_gameid::{self as gameid, Finding, Folder, Kind, Quality};

use crate::folder::{Batch, PIECE, ScanFile, sniff};
use crate::gopath;
use crate::names::{clean_name, name_key};

/// Raised when these rules change, so that scans judge again.
pub const GAME_JUDGE_VERSION: i64 = 3;

/// The file's own header proves it.
pub const HOW_BYTES: &str = "bytes";
/// An extension only one console uses.
pub const HOW_EXT: &str = "extension";
/// The folder or library says so, and nothing in the file disagrees.
pub const HOW_FOLDER: &str = "folder";
/// A person said so.
pub const HOW_CHOSEN: &str = "chosen";

/// What wants a person's attention.
pub const REVIEW_NEEDS: &str = "needs";
/// A game, listed, that can't play as it is.
pub const REVIEW_BLOCKED: &str = "blocked";
/// The same game as another file.
pub const REVIEW_DUPLICATE: &str = "duplicate";
/// A person said it isn't a game.
pub const REVIEW_IGNORED: &str = "ignored";

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}
fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}
fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}

/// What a scan decided about one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameVerdict {
    /// What it's for, when it's a game. Empty when it's left out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub console: String,
    /// How it was decided: one of the `HOW_` words.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub how: String,
    /// How sure, out of 100.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub sure: i64,
    /// Why, in words for a person.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proof: String,
    /// What the file calls itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The product code the file carries.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub serial: String,
    /// The region the file says it's from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// Why a game can't play as it is, such as encryption.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
    /// A game that only runs on a newer model of its console.
    #[serde(rename = "newOnly", skip_serializing_if = "is_false")]
    pub new_only: bool,
    /// What it's left out as: `needs`, or a [`Kind`] word.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub left: String,
    /// Why it's left out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Consoles it might be, best first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggest: Vec<String>,
    /// For an archive, the file inside that would be played.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entry: String,
    /// How many game files an archive holds.
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub entries: usize,
    /// What to call the game, when the file's own name won't do.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The size of the game's main file, for finding duplicates.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub payload: i64,
    /// Its checksum, or 0 when it isn't known.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub crc: u32,
    /// The checksums catalogues may know the game by, best first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub crcs: Vec<u32>,
    /// The size those are of, when it isn't `payload`.
    #[serde(rename = "crcSize", skip_serializing_if = "is_zero_i64")]
    pub crc_size: i64,
    /// Those of other versions in the same archive.
    #[serde(rename = "altCrcs", skip_serializing_if = "Vec::is_empty")]
    pub alt_crcs: Vec<u32>,
    /// The files beside it that a sheet names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

impl GameVerdict {
    /// Says it's a game, listed.
    pub fn is_game(&self) -> bool {
        !self.console.is_empty() && self.left.is_empty()
    }
}

/// The list of consoles, kept for a scan: WittyPlay's own (with the custom consoles), read once at
/// the start of each scan in case someone has added one.
pub struct ConsoleTable {
    list: Arc<Vec<Console>>,
    ids: HashMap<String, usize>,
    only: HashMap<String, String>,
    any: HashSet<String>,
}

/// A console in the table.
#[derive(Clone)]
pub struct ConsoleRef {
    list: Arc<Vec<Console>>,
    i: usize,
}

impl Deref for ConsoleRef {
    type Target = Console;
    fn deref(&self) -> &Console {
        &self.list[self.i]
    }
}

static CONSOLES_NOW: RwLock<Option<Arc<ConsoleTable>>> = RwLock::new(None);

/// Reads the list again. A scan starts with this, in case someone has added a console since the
/// last one.
pub fn fresh_consoles() -> Arc<ConsoleTable> {
    let list = wittyplay_core::all();
    let mut t = ConsoleTable { list: list.clone(), ids: HashMap::new(), only: HashMap::new(), any: HashSet::new() };
    for (i, c) in list.iter().enumerate() {
        t.ids.insert(c.id.clone(), i);
        for x in &c.extensions {
            t.only.entry(x.clone()).or_insert_with(|| c.id.clone());
            t.any.insert(x.clone());
        }
        for x in &c.shared {
            t.any.insert(x.clone());
        }
    }
    let t = Arc::new(t);
    *CONSOLES_NOW.write().unwrap_or_else(|e| e.into_inner()) = Some(t.clone());
    t
}

/// The consoles now in use.
pub fn consoles() -> Arc<ConsoleTable> {
    if let Some(t) = CONSOLES_NOW.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return t.clone();
    }
    fresh_consoles()
}

impl ConsoleTable {
    /// Every console, in the order of the table.
    pub fn list(&self) -> &[Console] {
        &self.list
    }

    /// A console by its id.
    pub fn by_id(&self, id: &str) -> Option<ConsoleRef> {
        self.ids.get(id).map(|i| ConsoleRef { list: self.list.clone(), i: *i })
    }

    /// The console an extension is the only one's, or "".
    pub fn by_extension(&self, ext: &str) -> &str {
        self.only.get(ext).map(String::as_str).unwrap_or("")
    }

    /// Whether any console uses this extension.
    pub fn known(&self, ext: &str) -> bool {
        self.any.contains(ext)
    }
}

fn accepts(id: &str, ext: &str) -> bool {
    consoles().by_id(id).is_some_and(|c| c.accepts(ext))
}

fn is_custom_console(id: &str) -> bool {
    wittyplay_core::customconsoles::is_custom_console(id)
}

/// What the path says: the console of the nearest folder named after one.
pub fn folder_hint(rel: &str) -> String {
    let mut dir = gopath::file_dir(rel);
    let t = consoles();
    while dir != "." && dir != "/" && !dir.is_empty() {
        for name in hint_names(&gopath::base(&dir)) {
            for c in t.list() {
                if !c.hidden && c.aliases.contains(&name) {
                    return c.id.clone();
                }
            }
        }
        dir = gopath::dir(&dir);
    }
    String::new()
}

fn normal_name(s: &str) -> String {
    s.to_lowercase().chars().filter(|r| r.is_ascii_lowercase() || r.is_ascii_digit()).collect()
}

/// What a folder's name might mean, most exact first: "Super Nintendo (SNES)" is all of that, and
/// "Super Nintendo", and "SNES".
fn hint_names(folder: &str) -> Vec<String> {
    let mut names = vec![normal_name(folder)];
    if let Some((before, rest)) = folder.split_once('(') {
        let inner = rest.split(')').next().unwrap_or("");
        names.push(normal_name(before));
        names.push(normal_name(inner));
    }
    names
}

/// The consoles whose every game has a header their cores rely on. A file for one of them without
/// it won't play, whatever it's called.
fn must_have_header(c: &str) -> bool {
    matches!(
        c,
        "switch2"
            | "gb"
            | "gba"
            | "n64"
            | "nds"
            | "ngp"
            | "ps1"
            | "ps2"
            | "psp"
            | "3ds"
            | gameid::GAMECUBE
            | gameid::WII
            | gameid::WII_U
            | gameid::PS3
            | gameid::XBOX
            | gameid::SWITCH
    )
}

/// Formats a header can't be read from here: compressed in a way that would take a decoder of its
/// own, or with one offset nothing can guess. They go by where they're kept. Nothing about them
/// speaks against the folder. Includes a GameCube disc embedded in another (.tgc), and a Switch
/// content file (.nca), which is encrypted from its very first byte.
fn opaque_ext(x: &str) -> bool {
    matches!(
        x,
        ".chd"
            | ".cdi"
            | ".nrg"
            | ".mdf"
            | ".gz"
            | ".zcci"
            | ".zcxi"
            | ".z3dsx"
            | ".bcci"
            | ".bcxi"
            | ".elf"
            | ".axf"
            | ".gdi"
            | ".toc"
            | ".ccd"
            | ".m3u"
            | ".cue"
            | ".tgc"
            | ".nca"
    )
}

/// Extensions that belong to a console's cartridges, but are also what other things are often
/// called, so they need a header as well: .md is usually text, .dmg a Mac disk image, .vb source
/// code, .ws a script, .bs and .app anything.
fn ext_has_no_proof(x: &str) -> bool {
    matches!(x, ".md" | ".bin" | ".iso" | ".img" | ".dmg" | ".cgb" | ".sgb" | ".app")
}

/// The consoles whose games come on DVDs, or discs made like them.
fn dvd_console(c: &str) -> bool {
    matches!(c, "ps2" | "psp" | gameid::GAMECUBE | gameid::WII | gameid::XBOX)
}

/// Consoles with no header to check, so .bin is as good a name as any there.
fn headerless(c: &str) -> bool {
    matches!(c, "a2600" | "a7800" | "pce" | "vb" | "ws")
}

/// Smaller than any real cartridge. Below it, a name proves nothing.
const MIN_CARTRIDGE: i64 = 2 << 10;

/// A console's name, for messages.
pub fn console_name(id: &str) -> String {
    if let Some(c) = consoles().by_id(id) {
        return c.name.clone();
    }
    match id {
        gameid::SEGA_32X => "Sega 32X",
        gameid::SEGA_CD => "Sega CD",
        gameid::SATURN => "Sega Saturn",
        gameid::GAMECUBE => "Nintendo GameCube",
        gameid::WII => "Nintendo Wii",
        gameid::XBOX => "Xbox",
        gameid::WII_U => "Nintendo Wii U",
        gameid::PS3 => "PlayStation 3",
        gameid::SWITCH => "Nintendo Switch",
        gameid::THREE_DO => "3DO",
        gameid::PCFX => "PC-FX",
        gameid::NEO_GEO_CD => "Neo Geo CD",
        _ => id,
    }
    .to_string()
}

pub(crate) fn needs_look(why: impl Into<String>, suggest: &[&str]) -> GameVerdict {
    let mut clean: Vec<String> = Vec::new();
    let t = consoles();
    for s in suggest {
        if !s.is_empty() && !clean.iter().any(|c| c == s) && t.by_id(s).is_some() {
            clean.push(s.to_string());
        }
    }
    GameVerdict { left: REVIEW_NEEDS.into(), why: why.into(), suggest: clean, ..Default::default() }
}

fn left_out(kind: Kind, why: impl Into<String>, suggest: &[&str]) -> GameVerdict {
    let mut v = needs_look(why, suggest);
    v.left = kind.as_str().into();
    v
}

/// The verdict for a game.
pub(crate) fn accept(console: &str, how: &str, sure: i64, proof: impl Into<String>) -> GameVerdict {
    GameVerdict { console: console.into(), how: how.into(), sure, proof: proof.into(), ..Default::default() }
}

pub(crate) fn proven(f: &Finding, library: &str) -> GameVerdict {
    if consoles().by_id(&f.console).is_none() {
        return needs_look(
            format!("This is a {} disc or cartridge. {} This server has no core for that console.", console_name(&f.console), f.proof),
            &[library],
        );
    }
    let mut v = accept(&f.console, HOW_BYTES, 100, f.proof.clone());
    v.title = f.title.clone();
    v.serial = f.serial.clone();
    v.region = f.region.clone();
    v.new_only = f.new_only;
    // An encrypted 3DS file can't play here. Switch and Wii U games are encrypted as a rule, and a
    // standalone emulator plays them with keys from the owner's own console: they're listed like
    // any other game, and their proof says so.
    if f.encrypted && !f.needs_keys {
        v.problem = "encrypted".into();
    }
    v
}

fn lower_ext(p: &str) -> String {
    gopath::file_ext(p).to_lowercase()
}

/// An archive up to this size is copied here whole to be read.
const WHOLE: i64 = 64 << 20;
/// Of a bigger one, this much of its start and of its end, where these formats keep their lists.
const ENDS: i64 = 4 << 20;

/// Why an archive wasn't looked into, beyond what its reader says.
const LARGE: &str = "large";
const LATER: &str = "later";

/// One look at one file of a folder.
pub(crate) struct Judge<'a> {
    batch: &'a Batch<'a>,
    lister: &'a mut Option<Lister>,
    /// Where an archive's copy is while it's read.
    copy: Option<tempfile::TempDir>,
    /// Only the archive's ends were copied.
    ends: bool,
    peeked: bool,
    /// An archive's reader was asked something.
    pub opened: bool,
    /// The verdict rests on a real look at the file.
    pub sure: bool,
}

impl<'a> Judge<'a> {
    pub fn new(batch: &'a Batch<'a>, lister: &'a mut Option<Lister>) -> Judge<'a> {
        Judge { batch, lister, copy: None, ends: false, peeked: false, opened: false, sure: true }
    }

    /// Decides about a file, or an archive. An empty verdict means nothing need be said of it:
    /// pictures, text and whatever else lives in a games folder. `rel` is where it sits, for what its
    /// folders are named.
    pub fn judge(&mut self, p: &str, rel: &str, library: &str, size: i64) -> GameVerdict {
        let name = gopath::file_base(p);
        let is_gz = gopath::file_ext(&name).eq_ignore_ascii_case(".gz");
        if wittyplay_archive::is_archive(&name) && !is_gz {
            return self.judge_archive(p, rel, library);
        }
        if is_gz {
            // Only a compressed PS2 image is plain .gz; anything else is an archive like any other.
            let stem = &name[..name.len() - 3];
            let inner = gopath::ext(stem).to_lowercase();
            if !library.eq_ignore_ascii_case("ps2") && inner != ".iso" {
                return self.judge_archive(p, rel, library);
            }
        }
        self.judge_file(p, rel, library, size)
    }

    /// Decides about one file that isn't an archive.
    fn judge_file(&mut self, p: &str, rel: &str, library: &str, size: i64) -> GameVerdict {
        let ext = lower_ext(p);
        let base = gopath::file_base(p);
        let stem = base[..base.len() - gopath::ext(&base).len()].to_string();
        let mut hint = library.to_string();
        if hint == wittyplay_core::AUTO || hint.is_empty() {
            hint = folder_hint(rel);
        }
        let t = consoles();
        if !t.known(&ext) && (hint.is_empty() || !accepts(&hint, &ext)) {
            return GameVerdict::default();
        }
        // A console someone added themselves: only they know what its files look like. The built-in
        // test console's files are whatever a test writes.
        if let Some(c) = t.by_id(&hint)
            && (is_custom_console(&hint) || c.hidden)
            && c.accepts(&ext)
        {
            return accept(&hint, HOW_FOLDER, 70, "It's in a folder or library for this console.");
        }
        let only = t.by_extension(&ext);
        if !only.is_empty() && (is_custom_console(only) || t.by_id(only).is_some_and(|c| c.hidden)) {
            return accept(only, HOW_EXT, 70, format!("Only this console uses {ext} files."));
        }
        let Ok(f) = sniff(self.batch, p) else {
            // Not an answer about the file: the next scan looks again.
            self.sure = false;
            if accepts(&hint, &ext) {
                return accept(&hint, HOW_FOLDER, 40, "It couldn't be read just now, so this goes by its folder.");
            }
            if !only.is_empty() && !ext_has_no_proof(&ext) {
                return accept(only, HOW_EXT, 40, format!("It couldn't be read just now. Only {} uses {ext} files.", console_name(only)));
            }
            return GameVerdict::default();
        };
        decide(&f, &ext, &stem, &hint, library, size, &|console: &str| match self.batch.open(Path::new(p)) {
            Ok((h, _)) => gameid::check_for(console, &*h, size),
            Err(_) => (true, String::new()),
        })
    }

    /// Copies an archive here, with its other volumes: its reader is a process of its own, that
    /// opens files.
    fn copy_here(&mut self, p: &str) -> Result<PathBuf, String> {
        let name = gopath::base(p);
        if let Some(d) = &self.copy {
            return Ok(d.path().join(&name));
        }
        let stem = wittyplay_archive::base_name(&name);
        let volumes: Vec<&ScanFile> = self
            .batch
            .paths()
            .filter(|q| {
                let b = gopath::base(q);
                *q == p || (wittyplay_archive::is_later_volume(&b) && wittyplay_archive::base_name(&b) == stem)
            })
            .filter_map(|q| self.batch.file(q))
            .collect();
        let all: i64 = volumes.iter().map(|f| f.size).sum();
        self.ends = all > WHOLE;
        if self.ends && (volumes.len() > 1 || !matches!(lower_ext(p).as_str(), ".zip" | ".7z")) {
            return Err(LARGE.into());
        }
        let damaged = |_| wittyplay_archive::ERR_UNAVAILABLE.code.to_string();
        let dir = tempfile::Builder::new().prefix("wittyplay-scan-").tempdir().map_err(damaged)?;
        let mut buf = vec![0; PIECE];
        for f in volumes {
            let mut out = File::create(dir.path().join(gopath::base(&f.path))).map_err(damaged)?;
            out.set_len(f.size.max(0) as u64).map_err(damaged)?;
            let spans = if self.ends { vec![(0, ENDS), (f.size - ENDS, f.size)] } else { vec![(0, f.size)] };
            for (from, to) in spans {
                out.seek(SeekFrom::Start(from as u64)).map_err(damaged)?;
                let mut at = from;
                while at < to {
                    if self.batch.time_left().is_zero() {
                        return Err(LATER.into());
                    }
                    let n = buf.len().min((to - at) as usize);
                    let n = self.batch.read_full(&f.path, &mut buf[..n], at as u64).map_err(|_| LATER.to_string())?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n]).map_err(damaged)?;
                    at += n as i64;
                }
            }
        }
        let here = dir.path().join(&name);
        self.copy = Some(dir);
        Ok(here)
    }

    fn reader(&mut self) -> &mut Lister {
        self.opened = true;
        let left = self.batch.time_left().max(Duration::from_millis(100));
        let l = self.lister.get_or_insert_with(Lister::new);
        l.set_timeout(left);
        l
    }

    /// Reads what an archive holds, or says why it can't be read (the error's code).
    fn listing(&mut self, p: &str) -> Result<Listing, String> {
        let here = self.copy_here(p)?;
        self.reader().list(&here, SCAN_BUDGET).map_err(|e| {
            if self.batch.time_left().is_zero() {
                return LATER.into();
            }
            match e.code() {
                _ if self.ends => LARGE.into(),
                "" => wittyplay_archive::ERR_DAMAGED.code.to_string(),
                code => code.to_string(),
            }
        })
    }

    /// Looks at the start of one file in an archive. A file that can't be reached says nothing, and
    /// doesn't count against the archive: see `peeked`.
    fn peek(&mut self, p: &str, e: &Entry) -> Finding {
        if self.ends {
            return Finding::default();
        }
        let Ok(here) = self.copy_here(p) else { return Finding::default() };
        let Ok(b) = self.reader().peek(&here, &e.name) else {
            self.sure &= !self.batch.time_left().is_zero();
            return Finding::default();
        };
        self.peeked = true;
        let size = if e.size <= 0 { b.len() as i64 } else { e.size };
        gameid::sniff_head(&b, size)
    }
}

/// What's the same for a file and for a file inside an archive.
pub fn decide(
    f: &Finding,
    ext: &str,
    stem: &str,
    hint: &str,
    library: &str,
    size: i64,
    fits: &dyn Fn(&str) -> (bool, String),
) -> GameVerdict {
    match f.kind {
        Kind::Bios | Kind::Update | Kind::Dlc | Kind::Utility | Kind::Audio | Kind::Other => {
            return left_out(f.kind, f.proof.clone(), &[hint]);
        }
        Kind::Data => return needs_look(f.proof.clone(), &[hint]),
        _ => {}
    }
    let (kind, why) = gameid::classify_name(stem);
    if kind != Kind::Unknown {
        return left_out(kind, why, &[hint, &f.console]);
    }
    if gameid::track_number(stem) > 1 && !f.proven() {
        return left_out(Kind::Data, "This is one track of a disc, with no cue sheet to say which game it belongs to.", &[hint]);
    }
    let t = consoles();
    if f.proven() {
        let mut f = f.clone();
        // A Switch 2 game's file looks like a Switch game's: the folder or library says which.
        if f.console == "switch" && hint == "switch2" {
            f.console = "switch2".into();
            f.proof.push_str(" Its folder or library says it's for the Switch 2, which its file can't.");
        }
        let mut v = proven(&f, hint);
        if !library.is_empty() && library != wittyplay_core::AUTO && !v.console.is_empty() && v.console != library {
            return needs_look(
                format!("This library is set to {}, but this file is for {}. {}", console_name(library), console_name(&v.console), f.proof),
                &[&v.console.clone(), library],
            );
        } else if !hint.is_empty() && !v.console.is_empty() && v.console != hint {
            v.proof.push_str(&format!(" It's kept in a folder named for {}, but the file itself decides.", console_name(hint)));
        }
        return v;
    }
    if !hint.is_empty() {
        return decide_by_folder(f, ext, hint, size, fits);
    }
    // No folder or library to go on, and nothing in the file.
    let only = t.by_extension(ext).to_string();
    if !only.is_empty() && !ext_has_no_proof(ext) && !must_have_header(&only) && size >= MIN_CARTRIDGE {
        let (ok, why) = fits(&only);
        if ok {
            return accept(&only, HOW_EXT, 60, format!("Only {} uses {ext} files. {why}", console_name(&only)));
        }
    }
    let mut why = "Nothing in this file says which console it's for, and neither does its folder.".to_string();
    if !f.proof.is_empty() {
        why = format!("{} Neither does its folder.", f.proof);
    }
    needs_look(why, &[&only])
}

/// The folder or library says which console, and the file can't confirm it.
fn decide_by_folder(f: &Finding, ext: &str, hint: &str, size: i64, fits: &dyn Fn(&str) -> (bool, String)) -> GameVerdict {
    let t = consoles();
    let name = console_name(hint);
    if !accepts(hint, ext) {
        let only = t.by_extension(ext);
        if !only.is_empty() {
            return needs_look(format!("It's in a folder for {name}, but only {} uses {ext} files.", console_name(only)), &[only, hint]);
        }
        return GameVerdict::default();
    }
    let mut proof = format!("Its folder is named for this console, and {ext} files are what it uses.");
    if opaque_ext(ext) {
        if f.media == "gd" && hint != "dc" {
            return needs_look(format!("This is a GD-ROM, which only a Dreamcast uses, in a folder for {name}."), &["dc", hint]);
        }
        if f.media == "dvd" && !dvd_console(hint) {
            return needs_look(format!("This is a DVD image, in a folder for {name}, which doesn't use DVDs."), &[hint]);
        }
        return accept(hint, HOW_FOLDER, 70, proof);
    }
    if must_have_header(hint) || (ext_has_no_proof(ext) && !headerless(hint)) {
        let mut why = format!(
            "It's in a folder for {name}, but it doesn't have the header every {name} game has, so a core won't be able to start it."
        );
        if !f.proof.is_empty() {
            why = format!("It's in a folder for {name}, but: {}", f.proof);
        }
        return needs_look(why, &[hint]);
    }
    if size < MIN_CARTRIDGE {
        return needs_look(format!("It's in a folder for {name}, but at {size} bytes it's too small to be a game."), &[hint]);
    }
    let (ok, why) = fits(hint);
    if !ok {
        return needs_look(format!("It's in a folder for {name}. {why}"), &[hint]);
    } else if !why.is_empty() {
        proof = format!("Its folder is named for this console. {why}");
    }
    accept(hint, HOW_FOLDER, 75, proof)
}

// ---------------------------------------------------------------- archives

static GENERIC_STEM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:game|rom|disc|disk|image|dump|file|data|new( folder)?|untitled)[\t\n\x0C\r _-]*[0-9]*$")
        .unwrap_or_else(|e| panic!("pattern: {e}"))
});

fn ext_of(name: &str) -> String {
    gopath::ext(name).to_lowercase()
}

fn is_sheet_ext(x: &str) -> bool {
    matches!(x, ".cue" | ".gdi" | ".m3u" | ".ccd" | ".toc")
}

impl Judge<'_> {
    /// Decides about an archive from what it lists, and looks inside only when the names can't
    /// settle it.
    fn judge_archive(&mut self, p: &str, rel: &str, library: &str) -> GameVerdict {
        let name = gopath::file_base(p);
        if wittyplay_archive::is_later_volume(&name) {
            return GameVerdict::default();
        }
        let mut hint = library.to_string();
        if hint == wittyplay_core::AUTO || hint.is_empty() {
            hint = folder_hint(rel);
        }
        let stem = wittyplay_archive::base_name(&name);
        let l = match self.listing(p) {
            Ok(l) => l,
            Err(problem) if problem == LARGE || problem == LATER => {
                self.sure = problem == LARGE;
                let why = if self.sure { "It's too large to look inside during a scan" } else { "It couldn't be read just now" };
                if hint.is_empty() {
                    return needs_look(format!("{why}, and its folder doesn't say which console it's for."), &[]);
                }
                return accept(&hint, HOW_FOLDER, 50, format!("{why}, so this goes by its folder."));
            }
            Err(problem) => return needs_look(archive_problem(&problem), &[&hint]),
        };
        let t = consoles();
        // What's in it that any console could use. Anything else is a readme or a picture.
        let entries: Vec<Entry> = l
            .entries
            .iter()
            .filter(|e| {
                let x = ext_of(&e.name);
                t.known(&x) || (!hint.is_empty() && accepts(&hint, &x))
            })
            .cloned()
            .collect();
        if entries.is_empty() {
            if !hint.is_empty() {
                return left_out(Kind::Other, format!("This archive has no game file in it for {}.", console_name(&hint)), &[&hint]);
            }
            return GameVerdict::default();
        }
        // Whose are they? An extension only one console uses counts, by how much of the archive it
        // is: a small readme.md can't outvote a big .bin.
        let mut bytes_for: HashMap<String, i64> = HashMap::new();
        let mut total: i64 = 0;
        for e in &entries {
            let x = ext_of(&e.name);
            let sz = e.size.max(1);
            total += sz;
            let c = t.by_extension(&x);
            if !c.is_empty() && !ext_has_no_proof(&x) {
                *bytes_for.entry(c.to_string()).or_default() += sz;
            }
        }
        let mut exclusive = String::new();
        let mut most: i64 = 0;
        for (c, n) in &bytes_for {
            if *n > most || (*n == most && *c < exclusive) {
                exclusive = c.clone();
                most = *n;
            }
        }
        if most * 2 < total {
            exclusive.clear(); // mostly files that say nothing
        }
        let mut console = hint.clone();
        let hc = t.by_id(&hint);
        if !exclusive.is_empty() && !hc.as_ref().is_some_and(|c| wittyplay_archive::holds_game(&exts_of(&entries), c)) {
            console = exclusive.clone();
        }
        if console.is_empty() {
            console = exclusive;
        }
        match t.by_id(&console) {
            Some(c) if wittyplay_archive::holds_game(&exts_of(&entries), &c) => self.judge_set(p, &stem, &l, &c, &entries, &hint, library),
            _ => self.judge_ambiguous(p, &stem, &l, &entries, &hint, library),
        }
    }

    /// For an archive whose files could belong to several consoles: its main file has to say.
    fn judge_ambiguous(&mut self, p: &str, stem: &str, l: &Listing, entries: &[Entry], hint: &str, library: &str) -> GameVerdict {
        let main = main_entry(entries);
        let f = self.peek(p, &main);
        if f.kind != Kind::Unknown && f.kind != Kind::Game {
            return left_out(f.kind, format!("Inside the archive: {}", f.proof), &[hint]);
        }
        if !f.proven() {
            if !hint.is_empty() {
                return needs_look(
                    format!(
                        "It's in a folder for {}, but what's in this archive doesn't have what a {} game has.",
                        console_name(hint),
                        console_name(hint)
                    ),
                    &[hint],
                );
            }
            return needs_look("Nothing in this archive says which console it's for, and neither does its folder.", &[]);
        }
        let Some(c) = consoles().by_id(&f.console) else {
            return needs_look(
                format!("This archive holds a {} game. This server has no core for that console.", console_name(&f.console)),
                &[hint],
            );
        };
        self.judge_set(p, stem, l, &c, entries, hint, library)
    }

    /// Decides about an archive once it's known whose files it holds: whether they're games at
    /// all, whether they're one game, and which of them to play.
    #[allow(clippy::too_many_arguments)]
    fn judge_set(&mut self, p: &str, stem: &str, l: &Listing, c: &Console, entries: &[Entry], hint: &str, library: &str) -> GameVerdict {
        let mut mine: Vec<Entry> = entries.iter().filter(|e| c.accepts(&ext_of(&e.name))).cloned().collect();
        let all = mine.len();
        // Tiny files beside a real one aren't versions of it: a readme.md is no Mega Drive game.
        let biggest = mine.iter().map(|e| e.size).max().unwrap_or(0);
        mine.retain(|e| is_sheet_ext(&ext_of(&e.name)) || e.size * 64 >= biggest);

        let mut kinds: HashMap<Kind, usize> = HashMap::new();
        let mut quality: HashMap<Quality, usize> = HashMap::new();
        let mut titles: HashSet<String> = HashSet::new();
        let (stem_title, _) = clean_name(stem);
        let stem_key = name_key(&stem_title);
        let mut stem_matches = false;
        for e in &mine {
            let base = gopath::base(&e.name);
            let s = &base[..base.len() - gopath::ext(&base).len()];
            let (k, _) = gameid::classify_name(s);
            *kinds.entry(k).or_default() += 1;
            *quality.entry(gameid::quality_of(s)).or_default() += 1;
            if k == Kind::Unknown {
                let (t, _) = clean_name(s);
                let key = name_key(&t);
                // One game's versions, or one series: a set is named for what it holds.
                if key == stem_key || key.starts_with(&format!("{stem_key} ")) || same_start(&key, &stem_key) {
                    stem_matches = true;
                }
                titles.insert(key);
            }
        }
        // Everything in it is one thing that isn't a game.
        for kind in [Kind::Bios, Kind::Utility, Kind::Update, Kind::Dlc] {
            if kinds.get(&kind).copied().unwrap_or(0) == mine.len() {
                return left_out(kind, what_it_holds(kind), &[&c.id]);
            }
        }
        let (k, why) = gameid::classify_name(stem);
        if k != Kind::Unknown && kinds.get(&Kind::Unknown).copied().unwrap_or(0) == 0 {
            return left_out(k, why, &[&c.id]);
        }
        // A pack of unrelated things has no single game to list. A collection of versions of one
        // game, however many, always has something named like the archive.
        let q = |k: Quality| quality.get(&k).copied().unwrap_or(0);
        if q(Quality::PublicDomain) == mine.len() && mine.len() > 1 {
            return needs_look(
                format!(
                    "This archive holds {all} homemade demos and programs, not one game. They can't be listed one by one while they're in one archive: unpack them to play them."
                ),
                &[&c.id],
            );
        } else if q(Quality::Hack) == mine.len() && titles.len() >= 4 {
            return needs_look(
                format!(
                    "This archive holds {} different fan-made hacks, not one game. They can't be listed one by one while they're in one archive: unpack them to play them.",
                    mine.len()
                ),
                &[&c.id],
            );
        } else if titles.len() >= 8 && !stem_matches {
            return needs_look(
                format!(
                    "This archive holds {} different titles, not one game. They can't be listed one by one while they're in one archive: unpack them to play them.",
                    titles.len()
                ),
                &[&c.id],
            );
        }

        let Ok(plan) = wittyplay_archive::choose(l, c, &gopath::file_base(p)) else {
            return needs_look(format!("Nothing in this archive plays on {}.", c.name), &[hint]);
        };
        let mut played = plan.entry.clone();
        if let Some(w) = plan.want.first() {
            played = w.name.clone();
            let pe = ext_of(&plan.entry);
            if plan.entry.contains('/') || pe == ".cue" || pe == ".gdi" || pe == ".m3u" {
                played = plan.entry.clone();
            }
        }
        // What's played has to be a game, even if something else in the set is.
        let pb = gopath::base(&played);
        let played_stem = pb[..pb.len() - gopath::ext(&pb).len()].to_string();
        let (k, why) = gameid::classify_name(&played_stem);
        if k != Kind::Unknown {
            return left_out(k, why, &[&c.id]);
        }
        let mut v = self.proof_for_set(p, c, &mine, &played, hint, library);
        if !v.left.is_empty() {
            return v;
        }
        if !library.is_empty() && library != wittyplay_core::AUTO && v.console != library {
            return needs_look(
                format!(
                    "This library is set to {}, but this archive holds a game for {}. {}",
                    console_name(library),
                    console_name(&v.console),
                    v.proof
                ),
                &[&v.console.clone(), library],
            );
        }
        v.entry = played;
        v.entries = mine.len();
        if gameid::is_slug(stem) || GENERIC_STEM_RE.is_match(stem) || stem.len() < 2 {
            v.name = played_stem;
        }
        let main = main_entry(&mine);
        v.payload = main.size;
        v.crc = main.crc;
        let id = wittyplay_meta::identify::identify_listing(l, &v.console, &gopath::file_base(p), "");
        (v.crcs, v.alt_crcs) = (id.crcs, id.alt_crcs);
        if id.size > 0 {
            v.crc_size = id.size;
        }
        v
    }

    /// Says how sure an archive's console is. Reading what's inside costs little in a zip, and in
    /// anything else when there's no better way to know, so that's when it's done.
    fn proof_for_set(&mut self, p: &str, c: &Console, mine: &[Entry], _played: &str, hint: &str, library: &str) -> GameVerdict {
        let t = consoles();
        let main = main_entry(mine);
        let x = ext_of(&main.name);
        let ambiguous = ext_has_no_proof(&x) || t.by_extension(&x).is_empty();
        if gopath::file_ext(p).eq_ignore_ascii_case(".zip") || ambiguous {
            let f = self.peek(p, &main);
            if f.proven() && f.console == c.id {
                let mut v = proven(&f, hint);
                v.proof = format!("Inside the archive: {}", f.proof);
                return v;
            } else if f.proven() {
                if t.by_id(&f.console).is_none() {
                    return needs_look(
                        format!("This archive holds a {} game. This server has no core for that console.", console_name(&f.console)),
                        &[hint],
                    );
                }
                if !library.is_empty() && library != wittyplay_core::AUTO && library != f.console {
                    return needs_look(
                        format!(
                            "This library is set to {}, but this archive holds a game for {}. {}",
                            console_name(library),
                            console_name(&f.console),
                            f.proof
                        ),
                        &[&f.console, library],
                    );
                }
                let mut v = proven(&f, hint);
                v.proof = format!("Inside the archive: {}", f.proof);
                return v;
            } else if f.kind != Kind::Unknown && f.kind != Kind::Game {
                return left_out(f.kind, format!("Inside the archive: {}", f.proof), &[&c.id]);
            } else if f.kind == Kind::Unknown && main.size > 0 && self.peeked && (must_have_header(&c.id) && !opaque_ext(&x)) {
                return needs_look(
                    format!("Its name and folder say {}, but the file inside doesn't have the header every {} game has.", c.name, c.name),
                    &[&c.id],
                );
            }
        }
        let only_mine = t.by_extension(&x) == c.id;
        if hint == c.id && only_mine && !ext_has_no_proof(&x) {
            return accept(
                &c.id,
                HOW_EXT,
                80,
                "Its folder is named for this console, and the file inside is a kind only this console uses.",
            );
        } else if hint == c.id {
            return accept(&c.id, HOW_FOLDER, 70, "Its folder is named for this console, and the file inside is a kind this console uses.");
        } else if !hint.is_empty() && only_mine {
            if !library.is_empty() && library != wittyplay_core::AUTO {
                return needs_look(
                    format!("This library is set to {}, but the file inside is a kind only {} uses.", console_name(library), c.name),
                    &[&c.id, library],
                );
            }
            return accept(&c.id, HOW_EXT, 70, format!("The file inside is a kind only {} uses, whatever its folder is called.", c.name));
        } else if only_mine {
            return accept(&c.id, HOW_EXT, 60, format!("The file inside is a kind only {} uses.", c.name));
        }
        needs_look("Nothing in this archive says which console it's for, and neither does its folder.", &[&c.id])
    }
}

fn exts_of(list: &[Entry]) -> Vec<String> {
    list.iter().map(|e| ext_of(&e.name)).collect()
}

pub(crate) fn archive_problem(code: &str) -> &'static str {
    use wittyplay_archive::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNSAFE};
    if code == ERR_ENCRYPTED.code {
        "This archive is protected by a password, so it can't be read. No password is ever tried."
    } else if code == ERR_DAMAGED.code {
        "This archive is damaged, or isn't really an archive."
    } else if code == ERR_TOO_BIG.code || code == ERR_TOO_MANY.code {
        "This archive is too large to read safely."
    } else if code == ERR_UNSAFE.code {
        "This archive has a file in it with a name that climbs out of its folder, so it was refused."
    } else {
        "This archive couldn't be read."
    }
}

/// The file holding the game: the biggest, leaving out what only describes one. A disc's first
/// track is usually it, and is usually biggest.
pub(crate) fn main_entry(entries: &[Entry]) -> Entry {
    let mut best = entries[0].clone();
    for e in entries {
        if is_sheet_ext(&ext_of(&e.name)) {
            continue;
        }
        if is_sheet_ext(&ext_of(&best.name)) || e.size > best.size {
            best = e.clone();
        }
    }
    best
}

/// Says two names begin with the same two words.
fn same_start(a: &str, b: &str) -> bool {
    let x: Vec<&str> = a.split_whitespace().collect();
    let y: Vec<&str> = b.split_whitespace().collect();
    x.len() >= 2 && y.len() >= 2 && x[0] == y[0] && x[1] == y[1]
}

fn what_it_holds(kind: Kind) -> &'static str {
    match kind {
        Kind::Bios => "Everything in this archive is named as a BIOS.",
        Kind::Utility => "Everything in this archive is named as a utility, not a game.",
        Kind::Update => "Everything in this archive is named as an update for a game.",
        Kind::Dlc => "Everything in this archive is named as extra content for a game.",
        _ => "",
    }
}
