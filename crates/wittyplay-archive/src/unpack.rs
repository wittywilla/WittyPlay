// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writing the wanted files of an archive into a folder it can't climb out of.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use serde::{Deserialize, Serialize};

use crate::error::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, Error, Result};
use crate::formats::{self, from_sevenz, from_zip, regular_7z, regular_zip};
use crate::list::{MAX_UNPACKED, guarded};
use crate::names::{
    FORMAT_7Z, FORMAT_BZ2, FORMAT_GZ, FORMAT_RAR, FORMAT_TAR, FORMAT_XZ, FORMAT_ZIP, FORMAT_ZST, TAR_PREFIX, clean_name, sniff,
};
use crate::plan::Want;

/// One file that arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    /// Its name in the folder.
    #[serde(rename = "o")]
    pub out: String,
    /// Its size in bytes.
    #[serde(rename = "s")]
    pub size: i64,
}

/// What the writers of one unpack share: the room left, the progress callback and the first error a
/// writer gave, since a decoder may wrap it into something else on its way back.
pub(crate) struct Shared {
    pub(crate) limit: i64,
    pub(crate) used: AtomicI64,
    progress: Option<Box<dyn Fn(i64) + Send + Sync>>,
    last: Mutex<Instant>,
    pub(crate) captured: Mutex<Option<Error>>,
}

impl Shared {
    fn tick(&self, used: i64) {
        if let Some(p) = &self.progress {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            if last.elapsed() > Duration::from_millis(200) {
                *last = Instant::now();
                p(used);
            }
        }
    }

    pub(crate) fn capture(&self, e: Error) -> Error {
        let mut c = self.captured.lock().unwrap_or_else(|x| x.into_inner());
        if c.is_none() {
            *c = Some(e.clone());
        }
        e
    }

    /// The error a writer gave, if one did.
    pub(crate) fn taken(&self) -> Option<Error> {
        self.captured.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// One file being written: counts what's written against the entry's own limit and the whole's,
/// and checks a checksum if there is one.
pub(crate) struct EntryFile {
    file: cap_std::fs::File,
    hasher: Option<crc32fast::Hasher>,
    n: i64,
    limit: i64,
    shared: Arc<Shared>,
}

impl Write for EntryFile {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.n + b.len() as i64 > self.limit {
            return Err(self.shared.capture(Error::Archive(ERR_TOO_BIG)).into());
        }
        self.file.write_all(b)?;
        if let Some(h) = &mut self.hasher {
            h.update(b);
        }
        self.n += b.len() as i64;
        let used = self.shared.used.fetch_add(b.len() as i64, Ordering::Relaxed) + b.len() as i64;
        self.shared.tick(used);
        Ok(b.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Writes wanted files into a folder it can't climb out of. A capability handle on the folder
/// refuses any path that leaves it, whatever the name checks missed.
pub(crate) struct Unpacker {
    root: Dir,
    pub(crate) want: HashMap<String, String>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) written: Vec<Written>,
}

impl Unpacker {
    pub(crate) fn new(dst: &Path, want: &[Want], limit: i64, progress: Option<Box<dyn Fn(i64) + Send + Sync>>) -> Result<Self> {
        let root = Dir::open_ambient_dir(dst, ambient_authority())?;
        let mut m = HashMap::new();
        for w in want {
            m.insert(w.name.clone(), w.out.clone());
        }
        let shared = Arc::new(Shared {
            limit: limit.min(MAX_UNPACKED),
            used: AtomicI64::new(0),
            progress,
            last: Mutex::new(Instant::now()),
            captured: Mutex::new(None),
        });
        Ok(Unpacker { root, want: m, shared, written: Vec::new() })
    }

    /// Says whether a file in the archive is one to unpack: its checked name, and where it goes.
    pub(crate) fn wanted(&self, raw: &str) -> Result<(String, Option<String>)> {
        let name = clean_name(raw)?;
        let out = self.want.get(&name).cloned();
        Ok((name, out))
    }

    pub(crate) fn used(&self) -> i64 {
        self.shared.used.load(Ordering::Relaxed)
    }

    pub(crate) fn limit(&self) -> i64 {
        self.shared.limit
    }

    /// Starts writing one file. `size`, when known, is what the headers promised: more than that
    /// is a bomb and less is damage.
    pub(crate) fn begin(&self, out: &str, size: i64, want_crc: u32) -> Result<EntryFile> {
        let native = out.replace('/', std::path::MAIN_SEPARATOR_STR);
        if let Some((d, _)) = out.rsplit_once('/')
            && !d.is_empty()
        {
            self.root.create_dir_all(d.replace('/', std::path::MAIN_SEPARATOR_STR))?;
        }
        let mut o = OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            o.mode(0o644);
        }
        let file = self.root.open_with(native, &o)?;
        let mut limit = self.shared.limit - self.used();
        if size >= 0 && size < limit {
            limit = size;
        }
        Ok(EntryFile { file, hasher: (want_crc != 0).then(crc32fast::Hasher::new), n: 0, limit, shared: self.shared.clone() })
    }

    /// Checks one finished file, makes it durable and records it.
    pub(crate) fn end(&mut self, name: &str, out: &str, w: EntryFile, size: i64, want_crc: u32) -> Result<()> {
        let EntryFile { file, hasher, n, .. } = w;
        if size >= 0 && n != size {
            return Err(Error::Archive(ERR_DAMAGED));
        }
        if let Some(h) = hasher
            && h.finalize() != want_crc
        {
            return Err(Error::Archive(ERR_DAMAGED));
        }
        // What a crash can leave behind is never promoted to the cache, but what was promoted has
        // to really be on disk.
        file.sync_all()?;
        drop(file);
        self.written.push(Written { out: out.to_string(), size: n });
        self.want.remove(name);
        Ok(())
    }

    /// Writes one file from a reader. `size`, when known, is what the headers promised; `want_crc`
    /// is the checksum, if there is one.
    pub(crate) fn copy_entry(&mut self, name: &str, out: &str, r: &mut dyn Read, size: i64, want_crc: u32) -> Result<()> {
        let mut f = self.begin(out, size, want_crc)?;
        // One byte past the limit is what shows a file is larger than it said.
        let room = f.limit.max(0) as u64 + 1;
        copy_limited(&mut f, &mut r.take(room), &self.shared)?;
        if f.n > f.limit {
            return Err(Error::Archive(ERR_TOO_BIG));
        }
        self.end(name, out, f, size, want_crc)
    }

    /// Reads and drops what's in a reader, counting it against the limit.
    pub(crate) fn discard(&mut self, r: &mut dyn Read) -> Result<()> {
        let room = (self.limit() - self.used()).max(0) as u64 + 1;
        let mut sink = Counting { shared: self.shared.clone() };
        copy_limited(&mut sink, &mut r.take(room), &self.shared)?;
        if self.used() > self.limit() {
            return Err(Error::Archive(ERR_TOO_BIG));
        }
        Ok(())
    }
}

/// A writer that keeps nothing but the count.
struct Counting {
    shared: Arc<Shared>,
}

impl Write for Counting {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let used = self.shared.used.fetch_add(b.len() as i64, Ordering::Relaxed) + b.len() as i64;
        self.shared.tick(used);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Copies up to what the reader gives, through a megabyte buffer.
fn copy_limited(w: &mut dyn Write, r: &mut dyn Read, shared: &Shared) -> Result<i64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0i64;
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                // The error a writer gave comes first: a decoder may have wrapped it.
                return Err(shared.taken().unwrap_or_else(|| Error::from(e)));
            }
        };
        if let Err(e) = w.write_all(&buf[..n]) {
            return Err(shared.taken().unwrap_or_else(|| Error::from(e)));
        }
        total += n as i64;
    }
}

