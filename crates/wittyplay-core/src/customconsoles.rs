// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom consoles let an administrator use a core for a system the table doesn't know. Everything
//! in one comes from a person's form or a pasted JSON file, so it is checked as untrusted input
//! here, once, whichever way it arrived.
//!
//! They are kept apart from [`crate::CONSOLES`] on purpose: the table is what this project offers
//! and has checked the licences of, and `core_license` reads only it.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::consoles::{Bios, CONSOLES, Console, TEST_CONSOLE, contains, normalise};
use crate::controls::has_own_pad;
use crate::gopath;
use crate::jsondec::{DecErr, Decoder, Tok};
use crate::settings::quote;
use crate::util::is_control_or_format;

/// Starts every custom console's id, so one can never collide with a console added to the table in
/// a later version.
pub const CUSTOM_PREFIX: &str = "custom-";

/// The most JSON one console may be sent as.
pub const MAX_CUSTOM_CONSOLE_JSON: usize = 64 << 10;

/// Bounds what the scanner and every console list has to go through.
pub const MAX_CUSTOM_CONSOLES: usize = 200;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// One console as a person or a JSON file describes it. `cores` names cores from this server's own
/// list to offer for it, besides custom cores assigned to it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomConsole {
    /// Its id, or empty to make one.
    #[serde(default, skip_serializing_if = "is_default")]
    pub id: String,
    /// Full name.
    pub name: String,
    /// Short name.
    pub short: String,
    /// File extensions.
    pub extensions: Vec<String>,
    /// Folder names that mean it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// BIOS files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bios: Vec<Bios>,
    /// A console whose controller to copy; a whole RetroPad if empty.
    #[serde(rename = "padLike", default, skip_serializing_if = "is_default")]
    pub pad_like: String,
    /// Cores from the server's list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cores: Vec<String>,
}

static CUSTOM_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^custom-[a-z0-9][a-z0-9-]{0,47}$").expect("pattern"));
static CUSTOM_EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.[a-z0-9][a-z0-9_+-]{0,15}$").expect("pattern"));
static CUSTOM_CORE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").expect("pattern"));
static BIOS_SEGMENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^[^\x00-\x1f<>:"|?*\\/]{1,120}$"#).expect("pattern"));

fn kind_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Builds a value from tokens, reporting mistakes in the words Go's decoder used.
fn build(dec: &mut Decoder, first: bool) -> Result<Value, String> {
    let tok = match dec.token() {
        Ok(t) => t,
        Err(DecErr::Eof) => return Err(if first { "EOF".into() } else { "unexpected EOF".into() }),
        Err(DecErr::Syntax { msg, .. }) => return Err(msg),
    };
    let eof = |e: DecErr| match e {
        DecErr::Eof => "unexpected EOF".to_string(),
        DecErr::Syntax { msg, .. } => msg,
    };
    Ok(match tok {
        Tok::Str(s) => Value::String(s),
        Tok::Num(t) => serde_json::from_str::<Value>(&t).unwrap_or(Value::Null),
        Tok::Bool(b) => Value::Bool(b),
        Tok::Null => Value::Null,
        Tok::Delim(b'[') => {
            let mut items = Vec::new();
            while dec.more() {
                items.push(build(dec, false)?);
            }
            dec.token().map_err(eof)?;
            Value::Array(items)
        }
        Tok::Delim(_) => {
            let mut m = Map::new();
            while dec.more() {
                let Tok::Str(k) = dec.token().map_err(eof)? else { return Err("expected a name".into()) };
                m.insert(k, build(dec, false)?);
            }
            dec.token().map_err(eof)?;
            Value::Object(m)
        }
    })
}

fn go_type_error(v: &Value, field: &str, want: &str) -> String {
    format!("json: cannot unmarshal {} into Go struct field CustomConsole.{field} of type {want}", kind_name(v))
}

fn take_string(v: &Value, field: &str) -> Result<String, String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s.clone()),
        _ => Err(go_type_error(v, field, "string")),
    }
}

fn take_strings(v: &Value, field: &str) -> Result<Vec<String>, String> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => a.iter().map(|e| take_string(e, field)).collect(),
        _ => Err(go_type_error(v, field, "[]string")),
    }
}

fn take_bios(v: &Value) -> Result<Vec<Bios>, String> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => {
            let mut out = Vec::new();
            for e in a {
                match e {
                    Value::Null => out.push(Bios::default()),
                    Value::Object(m) => {
                        let mut b = Bios::default();
                        for (k, val) in m {
                            match k.to_lowercase().as_str() {
                                "file" => b.file = take_string(val, "bios.file")?,
                                "for" => b.for_ = take_string(val, "bios.for")?,
                                "required" => match val {
                                    Value::Null => {}
                                    Value::Bool(x) => b.required = *x,
                                    _ => return Err(go_type_error(val, "bios.required", "bool")),
                                },
                                _ => return Err(format!("json: unknown field {}", quote(k))),
                            }
                        }
                        out.push(b);
                    }
                    _ => return Err(go_type_error(e, "bios", "wittyplay.BIOS")),
                }
            }
            Ok(out)
        }
        _ => Err(go_type_error(v, "bios", "[]wittyplay.BIOS")),
    }
}

