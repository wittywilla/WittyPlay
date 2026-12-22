// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a file's first bytes say it is. These few fields are read by hand rather than with a
//! full parser: this file is hostile until proven otherwise, and nothing here needs more than a
//! handful of fixed offsets.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::util::{Error, Result, err, go_arch, go_os, library_ext};

/// Binary is what a file's first bytes say it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binary {
    /// `pe`, `elf` or `macho`.
    pub format: String,
    /// `windows`, `linux` or `darwin`; an ELF file of any other Unix has its name, or `linux`.
    pub os: String,
    /// `amd64`, `arm64`, `386`, `arm`, `riscv64`, and so on.
    pub arch: String,
    /// A shared library rather than a program.
    pub library: bool,
    /// It can load on this server.
    pub matches: bool,
}

impl Binary {
    /// Names it for people: "Windows, x86-64".
    pub fn describe(&self) -> String {
        let name = match self.os.as_str() {
            "windows" => "Windows",
            "linux" => "Linux",
            "darwin" => "macOS",
            other => other,
        };
        let arch = match self.arch.as_str() {
            "amd64" => "x86-64",
            "arm64" => "ARM 64-bit",
            "386" => "x86 32-bit",
            "arm" => "ARM 32-bit",
            other => other,
        };
        format!("{name}, {arch}")
    }

    /// Says why a file can't be used on this server, or "" when it can.
    pub fn refusal(&self) -> String {
        if !self.matches {
            let here = Binary { os: go_os().into(), arch: go_arch().into(), ..Binary::default() };
            return format!(
                "This core is built for {}, and this server is {}. Get the build for this server instead.",
                self.describe(),
                here.describe()
            );
        }
        if !self.library {
            return format!("This is a program, not a library. A libretro core is a library that ends in {}.", library_ext());
        }
        String::new()
    }
}

/// Looks at a file's headers. It says plainly when a file isn't a program library at all, and
/// answers only for the file itself: `matches` says whether its format and processor are this
/// server's.
pub fn read_binary(path: &Path) -> Result<Binary> {
    let mut f = File::open(path)?;
    parse_binary(&mut f, go_os(), go_arch())
}

const NOT_LIBRARY: &str = "This isn't a program library";

