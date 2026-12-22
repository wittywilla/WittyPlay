//! A game's file says which dump it was made for. Before it is used for a game, what it says is
//! compared with the game's file: one made for another dump, another region or another revision
//! is flagged and not applied, rather than putting wrong details, cheats or core options on a
//! game. A file's name alone never decides it, since people rename their games.

use crate::model::Identity;
use md5::{Digest as _, Md5};
use sha1::Sha1;

/// What comparing a file's identity with a game's file found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// A checksum agrees, and nothing differs.
    Same,
    /// The size or a checksum differs. The file is for another dump: flag it, don't apply it.
    Other,
    /// Nothing could be compared. The file is applied.
    Unknown,
}

impl Verdict {
    /// The word a .wittyplay's reader is given: "same", "other" or "unknown".
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Same => "same",
            Verdict::Other => "other",
            Verdict::Unknown => "unknown",
        }
    }
}

/// What is known of a game's file. Empty checksums weren't worked out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The file's name.
    pub name: String,
    /// Its size.
    pub size: i64,
    /// CRC32, 8 hex digits.
    pub crc32: String,
    /// MD5, 32 hex digits.
    pub md5: String,
    /// SHA-1, 40 hex digits.
    pub sha1: String,
    /// Other CRC32s the game is also known by (its file inside a ZIP, a header left out).
    pub more_crc32: Vec<String>,
}

/// Compares an identity with a game's file.
pub fn compare(id: Option<&Identity>, f: &Facts) -> Verdict {
    let Some(id) = id else { return Verdict::Unknown };
    if id.size > 0 && f.size > 0 && id.size != f.size && !any_crc(&id.crc32, &f.more_crc32) {
        return Verdict::Other;
    }
    let mut agreed = false;
    let none: &[String] = &[];
    for (want, got, more) in [(&id.crc32, &f.crc32, &f.more_crc32[..]), (&id.md5, &f.md5, none), (&id.sha1, &f.sha1, none)] {
        if want.is_empty() || (got.is_empty() && more.is_empty()) {
            continue;
        }
        if want.eq_ignore_ascii_case(got) || any_crc(want, more) {
            agreed = true;
            continue;
        }
        return Verdict::Other;
    }
    if agreed { Verdict::Same } else { Verdict::Unknown }
}

fn any_crc(want: &str, more: &[String]) -> bool {
    more.iter().any(|m| !want.is_empty() && want.eq_ignore_ascii_case(m))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Works out the checksums of a file it's given a piece at a time.
pub struct Sums {
    size: i64,
    crc32: Option<crc32fast::Hasher>,
    md5: Option<Md5>,
    sha1: Option<Sha1>,
}

impl Sums {
    /// For the checksums wanted: "crc32", "md5", "sha1".
    pub fn new(want: &[&str]) -> Sums {
        Sums {
            size: 0,
            crc32: want.contains(&"crc32").then(crc32fast::Hasher::new),
            md5: want.contains(&"md5").then(Md5::new),
            sha1: want.contains(&"sha1").then(Sha1::new),
        }
    }

    /// The next bytes of the file.
    pub fn update(&mut self, b: &[u8]) {
        self.size += b.len() as i64;
        if let Some(h) = &mut self.crc32 {
            h.update(b);
        }
        if let Some(h) = &mut self.md5 {
            h.update(b);
        }
        if let Some(h) = &mut self.sha1 {
            h.update(b);
        }
    }

    /// What the whole file came to.
    pub fn finish(self, name: &str) -> Facts {
        Facts {
            name: name.into(),
            size: self.size,
            crc32: self.crc32.map(|h| format!("{:08x}", h.finalize())).unwrap_or_default(),
            md5: self.md5.map(|h| hex(&h.finalize())).unwrap_or_default(),
            sha1: self.sha1.map(|h| hex(&h.finalize())).unwrap_or_default(),
            more_crc32: Vec::new(),
        }
    }
}

impl Identity {
    /// Lists the checksums an identity gives, for `hash`.
    pub fn wanted(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.crc32.is_empty() {
            out.push("crc32");
        }
        if !self.md5.is_empty() {
            out.push("md5");
        }
        if !self.sha1.is_empty() {
            out.push("sha1");
        }
        out
    }
}