/// Reads one console from JSON. Unknown fields are mistakes worth saying so about, rather than
/// something quietly dropped.
pub fn parse_custom_console(raw: &[u8]) -> Result<CustomConsole, String> {
    if raw.len() > MAX_CUSTOM_CONSOLE_JSON {
        return Err("this is too long to be one console".into());
    }
    let mut dec = Decoder::new(raw);
    let value = build(&mut dec, true).map_err(|e| format!("this isn't a console as JSON: {e}"))?;
    let mut c = CustomConsole::default();
    match &value {
        Value::Null => {}
        Value::Object(m) => {
            for (k, v) in m {
                let r = match k.to_lowercase().as_str() {
                    "id" => take_string(v, "id").map(|s| c.id = s),
                    "name" => take_string(v, "name").map(|s| c.name = s),
                    "short" => take_string(v, "short").map(|s| c.short = s),
                    "extensions" => take_strings(v, "extensions").map(|s| c.extensions = s),
                    "aliases" => take_strings(v, "aliases").map(|s| c.aliases = s),
                    "bios" => take_bios(v).map(|s| c.bios = s),
                    "padlike" => take_string(v, "padLike").map(|s| c.pad_like = s),
                    "cores" => take_strings(v, "cores").map(|s| c.cores = s),
                    _ => Err(format!("json: unknown field {}", quote(k))),
                };
                r.map_err(|e| format!("this isn't a console as JSON: {e}"))?;
            }
        }
        other => {
            return Err(format!(
                "this isn't a console as JSON: json: cannot unmarshal {} into Go value of type wittyplay.CustomConsole",
                kind_name(other)
            ));
        }
    }
    // A second value, or anything but the end, means more than one console.
    if !matches!(dec.token(), Err(DecErr::Eof)) {
        return Err("this holds more than one console; add them one at a time".into());
    }
    Ok(c)
}

fn clean_label(what: &str, v: &str, limit: usize) -> Result<String, String> {
    let v = v.trim();
    if v.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    if v.chars().count() > limit {
        return Err(format!("the {what} is longer than {limit} characters"));
    }
    if v.chars().any(bad_label_rune) {
        return Err(format!("the {what} has characters that can't be used"));
    }
    Ok(v.to_string())
}

/// Refuses control and invisible formatting characters, which can make text read as something
/// else, and angle brackets, in case a client ever forgets that this is text.
fn bad_label_rune(r: char) -> bool {
    r == '<' || r == '>' || is_control_or_format(r) || r == '\u{fffd}'
}

/// Allows folders, as `dc/dc_boot.bin` needs, and nothing that climbs out of the BIOS folder or
/// means something special to Windows.
fn safe_bios_path(p: &str) -> bool {
    if p.is_empty() || p.len() > 200 || p.starts_with('/') || p.contains('\\') {
        return false;
    }
    if gopath::clean(p) != p {
        return false;
    }
    p.split('/').all(|seg| seg != "." && seg != ".." && !seg.ends_with('.') && !seg.ends_with(' ') && BIOS_SEGMENT_RE.is_match(seg))
}

fn archive_extension(ext: &str) -> bool {
    matches!(ext, ".zip" | ".7z" | ".rar" | ".gz" | ".tgz" | ".tar")
}

fn slug(s: &str) -> String {
    let mut b = String::new();
    let mut dash = false;
    for r in s.to_lowercase().chars() {
        if r.is_ascii_lowercase() || r.is_ascii_digit() {
            b.push(r);
            dash = false;
        } else if !dash && !b.is_empty() {
            b.push('-');
            dash = true;
        }
    }
    b
}

