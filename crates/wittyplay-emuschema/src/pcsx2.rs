// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! PCSX2 reads and writes its settings in `LoadSave` functions, through macros that name the
//! member and, sometimes, the key:
//!
//! ```text
//! SettingsWrapSection("EmuCore/GS");
//! SettingsWrapBitBoolEx(PCRTCAntiBlur, "pcrtc_antiblur");
//! SettingsWrapIntEnumEx(Renderer, "Renderer");
//! ```
//!
//! A member's type comes from its declaration in `Config.h`, its default from the struct's
//! constructor (or the declaration's initialiser). With `-datapath <dir>`, the file is
//! `<dir>/PCSX2/inis/PCSX2.ini`; the settings folder is that dir.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_emulators::Choice;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number};
use crate::cpp::{Enumerator, c_string, consts_of, parse_consts, parse_enums, preprocess, re, split_top};
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &["pcsx2/Pcsx2Config.cpp", "pcsx2/Config.h"];

const INI: &str = "PCSX2/inis/PCSX2.ini";

static LOAD_SAVE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)^void\s+((?:\w+::)*)(LoadSave|LoadSaveCore)\s*\(\s*SettingsWrapper&\s*wrap\s*\)"));
static MACRO: LazyLock<Regex> = LazyLock::new(|| {
    re(r"SettingsWrap(Section|Entry|EntryEx|Bitfield|BitBool|BitfieldEx|BitBoolEx|EnumEx|ParsedEnum|IntEnumEx)\s*\(([^;]*)\)\s*;")
});
static LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"wrap\.(Entry|EntryBitBool|EntryBitfield)\s*\(\s*(CURRENT_SETTINGS_SECTION|"[^"]*")\s*,\s*("[^"]*")\s*,\s*([\w.\[\]]+)"#)
});

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let cpp = preprocess(file(files, "pcsx2/Pcsx2Config.cpp"));
    let h = preprocess(file(files, "pcsx2/Config.h"));
    let mut consts = consts_of(&h);
    parse_consts(&cpp, &mut consts);
    let enums = parse_enums(&h, &consts);
    let mut out = Vec::new();
    for m in LOAD_SAVE.captures_iter(&cpp) {
        let end = m.get(0).map_or(0, |x| x.end());
        let scope = m[1].strip_suffix("::").unwrap_or(&m[1]);
        let mut struct_name = &scope[scope.rfind(':').map_or(0, |i| i + 1)..];
        if &m[2] == "LoadSaveCore" {
            struct_name = "Pcsx2Config";
        }
        let body = brace_body(&cpp, end);
        let decl = struct_body(&h, struct_name);
        let ctor = constructor(&cpp, struct_name);
        out.extend(options(body, decl, ctor, &cpp, &consts, &enums));
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// One call in a `LoadSave` body, in source order.
struct Call {
    at: usize,
    macro_name: String,
    args: String,
    literal: bool,
    lit_section: String,
    lit_key: String,
    member: String,
    bit_bool: bool,
}

/// Reads one `LoadSave` function's body.
fn options(
    body: &str,
    decl: &str,
    ctor: &str,
    cpp: &str,
    consts: &HashMap<String, String>,
    enums: &HashMap<String, Vec<Enumerator>>,
) -> Vec<Opt> {
    let mut out = Vec::new();
    let mut section = String::new();
    // Calls in source order: the macros, and wrap.Entry calls with a key written out.
    let mut calls: Vec<Call> = Vec::new();
    for m in MACRO.captures_iter(body) {
        calls.push(Call {
            at: m.get(0).map_or(0, |x| x.start()),
            macro_name: m[1].to_string(),
            args: m[2].to_string(),
            literal: false,
            lit_section: String::new(),
            lit_key: String::new(),
            member: String::new(),
            bit_bool: false,
        });
    }
    for m in LITERAL.captures_iter(body) {
        let sec = &m[2];
        calls.push(Call {
            at: m.get(0).map_or(0, |x| x.start()),
            macro_name: String::new(),
            args: String::new(),
            literal: true,
            lit_section: if sec != "CURRENT_SETTINGS_SECTION" { c_string(sec).unwrap_or_default() } else { String::new() },
            lit_key: c_string(&m[3]).unwrap_or_default(),
            member: m[4].to_string(),
            bit_bool: &m[1] == "EntryBitBool",
        });
    }
    calls.sort_by_key(|c| c.at);
    for c in &calls {
        let member: String;
        let key: String;
        let mut kind: String;
        let mut sec = section.clone();
        if c.literal {
            member = c.member.clone();
            key = c.lit_key.clone();
            kind = if c.bit_bool { "BitBool" } else { "Entry" }.to_string();
            if !c.lit_section.is_empty() {
                sec = c.lit_section.clone();
            }
        } else {
            let args: Vec<&str> = split_top(&c.args, b',').into_iter().map(str::trim).collect();
            if c.macro_name == "Section" {
                section = c_string(args[0]).unwrap_or_default(); // a section made at run time is "": skipped
                continue;
            }
            member = args[0].to_string();
            let mut k = args[0].to_string();
            kind = c.macro_name.clone();
            if args.len() > 1 {
                match c_string(args[1]) {
                    Some(s) => k = s,
                    None => continue,
                }
            }
            key = k;
            kind = kind.strip_suffix("Ex").unwrap_or(&kind).to_string();
            if c.macro_name == "EnumEx" {
                let Some(names) = args.get(2) else {
                    continue;
                };
                kind = format!("EnumEx:{names}");
            }
        }
        if sec.is_empty() || key.is_empty() {
            continue;
        }
        let mut o = Opt {
            file: INI.to_string(),
            format: "ini".into(),
            path: vec![sec.clone(), key.clone()],
            group: group_label(&[sec.as_str()]),
            ..Default::default()
        };
        let (typ, init) = member_decl(decl, &member);
        let (mut def, mut has_def) = match assigned(ctor, &member) {
            Some(d) => (d, true),
            None => (String::new(), false),
        };
        if !has_def {
            has_def = !init.is_empty();
            def = init;
        }
        if kind == "BitBool" {
            o.typ = "bool";
            if !has_def {
                def = "false".into(); // the constructor clears the bitset first
            }
            o.default = Some(boolean(&def, consts).0.into());
        } else if kind == "Bitfield" || kind == "IntEnum" {
            if kind == "IntEnum"
                && let Some(list) = enums.get(last_name(&typ))
            {
                o.typ = "enum";
                o.choices = enum_choices(list, false);
                if let Some(f) = number(&def, &enum_consts(consts, last_name(&typ), list)) {
                    o.default = Some(Dflt::Str((f as i64).to_string()));
                }
            } else {
                o.typ = "int";
                if !has_def {
                    def = "0".into();
                }
                o.default = number(&def, consts).map(Dflt::Num);
            }
        } else if let Some(array) = kind.strip_prefix("EnumEx:") {
            let names = names_of(cpp, array);
            let list: &[Enumerator] = enums.get(last_name(&typ)).map_or(&[], |v| v.as_slice());
            if names.is_empty() || list.is_empty() {
                continue;
            }
            o.typ = "enum";
            for n in &names {
                o.choices.push(Choice { value: n.clone(), label: n.clone() });
            }
            if let Some(f) = number(&def, &enum_consts(consts, last_name(&typ), list))
                && f >= 0.0
                && (f as usize) < names.len()
            {
                o.default = Some(Dflt::Str(names[f as usize].clone()));
            }
        } else if kind == "Entry" {
            if typ == "bool" {
                o.typ = "bool";
                o.default = Some(boolean(&def, consts).0.into());
            } else if typ == "float" || typ == "double" {
                o.typ = "float";
                o.default = number(&def, consts).map(Dflt::Num);
            } else if typ == "std::string" {
                o.typ = "string";
                o.default = Some(Dflt::Str(String::new()));
                if has_def {
                    let Some(s) = c_string(&def) else {
                        continue; // worked out at run time (a file name from the BIOS, say)
                    };
                    o.default = Some(Dflt::Str(s));
                }
            } else if is_int_type(&typ) {
                o.typ = "int";
                if !has_def {
                    def = "0".into();
                }
                o.default = number(&def, consts).map(Dflt::Num);
            } else {
                continue; // a member this can't place: a local, a struct of its own
            }
        } else {
            continue; // ParsedEnum: names that come from functions, not a list
        }
        out.push(o);
    }
    out
}

pub(crate) fn is_int_type(t: &str) -> bool {
    matches!(
        t,
        "int"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "s8"
            | "s16"
            | "s32"
            | "s64"
            | "uint"
            | "unsigned"
            | "size_t"
            | "int32_t"
            | "uint32_t"
            | "uint8_t"
    )
}

/// The part of a type after its last `:`.
pub(crate) fn last_name(t: &str) -> &str {
    &t[t.rfind(':').map_or(0, |i| i + 1)..]
}

/// Adds an enum's names to the constants, as `Name` and `Type::Name`.
pub(crate) fn enum_consts(consts: &HashMap<String, String>, typ: &str, list: &[Enumerator]) -> HashMap<String, String> {
    let mut local = consts.clone();
    for e in list {
        let v = e.value.to_string();
        local.insert(e.name.clone(), v.clone());
        local.insert(format!("{typ}::{}", e.name), v);
    }
    local
}

/// The text inside the braces that open at or after `from`.
pub(crate) fn brace_body(s: &str, from: usize) -> &str {
    let Some(start) = s[from..].find('{') else {
        return "";
    };
    let start = start + from;
    let mut depth = 0i32;
    for (i, &c) in s.as_bytes().iter().enumerate().skip(start) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &s[start + 1..i];
                }
            }
            _ => {}
        }
    }
    &s[start + 1..]
}

