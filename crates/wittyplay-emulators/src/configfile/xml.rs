// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! XML, as Cemu writes its settings.xml: one root element, settings as elements whose text is the
//! value, grouped in elements of their own. The file is read to find where each element's text
//! sits, and only those bytes change; attributes, comments and layout stay.

use std::sync::LazyLock;

use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;

use super::{Edit, Entry, Error, Result, Value, has_prefix, plain_text, same_path};

struct Elem {
    path: Vec<String>,
    /// The start tag's `<`.
    start: usize,
    /// Just after the start tag.
    content_start: usize,
    /// The end tag's `<` (for `<a/>`, the same as `content_start`).
    content_end: usize,
    self_closing: bool,
    children: bool,
    text: String,
}

/// Keeps a hostile file from nesting without end.
const MAX_DEPTH: usize = 64;

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9._-]*$").expect("a fixed pattern"));

fn local(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    match s.rsplit_once(':') {
        Some((_, l)) => l.to_string(),
        None => s.into_owned(),
    }
}

fn scan(data: &[u8]) -> Result<Vec<Elem>> {
    let mut r = Reader::from_reader(data);
    let mut all: Vec<Elem> = Vec::new();
    let mut stack: Vec<usize> = Vec::new(); // indexes into `all`
    loop {
        let before = r.buffer_position() as usize;
        let ev = r.read_event().map_err(Error::new)?;
        let after = r.buffer_position() as usize;
        match ev {
            Event::Eof => break,
            Event::Decl(d) => {
                if let Some(enc) = d.encoding() {
                    let enc = enc.map_err(Error::new)?;
                    if !enc.eq_ignore_ascii_case(b"utf-8") {
                        return Err(Error::new(format!(
                            "xml: encoding \"{}\" declared but Decoder.CharsetReader is nil",
                            String::from_utf8_lossy(&enc)
                        )));
                    }
                }
            }
            ev @ (Event::Start(_) | Event::Empty(_)) => {
                let empty = matches!(ev, Event::Empty(_));
                let (Event::Start(s) | Event::Empty(s)) = ev else { unreachable!() };
                for a in s.attributes().with_checks(false) {
                    a.map_err(Error::new)?;
                }
                if stack.len() >= MAX_DEPTH {
                    return Err(Error::new("elements nested too deep"));
                }
                let mut path = Vec::new();
                if let Some(&top) = stack.last() {
                    all[top].children = true;
                    path = all[top].path.clone();
                }
                path.push(local(s.name().as_ref()));
                all.push(Elem {
                    path,
                    start: before,
                    content_start: after,
                    content_end: after,
                    self_closing: false,
                    children: false,
                    text: String::new(),
                });
                stack.push(all.len() - 1);
                if empty {
                    let e = stack.pop().expect("just pushed");
                    all[e].content_end = after;
                    all[e].self_closing = true;
                }
            }
            Event::End(_) => {
                let Some(e) = stack.pop() else { return Err(Error::new("an end tag with no start")) };
                all[e].content_end = before;
            }
            Event::Text(t) => {
                if let Some(&top) = stack.last() {
                    let s = std::str::from_utf8(&t).map_err(|_| Error::new("the file isn't UTF-8 text"))?;
                    all[top].text.push_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
                }
            }
            Event::CData(t) => {
                if let Some(&top) = stack.last() {
                    let s = std::str::from_utf8(&t).map_err(|_| Error::new("the file isn't UTF-8 text"))?;
                    all[top].text.push_str(s);
                }
            }
            Event::GeneralRef(rf) => {
                let ch: String = if let Some(c) = rf.resolve_char_ref().map_err(Error::new)? {
                    c.to_string()
                } else {
                    let name = rf.decode().map_err(Error::new)?;
                    match &*name {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        other => return Err(Error::new(format!("xml: invalid character entity &{other};"))),
                    }
                };
                if let Some(&top) = stack.last() {
                    all[top].text.push_str(&ch);
                }
            }
            Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err(Error::new("an element that doesn't close"));
    }
    Ok(all)
}

/// Escapes text for XML: the five marks, tabs and line ends as numbers, and what XML can't hold as U+FFFD.
fn escape(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => b.push_str("&#34;"),
            '\'' => b.push_str("&#39;"),
            '&' => b.push_str("&amp;"),
            '<' => b.push_str("&lt;"),
            '>' => b.push_str("&gt;"),
            '\t' => b.push_str("&#x9;"),
            '\n' => b.push_str("&#xA;"),
            '\r' => b.push_str("&#xD;"),
            c if matches!(c as u32, 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF) => b.push(c),
            _ => b.push('\u{FFFD}'),
        }
    }
    b
}

