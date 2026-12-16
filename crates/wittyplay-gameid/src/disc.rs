// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Discs are told apart by what's on them. PlayStation 1, PlayStation 2 and PSP discs are all ISO 9660, so
//! what proves one is the file that starts the game. Sega's discs start with a boot sector that names the
//! console.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::{
    Finding, Kind, NEO_GEO_CD, PCFX, PS3, ReadAt, SATURN, SEGA_CD, THREE_DO, at, be32, be64, clean, le16, le32, nintendo, ps3,
    serial_region, title_if, usable_title, xbox,
};

/// An ISO 9660 disc, in whichever sector layout it was dumped.
pub(crate) struct IsoImage<'a> {
    r: &'a dyn ReadAt,
    sector: i64,
    offset: i64,
    pvd: Vec<u8>,
}

/// The sector sizes and data offsets dumps use: plain 2048-byte sectors, or raw ones with their headers.
const DISC_LAYOUTS: [(i64, i64); 6] = [(2048, 0), (2352, 24), (2352, 16), (2336, 8), (2448, 24), (2448, 16)];

impl<'a> IsoImage<'a> {
    /// Finds a disc's volume descriptor, the mark of ISO 9660, 16 sectors in.
    pub(crate) fn open(r: &'a dyn ReadAt) -> Option<IsoImage<'a>> {
        for (sector, offset) in DISC_LAYOUTS {
            if let Some(b) = at(r, 16 * sector + offset, 2048)
                && b[0] == 1
                && &b[1..6] == b"CD001"
            {
                return Some(IsoImage { r, sector, offset, pvd: b });
            }
        }
        None
    }

    fn block(&self, lba: i64) -> Option<Vec<u8>> {
        at(self.r, lba * self.sector + self.offset, 2048)
    }

    /// Reads a folder. Records can claim anything, so each is checked against its block, and a folder is read
    /// up to 256 KB.
    pub(crate) fn list(&self, lba: i64, size: i64) -> Vec<DirEntry> {
        let size = size.min(256 << 10);
        let mut out = Vec::new();
        let mut s = 0;
        while s * 2048 < size {
            let Some(b) = self.block(lba + s) else { break };
            let mut p = 0;
            while p + 33 < b.len() {
                let n = usize::from(b[p]);
                if n == 0 || n < 34 || p + n > b.len() {
                    break;
                }
                let name_len = usize::from(b[p + 32]);
                if 33 + name_len <= n {
                    let mut name = String::from_utf8_lossy(&b[p + 33..p + 33 + name_len]).to_uppercase();
                    if let Some(j) = name.find(';') {
                        name.truncate(j);
                    }
                    out.push(DirEntry {
                        name: name.strip_suffix('.').unwrap_or(&name).to_string(),
                        lba: i64::from(le32(&b[p + 2..])),
                        size: i64::from(le32(&b[p + 10..])),
                        dir: b[p + 25] & 2 != 0,
                    });
                }
                p += n;
            }
            s += 1;
        }
        out
    }

    /// Lists the disc's top folder.
    pub(crate) fn root(&self) -> Vec<DirEntry> {
        self.list(i64::from(le32(&self.pvd[156 + 2..])), i64::from(le32(&self.pvd[156 + 10..])))
    }

    /// Gets up to `limit` bytes of a file on the disc.
    pub(crate) fn read(&self, e: &DirEntry, limit: i64) -> Vec<u8> {
        let want = e.size.min(limit);
        let mut out: Vec<u8> = Vec::with_capacity(want.max(0) as usize);
        let mut s = e.lba;
        while (out.len() as i64) < want {
            let Some(b) = self.block(s) else { break };
            let take = 2048.min(want - out.len() as i64) as usize;
            out.extend_from_slice(&b[..take]);
            s += 1;
        }
        out
    }
}

/// One file or folder in a disc's folder.
#[derive(Clone)]
pub(crate) struct DirEntry {
    name: String,
    lba: i64,
    size: i64,
    dir: bool,
}

fn find_entry<'e>(list: &'e [DirEntry], name: &str) -> Option<&'e DirEntry> {
    list.iter().find(|e| e.name == name)
}

static BOOT_RE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?-u)(?im)^[\t\n\x0c\r ]*(BOOT2?)[\t\n\x0c\r ]*=[\t\n\x0c\r ]*cdrom0?:[\\/]*(?:[^\r\n;]*[\\/])?([A-Z]{4})[_-]?([0-9]{3})\.?([0-9]{2})")
        .expect("boot pattern")
});

