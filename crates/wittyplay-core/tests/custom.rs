// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ports of the Go `custom_test.go`: settings files.

use serde_json::json;
use wittyplay_core::custom::*;
use wittyplay_core::settings::*;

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

fn with_offered() -> CustomInput {
    CustomInput { offered: Some(offered()) }
}

fn issue_at(list: &[Issue], line: usize) -> Option<&Issue> {
    list.iter().find(|i| i.line == line)
}

#[test]
fn a_complete_file_is_read() {
    let (l, rep) = parse_custom(
        br#"{
  "wittyplay": 1,
  "name": "My NES",
  "settings": {"display.scanlines": 0.4, "display.rotate": 90, "osd.on": true},
  "coreOptions": {"fceumm_sndquality": "High", "fceumm_nospritelimit": true},
  "controls": [
    {"label": "Sound", "type": "choice", "option": "fceumm_sndquality", "choices": ["Low", {"value": "High", "label": "Hi-fi"}]},
    {"label": "Sprites", "type": "toggle", "option": "fceumm_nospritelimit"},
    {"label": "Volume", "type": "slider", "option": "fceumm_sndquality", "min": 0, "max": 10, "step": 2}
  ],
  "presets": [{"name": "Crisp", "settings": {"display.scaling": "pixel"}, "coreOptions": {"fceumm_sndquality": "Low"}}]
}"#,
        &with_offered(),
    );
    assert!(rep.ok(), "errors: {:?}", rep.errors);
    assert!(rep.ignored.is_empty(), "ignored: {:?}", rep.ignored);
    let l = l.unwrap();
    assert!(
        l.values["display.scanlines"] == json!(0.4) && l.values["display.rotate"] == json!("90") && l.values["osd.on"] == json!(true),
        "{:?}",
        l.values
    );
    assert_eq!(l.core_options["fceumm_nospritelimit"], "enabled");
    assert!(
        l.controls.len() == 3
            && l.controls[0].choices[1].label == "Hi-fi"
            && l.controls[1].on == "enabled"
            && l.controls[2].choices.len() == 6
            && l.controls[2].choices[5].value == "10",
        "{:?}",
        l.controls
    );
    assert!(l.presets.len() == 1 && l.presets[0].values["display.scaling"] == json!("pixel"));
}

#[test]
fn a_layer_survives_becoming_a_file() {
    let src = r#"{"wittyplay":1,"settings":{"display.curve":0.25},"coreOptions":{"a":"b"},"controls":[{"label":"X","type":"toggle","option":"a","on":"b","off":"c"}],"presets":[{"name":"P","settings":{"osd.on":true}}]}"#;
    let (l, rep) = parse_custom(src.as_bytes(), &CustomInput::default());
    assert!(rep.ok(), "{:?}", rep.errors);
    let l = l.unwrap();
    let doc = l.document();
    let (again, rep) = parse_custom(doc.as_bytes(), &CustomInput::default());
    assert!(rep.ok(), "its own document was refused: {:?}\n{doc}", rep.errors);
    assert!(rep.ignored.is_empty(), "parts of its own document were ignored: {:?}\n{doc}", rep.ignored);
    let again = again.unwrap();
    assert!(
        again.values["display.curve"] == json!(0.25)
            && again.core_options["a"] == "b"
            && again.controls[0].off == "c"
            && again.presets[0].name == "P",
        "{again:?}"
    );
}

