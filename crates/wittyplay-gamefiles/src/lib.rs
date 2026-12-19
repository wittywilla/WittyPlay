//! Converts between a game's .wittyplay and the industry-standard files other game programs keep
//! beside games: a folder's gamelist.xml, a game's .nfo, pictures in media/ folders or named
//! after the game, per-game remap (.rmp) and input override (.cfg) files.
//!
//! `gather` reads what is beside a game into a .wittyplay document; `write_out` writes a document
//! back out to those files. Both only read and write inside the game's own folder, check every
//! file's size before reading it, and never follow a path a file names outside that folder.
//! `write_out` never removes a file, keeps what it doesn't set, and replaces a file only when told
//! to (a gamelist.xml entry for the same game, and the lines of a .cfg or .rmp it sets, are always
//! updated).

mod config;
mod gamelist;
mod nfo;
mod pictures;
mod writeout;
mod xml;

pub use writeout::{Options, Written, write_out};

use config::{read_config, read_remap};
use gamelist::{read_gamelist, read_gamelist_entry};
use nfo::read_nfo;
use pictures::{PICTURE_EXTS, PICTURE_KINDS, pictures_beside};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::SystemTime;
use wittyplay_file::{ControlSet, Controls, Details, Doc, Error, MAX_IMAGE, PlayerControls, Players, VERSION};

/// The largest gamelist.xml read.
pub const MAX_GAMELIST: u64 = 16 << 20;
/// The largest .nfo read.
pub const MAX_NFO: u64 = 1 << 20;
/// The largest .rmp or .cfg read.
pub const MAX_CONFIG: u64 = 256 << 10;

/// What `gather` found beside a game.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Found {
    /// A gamelist.xml entry.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gamelist: bool,
    /// An .nfo.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub nfo: bool,
    /// Roles found, "screenshot" for each screenshot.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
    /// An .rmp.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remap: bool,
    /// A .cfg.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub config: bool,
    /// The game's own files that were read (its .nfo, .rmp, .cfg and pictures), for a caller that
    /// retires them once they're in a .wittyplay. A folder's gamelist.xml is shared by its games,
    /// so it is never one of them.
    #[serde(skip)]
    pub sources: Vec<PathBuf>,
}

impl Found {
    /// Says something was found.
    pub fn any(&self) -> bool {
        self.gamelist || self.nfo || !self.pictures.is_empty() || self.remap || self.config
    }
}

type BaseFn = fn(&Path) -> String;

static BASE_OF: RwLock<BaseFn> = RwLock::new(base);

/// Sets the function that names the files beside a game. WittyPlay sets it to its own (which
/// knows a game packed in an archive); `base` is the default.
pub fn set_base_of(f: BaseFn) {
    *BASE_OF.write().unwrap_or_else(|e| e.into_inner()) = f;
}

/// The name the files beside a game are named after.
pub fn base_of(game_path: &Path) -> String {
    (BASE_OF.read().unwrap_or_else(|e| e.into_inner()))(game_path)
}

/// A game file's name without its extension: "Made Up Quest (USA)".
pub fn base(game_path: &Path) -> String {
    let name = game_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.rfind('.') {
        Some(i) => name[..i].to_string(),
        None => name,
    }
}

/// Where a game's own .wittyplay goes: beside it, named after it.
pub fn sidecar_path(game_path: &Path) -> PathBuf {
    game_path.parent().unwrap_or(Path::new("")).join(format!("{}{}", base_of(game_path), wittyplay_file::EXT))
}

/// Says some standard file is beside the game, cheaply (names only, nothing read).
pub fn has(game_path: &Path) -> bool {
    let dir = game_path.parent().unwrap_or(Path::new(""));
    let base = base_of(game_path);
    for ext in [".nfo", ".rmp", ".cfg"] {
        if is_file(&dir.join(format!("{base}{ext}")), 0) {
            return true;
        }
    }
    let file = game_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if gamelist_has(dir, &file) {
        return true;
    }
    for k in PICTURE_KINDS {
        for ext in PICTURE_EXTS {
            if is_file(&dir.join("media").join(k.folder).join(format!("{base}{ext}")), 0) {
                return true;
            }
        }
    }
    false
}

