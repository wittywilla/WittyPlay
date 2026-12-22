// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the app remembers between runs: the folders the person chose for their games.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The file in the app's folder.
pub const FILE: &str = "config.json";

/// What is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The games folders, in the order the person chose them, each a whole path.
    pub folders: Vec<String>,
}

impl Config {
    /// Reads the file in `dir`. A missing file is a first run, and a file that can't be read is set
    /// aside as `config.json.bad` and also counts as a first run, so the person is asked again.
    pub fn load(dir: &Path) -> Self {
        let file = dir.join(FILE);
        let Ok(text) = std::fs::read_to_string(&file) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = std::fs::rename(&file, dir.join(format!("{FILE}.bad")));
            Self::default()
        })
    }

    /// Whether the person hasn't chosen a games folder yet.
    pub fn first_run(&self) -> bool {
        self.folders.is_empty()
    }

    /// Writes it in one step, so a crash leaves the old file or the new one.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, dir.join(FILE))
    }

    /// The folders as paths.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.folders.iter().map(PathBuf::from).collect()
    }
}

/// Checks the folders a person chose: each must be a folder that is there, and none may repeat
/// (or lie inside another one chosen, which would list its games twice). Gives them as whole paths.
pub fn clean(chosen: &[String]) -> Result<Vec<String>, String> {
    let mut all: Vec<PathBuf> = Vec::new();
    for c in chosen {
        let p = std::fs::canonicalize(c).map_err(|e| format!("{c}: {e}"))?;
        if !p.is_dir() {
            return Err(format!("{c} isn't a folder"));
        }
        let p = strip_verbatim(p);
        if all.iter().any(|a| p.starts_with(a)) {
            continue; // the same folder, or inside one already chosen
        }
        all.retain(|a| !a.starts_with(&p));
        all.push(p);
    }
    Ok(all.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
}

/// Windows gives `\\?\C:\...` for a canonical path, which a person wouldn't recognise.
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(r) if !r.starts_with("UNC") => PathBuf::from(r),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is saved is read back, and a file with nothing in it is a first run.
    #[test]
    fn folders_are_kept_between_runs() {
        let t = tempfile::tempdir().unwrap();
        assert!(Config::load(t.path()).first_run());
        let c = Config { folders: vec!["/games".into(), "/more".into()] };
        c.save(t.path()).unwrap();
        assert_eq!(Config::load(t.path()), c);
        assert!(!c.first_run());
    }

    /// A broken file is set aside, and the person is asked again.
    #[test]
    fn a_broken_file_is_set_aside() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join(FILE), "{ not json").unwrap();
        assert!(Config::load(t.path()).first_run());
        assert!(t.path().join("config.json.bad").is_file());
    }

    /// A repeated folder, and a folder inside another one chosen, are listed once; a file or a
    /// missing folder is refused.
    #[test]
    fn chosen_folders_are_checked() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let inner = a.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let file = t.path().join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let kept = clean(&[s(&inner), s(&a), s(&a)]).unwrap();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(clean(&[s(&file)]).is_err());
        assert!(clean(&[s(&t.path().join("nope"))]).is_err());
    }
}
