// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Settings for an emulator, as data. A page draws its form from a list of [`Setting`], the module
//! checks what comes back against the same list, and [`Applied::write_files`] says how each value
//! reaches the emulator: a line in one of its own settings files, a variable, or words on its
//! command line.
//!
//! Values are layered: the default in the list, then what an administrator set for everyone, then
//! what one person set for themselves, then what that person set for one game. A setting whose
//! scope is `admin` is the administrator's alone; the other layers can't change it.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::configfile::{self, Value as CfValue};
use crate::error::{Error, Result};
use crate::util::{clean_slash, is_local, write_atomic};

/// A setting only an administrator may set.
pub const SCOPE_ADMIN: &str = "admin";
/// A setting each person may set for themselves.
pub const SCOPE_USER: &str = "user";
/// A write for one game.
pub const SCOPE_GAME: &str = "game";

/// A setting that is on or off.
pub const KIND_TOGGLE: &str = "toggle";
/// A setting that is a number.
pub const KIND_NUMBER: &str = "number";
/// A setting that is one line of text.
pub const KIND_TEXT: &str = "text";
/// A setting that is one of a list of values.
pub const KIND_CHOICE: &str = "choice";
/// A setting that is a set of named values.
pub const KIND_MAP: &str = "map";

/// One value a setting may take, and what a page calls it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// The value.
    #[serde(default)]
    pub value: String,
    /// What a page calls it.
    #[serde(default)]
    pub label: String,
}

impl Choice {
    /// A choice.
    pub fn new(value: &str, label: &str) -> Self {
        Choice { value: value.into(), label: label.into() }
    }
}

fn is_zero(f: &f64) -> bool {
    *f == 0.0
}
fn is_false(b: &bool) -> bool {
    !*b
}

/// Describes one setting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    /// Its key.
    #[serde(default)]
    pub key: String,
    /// One of the `KIND_` words.
    #[serde(default)]
    pub kind: String,
    /// What a page calls it.
    #[serde(default)]
    pub label: String,
    /// A line of help.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Its default value.
    #[serde(default)]
    pub default: Json,
    /// The least a number may be (with `max`; both 0 means no range).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min: f64,
    /// The most a number may be.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max: f64,
    /// The step of a number.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub step: f64,
    /// A choice's values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Who may set it: `admin`, or `user` for each person (and each of their games).
    #[serde(default)]
    pub scope: String,
    /// A map's kind of value.
    #[serde(default, rename = "mapOf", skip_serializing_if = "String::is_empty")]
    pub map_of: String,
    /// The keys a map may have.
    #[serde(default, rename = "mapKeys", skip_serializing_if = "Vec::is_empty")]
    pub map_keys: Vec<Choice>,
    /// It's written as its default every time and never offered: where the sandbox puts the BIOS
    /// folder, say.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fixed: bool,
    /// How the value reaches the emulator. A setting without one is used by WittyPlay itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply: Option<Apply>,
    /// The heading a page lists it under: the emulator's own section, in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// Ones few people need (debugging, odd hardware): a page may tuck them away.
    #[serde(default, skip_serializing_if = "is_false")]
    pub advanced: bool,
}

/// Where a value goes. Exactly one of its parts is set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Apply {
    /// A key in an INI file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ini: Option<IniTarget>,
    /// A value in one of the emulator's settings files in any format [`configfile`] knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileTarget>,
    /// A variable's name. It may not be one the sandbox sets.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub env: String,
    /// Added before the game's path; `{value}` in one is replaced by the value. For a toggle
    /// they're added only when it's on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

/// A key in an INI file under the emulator's settings folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IniTarget {
    /// Relative to the settings folder, with forward slashes.
    #[serde(default)]
    pub file: String,
    /// The section.
    #[serde(default)]
    pub section: String,
    /// The key.
    #[serde(default)]
    pub key: String,
    /// Translates a setting's value to what the file says. Without one the value is written as
    /// it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<BTreeMap<String, String>>,
}

