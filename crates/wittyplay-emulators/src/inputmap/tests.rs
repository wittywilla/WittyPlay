// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::collections::{BTreeMap, BTreeSet};

use wittyplay_inputagent::{BUTTONS, default_keys};

use super::hostkeys::{self, QT_HELP};
use super::table::{EMULATORS, LICHII_MAPPINGS, pcsx2_key, rpcs3_key, ryujinx, ryujinx_names};
use super::*;
use crate::configfile::{self, Edit};

/// The agent's own default key map, so a change there that this package can't map fails here.
fn defaults() -> KeyMap {
    default_keys()
}

fn one(p: usize, button: &str, key: &str) -> KeyMap {
    let mut km: KeyMap = Default::default();
    km[p].insert(button.into(), key.into());
    km
}

fn s(v: &str) -> Value {
    Value::Str(v.into())
}

fn target(file: &str, format: &str, path: &[&str], value: Value) -> Target {
    Target { file: file.into(), format: format.into(), path: path.iter().map(|p| (*p).into()).collect(), value }
}

/// Counts what a set of targets writes, a whole file by its lines and a list or an object by its
/// values. A value that binds nothing (Lichii's "[empty]", Ryujinx's "Unbound") doesn't count.
fn bindings(ts: &[Target]) -> usize {
    ts.iter()
        .map(|t| match (&t.path.is_empty(), &t.value) {
            (true, Value::Str(text)) => text.matches("<entry>").count(),
            _ => values(&t.value),
        })
        .sum()
}

fn values(v: &Value) -> usize {
    match v {
        Value::List(l) => l.iter().map(values).sum(),
        Value::Map(m) => m.values().map(values).sum(),
        Value::Str(t) if t.is_empty() || t == "[empty]" || t == "Unbound" => 0,
        _ => 1,
    }
}

#[test]
fn default_keys_map_everywhere() {
    for (name, e) in EMULATORS.iter() {
        for goos in e.oses {
            targets(name, goos, &defaults()).unwrap_or_else(|err| panic!("{name}/{goos}: {err}"));
            // Each button of each player must add something of its own to what's written.
            let base = targets(name, goos, &one(0, "b", "")).unwrap();
            for p in 0..e.players {
                for b in &e.buttons {
                    let Some(key) = defaults()[p].get(*b).cloned() else { continue }; // the defaults give players 3 and 4 no right stick
                    let got = targets(name, goos, &one(p, b, &key)).unwrap();
                    assert!(bindings(&got) > bindings(&base), "{name}/{goos}: player {}'s {b} ({key}) isn't bound", p + 1);
                }
            }
        }
    }
}

#[test]
fn the_players_each_emulator_has() {
    let want = [
        ("pcsx2", 4),
        ("dolphin", 4),
        ("flycast", 4),
        ("rpcs3", 2),
        ("ppsspp", 1),
        ("melonds", 1),
        ("xemu", 1),
        ("cemu", 1),
        ("duckstation", 0),
        ("ryujinx", 3),
        ("lichii", 2),
    ];
    for (emu, n) in want {
        assert_eq!(players(emu), n, "players({emu:?})");
        assert_eq!(supported(emu), n > 0, "supported({emu:?})");
    }
}