/// The worker's job: every wanted file, into `dst`.
pub(crate) fn unpack_file(
    p: &Path,
    dst: &Path,
    want: &[Want],
    limit: i64,
    progress: Option<Box<dyn Fn(i64) + Send + Sync>>,
) -> Result<Vec<Written>> {
    guarded(|| {
        let mut u = Unpacker::new(dst, want, limit, progress)?;
        let format = sniff(p)?;
        match format.as_str() {
            FORMAT_7Z => unpack_7z(p, &mut u)?,
            FORMAT_ZIP => unpack_zip(p, &mut u)?,
            FORMAT_RAR => crate::rar::unpack(p, &mut u)?,
            FORMAT_TAR => unpack_tar(p, "", &mut u)?,
            FORMAT_GZ | FORMAT_BZ2 | FORMAT_XZ | FORMAT_ZST => unpack_single(p, &format, &mut u)?,
            other => match other.strip_prefix(TAR_PREFIX) {
                Some(how) => unpack_tar(p, how, &mut u)?,
                None => return Err(Error::Archive(ERR_DAMAGED)),
            },
        }
        if !u.want.is_empty() {
            return Err(Error::Archive(ERR_DAMAGED));
        }
        Ok(std::mem::take(&mut u.written))
    })
}

fn unpack_7z(p: &Path, u: &mut Unpacker) -> Result<()> {
    let (archive, mut source) = formats::open_7z(p)?;
    let password = sevenz_rust2::Password::empty();
    // Files in one solid block can only be reached by decoding what's before them, and the reader
    // can only carry on from where the last file ended. So in a block that still has something
    // wanted, read everything in order up to the last of it.
    let mut left_in_block: HashMap<usize, usize> = HashMap::new();
    for (i, f) in archive.files.iter().enumerate() {
        if !regular_7z(f) {
            continue;
        }
        let (_, out) = u.wanted(&f.name)?;
        if out.is_some()
            && let Some(b) = archive.stream_map.file_block_index[i]
        {
            *left_in_block.entry(b).or_default() += 1;
        }
    }
    // Wanted files with no data of their own (empty files).
    for (i, f) in archive.files.iter().enumerate() {
        if len_zero(u) {
            break;
        }
        if !regular_7z(f) || archive.stream_map.file_block_index[i].is_some() {
            continue;
        }
        let (n, out) = u.wanted(&f.name)?;
        if let Some(out) = out {
            let crc = if f.has_crc { f.crc as u32 } else { 0 };
            u.copy_entry(&n, &out, &mut io::empty(), f.size as i64, crc)?;
        }
    }
    let mut blocks: Vec<usize> = left_in_block.keys().copied().collect();
    blocks.sort_unstable();
    for b in blocks {
        if len_zero(u) {
            break;
        }
        let mut remaining = left_in_block[&b];
        let decoder = sevenz_rust2::BlockDecoder::new(1, b, &archive, &password, &mut source);
        let mut each = |f: &sevenz_rust2::ArchiveEntry, r: &mut dyn Read| -> std::result::Result<bool, sevenz_rust2::Error> {
            if remaining == 0 {
                return Ok(false);
            }
            if !regular_7z(f) {
                // A folder or link in the middle of a block holds no data of its own to skip.
                return Ok(true);
            }
            // A file ends where the archive says, and its checksum says whether that is all of it. Some programs don't
            // close a Brotli stream, so asking for more would be an error after the last good byte.
            let r: &mut dyn Read = &mut r.take(f.size);
            let step = (|| -> Result<()> {
                let (n, out) = u.wanted(&f.name)?;
                match out {
                    Some(out) => {
                        let crc = if f.has_crc { f.crc as u32 } else { 0 };
                        u.copy_entry(&n, &out, r, f.size as i64, crc)?;
                        remaining -= 1;
                    }
                    None => u.discard(r)?,
                }
                Ok(())
            })();
            match step {
                Ok(()) => Ok(remaining > 0),
                Err(e) => {
                    u.shared.capture(e.clone());
                    Err(sevenz_rust2::Error::Io(io::Error::other(e), "".into()))
                }
            }
        };
        let res = decoder.for_each_entries(&mut each);
        if let Some(e) = u.shared.taken() {
            return Err(e);
        }
        res.map_err(from_sevenz)?;
    }
    Ok(())
}

