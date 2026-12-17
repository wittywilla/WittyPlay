//! libretro's game database: published files, one per console, listing every known cartridge and
//! disc with its checksums, who made it and how it was rated. A console's file is downloaded once,
//! and matching happens here on this server, so nothing about the owner's games is sent anywhere.
//! Nothing from it is in this repository: its licence (CC BY-SA 4.0) allows bundling, but its size
//! and its updates argue against.
//!
//! The pictures are a separate source, [`LibretroArt`], with its own switch: they state no licence,
//! as the box art of commercial games wouldn't be theirs to license anyway.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::client::{Client, line, lines, path_escape};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::{Http, Request};
use crate::names::{clean_name, disc_number, name_confidence, name_key, name_score, region_rank, unhelpful_name, words};
use crate::rdb::{RDB_MAX_FILE, RdbRecord, parse_rdb};
use crate::types::*;

/// Lists each console's files, which are also its folders of pictures.
pub fn rdb_names(console: &str) -> Option<&'static [&'static str]> {
    Some(match console {
        "nes" => &["Nintendo - Nintendo Entertainment System", "Nintendo - Family Computer Disk System"],
        "snes" => &["Nintendo - Super Nintendo Entertainment System", "Nintendo - Satellaview", "Nintendo - Sufami Turbo"],
        "n64" => &["Nintendo - Nintendo 64"],
        "gc" => &["Nintendo - GameCube"],
        "wii" => &["Nintendo - Wii"],
        "wiiu" => &["Nintendo - Wii U"],
        "gb" => &["Nintendo - Game Boy", "Nintendo - Game Boy Color"],
        "gba" => &["Nintendo - Game Boy Advance"],
        "nds" => &["Nintendo - Nintendo DS"],
        "3ds" => &["Nintendo - Nintendo 3DS"],
        "vb" => &["Nintendo - Virtual Boy"],
        "md" => &["Sega - Mega Drive - Genesis"],
        "sms" => &["Sega - Master System - Mark III"],
        "gg" => &["Sega - Game Gear"],
        "segacd" => &["Sega - Mega-CD - Sega CD"],
        "32x" => &["Sega - 32X"],
        "saturn" => &["Sega - Saturn"],
        "dc" => &["Sega - Dreamcast"],
        "ps1" => &["Sony - PlayStation"],
        "ps2" => &["Sony - PlayStation 2"],
        "psp" => &["Sony - PlayStation Portable"],
        "ps3" => &["Sony - PlayStation 3"], // not its PSN list, which has no folder of pictures
        "xbox" => &["Microsoft - Xbox"],
        "switch" => &["Nintendo - Nintendo Switch"], // no folder of pictures yet: details, but no art
        "pce" => &["NEC - PC Engine - TurboGrafx 16", "NEC - PC Engine CD - TurboGrafx-CD", "NEC - PC Engine SuperGrafx"],
        "a2600" => &["Atari - 2600"],
        "a5200" => &["Atari - 5200"],
        "a7800" => &["Atari - 7800"],
        "lynx" => &["Atari - Lynx"],
        "jaguar" => &["Atari - Jaguar"],
        "ws" => &["Bandai - WonderSwan", "Bandai - WonderSwan Color"],
        "ngp" => &["SNK - Neo Geo Pocket", "SNK - Neo Geo Pocket Color"],
        "neogeo" => &["SNK - Neo Geo"],
        "arcade" => &["MAME"],
        _ => return None,
    })
}

/// How long a downloaded list is used before asking whether there's a newer one. The lists don't
/// change much, and asking costs its host next to nothing.
pub const RDB_FRESH: Duration = Duration::from_secs(30 * 24 * 3600);

/// How many consoles' lists stay in memory. A scan describing one console's games while the worker
/// asks about another's would otherwise read both lists again for every game, which on a first scan
/// of a big library took seconds a game.
pub const LIBDB_KEEP: usize = 3;

/// How long a list that isn't all downloaded yet is used as it is by a lookup that may not download
/// (a scan's): long enough not to read it again for every game, short enough to pick up what the
/// worker downloads meanwhile.
pub const PARTIAL_FOR: Duration = Duration::from_secs(60);

