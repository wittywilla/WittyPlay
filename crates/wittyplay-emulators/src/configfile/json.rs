// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! JSON: nested objects. The file is read into a tree that keeps its keys in the order the file
//! had them, and written back indented with four spaces. Numbers keep the text they had.

use serde_json::Value as Json;

use super::{Edit, Entry, Error, Result, Value, float_text, is_composite, parse_float};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Obj,
    Arr,
    Scalar,
}

struct Node {
    kind: Kind,
    keys: Vec<String>,
    vals: Vec<Node>,
    /// A scalar's JSON text.
    raw: String,
}

impl Node {
    fn new(kind: Kind) -> Self {
        Node { kind, keys: vec![], vals: vec![], raw: String::new() }
    }
    fn scalar(raw: String) -> Self {
        Node { kind: Kind::Scalar, keys: vec![], vals: vec![], raw }
    }
}

/// Keeps a hostile file from nesting without end.
const MAX_DEPTH: usize = 256;

struct Parser<'a> {
    b: &'a [u8],
    s: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn fail<T>(&self, msg: &str) -> Result<T> {
        Err(Error::new(msg))
    }
    fn value(&mut self, depth: usize) -> Result<Node> {
        if depth > MAX_DEPTH {
            return self.fail("nested too deep");
        }
        self.ws();
        let Some(&c) = self.b.get(self.i) else { return self.fail("unexpected end of JSON input") };
        match c {
            b'{' => {
                self.i += 1;
                let mut n = Node::new(Kind::Obj);
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(n);
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return self.fail("an object key that isn't a string");
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return self.fail("invalid character after object key");
                    }
                    self.i += 1;
                    let v = self.value(depth + 1)?;
                    n.keys.push(k);
                    n.vals.push(v);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(n);
                        }
                        _ => return self.fail("invalid character after object key:value pair"),
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut n = Node::new(Kind::Arr);
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(n);
                }
                loop {
                    let v = self.value(depth + 1)?;
                    n.vals.push(v);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(n);
                        }
                        _ => return self.fail("invalid character after array element"),
                    }
                }
            }
            b'"' => Ok(Node::scalar(string_text(&self.string()?))),
            b't' => self.literal("true"),
            b'f' => self.literal("false"),
            b'n' => self.literal("null"),
            b'-' | b'0'..=b'9' => self.number(),
            _ => self.fail("invalid character looking for the beginning of a value"),
        }
    }
    fn literal(&mut self, w: &str) -> Result<Node> {
        if self.s[self.i..].starts_with(w) {
            self.i += w.len();
            Ok(Node::scalar(w.to_string()))
        } else {
            self.fail("invalid literal")
        }
    }
    fn digits(&mut self) -> usize {
        let st = self.i;
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            self.i += 1;
        }
        self.i - st
    }
    fn number(&mut self) -> Result<Node> {
        let st = self.i;
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        match self.b.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return self.fail("invalid number"),
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if self.digits() == 0 {
                return self.fail("invalid number");
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                return self.fail("invalid number");
            }
        }
        Ok(Node::scalar(self.s[st..self.i].to_string()))
    }
    /// Reads a string at the cursor (which is on its opening quote) and returns its value.
    fn string(&mut self) -> Result<String> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(&c) = self.b.get(self.i) else { return self.fail("unexpected end of JSON input") };
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.i += 1;
                    let Some(&e) = self.b.get(self.i) else { return self.fail("unexpected end of JSON input") };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) && self.s[self.i..].starts_with("\\u") {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                                } else {
                                    out.push('\u{FFFD}');
                                    self.i = save;
                                }
                            } else {
                                out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => return self.fail("invalid character in string escape code"),
                    }
                }
                0..=0x1f => return self.fail("invalid character in string literal"),
                _ => {
                    let ch = self.s[self.i..].chars().next().unwrap_or('\u{FFFD}');
                    out.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }
    fn hex4(&mut self) -> Result<u32> {
        let h = self.s.get(self.i..self.i + 4).unwrap_or("");
        if h.len() != 4 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
            return self.fail("invalid character in \\u hexadecimal character escape");
        }
        self.i += 4;
        Ok(u32::from_str_radix(h, 16).unwrap_or(0xFFFD))
    }
}

