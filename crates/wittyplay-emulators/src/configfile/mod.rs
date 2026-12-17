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
//! A file must be UTF-8 text; one that isn't is refused with a message rather than rewritten.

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

fn as_text(data: &[u8]) -> Result<&str> {
    std::str::from_utf8(data).map_err(|_| Error::new("the file isn't UTF-8 text"))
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
    let out = match format {
        "ini" => ini::apply(as_text(old)?, edits)?,
        "toml" => toml::apply(as_text(old)?, edits)?,
        "yaml" => yaml::apply(as_text(old)?, edits)?,
        "xml" => xml::apply(old, edits)?,
        "json" => json::apply(as_text(old)?, edits)?,
        _ => return Err(Error::new(format!("no format {format:?}"))),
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

fn reads_back(format: &str, out: &[u8], edits: &[Edit]) -> Result<()> {
    let got = entries(format, out).map_err(|e| Error::new(format!("the edited file doesn't read: {}", e.0)))?;
    for (i, e) in edits.iter().enumerate() {
        if edits[i + 1..].iter().any(|later| same_path(&later.path, &e.path) || has_prefix(&later.path, &e.path)) {
            continue; // a later edit of the same value (or of a value inside it) wins
        }
        let bad = || Error::new(format!("{} doesn't read back as written", e.path.join("/")));
        if format == "json" && is_composite(&e.value) {
            if !json::holds(out, &e.path, &e.value) {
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
    if data.len() > MAX_SIZE {
        return Err(too_large());
    }
    match format {
        "ini" => Ok(ini::entries(as_text(data)?)),
        "toml" => toml::entries(as_text(data)?),
        "yaml" => yaml::entries(as_text(data)?),
        "xml" => xml::entries(data),
        "json" => json::entries(as_text(data)?),
        _ => Err(Error::new(format!("no format {format:?}"))),
    }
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
    if unsigned.len() >= 2 && unsigned[..2].eq_ignore_ascii_case("0x") {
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
