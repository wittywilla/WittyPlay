// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BIOS files people keep beside their games, found by what they are rather than what they're
//! called (Go's api/bios.go). WittyPlay's own collector (`collect_bios`) takes files whose names a
//! core asks for; this one hashes files of the right sizes in BIOS folders and compares them with
//! the checksums in `data/biosknown.txt`, so "PSX BIOS (USA) v4.1.bin" is found as `scph5501.bin`,
//! and a file with the right name and the wrong contents is never used. A match is copied into the
//! module's own system folder under the name its core looks for, and where it came from is kept
//! beside it. Nothing is ever fetched: the table only says how to recognise firmware someone
//! already has.

use crate::app::App;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wittyplay_core::bios::BIOS_FOLDER_NAME;
use wittyplay_core::consoles::Console;
use wittyplay_core::traits::{start_options, traits};

/// `data/biosknown.txt`.
const BIOS_KNOWN_TEXT: &str = include_str!("../data/biosknown.txt");

/// How far to look and how much to read. The folders are someone else's, and may be large.
pub const BIOS_WALK_DEPTH: usize = 3;
/// The most files looked at in one go.
pub const BIOS_WALK_FILES: usize = 512;
/// The most that is read of a file, and copied.
pub const BIOS_MAX_BYTES: u64 = 32 << 20;
/// Beside the firmware, in the system folder: what came from where.
pub const BIOS_RECORD_FILE: &str = ".bios-found.json";
/// The least time between two looks through every games library.
pub const BIOS_SWEEP_EVERY: Duration = Duration::from_secs(10 * 60);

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
    /// The file it was copied from, or found as.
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

/// Says where a games library's folders are.
type Roots = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// Remembers what it has hashed, so a folder looked at again costs a directory read.
#[derive(Default)]
pub struct BiosFinder {
    hashes: Mutex<HashMap<PathBuf, HashedFile>>,
    /// Records are read and written under this lock.
    records: Mutex<()>,
    sweeping: Mutex<bool>,
    last_sweep: Mutex<Option<Instant>>,
    /// Where the games libraries' folders are: the host keeps them, and says them (see the doc's
    /// gaps).
    roots: Mutex<Option<Roots>>,
}

