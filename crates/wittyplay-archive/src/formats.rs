// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Opening each kind of archive with its decoder, and turning the decoder's errors into ours.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::error::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_METHOD, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNAVAILABLE, Error, Result};
use crate::list::MAX_ENTRIES;
use crate::names::{FORMAT_BZ2, FORMAT_GZ, FORMAT_XZ, FORMAT_ZST};
use crate::zipsafe::{ZipCheckError, ZipLimits, zip_check};

/// The most memory a RAR file, or a zstd stream, may ask for to decode.
pub(crate) const MAX_DICTIONARY: u64 = 2 << 30;

/// Anything a 7z can be read from.
pub(crate) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// A boxed [`ReadSeek`]: one file, or the parts of a split archive laid end to end.
pub(crate) struct Source(pub(crate) Box<dyn ReadSeek>);

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}
impl Seek for Source {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

/// The parts of a split 7z (`.7z.001` and on) read as one file.
pub(crate) struct MultiVolume {
    parts: Vec<(File, u64)>,
    total: u64,
    pos: u64,
}

impl MultiVolume {
    /// Opens `first` and every part after it that exists.
    pub(crate) fn open(first: &Path) -> io::Result<Self> {
        let name = first.to_string_lossy().into_owned();
        let stem = name.strip_suffix(".001").unwrap_or(&name).to_string();
        let mut parts = Vec::new();
        let mut total = 0;
        for i in 1u32.. {
            let p = if i == 1 { first.to_path_buf() } else { PathBuf::from(format!("{stem}.{i:03}")) };
            match File::open(&p) {
                Ok(f) => {
                    let len = f.metadata()?.len();
                    parts.push((f, len));
                    total += len;
                }
                Err(e) if i > 1 && e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            }
            if i >= 999 {
                break;
            }
        }
        Ok(MultiVolume { parts, total, pos: 0 })
    }
}

impl Read for MultiVolume {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut at = self.pos;
        for (f, len) in &mut self.parts {
            if at < *len {
                f.seek(SeekFrom::Start(at))?;
                let room = (*len - at).min(buf.len() as u64) as usize;
                let n = f.read(&mut buf[..room])?;
                self.pos += n as u64;
                return Ok(n);
            }
            at -= *len;
        }
        Ok(0)
    }
}

impl Seek for MultiVolume {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let new = match pos {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(d) => i128::from(self.total) + i128::from(d),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
        };
        if new < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"));
        }
        self.pos = new as u64;
        Ok(self.pos)
    }
}

// ----------------------------------------------------------------------------------------- 7z

/// Opens a 7z, with its split parts if its name says it has them, and reads its headers.
pub(crate) fn open_7z(p: &Path) -> Result<(sevenz_rust2::Archive, Source)> {
    let split = p.to_string_lossy().to_lowercase().ends_with(".001");
    let mut source = if split { Source(Box::new(MultiVolume::open(p)?)) } else { Source(Box::new(BufReader::new(File::open(p)?))) };
    let archive = sevenz_rust2::Archive::read(&mut source, &sevenz_rust2::Password::empty()).map_err(from_sevenz)?;
    Ok((archive, source))
}

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;

/// Leaves out folders, links and devices: an archive's links are never made.
pub(crate) fn regular_7z(f: &sevenz_rust2::ArchiveEntry) -> bool {
    if f.is_directory || f.is_anti_item {
        return false;
    }
    if f.has_windows_attributes {
        let a = f.windows_attributes;
        if a & 0x10 != 0 || a & 0x400 != 0 {
            return false; // a folder, or a reparse point (a link)
        }
        if a & 0x8000 != 0 {
            let t = (a >> 16) & S_IFMT;
            return t == 0 || t == S_IFREG;
        }
    }
    true
}

/// A 7z decoder's error as ours.
pub(crate) fn from_sevenz(e: sevenz_rust2::Error) -> Error {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired | E::MaybeBadPassword(_) => Error::Archive(ERR_ENCRYPTED),
        E::UnsupportedCompressionMethod(m) => {
            if m.to_uppercase().contains("AES") {
                Error::Archive(ERR_ENCRYPTED)
            } else {
                Error::Archive(ERR_METHOD)
            }
        }
        E::MaxMemLimited { .. } => Error::Archive(ERR_TOO_BIG),
        E::Io(e, _) | E::FileOpen(e, _) => Error::from(e),
        E::FileNotFound => Error::Archive(ERR_UNAVAILABLE),
        _ => Error::Archive(ERR_DAMAGED),
    }
}

// ----------------------------------------------------------------------------------------- zip

fn zip_limits() -> ZipLimits {
    ZipLimits {
        max_entries: MAX_ENTRIES as i64,
        max_directory: MAX_ENTRIES as i64 * (46 + crate::names::MAX_NAME_LEN as i64 + 1024),
        max_name: 0,
        max_folders: 0,
    }
}

/// Refuses a zip before anything allocates for it: the record at its end says how many entries
/// follow, and how much room they take.
pub(crate) fn check_zip_directory(p: &Path) -> Result<()> {
    let mut f = File::open(p)?;
    let size = f.metadata()?.len();
    match zip_check(&mut f, size, zip_limits()) {
        Ok(()) => Ok(()),
        Err(ZipCheckError::Damaged) => Err(Error::Archive(ERR_DAMAGED)),
        Err(ZipCheckError::TooLarge) => Err(Error::Archive(ERR_TOO_MANY)),
        Err(ZipCheckError::Io(k)) => Err(Error::from(io::Error::from(k))),
    }
}