#[test]
fn refusals() {
    let mut dup = one(0, "b", "z");
    dup[1].insert("a".into(), "z".into());
    // On Linux RPCS3 reads KP_2 as 2 (it drops the keypad modifier); on Windows it doesn't.
    let mut kp = one(0, "b", "KP_2");
    kp[1].insert("b".into(), "2".into());
    let mut enter = one(0, "start", "Return");
    enter[0].insert("select".into(), "KP_Enter".into());
    let cases: Vec<(&str, &str, KeyMap, &str)> = vec![
        ("rpcs3", "darwin", defaults(), "weren't verified"),
        ("nonesuch", "linux", defaults(), "no key mapping"),
        ("pcsx2", "linux", one(0, "b", "exclam"), "can be mapped"),
        ("pcsx2", "plan9", defaults(), "weren't verified"),
        ("flycast", "linux", dup, "same key"),
        ("rpcs3", "linux", kp.clone(), "same key"),
        // Lichii drops the keypad modifier on every OS.
        ("lichii", "windows", kp.clone(), "same key"),
        // Avalonia's Enter and Return are one key, so the keypad's Enter is Return to Ryujinx.
        ("ryujinx", "linux", enter.clone(), "same key"),
        // PPSSPP's Windows frontend sees the keypad's Enter as Enter.
        ("ppsspp", "windows", enter, "same key"),
    ];
    for (emu, goos, keys, want) in cases {
        let err = targets(emu, goos, &keys).expect_err(&format!("{emu} on {goos}")).to_string();
        assert!(err.contains(want), "{emu} on {goos}: err = {err}, want {want:?}");
    }
    targets("rpcs3", "windows", &kp).expect("rpcs3 on windows");
}

