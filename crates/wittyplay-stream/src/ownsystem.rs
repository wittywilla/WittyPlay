// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A core that keeps saves in its system folder gets a folder of its own.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use wittyplay_core::traits::traits;

/// Where, in the player's save folder, a core that keeps saves in its system folder finds that
/// folder.
pub const OWN_SYSTEM_FOLDER: &str = "system";

/// Bounds what gets copied each time a game starts. A BIOS and a core's support files are a few
/// megabytes. Anything that doesn't fit, such as a texture pack, is left out.
const MAX_SYSTEM_COPY: u64 = 64 << 20;

/// What `own_system` gives back: the system folder, and a function that removes the copies.
pub struct OwnSystem {
    /// The system folder to give the core.
    pub dir: String,
    release: Option<(PathBuf, Vec<String>)>,
}

impl OwnSystem {
    /// Removes the copies of the BIOS and the support files. The saves stay.
    pub fn release(&self) {
        if let Some((dir, keep)) = &self.release {
            remove_except(dir, keep);
        }
    }
}

/// Gives a core that keeps saves in its system folder a folder of its own, since a running core
/// can't write to the shared one and shouldn't see other players' saves. Its saves stay there.
/// Beside them go copies of the BIOS in use and the core's support files, which go again when
/// `release` is called. They aren't links: on Linux a core could write through a hard link to the
/// real file, and the save folder shouldn't hold firmware for backups to pick up.
///
/// Any other core carries on with the shared folder. On an error the shared folder is given too.
pub fn own_system(core_id: &str, system_dir: &str, save_dir: &str, options: &BTreeMap<String, String>) -> (OwnSystem, io::Result<()>) {
    let shared = || OwnSystem { dir: system_dir.to_string(), release: None };
    let t = traits(core_id);
    if t.saves_in.is_empty() {
        return (shared(), Ok(()));
    }
    let saves = PathBuf::from(t.saves_in);
    let dir = Path::new(save_dir).join(OWN_SYSTEM_FOLDER);
    if let Err(e) = make_dir(&dir.join(&saves)) {
        return (shared(), Err(e));
    }
    let top = saves.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut keep = vec![saves.file_name().unwrap_or_default().to_string_lossy().into_owned()];
    if !t.cache_in.is_empty() {
        let cache = PathBuf::from(t.cache_in);
        if cache.parent() == Some(top.as_path()) {
            keep.push(cache.file_name().unwrap_or_default().to_string_lossy().into_owned());
        }
    }
    let own = OwnSystem { dir: dir.to_string_lossy().into_owned(), release: Some((dir.join(&top), keep)) };
    own.release(); // left behind if the server stopped suddenly
    let (bios, bios_name) = match t.required_bios {
        Some(r) => (PathBuf::from(r.folder), options.get(r.option).cloned().unwrap_or_default()),
        None => (PathBuf::new(), String::new()),
    };
    if let Err(e) = copy_support(Path::new(system_dir), &top, &saves, &bios, &bios_name, &dir) {
        own.release();
        return (shared(), Err(e));
    }
    (own, Ok(()))
}

