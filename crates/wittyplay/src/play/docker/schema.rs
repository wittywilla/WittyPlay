// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The settings every standalone emulator has, and what an emulator's settings are for one person (Go's
//! rpc/docker.go commonSettings, rpc/docker_schema.go).

use super::host::{ENCODER_AUTO, encoder_choices};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use wittyplay_emulators::settings::{KIND_CHOICE, KIND_MAP, KIND_NUMBER, KIND_TEXT, SCOPE_ADMIN, SCOPE_USER};
use wittyplay_emulators::{Choice, Emulator, Setting, Values, discover, full_schema};
use wittyplay_inputagent::{BUTTONS, MAX_PLAYERS};

/// The most of a settings file read to find what it holds that the list doesn't name.
const MAX_DISCOVER: u64 = 4 << 20;

fn button_label(n: &str) -> &'static str {
    match n {
        "b" => "B (bottom)",
        "y" => "Y (left)",
        "select" => "Select",
        "start" => "Start",
        "up" => "D-pad up",
        "down" => "D-pad down",
        "left" => "D-pad left",
        "right" => "D-pad right",
        "a" => "A (right)",
        "x" => "X (top)",
        "l" => "L",
        "r" => "R",
        "l2" => "L2",
        "r2" => "R2",
        "l3" => "L3",
        "r3" => "R3",
        "lup" => "Left stick up",
        "ldown" => "Left stick down",
        "lleft" => "Left stick left",
        "lright" => "Left stick right",
        "rup" => "Right stick up",
        "rdown" => "Right stick down",
        "rleft" => "Right stick left",
        "rright" => "Right stick right",
        _ => "",
    }
}

/// The settings every emulator has: how it streams, and the keys.
pub fn common_settings() -> Vec<Setting> {
    let buttons: Vec<Choice> = BUTTONS.iter().map(|n| Choice::new(n, button_label(n))).collect();
    let mut out = vec![
        Setting {
            key: "stream.size".into(),
            kind: KIND_CHOICE.into(),
            label: "Picture size".into(),
            default: json!("1280x720"),
            scope: SCOPE_ADMIN.into(),
            choices: vec![
                Choice::new("854x480", "480p (lightest)"),
                Choice::new("1280x720", "720p"),
                Choice::new("1920x1080", "1080p (needs a fast processor or a graphics card)"),
            ],
            help: "The size of the emulator's screen and of the stream. Larger costs this server more for every player.".into(),
            ..Default::default()
        },
        Setting {
            key: "stream.fps".into(),
            kind: KIND_CHOICE.into(),
            label: "Frames a second".into(),
            default: json!("60"),
            scope: SCOPE_ADMIN.into(),
            choices: vec![Choice::new("30", "30"), Choice::new("60", "60")],
            ..Default::default()
        },
        Setting {
            key: "stream.encoder".into(),
            kind: KIND_CHOICE.into(),
            label: "Encode the picture with".into(),
            default: json!(ENCODER_AUTO),
            scope: SCOPE_ADMIN.into(),
            choices: encoder_choices(),
            help: "The graphics card takes far less of the processor. If its encoder won't start, the processor takes over.".into(),
            ..Default::default()
        },
        Setting {
            key: "stream.kbps".into(),
            kind: KIND_NUMBER.into(),
            label: "Most bitrate (kbit/s)".into(),
            default: json!(6000.0),
            min: 800.0,
            max: 20000.0,
            step: 100.0,
            scope: SCOPE_USER.into(),
            help: "The stream starts here and drops by itself when the connection loses too much, then climbs back.".into(),
            ..Default::default()
        },
    ];
    for p in 1..=MAX_PLAYERS {
        out.push(Setting {
            key: format!("keys.p{p}"),
            kind: KIND_MAP.into(),
            label: format!("Keys for player {p}"),
            default: json!({}),
            map_of: KIND_TEXT.into(),
            map_keys: buttons.clone(),
            scope: SCOPE_ADMIN.into(),
            help: "The key each controller button presses in the emulator (an X key name such as z, Return, KP_1). Leave one empty for WittyPlay's own. WittyPlay writes the same keys into the emulator's own controller settings before each game, for as many players as it takes.".into(),
            ..Default::default()
        });
    }
    out
}