struct LoadedDb {
    console: String,
    db: Arc<LibDb>,
    partial: bool,
    at: Instant,
}

#[derive(Default)]
struct LibState {
    dbs: Vec<LoadedDb>,
    reads: usize,
}

/// The local database.
pub struct Libretro {
    dir: PathBuf,
    base: String,
    c: Client,
    state: Mutex<LibState>,
}

/// One console's list, indexed.
#[derive(Default)]
pub struct LibDb {
    pub(crate) recs: Vec<RdbRecord>,
    rec_file: Vec<u8>,
    by_crc: HashMap<u32, i32>,
    by_serial: HashMap<String, i32>,
    by_key: HashMap<String, Vec<i32>>,
    keys: Vec<String>,
    by_word: HashMap<String, Vec<i32>>,
    all_files: Vec<&'static str>,
}

impl LibDb {
    pub(crate) fn add(&mut self, r: RdbRecord, file: u8) {
        if r.name.is_empty() {
            return;
        }
        let i = self.recs.len() as i32;
        if r.has_crc {
            self.by_crc.entry(r.crc).or_insert(i);
        }
        if !r.serial.is_empty() {
            self.by_serial.entry(normal_serial(&r.serial)).or_insert(i);
        }
        let k = name_key(&r.name);
        if !self.by_key.contains_key(&k) {
            let ki = self.keys.len() as i32;
            self.keys.push(k.clone());
            for w in k.split_whitespace() {
                self.by_word.entry(w.to_string()).or_default().push(ki);
            }
        }
        self.by_key.entry(k).or_default().push(i);
        self.recs.push(r);
        self.rec_file.push(file);
    }

    /// Picks among records of one game: the region the file says it's from if there's a match,
    /// otherwise whichever the owner's order of regions likes best.
    fn best(&self, ids: &[i32], tags: &str) -> i32 {
        let want = tags.to_lowercase();
        let (mut best, mut best_rank) = (ids[0], 99);
        for &i in ids {
            let (_, t) = clean_name(&self.recs[i as usize].name);
            let mut rank = region_rank(&t);
            if !want.is_empty() && region_rank(&want) == rank {
                rank -= 20;
            }
            // A record with more known about it beats one with less.
            if self.recs[i as usize].developer.is_empty() {
                rank += 1;
            }
            if rank < best_rank {
                best = i;
                best_rank = rank;
            }
        }
        best
    }

