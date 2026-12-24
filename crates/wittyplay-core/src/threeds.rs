// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! 3DS game files. Most copies are encrypted, and the cores can only read them decrypted. Nothing
//! here decrypts anything or goes looking for keys: this reads the plain headers that say what a
//! file is, so that an encrypted one is refused with words a person can act on rather than a core's
//! failure.

use std::fs::{File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Why an encrypted 3DS file won't play.
pub const ERR_ENCRYPTED_3DS: &str = "This 3DS game file is encrypted: its program is scrambled, as it came from the console or the store. It can't be played here, and this server won't decrypt it";

/// The core option that makes Azahar a New 3DS. It starts as the older model unless it's told
/// otherwise, and a game made for the New 3DS, whose header says so, won't run on that.
pub const NEW_3DS_OPTION: &str = "citra_is_new_3ds";
/// The value of [`NEW_3DS_OPTION`] for a New 3DS.
pub const NEW_3DS_VALUE: &str = "New 3DS";

/// What a 3DS file's headers say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThreeDsFile {
    /// Its program is scrambled.
    pub encrypted: bool,
    /// Where the game's main program is, for a package that wraps it. A core can't open a package,
    /// but it can open that program as a file of its own.
    pub program: i64,
    /// How long the program is.
    pub program_len: i64,
    /// It is a package.
    pub package: bool,
    /// This game only runs on a New 3DS, so a core has to be told to be one.
    pub new_only: bool,
    /// Its program was decrypted by a tool that left the NoCrypto flag unset. It plays, but Azahar
    /// goes by the flag and calls it encrypted, so a core gets a copy of the program with the flag
    /// set, made by [`ThreeDsFile::copy_program`].
    pub unflagged: bool,
}

const NCCH_FLAGS: i64 = 0x188; // eight flag bytes
const NCCH_NO_CRYPTO: u8 = 0x04; // in the last of them
const NCCH_FIXED_KEY: u8 = 0x01; // in the last: a fixed key, for system titles
const NCCH_SEED: u8 = 0x20; // in the last: a seed is part of the key
const NCCH_NEW_3DS: u8 = 0x02; // in the fifth: the platform, set for a New 3DS
const MEDIA_UNIT: i64 = 0x200;
const CIA_ALIGN: i64 = 64;

/// What headers are read from.
trait Source: Read + Seek {}
impl<T: Read + Seek> Source for T {}

/// Reads a 3DS file's headers. Files it has nothing to say about, such as homebrew programs, are
/// simply not encrypted as far as it knows.
pub fn inspect_3ds(path: impl AsRef<Path>) -> Result<ThreeDsFile, String> {
    let path = path.as_ref();
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len() as i64;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    inspect(&mut f, size, &ext)
}

/// [`inspect_3ds`] of a file of which only the start is at hand: `size` is the whole file's and `ext` its name's
/// ending. A header that lies past the start is an error.
pub fn inspect_3ds_start(start: Vec<u8>, size: i64, ext: &str) -> Result<ThreeDsFile, String> {
    inspect(&mut Cursor::new(start), size, &ext.trim_start_matches('.').to_lowercase())
}

fn inspect(f: &mut dyn Source, size: i64, ext: &str) -> Result<ThreeDsFile, String> {
    match ext {
        "cia" => inspect_cia(f, size),
        "3ds" | "cci" => inspect_cci(f, size),
        "cxi" | "app" => inspect_ncch(f, 0, size),
        _ => Ok(ThreeDsFile::default()),
    }
}

fn read_at(f: &mut dyn Source, off: i64, n: usize) -> Result<Vec<u8>, String> {
    let cut = |e: io::Error| format!("this 3DS file is cut short or isn't what its name says: {e}");
    if off < 0 {
        return Err(cut(io::Error::other("negative offset")));
    }
    let mut b = vec![0u8; n];
    f.seek(SeekFrom::Start(off as u64)).map_err(cut)?;
    f.read_exact(&mut b).map_err(|e| cut(if e.kind() == io::ErrorKind::UnexpectedEof { io::Error::other("EOF") } else { e }))?;
    Ok(b)
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be64(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[..8]);
    u64::from_be_bytes(a)
}

