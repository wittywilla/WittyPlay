// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Cemu writes `settings.xml` in `CemuConfig::Save`, element by element, from members of
//! `CemuConfig` declared in `CemuConfig.h`:
//!
//! ```text
//! auto graphic = config.set("Graphic");
//! graphic.set("VSync", vsync);              // ConfigValue<int> vsync{ 0 };
//! ```
//!
//! The element path is the chain of `set()` calls from `<content>`; the type and default come from
//! the member's declaration. Lists (recent files, game paths, the game cache, graphic packs) are
//! written in loops and aren't single settings.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number};
use crate::cpp::{c_string, consts_of, parse_enums, preprocess, re, split_top};
use crate::pcsx2::{brace_body, enum_consts, is_int_type, last_name, struct_body};
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &["src/config/CemuConfig.cpp", "src/config/CemuConfig.h"];

const XML: &str = "settings.xml";

static SAVE: LazyLock<Regex> = LazyLock::new(|| re(r"void\s+CemuConfig::Save\s*\(\s*XMLConfigParser&\s*parser\s*\)"));
static PARENT: LazyLock<Regex> = LazyLock::new(|| re(r#"^\s*auto\s+(\w+)\s*=\s*(\w+)\.set\s*\(\s*"([^"]+)"\s*\)\s*;"#));
static SET: LazyLock<Regex> = LazyLock::new(|| re(r#"^\s*(\w+)\.set\s*(?:<[^>]*>)?\s*\(\s*"([^"]+)"\s*,\s*(.+)\)\s*;"#));
static WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"boost::nowide::narrow\(([^)]*)\)|\.c_str\(\)|\.GetValue\(\)|\(\s*(?:sint32|sint64|uint32|uint64|bool)\s*\)|_pathToUtf8\(([^)]*)\)")
});
static WRAPPED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:ConfigValue|ConfigValueBounds|ConfigValueAtomic)\s*<\s*([\w:]+)\s*>$"));
static ROOT_NODE: LazyLock<Regex> = LazyLock::new(|| re(r#"auto\s+(\w+)\s*=\s*parser\.set\s*\(\s*"([^"]+)"\s*\)"#));

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let cpp = preprocess(file(files, "src/config/CemuConfig.cpp"));
    let h = preprocess(file(files, "src/config/CemuConfig.h"));
    let mut consts = consts_of(&h);
    let enums = parse_enums(&h, &consts);
    for (name, list) in &enums {
        for e in list {
            let v = e.value.to_string();
            consts.insert(e.name.clone(), v.clone());
            consts.insert(format!("{name}::{}", e.name), v);
        }
    }
    let Some(loc) = SAVE.find(&cpp) else {
        return Err("no CemuConfig::Save".into());
    };
    let body = brace_body(&cpp, loc.end());
    let root = struct_body(&h, "CemuConfig");
    if root.is_empty() {
        return Err("no struct CemuConfig".into());
    }
    let mut paths: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(m) = ROOT_NODE.captures(body) {
        paths.insert(m[1].to_string(), vec![m[2].to_string()]);
    }
    let mut out = Vec::new();
    for line in body.split('\n') {
        if let Some(m) = PARENT.captures(line) {
            if let Some(p) = paths.get(&m[2]) {
                let mut path = p.clone();
                path.push(m[3].to_string());
                paths.insert(m[1].to_string(), path);
            }
            continue;
        }
        let Some(m) = SET.captures(line) else {
            continue;
        };
        let Some(parent) = paths.get(&m[1]) else {
            continue;
        };
        if &m[2] == "Entry" || parent.join("/").contains("Entry") {
            continue; // a list's entry, written in a loop
        }
        let unwrapped = WRAPPER.replace_all(&m[3], "${1}${2}");
        let member = unwrapped.trim();
        let (typ, init) = member_of(root, member);
        if typ.is_empty() {
            continue;
        }
        let mut path = parent.clone();
        path.push(m[2].to_string());
        let mut o = Opt {
            file: XML.to_string(),
            format: "xml".into(),
            group: group_label(&[path[1..path.len() - 1].join(".").as_str()]),
            path,
            ..Default::default()
        };
        if o.group.is_empty() {
            o.group = "General".into();
        }
        if typ == "bool" {
            o.typ = "bool";
            o.default = Some(Dflt::Bool(false));
            if !init.is_empty() {
                let (b, ok) = boolean(&init, &consts);
                if !ok {
                    continue;
                }
                o.default = Some(Dflt::Bool(b));
            }
        } else if is_int_type(&typ) || matches!(typ.as_str(), "sint32" | "sint64" | "uint16" | "uint32" | "uint64") {
            o.typ = "int";
            o.default = Some(Dflt::Num(0.0));
            if !init.is_empty() {
                let Some(f) = number(&init, &consts) else {
                    continue; // a default worked out at run time (the system's language)
                };
                o.default = Some(Dflt::Num(f));
            }
        } else if typ == "float" || typ == "double" {
            o.typ = "float";
            o.default = Some(Dflt::Num(0.0));
            if !init.is_empty() {
                let Some(f) = number(&init, &consts) else {
                    continue;
                };
                o.default = Some(Dflt::Num(f));
            }
        } else if typ == "std::string" || typ == "std::wstring" {
            o.typ = "string";
            o.default = Some(Dflt::Str(String::new()));
            if !init.is_empty() {
                let Some(s) = c_string(init.strip_prefix('L').unwrap_or(init.as_str())) else {
                    continue;
                };
                o.default = Some(Dflt::Str(s));
            }
        } else {
            let Some(list) = enums.get(last_name(&typ)) else {
                continue; // an array (a device's id), a map
            };
            // Cemu writes an enum as its number.
            o.typ = "enum";
            o.choices = enum_choices(list, false);
            let Some(f) = number(&init, &enum_consts(&consts, last_name(&typ), list)) else {
                continue;
            };
            o.default = Some(Dflt::Str((f as i64).to_string()));
        }
        out.push(o);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// Finds a member's type and initialiser. `overlay.position` is looked for in the anonymous
/// struct declared as `overlay`; a plain name in `CemuConfig` itself.
fn member_of(root: &str, member: &str) -> (String, String) {
    let mut scope = root;
    let mut member = member;
    if let Some((owner, name)) = member.split_once('.') {
        let r = re(&format!(r"\}}\s*{}\s*(?:\{{\s*\}})?\s*;", regex::escape(owner)));
        let Some(m) = r.find(root) else {
            return (String::new(), String::new());
        };
        // Walk back to the brace that opens that struct.
        let b = root.as_bytes();
        let mut depth = 0i32;
        let mut start = None;
        for i in (0..=m.start()).rev() {
            match b[i] {
                b'}' => depth += 1,
                b'{' => {
                    depth -= 1;
                    if depth == 0 {
                        start = Some(i);
                    }
                }
                _ => {}
            }
            if start.is_some() {
                break;
            }
        }
        let Some(start) = start else {
            return (String::new(), String::new());
        };
        scope = &root[start + 1..m.start()];
        member = name;
    }
    if member.contains(['.', '(', ')', '[', ']', ' ']) {
        return (String::new(), String::new());
    }
    // "sint32 tv_volume = 50, pad_volume = 0;" declares several: find the name, then the type at
    // the start of its statement.
    let r = re(&format!(r"\b{}\s*(?:=\s*([^,;{{]+)|\{{([^}}]*)\}})?\s*[,;]", regex::escape(member)));
    for m in r.captures_iter(scope) {
        let at = m.get(0).map_or(0, |x| x.start());
        let start = scope[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
        let stmt = scope[start..at].trim();
        let fields: Vec<&str> = stmt.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        let mut t = fields[0].to_string();
        if fields.len() > 1 && fields[1].starts_with('<') {
            t = format!("{}{}", fields[0], fields[1]);
        }
        if t.contains('(') || t == "return" {
            continue;
        }
        if let Some(w) = WRAPPED.captures(&t) {
            t = w[1].to_string();
        }
        let mut init = String::new();
        if let Some(g) = m.get(1) {
            init = g.as_str().trim().to_string();
        } else if let Some(g) = m.get(2) {
            // A bounded value's braces hold the default first, then its bounds.
            init = split_top(g.as_str(), b',')[0].trim().to_string();
        }
        return (t, init);
    }
    (String::new(), String::new())
}