/// The run of spaces and tabs before position `at`, if only those stand between it and the start
/// of its line.
fn line_indent(data: &[u8], at: usize) -> String {
    let mut i = at;
    while i > 0 && matches!(data[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    if i > 0 && data[i - 1] != b'\n' {
        return String::new();
    }
    String::from_utf8_lossy(&data[i..at]).into_owned()
}

pub(super) fn apply(old: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    for e in edits {
        for p in &e.path {
            if !NAME.is_match(p) {
                return Err(Error::new(format!("{p:?} isn't an element name this writes")));
            }
        }
    }
    let mut data = old.to_vec();
    for e in edits {
        data = set(&data, e)?;
    }
    Ok(data)
}

fn splice(data: &[u8], from: usize, to: usize, with: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + with.len());
    out.extend_from_slice(&data[..from]);
    out.extend_from_slice(with.as_bytes());
    out.extend_from_slice(&data[to..]);
    out
}

/// The start tag without its closing `/>` or `>`, and the element's raw name.
fn open_tag(data: &[u8], el: &Elem) -> (String, String) {
    let raw = String::from_utf8_lossy(&data[el.start..el.content_start]).into_owned();
    let t = raw.trim();
    let tag = t.strip_suffix("/>").unwrap_or(t).trim().to_string();
    let name = tag.split_whitespace().next().unwrap_or("").trim_start_matches('<').to_string();
    (tag, name)
}

fn set(data: &[u8], e: &Edit) -> Result<Vec<u8>> {
    let elems = scan(data)?;
    let want = &e.path;
    let name = want.join("/");
    let text = escape(&plain_text(&e.value));
    let lines = data.iter().filter(|&&c| c == b'\n').count();
    let crlf_lines = data.windows(2).filter(|w| w == b"\r\n").count();
    let nl = if lines > 0 && crlf_lines == lines { "\r\n" } else { "\n" };
    let mut parent: Option<&Elem> = None;
    for el in &elems {
        if same_path(&el.path, want) {
            if el.children {
                return Err(Error::new(format!("{name} holds other elements")));
            }
            if el.self_closing {
                let (tag, raw) = open_tag(data, el);
                return Ok(splice(data, el.start, el.content_start, &format!("{tag}>{text}</{raw}>")));
            }
            return Ok(splice(data, el.content_start, el.content_end, &text));
        }
        if el.path.len() < want.len() && has_prefix(want, &el.path) && parent.is_none_or(|p| el.path.len() > p.path.len()) {
            parent = Some(el);
        }
    }
    let mut unit = "    ".to_string();
    let Some(parent) = parent else {
        if !elems.is_empty() {
            return Err(Error::new(format!("the file's root element isn't {}", want[0])));
        }
        let mut b = String::new();
        let trimmed = std::str::from_utf8(data).unwrap_or("").trim_end_matches([' ', '\t', '\r', '\n']);
        if trimmed.trim().is_empty() {
            b.push_str(&format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{nl}"));
        } else {
            b.push_str(trimmed);
            b.push_str(nl);
        }
        b.push_str(&nest(want, &text, "", &unit, nl));
        b.push_str(nl);
        return Ok(b.into_bytes());
    };
    if !parent.text.trim().is_empty() && !parent.children {
        return Err(Error::new(format!("{} holds text, not elements", parent.path.join("/"))));
    }
    // Take the indentation from the file: the parent's own, and one step more for its children.
    let p_ind = line_indent(data, parent.start);
    let mut c_ind = format!("{p_ind}{unit}");
    for el in &elems {
        if el.path.len() == parent.path.len() + 1 && has_prefix(&el.path, &parent.path) && el.start > parent.start {
            let ind = line_indent(data, el.start);
            if ind.len() > p_ind.len() {
                c_ind = ind;
            }
            break;
        }
    }
    if c_ind.len() > p_ind.len() {
        unit = c_ind[p_ind.len()..].to_string();
    }
    let add = format!("{nl}{}", nest(&want[parent.path.len()..], &text, &c_ind, &unit, nl));
    if parent.self_closing {
        let (tag, raw) = open_tag(data, parent);
        return Ok(splice(data, parent.start, parent.content_start, &format!("{tag}>{add}{nl}{p_ind}</{raw}>")));
    }
    if !parent.children {
        // Only blank space inside: it's replaced, so the close tag lands on its own line.
        return Ok(splice(data, parent.content_start, parent.content_end, &format!("{add}{nl}{p_ind}")));
    }
    let mut at = parent.content_end;
    while at > parent.content_start && matches!(data[at - 1], b' ' | b'\t' | b'\r' | b'\n') {
        at -= 1;
    }
    Ok(splice(data, at, at, &add))
}

/// Writes elements nested along `path` with the text in the last.
fn nest(path: &[String], text: &str, indent: &str, unit: &str, nl: &str) -> String {
    if path.len() == 1 {
        return format!("{indent}<{0}>{text}</{0}>", path[0]);
    }
    format!("{indent}<{0}>{nl}{1}{nl}{indent}</{0}>", path[0], nest(&path[1..], text, &format!("{indent}{unit}"), unit, nl))
}

pub(super) fn entries(data: &[u8]) -> Result<Vec<Entry>> {
    let elems = scan(data)?;
    Ok(elems.into_iter().filter(|e| !e.children).map(|e| Entry { path: e.path, value: Value::Str(e.text) }).collect())
}