fn parse(data: &str) -> Result<Node> {
    if data.trim_matches([' ', '\t', '\n', '\r']).is_empty() {
        return Ok(Node::new(Kind::Obj));
    }
    let mut p = Parser { b: data.as_bytes(), s: data, i: 0 };
    let n = p.value(0)?;
    p.ws();
    if p.i < p.b.len() {
        return Err(Error::new("something after the JSON"));
    }
    if n.kind != Kind::Obj {
        return Err(Error::new("the JSON isn't an object"));
    }
    Ok(n)
}

/// A string as JSON text, the way Go writes it with HTML escaping off.
fn string_text(s: &str) -> String {
    let mut b = String::with_capacity(s.len() + 2);
    b.push('"');
    for c in s.chars() {
        match c {
            '"' => b.push_str("\\\""),
            '\\' => b.push_str("\\\\"),
            '\n' => b.push_str("\\n"),
            '\r' => b.push_str("\\r"),
            '\t' => b.push_str("\\t"),
            '\u{8}' => b.push_str("\\b"),
            '\u{c}' => b.push_str("\\f"),
            c if (c as u32) < 0x20 => b.push_str(&format!("\\u{:04x}", c as u32)),
            '\u{2028}' => b.push_str("\\u2028"),
            '\u{2029}' => b.push_str("\\u2029"),
            c => b.push(c),
        }
    }
    b.push('"');
    b
}

impl Node {
    fn write(&self, b: &mut String, indent: &str) {
        match self.kind {
            Kind::Scalar => b.push_str(&self.raw),
            Kind::Obj | Kind::Arr => {
                let (open, close) = if self.kind == Kind::Arr { ("[", "]") } else { ("{", "}") };
                if self.vals.is_empty() {
                    b.push_str(open);
                    b.push_str(close);
                    return;
                }
                b.push_str(open);
                b.push('\n');
                let inner = format!("{indent}    ");
                for (i, v) in self.vals.iter().enumerate() {
                    b.push_str(&inner);
                    if self.kind == Kind::Obj {
                        b.push_str(&string_text(&self.keys[i]));
                        b.push_str(": ");
                    }
                    v.write(b, &inner);
                    if i < self.vals.len() - 1 {
                        b.push(',');
                    }
                    b.push('\n');
                }
                b.push_str(indent);
                b.push_str(close);
            }
        }
    }
    fn write_compact(&self, b: &mut String) {
        match self.kind {
            Kind::Scalar => b.push_str(&self.raw),
            Kind::Obj | Kind::Arr => {
                b.push(if self.kind == Kind::Arr { '[' } else { '{' });
                for (i, v) in self.vals.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    if self.kind == Kind::Obj {
                        b.push_str(&string_text(&self.keys[i]));
                        b.push(':');
                    }
                    v.write_compact(b);
                }
                b.push(if self.kind == Kind::Arr { ']' } else { '}' });
            }
        }
    }
    fn to_json(&self) -> Json {
        match self.kind {
            Kind::Obj => {
                let mut m = serde_json::Map::new();
                for (k, v) in self.keys.iter().zip(&self.vals) {
                    m.insert(k.clone(), v.to_json());
                }
                Json::Object(m)
            }
            Kind::Arr => Json::Array(self.vals.iter().map(Node::to_json).collect()),
            Kind::Scalar => match scalar_json(&self.raw) {
                Some(j) => j,
                None => Json::Null,
            },
        }
    }
}

fn scalar_json(raw: &str) -> Option<Json> {
    match raw {
        "true" => Some(Json::Bool(true)),
        "false" => Some(Json::Bool(false)),
        "null" => Some(Json::Null),
        _ if raw.starts_with('"') => serde_json::from_str::<String>(raw).ok().map(Json::String),
        _ => raw.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Json::Number),
    }
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Str(s) => string_text(s),
        _ => "null".to_string(),
    }
}