/// A value in a settings file under the emulator's settings folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileTarget {
    /// Relative to the settings folder, with forward slashes.
    #[serde(default)]
    pub file: String,
    /// `ini`, `toml`, `yaml`, `xml` or `json`.
    #[serde(default)]
    pub format: String,
    /// Names the value in the file: see [`configfile::apply`].
    #[serde(default)]
    pub path: Vec<String>,
    /// Translates a setting's value to what the file says, as [`IniTarget::values`] does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<BTreeMap<String, String>>,
    /// How the file holds the value where its format tells types apart (TOML, YAML, JSON):
    /// `bool`, `int`, `float` or `string`. Without one it's worked out from the setting.
    #[serde(default, rename = "type", skip_serializing_if = "String::is_empty")]
    pub type_: String,
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("a fixed pattern")
}

static SETTING_KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z][A-Za-z0-9.]{0,47}$"));
static INI_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_. /:-]{1,64}$"));
static ENV_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Z][A-Z0-9_]{0,63}$"));

/// Whether a key is a plain setting key.
pub fn is_setting_key(s: &str) -> bool {
    SETTING_KEY.is_match(s)
}

/// Whether a character can be shown: not a control, a format character, a private-use
/// character or a space other than the ASCII one.
fn is_print(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    !(c.is_control()
        || c.is_whitespace()
        || matches!(c as u32, 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
            | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)
        || (0xD800..0xE000).contains(&(c as u32)))
}

/// Holds a list of settings valid, as part of the manifest's own check.
pub fn check_settings(list: &[Setting]) -> std::result::Result<(), String> {
    let mut seen = HashSet::new();
    for s in list {
        let bad = |m: String| format!("setting {:?}: {}", s.key, m);
        if !SETTING_KEY.is_match(&s.key) || !seen.insert(s.key.clone()) {
            return Err(bad("the key isn't a plain name, or is listed twice".into()));
        }
        if s.label.is_empty() {
            return Err(bad("needs a label".into()));
        }
        if s.scope != SCOPE_ADMIN && s.scope != SCOPE_USER {
            return Err(bad(format!("scope {:?} is neither admin nor user", s.scope)));
        }
        match s.kind.as_str() {
            KIND_CHOICE => {
                if s.choices.is_empty() {
                    return Err(bad("a choice needs choices".into()));
                }
            }
            KIND_MAP => {
                if ![KIND_TOGGLE, KIND_CHOICE, KIND_TEXT].contains(&s.map_of.as_str()) || s.map_keys.is_empty() {
                    return Err(bad("a map needs mapOf and mapKeys".into()));
                }
                if s.apply.is_some() {
                    return Err(bad("a map can't be written to an emulator's files".into()));
                }
            }
            KIND_TOGGLE | KIND_NUMBER | KIND_TEXT => {}
            other => return Err(bad(format!("kind {other:?} is none this reads"))),
        }
        if let Err(e) = s.clean(&s.default) {
            return Err(bad(format!("its default isn't one of its own values: {e}")));
        }
        if let Some(a) = &s.apply {
            let mut n = 0;
            if let Some(t) = &a.ini {
                n += 1;
                let f = &t.file;
                if f.is_empty() || f.contains('\\') || clean_slash(f) != *f || !is_local(f) {
                    return Err(bad(format!("the file {f:?} isn't inside the settings folder")));
                }
                if !INI_NAME.is_match(&t.section) || !INI_NAME.is_match(&t.key) || t.key.contains(['=', '[', ']']) {
                    return Err(bad("a bad section or key".into()));
                }
                if t.values.iter().flatten().any(|(_, v)| v.contains(['\r', '\n'])) {
                    return Err(bad("a value with a line break".into()));
                }
            }
            if let Some(f) = &a.file {
                n += 1;
                check_file_target(f).map_err(bad)?;
            }
            if !a.env.is_empty() {
                n += 1;
                if !ENV_NAME.is_match(&a.env)
                    || a.env.starts_with("WITTYPLAY_")
                    || a.env.starts_with("LD_")
                    || ["PATH", "HOME", "USER", "DISPLAY", "TMPDIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"]
                        .contains(&a.env.as_str())
                {
                    return Err(bad(format!("the variable {:?} can't be set", a.env)));
                }
            }
            if !a.args.is_empty() {
                n += 1;
            }
            if n != 1 {
                return Err(bad("apply needs exactly one of ini, file, env and args".into()));
            }
        } else if s.fixed {
            return Err(bad("a fixed setting with nowhere to go".into()));
        }
    }
    Ok(())
}

