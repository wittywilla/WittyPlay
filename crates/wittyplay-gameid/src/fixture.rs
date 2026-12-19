// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Makes tiny files for tests that have the headers real games have and nothing else: no game's code or data,
//! only the marks the checks in this crate look for. Everything here is written byte by byte, so no game is
//! ever in this repository.
//!
//! Other crates (the scanner, the API) use it in their tests through the `fixture` feature.

use std::collections::BTreeMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};

use crate::ReadAt;

/// Copies as much of `src` as fits at the start of `dst`.
fn put(dst: &mut [u8], src: &[u8]) {
    let n = src.len().min(dst.len());
    dst[..n].copy_from_slice(&src[..n]);
}

fn p16le(b: &mut [u8], v: u16) {
    put(b, &v.to_le_bytes());
}
fn p32le(b: &mut [u8], v: u32) {
    put(b, &v.to_le_bytes());
}
fn p64le(b: &mut [u8], v: u64) {
    put(b, &v.to_le_bytes());
}
fn p16be(b: &mut [u8], v: u16) {
    put(b, &v.to_be_bytes());
}
fn p32be(b: &mut [u8], v: u32) {
    put(b, &v.to_be_bytes());
}
fn p64be(b: &mut [u8], v: u64) {
    put(b, &v.to_be_bytes());
}

fn pad(mut b: Vec<u8>, n: usize) -> Vec<u8> {
    if b.len() < n {
        b.resize(n, 0);
    }
    b
}

/// An iNES file.
pub fn nes() -> Vec<u8> {
    let mut b = vec![0u8; 16 + (16 << 10) + (8 << 10)];
    put(&mut b, b"NES\x1a\x01\x01");
    b
}

/// A LoROM cartridge with a good checksum pair.
pub fn snes(title: &str) -> Vec<u8> {
    let mut b = vec![0u8; 64 << 10];
    let h = &mut b[0x7FB0..];
    put(&mut h[0x10..0x25], title.as_bytes());
    h[0x25] = 0x20; // LoROM
    h[0x27] = 8;
    h[0x29] = 1;
    p16le(&mut h[0x2C..], 0x1234 ^ 0xFFFF);
    p16le(&mut h[0x2E..], 0x1234);
    p16le(&mut h[0x4C..], 0x8000);
    b
}

/// A Nintendo 64 cartridge in big-endian order.
pub fn n64(title: &str, code: &str) -> Vec<u8> {
    let mut b = vec![0u8; 1 << 20];
    put(&mut b, &[0x80, 0x37, 0x12, 0x40]);
    put(&mut b[0x20..], title.as_bytes());
    put(&mut b[0x3B..], code.as_bytes());
    b
}

/// The same in the byte-swapped `.v64` order.
pub fn n64_swapped(title: &str, code: &str) -> Vec<u8> {
    let mut b = n64(title, code);
    for pair in b.as_chunks_mut::<2>().0 {
        pair.swap(0, 1);
    }
    b
}

const GB_LOGO: [u8; 16] = [0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0C, 0x00, 0x0D];

/// A Game Boy cartridge.
pub fn gb(title: &str) -> Vec<u8> {
    let mut b = vec![0u8; 32 << 10];
    put(&mut b[0x104..], &GB_LOGO);
    put(&mut b[0x134..], title.as_bytes());
    b
}

/// A Game Boy Advance cartridge.
pub fn gba(title: &str, code: &str) -> Vec<u8> {
    let mut b = vec![0u8; 1 << 20];
    put(&mut b[4..], &[0x24, 0xFF, 0xAE, 0x51]);
    put(&mut b[0xA0..], title.as_bytes());
    put(&mut b[0xAC..], code.as_bytes());
    b[0xB2] = 0x96;
    b
}

