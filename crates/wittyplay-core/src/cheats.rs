// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Cheats are a person's own codes for a game, given to the core through its cheat interface.
//! Nothing comes with this server. Whatever a person writes or imports is only ever a code for the
//! core to read, so what it may look like is kept narrow.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use wittyplay_ipc as ipc;

/// The most cheats a game has.
pub const MAX_CHEATS: usize = 500;
/// The longest code.
pub const MAX_CHEAT_CODE: usize = 2048;
/// The longest label.
pub const MAX_CHEAT_LABEL: usize = 120;
/// The largest cheat file.
pub const MAX_CHEAT_FILE: usize = 2 << 20;

/// One saved cheat code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cheat {
    /// What it's called.
    pub label: String,
    /// The code.
    pub code: String,
    /// Whether it's on.
    pub enabled: bool,
}

fn good_cheat_code(code: &str) -> bool {
    if code.is_empty() || code.len() > MAX_CHEAT_CODE {
        return false;
    }
    code.chars().all(|r| r.is_ascii_alphanumeric() || " +-:;,.=?_".contains(r))
}

fn good_label_chars(v: &str) -> bool {
    !v.chars().any(|r| (r as u32) < 0x20 || r as u32 == 0x7f)
}

/// Checks a list of cheats. It's all or nothing, with the first problem named.
pub fn clean_cheats(list: &[Cheat]) -> Result<Vec<Cheat>, String> {
    if list.len() > MAX_CHEATS {
        return Err(format!("that's too many cheats: {MAX_CHEATS} at most"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        let mut c = c.clone();
        c.code = c.code.trim().to_string();
        c.label = c.label.trim().to_string();
        if !good_cheat_code(&c.code) {
            return Err(format!(
                "cheat {}: a code is letters, numbers and + - : ; , . = ? _ only, up to {} characters",
                i + 1,
                MAX_CHEAT_CODE
            ));
        }
        if c.label.len() > MAX_CHEAT_LABEL || !good_label_chars(&c.label) {
            return Err(format!("cheat {}: its name is too long or has characters that can't be shown", i + 1));
        }
        out.push(c);
    }
    Ok(out)
}

/// What a runner is given.
pub fn cheats_for_core(list: &[Cheat]) -> Vec<ipc::Cheat> {
    list.iter().map(|c| ipc::Cheat { code: c.code.clone(), enabled: c.enabled }).collect()
}

#[derive(Default)]
struct Entry {
    desc: String,
    code: String,
    on: bool,
}

/// Reads a cheat list in the widely used `cheat0_desc = ...` text format. Only descriptions,
/// codes and whether each is on are read. Anything else in the file, and any entry that isn't
/// sound, is left out, and the count says how many. Returns the cheats and that count.
pub fn parse_cheat_file(b: &[u8]) -> Result<(Vec<Cheat>, usize), String> {
    if b.len() > MAX_CHEAT_FILE {
        return Err("this file is too large to be a cheat list".into());
    }
    let mut found: BTreeMap<i64, Entry> = BTreeMap::new();
    let mut top: i64 = -1;
    let mut skipped = 0usize;
    let mut lines: Vec<&[u8]> = b.split(|&c| c == b'\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    for raw in lines {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        if raw.len() >= 64 << 10 {
            return Err("this doesn't look like a cheat list: it has a very long line".into());
        }
        let line = String::from_utf8_lossy(raw);
        let Some((key, val)) = line.split_once('=') else { continue };
        let key = key.trim();
        let val = val.trim().trim_matches('"');
        let Some(rest) = key.strip_prefix("cheat") else { continue };
        let Some((digits, field)) = rest.split_once('_') else { continue };
        let Ok(n) = digits.parse::<i64>() else { continue };
        if !(0..100000).contains(&n) {
            continue;
        }
        if found.len() >= MAX_CHEATS && !found.contains_key(&n) {
            skipped += 1;
            continue;
        }
        let en = found.entry(n).or_default();
        top = top.max(n);
        match field {
            "desc" => en.desc = val.to_string(),
            "code" => en.code = val.to_string(),
            "enable" => en.on = val == "true",
            _ => {}
        }
    }
    let mut list = Vec::new();
    for i in 0..=top {
        let Some(en) = found.get(&i) else { continue };
        if !good_cheat_code(&en.code) {
            skipped += 1;
            continue;
        }
        let mut label = en.desc.as_str();
        if label.len() > MAX_CHEAT_LABEL {
            let mut cut = MAX_CHEAT_LABEL;
            while !label.is_char_boundary(cut) {
                cut -= 1;
            }
            label = &label[..cut];
        }
        let label = if good_label_chars(label) { label.to_string() } else { String::new() };
        list.push(Cheat { label, code: en.code.clone(), enabled: en.on });
    }
    if list.is_empty() && skipped == 0 {
        return Err("no cheats were found in this file".into());
    }
    Ok((list, skipped))
}
