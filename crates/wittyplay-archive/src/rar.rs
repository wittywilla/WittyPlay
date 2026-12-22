// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! RAR archives, read by the pure-Rust `rars` crate (Apache-2.0). It decodes RAR 1.5 to 7, solid
//! archives and split volumes, and it has no encryption, since this server doesn't open those.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rars::{ArchiveMemberMeta, ArchiveReadOptions, ArchiveReader, AttrSource, ExtractionDecision};

use crate::error::{ERR_DAMAGED, ERR_ENCRYPTED, Error, Result};
use crate::formats::{MAX_DICTIONARY, from_rar};
use crate::list::{Collector, MAX_UNPACKED};
use crate::unpack::{EntryFile, Unpacker};

const S_IFMT: u64 = 0o170000;
const S_IFLNK: u64 = 0o120000;

fn options() -> ArchiveReadOptions<'static> {
    ArchiveReadOptions::new().with_max_rar50_dictionary_bytes(MAX_DICTIONARY).with_solid_skip_budget(MAX_UNPACKED as u64)
}

fn name_of(m: &ArchiveMemberMeta) -> String {
    String::from_utf8_lossy(&m.name).into_owned()
}

/// A link of any kind: never made, never listed.
fn is_link(m: &ArchiveMemberMeta) -> bool {
    m.is_redirection || (m.attr_source() == AttrSource::Unix && m.file_attr & S_IFMT == S_IFLNK)
}

/// A name inside the archive that the next volume continues, or nothing.
fn unknown_size(m: &ArchiveMemberMeta) -> bool {
    m.unpacked_size >= 1 << 62
}

fn open(p: &Path) -> Result<rars::Archive> {
    ArchiveReader::read_path_with_options(p, ArchiveReadOptions::new()).map_err(from_rar)
}

/// The volumes after the first, opened one at a time as extraction reaches them.
struct Later {
    first: rars::Archive,
    path: PathBuf,
    next: usize,
}

impl Iterator for Later {
    type Item = rars::Result<rars::Archive>;

    fn next(&mut self) -> Option<Self::Item> {
        let at = self.first.volume_path(&self.path, self.next)?;
        self.next += 1;
        Some(ArchiveReader::read_path_with_options(at, ArchiveReadOptions::new()))
    }
}

/// Lists a RAR, following the volumes it continues into.
pub(crate) fn list(p: &Path, l: &mut Collector) -> Result<()> {
    let first = open(p)?;
    let mut archive = first.clone();
    let mut index = 0usize;
    loop {
        for member in archive.members() {
            let m = &member.meta;
            if m.is_split_before {
                continue; // the rest of a file the last volume began
            }
            if m.is_encrypted {
                return Err(Error::Archive(ERR_ENCRYPTED));
            }
            if m.is_directory || is_link(m) {
                continue;
            }
            let size = if unknown_size(m) { -1 } else { m.unpacked_size as i64 };
            // A file that goes on in the next volume has the checksum of this piece here.
            let crc = if m.is_split_after { 0 } else { member.crc32().unwrap_or(0) };
            l.add_crc(&name_of(m), size, crc)?;
        }
        if archive.has_next_volume() != Some(true) {
            return Ok(());
        }
        index += 1;
        let Some(at) = first.volume_path(p, index) else { return Err(Error::Archive(ERR_DAMAGED)) };
        archive = ArchiveReader::read_path_with_options(at, ArchiveReadOptions::new()).map_err(from_rar)?;
    }
}

/// The writer given to the decoder for a wanted file. The state is shared so it can be checked
/// once the decoder is done.
struct SharedFile(Arc<Mutex<Option<EntryFile>>>);

