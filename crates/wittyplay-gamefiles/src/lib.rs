//! Converts between a game's .wittyplay and the industry-standard files other game programs keep
//! beside games: a folder's gamelist.xml, a game's .nfo, pictures named after the game, per-game
//! remap (.rmp) and input override (.cfg) files.
//!
//! Nothing here opens a file. [`Beside::of`] says which of a folder's files belong to a game,
//! [`gather`] makes a .wittyplay document of what they hold, and [`write_out`] and
//! [`update_gamelist`] make those files of a document. The caller reads and writes them, in the
//! game's own folder only: a path a file names is never more than a name.

mod config;
mod gamelist;
mod nfo;
mod pictures;
mod writeout;
mod xml;

pub use gamelist::{split_gamelist, update_gamelist};
pub use writeout::{Options, Part, write_out};

use config::{read_config, read_remap};
use nfo::read_nfo;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use wittyplay_file::{ControlSet, Controls, Details, Doc, Error, MAX_IMAGE, PlayerControls, Players, VERSION};

/// The largest gamelist.xml read.
pub const MAX_GAMELIST: usize = 16 << 20;
/// The largest .nfo read.
pub const MAX_NFO: usize = 1 << 20;
/// The largest .rmp or .cfg read.
pub const MAX_CONFIG: usize = 256 << 10;
/// The shared list of a folder's games.
pub const GAMELIST: &str = "gamelist.xml";

/// The names of the files in one folder, found in any case.
#[derive(Debug, Clone, Default)]
pub struct Names(HashMap<String, String>);

impl Names {
    /// The names of a folder's files.
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Names {
        Names(names.into_iter().map(|n| (n.to_lowercase(), n.to_string())).collect())
    }

    /// The file by this name, as it's really spelled.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(&name.to_lowercase()).map(String::as_str)
    }
}

/// The files beside a game that are about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Beside {
    /// Its .wittyplay.
    pub wittyplay: Option<String>,
    /// Its .nfo.
    pub nfo: Option<String>,
    /// Its .rmp.
    pub remap: Option<String>,
    /// Its .cfg.
    pub config: Option<String>,
    /// Its pictures, each with its role (a .wittyplay's artwork role, or "screenshot"), the one to
    /// show first first.
    pub pictures: Vec<(String, String)>,
}

impl Beside {
    /// What is beside the game in `file`, whose files are named after `base`. `entry` is the
    /// game's own element of the folder's gamelist.xml ([`split_gamelist`]), which may name
    /// pictures.
    pub fn of(folder: &Names, file: &str, base: &str, entry: Option<&str>) -> Beside {
        let own = |ext: &str| folder.get(&format!("{base}{ext}")).filter(|n| *n != file).map(str::to_string);
        let mut pictures = entry.map(|e| gamelist::pictures_of(e, folder)).unwrap_or_default();
        for p in pictures::pictures_beside(folder, base) {
            if !pictures.iter().any(|(_, name)| *name == p.1) {
                pictures.push(p);
            }
        }
        Beside {
            wittyplay: own(wittyplay_file::EXT).or_else(|| folder.get(&format!("{file}{}", wittyplay_file::EXT)).map(str::to_string)),
            nfo: own(".nfo"),
            remap: own(".rmp"),
            config: own(".cfg"),
            pictures,
        }
    }

    /// Every file of it.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let own = [&self.wittyplay, &self.nfo, &self.remap, &self.config].into_iter().flatten();
        own.chain(self.pictures.iter().map(|(_, n)| n)).map(String::as_str)
    }

    /// The first picture of a role.
    pub fn picture(&self, role: &str) -> Option<&str> {
        self.pictures.iter().find(|(r, _)| r == role).map(|(_, n)| n.as_str())
    }

    /// Says there's a standard file: anything but a .wittyplay.
    pub fn standard(&self) -> bool {
        self.nfo.is_some() || self.remap.is_some() || self.config.is_some() || !self.pictures.is_empty()
    }
}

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
    /// The game's own files that were used, for a caller that retires them once they're in a
    /// .wittyplay. A folder's gamelist.xml is shared by its games, so it is never one of them.
    #[serde(skip)]
    pub sources: Vec<String>,
}

impl Found {
    /// Says something was found.
    pub fn any(&self) -> bool {
        self.gamelist || self.nfo || !self.pictures.is_empty() || self.remap || self.config
    }
}

/// Reads what the standard files beside a game say into a .wittyplay document. `files` holds what
/// could be read of `beside`, by name. No document and no error: nothing was found.
pub fn gather(base: &str, beside: &Beside, entry: Option<&str>, files: &BTreeMap<String, Vec<u8>>) -> Result<(Option<Doc>, Found), Error> {
    let mut found = Found::default();
    let mut d = Doc::new(VERSION);
    d.game = Some(Default::default());
    let read = |name: &Option<String>, max: usize| {
        let name = name.as_ref()?;
        files.get(name).filter(|b| b.len() <= max).map(|b| (name.clone(), b.as_slice()))
    };
    if let Some(e) = entry.and_then(gamelist::entry) {
        found.gamelist = true;
        e.fill_doc(&mut d);
    }
    if let Some((name, b)) = read(&beside.nfo, MAX_NFO)
        && let Some(n) = read_nfo(b)
    {
        found.nfo = true;
        found.sources.push(name);
        n.fill_doc(&mut d);
    }
    for (role, name) in &beside.pictures {
        if let Some(b) = files.get(name)
            && add_picture(&mut d, role, b)
        {
            found.pictures.push(role.clone());
            found.sources.push(name.clone());
        }
    }
    if let Some((name, b)) = read(&beside.remap, MAX_CONFIG)
        && let Some((ps, dev)) = read_remap(b)
    {
        found.remap = true;
        found.sources.push(name);
        let set = ensure_controls(&mut d);
        for p in ps {
            merge_player(set, p);
        }
        for (n, v) in dev {
            merge_player(set, PlayerControls { player: n, device: v, ..PlayerControls::default() });
        }
    }
    if let Some((name, b)) = read(&beside.config, MAX_CONFIG)
        && let Some(cs) = read_config(b)
    {
        found.config = true;
        found.sources.push(name);
        let set = ensure_controls(&mut d);
        *set = cs.over(set);
    }
    if !found.any() {
        return Ok((None, found));
    }
    if let Some(m) = d.game.as_mut().and_then(|g| g.details.as_mut())
        && m.title.is_empty()
    {
        m.title = game_title(base);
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

fn add_picture(d: &mut Doc, role: &str, b: &[u8]) -> bool {
    if b.len() > MAX_IMAGE || wittyplay_file::image_type(b).is_empty() {
        return false;
    }
    if role == "screenshot" {
        d.add_screenshot(b).is_ok()
    } else if d.game.as_ref().is_some_and(|g| g.artwork.get(role).is_some_and(|p| !p.is_empty())) {
        d.add_image(role, b).is_ok() // another region's box, a second fan art...
    } else {
        d.set_image(role, b).is_ok()
    }
}

/// The name of a file in the same folder that a path in a gamelist.xml means, if that's what it is.
pub(crate) fn beside_name(rel: &str) -> Option<String> {
    let rel = rel.trim().replace('\\', "/");
    let name = rel.strip_prefix("./").unwrap_or(&rel);
    (!name.is_empty() && name != ".." && !name.contains(['/', ':', '\0'])).then(|| name.to_string())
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