/// A DS cartridge.
pub fn nds(title: &str, code: &str) -> Vec<u8> {
    let mut b = vec![0u8; 1 << 20];
    put(&mut b, title.as_bytes());
    put(&mut b[0x0C..], code.as_bytes());
    put(&mut b[0xC0..], &[0x24, 0xFF, 0xAE, 0x51]);
    p16le(&mut b[0x15C..], 0xCF56);
    b
}

/// A Mega Drive cartridge.
pub fn mega_drive(title: &str, serial: &str) -> Vec<u8> {
    let mut b = vec![0u8; 128 << 10];
    put(&mut b[0x100..], b"SEGA MEGA DRIVE ");
    put(&mut b[0x150..], title.as_bytes());
    put(&mut b[0x180..], serial.as_bytes());
    b
}

/// A Master System or, with `game_gear`, Game Gear cartridge.
pub fn master_system(game_gear: bool) -> Vec<u8> {
    let mut b = vec![0u8; 32 << 10];
    put(&mut b[0x7FF0..], b"TMR SEGA");
    b[0x7FFF] = if game_gear { 0x6C } else { 0x4C };
    b
}

/// A plain 2048-byte sector's offset.
fn sector(n: usize) -> usize {
    n * 2048
}

fn dir_record(name: &str, lba: u32, size: u32, dir: bool) -> Vec<u8> {
    let mut n = 33 + name.len();
    if n % 2 == 1 {
        n += 1;
    }
    let mut r = vec![0u8; n];
    r[0] = n as u8;
    p32le(&mut r[2..], lba);
    p32be(&mut r[6..], lba);
    p32le(&mut r[10..], size);
    p32be(&mut r[14..], size);
    if dir {
        r[25] = 2;
    }
    r[32] = name.len() as u8;
    put(&mut r[33..], name.as_bytes());
    r
}

/// One file on a fixture disc.
#[derive(Debug, Clone)]
pub struct DiscFile {
    /// Its name in the root folder, without the `;1`.
    pub name: String,
    /// What's in it.
    pub data: Vec<u8>,
}

impl DiscFile {
    /// A file of that name holding that.
    pub fn new(name: &str, data: &[u8]) -> DiscFile {
        DiscFile { name: name.to_string(), data: data.to_vec() }
    }
}

/// An ISO 9660 image with a system id and some files in its root folder.
pub fn iso(system: &str, files: &[DiscFile]) -> Vec<u8> {
    let total = 24 + files.len() * 2;
    let mut b = vec![0u8; sector(total)];
    let pvd = &mut b[sector(16)..sector(17)];
    pvd[0] = 1;
    put(&mut pvd[1..], b"CD001");
    pvd[6] = 1;
    let mut sys = pad(system.as_bytes().to_vec(), 32);
    for c in sys.iter_mut() {
        if *c == 0 {
            *c = b' ';
        }
    }
    put(&mut pvd[8..], &sys);
    put(&mut pvd[156..], &dir_record("\x00", 18, 2048, true));
    let mut root = Vec::new();
    root.extend(dir_record("\x00", 18, 2048, true));
    root.extend(dir_record("\x01", 18, 2048, true));
    let mut lba = 20u32;
    for f in files {
        root.extend(dir_record(&format!("{};1", f.name), lba, f.data.len() as u32, false));
        put(&mut b[sector(lba as usize)..], &f.data);
        lba += 2;
    }
    put(&mut b[sector(18)..], &root);
    b
}

/// A PlayStation disc.
pub fn ps1(serial: &str) -> Vec<u8> {
    iso(
        "PLAYSTATION",
        &[DiscFile::new("SYSTEM.CNF", format!("BOOT = cdrom:\\{serial};1\r\nTCB = 4\r\nEVENT = 10\r\nSTACK = 801FFFF0\r\n").as_bytes())],
    )
}

/// A PlayStation 2 disc.
pub fn ps2(serial: &str) -> Vec<u8> {
    iso("PLAYSTATION", &[DiscFile::new("SYSTEM.CNF", format!("BOOT2 = cdrom0:\\{serial};1\r\nVER = 1.00\r\nVMODE = NTSC\r\n").as_bytes())])
}

