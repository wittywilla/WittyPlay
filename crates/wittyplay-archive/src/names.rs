// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What an archive's name and first bytes say it is, and the checks on names inside one.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::error::{ERR_UNSAFE, Error, Result};

/// A 7-Zip archive.
pub(crate) const FORMAT_7Z: &str = "7z";
/// A zip.
pub(crate) const FORMAT_ZIP: &str = "zip";
/// A RAR.
pub(crate) const FORMAT_RAR: &str = "rar";
/// A tar with no compression.
pub(crate) const FORMAT_TAR: &str = "tar";
/// A file compressed by itself is named for how; a compressed tar is [`TAR_PREFIX`] and that.
pub(crate) const FORMAT_GZ: &str = "gz";
pub(crate) const FORMAT_BZ2: &str = "bz2";
pub(crate) const FORMAT_XZ: &str = "xz";
pub(crate) const FORMAT_ZST: &str = "zst";
pub(crate) const TAR_PREFIX: &str = "tar+";

/// The longest name inside an archive that's accepted.
pub(crate) const MAX_NAME_LEN: usize = 1024;

/// archiveSuffixes are in the order to try them, longest first where one ends another.
const ARCHIVE_SUFFIXES: [(&str, &str); 18] = [
    (".7z", FORMAT_7Z),
    (".7z.001", FORMAT_7Z),
    (".zip", FORMAT_ZIP),
    (".rar", FORMAT_RAR),
    (".tar", FORMAT_TAR),
    (".tar.gz", "tar+gz"),
    (".tgz", "tar+gz"),
    (".gz", FORMAT_GZ),
    (".tar.bz2", "tar+bz2"),
    (".tbz2", "tar+bz2"),
    (".tbz", "tar+bz2"),
    (".bz2", FORMAT_BZ2),
    (".tar.xz", "tar+xz"),
    (".txz", "tar+xz"),
    (".xz", FORMAT_XZ),
    (".tar.zst", "tar+zst"),
    (".tzst", "tar+zst"),
    (".zst", FORMAT_ZST),
];

/// Says whether a file's name is one of the kinds of archive a game library can read.
pub fn is_archive(name: &str) -> bool {
    !name_format(name).is_empty()
}

pub(crate) fn name_format(name: &str) -> &'static str {
    match_suffix(name).0
}

/// Finds what makes a name an archive's: the format, and how long that part is.
fn match_suffix(name: &str) -> (&'static str, usize) {
    let n = name.as_bytes();
    let (mut format, mut length) = ("", 0);
    for (suffix, f) in ARCHIVE_SUFFIXES {
        if n.len() >= suffix.len() && n[n.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes()) && suffix.len() > length {
            (format, length) = (f, suffix.len());
        }
    }
    (format, length)
}

static LATER_VOLUME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.part0*([2-9]|[1-9][0-9]+)\.rar$").expect("a fixed pattern"));
static FIRST_RAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.part0*1\.rar$").expect("a fixed pattern"));
static FIRST_VOLUME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.part0*1$").expect("a fixed pattern"));

/// The second and later parts of a split RAR. They are read through the first part, and aren't
/// games by themselves.
pub fn is_later_volume(name: &str) -> bool {
    LATER_VOLUME.is_match(name)
}

/// Whether `name` is another part of the split archive whose first part is `first`: the rest of a
/// `.part1.rar`, or of a `.7z.001`.
pub fn is_volume_of(name: &str, first: &str) -> bool {
    if let (Some(at), Some(part)) = (FIRST_RAR.find(first), LATER_VOLUME.find(name)) {
        return first[..at.start()] == name[..part.start()];
    }
    let stem = first.len().saturating_sub(3);
    name != first
        && first.len() == name.len()
        && first.to_ascii_lowercase().ends_with(".7z.001")
        && first.as_bytes()[..stem] == name.as_bytes()[..stem]
        && name.as_bytes()[stem..].iter().all(u8::is_ascii_digit)
}

/// A name's ending: from the last dot after the last slash.
pub(crate) fn ext(name: &str) -> &str {
    let sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    for (i, c) in name.char_indices().rev() {
        if sep(c) {
            break;
        }
        if c == '.' {
            return &name[i..];
        }
    }
    ""
}

/// A slash path's ending: from the last dot after the last slash.
pub(crate) fn path_ext(name: &str) -> &str {
    let base_start = name.rfind('/').map_or(0, |i| i + 1);
    match name[base_start..].rfind('.') {
        Some(i) => &name[base_start + i..],
        None => "",
    }
}

