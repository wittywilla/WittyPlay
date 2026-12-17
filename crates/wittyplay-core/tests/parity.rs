// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Parity tests over the whole of the settings, consoles and controls tables. The fixtures in
//! `tests/parity` were written from the parity rows (`PLAY-nnn`) of the feature list; each test
//! walks every row and checks the Rust tables say the same: every key, default, range and value
//! list, every console's file types, folder names, cores and BIOS files, and every pad's buttons.

use serde::Deserialize;
use serde_json::{Value, json};
use wittyplay_core::consoles::*;
use wittyplay_core::controls::*;
use wittyplay_core::settings::*;

#[derive(Deserialize)]
struct SettingRow {
    row: String,
    key: String,
    label: String,
    help: String,
    caution: String,
    default: Value,
    shader: bool,
    motion: bool,
    kind: String,
    #[serde(default, rename = "noRange")]
    no_range: bool,
    #[serde(default)]
    min: f64,
    #[serde(default)]
    max: f64,
    #[serde(default)]
    step: f64,
    #[serde(default)]
    unit: String,
    #[serde(default)]
    choices: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct PresetRow {
    row: String,
    name: String,
    description: String,
    values: std::collections::BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct SettingFile {
    settings: Vec<SettingRow>,
    presets: Vec<PresetRow>,
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn same_value(got: &Value, want: &Value) -> bool {
    match (got.as_f64(), want.as_f64()) {
        (Some(a), Some(b)) => close(a, b),
        _ => got == want,
    }
}

#[test]
fn every_setting_row_matches_the_table() {
    let f: SettingFile = serde_json::from_str(include_str!("parity/settings.json")).unwrap();
    assert_eq!(f.settings.len(), SETTINGS.len(), "a row for every setting, and a setting for every row");
    let mut keys = std::collections::BTreeSet::new();
    for r in &f.settings {
        let id = format!("{} {}", r.row, r.key);
        assert!(keys.insert(r.key.clone()), "{id}: two rows");
        let s = setting_for(&r.key).unwrap_or_else(|| panic!("{id}: no such setting"));
        // The row's title is the label, then the help text, then any caution.
        assert_eq!(s.label, r.label, "{id}: label");
        assert_eq!(s.help, r.help, "{id}: help");
        assert_eq!(s.caution, r.caution, "{id}: caution");
        assert_eq!(s.shader, r.shader, "{id}: needs the drawing path");
        assert_eq!(s.motion, r.motion, "{id}: turned off for less motion");
        assert!(same_value(&s.default, &r.default), "{id}: default {} vs {}", s.default, r.default);
        clean_value(s, &s.default).unwrap_or_else(|e| panic!("{id}: its default is refused: {e}"));
        match r.kind.as_str() {
            "toggle" => {
                assert_eq!(s.kind, KIND_TOGGLE, "{id}");
                assert!(s.default.is_boolean(), "{id}: toggle default is true or false");
                for v in [json!(true), json!(false)] {
                    assert_eq!(clean_value(s, &v).unwrap(), v, "{id}");
                }
                for v in [json!("yes"), json!(1), json!(null)] {
                    assert!(clean_value(s, &v).is_err(), "{id}: {v} is not on or off");
                }
            }
            "slider" => {
                assert_eq!(s.kind, KIND_SLIDER, "{id}");
                if r.no_range {
                    // The row gives no range; the table limits it to the slots a game has.
                    assert!(close(s.min, 1.0) && close(s.max, f64::from(MAX_STATE_SLOT)) && close(s.step, 1.0), "{id}");
                    continue;
                }
                assert!(
                    close(s.min, r.min) && close(s.max, r.max) && close(s.step, r.step) && s.unit.trim() == r.unit,
                    "{id}: range {}..{} step {} {:?}",
                    s.min,
                    s.max,
                    s.step,
                    s.unit
                );
                assert!(s.default.is_number(), "{id}: slider default is a number");
                if r.max > r.min {
                    for v in [r.min, r.max] {
                        assert!(clean_value(s, &json!(v)).is_ok(), "{id}: the end of its range, {v}, is refused");
                    }
                    for v in [r.min - r.step.max(1.0), r.max + r.step.max(1.0)] {
                        assert!(clean_value(s, &json!(v)).is_err(), "{id}: {v} is outside its range");
                    }
                }
                assert!(clean_value(s, &json!("x")).is_err(), "{id}: text isn't a number");
            }
            "choice" => {
                assert_eq!(s.kind, KIND_CHOICE, "{id}");
                let got: Vec<(String, String)> = s.choices.iter().map(|c| (c.value.clone(), c.label.clone())).collect();
                assert_eq!(got, r.choices, "{id}: values");
                for (v, _) in &r.choices {
                    assert_eq!(clean_value(s, &json!(v)).unwrap(), json!(v), "{id}: {v}");
                }
                assert!(clean_value(s, &json!("no-such-value")).is_err(), "{id}: an unlisted value is refused");
                assert!(
                    s.default.as_str().is_some_and(|d| r.choices.iter().any(|(v, _)| v == d)),
                    "{id}: its default is one of its values"
                );
            }
            "color" => {
                assert_eq!(s.kind, KIND_COLOR, "{id}");
                assert!(clean_value(s, &json!("#102030")).is_ok(), "{id}");
                for bad in ["102030", "#12345", "#gggggg", "red", ""] {
                    assert!(clean_value(s, &json!(bad)).is_err(), "{id}: {bad:?}");
                }
            }
            "bezel" => {
                assert_eq!(s.kind, KIND_BEZEL, "{id}");
                assert!(clean_value(s, &json!(0)).is_ok() && clean_value(s, &json!(7)).is_ok(), "{id}");
                assert!(clean_value(s, &json!(-1)).is_err() && clean_value(s, &json!("x")).is_err(), "{id}");
            }
            "padbutton" => {
                // The row lists the buttons; the table holds one value for each, then no more.
                assert_eq!(s.kind, KIND_CHOICE, "{id}");
                let names = ["none", "a", "b", "x", "y", "l", "r", "l2", "r2", "l3", "r3", "up", "down", "left", "right", "start"];
                let got: Vec<&str> = s.choices.iter().map(|c| c.value.as_str()).collect();
                assert_eq!(got, names, "{id}");
                assert_eq!(s.choices[0].label, "Not used", "{id}");
                assert!(clean_value(s, &json!("select")).is_err(), "{id}: select is not among the buttons");
            }
            "keyboardkey" => {
                assert_eq!(s.kind, KIND_CHOICE, "{id}");
                let values: Vec<&str> = s.choices.iter().map(|c| c.value.as_str()).collect();
                assert_eq!(values[0], "", "{id}: first is not used");
                assert_eq!(s.choices[0].label, "Not used", "{id}");
                for k in ["Space", "Tab", "Backspace", "F2", "F10", "Digit0", "Digit9", "KeyA", "KeyZ", "Backquote", "Slash"] {
                    assert!(values.contains(&k), "{id}: lacks {k}");
                }
                for k in ["F1", "F11", "F12", "Escape", "Enter"] {
                    assert!(!values.contains(&k), "{id}: has {k}");
                }
                assert!(clean_value(s, &json!("KeyA")).is_ok() && clean_value(s, &json!("Nope")).is_err(), "{id}");
            }
            other => panic!("{id}: unknown kind {other}"),
        }
    }
    let table_keys: std::collections::BTreeSet<String> = SETTINGS.iter().map(|s| s.key.clone()).collect();
    assert_eq!(keys, table_keys, "every key in the table has a row");
}

#[test]
fn every_preset_row_matches_the_table() {
    let f: SettingFile = serde_json::from_str(include_str!("parity/settings.json")).unwrap();
    assert_eq!(f.presets.len(), BUILTIN_PRESETS.len());
    for (r, p) in f.presets.iter().zip(BUILTIN_PRESETS.iter()) {
        assert_eq!(p.name, r.name, "{}", r.row);
        assert_eq!(p.description, r.description, "{}", r.row);
        assert_eq!(p.values.len(), r.values.len(), "{}: {:?}", r.row, p.values);
        for (k, v) in &r.values {
            assert!(same_value(&p.values[k], v), "{}: {k} = {} vs {v}", r.row, p.values[k]);
            clean_value(setting_for(k).unwrap(), v).unwrap_or_else(|e| panic!("{}: {k}: {e}", r.row));
        }
    }
}

#[derive(Deserialize)]
struct CoreRow {
    name: String,
    id: String,
    license: String,
}

#[derive(Deserialize)]
struct BiosRow {
    file: String,
    #[serde(rename = "for")]
    for_: String,
    required: bool,
}

#[derive(Deserialize)]
struct ConsoleRow {
    row: String,
    id: String,
    #[serde(default)]
    special: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    short: String,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    shared: Vec<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    cores: Vec<CoreRow>,
    #[serde(default)]
    emulators: Vec<String>,
    #[serde(default)]
    bios: Vec<BiosRow>,
}

#[test]
fn every_console_row_matches_the_table() {
    let rows: Vec<ConsoleRow> = serde_json::from_str(include_str!("parity/consoles.json")).unwrap();
    assert_eq!(rows.len(), CONSOLES.len(), "a row for every console, the test console included");
    for (r, c) in rows.iter().zip(CONSOLES.iter()) {
        assert_eq!(c.id, r.id, "{}: console order", r.row);
        if r.special {
            assert!(c.hidden && c.id == TEST_CONSOLE && c.extensions == [".wittytest"], "{}: {c:?}", r.row);
            continue;
        }
        assert!(!c.hidden, "{}", r.row);
        assert_eq!(c.name, r.name, "{}: name", r.row);
        assert_eq!(c.short, r.short, "{}: short name", r.row);
        assert_eq!(c.extensions, r.extensions, "{}: file types", r.row);
        assert_eq!(c.shared, r.shared, "{}: shared file types", r.row);
        assert_eq!(c.aliases, r.aliases, "{}: folder names", r.row);
        let cores: Vec<(&str, &str, &str)> = c.cores.iter().map(|x| (x.name.as_str(), x.id.as_str(), x.license.as_str())).collect();
        let want: Vec<(&str, &str, &str)> = r.cores.iter().map(|x| (x.name.as_str(), x.id.as_str(), x.license.as_str())).collect();
        assert_eq!(cores, want, "{}: cores, first is the default", r.row);
        assert_eq!(c.emulators, r.emulators, "{}: standalone emulators", r.row);
        let bios: Vec<(&str, &str, bool)> = c.bios.iter().map(|b| (b.file.as_str(), b.for_.as_str(), b.required)).collect();
        let want: Vec<(&str, &str, bool)> = r.bios.iter().map(|b| (b.file.as_str(), b.for_.as_str(), b.required)).collect();
        assert_eq!(bios, want, "{}: BIOS files", r.row);

        // What the row says is what detection does with it.
        for e in &c.extensions {
            assert!(c.accepts(e) && known_extension(e), "{}: {e}", r.row);
            assert_eq!(by_extension(e), c.id, "{}: a file type of its own sorts by itself: {e}", r.row);
            assert_eq!(detect(&format!("game{e}")), c.id, "{}: {e}", r.row);
        }
        for e in &c.shared {
            assert!(c.accepts(e) && known_extension(e), "{}: {e}", r.row);
            // It says nothing alone, unless another console has it as a file type of its own.
            let alone = by_extension(e);
            assert!(
                alone.is_empty() || (alone != c.id && by_id(&alone).is_some_and(|o| o.extensions.contains(e))),
                "{}: a shared file type says nothing alone: {e}",
                r.row
            );
        }
        for a in &c.aliases {
            for e in c.extensions.iter().chain(&c.shared).take(1) {
                assert_eq!(detect(&format!("{a}/game{e}")), c.id, "{}: the folder {a:?} names it", r.row);
            }
        }
        assert!(valid_library_console(&c.id, false), "{}", r.row);
        assert_eq!(by_id(&c.id).map(|x| x.name), Some(c.name.clone()), "{}", r.row);
        for core in &c.cores {
            let l = core_license(&core.id).unwrap_or_else(|| panic!("{}: no licence for {}", r.row, core.id));
            assert!(l.license == core.license && l.name == core.name, "{}: {l:?}", r.row);
            assert!(!is_non_commercial(&core.id), "{}: {} is non-commercial", r.row, core.id);
        }
    }
}

#[derive(Deserialize)]
struct CoreInfo {
    row: String,
    name: String,
    id: String,
    consoles: String,
    license: String,
}

#[test]
fn every_core_row_matches_the_table() {
    let rows: Vec<CoreInfo> = serde_json::from_str(include_str!("parity/cores.json")).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for c in CONSOLES.iter() {
        for core in &c.cores {
            ids.insert(core.id.clone());
        }
    }
    assert_eq!(rows.len(), ids.len(), "a row for every core in the table");
    for r in &rows {
        let l = core_license(&r.id).unwrap_or_else(|| panic!("{}: {} is not in the table", r.row, r.id));
        assert!(l.name == r.name && l.license == r.license, "{}: {l:?}", r.row);
        // The shorts of the consoles that list it, in table order.
        let plays: Vec<String> = CONSOLES.iter().filter(|c| c.cores.iter().any(|x| x.id == r.id)).map(|c| c.short.clone()).collect();
        let mut want: Vec<String> = r.consoles.split(", ").map(str::to_string).collect();
        let mut got = plays.clone();
        want.sort();
        got.sort();
        got.dedup();
        assert_eq!(got, want, "{}: the consoles {} plays", r.row, r.id);
    }
}

#[test]
fn non_commercial_cores_are_named_and_never_offered() {
    let ids: Vec<String> = serde_json::from_str(include_str!("parity/noncommercial.json")).unwrap();
    assert_eq!(ids.len(), 12);
    for id in &ids {
        assert!(is_non_commercial(id), "{id} should be named");
        assert_eq!(core_license(id).map(|c| c.license), Some("Non-commercial".to_string()), "{id} is labelled for what it is");
        assert!(CONSOLES.iter().all(|c| c.cores.iter().all(|x| &x.id != id)), "{id} is in the console table");
    }
}

#[derive(Deserialize)]
struct PadRow {
    row: String,
    id: String,
    art: String,
    face: Vec<String>,
    shoulder: Vec<String>,
    meta: Vec<String>,
    extra: Vec<String>,
    right: Vec<String>,
    sticks: bool,
    pointer: bool,
    aim: bool,
    #[serde(rename = "stickFirst")]
    stick_first: bool,
    prefer: Vec<String>,
}

#[test]
fn every_pad_row_matches_the_table() {
    let rows: Vec<PadRow> = serde_json::from_str(include_str!("parity/controls.json")).unwrap();
    assert_eq!(rows.len(), CONSOLES.len() + 1, "a row for every console and one for any other");
    let labels = |l: &[PadButton]| -> Vec<String> { l.iter().map(|b| b.label.clone()).collect() };
    for r in &rows {
        let p = pad_for(&r.id);
        assert_eq!(p.art, r.art, "{}: drawing", r.row);
        assert_eq!(labels(&p.face), r.face, "{}: face", r.row);
        assert_eq!(labels(&p.shoulder), r.shoulder, "{}: shoulder", r.row);
        assert_eq!(labels(&p.meta), r.meta, "{}: meta", r.row);
        assert_eq!(labels(&p.extra), r.extra, "{}: extra", r.row);
        assert_eq!(labels(&p.right), r.right, "{}: right", r.row);
        assert_eq!(p.sticks, r.sticks, "{}: sticks", r.row);
        assert_eq!(p.pointer, r.pointer, "{}: pointer", r.row);
        assert_eq!(p.aim, r.aim, "{}: aims", r.row);
        assert_eq!(p.stick_first, r.stick_first, "{}: stick first", r.row);
        assert_eq!(p.prefer_devices, r.prefer, "{}: preferred controller", r.row);
        // The layout holds together: every button has a target, a default press and a place.
        let targets = targets(&r.id);
        for b in p.face.iter().chain(&p.shoulder).chain(&p.meta).chain(&p.extra).chain(&p.right) {
            assert!(targets.iter().any(|t| t.id == b.id), "{}: {} has no target", r.row, b.label);
        }
        assert!(default_gamepad_for(&r.id).len() >= targets.len(), "{}", r.row);
    }
    let own: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    for c in CONSOLES.iter() {
        assert!(own.contains(c.id.as_str()), "{}: no row", c.id);
    }
}
