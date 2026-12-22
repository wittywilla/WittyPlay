// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Opens a download that has already passed its hash check. Nothing may land outside the target
//! folder: names with `..`, absolute names and links that lead out are refused, nothing is written
//! through a link, and the whole is held to a limit in bytes. Files get their modes as they're
//! made, never afterwards, because a module's sandbox may refuse chmod.
//!
//! The archive kinds are the ones the projects use for their downloads: zip, tar.gz, tar.xz, 7z,
//! an AppImage (a single file) and, on a Mac, a disk image. Each is opened under the same rules:
//! see [`Unpacker`].

use std::collections::HashSet;
use std::fs;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use crate::catalog::{ARCHIVE_7Z, ARCHIVE_APPIMAGE, ARCHIVE_DMG, ARCHIVE_TAR_GZ, ARCHIVE_TAR_XZ, ARCHIVE_ZIP};
use crate::error::{Error, Result};
use crate::util::{clean_slash, is_local};

/// Most entries one archive may hold.
pub const MAX_FILES: usize = 100_000;

/// Opens an archive of `kind` at `file` into `dir`. `size` is the file's size.
pub fn unpack(kind: &str, file: &Path, _size: i64, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    match kind {
        ARCHIVE_APPIMAGE => unpack_appimage(file, dir, entry, limit),
        ARCHIVE_ZIP => unpack_zip(file, dir, entry, limit),
        ARCHIVE_TAR_GZ => {
            let f = fs::File::open(file)?;
            unpack_tar(flate2::read::GzDecoder::new(BufReader::new(f)), dir, entry, limit, None)
        }
        ARCHIVE_TAR_XZ => {
            let f = fs::File::open(file)?;
            let xr = lzma_rust2::XzReader::new(BufReader::new(f), true);
            unpack_tar(xr, dir, entry, limit, Some("the xz data can't be read"))
        }
        ARCHIVE_7Z => unpack_7z(file, dir, entry, limit),
        ARCHIVE_DMG => unpack_dmg(file, dir, entry, limit),
        other => Err(Error::msg(format!("archive {other:?} isn't one this reads"))),
    }
}

/// Keeps the rules for one archive.
pub struct Unpacker {
    dir: PathBuf,
    entry: String,
    limit: i64,
    written: i64,
    files: usize,
    /// Names that are links: nothing goes through one.
    links: HashSet<String>,
}

fn outside(name: &str) -> Error {
    Error::msg(format!("the archive names a path outside its folder: {name:?}"))
}

fn slash_dir(p: &str) -> &str {
    match p.rfind('/') {
        Some(i) => &p[..i],
        None => ".",
    }
}

impl Unpacker {
    /// Rules for unpacking into `dir`, where `entry` is the program to run.
    pub fn new(dir: &Path, entry: &str, limit: i64) -> Self {
        Unpacker {
            dir: dir.to_path_buf(),
            entry: clean_slash(&entry.replace('\\', "/")),
            limit,
            written: 0,
            files: 0,
            links: HashSet::new(),
        }
    }

    /// Checks an archive's name for a file and returns it in slash form.
    fn clean(&mut self, name: &str) -> Result<String> {
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.is_empty() || name.contains('\\') || name.starts_with('/') {
            return Err(outside(name));
        }
        let c = clean_slash(name);
        if c == "." || !is_local(&c) || c.split('/').any(|p| p == "..") {
            return Err(outside(name));
        }
        // Nothing may be written through a link made earlier in the same archive.
        let mut p = slash_dir(&c);
        while p != "." {
            if self.links.contains(p) {
                return Err(Error::msg(format!("the archive writes through a link: {name:?}")));
            }
            p = slash_dir(p);
        }
        if self.links.contains(&c) {
            return Err(Error::msg(format!("the archive writes over a link: {name:?}")));
        }
        self.files += 1;
        if self.files > MAX_FILES {
            return Err(Error::msg("the archive holds too many files"));
        }
        Ok(c)
    }

    fn path_of(&self, c: &str) -> PathBuf {
        c.split('/').fold(self.dir.clone(), |p, part| p.join(part))
    }

    /// Makes a folder.
    pub fn mkdir(&mut self, name: &str) -> Result<()> {
        let c = self.clean(name)?;
        fs::create_dir_all(self.path_of(&c))?;
        Ok(())
    }

