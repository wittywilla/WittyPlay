// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! INI, as PCSX2, Dolphin, PPSSPP and Flycast write it: `[Section]` lines, then `Key = value`
//! lines, with `;` or `#` starting a comment. Values are text.

use super::{Edit, Entry, Error, Result, Value, insert_lines, join_lines, plain_text, split_lines};

/// Says whether a line is a section header, and which.
fn section(l: &str) -> Option<&str> {
    let t = l.trim();
    if t.len() >= 2 && t.starts_with('[') && t.ends_with(']') {
        return Some(&t[1..t.len() - 1]);
    }
    None
}

/// The key a line sets, and its value, if it sets one.
fn key_of(l: &str) -> Option<(&str, &str)> {
    let t = l.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    let (k, v) = l.split_once('=')?;
    Some((k.trim(), v.trim()))
}

fn check_edit(e: &Edit) -> Result<()> {
    let (sec, key) = (&e.path[0], &e.path[1]);
    if sec.contains(['[', ']']) || sec.trim() != sec {
        return Err(Error::new("an INI section can't hold brackets or start or end with a space"));
    }
    if key.contains('=') || key.trim() != key || key.starts_with([';', '#', '[']) {
        return Err(Error::new("an INI key can't hold = or look like a comment or a section"));
    }
    Ok(())
}

pub(super) fn apply(old: &str, edits: &[Edit]) -> Result<Vec<u8>> {
    for e in edits {
        check_edit(e)?;
    }
    let (mut lines, crlf) = split_lines(old);
    for e in edits {
        set(&mut lines, &e.path[0], &e.path[1], &plain_text(&e.value));
    }
    Ok(join_lines(&lines, crlf))
}

/// Sets one key in the first section of that name, adding the section or the key when it isn't
/// there. A new key goes after the section's last key, before the blank lines that end it, so the
/// file still reads the way the emulator laid it out.
fn set(lines: &mut Vec<String>, sec: &str, key: &str, value: &str) {
    let (mut start, mut end) = (None, lines.len()); // the section's lines are (start, end)
    for (i, l) in lines.iter().enumerate() {
        if let Some(name) = section(l) {
            if start.is_some() {
                end = i;
                break;
            }
            if name == sec {
                start = Some(i);
            }
        }
    }
    let line = format!("{key} = {value}");
    let Some(start) = start else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{sec}]"));
        lines.push(line);
        return;
    };
    for l in lines.iter_mut().take(end).skip(start + 1) {
        if key_of(l).is_some_and(|(k, _)| k == key) {
            *l = line;
            return;
        }
    }
    let mut at = end;
    while at > start + 1 && lines[at - 1].trim().is_empty() {
        at -= 1;
    }
    insert_lines(lines, at, [line]);
}

pub(super) fn entries(data: &str) -> Vec<Entry> {
    let (lines, _) = split_lines(data);
    let mut out = Vec::new();
    let mut sec = "";
    let mut seen = false;
    for l in &lines {
        if let Some(name) = section(l) {
            sec = name;
            seen = true;
            continue;
        }
        if !seen {
            continue; // a key before any section belongs to none this reads
        }
        if let Some((k, v)) = key_of(l)
            && !k.is_empty()
        {
            out.push(Entry { path: vec![sec.to_string(), k.to_string()], value: Value::Str(v.to_string()) });
        }
    }
    out
}
