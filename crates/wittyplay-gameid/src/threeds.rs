// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! 3DS files. This only ever reads the plain headers that say what a file is. Nothing here decrypts anything
//! or goes looking for keys.
//!
//! There are two layers of encryption, each with its own proof:
//!
//! - An install package (`.cia`) marks each of its contents as encrypted or not in its table of contents. When
//!   it's encrypted, the program inside doesn't start with "NCCH" where it should, because those bytes are
//!   scrambled too. Bytes count for more than the mark: "NCCH" where it belongs can't happen by accident.
//! - A program marks itself as unencrypted with its NoCrypto flag. Some tools decrypt a program without
//!   setting that flag; its extended header then reads plainly, and its jump id matches the program's own id,
//!   which is how 3DS emulators tell. That counts as unencrypted too.

use crate::{Finding, Kind, ReadAt, at, be16, be32, clean, le16, le32, le64, title_if};

const NCCH_MAGIC_AT: i64 = 0x100;
const NCCH_FLAGS_AT: i64 = 0x188;
const NCCH_NO_CRYPT: u8 = 0x04;
const NCCH_NEW_3DS: u8 = 0x02; // platform byte, flags[4]
const NCCH_EXH_SIZE: i64 = 0x180;
const NCCH_PROG_ID: i64 = 0x118;
const NCCH_EXH_AT: i64 = 0x200;
const EXH_JUMP_ID: i64 = 0x1C8; // in the extended header's system info
const MEDIA_UNIT: i64 = 0x200;

// CIA title types: the high half of a title id says what sort of thing it is.
const CIA_APPLICATION: u32 = 0x0004_0000;
const CIA_UPDATE: u32 = 0x0004_000E;
const CIA_DLC: u32 = 0x0004_008C;
const CIA_DEMO: u32 = 0x0004_0002;

pub(crate) fn sniff_3ds(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    if size < 0x200 {
        return None;
    }
    if let Some(magic) = at(r, NCCH_MAGIC_AT, 4) {
        match &magic[..] {
            b"NCSD" => return Some(sniff_ncsd(r, size)),
            b"NCCH" => return Some(sniff_ncch(r, 0)),
            _ => {}
        }
    }
    if let Some(h) = at(r, 0, 4) {
        if &h[..] == b"3DSX" {
            return Some(Finding::of("3ds", Kind::Game, "It's a 3DS homebrew program."));
        }
        if le32(&h) == 0x2020 {
            return sniff_cia(r, size);
        }
    }
    None
}

fn sniff_ncsd(r: &dyn ReadAt, size: i64) -> Finding {
    let f = Finding::of("3ds", Kind::Game, "It's a 3DS game card image.");
    let Some(table) = at(r, 0x120, 8) else { return f };
    let off = i64::from(le32(&table)) * MEDIA_UNIT;
    let n = i64::from(le32(&table[4..])) * MEDIA_UNIT;
    if off <= 0 || n <= 0 || off + n > size {
        return f;
    }
    let mut inner = sniff_ncch(r, off);
    inner.proof = format!("It's a 3DS game card image. {}", inner.proof);
    inner
}

fn sniff_ncch(r: &dyn ReadAt, off: i64) -> Finding {
    let mut f = Finding::of("3ds", Kind::Game, "");
    let b = at(r, off + NCCH_MAGIC_AT, 0x90);
    let Some(b) = b.filter(|b| &b[..4] == b"NCCH") else {
        f.encrypted = true;
        f.proof = "Its program is scrambled: there's no NCCH mark where one belongs.".into();
        return f;
    };
    let Some(flags) = at(r, off + NCCH_FLAGS_AT, 8) else {
        f.proof = "It's a 3DS program, cut short.".into();
        return f;
    };
    f.serial = clean(&b[0x50..0x60]);
    f.new_only = flags[4] & NCCH_NEW_3DS != 0;
    f.encrypted = flags[7] & NCCH_NO_CRYPT == 0;
    if f.encrypted && plain_exheader(r, off) {
        f.encrypted = false;
        f.proof = "Its program has no NoCrypto flag, but its extended header reads plainly (its jump id is the program's own id), so it was decrypted without the flag being set.".into();
        return f;
    }
    if f.encrypted {
        f.proof = format!("Its program doesn't have the NoCrypto flag (flags byte 7 is {:#04x}), so it's encrypted.", flags[7]);
    } else {
        f.proof = "Its program has the NoCrypto flag, so it isn't encrypted.".into();
    }
    f
}