    /// Writes a file with the mode the archive gave it, never setuid, setgid or sticky.
    pub fn file(&mut self, name: &str, mode: u32, r: &mut dyn Read) -> Result<()> {
        let c = self.clean(name)?;
        let out = self.path_of(&c);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut perm = 0o644u32;
        if mode & 0o111 != 0 || c == self.entry {
            perm = 0o755; // never setuid, setgid or sticky, whatever the archive says
        }
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(perm);
        }
        #[cfg(not(unix))]
        let _ = perm;
        let mut f = opts.open(&out)?;
        let room = (self.limit - self.written).max(0) as u64;
        let n = io::copy(&mut r.take(room + 1), &mut f)?;
        f.sync_all().ok();
        self.written += n as i64;
        if self.written > self.limit {
            return Err(Error::TooLarge);
        }
        Ok(())
    }

    /// Makes a symbolic link whose target stays inside the folder, judged without following
    /// anything: no absolute target, and no `..` anywhere in it.
    pub fn link(&mut self, name: &str, target: &str) -> Result<()> {
        let c = self.clean(name)?;
        let leads_out = || Error::msg(format!("the archive has a link that leads out: {name:?} -> {target:?}"));
        if target.is_empty() || target.starts_with('/') || target.contains('\\') || Path::new(target).is_absolute() {
            return Err(leads_out());
        }
        if target.split('/').any(|p| p == "..") {
            return Err(leads_out());
        }
        let joined = format!("{}/{}", slash_dir(&c), target);
        if !is_local(&clean_slash(&joined)) {
            return Err(leads_out());
        }
        let out = self.path_of(&c);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        make_symlink(target, &out)?;
        self.links.insert(c);
        Ok(())
    }
}

#[cfg(unix)]
fn make_symlink(target: &str, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}
#[cfg(windows)]
fn make_symlink(target: &str, at: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, at)
}
#[cfg(not(any(unix, windows)))]
fn make_symlink(_: &str, _: &Path) -> io::Result<()> {
    Err(io::Error::other("links aren't supported here"))
}

fn unpack_appimage(file: &Path, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    let mut u = Unpacker::new(dir, entry, limit);
    let mut f = fs::File::open(file)?;
    u.file(entry, 0o755, &mut f)
}

const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;

fn unpack_zip(file: &Path, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    let f = fs::File::open(file)?;
    let mut zr = zip::ZipArchive::new(f).map_err(|e| Error::msg(e.to_string()))?;
    let mut total: u64 = 0;
    for i in 0..zr.len() {
        let zf = zr.by_index_raw(i).map_err(|e| Error::msg(e.to_string()))?;
        total = total.saturating_add(zf.size());
        if total > limit as u64 {
            return Err(Error::TooLarge);
        }
    }
    let mut u = Unpacker::new(dir, entry, limit);
    for i in 0..zr.len() {
        let mut zf = zr.by_index(i).map_err(|e| Error::msg(e.to_string()))?;
        let name = zf.name().map_err(|e| Error::msg(e.to_string()))?.into_owned();
        let mode = zf.unix_mode().unwrap_or(0o644);
        let kind = mode & S_IFMT;
        if name.ends_with('/') || kind == S_IFDIR || zf.is_dir() {
            u.mkdir(&name)?;
        } else if kind == S_IFLNK {
            let mut target = Vec::new();
            (&mut zf).take(4096).read_to_end(&mut target)?;
            u.link(&name, &String::from_utf8_lossy(&target))?;
        } else if kind == 0 || kind == S_IFREG {
            u.file(&name, mode, &mut zf)?;
        } else {
            return Err(Error::msg(format!("the archive holds something that isn't a file: {name:?}")));
        }
    }
    Ok(())
}

/// Opens a tar stream. `read_error` words an error from the stream itself when it's known to be
/// a compressed one whose damage reads as a tar error.
fn unpack_tar(r: impl Read, dir: &Path, entry: &str, limit: i64, read_error: Option<&str>) -> Result<()> {
    let mut u = Unpacker::new(dir, entry, limit);
    let mut ar = tar::Archive::new(r);
    let wrap = |e: io::Error| match read_error {
        Some(w) => Error::msg(format!("{w}: {e}")),
        None => Error::Io(e),
    };
    for ent in ar.entries().map_err(wrap)? {
        let mut ent = ent.map_err(wrap)?;
        let name = String::from_utf8_lossy(&ent.path_bytes()).into_owned();
        let kind = ent.header().entry_type();
        if kind.is_dir() {
            u.mkdir(&name)?;
        } else if kind.is_file() {
            let mode = ent.header().mode().unwrap_or(0o644);
            u.file(&name, mode, &mut ent)?;
        } else if kind.is_symlink() {
            let target = ent.link_name_bytes().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            u.link(&name, &target)?;
        } else if kind.is_pax_global_extensions() {
            continue;
        } else {
            // Hard links, devices, fifos: an emulator needs none of them.
            return Err(Error::msg(format!("the archive holds something that isn't a file: {name:?}")));
        }
    }
    Ok(())
}