/// Says whose disc this is.
pub(crate) fn sniff_disc(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    if let Some(f) = sniff_boot_sector(r, size) {
        return Some(f);
    }
    let iso = IsoImage::open(r)?;
    Some(sniff_iso(&iso, size))
}

/// Looks inside a plain ISO 9660 disc.
fn sniff_iso(iso: &IsoImage, size: i64) -> Finding {
    let root = iso.root();
    let system = clean(&iso.pvd[8..40]);
    if let Some(e) = find_entry(&root, "SYSTEM.CNF") {
        let cnf = iso.read(e, 4096);
        if let Some(m) = BOOT_RE.captures(&cnf) {
            let text = |i: usize| String::from_utf8_lossy(&m[i]).to_string();
            let serial = format!("{}-{}{}", text(2).to_uppercase(), text(3), text(4));
            let (console, name) = if text(1).eq_ignore_ascii_case("BOOT2") { ("ps2", "PlayStation 2") } else { ("ps1", "PlayStation") };
            let mut f = Finding::of(console, Kind::Game, format!("Its SYSTEM.CNF starts a {name} program, {serial}."));
            f.region = serial_region(&serial);
            f.serial = serial;
            return f;
        }
    }
    let sfb = find_entry(&root, "PS3_DISC.SFB");
    if sfb.is_some() || system.starts_with("PS3VOLUME") {
        let mut f = Finding::of(PS3, Kind::Game, "It has the PS3_DISC.SFB of a PlayStation 3 disc.");
        if sfb.is_none() {
            f.proof = "Its volume says it's a PlayStation 3 disc.".into();
        }
        if let Some(dir) = find_entry(&root, "PS3_GAME")
            && dir.dir
            && let Some(sfo) = find_entry(&iso.list(dir.lba, dir.size), "PARAM.SFO")
        {
            ps3::apply_ps3_sfo(&mut f, &iso.read(sfo, 64 << 10));
        }
        return f;
    }
    if let Some(dir) = find_entry(&root, "PSP_GAME")
        && dir.dir
    {
        let mut f = Finding::of("psp", Kind::Game, "It has the PSP_GAME folder of a PSP disc.");
        if let Some(sfo) = find_entry(&iso.list(dir.lba, dir.size), "PARAM.SFO") {
            apply_sfo(&mut f, &iso.read(sfo, 64 << 10));
        }
        if f.serial.is_empty()
            && let Some(umd) = find_entry(&root, "UMD_DATA.BIN")
        {
            let data = iso.read(umd, 32);
            if let Some((code, _)) = String::from_utf8_lossy(&data).split_once('|') {
                f.serial = code.trim().to_string();
            }
        }
        f.region = serial_region(&f.serial);
        return f;
    }
    if system.starts_with("PSP GAME") {
        return Finding::of("psp", Kind::Game, "Its volume says it's a PSP game.");
    }
    if find_entry(&root, "PSX.EXE").is_some() {
        return Finding::of("ps1", Kind::Game, "It starts from PSX.EXE, as an early PlayStation disc does.");
    }
    if system.starts_with("PLAYSTATION") {
        // Sony's mark, with nothing to say which console: only the second has DVDs.
        if size > 900 << 20 {
            return Finding::of("ps2", Kind::Game, "Its volume is marked PLAYSTATION, and it's too big for a CD.");
        }
        return Finding::of("ps1", Kind::Game, "Its volume is marked PLAYSTATION.");
    }
    if find_entry(&root, "IPL.TXT").is_some() {
        return Finding::of(NEO_GEO_CD, Kind::Game, "It has the IPL.TXT start-up list of a Neo Geo CD.");
    }
    if find_entry(&root, "VIDEO_TS").is_some() {
        return Finding::of("", Kind::Other, "It's a DVD video, not a game.");
    }
    if find_entry(&root, "BDMV").is_some() {
        return Finding::of("", Kind::Other, "It's a Blu-ray video, not a game.");
    }
    for name in ["AUTORUN.INF", "SETUP.EXE", "INSTALL.EXE"] {
        if find_entry(&root, name).is_some() {
            return Finding::of("", Kind::Other, format!("It's a PC disc: it has {name}."));
        }
    }
    Finding::proof_only("It's a CD or DVD image, with nothing on it that says which console it's for.")
}

