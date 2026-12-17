// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Every option of each emulator, generated from the emulator's own source at the version
//! WittyPlay runs (`data/schemas/<id>.json`). The manifest's own settings, written by hand, are
//! laid over these: [`full_schema`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::configfile::{self, Edit, Entry, Value as CfValue};
use crate::settings::{Apply, FileTarget, KIND_NUMBER, KIND_TEXT, KIND_TOGGLE, SCOPE_USER, Setting, check_settings};

macro_rules! schema_files {
    ($($id:literal),* $(,)?) => {
        &[$(($id, include_str!(concat!("../data/schemas/", $id, ".json")))),*]
    };
}

/// The generated schema files, by emulator id.
static SCHEMA_FILES: &[(&str, &str)] =
    schema_files!["cemu", "dolphin", "flycast", "lichii", "melonds", "pcsx2", "ppsspp", "rpcs3", "ryujinx", "xemu"];

/// What a generated schema file holds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SchemaFile {
    /// The emulator's id.
    #[serde(default)]
    pub emulator: String,
    /// The upstream tag the settings were read from.
    #[serde(default)]
    pub version: String,
    /// Where it was read from.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The settings.
    #[serde(default)]
    pub settings: Vec<Setting>,
}

static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<SchemaFile>>>>> = OnceLock::new();

/// Loads one emulator's schema once and keeps it. A schema that doesn't hold up isn't offered at
/// all, rather than in part: the tests keep every one valid, so this is only ever a file edited
/// by hand.
fn schema(id: &str) -> Option<Arc<SchemaFile>> {
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = cache.get(id) {
        return hit.clone();
    }
    let loaded = SCHEMA_FILES.iter().find(|(k, _)| *k == id).and_then(|(_, text)| {
        let f: SchemaFile = serde_json::from_str(text).ok()?;
        if f.emulator.is_empty() || f.emulator != id || check_settings(&f.settings).is_err() {
            return None;
        }
        Some(Arc::new(f))
    });
    cache.insert(id.to_string(), loaded.clone());
    loaded
}

/// The ids that have a generated schema.
pub fn schema_ids() -> Vec<&'static str> {
    SCHEMA_FILES.iter().map(|(k, _)| *k).collect()
}

/// Every setting read from an emulator's own source, or empty when there's no schema for it. The
/// list is the caller's own copy.
pub fn generated_settings(id: &str) -> Vec<Setting> {
    schema(id).map(|f| f.settings.clone()).unwrap_or_default()
}

/// The upstream version an emulator's generated schema was read from.
pub fn generated_version(id: &str) -> String {
    schema(id).map(|f| f.version.clone()).unwrap_or_default()
}

/// Where a setting's value goes in a file, for telling two settings that write the same value
/// apart from two that only share a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Target {
    file: String,
    format: String,
    path: String,
}

fn target_of(s: &Setting) -> Option<Target> {
    let a = s.apply.as_ref()?;
    if let Some(t) = &a.ini {
        return Some(Target { file: t.file.clone(), format: "ini".into(), path: format!("{}\0{}", t.section, t.key) });
    }
    if let Some(t) = &a.file {
        return Some(Target { file: t.file.clone(), format: t.format.clone(), path: t.path.join("\0") });
    }
    None
}

/// Lays the manifest's own settings for an emulator over its generated ones. A curated setting
/// wins over a generated one with the same key, and over one that writes the same value in the
/// same file: the curated one was written with care (friendlier choices, the sandbox's own
/// paths), the generated one only says the option exists.
pub fn full_schema(curated: &[Setting], id: &str) -> Vec<Setting> {
    let mut out = curated.to_vec();
    let mut keys: HashSet<String> = curated.iter().map(|s| s.key.clone()).collect();
    let targets: HashSet<Target> = curated.iter().filter_map(target_of).collect();
    for s in generated_settings(id) {
        if keys.contains(&s.key) {
            continue;
        }
        if target_of(&s).is_some_and(|t| targets.contains(&t)) {
            continue;
        }
        keys.insert(s.key.clone());
        out.push(s);
    }
    out
}