/// Values checked against each emulator's source; the files are cited in the emulators' notes.
#[test]
fn spot_checks() {
    const PCSX2: &str = "PCSX2/inis/PCSX2.ini";
    const GC: &str = "Config/GCPadNew.ini";
    const WII: &str = "Config/WiimoteNew.ini";
    const PPSSPP: &str = "PSP/SYSTEM/controls.ini";
    const RPCS3: &str = "input_configs/global/Default.yml";
    let ini = |f: &str, p: &[&str], v: &str| target(f, "ini", p, s(v));
    let cases: Vec<(&str, &str, Target)> = vec![
        // pcsx2-qt/QtKeyCodes.cpp: Qt::Key_Z is "Z"; keypad keys take "Numpad".
        ("pcsx2", "linux", ini(PCSX2, &["Pad1", "Cross"], "Keyboard/Z")),
        ("pcsx2", "windows", ini(PCSX2, &["Pad2", "Cross"], "Keyboard/Numpad2")),
        ("pcsx2", "linux", ini(PCSX2, &["Pad2", "Select"], "Keyboard/NumpadMinus")),
        ("pcsx2", "linux", ini(PCSX2, &["Pad2", "Type"], "DualShock2")),
        ("pcsx2", "darwin", ini(PCSX2, &["Pad2", "RLeft"], "Keyboard/Help")),
        ("pcsx2", "darwin", ini(PCSX2, &["Pad1", "Up"], "Keyboard/Up")),
        // XInput2.cpp names a key by its level-0 keysym: the keypad's 2 is KP_Down.
        ("dolphin", "linux", ini(GC, &["GCPad2", "Buttons/A"], "`KP_Down`")),
        ("dolphin", "linux", ini(GC, &["GCPad1", "Device"], "XInput2/0/Virtual core pointer")),
        ("dolphin", "linux", ini(GC, &["GCPad1", "Buttons/A"], "`Z`")),
        ("dolphin", "linux", ini(GC, &["GCPad2", "D-Pad/Right"], "`Next`")),
        ("dolphin", "darwin", ini(GC, &["GCPad1", "D-Pad/Up"], "`Up Arrow`")),
        ("dolphin", "darwin", ini(GC, &["GCPad1", "Device"], "Quartz/0/Keyboard & Mouse")),
        ("dolphin", "darwin", ini(GC, &["GCPad2", "C-Stick/Left"], "`Key 114`")),
        ("dolphin", "windows", ini(GC, &["GCPad1", "Buttons/Start"], "`RETURN`")),
        ("dolphin", "windows", ini(GC, &["GCPad1", "Device"], "DInput/0/Keyboard Mouse")),
        ("dolphin", "windows", ini(WII, &["Wiimote1", "Nunchuk/Buttons/C"], "`Q`")),
        ("dolphin", "linux", ini(WII, &["Wiimote3", "Source"], "1")),
        ("dolphin", "linux", ini(WII, &["Wiimote1", "Options/Sideways Wiimote"], "True")),
        ("dolphin", "linux", ini("Config/Dolphin.ini", &["Core", "SIDevice3"], "6")),
        // KeyCodes.h: NKCODE_Z is 54, NKCODE_ENTER 66; device 1 is the keyboard.
        ("ppsspp", "linux", ini(PPSSPP, &["ControlMapping", "Cross"], "1-54")),
        ("ppsspp", "windows", ini(PPSSPP, &["ControlMapping", "Start"], "1-66")),
        ("ppsspp", "darwin", ini(PPSSPP, &["ControlMapping", "An.Up"], "1-37")),
        // Qt::Key_Return; on macOS the arrows carry Qt::KeypadModifier.
        ("melonds", "linux", target("melonDS.toml", "toml", &["Instance0", "Keyboard", "Start"], Value::Int(0x0100_0004))),
        ("melonds", "darwin", target("melonDS.toml", "toml", &["Instance0", "Keyboard", "Up"], Value::Int(0x2100_0013))),
        ("melonds", "windows", target("melonDS.toml", "toml", &["Instance0", "Keyboard", "B"], Value::Int(i64::from(b'Z')))),
        // SDL_SCANCODE_Z is 29, SDL_SCANCODE_KP_2 90.
        ("flycast", "linux", ini("mappings/SDL_Keyboard.cfg", &["digital", "bind0"], "29:btn_a")),
        ("flycast", "windows", ini("mappings/SDL_Keyboard_arcade.cfg", &["digital", "bind16"], "90:btn_a1")),
        ("flycast", "darwin", ini("emu.cfg", &["input", "maple_sdl_keyboard"], "4")),
        ("flycast", "darwin", ini("emu.cfg", &["input", "device4"], "0")),
        ("xemu", "linux", target("xemu.toml", "toml", &["input", "keyboard_controller_scancode_map", "a"], Value::Int(29))),
        ("xemu", "darwin", target("xemu.toml", "toml", &["input", "keyboard_controller_scancode_map", "back"], Value::Int(42))),
        // keyboard_pad_handler.cpp: QKeySequence text, "Num+" for the keypad.
        ("rpcs3", "linux", target(RPCS3, "yaml", &["Player 1 Input", "Config", "Cross"], s("Z"))),
        ("rpcs3", "linux", target(RPCS3, "yaml", &["Player 2 Input", "Config", "Cross"], s("Num+2"))),
        ("rpcs3", "linux", target(RPCS3, "yaml", &["Player 2 Input", "Config", "Right"], s("PgDown"))),
        ("rpcs3", "windows", target(RPCS3, "yaml", &["Player 2 Input", "Config", "R3"], s("Num+,"))),
        ("rpcs3", "windows", target(RPCS3, "yaml", &["Player 2 Input", "Handler"], s("Keyboard"))),
    ];
    for (emu, goos, want) in cases {
        let got = targets(emu, goos, &defaults()).unwrap_or_else(|e| panic!("{emu} on {goos}: {e}"));
        assert!(got.contains(&want), "{emu} on {goos}: no {want:?}");
    }
}

