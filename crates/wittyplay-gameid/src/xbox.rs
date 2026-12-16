// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Xbox discs use a file system of their own, which marks itself 64 KB in. A copy of the whole disc (a redump
//! image) has a video partition first, and the game's file system after it at a fixed place. The game is
//! default.xbe, a program whose certificate names it and gives its title id, from which the product code comes.

use crate::threeds::utf16_title;
use crate::{Finding, Kind, ReadAt, XBOX, at, le16, le32};

const XBOX_MARK: &[u8] = b"MICROSOFT*XBOX*MEDIA";
const XBOX_VOLUME_AT: i64 = 0x10000;
/// Where the game partition starts in a full disc image.
const XBOX_REDUMP_GAME: i64 = 0x1830_0000;
const XBE_HEADER_LEN: usize = 0x178;
const XBE_CERT_LEN: usize = 0xA4;
const XBOX_SECTOR: i64 = 2048;

/// Says whether this is an Xbox disc, plain (`.xiso`) or whole.
pub(crate) fn sniff_xiso(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    for base in [0, XBOX_REDUMP_GAME] {
        if base > 0 && size < base + XBOX_VOLUME_AT + XBOX_SECTOR {
            continue;
        }
        let Some(v) = at(r, base + XBOX_VOLUME_AT, 0x20) else { continue };
        if !v.starts_with(XBOX_MARK) {
            continue;
        }
        let mut f = Finding::of(XBOX, Kind::Game, "It has the volume mark of an Xbox disc.");
        if base > 0 {
            f.proof = "It has the volume mark of an Xbox disc, after the disc's video partition.".into();
        }
        if let Some(xbe) = xbox_find(r, base, i64::from(le32(&v[0x14..])), i64::from(le32(&v[0x18..])), "DEFAULT.XBE")
            && let Some((t, serial, region)) = read_xbe(r, base + xbe * XBOX_SECTOR, size)
        {
            (f.title, f.serial, f.region) = (t, serial, region);
        }
        return Some(f);
    }
    None
}

/// Looks for a file in an Xbox disc's top folder. A folder is a sorted tree: each entry points left and right,
/// in steps of four bytes, to names before and after it.
fn xbox_find(r: &dyn ReadAt, base: i64, sector: i64, length: i64, want: &str) -> Option<i64> {
    if sector <= 0 || length <= 0 || sector > 1 << 22 {
        return None;
    }
    let dir = at(r, base + sector * XBOX_SECTOR, length.min(8 << 10) as usize)?;
    let mut p = 0usize;
    for _ in 0..256 {
        if p + 14 > dir.len() {
            return None;
        }
        let n = usize::from(dir[p + 13]);
        if n == 0 || p + 14 + n > dir.len() {
            return None;
        }
        let name = String::from_utf8_lossy(&dir[p + 14..p + 14 + n]).to_uppercase();
        let next = if name == want {
            return Some(i64::from(le32(&dir[p + 4..])));
        } else if want < name.as_str() {
            le16(&dir[p..])
        } else {
            le16(&dir[p + 2..])
        };
        if next == 0 || next == 0xFFFF {
            return None;
        }
        p = usize::from(next) * 4;
    }
    None
}

/// Reads an Xbox program's certificate: its title, product code and regions.
fn read_xbe(r: &dyn ReadAt, off: i64, size: i64) -> Option<(String, String, String)> {
    let h = at(r, off, XBE_HEADER_LEN)?;
    if !h.starts_with(b"XBEH") {
        return None;
    }
    let (base, cert) = (le32(&h[0x104..]), le32(&h[0x118..]));
    if cert < base
        || (cert - base) < XBE_HEADER_LEN as u32
        || cert - base > 0x10000
        || off + i64::from(cert - base) + XBE_CERT_LEN as i64 > size
    {
        return None;
    }
    let c = at(r, off + i64::from(cert - base), XBE_CERT_LEN)?;
    let title = utf16_title(&c[0x0C..0x0C + 0x50]);
    let id = le32(&c[0x08..]);
    let (a, b) = ((id >> 24) as u8, (id >> 16) as u8);
    let serial =
        if is_code_letter(a) && is_code_letter(b) { format!("{}{}-{:03}", a as char, b as char, id & 0xFFFF) } else { String::new() };
    let region = match le32(&c[0xA0..]) & 7 {
        1 => "USA",
        2 => "Japan",
        4 => "Europe",
        7 => "World",
        _ => "",
    };
    Some((title, serial, region.to_string()))
}

fn is_code_letter(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

/// Reads a loose Xbox program, as a game kept as a folder or homebrew comes.
pub(crate) fn sniff_xbe(r: &dyn ReadAt, size: i64) -> Finding {
    let mut f = Finding::of(XBOX, Kind::Game, "It's an Xbox program (.xbe).");
    if let Some((t, serial, region)) = read_xbe(r, 0, size) {
        (f.title, f.serial, f.region) = (t, serial, region);
    }
    f
}