/// Reads what the standard files beside a game say into a .wittyplay document. No document and no
/// error: nothing was found.
pub fn gather(game_path: &Path) -> Result<(Option<Doc>, Found), Error> {
    let mut found = Found::default();
    let dir = game_path.parent().unwrap_or(Path::new("")).to_path_buf();
    let base = base_of(game_path);
    let file = game_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut d = Doc::new(VERSION);
    d.game = Some(Default::default());
    let mut seen: HashSet<String> = HashSet::new(); // a picture is added once, however many files name it
    let mut add = |d: &mut Doc, found: &mut Found, role: &str, p: &Path| -> bool {
        let key = clean(p).to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            return false;
        }
        if !add_picture(d, role, p) {
            return false;
        }
        found.sources.push(p.to_path_buf());
        true
    };
    if let Some(e) = read_gamelist_entry(&dir, &file) {
        found.gamelist = true;
        e.fill_doc(&mut d);
        for (role, p) in e.pictures(&dir) {
            if add(&mut d, &mut found, &role, &p) {
                found.pictures.push(role);
            }
        }
    }
    let nfo_path = dir.join(format!("{base}.nfo"));
    if let Some(n) = read_nfo(&nfo_path) {
        found.nfo = true;
        found.sources.push(nfo_path);
        n.fill_doc(&mut d);
    }
    for (role, paths) in pictures_beside(&dir, &base) {
        for p in paths {
            if add(&mut d, &mut found, &role, &p) {
                found.pictures.push(role.clone());
            }
        }
    }
    let rmp = dir.join(format!("{base}.rmp"));
    if let Some((ps, dev)) = read_remap(&rmp) {
        found.remap = true;
        found.sources.push(rmp);
        let set = ensure_controls(&mut d);
        for p in ps {
            merge_player(set, p);
        }
        for (n, v) in dev {
            merge_player(set, PlayerControls { player: n, device: v, ..PlayerControls::default() });
        }
    }
    let cfg = dir.join(format!("{base}.cfg"));
    if let Some(cs) = read_config(&cfg) {
        found.config = true;
        found.sources.push(cfg);
        let set = ensure_controls(&mut d);
        *set = cs.over(set);
    }
    if !found.any() {
        return Ok((None, found));
    }
    if let Some(m) = d.game.as_mut().and_then(|g| g.details.as_mut())
        && m.title.is_empty()
    {
        m.title = game_title(&base);
    }
    Ok((Some(d), found))
}

fn ensure_controls(d: &mut Doc) -> &mut ControlSet {
    d.controls.get_or_insert_with(Controls::default).default.get_or_insert_with(ControlSet::default)
}

fn merge_player(s: &mut ControlSet, p: PlayerControls) {
    *s = ControlSet { players: vec![p], ..ControlSet::default() }.over(s);
}

/// A title from a dump's file name: "Made Up Quest (USA) (Rev 1)" is "Made Up Quest".
pub(crate) fn game_title(base: &str) -> String {
    let cut = base.char_indices().find(|(_, c)| *c == '(' || *c == '[').map(|(i, _)| i).filter(|i| *i > 0);
    base[..cut.unwrap_or(base.len())].trim().to_string()
}

fn add_picture(d: &mut Doc, role: &str, path: &Path) -> bool {
    if !is_file(path, MAX_IMAGE as u64) {
        return false;
    }
    let Ok(b) = std::fs::read(path) else { return false };
    if wittyplay_file::image_type(&b).is_empty() {
        return false;
    }
    if role == "screenshot" {
        d.add_screenshot(&b).is_ok()
    } else if d.game.as_ref().is_some_and(|g| g.artwork.get(role).is_some_and(|p| !p.is_empty())) {
        d.add_image(role, &b).is_ok() // another region's box, a second fan art...
    } else {
        d.set_image(role, &b).is_ok()
    }
}

/// Says `p` is an ordinary file of at most `max` bytes (any size when `max` is 0). Links are not
/// followed out of the folder: a link is not an ordinary file to `symlink_metadata`.
pub(crate) fn is_file(p: &Path, max: u64) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && (max == 0 || m.len() <= max))
}

pub(crate) fn read_small(p: &Path, max: u64) -> Option<Vec<u8>> {
    if !is_file(p, max) {
        return None;
    }
    let b = std::fs::read(p).ok()?;
    (b.len() as u64 <= max).then_some(b)
}

/// Cleans a path lexically, as `filepath.Clean` does.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// Says `rel`, a path a file in `dir` names, stays inside `dir`, and gives it as a full path.
pub(crate) fn inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim();
    if rel.is_empty() || rel.contains('\0') || rel.contains("://") {
        return None;
    }
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || (rel.len() >= 2 && rel.as_bytes()[1] == b':') {
        return None; // rooted, or a drive on any system
    }
    let mut depth = 0i32;
    let mut out = dir.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
                out.pop();
            }
            p => {
                depth += 1;
                out.push(p);
            }
        }
    }
    Some(out)
}

