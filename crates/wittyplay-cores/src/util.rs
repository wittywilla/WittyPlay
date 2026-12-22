// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small helpers the rest of the crate shares.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// What went wrong, in the words a person is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error(e.to_string())
    }
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Error(s)
    }
}

impl From<&str> for Error {
    fn from(s: &str) -> Self {
        Error(s.to_string())
    }
}

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Makes an [`Error`] from text.
pub(crate) fn err<T>(s: impl Into<String>) -> Result<T> {
    Err(Error(s.into()))
}

/// Whether a core's name is one this server will use as a file name: lower-case letters, digits,
/// `_` and `-`, starting with a letter or digit, at most 64 long.
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    if b.is_empty() || b.len() > 64 {
        return false;
    }
    let first = b[0].is_ascii_lowercase() || b[0].is_ascii_digit();
    first && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// This platform's shared library extension, with its dot.
pub fn library_ext() -> &'static str {
    if cfg!(windows) {
        ".dll"
    } else if cfg!(target_os = "macos") {
        ".dylib"
    } else {
        ".so"
    }
}

/// What a core's file is called here.
pub fn file_name(id: &str) -> String {
    format!("{id}_libretro{}", library_ext())
}

/// The operating system as the messages and the build list name it: `darwin` for macOS.
pub(crate) fn go_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

/// The processor as the messages and the build list name it: `amd64`, `arm64`.
pub(crate) fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        other => other,
    }
}

/// A Windows device name, which can't be a file name however it is spelled.
pub(crate) fn reserved_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = lower.split('.').next().unwrap_or("");
    let b = base.as_bytes();
    matches!(base, "con" | "prn" | "aux" | "nul")
        || (b.len() == 4 && (base.starts_with("com") || base.starts_with("lpt")) && b[3].is_ascii_digit())
}

/// `n` random bytes as hex.
pub(crate) fn random_hex(n: usize) -> Result<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| Error(e.to_string()))?;
    Ok(hex(&b))
}

/// Bytes as lower-case hex.
pub fn hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

/// Gives the file its mode as it makes it. The module's sandbox refuses chmod, so setting the mode
/// afterwards would stop every core from installing. The bytes go to a temporary name in the same
/// folder first, then it is renamed over the real one in one step.
pub(crate) fn write_file(path: &Path, b: &[u8], mode: u32) -> Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tries = 0;
    let (mut tmp, tmp_path) = loop {
        let p = dir.join(format!(".core-{}", random_hex(8)?));
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        set_mode(&mut o, mode);
        match o.open(&p) {
            Ok(f) => break (f, p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries <= 8 => tries += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let result = tmp.write_all(b).and_then(|_| tmp.flush());
    drop(tmp);
    let result = result.and_then(|_| fs::rename(&tmp_path, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result.map_err(Into::into)
}

#[cfg(unix)]
pub(crate) fn set_mode(o: &mut fs::OpenOptions, mode: u32) {
    use std::os::unix::fs::OpenOptionsExt;
    o.mode(mode);
}

#[cfg(not(unix))]
pub(crate) fn set_mode(_: &mut fs::OpenOptions, _: u32) {}

/// Whether anything is at this path, a link included.
pub(crate) fn path_exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Whether a character is a format character (Unicode's Cf), such as a right-to-left override.
pub(crate) fn is_format_char(c: char) -> bool {
    matches!(c as u32,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}
