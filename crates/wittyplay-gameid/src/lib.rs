// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Works out what a game file is from its own bytes: which console it belongs to, whether it's a game at
//! all, what it calls itself, and how sure that is.
//!
//! A file's extension is only a hint, and on old formats a poor one: `.bin` and `.iso` mean half a dozen
//! consoles, `.md` is usually a text file, `.dmg` a Mac disk image and `.vb` source code. So nothing here
//! trusts one. Every check reads a few fixed places in the file, and says in plain words what it found, so
//! that a person can see why.
//!
//! Files are hostile until proven otherwise. Reads are small and bounded, sizes in a file are checked before
//! they're used, and nothing is ever decrypted: an encrypted file is only recognised as one, from what its
//! headers say in the open.
//!
//! The crate knows consoles only by their ids.

mod cartridge;
mod compressed;
mod disc;
#[cfg(feature = "fixture")]
pub mod fixture;
mod names;
mod nintendo;
mod ps3;
mod sheets;
mod switch;
mod threeds;
mod xbox;

use std::io;

use serde::{Deserialize, Serialize};

pub use cartridge::check_for;
pub use disc::PSP_KIT_SERIAL;
pub use names::{Quality, classify_name, disc_in, is_slug, quality_of, serial_in, track_number, unslug};
pub use sheets::{Disk, Folder, Sheet, parse_sheet, read_sheet, read_sheet_in, sniff_file, sniff_in};

/// What sort of thing a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Kind {
    /// Nothing here could say.
    #[default]
    #[serde(rename = "")]
    Unknown,
    /// Something a person plays.
    #[serde(rename = "game")]
    Game,
    /// A console's or a copier's start-up software.
    #[serde(rename = "bios")]
    Bios,
    /// Patches a game someone already has.
    #[serde(rename = "update")]
    Update,
    /// Extra content for a game.
    #[serde(rename = "dlc")]
    Dlc,
    /// A test cartridge, a cheat device, a menu: it runs, but isn't a game.
    #[serde(rename = "utility")]
    Utility,
    /// A music CD, a chiptune, or one audio track of a disc.
    #[serde(rename = "audio")]
    Audio,
    /// One piece of a game that can't stand alone.
    #[serde(rename = "data")]
    Data,
    /// Anything else: text, a PC program, a film disc.
    #[serde(rename = "other")]
    Other,
}

impl Kind {
    /// The word for it that is stored and shown: `""` for unknown, else `game`, `bios`, `update`, `dlc`,
    /// `utility`, `audio`, `data` or `other`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Unknown => "",
            Kind::Game => "game",
            Kind::Bios => "bios",
            Kind::Update => "update",
            Kind::Dlc => "dlc",
            Kind::Utility => "utility",
            Kind::Audio => "audio",
            Kind::Data => "data",
            Kind::Other => "other",
        }
    }

    /// Reads a stored word back. Anything unrecognised is [`Kind::Unknown`].
    pub fn parse(s: &str) -> Kind {
        match s {
            "game" => Kind::Game,
            "bios" => Kind::Bios,
            "update" => Kind::Update,
            "dlc" => Kind::Dlc,
            "utility" => Kind::Utility,
            "audio" => Kind::Audio,
            "data" => Kind::Data,
            "other" => Kind::Other,
            _ => Kind::Unknown,
        }
    }
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Sega 32X.
pub const SEGA_32X: &str = "32x";
/// Sega CD.
pub const SEGA_CD: &str = "segacd";
/// Sega Saturn.
pub const SATURN: &str = "saturn";
/// Nintendo GameCube.
pub const GAMECUBE: &str = "gc";
/// Nintendo Wii.
pub const WII: &str = "wii";
/// Nintendo Wii U.
pub const WII_U: &str = "wiiu";
/// PlayStation 3.
pub const PS3: &str = "ps3";
/// Xbox.
pub const XBOX: &str = "xbox";
/// Nintendo Switch.
pub const SWITCH: &str = "switch";
/// 3DO.
pub const THREE_DO: &str = "3do";
/// PC-FX.
pub const PCFX: &str = "pcfx";
/// Neo Geo CD.
pub const NEO_GEO_CD: &str = "neogeocd";
/// Philips CD-i.
pub const CDI: &str = "cdi";