/// Says a program's extended header is readable as it stands: its jump id matches the program id (the low half,
/// as emulators allow for merged updates). Encrypted bytes match by chance one time in four billion; a zero id
/// never counts.
fn plain_exheader(r: &dyn ReadAt, off: i64) -> bool {
    let (Some(size), Some(prog), Some(jump)) =
        (at(r, off + NCCH_EXH_SIZE, 4), at(r, off + NCCH_PROG_ID, 8), at(r, off + NCCH_EXH_AT + EXH_JUMP_ID, 8))
    else {
        return false;
    };
    if le32(&size) == 0 {
        return false;
    }
    let p = le32(&prog);
    p != 0 && p == le32(&jump)
}

pub(crate) fn align64(n: i64) -> i64 {
    (n + 63) & !63
}

/// Reads a fixed field of UTF-16 text, keeping what can be shown.
pub(crate) fn utf16_title(b: &[u8]) -> String {
    let mut out = Vec::with_capacity(b.len() / 2);
    for pair in b.as_chunks::<2>().0 {
        let c = le16(pair);
        if c == 0 {
            break;
        }
        out.push(if (0x20..0x7f).contains(&c) { c as u8 } else { b' ' });
    }
    title_if(clean(&out))
}

fn hex_bytes(b: &Option<Vec<u8>>) -> String {
    b.as_deref().unwrap_or(&[]).iter().map(|c| format!("{c:02x}")).collect::<Vec<_>>().join(" ")
}

/// Reads an install package: a header giving the size of each part, then certificates, a ticket, a table of
/// contents, and the contents themselves.
fn sniff_cia(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    let h = at(r, 0, 0x20)?;
    let (cert_len, tik_len, tmd_len) = (i64::from(le32(&h[8..])), i64::from(le32(&h[12..])), i64::from(le32(&h[16..])));
    let content_len = le64(&h[24..]) as i64;
    let tmd = align64(align64(align64(0x2020) + cert_len) + tik_len);
    let contents = align64(tmd + tmd_len);
    if tmd_len <= 0 || cert_len < 0 || tik_len < 0 || content_len <= 0 || contents >= size || content_len > size - contents {
        return None;
    }
    let sig = at(r, tmd, 4)?;
    let skip: i64 = match be32(&sig) {
        0x10000 | 0x10003 => 4 + 0x200 + 0x3C,
        0x10001 | 0x10004 => 4 + 0x100 + 0x3C,
        0x10002 | 0x10005 => 4 + 0x3C + 0x40,
        _ => return None,
    };
    let head = at(r, tmd + skip, 0xC4);
    let rec = at(r, tmd + skip + 0xC4 + 64 * 0x24, 0x30);
    let (head, rec) = (head?, rec?);
    let kind = match be32(&head[0x4C..]) {
        CIA_APPLICATION | CIA_DEMO => Kind::Game,
        CIA_UPDATE => Kind::Update,
        CIA_DLC => Kind::Dlc,
        _ => Kind::Utility,
    };
    let flagged = be16(&rec[6..]) & 1 != 0;
    let mut inner = sniff_ncch(r, contents);
    // The mark on the bytes themselves settles it: a package flagged as encrypted whose program is readable
    // isn't encrypted, and one marked clear whose program is scrambled is.
    let magic = at(r, contents + NCCH_MAGIC_AT, 4);
    let readable = magic.as_deref() == Some(b"NCCH");
    inner.kind = kind;
    inner.console = "3ds".into();
    if !readable && flagged {
        inner.encrypted = true;
        inner.proof = format!(
            "It's a 3DS install package whose contents are marked encrypted, and its program is scrambled: the bytes where NCCH belongs are {}.",
            hex_bytes(&magic)
        );
    } else if !readable {
        inner.encrypted = true;
        inner.proof =
            format!("It's a 3DS install package whose program is scrambled: the bytes where NCCH belongs are {}.", hex_bytes(&magic));
    } else {
        inner.proof = format!("It's a 3DS install package. {}", inner.proof);
    }
    // A package carries its icon and title in the open, after its contents.
    if le32(&h[20..]) >= 0x400 + 0x36C0
        && let Some(name) = at(r, contents + content_len + 0x400, 0x300)
        && &name[..4] == b"SMDH"
    {
        inner.title = utf16_title(&name[8 + 0x200..][..0x80]); // the English one
    }
    match kind {
        Kind::Update => inner.proof.push_str(" Its title id marks it as an update for a game, not a game."),
        Kind::Dlc => inner.proof.push_str(" Its title id marks it as extra content for a game, not a game."),
        Kind::Utility => inner.proof.push_str(" Its title id marks it as system software, not a game."),
        _ => {}
    }
    Some(inner)
}
