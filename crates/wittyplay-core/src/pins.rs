// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a release pins: `native.json` names the only cores that run, each with its hash. A core is
//! checked at every load, on the very file that is then loaded.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// `native.json` as it was when this crate was built.
const EMBEDDED: &str = include_str!("../../../native.json");

/// The largest core that is read to check it.
const MAX_SIZE: u64 = 1 << 30;

/// One entry of `native.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Pin {
    /// The file's name.
    pub name: String,
    /// Its hash, in hex.
    pub sha256: String,
    /// `linux`, `macos` or `windows`.
    pub os: String,
    /// `x86_64` or `aarch64`.
    pub arch: String,
    /// `library` or `program`.
    pub kind: String,
    /// Its size.
    pub size: u64,
}

/// The list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pins(Vec<Pin>);

/// A core that matched its pin. It keeps the file open: load [`Checked::from`], and nothing else.
#[derive(Debug)]
pub struct Checked {
    file: File,
    from: String,
}

impl Checked {
    /// The path that loads exactly the file that was checked.
    pub fn from(&self) -> &str {
        &self.from
    }

    /// Keeps the file open for the life of the process, as long as the core is loaded.
    pub fn keep(self) {
        std::mem::forget(self.file);
    }
}

impl Pins {
    /// The list this crate was built with.
    pub fn embedded() -> Pins {
        Pins::parse(EMBEDDED).unwrap_or_default()
    }

    /// Reads a `native.json`; `None` when it can't be read.
    pub fn parse(json: &str) -> Option<Pins> {
        serde_json::from_str(json).ok().map(Pins)
    }

    /// The pin of a core's file for this system.
    pub fn library(&self, file_name: &str) -> Option<&Pin> {
        self.0
            .iter()
            .find(|p| p.kind == "library" && p.name == file_name && p.os == std::env::consts::OS && p.arch == std::env::consts::ARCH)
    }

    /// Opens a core and compares it with its pin. The error is for people.
    pub fn open(&self, path: &Path) -> Result<Checked, String> {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let Some(pin) = self.library(name) else {
            return Err(format!("{name} isn't a core this version of WittyPlay lists, so it wasn't loaded."));
        };
        let changed =
            || format!("{name} isn't the file this version of WittyPlay was made with, so it wasn't loaded. Install the core again.");
        open_matching(path, name, Some(pin.size), &pin.sha256, changed)
    }

    /// Opens a core an administrator added and compares it with the hash it was approved with.
    pub fn approved(path: &Path, sha256: &str) -> Result<Checked, String> {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let changed = || format!("{name} isn't the file that was approved, so it wasn't loaded. Approve it again.");
        open_matching(path, name, None, sha256, changed)
    }
}

fn open_matching(path: &Path, name: &str, want_size: Option<u64>, sha256: &str, changed: impl Fn() -> String) -> Result<Checked, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // Nobody else can write or replace the file while it's open.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
    let mut file = options.open(path).map_err(|e| format!("{name} can't be read: {e}"))?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("{name} can't be read: {e}"))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > MAX_SIZE {
            return Err(changed());
        }
        hash.update(&buf[..n]);
    }
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if want_size.is_some_and(|w| w != size) || !sum.eq_ignore_ascii_case(sha256) {
        return Err(changed());
    }
    // On macOS a file opened again by its handle goes on where this one stopped reading.
    file.rewind().map_err(|e| format!("{name} can't be read: {e}"))?;
    let from = from_handle(&file, path);
    Ok(Checked { file, from })
}

#[cfg(target_os = "linux")]
fn from_handle(file: &File, _path: &Path) -> String {
    format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(file))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn from_handle(file: &File, _path: &Path) -> String {
    format!("/dev/fd/{}", std::os::fd::AsRawFd::as_raw_fd(file))
}

#[cfg(not(unix))]
fn from_handle(_file: &File, path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned(name: &str, body: &[u8]) -> Pins {
        let sum: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        let size = body.len();
        Pins::parse(&format!(r#"[{{"name":"{name}","sha256":"{sum}","os":"{os}","arch":"{arch}","kind":"library","size":{size}}}]"#))
            .unwrap()
    }

    #[test]
    fn only_listed_and_unchanged_cores_open() {
        let dir = tempfile::tempdir().unwrap();
        let core = dir.path().join("a_libretro.so");
        std::fs::write(&core, b"core").unwrap();
        let pins = pinned("a_libretro.so", b"core");
        let ok = pins.open(&core).unwrap();
        let sum: String = Sha256::digest(b"core").iter().map(|b| format!("{b:02x}")).collect();
        assert!(Pins::approved(&core, &sum).is_ok());
        assert!(Pins::approved(&core, &"0".repeat(64)).is_err());
        assert_eq!(std::fs::read(ok.from()).unwrap(), b"core");
        // Windows lets nobody change the file while it's open.
        #[cfg(windows)]
        assert!(std::fs::write(&core, b"else").is_err());
        drop(ok);
        std::fs::write(&core, b"else").unwrap();
        assert!(pins.open(&core).is_err(), "a changed file");
        let other = dir.path().join("b_libretro.so");
        std::fs::write(&other, b"core").unwrap();
        assert!(pins.open(&other).is_err(), "a file that isn't listed");
    }
}
