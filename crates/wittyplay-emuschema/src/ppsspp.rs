// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! PPSSPP lists its settings in tables of `ConfigSetting`, one table per section of `ppsspp.ini`:
//!
//! ```text
//! static const ConfigSetting graphicsSettings[] = {
//!     ConfigSetting("FrameSkip", SETTING(g_Config, iFrameSkip), 0, CfgFlag::PER_GAME),
//! ```
//!
//! and `g_sectionMeta` says which table is which section. A member's first letter says its type
//! (b, i, f, s, u). The touch-screen and gesture tables are input and aren't read; nor are
//! settings marked `DONT_SAVE`, which never reach the file.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::build::{Dflt, Opt, boolean, group_label, number, true_false};
use crate::cpp::{c_string, consts_of, parse_consts, parse_enums, preprocess, re, split_top};
use crate::pcsx2::{brace_body, member_decl, struct_body};
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &["Core/Config.cpp", "Core/Config.h", "Core/ConfigValues.h", "Core/HLE/sceUtility.h"];

const INI: &str = "PSP/SYSTEM/ppsspp.ini";

static TABLE: LazyLock<Regex> = LazyLock::new(|| re(r"static\s+const\s+ConfigSetting\s+(\w+)\s*\[\]\s*=\s*\{"));
static META: LazyLock<Regex> =
    LazyLock::new(|| re(r#"\{\s*&g_Config(?:\.(\w+)(?:\[\d+\])?)?\s*,\s*(\w+)\s*,\s*ARRAY_SIZE\(\w+\)\s*,\s*"([^"]+)""#));
static SETTING: LazyLock<Regex> = LazyLock::new(|| re(r"\bConfigSetting\s*\("));
static FUNC: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)static\s+(?:int|bool|float|std::string|uint32_t|u32)\s+(\w+)\s*\(\s*\)\s*\{"));
static RETURN: LazyLock<Regex> = LazyLock::new(|| re(r"return\s+([^;]+);"));

/// Defaults PPSSPP works out when it runs, as it does on the machines WittyPlay gives it: more
/// than one core (`DefaultSasThread`), and no VR headset (`IsVREnabled`).
const RUNTIME: &[(&str, &str)] = &[("DefaultSasThread", "true"), ("IsVREnabled()", "false")];

fn runtime(name: &str) -> Option<&'static str> {
    RUNTIME.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// Tables of input, which WittyPlay drives itself.
fn skipped_table(name: &str) -> bool {
    matches!(name, "touchControlSettings" | "gestureControlSettings")
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let cpp = preprocess(file(files, "Core/Config.cpp"));
    let h = preprocess(file(files, "Core/Config.h"));
    let values = preprocess(file(files, "Core/ConfigValues.h"));
    let mut consts = consts_of(&values);
    parse_consts(&preprocess(file(files, "Core/HLE/sceUtility.h")), &mut consts);
    for (k, v) in RUNTIME {
        consts.insert(k.to_string(), v.to_string());
    }
    parse_consts(&h, &mut consts);
    for (name, list) in parse_enums(&format!("{values}\n{h}"), &consts) {
        for e in list {
            let v = e.value.to_string();
            consts.insert(format!("{name}::{}", e.name), v.clone());
            consts.insert(e.name, v);
        }
    }
    // The functions some defaults come from, as a Linux build compiles them: their first return.
    let mut funcs: HashMap<String, String> = HashMap::new();
    for m in FUNC.captures_iter(&cpp) {
        let end = m.get(0).map_or(0, |x| x.end());
        let body = brace_body(&cpp, end - 1);
        if let Some(r) = RETURN.captures(body)
            && !body.contains('?')
        {
            funcs.insert(m[1].to_string(), r[1].trim().to_string());
        }
    }
    let mut tables: HashMap<String, &str> = HashMap::new();
    for m in TABLE.captures_iter(&cpp) {
        let end = m.get(0).map_or(0, |x| x.end());
        tables.insert(m[1].to_string(), brace_body(&cpp, end - 1));
    }
    let mut out = Vec::new();
    for m in META.captures_iter(&cpp) {
        let block = m.get(1).map_or("", |x| x.as_str());
        let (table, section) = (&m[2], &m[3]);
        if skipped_table(table) {
            continue;
        }
        let Some(body) = tables.get(table) else {
            return Err(format!("no table {table}"));
        };
        let decl = if block.is_empty() { "" } else { struct_body(&h, &block_type(&h, block)) };
        out.extend(options(body, section, decl, &consts, &funcs));
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// The struct type of a `g_Config` member such as `displayLayoutLandscape`.
fn block_type(h: &str, member: &str) -> String {
    let r = re(&format!(r"(\w+)\s+{}\b", regex::escape(member)));
    r.captures(h).map_or_else(String::new, |m| m[1].to_string())
}

fn options(body: &str, section: &str, decl: &str, consts: &HashMap<String, String>, funcs: &HashMap<String, String>) -> Vec<Opt> {
    let mut out = Vec::new();
    for loc in SETTING.find_iter(body) {
        let args: Vec<&str> = split_top(paren_body(body, loc.end() - 1), b',').into_iter().map(str::trim).collect();
        if args.len() < 3 {
            continue;
        }
        let Some(key) = c_string(args[0]) else {
            continue; // several keys for one value (a touch button's place), or an array
        };
        if !args[1].starts_with("SETTING(") {
            continue;
        }
        let flags = args[args.len() - 1];
        if flags.contains("DONT_SAVE") || args.len() > 4 {
            continue; // never saved, or saved through a translator of its own
        }
        let tail = &args[1][args[1].rfind(',').map_or(0, |i| i + 1)..];
        let member = tail.strip_suffix(')').unwrap_or(tail).trim();
        let mut def = String::new();
        if args.len() == 4 {
            def = args[2].to_string();
        } else if !decl.is_empty() {
            def = member_decl(decl, member).1;
        }
        if let Some(name) = def.strip_prefix('&') {
            let from_fn = funcs.get(name).cloned().unwrap_or_default();
            def = runtime(name).map_or(from_fn, str::to_string);
        }
        if let Some(v) = runtime(&def) {
            def = v.to_string();
        }
        let mut o = Opt {
            file: INI.to_string(),
            format: "ini".into(),
            path: vec![section.to_string(), key],
            group: group_label(&[section]),
            ..Default::default()
        };
        match member.bytes().next() {
            Some(b'b') => {
                o.typ = "bool";
                if let (b, true) = boolean(&def, consts) {
                    o.default = Some(b.into());
                }
                // PPSSPP writes "True" and "False".
                o.values = true_false();
            }
            Some(b'i' | b'u') => {
                o.typ = "int";
                o.default = number(&def, consts).map(Dflt::Num);
            }
            Some(b'f') => {
                o.typ = "float";
                o.default = number(&def, consts).map(Dflt::Num);
            }
            Some(b's') => {
                o.typ = "string";
                o.default = c_string(&def).map(Dflt::Str);
            }
            _ => continue, // a list (v), kept in its own way
        }
        out.push(o);
    }
    out
}

/// The text inside the parenthesis that opens at `from`.
fn paren_body(s: &str, from: usize) -> &str {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = from;
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return &s[from + 1..i];
                }
            }
            _ => {}
        }
        i += 1;
    }
    ""
}
