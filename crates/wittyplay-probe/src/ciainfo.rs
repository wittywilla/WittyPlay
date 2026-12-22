// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `cia-info`: says what a 3DS install package's own bytes say about whether it's encrypted, with
//! each byte's place in the file, for someone to check for themselves. It reads and prints; it never
//! decrypts anything, and it doesn't print a whole title key, which is no use to anyone reading
//! this. With `-hash` it also reads every content through.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use sha2::{Digest, Sha256};
use wittyplay_core::threeds::inspect_3ds;

use crate::flags::{Spec, parse};

const CIA_INFO_FLAGS: &[Spec] =
    &[Spec::on("hash", "false", "check each content against the checksum in the table of contents, which covers its plain bytes")];

/// How much a signature takes before what it signs, by its kind.
pub fn sig_skip_of(kind: u32) -> u64 {
    match kind {
        0x10000 | 0x10003 => 4 + 0x200 + 0x3C,
        0x10001 | 0x10004 => 4 + 0x100 + 0x3C,
        _ => 4 + 0x3C + 0x40,
    }
}

/// Text up to the first zero byte.
pub fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Whether a field has anything in it.
pub fn zero_word(b: &[u8]) -> &'static str {
    if b.iter().any(|&c| c != 0) { "filled in" } else { "all zero" }
}

/// What the bytes where a program's magic belongs say.
pub fn magic_word(b: &[u8]) -> &'static str {
    if b == b"NCCH" { "there it is, readable" } else { "not it, so this content is scrambled at the package's layer" }
}

/// Bytes in hex, with no gaps (`%x`).
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect()
}

/// Bytes in hex, a space between each (`% x`).
pub fn spaced(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect::<Vec<_>>().join(" ")
}

fn align64(n: u64) -> u64 {
    (n + 63) & !63
}

