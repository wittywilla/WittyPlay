// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reads and edits the settings files emulators keep, in their own formats: INI, TOML, YAML, XML
//! and JSON. An edit changes only the value it names and leaves the rest of the file as the
//! emulator wrote it, so a person's own changes, comments and keys this module knows nothing about
//! survive.
//!
//! The files live in a folder the emulator can write to, and an emulator is treated as something
//! that may have been taken over, so every reader here expects hostile input: it refuses files
//! over [`MAX_SIZE`], never panics, and a value can never add a line, a section or an element of
//! its own.
//!
//! # Files that aren't UTF-8
//!
//! The bytes an edit doesn't touch come back exactly as they were, whatever their encoding, as in
//! the Go (which worked on bytes). A file with a UTF-16 byte order mark is read as UTF-16 and
//! written back as UTF-16 with the same mark and byte order. Any other file that isn't valid UTF-8
//! (Latin-1, a code page) keeps its stray bytes: each one is held as a private-use stand-in
//! while the file is parsed (see [`Wire`]) and put back as the same byte when it's written, and
//! what an edit adds is written as UTF-8. A file whose text already uses those stand-ins, or a UTF-16 file that
//! isn't well-formed, is refused with a message.

mod ini;
mod json;
mod toml;
mod xml;
mod yaml;

use std::collections::BTreeMap;
use std::fmt;

/// The largest file this reads or edits. An emulator's own is a few kilobytes.
pub const MAX_SIZE: usize = 4 << 20;

/// A value an edit writes or an entry holds: a bool, an integer, a float or a string. Only JSON
/// holds a list or an object as one value; those replace whatever the file had there, whole.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// Text.
    Str(String),
    /// A list (JSON only).
    List(Vec<Value>),
    /// An object (JSON only).
    Map(BTreeMap<String, Value>),
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Int(n)
    }
}
impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Value::Float(f)
    }
}

/// Sets one value. `path` names it in the file's own terms (see [`apply`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// Where the value is.
    pub path: Vec<String>,
    /// What it becomes.
    pub value: Value,
}

impl Edit {
    /// An edit of `path` to `value`.
    pub fn new<S: AsRef<str>>(path: &[S], value: impl Into<Value>) -> Self {
        Edit { path: path.iter().map(|s| s.as_ref().to_string()).collect(), value: value.into() }
    }
}

/// One value found in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Where the value is.
    pub path: Vec<String>,
    /// What it holds.
    pub value: Value,
}

impl Entry {
    /// An entry at `path` holding `value`.
    pub fn new<S: AsRef<str>>(path: &[S], value: impl Into<Value>) -> Self {
        Entry { path: path.iter().map(|s| s.as_ref().to_string()).collect(), value: value.into() }
    }
}

/// An error from this module. Its text always starts with "configfile: ".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(msg: impl fmt::Display) -> Self {
        Error(format!("configfile: {msg}"))
    }
    /// The message.
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

/// This module's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Formats this module knows.
pub const FORMATS: [&str; 5] = ["ini", "toml", "yaml", "xml", "json"];

/// Says whether a format is one of [`FORMATS`].
pub fn known(format: &str) -> bool {
    FORMATS.contains(&format)
}

fn too_large() -> Error {
    Error::new(format!("a settings file over {MAX_SIZE} bytes"))
}

/// How a file's bytes were turned into the text the parsers read, so the same bytes can come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wire {
    /// Valid UTF-8, used as it is.
    Utf8,
    /// UTF-16 with a byte order mark; `be` is true for the big-endian mark.
    Utf16 { be: bool },
    /// Not valid UTF-8: each byte that isn't part of a valid sequence is held as `STAND_IN + byte`.
    Bytes,
}

/// The stand-ins for stray bytes 0x80..=0xFF are U+F780..=U+F7FF, in the private use area.
const STAND_IN: u32 = 0xF700;

fn is_stand_in(c: char) -> bool {
    (STAND_IN + 0x80..=STAND_IN + 0xFF).contains(&(c as u32))
}