/// Holds a file target to what [`Applied::write_files`] can write: a file inside the settings
/// folder, a format [`configfile`] knows, and a path of short printable names that the format
/// can hold.
fn check_file_target(f: &FileTarget) -> std::result::Result<(), String> {
    if f.file.is_empty() || f.file.contains('\\') || clean_slash(&f.file) != f.file || !is_local(&f.file) || !INI_NAME.is_match(&f.file) {
        return Err(format!("the file {:?} isn't inside the settings folder", f.file));
    }
    if !configfile::known(&f.format) {
        return Err(format!("no format {:?}", f.format));
    }
    if f.path.is_empty() {
        return Err("a file target needs a path".into());
    }
    for p in &f.path {
        if p.is_empty() || p.len() > 128 || !p.chars().all(is_print) {
            return Err(format!("the name {p:?} isn't up to 128 printable characters"));
        }
    }
    if f.values.iter().flatten().any(|(_, v)| v.contains(['\r', '\n', '\0'])) {
        return Err("a value with a line break".into());
    }
    if !["", "bool", "int", "float", "string"].contains(&f.type_.as_str()) {
        return Err(format!("no type {:?}", f.type_));
    }
    // The format's own rules (an INI path is a section and a key, an XML name is a name): an
    // edit of an empty file says whether the path can be written at all.
    configfile::apply(&f.format, b"", &[configfile::Edit { path: f.path.clone(), value: CfValue::Str(String::new()) }])
        .map_err(|e| e.to_string())?;
    Ok(())
}

impl Setting {
    /// Checks one value against its setting and returns it in the form it's kept in: a bool, a
    /// number, a string, or a map of those. The error says what the value should be.
    pub fn clean(&self, v: &Json) -> std::result::Result<Json, String> {
        match self.kind.as_str() {
            KIND_TOGGLE => match v {
                Json::Bool(_) => Ok(v.clone()),
                _ => Err("is on or off".into()),
            },
            KIND_NUMBER => {
                let f = match v {
                    Json::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                    _ => return Err("is a number".into()),
                };
                if !f.is_finite() {
                    return Err("is a number".into());
                }
                if (self.min != 0.0 || self.max != 0.0) && (f < self.min || f > self.max) {
                    return Err(format!("is between {} and {}", configfile::format_g(self.min), configfile::format_g(self.max)));
                }
                Ok(Json::from(f))
            }
            KIND_TEXT => match v {
                Json::String(t) if t.len() <= 256 && !t.contains(['\r', '\n', '\0']) => Ok(v.clone()),
                _ => Err("is one line of up to 256 characters".into()),
            },
            KIND_CHOICE => match v {
                Json::String(t) if self.choices.iter().any(|c| c.value == *t) => Ok(v.clone()),
                _ => Err(format!("is one of {}", choice_list(&self.choices))),
            },
            KIND_MAP => {
                let Json::Object(m) = v else {
                    if v.is_null() {
                        return Ok(Json::Object(Default::default()));
                    }
                    return Err("is a set of named values".into());
                };
                let mut out = serde_json::Map::new();
                let inner = Setting { kind: self.map_of.clone(), choices: self.choices.clone(), ..Default::default() };
                for (k, val) in m {
                    if !self.map_keys.iter().any(|c| c.value == *k) {
                        return Err(format!("has no {k:?}"));
                    }
                    let c = inner.clean(val).map_err(|e| format!("{k} {e}"))?;
                    out.insert(k.clone(), c);
                }
                Ok(Json::Object(out))
            }
            _ => Err("can't be set".into()),
        }
    }
}

fn choice_list(cs: &[Choice]) -> String {
    cs.iter().map(|c| c.value.as_str()).collect::<Vec<_>>().join(", ")
}

/// A list without its fixed settings: what a page shows.
pub fn offered(list: &[Setting]) -> Vec<Setting> {
    list.iter().filter(|s| !s.fixed).cloned().collect()
}

/// Settings' values by key. A null value clears a key when written to a layer.
pub type Values = BTreeMap<String, Json>;

