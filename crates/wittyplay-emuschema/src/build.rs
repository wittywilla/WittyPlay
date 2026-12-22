// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What an extractor finds ([`Opt`]) and how it is made into a [`Setting`]: keys, labels, kinds,
//! scopes, and the sensitive ones fixed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use serde_json::Value as Json;
use wittyplay_emulators::settings::{KIND_CHOICE, KIND_NUMBER, KIND_TEXT, KIND_TOGGLE, SCOPE_ADMIN, SCOPE_USER};
use wittyplay_emulators::{Apply, Choice, FileTarget, Setting, sensitive, setting_key, setting_label};

use crate::cpp::{Enumerator, eval_num};

/// A default as an extractor read it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Dflt {
    /// A bool.
    Bool(bool),
    /// A number.
    Num(f64),
    /// Text; an enum's is the value of one of its choices.
    Str(String),
}

impl From<bool> for Dflt {
    fn from(b: bool) -> Self {
        Dflt::Bool(b)
    }
}
impl From<f64> for Dflt {
    fn from(f: f64) -> Self {
        Dflt::Num(f)
    }
}
impl From<String> for Dflt {
    fn from(s: String) -> Self {
        Dflt::Str(s)
    }
}
impl From<&str> for Dflt {
    fn from(s: &str) -> Self {
        Dflt::Str(s.to_string())
    }
}

/// One setting as an extractor found it in an emulator's source, before it's made into a
/// [`Setting`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Opt {
    pub(crate) file: String,
    pub(crate) format: String,
    pub(crate) path: Vec<String>,
    /// `bool`, `int`, `float`, `string` or `enum`.
    pub(crate) typ: &'static str,
    pub(crate) default: Option<Dflt>,
    pub(crate) choices: Vec<Choice>,
    /// Translates the setting's value to the file's spelling (a toggle written "True").
    pub(crate) values: Option<BTreeMap<String, String>>,
    pub(crate) group: String,
    /// How a typed file (TOML, YAML, JSON) holds the value, when the setting's kind doesn't say:
    /// an enum written as a string or as a number.
    pub(crate) file_type: String,
    /// When the last part of `path` doesn't make a good one.
    pub(crate) label: String,
    /// Scope, advanced and fixed, when an extractor knows better than the words in the name.
    pub(crate) scope: String,
    pub(crate) advanced: bool,
    pub(crate) fixed: bool,
    pub(crate) min: f64,
    pub(crate) max: f64,
}

/// A toggle's value in the file's spelling: "True" and "False".
pub(crate) fn true_false() -> Option<BTreeMap<String, String>> {
    Some(BTreeMap::from([("true".to_string(), "True".to_string()), ("false".to_string(), "False".to_string())]))
}

/// Makes a list of words.
fn words(s: &'static str) -> HashSet<&'static str> {
    s.split_whitespace().collect()
}

/// Words in a setting's path or group that make it one a person tunes for themselves, and per
/// game: how it looks, how fast it runs, how it sounds.
static USER_WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    words(
        "graphics gfx video gs renderer render rendering enhancements enhancement hacks hack
	speedhacks speed audio sound spu2 volume framerate fps frameskip frame skip upscale upscaling
	resolution internal texture textures filter filtering shader shaders aspect widescreen wide
	vsync anisotropy anisotropic msaa ssaa antialiasing aa fxaa postprocessing post sharpness
	sharpening scaling scale scaler overclock clock cpu gpu emulation stretch crop bilinear
	smoothing stereoscopy stereo color colour gamma brightness contrast saturation latency
	interlace deinterlace mipmap mipmapping blending blend dithering depth fog lighting bloom
	quality cas tv crt fastforward turbo limiter limit accuracy precise accurate threads
	threaded sync jit recompiler interpreter mmu cache fastmem dsp cycle cycles timing vu ee iop
	fpu clamping rounding round mode hle lle",
    )
});

/// Words that make a setting advanced: for debugging, logging, development or the emulator's own
/// window and lists rather than the game.
static ADVANCED_WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    words(
        "debug debugging debugger log logging logs dump dumping dumps trace
	tracing profiler profiling profile validation verbose dev developer devtools test testing
	experimental fifo breakpoint breakpoints disasm disassembly memview watch symbol symbols
	column columns gamelist list sort window geometry position pos toolbar statusbar theme
	ui interface icon icons tooltip tooltips confirm prompt hotkey hotkeys shortcut tips
	recompiler jitoff off overlay stats statistics wireframe validation layer capture
	screenshot screenshots png recording record movie replay tas savestate",
    )
});