/// The file as text, and how to turn text back into the file's own bytes.
fn decode(data: &[u8]) -> Result<(String, Wire)> {
    if let [a, b, rest @ ..] = data {
        let be = match (a, b) {
            (0xFF, 0xFE) => Some(false),
            (0xFE, 0xFF) => Some(true),
            _ => None,
        };
        if let Some(be) = be {
            if rest.len() % 2 != 0 {
                return Err(Error::new("the file isn't well-formed UTF-16 text"));
            }
            let units = rest.chunks_exact(2).map(|p| if be { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) });
            let text: std::result::Result<String, _> = char::decode_utf16(units).collect();
            return text.map(|t| (t, Wire::Utf16 { be })).map_err(|_| Error::new("the file isn't well-formed UTF-16 text"));
        }
    }
    if let Ok(t) = std::str::from_utf8(data) {
        return Ok((t.to_string(), Wire::Utf8));
    }
    let mut out = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        if chunk.valid().chars().any(is_stand_in) {
            return Err(Error::new("the file isn't UTF-8 text, and uses the characters its stray bytes are held as"));
        }
        out.push_str(chunk.valid());
        for &b in chunk.invalid() {
            out.push(char::from_u32(STAND_IN + u32::from(b)).unwrap_or('\u{FFFD}'));
        }
    }
    Ok((out, Wire::Bytes))
}

