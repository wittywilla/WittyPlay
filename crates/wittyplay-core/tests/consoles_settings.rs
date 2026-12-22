// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Consoles, controls, core fixes, settings and cheats.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use wittyplay_core::cheats::*;
use wittyplay_core::consoles::*;
use wittyplay_core::controls::*;
use wittyplay_core::corefixes::CORE_FIXES;
use wittyplay_core::settings::*;
use wittyplay_core::traits::{has_traits, runner_args, runner_args_with};
use wittyplay_ipc as ipc;

#[test]
fn detect() {
    let cases: &[(&str, &str)] = &[
        ("game.sfc", "snes"),
        ("game.gba", "gba"),
        ("SNES/game.sfc", "snes"),
        ("Sega - Mega Drive/game.bin", "md"),
        ("PlayStation/Some Game/game.cue", "ps1"),
        ("Atari 2600/roms/combat.bin", "a2600"),
        ("NES/game.zip", "nes"),
        ("Super Nintendo (SNES)/game.7z", "snes"),
        ("Nintendo 64 (N64)/game.zip", "n64"),
        ("Playstation (PSX)/game.7z", "ps1"),
        ("Nintendo Entertainment System (NES)/game.nes", "nes"),
        ("Atari 2600/game.tar.gz", "a2600"),
        ("SNES/game.rar", "snes"),
        ("SNES/game.7z.001", "snes"),
        ("SNES/game.tar.xz", "snes"),
        ("SNES/game.sfc.zst", "snes"),
        ("game.7z", ""),
        ("game.bin", ""),
        ("game.cue", ""),
        ("Movies/game.iso", ""),
        ("SNES/readme.txt", ""),
        ("game.wittytest", TEST_CONSOLE),
        ("game.gcm", "gc"),
        ("GameCube/game.iso", "gc"),
        ("Nintendo GameCube/game.rvz", "gc"),
        ("game.wbfs", "wii"),
        ("Wii/game.rvz", "wii"),
        ("Wii U/Some Game/code/game.rpx", "wiiu"),
        ("game.wux", "wiiu"),
        ("PS3/Some Game/PS3_DISC.SFB", "ps3"),
        ("PlayStation 3/game.iso", "ps3"),
        ("Xbox/game.iso", "xbox"),
        ("game.xiso", "xbox"),
        ("game.nsp", "switch"),
        ("Nintendo Switch/game.xci", "switch"),
        ("Nintendo Switch 2/game.xci", "switch2"),
        ("Switch 2/game.nsp", "switch2"),
        ("game.nup", "switch2"),
        ("game.rvz", ""),
    ];
    for (path, want) in cases {
        assert_eq!(wittyplay_core::consoles::detect(path), *want, "detect({path:?})");
    }
}

#[test]
fn extensions_belong_to_one_console() {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for c in CONSOLES.iter() {
        for e in &c.extensions {
            if let Some(other) = seen.insert(e.clone(), c.id.clone()) {
                panic!("{e} is claimed by both {other} and {}; list it as shared", c.id);
            }
        }
    }
}

#[test]
fn valid_library_console_cases() {
    for (id, testing, want) in [
        ("snes", false, true),
        (AUTO, false, true),
        ("", false, false),
        ("nope", false, false),
        (TEST_CONSOLE, false, false),
        (TEST_CONSOLE, true, true),
    ] {
        assert_eq!(valid_library_console(id, testing), want, "{id:?} {testing}");
    }
}

