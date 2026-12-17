// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::collections::BTreeMap;

use super::*;

fn e(path: &[&str], v: impl Into<Value>) -> Edit {
    Edit::new(path, v)
}

#[test]
fn apply_table() {
    let cases: Vec<(&str, &str, &str, Vec<Edit>, &str)> = vec![
        (
            "ini: a key changed, one added, a section added",
            "ini",
            "; comment\n[UI]\nTheme = dark\n\n[EmuCore/GS]\nRenderer = 12\nVsyncEnable = 1\n\n[Folders]\nBios = bios\n",
            vec![e(&["EmuCore/GS", "Renderer"], 14i64), e(&["EmuCore/GS", "upscale_multiplier"], 3.5), e(&["New", "On"], true)],
            "; comment\n[UI]\nTheme = dark\n\n[EmuCore/GS]\nRenderer = 14\nVsyncEnable = 1\nupscale_multiplier = 3.5\n\n[Folders]\nBios = bios\n\n[New]\nOn = true\n",
        ),
        ("ini: a CRLF file stays CRLF", "ini", "[A]\r\nk = 1\r\n", vec![e(&["A", "k"], "2")], "[A]\r\nk = 2\r\n"),
        (
            "toml: values typed, comments kept, a table added",
            "toml",
            "# melonDS\nLastBIOSFolder = \"x\"\n\n[3D]\nRenderer = 0 # software\nGL = { ScaleFactor = 1 }\nList = [1,\n  2]\n\n[Instance0.Audio]\nVolume = 256\n",
            vec![
                e(&["3D", "Renderer"], 2i64),
                e(&["3D", "Threaded"], true),
                e(&["Instance0", "Audio", "Volume"], 128i64),
                e(&["Instance0", "Window0", "Title"], "a \"b\""),
                e(&["Top"], 1.0),
            ],
            "# melonDS\nLastBIOSFolder = \"x\"\nTop = 1.0\n\n[3D]\nRenderer = 2 # software\nGL = { ScaleFactor = 1 }\nList = [1,\n  2]\nThreaded = true\n\n[Instance0.Audio]\nVolume = 128\n\n[Instance0.Window0]\nTitle = \"a \\\"b\\\"\"\n",
        ),
        (
            "toml: a table made of dotted keys gets a dotted key",
            "toml",
            "[display]\nquality.surface_scale = 1\n",
            vec![e(&["display", "quality", "vsync"], false)],
            "[display]\nquality.surface_scale = 1\nquality.vsync = false\n",
        ),
        (
            "yaml: nested keys with spaces, a new map made",
            "yaml",
            "Core:\n  PPU Decoder: Recompiler (LLVM)\n  PPU Threads: 2 # yes\n  Libraries:\n    - libfoo\nVideo:\n  Renderer: Vulkan\n  Vulkan:\n    Adapter: \"\"\nLog: {}\n",
            vec![
                e(&["Core", "PPU Threads"], 4i64),
                e(&["Video", "Vulkan", "Adapter"], "GPU: 1"),
                e(&["Video", "Performance Overlay", "Enabled"], true),
                e(&["Audio", "Volume"], 100i64),
                e(&["Video", "Renderer"], "OpenGL"),
            ],
            "Core:\n  PPU Decoder: Recompiler (LLVM)\n  PPU Threads: 4 # yes\n  Libraries:\n    - libfoo\nVideo:\n  Renderer: OpenGL\n  Vulkan:\n    Adapter: \"GPU: 1\"\n  Performance Overlay:\n    Enabled: true\nLog: {}\nAudio:\n  Volume: 100\n",
        ),
        (
            "xml: text set, an element made under its parent",
            "xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>\n    <logflag>0</logflag>\n    <Graphic>\n        <api>1</api>\n        <empty/>\n    </Graphic>\n</content>\n",
            vec![
                e(&["content", "Graphic", "api"], 0i64),
                e(&["content", "Graphic", "VSync"], "a<b"),
                e(&["content", "Graphic", "empty"], true),
                e(&["content", "Audio", "TVVolume"], 50i64),
            ],
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>\n    <logflag>0</logflag>\n    <Graphic>\n        <api>0</api>\n        <empty>true</empty>\n        <VSync>a&lt;b</VSync>\n    </Graphic>\n    <Audio>\n        <TVVolume>50</TVVolume>\n    </Audio>\n</content>\n",
        ),
        (
            "xml: a new file",
            "xml",
            "",
            vec![e(&["content", "a"], "1")],
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>\n    <a>1</a>\n</content>\n",
        ),
        (
            "json: order kept, objects made",
            "json",
            r#"{"z": 1, "a": {"b": [1, 2], "c": "x"}}"#,
            vec![e(&["a", "c"], "y"), e(&["a", "d", "e"], 2.5), e(&["b"], false)],
            "{\n    \"z\": 1,\n    \"a\": {\n        \"b\": [\n            1,\n            2\n        ],\n        \"c\": \"y\",\n        \"d\": {\n            \"e\": 2.5\n        }\n    },\n    \"b\": false\n}\n",
        ),
    ];
    for (name, format, old, edits, want) in cases {
        let got = apply(format, old.as_bytes(), &edits).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(String::from_utf8(got).unwrap(), want, "{name}");
    }
}

