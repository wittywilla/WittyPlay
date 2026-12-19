// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Compares this crate with what the Go module produced. The files in `tests/golden` were written by
//! running the Go code (settings, consoles, pads, controllers, traits, settings files, custom
//! consoles, control checks) before it was removed; nothing here needs Go or network. Values are
//! compared as JSON after [`norm`], which treats a missing field, `null`, an empty list and an empty
//! text alike (Go's omitted and empty values) and numbers as numbers whatever their text.

use std::collections::BTreeMap;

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

fn golden(name: &str) -> Value {
    let path = format!("{}/tests/golden/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

fn norm(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                let n = norm(x);
                let empty = match &n {
                    Value::Null | Value::Bool(false) => true,
                    Value::String(s) => s.is_empty(),
                    Value::Array(a) => a.is_empty(),
                    Value::Object(o) => o.is_empty(),
                    _ => false,
                };
                if !empty {
                    out.insert(k.clone(), n);
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Number(n) => json!((n.as_f64().unwrap_or(0.0) * 1e9).round() / 1e9),
        other => other.clone(),
    }
}

fn to_value<T: serde::Serialize>(t: &T) -> Value {
    serde_json::to_value(t).unwrap()
}

/// Compares two values and returns what differs, so one run shows every mismatch.
fn same(what: &str, got: &Value, want: &Value, bad: &mut Vec<String>) {
    let top = |v: &Value| if v.is_null() { json!([]) } else { v.clone() };
    let (g, w) = (norm(&top(got)), norm(&top(want)));
    if g != w {
        bad.push(format!("{what}:\n   rust {g}\n   go   {w}"));
    }
}

fn finish(bad: Vec<String>) {
    assert!(bad.is_empty(), "{} mismatches:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn consoles_match_go() {
    let want = golden("consoles");
    let want = want.as_array().unwrap();
    let real: Vec<Console> = CONSOLES.to_vec();
    assert_eq!(real.len(), want.len(), "number of consoles");
    let mut bad = Vec::new();
    for (c, w) in real.iter().zip(want) {
        let mut got = to_value(c);
        let g = got.as_object_mut().unwrap();
        g.insert("aliases".into(), json!(c.aliases));
        g.insert("hidden".into(), json!(c.hidden));
        let mut w = w.clone();
        let wo = w.as_object_mut().unwrap();
        for k in ["emulators", "unavailable", "padLike"] {
            wo.remove(k);
            g.remove(k);
        }
        same(&format!("console {}", c.id), &got, &w, &mut bad);
    }
    finish(bad);
}

#[test]
fn settings_match_go() {
    let want = golden("settings");
    let ws = want["settings"].as_array().unwrap();
    assert_eq!(SETTINGS.len(), ws.len(), "number of settings");
    let mut bad = Vec::new();
    for (s, w) in SETTINGS.iter().zip(ws) {
        same(&format!("setting {}", s.key), &to_value(s), w, &mut bad);
    }
    let wp = want["presets"].as_array().unwrap();
    assert_eq!(BUILTIN_PRESETS.len(), wp.len(), "number of presets");
    for (p, w) in BUILTIN_PRESETS.iter().zip(wp) {
        same(&format!("preset {}", p.name), &to_value(p), w, &mut bad);
    }
    finish(bad);
}

#[test]
fn pads_match_go() {
    let want = golden("pads");
    let mut bad = Vec::new();
    same("default gamepad", &to_value(&default_gamepad()), &want["gamepad"], &mut bad);
    same("default keyboard", &to_value(&default_keyboard()), &want["keyboard"], &mut bad);
    same("default remote", &to_value(&default_remote()), &want["remote"], &mut bad);
    let pads = want["pads"].as_object().unwrap();
    let mut ids: Vec<String> = CONSOLES.iter().map(|c| c.id.clone()).collect();
    ids.push("nonexistent-console".into());
    assert_eq!(pads.len(), ids.len(), "number of consoles with pads");
    for id in &ids {
        let w = &pads[id];
        let p = pad_for(id);
        same(&format!("{id} pad"), &to_value(&p), &w["pad"], &mut bad);
        same(&format!("{id} prefer"), &to_value(&p.prefer_devices), &w["prefer"], &mut bad);
        same(&format!("{id} controls"), &to_value(&controls(id)), &w["controls"], &mut bad);
        same(&format!("{id} targets"), &to_value(&targets(id)), &w["targets"], &mut bad);
        same(&format!("{id} gamepad"), &to_value(&default_gamepad_for(id)), &w["gamepad"], &mut bad);
        same(&format!("{id} keyboard"), &to_value(&default_keyboard_for(id)), &w["keyboard"], &mut bad);
        same(&format!("{id} touch landscape"), &to_value(&default_touch(id, LANDSCAPE)), &w["touchLandscape"], &mut bad);
        same(&format!("{id} touch portrait"), &to_value(&default_touch(id, PORTRAIT)), &w["touchPortrait"], &mut bad);
        same(&format!("{id} options"), &to_value(&default_options(id)), &w["options"], &mut bad);
    }
    finish(bad);
}

#[test]
fn known_controllers_match_go() {
    let want = golden("controllers");
    let mut bad = Vec::new();
    same("controllers", &to_value(&known_controllers()), &want, &mut bad);
    finish(bad);
}

#[test]
fn traits_match_go() {
    let mut want = golden("traits");
    // The golden file was written on macOS. On Windows and Linux the Go turned Dolphin's fast
    // memory on (traits_fastmem.go, built only there), so that is what is expected there.
    if cfg!(any(windows, target_os = "linux")) {
        fn fastmem_on(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    for (k, v) in m.iter_mut() {
                        if k == "dolphin_fastmem" || k == "dolphin_fastmem_arena" {
                            *v = json!("enabled");
                        } else {
                            fastmem_on(v);
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().for_each(fastmem_on),
                _ => {}
            }
        }
        fastmem_on(&mut want["dolphin"]);
    }
    let mut bad = Vec::new();
    for (id, w) in want.as_object().unwrap() {
        let t = traits(id);
        let mut start = Map::new();
        for res in ["", "1", "2", "3", "4", "9", "x"] {
            for con in ["n64", "ps1", "ps2", "nes"] {
                start.insert(
                    format!("{con}/{res}"),
                    to_value(&start_options_with_cores(con, id, res, std::path::Path::new("/nonexistent"), THREADED_MIN_CORES)),
                );
            }
        }
        let bios = t.required_bios.map(|r| json!({"Folder": r.folder, "Example": r.example, "For": r.for_, "MinSize": r.min_size, "MaxSize": r.max_size, "Option": r.option}));
        let got = json!({
            "GPU": t.gpu, "Vulkan": t.vulkan, "VulkanWithFixes": t.vulkan_with_fixes, "Demanding": t.demanding,
            "SharedMemory": t.shared_memory, "LargeAddressSpace": t.large_address_space, "OwnHome": t.own_home,
            "Assets": t.assets, "SavesIn": t.saves_in, "CacheIn": t.cache_in,
            "Options": to_value(&t.options), "Threaded": to_value(&t.threaded), "BIOS": bios,
            "Args": runner_args(id), "ArgsNoFixes": runner_args_with(id, false), "Start": start,
            "CoreOptions": to_value(&wittyplay_core::coreoptions::core_options(id)),
        });
        same(&format!("traits {id}"), &got, w, &mut bad);
    }
    finish(bad);
}

#[test]
fn core_fixes_match_go() {
    let mut bad = Vec::new();
    same("core fixes", &to_value(&*CORE_FIXES), &golden("corefixes"), &mut bad);
    finish(bad);
}

#[test]
fn detection_matches_go() {
    let want = golden("detect");
    let mut bad = Vec::new();
    for (p, w) in want["detect"].as_object().unwrap() {
        let got = detect(p);
        if Value::String(got.clone()) != *w {
            bad.push(format!("detect({p:?}) = {got:?}, go {w}"));
        }
    }
    for (e, w) in want["byExtension"].as_object().unwrap() {
        let got = by_extension(e);
        if Value::String(got.clone()) != *w {
            bad.push(format!("by_extension({e:?}) = {got:?}, go {w}"));
        }
    }
    for (e, w) in want["known"].as_object().unwrap() {
        if Value::Bool(known_extension(e)) != *w {
            bad.push(format!("known_extension({e:?}), go {w}"));
        }
    }
    for (id, w) in want["license"].as_object().unwrap() {
        let c = core_license(id);
        let got = json!([c.clone().unwrap_or_default(), c.is_some(), is_non_commercial(id)]);
        same(&format!("license {id}"), &got, w, &mut bad);
    }
    for (n, w) in want["nonCommercialName"].as_object().unwrap() {
        if Value::Bool(non_commercial_name(n)) != *w {
            bad.push(format!("non_commercial_name({n:?}), go {w}"));
        }
    }
    finish(bad);
}

#[test]
fn clean_control_matches_go() {
    let want = golden("cases");
    let mut bad = Vec::new();
    for w in want["clean"].as_array().unwrap() {
        let (con, kind, data) = (w["Console"].as_str().unwrap(), w["Kind"].as_str().unwrap(), w["Data"].as_str().unwrap());
        let (out, err) = match clean_control(con, kind, data.as_bytes()) {
            Ok(o) => (o, String::new()),
            Err(e) => (String::new(), e),
        };
        if out != w["out"].as_str().unwrap() || err != w["err"].as_str().unwrap() {
            bad.push(format!("clean_control({con}, {kind}, {data}):\n   rust {out:?} / {err:?}\n   go   {} / {}", w["out"], w["err"]));
        }
    }
    finish(bad);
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

#[test]
fn settings_files_match_go() {
    let want = golden("cases");
    let list = want["custom"].as_array().unwrap();
    assert!(list.len() > 100);
    let mut bad = Vec::new();
    for w in list {
        let src = w["src"].as_str().unwrap();
        let input = if w["offered"] == "offered" { CustomInput { offered: Some(offered()) } } else { CustomInput::default() };
        let (layer, rep) = parse_custom(src.as_bytes(), &input);
        let name = format!("{} {:?}", w["offered"].as_str().unwrap(), src.chars().take(70).collect::<String>());
        let got = json!({
            "ok": rep.ok(), "Errors": to_value(&rep.errors), "Ignored": to_value(&rep.ignored),
            "doc": layer.as_ref().map_or(Value::Null, |l| serde_json::from_str(&l.document()).unwrap()),
            "layer": to_value(&layer),
        });
        let mut expect = w.clone();
        expect.as_object_mut().unwrap().remove("src");
        expect.as_object_mut().unwrap().remove("offered");
        // Go 1.27 words low-level JSON mistakes (and where it puts the column) as its new JSON
        // package does; the Go this was written for (1.26) used the classic scanner, which the
        // reader follows. For those, the file must be refused at the same line with the same
        // opening words, and everything else must agree.
        let low = expect["Errors"][0]["message"].as_str().is_some_and(|m| m.starts_with("This isn't valid JSON here:"));
        let mut got = got;
        if low {
            let line = |v: &Value| v["Errors"][0]["line"].clone();
            let opening = got["Errors"][0]["message"].as_str().is_some_and(|m| m.starts_with("This isn't valid JSON here:"));
            if !opening || line(&got) != line(&expect) {
                bad.push(format!("{name}: refused at {} ({opening}), go at {}", line(&got), line(&expect)));
            }
            got["Errors"] = json!([]);
            expect["Errors"] = json!([]);
        }
        same(&name, &got, &expect, &mut bad);
    }
    finish(bad);
}

#[test]
fn custom_consoles_match_go() {
    let want = golden("cases");
    let mut bad = Vec::new();
    for w in want["console"].as_array().unwrap() {
        let src = w["src"].as_str().unwrap();
        let name: String = src.chars().take(70).collect();
        let parsed = parse_custom_console(src.as_bytes());
        let (err, console, input) = match parsed {
            Err(e) => (e, None, None),
            Ok(inp) => match inp.validate("", &[]) {
                Err(e) => (e, None, Some(inp)),
                Ok(c) => (String::new(), Some(c), Some(inp)),
            },
        };
        let want_err = w["err"].as_str().unwrap();
        if err != want_err {
            bad.push(format!("console {name:?} error:\n   rust {err:?}\n   go   {want_err:?}"));
            continue;
        }
        let got = json!({
            "console": console.as_ref().map(|c| { let mut v = to_value(c); v.as_object_mut().unwrap().remove("aliases"); v }),
            "aliases": console.as_ref().map(|c| c.aliases.clone()),
            "input": input,
        });
        let mut expect = json!({"console": w["console"], "aliases": w["aliases"], "input": w["input"]});
        if let Some(o) = expect["console"].as_object_mut() {
            o.remove("aliases");
        }
        same(&format!("console {name:?}"), &got, &expect, &mut bad);
    }
    finish(bad);
}

#[allow(dead_code)]
fn unused(_: BTreeMap<String, String>) {}