fn new_custom_id(short: &str, others: &[Console]) -> String {
    let mut base = format!("{CUSTOM_PREFIX}{}", slug(short).trim_matches('-'));
    if base.len() > 48 {
        base = base[..48].trim_end_matches('-').to_string();
    }
    if base == CUSTOM_PREFIX {
        base.push_str("console");
    }
    let mut id = base.clone();
    let mut n = 2;
    while others.iter().any(|c| c.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

impl CustomConsole {
    /// Checks a custom console against everything else and returns it ready to use. `id` is the
    /// console being edited, or "" for a new one. `existing` is the other custom consoles.
    pub fn validate(&self, id: &str, existing: &[Console]) -> Result<Console, String> {
        let name = clean_label("name", &self.name, 80)?;
        let short = clean_label("short name", &self.short, 24)?;
        let mut others: Vec<Console> = CONSOLES.clone();
        others.extend_from_slice(existing);
        for c in &others {
            if c.id == id || c.hidden {
                continue;
            }
            if normalise(&c.name) == normalise(&name) {
                return Err(format!("{} is already a console here", quote(&name)));
            }
            if normalise(&c.short) == normalise(&short) && c.id.starts_with(CUSTOM_PREFIX) {
                return Err(format!("another custom console is already called {}", quote(&short)));
            }
        }
        let mut id = id.to_string();
        if id.is_empty() {
            id = self.id.clone();
            if !id.is_empty() {
                if !CUSTOM_ID_RE.is_match(&id) {
                    return Err(format!("a custom console's ID must look like {CUSTOM_PREFIX}name"));
                }
            } else {
                id = new_custom_id(&short, &others);
            }
            if others.iter().any(|c| c.id == id) {
                return Err(format!("the ID {} is already taken", quote(&id)));
            }
        }
        if normalise(&short).is_empty() || normalise(&name).is_empty() {
            return Err("a console's name needs some letters or numbers".into());
        }
        let mut out =
            Console { id: id.clone(), name: name.clone(), short: short.clone(), pad_like: self.pad_like.clone(), ..Console::default() };

        if self.extensions.is_empty() {
            return Err("list at least one file extension, such as .abc".into());
        }
        if self.extensions.len() > 64 {
            return Err("that's too many file extensions".into());
        }
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for raw in &self.extensions {
            let mut ext = raw.trim().to_lowercase();
            if !ext.starts_with('.') {
                ext = format!(".{ext}");
            }
            if !CUSTOM_EXT_RE.is_match(&ext) {
                return Err(format!("{} isn't a file extension: use letters and numbers, like .abc", quote(raw)));
            }
            if archive_extension(&ext) {
                return Err(format!("{ext} is an archive, which game libraries open anyway; list what's inside"));
            }
            if !seen.insert(ext.clone()) {
                continue;
            }
            // An extension another console already uses can't sort a file by itself, so this
            // console never takes files from one in the table.
            if others.iter().any(|o| o.id != id && o.accepts(&ext)) {
                out.shared.push(ext);
            } else {
                out.extensions.push(ext);
            }
        }

        if self.aliases.len() > 32 {
            return Err("that's too many folder names".into());
        }
        let mut aliases: BTreeSet<String> = BTreeSet::new();
        aliases.insert(normalise(&name));
        aliases.insert(normalise(&short));
        for raw in &self.aliases {
            if raw.chars().any(bad_label_rune) || raw.len() > 80 {
                return Err("a folder name has characters that can't be used".into());
            }
            let a = normalise(raw);
            if a.is_empty() {
                return Err(format!("the folder name {} needs some letters or numbers", quote(raw)));
            }
            if let Some(o) = others.iter().find(|o| o.id != id && contains(&o.aliases, &a)) {
                return Err(format!("the folder name {} already means {}", quote(raw), o.name));
            }
            aliases.insert(a);
        }
        for o in &others {
            if o.id == id {
                continue;
            }
            for a in &o.aliases {
                aliases.remove(a); // its own name yields to a console already using it
            }
        }
        out.aliases = aliases.into_iter().collect();

        if self.bios.len() > 32 {
            return Err("that's too many BIOS files".into());
        }
        for b in &self.bios {
            let file = b.file.trim();
            if !safe_bios_path(file) {
                return Err(format!("{} can't be a BIOS file name: it has to be a plain name inside the BIOS folder", quote(&b.file)));
            }
            let what = match clean_label("BIOS description", &b.for_, 200) {
                Ok(w) => w,
                Err(e) if !b.for_.trim().is_empty() => return Err(e),
                Err(_) => String::new(),
            };
            out.bios.push(Bios { file: file.to_string(), for_: what, required: b.required });
        }

        if !self.pad_like.is_empty() && (!has_own_pad(&self.pad_like) || self.pad_like == TEST_CONSOLE) {
            return Err(format!("{} isn't a console whose controller can be copied", quote(&self.pad_like)));
        }
        if self.cores.len() > 32 {
            return Err("that's too many cores".into());
        }
        for core in &self.cores {
            if !CUSTOM_CORE_RE.is_match(core) {
                return Err(format!("{} isn't the name of a core", quote(core)));
            }
        }
        Ok(out)
    }
}

/// Turns a console back into what describes it, to edit or export.
pub fn custom_console_input(c: &Console, cores: &[String]) -> CustomConsole {
    let mut extensions = c.extensions.clone();
    extensions.extend(c.shared.iter().cloned());
    CustomConsole {
        id: c.id.clone(),
        name: c.name.clone(),
        short: c.short.clone(),
        extensions,
        aliases: c.aliases.clone(),
        bios: c.bios.clone(),
        pad_like: c.pad_like.clone(),
        cores: cores.to_vec(),
    }
}

/// Says whether an id belongs to a custom console.
pub fn is_custom_console(id: &str) -> bool {
    id.starts_with(CUSTOM_PREFIX)
}