#[test]
fn every_console_has_a_complete_layout() {
    for c in CONSOLES.iter() {
        for o in [LANDSCAPE, PORTRAIT] {
            let l = default_touch(&c.id, o);
            for ctl in controls(&c.id) {
                let p = l.get(&ctl.key).unwrap_or_else(|| panic!("{} {o}: no place for {}", c.id, ctl.label));
                assert!((0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y), "{} {o}: {} is off the screen: {p:?}", c.id, ctl.label);
            }
            let b = serde_json::to_vec(&l).unwrap();
            clean_control(&c.id, KIND_TOUCH, &b).unwrap_or_else(|e| panic!("{} {o}: {e}", c.id));
        }
        let mut seen = std::collections::BTreeSet::new();
        let p = pad_for(&c.id);
        assert!(!p.art.is_empty(), "{}: no picture", c.id);
        for list in [&p.face, &p.shoulder, &p.meta, &p.extra] {
            for b in list.iter() {
                assert!(
                    !(b.id < 0 || b.id >= RETRO_BUTTONS || [RETRO_UP, RETRO_DOWN, RETRO_LEFT, RETRO_RIGHT].contains(&b.id)),
                    "{}: {} has a bad button number {}",
                    c.id,
                    b.label,
                    b.id
                );
                assert!(seen.insert(b.id), "{}: button {} is used twice", c.id, b.id);
            }
        }
    }
}