/// Ryujinx's players are one list, written whole: every button of every player is bound, as the Key
/// enum names it (src/Ryujinx.Common/Configuration/Hid/Key.cs), the rest Unbound.
#[test]
fn ryujinx_input_config() {
    for goos in ALL_OS {
        let got = targets("ryujinx", goos, &defaults()).unwrap();
        assert!(
            got.len() == 1 && got[0].file == "Config.json" && got[0].format == "json" && got[0].path == ["input_config"],
            "{goos}: {got:?}"
        );
        let Value::List(list) = &got[0].value else { panic!("not a list") };
        assert_eq!(list.len(), players("ryujinx"), "players");
        // build itself writes four players when it's given four: the default map less the second
        // player's keypad Enter, which is the first's Return to Ryujinx.
        let four: Vec<Vec<Bound>> = defaults()
            .iter()
            .enumerate()
            .map(|(p, m)| {
                ryujinx()
                    .buttons
                    .iter()
                    .filter_map(|b| {
                        m.get(*b).and_then(|k| lookup(k)).filter(|_| !(p == 1 && *b == "rright")).map(|key| Bound { button: b, key })
                    })
                    .collect()
            })
            .collect();
        let built = (ryujinx().build)(goos, &four);
        let Value::List(list) = &built[0].value else { panic!("not a list") };
        assert_eq!(list.len(), 4, "players");
        let mut seen = BTreeSet::new();
        let get = |list: &Vec<Value>, p: usize, g: &str, k: &str| -> Value {
            let Value::Map(e) = &list[p] else { panic!("entry") };
            let Value::Map(m) = &e[g] else { panic!("group") };
            m[k].clone()
        };
        for (p, e) in list.iter().enumerate() {
            let Value::Map(entry) = e else { panic!("entry") };
            for (k, want) in [
                ("backend", s("WindowKeyboard")),
                ("id", s("0")),
                ("controller_type", s("ProController")),
                ("player_index", s(&format!("Player{}", p + 1))),
                ("version", Value::Int(1)),
            ] {
                assert_eq!(entry[k], want, "player {}: {k}", p + 1);
            }
            for (b, name) in ryujinx_names() {
                let (g, key) = name.split_once('/').unwrap();
                let Value::Str(v) = get(list, p, g, key) else { panic!("not text") };
                if !defaults()[p].contains_key(*b) || (p == 1 && *b == "rright") {
                    assert_eq!(v, "Unbound", "player {}'s {b}", p + 1);
                    continue;
                }
                assert!(v != "Unbound" && !v.is_empty() && !seen.contains(&v), "player {}'s {b}: {v:?} is unbound or taken", p + 1);
                seen.insert(v);
            }
            for g in ["left_joycon", "right_joycon"] {
                assert_eq!(get(list, p, g, "button_sl"), s("Unbound"), "player {}: {g}", p + 1);
                assert_eq!(get(list, p, g, "button_sr"), s("Unbound"), "player {}: {g}", p + 1);
            }
        }
        for (p, g, k, want) in [
            (0, "right_joycon", "button_b", "Z"),
            (0, "right_joycon", "button_plus", "Enter"),
            (0, "left_joycon", "button_minus", "BackSpace"),
            (0, "left_joycon_stick", "stick_up", "I"),
            (1, "right_joycon", "button_b", "Keypad2"),
            (1, "left_joycon", "button_minus", "KeypadSubtract"),
            (1, "left_joycon", "dpad_right", "PageDown"),
            (1, "left_joycon_stick", "stick_right", "PageUp"),
            (1, "right_joycon_stick", "stick_up", "C"),
            (2, "right_joycon", "button_b", "Number1"),
            (2, "left_joycon_stick", "stick_down", "Plus"),
            (3, "right_joycon", "button_b", "F1"),
        ] {
            assert_eq!(get(list, p, g, k), s(want), "{goos}: player {}'s {g}.{k}", p + 1);
        }
        // It goes into a real Config.json and leaves the rest of it alone.
        let old = br#"{"version": 70, "res_scale": 2, "input_config": [{"backend": "GamepadSDL2", "id": "x"}]}"#;
        let out = configfile::apply("json", old, &[Edit { path: got[0].path.clone(), value: built[0].value.clone() }]).unwrap();
        let out = String::from_utf8(out).unwrap();
        let compact: String = out.split_whitespace().collect::<Vec<_>>().join("");
        assert!(
            compact.contains("\"res_scale\":2")
                && !out.contains("GamepadSDL2")
                && compact.matches("\"backend\":\"WindowKeyboard\"").count() == 4,
            "{goos}:\n{out}"
        );
    }
    assert_eq!(reserved("ryujinx", "linux", &one(0, "start", "F5")), ["player 1's start (F5)"]);
}