pub(super) fn apply(old: &str, edits: &[Edit]) -> Result<Vec<u8>> {
    let mut root = parse(old)?;
    for e in edits {
        let mut n = &mut root;
        for (i, k) in e.path.iter().enumerate() {
            let last = i == e.path.len() - 1;
            let at = match n.keys.iter().position(|key| key == k) {
                Some(a) => a,
                None => {
                    n.keys.push(k.clone());
                    n.vals.push(if last { Node::new(Kind::Scalar) } else { Node::new(Kind::Obj) });
                    n.vals.len() - 1
                }
            };
            if last && is_composite(&e.value) {
                n.vals[at] = node_of(&e.value);
                break;
            }
            if last {
                let child = &mut n.vals[at];
                if child.kind != Kind::Scalar {
                    return Err(Error::new(format!("{} holds an object or a list", e.path.join("."))));
                }
                child.raw = scalar_text(&e.value);
                break;
            }
            if n.vals[at].kind != Kind::Obj {
                return Err(Error::new(format!("{} runs through a value", e.path.join("."))));
            }
            n = &mut n.vals[at];
        }
    }
    let mut b = String::new();
    root.write(&mut b, "");
    b.push('\n');
    Ok(b.into_bytes())
}

pub(super) fn entries(data: &str) -> Result<Vec<Entry>> {
    let root = parse(data)?;
    let mut out = Vec::new();
    walk(&root, &mut Vec::new(), &mut out);
    Ok(out)
}

fn walk(n: &Node, path: &mut Vec<String>, out: &mut Vec<Entry>) {
    for (i, v) in n.vals.iter().enumerate() {
        path.push(n.keys[i].clone());
        match v.kind {
            Kind::Obj => walk(v, path, out),
            Kind::Arr => {
                let mut c = String::new();
                v.write_compact(&mut c);
                out.push(Entry { path: path.clone(), value: Value::Str(c) });
            }
            Kind::Scalar => {
                if let Some(val) = scalar_value(&v.raw) {
                    out.push(Entry { path: path.clone(), value: val });
                }
            }
        }
        path.pop();
    }
}

/// A scalar's text as a value; `None` is null.
fn scalar_value(raw: &str) -> Option<Value> {
    match raw {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "null" => return None,
        _ => {}
    }
    if raw.starts_with('"') {
        return serde_json::from_str::<String>(raw).ok().map(Value::Str);
    }
    if !raw.contains(['.', 'e', 'E'])
        && let Ok(n) = raw.parse::<i64>()
    {
        return Some(Value::Int(n));
    }
    if let Some(f) = parse_float(raw) {
        return Some(Value::Float(f));
    }
    Some(Value::Str(raw.to_string()))
}

/// Holds a list or an object to what [`node_of`] can write: the scalars an edit may be, lists and
/// objects of them, nested no deeper than a file this reads may be.
pub(super) fn check_value(v: &Value, depth: usize) -> Result<()> {
    if depth > 32 {
        return Err(Error::new("a value nested that deep"));
    }
    match v {
        Value::Bool(_) | Value::Int(_) | Value::Str(_) => {}
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(Error::new("a number that isn't one"));
            }
        }
        Value::List(l) => {
            for x in l {
                check_value(x, depth + 1)?;
            }
        }
        Value::Map(m) => {
            for x in m.values() {
                check_value(x, depth + 1)?;
            }
        }
    }
    Ok(())
}

/// Makes a value into a node to write: an object's keys in order, so the same value always writes
/// the same text.
fn node_of(v: &Value) -> Node {
    match v {
        Value::List(l) => {
            let mut n = Node::new(Kind::Arr);
            n.vals = l.iter().map(node_of).collect();
            n
        }
        Value::Map(m) => {
            let mut n = Node::new(Kind::Obj);
            for (k, x) in m {
                n.keys.push(k.clone());
                n.vals.push(node_of(x));
            }
            n
        }
        other => Node::scalar(scalar_text(other)),
    }
}

/// Says whether the file holds a list or an object at `path`, equal to `v`.
pub(super) fn holds(data: &[u8], path: &[String], v: &Value) -> bool {
    let Ok(text) = std::str::from_utf8(data) else { return false };
    let Ok(root) = parse(text) else { return false };
    let mut n = &root;
    for k in path {
        let Some(i) = n.keys.iter().position(|x| x == k) else { return false };
        if n.kind != Kind::Obj {
            return false;
        }
        n = &n.vals[i];
    }
    n.to_json() == node_of(v).to_json()
}
