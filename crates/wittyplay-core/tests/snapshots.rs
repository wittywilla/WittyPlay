// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tables and readers whose exact answers matter to a person's games, held against files in
//! `tests/snapshots`: a console's buttons, the runner's arguments, what a settings file means. A change
//! shows as a difference to look at.
//!
//! When the change is meant, write the files again and read the diff before committing it:
//!
//! ```text
//! WITTYPLAY_BLESS=1 cargo test -p wittyplay-core --test snapshots
//! ```

use serde::Serialize;
use serde_json::{Map, Value, json};
use wittyplay_core::consoles::*;
use wittyplay_core::controls::*;
use wittyplay_core::corefixes::CORE_FIXES;
use wittyplay_core::custom::*;
use wittyplay_core::customconsoles::*;
use wittyplay_core::layouts::known_controllers;
use wittyplay_core::profiles::default_options;
use wittyplay_core::settings::*;
use wittyplay_core::traits::*;

fn file(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("{name}.json"))
}

fn read(name: &str) -> Value {
    let path = file(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn value(t: impl Serialize) -> Value {
    serde_json::to_value(t).unwrap()
}

/// Every place two values differ, so one run shows them all.
fn differences(at: &str, got: &Value, want: &Value, out: &mut Vec<String>) {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => {
            for k in g.keys().chain(w.keys().filter(|k| !g.contains_key(*k))) {
                differences(&format!("{at}/{k}"), g.get(k).unwrap_or(&Value::Null), w.get(k).unwrap_or(&Value::Null), out);
            }
        }
        (Value::Array(g), Value::Array(w)) if g.len() == w.len() => {
            for (i, (g, w)) in g.iter().zip(w).enumerate() {
                differences(&format!("{at}/{i}"), g, w, out);
            }
        }
        // Reading a fraction back can move its last digit.
        (Value::Number(g), Value::Number(w)) if g.as_f64().zip(w.as_f64()).is_some_and(|(g, w)| (g - w).abs() < 1e-9) => {}
        _ if got != want => out.push(format!("{at}:\n   now   {got}\n   file  {want}")),
        _ => {}
    }
}

/// Holds `got` against the file of that name, or writes the file when `WITTYPLAY_BLESS` is set.
fn snapshot(name: &str, got: &Value) {
    if std::env::var_os("WITTYPLAY_BLESS").is_some() {
        std::fs::write(file(name), serde_json::to_string_pretty(got).unwrap() + "\n").unwrap();
        return;
    }
    let mut out = Vec::new();
    differences("", got, &read(name), &mut out);
    assert!(out.is_empty(), "{name}: {} differences\n{}", out.len(), out.join("\n"));
}

#[test]
fn consoles() {
    let list: Vec<Value> = CONSOLES
        .iter()
        .map(|c| {
            let mut v = value(c);
            v["aliases"] = json!(c.aliases);
            v["hidden"] = json!(c.hidden);
            v
        })
        .collect();
    snapshot("consoles", &json!(list));
}

#[test]
fn settings() {
    snapshot("settings", &json!({"settings": value(&*SETTINGS), "presets": value(&*BUILTIN_PRESETS), "coreFixes": value(&*CORE_FIXES)}));
}

#[test]
fn pads_and_controllers() {
    let mut pads = Map::new();
    for id in CONSOLES.iter().map(|c| c.id.as_str()).chain(["nonexistent-console"]) {
        let p = pad_for(id);
        pads.insert(
            id.into(),
            json!({
                "pad": value(&p), "prefer": value(&p.prefer_devices), "controls": value(controls(id)), "targets": value(targets(id)),
                "gamepad": value(default_gamepad_for(id)), "keyboard": value(default_keyboard_for(id)),
                "touchLandscape": value(default_touch(id, LANDSCAPE)), "touchPortrait": value(default_touch(id, PORTRAIT)),
                "options": value(default_options(id)),
            }),
        );
    }
    snapshot(
        "pads",
        &json!({
            "gamepad": value(default_gamepad()), "keyboard": value(default_keyboard()), "remote": value(default_remote()),
            "known": value(known_controllers()), "consoles": pads,
        }),
    );
}

/// The one core whose fast memory works only on some systems: its value is checked here, and written in the
/// file as `by system`, so the file is the same everywhere.
fn by_system(v: &mut Value) {
    let here = if cfg!(any(windows, target_os = "linux")) { "enabled" } else { "disabled" };
    match v {
        Value::Object(m) => {
            for (k, v) in m.iter_mut() {
                if (k == "dolphin_fastmem" || k == "dolphin_fastmem_arena") && v.is_string() {
                    assert_eq!(v, here, "{k}");
                    *v = json!("by system");
                } else {
                    by_system(v);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(by_system),
        _ => {}
    }
}

#[test]
fn core_traits() {
    let known = read("traits");
    let mut all = Map::new();
    for id in known.as_object().unwrap().keys() {
        let t = traits(id);
        let mut start = Map::new();
        for res in ["", "1", "2", "3", "4", "9", "x"] {
            for con in ["n64", "ps1", "ps2", "nes"] {
                let none = std::path::Path::new("/nonexistent");
                start.insert(format!("{con}/{res}"), value(start_options_with_cores(con, id, res, none, THREADED_MIN_CORES)));
            }
        }
        let mut v = json!({
            "gpu": t.gpu, "vulkan": t.vulkan, "vulkanWithFixes": t.vulkan_with_fixes, "demanding": t.demanding,
            "sharedMemory": t.shared_memory, "largeAddressSpace": t.large_address_space, "ownHome": t.own_home,
            "assets": t.assets, "savesIn": t.saves_in, "cacheIn": t.cache_in,
            "options": value(&t.options), "threaded": value(&t.threaded),
            "bios": t.required_bios.map(|r| json!({
                "folder": r.folder, "example": r.example, "for": r.for_, "minSize": r.min_size, "maxSize": r.max_size, "option": r.option,
            })),
            "args": runner_args(id), "argsNoFixes": runner_args_with(id, false), "start": start,
            "coreOptions": value(wittyplay_core::coreoptions::core_options(id)),
        });
        by_system(&mut v);
        all.insert(id.clone(), v);
    }
    snapshot("traits", &Value::Object(all));
}

/// Which console a name or an ending means, and the licences that matter.
#[test]
fn detection() {
    let mut now = read("detection");
    let each = |now: &mut Value, part: &str, f: &dyn Fn(&str) -> Value| {
        for (k, v) in now[part].as_object_mut().unwrap() {
            *v = f(k);
        }
    };
    each(&mut now, "detect", &|p| json!(detect(p)));
    each(&mut now, "byExtension", &|e| json!(by_extension(e)));
    each(&mut now, "known", &|e| json!(known_extension(e)));
    each(&mut now, "license", &|id| json!({"license": core_license(id), "nonCommercial": is_non_commercial(id)}));
    each(&mut now, "nonCommercialName", &|n| json!(non_commercial_name(n)));
    snapshot("detection", &now);
}

fn offered() -> Vec<OptionInfo> {
    let o = |k: &str, l: &str, c: &[&str], d: &str| OptionInfo {
        key: k.into(),
        label: l.into(),
        choices: c.iter().map(|s| s.to_string()).collect(),
        default: d.into(),
        ..OptionInfo::default()
    };
    vec![
        o("fceumm_sndquality", "Sound quality", &["Low", "High", "Very High"], "Low"),
        o("fceumm_nospritelimit", "No sprite limit", &["disabled", "enabled"], "disabled"),
    ]
}

/// What each file a person might write comes to: settings files, consoles and controls. The files are
/// `src`; everything beside it is the answer.
#[test]
fn what_people_write() {
    let written = read("written");
    let list = |part: &str| written[part].as_array().unwrap().clone();
    let files: Vec<Value> = list("settingsFiles")
        .iter()
        .map(|w| {
            let src = w["src"].as_str().unwrap();
            let answer = |input| {
                let (layer, report) = parse_custom(src.as_bytes(), &input);
                json!({
                    "errors": value(&report.errors), "ignored": value(&report.ignored), "layer": value(&layer),
                    "document": layer.map(|l| serde_json::from_str::<Value>(&l.document()).unwrap()),
                })
            };
            json!({"src": src, "anyCore": answer(CustomInput::default()), "thisCore": answer(CustomInput { offered: Some(offered()) })})
        })
        .collect();
    let consoles: Vec<Value> = list("consoles")
        .iter()
        .map(|w| {
            let src = w["src"].as_str().unwrap();
            match parse_custom_console(src.as_bytes()).and_then(|c| c.validate("", &[])) {
                Ok(c) => json!({"src": src, "console": value(&c), "aliases": c.aliases}),
                Err(e) => json!({"src": src, "error": e}),
            }
        })
        .collect();
    let controls: Vec<Value> = list("controls")
        .iter()
        .map(|w| {
            let (console, kind, src) = (w["console"].as_str().unwrap(), w["kind"].as_str().unwrap(), w["src"].as_str().unwrap());
            let mut v = json!({"console": console, "kind": kind, "src": src});
            match clean_control(console, kind, src.as_bytes()) {
                Ok(out) => v["kept"] = serde_json::from_str(&out).unwrap_or(json!(out)),
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    snapshot("written", &json!({"settingsFiles": files, "consoles": consoles, "controls": controls}));
}
