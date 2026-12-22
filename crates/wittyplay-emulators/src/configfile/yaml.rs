// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! YAML, as RPCS3 writes its config.yml: block maps nested by indentation, `Key: value` lines
//! whose keys may hold spaces and brackets, values plain or quoted. Lists, block text and flow
//! collections (`{}` and `[]`) are kept as they are and never rewritten. Anything else YAML allows
//! (several documents, a value continued on the next line, tabs for indentation) is refused
//! rather than half understood, since a line added in the wrong place would change what the file
//! means.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    Edit, Entry, Error, Result, Value, float_text, has_prefix, insert_lines, join_lines, parse_float, parse_int_any_base, same_path,
    split_lines,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Blank, a comment, a document marker.
    Other,
    /// `Key: value` or `Key:`.
    Key,
    /// Part of a list or block text: kept, never read as keys.
    Opaque,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Val {
    /// A plain or quoted value.
    Scalar,
    /// Nothing after the colon: a map (or a list) follows, or it's null.
    Empty,
    /// Block text, a flow collection, an anchor, alias or tag.
    Fixed,
}

#[derive(Clone)]
struct Line {
    kind: Kind,
    indent: usize,
    path: Vec<String>,
    /// For a key line: where its value sits in the line, and what it is.
    val_start: usize,
    val_end: usize,
    val: Val,
    quoted: u8,
}

impl Line {
    fn other() -> Self {
        Line { kind: Kind::Other, indent: 0, path: vec![], val_start: 0, val_end: 0, val: Val::Scalar, quoted: 0 }
    }
}

fn err(line: usize, msg: impl std::fmt::Display) -> Error {
    Error::new(format!("line {line}: {msg}"))
}

fn indent_of(l: &str) -> std::result::Result<usize, String> {
    let b = l.as_bytes();
    let n = b.iter().take_while(|&&c| c == b' ').count();
    if n < b.len() && b[n] == b'\t' {
        return Err("a tab in the indentation".into());
    }
    Ok(n)
}

fn scan(lines: &[String]) -> Result<Vec<Line>> {
    let mut out = vec![Line::other(); lines.len()];
    struct Level {
        indent: usize,
        key: String,
        val: Val,
    }
    let mut stack: Vec<Level> = Vec::new();
    let mut opaque_above: isize = -1; // lines indented more than this are part of a list item or block text
    let mut content = false;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let n = indent_of(l).map_err(|e| err(i + 1, e))?;
        if opaque_above >= 0 && n as isize > opaque_above {
            out[i] = Line { kind: Kind::Opaque, indent: n, ..Line::other() };
            continue;
        }
        opaque_above = -1;
        if n == 0 && (t == "---" || t.starts_with("--- ") || t.starts_with('%')) {
            if content {
                return Err(err(i + 1, "more than one document"));
            }
            continue;
        }
        if n == 0 && (t == "..." || t.starts_with("... ")) {
            return Err(err(i + 1, "an end of document"));
        }
        content = true;
        if t == "-" || t.starts_with("- ") {
            // A list item: it and what's under it are kept as they are. The list belongs to the
            // key above, which must hold nothing else.
            if let Some(top) = stack.last()
                && top.indent <= n
                && top.val != Val::Empty
            {
                return Err(err(i + 1, "a list under a value"));
            }
            out[i] = Line { kind: Kind::Opaque, indent: n, ..Line::other() };
            opaque_above = n as isize;
            continue;
        }
        while stack.last().is_some_and(|s| s.indent >= n) {
            stack.pop();
        }
        if stack.last().is_some_and(|s| s.val != Val::Empty) {
            return Err(err(i + 1, "a value continued on another line"));
        }
        let (key, rest) = key_at(&l[n..]).map_err(|e| err(i + 1, e))?;
        let mut path: Vec<String> = stack.iter().map(|s| s.key.clone()).collect();
        path.push(key.clone());
        let mut yl = Line { kind: Kind::Key, indent: n, path, ..Line::other() };
        let mut at = l.len() - rest.len();
        while at < l.len() && l.as_bytes()[at] == b' ' {
            at += 1;
        }
        yl.val_start = at;
        let v = &l[at..];
        let first = v.as_bytes().first().copied();
        match first {
            None | Some(b'#') => {
                yl.val = Val::Empty;
                yl.val_end = at;
            }
            Some(b'|' | b'>') => {
                yl.val = Val::Fixed;
                yl.val_end = l.len();
                opaque_above = n as isize;
            }
            Some(b'[' | b'{') => {
                let end = flow_end(v).map_err(|e| err(i + 1, e))?;
                yl.val = Val::Fixed;
                yl.val_end = at + end;
            }
            Some(b'&' | b'*' | b'!') => {
                yl.val = Val::Fixed;
                yl.val_end = l.len();
            }
            Some(q @ (b'"' | b'\'')) => {
                let (_, end) = quoted(v).map_err(|e| err(i + 1, e))?;
                let after = v[end..].trim();
                if !after.is_empty() && !after.starts_with('#') {
                    return Err(err(i + 1, "something after a quoted value"));
                }
                yl.val = Val::Scalar;
                yl.val_end = at + end;
                yl.quoted = q;
            }
            _ => {
                let mut end = v.len();
                if let Some(j) = v.find(" #") {
                    end = j;
                }
                end = v[..end].trim_end_matches(' ').len();
                if v[..end].contains(": ") || v[..end].ends_with(':') {
                    return Err(err(i + 1, "a map on one line"));
                }
                yl.val = Val::Scalar;
                yl.val_end = at + end;
            }
        }
        let val = yl.val;
        out[i] = yl;
        stack.push(Level { indent: n, key, val });
    }
    Ok(out)
}

