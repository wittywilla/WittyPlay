//! RetroAchievements knows a game by a checksum of its file, taken by rules of its own for each
//! console (its rcheevos library; see the game identification page of its developer docs). Only
//! cartridge consoles with simple rules are done here; a disc's checksum means reading its file
//! system, and those consoles are answered as not covered.

use std::io::{self, Read};

use md5::{Digest, Md5};

use crate::error::{Error, Result};
use crate::gopath;

/// Maps WittyPlay's console ids to RetroAchievements' own. Game Boy and Game Boy Color are one
/// console here and two there, so both of theirs are looked in.
pub const RA_CONSOLES: &[(&str, &[i32])] = &[
    ("md", &[1]),
    ("n64", &[2]),
    ("snes", &[3]),
    ("gb", &[4, 6]),
    ("gba", &[5]),
    ("nes", &[7]), // Famicom Disk System games are listed with the NES
    ("pce", &[8]), // and SuperGrafx
    ("32x", &[10]),
    ("sms", &[11]),
    ("lynx", &[13]),
    ("ngp", &[14]),
    ("gg", &[15]),
    ("jaguar", &[17]),
    ("a2600", &[25]),
    ("arcade", &[27]),
    ("neogeo", &[27]), // a Neo Geo cartridge set is an arcade set there
    ("vb", &[28]),
    ("a7800", &[51]),
    ("ws", &[53]),
];

/// RetroAchievements' consoles for one of ours, or none if this server can't take checksums the
/// way it needs them for that console.
pub fn ra_consoles(console: &str) -> &'static [i32] {
    RA_CONSOLES.iter().find(|(c, _)| *c == console).map(|(_, v)| *v).unwrap_or(&[])
}

/// On these consoles a game is known by its file's name, not its contents.
pub fn ra_by_name(console: &str) -> bool {
    console == "arcade" || console == "neogeo"
}

/// The biggest file read to take a checksum. The largest cartridges (Nintendo 64) are 64 MB.
pub const RA_MAX_SIZE: i64 = 128 << 20;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The checksum of an arcade set: of its file's name, without the folder or the extension,
/// exactly as written.
pub fn ra_hash_name(file: &str) -> String {
    let mut base = gopath::file_base(file);
    if let Some(i) = base.rfind('.')
        && i > 0
    {
        base.truncate(i);
    }
    hex(&Md5::digest(base.as_bytes()))
}

fn read_full(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Takes the checksum of a cartridge, read from `r`, which holds `size` bytes.
pub fn ra_hash(console: &str, r: &mut dyn Read, size: i64) -> Result<String> {
    if ra_consoles(console).is_empty() || ra_by_name(console) {
        return Err(Error::RaNotCovered);
    }
    if size > RA_MAX_SIZE {
        return Err(Error::other("the file is too big to be a cartridge"));
    }
    let mut head = [0u8; 128];
    let hn = read_full(r, &mut head).map_err(|e| Error::other(e.to_string()))?;
    let head = &head[..hn];
    let mut skip: usize = 0;
    match console {
        "nes" => {
            // An iNES header, or a Famicom Disk System one: neither is part of the game.
            if head.starts_with(b"NES\x1a") || head.starts_with(b"FDS\x1a") {
                skip = 16;
            }
        }
        "snes" => {
            // A copier's header: 512 bytes more than a whole number of 8 KB blocks.
            if size % 8192 == 512 {
                skip = 512;
            }
        }
        "pce" => {
            // The same, in 128 KB blocks.
            if size % (128 << 10) == 512 {
                skip = 512;
            }
        }
        "a7800" => {
            if head.starts_with(b"\x01ATARI7800") {
                skip = 128;
            }
        }
        "lynx" => {
            if head.starts_with(b"LYNX\x00") {
                skip = 64;
            }
        }
        _ => {}
    }
    let mut rest = io::Cursor::new(head.to_vec()).chain(r);
    if skip > 0 {
        let mut gone = 0u64;
        let want = skip as u64;
        let mut sink = [0u8; 512];
        while gone < want {
            let n = rest.read(&mut sink[..((want - gone) as usize).min(512)]).map_err(|e| Error::other(e.to_string()))?;
            if n == 0 {
                return Err(Error::other("EOF"));
            }
            gone += n as u64;
        }
    }
    let mut h = Md5::new();
    // What was peeked is still the start of the stream: the n64 mode is read from the head.
    if console == "n64" {
        n64_big_endian(&mut h, &mut rest, head).map_err(|e| Error::other(e.to_string()))?;
    } else {
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = rest.read(&mut buf).map_err(|e| Error::other(e.to_string()))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
    }
    Ok(hex(&h.finalize()))
}

/// Copies a Nintendo 64 cartridge to `h` in the order its .z64 form has: a .v64 file has each pair
/// of bytes swapped, and a .n64 file each group of four reversed. The first byte of the header
/// says which it is.
fn n64_big_endian(h: &mut Md5, r: &mut dyn Read, head: &[u8]) -> io::Result<()> {
    let mode = match head.first() {
        Some(0x37) => 2,
        Some(0x40) => 4,
        _ => 0,
    };
    let mut buf = vec![0u8; 64 << 10];
    if mode == 0 {
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            h.update(&buf[..n]);
        }
    }
    loop {
        let n = read_full(r, &mut buf)?;
        if n > 0 {
            let chunk = &mut buf[..n];
            let mut i = 0;
            while i + mode <= chunk.len() {
                if mode == 2 {
                    chunk.swap(i, i + 1);
                } else {
                    chunk.swap(i, i + 3);
                    chunk.swap(i + 1, i + 2);
                }
                i += mode;
            }
            h.update(&*chunk);
        }
        if n < buf.len() {
            return Ok(());
        }
    }
}