/// Fills in what a PSP's PARAM.SFO says.
fn apply_sfo(f: &mut Finding, b: &[u8]) {
    let sfo = parse_sfo(b);
    let get = |k: &str| sfo.get(k).map(String::as_str).unwrap_or("");
    let t = get("TITLE");
    if usable_title(t) {
        f.title = t.to_string();
    }
    // A program made with the open PSP kit keeps the kit's stand-in DISC_ID unless its author changed it, and
    // that ID is a real game's. On a memory-stick program (homebrew is one) it says nothing about what this
    // is, so its own title stands and no game is looked up by it.
    let id = get("DISC_ID");
    if !id.is_empty() && (get("CATEGORY") != "MG" || id != PSP_KIT_ID) {
        f.serial = normal_psp(id);
    }
    match get("CATEGORY") {
        "PG" => {
            f.kind = Kind::Update;
            f.proof = "Its PARAM.SFO marks it as an update for a game, not a game.".into();
        }
        "ME" => {
            f.console = "ps1".into();
            f.proof = "Its PARAM.SFO marks it as a PlayStation game packaged for the PSP.".into();
        }
        _ => {}
    }
}

/// The DISC_ID the open PSP kit writes into every program it builds.
const PSP_KIT_ID: &str = "UCJS10041";

/// That ID as a serial is kept. A PSP eboot (`.pbp`) filed under it from before the stand-in was told apart is
/// a program of the kit's, not the game the ID names.
pub const PSP_KIT_SERIAL: &str = "UCJS-10041";

static PSP_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z]{4})-?([0-9]{5})$").expect("psp id pattern"));

pub(crate) fn normal_psp(id: &str) -> String {
    match PSP_ID_RE.captures(id) {
        Some(m) => format!("{}-{}", &m[1], &m[2]),
        None => id.to_string(),
    }
}

/// Reads the key and value table of a PARAM.SFO. Every offset in it is checked: nothing here trusts a file to
/// be well formed.
pub(crate) fn parse_sfo(b: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if b.len() < 20 || !b.starts_with(b"\x00PSF") {
        return out;
    }
    let (keys, data, n) = (i64::from(le32(&b[8..])), i64::from(le32(&b[12..])), i64::from(le32(&b[16..])));
    let len = b.len() as i64;
    if n > 256 || keys <= 0 || data <= 0 || keys > len || data > len {
        return out;
    }
    for i in 0..n {
        let rec = 20 + i * 16;
        if rec + 16 > len {
            break;
        }
        let rec = rec as usize;
        let key_at = keys + i64::from(le16(&b[rec..]));
        let format = le16(&b[rec + 2..]);
        let length = i64::from(le32(&b[rec + 4..]));
        let value_at = data + i64::from(le32(&b[rec + 12..]));
        if key_at >= len || value_at < 0 || length < 0 || value_at + length > len {
            continue;
        }
        let key_at = key_at as usize;
        let Some(end) = b[key_at..].iter().position(|&c| c == 0) else { continue };
        if end == 0 {
            continue;
        }
        if format == 0x0204 || format == 0x0004 {
            // text
            let (v, l) = (value_at as usize, length as usize);
            out.insert(String::from_utf8_lossy(&b[key_at..key_at + end]).to_string(), clean(&b[v..v + l]));
        }
    }
    out
}

/// Lists where a boot sector can be: at the very start of a plain image, or after the header of a raw sector.
const BOOT_SECTOR_AT: [i64; 3] = [0, 16, 24];

