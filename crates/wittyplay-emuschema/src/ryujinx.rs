// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ryujinx (Ryubing) keeps its settings in `Config.json`, the class `ConfigurationFileFormat`
//! written by `System.Text.Json` with a snake_case naming policy
//! (`Ryujinx.Common/Utilities/JsonHelper.cs`):
//!
//! ```text
//! public bool EnableFileLog { get; set; }        // "enable_file_log"
//! ```
//!
//! Each property is filled from the running settings in `ConfigurationState.ToFileFormat`
//! (`EnableFileLog = Logger.EnableFileLog`), whose defaults `ConfigurationState.LoadDefault` sets
//! (`Logger.EnableFileLog.Value = true;`). A setting `LoadDefault` doesn't touch starts at its
//! type's zero, which is only certain enough to write for a bool. An enum with
//! `[JsonConverter(typeof(TypedStringEnumConverter<T>))]` is written as its member's name, any
//! other as its number. Lists (input, game folders, the log filter), the hotkeys and the UI's
//! nested objects (columns, window position) aren't single values and aren't read; a property
//! `ToFileFormat` doesn't fill (one kept only for older files) is never written, so it isn't
//! either.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_emulators::Choice;

use crate::build::{Dflt, Opt, boolean, is_sentinel, number};
use crate::cpp::{Enumerator, c_string, parse_enums, re, split_top, strip_comments};
use crate::pcsx2::brace_body;
use crate::{Files, file_of};

pub(crate) const FILES: &[&str] = &[
    "src/Ryujinx/Systems/Configuration/ConfigurationFileFormat.cs",
    "src/Ryujinx/Systems/Configuration/ConfigurationState.cs",
    "src/Ryujinx.Common/Configuration/AntiAliasing.cs",
    "src/Ryujinx.Common/Configuration/AspectRatioExtensions.cs",
    "src/Ryujinx.Common/Configuration/BackendThreading.cs",
    "src/Ryujinx.Common/Configuration/GraphicsBackend.cs",
    "src/Ryujinx.Common/Configuration/GraphicsDebugLevel.cs",
    "src/Ryujinx.Common/Configuration/HideCursorMode.cs",
    "src/Ryujinx.Common/Configuration/MemoryManagerMode.cs",
    "src/Ryujinx.Common/Configuration/Multiplayer/MultiplayerMode.cs",
    "src/Ryujinx.Common/Configuration/ScalingFilter.cs",
    "src/Ryujinx.Common/Configuration/VSyncMode.cs",
    "src/Ryujinx/Systems/Configuration/System/Language.cs",
    "src/Ryujinx/Systems/Configuration/System/Region.cs",
    "src/Ryujinx/Systems/Configuration/AudioBackend.cs",
    "src/Ryujinx.HLE/MemoryConfiguration.cs",
    "src/Ryujinx/Systems/Configuration/UI/UpdaterType.cs",
    "src/Ryujinx/Systems/Configuration/UI/FocusLostType.cs",
];

/// Ryubing's Ryujinx left GitHub for its own Forgejo.
pub(crate) const RAW: &str = "https://git.ryujinx.app/ryubing/ryujinx/raw/tag/1.3.3/";
pub(crate) const HOME: &str = "https://git.ryujinx.app/ryubing/ryujinx/src/tag/1.3.3";

const JSON: &str = "Config.json";

static PROP: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*public\s+([\w<>\[\],. ]+?)\s+(\w+)\s*\{\s*get;\s*set;\s*\}"));
static TO_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"ConfigurationFileFormat\s+\w+\s*=\s*new\s*\(\s*\)"));
static LOAD_DEFAULT: LazyLock<Regex> = LazyLock::new(|| re(r"void\s+LoadDefault\s*\(\s*\)"));
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*([\w.]+)\.Value\s*=\s*([^;\n]+);\s*$"));
static CONVERTER: LazyLock<Regex> = LazyLock::new(|| re(r"TypedStringEnumConverter<(\w+)>"));
static MODEL: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.]+$"));

