// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ports of the Go `profiles_test.go`.

use std::collections::BTreeMap;

use serde::Deserialize;
use wittyplay_core::consoles::CONSOLES;
use wittyplay_core::controls::*;
use wittyplay_core::layouts::known_controllers;
use wittyplay_core::profiles::*;
use wittyplay_core::traits::traits;

fn any_console(_: &str) -> bool {
    true
}

fn b(n: i32) -> Option<Binding> {
    Some(Binding { button: Some(n), ..Binding::default() })
}

fn gamepad(name: &str) -> Profile {
    Profile { name: name.into(), kind: PROFILE_GAMEPAD.into(), ..Profile::default() }
}

fn with_map(mut p: Profile, list: &[(i32, Option<Binding>)]) -> Profile {
    p.map = list.iter().cloned().collect();
    p
}

#[test]
fn resolve_order() {
    #[derive(Deserialize)]
    struct Case {
        why: String,
        kind: String,
        controller: String,
        console: String,
        #[serde(default)]
        game: i64,
        #[serde(default)]
        raw: bool,
        want: i64,
    }
    #[derive(Deserialize)]
    struct File {
        profiles: Vec<Profile>,
        cases: Vec<Case>,
    }
    let f: File = serde_json::from_str(include_str!("../testdata/resolve.json")).unwrap();
    assert!(!f.cases.is_empty());
    for c in &f.cases {
        let got = resolve_profile(&f.profiles, &c.kind, &c.controller, &c.console, c.game, c.raw).map_or(0, |p| p.id);
        assert_eq!(got, c.want, "{}", c.why);
    }
}

#[test]
fn effective_map_cases() {
    let p = Profile {
        kind: PROFILE_GAMEPAD.into(),
        map: [
            (RETRO_B, b(5)),
            (RETRO_SELECT, None),
            (STICK_UP_L, Some(Binding { axis: Some(1), dir: -1, ..Binding::default() })),
            (STICK_UP_R, b(5)),
        ]
        .into_iter()
        .collect(),
        ..Profile::default()
    };
    let m = effective_map("snes", Some(&p));
    assert_eq!(m[&RETRO_B].button, Some(5), "the change is missing");
    assert!(!m.contains_key(&RETRO_SELECT), "a cleared button should be gone");
    assert_eq!(m[&RETRO_A].button, Some(1), "what isn't changed should stay at its default");
    assert!(!m.contains_key(&STICK_UP_R), "a console with no stick got one");
    let raw = Profile { raw: true, map: [(RETRO_B, b(5))].into_iter().collect(), ..Profile::default() };
    assert_eq!(effective_map("snes", Some(&raw)).len(), 1, "a profile of raw numbers mustn't mix with standard defaults");
}

#[test]
fn effective_keys_cases() {
    let p = Profile { keys: [(RETRO_B, "KeyX".to_string()), (STICK_UP_R, "KeyQ".to_string())].into_iter().collect(), ..Profile::default() };
    let k = effective_keys("snes", Some(&p));
    assert_eq!(k[&RETRO_B], "KeyX");
    assert!(!k.contains_key(&RETRO_A), "KeyX was A by default and now means B; it should do just one thing");
    assert!(!k.contains_key(&STICK_UP_R), "a console with no stick got a key for one");
}

#[test]
fn console_defaults() {
    for c in CONSOLES.iter() {
        let mut seen = std::collections::BTreeSet::new();
        let tg = targets(&c.id);
        for t in &tg {
            assert!((0..TARGET_COUNT).contains(&t.id), "{}: bad target {t:?}", c.id);
            assert!(seen.insert(t.id), "{}: target {} twice", c.id, t.id);
        }
        let gp = default_gamepad_for(&c.id);
        for id in gp.keys() {
            assert!(seen.contains(id), "{}: default map has {id}, which isn't there", c.id);
        }
        let mut keys: BTreeMap<String, i32> = BTreeMap::new();
        for (id, k) in default_keyboard_for(&c.id) {
            assert!(seen.contains(&id), "{}: default keys have {id}, which isn't there", c.id);
            if let Some(other) = keys.insert(k.clone(), id) {
                panic!("{}: {k} is used for both {id} and {other}", c.id);
            }
        }
        for t in &tg {
            assert!(gp.contains_key(&t.id), "{}: nothing presses {} by default", c.id, t.label);
        }
        let json = serde_json::to_vec(&gp).unwrap();
        clean_control(&c.id, KIND_GAMEPAD, &json).unwrap_or_else(|e| panic!("{}: {e}", c.id));
    }
    assert!(
        default_options("ps1").stick_dpad == Some(false) && default_options("nes").stick_dpad == Some(true),
        "the stick should only steer the D-pad where there's no stick to use"
    );
    let f = pad_for("nes").face;
    assert!(f.len() == 2 && f[0].id == RETRO_B && f[1].id == RETRO_A, "NES: {f:?}");
    let n = pad_for("n64");
    assert!(n.stick_first && n.right.len() == 4 && n.right[0].label == "C left", "N64: {n:?}");
    let k = default_keyboard_for("n64");
    assert!(k[&STICK_UP_L] == "ArrowUp" && k[&RETRO_UP] != "ArrowUp", "N64 arrows should steer the stick: {k:?}");
    assert!(pad_for("ps1").prefer_devices.join(" ").contains("dualshock"), "PlayStation should ask for a DualShock");
    let p = pad_for("wii").prefer_devices;
    assert!(!p.is_empty() && p[0] == "wiimote + nunchuk", "Wii should ask for a Wii Remote with a Nunchuk: {p:?}");
    assert_eq!(
        traits("dolphin").options["dolphin_osd_enabled"],
        "disabled",
        "Dolphin's on-screen messages would sit over the player's picture"
    );
}