/// What a file's bytes say about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The console the bytes prove, or `""`.
    pub console: String,
    /// What sort of thing it is.
    pub kind: Kind,
    /// Says what was seen, in words for a person.
    pub proof: String,
    /// What the file calls itself.
    pub title: String,
    /// The product code the file carries.
    pub serial: String,
    /// Where the file says it's from.
    pub region: String,
    /// This file's headers say it's encrypted, or its contents can't be read the way they would be if they
    /// weren't. 3DS, Switch and Wii U files can be.
    pub encrypted: bool,
    /// It's encrypted, and that's how it's meant to be played. A standalone emulator decrypts it with keys the
    /// owner copied from their own console, so it's a game to list, not one that can't play. Only set along
    /// with `encrypted`.
    pub needs_keys: bool,
    /// A 3DS game that only runs on a New 3DS.
    pub new_only: bool,
    /// This is a text file, whatever it's called.
    pub text: bool,
    /// What a compressed disc image says it holds: `cd`, `dvd` or `gd`.
    pub media: String,
}

impl Finding {
    /// Says the bytes settled which console this is for.
    pub fn proven(&self) -> bool {
        !self.console.is_empty()
    }

    pub(crate) fn of(console: &str, kind: Kind, proof: impl Into<String>) -> Finding {
        Finding { console: console.to_string(), kind, proof: proof.into(), ..Finding::default() }
    }

    pub(crate) fn proof_only(proof: impl Into<String>) -> Finding {
        Finding { proof: proof.into(), ..Finding::default() }
    }
}

/// A file, or anything like one, that can be read at any place. Like the standard library's `read_at`: it
/// reads as many bytes as it can into `buf` from `off`, and returns fewer than `buf.len()` only where the data
/// ends (or on an error, which callers treat as the same).
pub trait ReadAt {
    /// Reads up to `buf.len()` bytes starting at `off`, and returns how many were there.
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize>;
}

impl ReadAt for &[u8] {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        let Ok(off) = usize::try_from(off) else { return Ok(0) };
        if off >= self.len() {
            return Ok(0);
        }
        let n = buf.len().min(self.len() - off);
        buf[..n].copy_from_slice(&self[off..off + n]);
        Ok(n)
    }
}

impl ReadAt for Vec<u8> {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        (&self[..]).read_at(buf, off)
    }
}

impl ReadAt for std::fs::File {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        let mut done = 0;
        while done < buf.len() {
            #[cfg(unix)]
            let n = std::os::unix::fs::FileExt::read_at(self, &mut buf[done..], off + done as u64)?;
            #[cfg(windows)]
            let n = std::os::windows::fs::FileExt::seek_read(self, &mut buf[done..], off + done as u64)?;
            if n == 0 {
                break;
            }
            done += n;
        }
        Ok(done)
    }
}

/// Reads `n` bytes at `off`, or `None` if the file doesn't have them.
pub(crate) fn at(r: &dyn ReadAt, off: i64, n: usize) -> Option<Vec<u8>> {
    if off < 0 || n == 0 {
        return None;
    }
    let mut b = vec![0u8; n];
    match r.read_at(&mut b, off as u64) {
        Ok(k) if k == n => Some(b),
        _ => None,
    }
}