/// Lichii reads each value only with `\default = false` beside it, and every mapping of each player
/// is written so its own defaults (the same keys for every player) don't stay bound.
#[test]
fn lichii_controls() {
    let got = targets("lichii", "linux", &defaults()).unwrap();
    let mut at: BTreeMap<String, String> = BTreeMap::new();
    for g in &got {
        assert!(g.file == "qt-config.ini" && g.format == "ini" && g.path[0] == "Controls", "{g:?}");
        let Value::Str(v) = &g.value else { panic!("not text") };
        at.insert(g.path[1].clone(), v.clone());
    }
    for p in 0..2 {
        let prefix = format!("player_{p}_");
        for m in ["connected", "type"].iter().copied().chain(LICHII_MAPPINGS) {
            assert!(at.contains_key(&format!("{prefix}{m}")), "no {prefix}{m}");
            assert_eq!(at.get(&format!("{prefix}{m}\\default")).map(String::as_str), Some("false"), "{prefix}{m} isn't marked as set");
        }
        assert!(
            at[&format!("{prefix}connected")] == "true" && at[&format!("{prefix}type")] == "0",
            "player {} isn't a connected Pro Controller",
            p + 1
        );
        for m in ["button_home", "button_screenshot", "button_slleft", "button_srright", "motionleft", "motionright"] {
            assert_eq!(at[&format!("{prefix}{m}")], "[empty]", "{prefix}{m}");
        }
    }
    assert_eq!(got.len(), 2 * 2 * (2 + LICHII_MAPPINGS.len()), "targets");
    for (key, want) in [
        // Qt::Key_Z is 0x5A; the keypad's 2 is Qt::Key_2 without its modifier.
        ("player_0_button_b", "engine:keyboard,code:90,toggle:0"),
        ("player_0_button_plus", "engine:keyboard,code:16777220,toggle:0"),
        ("player_1_button_b", "engine:keyboard,code:50,toggle:0"),
        ("player_1_button_minus", "engine:keyboard,code:45,toggle:0"),
        (
            "player_0_lstick",
            "engine:analog_from_button,up:engine$0keyboard$1code$073$1toggle$00,down:engine$0keyboard$1code$075$1toggle$00,left:engine$0keyboard$1code$074$1toggle$00,right:engine$0keyboard$1code$076$1toggle$00,modifier:engine$0keyboard$1code$00$1toggle$00,modifier_scale:0.500000",
        ),
    ] {
        assert_eq!(at[key], want, "{key}");
    }
    // On macOS the Help key stands where Insert is.
    let mac = targets("lichii", "darwin", &defaults()).unwrap();
    let help = format!("code$0{QT_HELP}$1");
    assert!(mac.iter().any(|g| matches!(&g.value, Value::Str(v) if v.contains(&help))), "no Qt::Key_Help on macOS");
    // The values go into an INI file as they are.
    let edits: Vec<Edit> = got.iter().map(|g| Edit { path: g.path.clone(), value: g.value.clone() }).collect();
    configfile::apply("ini", b"[Controls]\nplayer_0_button_a\\default=true\n", &edits).unwrap();
}

#[test]
fn cemu_profile() {
    for (goos, want) in [
        ("linux", "<mapping>2</mapping>\n\t\t\t\t<button>122</button>"), // GDK keyval of z
        ("windows", "<mapping>2</mapping>\n\t\t\t\t<button>90</button>"), // VK_Z
        ("darwin", "<mapping>2</mapping>\n\t\t\t\t<button>6</button>"),  // kVK_ANSI_Z
    ] {
        let got = targets("cemu", goos, &defaults()).unwrap();
        assert!(got.len() == 1 && got[0].path.is_empty() && got[0].file == "controllerProfiles/controller0.xml", "{goos}: {got:?}");
        let Value::Str(text) = &got[0].value else { panic!("not text") };
        for w in [want, "<type>Wii U GamePad</type>", "<api>Keyboard</api>"] {
            assert!(text.contains(w), "{goos}: no {w:?} in\n{text}");
        }
        assert_eq!(text.matches("<entry>").count(), 24, "{goos}: entries");
    }
}

