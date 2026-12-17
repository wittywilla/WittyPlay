// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A program's own version, where the system keeps one in the file: Windows does, others don't.

use std::path::Path;

/// A program's own version, where the system keeps one in the file (Windows does, others don't),
/// as `major.minor.build`; empty when there's none.
pub fn file_version(p: &Path) -> String {
    #[cfg(windows)]
    {
        pe_file_version_of(p)
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        String::new()
    }
}

#[cfg(windows)]
fn pe_file_version_of(p: &Path) -> String {
    use std::io::Read;
    // The resources of a program are far under this; a file whose resources are larger is passed over.
    let Ok(f) = std::fs::File::open(p) else { return String::new() };
    let mut b = Vec::new();
    if f.take(64 << 20).read_to_end(&mut b).is_err() {
        return String::new();
    }
    pe_file_version(&b).unwrap_or_default()
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Reads the fixed file version out of a Windows program's resource section: looks for the
/// `VS_FIXEDFILEINFO` signature within the section and gives `major.minor.build` of
/// `dwFileVersion`. Pure parsing, so it's the same everywhere.
pub fn pe_file_version(b: &[u8]) -> Option<String> {
    if b.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3c)?;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let nsec = u16_at(b, pe + 6)?;
    let opt = u16_at(b, pe + 20)?;
    let sections = pe + 24 + opt;
    for i in 0..nsec {
        let s = sections + i * 40;
        if b.get(s..s + 5)? != b".rsrc" {
            continue;
        }
        let size = u32_at(b, s + 16)?;
        let off = u32_at(b, s + 20)?;
        let rs = b.get(off..off.checked_add(size.min(1 << 20))?.min(b.len()))?;
        let sig = 0xFEEF04BDu32.to_le_bytes();
        let at = rs.windows(4).position(|w| w == sig)?;
        let ms = u32_at(rs, at + 8)?;
        let ls = u32_at(rs, at + 12)?;
        return Some(format!("{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_version_from_a_resource_section() {
        let mut b = vec![0u8; 0x200];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // one section
        b[0x94..0x96].copy_from_slice(&0xe0u16.to_le_bytes()); // optional header size
        let s = 0x80 + 24 + 0xe0;
        b.resize(0x400, 0);
        b[s..s + 5].copy_from_slice(b".rsrc");
        b[s + 16..s + 20].copy_from_slice(&0x100u32.to_le_bytes());
        b[s + 20..s + 24].copy_from_slice(&0x300u32.to_le_bytes());
        b[0x300..0x304].copy_from_slice(&0xFEEF04BDu32.to_le_bytes());
        b[0x308..0x30c].copy_from_slice(&((2u32 << 16) | 7).to_le_bytes());
        b[0x30c..0x310].copy_from_slice(&(12345u32 << 16).to_le_bytes());
        assert_eq!(pe_file_version(&b).as_deref(), Some("2.7.12345"));
        assert_eq!(pe_file_version(b"not a program"), None);
    }
}