/// Makes a raw image out of a plain one: each 2048-byte sector gets a 16-byte header (mode 1 style) and the
/// rest of a 2352-byte frame.
pub fn raw(plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in plain.chunks(2048) {
        let mut f = vec![0u8; 2352];
        f[15] = 1;
        put(&mut f[16..], chunk);
        out.extend(f);
    }
    out
}

/// A PARAM.SFO of text values.
pub fn sfo(values: &[(&str, &str)]) -> Vec<u8> {
    let (mut keys, mut data, mut table) = (Vec::new(), Vec::new(), Vec::new());
    for (k, v) in values {
        let mut rec = [0u8; 16];
        p16le(&mut rec, keys.len() as u16);
        p16le(&mut rec[2..], 0x0204);
        p32le(&mut rec[4..], v.len() as u32 + 1);
        p32le(&mut rec[8..], v.len() as u32 + 1);
        p32le(&mut rec[12..], data.len() as u32);
        table.extend(rec);
        keys.extend(k.bytes().chain([0]));
        data.extend(v.bytes().chain([0]));
    }
    let mut h = vec![0u8; 20];
    put(&mut h, b"\x00PSF");
    h[4] = 1;
    h[5] = 1;
    p32le(&mut h[8..], 20 + table.len() as u32);
    p32le(&mut h[12..], 20 + (table.len() + keys.len()) as u32);
    p32le(&mut h[16..], values.len() as u32);
    [h, table, keys, data].concat()
}

/// A PSP disc. The PSP_GAME folder holds a PARAM.SFO.
pub fn psp(title: &str, id: &str) -> Vec<u8> {
    let sfo = sfo(&[("TITLE", title), ("DISC_ID", id), ("CATEGORY", "UG")]);
    let mut b = vec![0u8; sector(40)];
    let pvd = &mut b[sector(16)..sector(17)];
    pvd[0] = 1;
    put(&mut pvd[1..], b"CD001");
    pvd[6] = 1;
    put(&mut pvd[8..], b"PSP GAME");
    put(&mut pvd[156..], &dir_record("\x00", 18, 2048, true));
    let root = [dir_record("\x00", 18, 2048, true), dir_record("\x01", 18, 2048, true), dir_record("PSP_GAME", 20, 2048, true)].concat();
    put(&mut b[sector(18)..], &root);
    let sub =
        [dir_record("\x00", 20, 2048, true), dir_record("\x01", 18, 2048, true), dir_record("PARAM.SFO;1", 22, sfo.len() as u32, false)]
            .concat();
    put(&mut b[sector(20)..], &sub);
    put(&mut b[sector(22)..], &sfo);
    b
}

/// A PSP eboot holding only a PARAM.SFO of the given category (`MG` for a program on a memory stick, as
/// homebrew is).
pub fn pbp(title: &str, id: &str, category: &str) -> Vec<u8> {
    let sfo = sfo(&[("TITLE", title), ("DISC_ID", id), ("CATEGORY", category)]);
    let mut h = vec![0u8; 40];
    put(&mut h, b"\x00PBP");
    h[5] = 1;
    for i in 0..8 {
        // the eight parts: the SFO, then seven empty ones at its end
        let at = if i > 0 { 40 + sfo.len() } else { 40 };
        p32le(&mut h[8 + 4 * i..], at as u32);
    }
    [h, sfo].concat()
}