impl Write for SharedFile {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self.0.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            Some(f) => f.write(b),
            None => Err(io::Error::other("the file is closed")),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Pending {
    name: String,
    out: String,
    size: i64,
    file: Arc<Mutex<Option<EntryFile>>>,
}

/// Unpacks the wanted files of a RAR.
pub(crate) fn unpack(p: &Path, u: &mut Unpacker) -> Result<()> {
    let archive = open(p)?;
    let mut pending: Vec<Pending> = Vec::new();
    let done = Arc::new(AtomicBool::new(false));
    let result =
        if archive.is_volume() { unpack_volumes(p, &archive, u, &mut pending, &done) } else { unpack_single(&archive, u, &mut pending) };
    let shared = u.shared.clone();
    match result {
        Ok(()) => {}
        Err(e) if done.load(Ordering::Relaxed) && shared.taken().is_none() => {
            let _ = e; // stopped on purpose, once everything wanted had arrived
        }
        Err(e) => return Err(shared.taken().unwrap_or(e)),
    }
    for pd in pending {
        let f = pd.file.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(f) = f {
            u.end(&pd.name, &pd.out, f, pd.size, 0)?;
        }
    }
    Ok(())
}

fn begin(u: &Unpacker, pending: &mut Vec<Pending>, name: String, out: String, size: i64) -> Result<SharedFile> {
    let f = u.begin(&out, size, 0)?;
    let file = Arc::new(Mutex::new(Some(f)));
    pending.push(Pending { name, out, size, file: file.clone() });
    Ok(SharedFile(file))
}

fn unpack_single(archive: &rars::Archive, u: &mut Unpacker, pending: &mut Vec<Pending>) -> Result<()> {
    let mut opened = 0usize;
    let total = u.want.len();
    let u_ref = &*u;
    let mut failure: Option<Error> = None;
    let res = archive.extract_with_control(options(), |member| {
        let m = &member.meta;
        if opened == total {
            return Ok(ExtractionDecision::Stop);
        }
        let step = (|| -> Result<ExtractionDecision> {
            if m.is_encrypted {
                return Err(Error::Archive(ERR_ENCRYPTED));
            }
            if m.is_directory || is_link(m) {
                return Ok(ExtractionDecision::Skip);
            }
            let (n, out) = u_ref.wanted(&name_of(m))?;
            let Some(out) = out else { return Ok(ExtractionDecision::Skip) };
            // Several members of one name: the later ones are skipped, as one file arrives once.
            if pending.iter().any(|p| p.name == n) {
                return Ok(ExtractionDecision::Skip);
            }
            let size = if unknown_size(m) { -1 } else { m.unpacked_size as i64 };
            let w = begin(u_ref, pending, n, out, size)?;
            opened += 1;
            Ok(ExtractionDecision::Extract(Box::new(w)))
        })();
        step.map_err(|e| {
            failure = Some(e.clone());
            rars::Error::InvalidArgument("refused")
        })
    });
    if let Some(e) = failure {
        return Err(e);
    }
    res.map(|_| ()).map_err(from_rar)
}

fn unpack_volumes(p: &Path, archive: &rars::Archive, u: &mut Unpacker, pending: &mut Vec<Pending>, done: &Arc<AtomicBool>) -> Result<()> {
    let later = Later { first: archive.clone(), path: p.to_path_buf(), next: 1 };
    let mut opened = 0usize;
    let total = u.want.len();
    let u_ref = &*u;
    let mut failure: Option<Error> = None;
    let res = archive.extract_with_volumes(later, options(), |meta| {
        if opened == total {
            done.store(true, Ordering::Relaxed);
            return Err(rars::Error::InvalidArgument("everything wanted has arrived"));
        }
        let step = (|| -> Result<Box<dyn Write>> {
            if meta.is_directory {
                return Ok(Box::new(io::sink()));
            }
            let (n, out) = u_ref.wanted(&meta.name_lossy())?;
            let Some(out) = out else { return Ok(Box::new(io::sink())) };
            if pending.iter().any(|p| p.name == n) {
                return Ok(Box::new(io::sink()));
            }
            // The size isn't in what the writer is given; the decoder checks it against the headers.
            let w = begin(u_ref, pending, n, out, -1)?;
            opened += 1;
            Ok(Box::new(w))
        })();
        step.map_err(|e| {
            failure = Some(e.clone());
            rars::Error::InvalidArgument("refused")
        })
    });
    if let Some(e) = failure {
        return Err(e);
    }
    res.map_err(from_rar)
}

/// A writer that keeps the first bytes and then stops the decoder.
struct Head {
    buf: Arc<Mutex<Vec<u8>>>,
    n: usize,
    enough: Arc<AtomicBool>,
}

impl Write for Head {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let mut buf = self.buf.lock().unwrap_or_else(|e| e.into_inner());
        let take = (self.n - buf.len()).min(b.len());
        buf.extend_from_slice(&b[..take]);
        if buf.len() >= self.n {
            self.enough.store(true, Ordering::Relaxed);
            return Err(io::Error::other("enough"));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads the first `n` bytes of one file in a RAR.
pub(crate) fn peek(p: &Path, name: &str, n: usize) -> Result<Vec<u8>> {
    let archive = open(p)?;
    let buf = Arc::new(Mutex::new(Vec::new()));
    let enough = Arc::new(AtomicBool::new(false));
    let found = Arc::new(AtomicBool::new(false));
    let mut failure: Option<Error> = None;
    let head = |buf: &Arc<Mutex<Vec<u8>>>, enough: &Arc<AtomicBool>| Head { buf: buf.clone(), n: n.max(1), enough: enough.clone() };
    let res = if archive.is_volume() {
        let later = Later { first: archive.clone(), path: p.to_path_buf(), next: 1 };
        archive.extract_with_volumes(later, options(), |meta| {
            if found.load(Ordering::Relaxed) {
                return Err(rars::Error::InvalidArgument("done"));
            }
            if !meta.is_directory && crate::names::clean_name(&meta.name_lossy()).is_ok_and(|c| c == name) {
                found.store(true, Ordering::Relaxed);
                return Ok(Box::new(head(&buf, &enough)) as Box<dyn Write>);
            }
            Ok(Box::new(io::sink()))
        })
    } else {
        archive
            .extract_with_control(options(), |member| {
                let m = &member.meta;
                if m.is_encrypted {
                    failure = Some(Error::Archive(ERR_ENCRYPTED));
                    return Err(rars::Error::InvalidArgument("encrypted"));
                }
                if !m.is_directory && crate::names::clean_name(&name_of(m)).is_ok_and(|c| c == name) {
                    found.store(true, Ordering::Relaxed);
                    return Ok(ExtractionDecision::Extract(Box::new(head(&buf, &enough))));
                }
                Ok(ExtractionDecision::Skip)
            })
            .map(|_| ())
    };
    if let Some(e) = failure {
        return Err(e);
    }
    match res {
        Ok(()) => {}
        Err(_) if enough.load(Ordering::Relaxed) || found.load(Ordering::Relaxed) => {}
        Err(e) => return Err(from_rar(e)),
    }
    if !found.load(Ordering::Relaxed) {
        // Nothing by that name: the Go reader ran off the end of the archive.
        return Err(Error::Archive(ERR_DAMAGED));
    }
    let v = buf.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(v)
}
