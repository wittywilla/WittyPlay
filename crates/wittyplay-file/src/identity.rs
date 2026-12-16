//! A game's file says which dump it was made for. Before it is used for a game, what it says is
//! compared with the game's file: one made for another dump, another region or another revision
//! is flagged and not applied, rather than putting wrong details, cheats or core options on a
//! game. A file's name alone never decides it, since people rename their games.

use crate::check::Error;
use crate::model::Identity;
use md5::{Digest as _, Md5};
use sha1::Sha1;
use std::io::Read;
use std::path::Path;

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
    /// The word the Go wrote: "same", "other" or "unknown".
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

/// The largest file `hash` works checksums out for: cartridges and small discs. A bigger file is
/// compared by its size, and by the CRC32 a scan already has.
pub const MAX_HASHED: i64 = 256 << 20;

/// Works out a file's size and the checksums wanted ("crc32", "md5", "sha1"), reading it once. A
/// file over `MAX_HASHED` gets its size only.
pub fn hash(path: &Path, want: &[&str]) -> Result<Facts, Error> {
    let f = std::fs::File::open(path)?;
    let md = f.metadata()?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !md.is_file() {
        return Err(Error::Io(format!("{name} is not a file")));
    }
    let mut out = Facts { name, size: md.len() as i64, ..Facts::default() };
    if out.size > MAX_HASHED || want.is_empty() {
        return Ok(out);
    }
    let mut crc = want.contains(&"crc32").then(crc32fast::Hasher::new);
    let mut md5 = want.contains(&"md5").then(Md5::new);
    let mut sha1 = want.contains(&"sha1").then(Sha1::new);
    let mut r = f.take(MAX_HASHED as u64);
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(h) = &mut crc {
            h.update(&buf[..n]);
        }
        if let Some(h) = &mut md5 {
            h.update(&buf[..n]);
        }
        if let Some(h) = &mut sha1 {
            h.update(&buf[..n]);
        }
    }
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    if let Some(h) = crc {
        out.crc32 = format!("{:08x}", h.finalize());
    }
    if let Some(h) = md5 {
        out.md5 = hex(&h.finalize());
    }
    if let Some(h) = sha1 {
        out.sha1 = hex(&h.finalize());
    }
    Ok(out)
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

/// An identity for a game's file, to write into a new .wittyplay: its name, size, and every
/// checksum when it is small enough to work them out.
pub fn identity_of(path: &Path) -> Result<Identity, Error> {
    let f = hash(path, &["crc32", "md5", "sha1"])?;
    Ok(Identity { file_name: f.name, size: f.size, crc32: f.crc32, md5: f.md5, sha1: f.sha1, ..Identity::default() })
}