/// Checks a write to one layer. A null value clears a key. Only an administrator's layer may hold
/// a setting whose scope is admin.
pub fn clean_values(list: &[Setting], scope: &str, input: &Values) -> Result<Values> {
    let mut out = Values::new();
    for (k, v) in input {
        let Some(s) = list.iter().find(|s| s.key == *k && !s.fixed) else {
            return Err(Error::msg(format!("there's no setting named {k:?}")));
        };
        if scope != SCOPE_ADMIN && s.scope == SCOPE_ADMIN {
            return Err(Error::Scope { label: s.label.clone() });
        }
        if v.is_null() {
            out.insert(k.clone(), Json::Null);
            continue;
        }
        let c = s.clean(v).map_err(|e| Error::msg(format!("{} {e}", s.label)))?;
        out.insert(k.clone(), c);
    }
    Ok(out)
}

/// Layers values over the defaults: admin, then user, then game. A value that no longer fits its
/// setting (the list changed) is passed over, and a layer below the administrator's never changes
/// an admin-only setting, whatever a file says.
pub fn effective(list: &[Setting], admin: &Values, user: &Values, game: &Values) -> Values {
    let mut out = Values::new();
    for s in list {
        out.insert(s.key.clone(), s.default.clone());
        if s.fixed {
            continue;
        }
        for (i, layer) in [admin, user, game].into_iter().enumerate() {
            if i > 0 && s.scope == SCOPE_ADMIN {
                break;
            }
            let Some(v) = layer.get(&s.key).filter(|v| !v.is_null()) else { continue };
            let Ok(mut c) = s.clean(v) else { continue };
            if s.kind == KIND_MAP {
                let mut merged = serde_json::Map::new();
                if let Some(Json::Object(prev)) = out.get(&s.key) {
                    merged.extend(prev.clone());
                }
                if let Json::Object(m) = c {
                    merged.extend(m);
                }
                c = Json::Object(merged);
            }
            out.insert(s.key.clone(), c);
        }
    }
    out
}

/// A value as an emulator reads it.
fn text(v: &Json) -> String {
    match v {
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => format!("{}", n.as_f64().unwrap_or(0.0)),
        Json::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// What a set of values comes to for one start of an emulator.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    /// `NAME=value` pairs for the environment.
    pub env: Vec<String>,
    /// Words for the command line.
    pub args: Vec<String>,
    /// The INI edits from INI targets, by file.
    pub files: BTreeMap<String, Vec<IniEdit>>,
    /// The edits from file targets, by file, in that file's format. A file may have both INI edits
    /// and edits here when its format is INI.
    pub edits: BTreeMap<String, FileEdits>,
}

/// The edits to one settings file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileEdits {
    /// The file's format.
    pub format: String,
    /// The edits.
    pub edits: Vec<configfile::Edit>,
}

/// Sets one INI key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniEdit {
    /// The section.
    pub section: String,
    /// The key.
    pub key: String,
    /// The value.
    pub value: String,
}

impl IniEdit {
    /// An edit of `key` in `section` to `value`.
    pub fn new(section: &str, key: &str, value: &str) -> Self {
        IniEdit { section: section.into(), key: key.into(), value: value.into() }
    }
}

/// Works out what the effective values mean for a start. It writes nothing.
pub fn plan(list: &[Setting], eff: &Values) -> Applied {
    let mut a = Applied::default();
    for s in list {
        let Some(v) = eff.get(&s.key) else { continue };
        let Some(ap) = &s.apply else { continue };
        let mut val = text(v);
        if let Some(t) = &ap.ini {
            if let Some(m) = &t.values {
                let Some(mapped) = m.get(&val) else { continue };
                val = mapped.clone();
            }
            a.files.entry(t.file.clone()).or_default().push(IniEdit::new(&t.section, &t.key, &val));
        } else if let Some(t) = &ap.file {
            let fe = a.edits.entry(t.file.clone()).or_default();
            if !fe.format.is_empty() && fe.format != t.format {
                continue; // one file has one format; a list that says otherwise is wrong
            }
            let mut typed = match &t.values {
                Some(m) => {
                    let Some(mapped) = m.get(&val) else { continue };
                    literal(mapped)
                }
                None => file_value(s, v),
            };
            if !t.type_.is_empty() {
                typed = as_type(&t.type_, typed);
            }
            fe.format = t.format.clone();
            fe.edits.push(configfile::Edit { path: t.path.clone(), value: typed });
        } else if !ap.env.is_empty() {
            a.env.push(format!("{}={}", ap.env, val));
        } else if !ap.args.is_empty() {
            if matches!(v, Json::Bool(false)) {
                continue;
            }
            for arg in &ap.args {
                a.args.push(arg.replace("{value}", &val));
            }
        }
    }
    // A file entry made empty by a skipped setting isn't a file to write.
    a.edits.retain(|_, fe| !fe.format.is_empty());
    a
}