#[test]
fn clean_profile_cases() {
    let mut good = vec![
        with_map(gamepad("Pad"), &[(RETRO_B, b(5)), (RETRO_A, None)]),
        Profile { controller: "054c:0ce6".into(), console: "snes".into(), ..gamepad("On a model") },
        with_map(
            Profile { controller: "id:USB Gamepad".into(), raw: true, ..gamepad("By name") },
            &[(STICK_UP_L, Some(Binding { hat: Some(5), dir: 1, ..Binding::default() }))],
        ),
        with_map(gamepad("Trigger"), &[(RETRO_L2, Some(Binding { axis: Some(5), dir: 1, rest: -1, ..Binding::default() }))]),
        Profile { console: "snes".into(), game: 4, ..gamepad("One game") },
        Profile {
            name: "Keys".into(),
            kind: PROFILE_KEYBOARD.into(),
            keys: [(RETRO_B, "KeyK".to_string())].into_iter().collect(),
            ..Profile::default()
        },
    ];
    let mut every = gamepad("Everything");
    every.options = ProfileOptions {
        deadzone: 0.2,
        threshold: 0.4,
        turbo_hz: 20,
        turbo: vec![RETRO_B, RETRO_B],
        calibration: [(0, [-0.9, 0.01, 0.95])].into_iter().collect(),
        ..ProfileOptions::default()
    };
    good.push(every);
    for p in &good {
        clean_profile(p, any_console).unwrap_or_else(|e| panic!("{}: {e}", p.name));
    }
    let x = || gamepad("x");
    let map1 = |id: i32, bd: Option<Binding>| with_map(x(), &[(id, bd)]);
    let bind =
        |button: Option<i32>, axis: Option<i32>, hat: Option<i32>, dir: i32, rest: i32| Some(Binding { button, axis, hat, dir, rest });
    let opts = |o: ProfileOptions| Profile { options: o, ..x() };
    let bad: Vec<(&str, Profile)> = vec![
        ("no name", Profile { kind: PROFILE_GAMEPAD.into(), ..Profile::default() }),
        ("only invisible name", gamepad(" \u{200b}\u{7} ")),
        ("long name", gamepad(&"x".repeat(61))),
        ("unknown kind", Profile { name: "x".into(), kind: "wheel".into(), ..Profile::default() }),
        ("keys on a gamepad", Profile { keys: [(0, "KeyA".to_string())].into_iter().collect(), ..x() }),
        ("buttons on a keyboard", Profile { kind: PROFILE_KEYBOARD.into(), map: [(0, b(5))].into_iter().collect(), ..x() }),
        ("keyboard with a pad's model", Profile { kind: PROFILE_KEYBOARD.into(), controller: "054c:0ce6".into(), ..x() }),
        ("odd model", Profile { controller: "../../etc".into(), ..x() }),
        ("model with capitals", Profile { controller: "054C:0CE6".into(), ..x() }),
        ("control character in a model", Profile { controller: "id:a\u{7}b".into(), ..x() }),
        ("long model", Profile { controller: format!("id:{}", "y".repeat(121)), ..x() }),
        ("raw with no model", Profile { raw: true, ..x() }),
        ("a target that isn't", map1(99, b(5))),
        ("a negative target", map1(-1, b(5))),
        ("a huge button", map1(0, b(999))),
        ("both button and axis", map1(0, bind(Some(5), Some(5), None, 1, 0))),
        ("empty binding", map1(0, Some(Binding::default()))),
        ("axis with no direction", map1(0, bind(None, Some(5), None, 0, 0))),
        ("hat with a bad direction", map1(0, bind(None, None, Some(5), 9, 0))),
        ("rest out of range", map1(0, bind(None, Some(5), None, 1, 7))),
        (
            "key with control characters",
            Profile { kind: PROFILE_KEYBOARD.into(), keys: [(0, "a\u{7}".to_string())].into_iter().collect(), ..x() },
        ),
        ("game with no console", Profile { game: 3, ..x() }),
        ("negative game", Profile { console: "snes".into(), game: -3, ..x() }),
        ("huge dead zone", opts(ProfileOptions { deadzone: 0.99, ..ProfileOptions::default() })),
        ("negative dead zone", opts(ProfileOptions { deadzone: -1.0, ..ProfileOptions::default() })),
        ("silly turbo", opts(ProfileOptions { turbo_hz: 5000, ..ProfileOptions::default() })),
        ("turbo on a stick", opts(ProfileOptions { turbo: vec![STICK_UP_L], ..ProfileOptions::default() })),
        (
            "calibration backwards",
            opts(ProfileOptions { calibration: [(0, [1.0, 0.0, -1.0])].into_iter().collect(), ..ProfileOptions::default() }),
        ),
        (
            "calibration out of range",
            opts(ProfileOptions { calibration: [(0, [-9.0, 0.0, 9.0])].into_iter().collect(), ..ProfileOptions::default() }),
        ),
        (
            "calibrating no axis",
            opts(ProfileOptions { calibration: [(999, [-1.0, 0.0, 1.0])].into_iter().collect(), ..ProfileOptions::default() }),
        ),
    ];
    for (why, p) in &bad {
        assert!(clean_profile(p, any_console).is_err(), "{why} should be refused");
    }
    assert!(clean_profile(&Profile { console: "nosuch".into(), ..x() }, |_| false).is_err(), "an unknown console should be refused");

    let raw: Profile = serde_json::from_str(
        r#"{"name":" Mine\u202e ","kind":"gamepad","evil":"<script>","map":{"0":{"b":1,"evil":2}},"gameTitle":"forged","updatedAt":99}"#,
    )
    .unwrap();
    let out = clean_profile(&raw, any_console).unwrap();
    let s = serde_json::to_string(&out).unwrap();
    assert!(!s.contains("evil") && !s.contains("forged") && !s.contains("\\u202e") && out.name == "Mine" && out.updated_at == 0, "{s}");
    let k = clean_profile(&Profile { name: "x".into(), kind: PROFILE_KEYBOARD.into(), ..Profile::default() }, any_console).unwrap();
    assert_eq!(k.controller, CONTROLLER_KEYBOARD);
}