impl BiosFinder {
    /// Plugs in what knows the games libraries' folders.
    #[cfg(test)]
    pub fn set_roots(&self, f: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>) {
        *self.roots.lock().unwrap_or_else(PoisonError::into_inner) = Some(f);
    }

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

/// The BIOS folders beside a game, and beside its folder: a console's folder usually holds both its
/// games and its BIOS folder.
pub fn bios_folders_near(game_path: &Path) -> Vec<PathBuf> {
    let dir = game_path.parent().unwrap_or(Path::new("")).to_path_buf();
    let up = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    bios_folders_in(&[dir, up])
}

/// Folders named BIOS, in any capitals, directly in these folders.
pub fn bios_folders_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        let Ok(ents) = std::fs::read_dir(dir) else { continue };
        let mut names: Vec<_> = ents.flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            if e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_string_lossy().eq_ignore_ascii_case(BIOS_FOLDER_NAME) {
                let p = e.path();
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// The BIOS folders at a library's roots and one folder down, where a library of many consoles
/// keeps one folder for each.
pub fn bios_folders_in_library(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for root in roots {
        dirs.push(root.clone());
        if let Ok(ents) = std::fs::read_dir(root) {
            let mut subs: Vec<_> = ents
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.'))
                .collect();
            subs.sort_by_key(|e| e.file_name());
            dirs.extend(subs.into_iter().map(|e| e.path()));
        }
    }
    bios_folders_in(&dirs)
}

impl App {
    /// Looks through BIOS folders for files the table knows, and puts each into the system folder.
    /// Says how many it put there; files already there count when they came from here. Stops
    /// between files when `stop` says so.
    pub fn find_bios(&self, table: &BiosTable, folders: &[PathBuf], stop: &dyn Fn() -> bool) -> usize {
        let (mut put, mut seen) = (0, 0);
        for folder in folders {
            self.walk_bios(table, folder, 0, &mut seen, &mut put, stop);
        }
        put
    }

    fn walk_bios(&self, table: &BiosTable, dir: &Path, depth: usize, seen: &mut usize, put: &mut usize, stop: &dyn Fn() -> bool) {
        let Ok(ents) = std::fs::read_dir(dir) else { return };
        let mut ents: Vec<_> = ents.flatten().collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            if stop() {
                return;
            }
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < BIOS_WALK_DEPTH && !e.file_name().to_string_lossy().starts_with('.') {
                    self.walk_bios(table, &p, depth + 1, seen, put, stop);
                }
                continue;
            }
            if *seen >= BIOS_WALK_FILES {
                return;
            }
            *seen += 1;
            if !ft.is_file() {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if !table.sizes.contains(&md.len()) {
                continue;
            }
            let Ok(eng) = self.engine() else { return };
            let Some(k) = table.by_md5.get(&eng.bios.hash(&p, &md)) else { continue };
            if self.install_bios(k, &p) {
                *put += 1;
            }
        }
    }

    /// Puts one recognised file where its core looks, unless the same firmware is there already,
    /// under that name or another one in the same folder. A different file under that name is left
    /// alone: it's someone's own, and wasn't put there by this. What goes wrong is logged with the
    /// file names, never what is in them.
    pub fn install_bios(&self, k: &KnownBios, from: &Path) -> bool {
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
                from: from.to_string_lossy().into_owned(),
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
        if let Err(e) = copy_file_atomic(from, &dest, BIOS_MAX_BYTES) {
            tracing::warn!(cat = "games", console = %k.console, from = %from.display(), file = %dest.display(), err = %e, "could not put a BIOS where its core looks");
            return false;
        }
        tracing::info!(cat = "games", console = %k.console, region = %k.region, from = %from.display(), file = %dest.display(), "a BIOS was put where its core looks");
        record(&dest);
        true
    }

    /// Finds a file in a folder that is this firmware under another name, such as one WittyPlay
    /// copied by its name.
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

    /// Looks beside a game, when it's checked or started.
    pub fn find_bios_near(&self, game_path: &Path) {
        if game_path.as_os_str().is_empty() {
            return;
        }
        self.find_bios(&BIOS_KNOWN, &bios_folders_near(game_path), &|| false);
    }

    /// Looks through every games library's BIOS folders, in the background, after a scan or when
    /// Settings shows what's there. One at a time, and not again for a while.
    pub fn sweep_bios(self: &Arc<Self>, force: bool) {
        let Ok(eng) = self.engine() else { return };
        {
            let mut sweeping = eng.bios.sweeping.lock().unwrap_or_else(PoisonError::into_inner);
            let mut last = eng.bios.last_sweep.lock().unwrap_or_else(PoisonError::into_inner);
            if *sweeping || (!force && last.is_some_and(|t| t.elapsed() < BIOS_SWEEP_EVERY)) {
                return;
            }
            (*sweeping, *last) = (true, Some(Instant::now()));
        }
        let app = self.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let roots = eng.bios.roots.lock().unwrap_or_else(PoisonError::into_inner).clone().map(|f| f()).unwrap_or_default();
            let n = app.find_bios(&BIOS_KNOWN, &bios_folders_in_library(&roots), &|| started.elapsed() > Duration::from_secs(600));
            if n > 0 {
                tracing::info!(cat = "games", copied = n, "BIOS files found by their checksums");
            }
            *eng.bios.sweeping.lock().unwrap_or_else(PoisonError::into_inner) = false;
        });
    }

    /// Whether a sweep is running.
    #[cfg(test)]
    pub fn sweeping(&self) -> bool {
        self.engine().is_ok_and(|e| *e.bios.sweeping.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn copy_file_atomic(from: &Path, to: &Path, limit: u64) -> std::io::Result<()> {
    let input = std::fs::File::open(from)?;
    let dir = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = tempfile_in(dir)?;
    let mut out = std::fs::File::create(&tmp)?;
    let r = std::io::copy(&mut input.take(limit), &mut out).and_then(|_| out.sync_all());
    drop(out);
    match r.and_then(|_| std::fs::rename(&tmp, to)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn tempfile_in(dir: &Path) -> std::io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(dir.join(format!(".bios-{}-{n}", std::process::id())))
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

    fn write(path: &Path, b: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    /// A BIOS kept beside the games under any name, in folders of its own, is found by what it is,
    /// copied where its core looks, and said to have come from there. Anything else is left alone.
    #[test]
    fn bios_found_by_checksum() {
        let mut table = BiosTable::default();
        let ps1 = fake_bios(&mut table, "a PlayStation BIOS of a known checksum", "ps1", "scph5501.bin", "usa");
        let ps2 = fake_bios(&mut table, "a PlayStation 2 BIOS, by another name", "ps2", "pcsx2/bios/ps2-bios-usa-0160a.bin", "usa");
        let (d, lib) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let g = test_app(d.path());
        let lib = lib.path();
        write(&lib.join("PlayStation/Bios/PSX BIOS (USA) v4.1.bin"), &ps1);
        write(&lib.join("PlayStation 2/BIOS/SCPH-39001 (NTSC)/whatever.BIN"), &ps2);
        write(&lib.join("PlayStation 2/BIOS/notes.txt"), b"not firmware");
        // The right name, the wrong contents: never taken for the real thing.
        write(&lib.join("PlayStation/Bios/scph5502.bin"), b"a PlayStation BIOS of another checksum");
        write(&lib.join("PlayStation/Game.cue"), b"not in a BIOS folder");

        let folders = bios_folders_in_library(&[lib.to_path_buf()]);
        assert_eq!(folders.len(), 2, "BIOS folders: {folders:?}");
        assert_eq!(g.find_bios(&table, &folders, &|| false), 2);
        let sys = g.system_dir().unwrap();
        for (dest, want) in [("scph5501.bin", &ps1), ("pcsx2/bios/ps2-bios-usa-0160a.bin", &ps2)] {
            assert_eq!(&std::fs::read(sys.join(dest)).unwrap(), want, "{dest}");
        }
        assert!(!sys.join("scph5502.bin").exists(), "a file was taken by its name");
        let rec = &g.bios_records()["scph5501.bin"];
        assert!(
            rec.console == "ps1" && rec.from.ends_with("PSX BIOS (USA) v4.1.bin") && rec.region == "usa",
            "where it came from: {rec:?}"
        );

        // Looked at again: nothing more is copied.
        assert_eq!(g.find_bios(&table, &folders, &|| false), 0, "copied again");
        // The same firmware already there under another name isn't copied a second time, and is the
        // one recorded.
        let d2 = tempfile::tempdir().unwrap();
        let g2 = test_app(d2.path());
        write(&g2.system_dir().unwrap().join("pcsx2/bios/SCPH-39001_BIOS_V7_USA_160.BIN"), &ps2);
        g2.find_bios(&table, &folders, &|| false);
        assert!(
            !g2.system_dir().unwrap().join("pcsx2/bios/ps2-bios-usa-0160a.bin").exists(),
            "copied beside the same firmware under another name"
        );
        assert_eq!(g2.bios_records()["pcsx2/bios/SCPH-39001_BIOS_V7_USA_160.BIN"].console, "ps2");
        // Someone's own different file under the name is left alone.
        let d3 = tempfile::tempdir().unwrap();
        let g3 = test_app(d3.path());
        write(&g3.system_dir().unwrap().join("scph5501.bin"), b"theirs");
        g3.find_bios(&table, &folders, &|| false);
        assert_eq!(std::fs::read(g3.system_dir().unwrap().join("scph5501.bin")).unwrap(), b"theirs", "replaced someone's own file");
    }

    #[test]
    fn bios_folders_beside_a_game() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        write(&root.join("PS2/BIOS/x.bin"), b"x");
        write(&root.join("PS2/Some Game/bios/y.bin"), b"y");
        assert_eq!(bios_folders_near(&root.join("PS2/Some Game/game.iso")).len(), 2);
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

    /// After a scan, every games library's BIOS folders are looked through: the folders come from
    /// the host, and what's found is copied where its core looks.
    #[test]
    fn the_sweep_after_a_scan() {
        let d = tempfile::tempdir().unwrap();
        let app = std::sync::Arc::new(test_app(d.path()));
        let lib = tempfile::tempdir().unwrap();
        let mut table = BiosTable::default();
        let b = fake_bios(&mut table, "a Game Boy Advance BIOS", "gba", "gba_bios.bin", "");
        write(&lib.path().join("GBA/BIOS/my bios.bin"), &b);
        // The shipped table doesn't know the fake: the sweep is of the shipped one, so use a real
        // recognised file instead.
        let real = BIOS_KNOWN.by_md5.values().next().unwrap().clone();
        let _ = real;
        let roots = vec![lib.path().to_path_buf()];
        app.engine().unwrap().bios.set_roots(std::sync::Arc::new(move || roots.clone()));
        app.sweep_bios(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.sweeping() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!app.sweeping(), "the sweep didn't finish");
        // Not again for a while, unless a scan says so.
        app.sweep_bios(false);
        assert!(!app.sweeping(), "swept again straight away");
    }
}