fn unpack_7z(file: &Path, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    use sevenz_rust2::{ArchiveReader, Password};
    let f = fs::File::open(file)?;
    let mut r = ArchiveReader::new(f, Password::empty()).map_err(|e| Error::msg(e.to_string()))?;
    let mut total: u64 = 0;
    for e in &r.archive().files {
        total = total.saturating_add(e.size());
        if total > limit as u64 {
            return Err(Error::TooLarge);
        }
    }
    let mut u = Unpacker::new(dir, entry, limit);
    let mut fail: Option<Error> = None;
    let res = r.for_each_entries(|e, rd| {
        let name = e.name().replace('\\', "/");
        let attrs = e.windows_attributes();
        // 7-Zip made on a Unix system keeps the mode in the top half of the attributes; one made
        // on Windows keeps none, and everything but the program is a plain file.
        let mode = if attrs & 0x8000 != 0 { attrs >> 16 } else { 0 };
        let kind = mode & S_IFMT;
        let step = (|| -> Result<()> {
            if e.is_directory() {
                u.mkdir(&name)
            } else if kind == S_IFLNK || attrs & 0x400 != 0 {
                let mut target = Vec::new();
                rd.take(4096).read_to_end(&mut target)?;
                u.link(&name, &String::from_utf8_lossy(&target))
            } else if kind == 0 || kind == S_IFREG {
                let perm = if mode & 0o777 == 0 { 0o644 } else { mode & 0o777 };
                u.file(&name, perm, rd)
            } else {
                Err(Error::msg(format!("the archive holds something that isn't a file: {name:?}")))
            }
        })();
        match step {
            Ok(()) => Ok(true),
            Err(err) => {
                fail = Some(err);
                Ok(false)
            }
        }
    });
    if let Some(err) = fail {
        return Err(err);
    }
    res.map_err(|e| Error::msg(e.to_string()))
}

/// Copies a folder that's been opened read-only (a mounted disk image) through the unpacker, so a
/// disk image is held to an archive's rules.
pub fn copy_tree(root: &Path, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    let mut u = Unpacker::new(dir, entry, limit);
    walk(root, root, &mut u)
}

fn walk(root: &Path, at: &Path, u: &mut Unpacker) -> Result<()> {
    let mut names: Vec<_> = fs::read_dir(at)?.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    names.sort();
    for n in names {
        let p = at.join(&n);
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let name = rel.to_string_lossy().replace('\\', "/");
        let info = fs::symlink_metadata(&p)?;
        // A disk image's own furniture: its background picture, the link to Applications.
        if name.starts_with('.') || name == "Applications" {
            continue;
        }
        let ft = info.file_type();
        if ft.is_dir() {
            u.mkdir(&name)?;
            walk(root, &p, u)?;
        } else if ft.is_symlink() {
            let target = fs::read_link(&p)?;
            u.link(&name, &target.to_string_lossy())?;
        } else if ft.is_file() {
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                info.permissions().mode() & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0o644;
            let mut f = fs::File::open(&p)?;
            u.file(&name, mode, &mut f)?;
        } else {
            return Err(Error::msg(format!("the disk image holds something that isn't a file: {name:?}")));
        }
    }
    Ok(())
}

/// Attaches a disk image read-only, without showing it in the Finder and without running
/// anything on it, copies what's inside out under the unpacker's rules, and detaches it. The
/// image has already passed its hash check.
#[cfg(target_os = "macos")]
fn unpack_dmg(file: &Path, dir: &Path, entry: &str, limit: i64) -> Result<()> {
    use std::process::Command;
    let mnt = tempfile::Builder::new().prefix("wittyplay-dmg-").tempdir()?;
    let out = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-noautoopen", "-noverify", "-mountpoint"])
        .arg(mnt.path())
        .arg(file)
        .output()
        .map_err(|e| Error::msg(format!("the disk image wouldn't open: {e}")))?;
    if !out.status.success() {
        return Err(Error::msg(format!("the disk image wouldn't open: {}: {}", out.status, String::from_utf8_lossy(&out.stderr))));
    }
    let res = copy_tree(mnt.path(), dir, entry, limit);
    let detach = |force: bool| {
        let mut c = Command::new("/usr/bin/hdiutil");
        c.arg("detach").arg(mnt.path());
        if force {
            c.arg("-force");
        }
        c.arg("-quiet").status().map(|s| s.success()).unwrap_or(false)
    };
    if !detach(false) {
        detach(true);
    }
    res
}

/// Only a Mac opens a Mac's disk image, and only a Mac's downloads are ones.
#[cfg(not(target_os = "macos"))]
fn unpack_dmg(_file: &Path, _dir: &Path, _entry: &str, _limit: i64) -> Result<()> {
    Err(Error::msg("a Mac disk image can only be opened on a Mac"))
}
