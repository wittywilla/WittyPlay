// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Switch files. Install packages (`.nsp`, and `.nsz` with their contents compressed) are a plain list of
//! files; game card images (`.xci`, `.xcz`) have a header in the clear. What's inside both is encrypted with
//! keys from the owner's own console, which only a standalone emulator given those keys can use. Nothing here
//! reads past the plain lists and headers. Homebrew (`.nro`) isn't encrypted, and carries its name.

use std::sync::LazyLock;

use regex::Regex;

use crate::{Finding, Kind, ReadAt, SWITCH, at, clean, le32, le64, title_if};

const SWITCH_KEYS: &str = " Its contents are encrypted with keys from a Switch console, so it plays in a standalone emulator given the keys from your own console.";

// A ticket is named for its rights id, which starts with the title's id.
static TICKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([0-9a-fA-F]{16})[0-9a-fA-F]{16}\.tik$").expect("ticket pattern"));

/// Reads an install package's list of files: the contents (`.nca`, or `.ncz` when compressed), and a ticket
/// whose name gives the title's id. A title id ending in 000 is a game, 800 its update, and anything else
/// extra content.
pub(crate) fn sniff_pfs0(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    let h = at(r, 0, 16)?;
    let (n, names) = (i64::from(le32(&h[4..])), i64::from(le32(&h[8..])));
    let table = 16 + n * 24 + names;
    if n <= 0 || n > 1024 || names <= 0 || table > 32 << 10 || table > size {
        return Some(Finding::proof_only("It starts like a Switch package, but its list of files makes no sense."));
    }
    let Some(b) = at(r, 0, table as usize) else {
        return Some(Finding::proof_only("It starts like a Switch package, but it's cut short."));
    };
    let strs = &b[(16 + n * 24) as usize..];
    let (mut nca, mut ncz) = (0, 0);
    let mut title_id = String::new();
    for i in 0..n as usize {
        let off = i64::from(le32(&b[16 + i * 24 + 16..]));
        if off >= strs.len() as i64 {
            continue;
        }
        let mut name = &strs[off as usize..];
        if let Some(end) = name.iter().position(|&c| c == 0) {
            name = &name[..end];
        }
        let s = String::from_utf8_lossy(name).to_lowercase();
        if s.ends_with(".nca") {
            nca += 1;
        } else if s.ends_with(".ncz") {
            ncz += 1;
        }
        if title_id.is_empty()
            && let Some(m) = TICKET.captures(&s)
        {
            title_id = m[1].to_string();
        }
    }
    if nca + ncz == 0 {
        return Some(Finding::proof_only("It's a Switch file system with no game contents in it."));
    }
    let mut f = Finding::of(SWITCH, Kind::Game, format!("It's a Switch install package (.nsp).{SWITCH_KEYS}"));
    f.encrypted = true;
    f.needs_keys = true;
    if ncz > 0 {
        f.proof = format!("It's a compressed Switch install package (.nsz).{SWITCH_KEYS}");
    }
    if !title_id.is_empty() {
        f.serial = title_id.to_uppercase();
        if let Ok(id) = u64::from_str_radix(&title_id, 16) {
            if id & 0xFFF == 0x800 {
                f.kind = Kind::Update;
                f.proof = "It's a Switch install package of an update for a game, not a game: its title id ends in 800.".into();
            } else if id & 0xFFF != 0 {
                f.kind = Kind::Dlc;
                f.proof = "It's a Switch install package of extra content for a game, not a game.".into();
            }
        }
    }
    Some(f)
}

/// Recognises a game card image by its header, and homebrew by its mark.
pub(crate) fn sniff_switch_head(r: &dyn ReadAt, size: i64, head: &[u8]) -> Option<Finding> {
    if head.len() >= 0x110 && &head[0x100..0x104] == b"HEAD" {
        // The card's size code: only these are real cards.
        if matches!(head[0x10D], 0xFA | 0xF8 | 0xF0 | 0xE0 | 0xE1 | 0xE2 | 0xE3) {
            let mut f = Finding::of(SWITCH, Kind::Game, format!("It's a Switch game card image (.xci or .xcz).{SWITCH_KEYS}"));
            f.encrypted = true;
            f.needs_keys = true;
            return Some(f);
        }
    }
    if head.len() >= 0x20 && &head[0x10..0x14] == b"NRO0" {
        let mut f = Finding::of(SWITCH, Kind::Game, "It's a Switch homebrew program (.nro).");
        f.title = nro_title(r, size, i64::from(le32(&head[0x18..])));
        return Some(f);
    }
    None
}

/// Reads the name homebrew gives itself, in the assets after the program: its first entry, which is in English.
fn nro_title(r: &dyn ReadAt, size: i64, program: i64) -> String {
    if program <= 0 || program + 0x38 > size {
        return String::new();
    }
    let Some(a) = at(r, program, 0x38) else { return String::new() };
    if &a[..4] != b"ASET" {
        return String::new();
    }
    let (off, n) = (le64(&a[0x18..]) as i64, le64(&a[0x20..]) as i64);
    if off <= 0 || n < 0x300 || off > size || program + off + 0x200 > size {
        return String::new();
    }
    at(r, program + off, 0x200).map(|b| title_if(clean(&b))).unwrap_or_default()
}