#[test]
fn touch_sticks() {
    let has = |id: &str, key: &str| controls(id).iter().any(|c| c.key == key);
    assert!(has("ps1", STICK_KEY) && has("dc", STICK_KEY) && !has("snes", STICK_KEY) && !has("n64", STICK_KEY));
    assert!(default_touch("ps1", LANDSCAPE)[STICK_KEY].hidden && !default_touch("dc", LANDSCAPE)[STICK_KEY].hidden);
    for c in controls("n64") {
        if c.key == DPAD_KEY {
            assert!(c.stick, "on the N64 the on-screen D-pad is the stick");
        }
    }
    for (o, w, h) in [(PORTRAIT, 375.0f64, 812.0f64), (LANDSCAPE, 812.0, 375.0)] {
        let l = default_touch("ps1", o);
        let s = l[STICK_KEY];
        let unit = w.min(h);
        for ctl in controls("ps1") {
            if ctl.key == STICK_KEY {
                continue;
            }
            let p = l[&ctl.key];
            let d = ((p.x - s.x) * w).hypot((p.y - s.y) * h);
            assert!(d >= (p.size + s.size) * unit / 2.0, "{o}: the stick overlaps {}: {d:.0} apart", ctl.label);
        }
    }
    let l = serde_json::to_vec(&default_touch("ps1", PORTRAIT)).unwrap();
    clean_control("ps1", KIND_TOUCH, &l).unwrap();
    assert!(
        clean_control("snes", KIND_TOUCH, br#"{"lstick":{"x":0,"y":0,"size":0.1,"opacity":1}}"#).is_err(),
        "a console with no stick can't have one placed"
    );
}

#[test]
fn clean_control_cases() {
    let good = [
        (KIND_GAMEPAD, r#"{"8":{"b":5},"4":{"a":1,"d":-1}}"#.to_string()),
        (KIND_KEYBOARD, r#"{"8":"KeyK"}"#.to_string()),
        (
            KIND_TOUCH,
            r#"{"dpad":{"x":0.5,"y":0.5,"size":0.3,"opacity":0.5},"b8":{"x":1,"y":0,"size":0.1,"opacity":1,"hidden":true}}"#.to_string(),
        ),
    ];
    for (kind, data) in &good {
        clean_control("snes", kind, data.as_bytes()).unwrap_or_else(|e| panic!("{kind} {data}: {e}"));
    }
    let long33 = format!(r#"{{"8":"{}"}}"#, "x".repeat(33));
    let huge = format!(r#"{{"8":"{}"}}"#, "x".repeat(MAX_CONTROL_SIZE));
    let bad: Vec<(&str, &str, String)> = vec![
        ("unknown kind", "wheel", "{}".into()),
        ("not json", KIND_GAMEPAD, "{".into()),
        ("button out of range", KIND_GAMEPAD, r#"{"99":{"b":1}}"#.into()),
        ("binding with both", KIND_GAMEPAD, r#"{"8":{"b":1,"a":1,"d":1}}"#.into()),
        ("binding with neither", KIND_GAMEPAD, r#"{"8":{}}"#.into()),
        ("axis with no direction", KIND_GAMEPAD, r#"{"8":{"a":1}}"#.into()),
        ("huge button number", KIND_GAMEPAD, r#"{"8":{"b":100000}}"#.into()),
        ("key with control characters", KIND_KEYBOARD, "{\"8\":\"a\\u0007\"}".into()),
        ("key too long", KIND_KEYBOARD, long33),
        ("a control this console lacks", KIND_TOUCH, r#"{"b99":{"x":0,"y":0,"size":0.1,"opacity":1}}"#.into()),
        ("off the screen", KIND_TOUCH, r#"{"dpad":{"x":2,"y":0,"size":0.1,"opacity":1}}"#.into()),
        ("invisible", KIND_TOUCH, r#"{"dpad":{"x":0,"y":0,"size":0.1,"opacity":0}}"#.into()),
        ("too large", KIND_KEYBOARD, huge),
    ];
    for (name, kind, data) in &bad {
        assert!(clean_control("snes", kind, data.as_bytes()).is_err(), "{name} should be refused");
    }
    let out = clean_control("snes", KIND_TOUCH, br#"{"dpad":{"x":0.5,"y":0.5,"size":0.3,"opacity":0.5,"evil":"<script>"}}"#).unwrap();
    assert!(!out.contains("evil"), "{out}");
}

#[test]
fn core_fixes() {
    let mut seen = std::collections::BTreeSet::new();
    for f in CORE_FIXES.iter() {
        assert!(
            !f.id.is_empty() && !f.title.is_empty() && !f.about.is_empty() && !f.cores.is_empty() && seen.insert(f.id.clone()),
            "fix {f:?}"
        );
        for c in &f.cores {
            assert!(has_traits(c), "{}: no core {c}", f.id);
            assert!(runner_args_with(c, true).contains(&"-core-fixes") && !runner_args_with(c, false).contains(&"-core-fixes"), "{c}");
        }
    }
    assert!(runner_args("dolphin").contains(&"-vulkan") && !runner_args_with("dolphin", false).contains(&"-vulkan"));
    assert!(!runner_args("snes9x").contains(&"-core-fixes") && runner_args_with("pcsx2", false).contains(&"-vulkan"));
}

fn layer_of(values: Value, core: &[(&str, &str)]) -> Layer {
    Layer {
        values: values.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default(),
        core_options: core.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        ..Layer::default()
    }
}

fn named<'a>(level: &'a str, l: &'a Layer) -> NamedLayer<'a> {
    NamedLayer { level, layer: Some(l) }
}

#[test]
fn every_setting_is_sound() {
    let mut seen = std::collections::BTreeSet::new();
    for s in SETTINGS.iter() {
        assert!(seen.insert(s.key.clone()), "{} is listed twice", s.key);
        assert!(!s.label.is_empty() && !s.group.is_empty() && !s.kind.is_empty(), "{} has no label, group or kind", s.key);
        clean_value(s, &s.default).unwrap_or_else(|e| panic!("{}: its own default is refused: {e}", s.key));
        assert!(!(s.motion && s.caution.is_empty()), "{} animates, so it needs a caution", s.key);
    }
    for off in ["display.flicker", "osd.on", "emulation.rewind"] {
        let d = &setting_for(off).unwrap().default;
        assert!(*d != json!(true) && d.as_f64() != Some(1.0), "{off} must start off");
    }
    for p in BUILTIN_PRESETS.iter() {
        for (k, v) in &p.values {
            let s = setting_for(k).unwrap_or_else(|| panic!("preset {} sets unknown {k}", p.name));
            clean_value(s, v).unwrap_or_else(|e| panic!("preset {}: {k}: {e}", p.name));
        }
    }
}

/// Every effect names settings that exist, and its "off" is one the setting takes.
#[test]
fn every_effect_has_its_setting() {
    for e in EFFECTS["steps"].as_array().unwrap() {
        let one = e["setting"].as_str().into_iter();
        let keys: Vec<&str> = one.chain(e["settings"].as_array().into_iter().flatten().filter_map(|k| k.as_str())).collect();
        assert!(!keys.is_empty() && !e["does"].as_str().unwrap_or("").is_empty(), "{e}");
        for k in keys {
            let s = setting_for(k).unwrap_or_else(|| panic!("{e}: no setting {k}"));
            if !e["off"].is_null() {
                clean_value(s, &e["off"]).unwrap_or_else(|why| panic!("{k}: {why}"));
            }
        }
    }
}

#[test]
fn the_most_specific_level_wins() {
    let server = layer_of(
        json!({"display.scanlines": 0.1, "display.curve": 0.1, "audio.volume": 0.1, "osd.on": true}),
        &[("opt", "server"), ("other", "server")],
    );
    let sc = layer_of(json!({"display.scanlines": 0.2, "display.curve": 0.2, "audio.volume": 0.2}), &[]);
    let person = layer_of(json!({"display.scanlines": 0.3, "display.curve": 0.3}), &[("opt", "person")]);
    let console = layer_of(json!({"display.scanlines": 0.4}), &[]);
    let game = layer_of(json!({}), &[("opt", "game")]);
    let r = resolve(&[
        named(LEVEL_SERVER, &server),
        named(LEVEL_SERVER_CONSOLE, &sc),
        named(LEVEL_PERSON, &person),
        named(LEVEL_CONSOLE, &console),
        named(LEVEL_GAME, &game),
    ]);
    let check = |key: &str, want: Value, source: &str| {
        assert!(
            r.values[key] == want && r.sources[key] == source,
            "{key} = {} from {}, want {want} from {source}",
            r.values[key],
            r.sources[key]
        );
    };
    check("display.scanlines", json!(0.4), LEVEL_CONSOLE);
    check("display.curve", json!(0.3), LEVEL_PERSON);
    check("audio.volume", json!(0.2), LEVEL_SERVER_CONSOLE);
    check("osd.on", json!(true), LEVEL_SERVER);
    check("display.mask", json!(0.0), LEVEL_BUILTIN);
    assert!(r.core_options["opt"] == "game" && r.core_sources["opt"] == LEVEL_GAME);
    assert_eq!(r.core_options["other"], "server", "a core option from a broader level was lost");
}

#[test]
fn stale_values_are_ignored_when_resolved() {
    let l = layer_of(
        json!({"display.scanlines": 99.0, "display.scaling": "fancy", "gone.setting": 1.0, "osd.on": "yes"}),
        &[("../evil", "x"), ("ok", &"v".repeat(1000))],
    );
    let r = resolve(&[named(LEVEL_GAME, &l)]);
    assert_eq!(r.values["display.scanlines"].as_f64(), Some(0.0));
    assert_eq!(r.values["display.scaling"], json!("sharp"));
    assert_eq!(r.values["osd.on"], json!(false));
    assert!(!r.values.contains_key("gone.setting"), "an unknown setting got through");
    assert!(r.core_options.is_empty(), "bad core options got through: {:?}", r.core_options);
}

#[test]
fn patch_changes_only_whats_good() {
    let mut l = layer_of(json!({"display.curve": 0.5, "display.mask": 0.5}), &[("a", "1"), ("b", "2")]);
    let values: BTreeMap<String, Value> =
        [("display.curve", Value::Null), ("display.glow", json!(0.2)), ("display.vignette", json!(7.0)), ("nope", json!(1.0))]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
    let core: BTreeMap<String, Option<String>> =
        [("a", None), ("c", Some("3".to_string())), ("../d", Some("3".to_string())), ("e", Some("x\0y".to_string()))]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
    let ignored = l.patch(&values, &core);
    assert!(!l.values.contains_key("display.curve"), "null didn't remove a value");
    assert!(l.values["display.mask"].as_f64() == Some(0.5) && l.values["display.glow"].as_f64() == Some(0.2), "{:?}", l.values);
    assert!(!l.values.contains_key("display.vignette"), "an out of range value was kept");
    assert!(!l.core_options.contains_key("a") && l.core_options["b"] == "2" && l.core_options["c"] == "3", "{:?}", l.core_options);
    assert_eq!(ignored.len(), 4, "{ignored:?}");
}

#[test]
fn control_is_held_to_the_servers_limits() {
    let vals = |v: Value| -> BTreeMap<String, Value> { v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect() };
    let values =
        vals(json!({"emulation.frameSkip": "auto", "emulation.runAhead": 3.0, "emulation.rewind": true, "emulation.rewindSeconds": 60.0}));
    let c = control_for(&values, Limits { max_speed: 2.0, rewind_bytes: 1 << 20, run_ahead: false });
    assert_eq!(c.run_ahead, Some(0), "run-ahead on a server that doesn't allow it");
    assert_eq!(c.rewind_bytes, Some(1 << 20));
    assert_eq!(c.frame_skip, Some(-1));
    let lim = Limits { run_ahead: true, ..Limits::default() };
    assert_eq!(control_for(&vals(json!({"emulation.runAheadAuto": true})), lim).run_ahead, Some(ipc::RUN_AHEAD_AUTO));
    assert_eq!(control_for(&vals(json!({"emulation.runAheadAuto": false})), lim).run_ahead, Some(0));
    assert_eq!(control_for(&vals(json!({"emulation.runAheadAuto": true, "emulation.runAhead": 2.0})), lim).run_ahead, Some(2));
    let c = control_for(
        &vals(json!({"emulation.frameSkip": "2", "emulation.rewind": false, "emulation.runAheadAuto": false})),
        Limits { rewind_bytes: 1 << 20, run_ahead: true, ..Limits::default() },
    );
    assert!(c.frame_skip == Some(2) && c.rewind_bytes == Some(0));
}

#[test]
fn cheats_are_checked_and_files_read() {
    let cheat = |label: &str, code: &str| Cheat { label: label.into(), code: code.into(), enabled: false };
    clean_cheats(&[cheat("ok", "APEZPA+1234:56")]).unwrap();
    for bad in ["", "<script>", "../../x", "a\nb", "`rm -rf`", &"a".repeat(MAX_CHEAT_CODE + 1)] {
        assert!(clean_cheats(&[cheat("", bad)]).is_err(), "accepted {bad:?}");
    }
    assert!(clean_cheats(&vec![Cheat::default(); MAX_CHEATS + 1]).is_err(), "accepted too many");
    let file = b"cheats = 3\r\ncheat0_desc = \"Lives\"\r\ncheat0_code = \"AAAA+BBBB\"\r\ncheat0_enable = true\r\ncheat1_desc = \"Bad\"\r\ncheat1_code = \"<nope>\"\r\ncheat2_code = \"CCCC\"\r\nsomething else\r\n";
    let (list, skipped) = parse_cheat_file(file).unwrap();
    assert!(list.len() == 2 && list[0].label == "Lives" && list[0].enabled && list[1].code == "CCCC" && skipped == 1, "{list:?} {skipped}");
    assert!(parse_cheat_file(b"not a cheat file").is_err(), "a file with no cheats wasn't refused");
    assert!(parse_cheat_file(&vec![0u8; MAX_CHEAT_FILE + 1]).is_err(), "an oversized file wasn't refused");
    let mut bomb = String::new();
    for _ in 0..5000 {
        bomb.push_str("cheat99999_code=AAAA\ncheat11111_code=BBBB\n");
    }
    if let Ok((list, _)) = parse_cheat_file(bomb.as_bytes()) {
        assert!(list.len() <= MAX_CHEATS, "kept {} cheats", list.len());
    }
}

#[test]
fn settings_survive_a_storage_round_trip() {
    let l = layer_of(json!({"display.scanlines": 0.5, "osd.on": true, "display.scaling": "pixel"}), &[("a", "b")]);
    let b = serde_json::to_vec(&l).unwrap();
    let back: Layer = serde_json::from_slice(&b).unwrap();
    let r = resolve(&[named(LEVEL_GAME, &back)]);
    assert!(
        r.values["display.scanlines"].as_f64() == Some(0.5)
            && r.values["osd.on"] == json!(true)
            && r.values["display.scaling"] == json!("pixel")
            && r.core_options["a"] == "b"
    );
}
