// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! TOML, as melonDS and xemu write it: tables, dotted tables, and `key = value` lines holding
//! strings, numbers and booleans. Arrays and inline tables are read as their text and never
//! rewritten. This reads line by line rather than building a tree, so whatever it doesn't edit
//! stays exactly as it was.

use super::{
    Edit, Entry, Error, Result, Value, float_text, has_prefix, insert_lines, join_lines, parse_float, parse_int_any_base, same_path,
    split_lines,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Blank, or a comment.
    Other,
    /// A table header.
    Table,
    /// A key line.
    Key,
    /// The rest of a value begun on a line above.
    More,
}

/// What one line of a TOML file is.
#[derive(Clone)]
struct Line {
    kind: Kind,
    /// The table the line is in (for a header: the one it opens).
    table: Vec<String>,
    /// A key line's own key, dotted parts split.
    key: Vec<String>,
    /// The value's place in the line, for a key line.
    val_start: usize,
    val_end: usize,
    /// Whether it's a plain scalar this may rewrite.
    scalar: bool,
    /// A header for an array of tables: nothing in it is edited.
    array: bool,
    /// A key line's value's last line: a list may run on.
    last: usize,
}

impl Line {
    fn other() -> Self {
        Line { kind: Kind::Other, table: vec![], key: vec![], val_start: 0, val_end: 0, scalar: false, array: false, last: 0 }
    }
    /// Where a key line's value lives: its table, then its own dotted key.
    fn full_path(&self) -> Vec<String> {
        let mut p = self.table.clone();
        p.extend(self.key.iter().cloned());
        p
    }
}

fn err(line: usize, msg: impl std::fmt::Display) -> Error {
    Error::new(format!("line {line}: {msg}"))
}

fn trim_blank(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

/// Reads a file's lines. It refuses one whose strings or arrays don't end, since a line added
/// after them would be read as part of them.
fn scan(lines: &[String]) -> Result<Vec<Line>> {
    let mut out = vec![Line::other(); lines.len()];
    let mut table: Vec<String> = Vec::new();
    let mut in_array = false;
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            i += 1;
            continue;
        }
        if t.starts_with('[') {
            let arr = t.starts_with("[[");
            let inner = t.strip_prefix("[[").or_else(|| t.strip_prefix('[')).unwrap_or(t);
            let (parts, rest) = key_parts(inner).map_err(|e| err(i + 1, e))?;
            let closing = if arr { "]]" } else { "]" };
            let rest = rest.trim();
            if !rest.starts_with(closing) {
                return Err(err(i + 1, "a table header that doesn't close"));
            }
            let after = rest[closing.len()..].trim();
            if !after.is_empty() && !after.starts_with('#') {
                return Err(err(i + 1, "something after a table header"));
            }
            table = parts;
            in_array = arr;
            out[i] = Line { kind: Kind::Table, table: table.clone(), array: arr, ..Line::other() };
            i += 1;
            continue;
        }
        let lead = l.len() - trim_blank(l).len();
        let (parts, rest) = key_parts(&l[lead..]).map_err(|e| err(i + 1, e))?;
        let rest = trim_blank(rest);
        if !rest.starts_with('=') {
            return Err(err(i + 1, "a key without a value"));
        }
        let mut val_start = l.len() - rest.len() + 1;
        while val_start < l.len() && matches!(l.as_bytes()[val_start], b' ' | b'\t') {
            val_start += 1;
        }
        let mut kl = Line { kind: Kind::Key, table: table.clone(), key: parts, val_start, array: in_array, ..Line::other() };
        // A value that runs over more than one line: a multi-line string or an array.
        let (end, scalar, more) = value_end(l, val_start).map_err(|e| err(i + 1, e))?;
        if let Some(more) = more {
            let j = find_close(lines, i, val_start, more).map_err(|e| err(i + 1, e))?;
            kl.val_end = l.len();
            kl.scalar = false;
            kl.last = j;
            out[i] = kl;
            for slot in out.iter_mut().take(j + 1).skip(i + 1) {
                *slot = Line { kind: Kind::More, table: table.clone(), ..Line::other() };
            }
            i = j + 1;
            continue;
        }
        kl.val_end = end;
        kl.scalar = scalar;
        kl.last = i;
        out[i] = kl;
        i += 1;
    }
    Ok(out)
}

