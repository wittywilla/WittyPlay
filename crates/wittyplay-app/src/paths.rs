// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where things are: the app's own folder, the module's folder (its manifest, routes and built
//! pages) and the module's program.

use std::path::{Path, PathBuf};

/// The program of the module, as the file is named on this system.
pub const MODULE_PROGRAM: &str = if cfg!(windows) { "wittyplay.exe" } else { "wittyplay" };

/// The folder the app keeps its own things in: its settings, the host's data and the module's data.
/// `WITTYPLAY_APP_DATA` names another.
pub fn data_dir(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(d) = env("WITTYPLAY_APP_DATA").filter(|d| !d.is_empty()) {
        return Some(d.into());
    }
    if cfg!(windows) {
        return env("APPDATA").map(|a| PathBuf::from(a).join("WittyPlay"));
    }
    if cfg!(target_os = "macos") {
        return env("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/WittyPlay"));
    }
    let base = env("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.map(|b| b.join("wittyplay"))
}

/// The person's own folder for what they save from a page: Downloads in their home.
pub fn downloads_dir(env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    home.map_or_else(std::env::temp_dir, |h| h.join("Downloads"))
}

/// Folders the person starts from when they choose a games folder, with their names.
pub fn places(env: &dyn Fn(&str) -> Option<String>) -> Vec<(String, PathBuf)> {
    let Some(home) = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from) else { return Vec::new() };
    let mut all = vec![("Home".to_owned(), home.clone())];
    for name in ["Desktop", "Documents", "Downloads", "Games"] {
        let p = home.join(name);
        if p.is_dir() {
            all.push((name.to_owned(), p));
        }
    }
    all
}

/// Whether a folder is the module's: it has the manifest of WittyPlay.
fn is_module_dir(d: &Path) -> bool {
    std::fs::read_to_string(d.join(witty_manifest::FILE))
        .is_ok_and(|t| t.contains("\"id\": \"wittyplay\"") || t.contains("\"id\":\"wittyplay\""))
}

/// The module's folder: the one the person named, the `module` folder beside the app, or the nearest
/// folder above the app or the working folder that has the module's manifest (a checkout).
pub fn module_dir(named: Option<&str>, exe: &Path, cwd: &Path) -> Option<PathBuf> {
    if let Some(n) = named.filter(|n| !n.is_empty()) {
        return Some(n.into());
    }
    let beside = exe.parent().map(|p| p.join("module"));
    if let Some(b) = beside.filter(|b| is_module_dir(b)) {
        return Some(b);
    }
    exe.parent().into_iter().flat_map(Path::ancestors).chain(cwd.ancestors()).find(|d| is_module_dir(d)).map(Path::to_path_buf)
}

/// The module's program: the one the person named, or the one beside the app, or beside the folder the
/// app was built in (`target/debug/deps` for a test).
pub fn module_program(named: Option<&str>, exe: &Path) -> Option<PathBuf> {
    if let Some(n) = named.filter(|n| !n.is_empty()) {
        return Some(n.into());
    }
    let dir = exe.parent()?;
    [dir.to_path_buf(), dir.parent()?.to_path_buf()].into_iter().map(|d| d.join(MODULE_PROGRAM)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_owned())
    }

    /// A named folder wins, and nothing is guessed from an empty name.
    #[test]
    fn a_named_data_folder_wins() {
        let e = env(&[("WITTYPLAY_APP_DATA", "/somewhere"), ("HOME", "/home/x"), ("APPDATA", "C:/a")]);
        assert_eq!(data_dir(&e), Some(PathBuf::from("/somewhere")));
        let e = env(&[("WITTYPLAY_APP_DATA", ""), ("HOME", "/home/x"), ("APPDATA", "C:/a")]);
        assert!(data_dir(&e).is_some_and(|d| d.to_string_lossy().to_lowercase().contains("wittyplay")));
    }

    /// The module's folder is found above the program, as in a checkout.
    #[test]
    fn the_module_folder_is_found_above_the_program() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("witty.json"), r#"{"id": "wittyplay"}"#).unwrap();
        let exe = t.path().join("target/debug/wittyplay-app");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        assert_eq!(module_dir(None, &exe, Path::new("/nowhere")), Some(t.path().to_path_buf()));
        assert_eq!(module_dir(Some("/named"), &exe, Path::new("/nowhere")), Some(PathBuf::from("/named")));
    }

    /// The program is found beside the app, or one folder up (a test's `deps` folder).
    #[test]
    fn the_module_program_is_found_beside_the_app_or_above_deps() {
        let t = tempfile::tempdir().unwrap();
        let debug = t.path().join("debug");
        std::fs::create_dir_all(debug.join("deps")).unwrap();
        std::fs::write(debug.join(MODULE_PROGRAM), b"").unwrap();
        assert_eq!(module_program(None, &debug.join("deps/test-1234")), Some(debug.join(MODULE_PROGRAM)));
        assert_eq!(module_program(None, &debug.join("wittyplay-app")), Some(debug.join(MODULE_PROGRAM)));
        assert_eq!(module_program(None, &t.path().join("elsewhere/app")), None);
    }
}
