// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BIOS files are never bundled or downloaded. People put their own either in the server's system
//! folder or in a folder named BIOS beside their games, and those are copied to the system folder
//! when their library is scanned. The games folder may be read-only, and a core only reads the
//! system folder.

use std::collections::BTreeSet;
use std::path::Path;

use crate::consoles::all;
use crate::traits::traits;

/// What the server looks for beside the games. Any capitalisation and any folders inside it are
/// fine.
pub const BIOS_FOLDER_NAME: &str = "BIOS";

/// Says what a core needs and doesn't have; "" when it has what it needs.
pub fn missing_bios(core_id: &str, system_dir: &Path) -> String {
    match traits(core_id).required_bios {
        Some(rule) if !rule.satisfied(&system_dir.join(rule.folder)) => rule.example.to_string(),
        _ => String::new(),
    }
}

/// Tells a person what to do about a missing BIOS.
pub fn bios_help(core_id: &str, console_name: &str) -> String {
    let Some(rule) = traits(core_id).required_bios else { return String::new() };
    format!(
        "{console_name} games need a BIOS file, such as {}, from {}. Put it in a folder named {BIOS_FOLDER_NAME} beside your {console_name} games, and it will be found when the library is scanned. BIOS files are never downloaded for you.",
        rule.example, rule.for_
    )
}

/// A file of a BIOS folder that some core takes by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Which of the files given.
    pub file: usize,
    /// Where it goes, under the system folder, with forward slashes.
    pub dest: String,
    /// The console it's for.
    pub console: String,
    /// Its core takes any file of the kind, whatever it's called.
    pub by_rule: bool,
}

fn stem_lower(name: &str) -> String {
    name.rfind('.').map_or(name, |i| &name[..i]).to_lowercase()
}

/// Which files of one folder the cores ask for by name, given each one's name and size, and where
/// each goes. One that a core's rule describes brings the companions a dump comes with, which are
/// named after it.
pub fn wanted_bios(files: &[(&str, u64)]) -> Vec<Wanted> {
    let mut out: Vec<Wanted> = Vec::new();
    let mut add = |file: usize, dest: String, console: &str, by_rule: bool| {
        if !out.iter().any(|w| w.file == file && w.dest == dest) {
            out.push(Wanted { file, dest, console: console.into(), by_rule });
        }
    };
    for c in all().iter() {
        for core in &c.cores {
            let Some(rule) = traits(&core.id).required_bios else { continue };
            let images: BTreeSet<String> = files.iter().filter(|(n, size)| rule.matches(n, *size)).map(|(n, _)| stem_lower(n)).collect();
            for (i, (name, _)) in files.iter().enumerate() {
                if images.contains(&stem_lower(name)) {
                    add(i, format!("{}/{name}", rule.folder), &c.id, true);
                }
            }
        }
        for b in c.bios.iter().filter(|b| !b.required) {
            let base = b.file.rsplit('/').next().unwrap_or(&b.file);
            for (i, (name, _)) in files.iter().enumerate() {
                if base.eq_ignore_ascii_case(name) {
                    add(i, b.file.clone(), &c.id, false);
                }
            }
        }
    }
    out
}
