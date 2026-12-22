// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ports of the Go `customconsoles_test.go`. The custom console list is global, so the tests that
//! set it take a lock.

use std::sync::Mutex;

use wittyplay_core::consoles::*;
use wittyplay_core::controls::pad_for;
use wittyplay_core::customconsoles::*;

static LOCK: Mutex<()> = Mutex::new(());

fn valid_console(raw: &str, existing: &[Console]) -> Console {
    let input = parse_custom_console(raw.as_bytes()).unwrap();
    input.validate("", existing).unwrap()
}

#[test]
fn custom_console_from_json() {
    let c = valid_console(
        r#"{"name":"Fantasy Box","short":"FBox","extensions":["fbx",".FBX2",".sfc"],"aliases":["Fantasy-Box 3000"],
		"bios":[{"file":"boot/fbx.rom","for":"start-up","required":true}],"padLike":"snes"}"#,
        &[],
    );
    assert!(c.id == "custom-fbox" && c.name == "Fantasy Box" && c.short == "FBox", "{c:?}");
    assert_eq!(c.extensions.join(","), ".fbx,.fbx2");
    assert_eq!(c.shared.join(","), ".sfc", "an extension the table uses must only be shared");
    assert!(
        c.aliases.contains(&"fantasybox".to_string())
            && c.aliases.contains(&"fbox".to_string())
            && c.aliases.contains(&"fantasybox3000".to_string()),
        "{:?}",
        c.aliases
    );
    assert!(c.bios.len() == 1 && c.bios[0].required, "{:?}", c.bios);
}