/// Finds the options in a person's real settings file that no setting in `known` describes, so an
/// option a newer emulator added still appears on the page. Each comes back as a setting for the
/// person (scope user), its kind read from the value the file has now (which is also its
/// default), labelled from its key and grouped by its section; one that names a path, an address
/// or anything else that reaches outside the sandbox is fixed, never offered.
///
/// The file the options are written back to is the one of `known`'s that is in this format and
/// shares the most values with `data`; with none, nothing is found.
pub fn discover(format: &str, data: &[u8], known: &[Setting]) -> Vec<Setting> {
    let Ok(entries) = configfile::entries(format, data) else { return Vec::new() };
    let mut have: HashMap<String, HashSet<String>> = HashMap::new(); // file: path
    for s in known {
        if let Some(t) = target_of(s).filter(|t| t.format == format) {
            have.entry(t.file).or_default().insert(t.path);
        }
    }
    let mut files: Vec<&String> = have.keys().collect();
    files.sort();
    let (mut file, mut best) = (None, -1i64);
    for f in files {
        let n = entries.iter().filter(|e| have[f].contains(&e.path.join("\0"))).count() as i64;
        if n > best {
            file = Some(f.clone());
            best = n;
        }
    }
    let Some(file) = file else { return Vec::new() };
    let mut taken: HashSet<String> = known.iter().map(|s| s.key.clone()).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for e in &entries {
        let p = e.path.join("\0");
        if have[&file].contains(&p) || !seen.insert(p) {
            continue;
        }
        if let Some(s) = discovered(format, data, &file, e, &mut taken) {
            out.push(s);
        }
    }
    out
}

/// Makes a setting for one value found in a file, or says it can't be offered: a list or a table
/// written in one value, text too long for a text field, a name too long to write back.
fn discovered(format: &str, data: &[u8], file: &str, e: &Entry, taken: &mut HashSet<String>) -> Option<Setting> {
    let last = e.path.last()?;
    let mut s = Setting {
        label: setting_label(last),
        scope: SCOPE_USER.into(),
        apply: Some(Apply {
            file: Some(FileTarget { file: file.to_string(), format: format.to_string(), path: e.path.clone(), ..Default::default() }),
            ..Default::default()
        }),
        ..Default::default()
    };
    if e.path.len() > 1 {
        let parts: Vec<String> = e.path[..e.path.len() - 1].iter().map(|p| setting_label(p)).collect();
        s.group = parts.join(", ");
    }
    fn target(s: &mut Setting) -> &mut FileTarget {
        s.apply.as_mut().and_then(|a| a.file.as_mut()).expect("set above")
    }
    let written: CfValue;
    match &e.value {
        CfValue::Bool(v) => {
            s.kind = KIND_TOGGLE.into();
            s.default = serde_json::Value::Bool(*v);
            written = CfValue::Bool(*v);
        }
        CfValue::Int(v) => {
            s.kind = KIND_NUMBER.into();
            s.default = serde_json::Value::from(*v as f64);
            s.step = 1.0;
            written = CfValue::Int(*v);
        }
        CfValue::Float(v) => {
            s.kind = KIND_NUMBER.into();
            s.default = serde_json::Value::from(*v);
            written = CfValue::Float(*v);
        }
        CfValue::Str(v) => {
            let mut w = CfValue::Str(v.clone());
            if format == "ini" || format == "xml" {
                // Text formats: a value that reads as on or off or as a number is offered as one,
                // and written back the way the file spells it.
                let lower = v.to_lowercase();
                if lower == "true" || lower == "false" {
                    s.kind = KIND_TOGGLE.into();
                    s.default = serde_json::Value::Bool(v.eq_ignore_ascii_case("true"));
                    let (mut on, mut off) = ("true".to_string(), "false".to_string());
                    if *v != lower {
                        on = match_case("true", v);
                        off = match_case("false", v);
                    }
                    target(&mut s).values = Some([("true".to_string(), on), ("false".to_string(), off)].into());
                    w = CfValue::Str(v.clone());
                }
                if s.kind.is_empty()
                    && let Some(f) = number_text(v)
                {
                    s.kind = KIND_NUMBER.into();
                    s.default = serde_json::Value::from(f);
                    w = CfValue::Str(v.clone());
                }
            }
            if s.kind.is_empty() {
                if v.starts_with(['[', '{']) {
                    return None; // most likely a list or table read as its text
                }
                s.kind = KIND_TEXT.into();
                s.default = serde_json::Value::String(v.clone());
                w = CfValue::Str(v.clone());
            }
            written = w;
        }
        _ => return None,
    }
    if s.kind == KIND_TEXT && s.clean(&s.default).is_err() {
        return None;
    }
    // The value has to go back into the file as it is, or the next start would fail to write it.
    configfile::apply(format, data, &[Edit { path: e.path.clone(), value: written }]).ok()?;
    s.key = setting_key("found", &e.path, taken);
    let mut names = e.path.clone();
    names.push(s.group.clone());
    s.fixed = sensitive(&names);
    if check_settings(std::slice::from_ref(&s)).is_err() {
        return None;
    }
    Some(s)
}