/// Compresses a disc the way a `.cso` does: raw deflate, block by block.
pub fn cso(plain: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 2048;
    let blocks = plain.len().div_ceil(BLOCK);
    let mut head = vec![0u8; 0x18];
    put(&mut head, b"CISO");
    p32le(&mut head[4..], 0x18);
    p64le(&mut head[8..], plain.len() as u64);
    p32le(&mut head[16..], BLOCK as u32);
    head[20] = 1;
    let mut index = vec![0u8; (blocks + 1) * 4];
    let mut body = Vec::new();
    let at = head.len() + index.len();
    for i in 0..blocks {
        p32le(&mut index[i * 4..], (at + body.len()) as u32);
        let mut w = DeflateEncoder::new(Vec::new(), Compression::default());
        w.write_all(&plain[i * BLOCK..((i + 1) * BLOCK).min(plain.len())]).expect("deflate to memory");
        body.extend(w.finish().expect("deflate to memory"));
    }
    p32le(&mut index[blocks * 4..], (at + body.len()) as u32);
    [head, index, body].concat()
}

/// A disc whose first sector starts with a console's mark.
pub fn boot(mark: &str) -> Vec<u8> {
    let mut b = vec![0u8; 1 << 20];
    put(&mut b, mark.as_bytes());
    b
}

/// A 3DS program: plain, or marked as encrypted. `new_only` marks it for the New 3DS.
pub fn ncch(plain: bool, new_only: bool, size: usize) -> Vec<u8> {
    let mut b = vec![0u8; size];
    put(&mut b[0x100..], b"NCCH");
    put(&mut b[0x150..], b"CTR-P-TEST");
    if plain {
        b[0x18F] = 0x04;
    }
    b[0x18C] = if new_only { 2 } else { 1 };
    b
}

/// A program decrypted by a tool that left its NoCrypto flag unset: its extended header is plain, so its jump
/// id is the program id.
pub fn ncch_unflagged(size: usize) -> Vec<u8> {
    let mut b = ncch(false, false, size);
    p32le(&mut b[0x180..], 0x400);
    p64le(&mut b[0x118..], 0x0004_0000_0012_AB00);
    p64le(&mut b[0x200 + 0x1C8..], 0x0004_0000_0012_AB00);
    b
}

/// Stands for a program under a package's own encryption: it has no mark.
pub fn scrambled(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i.wrapping_mul(131).wrapping_add(7)) as u8).collect()
}

fn align64(n: usize) -> usize {
    (n + 63) & !63
}

/// Wraps a program in an install package. `flags` go in the table of contents, and `title_high` is the high
/// half of its title id.
pub fn cia(program: &[u8], flags: u16, title_high: u32) -> Vec<u8> {
    const CERT_LEN: usize = 0x100;
    const TIK_LEN: usize = 0x100;
    let sig_skip = 4 + 0x100 + 0x3C;
    let tmd_len = sig_skip + 0xC4 + 64 * 0x24 + 0x30;
    let mut h = vec![0u8; 0x2020];
    p32le(&mut h, 0x2020);
    p32le(&mut h[8..], CERT_LEN as u32);
    p32le(&mut h[12..], TIK_LEN as u32);
    p32le(&mut h[16..], tmd_len as u32);
    p64le(&mut h[24..], program.len() as u64);
    let tmd_at = align64(align64(align64(0x2020) + CERT_LEN) + TIK_LEN);
    let contents_at = align64(tmd_at + tmd_len);
    let mut out = vec![0u8; contents_at + program.len()];
    put(&mut out, &h);
    p32be(&mut out[tmd_at..], 0x10004);
    let head = tmd_at + sig_skip;
    p32be(&mut out[head + 0x4C..], title_high);
    p16be(&mut out[head + 0x9E..], 1);
    let rec = head + 0xC4 + 64 * 0x24;
    p16be(&mut out[rec + 6..], flags);
    p64be(&mut out[rec + 8..], program.len() as u64);
    put(&mut out[contents_at..], program);
    out
}

// Files for the consoles from the GameCube on. As with the rest, only the marks and headers are real;
// everything else is zeros.

/// The start of a GameCube disc, or with `wii` a Wii one.
pub fn nintendo_disc(id: &str, title: &str, wii: bool) -> Vec<u8> {
    let mut b = vec![0u8; 0x10000];
    put(&mut b, id.as_bytes());
    if wii {
        p32be(&mut b[0x18..], 0x5D1C_9EA3);
    } else {
        p32be(&mut b[0x1C..], 0xC233_9F3D);
    }
    put(&mut b[0x20..], title.as_bytes());
    b
}

