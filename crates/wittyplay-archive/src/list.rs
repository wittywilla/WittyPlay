// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reading an archive's headers: which files it holds, with the rules that keep a hostile one
//! small.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::error::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNSAFE, Error, Result};
use crate::formats::{self, from_zip, regular_7z, regular_zip};
use crate::names::{
    FORMAT_7Z, FORMAT_BZ2, FORMAT_GZ, FORMAT_RAR, FORMAT_TAR, FORMAT_XZ, FORMAT_ZIP, FORMAT_ZST, TAR_PREFIX, clean_name, clutter, path_ext,
    sniff,
};

/// Far above any game: a disc with every track is under a hundred files.
pub const MAX_ENTRIES: usize = 10000;
/// Above several dual-layer discs; the cache's own limit is usually lower.
pub const MAX_UNPACKED: i64 = 32 << 30;
/// Applies above [`RATIO_FLOOR`]. Blank space in a disc image compresses well, but not this well.
/// A small file may be mostly padding.
pub const MAX_RATIO: i64 = 2000;
/// The size below which the ratio isn't looked at.
pub const RATIO_FLOOR: i64 = 1 << 30;

/// One regular file in an archive. `size` is -1 when the archive doesn't say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its name, checked, with forward slashes.
    #[serde(rename = "n")]
    pub name: String,
    /// Its size, or -1.
    #[serde(rename = "s")]
    pub size: i64,
    /// The file's CRC-32 as the archive records it, or 0 if it doesn't. Game databases are keyed
    /// on these, so a game can be recognised without unpacking it.
    #[serde(rename = "c", default, skip_serializing_if = "is_zero")]
    pub crc: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// What an archive holds, read from its headers. `partial`: a .tar.gz has no index, so a scan
/// looks only so far into one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    /// The files, in archive order.
    #[serde(rename = "e", default)]
    pub entries: Vec<Entry>,
    /// Only part of the archive was looked at.
    #[serde(rename = "p", default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl Listing {
    /// The lower-case extensions in a listing, once each, in archive order.
    pub fn exts(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.entries {
            let x = path_ext(&e.name).to_lowercase();
            if !x.is_empty() && !out.contains(&x) {
                out.push(x);
            }
        }
        out
    }

    /// Applies the rules again on this side of the pipe.
    pub(crate) fn check(&self) -> Result<()> {
        if self.entries.len() > MAX_ENTRIES {
            return Err(Error::Archive(ERR_TOO_MANY));
        }
        for e in &self.entries {
            match clean_name(&e.name) {
                Ok(n) if n == e.name => {}
                _ => return Err(Error::Archive(ERR_UNSAFE)),
            }
        }
        Ok(())
    }
}

/// Collects entries and keeps the rules in one place.
#[derive(Default)]
pub(crate) struct Collector {
    pub(crate) out: Listing,
    seen: HashSet<String>,
    pub(crate) total: i64,
}

impl Collector {
    pub(crate) fn add(&mut self, raw: &str, size: i64) -> Result<()> {
        self.add_crc(raw, size, 0)
    }

    pub(crate) fn add_crc(&mut self, raw: &str, size: i64, crc: u32) -> Result<()> {
        let n = clean_name(raw)?;
        if clutter(&n) {
            return Ok(());
        }
        // The same name twice, or differing only in case: the first stands.
        if !self.seen.insert(n.to_lowercase()) {
            return Ok(());
        }
        if self.out.entries.len() >= MAX_ENTRIES {
            return Err(Error::Archive(ERR_TOO_MANY));
        }
        if size > MAX_UNPACKED {
            return Err(Error::Archive(ERR_TOO_BIG));
        }
        if size > 0 {
            self.total += size;
        }
        if self.total > MAX_UNPACKED {
            return Err(Error::Archive(ERR_TOO_BIG));
        }
        self.out.entries.push(Entry { name: n, size, crc });
        Ok(())
    }

    pub(crate) fn done(self, p: &Path) -> Result<Listing> {
        if let Ok(st) = std::fs::metadata(p)
            && self.total > RATIO_FLOOR
            && self.total / (st.len() as i64).max(1) > MAX_RATIO
        {
            return Err(Error::Archive(ERR_TOO_BIG));
        }
        Ok(self.out)
    }
}

