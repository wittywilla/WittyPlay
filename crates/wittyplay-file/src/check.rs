//! Checking a document against the format's rules, and the errors that come of it.

use crate::archive::valid_member_name;
use crate::artwork::MAX_PICTURES_PER_ROLE;
use crate::model::{ARTWORK_ROLES, Details};
use crate::util::{is_aspect, is_console_id, is_date, is_hex, is_id, is_option_key, is_simple_name, one_of};
use crate::{Doc, MAX_CONSOLES, MAX_FILE, MAX_SIZE};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// One thing wrong with a file: where (a JSON path such as "game.details.year", or an archive
/// member) and what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Where, as a JSON path or an archive member name.
    #[serde(rename = "where")]
    pub where_: String,
    /// What is wrong.
    pub what: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.where_.is_empty() { f.write_str(&self.what) } else { write!(f, "{}: {}", self.where_, self.what) }
    }
}

/// Why a file was refused or could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file is over a size limit.
    TooBig,
    /// A single plain reason.
    Message(String),
    /// Everything wrong with a file that was refused (Go's `*Error`).
    Problems(Vec<Problem>),
    /// A file could not be read or written.
    Io(String),
}

impl Error {
    /// The problems, when this is a list of them.
    pub fn problems(&self) -> Option<&[Problem]> {
        match self {
            Error::Problems(p) => Some(p),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooBig => write!(f, "a .wittyplay file is at most {} KB, or {} MB as an archive", MAX_SIZE >> 10, MAX_FILE >> 20),
            Error::Message(s) | Error::Io(s) => f.write_str(s),
            Error::Problems(ps) => {
                if ps.len() == 1 {
                    return write!(f, "not a usable .wittyplay: {}", ps[0]);
                }
                write!(f, "not a usable .wittyplay ({} problems): ", ps.len())?;
                for (i, p) in ps.iter().enumerate() {
                    if i == 5 {
                        write!(f, "; and {} more", ps.len() - 5)?;
                        break;
                    }
                    if i > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{p}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub(crate) fn msg(s: impl Into<String>) -> Error {
    Error::Message(s.into())
}

/// A refusal with one problem.
pub(crate) fn refuse(where_: &str, what: impl Into<String>) -> Error {
    Error::Problems(vec![Problem { where_: where_.to_string(), what: what.into() }])
}

/// The most items in one list.
pub const MAX_LIST_ITEMS: usize = 50;
/// The longest short text, in characters.
pub const MAX_SHORT_TEXT: usize = 200;
/// The longest long text, in characters.
pub const MAX_LONG_TEXT: usize = 20000;
/// The most screenshots.
pub const MAX_SCREENSHOTS: usize = 50;
/// The most cheats.
pub const MAX_CHEAT_COUNT: usize = 500;
/// The longest cheat code.
pub const MAX_CHEAT_CODE: usize = 2048;
/// The most core options.
pub const MAX_CORE_OPTIONS: usize = 300;

/// Collects problems.
pub(crate) struct Checker {
    pub problems: Vec<Problem>,
    /// The file follows a later version of the format, so a value this version doesn't know (a new
    /// artwork role, button, hotkey action...) may be one the later version added. It's kept, not
    /// refused.
    pub newer: bool,
}

impl Checker {
    pub fn bad(&mut self, where_: &str, what: impl Into<String>) {
        if self.problems.len() < 100 {
            self.problems.push(Problem { where_: where_.to_string(), what: what.into() });
        }
    }

    pub fn text(&mut self, where_: &str, s: &str, max: usize) {
        if s.chars().count() > max {
            self.bad(where_, format!("longer than {max} characters"));
        }
        if s.chars().any(|r| (r < '\u{20}' && r != '\n' && r != '\t') || r == '\u{7f}') {
            self.bad(where_, "holds control characters");
        }
    }

    pub fn list(&mut self, where_: &str, l: &[String], max: usize) {
        if l.len() > MAX_LIST_ITEMS {
            self.bad(where_, format!("more than {MAX_LIST_ITEMS} entries"));
        }
        for (i, s) in l.iter().enumerate() {
            self.text(&format!("{where_}[{i}]"), s, max);
        }
    }

    pub fn one_of(&mut self, where_: &str, v: &str, allowed: &[&str]) {
        if !one_of(v, allowed) && !self.newer {
            self.bad(where_, format!("{v:?} is not one of {}", allowed.join(", ")));
        }
    }

    /// A reference to another member of the archive: a plain name of a member that is there, in
    /// the images folder. A URL or a path never is one.
    pub fn member(&mut self, where_: &str, name: &str, files: &BTreeMap<String, Vec<u8>>) {
        if name.is_empty() {
            self.bad(where_, "names no picture");
            return;
        }
        if name.contains(':') || name.starts_with('/') || name.contains('\\') || !valid_member_name(name) {
            self.bad(where_, "has to name a picture inside the .wittyplay, such as images/boxfront.png");
            return;
        }
        if !name.to_lowercase().starts_with("images/") {
            self.bad(where_, "has to be in the images folder of the .wittyplay");
            return;
        }
        if !files.contains_key(name) {
            self.bad(where_, format!("names {name}, which isn't in the .wittyplay"));
        }
    }

    pub fn details(&mut self, w: &str, m: &Details) {
        for (name, v) in [
            ("title", &m.title),
            ("sortTitle", &m.sort_title),
            ("originalTitle", &m.original_title),
            ("developer", &m.developer),
            ("publisher", &m.publisher),
            ("series", &m.series),
        ] {
            self.text(&format!("{w}.{name}"), v, MAX_SHORT_TEXT);
        }
        self.text(&format!("{w}.overview"), &m.overview, MAX_LONG_TEXT);
        if !m.console.is_empty() && !is_console_id(&m.console) {
            self.bad(&format!("{w}.console"), format!("{:?} is not a console id", m.console));
        }
        if let Some(y) = m.year
            && !(1950..=3000).contains(&y)
        {
            self.bad(&format!("{w}.year"), "has to be a year");
        }
        if !m.release_date.is_empty() && !is_date(&m.release_date) {
            self.bad(&format!("{w}.releaseDate"), "has to be a date such as 1994-11-21, 1994-11 or 1994");
        }
        self.list(&format!("{w}.genres"), &m.genres, 64);
        self.list(&format!("{w}.tags"), &m.tags, 64);
        self.list(&format!("{w}.regions"), &m.regions, 64);
        if let Some(p) = &m.players
            && (p.min < 0 || p.max < 0 || p.min > 64 || p.max > 64 || (p.max > 0 && p.min > p.max))
        {
            self.bad(&format!("{w}.players"), "min and max players are 0 to 64, min no more than max");
        }
        if let Some(r) = m.rating
            && (r.is_nan() || !(0.0..=10.0).contains(&r))
        {
            self.bad(&format!("{w}.rating"), "a score out of 10");
        }
        if m.age_ratings.len() > 20 {
            self.bad(&format!("{w}.ageRatings"), "more than 20 boards");
        }
        for (k, v) in &m.age_ratings {
            self.text(&format!("{w}.ageRatings.{k}"), k, 32);
            self.text(&format!("{w}.ageRatings.{k}"), v, 32);
        }
        if m.external_ids.len() > MAX_LIST_ITEMS {
            self.bad(&format!("{w}.externalIds"), format!("more than {MAX_LIST_ITEMS} ids"));
        }
        for (k, v) in &m.external_ids {
            if !is_id(k) {
                self.bad(&format!("{w}.externalIds"), format!("{k:?} isn't a plain name"));
            }
            self.text(&format!("{w}.externalIds.{k}"), v, 128);
        }
    }

    pub fn identity(&mut self, w: &str, name: &str, size: i64, crc: &str, md5: &str, sha1: &str) {
        if name.contains(['/', '\\']) || name == "." || name == ".." {
            self.bad(&format!("{w}.fileName"), "a file name, without a folder");
        }
        self.text(&format!("{w}.fileName"), name, 255);
        if size < 0 {
            self.bad(&format!("{w}.size"), "can't be negative");
        }
        for (n, v, len) in [("crc32", crc, 8), ("md5", md5, 32), ("sha1", sha1, 40)] {
            if !v.is_empty() && !is_hex(v, len) {
                self.bad(&format!("{w}.{n}"), format!("{len} hexadecimal digits"));
            }
        }
    }
}

fn good_cheat_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= MAX_CHEAT_CODE && code.chars().all(|r| r.is_ascii_alphanumeric() || " +-:;,.=?_".contains(r))
}

impl Doc {
    /// Checks the parts version 2 added: a game's own details, the controls, who made the file and
    /// its languages, and that each picture it names is in `files`.
    pub(crate) fn check_v2(&self, c: &mut Checker) {
        if let Some(ct) = &self.controls {
            c.controls(ct);
        }
        if let Some(g) = &self.game {
            if let Some(m) = &g.details {
                c.details("game.details", m);
            }
            if let Some(id) = &g.identity {
                c.identity("game.identity", &id.file_name, id.size, &id.crc32, &id.md5, &id.sha1);
                c.text("game.identity.serial", &id.serial, 64);
                if id.files.len() > 100 {
                    c.bad("game.identity.files", "more than 100 files");
                }
                for (i, f) in id.files.iter().enumerate() {
                    let w = format!("game.identity.files[{i}]");
                    if f.name.is_empty() {
                        c.bad(&format!("{w}.name"), "a file's name is needed");
                    }
                    c.identity(&w, &f.name, f.size, &f.crc32, &f.md5, &f.sha1);
                }
            }
            for (role, p) in g.artwork.iter() {
                c.one_of(&format!("game.artwork.{role}"), role, ARTWORK_ROLES);
                if p.is_empty() {
                    c.bad(&format!("game.artwork.{role}"), "names no picture");
                }
                if p.len() > MAX_PICTURES_PER_ROLE {
                    c.bad(&format!("game.artwork.{role}"), format!("has {} pictures; {MAX_PICTURES_PER_ROLE} at most", p.len()));
                }
                let mut seen = HashSet::new();
                for (i, name) in p.iter().enumerate() {
                    let mut at = format!("game.artwork.{role}");
                    if p.len() > 1 {
                        at.push_str(&format!("[{i}]"));
                    }
                    if !seen.insert(name.as_str()) {
                        c.bad(&at, format!("names {name:?} twice"));
                    }
                    c.member(&at, name, &self.files);
                }
            }
            if g.screenshots.len() > MAX_SCREENSHOTS {
                c.bad("game.screenshots", format!("more than {MAX_SCREENSHOTS} screenshots"));
            }
            for (i, s) in g.screenshots.iter().enumerate() {
                c.member(&format!("game.screenshots[{i}]"), s, &self.files);
            }
            if let Some(p) = &g.play {
                if !p.emulator.is_empty() && !is_simple_name(&p.emulator) {
                    c.bad("game.play.emulator", "an emulator's id: letters, digits, space and _ . + -");
                }
                if !p.core.is_empty() && !is_simple_name(&p.core) {
                    c.bad("game.play.core", "a core's id: letters, digits, space and _ . + -");
                }
                c.text("game.play.shader", &p.shader, MAX_SHORT_TEXT);
                if !p.aspect_ratio.is_empty() && !is_aspect(&p.aspect_ratio) {
                    c.bad("game.play.aspectRatio", "written as 4:3, 8:7, core, stretch or square");
                }
                if p.rotation % 90 != 0 || p.rotation < 0 || p.rotation > 270 {
                    c.bad("game.play.rotation", "0, 90, 180 or 270");
                }
                if !p.video_standard.is_empty() {
                    c.one_of("game.play.videoStandard", &p.video_standard, &["ntsc", "pal"]);
                }
                if p.disc < 0 || p.disc > 99 {
                    c.bad("game.play.disc", "a disc's number, from 1");
                }
                if p.core_options.len() > MAX_CORE_OPTIONS {
                    c.bad("game.play.coreOptions", format!("more than {MAX_CORE_OPTIONS} options"));
                }
                for (k, v) in &p.core_options {
                    if !is_option_key(k) {
                        c.bad("game.play.coreOptions", format!("{k:?} isn't a core option's name"));
                    }
                    c.text(&format!("game.play.coreOptions.{k}"), v, 256);
                }
            }
            if g.cheats.len() > MAX_CHEAT_COUNT {
                c.bad("game.cheats", format!("more than {MAX_CHEAT_COUNT} cheats"));
            }
            let mut ids = HashSet::new();
            for (i, ch) in g.cheats.iter().enumerate() {
                let w = format!("game.cheats[{i}]");
                if !ch.id.is_empty() {
                    if !is_id(&ch.id) {
                        c.bad(&format!("{w}.id"), "an id is up to 64 letters, digits and _ . : -");
                    } else if ids.contains(&ch.id) {
                        c.bad(&format!("{w}.id"), format!("the id {:?} is used twice", ch.id));
                    }
                    ids.insert(ch.id.clone());
                }
                c.text(&format!("{w}.label"), &ch.label, 120);
                if !good_cheat_code(&ch.code) {
                    c.bad(
                        &format!("{w}.code"),
                        format!("a cheat code is letters, digits and + - : ; , . = ? _ only, at most {MAX_CHEAT_CODE} characters"),
                    );
                }
            }
            if let Some(s) = &g.saves {
                if !s.kind.is_empty() {
                    c.one_of("game.saves.kind", &s.kind, &["battery", "memorycard", "password", "none"]);
                }
                if !s.memory_card.is_empty() {
                    c.one_of("game.saves.memoryCard", &s.memory_card, &["shared", "game"]);
                }
                if s.blocks < 0 || s.blocks > 1000 {
                    c.bad("game.saves.blocks", "between 0 and 1000");
                }
                c.text("game.saves.notes", &s.notes, MAX_LONG_TEXT);
            }
            c.text("game.notes", &g.notes, MAX_LONG_TEXT);
        }
        if let Some(a) = &self.authorship {
            c.text("authorship.author", &a.author, MAX_SHORT_TEXT);
            c.text("authorship.license", &a.license, 64);
            c.text("authorship.source", &a.source, 2000);
            for (w, v) in [("authorship.created", &a.created), ("authorship.updated", &a.updated)] {
                if !v.is_empty() && crate::rfc3339::parse(v).is_none() {
                    c.bad(w, "has to be a date and time such as 2026-11-18T20:15:00Z");
                }
            }
            if let Some(t) = &a.tool {
                c.text("authorship.tool.name", &t.name, MAX_SHORT_TEXT);
                c.text("authorship.tool.version", &t.version, 64);
            }
        }
        self.check_languages(c);
        if self.extensions.len() > 100 {
            c.bad("extensions", "more than 100 extensions");
        }
    }

    /// Checks a document against the format's rules.
    pub fn validate(&self) -> Result<(), Error> {
        if self.version < 1 {
            return Err(msg(r#""wittyplay" is the format's version, 1 or more"#));
        }
        if self.name.chars().count() > crate::MAX_NAME {
            return Err(msg(format!(r#""name" is at most {} characters"#, crate::MAX_NAME)));
        }
        if self.description.chars().count() > crate::MAX_TEXT || self.generator.chars().count() > crate::MAX_NAME {
            return Err(msg(r#""description" or "generator" is too long"#));
        }
        if let Some(d) = &self.default {
            d.check("default")?;
        }
        if self.consoles.len() > MAX_CONSOLES {
            return Err(msg(format!("at most {MAX_CONSOLES} consoles")));
        }
        for (id, l) in &self.consoles {
            if !is_console_id(id) {
                return Err(msg(format!("{id:?} is not a console id (lower-case letters, digits, - and _)")));
            }
            l.check(&format!("consoles.{id}"))?;
        }
        if self.games.len() > crate::MAX_GAMES {
            return Err(msg(format!("at most {} games", crate::MAX_GAMES)));
        }
        for (i, g) in self.games.iter().enumerate() {
            let w = format!("games[{i}]");
            g.match_.check(&w)?;
            g.look.check(&w)?;
        }
        let mut c = Checker { problems: Vec::new(), newer: self.newer() };
        self.check_v2(&mut c);
        if !c.problems.is_empty() {
            return Err(Error::Problems(c.problems));
        }
        Ok(())
    }
}