/// Packs a disc the way Dolphin's `.ciso` does: every block stored.
pub fn dolphin_ciso(disc: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 0x8000;
    let mut b = vec![0u8; 0x8000];
    put(&mut b, b"CISO");
    p32le(&mut b[4..], BLOCK as u32);
    for i in 0..disc.len().div_ceil(BLOCK) {
        b[8 + i] = 1;
    }
    [b, disc.to_vec()].concat()
}

/// Compresses a disc the way Dolphin's `.gcz` does: one zlib stream per block.
pub fn gcz(disc: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 0x4000;
    let n = disc.len().div_ceil(BLOCK);
    let mut data = Vec::new();
    let mut ptrs = vec![0u8; n * 8];
    for i in 0..n {
        p64le(&mut ptrs[i * 8..], data.len() as u64);
        let mut w = ZlibEncoder::new(Vec::new(), Compression::default());
        w.write_all(&disc[i * BLOCK..((i + 1) * BLOCK).min(disc.len())]).expect("zlib to memory");
        data.extend(w.finish().expect("zlib to memory"));
    }
    let mut h = vec![0u8; 0x20];
    p32le(&mut h, 0xB10B_C001);
    p64le(&mut h[8..], data.len() as u64);
    p64le(&mut h[0x10..], disc.len() as u64);
    p32le(&mut h[0x18..], BLOCK as u32);
    p32le(&mut h[0x1C..], n as u32);
    [h, ptrs, vec![0u8; n * 4], data].concat() // the zeros are the checksums
}

/// The headers of a `.wia`, or with `rvz` a `.rvz`, holding a disc whose first bytes are `header`. `disc_type` is
/// 1 for a GameCube disc and 2 for a Wii one.
pub fn wia(header: &[u8], disc_type: u32, rvz: bool) -> Vec<u8> {
    let mut b = vec![0u8; 0x200];
    put(&mut b, if rvz { b"RVZ\x01" } else { b"WIA\x01" });
    p32be(&mut b[0x48..], disc_type);
    put(&mut b[0x58..0xD8], header);
    b
}

/// Puts a Wii disc's header into a `.wbfs` with 512-byte sectors.
pub fn wbfs(header: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 0x10000];
    put(&mut b, b"WBFS");
    (b[8], b[9], b[12]) = (9, 21, 1);
    put(&mut b[0x200..0x300], header);
    b
}

/// A GameCube program with one text section, or with `wii` one that loads into the Wii's second bank of memory.
pub fn dol(wii: bool) -> Vec<u8> {
    let mut b = vec![0u8; 0x1000];
    let addr: u32 = if wii { 0x9000_0000 } else { 0x8000_3100 };
    p32be(&mut b[0x00..], 0x100);
    p32be(&mut b[0x48..], addr);
    p32be(&mut b[0x90..], 0x800);
    p32be(&mut b[0xE0..], addr);
    b
}

/// A Wii install package whose title has this type (the high half of its id) and four-letter code.
pub fn wad(title_type: u32, code: &str) -> Vec<u8> {
    const CERTS: usize = 0xA00;
    const TIK: usize = 0x2A4;
    const TMD: usize = 0x208;
    let mut b = vec![0u8; 0x4000];
    p32be(&mut b, 0x20);
    put(&mut b[4..], b"Is");
    p32be(&mut b[8..], CERTS as u32);
    p32be(&mut b[0x10..], TIK as u32);
    p32be(&mut b[0x14..], TMD as u32);
    let tmd_at = 0x40 + CERTS + align64(TIK);
    p32be(&mut b[tmd_at + 0x18C..], title_type);
    put(&mut b[tmd_at + 0x190..], code.as_bytes());
    b
}

