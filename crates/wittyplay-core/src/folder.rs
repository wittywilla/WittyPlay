// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! All work in a folder that a game core or an emulator can write to: a person's save folder and what's
//! under it. Nothing there is taken on trust: a name is opened through the folder's own handle, links
//! and junctions are never followed, a file that is also somewhere else (a hard link) is refused, and
//! new files are made under a random name and moved into place.

use std::io::{self, Read};
use std::path::{Component, Path};

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, Metadata, OpenOptions};

/// Such a folder, held open.
pub struct SafeDir {
    dir: Dir,
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "a link in this folder is refused")
}

/// A single name: no folder in it, and nothing that climbs out.
fn plain(name: &str) -> io::Result<&str> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(n)), None) if n == name => Ok(name),
        _ => Err(refused()),
    }
}

impl SafeDir {
    /// Opens a save folder that is there.
    pub fn open(path: &Path) -> io::Result<SafeDir> {
        if !std::fs::symlink_metadata(path)?.is_dir() {
            return Err(refused());
        }
        Ok(SafeDir { dir: Dir::open_ambient_dir(path, ambient_authority())? })
    }

    /// Opens a save folder, making it first. It and what's above it are the module's own to make.
    pub fn create(path: &Path) -> io::Result<SafeDir> {
        std::fs::create_dir_all(path)?;
        SafeDir::open(path)
    }

    /// A folder inside this one.
    pub fn sub(&self, name: &str) -> io::Result<SafeDir> {
        Ok(SafeDir { dir: self.dir.open_dir_nofollow(plain(name)?)? })
    }

    /// A folder inside this one, made if it isn't there.
    pub fn create_sub(&self, name: &str) -> io::Result<SafeDir> {
        match self.dir.create_dir(plain(name)?) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        self.sub(name)
    }

    /// The folder at a relative path of plain names, made step by step when `create` is set.
    pub fn descend(&self, path: &Path, create: bool) -> io::Result<SafeDir> {
        let mut at = SafeDir { dir: self.dir.try_clone()? };
        for part in path.components() {
            let Component::Normal(name) = part else { return Err(refused()) };
            let name = name.to_str().ok_or_else(refused)?;
            at = if create { at.create_sub(name)? } else { at.sub(name)? };
        }
        Ok(at)
    }

    /// Opens a file to read it: an ordinary one that is only here.
    pub fn file(&self, name: &str) -> io::Result<File> {
        // Looked at first, so a pipe is never opened.
        if !self.dir.symlink_metadata(plain(name)?)?.is_file() {
            return Err(refused());
        }
        let mut o = OpenOptions::new();
        o.read(true).follow(FollowSymlinks::No);
        let f = self.dir.open_with(name, &o)?;
        let m = f.metadata()?;
        if !m.is_file() || m.nlink() > 1 {
            return Err(refused());
        }
        Ok(f)
    }

    /// What's known about a file [`SafeDir::file`] would open.
    pub fn metadata(&self, name: &str) -> io::Result<Metadata> {
        self.file(name)?.metadata()
    }

    /// Says whether there is such a file.
    pub fn has(&self, name: &str) -> bool {
        self.file(name).is_ok()
    }