/// Reads from a place in the file; what lies past its end is zeros.
fn read_at(f: &mut File, at: u64, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    if f.seek(SeekFrom::Start(at)).is_err() {
        return b;
    }
    let mut got = 0;
    while got < n {
        match f.read(&mut b[got..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => got += k,
        }
    }
    b
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Says what an install package's bytes say, a line at a time.
pub fn describe(path: &Path, hash: bool) -> Result<Vec<String>, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let h = read_at(&mut f, 0, 0x20);
    let (head_len, cert_len, tik_len, tmd_len) =
        (u64::from(le32(&h)), u64::from(le32(&h[8..])), u64::from(le32(&h[12..])), u64::from(le32(&h[16..])));
    let (meta_len, content_len) = (u64::from(le32(&h[20..])), le64(&h[24..]));
    if head_len != 0x2020 {
        return Err("this isn't a 3DS install package: its header length isn't 0x2020".into());
    }
    let tik = align64(align64(head_len) + cert_len);
    let tmd = align64(tik + tik_len);
    let contents = align64(tmd + tmd_len);
    let mut out = vec![format!(
        "File size {size}. Header at 0: certificates {cert_len}, ticket {tik_len}, table of contents {tmd_len}, meta {meta_len}, contents {content_len}."
    )];
    if tik_len > 0 {
        let sig = sig_skip_of(be32(&read_at(&mut f, tik, 4)));
        let b = read_at(&mut f, tik + sig, 0x100);
        out.push(format!(
            "Ticket at {tik:#x}: issuer {:?}. Title key field at {:#x} starts {} and is {}; common key index at {:#x} is {}.",
            cstr(&b[..0x40]),
            tik + sig + 0x7F,
            hex(&b[0x7F..0x83]),
            zero_word(&b[0x7F..0x8F]),
            tik + sig + 0xB1,
            b[0xB1]
        ));
        out.push("  A title key here is itself encrypted. A package keeps its ticket whether or not its contents are still encrypted, so this says nothing alone.".into());
    }
    let sig = sig_skip_of(be32(&read_at(&mut f, tmd, 4)));
    let th = read_at(&mut f, tmd + sig, 0xC4);
    let count = usize::from(be16(&th[0x9E..]));
    out.push(format!("Table of contents at {tmd:#x}: title {}, version {}, {count} contents.", hex(&th[0x4C..0x54]), be16(&th[0x9C..])));
    let mut at = contents;
    for i in 0..count.min(64) {
        let rec_at = tmd + sig + 0xC4 + 64 * 0x24 + i as u64 * 0x30;
        let rec = read_at(&mut f, rec_at, 0x30);
        let (flags, len) = (be16(&rec[6..]), be64(&rec[8..]));
        let (magic, ncch) = (read_at(&mut f, at + 0x100, 4), read_at(&mut f, at + 0x188, 8));
        out.push(format!(
            "Content {}, id {}: mark at {:#x} is {flags:#06x} (bit 0 is \"encrypted\"), {len} bytes, at {at:#x}.",
            be16(&rec[4..]),
            be32(&rec),
            rec_at + 6
        ));
        out.push(format!("  Bytes at {:#x}, where \"NCCH\" belongs: {} ({}).", at + 0x100, spaced(&magic), magic_word(&magic)));
        if magic == b"NCCH" {
            out.push(format!(
                "  NCCH flags at {:#x}: {}. Crypto method (byte 3) {:#04x}, platform (byte 4) {:#04x}; byte 7 {:#04x}: FixedCryptoKey {}, NoCrypto {}, SeedCrypto {}.",
                at + 0x188,
                spaced(&ncch),
                ncch[3],
                ncch[4],
                ncch[7],
                ncch[7] & 1 != 0,
                ncch[7] & 4 != 0,
                ncch[7] & 0x20 != 0
            ));
        } else {
            out.push(format!(
                "  So the flags at {:#x} are scrambled too, and mean nothing until the package's own layer is taken off.",
                at + 0x188
            ));
        }
        if hash {
            let got = hash_range(&mut f, at, len)?;
            let same = if got.as_slice() == &rec[16..48] {
                "these match, so these are the plain bytes"
            } else {
                "these differ, so these aren't the plain bytes"
            };
            out.push(format!(
                "  Checksum in the table of contents {}..., of the bytes in this file {}...: {same}.",
                hex(&rec[16..24]),
                hex(&got[..8])
            ));
        }
        at += len;
    }
    let t = inspect_3ds(path)?;
    out.push(if t.encrypted {
        "Verdict: encrypted. It's refused, and nothing here can change that.".into()
    } else {
        "Verdict: not encrypted. It imports and plays.".into()
    });
    Ok(out)
}

/// The checksum of a stretch of the file, read through.
fn hash_range(f: &mut File, at: u64, len: u64) -> Result<Vec<u8>, String> {
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut s = Sha256::new();
    let mut left = len;
    let mut buf = vec![0u8; 1 << 20];
    while left > 0 {
        let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        s.update(&buf[..n]);
        left -= n as u64;
    }
    Ok(s.finalize().to_vec())
}

/// Prints what a package's bytes say.
pub fn cia_info(args: &[String]) -> Result<(), String> {
    let p = parse("cia-info", &[CIA_INFO_FLAGS], args)?;
    if p.args.len() != 1 {
        return Err("usage: cia-info [-hash] file.cia".into());
    }
    for l in describe(Path::new(&p.args[0]), p.is_on("hash"))? {
        println!("{l}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testcia::{TEST_PROGRAM_ID, build_cia, build_ncch};

    fn package(key: Option<[u8; 16]>) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.cia");
        std::fs::write(&p, build_cia(&build_ncch(TEST_PROGRAM_ID), TEST_PROGRAM_ID, key)).unwrap();
        (dir, p)
    }

    #[test]
    fn signatures_skip_by_their_kind() {
        assert_eq!(sig_skip_of(0x10000), 0x240);
        assert_eq!(sig_skip_of(0x10003), 0x240);
        assert_eq!(sig_skip_of(0x10001), 0x140);
        assert_eq!(sig_skip_of(0x10004), 0x140);
        assert_eq!(sig_skip_of(0x10005), 0x80);
        assert_eq!(sig_skip_of(7), 0x80);
    }

    #[test]
    fn small_readers_of_bytes_say_what_they_see() {
        assert_eq!(cstr(b"abc\0def"), "abc");
        assert_eq!(cstr(b"abc"), "abc");
        assert_eq!(cstr(b""), "");
        assert_eq!(zero_word(&[0, 0]), "all zero");
        assert_eq!(zero_word(&[0, 1]), "filled in");
        assert_eq!(magic_word(b"NCCH"), "there it is, readable");
        assert!(magic_word(b"\x01\x02\x03\x04").starts_with("not it"));
        assert_eq!(hex(&[0x4E, 0x01]), "4e01");
        assert_eq!(spaced(&[0x4E, 0x01]), "4e 01");
        assert_eq!(spaced(&[]), "");
    }

    #[test]
    fn a_plain_package_is_described_and_called_not_encrypted() {
        let (_dir, p) = package(None);
        let lines = describe(&p, false).unwrap();
        assert!(lines[0].starts_with("File size "), "{}", lines[0]);
        assert!(lines[0].contains("certificates 2560, ticket 848, table of contents"));
        assert!(lines.iter().any(|l| l.starts_with("Ticket at 0x2a40: issuer \"Root-CA00000003-XS0000000c\".")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("is all zero")));
        assert!(lines.iter().any(|l| l.contains("1 contents.")));
        assert!(lines.iter().any(|l| l.contains("is 0x0000 (bit 0")), "the mark says plain");
        assert!(lines.iter().any(|l| l.contains("4e 43 43 48 (there it is, readable)")));
        assert!(lines.iter().any(|l| l.contains("NoCrypto true")));
        assert!(lines.iter().any(|l| l.contains("FixedCryptoKey false") && l.contains("SeedCrypto false")));
        assert_eq!(lines.last().unwrap(), "Verdict: not encrypted. It imports and plays.");
    }

    #[test]
    fn a_package_that_kept_its_ticket_shows_the_marks_and_is_still_called_plain() {
        let (_dir, p) = package(Some([0xAB; 16]));
        let lines = describe(&p, false).unwrap();
        assert!(lines.iter().any(|l| l.contains("starts abababab and is filled in")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("is 0x0001 (bit 0")), "the mark says encrypted");
        assert_eq!(lines.last().unwrap(), "Verdict: not encrypted. It imports and plays.");
    }

    #[test]
    fn the_hash_option_checks_each_content_against_the_table() {
        let (_dir, p) = package(None);
        let lines = describe(&p, true).unwrap();
        assert!(lines.iter().any(|l| l.contains("these match, so these are the plain bytes")), "{lines:?}");
        // Change one byte of the program and the checksum no longer holds.
        let mut b = std::fs::read(&p).unwrap();
        let at = b.len() - crate::testcia::META_LEN - 100;
        b[at] ^= 0xFF;
        std::fs::write(&p, b).unwrap();
        let lines = describe(&p, true).unwrap();
        assert!(lines.iter().any(|l| l.contains("these differ, so these aren't the plain bytes")), "{lines:?}");
    }

    #[test]
    fn a_file_that_is_not_a_package_is_said_to_be_one_and_so_is_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.cia");
        std::fs::write(&p, vec![0u8; 100]).unwrap();
        assert_eq!(describe(&p, false).unwrap_err(), "this isn't a 3DS install package: its header length isn't 0x2020");
        assert!(describe(&dir.path().join("none"), false).unwrap_err().contains("none"));
        assert_eq!(cia_info(&[]).unwrap_err(), "usage: cia-info [-hash] file.cia");
    }
}