/// Runs `f`, and a panic in it is damage rather than the end of the process.
pub(crate) fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(Err(Error::Archive(ERR_DAMAGED)))
}

/// Reads an archive's headers. `budget`, above zero, is how many bytes of a compressed tar to read
/// through before giving a partial answer.
pub(crate) fn list_file(p: &Path, budget: i64) -> Result<Listing> {
    guarded(|| {
        let format = sniff(p)?;
        let mut l = Collector::default();
        match format.as_str() {
            FORMAT_7Z => list_7z(p, &mut l)?,
            FORMAT_ZIP => list_zip(p, &mut l)?,
            FORMAT_RAR => list_rar(p, &mut l)?,
            FORMAT_TAR => list_tar(p, "", budget, &mut l)?,
            FORMAT_GZ | FORMAT_BZ2 | FORMAT_XZ | FORMAT_ZST => list_single(p, &format, &mut l)?,
            other => match other.strip_prefix(TAR_PREFIX) {
                Some(how) => list_tar(p, how, budget, &mut l)?,
                None => return Err(Error::Archive(ERR_DAMAGED)),
            },
        }
        l.done(p)
    })
}

fn list_7z(p: &Path, l: &mut Collector) -> Result<()> {
    let (archive, _source) = formats::open_7z(p)?;
    for f in &archive.files {
        if !regular_7z(f) {
            continue;
        }
        let crc = if f.has_crc { f.crc as u32 } else { 0 };
        l.add_crc(&f.name, f.size as i64, crc)?;
    }
    Ok(())
}

fn list_zip(p: &Path, l: &mut Collector) -> Result<()> {
    let mut z = formats::open_zip(p)?;
    for i in 0..z.len() {
        let f = z.by_index_raw(i).map_err(from_zip)?;
        let name = String::from_utf8_lossy(f.name_raw()).into_owned();
        if !regular_zip(&name, f.unix_mode()) {
            continue;
        }
        if f.encrypted() {
            return Err(Error::Archive(ERR_ENCRYPTED));
        }
        l.add_crc(&name, f.size() as i64, f.crc32())?;
    }
    Ok(())
}

fn list_rar(p: &Path, l: &mut Collector) -> Result<()> {
    crate::rar::list(p, l)
}

/// Tells how far a stream has been read, in decompressed bytes.
struct CountingReader<R> {
    r: R,
    n: Rc<Cell<i64>>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.r.read(b)?;
        self.n.set(self.n.get() + n as i64);
        Ok(n)
    }
}

/// Whether a tar entry is a regular file.
pub(crate) fn is_tar_file(t: tar::EntryType) -> bool {
    matches!(t, tar::EntryType::Regular)
}

fn list_tar(p: &Path, how: &str, budget: i64, l: &mut Collector) -> Result<()> {
    let f = File::open(p)?;
    if how.is_empty() {
        // A plain tar seeks from header to header without reading what's between.
        let mut ar = tar::Archive::new(BufReader::new(f));
        return walk_tar(ar.entries_with_seek().map_err(Error::from)?, l, None, 0);
    }
    let src = formats::decompress(how, f)?;
    let n = Rc::new(Cell::new(0));
    let mut ar = tar::Archive::new(CountingReader { r: src, n: n.clone() });
    walk_tar(ar.entries().map_err(Error::from)?, l, Some(&n), budget)
}

fn walk_tar<'a, R: Read + 'a>(
    entries: impl Iterator<Item = io::Result<tar::Entry<'a, R>>>,
    l: &mut Collector,
    c: Option<&Rc<Cell<i64>>>,
    budget: i64,
) -> Result<()> {
    for e in entries {
        let e = e?;
        let size = e.size() as i64;
        if is_tar_file(e.header().entry_type()) {
            l.add(&String::from_utf8_lossy(&e.path_bytes()), size)?;
        }
        // Headers sit between the files in a compressed tar, so finding the next means reading
        // through this one. A scan stops once that's more than a glance.
        if let Some(c) = c
            && budget > 0
            && c.get() + size > budget
        {
            l.out.partial = true;
            return Ok(());
        }
    }
    Ok(())
}