/// Looks for consoles whose discs say so in their first sector.
fn sniff_boot_sector(r: &dyn ReadAt, size: i64) -> Option<Finding> {
    for off in BOOT_SECTOR_AT {
        let Some(b) = at(r, off, 0x200) else { continue };
        if b.starts_with(b"SEGA SEGAKATANA") {
            let mut f = Finding::of("dc", Kind::Game, "Its boot sector says SEGA SEGAKATANA, as a Dreamcast disc does.");
            f.serial = clean(&b[0x40..0x4A]);
            f.title = title_if(clean(&b[0x80..0x100]));
            return Some(f);
        }
        if b.starts_with(b"SEGA SEGASATURN") {
            let mut f = Finding::of(SATURN, Kind::Game, "Its boot sector says SEGA SEGASATURN.");
            f.serial = clean(&b[0x20..0x2A]);
            f.title = title_if(clean(&b[0x60..0xD0]));
            return Some(f);
        }
        if b.starts_with(b"SEGADISCSYSTEM") || b.starts_with(b"SEGABOOTDISC") || b.starts_with(b"SEGADISC") {
            let mut f = Finding::of(SEGA_CD, Kind::Game, "Its boot sector says SEGADISCSYSTEM, as a Sega CD disc does.");
            f.serial = clean(&b[0x180..0x18E]);
            f.title = title_if(clean(&b[0x150..0x180]));
            return Some(f);
        }
    }
    // GameCube and Wii discs carry a magic number in their first bytes.
    let b = at(r, 0, nintendo::DISC_HEADER_LEN).or_else(|| at(r, 0, 0x40));
    if let Some(f) = nintendo::nintendo_disc(b.as_deref().unwrap_or(&[])) {
        return Some(f);
    }
    if let Some(b) = &b
        && b.starts_with(b"\x01ZZZZZ\x01")
    {
        return Some(Finding::of(THREE_DO, Kind::Game, "It starts with the volume mark of a 3DO disc."));
    }
    if let Some(f) = xbox::sniff_xiso(r, size) {
        return Some(f);
    }
    // A PC Engine CD names itself in the second sector of its data track.
    for off in [2048i64, 2352 + 16, 2352 + 24] {
        if let Some(b) = at(r, off, 0x60)
            && crate::cartridge::contains(&b, b"PC Engine CD-ROM SYSTEM")
        {
            return Some(Finding::of("pce", Kind::Game, "It names the PC Engine CD-ROM system in its second sector."));
        }
        if let Some(b) = at(r, off, 0x20)
            && b.starts_with(b"PC-FX:Hu_CD-ROM")
        {
            return Some(Finding::of(PCFX, Kind::Game, "It names the PC-FX in its second sector."));
        }
    }
    None
}

/// Reads a PSP eboot. It's a table of the parts inside, the first being its PARAM.SFO, which says what it is.
/// A PlayStation game packed for a PSP is one too.
pub(crate) fn sniff_pbp(r: &dyn ReadAt, size: i64) -> Finding {
    let Some(table) = at(r, 8, 8) else {
        return Finding::proof_only("It starts like a PSP eboot, but it's cut short.");
    };
    let (sfo_at, next) = (i64::from(le32(&table)), i64::from(le32(&table[4..])));
    let mut f = Finding::of("psp", Kind::Game, "It's a PSP eboot.");
    if sfo_at > 0
        && next > sfo_at
        && next - sfo_at <= 64 << 10
        && next <= size
        && let Some(sfo) = at(r, sfo_at, (next - sfo_at) as usize)
    {
        apply_sfo(&mut f, &sfo);
    }
    // The data part of a converted PlayStation game starts with its own mark.
    if let Some(parts) = at(r, 8, 0x20) {
        let data = i64::from(le32(&parts[0x1C..]));
        if let Some(b) = at(r, data, 10)
            && (b.starts_with(b"PSISOIMG") || b.starts_with(b"PSTITLEIMG"))
        {
            f.console = "ps1".into();
            f.proof = "It's a PlayStation game packed as a PSP eboot.".into();
        }
    }
    f
}

/// Reads a compressed disc image's metadata, which says what kind of disc it is. Its contents would take a
/// full set of decompressors, so which console it's for is left to where it's kept.
pub(crate) fn sniff_chd(r: &dyn ReadAt, size: i64) -> Finding {
    let mut f = Finding::proof_only("It's a compressed disc image, which doesn't say which console it's for.");
    let Some(h) = at(r, 0, 64) else { return f };
    let mut meta = match be32(&h[12..]) {
        5 => be64(&h[48..]) as i64,
        3 | 4 => be64(&h[36..]) as i64,
        _ => return f,
    };
    for _ in 0..64 {
        if !(meta > 0 && meta < size) {
            break;
        }
        let Some(e) = at(r, meta, 16) else { break };
        match &e[..4] {
            b"CHGD" | b"CHGT" => {
                f.media = "gd".into();
                f.console = "dc".into();
                f.kind = Kind::Game;
                f.proof = "It's a compressed GD-ROM, which only a Dreamcast uses here.".into();
                return f;
            }
            b"CHCD" | b"CHT2" | b"CHTR" => {
                f.media = "cd".into();
                f.proof = "It's a compressed CD image, which doesn't say which console it's for.".into();
                return f;
            }
            b"DVD " => {
                f.media = "dvd".into();
                f.proof = "It's a compressed DVD image, which doesn't say which console it's for.".into();
                return f;
            }
            _ => {}
        }
        meta = be64(&e[8..]) as i64;
    }
    f
}
