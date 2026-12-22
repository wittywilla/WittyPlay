// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! PlayStation 3 files. A disc is ISO 9660 with PS3_DISC.SFB in its top folder, and a PARAM.SFO in PS3_GAME
//! naming the game; that's read with the other Sony discs. A store download (`.pkg`) is an install package:
//! RPCS3 installs it, and the game is then played from where it was installed. Its header names its content in
//! the clear.

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::disc::{normal_psp, parse_sfo};
use crate::{Finding, Kind, PS3, ReadAt, be16, serial_region, usable_title};

// A content id is a publisher code, then the title id: UP0001-BLUS30443_00-....
static CONTENT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{2}[0-9]{4}-([A-Z]{4}[0-9]{5})_").expect("content id pattern"));

pub(crate) fn sniff_pkg(head: &[u8]) -> Option<Finding> {
    if head.len() < 0x54 {
        return Some(Finding::proof_only("It starts like a PlayStation install package, but it's cut short."));
    }
    if be16(&head[6..]) != 1 {
        return Some(Finding::proof_only("It's a PlayStation Portable or Vita install package."));
    }
    let mut f =
        Finding::of(PS3, Kind::Game, "It's a PlayStation 3 install package (.pkg). RPCS3 installs it, and plays the game from there.");
    if let Some(m) = CONTENT_ID.captures(&head[0x30..0x54]) {
        f.serial = normal_psp(&String::from_utf8_lossy(&m[1]));
        f.region = serial_region(&f.serial);
    }
    Some(f)
}

/// Fills in what a PlayStation 3 disc's PARAM.SFO says.
pub(crate) fn apply_ps3_sfo(f: &mut Finding, b: &[u8]) {
    let sfo = parse_sfo(b);
    if let Some(t) = sfo.get("TITLE")
        && usable_title(t)
    {
        f.title = t.clone();
    }
    if let Some(id) = sfo.get("TITLE_ID")
        && !id.is_empty()
    {
        f.serial = normal_psp(id);
        f.region = serial_region(&f.serial);
    }
}

// A disc's own title id, as PS3_DISC.SFB holds it among its fields: BLUS30443 or BLUS-30443.
static SFB_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Z]{4}-?[0-9]{5}").expect("sfb id pattern"));

/// Reads PS3_DISC.SFB, the file every PlayStation 3 disc has in its top folder, which stands for a disc kept as
/// a folder. It's small and in the clear.
pub(crate) fn sniff_sfb(r: &dyn ReadAt, size: i64) -> Finding {
    let want = size.clamp(0, 0x800) as usize;
    let mut head = vec![0u8; want];
    let n = r.read_at(&mut head, 0).unwrap_or(0).min(want);
    head.truncate(n);
    let mut f = Finding::of(PS3, Kind::Game, "It's the PS3_DISC.SFB of a PlayStation 3 disc kept as a folder.");
    if let Some(m) = SFB_ID.find(&head) {
        f.serial = normal_psp(&String::from_utf8_lossy(m.as_bytes()));
        f.region = serial_region(&f.serial);
    }
    f
}
