// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! RPCS3 declares its settings as a tree of `cfg::node` structs in `system_config.h`; each node's
//! name is a map in `config.yml` and each entry a key in it:
//!
//! ```text
//! struct node_core : cfg::node
//! {
//!     node_core(cfg::node* _this) : cfg::node(_this, "Core") {}
//!     cfg::_int<1, 8> ppu_threads{ this, "PPU Threads", 2 };
//!     cfg::_enum<ppu_decoder_type> ppu_decoder{ this, "PPU Decoder", ppu_decoder_type::llvm };
//! ```
//!
//! An enum is written in the file as the text its formatter in `system_config_types.cpp` gives
//! ("Recompiler (LLVM)"). Lists, maps and the log levels aren't single values and aren't read.
//! The "Input/Output" node is the emulated controllers and devices; WittyPlay drives input
//! itself, but the node also holds handlers a person may choose, so it is read and kept for the
//! administrator.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_emulators::Choice;

use crate::build::{Dflt, Opt, boolean, number};
use crate::cpp::{Enumerator, c_string, consts_of, parse_enums, preprocess, re, split_top};
use crate::pcsx2::brace_body;
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &["rpcs3/Emu/system_config.h", "rpcs3/Emu/system_config_types.h", "rpcs3/Emu/system_config_types.cpp"];

const YAML: &str = "config.yml";

static STRUCT: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*struct\s+(\w+)\s*:\s*(?:public\s+)?cfg::node\b"));
static NAME: LazyLock<Regex> = LazyLock::new(|| re(r#"cfg::node\s*\(\s*_this\s*,\s*"([^"]+)"\s*\)"#));
static ALIAS: LazyLock<Regex> = LazyLock::new(|| re(r"struct\s+(\w+)\s*:\s*public\s+cfg::_enum<(\w+)>"));
static ENTRY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"^\s*(cfg::\w+|\w+)\s*(?:<([^>]*)>)?\s+\w+\s*\{\s*this\s*,\s*"([^"]+)"\s*(?:,(.*))?\}\s*;"#));
static CASE: LazyLock<Regex> = LazyLock::new(|| re(r#"case\s+(?:\w+::)*(\w+)\s*:\s*return\s+"([^"]*)""#));

/// One struct of the tree: how deep its braces are and the name of its map.
struct Level {
    depth: i64,
    name: String,
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let h = preprocess(file(files, "rpcs3/Emu/system_config.h"));
    let types_h = preprocess(file(files, "rpcs3/Emu/system_config_types.h"));
    let types_cpp = preprocess(file(files, "rpcs3/Emu/system_config_types.cpp"));
    let consts = consts_of(&types_h);
    let enums = parse_enums(&types_h, &consts);
    let mut aliases: HashMap<String, String> = HashMap::new();
    for m in ALIAS.captures_iter(&h) {
        aliases.insert(m[1].to_string(), m[2].to_string());
    }
    let mut stack: Vec<Level> = Vec::new();
    let mut depth = 0i64;
    let mut out = Vec::new();
    for line in h.split('\n') {
        if STRUCT.is_match(line) {
            stack.push(Level { depth: depth + 1, name: String::new() });
        }
        if let Some(m) = NAME.captures(line)
            && let Some(top) = stack.last_mut()
        {
            top.name = m[1].to_string();
        }
        if let Some(m) = ENTRY.captures(line)
            && !stack.is_empty()
        {
            // The root, cfg_root, is the file itself.
            let mut path: Vec<String> = stack.iter().filter(|l| !l.name.is_empty()).map(|l| l.name.clone()).collect();
            path.push(m[3].to_string());
            let rest = m.get(4).map_or("", |x| x.as_str());
            if let Some(o) = option(&m[1], m.get(2).map_or("", |x| x.as_str()), rest, path, &aliases, &enums, &types_cpp, &consts) {
                out.push(o);
            }
        }
        let before = depth;
        depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
        // A struct's line comes before its brace: only a closing brace ends one.
        while depth < before && stack.last().is_some_and(|l| depth < l.depth) {
            stack.pop();
        }
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn option(
    kind: &str,
    targs: &str,
    rest: &str,
    path: Vec<String>,
    aliases: &HashMap<String, String>,
    enums: &HashMap<String, Vec<Enumerator>>,
    types_cpp: &str,
    consts: &HashMap<String, String>,
) -> Option<Opt> {
    let mut o = Opt { file: YAML.to_string(), format: "yaml".into(), group: path[..path.len() - 1].join(", "), path, ..Default::default() };
    let args = split_top(rest, b',');
    let def = args.first().map_or("", |a| a.trim());
    let (mut kind, mut targs) = (kind, targs);
    if let Some(alias) = aliases.get(kind) {
        kind = "cfg::_enum";
        targs = alias.as_str();
    }
    match kind {
        "cfg::_bool" => {
            o.typ = "bool";
            o.default = Some(Dflt::Bool(false));
            if !def.is_empty() {
                let (b, ok) = boolean(def, consts);
                if !ok {
                    return None;
                }
                o.default = Some(Dflt::Bool(b));
            }
        }
        "cfg::_int" | "cfg::uint" | "cfg::uint64" | "cfg::_float" => {
            o.typ = if kind == "cfg::_float" { "float" } else { "int" };
            let (mut lo, mut hi) = (0.0f64, 0.0f64);
            if !targs.is_empty() {
                let bounds = split_top(targs, b',');
                if bounds.len() == 2 {
                    let (l, h) = (number(bounds[0], consts), number(bounds[1], consts));
                    lo = l.unwrap_or(0.0);
                    hi = h.unwrap_or(0.0);
                    if l.is_some() && h.is_some() && hi - lo < 1e15 {
                        o.min = lo;
                        o.max = hi;
                    }
                }
            }
            // Without a default, RPCS3 starts at 0 held to the range.
            let mut f = hi.min(lo.max(0.0));
            if !def.is_empty() {
                f = number(def, consts)?;
            }
            o.default = Some(Dflt::Num(f));
        }
        "cfg::string" => {
            o.typ = "string";
            o.default = Some(Dflt::Str(String::new()));
            if !def.is_empty() {
                // Made at run time: a random system name.
                o.default = Some(Dflt::Str(c_string(def)?));
            }
        }
        "cfg::_enum" => {
            // An enum of the PS3's own (a licence area) not declared here.
            let list = enums.get(targs)?;
            let names = formats(types_cpp, targs);
            if names.is_empty() {
                return None;
            }
            o.typ = "enum";
            for e in list {
                if let Some(n) = names.get(&e.name) {
                    o.choices.push(Choice { value: n.clone(), label: n.clone() });
                }
            }
            let name = &def[def.rfind(':').map_or(0, |i| i + 1)..];
            o.default = Some(Dflt::Str(names.get(name)?.clone()));
            o.file_type = "string".into();
        }
        _ => return None, // a list, a map, the log levels
    }
    Some(o)
}

/// The text RPCS3 writes for each value of an enum, from its formatter.
fn formats(cpp: &str, typ: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let r = re(&format!(r"fmt_class_string<{}>::format", regex::escape(typ)));
    let Some(loc) = r.find(cpp) else {
        return out;
    };
    let body = brace_body(cpp, loc.end());
    for m in CASE.captures_iter(body) {
        out.entry(m[1].to_string()).or_insert_with(|| m[2].to_string());
    }
    out
}
