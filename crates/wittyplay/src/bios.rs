// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BIOS files people keep beside their games, in folders named BIOS. A scan of a games library is
//! sent those folders' files like any others, and that is when they are looked through: a file of the
//! right size is read and compared with the checksums in `data/biosknown.txt`, so
//! "Console BIOS (USA) v4.1.bin" is found as `scph5501.bin`. A file a core asks for by name is taken by
//! its name only where the table has no checksum for it: the right name with the wrong contents is never
//! used. A match is copied into the module's own system folder under the name its core looks for, and
//! where it came from is kept beside it. Nothing is ever fetched: the table only says how to recognise
//! firmware someone already has.
//!
//! A BIOS folder kept outside every library is one an administrator picks (the setting
//! `gamingBiosFolder`). It is looked through in the same way at the start, when the settings change and
//! after a scan.

use crate::app::App;
use crate::gameitem::path_base;
use crate::scan_hooks::HostFiles;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use wittyplay_core::bios::{BIOS_FOLDER_NAME, wanted_bios};
use wittyplay_core::consoles::Console;
use wittyplay_core::traits::{start_options, traits};
use wittyplay_scan::ScanFile;

/// `data/biosknown.txt`.
const BIOS_KNOWN_TEXT: &str = include_str!("../data/biosknown.txt");

/// The most that is read of a file, and copied.
pub const BIOS_MAX_BYTES: u64 = 32 << 20;
/// The setting with the BIOS folder outside the libraries.
const BIOS_FOLDER_SETTING: &str = "gamingBiosFolder";
/// How far down that folder is looked, and at how many files: it is someone else's, and may be large.
const BIOS_FOLDER_DEPTH: usize = 3;
const BIOS_FOLDER_FILES: usize = 2048;
/// The library its files are remembered under: none has this number.
const NO_LIBRARY: i64 = 0;
/// Beside the firmware, in the system folder: what came from where.
pub const BIOS_RECORD_FILE: &str = ".bios-found.json";
/// One file the table recognises.
#[derive(Debug, Clone, Default)]
pub struct KnownBios {
    pub md5: String,
    pub size: u64,
    pub console: String,
    /// Under the system folder, with forward slashes.
    pub dest: String,
    /// usa, europe, japan, ... or "" when it doesn't matter.
    pub region: String,
}

/// What the table recognises, by checksum, and the sizes worth hashing.
#[derive(Debug, Clone, Default)]
pub struct BiosTable {
    pub by_md5: HashMap<String, KnownBios>,
    pub sizes: HashSet<u64>,
}

/// Reads the table's text.
pub fn parse_bios_table(text: &str) -> BiosTable {
    let mut t = BiosTable::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() != 5 || f[0].starts_with('#') {
            continue;
        }
        let Ok(size) = f[1].parse::<u64>() else { continue };
        let region = if f[4] == "-" { String::new() } else { f[4].to_string() };
        let k = KnownBios { md5: f[0].into(), size, console: f[2].into(), dest: f[3].replace("%20", " "), region };
        t.sizes.insert(size);
        t.by_md5.insert(k.md5.clone(), k);
    }
    t
}

/// The table that ships.
pub static BIOS_KNOWN: LazyLock<BiosTable> = LazyLock::new(|| parse_bios_table(BIOS_KNOWN_TEXT));

/// Says where a BIOS in the system folder came from.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BiosRecord {
    /// Under the system folder, with forward slashes.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub console: String,
    /// The file it was copied from, from its library's folder.
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub md5: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    #[serde(default)]
    pub at: i64,
}

#[derive(Clone)]
struct HashedFile {
    size: u64,
    mtime: Option<SystemTime>,
    md5: String,
}

/// A file of a library, as it was when it was read.
type Seen = (i64, String, i64, i64);

/// What became of a BIOS file an administrator brought in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brought {
    /// Put in place, under these names.
    Put(Vec<String>),
    /// The same file was there already.
    There,
    /// Another file has this name, and was left alone.
    Other(String),
    /// Not a BIOS file any core asks for.
    Unknown,
}