    /// Reads a file of at most `max` bytes.
    pub fn read(&self, name: &str, max: u64) -> io::Result<Vec<u8>> {
        let f = self.file(name)?;
        let mut out = Vec::new();
        f.take(max.saturating_add(1)).read_to_end(&mut out)?;
        if out.len() as u64 > max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the file is too large"));
        }
        Ok(out)
    }

    /// Replaces a file in one step, so a crash leaves the old one whole. Only the account can read it.
    pub fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        self.write_from(name, &mut &data[..], 0o600)
    }

    /// [`SafeDir::write`] from a reader, with the file's mode where there are modes.
    pub fn write_from(&self, name: &str, data: &mut dyn Read, mode: u32) -> io::Result<()> {
        plain(name)?;
        let mut random = [0u8; 12];
        getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
        let tmp = format!(".new-{}", random.map(|b| format!("{b:02x}")).concat());
        let mut o = OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            o.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut f = self.dir.open_with(&tmp, &o)?;
        let done = io::copy(data, &mut f).and_then(|_| f.sync_all());
        drop(f);
        let done = done.and_then(|()| self.dir.rename(&tmp, &self.dir, name));
        if done.is_err() {
            let _ = self.dir.remove_file(&tmp);
        }
        done
    }

    /// Says whether there is anything by this name, of any kind.
    pub fn occupied(&self, name: &str) -> bool {
        plain(name).is_ok_and(|n| self.dir.symlink_metadata(n).is_ok())
    }

    /// The folder and the name a relative path of plain names ends in, the folders made on the way
    /// when `create` is set.
    pub fn parent_of<'a>(&self, path: &'a Path, create: bool) -> io::Result<(SafeDir, &'a str)> {
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(refused)?;
        Ok((self.descend(path.parent().unwrap_or(Path::new("")), create)?, name))
    }

    /// Takes a name away: the entry itself, never what it points at.
    pub fn remove_file(&self, name: &str) -> io::Result<()> {
        self.dir.remove_file_or_symlink(plain(name)?)
    }

    /// Takes a name away with everything under it, following no link on the way. Nothing there is fine.
    pub fn remove_all(&self, name: &str) -> io::Result<()> {
        let m = match self.dir.symlink_metadata(plain(name)?) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if m.is_dir() { self.dir.remove_dir_all(name) } else { self.dir.remove_file_or_symlink(name) }
    }

    /// Moves a file to another name in this folder.
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        drop(self.file(from)?);
        self.dir.rename(from, &self.dir, plain(to)?)
    }

    /// Every name here, links included: for emptying a folder.
    pub fn names(&self) -> io::Result<Vec<String>> {
        Ok(self.dir.entries()?.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
    }

    /// The files [`SafeDir::file`] would open, with what's known about each.
    pub fn files(&self) -> Vec<(String, Metadata)> {
        let names = self.names().unwrap_or_default();
        names.into_iter().filter_map(|n| self.metadata(&n).ok().map(|m| (n, m))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> (tempfile::TempDir, tempfile::TempDir) {
        let (save, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(outside.path().join("private"), b"private").unwrap();
        (save, outside)
    }

    #[cfg(unix)]
    #[test]
    fn save_folders_stay_self_contained() {
        let (save, outside) = folders();
        std::os::unix::fs::symlink(outside.path().join("private"), save.path().join("auto.state")).unwrap();
        std::os::unix::fs::symlink(outside.path(), save.path().join("shots")).unwrap();
        std::fs::hard_link(outside.path().join("private"), save.path().join("save.srm")).unwrap();
        let d = SafeDir::open(save.path()).unwrap();
        assert!(d.read("auto.state", 100).is_err());
        assert!(d.read("save.srm", 100).is_err());
        assert!(d.sub("shots").is_err() && d.create_sub("shots").is_err());
        assert!(d.files().is_empty());
        // Writing replaces the name, and removing takes only the name.
        d.write("auto.state", b"new").unwrap();
        d.write("save.srm", b"new").unwrap();
        d.remove_all("shots").unwrap();
        assert_eq!(std::fs::read(outside.path().join("private")).unwrap(), b"private");
    }

    #[test]
    fn save_folders_keep_to_their_names() {
        let (save, _outside) = folders();
        let d = SafeDir::open(save.path()).unwrap();
        for bad in ["", "..", "a/b", "/etc"] {
            assert!(d.write(bad, b"x").is_err(), "{bad:?}");
        }
        d.create_sub("shots").unwrap().write("1.png", b"x").unwrap();
        assert_eq!(d.descend(Path::new("shots"), false).unwrap().read("1.png", 9).unwrap(), b"x");
    }
}