#[test]
fn mistakes_are_shown_at_their_line() {
    let cases: &[(&str, &str, usize, &str)] = &[
        ("out of range", "{\n  \"settings\": {\n    \"display.scanlines\": 5\n  }\n}", 3, "from 0 to 1"),
        ("wrong type", "{\n  \"settings\": {\n    \"osd.on\": \"yes\"\n  }\n}", 3, "true or false"),
        ("not a choice", "{\n\n\n  \"settings\": {\"display.scaling\": \"wobbly\"}\n}", 4, "must be one of"),
        ("bad option name", "{\"coreOptions\": {\n \"../../etc/passwd\": \"x\"\n}}", 2, "letters, numbers"),
        ("control missing type", "{\"controls\": [\n  {\"label\": \"X\", \"option\": \"a\"}\n]}", 2, "type"),
        ("control bad type", "{\"controls\": [\n {\"label\":\"X\",\"option\":\"a\",\n \"type\":\"script\"}\n]}", 3, "toggle"),
        ("duplicate key", "{\n  \"settings\": {},\n  \"settings\": {}\n}", 3, "twice"),
        ("bad version", "{\n \"wittyplay\": 2\n}", 2, "version"),
        ("syntax", "{\n  \"settings\": {\n    \"osd.on\": tru\n  }\n}", 3, "valid JSON"),
        ("missing comma", "{\n  \"a\": 1\n  \"b\": 2\n}", 3, "valid JSON"),
        ("trailing comma", "{\n  \"settings\": {},\n}", 2, "valid JSON"),
        ("not closed", "{\n  \"settings\": {\n", 2, "ends before"),
        ("after the end", "{}\n{}", 2, "after the end"),
        ("not an object", "[1]", 1, "object"),
    ];
    for (name, src, line, says) in cases {
        let (_, rep) = parse_custom(src.as_bytes(), &CustomInput::default());
        assert!(!rep.ok(), "{name}: no error");
        let got = issue_at(&rep.errors, *line).unwrap_or_else(|| panic!("{name}: nothing at line {line}: {:?}", rep.errors));
        assert!(got.message.contains(says), "{name}: message {:?} doesn't say {says:?}", got.message);
    }
}

#[test]
fn unknown_things_are_reported_as_ignored() {
    let src = "{\n  \"settings\": {\n    \"display.nope\": 1\n  },\n  \"exec\": \"rm -rf /\",\n  \"coreOptions\": {\n    \"made_up\": \"1\",\n    \"fceumm_sndquality\": \"Ultra\"\n  },\n  \"controls\": [\n    {\"label\":\"X\",\"type\":\"toggle\",\"option\":\"no_such\",\"run\":\"x\"}\n  ]\n}";
    let (l, rep) = parse_custom(src.as_bytes(), &with_offered());
    assert!(rep.ok(), "errors: {:?}", rep.errors);
    for line in [3, 5, 7, 8, 11] {
        assert!(issue_at(&rep.ignored, line).is_some(), "nothing reported at line {line}: {:?}", rep.ignored);
    }
    assert!(l.unwrap().values.is_empty(), "an unknown setting came through");
}