/// The start of a Wii U disc image.
pub fn wud(code: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x8000];
    put(&mut b, format!("WUP-P-{code}-0-00").as_bytes());
    b
}

/// Compresses that the way a `.wux` does, with the disc's first sector stored second.
pub fn wux(code: &str) -> Vec<u8> {
    const SECTOR: usize = 0x8000;
    let mut h = vec![0u8; SECTOR];
    put(&mut h, b"WUX0");
    p32le(&mut h[4..], 0x1099_D02E);
    p32le(&mut h[8..], SECTOR as u32);
    p64le(&mut h[0x10..], 2 * SECTOR as u64);
    p32le(&mut h[0x20..], 1); // disc sector 0 is stored sector 1
    p32le(&mut h[0x24..], 0);
    [h, vec![0u8; SECTOR], wud(code)].concat()
}

/// The header of a Wii U program.
pub fn rpx() -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    put(&mut b, b"\x7fELF\x01\x02\x01\xca\xfe");
    p16be(&mut b[0x10..], 0xFE01);
    b
}

/// An empty Cemu archive: only its footer.
pub fn wua() -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    let n = b.len();
    p64be(&mut b[n - 16..], n as u64);
    p32be(&mut b[n - 8..], 0x61BF_3A01);
    p32be(&mut b[n - 4..], 0x169F_52D6);
    b
}

/// A PlayStation 3 disc: PS3_DISC.SFB at the top, and PS3_GAME/PARAM.SFO.
pub fn ps3(title: &str, id: &str) -> Vec<u8> {
    let sfo = sfo(&[("TITLE", title), ("TITLE_ID", id), ("CATEGORY", "DG")]);
    let mut b = vec![0u8; sector(40)];
    let pvd = &mut b[sector(16)..sector(17)];
    pvd[0] = 1;
    put(&mut pvd[1..], b"CD001");
    pvd[6] = 1;
    put(&mut pvd[8..], b"PS3VOLUME");
    put(&mut pvd[156..], &dir_record("\x00", 18, 2048, true));
    let root = [
        dir_record("\x00", 18, 2048, true),
        dir_record("\x01", 18, 2048, true),
        dir_record("PS3_DISC.SFB;1", 24, 16, false),
        dir_record("PS3_GAME", 20, 2048, true),
    ]
    .concat();
    put(&mut b[sector(18)..], &root);
    let sub =
        [dir_record("\x00", 20, 2048, true), dir_record("\x01", 18, 2048, true), dir_record("PARAM.SFO;1", 22, sfo.len() as u32, false)]
            .concat();
    put(&mut b[sector(20)..], &sub);
    put(&mut b[sector(22)..], &sfo);
    put(&mut b[sector(24)..], b".SFB");
    b
}

/// The header of a PlayStation install package: `kind` 1 for a PS3's, 2 for a PSP's.
pub fn pkg(kind: u16, content_id: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    put(&mut b, b"\x7fPKG");
    p16be(&mut b[4..], 0x8000);
    p16be(&mut b[6..], kind);
    put(&mut b[0x30..], content_id.as_bytes());
    b
}

/// An Xbox disc whose top folder holds default.xbe, as the parts of it that aren't zeros, by offset. The game's
/// file system starts at `base`: 0 for an `.xiso`, or where a full disc image has it.
pub fn xiso(base: usize, title: &str, title_id: u32) -> BTreeMap<usize, Vec<u8>> {
    let mut vol = vec![0u8; 0x20];
    put(&mut vol, b"MICROSOFT*XBOX*MEDIA");
    p32le(&mut vol[0x14..], 40); // root folder's sector
    p32le(&mut vol[0x18..], 2048);
    let mut dir = vec![0xFFu8; 2048];
    // One other file sorts before it, so finding it takes a step right.
    let mut entry = |at: usize, right: u16, start: u32, name: &str| {
        p16le(&mut dir[at..], 0);
        p16le(&mut dir[at + 2..], right);
        p32le(&mut dir[at + 4..], start);
        p32le(&mut dir[at + 8..], 0x1000);
        dir[at + 12] = 0x20;
        dir[at + 13] = name.len() as u8;
        put(&mut dir[at + 14..], name.as_bytes());
    };
    entry(0, 8, 0, "Audio.dat"); // right points to byte 32
    entry(32, 0, 50, "default.xbe");
    BTreeMap::from([(base + 0x10000, vol), (base + 40 * 2048, dir), (base + 50 * 2048, xbe(title, title_id))])
}

