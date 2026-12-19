//! The disc and cartridge readers, the list reader and the checksum rules. All bytes are made up.

use std::io::Cursor;

use md5::{Digest, Md5};

use crate::error::Error;
use crate::identify::*;
use crate::names::clean_name;
use crate::rahash::*;
use crate::rdb::{RdbRecord, parse_rdb};

use super::libretro::{V, crc_bytes, make_rdb};

fn md5hex(b: &[u8]) -> String {
    Md5::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + 3) as u8).collect()
}

fn ra_hash_of(console: &str, b: &[u8]) -> String {
    ra_hash(console, &mut Cursor::new(b.to_vec()), b.len() as i64).unwrap_or_else(|e| panic!("{console}: {e}"))
}

#[test]
fn ra_hash_headers() {
    let body = pattern(32 << 10);
    let cat = |a: &[u8], n: usize| [a, &vec![0u8; n]].concat();
    let cases: Vec<(&str, &str, Vec<u8>, bool)> = vec![
        ("iNES header", "nes", cat(b"NES\x1a", 12), true),
        ("Famicom Disk System header", "nes", cat(b"FDS\x1a", 12), true),
        ("NES without a header", "nes", vec![], false),
        ("SNES copier header", "snes", vec![0; 512], true),
        ("Atari 7800 header", "a7800", cat(b"\x01ATARI7800", 118), true),
        ("Lynx header", "lynx", cat(b"LYNX\x00", 59), true),
        ("Lynx without a header", "lynx", vec![], false),
        ("Mega Drive is the whole file", "md", b"SEGA".to_vec(), false),
        ("Game Boy is the whole file", "gb", b"GB".to_vec(), false),
    ];
    for (name, console, header, strip) in cases {
        let file = [header.as_slice(), &body].concat();
        let want = if strip { md5hex(&body) } else { md5hex(&file) };
        assert_eq!(ra_hash_of(console, &file), want, "{name}");
    }
}

#[test]
fn ra_hash_size_rules() {
    // SNES: a header only when the size is 512 more than a whole number of 8 KB blocks.
    let plain = pattern(8192 * 4);
    assert_eq!(ra_hash_of("snes", &plain), md5hex(&plain), "a SNES file with no header lost bytes");
    let odd = pattern(8192 * 4 + 100);
    assert_eq!(ra_hash_of("snes", &odd), md5hex(&odd), "a SNES file of another size lost bytes");
    // PC Engine: the same, in 128 KB blocks.
    let pce = pattern((128 << 10) + 512);
    assert_eq!(ra_hash_of("pce", &pce), md5hex(&pce[512..]), "PC Engine header kept");
    let pce = pattern(8192 + 512); // 512 over 8 KB isn't 512 over 128 KB
    assert_eq!(ra_hash_of("pce", &pce), md5hex(&pce), "PC Engine file cut that has no header");
}

#[test]
fn ra_hash_n64_byte_orders() {
    let z64: Vec<u8> = [&[0x80u8, 0x37, 0x12, 0x40][..], &pattern(4096 - 4)].concat();
    let mut v64 = vec![0u8; z64.len()];
    let mut n64 = vec![0u8; z64.len()];
    for i in (0..z64.len()).step_by(4) {
        v64[i..i + 4].copy_from_slice(&[z64[i + 1], z64[i], z64[i + 3], z64[i + 2]]);
        n64[i..i + 4].copy_from_slice(&[z64[i + 3], z64[i + 2], z64[i + 1], z64[i]]);
    }
    assert!(v64[0] == 0x37 && n64[0] == 0x40, "test data is wrong");
    let want = md5hex(&z64);
    for (name, b) in [("z64", &z64), ("v64", &v64), ("n64", &n64)] {
        assert_eq!(ra_hash_of("n64", b), want, "{name}");
    }
    // Bigger than one read, so the swap has to carry on across reads.
    let big: Vec<u8> = [&[0x37u8, 0x80][..], &pattern((200 << 10) - 2)].concat();
    let mut swapped = big.clone();
    for i in (0..swapped.len() - 1).step_by(2) {
        swapped.swap(i, i + 1);
    }
    assert_eq!(ra_hash_of("n64", &big), md5hex(&swapped), "a big .v64 file isn't swapped throughout");
}