/// A compressed file holds one file. Its name is this file's name without the last extension, or
/// else the name in a gzip's header. Only a gzip says how big it is: in its trailer, modulo 4 GB,
/// so that's a hint.
fn list_single(p: &Path, how: &str, l: &mut Collector) -> Result<()> {
    let mut f = File::open(p)?;
    let mut in_header = String::new();
    let (mut size, mut crc) = (-1i64, 0u32);
    if how == FORMAT_GZ {
        in_header = formats::gz_header_name(&mut f)?;
        let len = f.metadata()?.len();
        if len >= 8 {
            use std::io::{Seek, SeekFrom};
            let mut tail = [0u8; 8];
            if f.seek(SeekFrom::Start(len - 8)).is_ok() && f.read_exact(&mut tail).is_ok() {
                crc = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
                size = i64::from(u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]));
            }
        }
    } else {
        // Reading the start is enough to find out if it's what it claims to be.
        let mut src = formats::decompress(how, f)?;
        let mut one = [0u8; 1];
        let _ = src.read(&mut one)?;
    }
    l.add_crc(&gz_name(p, &in_header), size, crc)
}

/// What a single compressed file is called inside: its own name without the last extension, with
/// the extension of the name in a gzip's header if it has none.
pub(crate) fn gz_name(p: &Path, in_header: &str) -> String {
    let base = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = crate::names::ext(&base);
    let stem = &base[..base.len() - ext.len()];
    let header_base = crate::names::slash_base(&in_header.replace('\\', "/")).to_string();
    let header_ext = crate::names::ext(&header_base);
    if crate::names::ext(stem).is_empty() && !header_ext.is_empty() {
        return format!("{stem}{header_ext}");
    }
    stem.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::write;

    #[test]
    fn far_more_out_than_in_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let small = write(&dir.path().join("small"), b"x");
        let l = Collector { total: RATIO_FLOOR + 1, ..Collector::default() };
        assert!(l.done(&small).unwrap_err().is(&ERR_TOO_BIG), "ratio");
        // A disc full of blank space is fine.
        let l = Collector { total: 700 << 20, ..Collector::default() };
        assert!(l.done(&small).is_ok(), "under the floor");
    }

    #[test]
    fn the_listing_is_checked_again_on_this_side() {
        let bad = Listing { entries: vec![Entry { name: "../evil".into(), size: 0, crc: 0 }], partial: false };
        assert!(bad.check().unwrap_err().is(&ERR_UNSAFE));
        let many = Listing { entries: vec![Entry { name: "a".into(), size: 0, crc: 0 }; MAX_ENTRIES + 1], partial: false };
        assert!(many.check().unwrap_err().is(&ERR_TOO_MANY));
    }

    /// The old fuzz test as fixed bytes: a header cut or bent in each place never panics, and only
    /// ever says "damaged" or similar.
    #[test]
    fn list_file_survives_mutations() {
        let seeds: Vec<&[u8]> = vec![
            b"PK\x03\x04",
            b"PK\x05\x06\x00\x00\x00\x00\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x00\x00",
            b"Rar!\x1a\x07\x00",
            b"Rar!\x1a\x07\x01\x00",
            b"7z\xbc\xaf\x27\x1c",
        ];
        let real: Vec<Vec<u8>> = ["cart.7z", "cart.rar"].iter().map(|n| std::fs::read(crate::testutil::fixture(n)).unwrap()).collect();
        let dir = tempfile::tempdir().unwrap();
        let mut inputs: Vec<Vec<u8>> = seeds.iter().map(|s| s.to_vec()).collect();
        for r in &real {
            for at in (0..r.len().min(120)).step_by(3) {
                let mut m = r.clone();
                m[at] ^= 0xff;
                inputs.push(m);
                inputs.push(r[..at].to_vec());
            }
        }
        for (i, b) in inputs.iter().enumerate() {
            for name in ["a.zip", "a.7z", "a.rar"] {
                let p = write(&dir.path().join(format!("{i}-{name}")), b);
                let _ = list_file(&p, 1 << 20);
            }
        }
    }
}