/// A folder's entries, read once and kept while the file stays the same.
struct GlCached {
    mod_time: Option<SystemTime>,
    size: u64,
    paths: HashSet<String>,
}

static GL_CACHE: Mutex<Option<HashMap<PathBuf, GlCached>>> = Mutex::new(None);

/// Says the folder's gamelist.xml has an entry for the file. A folder's entries are read once and
/// kept while the file stays the same, so counting a whole library reads each gamelist.xml once.
fn gamelist_has(dir: &Path, file: &str) -> bool {
    let Ok(st) = std::fs::symlink_metadata(dir.join("gamelist.xml")) else { return false };
    if !st.is_file() || st.len() > MAX_GAMELIST {
        return false;
    }
    let mod_time = st.modified().ok();
    let mut guard = GL_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    let fresh = cache.get(dir).is_some_and(|c| c.mod_time == mod_time && c.size == st.len());
    if !fresh {
        let mut paths = HashSet::new();
        if let Some((games, _)) = read_gamelist(dir) {
            for g in games {
                let p = g.path.trim().replace('\\', "/");
                paths.insert(p.strip_prefix("./").unwrap_or(&p).to_lowercase());
            }
        }
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(dir.to_path_buf(), GlCached { mod_time, size: st.len(), paths });
    }
    cache.get(dir).is_some_and(|c| c.paths.contains(&file.to_lowercase()))
}

/// Writes a file through a temporary file beside it, so a reader never sees half of it.
pub(crate) fn write_atomic(p: &Path, b: &[u8]) -> std::io::Result<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = p.parent().unwrap_or(Path::new("."));
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let res = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(b)?;
        f.flush()?;
        drop(f);
        std::fs::rename(&tmp, p)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

pub(crate) fn details(d: &mut Doc) -> &mut Details {
    d.game.get_or_insert_with(Default::default).details.get_or_insert_with(Details::default)
}

pub(crate) fn set_if(dst: &mut String, v: &str) {
    let v = v.trim();
    if !v.is_empty() && dst.is_empty() {
        *dst = v.to_string();
    }
}

pub(crate) fn replace_if(dst: &mut String, v: &str) {
    if !v.is_empty() {
        *dst = v.to_string();
    }
}

/// Drops control characters other than new lines and tabs.
pub(crate) fn clean_text(s: &str) -> String {
    s.trim().chars().filter(|r| !((*r < '\u{20}' && *r != '\n' && *r != '\t') || *r == '\u{7f}')).collect()
}

pub(crate) use clean_text as clean_str;

pub(crate) fn split_list(s: &str) -> Vec<String> {
    s.split([',', '/', ';']).map(str::trim).filter(|p| !p.is_empty()).take(wittyplay_file::MAX_LIST_ITEMS).map(str::to_string).collect()
}

pub(crate) fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// Reads 19940815T000000, 1994-08-15 or 1994.
pub(crate) fn release_date(s: &str) -> (i64, String) {
    let s = s.trim();
    let b = s.as_bytes();
    let dg = |r: std::ops::Range<usize>| b.get(r.clone()).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    if b.len() >= 8 && dg(0..8) {
        let y: i64 = s[..4].parse().unwrap_or(0);
        if (1950..=3000).contains(&y) {
            return (y, format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..8]));
        }
    }
    if b.len() >= 4 && dg(0..4) {
        let y: i64 = s[..4].parse().unwrap_or(0);
        if (1950..=3000).contains(&y) {
            if b.len() >= 10 && b[4] == b'-' && dg(5..7) && b[7] == b'-' && dg(8..10) {
                return (y, s[..10].to_string());
            }
            return (y, String::new());
        }
    }
    (0, String::new())
}

/// Reads "2", "1-4" or "1+".
pub(crate) fn players(s: &str) -> Option<Players> {
    let s = s.trim();
    let s = s.strip_suffix('+').unwrap_or(s).trim();
    let (lo, hi) = match s.split_once('-') {
        Some((l, h)) => (l, Some(h)),
        None => (s, None),
    };
    let a: i64 = lo.trim().parse().ok().filter(|a| (0..=64).contains(a))?;
    let mut p = Players { min: 1, max: a, ..Players::default() };
    if let Some(h) = hi {
        let b: i64 = h.trim().parse().ok().filter(|b| *b >= a && *b <= 64)?;
        p.min = a;
        p.max = b;
    }
    if p.max == 0 {
        return None;
    }
    if p.min > p.max {
        p.min = p.max;
    }
    Some(p)
}

#[cfg(test)]
mod tests;
