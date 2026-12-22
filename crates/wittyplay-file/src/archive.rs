//! A game's own .wittyplay is a ZIP archive: manifest.json (the same JSON as a bare file) and the
//! pictures it names, under images/. Everything in it is checked against the limits below before
//! any of it is used, and anything past one refuses the whole file: it is a sidecar anyone could
//! have left. Nothing in it is ever run, fetched or followed.

use crate::check::{Error, MAX_SCREENSHOTS, msg, refuse};
use crate::model::{Authorship, Tool};
use crate::{Doc, MAX_SIZE, imagehdr, rfc3339};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::time::SystemTime;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The whole archive.
pub const MAX_FILE: usize = 64 << 20;
/// The most members.
pub const MAX_MEMBERS: usize = 256;
/// One picture, unpacked.
pub const MAX_IMAGE: usize = 16 << 20;
/// A picture's width and height.
pub const MAX_PIXELS: u32 = 8192;
/// A member this version doesn't use, unpacked.
pub const MAX_OTHER: usize = 4 << 20;
/// Everything unpacked.
pub const MAX_UNPACKED: usize = 128 << 20;
/// Unpacked size over packed size, for anything over 1 MB.
pub const MAX_RATIO: u64 = 100;
/// The archive member that holds the manifest.
pub const MANIFEST_NAME: &str = "manifest.json";
/// The media type of the archive form.
pub const ARCHIVE_MEDIA_TYPE: &str = "application/vnd.wittyplay+zip";

/// Says whether data looks like a ZIP (rather than a bare JSON file).
pub fn is_archive(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04")
}

/// Says whether `name` is a safe archive member name: letters, digits, dot, dash, underscore and
/// space, in at most three folders, and nothing that climbs out.
pub fn valid_member_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    if parts.len() > 4 || name.contains("..") {
        return false;
    }
    parts.iter().all(|p| {
        let b = p.as_bytes();
        !b.is_empty()
            && b.len() <= 100
            && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
            && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || b" ._-".contains(c))
    })
}

pub(crate) fn is_image_member(name: &str) -> bool {
    name.to_lowercase().starts_with("images/")
}

type Members = (Vec<u8>, BTreeMap<String, Vec<u8>>);

pub(crate) fn read_archive(data: &[u8]) -> Result<Members, Error> {
    let mut zr = ZipArchive::new(Cursor::new(data)).map_err(|e| refuse("", format!("the archive can't be read: {e}")))?;
    if zr.len() > MAX_MEMBERS {
        return Err(refuse("", format!("the archive has more than {MAX_MEMBERS} members")));
    }
    let mut manifest = None;
    let mut files = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut total = 0usize;
    for i in 0..zr.len() {
        let (name, usize_, csize, encrypted, method, mode) = {
            let f = zr.by_index_raw(i).map_err(|e| refuse("", format!("the archive can't be read: {e}")))?;
            (
                String::from_utf8_lossy(f.name_raw()).into_owned(),
                f.size(),
                f.compressed_size(),
                f.encrypted(),
                f.compression(),
                f.unix_mode(),
            )
        };
        if name.ends_with('/') && usize_ == 0 {
            continue; // a folder
        }
        if !valid_member_name(&name) {
            return Err(refuse(&name, "a member's name has to be a plain relative name (letters, digits, . _ - and space)"));
        }
        let key = name.to_lowercase();
        if !seen.insert(key.clone()) {
            return Err(refuse(&name, "the archive holds this name twice"));
        }
        if encrypted {
            return Err(refuse(&name, "encrypted members are not allowed"));
        }
        if method != CompressionMethod::Stored && method != CompressionMethod::Deflated {
            return Err(refuse(&name, "only stored and deflated members are allowed"));
        }
        let regular = match mode {
            Some(m) => m & 0o170000 == 0 || m & 0o170000 == 0o100000,
            None => true,
        };
        if !regular {
            return Err(refuse(&name, "only ordinary files are allowed (no links)"));
        }
        let limit = if key == MANIFEST_NAME {
            MAX_SIZE
        } else if is_image_member(&name) {
            MAX_IMAGE
        } else {
            MAX_OTHER
        };
        if usize_ > limit as u64 {
            return Err(refuse(&name, format!("larger than {} KB unpacked", limit >> 10)));
        }
        if usize_ > 1 << 20 && csize > 0 && usize_ / csize > MAX_RATIO {
            return Err(refuse(&name, "packed too tightly to be ordinary content"));
        }
        let b = {
            let f = zr.by_index(i).map_err(|e| refuse(&name, e.to_string()))?;
            let mut b = Vec::new();
            f.take(limit as u64 + 1).read_to_end(&mut b).map_err(|e| refuse(&name, format!("can't be unpacked: {e}")))?;
            if b.len() > limit {
                return Err(refuse(&name, format!("larger than {} KB unpacked", limit >> 10)));
            }
            b
        };
        total += b.len();
        if total > MAX_UNPACKED {
            return Err(refuse("", format!("the archive unpacks to more than {} MB", MAX_UNPACKED >> 20)));
        }
        if key == MANIFEST_NAME {
            manifest = Some(b);
        } else if is_image_member(&name) {
            check_image(&name, &b).map_err(|e| refuse(&name, e.to_string()))?;
            files.insert(name, b);
        } else {
            files.insert(name, b); // kept, never used
        }
    }
    match manifest {
        Some(m) => Ok((m, files)),
        None => Err(refuse("", format!("the archive has no {MANIFEST_NAME}"))),
    }
}