/// The text a parser wrote, as the file's own bytes.
fn encode(text: &str, wire: Wire) -> Vec<u8> {
    match wire {
        Wire::Utf8 => text.as_bytes().to_vec(),
        Wire::Utf16 { be } => {
            let mut out = if be { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
            for u in text.encode_utf16() {
                out.extend_from_slice(&if be { u.to_be_bytes() } else { u.to_le_bytes() });
            }
            out
        }
        Wire::Bytes => {
            let mut out = Vec::with_capacity(text.len());
            let mut buf = [0u8; 4];
            for c in text.chars() {
                if is_stand_in(c) {
                    out.push((c as u32 - STAND_IN) as u8);
                } else {
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
            out
        }
    }
}

/// A stray byte shown as the character of the same number (Latin-1), for a value handed back.
fn shown(s: &str) -> String {
    s.chars().map(|c| if is_stand_in(c) { char::from((c as u32 - STAND_IN) as u8) } else { c }).collect()
}

fn show_value(v: Value) -> Value {
    match v {
        Value::Str(s) => Value::Str(shown(&s)),
        Value::List(l) => Value::List(l.into_iter().map(show_value).collect()),
        Value::Map(m) => Value::Map(m.into_iter().map(|(k, v)| (shown(&k), show_value(v))).collect()),
        v => v,
    }
}

fn has_stand_in(v: &Value) -> bool {
    match v {
        Value::Str(s) => s.chars().any(is_stand_in),
        Value::List(l) => l.iter().any(has_stand_in),
        Value::Map(m) => m.iter().any(|(k, v)| k.chars().any(is_stand_in) || has_stand_in(v)),
        _ => false,
    }
}

/// Makes edits to a file's text and returns the new text. `old` may be empty: the file is then
/// made. Paths are, by format:
///
/// - ini: `[section, key]`
/// - toml: `[table..., key]`, dotted tables as their parts
/// - yaml: `[key, key, ...]` through nested block maps
/// - xml: `[element, element, ...]` from the root element down to the one whose text is set
/// - json: `[key, ...]` through nested objects
///
/// A value that would end up somewhere it can't be written plainly (in a TOML array, under a
/// YAML key that holds a list, in an XML element with children of its own) is refused rather
/// than guessed at.
pub fn apply(format: &str, old: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    if old.len() > MAX_SIZE {
        return Err(too_large());
    }
    for e in edits {
        check_edit(format, e)?;
    }
    let (text, wire) = decode(old)?;
    if wire == Wire::Bytes && edits.iter().any(|e| e.path.iter().any(|p| p.chars().any(is_stand_in)) || has_stand_in(&e.value)) {
        return Err(Error::new("a value can't use the characters this file's stray bytes are held as"));
    }
    let out = match format {
        "ini" => ini::apply(&text, edits)?,
        "toml" => toml::apply(&text, edits)?,
        "yaml" => yaml::apply(&text, edits)?,
        "xml" => xml::apply(text.as_bytes(), edits)?,
        "json" => json::apply(&text, edits)?,
        _ => return Err(Error::new(format!("no format {format:?}"))),
    };
    let out = match std::str::from_utf8(&out) {
        Ok(t) => encode(t, wire),
        Err(_) => return Err(Error::new("the edited file isn't text")),
    };
    if out.len() > MAX_SIZE {
        return Err(too_large());
    }
    // Read the result back the way the next start will: an edit that landed somewhere it
    // doesn't read as itself (a hostile file can be laid out to make that happen) is refused
    // rather than written.
    reads_back(format, &out, edits)?;
    Ok(out)
}

/// The text of a file the parsers just wrote, for the checks that read it back.
fn text_of(out: &[u8]) -> String {
    decode(out).map(|(t, _)| t).unwrap_or_default()
}

fn reads_back(format: &str, out: &[u8], edits: &[Edit]) -> Result<()> {
    let (got, _) = entries_raw(format, out).map_err(|e| Error::new(format!("the edited file doesn't read: {}", e.0)))?;
    for (i, e) in edits.iter().enumerate() {
        if edits[i + 1..].iter().any(|later| same_path(&later.path, &e.path) || has_prefix(&later.path, &e.path)) {
            continue; // a later edit of the same value (or of a value inside it) wins
        }
        let bad = || Error::new(format!("{} doesn't read back as written", e.path.join("/")));
        if format == "json" && is_composite(&e.value) {
            if !json::holds(&text_of(out), &e.path, &e.value) {
                return Err(bad());
            }
            continue;
        }
        match got.iter().find(|en| same_path(&en.path, &e.path)) {
            Some(en) if same_value(format, &en.value, &e.value) => {}
            _ => return Err(bad()),
        }
    }
    Ok(())
}

/// Says whether a value read from a file is the one written: as text for INI (where space around
/// it doesn't count) and XML, as the same type and value for the others.
pub fn same_value(format: &str, read: &Value, written: &Value) -> bool {
    match format {
        "ini" => matches!(read, Value::Str(r) if r.trim() == plain_text(written).trim()),
        "xml" => matches!(read, Value::Str(r) if *r == plain_text(written)),
        _ => read == written,
    }
}

/// Lists the plain values a file holds, in the order they appear. Values are typed where the
/// format types them (TOML, YAML, JSON); INI and XML values are text. A list or a table written
/// in one value is given as its text.
pub fn entries(format: &str, data: &[u8]) -> Result<Vec<Entry>> {
    let (got, wire) = entries_raw(format, data)?;
    if wire != Wire::Bytes {
        return Ok(got);
    }
    Ok(got.into_iter().map(|e| Entry { path: e.path.iter().map(|p| shown(p)).collect(), value: show_value(e.value) }).collect())
}

/// [`entries`], with a file's stray bytes still held as their stand-ins, and how the file was read.
fn entries_raw(format: &str, data: &[u8]) -> Result<(Vec<Entry>, Wire)> {
    if data.len() > MAX_SIZE {
        return Err(too_large());
    }
    let (text, wire) = decode(data)?;
    let got = match format {
        "ini" => Ok(ini::entries(&text)),
        "toml" => toml::entries(&text),
        "yaml" => yaml::entries(&text),
        "xml" => xml::entries(text.as_bytes()),
        "json" => json::entries(&text),
        _ => Err(Error::new(format!("no format {format:?}"))),
    }?;
    Ok((got, wire))
}

/// Refuses what no format may hold: a part of a path or a value that could start a line of its
/// own, a NUL, a number that isn't one.
fn check_edit(format: &str, e: &Edit) -> Result<()> {
    if e.path.is_empty() {
        return Err(Error::new("an edit with no path"));
    }
    if format == "ini" && e.path.len() != 2 {
        return Err(Error::new("an INI path is a section and a key"));
    }
    if e.path.len() > 32 {
        return Err(Error::new("a path that deep"));
    }
    for p in &e.path {
        if p.is_empty() || p.len() > 256 || p.chars().any(char::is_control) {
            return Err(Error::new(format!("the name {p:?} can't be written")));
        }
    }
    match &e.value {
        Value::Bool(_) | Value::Int(_) => {}
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(Error::new("a number that isn't one"));
            }
        }
        Value::Str(s) => {
            if s.contains(['\r', '\n', '\0']) {
                return Err(Error::new("a value must be one line of text"));
            }
        }
        v @ (Value::List(_) | Value::Map(_)) => {
            if format != "json" {
                return Err(Error::new("only JSON holds a list or an object as one value"));
            }
            return json::check_value(v, 0);
        }
    }
    Ok(())
}

/// A value as text, the way INI and XML files hold it.
pub(crate) fn plain_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => format!("{f}"),
        Value::Str(s) => s.clone(),
        _ => String::new(),
    }
}

/// Go's `strconv.FormatFloat(f, 'g', -1, 64)`: the shortest text that reads back as `f`, in
/// exponent form when the exponent is under -4 or at least 6.
pub(crate) fn format_g(f: f64) -> String {
    let e = format!("{f:e}"); // shortest digits, like "1.2345e8"
    let Some((mant, exp)) = e.split_once('e') else { return e };
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..6).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mant}e{sign}{:02}", exp.abs());
    }
    format!("{f}")
}