#[test]
fn ra_hash_arcade_and_refusals() {
    assert_eq!(ra_hash_name("/games/arcade/mygame.zip"), md5hex(b"mygame"));
    assert_eq!(ra_hash_name("Name.With.Dots.7z"), md5hex(b"Name.With.Dots"), "only the last extension comes off");
    for c in ["ps1", "saturn", "nds", "nosuch", "arcade"] {
        assert!(matches!(ra_hash(c, &mut Cursor::new(b"x".to_vec()), 1), Err(Error::RaNotCovered)), "{c}");
    }
    assert!(ra_hash("nes", &mut Cursor::new(Vec::new()), RA_MAX_SIZE + 1).is_err(), "an enormous file was read");
    assert!(ra_consoles("gb").len() == 2 && ra_consoles("ps1").is_empty(), "console table");
}

fn mk_rdb_fields() -> Vec<u8> {
    use V::*;
    make_rdb(&[
        vec![
            ("name", S("Mega Game (USA)")),
            ("crc", crc_bytes(0xDEADBEEF)),
            ("serial", B(b"SLUS-00001\r".to_vec())),
            ("users", I(2)),
            ("releaseyear", I(1994)),
            ("releasemonth", I(3)),
            ("developer", S("A Studio")),
            ("genre", S("Action")),
            ("esrb_rating", S("T")),
            ("edge_rating", I(8)),
            ("famitsu_rating", I(36)),
            ("unknown_field", S("skip me")),
        ],
        vec![("crc", crc_bytes(0x11111111)), ("genre", S("Sports"))], // merged in with no name
    ])
}

#[test]
fn parse_rdb_reads_records() {
    let mut got: Vec<RdbRecord> = Vec::new();
    parse_rdb(&mk_rdb_fields(), |r| got.push(r)).unwrap();
    assert_eq!(got.len(), 2);
    let r = &got[0];
    assert!(
        r.name == "Mega Game (USA)"
            && r.has_crc
            && r.crc == 0xDEADBEEF
            && r.serial == "SLUS-00001"
            && r.users == 2
            && r.release_year == 1994
            && r.esrb == "T"
            && r.edge == 8
            && r.famitsu == 36,
        "{r:?}"
    );
}

// parse_rdb takes what comes off the internet: nothing in a file may crash it, or make it
// allocate according to a length the file claims.
#[test]
fn parse_rdb_hostile() {
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("short", b"RARCHDB\x00".to_vec()),
        ("wrong magic", [b"NOTADATA".to_vec(), vec![0; 16]].concat()),
        ("offset past", [b"RARCHDB\x00\xff\xff\xff\xff\xff\xff\xff\xff".to_vec(), vec![0x80]].concat()),
        ("offset low", b"RARCHDB\x00\x00\x00\x00\x00\x00\x00\x00\x01".to_vec()),
    ];
    for (name, b) in cases.drain(..) {
        assert!(parse_rdb(&b, |_| {}).is_err(), "{name}: no error");
    }
    use V::*;
    let good = make_rdb(&[vec![("name", S("Mega Game")), ("crc", crc_bytes(1)), ("users", I(2))]]);
    // Cut anywhere, and with any byte changed: an error at most.
    for i in 0..good.len() {
        let _ = parse_rdb(&good[..i], |_| {});
        let mut m = good.clone();
        m[i] ^= 0xff;
        let _ = parse_rdb(&m, |_| {});
    }
    // Claims of enormous sizes.
    let head = |body: &[u8]| {
        let mut out = b"RARCHDB\x00".to_vec();
        out.extend(((16 + body.len()) as u64).to_be_bytes());
        out.extend(body);
        out
    };
    for b in [
        head(&[0xdf, 0xff, 0xff, 0xff, 0xff]), // a map of 4 billion
        head(&[0xdd, 0xff, 0xff, 0xff, 0xff]), // an array of 4 billion
        head(&[0xdb, 0xff, 0xff, 0xff, 0xff]), // a string of 4 gigabytes
        head(&[0xc6, 0xff, 0xff, 0xff, 0xff]), // the same in binary
        head(&[0x91; 200]),                    // deep nesting
    ] {
        let _ = parse_rdb(&b, |_| {});
    }
}

/// Fixed mutations in place of the Go fuzz test: every parser takes any bytes and any text.
#[test]
fn game_parsers_survive_mutations() {
    let seeds: Vec<(Vec<u8>, &str)> = vec![
        (b"RARCHDB\x00".to_vec(), "Some Game (USA) (Rev 1).sfc"),
        (b"\x81\xa4name\xa1x".to_vec(), "[BIOS] x.bin"),
        (b"SEGA SEGASATURN ".to_vec(), "2001-01-01"),
        (vec![0xff; 4096], "9.5 / 10"),
        (mk_rdb_fields(), "((((  ))))[[[]]] \u{0}\u{ffff}"),
    ];
    let valid = |d: &str| {
        matches!(d.len(), 4 | 7 | 10) && d.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
    };
    for (b, s) in seeds {
        let mut variants = vec![b.clone()];
        for i in (0..b.len()).step_by(b.len().div_ceil(64).max(1)) {
            let mut m = b.clone();
            m[i] ^= 0xff;
            variants.push(m);
            variants.push(b[..i].to_vec());
        }
        for v in variants {
            let _ = parse_rdb(&v, |_| {});
            clean_name(s);
            let d = crate::client::clean_date(s);
            assert!(d.is_empty() || valid(&d), "clean_date({s:?}) = {d:?}");
            crate::wikidata::parse_review(s);
            play_station_serial(&v);
            sega_serial(&v, s);
            iso_file(&v, s, 1 << 20);
        }
    }
}