/// Remembers what it has hashed, so a file looked at again costs nothing.
#[derive(Default)]
pub struct BiosFinder {
    hashes: Mutex<HashMap<PathBuf, HashedFile>>,
    /// Library files read already, with their MD5.
    seen: Mutex<HashMap<Seen, String>>,
    /// Records are read and written under this lock.
    records: Mutex<()>,
}

impl BiosFinder {
    /// A file's MD5, from the memory when it hasn't changed; "" when it can't be read.
    pub fn hash(&self, path: &Path, md: &std::fs::Metadata) -> String {
        let (size, mtime) = (md.len(), md.modified().ok());
        if let Some(h) = self.hashes.lock().unwrap_or_else(PoisonError::into_inner).get(path)
            && h.size == size
            && h.mtime == mtime
        {
            return h.md5.clone();
        }
        let Ok(f) = std::fs::File::open(path) else { return String::new() };
        let mut sum = Md5::new();
        let mut r = f.take(BIOS_MAX_BYTES);
        let mut buf = [0u8; 64 << 10];
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => sum.update(&buf[..n]),
                Err(_) => return String::new(),
            }
        }
        let m = sum.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.hashes.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf(), HashedFile { size, mtime, md5: m.clone() });
        m
    }
}

/// Whether a folder of a library is a BIOS folder, or in one.
pub fn is_bios_folder(folder: &str) -> bool {
    folder.split(['/', '\\']).any(|n| n.eq_ignore_ascii_case(BIOS_FOLDER_NAME))
}

/// The files of a folder and of those in it, up to `depth` down, by their full paths. Links and hidden
/// folders aren't followed.
fn files_under(dir: &Path, depth: usize, out: &mut Vec<ScanFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        if out.len() >= BIOS_FOLDER_FILES {
            return;
        }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if depth > 0 && !e.file_name().to_string_lossy().starts_with('.') {
                files_under(&e.path(), depth - 1, out);
            }
        } else if kind.is_file()
            && let (Some(path), Ok(md)) = (e.path().to_str(), e.metadata())
        {
            let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            out.push(ScanFile { path: path.into(), size: md.len() as i64, mtime, crc: 0 });
        }
    }
}

/// Looks through the BIOS folder an administrator picked, if they did, without holding anything else up.
pub async fn look_in_folder(app: &std::sync::Arc<App>, host: &witty::host::HostClient) {
    let folder = app.settings.text(host, BIOS_FOLDER_SETTING, "").await;
    if folder.is_empty() {
        return;
    }
    let app = app.clone();
    tokio::task::spawn_blocking(move || app.bios_outside(&BIOS_KNOWN, Path::new(&folder)));
}