#[test]
fn hostile_files() {
    let deep = format!("{}1{}", r#"{"a":"#.repeat(5000), "}".repeat(5000));
    let mut wide = String::from("{\"settings\":{");
    for i in 0..MAX_CUSTOM_NODES + 10 {
        wide.push_str(&format!("\"k{i}\":1,"));
    }
    wide.push_str("\"z\":1}}");
    let mut controls = String::from("{\"controls\":[");
    for _ in 0..=MAX_CUSTOM_CONTROLS_PUB {
        controls.push_str(r#"{"label":"x","type":"toggle","option":"a"},"#);
    }
    controls.push_str(r#"{"label":"x","type":"toggle","option":"a"}]}"#);
    let cases: Vec<(&str, String)> = vec![
        ("deep", deep),
        ("deep arrays", "[".repeat(100000)),
        ("wide", wide),
        ("long key", format!("{{\"{}\":1}}", "a".repeat(MAX_CUSTOM_TEXT + 1))),
        ("long string", format!("{{\"name\":\"{}\"}}", "a".repeat(MAX_CUSTOM_TEXT + 1))),
        ("huge number", r#"{"settings":{"display.curve":1e99999}}"#.into()),
        ("too large", format!("{{\"name\":\"{}\"}}", "a".repeat(MAX_CUSTOM_SIZE))),
        ("bad utf8", "{\"wittyplay\u{ff}\": 1,".into()),
        ("nul", "{\"a\":\"\0\"}".into()),
        ("empty", "   ".into()),
        ("controls", controls),
        ("slider bomb", r#"{"controls":[{"label":"x","type":"slider","option":"a","min":0,"max":1e15,"step":0.001}]}"#.into()),
        ("zero step", r#"{"controls":[{"label":"x","type":"slider","option":"a","min":0,"max":10,"step":0}]}"#.into()),
        ("negative range", r#"{"controls":[{"label":"x","type":"slider","option":"a","min":10,"max":0}]}"#.into()),
        ("path in option", r#"{"controls":[{"label":"x","type":"toggle","option":"C:\\Windows\\system32"}]}"#.into()),
        ("control character", r#"{"controls":[{"label":"a\u0007b","type":"toggle","option":"a"}]}"#.into()),
        ("value with newline", r#"{"coreOptions":{"a":"b\nc"}}"#.into()),
        ("long value", format!("{{\"coreOptions\":{{\"a\":\"{}\"}}}}", "v".repeat(MAX_OPTION_VALUE + 1))),
    ];
    for (name, src) in cases {
        let (l, rep) = parse_custom(src.as_bytes(), &with_offered());
        assert!(!rep.ok(), "{name}: accepted: {l:?}");
        assert!(l.is_none(), "{name}: errors, yet a layer came back");
        assert!(!rep.errors.is_empty() && !rep.errors[0].message.is_empty(), "{name}: no message");
    }
}

const MAX_CUSTOM_CONTROLS_PUB: usize = MAX_CUSTOM_CONTROLS;

#[test]
fn nothing_but_known_things_come_out() {
    let (l, rep) = parse_custom(
        br#"{"settings":{"osd.on":true,"__proto__":1,"constructor":{"prototype":{}}},"coreOptions":{"ok":"1"},"script":"alert(1)","file":"/etc/passwd","url":"http://x"}"#,
        &CustomInput::default(),
    );
    assert!(rep.ok(), "errors: {:?}", rep.errors);
    let l = l.unwrap();
    assert!(l.values.len() == 1 && l.values["osd.on"] == json!(true) && l.core_options.len() == 1, "{l:?}");
    assert_eq!(rep.ignored.len(), 5, "expected five things reported as ignored: {:?}", rep.ignored);
}

#[test]
fn presets_are_limited_and_named() {
    let (_, rep) = parse_custom(br#"{"presets":[{"name":"A"},{"name":"A"}]}"#, &CustomInput::default());
    assert!(!rep.ok(), "two presets of one name were accepted");
    let (_, rep) = parse_custom(br#"{"presets":[{"settings":{}}]}"#, &CustomInput::default());
    assert!(!rep.ok(), "a preset with no name was accepted");
    let list: Vec<String> = (0..=MAX_PRESETS).map(|i| format!("{{\"name\":\"p{i}\"}}")).collect();
    let (_, rep) = parse_custom(format!("{{\"presets\":[{}]}}", list.join(",")).as_bytes(), &CustomInput::default());
    assert!(!rep.ok(), "too many presets were accepted");
}

/// The Go fuzz test, as fixed mutations of its seeds: every result is either ok with a layer or not
/// ok with none, and a layer's own document is always accepted.
#[test]
fn parse_custom_survives_mutations() {
    let seeds: [&[u8]; 3] = [
        br#"{"wittyplay":1,"settings":{"osd.on":true},"controls":[{"label":"a","type":"slider","option":"b","min":1,"max":2}]}"#,
        br#"{"presets":[{"name":"a","coreOptions":{"b":1}}]}"#,
        b"{\n\"a\": [1,2,{\"b\":null}]\n}",
    ];
    let mut n = 0u32;
    let check = |b: &[u8]| {
        let (l, rep) = parse_custom(b, &with_offered());
        assert_ne!(rep.ok(), l.is_none(), "ok {} with layer {l:?}", rep.ok());
        if let Some(l) = l {
            let doc = l.document();
            let (_, rep2) = parse_custom(doc.as_bytes(), &CustomInput::default());
            assert!(rep2.ok(), "its own document was refused: {:?}\n{doc}", rep2.errors);
        }
    };
    for seed in seeds {
        check(seed);
        for i in 0..seed.len() {
            for m in [0u8, b'"', b'{', b'}', b'[', b']', b',', b':', 0xff, b'1', b'\n'] {
                let mut v = seed.to_vec();
                v[i] = m;
                check(&v);
                let mut d = seed.to_vec();
                d.remove(i);
                check(&d);
                let mut ins = seed.to_vec();
                ins.insert(i, m);
                check(&ins);
                check(&seed[..i]);
                n += 4;
            }
        }
    }
    assert!(n > 1000);
}
