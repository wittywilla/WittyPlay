// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reading the start of one file inside an archive, to see what it really is: its header, or a
//! disc's first sectors. It stops as soon as it has enough, and it happens in the same boxed-in
//! worker as listing, for the same reasons.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::error::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_UNAVAILABLE, Error, Result};
use crate::formats::{self, from_sevenz, from_zip, regular_7z, regular_zip};
use crate::list::{guarded, is_tar_file};
use crate::names::{
    FORMAT_7Z, FORMAT_BZ2, FORMAT_GZ, FORMAT_RAR, FORMAT_TAR, FORMAT_XZ, FORMAT_ZIP, FORMAT_ZST, TAR_PREFIX, clean_name, sniff,
};

/// How much of a file a scan looks at. A disc's SYSTEM.CNF is within this nearly always, and
/// nothing else needs more than the first few kilobytes.
pub const PEEK_SIZE: usize = 2 << 20;

/// How much of a solid archive may be read through to reach a file. Past that, the question isn't
/// worth what the answer costs.
pub(crate) const PEEK_BUDGET: i64 = 1 << 30;

/// Reads up to `n` bytes.
pub(crate) fn read_head(r: &mut dyn Read, n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match r.read(&mut b[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(Error::from(e)),
        }
    }
    b.truncate(got);
    Ok(b)
}

/// Reads the first `n` bytes of one file in an archive.
pub(crate) fn peek_file(p: &Path, name: &str, n: usize) -> Result<Vec<u8>> {
    guarded(|| {
        let format = sniff(p)?;
        match format.as_str() {
            FORMAT_7Z => peek_7z(p, name, n),
            FORMAT_ZIP => peek_zip(p, name, n),
            FORMAT_RAR => crate::rar::peek(p, name, n),
            FORMAT_TAR => peek_tar(p, "", name, n),
            FORMAT_GZ | FORMAT_BZ2 | FORMAT_XZ | FORMAT_ZST => peek_single(p, &format, n),
            other => match other.strip_prefix(TAR_PREFIX) {
                Some(how) => peek_tar(p, how, name, n),
                None => Err(Error::Archive(ERR_DAMAGED)),
            },
        }
    })
}

fn peek_7z(p: &Path, name: &str, n: usize) -> Result<Vec<u8>> {
    let (archive, mut source) = formats::open_7z(p)?;
    let mut found: Option<usize> = None;
    for (i, f) in archive.files.iter().enumerate() {
        if clean_name(&f.name).is_ok_and(|c| c == name) && regular_7z(f) {
            found = Some(i);
            break;
        }
    }
    let Some(i) = found else { return Err(Error::Archive(ERR_DAMAGED)) };
    // Files in one solid block can only be reached by decoding what's before them.
    let Some(block) = archive.stream_map.file_block_index[i] else { return Ok(Vec::new()) };
    let password = sevenz_rust2::Password::empty();
    let decoder = sevenz_rust2::BlockDecoder::new(1, block, &archive, &password, &mut source);
    let mut spent = 0i64;
    let mut head: Option<Result<Vec<u8>>> = None;
    let res = decoder.for_each_entries(&mut |f, r| {
        if !regular_7z(f) {
            return Ok(true);
        }
        if clean_name(&f.name).is_ok_and(|c| c == name) {
            head = Some(read_head(r, n));
            return Ok(false);
        }
        spent += f.size as i64;
        if spent > PEEK_BUDGET {
            head = Some(Err(Error::Archive(ERR_UNAVAILABLE)));
            return Ok(false);
        }
        io::copy(r, &mut io::sink())?;
        Ok(true)
    });
    if let Some(h) = head {
        return h;
    }
    res.map_err(from_sevenz)?;
    Err(Error::Archive(ERR_DAMAGED))
}

fn peek_zip(p: &Path, name: &str, n: usize) -> Result<Vec<u8>> {
    let mut z = formats::open_zip(p)?;
    for i in 0..z.len() {
        let (zstd, encrypted) = {
            let f = z.by_index_raw(i).map_err(from_zip)?;
            let raw = String::from_utf8_lossy(f.name_raw()).into_owned();
            let Ok(clean) = clean_name(&raw) else { continue };
            if clean != name || !regular_zip(&raw, f.unix_mode()) {
                continue;
            }
            (f.compression() == zip::CompressionMethod::ZSTD, f.encrypted())
        };
        if encrypted {
            return Err(Error::Archive(ERR_ENCRYPTED));
        }
        if zstd {
            let raw = z.by_index_raw(i).map_err(from_zip)?;
            let mut d = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(raw, formats::MAX_DICTIONARY)
                .map_err(|_| Error::Archive(ERR_DAMAGED))?;
            return read_head(&mut d, n);
        }
        let mut rc = z.by_index(i).map_err(from_zip)?;
        return read_head(&mut rc, n);
    }
    Err(Error::Archive(ERR_DAMAGED))
}

fn peek_tar(p: &Path, how: &str, name: &str, n: usize) -> Result<Vec<u8>> {
    let f = File::open(p)?;
    let src: Box<dyn Read> = if how.is_empty() { Box::new(io::BufReader::new(f)) } else { formats::decompress(how, f)? };
    let mut ar = tar::Archive::new(src);
    for e in ar.entries().map_err(Error::from)? {
        let mut e = e?;
        if !is_tar_file(e.header().entry_type()) {
            continue;
        }
        if clean_name(&String::from_utf8_lossy(&e.path_bytes())).is_ok_and(|c| c == name) {
            return read_head(&mut e, n);
        }
    }
    Err(Error::Archive(ERR_DAMAGED))
}

fn peek_single(p: &Path, how: &str, n: usize) -> Result<Vec<u8>> {
    let mut src = formats::decompress(how, File::open(p)?)?;
    read_head(&mut src, n)
}
