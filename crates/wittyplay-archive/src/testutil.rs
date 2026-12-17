// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small archives made in the tests, since nothing here writes them for real. Shared by the unit
//! tests and the integration tests.
#![allow(dead_code, missing_docs)]

use std::io::Write;
use std::path::{Path, PathBuf};

pub struct ZipFile {
    pub name: String,
    pub data: Vec<u8>,
    pub mode: Option<u32>,
}

impl ZipFile {
    pub fn new(name: &str, data: &[u8]) -> Self {
        ZipFile { name: name.into(), data: data.to_vec(), mode: None }
    }
    pub fn with_mode(name: &str, data: &[u8], mode: u32) -> Self {
        ZipFile { name: name.into(), data: data.to_vec(), mode: Some(mode) }
    }
}

fn le16(b: &mut Vec<u8>, n: u16) {
    b.extend_from_slice(&n.to_le_bytes());
}
fn le32(b: &mut Vec<u8>, n: u32) {
    b.extend_from_slice(&n.to_le_bytes());
}
fn le64(b: &mut Vec<u8>, n: u64) {
    b.extend_from_slice(&n.to_le_bytes());
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// One entry as it goes in a zip: the method, the checksum and sizes it claims, and the bytes.
pub struct RawEntry {
    pub name: Vec<u8>,
    pub method: u16,
    pub crc: u32,
    pub packed: Vec<u8>,
    pub size: u32,
    pub mode: Option<u32>,
}

pub fn zip_bytes_raw(entries: &[RawEntry], comment: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let at = b.len() as u32;
        b.extend_from_slice(b"PK\x03\x04");
        le16(&mut b, 20);
        le16(&mut b, 0x800);
        le16(&mut b, e.method);
        le32(&mut b, 0);
        le32(&mut b, e.crc);
        le32(&mut b, e.packed.len() as u32);
        le32(&mut b, e.size);
        le16(&mut b, e.name.len() as u16);
        le16(&mut b, 0);
        b.extend_from_slice(&e.name);
        b.extend_from_slice(&e.packed);
        central.extend_from_slice(b"PK\x01\x02");
        le16(&mut central, if e.mode.is_some() { 3 << 8 | 20 } else { 20 });
        le16(&mut central, 20);
        le16(&mut central, 0x800);
        le16(&mut central, e.method);
        le32(&mut central, 0);
        le32(&mut central, e.crc);
        le32(&mut central, e.packed.len() as u32);
        le32(&mut central, e.size);
        le16(&mut central, e.name.len() as u16);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le32(&mut central, e.mode.map_or(0, |m| m << 16));
        le32(&mut central, at);
        central.extend_from_slice(&e.name);
    }
    let start = b.len() as u64;
    b.extend_from_slice(&central);
    let n = entries.len();
    if n >= 0xffff {
        let at = b.len() as u64;
        b.extend_from_slice(b"PK\x06\x06");
        le64(&mut b, 44);
        le16(&mut b, 45);
        le16(&mut b, 45);
        le32(&mut b, 0);
        le32(&mut b, 0);
        le64(&mut b, n as u64);
        le64(&mut b, n as u64);
        le64(&mut b, central.len() as u64);
        le64(&mut b, start);
        b.extend_from_slice(b"PK\x06\x07");
        le32(&mut b, 0);
        le64(&mut b, at);
        le32(&mut b, 1);
    }
    b.extend_from_slice(b"PK\x05\x06");
    le16(&mut b, 0);
    le16(&mut b, 0);
    le16(&mut b, n.min(0xffff) as u16);
    le16(&mut b, n.min(0xffff) as u16);
    le32(&mut b, if n >= 0xffff { 0xffff_ffff } else { central.len() as u32 });
    le32(&mut b, if n >= 0xffff { 0xffff_ffff } else { start as u32 });
    le16(&mut b, comment.len() as u16);
    b.extend_from_slice(comment);
    b
}

pub fn zip_bytes_with_comment(files: &[ZipFile], comment: &[u8]) -> Vec<u8> {
    let entries: Vec<RawEntry> = files
        .iter()
        .map(|f| RawEntry {
            name: f.name.clone().into_bytes(),
            method: if f.name.ends_with('/') { 0 } else { 8 },
            crc: crc32fast::hash(&f.data),
            packed: if f.name.ends_with('/') { Vec::new() } else { deflate(&f.data) },
            size: f.data.len() as u32,
            mode: f.mode,
        })
        .collect();
    zip_bytes_raw(&entries, comment)
}

pub fn zip_bytes(files: &[ZipFile]) -> Vec<u8> {
    zip_bytes_with_comment(files, b"")
}

pub fn write_zip(p: &Path, files: &[ZipFile]) {
    std::fs::write(p, zip_bytes(files)).unwrap();
}

pub struct TarFile {
    pub name: String,
    pub data: Vec<u8>,
    pub kind: u8,
    pub link: String,
    /// What the header says the size is, when it isn't the data's.
    pub size: Option<u64>,
}

impl TarFile {
    pub fn new(name: &str, data: &[u8]) -> Self {
        TarFile { name: name.into(), data: data.to_vec(), kind: b'0', link: String::new(), size: None }
    }
    pub fn kind(name: &str, kind: u8, link: &str) -> Self {
        TarFile { name: name.into(), data: Vec::new(), kind, link: link.into(), size: None }
    }
}

pub fn tar_bytes(files: &[TarFile]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in files {
        let mut h = [0u8; 512];
        let name = f.name.as_bytes();
        h[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
        h[100..107].copy_from_slice(b"0000644");
        h[108..115].copy_from_slice(b"0000000");
        h[116..123].copy_from_slice(b"0000000");
        let size = f.size.unwrap_or(f.data.len() as u64);
        let s = if size >= 1 << 33 {
            // Base-256 for a size an octal field can't hold.
            let mut field = [0u8; 12];
            field[0] = 0x80;
            field[4..].copy_from_slice(&size.to_be_bytes());
            field.to_vec()
        } else {
            format!("{size:011o}\0").into_bytes()
        };
        h[124..136].copy_from_slice(&s);
        h[136..147].copy_from_slice(b"00000000000");
        h[156] = f.kind;
        let l = f.link.as_bytes();
        h[157..157 + l.len().min(100)].copy_from_slice(&l[..l.len().min(100)]);
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(&f.data);
        out.extend(std::iter::repeat_n(0u8, (512 - f.data.len() % 512) % 512));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

pub fn gz_bytes(data: &[u8], name: &str) -> Vec<u8> {
    let mut b = flate2::GzBuilder::new();
    if !name.is_empty() {
        b = b.filename(name);
    }
    let mut w = b.write(Vec::new(), flate2::Compression::fast());
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

pub fn xz_bytes(data: &[u8]) -> Vec<u8> {
    let mut w = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

pub fn zst_bytes(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

pub fn write(p: &Path, data: &[u8]) -> PathBuf {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, data).unwrap();
    p.to_path_buf()
}

/// The fixture archives made by the real tools.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name)
}

pub fn copy_fixture(dir: &Path, name: &str) -> PathBuf {
    write(&dir.join(name), &std::fs::read(fixture(name)).unwrap())
}

pub fn join(s: &[String]) -> String {
    s.join(" | ")
}