/// Reads `Key:` at the start of `s` and returns the key and what follows the colon.
fn key_at(s: &str) -> std::result::Result<(String, &str), String> {
    let b = s.as_bytes();
    if b.is_empty() {
        return Err("not a key".into());
    }
    if b[0] == b'"' || b[0] == b'\'' {
        let (k, end) = quoted(s)?;
        let rest = s[end..].trim_start_matches(' ');
        if !rest.starts_with(':') || (rest.len() > 1 && rest.as_bytes()[1] != b' ') {
            return Err("a quoted key without a colon".into());
        }
        return Ok((k, &rest[1..]));
    }
    if b"?:,[]{}#&*!|>%@`-".contains(&b[0]) {
        return Err("a line this doesn't read".into());
    }
    let mut i = 0;
    loop {
        let j = s[i..].find(':').ok_or("a line that isn't a key")?;
        i += j;
        if i + 1 == s.len() || b[i + 1] == b' ' {
            break;
        }
        i += 1;
    }
    let key = s[..i].trim_end_matches(' ');
    if key.contains(" #") || key.is_empty() {
        return Err("a line that isn't a key".into());
    }
    Ok((key.to_string(), &s[i + 1..]))
}

/// Reads a quoted scalar at the start of `s`: its value and its length.
fn quoted(s: &str) -> std::result::Result<(String, usize), String> {
    let b = s.as_bytes();
    let q = b[0];
    let mut out: Vec<u8> = Vec::new();
    let push_char = |out: &mut Vec<u8>, c: char| {
        let mut buf = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    };
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        if q == b'\'' {
            if c == b'\'' {
                if i + 1 < b.len() && b[i + 1] == b'\'' {
                    out.push(b'\'');
                    i += 2;
                    continue;
                }
                return Ok((String::from_utf8_lossy(&out).into_owned(), i + 1));
            }
            out.push(c);
            i += 1;
            continue;
        }
        match c {
            b'"' => return Ok((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' => {
                if i + 1 >= b.len() {
                    return Err("a string that doesn't close".into());
                }
                i += 1;
                match b[i] {
                    b'0' => out.push(0),
                    b'a' => out.push(7),
                    b'b' => out.push(8),
                    b't' | b'\t' => out.push(b'\t'),
                    b'n' => out.push(b'\n'),
                    b'v' => out.push(11),
                    b'f' => out.push(12),
                    b'r' => out.push(b'\r'),
                    b'e' => out.push(0x1b),
                    e @ (b' ' | b'"' | b'/' | b'\\') => out.push(e),
                    b'N' => push_char(&mut out, '\u{85}'),
                    b'_' => push_char(&mut out, '\u{a0}'),
                    b'L' => push_char(&mut out, '\u{2028}'),
                    b'P' => push_char(&mut out, '\u{2029}'),
                    e @ (b'x' | b'u' | b'U') => {
                        let n = match e {
                            b'x' => 2,
                            b'u' => 4,
                            _ => 8,
                        };
                        if i + n >= b.len() {
                            return Err("a short escape".into());
                        }
                        let hex = s.get(i + 1..i + 1 + n).unwrap_or("");
                        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                            return Err("a bad escape".into());
                        }
                        let r = u32::from_str_radix(hex, 16).map_err(|_| "a bad escape".to_string())?;
                        push_char(&mut out, char::from_u32(r).unwrap_or('\u{FFFD}'));
                        i += n;
                    }
                    _ => return Err("a bad escape".into()),
                }
            }
            _ => out.push(c),
        }
        i += 1;
    }
    Err("a string that doesn't close".into())
}

