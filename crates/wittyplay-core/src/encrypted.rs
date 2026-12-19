// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Why a file can't be played, in words for a person. Nothing here decrypts anything or tries to:
//! it only reads what a file's headers say in the open (see [`crate::threeds`]).

use std::fs;
use std::path::Path;

use crate::threeds::{ERR_ENCRYPTED_3DS, inspect_3ds};

/// Why Play! won't play a lone PS2 .bin file.
pub const ERR_PLAY_LONE_BIN: &str = "Play! cannot open a PlayStation 2 game kept as a single .bin; use LRPS2 or a .cue sheet";
/// Why Play! won't open a .bin directly when a .cue exists.
pub const ERR_PLAY_BIN_WITH_CUE: &str = "Play! cannot open a PlayStation 2 .bin directly; open its .cue sheet or use LRPS2";

/// Whether a core id names the Play! core.
fn is_play_core(core_id: &str) -> bool {
    let id = core_id.rsplit(['/', '\\']).next().unwrap_or(core_id).to_lowercase();
    id == "play" || id.starts_with("play_") || id.starts_with("play-") || id.starts_with("play.")
}

fn ext_of(path: &str) -> &str {
    match path.rfind('.') {
        Some(i) if !path[i..].contains(['/', '\\']) => &path[i..],
        _ => "",
    }
}

/// Whether the path has an accompanying .cue file in the same folder.
fn has_cue_sheet(path: &str) -> bool {
    let stem = &path[..path.len() - ext_of(path).len()];
    for ext in [".cue", ".CUE", ".Cue"] {
        if fs::metadata(format!("{stem}{ext}")).is_ok() {
            return true;
        }
    }
    let p = Path::new(path);
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let Ok(rd) = fs::read_dir(dir) else { return false };
    let base = p.file_name().map(|b| b.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_type().is_ok_and(|t| t.is_dir()) || !ext_of(&e.file_name().to_string_lossy()).eq_ignore_ascii_case(".cue") {
            continue;
        }
        if let Ok(b) = fs::read(e.path())
            && String::from_utf8_lossy(&b).to_lowercase().contains(&base)
        {
            return true;
        }
    }
    false
}

/// Says why a file for this console can't be played by a specific core, in words for a person, or
/// "" when nothing is known against it. When `core_id` is "", only console-wide refusals are
/// checked.
pub fn refusal_for_core(path: &str, console_id: &str, core_id: &str) -> String {
    if console_id == "3ds"
        && let Ok(info) = inspect_3ds(path)
        && info.encrypted
    {
        return ERR_ENCRYPTED_3DS.to_string();
    }
    if console_id == "ps2" && is_play_core(core_id) && ext_of(path).eq_ignore_ascii_case(".bin") {
        if fs::metadata(path).is_err() {
            return String::new();
        }
        if !has_cue_sheet(path) {
            return ERR_PLAY_LONE_BIN.to_string();
        }
        return ERR_PLAY_BIN_WITH_CUE.to_string();
    }
    String::new()
}

/// Says why a file for this console can't be played, in words for a person, or "" when nothing is
/// known against it. A file that can't be read is a different problem, and whoever opens it next
/// says so.
pub fn refusal(path: &str, console_id: &str) -> String {
    refusal_for_core(path, console_id, "")
}
