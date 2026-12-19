// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a core's `.info` file says. These are the small text files libretro publishes beside its
//! cores. An administrator supplied this one, and it says what its author wanted to say, so
//! nothing in it is believed beyond being shown.

use std::collections::HashMap;
use std::io::Read;

use serde::{Deserialize, Serialize};
use wittyplay_ipc::Probe;

use crate::util::is_format_char;

/// What a core's `.info` file says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Info {
    /// Its display name.
    #[serde(rename = "displayName", skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    /// Its core name.
    #[serde(rename = "coreName", skip_serializing_if = "String::is_empty")]
    pub core_name: String,
    /// The system it plays.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    /// Its licence.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub license: String,
    /// Its version.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// The file extensions it plays.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// The BIOS files it names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub firmware: Vec<Firmware>,
    /// Notes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// It says it wants a graphics card.
    #[serde(rename = "hwRender", skip_serializing_if = "std::ops::Not::not")]
    pub hw_render: bool,
}

/// A BIOS file an info file names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Firmware {
    /// Its file name.
    pub file: String,
    /// What it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub desc: String,
    /// Whether the core can't run without it.
    pub required: bool,
    /// It's in this server's BIOS folder.
    pub present: bool,
}

/// More than any published info file.
pub const MAX_INFO_SIZE: usize = 256 << 10;

const MAX_INFO_FIRMWARE: usize = 64;
const MAX_INFO_VALUE: usize = 1000;

/// Drops every byte that is not valid UTF-8, as Go's `strings.ToValidUTF8(s, "")` does.
pub(crate) fn drop_invalid_utf8(mut b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    loop {
        match std::str::from_utf8(b) {
            Ok(s) => {
                out.push_str(s);
                return out;
            }
            Err(e) => {
                let (good, rest) = b.split_at(e.valid_up_to());
                out.push_str(std::str::from_utf8(good).unwrap_or_default());
                let skip = e.error_len().unwrap_or(rest.len());
                b = &rest[skip..];
            }
        }
    }
}

/// Reads `key = "value"` lines. Anything else is skipped: these files have grown many fields over
/// the years, and none of the rest matter here.
pub fn parse_info<R: Read>(r: R) -> Info {
    let mut data = Vec::new();
    let _ = r.take(MAX_INFO_SIZE as u64).read_to_end(&mut data);
    let mut vals: HashMap<String, String> = HashMap::new();
    for raw in data.split(|b| *b == b'\n') {
        let line = drop_invalid_utf8(raw);
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let mut v = v.trim();
        if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
            v = &v[1..v.len() - 1];
        }
        vals.insert(k.trim().to_lowercase(), v.to_string());
    }
    let get = |k: &str| vals.get(k).map(String::as_str).unwrap_or("");
    let mut info = Info {
        display_name: clean_text(get("display_name"), 200),
        core_name: clean_text(get("corename"), 200),
        system: clean_text(get("systemname"), 200),
        license: clean_text(get("license"), 200),
        version: clean_text(get("display_version"), 64),
        notes: clean_text(&get("notes").replace('|', " "), MAX_INFO_VALUE),
        ..Info::default()
    };
    let exts: Vec<String> = get("supported_extensions").split('|').map(String::from).collect();
    info.extensions = clean_extensions(&exts);
    info.hw_render = get("hw_render") == "true" || !get("required_hw_api").trim().is_empty();
    let n: usize = get("firmware_count").parse::<i64>().map(|n| n.max(0) as usize).unwrap_or(0);
    for i in 0..n.min(MAX_INFO_FIRMWARE) {
        let p = format!("firmware{i}_");
        let file = clean_text(get(&format!("{p}path")), 200);
        if file.is_empty() {
            continue;
        }
        info.firmware.push(Firmware {
            file,
            desc: clean_text(get(&format!("{p}desc")), 200),
            required: get(&format!("{p}opt")) != "true",
            present: false,
        });
    }
    info
}

/// Makes text from a core safe to store and show: valid, one line, no control or invisible
/// characters, and a sensible length.
pub fn clean_text(s: &str, limit: usize) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control() && !is_format_char(*c)).collect();
    cleaned.trim().chars().take(limit).collect()
}

/// Keeps what could be a file extension, without its dot.
pub fn clean_extensions(input: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in input {
        let t = e.trim();
        let e = t.strip_prefix('.').unwrap_or(t).to_lowercase();
        if e.is_empty() || e.len() > 16 || out.contains(&e) || out.len() >= 128 {
            continue;
        }
        if e.chars().all(|r| r.is_ascii_lowercase() || r.is_ascii_digit() || matches!(r, '_' | '-' | '+')) {
            out.push(e);
        }
    }
    out
}

/// Cleans what a core reported about itself in its test-load.
pub fn clean_probe(mut p: Probe) -> Probe {
    p.name = clean_text(&p.name, 120);
    p.version = clean_text(&p.version, 64);
    p.extensions = clean_extensions(&p.extensions);
    if !(0..=100_000).contains(&p.options) {
        p.options = 0;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_info_is_untrusted() {
        let long = "x".repeat(5000);
        let text = format!(
            "corename = \"Evil\x07\x1b[2J\u{202e}{long}\"\nfirmware_count = 99999\nfirmware0_path = \"../../etc/passwd\"\nsupported_extensions = \"a|b/c|<x>|ok\"\nnot a line\n#comment\n"
        );
        let info = parse_info(text.as_bytes());
        assert!(
            info.core_name.chars().count() <= 200 && !info.core_name.contains(['\x07', '\x1b', '\u{202e}']),
            "core name = {:?}",
            info.core_name
        );
        assert_eq!(info.firmware.len(), 1, "firmware = {:?}", info.firmware);
        assert_eq!(info.extensions.join(","), "a,ok");
    }

    #[test]
    fn clean_probe_cleans_what_a_core_says_of_itself() {
        let p = clean_probe(Probe {
            name: "A\x07B".into(),
            version: "1".repeat(100),
            extensions: vec![".SFC".into(), "a/b".into()],
            options: -3,
            ..Probe::default()
        });
        assert_eq!(p.name, "AB");
        assert_eq!(p.version.len(), 64);
        assert_eq!(p.extensions, vec!["sfc".to_string()]);
        assert_eq!(p.options, 0);
        assert_eq!(clean_probe(Probe { options: 100_001, ..Probe::default() }).options, 0);
        assert_eq!(clean_probe(Probe { options: 100_000, ..Probe::default() }).options, 100_000);
    }

    #[test]
    fn invalid_bytes_are_dropped_not_replaced() {
        assert_eq!(drop_invalid_utf8(b"a\xffb\xc0\xc1c"), "abc");
    }
}