    /// Finds names that might be meant: those sharing the most words, scored. It doesn't look at
    /// every name in the list, which an old machine would feel.
    fn closest(&self, title: &str, want: usize) -> Vec<(String, i32)> {
        let mut shared: HashMap<i32, i32> = HashMap::new();
        for w in words(title) {
            let Some(list) = self.by_word.get(&w) else { continue };
            if list.len() > 4000 {
                continue; // "super", "the": they don't tell games apart
            }
            for k in list {
                *shared.entry(*k).or_insert(0) += 1;
            }
        }
        let mut pairs: Vec<(i32, i32)> = shared.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        pairs.truncate(150);
        let mut out: Vec<(String, i32)> = pairs
            .iter()
            .map(|(k, _)| {
                let key = self.keys[*k as usize].clone();
                let s = name_score(title, &key);
                (key, s)
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        out.truncate(want);
        out
    }

    fn info(&self, i: i32) -> Info {
        let r = &self.recs[i as usize];
        let mut inf = Info {
            id: r.name.clone(),
            title: line(&r.name),
            developer: company(&r.developer),
            publisher: company(&r.publisher),
            franchise: line(&r.franchise),
            ..Default::default()
        };
        inf.genres = lines(&r.genre.split(',').collect::<Vec<_>>(), 8);
        if r.users > 0 && r.users <= 64 {
            inf.players = r.users;
        }
        if r.release_year > 1950 && r.release_year < 2100 {
            inf.released = r.release_year.to_string();
            if r.release_month >= 1 && r.release_month <= 12 {
                inf.released = format!("{}-{:02}", r.release_year, r.release_month);
            }
        }
        if r.edge > 0 && r.edge <= 10 {
            inf.scores.push(Score { source: "Edge".into(), kind: "critic".into(), value: r.edge as f64 * 10.0, ..Default::default() });
        }
        if r.famitsu > 0 && r.famitsu <= 40 {
            inf.scores.push(Score { source: "Famitsu".into(), kind: "critic".into(), value: r.famitsu as f64 * 2.5, ..Default::default() });
        }
        for a in [("ESRB", &r.esrb), ("PEGI", &r.pegi), ("CERO", &r.cero), ("ELSPA", &r.elspa)] {
            if let Some(x) = crate::ages::new_age(a.0, a.1) {
                inf.ages.push(x);
            }
        }
        // Records of the same game fill each other's gaps: the metadata files behind these don't
        // cover every revision.
        if let Some(others) = self.by_key.get(&name_key(&r.name)) {
            for &j in others {
                let o = &self.recs[j as usize];
                if j == i {
                    continue;
                }
                if inf.developer.is_empty() {
                    inf.developer = company(&o.developer);
                }
                if inf.publisher.is_empty() {
                    inf.publisher = company(&o.publisher);
                }
                if inf.genres.is_empty() {
                    inf.genres = lines(&o.genre.split(',').collect::<Vec<_>>(), 8);
                }
                if inf.players == 0 && o.users > 0 && o.users <= 64 {
                    inf.players = o.users;
                }
                if inf.released.is_empty() && o.release_year > 1950 && o.release_year < 2100 {
                    inf.released = o.release_year.to_string();
                }
                if inf.ages.is_empty() {
                    for a in [("ESRB", &o.esrb), ("PEGI", &o.pegi), ("CERO", &o.cero), ("ELSPA", &o.elspa)] {
                        if let Some(x) = crate::ages::new_age(a.0, a.1) {
                            inf.ages.push(x);
                        }
                    }
                }
            }
        }
        inf
    }

    fn ids_for(&self, name: &str) -> &[i32] {
        self.by_key.get(&name_key(name)).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

/// The regions a Redump-style GameCube or Wii serial names, from the last letter of the game's id.
fn gc_region(b: u8) -> Option<&'static str> {
    Some(match b {
        b'E' => "USA",
        b'J' => "JPN",
        b'P' | b'X' => "EUR",
        b'Y' => "FAH",
        b'D' => "NOE",
        b'S' => "ESP",
        b'F' => "FRA",
        b'I' => "ITA",
        b'H' => "HOL",
        _ => return None,
    })
}

/// Lists how a list might write a disc's product code. Discs of a set add which disc they are,
/// counting from 0.
pub fn serial_forms(console: &str, serial: &str, disc: i32) -> Vec<String> {
    if serial.is_empty() {
        return Vec::new();
    }
    let mut out = vec![serial.to_string()];
    if disc > 0 {
        out.push(format!("{serial}-{}", disc - 1));
    } else {
        out.push(format!("{serial}-0"));
    }
    if serial.len() == 6
        && (console == "gc" || console == "wii")
        && let Some(r) = gc_region(serial.as_bytes()[3])
    {
        let prefix = if console == "wii" { "RVL-" } else { "DL-DOL-" };
        out.push(format!("{prefix}{}-{r}", &serial[..4]));
    }
    out
}

/// Lets SLUS-00594, SLUS_005.94 and slus00594 all be the same.
pub fn normal_serial(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '-' | '_' | '.' | ' ')).collect::<String>().to_uppercase()
}

/// Reads a developer or publisher. The list says "Unknown" for some, which isn't a name to show as
/// who made a game or look a logo up for.
pub(crate) fn company(s: &str) -> String {
    let s = line(s);
    if s.eq_ignore_ascii_case("unknown") { String::new() } else { s }
}

/// Consoles whose games are started by a product code on the disc, or, for the Xbox, by a title id
/// the product code is written from.
fn disc_console(c: &str) -> bool {
    matches!(c, "ps1" | "ps2" | "psp" | "dc" | "saturn" | "segacd" | "gc" | "wii" | "wiiu" | "ps3" | "xbox")
}

/// Says two names could be one game, or the first says nothing: a file called rom.z64 isn't
/// disagreeing with anything.
fn same_game(file_title: &str, other: &str) -> bool {
    if unhelpful_name(file_title) {
        return true;
    }
    // A name that goes on well past the other's is usually a game built on it.
    if words(file_title).len() >= words(other).len() + 2 {
        return false;
    }
    name_score(file_title, other) >= 60
}

fn read_kept(p: &Path) -> Option<Vec<u8>> {
    fs::read(p).ok()
}

impl Libretro {
    /// The database, keeping its lists in `dir`.
    pub fn new(http: Arc<dyn Http>, dir: impl Into<PathBuf>) -> Libretro {
        Libretro {
            dir: dir.into(),
            base: "https://raw.githubusercontent.com/libretro/libretro-database/master/rdb".into(),
            c: Client::new("libretro", http, Duration::from_millis(500)),
            state: Mutex::new(LibState::default()),
        }
    }

