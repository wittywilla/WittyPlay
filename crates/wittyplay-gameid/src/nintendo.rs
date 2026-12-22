// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! GameCube, Wii and Wii U files. GameCube and Wii discs start with the same header: a six-letter game id, a
//! magic number that says which of the two it is, and the game's name. Every compressed format Dolphin reads
//! keeps a copy of that header somewhere it can be found without decompressing the rest, so the same check
//! proves them all.
//!
//! Wii discs are encrypted, but with a key every copy of Dolphin has, and the header itself is in the clear: to
//! a person they're as playable as any disc. Wii U discs are encrypted with keys from the owner's own console,
//! which only a standalone emulator given those keys can use.

use std::io::Read;
use std::sync::LazyLock;

use flate2::read::ZlibDecoder;
use regex::bytes::Regex;

use crate::cartridge::cart_region;
use crate::compressed::MAX_COMPRESSED_BLOCK;
use crate::threeds::align64;
use crate::{Finding, GAMECUBE, Kind, ReadAt, WII, WII_U, at, be32, be64, clean, le32, le64, title_if};

const WII_MAGIC: u32 = 0x5D1C_9EA3; // at 0x18
const GC_MAGIC: u32 = 0xC233_9F3D; // at 0x1C
pub(crate) const GCZ_MAGIC: u32 = 0xB10B_C001; // little-endian, at 0
pub(crate) const WUX_MAGIC: u32 = 0x1099_D02E; // little-endian, at 4
const WUA_MAGIC: u32 = 0x169F_52D6; // the last four bytes of a Cemu archive
const WUA_FORMAT: u32 = 0x61BF_3A01; // the four before them: version 1
/// How much of a disc's header is read: its name ends well before.
pub(crate) const DISC_HEADER_LEN: usize = 0x400;

