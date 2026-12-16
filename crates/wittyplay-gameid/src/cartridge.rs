// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Cartridges carry a header because the console itself needed one: a logo it checks before it will start, a
//! checksum, a magic number. Those are the same in every real game and in nothing else, which is what makes
//! them proof.

use crate::{Finding, Kind, ReadAt, SEGA_32X, at, clean, le16, usable_title};

const GB_LOGO_START: [u8; 16] = [0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0C, 0x00, 0x0D];
const ARM_LOGO: [u8; 4] = [0x24, 0xFF, 0xAE, 0x51];

pub(crate) fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

pub(crate) fn sniff_cartridge(r: &dyn ReadAt, size: i64, head: &[u8]) -> Option<Finding> {
    if head.starts_with(b"NES\x1a") {
        return Some(Finding::of("nes", Kind::Game, "It starts with the NES file header."));
    }
    if head.starts_with(b"UNIF") {
        return Some(Finding::of("nes", Kind::Game, "It starts with a UNIF cartridge header."));
    }
    if head.starts_with(b"FDS\x1a") || head.starts_with(b"\x01*NINTENDO-HVC*") {
        return Some(Finding::of("nes", Kind::Game, "It starts with the Famicom Disk System's header."));
    }
    if head.starts_with(b"NESM\x1a")
        || head.starts_with(b"SNESM")
        || head.starts_with(b"SNES-SPC700")
        || head.starts_with(b"GBS\x01")
        || head.starts_with(b"PSF")
    {
        return Some(Finding::of("", Kind::Audio, "It's a file of console music, not a game."));
    }
    if head.starts_with(b"BANDAI SFC-ADX") {
        return Some(Finding::of("snes", Kind::Game, "It starts with the Sufami Turbo cartridge's mark."));
    }
    if head.starts_with(b"LYNX") {
        return Some(Finding::of("lynx", Kind::Game, "It starts with the Lynx cartridge header."));
    }
    if head.len() >= 10 && &head[1..10] == b"ATARI7800" {
        let mut f = Finding::of("a7800", Kind::Game, "It starts with the Atari 7800 header.");
        if head.len() >= 0x31 {
            let t = clean(&head[0x11..0x31]);
            if usable_title(&t) {
                f.title = t;
            }
        }
        return Some(f);
    }
    if let Some(f) = sniff_n64(head) {
        return Some(f);
    }
    if head.len() >= 0x150 && head[0x104..0x114] == GB_LOGO_START {
        let mut f = Finding::of("gb", Kind::Game, "It holds the Nintendo logo the Game Boy checks before starting.");
        let t = clean(&head[0x134..0x144]);
        if usable_title(&t) {
            f.title = t;
        }
        return Some(f);
    }
    if head.len() >= 0xC0 && head[0xB2] == 0x96 && head[4..8] == ARM_LOGO {
        let mut f =
            Finding::of("gba", Kind::Game, "It holds the Nintendo logo and the fixed value the Game Boy Advance checks before starting.");
        let t = clean(&head[0xA0..0xAC]);
        if usable_title(&t) {
            f.title = t;
        }
        let code = clean(&head[0xAC..0xB0]);
        if code.len() == 4 {
            f.region = cart_region(code.as_bytes()[3]).to_string();
            f.serial = code;
        }
        return Some(f);
    }
    if head.len() >= 0x160 && (le16(&head[0x15C..]) == 0xCF56 || head[0xC0..0xC4] == ARM_LOGO) {
        let mut f = Finding::of("nds", Kind::Game, "Its header has the Nintendo logo and checksum a DS checks before starting.");
        let t = clean(&head[0..12]);
        if usable_title(&t) {
            f.title = t;
        }
        let code = clean(&head[0x0C..0x10]);
        if code.len() == 4 && code != "####" {
            f.region = cart_region(code.as_bytes()[3]).to_string();
            f.serial = code;
        }
        return Some(f);
    }
    if let Some(f) = sniff_mega_drive(head, size) {
        return Some(f);
    }
    if let Some(f) = sniff_sega_master(r, size) {
        return Some(f);
    }
    if head.len() >= 0x30 && (head.starts_with(b"COPYRIGHT BY SNK") || head.starts_with(b" LICENSED BY SNK")) {
        let mut f = Finding::of("ngp", Kind::Game, "It starts with the copyright line a Neo Geo Pocket checks.");
        let t = clean(&head[0x24..0x30]);
        if usable_title(&t) {
            f.title = t;
        }
        return Some(f);
    }
    None
}

/// Reads the last letter of a Nintendo cartridge code.
pub(crate) fn cart_region(c: u8) -> &'static str {
    match c {
        b'E' => "USA",
        b'P' => "Europe",
        b'J' => "Japan",
        b'K' => "Korea",
        b'D' => "Germany",
        b'F' => "France",
        b'S' => "Spain",
        b'I' => "Italy",
        _ => "",
    }
}

