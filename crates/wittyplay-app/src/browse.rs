// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The folder chooser's side: the places to start from, and the folders inside a folder. It lists
//! folders only, never files, and only names, so there is nothing of a person's to leak into a page
//! that asks for it.

use crate::paths;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The most folders given for one.
pub const MOST: usize = 2000;

/// Drives and the folders a person starts from.
pub fn places(env: &dyn Fn(&str) -> Option<String>) -> Value {
    let mut all: Vec<Value> = paths::places(env).into_iter().map(|(n, p)| json!({ "name": n, "path": p.to_string_lossy() })).collect();
    all.extend(drives().into_iter().map(|p| json!({ "name": p.to_string_lossy(), "path": p.to_string_lossy() })));
    json!({ "places": all })
}

/// The roots of the system's drives.
fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        ('A'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| p.is_dir()).collect()
    } else {
        let mut all = vec![PathBuf::from("/")];
        for base in ["/Volumes", "/media", "/mnt", "/run/media"] {
            let Ok(entries) = std::fs::read_dir(base) else { continue };
            all.extend(entries.flatten().filter(|e| e.path().is_dir()).map(|e| e.path()));
        }
        all
    }
}

/// The folders inside `path`, by name, with the folder above it. A path that isn't a folder, or can't
/// be read, is an error in words.
pub fn folder(path: &str, hidden: bool) -> Result<Value, String> {
    // A path on the network isn't reached for: the app lists this computer's folders.
    if path.starts_with("//") || path.starts_with(r"\\") {
        return Err("a network path isn't listed; mount the share and choose it from where it is mounted".into());
    }
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err("a folder is given by its whole path".into());
    }
    let read = std::fs::read_dir(p).map_err(|e| format!("{path}: {e}"))?;
    let mut names: Vec<String> = read
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| hidden || !n.starts_with('.'))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let more = names.len() > MOST;
    names.truncate(MOST);
    let folders: Vec<Value> = names.into_iter().map(|n| json!({ "name": n, "path": p.join(&n).to_string_lossy() })).collect();
    Ok(json!({ "path": path, "parent": p.parent().map(|x| x.to_string_lossy()), "folders": folders, "more": more }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders are listed by name, files and hidden folders aren't, and the folder above is given.
    #[test]
    fn only_folders_are_listed() {
        let t = tempfile::tempdir().unwrap();
        for d in ["b", "A", ".hidden"] {
            std::fs::create_dir(t.path().join(d)).unwrap();
        }
        std::fs::write(t.path().join("file.txt"), b"x").unwrap();
        let v = folder(&t.path().to_string_lossy(), false).unwrap();
        let names: Vec<&str> = v["folders"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["A", "b"]);
        assert!(v["parent"].is_string());
        assert!(folder("relative", false).is_err());
        assert!(folder("//server/share", false).is_err());
        assert!(folder(&t.path().join("file.txt").to_string_lossy(), false).is_err());
    }
}