    /// Changes where the lists come from. Only tests do.
    pub fn with_base(mut self, base: &str) -> Libretro {
        self.base = base.to_string();
        self
    }

    /// How many lists have been read from disk. Tests check it.
    pub fn reads(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).reads
    }

    /// Gets a console's list, reusing what's on disk when it's recent, and when the host can't be
    /// reached. Lists aren't secret: a plain file in the cache folder.
    pub(crate) fn fetch_file(&self, ctx: &Ctx, name: &str) -> Result<Vec<u8>> {
        if self.dir.as_os_str().is_empty() {
            return Err(Error::other("no cache folder"));
        }
        let p = self.dir.join(format!("{name}.rdb"));
        let stat = fs::metadata(&p);
        let age = |m: &fs::Metadata| m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or(Duration::ZERO);
        if let Ok(st) = &stat
            && age(st) < RDB_FRESH
        {
            return Ok(fs::read(&p)?);
        }
        let with_ext = |ext: &str| PathBuf::from(format!("{}{ext}", p.display()));
        // Not every console's extras have a list. There's no need to keep asking.
        if let Ok(m) = fs::metadata(with_ext(".missing"))
            && age(&m) < RDB_FRESH
        {
            return Err(Error::NotFound);
        }
        let have = stat.is_ok();
        if ctx.is_offline() {
            if have {
                return Ok(fs::read(&p)?);
            }
            return Err(Error::Offline);
        }
        let mut req = Request::get(format!("{}/{}.rdb", self.base, path_escape(name)));
        if have && let Some(etag) = read_kept(&with_ext(".etag")) {
            let etag = String::from_utf8_lossy(&etag).trim().to_string();
            if !etag.is_empty() && etag.len() < 200 {
                // Go compared the raw length, before trimming; the stored value is one header.
                req.set_header("If-None-Match", &etag);
            }
        }
        let res = match self.c.do_request(ctx, &mut req, RDB_MAX_FILE + 1) {
            Ok(r) => r,
            Err(e) => {
                if have {
                    return Ok(fs::read(&p)?);
                }
                return Err(e);
            }
        };
        match res.status {
            200 => {}
            304 => {
                if let Ok(f) = fs::OpenOptions::new().write(true).open(&p) {
                    let _ = f.set_modified(SystemTime::now());
                }
                return Ok(fs::read(&p)?);
            }
            _ => {
                if have {
                    return Ok(fs::read(&p)?);
                }
                if res.status == 404 && fs::create_dir_all(&self.dir).is_ok() {
                    let _ = fs::write(with_ext(".missing"), b"");
                }
                return Err(self.c.status_error(&res));
            }
        }
        let b = res.body;
        if b.len() > RDB_MAX_FILE || parse_rdb(&b, |_| {}).is_err() {
            if have {
                return Ok(fs::read(&p)?);
            }
            return Err(Error::BadRdb);
        }
        fs::create_dir_all(&self.dir)?;
        let tmp = with_ext(".tmp");
        fs::write(&tmp, &b)?;
        if let Err(e) = fs::rename(&tmp, &p) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        let etag = res.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("etag")).map(|(_, v)| v.clone()).unwrap_or_default();
        if !etag.is_empty() {
            let _ = fs::write(with_ext(".etag"), etag.as_bytes());
        }
        Ok(b)
    }

    /// Puts a console's list in memory, as if it had been loaded. Only tests do.
    #[cfg(test)]
    pub(crate) fn preload(&self, console: &str, db: LibDb) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.dbs.insert(0, LoadedDb { console: console.to_string(), db: Arc::new(db), partial: false, at: Instant::now() });
    }

    /// Gets a console's list ready. A few consoles stay in memory.
    fn load(&self, ctx: &Ctx, console: &str) -> Result<Arc<LibDb>> {
        let names = rdb_names(console).ok_or(Error::NotFound)?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = st.dbs.iter().position(|l| l.console == console) {
            let l = &st.dbs[i];
            // A partial list is kept for lookups that may not download; one that may goes and gets
            // the rest.
            if !l.partial || (ctx.is_offline() && l.at.elapsed() < PARTIAL_FOR) {
                let l = st.dbs.remove(i);
                let db = l.db.clone();
                st.dbs.insert(0, l);
                return Ok(db);
            }
        }
        let mut d = LibDb { all_files: names.to_vec(), ..Default::default() };
        let mut first_err: Option<Error> = None;
        let (mut got, mut missing) = (0, false);
        for (i, name) in names.iter().enumerate() {
            let b = match self.fetch_file(ctx, name) {
                Ok(b) => b,
                Err(e) => {
                    missing = missing || matches!(e, Error::Offline);
                    first_err.get_or_insert(e);
                    continue;
                }
            };
            st.reads += 1;
            if let Err(e) = parse_rdb(&b, |r| d.add(r, i as u8)) {
                first_err.get_or_insert(e);
                continue;
            }
            got += 1;
        }
        if got == 0
            && let Some(e) = first_err
        {
            return Err(e);
        }
        let d = Arc::new(d);
        st.dbs.retain(|x| x.console != console);
        st.dbs.insert(0, LoadedDb { console: console.to_string(), db: d.clone(), partial: missing, at: Instant::now() });
        st.dbs.truncate(LIBDB_KEEP);
        Ok(d)
    }

    /// What `lookup` and the art source share: which record a file is. Returns the list, the
    /// record, how the match was made and how sure it is.
    pub(crate) fn find(&self, ctx: &Ctx, q: &Query) -> Result<(Arc<LibDb>, i32, &'static str, i32)> {
        let d = self.load(ctx, &q.console)?;
        for crc in &q.crcs {
            if let Some(&i) = d.by_crc.get(crc) {
                return Ok((d, i, METHOD_CHECKSUM, 100));
            }
        }
        for form in serial_forms(&q.console, &q.serial, disc_number(&q.tags)) {
            if let Some(&i) = d.by_serial.get(&normal_serial(&form)) {
                // A fan's hack of a cartridge game keeps the code of the game it was made from. A
                // disc's code is what its console starts it by, so a disc can be believed.
                if disc_console(&q.console) || same_game(&q.title, &d.recs[i as usize].name) {
                    return Ok((d, i, METHOD_SERIAL, 98));
                }
            }
        }
        // So does its header's name, so the file's own name has to agree.
        if !q.header_title.is_empty() && same_game(&q.title, &q.header_title) {
            let ids = d.ids_for(&q.header_title);
            if !ids.is_empty() {
                let b = d.best(ids, &q.tags);
                return Ok((d, b, METHOD_NAME, name_confidence(100)));
            }
        }
        let ids = d.ids_for(&q.title);
        if !ids.is_empty() {
            let b = d.best(ids, &q.tags);
            return Ok((d, b, METHOD_NAME, name_confidence(100)));
        }
        // Another version in the file's archive is known exactly. It's the same game, by the
        // archive's reckoning, so its details hold. If its name is something else it can only be
        // another region's: the file keeps the name it has, which is why it's less sure.
        for crc in &q.alt_crcs {
            if let Some(&i) = d.by_crc.get(crc) {
                if same_game(&q.title, &d.recs[i as usize].name) {
                    return Ok((d, i, METHOD_CHECKSUM, 95));
                }
                return Ok((d, i, METHOD_CHECKSUM, crate::merge::RENAME_CONFIDENCE - 5));
            }
        }
        let c = d.closest(&q.title, 1);
        if let Some((key, score)) = c.first()
            && *score >= ACCEPT_SCORE
        {
            let ids = d.by_key.get(key).cloned().unwrap_or_default();
            let b = d.best(&ids, &q.tags);
            return Ok((d, b, METHOD_NAME, name_confidence(*score)));
        }
        Err(Error::NotFound)
    }
}