/// Opens a zip after the check.
pub(crate) fn open_zip(p: &Path) -> Result<zip::ZipArchive<BufReader<File>>> {
    check_zip_directory(p)?;
    let z = zip::ZipArchive::new(BufReader::new(File::open(p)?)).map_err(from_zip)?;
    if z.len() > MAX_ENTRIES {
        return Err(Error::Archive(ERR_TOO_MANY));
    }
    Ok(z)
}

/// A zip decoder's error as ours.
pub(crate) fn from_zip(e: zip::result::ZipError) -> Error {
    use zip::result::ZipError as Z;
    match e {
        Z::Io(e) => Error::from(e),
        Z::UnsupportedArchive(m) if m == Z::PASSWORD_REQUIRED => Error::Archive(ERR_ENCRYPTED),
        Z::UnsupportedArchive(_) => Error::Archive(ERR_METHOD),
        Z::InvalidPassword => Error::Archive(ERR_ENCRYPTED),
        _ => Error::Archive(ERR_DAMAGED),
    }
}

/// Whether a zip entry is a regular file by the mode its creator gave it.
pub(crate) fn regular_zip(name: &str, unix_mode: Option<u32>) -> bool {
    if name.ends_with('/') {
        return false;
    }
    match unix_mode {
        Some(m) => {
            let t = m & S_IFMT;
            t == 0 || t == S_IFREG
        }
        None => true,
    }
}

// ----------------------------------------------------------------------------------- one stream

/// Reads a stream compressed in one of the ways above.
pub(crate) fn decompress(how: &str, f: File) -> Result<Box<dyn Read>> {
    let r = BufReader::new(f);
    match how {
        FORMAT_GZ => Ok(Box::new(flate2::bufread::MultiGzDecoder::new(r))),
        FORMAT_BZ2 => Ok(Box::new(bzip2::bufread::MultiBzDecoder::new(r))),
        // The dictionary it reserves is what the file asks for, and the worker's memory limit is
        // the most.
        FORMAT_XZ => Ok(Box::new(lzma_rust2::XzReader::new(r, true))),
        FORMAT_ZST => {
            let d =
                ruzstd::decoding::StreamingDecoder::new_with_max_window_size(r, MAX_DICTIONARY).map_err(|_| Error::Archive(ERR_DAMAGED))?;
            Ok(Box::new(d))
        }
        _ => Err(Error::Archive(ERR_DAMAGED)),
    }
}

/// The name in a gzip's header, the way the Go reader gives it (Latin-1 as UTF-8), or an error if
/// the header isn't one. Nothing is read past the header.
pub(crate) fn gz_header_name(f: &mut File) -> Result<String> {
    let bad = || Error::Archive(ERR_DAMAGED);
    f.seek(SeekFrom::Start(0))?;
    let mut r = BufReader::new(&mut *f);
    let mut hdr = [0u8; 10];
    r.read_exact(&mut hdr).map_err(|_| bad())?;
    if hdr[0] != 0x1f || hdr[1] != 0x8b || hdr[2] != 8 {
        return Err(bad());
    }
    let flg = hdr[3];
    if flg & 0x04 != 0 {
        let mut l = [0u8; 2];
        r.read_exact(&mut l).map_err(|_| bad())?;
        let n = u64::from(u16::from_le_bytes(l));
        io::copy(&mut r.by_ref().take(n), &mut io::sink())?;
    }
    let mut read_string = |keep: bool| -> Result<String> {
        let mut out = String::new();
        let mut count = 0;
        loop {
            let mut b = [0u8; 1];
            r.read_exact(&mut b).map_err(|_| bad())?;
            if b[0] == 0 {
                return Ok(out);
            }
            count += 1;
            if count > 1 << 16 {
                return Err(bad());
            }
            if keep {
                out.push(char::from(b[0]));
            }
        }
    };
    let name = if flg & 0x08 != 0 { read_string(true)? } else { String::new() };
    if flg & 0x10 != 0 {
        read_string(false)?;
    }
    if flg & 0x02 != 0 {
        let mut c = [0u8; 2];
        r.read_exact(&mut c).map_err(|_| bad())?;
    }
    Ok(name)
}

// ----------------------------------------------------------------------------------------- rar

/// A RAR decoder's error as ours.
pub(crate) fn from_rar(e: rars::Error) -> Error {
    use rars::ErrorKind as K;
    if let rars::Error::FeatureDisabled { feature } = &e {
        return Error::Archive(if feature.contains("encryption") { ERR_ENCRYPTED } else { ERR_METHOD });
    }
    match e.kind() {
        K::PasswordRequired | K::BadPassword => Error::Archive(ERR_ENCRYPTED),
        K::UnsupportedFeature => {
            if matches!(e, rars::Error::UnsupportedEncryption { .. }) {
                Error::Archive(ERR_ENCRYPTED)
            } else {
                Error::Archive(ERR_METHOD)
            }
        }
        K::ResourceLimit => Error::Archive(ERR_TOO_BIG),
        K::Io => match e.root_cause() {
            rars::Error::Io(io) => Error::from(io::Error::from(io.kind)),
            _ => Error::Archive(ERR_DAMAGED),
        },
        _ => Error::Archive(ERR_DAMAGED),
    }
}
