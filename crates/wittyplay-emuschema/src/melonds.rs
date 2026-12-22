// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! melonDS keeps its settings in `melonDS.toml` under dotted names (`3D.Renderer`,
//! `Instance*.Audio.Volume` for each running instance). `Config.cpp` lists each setting's type in
//! the table that moves an old `melonDS.ini` over (`LegacyFile`), the ones whose default isn't zero
//! in `DefaultInts`, `DefaultBools`, `DefaultStrings` and `DefaultDoubles`, and the allowed values
//! of some in `IntRanges`. WittyPlay runs one instance, `Instance0`, with one window, `Window0`.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number};
use crate::cpp::{Enumerator, c_string, consts_of, parse_enums, preprocess, re, split_top};
use crate::pcsx2::brace_body;
use crate::{Files, Ordered, file};

pub(crate) const FILES: &[&str] = &["src/frontend/qt_sdl/Config.cpp", "src/frontend/qt_sdl/EmuInstance.h", "src/frontend/ScreenLayout.h"];

const TOML: &str = "melonDS.toml";

static LIST: LazyLock<Regex> =
    LazyLock::new(|| re(r"(DefaultList<(int|bool|std::string|double)>\s+\w+|RangeList\s+\w+|LegacyEntry\s+\w+\[\])\s*=\s*\{"));
static LEGACY: LazyLock<Regex> = LazyLock::new(|| re(r#"^\{\s*"[^"]*"\s*,\s*(\d+)\s*,\s*"([^"]+)"\s*,\s*(true|false)\s*\}$"#));
static PAIR: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)^\{\s*"([^"]+)"\s*,\s*(.+)\}$"#));
static RANGE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)^\{\s*"([^"]+)"\s*,\s*\{\s*([^,]+),\s*([^}]+)\}\s*\}$"#));
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| re(r"\b(Instance|Window)\d+\b"));

/// One setting as `Config.cpp` tells it.
#[derive(Default)]
struct Entry {
    typ: String,
    def: String,
    min: String,
    max: String,
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let cpp = preprocess(file(files, "src/frontend/qt_sdl/Config.cpp"));
    let headers = format!(
        "{}\n{}",
        preprocess(file(files, "src/frontend/qt_sdl/EmuInstance.h")),
        preprocess(file(files, "src/frontend/ScreenLayout.h"))
    );
    let mut consts = consts_of(&headers);
    let enums = parse_enums(&headers, &consts);
    // Enumerator values by name, and which enum each belongs to.
    let mut owner: HashMap<String, &Vec<Enumerator>> = HashMap::new();
    for list in enums.values() {
        for e in list {
            consts.insert(e.name.clone(), e.value.to_string());
            owner.insert(e.name.clone(), list);
        }
    }
    let mut table: Ordered<Entry> = Ordered::default();
    // The legacy table names Window0 where the others say Window*: one setting.
    let key_of = |k: &str| NUMBERED.replace_all(k, "${1}*").into_owned();
    for m in LIST.captures_iter(&cpp) {
        let decl = &m[1];
        let end = m.get(0).map_or(0, |x| x.end());
        let body = brace_body(&cpp, end - 1);
        for item in split_top(body, b',') {
            let item = item.trim();
            if decl.starts_with("LegacyEntry") {
                let Some(l) = LEGACY.captures(item) else {
                    continue;
                };
                let typ = match &l[1] {
                    "0" | "3" => "int",
                    "1" => "bool",
                    "2" => "string",
                    _ => continue, // a list (recent ROMs)
                };
                let mut path = l[2].to_string();
                if &l[3] == "true" && !path.starts_with("Instance") {
                    path = format!("Instance*.{path}");
                }
                table.get(&key_of(&path)).typ = typ.to_string();
            } else if decl.starts_with("RangeList") {
                if let Some(r) = RANGE.captures(item) {
                    let e = table.get(&key_of(&r[1]));
                    e.min = r[2].trim().to_string();
                    e.max = r[3].trim().to_string();
                }
            } else if let Some(p) = PAIR.captures(item) {
                let e = table.get(&key_of(&p[1]));
                e.def = p[2].trim().to_string();
                e.typ = match m.get(2).map_or("", |x| x.as_str()) {
                    "int" => "int",
                    "bool" => "bool",
                    "std::string" => "string",
                    "double" => "float",
                    _ => "",
                }
                .to_string();
            }
        }
    }
    let mut out = Vec::new();
    for (k, e) in table.iter() {
        if e.typ.is_empty() {
            continue; // only a range, for a setting declared elsewhere
        }
        if ["Instance*.Keyboard", "Instance*.Joystick", "Keyboard", "Joystick"].iter().any(|p| k.starts_with(p)) {
            continue; // input, which WittyPlay drives itself
        }
        let name = k.replace("Instance*", "Instance0").replace("Window*", "Window0").replace("Camera*", "Camera0");
        let path: Vec<String> = name.split('.').map(str::to_string).collect();
        let group = group_label(&[path[..path.len() - 1].join(".").as_str()]);
        let group = group.strip_prefix("Instance 0, ").unwrap_or(group.as_str());
        let group = group.strip_prefix("Instance 0").unwrap_or(group).to_string();
        let mut o = Opt { file: TOML.to_string(), format: "toml".into(), path, group, ..Default::default() };
        match e.typ.as_str() {
            "bool" => {
                o.typ = "bool";
                let b = !e.def.is_empty() && boolean(&e.def, &consts).0;
                o.default = Some(Dflt::Bool(b));
            }
            "int" | "float" => {
                o.typ = if e.typ == "int" { "int" } else { "float" };
                let mut f = 0.0;
                if !e.def.is_empty() {
                    match number(&e.def, &consts) {
                        Some(v) => f = v,
                        None => continue,
                    }
                }
                o.default = Some(Dflt::Num(f));
                if !e.min.is_empty() {
                    if let (Some(lo), Some(hi)) = (number(&e.min, &consts), number(&e.max, &consts)) {
                        o.min = lo;
                        o.max = hi;
                    }
                    // A range that ends at an enum's _MAX - 1 is that enum: offer its names.
                    if let Some(list) = enum_of(&e.max, &owner)
                        && e.typ == "int"
                    {
                        o.typ = "enum";
                        o.choices = enum_choices(list, false);
                        o.default = Some(Dflt::Str((f as i64).to_string()));
                    }
                }
            }
            _ => {
                o.typ = "string";
                let mut s = String::new();
                if !e.def.is_empty() {
                    match c_string(&e.def) {
                        Some(v) => s = v,
                        None => continue,
                    }
                }
                o.default = Some(Dflt::Str(s));
            }
        }
        out.push(o);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// Finds the enum a range's upper end names (`renderer3D_Max-1`).
fn enum_of<'a>(max: &str, owner: &HashMap<String, &'a Vec<Enumerator>>) -> Option<&'a [Enumerator]> {
    let squashed = max.replace(' ', "");
    let name = squashed.strip_suffix("-1").unwrap_or(squashed.as_str()).trim();
    owner.get(name).map(|l| l.as_slice())
}
