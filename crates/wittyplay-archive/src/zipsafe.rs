// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Checks a zip before anything allocates for it. Reading a zip's directory takes memory for each
//! entry and its name, and looking a name up in it takes memory for every folder of every name, so
//! a file can ask for far more memory than it takes on disk.

use std::io::{self, Read, Seek, SeekFrom};

/// Why a zip was refused before it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZipCheckError {
    /// The directory is bigger than this kind of file ever needs.
    TooLarge,
    /// It has no readable directory.
    Damaged,
    /// The file couldn't be read.
    Io(io::ErrorKind),
}

/// What one kind of file may hold. Zero means no limit.
#[allow(dead_code)] // kept as the Go had it: only the directory check runs on real archives
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ZipLimits {
    /// Entries in the directory.
    pub max_entries: i64,
    /// Bytes of it.
    pub max_directory: i64,
    /// Bytes in one name.
    #[allow(dead_code)] // kept as the Go had it: only the directory check runs on real archives
    pub max_name: usize,
    /// Folders of all names added up: what a lookup's memory grows with.
    #[allow(dead_code)] // kept as the Go had it: only the directory check runs on real archives
    pub max_folders: i64,
}

const END_LEN: usize = 22; // the record at a zip's end, without its comment
const MAX_TAIL: u64 = 65535 + 22; // that record with the longest comment
const LOCATOR_LEN: usize = 20; // what points at the zip64 record
const END64_LEN: usize = 56; // the zip64 record

fn read_at<R: Read + Seek>(r: &mut R, at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[i..i + 8]);
    u64::from_le_bytes(a)
}

/// Reads a zip's end, where it says how many entries follow and how much room they take.
pub(crate) fn zip_check<R: Read + Seek>(r: &mut R, size: u64, l: ZipLimits) -> Result<(), ZipCheckError> {
    if size < END_LEN as u64 {
        return Err(ZipCheckError::Damaged);
    }
    let tail = size.min(MAX_TAIL);
    let mut buf = vec![0u8; tail as usize];
    read_at(r, size - tail, &mut buf).map_err(|e| ZipCheckError::Io(e.kind()))?;
    let i = zip_find_end(&buf).ok_or(ZipCheckError::Damaged)?;
    let mut entries = i64::from(u16_at(&buf, i + 10));
    let mut dir = i64::from(u32_at(&buf, i + 12));
    let offset = u32_at(&buf, i + 16);
    if entries == 0xffff || dir == 0xffff_ffff || offset == 0xffff_ffff {
        // The real numbers are in the zip64 record, if there is one. Without one these stand as
        // they are, as the reader takes them.
        if let Some((e, d)) = zip64_numbers(r, size - tail + i as u64) {
            entries = e;
            dir = d;
        }
    }
    if l.max_entries > 0 && entries > l.max_entries {
        return Err(ZipCheckError::TooLarge);
    }
    if l.max_directory > 0 && dir > l.max_directory {
        return Err(ZipCheckError::TooLarge);
    }
    Ok(())
}

/// Finds the record the zip reader will use, in the same way: the last signature with room for a
/// whole record after it. A comment is the file's own to fill, so a signature there too close to
/// the end is a decoy, and one whose comment doesn't fit the reader refuses as well.
pub(crate) fn zip_find_end(b: &[u8]) -> Option<usize> {
    if b.len() < END_LEN {
        return None;
    }
    let hay = &b[..b.len() - END_LEN + 4];
    let i = hay.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    if i + END_LEN + usize::from(u16_at(b, i + 20)) > b.len() {
        return None;
    }
    Some(i)
}

fn zip64_numbers<R: Read + Seek>(r: &mut R, end_at: u64) -> Option<(i64, i64)> {
    if end_at < LOCATOR_LEN as u64 {
        return None;
    }
    let mut loc = [0u8; LOCATOR_LEN];
    read_at(r, end_at - LOCATOR_LEN as u64, &mut loc).ok()?;
    if &loc[..4] != b"PK\x06\x07" {
        return None;
    }
    let at = u64_at(&loc, 8);
    if at > 1 << 62 {
        return None;
    }
    let mut rec = [0u8; END64_LEN];
    read_at(r, at, &mut rec).ok()?;
    if &rec[..4] != b"PK\x06\x06" {
        return None;
    }
    let (e, d) = (u64_at(&rec, 32), u64_at(&rec, 40));
    if e > 1 << 62 || d > 1 << 62 {
        return None;
    }
    Some((e as i64, d as i64))
}

/// Looks at what the directory holds, once it is read and before anything looks a name up.
#[allow(dead_code)] // kept as the Go had it: only the directory check runs on real archives
pub(crate) fn zip_check_names<'a>(names: impl Iterator<Item = &'a str>, l: ZipLimits) -> Result<(), ZipCheckError> {
    let mut folders = 0i64;
    for name in names {
        if l.max_name > 0 && name.len() > l.max_name {
            return Err(ZipCheckError::TooLarge);
        }
        folders += name.matches('/').count() as i64;
        if l.max_folders > 0 && folders > l.max_folders {
            return Err(ZipCheckError::TooLarge);
        }
    }
    Ok(())
}
