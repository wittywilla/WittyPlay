// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Lichii, a yuzu and Eden fork, declares its settings in the struct `Values` of
//! `src/common/settings.h`, each with its default, its name in the file and its category:
//!
//! ```text
//! SwitchableSetting<bool> use_multi_core{linkage, true, "use_multi_core", Category::Core};
//! SwitchableSetting<u16, true> speed_limit{linkage, 100, 0, 9999, "speed_limit", Category::Core, ...};
//! ```
//!
//! A ranged setting gives its bounds between the default and the name; after the category come
//! how a frontend shows it, then whether it's saved at all. The Qt frontend's `qt-config.ini`
//! holds a category's settings in the section `src/frontend_common/config.cpp` reads it under
//! (`BeginGroup(TranslateCategory(Category::Services))` then `ReadCategory(Category::Network)`),
//! the section's name from `TranslateCategory` in `src/common/settings.cpp` with a space written
//! `%20` (`Config::AdjustKey`). An enum is written as its number (`Setting::ToString`) and is
//! declared with the `ENUM` macro of `src/common/settings_enums.h`, numbered from 0.
//!
//! `Config::ReadSettingGeneric` reads `<name>\default` first, and only when that is false reads
//! `<name>`: a missing one counts as true. So each setting comes with a second, fixed one that
//! writes `<name>\default = false`, or the value written would never be read.
//!
//! A new `qt-config.ini` is seeded with a few values of its own (`Config::Initialize`: the scaling
//! filter, the GPU accuracy and so on), which stand in for `settings.h`'s defaults here, since
//! that is what a fresh install runs with. Categories the Qt frontend reads from its own settings
//! (the UI's, the paths, the shortcuts, multiplayer) aren't read here.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_emulators::setting_label;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number};
use crate::cpp::{Enumerator, c_string, parse_enums, preprocess, re, split_top};
use crate::pcsx2::{brace_body, enum_consts, is_int_type, last_name, struct_body};
use crate::{Files, file_of};

pub(crate) const FILES: &[&str] =
    &["src/common/settings.h", "src/common/settings_enums.h", "src/common/settings.cpp", "src/frontend_common/config.cpp"];

const INI: &str = "qt-config.ini";