/// A struct's declaration, found by name.
pub(crate) fn struct_body<'a>(h: &'a str, name: &str) -> &'a str {
    let r = re(&format!(r"\b(?:struct|class)\s+{}\s*(?:final\s*)?(?::[^{{;]*)?\{{", regex::escape(name)));
    match r.find(h) {
        Some(m) => brace_body(h, m.end() - 1),
        None => "",
    }
}

fn constructor<'a>(cpp: &'a str, struct_name: &str) -> &'a str {
    let q = regex::escape(struct_name);
    let r = re(&format!(r"(?m)^(?:\w+::)*{q}::{q}\s*\(\s*\)"));
    match r.find(cpp) {
        Some(m) => brace_body(cpp, m.end()),
        None => "",
    }
}

/// Finds a member's type and initialiser in a struct's declaration. A bitfield's type is the one
/// its group was declared with.
pub(crate) fn member_decl(decl: &str, member: &str) -> (String, String) {
    let name = regex::escape(member);
    let plain = re(&format!(r"(?m)^\s*(?:static\s+)?([\w:<>]+)\s+{name}\s*(?:=\s*([^;]+)|\{{([^}};]*)\}})?\s*;"));
    if let Some(m) = plain.captures(decl) {
        let init = format!("{}{}", m.get(2).map_or("", |x| x.as_str()), m.get(3).map_or("", |x| x.as_str()));
        return (m[1].to_string(), init.trim().to_string());
    }
    // In a bitfield group: "bool\n A : 1,\n B : 1;" or "u32 A : 4;".
    let field = re(&format!(r"\b{name}\s*:\s*\d+\s*[,;]"));
    if let Some(loc) = field.find(decl) {
        let before = &decl[..loc.start()];
        if let Some(m) = re(r"(?s).*\b(bool|u8|u16|u32|u64|s8|s16|s32|s64|int|uint)\b").captures(before) {
            return (m[1].to_string(), String::new());
        }
    }
    (String::new(), String::new())
}

/// Finds `member = value;` in a constructor.
fn assigned(ctor: &str, member: &str) -> Option<String> {
    let r = re(&format!(r"(?m)^\s*{}\s*=\s*([^;]+);", regex::escape(member)));
    r.captures(ctor).map(|m| m[1].trim().to_string())
}

/// Reads a names array: `const char* X::AspectRatioNames[...] = {"Stretch", ..., nullptr};`
fn names_of(cpp: &str, array: &str) -> Vec<String> {
    let r = re(&format!(r"(?s){}\s*\[[^\]]*\]\s*=\s*\{{(.*?)\}}\s*;", regex::escape(array)));
    let Some(m) = r.captures(cpp) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for item in split_top(&m[1], b',') {
        let item = item.trim();
        if item == "nullptr" || item == "NULL" || item.is_empty() {
            continue;
        }
        match c_string(item) {
            Some(s) => names.push(s),
            None => return Vec::new(),
        }
    }
    names
}