pub(crate) fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
pub(crate) fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
pub(crate) fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}
pub(crate) fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
pub(crate) fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
pub(crate) fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Makes a field from inside a file safe to show: printable, trimmed and short. Bytes outside ASCII are
/// dropped, as old consoles use their own character sets.
pub(crate) fn clean(b: &[u8]) -> String {
    let b = match b.iter().position(|&c| c == 0) {
        Some(i) => &b[..i],
        None => b,
    };
    let s: String = b.iter().map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Says whether a header's title is worth searching for. Plenty hold nothing, or a developer's placeholder.
pub(crate) fn usable_title(s: &str) -> bool {
    if s.len() < 3 {
        return false;
    }
    s.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2
}

pub(crate) fn title_if(s: String) -> String {
    if usable_title(&s) { s } else { String::new() }
}

/// Says whether the start of a file is text: no control bytes, and valid UTF-8 or close to it. A ROM has
/// zeros and vectors within its first few KB.
fn looks_like_text(b: &[u8]) -> bool {
    if b.is_empty() {
        return false;
    }
    let mut b = b.strip_prefix(&[0xef, 0xbb, 0xbf][..]).unwrap_or(b);
    // A cut-off character at the end of the sample doesn't count against it.
    for _ in 0..4 {
        if b.is_empty() || std::str::from_utf8(b).is_ok() {
            break;
        }
        b = &b[..b.len() - 1];
    }
    if std::str::from_utf8(b).is_err() {
        return false;
    }
    b.iter().all(|&c| (c >= 0x20 || matches!(c, b'\n' | b'\r' | b'\t' | 0x0c)) && c != 0x7f)
}

/// Reads a file and says what it is. It costs a handful of small reads, plus one or two compressed blocks for
/// a compressed disc. `size` is the file's length.
pub fn sniff(r: &dyn ReadAt, size: i64) -> Finding {
    let want = size.clamp(0, 0x200) as usize;
    let mut head = vec![0u8; want];
    let n = r.read_at(&mut head, 0).unwrap_or(0).min(want);
    head.truncate(n);
    if head.is_empty() {
        return Finding { kind: Kind::Other, proof: "The file is empty.".into(), ..Finding::default() };
    }
    // Containers first: what's inside them decides.
    if head.starts_with(b"CISO") {
        // Dolphin's .ciso and the PSP's .cso share a mark, and differ in what follows it.
        if let Some(f) = nintendo::sniff_dolphin_ciso(r, size) {
            return f;
        }
        return compressed::sniff_compressed_iso(r, size);
    }
    if head.starts_with(b"ZISO") {
        return compressed::sniff_compressed_iso(r, size);
    }
    if head.starts_with(b"\x00PBP") {
        return disc::sniff_pbp(r, size);
    }
    if head.starts_with(b"MComprHD") {
        return disc::sniff_chd(r, size);
    }
    if let Some(f) = sniff_newer(r, size, &head) {
        return f;
    }
    if let Some(f) = threeds::sniff_3ds(r, size) {
        return f;
    }
    if let Some(f) = cartridge::sniff_cartridge(r, size, &head) {
        return f;
    }
    if let Some(f) = disc::sniff_disc(r, size) {
        return f;
    }
    if let Some(f) = cartridge::sniff_snes(r, size) {
        return f;
    }
    if let Some(f) = cartridge::sniff_bios(r, size) {
        return f;
    }
    if let Some(f) = nintendo::sniff_dol(r, size) {
        return f;
    }
    let want = size.clamp(0, 4096) as usize;
    let mut sample = vec![0u8; want];
    let n = r.read_at(&mut sample, 0).unwrap_or(0).min(want);
    let sample = &sample[..n];
    if looks_like_text(sample) {
        return Finding { kind: Kind::Other, text: true, proof: "It's a text file.".into(), ..Finding::default() };
    }
    if let Some(f) = sniff_not_game(sample) {
        return f;
    }
    Finding::default()
}

/// Recognises the files of consoles from the GameCube on: compressed and packed disc images, install packages
/// and programs. Each has a mark at a fixed place, so this costs a read or two of a few hundred bytes.
fn sniff_newer(r: &dyn ReadAt, size: i64, head: &[u8]) -> Option<Finding> {
    if head.starts_with(b"WIA\x01") || head.starts_with(b"RVZ\x01") {
        return Some(nintendo::sniff_wia(r, head));
    }
    if head.len() >= 4 && le32(head) == nintendo::GCZ_MAGIC {
        return Some(nintendo::sniff_gcz(r, size));
    }
    if head.starts_with(b"WBFS") {
        return Some(nintendo::sniff_wbfs(r));
    }
    if head.starts_with(b"WUX0") && head.len() >= 8 && le32(&head[4..]) == nintendo::WUX_MAGIC {
        return Some(nintendo::sniff_wux(r, size));
    }
    if head.starts_with(b"XBEH") {
        return Some(xbox::sniff_xbe(r, size));
    }
    if head.starts_with(b"PFS0") {
        return switch::sniff_pfs0(r, size);
    }
    if head.starts_with(b"\x7fPKG") {
        return ps3::sniff_pkg(head);
    }
    if head.starts_with(b"NUP\x01") {
        // Lichii's own package of a game, its files in the clear.
        return Some(Finding::of("switch2", Kind::Game, "It's a NUP package, Lichii's own form of a Switch 2 game."));
    }
    if head.starts_with(b".SFB") && size <= 64 << 10 {
        return Some(ps3::sniff_sfb(r, size));
    }
    if let Some(f) = nintendo::sniff_wii_u(head) {
        return Some(f);
    }
    if let Some(f) = nintendo::sniff_wad(r, size, head) {
        return Some(f);
    }
    if let Some(f) = switch::sniff_switch_head(r, size, head) {
        return Some(f);
    }
    nintendo::sniff_wua(r, size)
}

/// Is [`sniff`] for the first bytes of a file that can't be read at will, such as one inside an archive.
/// What's past the end of `b` counts as not there, so `size` is what the file really is, not `b.len()`.
pub fn sniff_head(b: &[u8], size: i64) -> Finding {
    sniff(&b, size.max(b.len() as i64))
}

/// Sniffs a whole in-memory file.
pub fn sniff_bytes(b: &[u8]) -> Finding {
    sniff(&b, b.len() as i64)
}

/// Names common files that end up in game folders. A person wants to know a setup program isn't a game more
/// than that nothing could be said about it.
fn sniff_not_game(b: &[u8]) -> Option<Finding> {
    let other = |what: &str| Some(Finding { kind: Kind::Other, proof: format!("It's {what}."), ..Finding::default() });
    let sound = || Some(Finding { kind: Kind::Audio, proof: "It's a sound file.".into(), ..Finding::default() });
    if b.starts_with(b"MZ") {
        return other("a Windows program");
    }
    if b.starts_with(b"%PDF") {
        return other("a PDF document");
    }
    if b.starts_with(b"\x89PNG") || b.starts_with(b"\xff\xd8\xff") || b.starts_with(b"GIF8") {
        return other("a picture");
    }
    if b.starts_with(b"fLaC") || b.starts_with(b"ID3") || b.starts_with(b"OggS") {
        return sound();
    }
    if b.starts_with(b"RIFF") && b.len() > 12 && &b[8..12] == b"WAVE" {
        return sound();
    }
    if b.starts_with(b"\xcf\xfa\xed\xfe") || b.starts_with(b"\xca\xfe\xba\xbe") {
        return other("a program for a Mac");
    }
    None
}

/// Says where a PlayStation product code is from: SLUS is the Americas, SLES Europe, SLPS Japan, and so on.
pub(crate) fn serial_region(serial: &str) -> String {
    let b = serial.as_bytes();
    if b.len() < 3 {
        return String::new();
    }
    match b[2] {
        b'U' => "USA",
        b'E' => "Europe",
        b'P' | b'J' => "Japan",
        b'K' => "Korea",
        b'A' => "Asia",
        _ => "",
    }
    .to_string()
}