fn len_zero(u: &Unpacker) -> bool {
    u.want.is_empty()
}

fn unpack_zip(p: &Path, u: &mut Unpacker) -> Result<()> {
    let mut z = formats::open_zip(p)?;
    for i in 0..z.len() {
        if u.want.is_empty() {
            break;
        }
        let (n, out, size, method_zstd, encrypted);
        {
            let f = z.by_index_raw(i).map_err(from_zip)?;
            let name = String::from_utf8_lossy(f.name_raw()).into_owned();
            if !regular_zip(&name, f.unix_mode()) {
                continue;
            }
            let (nn, oo) = u.wanted(&name)?;
            let Some(oo) = oo else { continue };
            n = nn;
            out = oo;
            size = f.size() as i64;
            encrypted = f.encrypted();
            method_zstd = f.compression() == zip::CompressionMethod::ZSTD;
        }
        if encrypted {
            return Err(Error::Archive(ERR_ENCRYPTED));
        }
        if method_zstd {
            let raw = z.by_index_raw(i).map_err(from_zip)?;
            let crc = raw.crc32();
            let mut d = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(raw, formats::MAX_DICTIONARY)
                .map_err(|_| Error::Archive(ERR_DAMAGED))?;
            u.copy_entry(&n, &out, &mut d, size, crc)?;
        } else {
            let mut rc = z.by_index(i).map_err(from_zip)?;
            u.copy_entry(&n, &out, &mut rc, size, 0)?;
        }
    }
    Ok(())
}

fn unpack_tar(p: &Path, how: &str, u: &mut Unpacker) -> Result<()> {
    let f = File::open(p)?;
    let src: Box<dyn Read> = if how.is_empty() { Box::new(io::BufReader::new(f)) } else { formats::decompress(how, f)? };
    let mut ar = tar::Archive::new(src);
    for e in ar.entries().map_err(Error::from)? {
        if u.want.is_empty() {
            break;
        }
        let mut e = e?;
        if !crate::list::is_tar_file(e.header().entry_type()) {
            continue;
        }
        let name = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        let (n, out) = u.wanted(&name)?;
        let Some(out) = out else { continue };
        let size = e.size() as i64;
        u.copy_entry(&n, &out, &mut e, size, 0)?;
    }
    Ok(())
}

fn unpack_single(p: &Path, how: &str, u: &mut Unpacker) -> Result<()> {
    let in_header = if how == FORMAT_GZ { formats::gz_header_name(&mut File::open(p)?)? } else { String::new() };
    let mut src = formats::decompress(how, File::open(p)?)?;
    let (n, out) = u.wanted(&crate::list::gz_name(p, &in_header))?;
    let Some(out) = out else { return Err(Error::Archive(ERR_DAMAGED)) };
    u.copy_entry(&n, &out, &mut src, -1, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_cant_leave_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let zp = dir.path().join("a.zip");
        crate::testutil::write_zip(&zp, &[crate::testutil::ZipFile::new("game.sfc", b"rom")]);
        let want = [Want { name: "game.sfc".into(), out: "../outside.sfc".into() }];
        assert!(unpack_file(&zp, &dst, &want, 1 << 20, None).is_err(), "wrote outside the folder");
        assert!(!dir.path().join("outside.sfc").exists(), "wrote outside the folder");
    }
}
