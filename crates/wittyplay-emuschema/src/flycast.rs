// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Flycast declares each setting as an `Option` in `core/cfg/option.cpp`, with its key, default
//! and section of `emu.cfg` (an INI file; the section is `config` unless named):
//!
//! ```text
//! Option<bool> Widescreen("rend.WideScreen");
//! Option<int> AudioBufferSize("aica.BufferSize", 2822);
//! Option<bool> NetworkEnable("Enable", false, "network");
//! ```
//!
//! The `[input]` section is the controllers, which WittyPlay drives itself, and isn't read.

use std::sync::LazyLock;

use regex::Regex;
use wittyplay_emulators::setting_label;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number};
use crate::cpp::{c_string, consts_of, parse_enums, preprocess, re};
use crate::pcsx2::{enum_consts, last_name};
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &["core/cfg/option.cpp", "core/cfg/option.h", "core/types.h"];

const CFG: &str = "emu.cfg";

static OPTION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?s)\b(Option<([\w:]+)(?:\s*,\s*(?:true|false))?>|OptionString)\s*(\w*)\s*\(\s*("[^"]*")\s*(?:,\s*((?:[^(),]|\([^()]*\))+?))?\s*(?:,\s*("[^"]*"))?\s*\)"#,
    )
});
static MB: LazyLock<Regex> = LazyLock::new(|| re(r"(\d+)_MB\b"));

/// Where a key with no section of its own is filed on the page, by the part before its dot.
fn group_of(prefix: &str) -> Option<&'static str> {
    Some(match prefix {
        "rend" | "pvr" | "ta" => "Rendering",
        "aica" => "Audio",
        "Dreamcast" => "Dreamcast",
        "Dynarec" => "Dynarec",
        "Debug" => "Debug",
        "Profiler" => "Profiler",
        _ => return None,
    })
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let cpp = preprocess(file(files, "core/cfg/option.cpp"));
    let h = preprocess(file(files, "core/cfg/option.h"));
    let types = preprocess(file(files, "core/types.h"));
    let consts = consts_of(&types);
    let enums = parse_enums(&types, &consts);
    let mut out = Vec::new();
    // The header declares two options as classes of their own (the renderer, the volume).
    for src in [&cpp, &h] {
        for m in OPTION.captures_iter(src) {
            let mut typ = m.get(2).map_or("", |x| x.as_str());
            let key_lit = &m[4];
            let def = m.get(5).map_or("", |x| x.as_str()).trim();
            let section = m.get(6).map_or("", |x| x.as_str());
            if &m[1] == "OptionString" {
                typ = "std::string";
            }
            let key = c_string(key_lit).unwrap_or_default();
            let mut sec = "config".to_string();
            if !section.is_empty() {
                sec = c_string(section).unwrap_or_default();
            }
            if key.is_empty() || sec == "input" {
                continue;
            }
            let mut o = Opt { file: CFG.to_string(), format: "ini".into(), path: vec![sec.clone(), key.clone()], ..Default::default() };
            let (prefix, name, dotted) = match key.split_once('.') {
                Some((p, n)) => (p, n, true),
                None => ("", key.as_str(), false),
            };
            o.label = setting_label(name);
            o.group = if sec != "config" {
                group_label(&[sec.as_str()])
            } else if dotted && let Some(g) = group_of(prefix) {
                g.to_string()
            } else if dotted {
                group_label(&[prefix])
            } else {
                "General".to_string()
            };
            let def = MB.replace_all(def, "(${1}*1048576)");
            match typ {
                "bool" => {
                    o.typ = "bool";
                    o.default = Some(Dflt::Bool(false));
                    if !def.is_empty() {
                        let (b, ok) = boolean(&def, &consts);
                        if !ok {
                            continue;
                        }
                        o.default = Some(Dflt::Bool(b));
                    }
                }
                "int" | "int64_t" | "u32" | "s32" | "float" => {
                    o.typ = if typ == "float" { "float" } else { "int" };
                    o.default = Some(Dflt::Num(0.0));
                    if !def.is_empty() {
                        let Some(f) = number(&def, &consts) else {
                            continue;
                        };
                        o.default = Some(Dflt::Num(f));
                    }
                }
                "std::string" => {
                    o.typ = "string";
                    o.default = Some(Dflt::Str(String::new()));
                    if !def.is_empty() {
                        let Some(s) = c_string(&def) else {
                            continue;
                        };
                        o.default = Some(Dflt::Str(s));
                    }
                }
                _ => {
                    let Some(list) = enums.get(last_name(typ)) else {
                        continue; // a list of paths, a controller type
                    };
                    o.typ = "enum";
                    o.choices = enum_choices(list, false);
                    let Some(f) = number(&def, &enum_consts(&consts, last_name(typ), list)) else {
                        continue;
                    };
                    o.default = Some(Dflt::Str((f as i64).to_string()));
                }
            }
            out.push(o);
        }
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}