fn write(dir: &std::path::Path, name: &str, b: &[u8]) -> String {
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn identify_cartridge() {
    let dir = tempfile::tempdir().unwrap();
    let rom = b"cartridge".repeat(4000);
    let plain = write(dir.path(), "plain.gba", &rom);
    let mut x = Identifier::new();
    let id = x.identify(&plain, "gba", "");
    assert!(id.crcs == [crc32fast::hash(&rom)] && id.size == rom.len() as i64, "plain: {id:?}");
    // Copiers' headers: both checksums, as lists hold both kinds.
    let headered = [b"NES\x1a".to_vec(), vec![0; 12], rom.clone()].concat();
    let nes = write(dir.path(), "headered.nes", &headered);
    let id = x.identify(&nes, "nes", "");
    assert!(id.crcs == [crc32fast::hash(&headered), crc32fast::hash(&rom)], "nes: {id:?}");
    let rom2 = vec![b'x'; 1024 * 8];
    let with_header = [vec![0u8; 512], rom2.clone()].concat();
    let smc = write(dir.path(), "copier.smc", &with_header);
    let id = x.identify(&smc, "snes", "");
    assert!(id.crcs.len() == 2 && id.crcs[1] == crc32fast::hash(&rom2), "smc: {id:?}");
    // What can't be read says nothing.
    let missing = dir.path().join("missing.gba");
    assert!(x.identify(&missing.to_string_lossy(), "gba", "").crcs.is_empty());
    x.close();
}

#[test]
fn identify_zip_reads_only_headers() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let rom = b"the cartridge itself, several words long";
    // A stored zip, written by hand (no zip writer is needed for it).
    let mut z: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in [("readme.txt", &b"hello"[..]), ("game.sfc", &rom[..])] {
        let off = z.len() as u32;
        let crc = crc32fast::hash(data);
        z.extend(b"PK\x03\x04");
        z.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend(crc.to_le_bytes());
        z.extend((data.len() as u32).to_le_bytes());
        z.extend((data.len() as u32).to_le_bytes());
        z.extend((name.len() as u16).to_le_bytes());
        z.extend([0, 0]);
        z.extend(name.as_bytes());
        z.extend(data);
        central.extend(b"PK\x01\x02");
        central.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend(crc.to_le_bytes());
        central.extend((data.len() as u32).to_le_bytes());
        central.extend((data.len() as u32).to_le_bytes());
        central.extend((name.len() as u16).to_le_bytes());
        central.extend([0u8; 12]);
        central.extend(off.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let cd_off = z.len() as u32;
    z.extend(&central);
    z.write_all(b"PK\x05\x06").unwrap();
    z.extend([0, 0, 0, 0, 2, 0, 2, 0]);
    z.extend((central.len() as u32).to_le_bytes());
    z.extend(cd_off.to_le_bytes());
    z.extend([0, 0]);
    let p = write(dir.path(), "game.zip", &z);
    if !super::archive_worker() {
        return;
    }
    let mut x = Identifier::new();
    let id = x.identify(&p, "snes", "");
    assert!(id.crcs == [crc32fast::hash(rom)] && id.size == rom.len() as i64, "{id:?}");
    x.close();
}

#[test]
fn identify_seven_zip() {
    // A file the archive tests made, with one game in it.
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../wittyplay-archive/testdata/cart.7z");
    if !p.exists() {
        eprintln!("the archive tests' file isn't here");
        return;
    }
    if !super::archive_worker() {
        return;
    }
    let mut x = Identifier::new();
    let id = x.identify(&p.to_string_lossy(), "snes", "");
    assert!(!id.crcs.is_empty(), "no checksum from a .7z: {id:?}");
    x.close();
}

/// Builds the least of a disc image: a volume descriptor, a root folder, one file.
fn make_iso(sector: usize, offset: usize, name: &str, content: &[u8]) -> Vec<u8> {
    const LBA: usize = 24;
    let mut out = vec![0u8; (LBA + 4) * sector];
    let mut put = |s: usize, b: &[u8]| out[s * sector + offset..s * sector + offset + b.len()].copy_from_slice(b);
    let mut pvd = vec![0u8; 2048];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[156 + 2..156 + 6].copy_from_slice(&(LBA as u32).to_le_bytes());
    pvd[156 + 10..156 + 14].copy_from_slice(&2048u32.to_le_bytes());
    put(16, &pvd);
    let mut dir = vec![0u8; 2048];
    let mut rec = vec![0u8; 33 + name.len()];
    rec[0] = rec.len() as u8;
    rec[2..6].copy_from_slice(&(LBA as u32 + 1).to_le_bytes());
    rec[10..14].copy_from_slice(&(content.len() as u32).to_le_bytes());
    rec[32] = name.len() as u8;
    rec[33..].copy_from_slice(name.as_bytes());
    dir[..rec.len()].copy_from_slice(&rec);
    put(LBA, &dir);
    put(LBA + 1, content);
    out
}

#[test]
fn disc_serials() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let cnf = b"BOOT = cdrom:\\SLUS_005.94;1\r\nTCB = 4\r\n";
    let cases: Vec<(&str, &str, Vec<u8>, &str)> = vec![
        ("ps1-cooked.iso", "ps1", make_iso(2048, 0, "SYSTEM.CNF;1", cnf), "SLUS-00594"),
        ("ps1-raw.bin", "ps1", make_iso(2352, 24, "SYSTEM.CNF;1", cnf), "SLUS-00594"),
        ("ps2.iso", "ps2", make_iso(2048, 0, "SYSTEM.CNF;1", b"BOOT2 = cdrom0:\\SCES_123.45;1\r\n"), "SCES-12345"),
        ("psp.iso", "psp", make_iso(2048, 0, "UMD_DATA.BIN;1", b"ULUS-10041|abc|"), "ULUS-10041"),
        ("noboot.iso", "ps1", make_iso(2048, 0, "SYSTEM.CNF;1", b"BOOT = cdrom:\\PSX.EXE;1\r\n"), ""),
        ("junk.iso", "ps1", vec![0xff; 100000], ""),
        ("short.bin", "ps1", b"short".to_vec(), ""),
    ];
    let mut x = Identifier::new();
    for (name, console, data, want) in cases {
        let id = x.identify(&write(d, name, &data), console, "");
        assert_eq!(id.serial, want, "{name}");
    }
    // GameCube: six characters, and the mark that says it's a GameCube disc.
    let mut gc = vec![0u8; 4096];
    gc[..6].copy_from_slice(b"GMGE01");
    gc[0x1c..0x20].copy_from_slice(&0xc2339f3du32.to_be_bytes());
    assert_eq!(x.identify(&write(d, "gc.iso", &gc), "gc", "").serial, "GMGE01");
    let mut not_gc = vec![0u8; 4096];
    not_gc[..6].copy_from_slice(b"GMGE01");
    assert_eq!(x.identify(&write(d, "notgc.iso", &not_gc), "gc", "").serial, "", "not a gc disc");
    // Sega: raw sectors, with the system's name 16 bytes in.
    let mut saturn = vec![0u8; 4096];
    saturn[0x10..0x20].copy_from_slice(b"SEGA SEGASATURN ");
    saturn[0x30..0x39].copy_from_slice(b"MK-81022 ");
    assert_eq!(x.identify(&write(d, "saturn.bin", &saturn), "saturn", "").serial, "MK-81022");
    let mut cd = vec![0u8; 4096];
    cd[0x10..0x1e].copy_from_slice(b"SEGADISCSYSTEM");
    cd[0x193..0x19e].copy_from_slice(b"T-12345    ");
    assert_eq!(x.identify(&write(d, "segacd.bin", &cd), "segacd", "").serial, "T-12345");
    // A cue sheet's first track, staying in its own folder.
    let track = write(d, "Disc Game (Track 01).bin", &make_iso(2352, 24, "SYSTEM.CNF;1", cnf));
    let base = std::path::Path::new(&track).file_name().unwrap().to_string_lossy().into_owned();
    let cue = write(d, "Disc Game.cue", format!("FILE \"{base}\" BINARY\n  TRACK 01 MODE2/2352\n").as_bytes());
    assert_eq!(x.identify(&cue, "ps1", "").serial, "SLUS-00594", "cue");
    let escape = write(d, "escape.cue", b"FILE \"../../secret.bin\" BINARY\n");
    let id = x.identify(&escape, "ps1", "");
    assert!(id.serial.is_empty() && id.crcs.is_empty(), "a cue reached outside its folder: {id:?}");
    x.close();
}