/// Reads the Nintendo 64's first word, which sets up its cartridge bus and is the same in every game. Dumps
/// come in three byte orders, and that word shows which.
fn sniff_n64(head: &[u8]) -> Option<Finding> {
    if head.len() < 0x40 {
        return None;
    }
    let mut b = [0u8; 0x40];
    let order;
    if head[0] == 0x80 && head[3] == 0x40 && (head[1] == 0x37 || head[1] == 0x27 || head[1] == 0x20) {
        b.copy_from_slice(&head[..0x40]);
        order = "big-endian";
    } else if head[0] == 0x37 && head[1] == 0x80 && head[2] == 0x40 {
        for i in (0..0x3F).step_by(2) {
            b[i] = head[i + 1];
            b[i + 1] = head[i];
        }
        order = "byte-swapped";
    } else if head[0] == 0x40 && head[1] == 0x12 && head[2] == 0x37 && head[3] == 0x80 {
        for i in (0..0x3D).step_by(4) {
            b[i] = head[i + 3];
            b[i + 1] = head[i + 2];
            b[i + 2] = head[i + 1];
            b[i + 3] = head[i];
        }
        order = "little-endian";
    } else {
        return None;
    }
    let mut f = Finding::of("n64", Kind::Game, format!("It starts with the Nintendo 64's cartridge settings, in {order} order."));
    let t = clean(&b[0x20..0x34]);
    if usable_title(&t) {
        f.title = t;
    }
    let code = clean(&b[0x3B..0x3F]);
    if code.len() == 4 {
        f.region = cart_region(code.as_bytes()[3]).to_string();
        f.serial = code;
    }
    Some(f)
}

fn sniff_mega_drive(head: &[u8], size: i64) -> Option<Finding> {
    if head.len() >= 0x200 && contains(&head[0x100..0x105], b"SEGA") {
        if head[0x100..].starts_with(b"SEGA 32X") {
            return Some(Finding::of(SEGA_32X, Kind::Game, "Its header says SEGA 32X."));
        }
        let mut f = Finding::of("md", Kind::Game, format!("Its header says {}.", clean(&head[0x100..0x110])));
        // The overseas title reads better for most people, and is what lists use.
        for t in [clean(&head[0x150..0x180]), clean(&head[0x120..0x150])] {
            if usable_title(&t) {
                f.title = t;
                break;
            }
        }
        let code = clean(&head[0x180..0x18E]);
        if !code.is_empty() {
            f.serial = code;
        }
        return Some(f);
    }
    // A copier's interleaved dump has a header of its own, and the real one scrambled.
    if size % 16384 == 512 && head.len() > 10 && head[8] == 0xAA && head[9] == 0xBB {
        return Some(Finding::of("md", Kind::Game, "It has the header of a Mega Drive copier's dump."));
    }
    None
}

/// Looks for the Master System's TMR SEGA mark, which sits near the end of the first 8, 16 or 32 KB. A digit
/// beside it says Master System or Game Gear. Many Japanese cartridges don't have it, so its absence means
/// nothing.
fn sniff_sega_master(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    for off in [0x7FF0i64, 0x3FF0, 0x1FF0] {
        if off + 16 > size {
            continue;
        }
        let Some(b) = at(r, off, 16) else { continue };
        if &b[..8] != b"TMR SEGA" {
            continue;
        }
        return Some(match b[15] >> 4 {
            3 | 4 => Finding::of("sms", Kind::Game, "It holds the TMR SEGA mark, set to Master System."),
            5..=7 => Finding::of("gg", Kind::Game, "It holds the TMR SEGA mark, set to Game Gear."),
            _ => Finding::of("sms", Kind::Game, "It holds the TMR SEGA mark."),
        });
    }
    None
}

/// Finds the Super Nintendo's internal header. It has no magic number, so its fields are scored at each place
/// it can be, with a copier's 512 bytes or without. Only a score no other file would reach by chance counts as
/// proof.
pub(crate) fn sniff_snes(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    if !(0x8000..=16 << 20).contains(&size) {
        return None;
    }
    let copier = if size % 1024 == 512 { 512 } else { 0 };
    let (mut best, mut best_at) = (0, -1i64);
    for base in [0x7FB0i64, 0xFFB0, 0x40FFB0] {
        let s = snes_score(r, copier + base, size, base);
        if s > best {
            best = s;
            best_at = copier + base;
        }
    }
    if best < 8 {
        return None;
    }
    let mut f = Finding::of("snes", Kind::Game, "Its internal header holds the Super Nintendo's title, memory map and checksum.");
    if let Some(h) = at(r, best_at, 0x50) {
        let t = clean(&h[0x10..0x25]);
        if usable_title(&t) {
            f.title = t;
        }
        if h[0x29] < 0x14 {
            f.region = snes_region(h[0x29]).to_string();
        }
    }
    Some(f)
}