fn is_bare(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// The leading bare-key characters of `s`.
fn bare(s: &str) -> &str {
    let n = s.bytes().take_while(|&c| is_bare(c)).count();
    &s[..n]
}

/// Reads a dotted key from the start of `s` and returns its parts and what follows.
fn key_parts(mut s: &str) -> std::result::Result<(Vec<String>, &str), String> {
    let mut parts = Vec::new();
    loop {
        s = trim_blank(s);
        let part;
        if s.starts_with('"') {
            let (v, n) = basic_string(s)?;
            part = v;
            s = &s[n..];
        } else if let Some(after) = s.strip_prefix('\'') {
            let end = after.find('\'').ok_or("a key's quote doesn't close")?;
            part = after[..end].to_string();
            s = &after[end + 1..];
        } else {
            let m = bare(s);
            if m.is_empty() {
                return Err("not a key".into());
            }
            part = m.to_string();
            s = &s[m.len()..];
        }
        parts.push(part);
        let t = trim_blank(s);
        match t.strip_prefix('.') {
            Some(after) => s = after,
            None => return Ok((parts, s)),
        }
    }
}

/// Reads a "double-quoted" string at the start of `s`: its value and its length.
fn basic_string(s: &str) -> std::result::Result<(String, usize), String> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' => return Ok((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' => {
                if i + 1 >= b.len() {
                    return Err("a string that doesn't close".into());
                }
                i += 1;
                match b[i] {
                    b'b' => out.push(8),
                    b't' => out.push(b'\t'),
                    b'n' => out.push(b'\n'),
                    b'f' => out.push(12),
                    b'r' => out.push(b'\r'),
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    e @ (b'u' | b'U') => {
                        let n = if e == b'U' { 8 } else { 4 };
                        if i + n >= b.len() {
                            return Err("a short escape".into());
                        }
                        let hex = s.get(i + 1..i + 1 + n).unwrap_or("");
                        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                            return Err("a bad escape".into());
                        }
                        let r = u32::from_str_radix(hex, 16).map_err(|_| "a bad escape".to_string())?;
                        let ch = char::from_u32(r).unwrap_or('\u{FFFD}');
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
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

/// Finds where the value starting at `l[at..]` ends on its line. `scalar` says it's a string,
/// number or boolean; `more`, when set, is what closes a value that goes on past this line.
fn value_end(l: &str, at: usize) -> std::result::Result<(usize, bool, Option<&'static str>), String> {
    let s = &l[at..];
    if s.is_empty() {
        return Err("a key without a value".into());
    }
    if s.starts_with("\"\"\"") || s.starts_with("'''") {
        let q = &s[..3];
        let more: &'static str = if q == "\"\"\"" { "\"\"\"" } else { "'''" };
        return Ok(match s[3..].find(q) {
            Some(i) => (at + 3 + i + 3, false, None),
            None => (l.len(), false, Some(more)),
        });
    }
    let first = s.as_bytes()[0];
    match first {
        b'"' => {
            let (_, n) = basic_string(s)?;
            return Ok((at + n, true, None));
        }
        b'\'' => {
            let i = s[1..].find('\'').ok_or("a string that doesn't close")?;
            return Ok((at + i + 2, true, None));
        }
        b'[' | b'{' => {
            let (depth, i) = brackets(s, 0)?;
            if depth > 0 {
                if first == b'{' {
                    return Err("an inline table over more than one line".into());
                }
                return Ok((l.len(), false, Some("]")));
            }
            return Ok((at + i, false, None));
        }
        _ => {}
    }
    // A bare value: a number, a boolean or a date, up to a comment or the end.
    let mut end = l.len();
    if let Some(i) = s.find('#') {
        end = at + i;
    }
    while end > at && matches!(l.as_bytes()[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    Ok((end, true, None))
}

/// Walks `s`, counting brackets outside strings, until they balance or the line ends. It
/// returns the depth left and where it stopped.
fn brackets(s: &str, mut depth: i32) -> std::result::Result<(i32, usize), String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth <= 0 {
                    return Ok((0, i + 1));
                }
            }
            b'#' => return Ok((depth, b.len())),
            b'"' | b'\'' => {
                if s[i..].starts_with("\"\"\"") || s[i..].starts_with("'''") {
                    return Err("a multi-line string inside a list".into());
                }
                if c == b'"' {
                    let (_, n) = basic_string(&s[i..])?;
                    i += n;
                    continue;
                }
                let j = s[i + 1..].find('\'').ok_or("a string that doesn't close")?;
                i += j + 2;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Ok((depth, i))
}

/// Finds the line that closes a value begun on line `i`.
fn find_close(lines: &[String], i: usize, val_start: usize, closing: &str) -> std::result::Result<usize, String> {
    if closing == "]" {
        // Count again from the value's start, carrying the depth across lines.
        let (mut depth, _) = brackets(&lines[i][val_start..], 0)?;
        for (j, l) in lines.iter().enumerate().skip(i + 1) {
            let (d, _) = brackets(l, depth)?;
            if d <= 0 {
                return Ok(j);
            }
            depth = d;
        }
        return Err("a list that doesn't close".into());
    }
    for (j, l) in lines.iter().enumerate().skip(i + 1) {
        if l.contains(closing) {
            return Ok(j);
        }
    }
    Err("a string that doesn't close".into())
}

/// Reads a plain value's text as a bool, an int, a float or a string. Anything else (a date,
/// say) is given as its text.
fn scalar_value(s: &str) -> Value {
    if s == "true" {
        return Value::Bool(true);
    }
    if s == "false" {
        return Value::Bool(false);
    }
    if s.starts_with('"') {
        if let Ok((v, n)) = basic_string(s)
            && n == s.len()
        {
            return Value::Str(v);
        }
    } else if s.starts_with('\'') && s.len() >= 2 {
        return Value::Str(s[1..s.len() - 1].to_string());
    }
    let clean = s.replace('_', "");
    if let Some(n) = parse_int_any_base(&clean) {
        return Value::Int(n);
    }
    if !clean.starts_with("0x")
        && let Some(f) = parse_float(&clean)
    {
        return Value::Float(f);
    }
    Value::Str(s.to_string())
}

fn key_text(k: &str) -> String {
    if bare(k) == k { k.to_string() } else { quote(k) }
}

fn quote(s: &str) -> String {
    let mut b = String::from("\"");
    for r in s.chars() {
        match r {
            '"' => b.push_str("\\\""),
            '\\' => b.push_str("\\\\"),
            '\t' => b.push_str("\\t"),
            r if (r as u32) < 0x20 || r as u32 == 0x7f => b.push_str(&format!("\\u{:04X}", r as u32)),
            r => b.push(r),
        }
    }
    b.push('"');
    b
}

fn value_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Str(s) => quote(s),
        _ => "\"\"".to_string(),
    }
}

fn dotted(parts: &[String]) -> String {
    parts.iter().map(|p| key_text(p)).collect::<Vec<_>>().join(".")
}

pub(super) fn apply(old: &str, edits: &[Edit]) -> Result<Vec<u8>> {
    let (mut lines, crlf) = split_lines(old);
    for e in edits {
        let sc = scan(&lines)?;
        set(&mut lines, &sc, e)?;
    }
    Ok(join_lines(&lines, crlf))
}

fn set(lines: &mut Vec<String>, sc: &[Line], e: &Edit) -> Result<()> {
    let want = &e.path;
    let val = value_text(&e.value);
    for (i, t) in sc.iter().enumerate() {
        if t.kind != Kind::Key || t.array {
            continue;
        }
        let p = t.full_path();
        if same_path(&p, want) {
            if !t.scalar {
                return Err(Error::new(format!("{} holds a list or a table, which this doesn't rewrite", want.join("."))));
            }
            let l = &lines[i];
            lines[i] = format!("{}{}{}", &l[..t.val_start], val, &l[t.val_end..]);
            return Ok(());
        }
        if has_prefix(want, &p) || has_prefix(&p, want) {
            // The path runs through a plain value, or names a table of values.
            return Err(Error::new(format!("{} isn't a plain value here", want.join("."))));
        }
    }
    let parent = &want[..want.len() - 1];
    for t in sc {
        if t.kind == Kind::Table && same_path(&t.table, want) {
            return Err(Error::new(format!("{} is a table", want.join("."))));
        }
        if t.kind == Kind::Table && t.array && has_prefix(want, &t.table) {
            return Err(Error::new(format!("{} is in a list of tables", want.join("."))));
        }
    }
    let last_key = &want[want.len() - 1];
    // The table is there: the key goes after its last key.
    if let Some(at) = table_end(sc, parent) {
        insert_lines(lines, at, [format!("{} = {}", key_text(last_key), val)]);
        return Ok(());
    }
    // A table made by dotted keys inside another (display.quality.x = 1 under [display]): a
    // header for it now would define it twice, so the key goes beside the others, dotted too.
    for t in sc.iter().rev() {
        if t.kind != Kind::Key || t.array {
            continue;
        }
        let p = t.full_path();
        if p.len() > parent.len() && has_prefix(&p, parent) && t.table.len() <= parent.len() {
            let key = dotted(&want[t.table.len()..]);
            insert_lines(lines, t.last + 1, [format!("{key} = {val}")]);
            return Ok(());
        }
    }
    if parent.is_empty() {
        let mut at = 0;
        while at < sc.len() && sc[at].kind != Kind::Table {
            at += 1;
        }
        while at > 0 && lines[at - 1].trim().is_empty() {
            at -= 1;
        }
        insert_lines(lines, at, [format!("{} = {}", key_text(&want[0]), val)]);
        return Ok(());
    }
    if lines.last().is_some_and(|l| !l.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push(format!("[{}]", dotted(parent)));
    lines.push(format!("{} = {}", key_text(last_key), val));
    Ok(())
}

/// Where a new key for a table's header goes: after the table's last key, before the blank lines
/// and comments that end it. `None` when the file has no header for it.
fn table_end(sc: &[Line], table: &[String]) -> Option<usize> {
    if table.is_empty() {
        return None;
    }
    let start = sc.iter().position(|t| t.kind == Kind::Table && !t.array && same_path(&t.table, table))?;
    let mut end = sc.len();
    for (i, t) in sc.iter().enumerate().skip(start + 1) {
        if t.kind == Kind::Table {
            end = i;
            break;
        }
    }
    while end > start + 1 && sc[end - 1].kind == Kind::Other {
        end -= 1;
    }
    Some(end)
}

pub(super) fn entries(data: &str) -> Result<Vec<Entry>> {
    let (lines, _) = split_lines(data);
    let sc = scan(&lines)?;
    let mut out = Vec::new();
    for (i, t) in sc.iter().enumerate() {
        if t.kind != Kind::Key || t.array {
            continue;
        }
        let raw = &lines[i][t.val_start..t.val_end];
        let v = if t.scalar { scalar_value(raw) } else { Value::Str(raw.to_string()) };
        out.push(Entry { path: t.full_path(), value: v });
    }
    Ok(out)
}