/// An Xbox program with a certificate naming it.
pub fn xbe(title: &str, title_id: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x1000];
    put(&mut b, b"XBEH");
    p32le(&mut b[0x104..], 0x10000);
    p32le(&mut b[0x118..], 0x10000 + 0x180);
    let c = &mut b[0x180..];
    p32le(&mut c[0x08..], title_id);
    for (i, u) in title.encode_utf16().enumerate() {
        p16le(&mut c[0x0C + i * 2..], u);
    }
    p32le(&mut c[0xA0..], 1);
    b
}

/// A Switch install package listing these files.
pub fn nsp(names: &[&str]) -> Vec<u8> {
    let mut strs = Vec::new();
    let mut table = vec![0u8; names.len() * 24];
    for (i, n) in names.iter().enumerate() {
        p32le(&mut table[i * 24 + 16..], strs.len() as u32);
        strs.extend(n.bytes().chain([0]));
    }
    let mut h = vec![0u8; 16];
    put(&mut h, b"PFS0");
    p32le(&mut h[4..], names.len() as u32);
    p32le(&mut h[8..], strs.len() as u32);
    pad([h, table, strs].concat(), 0x1000)
}

/// The start of a Switch game card image.
pub fn xci() -> Vec<u8> {
    let mut b = vec![0u8; 0x1000];
    put(&mut b[0x100..], b"HEAD");
    b[0x10D] = 0xF8;
    b
}

/// A Switch homebrew program with its name in its assets.
pub fn nro(title: &str) -> Vec<u8> {
    const PROGRAM: usize = 0x1000;
    let mut b = vec![0u8; PROGRAM + 0x1000];
    put(&mut b[0x10..], b"NRO0");
    p32le(&mut b[0x18..], PROGRAM as u32);
    let a = &mut b[PROGRAM..];
    put(a, b"ASET");
    p64le(&mut a[0x18..], 0x100);
    p64le(&mut a[0x20..], 0x4000);
    put(&mut a[0x100..], title.as_bytes());
    b
}

/// Lays parts at their offsets into one flat file of `size` bytes.
pub fn flat(parts: &BTreeMap<usize, Vec<u8>>, size: usize) -> Vec<u8> {
    let mut b = vec![0u8; size];
    for (at, p) in parts {
        put(&mut b[*at..], p);
    }
    b
}

/// A big file that's zeros except where parts are, so a test can stand for a full disc image without holding
/// one.
#[derive(Debug, Clone)]
pub struct Sparse {
    /// How long the file is.
    pub size: i64,
    /// What's in it, by offset.
    pub parts: BTreeMap<usize, Vec<u8>>,
}

impl ReadAt for Sparse {
    fn read_at(&self, b: &mut [u8], off: u64) -> std::io::Result<usize> {
        let (off, size) = (off as i64, self.size);
        if off < 0 || off >= size {
            return Ok(0);
        }
        let n = (b.len() as i64).min(size - off) as usize;
        b[..n].fill(0);
        for (&at, p) in &self.parts {
            let (lo, hi) = ((at as i64).max(off), (at as i64 + p.len() as i64).min(off + n as i64));
            if lo < hi {
                b[(lo - off) as usize..(hi - off) as usize].copy_from_slice(&p[(lo - at as i64) as usize..(hi - at as i64) as usize]);
            }
        }
        Ok(n)
    }
}