/// The sections of `ConfigurationState`, which group the settings.
fn group_of(section: &str) -> Option<&'static str> {
    Some(match section {
        "Graphics" => "Graphics",
        "Logger" => "Logging",
        "System" => "System",
        "Hid" => "Input",
        "UI" => "Interface",
        "Multiplayer" => "Multiplayer",
        "Debug" => "Debug",
        "Hacks" => "Hacks",
        _ => return None,
    })
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let format = strip_comments(file_of(files, "Configuration/ConfigurationFileFormat.cs"));
    let state = strip_comments(file_of(files, "Configuration/ConfigurationState.cs"));
    if format.is_empty() || state.is_empty() {
        return Err("no ConfigurationFileFormat.cs or ConfigurationState.cs".into());
    }
    let mut enum_src = String::new();
    for (p, s) in files {
        if !p.ends_with("ConfigurationFileFormat.cs") && !p.ends_with("ConfigurationState.cs") {
            enum_src.push_str(&strip_comments(s));
            enum_src.push('\n');
        }
    }
    let enums = parse_enums(&enum_src, &HashMap::new());
    let named: HashSet<String> = CONVERTER.captures_iter(&enum_src).map(|m| m[1].to_string()).collect();

    // Which running setting each property is written from.
    let Some(loc) = TO_FILE.find(&state) else {
        return Err("no ToFileFormat".into());
    };
    let mut from: HashMap<String, String> = HashMap::new();
    for item in split_top(brace_body(&state, loc.end()), b',') {
        let Some((name, expr)) = item.split_once('=') else {
            continue;
        };
        let expr = expr.trim();
        if !MODEL.is_match(expr) {
            continue; // a nested object of the UI's, or a value worked out from a list
        }
        from.insert(name.trim().to_string(), expr.to_string());
    }
    // Their defaults.
    let Some(loc) = LOAD_DEFAULT.find(&state) else {
        return Err("no LoadDefault".into());
    };
    let mut defaults: HashMap<String, String> = HashMap::new();
    for m in ASSIGN.captures_iter(brace_body(&state, loc.end())) {
        defaults.insert(m[1].to_string(), m[2].trim().to_string());
    }

    let none = HashMap::new();
    let mut out = Vec::new();
    for m in PROP.captures_iter(&format) {
        let (typ, prop) = (m[1].trim(), &m[2]);
        let Some(model) = from.get(prop) else {
            continue; // not written: kept only so older files still read
        };
        let key = snake(prop);
        let group = model.split_once('.').and_then(|(section, _)| group_of(section)).unwrap_or("General");
        let mut o =
            Opt { file: JSON.to_string(), format: "json".into(), path: vec![key.clone()], group: group.to_string(), ..Default::default() };
        let def = defaults.get(model.as_str());
        match typ {
            "bool" => {
                o.typ = "bool";
                o.default = Some(Dflt::Bool(false));
                if let Some(def) = def {
                    let (b, ok) = boolean(def, &none);
                    if !ok || (def != "true" && def != "false") {
                        continue; // worked out at run time (by the host's OS)
                    }
                    o.default = Some(Dflt::Bool(b));
                }
            }
            "int" | "long" | "uint" | "ulong" | "ushort" | "short" | "byte" | "float" | "double" => {
                o.typ = if typ == "float" || typ == "double" { "float" } else { "int" };
                let Some(def) = def else {
                    continue; // its zero isn't known to be a default anyone chose
                };
                let Some(f) = number(def, &none) else {
                    continue;
                };
                o.default = Some(Dflt::Num(f));
            }
            "string" => {
                let Some(def) = def else {
                    continue;
                };
                o.typ = "string";
                if def == "string.Empty" {
                    o.default = Some(Dflt::Str(String::new()));
                } else if let Some(s) = c_string(def) {
                    o.default = Some(Dflt::Str(s));
                } else {
                    continue;
                }
            }
            _ => {
                let (Some(list), Some(def)) = (enums.get(typ), def) else {
                    continue; // a list, an object, an array
                };
                let name = &def[def.rfind('.').map_or(0, |i| i + 1)..];
                if !def.starts_with(&format!("{typ}.")) {
                    continue; // made at run time (the graphics backend, by what the host has)
                }
                let by_name = named.contains(typ);
                o.typ = "enum";
                o.choices = choices(list, by_name);
                o.default = Some(Dflt::Str(String::new()));
                for e in list {
                    if e.name == name {
                        o.default = Some(Dflt::Str(if by_name { name.to_string() } else { e.value.to_string() }));
                    }
                }
            }
        }
        // The local wireless and online play, and the debugger: the sandbox decides what the
        // emulator may reach.
        let l = key.to_lowercase();
        if l.contains("multiplayer") || l.contains("ldn") || l.contains("gdb") {
            o.fixed = true;
        }
        out.push(o);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// Names a property the way Ryujinx's `SnakeCaseNamingPolicy` does: an underscore before a
/// capital that follows a lower-case letter or a digit, then all lower case (`EnableMacroHLE` is
/// `enable_macro_hle`, `VSyncMode` `vsync_mode`).
pub(crate) fn snake(name: &str) -> String {
    let rs: Vec<char> = name.chars().collect();
    let mut b = String::new();
    for (i, &r) in rs.iter().enumerate() {
        if r.is_uppercase() {
            if i != 0 && !rs[i - 1].is_uppercase() {
                b.push('_');
            }
            b.extend(r.to_lowercase());
        } else {
            b.push(r);
        }
    }
    b
}

/// Makes an enum's members into choices: written as the name or the number, and labelled from the
/// name less the part every member shares (`MemoryConfiguration` of `MemoryConfiguration4GiB`).
fn choices(list: &[Enumerator], as_name: bool) -> Vec<Choice> {
    let names: Vec<&str> = list.iter().filter(|e| !is_sentinel(&e.name)).map(|e| e.name.as_str()).collect();
    let mut prefix = String::new();
    if names.len() > 1 {
        prefix = names[0].to_string();
        for n in &names[1..] {
            while !n.starts_with(prefix.as_str()) {
                prefix.pop();
            }
        }
        // Only whole words: back off to the last capital.
        let first = names[0].as_bytes();
        let cut =
            |p: &str| p.len() >= first.len() || (!(first[p.len()] as char).is_uppercase() && !(first[p.len()] as char).is_ascii_digit());
        while !prefix.is_empty() && cut(&prefix) {
            prefix.pop();
        }
    }
    let mut out = Vec::new();
    for e in list {
        if is_sentinel(&e.name) {
            continue;
        }
        let v = if as_name { e.name.clone() } else { e.value.to_string() };
        let mut label = e.name.strip_prefix(prefix.as_str()).unwrap_or(e.name.as_str());
        if label.is_empty() {
            label = e.name.as_str();
        }
        out.push(Choice { value: v, label: label_of(label) });
    }
    out
}

/// Puts a member's name in words, keeping numbers and capitals with the word they belong to:
/// `Fixed16x9` is "Fixed 16x9", `SDL2` stays, `HostMappedUnsafe` "Host mapped unsafe", `4GiB`
/// stays.
fn label_of(name: &str) -> String {
    let rs: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut start = 0;
    for i in 1..rs.len() {
        let (prev, cur) = (rs[i - 1], rs[i]);
        let next_lower = rs.get(i + 1).is_some_and(|c| c.is_lowercase());
        if (prev.is_lowercase() && cur.is_ascii_digit() && i > 1 && rs[i - 2].is_alphabetic())
            || (prev.is_lowercase() && cur.is_uppercase() && next_lower)
            || (prev.is_uppercase() && cur.is_uppercase() && next_lower && i - 1 > start)
        {
            words.push(rs[start..i].iter().collect());
            start = i;
        }
    }
    words.push(rs[start..].iter().collect());
    for w in words.iter_mut().skip(1) {
        let cs: Vec<char> = w.chars().collect();
        if cs.len() > 1 && cs[0].is_uppercase() {
            let tail: String = cs[1..].iter().collect();
            if tail.to_lowercase() == tail {
                *w = w.to_lowercase();
            }
        }
    }
    words.join(" ")
}