/// The last element of a slash path.
pub(crate) fn slash_base(name: &str) -> &str {
    let t = name.trim_end_matches('/');
    if t.is_empty() {
        return if name.is_empty() { "." } else { "/" };
    }
    t.rsplit('/').next().unwrap_or(t)
}

/// An archive's name without what makes it an archive: "Game (USA).tar.gz", "Game (USA).part1.rar"
/// and "Game (USA).7z.001" are all "Game (USA)". Region and dump tags stay.
pub fn base_name(name: &str) -> String {
    let (format, n) = match_suffix(name);
    if format.is_empty() {
        let e = ext(name);
        return name[..name.len() - e.len()].to_string();
    }
    let base = &name[..name.len() - n];
    if format == FORMAT_RAR {
        return FIRST_VOLUME.replace(base, "").into_owned();
    }
    base.to_string()
}

/// Looks at the first bytes, since files get renamed: a .zip that is really a .7z should work
/// rather than fail. The name decides anything without a signature.
pub(crate) fn sniff(p: &Path) -> Result<String> {
    let mut f = File::open(p)?;
    let mut b = [0u8; 512];
    let mut n = 0;
    while n < b.len() {
        match f.read(&mut b[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let head = &b[..n];
    let mut by_name = name_format(&p.to_string_lossy()).to_string();
    if by_name.is_empty() && n >= 262 && &head[257..262] == b"ustar" {
        by_name = FORMAT_TAR.to_string(); // named something else, a comic's .cbt for one
    }
    let starts = |s: &[u8]| head.starts_with(s);
    Ok(if starts(&[b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c]) {
        FORMAT_7Z.to_string()
    } else if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") {
        FORMAT_ZIP.to_string()
    } else if starts(b"Rar!\x1a\x07") {
        FORMAT_RAR.to_string()
    } else if starts(&[0x1f, 0x8b]) {
        compressed(FORMAT_GZ, &by_name)
    } else if starts(b"BZh") {
        compressed(FORMAT_BZ2, &by_name)
    } else if starts(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        compressed(FORMAT_XZ, &by_name)
    } else if starts(&[0x28, 0xb5, 0x2f, 0xfd]) {
        compressed(FORMAT_ZST, &by_name)
    } else {
        by_name
    })
}

/// The signature says how it's compressed, and the name says if it's a tar.
fn compressed(how: &str, by_name: &str) -> String {
    if by_name.starts_with(TAR_PREFIX) { format!("{TAR_PREFIX}{how}") } else { how.to_string() }
}

/// Checks a name from inside an archive and makes it a plain relative path with forward slashes.
/// Anything that climbs out, is absolute, names a drive or a device, or can't be a file name here,
/// is `unsafe`.
pub(crate) fn clean_name(raw: &str) -> Result<String> {
    let unsafe_name = || Error::Archive(ERR_UNSAFE);
    if raw.is_empty() || raw.len() > MAX_NAME_LEN {
        return Err(unsafe_name());
    }
    let n = raw.replace('\\', "/");
    let b = n.as_bytes();
    if n.starts_with('/') || (b.len() >= 2 && b[1] == b':') {
        return Err(unsafe_name());
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in n.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err(unsafe_name()),
            _ => {}
        }
        if seg.chars().any(|r| (r as u32) < 0x20 || r as u32 == 0x7f) {
            return Err(unsafe_name());
        }
        if cfg!(windows)
            && (seg.contains(['<', '>', ':', '"', '|', '?', '*']) || seg.ends_with('.') || seg.ends_with(' ') || is_reserved_name(seg))
        {
            return Err(unsafe_name());
        }
        parts.push(seg);
    }
    let out = parts.join("/");
    if out.is_empty() {
        return Err(unsafe_name());
    }
    Ok(out)
}

/// Whether a name is a plain relative path with forward slashes that stays inside the folder it is put in: the rule
/// for names from inside an archive, with nothing changed.
pub fn inside_name(name: &str) -> bool {
    clean_name(name).is_ok_and(|n| n == name)
}

/// The names Windows keeps for devices, with or without an extension.
fn is_reserved_name(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// What archivers and desktops leave behind: never part of a game.
pub(crate) fn clutter(name: &str) -> bool {
    name.to_lowercase().split('/').any(|seg| {
        seg == "__macosx" || seg == "@eadir" || seg == ".ds_store" || seg == "thumbs.db" || seg == "desktop.ini" || seg.starts_with("._")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_name_strips_what_makes_an_archive() {
        for (input, want) in [
            ("Game (USA).7z", "Game (USA)"),
            ("Game (USA) [!].zip", "Game (USA) [!]"),
            ("Game (USA).tar.gz", "Game (USA)"),
            ("Game.TGZ", "Game"),
            ("Game.part1.rar", "Game"),
            ("Game.part01.rar", "Game"),
            ("Game.sfc.gz", "Game.sfc"),
            ("Dr. Who.7z", "Dr. Who"),
            ("Game (USA).7z.001", "Game (USA)"),
            ("Game.tar.xz", "Game"),
            ("Game.tbz2", "Game"),
            ("Game.sfc.zst", "Game.sfc"),
            ("Game.tar.ZST", "Game"),
        ] {
            assert_eq!(base_name(input), want, "{input}");
        }
        assert!(is_later_volume("Game.part2.rar"));
        assert!(is_later_volume("Game.part10.RAR"));
        assert!(!is_later_volume("Game.part1.rar"));
        assert!(!is_later_volume("Game.part01.rar"));
        assert!(!is_later_volume("Game.rar"));
        for (name, first, is) in [
            ("Game.part2.rar", "Game.part1.rar", true),
            ("Game.part11.rar", "Game.part01.rar", true),
            ("Game.part1.rar", "Game.part1.rar", false),
            ("Other.part2.rar", "Game.part1.rar", false),
            ("Game.part2.rar", "Game.rar", false),
            ("Game.7z.002", "Game.7z.001", true),
            ("Game.7z.001", "Game.7z.001", false),
            ("Gamé.7z.002", "Game.7z.001", false),
            ("Game.7z.txt", "Game.7z.001", false),
        ] {
            assert_eq!(is_volume_of(name, first), is, "{name} of {first}");
        }
    }

    #[test]
    fn is_archive_follows_the_suffixes() {
        assert!(is_archive("a.7z.001") && is_archive("A.TAR.GZ") && is_archive("a.tzst"));
        assert!(!is_archive("a.sfc") && !is_archive("a.7z.002"));
    }

    #[test]
    fn good_names_are_fine() {
        for ok in ["a/b.sfc", "./a.sfc", "a//b.sfc", "Game (USA) [!].sfc", "ゲーム.sfc"] {
            assert!(clean_name(ok).is_ok(), "{ok:?} should be fine");
        }
        assert_eq!(clean_name("./a//b.sfc").unwrap(), "a/b.sfc");
    }

    #[test]
    fn names_that_climb_out_are_unsafe() {
        for evil in [
            "../evil.sfc",
            "..\\evil.sfc",
            "a/../../evil.sfc",
            "/etc/evil.sfc",
            "C:\\evil.sfc",
            "C:/evil.sfc",
            "a\x00b.sfc",
            "\\\\server\\share\\evil.sfc",
            "",
            ".",
        ] {
            assert!(matches!(clean_name(evil), Err(e) if e.is(&ERR_UNSAFE)), "{evil:?}");
        }
        assert!(clean_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn clutter_is_what_desktops_leave() {
        assert!(clutter("__MACOSX/._Game.sfc") && clutter("a/.DS_Store") && clutter("Thumbs.db") && clutter("x/._y"));
        assert!(!clutter("Game.sfc"));
    }

    /// The old fuzz test as fixed names: whatever comes back is a local path.
    #[test]
    fn clean_name_only_returns_local_paths() {
        for s in [
            "game.bin",
            "../x",
            "..\\x",
            "/abs",
            "C:x",
            "a/../../b",
            "CON",
            "a\0b",
            "x:stream",
            "",
            "con.txt",
            "a/./b",
            "a//b",
            ".",
            "..",
            "a/..",
            "\\\\s\\x",
            "~",
            " a ",
            "a.",
            "COM1",
            "NUL.sfc",
            "\u{202e}x",
        ] {
            if let Ok(out) = clean_name(s) {
                assert!(!out.is_empty() && !out.starts_with('/') && !out.contains('\0'), "clean_name({s:?}) = {out:?}");
                assert!(!out.split('/').any(|p| p == ".." || p == "." || p.is_empty()), "clean_name({s:?}) = {out:?}");
                assert!(!out.contains('\\') && !out.contains(':'), "clean_name({s:?}) = {out:?}");
            }
        }
    }
}