#[test]
fn apply_refuses() {
    let cases: Vec<(&str, &str, &str, Edit)> = vec![
        ("a line break in a value", "ini", "", e(&["A", "k"], "1\n[Evil]")),
        ("a NUL", "toml", "", e(&["k"], "a\0")),
        ("a section in a key", "ini", "", e(&["A", "[B]"], "1")),
        ("an = in a key", "ini", "", e(&["A", "k=v"], "1")),
        ("an INI path of one part", "ini", "", e(&["A"], "1")),
        ("a number that isn't one", "json", "", e(&["a"], f64::NAN)),
        ("a toml list rewritten", "toml", "a = [1]\n", e(&["a"], 1i64)),
        ("a toml string that never ends", "toml", "a = \"\"\"\nb = 1\n", e(&["c"], 1i64)),
        ("a yaml map replaced by a value", "yaml", "a:\n  b: 1\n", e(&["a"], 1i64)),
        ("a yaml path through a value", "yaml", "a: 1\n", e(&["a", "b"], 1i64)),
        ("a yaml tab", "yaml", "a:\n\tb: 1\n", e(&["a", "b"], 1i64)),
        ("an xml element with children", "xml", "<r><a><b/></a></r>", e(&["r", "a"], "1")),
        ("an xml root of another name", "xml", "<r/>", e(&["s", "a"], "1")),
        ("an xml name that isn't one", "xml", "<r/>", e(&["r", "a b"], "1")),
        ("a json path through a value", "json", r#"{"a": 1}"#, e(&["a", "b"], "1")),
        ("a json array", "json", "[1]", e(&["a"], "1")),
        ("an unknown format", "csv", "", e(&["a"], "1")),
        ("a file that isn't UTF-16", "ini", "\u{0}", e(&["a", "b"], "1")),
    ];
    for (name, format, old, edit) in cases {
        let old: Vec<u8> = if name.contains("UTF-16") { vec![0xff, 0xfe, 0x00, 0xd8] } else { old.as_bytes().to_vec() };
        assert!(apply(format, &old, &[edit]).is_err(), "{name}: accepted");
    }
    let big = vec![b'a'; MAX_SIZE + 1];
    for f in FORMATS {
        assert!(apply(f, &big, &[]).is_err(), "{f}: a file over the limit was edited");
        assert!(entries(f, &big).is_err(), "{f}: a file over the limit was read");
    }
}

#[test]
fn entries_of_each_format() {
    let s = |p: &[&str], v: Value| Entry::new(p, v);
    let cases: Vec<(&str, &str, Vec<Entry>)> = vec![
        ("ini", "top = 1\n[A]\nk = v \n; c = d\n", vec![s(&["A", "k"], "v".into())]),
        (
            "toml",
            "a = 1\nb = 2.5\nc = true\nd = 'x'\ne = [1, 2]\n[t.u]\n\"q k\".r = \"s\\tt\"\n",
            vec![
                s(&["a"], Value::Int(1)),
                s(&["b"], Value::Float(2.5)),
                s(&["c"], Value::Bool(true)),
                s(&["d"], "x".into()),
                s(&["e"], "[1, 2]".into()),
                s(&["t", "u", "q k", "r"], "s\tt".into()),
            ],
        ),
        (
            "yaml",
            "A:\n  B (x): 1\n  C: 'it''s'\n  D: \"a\\tb\"\n  E: no\n  F: []\n  G: ~\n",
            vec![
                s(&["A", "B (x)"], Value::Int(1)),
                s(&["A", "C"], "it's".into()),
                s(&["A", "D"], "a\tb".into()),
                s(&["A", "E"], "no".into()),
                s(&["A", "F"], "[]".into()),
            ],
        ),
        ("xml", "<r><a>1</a><b><c>x&amp;y</c></b></r>", vec![s(&["r", "a"], "1".into()), s(&["r", "b", "c"], "x&y".into())]),
        (
            "json",
            r#"{"a": 1, "b": {"c": 1.5, "d": null, "e": [1]}}"#,
            vec![s(&["a"], Value::Int(1)), s(&["b", "c"], Value::Float(1.5)), s(&["b", "e"], "[1]".into())],
        ),
    ];
    for (format, data, want) in cases {
        let got = entries(format, data.as_bytes()).unwrap_or_else(|err| panic!("{format}: {err}"));
        assert_eq!(got, want, "{format}");
    }
}

/// The property every format's fuzz test held: hostile input never panics, and whatever `apply`
/// accepts reads back with the value it wrote.
fn fuzz_apply(format: &str, old: &[u8], path: &[String], value: Value) {
    let out = apply(format, old, &[Edit { path: path.to_vec(), value: value.clone() }]);
    let _ = entries(format, old);
    let Ok(out) = out else { return };
    let got = entries(format, &out).unwrap_or_else(|err| panic!("the edited file doesn't read: {err}\n{out:?}"));
    for en in got {
        if en.path == path {
            assert!(same_value(format, &en.value, &value), "read {:?}, wrote {value:?}\n{out:?}", en.value);
            return;
        }
    }
    panic!("the edit isn't there\n{out:?}");
}

fn fuzz_value(kind: u8, s: &str, n: i64, f: f64) -> Value {
    match kind % 4 {
        0 => Value::Str(s.to_string()),
        1 => Value::Int(n),
        2 => Value::Float(f),
        _ => Value::Bool(n % 2 == 0),
    }
}

/// Fixed mutations in place of a fuzzing engine: each seed whole, cut at every length, and with
/// each byte replaced by a few awkward ones.
fn fuzz_seeds(format: &str, seeds: &[(&str, &str, u8, &str, i64, f64)]) {
    for &(old, path, kind, s, n, f) in seeds {
        let path: Vec<String> = path.split('/').map(str::to_string).collect();
        let value = fuzz_value(kind, s, n, f);
        let bytes = old.as_bytes();
        fuzz_apply(format, bytes, &path, value.clone());
        for cut in 0..bytes.len() {
            fuzz_apply(format, &bytes[..cut], &path, value.clone());
            for b in [b'\n', b'[', b']', b'"', b'\'', b'\\', b':', b'#', b'\t', b'<', b'{', b' ', 0u8, 0xff] {
                let mut m = bytes.to_vec();
                m[cut] = b;
                fuzz_apply(format, &m, &path, value.clone());
            }
        }
    }
}

#[test]
fn fuzz_ini() {
    fuzz_seeds("ini", &[("[A]\nk = 1\n", "A/k", 0, "v", 1, 1.5), ("k=v\n[B\n[A]]\n", "A]/k", 1, "", -1, 0.0)]);
}

#[test]
fn fuzz_toml() {
    fuzz_seeds(
        "toml",
        &[("a = 1\n[t]\nb = \"x\" # c\n", "t/b", 0, "v", 1, 1.5), ("[a]\nb.c = [1,\n2]\n[[d]]\ne = 1\n", "a/b/d", 2, "", 0, 2.0)],
    );
}

#[test]
fn fuzz_yaml() {
    fuzz_seeds(
        "yaml",
        &[("A:\n  B C: 1\n  L:\n    - x\nD: |\n  text\n", "A/B C", 0, "yes", 1, 1.5), ("---\n'a': {b: 1}\n", "a/b", 3, "", 0, 0.0)],
    );
}

#[test]
fn fuzz_xml() {
    fuzz_seeds(
        "xml",
        &[
            ("<?xml version=\"1.0\"?>\n<content>\n  <a>1</a>\n  <b/>\n</content>\n", "content/b", 0, "x<y", 1, 1.5),
            ("<r><!-- c --><a x='1'/></r>", "r/a/b", 1, "", 0, 0.0),
        ],
    );
}

#[test]
fn fuzz_json() {
    fuzz_seeds("json", &[(r#"{"a": {"b": 1}, "c": [1]}"#, "a/b", 0, "x", 1, 1.5), (r#"{"a": 1e400}"#, "a", 2, "", 0, 1e300)]);
}

/// A JSON value can be a whole list or object, which replaces whatever was there; no other
/// format takes one.
#[test]
fn apply_json_lists() {
    let old = r#"{"version": 70, "input_config": [{"backend": "GamepadSDL2"}], "keep": {"x": 1}}"#;
    let mut left = BTreeMap::new();
    left.insert("up".to_string(), Value::Str("W".into()));
    left.insert("ok".to_string(), Value::Bool(true));
    let mut first = BTreeMap::new();
    first.insert("id".to_string(), Value::Str("0".into()));
    first.insert("version".to_string(), Value::Int(1));
    first.insert("left".to_string(), Value::Map(left));
    let list = Value::List(vec![Value::Map(first), Value::Map(BTreeMap::new())]);
    let mut deep = BTreeMap::new();
    deep.insert("b".to_string(), Value::Str("2".into()));
    deep.insert("a".to_string(), Value::Str("1".into()));
    let got = apply(
        "json",
        old.as_bytes(),
        &[
            e(&["input_config"], list),
            e(&["keep"], Value::List(vec![Value::Str("a".into()), Value::Float(1.5)])),
            e(&["new", "deep"], Value::Map(deep)),
        ],
    )
    .unwrap();
    let want = "{\n    \"version\": 70,\n    \"input_config\": [\n        {\n            \"id\": \"0\",\n            \"left\": {\n                \"ok\": true,\n                \"up\": \"W\"\n            },\n            \"version\": 1\n        },\n        {}\n    ],\n    \"keep\": [\n        \"a\",\n        1.5\n    ],\n    \"new\": {\n        \"deep\": {\n            \"a\": \"1\",\n            \"b\": \"2\"\n        }\n    }\n}\n";
    assert_eq!(String::from_utf8(got.clone()).unwrap(), want);
    // A later edit inside the list's object still lands.
    let mut a = BTreeMap::new();
    a.insert("a".to_string(), Value::Str("1".into()));
    apply("json", &got, &[e(&["new", "deep"], Value::Map(a)), e(&["new", "deep", "c"], "3")]).unwrap();
    for bad in [
        e(&["a"], Value::List(vec![Value::Float(f64::NAN)])),
        e(&["a"], Value::Map(BTreeMap::from([("x".to_string(), Value::List(vec![Value::Float(f64::INFINITY)]))]))),
    ] {
        assert!(apply("json", b"", std::slice::from_ref(&bad)).is_err(), "{:?} was written", bad.value);
    }
    for format in ["ini", "toml", "yaml", "xml"] {
        let r = apply(format, b"", &[e(&["a", "b"], Value::List(vec![Value::Str("x".into())]))]);
        assert!(r.is_err(), "{format} took a list");
    }
}

#[test]
fn go_number_helpers() {
    assert_eq!(parse_int_any_base("0x10"), Some(16));
    assert_eq!(parse_int_any_base("010"), Some(8));
    assert_eq!(parse_int_any_base("08"), None);
    assert_eq!(parse_int_any_base("-5"), Some(-5));
    assert_eq!(parse_int_any_base("9223372036854775808"), None);
    assert_eq!(parse_int_any_base("-9223372036854775808"), Some(i64::MIN));
    assert_eq!(parse_float("1e999"), None);
    assert_eq!(parse_float("+nan"), None);
    assert_eq!(parse_float(".5"), Some(0.5));
    assert_eq!(float_text(2.0), "2.0");
    assert_eq!(float_text(1e21), "1e+21");
    assert_eq!(float_text(123456789.0), "1.23456789e+08");
    assert_eq!(float_text(0.00001), "1e-05");
    assert_eq!(float_text(1234.5), "1234.5");
}

/// The bytes an edit doesn't touch come back exactly, whatever the file's encoding.
#[test]
fn bytes_that_are_not_changed_round_trip() {
    // Latin-1: stray bytes in a comment, a key and a value the edit leaves alone.
    let latin1: &[u8] = b"; caf\xe9 settings\r\n[Gr\xe4t]\r\nname=Ren\xe9e\r\nvolume=5\r\n";
    let got = apply("ini", latin1, &[e(&["Gr\u{e4}t", "volume"], 7i64)]);
    // The section's name has a stray byte, so an edit by its Latin-1 spelling doesn't find it and
    // adds a section of its own; the old bytes stay.
    let got = got.unwrap();
    assert!(got.starts_with(latin1), "{got:?}");
    let got = apply("ini", latin1, &[e(&["Audio", "volume"], 7i64)]).unwrap();
    assert!(got.starts_with(latin1), "{got:?}");
    assert!(got.ends_with(b"[Audio]\r\nvolume = 7\r\n"), "{got:?}");
    // A value with a stray byte is replaced: the rest is the same bytes, and the new text is UTF-8.
    let got = apply("ini", b"[a]\nname=Ren\xe9e\nx=1\n", &[e(&["a", "x"], "\u{4e16}")]).unwrap();
    assert_eq!(got, "[a]\nname=Ren".as_bytes().iter().copied().chain(*b"\xe9").chain(*b"e\nx = \xe4\xb8\x96\n").collect::<Vec<u8>>());
    // Read back, a stray byte is its Latin-1 letter.
    let en = entries("ini", latin1).unwrap();
    assert_eq!(en[0], Entry::new(&["Gr\u{e4}t", "name"], "Ren\u{e9}e"));
    // The same through every format.
    for (format, old) in [
        ("toml", &b"# caf\xe9\n[t]\nname = \"Ren\xe9e\"\nn = 1\n"[..]),
        ("yaml", &b"# caf\xe9\nt:\n  name: Ren\xe9e\n  n: 1\n"[..]),
        ("json", &b"{\"t\": {\"name\": \"Ren\xe9e\", \"n\": 1}}"[..]),
        ("xml", &b"<t><!-- caf\xe9 --><name>Ren\xe9e</name><n>1</n></t>"[..]),
    ] {
        let got = apply(format, old, &[e(&["t", "n"], 2i64)]).unwrap_or_else(|err| panic!("{format}: {err}"));
        let kept = old.iter().zip(&got).take_while(|(a, b)| a == b).count();
        assert!(got.windows(4).any(|w| w == b"Ren\xe9"), "{format}: {got:?}");
        // JSON is written out whole, as laid out by the writer; the others keep what they had.
        assert!(format == "json" || kept > 20, "{format}: only {kept} bytes kept: {got:?}");
        let en = entries(format, &got).unwrap();
        assert!(en.iter().any(|x| x.value == Value::from("Ren\u{e9}e")), "{format}: {en:?}");
    }
    // A file that already uses the stand-in characters can't be told from stray bytes.
    assert!(apply("ini", b"[a]\nk=\xef\x9f\xa9\xff\n", &[e(&["a", "x"], "1")]).is_err());
    assert!(apply("ini", b"[a]\nk=\xff\n", &[e(&["a", "x"], "\u{f7e9}")]).is_err());
}

/// A UTF-16 file keeps its byte order mark and byte order, and its own line ends.
#[test]
fn utf16_files_are_edited_as_utf16() {
    fn utf16(s: &str, be: bool) -> Vec<u8> {
        let mut out = if be { vec![0xfe, 0xff] } else { vec![0xff, 0xfe] };
        for u in s.encode_utf16() {
            out.extend_from_slice(&if be { u.to_be_bytes() } else { u.to_le_bytes() });
        }
        out
    }
    for be in [false, true] {
        let old = utf16("; caf\u{e9} \u{4e16}\r\n[a]\r\nname=Ren\u{e9}e\r\nx=1\r\n", be);
        let got = apply("ini", &old, &[e(&["a", "x"], 2i64), e(&["b", "y"], "\u{1f600}")]).unwrap();
        assert_eq!(
            got,
            utf16("; caf\u{e9} \u{4e16}\r\n[a]\r\nname=Ren\u{e9}e\r\nx = 2\r\n\r\n[b]\r\ny = \u{1f600}\r\n", be),
            "be={be}: {got:?}"
        );
        let en = entries("ini", &old).unwrap();
        assert_eq!(en, vec![Entry::new(&["a", "name"], "Ren\u{e9}e"), Entry::new(&["a", "x"], "1")]);
    }
    // A mark and nothing after it is an empty file; half a character is damage.
    assert_eq!(apply("ini", &[0xff, 0xfe], &[e(&["a", "b"], "1")]).unwrap(), utf16("[a]\nb = 1\n", false));
    assert!(apply("ini", &[0xff, 0xfe, 0x41], &[e(&["a", "b"], "1")]).is_err());
}
