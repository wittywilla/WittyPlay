// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! xemu describes its settings in `config_spec.yml`, from which its own build generates the code
//! that reads `xemu.toml`: each setting is a key whose value is its type (`skip_boot_anim: bool`),
//! or a map with a type, a default and, for an enum, its values. The path to a setting in the
//! spec is its path in `xemu.toml`. The input section is the controllers, which WittyPlay drives
//! itself, and lists (`type: array`) aren't settings one value can hold.

use wittyplay_emulators::configfile::{self, Value};
use wittyplay_emulators::{Choice, setting_label};

use crate::build::{Dflt, Opt, group_label};
use crate::cpp::split_top;
use crate::{Files, Ordered, file};

pub(crate) const FILES: &[&str] = &["config_spec.yml"];

const TOML: &str = "xemu.toml";

fn spec_type(name: &str) -> &'static str {
    match name {
        "bool" => "bool",
        "integer" => "int",
        "number" | "float" => "float",
        "string" => "string",
        "enum" => "enum",
        _ => "",
    }
}

/// One setting in the spec.
#[derive(Default)]
struct Spec {
    path: Vec<String>,
    typ: String,
    def: Option<Value>,
    values: Vec<String>,
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let entries = configfile::entries("yaml", file(files, "config_spec.yml").as_bytes()).map_err(|e| format!("config_spec.yml: {e}"))?;
    let mut specs: Ordered<Spec> = Ordered::default();
    let mut arrays: Vec<Vec<String>> = Vec::new();
    for e in &entries {
        let n = e.path.len();
        let last = e.path[n - 1].as_str();
        let text = match &e.value {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        };
        if last == "type" && n > 1 {
            let v = text.unwrap_or("");
            if v == "array" {
                arrays.push(e.path[..n - 1].to_vec());
                continue;
            }
            get(&mut specs, &e.path[..n - 1]).typ = v.to_string();
        } else if last == "default" && n > 1 {
            get(&mut specs, &e.path[..n - 1]).def = Some(e.value.clone());
        } else if last == "values" && n > 1 {
            get(&mut specs, &e.path[..n - 1]).values = flow_list(text.unwrap_or(""));
        } else if let Some(v) = text
            && !spec_type(v).is_empty()
        {
            get(&mut specs, &e.path).typ = v.to_string();
        }
    }
    let mut out = Vec::new();
    for (_, s) in specs.iter() {
        if s.path[0] == "input" || arrays.iter().any(|a| has_path_prefix(&s.path, a)) {
            continue;
        }
        let typ = spec_type(&s.typ);
        if typ.is_empty() {
            continue;
        }
        let mut o = Opt {
            file: TOML.to_string(),
            format: "toml".into(),
            path: s.path.clone(),
            typ,
            group: group_label(&[s.path[..s.path.len() - 1].join(".").as_str()]),
            ..Default::default()
        };
        match typ {
            "bool" => o.default = Some(Dflt::Bool(matches!(s.def, Some(Value::Bool(true))))),
            "int" | "float" => {
                o.default = Some(Dflt::Num(match &s.def {
                    Some(Value::Int(n)) => *n as f64,
                    Some(Value::Float(f)) => *f,
                    _ => 0.0,
                }));
            }
            "string" => {
                o.default = Some(Dflt::Str(match &s.def {
                    Some(Value::Str(t)) => t.clone(),
                    _ => String::new(),
                }));
            }
            _ => {
                if s.values.is_empty() {
                    continue;
                }
                for v in &s.values {
                    o.choices.push(Choice { value: v.clone(), label: setting_label(v) });
                }
                // xemu keeps an enum in its file as the value's name.
                o.file_type = "string".into();
                let mut default = s.values[0].clone();
                if let Some(d) = &s.def {
                    let shown = match d {
                        Value::Bool(b) => b.to_string(),
                        Value::Int(n) => n.to_string(),
                        Value::Float(f) => f.to_string(),
                        Value::Str(t) => t.clone(),
                        Value::List(_) | Value::Map(_) => String::new(),
                    };
                    if s.values.contains(&shown) {
                        default = shown;
                    }
                }
                o.default = Some(Dflt::Str(default));
            }
        }
        out.push(o);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

/// The spec at a path, made the first time it is asked for.
fn get<'a>(specs: &'a mut Ordered<Spec>, p: &[String]) -> &'a mut Spec {
    let s = specs.get(&p.join("\x00"));
    if s.path.is_empty() {
        s.path = p.to_vec();
    }
    s
}

/// Reads a one-line YAML list: `[a, "b", 'c']`.
fn flow_list(s: &str) -> Vec<String> {
    let s = s.trim();
    if !s.starts_with('[') || !s.ends_with(']') || s.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in split_top(&s[1..s.len() - 1], b',') {
        let mut item = item.trim();
        let b = item.as_bytes();
        if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
            item = &item[1..item.len() - 1];
        }
        if !item.is_empty() {
            out.push(item.to_string());
        }
    }
    out
}

fn has_path_prefix(p: &[String], prefix: &[String]) -> bool {
    p.len() >= prefix.len() && p[..prefix.len()] == *prefix
}