fn le64(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[..8]);
    u64::from_le_bytes(a)
}

/// Says what one program's header says.
fn inspect_ncch(f: &mut dyn Source, off: i64, size: i64) -> Result<ThreeDsFile, String> {
    let enc = ncch_encrypted(f, off, size)?;
    let mut out = ThreeDsFile { encrypted: enc, program: off, program_len: size, ..ThreeDsFile::default() };
    if let Ok(flags) = read_at(f, off + NCCH_FLAGS, 8) {
        out.new_only = flags[4] & NCCH_NEW_3DS != 0;
        out.unflagged = !enc && flags[7] & NCCH_NO_CRYPTO == 0;
    }
    Ok(out)
}

/// Looks at one program's header. Its magic number sits outside what is encrypted within a
/// program, so if it's missing, the whole program is scrambled by the package around it. A flag
/// saying "no encryption" counts as plain, and so does an extended header that reads plainly: some
/// tools decrypt a program without setting the flag, and its jump id then matches the program's own
/// id. That's the test 3DS emulators make themselves.
fn ncch_encrypted(f: &mut dyn Source, off: i64, size: i64) -> Result<bool, String> {
    if size < NCCH_FLAGS + 8 {
        return Err("this 3DS file is too short to hold a game".into());
    }
    let head = read_at(f, off + 0x100, 4)?;
    if head != b"NCCH" {
        return Ok(true);
    }
    let flags = read_at(f, off + NCCH_FLAGS, 8)?;
    if flags[7] & NCCH_NO_CRYPTO != 0 {
        return Ok(false);
    }
    Ok(!plain_exheader(f, off))
}

const NCCH_EXH_SIZE: i64 = 0x180;
const NCCH_PROG_ID: i64 = 0x118;
const NCCH_EXH_AT: i64 = 0x200;
const EXH_JUMP_ID: i64 = 0x1C8; // in the extended header's system info

/// Says a program's extended header reads as it stands: its jump id matches the program id (the
/// low half, as emulators allow for merged updates). Encrypted bytes match by chance one time in
/// four billion; a zero id never counts.
fn plain_exheader(f: &mut dyn Source, off: i64) -> bool {
    let size = read_at(f, off + NCCH_EXH_SIZE, 4);
    let prog = read_at(f, off + NCCH_PROG_ID, 8);
    let jump = read_at(f, off + NCCH_EXH_AT + EXH_JUMP_ID, 8);
    let (Ok(size), Ok(prog), Ok(jump)) = (size, prog, jump) else { return false };
    if le32(&size) == 0 {
        return false;
    }
    let p = le32(&prog);
    p != 0 && p == le32(&jump)
}

fn inspect_cci(f: &mut dyn Source, size: i64) -> Result<ThreeDsFile, String> {
    let head = read_at(f, 0x100, 4)?;
    if head != b"NCSD" {
        return Err("this file doesn't look like a 3DS game card image".into());
    }
    let table = read_at(f, 0x120, 8)?;
    let off = le32(&table) as i64 * MEDIA_UNIT;
    let n = le32(&table[4..]) as i64 * MEDIA_UNIT;
    if off <= 0 || n <= 0 || off + n > size {
        return Err("this 3DS game card image has no usable game inside".into());
    }
    inspect_ncch(f, off, n)
}

/// Marks a copied program as unencrypted: the crypto method (flags[3]) back to none, and in
/// flags[7] the NoCrypto bit on and the fixed-key and seed bits off.
fn set_no_crypto(f: &mut File) -> io::Result<()> {
    let mut flags = [0u8; 8];
    f.seek(SeekFrom::Start(NCCH_FLAGS as u64))?;
    f.read_exact(&mut flags)?;
    flags[3] = 0;
    flags[7] = (flags[7] & !(NCCH_FIXED_KEY | NCCH_SEED)) | NCCH_NO_CRYPTO;
    f.seek(SeekFrom::Start(NCCH_FLAGS as u64))?;
    f.write_all(&flags)
}