/// The picture types a .wittyplay may hold, by extension, and what each really is.
pub const IMAGE_EXTS: &[(&str, &str)] = &[(".jpg", "jpeg"), (".jpeg", "jpeg"), (".png", "png"), (".webp", "webp")];

fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if !name[i..].contains('/') => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// Checks that `b` is a picture of the type its name says, of a sensible size.
pub fn check_image(name: &str, b: &[u8]) -> Result<(), Error> {
    let Some((_, want)) = IMAGE_EXTS.iter().find(|(e, _)| *e == ext_of(name)) else {
        return Err(msg("pictures have to be .jpg, .png or .webp"));
    };
    if b.len() > MAX_IMAGE {
        return Err(msg(format!("pictures can be {} MB at most", MAX_IMAGE >> 20)));
    }
    let Some(cfg) = imagehdr::decode_config(b) else {
        return Err(msg("not a picture that can be read"));
    };
    if cfg.format != *want {
        return Err(msg(format!("the name says {want} but it is {}", cfg.format)));
    }
    if cfg.width == 0 || cfg.height == 0 || cfg.width > MAX_PIXELS || cfg.height > MAX_PIXELS {
        return Err(msg(format!("pictures can be {MAX_PIXELS} pixels across at most")));
    }
    Ok(())
}

/// A picture's file extension by what it is, empty when it is none this format holds.
pub fn image_type(b: &[u8]) -> &'static str {
    match imagehdr::decode_config(b).map(|c| c.format) {
        Some("jpeg") => ".jpg",
        Some("png") => ".png",
        Some("webp") => ".webp",
        _ => "",
    }
}

impl Doc {
    pub(crate) fn ensure_game(&mut self) {
        self.game.get_or_insert_with(Default::default);
    }

    /// Puts a file in the order it is written: languages in their usual form, ids on cheats that
    /// have none, and pictures nothing names any more dropped (other members are kept, unused).
    pub fn tidy(&mut self) {
        if let Some(g) = &mut self.game {
            for (i, c) in g.cheats.iter_mut().enumerate() {
                if c.id.is_empty() {
                    c.id = format!("cheat-{}", i + 1);
                }
            }
            g.artwork.0.retain(|_, p| !p.is_empty());
        }
        let mut used = std::collections::HashSet::new();
        if let Some(g) = &self.game {
            used.extend(g.artwork.values().flat_map(|p| p.iter().cloned()));
            used.extend(g.screenshots.iter().cloned());
        }
        self.files.retain(|name, _| !is_image_member(name) || used.contains(name));
        self.tidy_languages();
    }

