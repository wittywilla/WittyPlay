// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the tests share: zip files, a fetcher that answers from memory, a host that moves a file,
//! and the real shared library the fake core builds into.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use crate::fetch::{Fetch, FetchError, FetchRequest, Fetched, NativeVerify};

/// One zip entry for [`make_zip`]: name, bytes, and a Unix mode (0 for none).
pub struct ZipEntry {
    pub name: String,
    pub body: Vec<u8>,
    pub mode: u32,
}

pub fn entry(name: &str, body: &[u8]) -> ZipEntry {
    ZipEntry { name: name.into(), body: body.to_vec(), mode: 0 }
}

pub fn make_zip(entries: Vec<ZipEntry>) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for e in entries {
        let mut o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        if e.mode & 0o170000 == 0o120000 {
            w.add_symlink(e.name.clone(), String::from_utf8_lossy(&e.body).into_owned(), o).unwrap();
            continue;
        }
        if e.mode != 0 {
            o = o.unix_permissions(e.mode);
        }
        w.start_file(e.name.clone(), o).unwrap();
        w.write_all(&e.body).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// A zip of name and text pairs.
pub fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    make_zip(files.iter().map(|(n, s)| entry(n, s.as_bytes())).collect())
}

pub type Handler = Box<dyn Fn(&FetchRequest<'_>) -> Result<Fetched, FetchError> + Send + Sync>;

/// A fetcher that is a function.
pub struct FakeFetch(pub Handler);

impl Fetch for FakeFetch {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        (self.0)(req)
    }
}

/// An answer with a status and a body.
pub fn answer(status: u16, url: &str, body: Vec<u8>) -> Fetched {
    Fetched { status, final_url: url.into(), content_length: Some(body.len() as u64), body: Box::new(Cursor::new(body)) }
}

/// A host that moves the file into a folder and says where.
pub struct MoveInto(pub PathBuf);

impl NativeVerify for MoveInto {
    fn verify(&self, file: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.0).map_err(|e| e.to_string())?;
        let to = self.0.join(file.file_name().unwrap());
        std::fs::rename(file, &to).map_err(|e| e.to_string())?;
        Ok(to)
    }
}

/// Where cargo put the fake core: beside the test program, or in `deps` of a folder above it, or
/// (with cargo's newer build-dir layout) in `build/<crate>/<hash>/out`.
pub fn fake_core_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) {
        "wittyplay_fakecore.dll"
    } else if cfg!(target_os = "macos") {
        "libwittyplay_fakecore.dylib"
    } else {
        "libwittyplay_fakecore.so"
    };
    for dir in exe.ancestors().skip(1) {
        for p in [dir.join(name), dir.join("deps").join(name)] {
            if p.exists() {
                return p;
            }
        }
        if let Ok(hashes) = std::fs::read_dir(dir.join("build").join("wittyplay-fakecore")) {
            let newest = hashes
                .flatten()
                .map(|h| h.path().join("out").join(name))
                .filter(|p| p.exists())
                .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
            if let Some(p) = newest {
                return p;
            }
        }
    }
    panic!("the fake core isn't built beside {} or above it", exe.display());
}

/// A library that passes every check made before a test-load.
pub fn good_core_bytes() -> Vec<u8> {
    std::fs::read(fake_core_path()).unwrap()
}

/// A library for a platform this server isn't, with a header real enough to be believed. It holds
/// no code: the server must refuse it on its header.
pub fn foreign_core_bytes() -> Vec<u8> {
    let machine: u16 = if cfg!(target_arch = "x86_64") && !cfg!(windows) && !cfg!(target_os = "macos") { 183 } else { 62 };
    let mut b = vec![0u8; 64];
    b[..4].copy_from_slice(b"\x7fELF");
    b[4] = 2;
    b[5] = 1;
    b[6] = 1;
    b[16..18].copy_from_slice(&3u16.to_le_bytes());
    b[18..20].copy_from_slice(&machine.to_le_bytes());
    b
}