/// Finds the end of a flow collection that must close on its own line.
fn flow_end(v: &str) -> std::result::Result<usize, String> {
    let b = v.as_bytes();
    let mut depth = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    let after = v[i + 1..].trim();
                    if !after.is_empty() && !after.starts_with('#') {
                        return Err("something after a list".into());
                    }
                    return Ok(i + 1);
                }
            }
            b'"' | b'\'' => {
                let (_, n) = quoted(&v[i..])?;
                i += n - 1;
            }
            _ => {}
        }
        i += 1;
    }
    Err("a list over more than one line".into())
}

static INT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-+]?[0-9]+$").expect("a fixed pattern"));
static FLOAT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$").expect("a fixed pattern"));

/// Types a plain scalar as YAML's core schema does; `None` is null.
fn plain_value(s: &str) -> Option<Value> {
    match s {
        "true" | "True" | "TRUE" => return Some(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Value::Bool(false)),
        "null" | "Null" | "NULL" | "~" | "" => return None,
        _ => {}
    }
    if INT_RE.is_match(s)
        && let Ok(n) = s.parse::<i64>()
    {
        return Some(Value::Int(n));
    }
    if FLOAT_RE.is_match(s)
        && let Some(f) = parse_float(s)
    {
        return Some(Value::Float(f));
    }
    Some(Value::Str(s.to_string()))
}

/// Says whether a string can be written without quotes and read back as the same string, by YAML
/// 1.1 readers as well as 1.2 ones.
fn plain_safe(s: &str) -> bool {
    if s.is_empty()
        || s.trim() != s
        || s.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
    {
        return false;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    if s.chars().any(|r| r.is_control() || matches!(r, '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}')) {
        return false;
    }
    if !matches!(plain_value(s), Some(Value::Str(_))) {
        return false;
    }
    match s.to_lowercase().as_str() {
        "yes" | "no" | "on" | "off" | "y" | "n" | ".inf" | "-.inf" | "+.inf" | ".nan" | "<<" | "=" => return false,
        _ => {}
    }
    // Numbers in other bases, or with underscores, as YAML 1.1 reads them.
    let t = s.trim_start_matches(['+', '-']);
    if t.starts_with(|c: char| c.is_ascii_digit()) {
        let no_us = t.replace('_', "");
        if parse_float(&no_us).is_some() || parse_int_any_base(&no_us).is_some() {
            return false;
        }
        if no_us.len() >= 2 && no_us[..2].eq_ignore_ascii_case("0x") {
            return false;
        }
        if s.contains(':') {
            return false; // 1:30 is a number in base 60 to YAML 1.1
        }
    }
    true
}

fn quote(s: &str) -> String {
    let mut b = String::from("\"");
    for r in s.chars() {
        match r {
            '"' => b.push_str("\\\""),
            '\\' => b.push_str("\\\\"),
            r if (r as u32) < 0x20 || r as u32 == 0x7f || matches!(r, '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}') => {
                b.push_str(&format!("\\u{:04x}", r as u32))
            }
            r => b.push(r),
        }
    }
    b.push('"');
    b
}

fn text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Str(s) => {
            if plain_safe(s) {
                s.clone()
            } else {
                quote(s)
            }
        }
        _ => "\"\"".to_string(),
    }
}

fn key_text(k: &str) -> String {
    if plain_safe(k) && !k.contains(':') { k.to_string() } else { quote(k) }
}

