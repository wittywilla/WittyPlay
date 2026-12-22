use super::*;
use serde_json::json;
use std::io::Write;
use std::time::{Duration, UNIX_EPOCH};

const EXAMPLE: &str = r#"{
  "wittyplay": 1,
  "name": "Living room",
  "default": {"picture": "case", "label": "boxart"},
  "consoles": {"snes": {"case": "cart-super"}, "ps1": {"picture": "fitted"}},
  "games": [
    {"match": {"file": "Made Up Quest (USA).sfc"}, "case": "generic-box", "label": "title"},
    {"match": {"title": "Another Game", "console": "ps1"}, "picture": "filled"}
  ]
}"#;

fn spec_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/specs")
}

fn parse(s: &str) -> Result<Doc, Error> {
    Doc::parse(s.as_bytes())
}

fn has(b: &[u8], s: &str) -> bool {
    String::from_utf8_lossy(b).contains(s)
}

/// A PNG with a valid header (and checksums) of the given size; the pixel data is not real, as
/// only the header is ever read.
fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut h = crc32fast::Hasher::new();
        h.update(kind);
        h.update(data);
        out.extend_from_slice(&h.finalize().to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &[0x78, 0x9c, 0x63, 0, 0, 0, 1, 0, 1]);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, b) in members {
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file(*name, opts).unwrap();
        zw.write_all(b).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn game_doc() -> Doc {
    let mut d = Doc {
        version: VERSION,
        language: "eng".into(),
        game: Some(About {
            details: Some(Details {
                title: "Made Up Quest".into(),
                console: "snes".into(),
                year: Some(1994),
                genres: vec!["Adventure".into()],
                languages: vec!["ger".into()],
                ..Details::default()
            }),
            identity: Some(Identity {
                file_name: "Made Up Quest (USA).sfc".into(),
                size: 1 << 20,
                crc32: "1a2b3c4d".into(),
                ..Identity::default()
            }),
            play: Some(Play {
                core: "snes9x".into(),
                aspect_ratio: "8:7".into(),
                core_options: [("snes9x_overclock".to_string(), "disabled".to_string())].into(),
                ..Play::default()
            }),
            cheats: vec![Cheat { label: "Infinite lives".into(), code: "7E0DBE:09".into(), ..Cheat::default() }],
            saves: Some(Saves { kind: "battery".into(), ..Saves::default() }),
            ..About::default()
        }),
        ..Doc::default()
    };
    d.set_image("boxfront", &png_bytes(40, 56)).unwrap();
    d.add_screenshot(&png_bytes(32, 28)).unwrap();
    d
}

#[test]
fn parse_example() {
    let d = parse(EXAMPLE).unwrap();
    assert!(d.version == 1 && d.name == "Living room" && d.default.as_ref().unwrap().picture == "case");
    assert_eq!(d.consoles["snes"].case, "cart-super");
    assert_eq!(d.games.len(), 2);
    let got = d.for_game(0, "snes", "made up quest (usa).SFC", "Made Up Quest");
    assert!(got.picture == "case" && got.case == "generic-box" && got.label == "title", "{got:?}");
    let got = d.for_game(0, "snes", "Other.sfc", "Other");
    assert!(got.case == "cart-super" && got.picture == "case", "{got:?}");
    assert_eq!(d.for_game(0, "ps1", "x.cue", "Another Game").picture, "filled");
    // The title alone, on the wrong console, is another game.
    assert_eq!(d.for_game(0, "n64", "x.z64", "Another Game").picture, "case");
}

/// What a reader doesn't know comes out of a write as it went in, at every level.
#[test]
fn unknown_fields_kept() {
    let input = r#"{"wittyplay":1,"future":{"a":[1,2]},"default":{"picture":"fitted","sparkle":true},
	  "consoles":{"nes":{"case":"cart-nes","glow":"blue"}},
	  "games":[{"match":{"item":7,"crc":"abcd1234"},"label":"logo","note":"kept"}]}"#;
    let d = parse(input).unwrap();
    let out = d.encode().unwrap();
    for want in [r#""future""#, r#""sparkle": true"#, r#""glow": "blue""#, r#""crc": "abcd1234""#, r#""note": "kept""#] {
        assert!(has(&out, want), "lost {want} in\n{}", String::from_utf8_lossy(&out));
    }
    assert!(out.starts_with(b"{\n  \"wittyplay\": 1,"), "the version comes first");
    let again = Doc::parse(&out).unwrap();
    assert_eq!(out, again.encode().unwrap(), "a second round trip changed it");
}