/// Reads as many bytes as there are, up to the buffer, at an offset. Returns how many.
fn read_at<R: Read + Seek>(f: &mut R, buf: &mut [u8], off: u64) -> io::Result<usize> {
    f.seek(SeekFrom::Start(off))?;
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Like [`read_at`], but a short read is an error.
fn read_exact_at<R: Read + Seek>(f: &mut R, buf: &mut [u8], off: u64) -> bool {
    matches!(read_at(f, buf, off), Ok(n) if n == buf.len())
}

fn u16le(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32le(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn u32be(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Reads the headers of what `f` holds, for a server of this operating system and processor
/// (named as the build list does).
pub fn parse_binary<R: Read + Seek>(f: &mut R, goos: &str, goarch: &str) -> Result<Binary> {
    let mut head = [0u8; 64];
    let n = read_at(f, &mut head, 0)?;
    let h = &head[..n];
    let mut out = if n >= 2 && h[0] == b'M' && h[1] == b'Z' {
        parse_pe(f, h)?
    } else if n >= 20 && &h[..4] == b"\x7fELF" {
        parse_elf(h)?
    } else if n >= 8 && is_macho(h) {
        parse_macho(f, h, goarch)?
    } else {
        return err(format!("{NOT_LIBRARY}{}.", looks_like(h)));
    };
    out.matches = match out.format.as_str() {
        "pe" => goos == "windows",
        "macho" => goos == "darwin",
        _ => goos != "windows" && goos != "darwin",
    };
    if out.format == "elf" {
        if out.os.is_empty() {
            out.os = "linux".into();
        }
        if out.os != "linux" && out.os != goos {
            out.matches = false;
        }
    }
    out.matches = out.matches && out.arch == goarch;
    Ok(out)
}

/// A guess that makes the error more useful: people do upload the wrong thing from a download
/// page.
fn looks_like(h: &[u8]) -> &'static str {
    // Leading spaces, line ends and a byte order mark don't count.
    let mut s = h;
    loop {
        match s {
            [b' ' | b'\t' | b'\r' | b'\n', rest @ ..] => s = rest,
            [0xef, 0xbb, 0xbf, rest @ ..] => s = rest,
            _ => break,
        }
    }
    let lower: Vec<u8> = s.iter().map(u8::to_ascii_lowercase).collect();
    if h.is_empty() {
        ": the file is empty"
    } else if lower.starts_with(b"<!doctype") || lower.starts_with(b"<html") {
        ": it's a web page, so the address may be for the page about a core and not the core itself"
    } else if lower.starts_with(b"#!") {
        ": it's a script"
    } else if h.starts_with(b"PK\x03\x04") {
        ": it's a zip archive"
    } else if h.starts_with(&[0x1f, 0x8b]) {
        ": it's a gzip archive; unpack it first, or use a .zip"
    } else if h.starts_with(b"7z\xbc\xaf\x27\x1c") {
        ": it's a 7-Zip archive; unpack it first, or use a .zip"
    } else {
        ""
    }
}

fn parse_pe<R: Read + Seek>(f: &mut R, h: &[u8]) -> Result<Binary> {
    if h.len() < 64 {
        return err(format!("{NOT_LIBRARY}: it's too short to be one."));
    }
    let off = u32le(h, 60) as i64;
    let damaged = || Error(format!("{NOT_LIBRARY}: its Windows header is damaged."));
    if off <= 0 || off > 1 << 24 {
        return Err(damaged());
    }
    let mut coff = [0u8; 24];
    if !read_exact_at(f, &mut coff, off as u64) || &coff[..4] != b"PE\0\0" {
        return Err(damaged());
    }
    let machine = u16le(&coff, 4);
    let arch = match machine {
        0x8664 => "amd64".to_string(),
        0xaa64 => "arm64".to_string(),
        0x14c => "386".to_string(),
        0x1c4 => "arm".to_string(),
        m => format!("machine {m:#x}"),
    };
    const FILE_DLL: u16 = 0x2000;
    Ok(Binary { format: "pe".into(), os: "windows".into(), arch, library: u16le(&coff, 22) & FILE_DLL != 0, matches: false })
}

fn parse_elf(h: &[u8]) -> Result<Binary> {
    let big = match h[5] {
        1 => false,
        2 => true,
        _ => return err(format!("{NOT_LIBRARY}: its Linux header is damaged.")),
    };
    let u16at = |i: usize| if big { u16::from_be_bytes([h[i], h[i + 1]]) } else { u16le(h, i) };
    const ET_DYN: u16 = 3;
    let os = match h[7] {
        9 => "freebsd",
        12 => "openbsd",
        2 => "netbsd",
        _ => "",
    };
    let machine = u16at(18);
    let arch = match machine {
        62 => "amd64".to_string(),
        183 => "arm64".to_string(),
        3 => "386".to_string(),
        40 => "arm".to_string(),
        243 => "riscv64".to_string(),
        8 => "mips".to_string(),
        20 => "ppc".to_string(),
        21 => "ppc64".to_string(),
        22 => "s390x".to_string(),
        m => format!("machine {m}"),
    };
    Ok(Binary { format: "elf".into(), os: os.into(), arch, library: u16at(16) == ET_DYN, matches: false })
}

fn is_macho(h: &[u8]) -> bool {
    let m = u32be(h, 0);
    matches!(m, 0xfeedface | 0xfeedfacf | 0xcefaedfe | 0xcffaedfe) || is_fat(h)
}

/// Tells a universal binary from a Java class, which starts with the same magic but with a much
/// larger number where the architecture count goes.
fn is_fat(h: &[u8]) -> bool {
    h.len() >= 8 && u32be(h, 0) == 0xcafebabe && u32be(h, 4) > 0 && u32be(h, 4) < 32
}

fn macho_arch(cpu: u32) -> String {
    match cpu {
        0x0100_0007 => "amd64".into(),
        0x0100_000c => "arm64".into(),
        7 => "386".into(),
        12 => "arm".into(),
        c => format!("machine {c:#x}"),
    }
}

fn parse_macho<R: Read + Seek>(f: &mut R, h: &[u8], goarch: &str) -> Result<Binary> {
    const DYLIB: u32 = 6;
    const BUNDLE: u32 = 8;
    if is_fat(h) {
        // A universal file holds several; report the one this server would load.
        let n = u32be(h, 4);
        let mut out = Binary { format: "macho".into(), os: "darwin".into(), ..Binary::default() };
        for i in 0..n {
            let mut e = [0u8; 20];
            if !read_exact_at(f, &mut e, 8 + i as u64 * 20) {
                return err(format!("{NOT_LIBRARY}: its macOS header is damaged."));
            }
            let arch = macho_arch(u32be(&e, 0));
            if out.arch.is_empty() || arch == goarch {
                out.arch = arch;
                let mut inner = [0u8; 16];
                if read_exact_at(f, &mut inner, u32be(&e, 8) as u64) {
                    let ty = u32le(&inner, 12);
                    out.library = ty == DYLIB || ty == BUNDLE;
                }
            }
        }
        return Ok(out);
    }
    if h.len() < 16 {
        return err(format!("{NOT_LIBRARY}: it's too short to be one."));
    }
    let little = h[0] == 0xce || h[0] == 0xcf;
    let u32at = |i: usize| if little { u32le(h, i) } else { u32be(h, i) };
    let ty = u32at(12);
    Ok(Binary {
        format: "macho".into(),
        os: "darwin".into(),
        arch: macho_arch(u32at(4)),
        library: ty == DYLIB || ty == BUNDLE,
        matches: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn pe(machine: u16, chars: u16) -> Vec<u8> {
        let mut b = vec![0u8; 0x100];
        b[..2].copy_from_slice(b"MZ");
        b[60..64].copy_from_slice(&0x40u32.to_le_bytes());
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        b[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
        b[0x44 + 18..0x44 + 20].copy_from_slice(&chars.to_le_bytes());
        b
    }
    fn elf(class: u8, data: u8, ty: u16, machine: u16) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = class;
        b[5] = data;
        b[16..18].copy_from_slice(&ty.to_le_bytes());
        b[18..20].copy_from_slice(&machine.to_le_bytes());
        b
    }
    fn macho(cpu: u32, ty: u32) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(&0xfeedfacfu32.to_le_bytes());
        b[4..8].copy_from_slice(&cpu.to_le_bytes());
        b[12..16].copy_from_slice(&ty.to_le_bytes());
        b
    }
    fn fat() -> Vec<u8> {
        let mut b = vec![0u8; 0x2000];
        b[..4].copy_from_slice(&0xcafebabeu32.to_be_bytes());
        b[4..8].copy_from_slice(&2u32.to_be_bytes());
        b[8..12].copy_from_slice(&0x0100_0007u32.to_be_bytes());
        b[16..20].copy_from_slice(&0x1000u32.to_be_bytes());
        b[28..32].copy_from_slice(&0x0100_000cu32.to_be_bytes());
        b[36..40].copy_from_slice(&0x1800u32.to_be_bytes());
        b[0x180c..0x1810].copy_from_slice(&6u32.to_le_bytes());
        b[0x100c..0x1010].copy_from_slice(&6u32.to_le_bytes());
        b
    }

    #[test]
    fn parse_binary_reads_what_a_file_says_it_is() {
        // name, file, goos, goarch, matches, library
        type Case<'a> = (&'a str, Vec<u8>, &'a str, &'a str, bool, bool);
        let cases: Vec<Case> = vec![
            ("windows core on windows", pe(0x8664, 0x2022), "windows", "amd64", true, true),
            ("windows program, not a library", pe(0x8664, 0x0022), "windows", "amd64", true, false),
            ("32-bit windows core", pe(0x14c, 0x2022), "windows", "amd64", false, true),
            ("windows core on linux", pe(0x8664, 0x2022), "linux", "amd64", false, true),
            ("linux core on linux", elf(2, 1, 3, 62), "linux", "amd64", true, true),
            ("linux program", elf(2, 1, 2, 62), "linux", "amd64", true, false),
            ("arm core on x86", elf(2, 1, 3, 183), "linux", "amd64", false, true),
            ("linux core on windows", elf(2, 1, 3, 62), "windows", "amd64", false, true),
            ("mac core on a mac", macho(0x0100_000c, 6), "darwin", "arm64", true, true),
            ("intel mac core on arm", macho(0x0100_0007, 6), "darwin", "arm64", false, true),
            ("universal mac core", fat(), "darwin", "arm64", true, true),
        ];
        for (name, file, goos, goarch, matches, lib) in cases {
            let got = parse_binary(&mut Cursor::new(file), goos, goarch).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(got.matches == matches && got.library == lib, "{name}: got {got:?}");
        }
    }

    #[test]
    fn parse_binary_says_plainly_what_isnt_a_library() {
        let mut far = pe(0x8664, 0x2022);
        far[60..64].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        let mut java = vec![0u8; 16];
        java[..4].copy_from_slice(&0xcafebabeu32.to_be_bytes());
        java[4..8].copy_from_slice(&65u32.to_be_bytes());
        let mut damaged = b"MZ".to_vec();
        damaged.extend(vec![0u8; 100]);
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            ("empty", vec![], "empty"),
            ("text", b"hello there, this is not a library".to_vec(), "isn't a program library"),
            ("web page", b"<!DOCTYPE html><html>".to_vec(), "web page"),
            ("script", b"#!/bin/sh\nrm -rf /".to_vec(), "script"),
            ("zip", b"PK\x03\x04aaaa".to_vec(), "zip"),
            ("gzip", vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0], "gzip"),
            ("damaged windows header", damaged, "damaged"),
            ("windows header pointing nowhere", far, "damaged"),
            ("java class", java, "isn't a program library"),
        ];
        for (name, file, says) in cases {
            match parse_binary(&mut Cursor::new(file), "linux", "amd64") {
                Err(e) if e.0.contains(says) => {}
                other => panic!("{name}: got {other:?}"),
            }
        }
    }

    #[test]
    fn describe_and_refusal_use_the_words_people_know() {
        let b = Binary { os: "windows".into(), arch: "amd64".into(), ..Binary::default() };
        assert_eq!(b.describe(), "Windows, x86-64");
        let program = Binary { matches: true, ..Binary::default() };
        assert!(program.refusal().starts_with("This is a program, not a library."));
        assert!(Binary::default().refusal().starts_with("This core is built for"));
        let ok = Binary { matches: true, library: true, ..Binary::default() };
        assert_eq!(ok.refusal(), "");
    }
}