pub(super) fn apply(old: &str, edits: &[Edit]) -> Result<Vec<u8>> {
    let (mut lines, crlf) = split_lines(old);
    for e in edits {
        let sc = scan(&lines)?;
        set(&mut lines, &sc, e)?;
    }
    Ok(join_lines(&lines, crlf))
}

/// The line after the last one under the key on line `i`, before the blank lines and comments
/// that end it. For `i` = -1 it's the end of the file.
fn block_end(sc: &[Line], i: isize) -> usize {
    let mut end = sc.len();
    if i >= 0 {
        let iu = i as usize;
        for (j, l) in sc.iter().enumerate().skip(iu + 1) {
            if l.kind != Kind::Other && l.indent <= sc[iu].indent {
                end = j;
                break;
            }
        }
    }
    while end as isize > i + 1 && sc[end - 1].kind == Kind::Other {
        end -= 1;
    }
    end
}

fn set(lines: &mut Vec<String>, sc: &[Line], e: &Edit) -> Result<()> {
    let want = &e.path;
    let name = want.join(".");
    let mut parent: isize = -1; // the deepest key already there that the path runs through
    let mut parent_line: isize = -1;
    for (i, y) in sc.iter().enumerate() {
        if y.kind != Kind::Key {
            continue;
        }
        if same_path(&y.path, want) {
            if y.val == Val::Fixed {
                return Err(Error::new(format!("{name} holds a list or block text, which this doesn't rewrite")));
            }
            if y.val == Val::Empty && block_end(sc, i as isize) > i + 1 {
                return Err(Error::new(format!("{name} holds a map or a list")));
            }
            let l = lines[i].clone();
            let txt = text(&e.value);
            if y.val == Val::Empty {
                // "Key:" with nothing after it: the value goes after the colon, before a comment.
                let c = l[y.val_start..].trim();
                let head = l[..y.val_start].trim_end_matches(' ');
                lines[i] = if c.is_empty() { format!("{head} {txt}") } else { format!("{head} {txt} {c}") };
                return Ok(());
            }
            lines[i] = format!("{}{}{}", &l[..y.val_start], txt, &l[y.val_end..]);
            return Ok(());
        }
        if y.path.len() < want.len() && has_prefix(want, &y.path) {
            if y.val != Val::Empty {
                return Err(Error::new(format!("{name} runs through a value")));
            }
            if y.path.len() as isize > parent {
                parent = y.path.len() as isize;
                parent_line = i as isize;
            }
        }
    }
    // Add what's missing under the deepest key that's there, indented like its other children.
    let at = block_end(sc, parent_line);
    let mut indent = 0;
    if parent_line >= 0 {
        let pl = parent_line as usize;
        indent = sc[pl].indent + 2;
        for l in &sc[pl + 1..] {
            if l.kind == Kind::Key {
                if l.indent > sc[pl].indent {
                    indent = l.indent;
                }
                break;
            }
            if l.kind == Kind::Opaque {
                return Err(Error::new(format!("{name} is under a list")));
            }
        }
    } else {
        parent = 0;
        for y in sc {
            if y.kind == Kind::Key {
                indent = y.indent;
                break;
            }
        }
    }
    let step = 2;
    let mut add = Vec::new();
    for k in parent as usize..want.len() {
        let mut line = format!("{}{}:", " ".repeat(indent + (k - parent as usize) * step), key_text(&want[k]));
        if k == want.len() - 1 {
            line.push(' ');
            line.push_str(&text(&e.value));
        }
        add.push(line);
    }
    insert_lines(lines, at, add);
    Ok(())
}

pub(super) fn entries(data: &str) -> Result<Vec<Entry>> {
    let (lines, _) = split_lines(data);
    let sc = scan(&lines)?;
    let mut out = Vec::new();
    for (i, y) in sc.iter().enumerate() {
        if y.kind != Kind::Key || y.val == Val::Empty {
            continue;
        }
        let raw = &lines[i][y.val_start..y.val_end];
        let v = if y.val == Val::Scalar && y.quoted != 0 {
            Some(Value::Str(quoted(raw).map(|(v, _)| v).unwrap_or_default()))
        } else if y.val == Val::Scalar {
            plain_value(raw)
        } else {
            Some(Value::Str(raw.to_string()))
        };
        if let Some(v) = v {
            out.push(Entry { path: y.path.clone(), value: v });
        }
    }
    Ok(out)
}
