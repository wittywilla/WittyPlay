// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BIOS files are never bundled or downloaded. People put their own either in the server's system
//! folder or in a folder named BIOS beside their games, and those are copied to the system folder
//! the first time a game needs them. The games folder may be read-only, and a core only reads the
//! system folder.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::consoles::{Bios, Console};
use crate::traits::{BiosRule, traits};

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
        "{console_name} games need a BIOS file, such as {}, from {}. Put it in a folder named {BIOS_FOLDER_NAME} beside your {console_name} games, and it will be found when you play. BIOS files are never downloaded for you.",
        rule.example, rule.for_
    )
}

// How far to look, and how much to take: this runs when a game starts, on a folder someone else
// may have filled.
const BIOS_MAX_DEPTH: usize = 3;
const BIOS_MAX_FILES: usize = 256;
const BIOS_MAX_BYTES: u64 = 32 << 20; // one file

/// Several errors, as Go's `errors.Join` made one.
#[derive(Debug)]
pub struct JoinedError(pub Vec<io::Error>);

impl fmt::Display for JoinedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for JoinedError {}

fn join(errs: Vec<io::Error>) -> Result<(), JoinedError> {
    if errs.is_empty() { Ok(()) } else { Err(JoinedError(errs)) }
}

fn dir_of(p: &Path) -> PathBuf {
    match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => p.to_path_buf(),
    }
}

/// Copies BIOS files the core wants from BIOS folders near a game into the system folder, leaving
/// the originals alone. A file already there stays. It looks in the game's own folder and the one
/// above it.
pub fn collect_bios(console: &Console, core_id: &str, game_path: &Path, system_dir: &Path) -> Result<(), JoinedError> {
    let rule = traits(core_id).required_bios;
    let wanted: Vec<&Bios> = console.bios.iter().filter(|b| !b.required).collect();
    if rule.is_none() && wanted.is_empty() {
        return Ok(());
    }
    let game_dir = dir_of(game_path);
    let mut errs = Vec::new();
    for dir in [game_dir.clone(), dir_of(&game_dir)] {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_string_lossy().to_lowercase() == BIOS_FOLDER_NAME.to_lowercase()
            {
                let mut count = 0;
                if let Err(JoinedError(mut more)) = walk_bios(&dir.join(e.file_name()), 0, &mut count, rule, &wanted, system_dir) {
                    errs.append(&mut more);
                }
            }
        }
    }
    join(errs)
}

fn stem_lower(name: &str) -> String {
    let stem = match name.rfind('.') {
        Some(i) => &name[..i],
        None => name,
    };
    stem.to_lowercase()
}

fn walk_bios(
    dir: &Path,
    depth: usize,
    count: &mut usize,
    rule: Option<&BiosRule>,
    wanted: &[&Bios],
    system_dir: &Path,
) -> Result<(), JoinedError> {
    let Ok(rd) = fs::read_dir(dir) else { return Ok(()) };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    // Dumps come with small companion files named after the image. The image says that the whole
    // folder is worth taking.
    let mut image_stems: BTreeSet<String> = BTreeSet::new();
    if let Some(rule) = rule {
        for e in &entries {
            if !e.file_type().is_ok_and(|t| t.is_dir()) && rule.matches_entry(e) {
                image_stems.insert(stem_lower(&e.file_name().to_string_lossy()));
            }
        }
    }
    let mut errs = Vec::new();
    for e in &entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if depth < BIOS_MAX_DEPTH
                && !name.starts_with('.')
                && let Err(JoinedError(mut more)) = walk_bios(&dir.join(&name), depth + 1, count, rule, wanted, system_dir)
            {
                errs.append(&mut more);
            }
            continue;
        }
        if *count >= BIOS_MAX_FILES {
            break;
        }
        *count += 1;
        let mut dest: Option<PathBuf> = None;
        if let Some(rule) = rule
            && image_stems.contains(&stem_lower(&name))
        {
            dest = Some(system_dir.join(rule.folder).join(&name));
        }
        for b in wanted {
            let base = b.file.rsplit('/').next().unwrap_or(&b.file);
            if base.to_lowercase() == name.to_lowercase() {
                dest = Some(system_dir.join(&b.file));
            }
        }
        if let Some(dest) = dest
            && let Err(e) = copy_bios(&dir.join(&name), &dest)
        {
            errs.push(e);
        }
    }
    join(errs)
}

fn copy_bios(from: &Path, to: &Path) -> io::Result<()> {
    if fs::metadata(to).is_ok() {
        return Ok(());
    }
    let st = fs::metadata(from)?;
    if !st.is_file() || st.len() > BIOS_MAX_BYTES {
        return Ok(());
    }
    let input = fs::File::open(from)?;
    let parent = to.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new().prefix(".bios-").tempfile_in(parent)?;
    io::copy(&mut input.take(BIOS_MAX_BYTES), &mut tmp)?;
    tmp.persist(to).map_err(|e| e.error)?;
    Ok(())
}