/// A float as TOML, YAML and JSON need it: always with a point or an exponent, so it reads back
/// as a float rather than an integer.
pub(crate) fn float_text(f: f64) -> String {
    let mut s = format_g(f);
    if !s.contains(['.', 'e', 'E']) {
        s.push_str(".0");
    }
    s
}

/// Splits text into lines without their line ends, and remembers whether the file used CRLF so
/// an edit can keep to it.
pub(crate) fn split_lines(s: &str) -> (Vec<String>, bool) {
    // Only a file that ends every line with CRLF is written back that way: a mixed one gets
    // plain line ends, which every emulator here reads.
    let n = s.matches('\n').count();
    let crlf = n > 0 && s.matches("\r\n").count() == n;
    let t = s.strip_suffix('\n').unwrap_or(s);
    if t.is_empty() && s.len() <= 1 {
        return (Vec::new(), crlf);
    }
    let lines = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    (lines, crlf)
}

pub(crate) fn join_lines(lines: &[String], crlf: bool) -> Vec<u8> {
    if lines.is_empty() {
        return Vec::new();
    }
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut out = lines.join(nl);
    out.push_str(nl);
    out.into_bytes()
}

pub(crate) fn same_path(a: &[String], b: &[String]) -> bool {
    a == b
}

pub(crate) fn has_prefix(p: &[String], prefix: &[String]) -> bool {
    p.len() >= prefix.len() && p[..prefix.len()] == *prefix
}

pub(crate) fn insert_lines(lines: &mut Vec<String>, at: usize, add: impl IntoIterator<Item = String>) {
    let tail = lines.split_off(at);
    lines.extend(add);
    lines.extend(tail);
}

/// A list or an object, which only JSON holds as one value.
pub(crate) fn is_composite(v: &Value) -> bool {
    matches!(v, Value::List(_) | Value::Map(_))
}

/// Go's `strconv.ParseInt(s, 0, 64)`: a sign, then a base prefix (0x, 0o, 0b, or a leading 0 for
/// octal), then digits. Underscores aren't read; callers take them out first.
pub(crate) fn parse_int_any_base(s: &str) -> Option<i64> {
    let (neg, rest) = match s.as_bytes().first()? {
        b'+' => (false, &s[1..]),
        b'-' => (true, &s[1..]),
        _ => (false, s),
    };
    if rest.is_empty() {
        return None;
    }
    let b = rest.as_bytes();
    let (base, digits) = if b[0] == b'0' {
        if b.len() >= 3 && b[1].eq_ignore_ascii_case(&b'b') {
            (2, &rest[2..])
        } else if b.len() >= 3 && b[1].eq_ignore_ascii_case(&b'o') {
            (8, &rest[2..])
        } else if b.len() >= 3 && b[1].eq_ignore_ascii_case(&b'x') {
            (16, &rest[2..])
        } else {
            (8, &rest[1..])
        }
    } else {
        (10, rest)
    };
    let mut n: u128 = 0;
    if digits.is_empty() && base != 8 {
        return None;
    }
    for c in digits.chars() {
        let d = c.to_digit(base)? as u128;
        n = n * u128::from(base) + d;
        if n > u128::from(u64::MAX) {
            return None;
        }
    }
    if neg {
        if n > 1u128 << 63 {
            return None;
        }
        Some((n as i128).wrapping_neg() as i64)
    } else {
        if n > i64::MAX as u128 {
            return None;
        }
        Some(n as i64)
    }
}

/// Go's `strconv.ParseFloat(s, 64)` as far as this module needs it: decimal numbers and the words
/// inf, infinity and nan. A number out of range, a hex float or text with an underscore is none.
pub(crate) fn parse_float(s: &str) -> Option<f64> {
    if s.is_empty() || s.contains('_') {
        return None;
    }
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned.len() >= 2 && unsigned.as_bytes()[..2].eq_ignore_ascii_case(b"0x") {
        return None;
    }
    let word = unsigned.eq_ignore_ascii_case("inf") || unsigned.eq_ignore_ascii_case("infinity");
    if unsigned.eq_ignore_ascii_case("nan") && unsigned.len() != s.len() {
        return None;
    }
    if !word && !unsigned.eq_ignore_ascii_case("nan") && !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let f: f64 = s.parse().ok()?;
    if f.is_infinite() && !word {
        return None;
    }
    Some(f)
}

#[cfg(test)]
mod tests;