/// A setting's value as a file holds it: a toggle a bool, a number an int when the setting steps
/// in whole numbers and a float otherwise (TOML, YAML and JSON tell 2 from 2.0, and an emulator
/// reading one may refuse the other), a choice what its value reads as, text a string.
fn file_value(s: &Setting, v: &Json) -> CfValue {
    match v {
        Json::Bool(b) => CfValue::Bool(*b),
        Json::Number(n) => {
            let t = n.as_f64().unwrap_or(0.0);
            if s.step >= 1.0 && s.step == s.step.trunc() && t == t.trunc() && t.abs() < (1u64 << 53) as f64 {
                CfValue::Int(t as i64)
            } else {
                CfValue::Float(t)
            }
        }
        Json::String(t) => {
            if s.kind == KIND_CHOICE {
                literal(t)
            } else {
                CfValue::Str(t.clone())
            }
        }
        other => CfValue::Str(text(other)),
    }
}

/// Makes a value the type a file target says the file holds.
fn as_type(typ: &str, v: CfValue) -> CfValue {
    let t = match &v {
        CfValue::Int(n) => n.to_string(),
        CfValue::Bool(b) => b.to_string(),
        CfValue::Float(f) => format!("{f}"),
        CfValue::Str(s) => s.clone(),
        _ => String::new(),
    };
    match typ {
        "string" => return CfValue::Str(t),
        "bool" => {
            if let Some(b) = parse_bool(&t) {
                return CfValue::Bool(b);
            }
        }
        "int" => {
            if let Ok(f) = t.parse::<f64>()
                && f == f.trunc()
                && f.abs() < (1u64 << 53) as f64
            {
                return CfValue::Int(f as i64);
            }
        }
        "float" => {
            if let Some(f) = t.parse::<f64>().ok().filter(|f| f.is_finite()) {
                return CfValue::Float(f);
            }
        }
        _ => {}
    }
    v
}

/// Reads on or off: `1`, `t`, `true`, `0`, `f`, `false`, in either case.
fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

/// Reads a choice's value, or what a values table maps a value to, as the file should hold it:
/// "true" a bool, "2" a number, anything else a string. In an INI or XML file it's all text again.
fn literal(s: &str) -> CfValue {
    match s {
        "true" => return CfValue::Bool(true),
        "false" => return CfValue::Bool(false),
        _ => {}
    }
    if let Ok(n) = s.parse::<i64>()
        && n.to_string() == s
    {
        return CfValue::Int(n);
    }
    if s.contains('.')
        && !s.contains(['x', 'X', 'p', 'P', '_'])
        && let Some(f) = s.parse::<f64>().ok().filter(|f| f.is_finite())
    {
        return CfValue::Float(f);
    }
    CfValue::Str(s.to_string())
}

/// The largest settings file this will edit. An emulator's own is a few kilobytes.
const MAX_INI: u64 = 4 << 20;