fn make_dir(p: &Path) -> io::Result<()> {
    fs::create_dir_all(p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Empties a folder, apart from what's named.
fn remove_except(dir: &Path, keep: &[String]) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if !keep.contains(&e.file_name().to_string_lossy().into_owned()) {
            let p = e.path();
            if p.is_dir() && !e.file_type().is_ok_and(|t| t.is_symlink()) {
                let _ = fs::remove_dir_all(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

/// Copies a core's folder from the system folder, without any saves that were left in it and
/// without the BIOS files other than the one in use. These share the BIOS's name when they go with
/// it. With no name given, every BIOS goes and the core picks.
fn copy_support(system_dir: &Path, top: &Path, saves: &Path, bios: &Path, bios_name: &str, to: &Path) -> io::Result<()> {
    let name_path = Path::new(bios_name);
    let wanted = name_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut left = MAX_SYSTEM_COPY as i64;
    let root = system_dir.join(top);
    if !root.exists() {
        return Ok(());
    }
    walk(&root, system_dir, saves, bios, bios_name, &wanted, &mut left, to)
}

#[allow(clippy::too_many_arguments)]
fn walk(
    dir: &Path,
    system_dir: &Path,
    saves: &Path,
    bios: &Path,
    bios_name: &str,
    wanted: &str,
    left: &mut i64,
    to: &Path,
) -> io::Result<()> {
    let rel_dir = dir.strip_prefix(system_dir).unwrap_or(dir);
    make_dir(&to.join(rel_dir))?;
    for e in fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        let rel = p.strip_prefix(system_dir).unwrap_or(&p).to_path_buf();
        if rel == saves {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(&p, system_dir, saves, bios, bios_name, wanted, left, to)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        if rel.parent() == Some(bios) && !bios_name.is_empty() {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if stem.to_lowercase() != wanted.to_lowercase() {
                continue;
            }
        }
        let size = e.metadata()?.len() as i64;
        if size > *left {
            continue;
        }
        *left -= size;
        copy_file(&p, &to.join(&rel))?;
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut input = fs::File::open(from)?;
    let mut opts = fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut out = opts.open(to)?;
    let mut buf = Vec::new();
    input
        .read_to_end(&mut buf)
        .and_then(|_| out.write_all(&buf))
        .map_err(|e| io::Error::new(e.kind(), format!("copying {}: {e}", from.file_name().unwrap_or_default().to_string_lossy())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(k: &str, v: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(k.to_string(), v.to_string())])
    }

    #[test]
    fn a_memory_card_core_gets_a_system_folder_of_its_own() {
        let (system, save) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let shared = system.path().join("pcsx2/bios");
        fs::create_dir_all(&shared).unwrap();
        for name in ["chosen.BIN", "chosen.NVM", "other.bin", "other.nvm"] {
            fs::write(shared.join(name), name).unwrap();
        }
        fs::create_dir_all(system.path().join("pcsx2/resources")).unwrap();
        let support = Path::new("pcsx2/resources/support.yaml");
        fs::write(system.path().join(support), "support").unwrap();
        let (own, err) =
            own_system("pcsx2", &system.path().to_string_lossy(), &save.path().to_string_lossy(), &opts("pcsx2_bios", "chosen.BIN"));
        err.unwrap();
        let dir = PathBuf::from(&own.dir);
        assert_eq!(dir, save.path().join("system"));
        let copies = dir.join("pcsx2/bios");
        for (name, there) in [("chosen.BIN", true), ("chosen.NVM", true), ("other.bin", false), ("other.nvm", false)] {
            assert_eq!(copies.join(name).exists(), there, "{name} copied");
        }
        assert_eq!(fs::read_to_string(dir.join(support)).unwrap(), "support", "the core's support files weren't copied");
        // A copy, so nothing a core does to it reaches the BIOS everyone uses.
        fs::write(copies.join("chosen.BIN"), "changed").unwrap();
        assert_eq!(fs::read_to_string(shared.join("chosen.BIN")).unwrap(), "chosen.BIN", "the shared BIOS changed");
        let card = dir.join("pcsx2/memcards/game.ps2");
        fs::write(&card, "a save").expect("a memory card can't go there");
        own.release();
        assert!(!copies.exists(), "the BIOS copy stayed in the save folder");
        assert!(!dir.join(support).exists(), "the support files stayed in the save folder");
        assert_eq!(fs::read_to_string(&card).unwrap(), "a save", "the memory card went with it");
        // The next time, the card is still there and the BIOS is back.
        let (_own, err) =
            own_system("pcsx2", &system.path().to_string_lossy(), &save.path().to_string_lossy(), &opts("pcsx2_bios", "chosen.BIN"));
        err.unwrap();
        assert_eq!(fs::read_to_string(copies.join("chosen.BIN")).unwrap(), "chosen.BIN");
        assert_eq!(fs::read_to_string(&card).unwrap(), "a save", "the memory card changed");
    }

    #[test]
    fn other_cores_keep_the_shared_system_folder() {
        let (system, save) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (own, err) = own_system("snes9x", &system.path().to_string_lossy(), &save.path().to_string_lossy(), &BTreeMap::new());
        err.unwrap();
        own.release();
        assert_eq!(own.dir, system.path().to_string_lossy(), "system folder, want the shared one");
        assert_eq!(fs::read_dir(save.path()).unwrap().count(), 0, "made things in the save folder");
    }

    /// What a core works out, such as compiled shaders, costs seconds of stutter to work out again,
    /// so it stays with the save between games. The firmware beside it doesn't.
    #[test]
    fn own_system_keeps_the_cache() {
        let (system, save) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (own, err) = own_system("pcsx2", &system.path().to_string_lossy(), &save.path().to_string_lossy(), &BTreeMap::new());
        err.unwrap();
        let dir = PathBuf::from(&own.dir);
        let cache = dir.join("pcsx2/cache/shaders.bin");
        let other = dir.join("pcsx2/other/thing.bin");
        for p in [&cache, &other] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        own.release();
        assert!(cache.exists(), "the shader cache went at the end of the game");
        assert!(!other.exists(), "anything else should go");
        let (_own, err) = own_system("pcsx2", &system.path().to_string_lossy(), &save.path().to_string_lossy(), &BTreeMap::new());
        err.unwrap();
        assert!(cache.exists(), "the next game's set-up took the shader cache away");
    }
}