/// A value read as a plain decimal number, as text formats hold one.
fn number_text(v: &str) -> Option<f64> {
    if v.is_empty() || v.trim() != v || v.contains(['x', 'X', 'p', 'P', '_']) {
        return None;
    }
    v.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Spells `word` the way `example` is spelled: "True", "TRUE".
fn match_case(word: &str, example: &str) -> String {
    if example.to_uppercase() == example {
        return word.to_uppercase();
    }
    let mut c = word.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Makes a label from a key as an emulator names it: `wideScreenHack` is "Wide screen hack",
/// `upscale_multiplier` "Upscale multiplier", `EFBAccessEnable` "EFB access enable". Words in
/// capitals stay so.
pub fn setting_label(key: &str) -> String {
    let mut words = split_words(key);
    if words.is_empty() {
        return key.to_string();
    }
    for (i, w) in words.iter_mut().enumerate() {
        if is_acronym(w) {
            continue;
        }
        let mut l = w.to_lowercase();
        if i == 0 {
            let mut c = l.chars();
            if let Some(f) = c.next() {
                l = f.to_uppercase().collect::<String>() + c.as_str();
            }
        }
        *w = l;
    }
    words.join(" ")
}

fn is_acronym(w: &str) -> bool {
    w.chars().count() >= 2 && !w.chars().any(char::is_lowercase)
}

/// Splits a key at underscores, spaces, dots and the turns of camel case, keeping a run of
/// capitals together ("EFBAccess" is "EFB", "Access").
fn split_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur: Vec<char> = Vec::new();
    let flush = |cur: &mut Vec<char>, words: &mut Vec<String>| {
        if !cur.is_empty() {
            words.push(cur.iter().collect());
            cur.clear();
        }
    };
    let rs: Vec<char> = s.chars().collect();
    for (i, &r) in rs.iter().enumerate() {
        if matches!(r, '_' | ' ' | '.' | '-' | '/' | ':') {
            flush(&mut cur, &mut words);
            continue;
        }
        if r.is_ascii_digit() && !cur.is_empty() && cur[cur.len() - 1].is_alphabetic() && cur.len() > 1 {
            // "Rumble1" is "Rumble 1"; "x264" stays.
            flush(&mut cur, &mut words);
        } else if r.is_uppercase() && !cur.is_empty() {
            let prev = cur[cur.len() - 1];
            let next_lower = rs.get(i + 1).is_some_and(|c| c.is_lowercase());
            let all_digits = cur.iter().all(|c| c.is_numeric());
            if prev.is_lowercase() || (prev.is_numeric() && !all_digits) || (prev.is_uppercase() && next_lower) {
                flush(&mut cur, &mut words);
            }
        }
        cur.push(r);
    }
    flush(&mut cur, &mut words);
    words
}

/// Makes a setting's key from where its value sits in its file: a plain name of letters, digits
/// and dots, under 48 characters, not one already taken (which it then takes).
pub fn setting_key(prefix: &str, p: &[String], taken: &mut HashSet<String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !prefix.is_empty() {
        parts.push(prefix.to_string());
    }
    for s in p {
        let joined = split_words(s).join(" ");
        let cleaned: String = joined.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' }).collect();
        let fields: Vec<String> = cleaned
            .split_whitespace()
            .enumerate()
            .map(|(i, f)| {
                if i == 0 {
                    f.to_lowercase()
                } else {
                    let (h, t) = f.split_at(1);
                    h.to_uppercase() + &t.to_lowercase()
                }
            })
            .collect();
        let j = fields.concat();
        if !j.is_empty() {
            parts.push(j);
        }
    }
    let mut key = parts.join(".");
    if key.is_empty() || !key.chars().next().is_some_and(char::is_alphabetic) {
        key = format!("k{key}");
    }
    let (h, t) = key.split_at(1);
    key = h.to_lowercase() + t;
    if key.len() > 48 {
        let sum = Sha256::digest(p.join("\0").as_bytes());
        let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
        key = format!("{}.{}", key[..39].trim_end_matches('.'), &hex[..7]).replace("..", ".");
    }
    let base = key.clone();
    let mut n = 2;
    while taken.contains(&key) {
        let suffix = n.to_string();
        key = if base.len() + suffix.len() > 48 { format!("{}{}", &base[..48 - suffix.len()], suffix) } else { format!("{base}{suffix}") };
        n += 1;
    }
    taken.insert(key.clone());
    key
}

/// Words that mark a setting that must never be offered: a path or a folder (the sandbox decides
/// where files are), an address, a port or anything online (the sandbox decides what the
/// emulator may reach), the updater, telemetry, and hardware passed through from the host.
const SENSITIVE_WORDS: &[&str] = &[
    "path",
    "paths",
    "folder",
    "folders",
    "dir",
    "directory",
    "directories",
    "url",
    "uri",
    "urls",
    "server",
    "servers",
    "host",
    "hostname",
    "ip",
    "ipv4",
    "ipv6",
    "address",
    "port",
    "socket",
    "netplay",
    "network",
    "net",
    "online",
    "internet",
    "update",
    "updates",
    "updater",
    "autoupdate",
    "telemetry",
    "analytics",
    "discord",
    "proxy",
    "dns",
    "mac",
    "upload",
    "http",
    "https",
    "wifi",
    "lan",
    "bba",
    "tap",
    "tapserver",
    "gdb",
    "passthrough",
    "usb",
    "bluetooth",
    "achievements",
    "cheevos",
    "retroachievements",
    "token",
    "password",
    "username",
    "login",
    "account",
    "email",
    "rpc",
    "upnp",
    "relay",
    "infrastructure",
    "adhoc",
    "xlink",
    "ssl",
    "certificate",
    "certificates",
    "nus",
    "wiilink",
    "pcap",
    "file",
    "filename",
    "iso",
    "isos",
    "bios",
    "nand",
    "sd",
    "sdcard",
    "memcard",
    "gci",
    "shop",
    "web",
    "webserver",
    "fetch",
    "download",
    "downloads",
    "twitch",
    "pipe",
    "dhcp",
    "gateway",
    "subnet",
    "ipc",
    "redirections",
    "redirect",
    "upstream",
];

/// Parts of a word that mark one too, for names run together ("GCIFolderAPath").
const SENSITIVE_FRAGMENTS: &[&str] = &[
    "path",
    "folder",
    "directory",
    "url",
    "netplay",
    "telemetry",
    "analytic",
    "discord",
    "passthrough",
    "achievement",
    "cheevos",
    "password",
];

/// Says whether a setting, named by the parts of its path in its file (and its group), is one
/// that must never be offered: see [`SENSITIVE_WORDS`].
pub fn sensitive<S: AsRef<str>>(names: &[S]) -> bool {
    for n in names {
        let n = n.as_ref();
        let words = split_words(n);
        // A multitap's port is a controller port, not a network one: PCSX2's MultitapPort1 is
        // how players 3 and 4 plug in.
        let multitap = words.iter().any(|w| w.eq_ignore_ascii_case("multitap"));
        for w in &words {
            if multitap && w.eq_ignore_ascii_case("port") {
                continue;
            }
            if SENSITIVE_WORDS.contains(&w.to_lowercase().as_str()) {
                return true;
            }
        }
        let lower = n.to_lowercase();
        if SENSITIVE_FRAGMENTS.iter().any(|f| lower.contains(f)) {
            return true;
        }
    }
    false
}