    /// Records who saved the file and with what, now.
    pub fn stamp(&mut self, author: &str, tool: &str, tool_version: &str, now: SystemTime) {
        let a = self.authorship.get_or_insert_with(Authorship::default);
        let ts = rfc3339::format(rfc3339::secs_of(now));
        if a.created.is_empty() {
            a.created = ts.clone();
        }
        a.updated = ts;
        if !author.is_empty() {
            a.author = author.to_string();
        }
        if !tool.is_empty() {
            let t = a.tool.get_or_insert_with(Tool::default);
            t.name = tool.to_string();
            t.version = tool_version.to_string();
        }
    }

    /// Checks the file and writes it as an archive: manifest.json first (stored, so it can be read
    /// without unpacking), then the pictures in name order. The same content gives the same bytes.
    pub fn encode_archive(&mut self) -> Result<Vec<u8>, Error> {
        self.tidy();
        self.validate()?;
        let man = self.encode()?;
        if man.len() > MAX_SIZE {
            return Err(refuse(MANIFEST_NAME, format!("the manifest is larger than {} KB", MAX_SIZE >> 10)));
        }
        let secs = self.authorship.as_ref().and_then(|a| rfc3339::parse(&a.updated)).unwrap_or(1767225600); // 2026-01-01
        let (y, mo, d, h, mi, s) = rfc3339::civil(secs);
        let stamp = zip::DateTime::from_date_and_time(y as u16, mo as u8, d as u8, h as u8, mi as u8, s as u8)
            .or_else(|_| zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0))
            .map_err(|e| msg(e.to_string()))?;
        let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, b: &[u8], method: CompressionMethod| -> Result<(), Error> {
            let opts = zip::write::SimpleFileOptions::default().compression_method(method).last_modified_time(stamp);
            zw.start_file(name, opts).map_err(|e| msg(e.to_string()))?;
            zw.write_all(b)?;
            Ok(())
        };
        add(MANIFEST_NAME, &man, CompressionMethod::Stored)?;
        for (name, b) in &self.files {
            if name.eq_ignore_ascii_case(MANIFEST_NAME) || !valid_member_name(name) {
                continue;
            }
            let method = if is_image_member(name) { CompressionMethod::Stored } else { CompressionMethod::Deflated };
            add(name, b, method)?;
        }
        let out = zw.finish().map_err(|e| msg(e.to_string()))?.into_inner();
        if out.len() > MAX_FILE {
            return Err(refuse("", format!("the file would be larger than {} MB", MAX_FILE >> 20)));
        }
        Ok(out)
    }

    /// Says the file holds pictures, so has to be written as an archive.
    pub fn needs_archive(&self) -> bool {
        self.files.keys().any(|n| is_image_member(n))
    }

    /// Writes the file as an archive when it holds pictures, else as bare JSON.
    pub fn encode_any(&mut self) -> Result<Vec<u8>, Error> {
        self.tidy();
        if self.needs_archive() {
            return self.encode_archive();
        }
        self.validate()?;
        self.encode()
    }

    /// Adds a screenshot to the archive. Gives the name it was stored under.
    pub fn add_screenshot(&mut self, b: &[u8]) -> Result<String, Error> {
        let ext = image_type(b);
        if ext.is_empty() {
            return Err(msg("pictures have to be JPEG, PNG or WebP"));
        }
        self.ensure_game();
        let n0 = self.game.as_ref().expect("ensured").screenshots.len();
        if n0 >= MAX_SCREENSHOTS {
            return Err(msg(format!("at most {MAX_SCREENSHOTS} screenshots")));
        }
        let name = (n0 + 1..).map(|n| format!("images/screenshots/{n:02}{ext}")).find(|n| !self.files.contains_key(n)).expect("unbounded");
        check_image(&name, b)?;
        self.files.insert(name.clone(), b.to_vec());
        self.game.as_mut().expect("ensured").screenshots.push(name.clone());
        Ok(name)
    }
}