#[test]
fn parse_profile_file_cases() {
    let ok = format!(r#"{{"format":"{PROFILE_FORMAT}","version":1,"profiles":[{{"name":"a","kind":"gamepad"}}]}}"#);
    assert_eq!(parse_profile_file(ok.as_bytes()).unwrap().len(), 1);
    let many = ProfileFile { format: PROFILE_FORMAT.into(), version: 1, profiles: vec![Profile::default(); MAX_IMPORT_ENTRIES + 1] };
    let mb = serde_json::to_vec(&many).unwrap();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not JSON", b"{".to_vec()),
        ("HTML", b"<html><script>alert(1)</script>".to_vec()),
        ("another file", br#"{"format":"theme","version":1,"profiles":[{}]}"#.to_vec()),
        ("newer version", format!(r#"{{"format":"{PROFILE_FORMAT}","version":2,"profiles":[{{}}]}}"#).into_bytes()),
        ("empty", format!(r#"{{"format":"{PROFILE_FORMAT}","version":1,"profiles":[]}}"#).into_bytes()),
        ("too many", mb),
        ("too large", format!("{}{ok}", " ".repeat(MAX_IMPORT_SIZE + 1)).into_bytes()),
    ];
    for (why, bytes) in cases {
        assert!(parse_profile_file(&bytes).is_err(), "{why} should be refused");
    }
}

#[test]
fn known_controllers_are_well_formed() {
    let d = known_controllers();
    let mut seen = std::collections::BTreeSet::new();
    for p in &d.pads {
        assert!(is_model(&p.id), "{:?} is not vendor:product", p.id);
        assert!(seen.insert(p.id.clone()), "{} is listed twice", p.id);
        assert!(!p.name.is_empty() && ["xbox", "playstation", "nintendo", "generic"].contains(&p.style.as_str()), "{}: {p:?}", p.id);
        for l in [&p.layout, &p.linux_layout] {
            assert!(l.is_empty() || d.layouts.contains_key(l), "{}: no layout {l:?}", p.id);
        }
    }
    for (name, l) in &d.layouts {
        assert!(!l.buttons.is_empty() && l.buttons.len() <= 17, "{name} has {} buttons", l.buttons.len());
        let mut seen = std::collections::BTreeSet::new();
        for (i, bd) in l.buttons.iter().enumerate() {
            let Some(bd) = bd else { continue };
            bd.check().unwrap_or_else(|e| panic!("{name} button {i}: {e}"));
            if let Some(n) = bd.button {
                assert!(seen.insert(n), "{name} uses button {n} twice");
            }
        }
    }
}