static DECL: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:Switchable)?Setting\s*<"));
static ENUM_MACRO: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)\bENUM\(\s*(\w+)\s*,(.*?)\)"));
static CASE: LazyLock<Regex> = LazyLock::new(|| re(r#"case\s+Category::(\w+)\s*:|return\s+"([^"]*)"\s*;"#));
static GROUP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"BeginGroup\(\s*Settings::TranslateCategory\(\s*Settings::Category::(\w+)\s*\)\s*\)|ReadCategory\(\s*Settings::Category::(\w+)\s*\)|EndGroup\(\s*\)",
    )
});
static SEED: LazyLock<Regex> = LazyLock::new(|| re(r"seed\(\s*Settings::values\.(\w+)\s*,\s*ToString\((.+)\)\s*\)\s*;"));
static CAST: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:u8|u16|u32|u64|s32|s64|int)\((.*)\)$"));
static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"^\w+$"));
static TRANSLATE: LazyLock<Regex> = LazyLock::new(|| re(r"TranslateCategory\s*\(\s*Category\s+category\s*\)"));
static MEMBER: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(\w+)\s*\{"));

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let h = preprocess(file_of(files, "common/settings.h"));
    let enums_h = preprocess(file_of(files, "common/settings_enums.h"));
    let settings_cpp = preprocess(file_of(files, "common/settings.cpp"));
    let config_cpp = preprocess(file_of(files, "frontend_common/config.cpp"));
    if h.is_empty() || enums_h.is_empty() || settings_cpp.is_empty() || config_cpp.is_empty() {
        return Err("a source file is missing".into());
    }
    let none: HashMap<String, String> = HashMap::new();
    let mut enums = parse_enums(&enums_h, &none);
    for m in ENUM_MACRO.captures_iter(&enums_h) {
        let mut list = Vec::new();
        let mut valid = true;
        for (i, name) in m[2].split(',').enumerate() {
            let name = name.trim();
            if !WORD.is_match(name) {
                valid = false;
                break;
            }
            list.push(Enumerator { name: name.to_string(), value: i as i64 });
        }
        if valid {
            enums.insert(m[1].to_string(), list);
        }
    }

    // The section each category is written in.
    let mut names: HashMap<String, String> = HashMap::new();
    let Some(loc) = TRANSLATE.find(&settings_cpp) else {
        return Err("no TranslateCategory".into());
    };
    let mut pending: Vec<String> = Vec::new();
    for m in CASE.captures_iter(brace_body(&settings_cpp, loc.end())) {
        if let Some(c) = m.get(1) {
            pending.push(c.as_str().to_string());
            continue;
        }
        let text = m.get(2).map_or("", |x| x.as_str());
        for c in pending.drain(..) {
            names.insert(c, text.to_string());
        }
    }
    let mut sections: HashMap<String, String> = HashMap::new();
    let mut group = String::new();
    for m in GROUP.captures_iter(&config_cpp) {
        if let Some(c) = m.get(1) {
            group = names.get(c.as_str()).cloned().unwrap_or_default();
        } else if let Some(c) = m.get(2) {
            if !sections.contains_key(c.as_str()) && !group.is_empty() {
                sections.insert(c.as_str().to_string(), group.replace('/', "\\").replace(' ', "%20"));
            }
        } else {
            group.clear();
        }
    }
    if sections.is_empty() {
        return Err("no categories read in config.cpp".into());
    }
    let mut seeds: HashMap<String, String> = HashMap::new();
    for m in SEED.captures_iter(&config_cpp) {
        seeds.insert(m[1].to_string(), m[2].trim().to_string());
    }

    let body = struct_body(&h, "Values");
    if body.is_empty() {
        return Err("no struct Values".into());
    }
    let mut out = Vec::new();
    for loc in DECL.find_iter(body) {
        // The template's arguments, to the matching >.
        let mut depth = 1;
        let mut end = None;
        for (i, &c) in body.as_bytes().iter().enumerate().skip(loc.end()) {
            match c {
                b'<' => depth += 1,
                b'>' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let targs = split_top(&body[loc.end()..end], b',');
        let typ = targs[0].trim();
        let Some(m) = MEMBER.captures(&body[end + 1..]) else {
            continue;
        };
        let member = &m[1];
        let args: Vec<&str> = split_top(brace_body(body, end + 1), b',').into_iter().map(str::trim).collect();
        let Some(c) = args.iter().position(|a| a.starts_with("Category::")) else {
            continue;
        };
        if c < 2 {
            continue;
        }
        let Some(key) = c_string(args[c - 1]).filter(|k| !k.is_empty()) else {
            continue;
        };
        let category = args[c].strip_prefix("Category::").unwrap_or(args[c]);
        let Some(section) = sections.get(category) else {
            continue; // read by the Qt frontend itself, or not at all
        };
        if args.len() > c + 2 && args[c + 2] == "false" {
            continue; // never saved
        }
        let mut def = args[1].to_string();
        if let Some(s) = seeds.get(member) {
            def = s.clone();
            if let Some(mm) = CAST.captures(&def) {
                def = mm[1].to_string();
            }
        }
        let mut o = Opt {
            file: INI.to_string(),
            format: "ini".into(),
            path: vec![section.clone(), key.clone()],
            group: group_label(&[category]),
            ..Default::default()
        };
        // A ranged one has linkage, default, minimum, maximum, name.
        if c == 5
            && let (Some(lo), Some(hi)) = (number(args[2], &none), number(args[3], &none))
            && hi > lo
        {
            o.min = lo;
            o.max = hi;
        }
        if typ == "bool" {
            let (b, ok) = boolean(&def, &none);
            if !ok {
                continue;
            }
            o.typ = "bool";
            o.default = Some(Dflt::Bool(b));
        } else if is_int_type(typ) || matches!(typ, "u64" | "s64" | "s8" | "s16") {
            let Some(f) = number(&def, &none) else {
                continue; // a value worked out at run time
            };
            o.typ = "int";
            o.default = Some(Dflt::Num(f));
        } else if matches!(typ, "f32" | "float" | "double") {
            let Some(f) = number(&def, &none) else {
                continue;
            };
            o.typ = "float";
            o.default = Some(Dflt::Num(f));
        } else if typ == "std::string" {
            o.typ = "string";
            if matches!(def.as_str(), "std::string()" | "std::string{}" | "{}") {
                o.default = Some(Dflt::Str(String::new()));
            } else if let Some(s) = c_string(&def) {
                o.default = Some(Dflt::Str(s));
            } else {
                continue;
            }
        } else {
            let Some(list) = enums.get(last_name(typ)) else {
                continue; // an array, an optional
            };
            let Some(f) = number(&def, &enum_consts(&none, last_name(typ), list)) else {
                continue;
            };
            o.typ = "enum";
            o.choices = enum_choices(list, false);
            o.default = Some(Dflt::Str((f as i64).to_string()));
            o.min = 0.0;
            o.max = 0.0;
        }
        // The debugger listens on a port: the sandbox decides what the emulator may reach.
        if key.contains("gdb") {
            o.fixed = true;
        }
        // The value is read only with "<name>\default" false beside it.
        let companion = Opt {
            file: INI.to_string(),
            format: "ini".into(),
            path: vec![section.clone(), format!("{key}\\default")],
            group: o.group.clone(),
            typ: "bool",
            default: Some(Dflt::Bool(false)),
            fixed: true,
            label: format!("{}: use the default", setting_label(&key)),
            ..Default::default()
        };
        out.push(o);
        out.push(companion);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}