/// Words that mark a toggle that phones out, which is never left on.
static PHONES_OUT: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| words("telemetry analytics update updates autoupdate discord achievements cheevos upload online netplay"));

/// Whether any of `names`, put in words, holds a word of `set`.
fn has_word<S: AsRef<str>>(set: &HashSet<&'static str>, names: &[S]) -> bool {
    names
        .iter()
        .any(|n| setting_label(n.as_ref()).split([' ', ',']).filter(|w| !w.is_empty()).any(|w| set.contains(w.to_lowercase().as_str())))
}

/// A section in words: "EmuCore/GS" is "Emu core, GS".
pub(crate) fn group_label(parts: &[&str]) -> String {
    let mut out = Vec::new();
    for p in parts {
        for q in p.split(['/', '.']).filter(|q| !q.is_empty()) {
            let l = setting_label(q);
            if !l.is_empty() {
                out.push(l);
            }
        }
    }
    out.join(", ")
}

/// A default in words, for a message.
fn shown(d: &Option<Dflt>) -> String {
    match d {
        None => "<nil>".to_string(),
        Some(Dflt::Bool(b)) => b.to_string(),
        Some(Dflt::Num(f)) => f.to_string(),
        Some(Dflt::Str(s)) => s.clone(),
    }
}

/// Gives each option's key its first part (or none).
pub(crate) type KeyPrefix = fn(&Opt) -> String;

/// Makes options into settings: keys, labels, kinds, scopes, and the sensitive ones fixed.
/// `key_prefix` gives each option's key its first part (or none). Options it can't make a
/// setting of (no default it can tell, two at the same place) are given back with why.
pub(crate) fn settings(opts: &[Opt], key_prefix: Option<KeyPrefix>) -> (Vec<Setting>, Vec<String>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut at: HashSet<String> = HashSet::new();
    for o in opts {
        let mut o = o.clone();
        let place = format!("{}:{}", o.file, o.path.join("/"));
        if !at.insert(place.clone()) {
            continue; // the same value declared twice (for two platforms, say): the first stands
        }
        if o.format != "ini" && o.file_type.is_empty() {
            // A typed file: say how it holds the value, so a choice of "64" isn't written as a
            // number where the emulator reads text, or the other way round.
            o.file_type = o.typ.to_string();
            if o.typ == "enum" {
                o.file_type = "int".to_string();
                if o.choices.iter().any(|c| c.value.parse::<i64>().is_err()) {
                    o.file_type = "string".to_string();
                }
            }
        }
        let mut s = Setting {
            label: o.label.clone(),
            group: o.group.clone(),
            apply: Some(Apply {
                file: Some(FileTarget {
                    file: o.file.clone(),
                    format: o.format.clone(),
                    path: o.path.clone(),
                    values: o.values.clone(),
                    type_: o.file_type.clone(),
                }),
                ..Default::default()
            }),
            min: o.min,
            max: o.max,
            ..Default::default()
        };
        match o.typ {
            "bool" => {
                let Some(Dflt::Bool(b)) = o.default else {
                    skipped.push(format!("{place} (no default)"));
                    continue;
                };
                s.kind = KIND_TOGGLE.into();
                s.default = Json::Bool(b);
            }
            "int" | "float" => {
                let f = match o.default {
                    Some(Dflt::Num(f)) if f.is_finite() => f,
                    _ => {
                        skipped.push(format!("{place} (no default)"));
                        continue;
                    }
                };
                if o.typ == "int" {
                    s.step = 1.0;
                }
                s.kind = KIND_NUMBER.into();
                s.default = Json::from(f);
                if (s.min != 0.0 || s.max != 0.0) && (f < s.min || f > s.max) {
                    s.min = 0.0;
                    s.max = 0.0;
                }
            }
            "string" => {
                let Some(Dflt::Str(str)) = &o.default else {
                    skipped.push(format!("{place} (no default)"));
                    continue;
                };
                s.kind = KIND_TEXT.into();
                s.default = Json::String(str.clone());
            }
            "enum" => {
                let str = match &o.default {
                    Some(Dflt::Str(str)) if o.choices.iter().any(|c| c.value == *str) => str.clone(),
                    d => {
                        skipped.push(format!("{place} (default {} isn't one of its choices)", shown(d)));
                        continue;
                    }
                };
                s.kind = KIND_CHOICE.into();
                s.default = Json::String(str);
                s.choices = o.choices.clone();
            }
            other => {
                skipped.push(format!("{place} (type {other})"));
                continue;
            }
        }
        if let Err(e) = s.clean(&s.default) {
            skipped.push(format!("{place} (default: {e})"));
            continue;
        }
        let mut names = o.path.clone();
        names.push(o.group.clone());
        s.fixed = o.fixed || sensitive(&names);
        if s.fixed && s.kind == KIND_TOGGLE && has_word(&PHONES_OUT, &names) {
            // Never on, whatever the emulator's own default: these are the ones that phone out.
            s.default = Json::Bool(false);
        }
        s.scope = if !o.scope.is_empty() {
            o.scope.clone()
        } else if !s.fixed && has_word(&USER_WORDS, &names) && !has_word(&ADVANCED_WORDS, &o.path) {
            SCOPE_USER.to_string()
        } else {
            SCOPE_ADMIN.to_string()
        };
        s.advanced = o.advanced || has_word(&ADVANCED_WORDS, &names);
        if s.label.is_empty() {
            s.label = setting_label(o.path.last().map_or("", String::as_str));
        }
        let prefix = key_prefix.map(|f| f(&o)).unwrap_or_default();
        s.key = setting_key(&prefix, &o.path, &mut taken);
        out.push(s);
    }
    (out, skipped)
}