fn game_id(s: &[u8]) -> bool {
    s.len() == 6 && s.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn wad_code(s: &[u8]) -> bool {
    s.len() == 4 && s.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Reads a GameCube or Wii disc's header. `b` is its first bytes, at least 0x20 of them; the name is read from
/// what there is past that.
pub(crate) fn nintendo_disc(b: &[u8]) -> Option<Finding> {
    if b.len() < 0x20 {
        return None;
    }
    let mut f = if be32(&b[0x18..]) == WII_MAGIC {
        Finding::of(WII, Kind::Game, "It has the magic number of a Wii disc.")
    } else if be32(&b[0x1C..]) == GC_MAGIC {
        Finding::of(GAMECUBE, Kind::Game, "It has the magic number of a GameCube disc.")
    } else {
        return None;
    };
    if game_id(&b[..6]) {
        f.serial = String::from_utf8_lossy(&b[..6]).to_string();
        f.region = nintendo_region(b[3]).to_string();
    }
    if b.len() > 0x20 {
        f.title = title_if(clean(&b[0x20..b.len().min(DISC_HEADER_LEN)]));
    }
    Some(f)
}

/// Reads the region letter of a GameCube, Wii or Wii U game id. Most are the same as a cartridge's; discs added
/// a few for Europe and Australia.
pub(crate) fn nintendo_region(c: u8) -> &'static str {
    match c {
        b'U' => "Australia",
        b'X' | b'Y' | b'Z' | b'L' | b'M' => "Europe",
        b'W' => "Taiwan",
        _ => cart_region(c),
    }
}

/// Marks a finding as read from inside a compressed or packed image.
fn inside(mut f: Finding, what: &str) -> Finding {
    f.proof = format!("It's {what}. {}", f.proof);
    f
}

/// Reads Dolphin's `.ciso`: a block size, a map of which blocks are stored, and the stored blocks from 0x8000
/// on. A PSP `.cso` has a header size where the block size would be, which is never a power of two this big,
/// so the two can't mix up.
pub(crate) fn sniff_dolphin_ciso(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    let h = at(r, 0, 0x48)?;
    let block = le32(&h[4..]);
    if !(0x800..=1 << 26).contains(&block) || block & (block - 1) != 0 {
        return None;
    }
    if h[8..].iter().any(|&used| used > 1) {
        return None;
    }
    if h[8] != 1 || size <= 0x8000 {
        return None;
    }
    let b = at(r, 0x8000, (DISC_HEADER_LEN as i64).min(size - 0x8000) as usize);
    let f = nintendo_disc(b.as_deref().unwrap_or(&[]))?;
    Some(inside(f, "a compressed disc image (.ciso)"))
}

/// Reads Dolphin's `.gcz`: a table of where each block starts, then the blocks, each compressed on its own.
/// Only the first block is read, for the header.
pub(crate) fn sniff_gcz(r: &dyn ReadAt, size: i64) -> Finding {
    let bad = || Finding::proof_only("It starts like a compressed GameCube or Wii disc (.gcz), but its header makes no sense.");
    let Some(h) = at(r, 0, 0x20) else { return bad() };
    let (compressed, block, blocks) = (le64(&h[8..]), i64::from(le32(&h[0x18..])), i64::from(le32(&h[0x1C..])));
    if block <= 0 || block > MAX_COMPRESSED_BLOCK || blocks <= 0 || blocks > 1 << 24 {
        return bad();
    }
    let data_at = 0x20 + blocks * 12; // a pointer and a checksum for each block
    if data_at >= size {
        return bad();
    }
    let ptrs = if blocks == 1 { at(r, 0x20, 8) } else { at(r, 0x20, 16) };
    let Some(ptrs) = ptrs else { return bad() };
    const PLAIN_BIT: u64 = 1 << 63;
    let start = le64(&ptrs) & !PLAIN_BIT;
    let end = if blocks > 1 { le64(&ptrs[8..]) & !PLAIN_BIT } else { compressed };
    if end <= start || end - start > 2 * MAX_COMPRESSED_BLOCK as u64 || start as i64 > size - data_at {
        return bad();
    }
    let Some(raw) = at(r, data_at + start as i64, (end - start) as usize) else { return bad() };
    let out = if le64(&ptrs) & PLAIN_BIT == 0 {
        if !zlib_header_ok(&raw) {
            return bad();
        }
        let mut out = Vec::new();
        // A stream that breaks after its first bytes still gives what it had.
        let _ = ZlibDecoder::new(&raw[..]).take(DISC_HEADER_LEN as u64).read_to_end(&mut out);
        out
    } else {
        raw
    };
    match nintendo_disc(&out) {
        Some(f) => inside(f, "a compressed disc image (.gcz)"),
        None => Finding::proof_only("It's a compressed GameCube or Wii disc image (.gcz), but the disc inside has no header."),
    }
}

/// Whether a zlib stream starts with a header a reader will accept: deflate, a window no bigger than 32 KB,
/// the check bits right, and no preset dictionary.
fn zlib_header_ok(b: &[u8]) -> bool {
    b.len() >= 2 && b[0] & 0x0F == 8 && b[0] >> 4 <= 7 && (u16::from(b[0]) << 8 | u16::from(b[1])) % 31 == 0 && b[1] & 0x20 == 0
}

/// Reads a `.wia` or `.rvz`. Its second header keeps the disc's first 0x80 bytes as they are, uncompressed, at
/// 0x58, and says itself whether the disc is a GameCube's or a Wii's.
pub(crate) fn sniff_wia(r: &dyn ReadAt, head: &[u8]) -> Finding {
    let what = if head.starts_with(b"RVZ") { "a compressed disc image (.rvz)" } else { "a compressed disc image (.wia)" };
    let Some(b) = at(r, 0x48, 0x10 + 0x80) else {
        return Finding::proof_only(format!("It starts like {what}, but it's cut short."));
    };
    if let Some(f) = nintendo_disc(&b[0x10..]) {
        return inside(f, what);
    }
    match be32(&b) {
        1 => Finding::of(GAMECUBE, Kind::Game, format!("It's {what} that says it holds a GameCube disc.")),
        2 => Finding::of(WII, Kind::Game, format!("It's {what} that says it holds a Wii disc.")),
        _ => Finding::proof_only(format!("It's {what}, with nothing in it that says which console it's for.")),
    }
}

/// Reads a `.wbfs`, the format Wii loaders keep games in. Its first sector says how big its sectors are; the
/// second holds a copy of the first game's disc header.
pub(crate) fn sniff_wbfs(r: &dyn ReadAt) -> Finding {
    let Some(h) = at(r, 0, 16) else {
        return Finding::proof_only("It starts like a Wii game (.wbfs), but it's cut short.");
    };
    let shift = h[8];
    if !(9..=16).contains(&shift) {
        return Finding::proof_only("It starts like a Wii game (.wbfs), but its header makes no sense.");
    }
    if h[12] == 0 {
        return Finding::of("", Kind::Other, "It's an empty Wii game container (.wbfs).");
    }
    if let Some(b) = at(r, 1 << shift, 0x100)
        && let Some(f) = nintendo_disc(&b)
    {
        return inside(f, "a Wii game container (.wbfs)");
    }
    Finding::proof_only("It's a Wii game container (.wbfs), but the game's header in it makes no sense.")
}

/// Reads a GameCube or Wii program (`.dol`), which homebrew comes as. Its header is nothing but where each of
/// its sections goes, so what proves one is that every section fits in the file and loads into the console's
/// memory. Programs that load into the Wii's second bank of memory are Wii programs; the rest run on either.
pub(crate) fn sniff_dol(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    if !(0x200..=64 << 20).contains(&size) {
        return None;
    }
    let h = at(r, 0, 0x100)?;
    if h[0xE4..].iter().any(|&c| c != 0) {
        return None;
    }
    let in_mem1 = |a: u32| (0x8000_0000..0x8180_0000).contains(&a);
    let in_mem2 = |a: u32| (0x9000_0000..0x9400_0000).contains(&a);
    let entry = be32(&h[0xE0..]);
    let (mut wii, mut text, mut entry_found) = (false, 0, false);
    for i in 0..18 {
        let (off, addr, n) = (be32(&h[i * 4..]), be32(&h[0x48 + i * 4..]), be32(&h[0x90 + i * 4..]));
        if n == 0 {
            continue;
        }
        if off < 0x100
            || i64::from(off) + i64::from(n) > size
            || !(in_mem1(addr) || in_mem2(addr))
            || u64::from(addr) + u64::from(n) > 0x9400_0000
        {
            return None;
        }
        wii = wii || in_mem2(addr);
        if i < 7 {
            text += 1;
            entry_found = entry_found || (entry >= addr && entry < addr + n);
        }
    }
    if text == 0 || !entry_found {
        return None;
    }
    if wii {
        return Some(Finding::of(WII, Kind::Game, "It's a Wii program (.dol): its sections fit the file and load into the Wii's memory."));
    }
    Some(Finding::of(
        GAMECUBE,
        Kind::Game,
        "It's a GameCube program (.dol): its sections fit the file and load into the console's memory. Wii homebrew comes like this too.",
    ))
}

/// Reads a Wii install package (`.wad`), as WiiWare and Virtual Console games come. Its header gives the size
/// of each part; the title's id, in the part after the ticket, says what sort of title it is and, for a game,
/// its four-letter code.
pub(crate) fn sniff_wad(r: &dyn ReadAt, size: i64, head: &[u8]) -> Option<Finding> {
    if head.len() < 0x20 {
        return None;
    }
    if be32(head) != 0x20 || !(&head[4..6] == b"Is" || &head[4..6] == b"ib") {
        return None;
    }
    let (certs, crl, tik, tmd) =
        (i64::from(be32(&head[8..])), i64::from(be32(&head[0x0C..])), i64::from(be32(&head[0x10..])), i64::from(be32(&head[0x14..])));
    if !(0x100..=0x10000).contains(&certs) || crl > 0x10000 || tik != 0x2A4 || !(0x1E4..=0x10000).contains(&tmd) {
        return None;
    }
    let mut f = Finding::of(WII, Kind::Game, "It's a Wii install package (.wad).");
    let tmd_at = align64(0x20) + align64(certs) + align64(crl) + align64(tik);
    if tmd_at + 0x194 > size {
        return Some(f);
    }
    let Some(id) = at(r, tmd_at + 0x18C, 8) else { return Some(f) };
    match be32(&id) {
        0x0001_0001 => {
            // channels: WiiWare and Virtual Console
            if wad_code(&id[4..]) {
                f.serial = String::from_utf8_lossy(&id[4..]).to_string();
                f.region = nintendo_region(id[7]).to_string();
            }
        }
        0x0001_0005 => {
            f.kind = Kind::Dlc;
            f.proof = "It's a Wii install package of extra content for a game, not a game.".into();
        }
        _ => {
            f.kind = Kind::Utility;
            f.proof = "It's a Wii install package of system software, not a game.".into();
        }
    }
    Some(f)
}

static WII_U_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^WUP-[A-Z]-([A-Z0-9]{4})").expect("wii u code pattern"));

/// Recognises a Wii U disc image (`.wud`), which starts with its product code, and a Wii U program (`.rpx` or
/// `.rpl`), an ELF file marked with Cafe OS's ABI.
pub(crate) fn sniff_wii_u(head: &[u8]) -> Option<Finding> {
    if let Some(m) = WII_U_CODE.captures(head) {
        let code = String::from_utf8_lossy(&m[1]).to_string();
        let mut f = Finding::of(
            WII_U,
            Kind::Game,
            format!(
                "It's a Wii U disc image, {}. Its contents are encrypted with keys from a Wii U console, so it plays in a standalone emulator given the keys from your own console.",
                String::from_utf8_lossy(&head[..10])
            ),
        );
        f.region = nintendo_region(code.as_bytes()[3]).to_string();
        f.serial = code;
        f.encrypted = true;
        f.needs_keys = true;
        return Some(f);
    }
    if head.len() >= 0x14 && head.starts_with(b"\x7fELF\x01\x02\x01") && head[7] == 0xCA && head[8] == 0xFE {
        return Some(Finding::of(WII_U, Kind::Game, "It's a Wii U program (.rpx): its header carries the Wii U's own mark."));
    }
    None
}

/// Reads a compressed Wii U disc image (`.wux`): a header, a table of which stored sector each disc sector is,
/// then the sectors. The disc's first sector is found through the table, for its product code.
pub(crate) fn sniff_wux(r: &dyn ReadAt, size: i64) -> Finding {
    let mut f = Finding::of(
        WII_U,
        Kind::Game,
        "It's a compressed Wii U disc image (.wux). Its contents are encrypted with keys from a Wii U console, so it plays in a standalone emulator given the keys from your own console.",
    );
    f.encrypted = true;
    f.needs_keys = true;
    let Some(h) = at(r, 0, 0x24) else { return f };
    let (sector, disc) = (i64::from(le32(&h[8..])), le64(&h[0x10..]) as i64);
    if !(0x100..=1 << 20).contains(&sector) || sector & (sector - 1) != 0 || disc <= 0 || disc > 1 << 40 {
        return f;
    }
    let n = (disc + sector - 1) / sector;
    let data = (0x20 + n * 4 + sector - 1) & !(sector - 1);
    let first = i64::from(le32(&h[0x20..]));
    if first >= n || data + first * sector >= size {
        return f;
    }
    if let Some(b) = at(r, data + first * sector, 16)
        && let Some(m) = WII_U_CODE.captures(&b)
    {
        f.serial = String::from_utf8_lossy(&m[1]).to_string();
        f.region = nintendo_region(f.serial.as_bytes()[3]).to_string();
    }
    f
}

/// Recognises a Cemu archive (`.wua`), which holds a Wii U game already decrypted. It's marked at its very end.
pub(crate) fn sniff_wua(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    if size < 0x90 {
        return None;
    }
    let t = at(r, size - 16, 16)?;
    if be32(&t[12..]) != WUA_MAGIC || be32(&t[8..]) != WUA_FORMAT || be64(&t) as i64 != size {
        return None;
    }
    Some(Finding::of(WII_U, Kind::Game, "It's a Cemu archive (.wua) of a Wii U game, which is kept decrypted."))
}