#[test]
fn flycast_cuts_off_older_binds() {
    let got = targets("flycast", "linux", &defaults()).unwrap();
    let last = target("mappings/SDL_Keyboard.cfg", "ini", &["digital", &format!("bind{}", 4 * 16)], s(""));
    assert!(got.contains(&last), "no blank {:?} after the last binding", last.path);
}

#[test]
fn reserved_keys() {
    // Flycast's pad has no L, so the defaults' F11 (player 4's l) isn't bound there.
    assert!(reserved("flycast", "linux", &defaults()).is_empty());
    assert_eq!(reserved("flycast", "windows", &one(1, "start", "F11")), ["player 2's start (F11)"]);
    assert!(reserved("pcsx2", "linux", &defaults()).is_empty());
}

#[test]
fn host_keys() {
    for (goos, sym, want) in [
        ("darwin", "z", 0x06),      // kVK_ANSI_Z
        ("darwin", "Return", 0x24), // kVK_Return
        ("darwin", "KP_2", 0x54),   // kVK_ANSI_Keypad2
        ("darwin", "Insert", 0x72), // kVK_Help
        ("darwin", "F1", 0x7A),     // kVK_F1
        ("windows", "z", 0x5A),     // 'Z'
        ("windows", "KP_Enter", 0x10D),
        ("windows", "Return", 0x0D), // VK_RETURN
        ("windows", "equal", 0xBB),  // VK_OEM_PLUS
        ("windows", "Next", 0x22),   // VK_NEXT
        ("windows", "Page_Down", 0x22),
        ("linux", "Prior", 0xFF55),
        ("linux", "KP_Decimal", 0xFFAE),
    ] {
        assert_eq!(host_key(goos, sym), Some(want), "host_key({goos:?}, {sym:?})");
    }
    for (goos, sym) in [("windows", "Z"), ("darwin", "exclam"), ("plan9", "z")] {
        assert_eq!(host_key(goos, sym), None, "host_key({goos:?}, {sym:?}) is known");
    }
    assert_eq!(sdl_scancode("KP_0"), Some(98));
    assert_eq!(qt_key("linux", "KP_Enter"), Some(0x2100_0005));
}

/// Every key the agent's defaults use is in the table, and no two keys share a code anywhere an
/// injector or emulator reads one, or one key would press another.
#[test]
fn the_table_has_no_two_keys_alike() {
    for (p, m) in defaults().iter().enumerate() {
        for (b, sym) in m {
            assert!(BUTTONS.contains(&b.as_str()), "player {}: {b:?} isn't a button", p + 1);
            for goos in ALL_OS {
                assert!(host_key(goos, sym).is_some(), "{sym} has no {goos} key");
            }
        }
    }
    type Code = fn(&HostKey) -> String;
    let codes: [(&str, Code); 11] = [
        ("x11", |k| k.sym.to_string()),
        ("xname", |k| k.xname.clone()),
        ("mac", |k| k.mac.to_string()),
        ("vk", |k| k.vk.to_string()),
        ("dik", |k| k.dik.clone()),
        ("sdl", |k| k.sdl.to_string()),
        ("nkSDL", |k| k.nk_sdl.to_string()),
        ("qt", |k| k.qt_value("linux").to_string()),
        ("qtMac", |k| k.qt_value("darwin").to_string()),
        ("pcsx2", |k| pcsx2_key("linux", k)),
        ("rpcs3", |k| rpcs3_key("windows", k)),
    ];
    for (what, code) in codes {
        let mut seen: BTreeMap<String, &str> = BTreeMap::new();
        for (name, k) in hostkeys::all() {
            let c = code(k);
            if let Some(other) = seen.insert(c.clone(), name) {
                panic!("{what}: {other} and {name} are both {c}");
            }
        }
    }
    assert_eq!(hostkeys::all().len(), 26 + 10 + 12 + 10 + 26 + 6, "keys");
}