fn align_cia(n: i64) -> i64 {
    (n + CIA_ALIGN - 1) & !(CIA_ALIGN - 1)
}

/// Reads an installable package: a header giving the size of each part, then certificates, a
/// ticket, a table of contents, and the contents themselves.
fn inspect_cia(f: &mut dyn Source, size: i64) -> Result<ThreeDsFile, String> {
    let h = read_at(f, 0, 0x20)?;
    let head_len = le32(&h) as i64;
    let (cert_len, tik_len, tmd_len) = (le32(&h[8..]) as i64, le32(&h[12..]) as i64, le32(&h[16..]) as i64);
    let content_len = le64(&h[24..]) as i64;
    if head_len != 0x2020 || tmd_len <= 0 || content_len <= 0 || cert_len < 0 || tik_len < 0 {
        return Err("this file doesn't look like a 3DS install package".into());
    }
    let tmd = align_cia(align_cia(align_cia(head_len) + cert_len) + tik_len);
    let contents = align_cia(tmd + tmd_len);
    if contents >= size || content_len > size - contents {
        return Err("this 3DS install package is cut short".into());
    }
    // The table of contents starts with a signature, whose type sets its length.
    let sig = read_at(f, tmd, 4)?;
    let skip: i64 = match be32(&sig) {
        0x10000 | 0x10003 => 4 + 0x200 + 0x3C,
        0x10001 | 0x10004 => 4 + 0x100 + 0x3C,
        0x10002 | 0x10005 => 4 + 0x3C + 0x40,
        _ => return Err("this 3DS install package has a table of contents that can't be read".into()),
    };
    // The header is 0xC4 bytes, then 64 info records of 0x24, then a record per content.
    let first = tmd + skip + 0xC4 + 64 * 0x24;
    if first + 0x30 > tmd + tmd_len {
        return Err("this 3DS install package has a table of contents that can't be read".into());
    }
    let rec = read_at(f, first, 0x30)?;
    let n = be64(&rec[8..]) as i64;
    if n <= 0 || n > content_len {
        return Err("this 3DS install package has a table of contents that can't be read".into());
    }
    // A package also marks each content as encrypted or not. The bytes are what count: NCCH where
    // it belongs can't happen by accident in something scrambled, and some tools that took a
    // package's encryption off left the mark on.
    let marked = u16::from_be_bytes([rec[6], rec[7]]) & 1 != 0;
    let mut inner = match inspect_ncch(f, contents, n) {
        Ok(i) => i,
        // Too short to read, and marked encrypted: there's no more to find out.
        Err(_) if marked => ThreeDsFile { encrypted: true, ..ThreeDsFile::default() },
        Err(e) => return Err(e),
    };
    inner.package = true;
    inner.program = contents;
    inner.program_len = n;
    Ok(inner)
}

impl ThreeDsFile {
    /// Says a core can't open this file as it is, but can open its program copied out.
    pub fn needs_copy(&self) -> bool {
        !self.encrypted && (self.package || self.unflagged)
    }

    /// Writes the program out of an unencrypted package, or out of a file decrypted without its
    /// NoCrypto flag, to a file of its own. It's a plain copy of bytes that are already readable;
    /// for an unflagged program, its flags then say so, as GodMode9 sets them when it decrypts: no
    /// crypto, and no key-selection bits left over.
    pub fn copy_program(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<(), String> {
        if !self.needs_copy() || self.program_len <= 0 {
            return Err("there's no unencrypted program to copy out of this file".into());
        }
        let run = || -> io::Result<()> {
            let mut input = File::open(from.as_ref())?;
            input.seek(SeekFrom::Start(self.program as u64))?;
            let mut out = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(to.as_ref())?;
            io::copy(&mut (&mut input).take(self.program_len as u64), &mut out)?;
            if self.unflagged {
                set_no_crypto(&mut out)?;
            }
            out.flush()
        };
        run().map_err(|e| e.to_string())
    }
}