#[test]
fn refused() {
    let long = format!(r#"{{"wittyplay":1,"name":"{}"}}"#, "x".repeat(MAX_NAME + 1));
    let cases: Vec<(&str, String)> = vec![
        ("not json", "wittyplay: 1".into()),
        ("array", "[1]".into()),
        ("no version", r#"{"default":{}}"#.into()),
        ("version zero", r#"{"wittyplay":0}"#.into()),
        ("version string", r#"{"wittyplay":"1"}"#.into()),
        ("version fraction", r#"{"wittyplay":1.5}"#.into()),
        ("bad picture", r#"{"wittyplay":1,"default":{"picture":"stretched"}}"#.into()),
        ("bad label", r#"{"wittyplay":1,"default":{"label":"photo"}}"#.into()),
        ("bad case", r#"{"wittyplay":1,"default":{"case":"../../etc"}}"#.into()),
        ("bad console", r#"{"wittyplay":1,"consoles":{"Not A Console":{}}}"#.into()),
        ("empty match", r#"{"wittyplay":1,"games":[{"match":{},"picture":"case"}]}"#.into()),
        ("no match", r#"{"wittyplay":1,"games":[{"picture":"case"}]}"#.into()),
        ("file with folder", r#"{"wittyplay":1,"games":[{"match":{"file":"../x.sfc"}}]}"#.into()),
        ("negative item", r#"{"wittyplay":1,"games":[{"match":{"item":-3}}]}"#.into()),
        ("wrong type", r#"{"wittyplay":1,"consoles":[]}"#.into()),
        ("long name", long),
        ("bad cases", r#"{"wittyplay":1,"default":{"cases":{"cd":"../x"}}}"#.into()),
        ("cases not object", r#"{"wittyplay":1,"default":{"cases":["cd"]}}"#.into()),
    ];
    for (name, input) in &cases {
        assert!(parse(input).is_err(), "{name}: accepted {input}");
    }
    let d = parse(r#"{"wittyplay":3}"#).expect("a newer version is read");
    assert!(d.newer(), "a newer version is flagged");
    assert!(parse(r#"{"wittyplay":0}"#).is_err());
    let big = format!(r#"{{"wittyplay":1,"pad":"{}"}}"#, "x".repeat(MAX_SIZE));
    assert_eq!(parse(&big).unwrap_err(), Error::TooBig);
    assert_eq!(Doc::read(&mut big.as_bytes()).unwrap_err(), Error::TooBig);
    let mut many = String::from(r#"{"wittyplay":1,"games":["#);
    for i in 0..=MAX_GAMES {
        if i > 0 {
            many.push(',');
        }
        many.push_str(r#"{"match":{"item":1}}"#);
    }
    many.push_str("]}");
    assert!(parse(&many).is_err(), "too many games accepted");
}

/// A case style a newer program draws is kept and refused by no one.
#[test]
fn unknown_case_kept() {
    let d = parse(r#"{"wittyplay":1,"default":{"case":"cart-hologram"}}"#).unwrap();
    assert!(d.default.unwrap().case == "cart-hologram" && !known_case("cart-hologram") && known_case("cart-nes"));
}

#[test]
fn bom() {
    parse("\u{feff}{\"wittyplay\":1}").unwrap();
}

/// The spec's example and its schema's case list say what this package says.
#[test]
fn spec_agrees() {
    let dir = spec_dir();
    let schema: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("wittyplay.schema.json")).unwrap()).unwrap();
    let look = &schema["$defs"]["look"]["properties"];
    let strs = |v: &serde_json::Value| v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>().join(",");
    assert_eq!(strs(&look["picture"]["enum"]), "fitted,filled,case");
    assert_eq!(strs(&look["label"]["enum"]), "boxart,logo,title");
    assert_eq!(strs(&look["case"]["examples"]), format!("auto,{}", CASE_STYLES.join(",")));
    assert_eq!(strs(&look["cases"]["propertyNames"]["examples"]), MEDIA.join(","));
    let spec = std::fs::read_to_string(dir.join("wittyplay-file.md")).unwrap();
    let start = spec.find("```json\n").expect("the spec has an example") + 8;
    let end = spec[start..].find("```").unwrap();
    Doc::parse(&spec.as_bytes()[start..start + end]).expect("the spec's example reads");
}

/// A style per medium: kept through a read and a write, and a game's level over the console's.
#[test]
fn cases_per_medium() {
    let d = parse(
        r#"{"wittyplay":1,"default":{"cases":{"cd":"disc-bare","dvd":"case-keep-angled"}},"consoles":{"ps1":{"cases":{"cd":"case-keep"}}}}"#,
    )
    .unwrap();
    let got = d.for_game(0, "ps1", "x.cue", "X");
    assert!(got.cases["cd"] == "case-keep" && got.cases["dvd"] == "case-keep-angled", "{:?}", got.cases);
    assert!(has(&d.encode().unwrap(), r#""disc-bare""#));
}

/// A game's own file goes through an archive and comes back the same, pictures and all, and the
/// same content gives the same bytes.
#[test]
fn archive_round_trip() {
    let mut d = game_doc();
    d.stamp("Tester", "WittyPlay", "test", UNIX_EPOCH + Duration::from_secs(1_795_032_000));
    let b = d.encode_archive().unwrap();
    assert!(is_archive(&b));
    let mut got = Doc::parse(&b).unwrap();
    let g = got.game.as_ref().unwrap();
    assert!(g.details.as_ref().unwrap().title == "Made Up Quest" && g.artwork.first("boxfront") == "images/boxfront.png");
    assert_eq!(got.files.len(), 2);
    assert!(got.language == "en" && g.details.as_ref().unwrap().languages[0] == "de", "tags are written in their usual form");
    assert!(!g.cheats[0].id.is_empty(), "a cheat gets an id");
    assert_eq!(b, got.encode_archive().unwrap(), "the same content wrote different bytes");
    let (man, _) = archive::read_archive(&b).unwrap();
    assert!(man.starts_with(b"{\n  \"wittyplay\": 2,"));
    let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&b)).unwrap();
    let f = zr.by_index(0).unwrap();
    assert!(f.name().unwrap() == MANIFEST_NAME && f.compression() == zip::CompressionMethod::Stored, "manifest.json comes first, stored");
}

/// Without parts version 2 added, a file is written as version 1.
#[test]
fn lowest_version_written() {
    let mut d = parse(r#"{"wittyplay":1,"default":{"picture":"case"}}"#).unwrap();
    assert!(has(&d.encode().unwrap(), r#""wittyplay": 1"#));
    d.controls = Some(Controls {
        default: Some(ControlSet { turbo: Some(Turbo { rate: 10.0, ..Turbo::default() }), ..ControlSet::default() }),
        ..Controls::default()
    });
    let out = d.encode().unwrap();
    assert!(has(&out, r#""wittyplay": 2"#), "controls need version 2");
    Doc::parse(&out).unwrap();
}

/// A writer never lowers a file's version.
#[test]
fn version_never_lowered() {
    let d = parse(r#"{"wittyplay":2,"default":{"picture":"case"}}"#).unwrap();
    assert!(has(&d.encode().unwrap(), r#""wittyplay": 2"#));
}

/// A newer file is read for what this version knows; what it doesn't is kept and the version stays.
#[test]
fn newer_file_kept() {
    let pic = png_bytes(4, 4);
    let manifest = |v: u32| {
        format!(
            r#"{{"wittyplay":{v},"shiny":{{"a":1}},
			"game":{{"details":{{"title":"Later Quest","sparkle":true}},
				"artwork":{{"boxfront":"images/boxfront.png","hologram":"images/hologram.png"}}}},
			"controls":{{"default":{{"players":[{{"player":1,"device":"wand","gamepad":{{"a":"button:0","grip":"button:9"}}}}],
				"hotkeys":{{"actions":{{"teleport":{{"keyboard":"F9"}}}}}}}}}}}}"#
        )
    };
    let m3 = manifest(3);
    let mut d =
        Doc::parse(&zip_of(&[("manifest.json", m3.as_bytes()), ("images/boxfront.png", &pic), ("images/hologram.png", &pic)])).unwrap();
    assert!(d.newer());
    let g = d.game.as_ref().unwrap();
    assert!(g.details.as_ref().unwrap().title == "Later Quest" && g.artwork.first("boxfront") == "images/boxfront.png");
    d.validate().expect("a newer file's own values are refused");
    let out = d.encode_any().unwrap();
    let back = Doc::parse(&out).unwrap();
    let m = serde_json::to_string(&back).unwrap();
    for want in [r#""wittyplay":3"#, r#""shiny""#, r#""sparkle""#, r#""hologram""#, r#""wand""#, r#""grip""#, r#""teleport""#] {
        assert!(m.contains(want), "{want} lost:\n{m}");
    }
    assert_eq!(back.files.len(), 2);
    // The same values in a version 2 file are refused.
    let m2 = manifest(2);
    let d = Doc::parse(&zip_of(&[("manifest.json", m2.as_bytes()), ("images/boxfront.png", &pic), ("images/hologram.png", &pic)]));
    match d {
        Ok(d) => match d.validate() {
            Err(Error::Problems(p)) if p.len() >= 4 => {}
            e => panic!("version 2 with unknown values: {e:?}"),
        },
        Err(Error::Problems(p)) => assert!(p.len() >= 4, "{p:?}"),
        Err(e) => panic!("{e}"),
    }
}

/// A role holds one picture or a list, the first shown; one is still written as a plain name.
#[test]
fn several_pictures_a_role() {
    let pic = png_bytes(4, 4);
    let mut d = Doc { version: VERSION, ..Doc::default() };
    d.set_image("boxfront", &pic).unwrap();
    assert!(serde_json::to_string(&d).unwrap().contains(r#""boxfront":"images/boxfront.png""#));
    let n2 = d.add_image("boxfront", &pic).unwrap();
    let n3 = d.add_image("boxfront", &pic).unwrap();
    assert!(n2 == "images/boxfront-2.png" && n3 == "images/boxfront-3.png", "names {n2} {n3}");
    assert!(d.show_first("boxfront", &n3) && d.game.as_ref().unwrap().artwork.first("boxfront") == n3);
    d.set_image("boxfront", &pic).unwrap();
    // Setting replaces the one shown (boxfront-3) and keeps the others.
    let got = d.game.as_ref().unwrap().artwork["boxfront"].0.clone();
    assert!(
        got.len() == 3 && got[0] == "images/boxfront-4.png" && got[1] == "images/boxfront.png" && !d.files.contains_key(&n3),
        "{got:?}"
    );
    assert!(d.remove_image("boxfront", &n2) && d.game.as_ref().unwrap().artwork["boxfront"].len() == 2);
    let out = d.encode_any().unwrap();
    let back = Doc::parse(&out).unwrap();
    let (a, b) = (&back.game.as_ref().unwrap().artwork, &d.game.as_ref().unwrap().artwork);
    assert!(a["boxfront"].len() == 2 && a.first("boxfront") == b.first("boxfront"));
    for _ in 0..MAX_PICTURES_PER_ROLE {
        let _ = d.add_image("fanart", &pic);
    }
    assert!(d.add_image("fanart", &pic).is_err(), "more than {MAX_PICTURES_PER_ROLE} pictures added");
    d.game.as_mut().unwrap().artwork.0.insert("logo".into(), Pictures(vec!["images/boxfront.png".into(), "images/boxfront.png".into()]));
    match d.validate() {
        Err(e @ Error::Problems(_)) => assert!(e.to_string().contains("twice"), "{e}"),
        e => panic!("a name twice: {e:?}"),
    }
    assert!(serde_json::from_str::<Pictures>(r#"{"x":3}"#).is_err(), "a number taken as pictures");
}

/// What a reader doesn't know, inside the parts version 2 added, comes out of a write as it went in.
#[test]
fn v2_unknown_kept() {
    let input = r#"{"wittyplay":2,"game":{"details":{"title":"X","sparkle":1},"identity":{"crc32":"00000000","future":"yes"},
	  "play":{"core":"c","glow":[1]},"cheats":[{"label":"l","code":"AB","why":"k"}],"x-own":{"a":1}},
	  "controls":{"default":{"players":[{"player":1,"keyboard":{"a":"KeyX"},"chord":true}],"vibe":2},"later":3},
	  "authorship":{"author":"me","mood":"good"}}"#;
    let out = parse(input).unwrap().encode().unwrap();
    for want in [
        r#""sparkle": 1"#,
        r#""future": "yes""#,
        r#""glow""#,
        r#""why": "k""#,
        r#""x-own""#,
        r#""chord": true"#,
        r#""vibe": 2"#,
        r#""later": 3"#,
        r#""mood": "good""#,
    ] {
        assert!(has(&out, want), "lost {want} in\n{}", String::from_utf8_lossy(&out));
    }
}

fn problems_of(input: &str) -> Vec<Problem> {
    match parse(input) {
        Err(Error::Problems(p)) => p,
        e => panic!("want a list of problems for {input}, got {e:?}"),
    }
}

/// Every problem in the parts version 2 added is found at once, each with where it is.
#[test]
fn v2_refused() {
    let ps = problems_of(
        r#"{"wittyplay":2,"game":{"details":{"year":12,"console":"Bad Console"},"identity":{"crc32":"xyz","fileName":"../a"},
	  "artwork":{"boxfront":"https://example.org/a.png","poster":"images/a.png"},"screenshots":["../x.png"],
	  "play":{"rotation":45,"aspectRatio":"wide"},"cheats":[{"label":"l","code":"rm -rf /"}],"saves":{"kind":"cloud"}},
	  "controls":{"default":{"players":[{"player":9,"gamepad":{"a":"button:99"},"keyboard":{"fly":"KeyF"},"mouse":{"aim":"gun"}}],
	  "hotkeys":{"actions":{"hack":{"keyboard":"F1"},"saveState":{"keyboard":"Hyper+F2"}}},"turbo":{"rate":100}}},
	  "language":"klingonese","translations":{"xx-!!":{}}}"#,
    );
    let all = format!(" {} ", ps.iter().map(|p| p.where_.clone()).collect::<Vec<_>>().join(" "));
    for want in [
        "game.details.year",
        "game.details.console",
        "game.identity.crc32",
        "game.identity.fileName",
        "game.artwork.boxfront",
        "game.artwork.poster",
        "game.screenshots[0]",
        "game.play.rotation",
        "game.play.aspectRatio",
        "game.cheats[0].code",
        "game.saves.kind",
        "controls.default.players[0].player",
        "controls.default.players[0].gamepad.a",
        "controls.default.players[0].keyboard.fly",
        "controls.default.players[0].mouse.aim",
        "controls.default.hotkeys.actions.hack",
        "controls.default.hotkeys.actions.saveState.keyboard",
        "controls.default.turbo.rate",
        "language",
        "translations.xx-!!",
    ] {
        assert!(all.contains(&format!(" {want} ")), "no problem at {want}; found {all}");
    }
    let e = parse(r#"{"wittyplay":2,"game":{"details":{"year":"soon"}}}"#).unwrap_err();
    assert!(e.to_string().contains("year has the wrong kind"), "a wrong kind of value says where: {e}");
    let deep = format!(r#"{{"wittyplay":2,"game":{}1{}"#, r#"{"a":"#.repeat(30), "}".repeat(31));
    assert!(parse(&deep).is_err(), "deep nesting accepted");
}

/// An archive is refused whole for any of the ways one could be used to do harm.
#[test]
fn archive_refused() {
    let man: &[u8] = br#"{"wittyplay":2}"#;
    let pic = png_bytes(4, 4);
    let zeros = vec![0u8; 3 << 20];
    let big: Vec<u8> = b"ab".repeat(MAX_OTHER);
    let names: Vec<String> = (0..MAX_MEMBERS).map(|i| format!("x/{i}.txt")).collect();
    let mut many: Vec<(&str, &[u8])> = vec![(MANIFEST_NAME, man)];
    many.extend(names.iter().map(|n| (n.as_str(), &b"x"[..])));
    let missing: &[u8] = br#"{"wittyplay":2,"game":{"artwork":{"logo":"images/logo.png"}}}"#;
    let mut not_zip = b"PK\x03\x04".to_vec();
    not_zip.extend_from_slice(&[1; 100]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("climbs out", zip_of(&[(MANIFEST_NAME, man), ("../evil.png", &pic)])),
        ("absolute", zip_of(&[(MANIFEST_NAME, man), ("/etc/evil.png", &pic)])),
        ("backslash", zip_of(&[(MANIFEST_NAME, man), ("images\\a.png", &pic)])),
        ("no manifest", zip_of(&[("images/a.png", &pic)])),
        ("twice", zip_of(&[(MANIFEST_NAME, man), ("images/a.png", &pic), ("IMAGES/A.png", &pic)])),
        ("wrong type", zip_of(&[(MANIFEST_NAME, man), ("images/a.jpg", &pic)])),
        ("not a picture", zip_of(&[(MANIFEST_NAME, man), ("images/a.png", b"<script>")])),
        ("script", zip_of(&[(MANIFEST_NAME, man), ("images/a.svg", b"<svg/>")])),
        ("bad manifest", zip_of(&[(MANIFEST_NAME, b"[1]")])),
        ("names a missing", zip_of(&[(MANIFEST_NAME, missing)])),
        ("bomb", zip_of(&[(MANIFEST_NAME, man), ("notes/big.txt", &zeros)])),
        ("too big member", zip_of(&[(MANIFEST_NAME, man), ("other.bin", &big)])),
        ("too many", zip_of(&many)),
        ("not a zip", not_zip),
    ];
    for (name, b) in &cases {
        assert!(Doc::parse(b).is_err(), "{name}: accepted");
    }
    let d = Doc::parse(&zip_of(&[(MANIFEST_NAME, man), ("notes/readme.txt", b"hi")])).expect("other members are kept");
    assert_eq!(d.files["notes/readme.txt"], b"hi");
}

#[test]
fn controls_for_console() {
    let d = parse(
        r#"{"wittyplay":2,"controls":{
	  "default":{"players":[{"player":1,"keyboard":{"a":"KeyX","b":"KeyZ"},"gamepad":{"a":"button:1"}}],
	    "hotkeys":{"enable":{"gamepad":"button:8"},"actions":{"saveState":{"keyboard":"F2"},"menu":{"keyboard":"Escape"}}},"turbo":{"rate":10}},
	  "consoles":{"n64":{"players":[{"player":1,"keyboard":{"a":"KeyC"},"mouse":{"aim":"lstick"}},{"player":2,"device":"none"}],
	    "hotkeys":{"actions":{"saveState":{"keyboard":"F5","gamepad":"button:8+button:5"}}},"analog":{"deadzone":0.2}}}}}"#,
    )
    .unwrap();
    let c = d.controls.as_ref().unwrap();
    let s = c.for_console("n64");
    let p1 = s.player(1).expect("player 1");
    assert!(
        p1.keyboard["a"] == "KeyC" && p1.keyboard["b"] == "KeyZ" && p1.gamepad["a"] == "button:1" && p1.mouse["aim"] == "lstick",
        "{p1:?}"
    );
    assert_eq!(s.player(2).expect("player 2 is the console's").device, "none");
    let h = s.hotkeys.as_ref().unwrap();
    assert!(h.actions["saveState"].keyboard == "F5" && h.actions["menu"].keyboard == "Escape" && h.enable.is_some(), "{h:?}");
    assert!(s.turbo.as_ref().unwrap().rate == 10.0 && s.analog.as_ref().unwrap().deadzone == Some(0.2));
    assert_eq!(c.for_console("snes").player(1).unwrap().keyboard["a"], "KeyX", "another console takes the default");
}

#[test]
fn gamepad_bindings() {
    for s in ["button:0", "axis:1-", "axis:5+", "axis:2+@-1", "hat:0:up", "hat:3:left"] {
        let b = parse_gamepad(s).unwrap_or_else(|| panic!("{s} not read"));
        assert_eq!(b.to_string(), s);
    }
    for s in ["button:64", "axis:1", "hat:0:north", "button:-1", "key:A", ""] {
        assert!(parse_gamepad(s).is_none(), "{s} accepted");
    }
    assert!(
        target_id("b") == 0
            && target_id("a") == 8
            && target_id("lstick-left") == 16
            && target_id("rstick-down") == 23
            && target_id("z") == -1
    );
}

#[test]
fn localize() {
    let mut d = parse(
        r#"{"wittyplay":2,"language":"en","game":{"details":{"title":"Made Up Quest","overview":"An adventure."},
	  "cheats":[{"id":"c1","label":"Infinite lives","code":"AB"}],"notes":"n"},
	  "translations":{"ger":{"details":{"overview":"Ein Abenteuer."},"cheats":{"c1":"Unendliche Leben"}},"pt_br":{"notes":"nota"}}}"#,
    )
    .unwrap();
    let g = d.localize("de-AT").unwrap();
    let det = g.details.as_ref().unwrap();
    assert!(det.overview == "Ein Abenteuer." && det.title == "Made Up Quest" && g.cheats[0].label == "Unendliche Leben", "{det:?}");
    assert_eq!(d.game.as_ref().unwrap().details.as_ref().unwrap().overview, "An adventure.", "localizing changed the file");
    assert_eq!(d.localize("fr").unwrap().details.unwrap().overview, "An adventure.", "no French: its own text");
    d.tidy();
    assert!(d.translations.contains_key("de") && d.translations.contains_key("pt-BR"), "{:?}", d.translations.keys());
    assert!(
        parse(r#"{"wittyplay":2,"translations":{"de":{"cheats":{"nope":"x"}}}}"#).is_err(),
        "a translation of a cheat that isn't there"
    );
}

#[test]
fn identity() {
    let id = Identity { size: 4, crc32: "AABBCCDD".into(), md5: "0123456789abcdef0123456789abcdef".into(), ..Identity::default() };
    let f = |size, crc: &str, more: &[&str]| Facts {
        size,
        crc32: crc.into(),
        more_crc32: more.iter().map(|s| s.to_string()).collect(),
        ..Facts::default()
    };
    assert_eq!(compare(Some(&id), &f(4, "aabbccdd", &[])), Verdict::Same);
    assert_eq!(compare(Some(&id), &f(5, "", &[])), Verdict::Other);
    assert_eq!(compare(Some(&id), &f(4, "00000000", &[])), Verdict::Other);
    assert_eq!(compare(Some(&id), &f(4, "", &[])), Verdict::Unknown);
    assert_eq!(compare(Some(&id), &f(16, "", &["aabbccdd"])), Verdict::Same, "a header left out");
    assert_eq!(compare(None, &Facts::default()), Verdict::Unknown);
    let mut sums = Sums::new(&["crc32", "md5", "sha1"]);
    sums.update(b"ga");
    sums.update(b"me");
    let got = sums.finish("Game (USA).sfc");
    assert_eq!(got.crc32, format!("{:08x}", crc32fast::hash(b"game")));
    assert!(got.md5.len() == 32 && got.sha1.len() == 40 && got.size == 4 && got.name == "Game (USA).sfc", "{got:?}");
    let id = Identity { size: got.size, crc32: got.crc32.clone(), md5: got.md5.clone(), sha1: got.sha1.clone(), ..Identity::default() };
    assert_eq!(compare(Some(&id), &got), Verdict::Same, "a file is its own dump");
    let some = Sums::new(&["md5"]).finish("x");
    assert!(some.crc32.is_empty() && some.sha1.is_empty() && some.md5.len() == 32);
}

/// The spec's example of a game's own file reads.
#[test]
fn spec_game_example() {
    let spec = std::fs::read_to_string(spec_dir().join("wittyplay-file.md")).unwrap();
    let ex = spec
        .split("```json\n")
        .skip(1)
        .map(|p| &p[..p.find("```").unwrap()])
        .find(|p| p.contains(r#""details""#))
        .expect("the spec has a game example");
    serde_json::from_str::<serde_json::Value>(ex).unwrap();
    let pic = png_bytes(8, 8);
    let b = zip_of(&[
        (MANIFEST_NAME, ex.as_bytes()),
        ("images/boxfront.png", &pic),
        ("images/boxfront-2.png", &pic),
        ("images/screenshots/01.png", &pic),
    ]);
    let d = Doc::parse(&b).unwrap_or_else(|e| panic!("the spec's game example doesn't read: {e}"));
    let g = d.game.as_ref().unwrap();
    assert!(g.details.as_ref().unwrap().title == "Made Up Quest" && g.artwork["boxfront"].len() == 2);
    assert_eq!(d.controls.as_ref().unwrap().for_console("snes").player(1).unwrap().keyboard["a"], "KeyX");
}

#[test]
fn image_headers() {
    assert_eq!(image_type(&png_bytes(3, 3)), ".png");
    assert!(check_image("a.png", &png_bytes(MAX_PIXELS + 1, 2)).is_err());
    assert!(check_image("a.jpg", &png_bytes(2, 2)).is_err(), "the name says jpeg but it is png");
    // A JPEG header: SOI, SOF0 for 16x8 with 3 components.
    let jpg = [0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 8, 0, 16, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1];
    assert_eq!(image_type(&jpg), ".jpg");
    // A lossless WebP header, 10x20.
    let v: u32 = 9 | (19 << 14);
    let mut chunk = vec![0x2f];
    chunk.extend_from_slice(&v.to_le_bytes());
    let mut webp = b"RIFF".to_vec();
    webp.extend_from_slice(&(4 + 8 + chunk.len() as u32 + 1).to_le_bytes());
    webp.extend_from_slice(b"WEBPVP8L");
    webp.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
    webp.extend_from_slice(&chunk);
    webp.push(0);
    assert_eq!(image_type(&webp), ".webp");
}

// ---- fixed mutations: any bytes are read without a fault ----

fn mutations(seed: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![seed.to_vec(), Vec::new()];
    let step = (seed.len() / 200).max(1);
    for cut in (0..seed.len()).step_by(step) {
        out.push(seed[..cut].to_vec());
    }
    for pos in (0..seed.len()).step_by(step) {
        for bit in [0x01u8, 0x80, 0xff] {
            let mut m = seed.to_vec();
            m[pos] ^= bit;
            out.push(m);
        }
    }
    out
}

/// Reading a shared file never panics, and what is taken holds up.
#[test]
fn fuzz_parse_fixed_mutations() {
    let mut seeds: Vec<Vec<u8>> = vec![
        EXAMPLE.as_bytes().to_vec(),
        br#"{"wittyplay":1,"default":{"picture":"case","case":"generic-box"}}"#.to_vec(),
        b"PK\x03\x04garbage".to_vec(),
        zip_of(&[("../escape.json", EXAMPLE.as_bytes()), ("images/a.png", EXAMPLE.as_bytes()), (MANIFEST_NAME, EXAMPLE.as_bytes())]),
    ];
    seeds.push(game_doc().encode_archive().unwrap());
    for seed in &seeds {
        for b in mutations(seed) {
            let Ok(mut d) = Doc::parse(&b) else { continue };
            d.validate().expect("taken, then invalid");
            let mut total = 0;
            for (name, data) in &d.files {
                assert!(valid_member_name(name) && !name.contains(".."), "kept a member named {name:?}");
                total += data.len();
            }
            assert!(total <= MAX_UNPACKED);
            if let Err(e) = d.encode_any() {
                assert!(!d.files.is_empty(), "a file that was taken can't be written back: {e}");
            }
        }
    }
}

#[test]
fn fuzz_valid_member_name_fixed_inputs() {
    for s in
        ["images/a.png", "../a", "a/../../b", "/etc/passwd", "C:\\x", "images/./a", "a//b", "a/b/c/d/e", "", "a b", ".hidden", "_x", "a:b"]
    {
        if !valid_member_name(s) {
            continue;
        }
        assert!(!s.starts_with('/') && !s.contains('\\') && !s.contains("..") && !s.contains("//") && !s.contains(':'), "{s:?}");
        for part in s.split('/') {
            assert!(!part.is_empty() && part != ".", "{s:?}");
        }
    }
}

#[test]
fn fuzz_parse_gamepad_fixed_inputs() {
    for s in ["a", "lb+rb", "dpad-up", "", "x+y+z+", "axis:", "axis:1+@", "hat:1:", "button:9999999999999999999999"] {
        let _ = parse_gamepad(s);
    }
}

#[test]
fn json_shape() {
    let d = parse(EXAMPLE).unwrap();
    assert_eq!(d.to_value()["games"][0]["match"], json!({"file": "Made Up Quest (USA).sfc"}));
}