/// An emulator's settings: the common ones, then its own, with what its settings files hold beyond what the list
/// names.
pub fn schema_for(e: &Emulator) -> Vec<Setting> {
    let mut out = common_settings();
    out.extend(full_schema(&e.settings, e.base()));
    out
}

/// A text setting's value.
pub fn text_of(v: &Values, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// A number setting's value.
pub fn number_of(v: &Values, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The stream's size, 1280x720 when the setting isn't a size.
pub fn size_of(v: &Values) -> (i32, i32) {
    let text = text_of(v, "stream.size");
    let (w, h) = text.split_once('x').unwrap_or(("", ""));
    match (w.parse::<i32>(), h.parse::<i32>()) {
        (Ok(w), Ok(h)) if w > 0 && h > 0 => (w, h),
        _ => (1280, 720),
    }
}

/// The players' keys as the input agent reads them (a JSON list, one object per player); empty when nobody changed
/// any, so that WittyPlay's own are used.
pub fn keys_json(v: &Values) -> String {
    let mut some = false;
    let out: Vec<serde_json::Map<String, Value>> = (1..=MAX_PLAYERS)
        .map(|p| {
            let mut m = serde_json::Map::new();
            if let Some(Value::Object(keys)) = v.get(&format!("keys.p{p}")) {
                for (k, val) in keys {
                    if let Some(s) = val.as_str().filter(|s| !s.is_empty()) {
                        m.insert(k.clone(), Value::String(s.to_string()));
                        some = true;
                    }
                }
            }
            m
        })
        .collect();
    if some { serde_json::to_string(&out).unwrap_or_default() } else { String::new() }
}

/// One emulator's settings as one person sees them: the schema, and what their own settings files hold that the
/// list doesn't name yet (an emulator writes the rest itself on its first start).
pub fn person_schema(e: &Emulator, user: i64, data_dir: Option<&Path>, settings_dir: &str) -> Vec<Setting> {
    let mut schema = schema_for(e);
    let Some(data) = data_dir else { return schema };
    if user <= 0 {
        return schema;
    }
    let dir =
        data.join("docker").join("saves").join(user.to_string()).join(&e.id).join(settings_dir.replace('/', std::path::MAIN_SEPARATOR_STR));
    if !dir.is_dir() {
        return schema;
    }
    // Each file is named once, with its format.
    let mut files: Vec<(String, String)> = Vec::new();
    for s in &schema {
        let Some(ap) = &s.apply else { continue };
        let f = match (&ap.file, &ap.ini) {
            (Some(f), _) => (f.file.clone(), f.format.clone()),
            (None, Some(i)) => (i.file.clone(), "ini".to_string()),
            _ => continue,
        };
        if !files.contains(&f) {
            files.push(f);
        }
    }
    for (name, format) in files {
        let rel = Path::new(&name);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            continue;
        }
        let path = dir.join(rel);
        // Not through a link an emulator may have left.
        let Ok(st) = std::fs::symlink_metadata(&path) else { continue };
        if !st.is_file() || st.len() > MAX_DISCOVER {
            continue;
        }
        let mut data = Vec::new();
        if std::fs::File::open(&path).and_then(|f| f.take(MAX_DISCOVER).read_to_end(&mut data)).is_err() {
            continue;
        }
        let found = discover(&format, &data, &schema);
        schema.extend(found);
    }
    schema
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The size and the keys are read from settings the way Go's were.
    #[test]
    fn stream_values() {
        let mut v = Values::new();
        assert_eq!(size_of(&v), (1280, 720));
        v.insert("stream.size".into(), json!("854x480"));
        assert_eq!(size_of(&v), (854, 480));
        v.insert("stream.size".into(), json!("0x9"));
        assert_eq!(size_of(&v), (1280, 720));
        assert_eq!(keys_json(&v), "");
        v.insert("keys.p2".into(), json!({"a": "z", "b": ""}));
        let got: Vec<Value> = serde_json::from_str(&keys_json(&v)).unwrap();
        assert!(got.len() == MAX_PLAYERS && got[1] == json!({"a": "z"}) && got[0] == json!({}), "{got:?}");
    }

    /// Every emulator's schema is its own settings after the common ones.
    #[test]
    fn schemas_start_with_the_common_settings() {
        let s = schema_for(&wittyplay_emulators::find("dolphin").unwrap());
        assert_eq!(s[0].key, "stream.size");
        assert!(s.iter().any(|x| x.key == "keys.p4") && s.len() > common_settings().len());
    }
}