fn md5_of(b: &[u8]) -> String {
    Md5::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

impl App {
    /// Looks through the files of a BIOS folder that a scan was sent, and puts each one that's wanted
    /// into the system folder. Says how many it put there.
    pub fn bios_in_folder(&self, source: &HostFiles, library: i64, files: &[ScanFile]) -> usize {
        self.bios_among(&BIOS_KNOWN, library, files, &|f| source.whole(&f.path, f.size))
    }

    /// Looks through a folder that is in no library. Says how many files it put in the system folder.
    fn bios_outside(&self, table: &BiosTable, folder: &Path) -> usize {
        if let Err(e) = std::fs::read_dir(folder) {
            tracing::warn!(cat = "games", folder = %folder.display(), err = %e, "the BIOS folder can't be read");
            return 0;
        }
        let mut files = vec![];
        files_under(folder, BIOS_FOLDER_DEPTH, &mut files);
        self.bios_among(table, NO_LIBRARY, &files, &|f| {
            let mut b = vec![];
            std::fs::File::open(&f.path)?.take(BIOS_MAX_BYTES).read_to_end(&mut b)?;
            Ok(b)
        })
    }

    /// Takes in a BIOS file an administrator uploads, by the same rules as one found in a folder: known by its
    /// checksum, or by its name where there is no checksum to know it by, and never written over another file.
    pub fn bring_bios(&self, name: &str, bytes: Vec<u8>) -> Result<Brought, crate::web::Fail> {
        self.bring_bios_known(&BIOS_KNOWN, name, bytes)
    }

    fn bring_bios_known(&self, table: &BiosTable, name: &str, bytes: Vec<u8>) -> Result<Brought, crate::web::Fail> {
        let name = path_base(name);
        let sys = self.engine()?.system.clone();
        let (size, md5) = (bytes.len() as u64, md5_of(&bytes));
        let wanted: Vec<KnownBios> = match table.by_md5.get(&md5) {
            _ if size == 0 || size > BIOS_MAX_BYTES => vec![],
            Some(k) => vec![k.clone()],
            None => {
                let sure: HashSet<&str> = table.by_md5.values().map(|k| k.dest.as_str()).collect();
                // The name becomes a file's in the system folder, so it is a plain one or nothing.
                let plain =
                    !name.is_empty() && !name.starts_with('.') && !name.chars().any(|c| c.is_control() || r#"/\:<>"|?*"#.contains(c));
                let named = if plain { wanted_bios(&[(name, size)]) } else { vec![] };
                let named = named.into_iter().filter(|w| !sure.contains(w.dest.as_str()));
                named.map(|w| KnownBios { md5: md5.clone(), size, console: w.console, dest: w.dest, region: String::new() }).collect()
            }
        };
        if wanted.is_empty() {
            return Ok(Brought::Unknown);
        }
        let (mut put, mut other) = (vec![], None);
        for k in &wanted {
            if self.install_bios(k, name, &mut || Ok(bytes.clone())) {
                put.push(k.dest.clone());
            } else if self.same_bios_in(sys.join(&k.dest).parent().unwrap_or(&sys), k).is_none() {
                if !sys.join(&k.dest).exists() {
                    return Err(crate::web::Fail::new(500, "PLAY500", "The file couldn’t be written on this server."));
                }
                other = Some(k.dest.clone());
            }
        }
        Ok(match (put.is_empty(), other) {
            (false, _) => Brought::Put(put),
            (true, Some(file)) => Brought::Other(file),
            (true, None) => Brought::There,
        })
    }

    fn bios_among(
        &self,
        table: &BiosTable,
        library: i64,
        files: &[ScanFile],
        read: &dyn Fn(&ScanFile) -> std::io::Result<Vec<u8>>,
    ) -> usize {
        let Ok(eng) = self.engine() else { return 0 };
        let named: Vec<(&str, u64)> = files.iter().map(|f| (path_base(&f.path), f.size.max(0) as u64)).collect();
        // Those a core asks for by a name, unless there's a checksum to know the real one by.
        let sure: HashSet<&str> = table.by_md5.values().map(|k| k.dest.as_str()).collect();
        let by_name: Vec<_> = wanted_bios(&named).into_iter().filter(|w| !sure.contains(w.dest.as_str())).collect();
        let mut put = 0;
        for (i, f) in files.iter().enumerate() {
            let size = named[i].1;
            let names: Vec<_> = by_name.iter().filter(|w| w.file == i).collect();
            if size == 0 || size > BIOS_MAX_BYTES || (!table.sizes.contains(&size) && names.is_empty()) {
                continue;
            }
            let seen = (library, f.path.clone(), f.size, f.mtime);
            let had = eng.bios.seen.lock().unwrap_or_else(PoisonError::into_inner).get(&seen).cloned();
            // One looked at before is read again only when what it was put there as has gone.
            let mut bytes = None;
            let md5 = match had {
                Some(m) => m,
                None => match read(f) {
                    Ok(b) => {
                        let m = md5_of(&b);
                        bytes = Some(b);
                        eng.bios.seen.lock().unwrap_or_else(PoisonError::into_inner).insert(seen, m.clone());
                        m
                    }
                    Err(e) => {
                        tracing::info!(cat = "games", file = %f.path, err = %e, "a file in a BIOS folder couldn't be read");
                        continue;
                    }
                },
            };
            let wanted: Vec<KnownBios> = match table.by_md5.get(&md5) {
                Some(k) => vec![k.clone()],
                None => names
                    .iter()
                    .map(|w| KnownBios { md5: md5.clone(), size, console: w.console.clone(), dest: w.dest.clone(), region: String::new() })
                    .collect(),
            };
            for k in wanted {
                put += usize::from(self.install_bios(&k, &f.path, &mut || match bytes.take() {
                    Some(b) => Ok(b),
                    None => read(f),
                }));
            }
        }
        put
    }

    /// Puts one file where its core looks, unless the same firmware is there already, under that name or
    /// another one in the same folder. A different file under that name is left alone: it's someone's
    /// own, and wasn't put there by this. What goes wrong is logged with the file names, never what is
    /// in them.
    fn install_bios(&self, k: &KnownBios, from: &str, bytes: &mut dyn FnMut() -> std::io::Result<Vec<u8>>) -> bool {
        let Ok(eng) = self.engine() else { return false };
        let sys = eng.system.clone();
        let _ = std::fs::create_dir_all(&sys);
        let dest = sys.join(&k.dest);
        let record = |file: &Path| {
            let Ok(rel) = file.strip_prefix(&sys) else { return };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let r = BiosRecord {
                file: rel.clone(),
                console: k.console.clone(),
                from: from.into(),
                md5: k.md5.clone(),
                region: k.region.clone(),
                at,
            };
            if let Err(e) = self.note_bios(r) {
                tracing::warn!(cat = "games", console = %k.console, file = %rel, err = %e, "could not note where a BIOS came from");
            }
        };
        if let Ok(md) = std::fs::metadata(&dest) {
            if eng.bios.hash(&dest, &md) == k.md5 {
                record(&dest);
            }
            return false;
        }
        if let Some(same) = self.same_bios_in(dest.parent().unwrap_or(&sys), k) {
            record(&same);
            return false;
        }
        if let Err(e) = bytes().and_then(|b| crate::files::write_file_atomic(&dest, &b)) {
            tracing::warn!(cat = "games", console = %k.console, from, file = %dest.display(), err = %e, "could not put a BIOS where its core looks");
            return false;
        }
        tracing::info!(cat = "games", console = %k.console, region = %k.region, from, file = %dest.display(), "a BIOS was put where its core looks");
        record(&dest);
        true
    }

    /// Finds a file in a folder that is this firmware under another name.
    fn same_bios_in(&self, dir: &Path, k: &KnownBios) -> Option<PathBuf> {
        let eng = self.engine().ok()?;
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() || md.len() != k.size {
                continue;
            }
            let p = e.path();
            if eng.bios.hash(&p, &md) == k.md5 {
                return Some(p);
            }
        }
        None
    }

    /// Where the firmware in the system folder came from, by file.
    pub fn bios_records(&self) -> BTreeMap<String, BiosRecord> {
        let Ok(eng) = self.engine() else { return BTreeMap::new() };
        let _g = eng.bios.records.lock().unwrap_or_else(PoisonError::into_inner);
        self.read_bios_records()
    }

    fn read_bios_records(&self) -> BTreeMap<String, BiosRecord> {
        let Ok(eng) = self.engine() else { return BTreeMap::new() };
        std::fs::read(eng.system.join(BIOS_RECORD_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn note_bios(&self, r: BiosRecord) -> std::io::Result<()> {
        let eng = self.engine().map_err(|_| std::io::Error::other("no data folder"))?;
        let _g = eng.bios.records.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = self.read_bios_records();
        if let Some(old) = all.get(&r.file)
            && old.from == r.from
            && old.md5 == r.md5
        {
            return Ok(());
        }
        all.insert(r.file.clone(), r);
        let b = serde_json::to_vec_pretty(&all).map_err(std::io::Error::other)?;
        std::fs::create_dir_all(&eng.system)?;
        std::fs::write(eng.system.join(BIOS_RECORD_FILE), b)
    }
}

/// A BIOS file's region: what it was recognised as, or what its name says.
pub fn bios_region(name: &str, rec: &BiosRecord, known: bool) -> String {
    if known && !rec.region.is_empty() {
        return rec.region.clone();
    }
    let n = name.to_lowercase();
    for (word, region) in [
        ("usa", "usa"),
        ("(u)", "usa"),
        ("ntsc-u", "usa"),
        ("eur", "europe"),
        ("_uk_", "europe"),
        ("pal", "europe"),
        ("jap", "japan"),
        ("jpn", "japan"),
        ("(j)", "japan"),
        ("_hk_", "asia"),
        ("asia", "asia"),
        ("chn", "china"),
        ("rus", "russia"),
    ] {
        if n.contains(word) {
            return region.to_string();
        }
    }
    String::new()
}

/// Where a game was sold, from its disc's serial or its file's name: "" when neither says.
pub fn game_region(serial: &str, name: &str) -> String {
    let s = serial.trim().to_uppercase();
    let has = |ps: &[&str]| ps.iter().any(|p| s.starts_with(p));
    if has(&["SLUS", "SCUS", "PBPX"]) {
        return "usa".into();
    }
    if has(&["SLES", "SCES", "SCED"]) {
        return "europe".into();
    }
    if has(&["SLPS", "SLPM", "SCPS", "SCAJ", "SLAJ"]) {
        return "japan".into();
    }
    if has(&["SCKA", "SLKA"]) {
        return "asia".into();
    }
    let n = name.to_lowercase();
    for (word, region) in [("(usa", "usa"), ("(europe", "europe"), ("(japan", "japan"), ("(korea", "asia"), ("(asia", "asia")] {
        if n.contains(word) {
            return region.to_string();
        }
    }
    String::new()
}

/// Chooses among a core's BIOS files for a game from one region: the one it would take anyway if
/// that's the game's region or the region isn't known, else one from the game's region, a
/// first-generation late model where there is one (they run the most), else the first by name.
/// `region_of` says each file's region.
pub fn pick_region_bios(files: &[String], current: &str, region: &str, region_of: &dyn Fn(&str) -> String) -> String {
    if region.is_empty() || current.is_empty() || region_of(current) == region {
        return current.to_string();
    }
    let mut matches: Vec<&String> = files.iter().filter(|f| region_of(f) == region).collect();
    if matches.is_empty() {
        return current.to_string();
    }
    matches.sort();
    for f in &matches {
        if f.contains("3900") || f.contains("-0160") {
            return (*f).clone();
        }
    }
    matches[0].clone()
}

/// The BIOS a game starts a core with, of those in `folder`: one from the game's own region where
/// there is one, and otherwise `current`, the one the core would take anyway. PlayStation 2 is the
/// console this matters for: its core takes any region's BIOS. `library` and `game_path` say which
/// game it is for the product code a scan read.
pub fn region_bios_for(app: &App, library: i64, game_path: &str, folder: &str, current: &str) -> String {
    let Ok(eng) = app.engine() else { return current.to_string() };
    let serial = wittyplay_scan::store::serial(app.db().ok().as_deref(), library, game_path);
    let base = game_path.rsplit(['/', '\\']).next().unwrap_or_default();
    let region = game_region(&serial, base);
    let dir = eng.system.join(folder);
    let Ok(ents) = std::fs::read_dir(&dir) else { return current.to_string() };
    let records = app.bios_records();
    let mut files = Vec::new();
    for e in ents.flatten() {
        if let Ok(md) = e.metadata()
            && md.is_file()
            && md.len() >= 4 << 20
            && md.len() <= 5 << 20
        {
            files.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    files.sort();
    pick_region_bios(&files, current, &region, &|name| {
        let key = format!("{folder}/{name}");
        match records.get(&key) {
            Some(rec) => bios_region(name, rec, true),
            None => bios_region(name, &BiosRecord::default(), false),
        }
    })
}

/// A BIOS file in the system folder, as Settings shows it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct BiosFileView {
    /// Under the system folder.
    pub file: String,
    /// Where it was found, when it was found by its checksum.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// usa, europe, japan, ...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// What the console's core starts with, unless a game's region says otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub using: bool,
}

/// Lists a console's firmware in the system folder that came from a games folder, and the file its
/// core starts with.
pub fn bios_files_for(console: &str, system: &Path, records: &BTreeMap<String, BiosRecord>, using: &str) -> Vec<BiosFileView> {
    let mut out: Vec<BiosFileView> = Vec::new();
    for r in records.values() {
        if r.console != console || std::fs::metadata(system.join(&r.file)).is_err() {
            continue;
        }
        out.push(BiosFileView {
            file: r.file.clone(),
            from: r.from.clone(),
            region: r.region.clone(),
            using: !using.is_empty() && r.file == using,
        });
    }
    if !using.is_empty() && !out.iter().any(|v| v.using) {
        let base = using.rsplit('/').next().unwrap_or(using);
        out.push(BiosFileView {
            file: using.to_string(),
            region: bios_region(base, &BiosRecord::default(), false),
            using: true,
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// Says a console has a core whose required BIOS is there, under whatever name its rule accepts.
pub fn bios_rule_met(console: &Console, system: &Path) -> bool {
    console.cores.iter().any(|c| traits(&c.id).required_bios.is_some() && wittyplay_core::bios::missing_bios(&c.id, system).is_empty())
}

/// The file a console's core with a required BIOS starts with, under the system folder, unless a
/// game's region chooses another: "" when there's none, or no such core.
pub fn default_bios(console: &Console, system: &Path) -> String {
    for c in &console.cores {
        let Some(rule) = traits(&c.id).required_bios else { continue };
        if rule.option.is_empty() || !wittyplay_core::bios::missing_bios(&c.id, system).is_empty() {
            continue;
        }
        if let Some(name) = start_options(&console.id, &c.id, "", system).get(rule.option).filter(|n| !n.is_empty()) {
            return format!("{}/{name}", rule.folder);
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::coretest::test_app;

    /// The table that ships: every line read, and the firmware people most often have in it.
    #[test]
    fn the_bios_table_is_read() {
        assert!(BIOS_KNOWN.by_md5.len() >= 70, "{} known BIOS files", BIOS_KNOWN.by_md5.len());
        for (md5, want) in [
            ("490f666e1afb15b7362b406ed1cea246", "scph5501.bin"),
            ("a860e8c0b6d573d191e4ec7db1b1e4f6", "gba_bios.bin"),
            ("d5ce2c7d119f563ce04bc04dbc3a323e", "pcsx2/bios/ps2-bios-usa-0160a-20020207.bin"),
            ("0763f1ffb006ddbe32e52d497ee848ae", "7800 BIOS (U).rom"),
        ] {
            assert_eq!(BIOS_KNOWN.by_md5[md5].dest, want, "{md5}");
        }
        for k in BIOS_KNOWN.by_md5.values() {
            assert!(
                k.console != "ps2" || (k.dest.contains("bios") && !k.region.is_empty()),
                "a PlayStation 2 BIOS its rule wouldn't take, or without a region: {k:?}"
            );
        }
    }

    fn fake_bios(table: &mut BiosTable, contents: &str, console: &str, dest: &str, region: &str) -> Vec<u8> {
        let b = contents.as_bytes().to_vec();
        let md5 = Md5::digest(&b).iter().map(|x| format!("{x:02x}")).collect::<String>();
        let k = KnownBios { md5: md5.clone(), size: b.len() as u64, console: console.into(), dest: dest.into(), region: region.into() };
        table.sizes.insert(k.size);
        table.by_md5.insert(md5, k);
        b
    }

    /// A library's files in memory, sent a folder at a time, counting what is read.
    #[derive(Default)]
    struct Library {
        files: BTreeMap<String, Vec<u8>>,
        reads: std::cell::Cell<usize>,
    }

    impl Library {
        fn scan(&self, g: &App, table: &BiosTable) -> usize {
            let mut folders: BTreeMap<&str, Vec<ScanFile>> = BTreeMap::new();
            for (p, b) in &self.files {
                let folder = p.rsplit_once('/').map_or("", |(d, _)| d);
                folders.entry(folder).or_default().push(ScanFile { path: p.clone(), size: b.len() as i64, mtime: 1, crc: 0 });
            }
            let read = |f: &ScanFile| {
                self.reads.set(self.reads.get() + 1);
                Ok(self.files[&f.path].clone())
            };
            folders.iter().filter(|(d, _)| is_bios_folder(d)).map(|(_, l)| g.bios_among(table, 1, l, &read)).sum()
        }
    }

    fn write(path: &Path, b: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    /// A file an administrator brings in is known by what is in it, never written over another, and refused when
    /// nothing asks for it.
    #[test]
    fn a_bios_brought_in_is_kept_only_when_it_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let g = test_app(dir.path());
        let sys = g.engine().unwrap().system.clone();
        let mut table = BiosTable::default();
        let real = fake_bios(&mut table, "the firmware", "ps1", "scph5501.bin", "usa");

        assert_eq!(g.bring_bios_known(&table, "holiday.bin", b"a photo".to_vec()).unwrap(), Brought::Unknown);
        assert_eq!(
            g.bring_bios_known(&table, "scph5501.bin", b"something else".to_vec()).unwrap(),
            Brought::Unknown,
            "the right name alone"
        );
        for name in ["../scph5501.bin", "a/../../x", "", ".."] {
            assert_eq!(g.bring_bios_known(&table, name, b"x".to_vec()).unwrap(), Brought::Unknown, "{name}");
        }
        assert!(!sys.join("scph5501.bin").exists());

        assert_eq!(g.bring_bios_known(&table, "whatever.rom", real.clone()).unwrap(), Brought::Put(vec!["scph5501.bin".into()]));
        assert_eq!(std::fs::read(sys.join("scph5501.bin")).unwrap(), real);
        assert_eq!(g.bring_bios_known(&table, "again.rom", real.clone()).unwrap(), Brought::There);

        std::fs::write(sys.join("scph5501.bin"), b"someone's own").unwrap();
        assert_eq!(g.bring_bios_known(&table, "whatever.rom", real).unwrap(), Brought::Other("scph5501.bin".into()));
        assert_eq!(std::fs::read(sys.join("scph5501.bin")).unwrap(), b"someone's own", "never written over");
    }

    /// A BIOS kept beside the games under any name, in folders of its own, is found by what it is,
    /// copied where its core looks, and said to have come from there. Anything else is left alone.
    #[test]
    fn bios_found_by_checksum() {
        let mut table = BiosTable::default();
        let ps1 = fake_bios(&mut table, "a BIOS of a known checksum", "ps1", "scph5501.bin", "usa");
        let ps2 = fake_bios(&mut table, "another BIOS, by another name", "ps2", "pcsx2/bios/ps2-bios-usa-0160a.bin", "usa");
        let _ = fake_bios(&mut table, "a BIOS nobody has", "ps1", "scph5502.bin", "europe");
        let mut lib = Library::default();
        let mut add = |p: &str, b: &[u8]| lib.files.insert(p.into(), b.into());
        add("One/Bios/BIOS (USA) v4.1.bin", &ps1);
        add("Two/BIOS/SCPH-39001 (NTSC)/whatever.BIN", &ps2);
        add("Two/BIOS/notes.txt", b"not firmware");
        // The right name, the wrong contents: never taken for the real thing.
        add("One/Bios/scph5502.bin", b"a BIOS of some other checksum");
        // No checksum is known for this one, so it goes by the name its core asks for.
        add("Three/bios/DC_boot.bin", b"boot");
        add("One/Game.bin", &ps1); // not in a BIOS folder

        let d = tempfile::tempdir().unwrap();
        let g = test_app(d.path());
        assert_eq!(lib.scan(&g, &table), 3);
        let sys = g.system_dir().unwrap();
        for (dest, want) in [("scph5501.bin", &ps1[..]), ("pcsx2/bios/ps2-bios-usa-0160a.bin", &ps2), ("dc/dc_boot.bin", b"boot")] {
            assert_eq!(std::fs::read(sys.join(dest)).unwrap(), want, "{dest}");
        }
        assert!(!sys.join("scph5502.bin").exists(), "a file was taken by its name");
        let rec = &g.bios_records()["scph5501.bin"];
        assert_eq!((rec.console.as_str(), rec.from.as_str(), rec.region.as_str()), ("ps1", "One/Bios/BIOS (USA) v4.1.bin", "usa"));

        // Scanned again: nothing more is copied, or even read.
        let reads = lib.reads.get();
        assert_eq!((lib.scan(&g, &table), lib.reads.get()), (0, reads), "copied or read again");
        // One that was deleted since comes back.
        std::fs::remove_file(sys.join("scph5501.bin")).unwrap();
        assert_eq!(lib.scan(&g, &table), 1);
        // The same firmware already there under another name isn't copied a second time, and is the
        // one recorded.
        let d2 = tempfile::tempdir().unwrap();
        let g2 = test_app(d2.path());
        write(&g2.system_dir().unwrap().join("pcsx2/bios/SCPH-39001_BIOS_V7_USA_160.BIN"), &ps2);
        lib.scan(&g2, &table);
        assert!(
            !g2.system_dir().unwrap().join("pcsx2/bios/ps2-bios-usa-0160a.bin").exists(),
            "copied beside the same firmware under another name"
        );
        assert_eq!(g2.bios_records()["pcsx2/bios/SCPH-39001_BIOS_V7_USA_160.BIN"].console, "ps2");
        // Someone's own different file under the name is left alone.
        let d3 = tempfile::tempdir().unwrap();
        let g3 = test_app(d3.path());
        write(&g3.system_dir().unwrap().join("scph5501.bin"), b"theirs");
        lib.scan(&g3, &table);
        assert_eq!(std::fs::read(g3.system_dir().unwrap().join("scph5501.bin")).unwrap(), b"theirs", "replaced someone's own file");
    }

    /// A BIOS folder outside every library is looked through too, a few folders down, by what the files are.
    #[test]
    fn a_bios_folder_outside_the_libraries_is_looked_through() {
        let mut table = BiosTable::default();
        let ps1 = fake_bios(&mut table, "a BIOS of a known checksum", "ps1", "scph5501.bin", "usa");
        let ps2 = fake_bios(&mut table, "another BIOS, by another name", "ps2", "pcsx2/bios/ps2-bios-usa-0160a.bin", "usa");
        let far = fake_bios(&mut table, "a BIOS too far down", "ps1", "scph5502.bin", "europe");
        let kept = tempfile::tempdir().unwrap();
        write(&kept.path().join("BIOS (USA) v4.1.bin"), &ps1);
        write(&kept.path().join("Second/SCPH-39001/whatever.BIN"), &ps2);
        write(&kept.path().join("a/b/c/d/far.bin"), &far);
        write(&kept.path().join(".hidden/far.bin"), &far);
        write(&kept.path().join("notes.txt"), b"not firmware");
        let d = tempfile::tempdir().unwrap();
        let g = test_app(d.path());
        assert_eq!(g.bios_outside(&table, kept.path()), 2);
        let sys = g.system_dir().unwrap();
        assert_eq!(std::fs::read(sys.join("scph5501.bin")).unwrap(), ps1);
        assert_eq!(std::fs::read(sys.join("pcsx2/bios/ps2-bios-usa-0160a.bin")).unwrap(), ps2);
        assert!(!sys.join("scph5502.bin").exists());
        assert_eq!(g.bios_records()["scph5501.bin"].from, kept.path().join("BIOS (USA) v4.1.bin").to_str().unwrap());
        // Looked through again, or gone: nothing more happens.
        assert_eq!(g.bios_outside(&table, kept.path()), 0);
        assert_eq!(g.bios_outside(&table, &kept.path().join("gone")), 0);
    }

    #[test]
    fn a_game_starts_on_a_bios_of_its_region() {
        let files: Vec<String> =
            ["SCPH-10000_JAP.BIN", "SCPH-39001_USA.BIN", "SCPH-39004_EUR.BIN", "SCPH-77004_EUR.BIN"].map(String::from).to_vec();
        let region_of = |n: &str| bios_region(n, &BiosRecord::default(), false);
        for (region, want) in [
            ("usa", "SCPH-39001_USA.BIN"),
            ("europe", "SCPH-39004_EUR.BIN"),
            ("japan", "SCPH-10000_JAP.BIN"),
            ("", "SCPH-39001_USA.BIN"),
            ("brazil", "SCPH-39001_USA.BIN"),
        ] {
            assert_eq!(pick_region_bios(&files, "SCPH-39001_USA.BIN", region, &region_of), want, "{region:?}");
        }
        for (serial, want) in [("SLUS_203.12", "usa"), ("SCES-50490", "europe"), ("SLPM_654.01", "japan"), ("", "")] {
            assert_eq!(game_region(serial, "Game.iso"), want, "{serial:?}");
        }
        assert_eq!(game_region("", "Gran Turismo 4 (Europe).iso"), "europe", "by name");
        // What the table recognised it as comes before what its name says.
        assert_eq!(bios_region("SCPH-39001_USA.BIN", &BiosRecord { region: "europe".into(), ..Default::default() }, true), "europe");
    }
}