#[test]
fn custom_console_refusals() {
    let long = "a".repeat(81);
    let many = format!(r#"{{"name":"A","short":"A","extensions":[{}".a"]}}"#, r#"".a","#.repeat(64));
    let name_long = format!(r#"{{"name":"{long}","short":"A","extensions":[".a"]}}"#);
    let cases: Vec<(&str, String, &str)> = vec![
        ("not JSON", "{".into(), "isn't a console"),
        ("unknown field", r#"{"name":"A","short":"A","extensions":[".a"],"core":"x"}"#.into(), "isn't a console"),
        ("a list of its values", r#"["custom-a","A","A",[".a"]]"#.into(), "isn't a console"),
        ("two objects", r#"{"name":"A","short":"A","extensions":[".a"]}{"name":"B"}"#.into(), "more than one"),
        ("no name", r#"{"short":"A","extensions":[".a"]}"#.into(), "name is empty"),
        ("no short name", r#"{"name":"A","extensions":[".a"]}"#.into(), "short name is empty"),
        ("too long", name_long, "longer"),
        ("control characters", r#"{"name":"A\u0007B","short":"A","extensions":[".a"]}"#.into(), "can't be used"),
        ("invisible direction change", r#"{"name":"A\u202eB","short":"A","extensions":[".a"]}"#.into(), "can't be used"),
        ("angle brackets", r#"{"name":"<img src=x onerror=alert(1)>","short":"A","extensions":[".a"]}"#.into(), "can't be used"),
        ("only symbols", r#"{"name":"!!!","short":"???","extensions":[".a"]}"#.into(), "letters or numbers"),
        ("a name from the table", r#"{"name":"Super Nintendo","short":"X","extensions":[".a"]}"#.into(), "already a console"),
        ("no extensions", r#"{"name":"A","short":"A","extensions":[]}"#.into(), "at least one"),
        ("an extension with a path", r#"{"name":"A","short":"A","extensions":["../../etc"]}"#.into(), "isn't a file extension"),
        ("an extension with spaces", r#"{"name":"A","short":"A","extensions":[". a"]}"#.into(), "isn't a file extension"),
        ("an archive", r#"{"name":"A","short":"A","extensions":[".zip"]}"#.into(), "archive"),
        ("too many extensions", many, "too many"),
        ("a folder name the table uses", r#"{"name":"A","short":"A","extensions":[".a"],"aliases":["SNES"]}"#.into(), "already means"),
        ("a folder name with no letters", r#"{"name":"A","short":"A","extensions":[".a"],"aliases":["---"]}"#.into(), "letters or numbers"),
        ("BIOS climbing out", r#"{"name":"A","short":"A","extensions":[".a"],"bios":[{"file":"../../secret","for":"x"}]}"#.into(), "BIOS"),
        (
            "BIOS with a drive",
            r#"{"name":"A","short":"A","extensions":[".a"],"bios":[{"file":"C:\\Windows\\x","for":"x"}]}"#.into(),
            "BIOS",
        ),
        ("BIOS absolute", r#"{"name":"A","short":"A","extensions":[".a"],"bios":[{"file":"/etc/passwd","for":"x"}]}"#.into(), "BIOS"),
        ("BIOS named as a device", r#"{"name":"A","short":"A","extensions":[".a"],"bios":[{"file":"a/..","for":"x"}]}"#.into(), "BIOS"),
        ("a controller that doesn't exist", r#"{"name":"A","short":"A","extensions":[".a"],"padLike":"nope"}"#.into(), "controller"),
        ("the hidden test controller", r#"{"name":"A","short":"A","extensions":[".a"],"padLike":"wittytest"}"#.into(), "controller"),
        ("an ID without the prefix", r#"{"id":"snes","name":"A","short":"A","extensions":[".a"]}"#.into(), "must look like"),
        ("an ID with a path", r#"{"id":"custom-../x","name":"A","short":"A","extensions":[".a"]}"#.into(), "must look like"),
        ("a core that can't be a name", r#"{"name":"A","short":"A","extensions":[".a"],"cores":["../evil"]}"#.into(), "name of a core"),
    ];
    for (name, raw, says) in cases {
        let err = parse_custom_console(raw.as_bytes()).and_then(|i| i.validate("", &[]).map(|_| ())).expect_err(name);
        assert!(err.contains(says), "{name}: got {err:?}, want {says:?}");
    }
    assert!(parse_custom_console(&vec![0u8; MAX_CUSTOM_CONSOLE_JSON + 1]).is_err(), "far too much JSON should be refused");
}

#[test]
fn custom_consoles_are_found_and_stay_separate() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let first = valid_console(r#"{"name":"Fantasy Box","short":"FBox","extensions":[".fbx",".iso"],"aliases":["fbox3000"]}"#, &[]);
    let second = valid_console(r#"{"name":"Other Box","short":"OBox","extensions":[".fbx",".obx"]}"#, std::slice::from_ref(&first));
    assert!(!second.extensions.contains(&".fbx".to_string()) && second.shared.contains(&".fbx".to_string()), "{second:?}");
    set_custom_consoles(&[first.clone(), second.clone()]);

    assert_eq!(by_id(&first.id).map(|c| c.name), Some("Fantasy Box".to_string()));
    assert!(valid_library_console(&first.id, false));
    assert_eq!(custom_consoles().len(), 2);
    for (path, want) in [
        ("game.fbx", first.id.as_str()),
        ("Fantasy Box/game.iso", first.id.as_str()),
        ("fbox3000/game.iso", first.id.as_str()),
        ("OBox/game.fbx", second.id.as_str()),
        ("game.obx", second.id.as_str()),
        ("game.iso", ""),
        ("SNES/game.sfc", "snes"),
        ("Fantasy Box/game.sfc", "snes"),
        ("game.sfc", "snes"),
    ] {
        assert_eq!(wittyplay_core::consoles::detect(path), want, "detect({path:?})");
    }
    assert_eq!(CONSOLES.len(), all().len() - 2, "the table itself must not change");
    assert!(core_license("nothing").is_none(), "custom consoles add nothing to what we vouch for");

    let with_pad = valid_console(r#"{"name":"Pad Box","short":"PBox","extensions":[".pbx"],"padLike":"nes"}"#, &[]);
    set_custom_consoles(std::slice::from_ref(&with_pad));
    assert_eq!(pad_for(&with_pad.id).face.len(), 2);
    assert!(pad_for("custom-unknown").sticks, "no layout chosen means a whole RetroPad");
    set_custom_consoles(&[]);
}

#[test]
fn custom_console_edit_keeps_its_id() {
    let first = valid_console(r#"{"name":"Fantasy Box","short":"FBox","extensions":[".fbx"]}"#, &[]);
    let input = parse_custom_console(br#"{"name":"Fantasy Box 2","short":"FB2","extensions":[".fbx"]}"#).unwrap();
    let c = input.validate(&first.id, std::slice::from_ref(&first)).unwrap();
    assert_eq!(c.id, first.id);
    assert!(c.extensions.contains(&".fbx".to_string()), "its own extension isn't someone else's: {c:?}");
}

#[test]
fn non_commercial_names() {
    for n in ["Snes9x", "snes9x 2010", "Genesis Plus GX", "PicoDrive", "FinalBurn Neo", "MAME 2003-Plus"] {
        assert!(non_commercial_name(n), "{n:?} should be recognised");
    }
    for n in ["", "mGBA", "Gambatte", "My Own Core"] {
        assert!(!non_commercial_name(n), "{n:?} isn't one");
    }
    for l in ["Non-commercial", "CC BY-NC 4.0", "noncommercial only"] {
        assert!(non_commercial_license(l), "{l:?} should count");
    }
    assert!(!non_commercial_license("GPLv3"), "GPLv3 doesn't forbid it");
}