/// Makes an enum's values into choices: the value as the file holds it (its number, or with
/// `as_name` its name), the name in words.
pub(crate) fn enum_choices(list: &[Enumerator], as_name: bool) -> Vec<Choice> {
    let mut out = Vec::with_capacity(list.len());
    let mut seen: HashSet<String> = HashSet::new();
    // A prefix every name shares ("renderer3D_" in renderer3D_Software) says nothing.
    let mut prefix = "";
    let mut first = true;
    for e in list {
        if is_sentinel(&e.name) {
            continue;
        }
        let p = &e.name[..e.name.rfind('_').map_or(0, |i| i + 1)];
        if first {
            prefix = p;
            first = false;
        } else if p != prefix {
            prefix = "";
            break;
        }
    }
    for e in list {
        if is_sentinel(&e.name) {
            continue;
        }
        let v = if as_name { e.name.clone() } else { e.value.to_string() };
        if !seen.insert(v.clone()) {
            continue;
        }
        let mut name = e.name.strip_prefix(prefix).unwrap_or(e.name.as_str());
        if prefix.is_empty() {
            name = trim_enum_prefix(name);
        }
        // kOpenGL: a constant's "k" isn't part of its name.
        let b = name.as_bytes();
        if b.len() > 1 && b[0] == b'k' && b[1].is_ascii_uppercase() {
            name = &name[1..];
        }
        out.push(Choice { value: v, label: setting_label(name) });
    }
    out
}

/// Says whether an enumerator only counts the others.
pub(crate) fn is_sentinel(name: &str) -> bool {
    let l = name.to_lowercase();
    matches!(l.as_str(), "count" | "max" | "maxcount" | "maxvalue" | "num" | "invalid" | "last")
        || l.ends_with("_count")
        || l.starts_with("num_")
        || l.ends_with("_max")
        || (l.ends_with("count") && name.to_uppercase() == name)
}

/// Drops a prefix every name of an enum shares by convention: `SIDEVICE_` in
/// `SIDEVICE_GC_CONTROLLER`.
fn trim_enum_prefix(name: &str) -> &str {
    match name.find('_') {
        Some(i) if i > 0 && name.to_uppercase() == name && i < name.len() - 1 => &name[i + 1..],
        _ => name,
    }
}

/// Reads a default as a number, through the constants the source defines.
pub(crate) fn number(expr: &str, consts: &HashMap<String, String>) -> Option<f64> {
    let expr = expr.trim();
    let expr = expr.strip_prefix('{').unwrap_or(expr);
    let expr = expr.strip_suffix('}').unwrap_or(expr);
    eval_num(expr, consts)
}

/// Reads a default as a bool. The second is whether it could be read.
pub(crate) fn boolean(expr: &str, consts: &HashMap<String, String>) -> (bool, bool) {
    match expr.trim() {
        "true" => (true, true),
        "false" => (false, true),
        _ => match eval_num(expr, consts) {
            Some(f) => (f != 0.0, true),
            None => (false, false),
        },
    }
}