impl Applied {
    /// Makes the edits under `dir`, the emulator's settings folder on this machine, each file in
    /// its own format.
    ///
    /// The emulator can write to that folder too, and an emulator is treated as something that
    /// may have been taken over: it could leave a link there pointing anywhere. So every read and
    /// write goes through a handle on the folder that refuses to follow anything out of it.
    pub fn write_files(&self, dir: &Path) -> Result<()> {
        let mut files: BTreeMap<String, FileEdits> = BTreeMap::new();
        for (name, edits) in &self.files {
            let fe = files.entry(name.clone()).or_default();
            fe.format = "ini".into();
            for e in edits {
                fe.edits.push(configfile::Edit { path: vec![e.section.clone(), e.key.clone()], value: CfValue::Str(e.value.clone()) });
            }
        }
        for (name, fe) in &self.edits {
            if fe.edits.is_empty() {
                continue;
            }
            let have = files.entry(name.clone()).or_default();
            if !have.format.is_empty() && have.format != fe.format {
                return Err(Error::msg(format!("the settings file {name} is written as both {} and {}", have.format, fe.format)));
            }
            have.format = fe.format.clone();
            have.edits.extend(fe.edits.iter().cloned());
        }
        if files.is_empty() {
            return Ok(());
        }
        make_private_dir(dir)?;
        let root = cap_std::fs::Dir::open_ambient_dir(dir, cap_std::ambient_authority())?;
        for (name, fe) in &files {
            if !is_local(name) {
                return Err(Error::msg(format!("the settings file {name:?} isn't inside the settings folder")));
            }
            let local = Path::new(name);
            if let Some(d) = local.parent().filter(|d| !d.as_os_str().is_empty()) {
                root.create_dir_all(d).map_err(|e| Error::msg(format!("the settings folder for {name}: {e}")))?;
            }
            let mut old = Vec::new();
            match root.symlink_metadata(local) {
                Ok(st) => {
                    if !st.is_file() {
                        return Err(Error::msg(format!("the settings file {name} isn't a plain file")));
                    }
                    if st.len() > MAX_INI {
                        return Err(Error::msg(format!("the settings file {name} is too large to edit")));
                    }
                    root.open(local)?.take(MAX_INI + 1).read_to_end(&mut old)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let out = match configfile::apply(&fe.format, &old, &fe.edits) {
                Ok(o) => o,
                Err(first) => {
                    // One value the file holds in a shape this won't rewrite (a list where a
                    // schema expects one value, say) mustn't stop every other setting: try them
                    // one by one and leave out the ones refused. When none can be made, the file
                    // itself is one this can't edit safely (perhaps the emulator, or something
                    // that took it over, wrote it that way): say so rather than write over the
                    // person's own.
                    let mut out = old.clone();
                    let mut applied = 0;
                    for e in &fe.edits {
                        if let Ok(next) = configfile::apply(&fe.format, &out, std::slice::from_ref(e)) {
                            out = next;
                            applied += 1;
                        }
                    }
                    if applied == 0 {
                        return Err(Error::msg(format!("the settings file {name}: {first}")));
                    }
                    out
                }
            };
            let tmp = PathBuf::from(format!("{name}.wittyplay-tmp"));
            let _ = root.remove_file(&tmp);
            let res = (|| -> std::io::Result<()> {
                let mut opts = cap_std::fs::OpenOptions::new();
                opts.write(true).create(true).truncate(true);
                #[cfg(unix)]
                {
                    use cap_std::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                let mut f = root.open_with(&tmp, &opts)?;
                f.write_all(&out)?;
                drop(f);
                root.rename(&tmp, &root, local)
            })();
            if let Err(e) = res {
                let _ = root.remove_file(&tmp);
                return Err(e.into());
            }
        }
        Ok(())
    }
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Sets keys in an INI file's text and leaves everything else as it was: comments, other keys,
/// their order. A section or key that isn't there is added. It's [`configfile`]'s INI editor; an
/// edit that one refuses (a key with `=` in it, a value with a line break) is left out.
pub fn edit_ini(old: &[u8], edits: &[IniEdit]) -> Vec<u8> {
    let conv: Vec<configfile::Edit> = edits
        .iter()
        .map(|e| configfile::Edit { path: vec![e.section.clone(), e.key.clone()], value: CfValue::Str(e.value.clone()) })
        .collect();
    if let Ok(out) = configfile::apply("ini", old, &conv) {
        return out;
    }
    let mut out = old.to_vec();
    for e in &conv {
        if let Ok(next) = configfile::apply("ini", &out, std::slice::from_ref(e)) {
            out = next;
        }
    }
    out
}

// ---------------------------------------------------------------- what's kept

/// Most games one account may keep settings for.
const MAX_GAMES_PER_USER: usize = 2000;
/// The largest store file read.
const MAX_STORE_BYTES: u64 = 16 << 20;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct StoreFile {
    /// By emulator.
    #[serde(default, deserialize_with = "null_default")]
    admin: BTreeMap<String, Values>,
    /// By emulator, then account.
    #[serde(default, deserialize_with = "null_default")]
    users: BTreeMap<String, BTreeMap<String, Values>>,
    /// By emulator, account, then game.
    #[serde(default, deserialize_with = "null_default")]
    games: BTreeMap<String, BTreeMap<String, BTreeMap<String, Values>>>,
}

fn null_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Keeps every layer of every emulator's settings in one file.
#[derive(Debug)]
pub struct Store {
    path: Option<PathBuf>,
    state: Mutex<Option<StoreFile>>,
}

impl Store {
    /// A store kept in `path`, or in memory only when `None`.
    pub fn new(path: Option<PathBuf>) -> Self {
        Store { path, state: Mutex::new(None) }
    }

    fn load(&self) -> StoreFile {
        let Some(p) = &self.path else { return StoreFile::default() };
        let Ok(meta) = std::fs::metadata(p) else { return StoreFile::default() };
        if meta.len() > MAX_STORE_BYTES {
            return StoreFile::default();
        }
        let Ok(b) = std::fs::read(p) else { return StoreFile::default() };
        // Unreadable: start again from the defaults rather than refuse every game.
        serde_json::from_slice(&b).unwrap_or_default()
    }

    fn with<R>(&self, f: impl FnOnce(&mut StoreFile) -> R) -> R {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let d = g.get_or_insert_with(|| self.load());
        f(d)
    }

    /// Returns one emulator's values for an account and, when `game` isn't 0, one game.
    pub fn layers(&self, emulator: &str, user: i64, game: i64) -> (Values, Values, Values) {
        let (u, g) = (user.to_string(), game.to_string());
        self.with(|d| {
            let admin = d.admin.get(emulator).cloned().unwrap_or_default();
            let own = d.users.get(emulator).and_then(|m| m.get(&u)).cloned().unwrap_or_default();
            let for_game = if game != 0 {
                d.games.get(emulator).and_then(|m| m.get(&u)).and_then(|m| m.get(&g)).cloned().unwrap_or_default()
            } else {
                Values::new()
            };
            (admin, own, for_game)
        })
    }

    /// Merges cleaned values into one layer and saves. A null value clears its key.
    pub fn set(&self, emulator: &str, scope: &str, user: i64, game: i64, vals: &Values) -> Result<()> {
        let (u, g) = (user.to_string(), game.to_string());
        let data = self.with(|d| -> Result<StoreFile> {
            let layer: &mut Values = match scope {
                SCOPE_ADMIN => d.admin.entry(emulator.into()).or_default(),
                SCOPE_USER => d.users.entry(emulator.into()).or_default().entry(u.clone()).or_default(),
                SCOPE_GAME => {
                    if game <= 0 {
                        return Err(Error::msg("which game?"));
                    }
                    let per_user = d.games.entry(emulator.into()).or_default().entry(u.clone()).or_default();
                    if !per_user.contains_key(&g) && per_user.len() >= MAX_GAMES_PER_USER {
                        return Err(Error::msg("that's as many games as can have settings of their own; clear one first"));
                    }
                    per_user.entry(g.clone()).or_default()
                }
                other => return Err(Error::msg(format!("scope {other:?} is none of admin, user or game"))),
            };
            for (k, v) in vals {
                if v.is_null() {
                    layer.remove(k);
                } else {
                    layer.insert(k.clone(), v.clone());
                }
            }
            if scope == SCOPE_GAME
                && layer.is_empty()
                && let Some(m) = d.games.get_mut(emulator).and_then(|m| m.get_mut(&u))
            {
                m.remove(&g);
            }
            Ok(d.clone())
        })?;
        self.save(&data)
    }

    /// Drops one account's settings, when the server says the account has gone. Settings outlive
    /// an uninstall, as saves do, so that installing the emulator again finds them.
    pub fn forget_user(&self, user: i64) -> Result<()> {
        let u = user.to_string();
        let data = self.with(|d| {
            for m in d.users.values_mut() {
                m.remove(&u);
            }
            for m in d.games.values_mut() {
                m.remove(&u);
            }
            d.clone()
        });
        self.save(&data)
    }

    fn save(&self, d: &StoreFile) -> Result<()> {
        let Some(p) = &self.path else { return Ok(()) };
        let b = serde_json::to_vec_pretty(d).map_err(|e| Error::msg(e.to_string()))?;
        write_atomic(p, &b, 0o600)
    }
}