fn snes_region(c: u8) -> &'static str {
    match c {
        0 => "Japan",
        1 => "USA",
        2..=0xC | 0x11 => "Europe",
        0xD => "Korea",
        _ => "",
    }
}

fn snes_score(r: &dyn ReadAt, off: i64, size: i64, base: i64) -> i32 {
    if off + 0x50 > size {
        return 0;
    }
    let Some(h) = at(r, off, 0x50) else { return 0 };
    let mut score = 0;
    let mode = h[0x25];
    if mode & 0xE0 == 0x20 {
        score += 2;
        // The map mode has to fit where its header is.
        let hi = mode & 1 == 1 || mode & 0x0F == 5;
        if (base != 0x7FB0) == hi {
            score += 2;
        }
    }
    if (7..=13).contains(&h[0x27]) {
        score += 1;
    }
    if h[0x28] <= 8 {
        score += 1;
    }
    if h[0x29] < 0x14 {
        score += 1;
    }
    let complement = le16(&h[0x2C..]);
    let checksum = le16(&h[0x2E..]);
    if complement ^ checksum == 0xFFFF && checksum != 0 && checksum != 0xFFFF {
        score += 4;
    }
    let reset = le16(&h[0x4C..]);
    if reset >= 0x8000 && reset != 0xFFFF {
        score += 2;
    }
    score
}

/// Recognises the console start-up files most often left among games.
pub(crate) fn sniff_bios(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    // The PlayStation 2's lists its own modules right at the start, and names itself.
    if (4 << 20..=32 << 20).contains(&size)
        && let Some(b) = at(r, 0x2000, 0x1000)
        && contains(&b, b"RESET\x00")
    {
        return Some(Finding::of("ps2", Kind::Bios, "It holds the module list of a PlayStation 2 BIOS."));
    }
    if size == 512 << 10
        && let Some(b) = at(r, 0x100, 0x40)
        && contains(&b, b"Sony Computer Entertainment")
    {
        return Some(Finding::of("ps1", Kind::Bios, "It's the size of a PlayStation BIOS, and holds Sony's copyright line."));
    }
    None
}

/// Is for consoles whose cartridges have no header at all. It can't prove a file is for one of these, only say
/// whether a file a folder says is for one could be. Returns whether it fits, and why.
pub fn check_for(console: &str, r: &dyn ReadAt, size: i64) -> (bool, String) {
    match console {
        "nes" => {
            // A dump with no header at all. Most cores want one, and Mesen can find what it needs from a
            // checksum, so it's worth listing if it could be a cartridge's memory.
            let b = at(r, 0, 16);
            let same = match &b {
                Some(b) => b.iter().all(|&c| c == b[0]),
                None => false,
            };
            if size >= 16 << 10 && size % (8 << 10) == 0 && !same {
                return (
                    true,
                    "It has no NES header, so only some cores will play it. Mesen, if it's installed, works it out from its checksum."
                        .into(),
                );
            }
            (false, "It has no NES header, and doesn't look like a cartridge's memory either.".into())
        }
        "a2600" => {
            // Bank-switched carts come in a fixed list of sizes.
            match size {
                0x800 | 0x1000 | 0x1800 | 0x2000 | 8448 | 0x2800 | 10495 | 0x3000 | 0x4000 | 0x6000 | 0x7000 | 0x7400 | 0x8000
                | 0x10000 | 0x20000 | 0x40000 | 0x80000 => (true, "It's the size of an Atari 2600 cartridge.".into()),
                _ => (false, format!("At {size} bytes it isn't the size of any Atari 2600 cartridge.")),
            }
        }
        "pce" => {
            if size > 0 && (size % 8192 == 0 || size % 8192 == 512) {
                (true, "It's the size of a PC Engine card.".into())
            } else {
                (false, "It isn't the size of a PC Engine card.".into())
            }
        }
        "vb" => {
            if (64 << 10..=16 << 20).contains(&size) && size & (size - 1) == 0 {
                (true, "It's the size of a Virtual Boy cartridge.".into())
            } else {
                (false, "It isn't the size of a Virtual Boy cartridge.".into())
            }
        }
        "ws" => {
            // A WonderSwan cartridge ends in a far jump to where it starts. The smallest sold was 128 KB;
            // homebrew and test programs come in one 64 KB bank.
            if (64 << 10..=32 << 20).contains(&size)
                && size % (64 << 10) == 0
                && let Some(b) = at(r, size - 16, 1)
                && b[0] == 0xEA
            {
                return (true, "It ends with the start-up jump a WonderSwan cartridge has.".into());
            }
            (false, "It doesn't end the way a WonderSwan cartridge does.".into())
        }
        _ => (true, String::new()),
    }
}