impl Source for Libretro {
    fn about(&self) -> About {
        About {
            id: "libretro".into(),
            name: "libretro database".into(),
            site: "https://github.com/libretro/libretro-database".into(),
            why: "Recognises your exact files by checksum, on this server, for no requests at all.".into(),
            gives: ["exact file match", "dates", "developer", "publisher", "genre", "players", "critic score", "age ratings"]
                .map(String::from)
                .to_vec(),
            fields: vec![],
            cost: "Free, no account".into(),
            limit: "Each console's list is downloaded once and checked for updates monthly.".into(),
            sends: "Nothing about your games. It downloads a list for each console you have, and matches here".into(),
            credit: "Game data from the libretro database".into(),
            license: "CC BY-SA 4.0".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let (d, i, method, conf) = self.find(ctx, q)?;
        let mut inf = d.info(i);
        inf.method = method.into();
        inf.confidence = conf;
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>> {
        let d = self.load(ctx, console)?;
        let mut out = Vec::new();
        for (key, score) in d.closest(title, 20) {
            for &i in d.by_key.get(&key).map(|v| v.as_slice()).unwrap_or(&[]) {
                let r = &d.recs[i as usize];
                out.push(Candidate {
                    source: "libretro".into(),
                    id: r.name.clone(),
                    title: line(&r.name),
                    year: r.release_year,
                    score,
                    ..Default::default()
                });
                if out.len() >= 30 {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    /// An id here is the game's full name in the list.
    fn fetch(&self, ctx: &Ctx, console: &str, id: &str) -> Result<Info> {
        let d = self.load(ctx, console)?;
        for &i in d.ids_for(id) {
            if d.recs[i as usize].name == id {
                let mut inf = d.info(i);
                inf.method = METHOD_MANUAL.into();
                inf.confidence = 100;
                return Ok(inf);
            }
        }
        Err(Error::NotFound)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        self.load(ctx, "vb")?;
        Ok("The database can be reached.".into())
    }

    /// The download can wait for the first game that needs it, but a failure is better found here,
    /// once, than by every game in the batch.
    fn prepare(&self, ctx: &Ctx, console: &str, _qs: &[Query]) -> Result<()> {
        match self.load(ctx, console) {
            Ok(_) | Err(Error::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn is_preparer(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------- pictures

/// Adds libretro's pictures to the database's matches. It's a source of its own so that it can be
/// switched off by itself.
pub struct LibretroArt {
    db: Arc<Libretro>,
    base: String,
}

/// Makes a game's name into the name of its picture.
pub fn thumb_name(name: &str) -> String {
    name.chars().map(|c| if matches!(c, '&' | '*' | '/' | ':' | '`' | '"' | '<' | '>' | '?' | '\\' | '|') { '_' } else { c }).collect()
}

impl LibretroArt {
    /// The pictures of the games in `db`.
    pub fn new(db: Arc<Libretro>) -> LibretroArt {
        LibretroArt { db, base: "https://thumbnails.libretro.com".into() }
    }

    /// Changes where the pictures come from. Only tests do.
    pub fn with_base(mut self, base: &str) -> LibretroArt {
        self.base = base.to_string();
        self
    }

    fn picture(&self, system: &str, kind: &str, name: &str) -> String {
        format!("{}/{}/{}/{}.png", self.base, path_escape(system), kind, path_escape(&thumb_name(name)))
    }

    fn pictures(&self, d: &LibDb, i: i32) -> Info {
        let r = &d.recs[i as usize];
        let sys = d.all_files[d.rec_file[i as usize] as usize];
        let mut inf = Info {
            id: r.name.clone(),
            poster: self.picture(sys, "Named_Boxarts", &r.name),
            backdrop: self.picture(sys, "Named_Snaps", &r.name),
            ..Default::default()
        };
        inf.art = vec![
            ArtRef { ref_: self.picture(sys, "Named_Snaps", &r.name), kind: "screenshot".into() },
            ArtRef { ref_: self.picture(sys, "Named_Titles", &r.name), kind: "title".into() },
            // Not every console's set has logos: one that isn't there is simply not shown.
            ArtRef { ref_: self.picture(sys, "Named_Logos", &r.name), kind: "logo".into() },
        ];
        // If this exact release has no picture, another release of the game might.
        let mut seen = 0;
        for &j in d.ids_for(&r.name) {
            if j != i && seen < 3 && d.recs[j as usize].name != r.name {
                seen += 1;
                let name = &d.recs[j as usize].name;
                let osys = d.all_files[d.rec_file[j as usize] as usize];
                inf.more_posters.push(self.picture(osys, "Named_Boxarts", name));
                inf.more_backdrops.push(self.picture(osys, "Named_Snaps", name));
            }
        }
        // And some pictures are named for the game alone.
        if let Some((short, _)) = r.name.split_once(" (") {
            inf.more_posters.push(self.picture(sys, "Named_Boxarts", short));
            inf.more_backdrops.push(self.picture(sys, "Named_Snaps", short));
        }
        inf
    }

    /// Adds covers to the first few of the database's search results. They're only looked at while
    /// someone is choosing, and each is fetched at most once.
    pub fn decorate(&self, ctx: &Ctx, console: &str, list: &mut [Candidate]) {
        let Ok(d) = self.db.load(ctx, console) else { return };
        let mut shown = 0;
        for c in list.iter_mut() {
            if c.source != "libretro" || shown >= 12 {
                continue;
            }
            for &j in d.ids_for(&c.id) {
                if d.recs[j as usize].name == c.id {
                    c.poster = self.picture(d.all_files[d.rec_file[j as usize] as usize], "Named_Boxarts", &d.recs[j as usize].name);
                    shown += 1;
                    break;
                }
            }
        }
    }
}

impl Source for LibretroArt {
    fn about(&self) -> About {
        About {
            id: "libretroart".into(),
            name: "libretro thumbnails".into(),
            site: "https://github.com/libretro-thumbnails/libretro-thumbnails".into(),
            why: "Box art, title screens and in-game pictures, with no account needed.".into(),
            gives: ["cover", "screenshots", "title screen"].map(String::from).to_vec(),
            fields: vec![],
            cost: "Free, no account".into(),
            limit: "No stated limit. This server asks for four pictures a second at most, once per picture, and keeps them.".into(),
            sends: "The names of your games, as the database lists them".into(),
            credit: "Pictures from the libretro thumbnails project".into(),
            license: "None stated; the pictures themselves belong to their publishers. Kept on this server only".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let (d, i, method, conf) = self.db.find(ctx, q)?;
        let mut inf = self.pictures(&d, i);
        inf.method = method.into();
        inf.confidence = conf;
        Ok(inf)
    }

    /// The database's own search lists the same games.
    fn search(&self, _ctx: &Ctx, _console: &str, _title: &str) -> Result<Vec<Candidate>> {
        Err(Error::NotFound)
    }

    fn fetch(&self, ctx: &Ctx, console: &str, id: &str) -> Result<Info> {
        let d = self.db.load(ctx, console)?;
        for &i in d.ids_for(id) {
            if d.recs[i as usize].name == id {
                let mut inf = self.pictures(&d, i);
                inf.method = METHOD_MANUAL.into();
                inf.confidence = 100;
                return Ok(inf);
            }
        }
        Err(Error::NotFound)
    }

    fn test(&self, _ctx: &Ctx) -> Result<String> {
        Ok("This source needs no key.".into())
    }
}
