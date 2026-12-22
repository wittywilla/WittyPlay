// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Each emulator's notation, and how its bindings are written.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use wittyplay_inputagent::BUTTONS;

use super::hostkeys::HostKeyInfo as HostKey;
use super::{ALL_OS, Bound, Target};
use crate::configfile::Value;

/// One emulator's key mapping.
pub(super) struct Emulator {
    pub players: usize,
    /// The host OSes whose notation was verified.
    pub oses: &'static [&'static str],
    /// The RetroPad buttons this emulator's pad has, in the order they're written.
    pub buttons: Vec<&'static str>,
    /// What the emulator compares to tell keys apart on `goos`: two different buttons with the same
    /// ident would be the same key to it.
    pub ident: fn(&str, &HostKey) -> String,
    pub build: fn(&str, &[Vec<Bound>]) -> Vec<Target>,
}

/// Every emulator this package maps.
pub(super) static EMULATORS: LazyLock<BTreeMap<&'static str, Emulator>> = LazyLock::new(|| {
    let mut m = BTreeMap::new();
    m.insert("pcsx2", pcsx2());
    m.insert("dolphin", dolphin());
    m.insert("ppsspp", ppsspp());
    m.insert("melonds", melonds());
    m.insert("flycast", flycast());
    m.insert("xemu", xemu());
    m.insert("cemu", cemu());
    m.insert("rpcs3", rpcs3());
    m.insert("ryujinx", ryujinx());
    m.insert("lichii", lichii());
    m
});

/// Gives each RetroPad button the emulator's name for it.
type Names = &'static [(&'static str, &'static str)];

fn of(n: Names, button: &str) -> &'static str {
    n.iter().find(|(b, _)| *b == button).map_or("", |(_, name)| name)
}

fn keys_of(n: Names) -> Vec<&'static str> {
    BUTTONS.iter().copied().filter(|b| n.iter().any(|(k, _)| k == b)).collect()
}

fn ini(file: &str, section: &str, key: &str, v: impl Into<Value>) -> Target {
    Target { file: file.into(), format: "ini".into(), path: vec![section.into(), key.into()], value: v.into() }
}

fn path(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| (*s).to_string()).collect()
}

fn num(n: i32) -> String {
    n.to_string()
}

// ---------------------------------------------------------------- PCSX2

// PCSX2 (v2.8.2) reads [Pad1]..[Pad8] of inis/PCSX2.ini (pcsx2/SIO/Pad/Pad.cpp GetConfigSection);
// a binding is "Keyboard/<name>" (pcsx2/Input/InputManager.cpp), the name from the Qt key table
// in pcsx2-qt/QtKeyCodes.cpp, prefixed "Numpad" when Qt reports the keypad modifier. Its Qt
// frontend reads keys the same way on every OS; on macOS it drops the keypad modifier Qt puts on
// the arrows and Home/End/PgUp/PgDn (QtUtils::KeyEventToCode), so those read as plain keys there.
//
// Pads past 1 default to NotConnected, so each gets Type = DualShock2. Players 1 and 2 are the
// two ports; Pad3 and Pad4 are multitap slots 1-B and 1-C (pcsx2/SIO/Sio.cpp
// sioConvertPortAndSlotToPad), which only work with [Pad] MultitapPort1 = true. That is left to
// the game's settings: some games misbehave with a multitap plugged in.
const PCSX2_NAMES: Names = &[
    ("b", "Cross"),
    ("a", "Circle"),
    ("y", "Square"),
    ("x", "Triangle"),
    ("l", "L1"),
    ("r", "R1"),
    ("l2", "L2"),
    ("r2", "R2"),
    ("l3", "L3"),
    ("r3", "R3"),
    ("select", "Select"),
    ("start", "Start"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
    ("lup", "LUp"),
    ("ldown", "LDown"),
    ("lleft", "LLeft"),
    ("lright", "LRight"),
    ("rup", "RUp"),
    ("rdown", "RDown"),
    ("rleft", "RLeft"),
    ("rright", "RRight"),
];

fn pcsx2() -> Emulator {
    Emulator {
        players: 4,
        oses: &ALL_OS,
        buttons: keys_of(PCSX2_NAMES),
        ident: |goos, k| pcsx2_key(goos, k),
        build: |goos, all| {
            const FILE: &str = "PCSX2/inis/PCSX2.ini";
            let mut out = Vec::new();
            for (p, bs) in all.iter().enumerate() {
                let sec = format!("Pad{}", p + 1);
                out.push(ini(FILE, &sec, "Type", "DualShock2"));
                for b in bs {
                    out.push(ini(FILE, &sec, of(PCSX2_NAMES, b.button), pcsx2_key(goos, b.key)));
                }
            }
            out
        },
    }
}

pub(super) fn pcsx2_key(goos: &str, k: &HostKey) -> String {
    let mut name = k.qt_name.clone();
    if goos == "darwin" && k.qt == super::hostkeys::QT_INSERT {
        name = "Help".into();
    }
    if k.pad {
        name = format!("Numpad{name}");
    }
    format!("Keyboard/{name}")
}

// ---------------------------------------------------------------- Dolphin

// Dolphin (2609b) reads GameCube pads from Config/GCPadNew.ini [GCPad1]..[GCPad4] and emulated
// Wii Remotes from Config/WiimoteNew.ini [Wiimote1]..[Wiimote4]. Each section's Device names the
// keyboard: "<source>/0/<device name>" where the source is the OS's backend (ControllerInterface
// .cpp): XInput2 on Linux, whose device is the X server's master pointer, "Virtual core pointer"
// (Xlib/XInput2.cpp); Quartz on macOS, "Keyboard & Mouse" (Quartz/QuartzKeyboardAndMouse.mm);
// DInput on Windows, "Keyboard Mouse" (DInput/DInputKeyboardMouse.cpp). A control is
// "<group>/<name> = <expression>" (ControllerEmu/ControlGroup/ControlGroup.cpp) and an
// expression names a key between backticks (ControlReference/ExpressionParser.cpp).
//
// A Wii game gets a sideways Wii Remote with a Nunchuk, the pad layout the controls table gives "wii":
// "Options/Sideways Wiimote" turns the D-pad to suit (WiimoteEmu.cpp), Extension = Nunchuk
// selects the attachment, whose controls are "Nunchuk/<group>/<name>"
// (ControlGroup/Attachments.cpp). Remotes 2-4 default to Source = 0, none (Config/
// WiimoteSettings.cpp), and GameCube ports 2-4 to SIDevice = 0 (Config/MainSettings.cpp), so both
// are turned on: Source 1 is emulated (WiimoteCommon), SIDevice 6 a standard controller
// (HW/SI/SI_Device.h).
const DOLPHIN_GC: Names = &[
    ("b", "Buttons/A"),
    ("y", "Buttons/B"),
    ("a", "Buttons/X"),
    ("x", "Buttons/Y"),
    ("r", "Buttons/Z"),
    ("start", "Buttons/Start"),
    ("l2", "Triggers/L"),
    ("r2", "Triggers/R"),
    ("up", "D-Pad/Up"),
    ("down", "D-Pad/Down"),
    ("left", "D-Pad/Left"),
    ("right", "D-Pad/Right"),
    ("lup", "Main Stick/Up"),
    ("ldown", "Main Stick/Down"),
    ("lleft", "Main Stick/Left"),
    ("lright", "Main Stick/Right"),
    ("rup", "C-Stick/Up"),
    ("rdown", "C-Stick/Down"),
    ("rleft", "C-Stick/Left"),
    ("rright", "C-Stick/Right"),
];

const DOLPHIN_WII: Names = &[
    ("y", "Buttons/1"),
    ("x", "Buttons/2"),
    ("b", "Buttons/A"),
    ("a", "Buttons/B"),
    ("select", "Buttons/-"),
    ("start", "Buttons/+"),
    ("l", "Nunchuk/Buttons/C"),
    ("r", "Nunchuk/Buttons/Z"),
    ("up", "D-Pad/Up"),
    ("down", "D-Pad/Down"),
    ("left", "D-Pad/Left"),
    ("right", "D-Pad/Right"),
    ("lup", "Nunchuk/Stick/Up"),
    ("ldown", "Nunchuk/Stick/Down"),
    ("lleft", "Nunchuk/Stick/Left"),
    ("lright", "Nunchuk/Stick/Right"),
];

fn dolphin() -> Emulator {
    let mut buttons = keys_of(DOLPHIN_GC);
    for b in keys_of(DOLPHIN_WII) {
        if !buttons.contains(&b) {
            buttons.push(b);
        }
    }
    Emulator {
        players: 4,
        oses: &ALL_OS,
        buttons,
        ident: |goos, k| dolphin_key(goos, k),
        build: |goos, all| {
            let device = match goos {
                "linux" => "XInput2/0/Virtual core pointer",
                "darwin" => "Quartz/0/Keyboard & Mouse",
                "windows" => "DInput/0/Keyboard Mouse",
                _ => "",
            };
            const GC: &str = "Config/GCPadNew.ini";
            const WII: &str = "Config/WiimoteNew.ini";
            const MAIN: &str = "Config/Dolphin.ini";
            let mut out = Vec::new();
            for (p, bs) in all.iter().enumerate() {
                let n = (p + 1).to_string();
                out.push(ini(GC, &format!("GCPad{n}"), "Device", device));
                if p > 0 {
                    out.push(ini(MAIN, "Core", &format!("SIDevice{p}"), "6"));
                }
                for b in bs {
                    let name = of(DOLPHIN_GC, b.button);
                    if !name.is_empty() {
                        out.push(ini(GC, &format!("GCPad{n}"), name, format!("`{}`", dolphin_key(goos, b.key))));
                    }
                }
                let sec = format!("Wiimote{n}");
                out.push(ini(WII, &sec, "Device", device));
                out.push(ini(WII, &sec, "Source", "1"));
                out.push(ini(WII, &sec, "Extension", "Nunchuk"));
                out.push(ini(WII, &sec, "Options/Sideways Wiimote", "True"));
                for b in bs {
                    let name = of(DOLPHIN_WII, b.button);
                    if !name.is_empty() {
                        out.push(ini(WII, &sec, name, format!("`{}`", dolphin_key(goos, b.key))));
                    }
                }
            }
            out
        },
    }
}

fn dolphin_key(goos: &str, k: &HostKey) -> String {
    match goos {
        "linux" => k.xname.clone(),
        "darwin" => {
            if k.mac_name.is_empty() {
                format!("Key {}", k.mac)
            } else {
                k.mac_name.clone()
            }
        }
        _ => k.dik.clone(),
    }
}

// ---------------------------------------------------------------- PPSSPP

// PPSSPP (v1.20.4) reads PSP/SYSTEM/controls.ini [ControlMapping], "<button> = <device>-<code>"
// (Core/KeyMap.cpp psp_button_names, Common/Input/InputState.cpp InputMapping::ToConfigString),
// device 1 being the keyboard (DEVICE_ID_KEYBOARD, Common/Input/InputState.h) and the code an
// Android-style NKCODE (Common/Input/KeyCodes.h). The Linux AppImage and the macOS build are its
// SDL frontend, which translates SDL keycodes (SDL/NKCodeFromSDL.h); the Windows build reads raw
// input virtual keys (Windows/RawInput.cpp windowsTransTable), where = is NKCODE_PLUS and the
// keypad's Enter is plain Enter. A PSP is one player, so PPSSPP has one keyboard player.
//
// Loading controls.ini clears every mapping it doesn't list, so a file holding only these loses
// PPSSPP's own default hotkeys (Escape for its menu among them).
const PPSSPP_NAMES: Names = &[
    ("b", "Cross"),
    ("a", "Circle"),
    ("y", "Square"),
    ("x", "Triangle"),
    ("l", "L"),
    ("r", "R"),
    ("select", "Select"),
    ("start", "Start"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
    ("lup", "An.Up"),
    ("ldown", "An.Down"),
    ("lleft", "An.Left"),
    ("lright", "An.Right"),
];

fn ppsspp() -> Emulator {
    Emulator {
        players: 1,
        oses: &ALL_OS,
        buttons: keys_of(PPSSPP_NAMES),
        ident: |goos, k| ppsspp_key(goos, k),
        build: |goos, all| {
            all[0]
                .iter()
                .map(|b| ini("PSP/SYSTEM/controls.ini", "ControlMapping", of(PPSSPP_NAMES, b.button), ppsspp_key(goos, b.key)))
                .collect()
        },
    }
}

fn ppsspp_key(goos: &str, k: &HostKey) -> String {
    let nk = if goos == "windows" { k.nk_win } else { k.nk_sdl };
    format!("1-{nk}")
}

// ---------------------------------------------------------------- melonDS

// melonDS (1.1) reads [Instance0.Keyboard] of melonDS.toml, each button a Qt key code
// (src/frontend/qt_sdl/Config.cpp, EmuInstanceInput.cpp buttonNames). It compares
// QKeyEvent::key() with the modifiers kept only when they are exactly Qt::KeypadModifier
// (EmuInstance::onKeyPress), which is also how its settings dialog records a key
// (InputConfig/MapButton.h). Every key is unbound by default. One DS, one player.
const MELONDS_NAMES: Names = &[
    ("b", "B"),
    ("a", "A"),
    ("y", "Y"),
    ("x", "X"),
    ("l", "L"),
    ("r", "R"),
    ("select", "Select"),
    ("start", "Start"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
];

fn melonds() -> Emulator {
    Emulator {
        players: 1,
        oses: &ALL_OS,
        buttons: keys_of(MELONDS_NAMES),
        ident: |goos, k| num(k.qt_value(goos)),
        build: |goos, all| {
            all[0]
                .iter()
                .map(|b| Target {
                    file: "melonDS.toml".into(),
                    format: "toml".into(),
                    path: path(&["Instance0", "Keyboard", of(MELONDS_NAMES, b.button)]),
                    value: Value::Int(i64::from(b.key.qt_value(goos))),
                })
                .collect()
        },
    }
}

// ---------------------------------------------------------------- Flycast

// Flycast (v2.7) reads keys through SDL on every OS (core/sdl/sdl.cpp; on Windows unless its
// RawInput option is on, which is off by default) as SDL scancodes. Its keyboard's bindings live
// in mappings/SDL_Keyboard.cfg, named "<api>_<device name>" (core/input/gamepad_device.cpp
// make_mapping_filename; the device name is the English "Keyboard"), with "_arcade" for NAOMI
// games. Bindings are [digital] bind0, bind1, ... = "<scancode>:<button>", the button suffixed
// 1-3 for ports 2-4, read until the first missing one (core/input/mapping.cpp InputMapping::load),
// so a blank one is written after the last to cut off any older ones.
//
// The keyboard drives all four ports when emu.cfg's [input] maple_sdl_keyboard is 4
// (GamepadDevice::Register and gamepad_btn_input), and ports 2-4 hold no controller unless
// [input] device2..device4 is 0, MDT_SegaController (core/cfg/option.cpp, core/hw/maple/
// maple_cfg.h). Select is NAOMI's coin (btn_d, keyboard_device.h); a Dreamcast pad has none.
const FLYCAST_NAMES: Names = &[
    ("b", "btn_a"),
    ("a", "btn_b"),
    ("y", "btn_x"),
    ("x", "btn_y"),
    ("start", "btn_start"),
    ("select", "btn_d"),
    ("l2", "btn_trigger_left"),
    ("r2", "btn_trigger_right"),
    ("up", "btn_dpad1_up"),
    ("down", "btn_dpad1_down"),
    ("left", "btn_dpad1_left"),
    ("right", "btn_dpad1_right"),
    ("lup", "btn_analog_up"),
    ("ldown", "btn_analog_down"),
    ("lleft", "btn_analog_left"),
    ("lright", "btn_analog_right"),
];

fn flycast() -> Emulator {
    Emulator {
        players: 4,
        oses: &ALL_OS,
        buttons: keys_of(FLYCAST_NAMES),
        ident: |_, k| num(k.sdl),
        build: |_, all| {
            let mut binds = Vec::new();
            for (p, bs) in all.iter().enumerate() {
                for b in bs {
                    let mut name = of(FLYCAST_NAMES, b.button).to_string();
                    if p > 0 {
                        name.push_str(&p.to_string());
                    }
                    binds.push(format!("{}:{name}", b.key.sdl));
                }
            }
            let mut out = Vec::new();
            for file in ["mappings/SDL_Keyboard.cfg", "mappings/SDL_Keyboard_arcade.cfg"] {
                out.push(ini(file, "emulator", "mapping_name", "Keyboard"));
                out.push(ini(file, "emulator", "version", "3"));
                for (i, s) in binds.iter().enumerate() {
                    out.push(ini(file, "digital", &format!("bind{i}"), s.as_str()));
                }
                out.push(ini(file, "digital", &format!("bind{}", binds.len()), ""));
            }
            out.push(ini("emu.cfg", "input", "maple_sdl_keyboard", "4"));
            for p in 1..all.len() {
                out.push(ini("emu.cfg", "input", &format!("device{}", p + 1), "0"));
            }
            out
        },
    }
}

// ---------------------------------------------------------------- xemu

// xemu (v0.8.139) has one keyboard controller, read with SDL_GetKeyboardState through
// [input.keyboard_controller_scancode_map] of xemu.toml, each button an SDL scancode
// (config_spec.yml, ui/xemu-input.c). So one player on every OS.
const XEMU_NAMES: Names = &[
    ("b", "a"),
    ("a", "b"),
    ("y", "x"),
    ("x", "y"),
    ("l", "white"),
    ("r", "black"),
    ("l2", "ltrigger"),
    ("r2", "rtrigger"),
    ("select", "back"),
    ("start", "start"),
    ("l3", "lstick_btn"),
    ("r3", "rstick_btn"),
    ("up", "dpad_up"),
    ("down", "dpad_down"),
    ("left", "dpad_left"),
    ("right", "dpad_right"),
    ("lup", "lstick_up"),
    ("ldown", "lstick_down"),
    ("lleft", "lstick_left"),
    ("lright", "lstick_right"),
    ("rup", "rstick_up"),
    ("rdown", "rstick_down"),
    ("rleft", "rstick_left"),
    ("rright", "rstick_right"),
];

fn xemu() -> Emulator {
    Emulator {
        players: 1,
        oses: &ALL_OS,
        buttons: keys_of(XEMU_NAMES),
        ident: |_, k| num(k.sdl),
        build: |_, all| {
            all[0]
                .iter()
                .map(|b| Target {
                    file: "xemu.toml".into(),
                    format: "toml".into(),
                    path: path(&["input", "keyboard_controller_scancode_map", of(XEMU_NAMES, b.button)]),
                    value: Value::Int(i64::from(b.key.sdl)),
                })
                .collect()
        },
    }
}

// ---------------------------------------------------------------- Cemu

// Cemu (v2.6) reads controllerProfiles/controller0.xml for the first emulated controller
// (src/input/InputManager.cpp): <emulated_controller><type>Wii U GamePad</type> with a
// <controller> whose <api> is Keyboard, and <mappings> of <entry><mapping>button id</mapping>
// <button>key code</button></entry>, the ids being VPADController::ButtonId
// (src/input/emulated/VPADController.h). The key code is wxKeyEvent::GetRawKeyCode
// (src/gui/CemuApp.cpp FilterEvent): the virtual-key code on Windows, the GDK keyval (the X
// keysym) on Linux, the kVK code on macOS (wxWidgets src/msw/window.cpp, src/gtk/window.cpp,
// src/osx/cocoa/window.mm). Only the GamePad is mapped: other players would need Pro Controllers,
// which not every game takes, so this is one player. The profile is a list, so it's written whole.
const CEMU_IDS: [(&str, i32); 24] = [
    ("a", 1),
    ("b", 2),
    ("x", 3),
    ("y", 4),
    ("l", 5),
    ("r", 6),
    ("l2", 7),
    ("r2", 8),
    ("start", 9),
    ("select", 10),
    ("up", 11),
    ("down", 12),
    ("left", 13),
    ("right", 14),
    ("l3", 15),
    ("r3", 16),
    ("lup", 17),
    ("ldown", 18),
    ("lleft", 19),
    ("lright", 20),
    ("rup", 21),
    ("rdown", 22),
    ("rleft", 23),
    ("rright", 24),
];

fn cemu() -> Emulator {
    Emulator {
        players: 1,
        oses: &ALL_OS,
        buttons: BUTTONS.iter().copied().filter(|b| CEMU_IDS.iter().any(|(k, _)| k == b)).collect(),
        ident: |goos, k| num(cemu_key(goos, k)),
        build: |goos, all| {
            let mut sb = String::from(
                "<?xml version=\"1.0\"?>\n<emulated_controller>\n\t<type>Wii U GamePad</type>\n\t<controller>\n\t\t<api>Keyboard</api>\n\t\t<uuid>keyboard</uuid>\n\t\t<display_name>Keyboard</display_name>\n\t\t<mappings>\n",
            );
            for b in &all[0] {
                let id = CEMU_IDS.iter().find(|(k, _)| *k == b.button).map_or(0, |(_, id)| *id);
                sb.push_str(&format!(
                    "\t\t\t<entry>\n\t\t\t\t<mapping>{id}</mapping>\n\t\t\t\t<button>{}</button>\n\t\t\t</entry>\n",
                    cemu_key(goos, b.key)
                ));
            }
            sb.push_str("\t\t</mappings>\n\t</controller>\n</emulated_controller>\n");
            vec![Target {
                file: "controllerProfiles/controller0.xml".into(),
                format: "xml".into(),
                path: Vec::new(),
                value: Value::Str(sb),
            }]
        },
    }
}

fn cemu_key(goos: &str, k: &HostKey) -> i32 {
    match goos {
        "linux" => k.sym,
        "darwin" => k.mac,
        // wParam carries no extended bit: the keypad's Enter is VK_RETURN here.
        _ => k.vk & 0xFF,
    }
}

// ---------------------------------------------------------------- RPCS3

// RPCS3 (v0.0.43) reads input_configs/global/Default.yml: "Player N Input" with Handler and
// Device "Keyboard" and a Config of button names (rpcs3/Emu/Io/pad_config.h). A key is named as
// keyboard_pad_handler::GetKeyName does (rpcs3/Input/keyboard_pad_handler.cpp):
// QKeySequence(key).toString(NativeText), "Num+<key>" for the keypad, and on Windows the
// keypad's keys are told apart by scan code ("Num+," for the decimal key, assuming the Windows
// injector sends scan codes). On macOS NativeText uses the Mac's key symbols, which the source
// doesn't spell out, so macOS isn't supported.
//
// When it binds a name it parses it back with QKeySequence and drops the modifiers
// (GetKeyCode), so on Linux the keypad's keys are the same keys to it as the ones they share a
// Qt::Key with: KP_2 is 2, KP_Subtract is minus. The default key map's third player uses the
// main row's digits and minus, which the second has on the keypad, so RPCS3 gets two players.
const RPCS3_NAMES: Names = &[
    ("b", "Cross"),
    ("a", "Circle"),
    ("y", "Square"),
    ("x", "Triangle"),
    ("l", "L1"),
    ("r", "R1"),
    ("l2", "L2"),
    ("r2", "R2"),
    ("l3", "L3"),
    ("r3", "R3"),
    ("select", "Select"),
    ("start", "Start"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
    ("lup", "Left Stick Up"),
    ("ldown", "Left Stick Down"),
    ("lleft", "Left Stick Left"),
    ("lright", "Left Stick Right"),
    ("rup", "Right Stick Up"),
    ("rdown", "Right Stick Down"),
    ("rleft", "Right Stick Left"),
    ("rright", "Right Stick Right"),
];

fn rpcs3() -> Emulator {
    Emulator {
        players: 2,
        oses: &["linux", "windows"],
        buttons: keys_of(RPCS3_NAMES),
        ident: |goos, k| if goos == "linux" { num(k.qt) } else { rpcs3_key(goos, k) },
        build: |goos, all| {
            const FILE: &str = "input_configs/global/Default.yml";
            let yaml = |p: &[&str], v: String| Target { file: FILE.into(), format: "yaml".into(), path: path(p), value: Value::Str(v) };
            let mut out = Vec::new();
            for (p, bs) in all.iter().enumerate() {
                let player = format!("Player {} Input", p + 1);
                out.push(yaml(&[&player, "Handler"], "Keyboard".into()));
                out.push(yaml(&[&player, "Device"], "Keyboard".into()));
                for b in bs {
                    out.push(yaml(&[&player, "Config", of(RPCS3_NAMES, b.button)], rpcs3_key(goos, b.key)));
                }
            }
            out
        },
    }
}

pub(super) fn rpcs3_key(goos: &str, k: &HostKey) -> String {
    if !k.pad {
        return k.seq.clone();
    }
    if goos == "windows" && k.qt == i32::from(b'.') {
        return "Num+,".into();
    }
    format!("Num+{}", k.seq)
}

// ---------------------------------------------------------------- Ryujinx

// Ryujinx (Ryubing 1.3.3) reads its players from Config.json's input_config, a list of
// InputConfig (src/Ryujinx.Common/Configuration/Hid/): for the keyboard a
// StandardKeyboardInputConfig with backend WindowKeyboard and id "0", a controller_type and a
// player_index (Player1..), and left_joycon, right_joycon, left_joycon_stick and
// right_joycon_stick holding a Key (Key.cs) for each button, written by name
// (TypedStringEnumConverter) in snake_case (JsonHelper). Its default (ConfigurationState
// .LoadDefault) is one such entry for Player1 as a ProController. The list is written whole.
//
// The keyboard is Avalonia's on every OS (src/Ryujinx/Input/AvaloniaKeyboardDriver.cs), which
// hands each player's controller its own view of the one keyboard (GetGamepad("0"), NpadManager
// .ReloadConfiguration keeps a controller per player index), so four players can each have keys.
// A Key is looked up as an Avalonia key (AvaloniaKeyboardMappingHelper.cs), where Enter and
// KeypadEnter are both Avalonia's Return (Key.Enter and Key.Return are one value there): the
// keypad's Enter is the same key as Return to it. On macOS Avalonia reports the Help key, where
// Insert is, as Help, which no Key names; that wasn't checked against a Mac.
//
// The default key map once gave the second player's right stick the keypad's Enter, which is
// Return here; it's space now (the agent's default keys), so three players each have keys of their
// own. The fourth's are the function keys, which Ryujinx's hotkeys use.
pub(super) const RYUJINX_NAMES: Names = &[
    ("b", "right_joycon/button_b"),
    ("a", "right_joycon/button_a"),
    ("y", "right_joycon/button_y"),
    ("x", "right_joycon/button_x"),
    ("l", "left_joycon/button_l"),
    ("r", "right_joycon/button_r"),
    ("l2", "left_joycon/button_zl"),
    ("r2", "right_joycon/button_zr"),
    ("select", "left_joycon/button_minus"),
    ("start", "right_joycon/button_plus"),
    ("up", "left_joycon/dpad_up"),
    ("down", "left_joycon/dpad_down"),
    ("left", "left_joycon/dpad_left"),
    ("right", "left_joycon/dpad_right"),
    ("l3", "left_joycon_stick/stick_button"),
    ("r3", "right_joycon_stick/stick_button"),
    ("lup", "left_joycon_stick/stick_up"),
    ("ldown", "left_joycon_stick/stick_down"),
    ("lleft", "left_joycon_stick/stick_left"),
    ("lright", "left_joycon_stick/stick_right"),
    ("rup", "right_joycon_stick/stick_up"),
    ("rdown", "right_joycon_stick/stick_down"),
    ("rleft", "right_joycon_stick/stick_left"),
    ("rright", "right_joycon_stick/stick_right"),
];

pub(super) fn ryujinx() -> Emulator {
    Emulator {
        // Three: player 4's keys are the function keys, and Ryujinx keeps F1, F2, F4, F5 and F8
        // for its own hotkeys, read from the same keyboard.
        players: 3,
        oses: &ALL_OS,
        buttons: keys_of(RYUJINX_NAMES),
        ident: |_, k| {
            let n = ryujinx_key(k);
            if n == "KeypadEnter" { "Enter".into() } else { n }
        },
        build: ryujinx_build,
    }
}

pub(super) fn ryujinx_build(_goos: &str, all: &[Vec<Bound>]) -> Vec<Target> {
    let mut list = Vec::new();
    for (p, bs) in all.iter().enumerate() {
        let mut groups: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
        for (_, n) in RYUJINX_NAMES {
            let (g, key) = n.split_once('/').unwrap_or((n, ""));
            groups.entry(g.to_string()).or_default().insert(key.to_string(), Value::from("Unbound"));
        }
        // The Joy-Cons' side buttons, which a Pro Controller doesn't have.
        for g in ["left_joycon", "right_joycon"] {
            let m = groups.entry(g.to_string()).or_default();
            m.insert("button_sl".into(), Value::from("Unbound"));
            m.insert("button_sr".into(), Value::from("Unbound"));
        }
        for b in bs {
            let (g, key) = of(RYUJINX_NAMES, b.button).split_once('/').unwrap_or(("", ""));
            groups.entry(g.to_string()).or_default().insert(key.to_string(), Value::from(ryujinx_key(b.key)));
        }
        let mut entry: BTreeMap<String, Value> = BTreeMap::new();
        entry.insert("version".into(), Value::Int(1));
        entry.insert("backend".into(), "WindowKeyboard".into());
        entry.insert("id".into(), "0".into());
        entry.insert("name".into(), "Keyboard".into());
        entry.insert("controller_type".into(), "ProController".into());
        entry.insert("player_index".into(), format!("Player{}", p + 1).into());
        for (g, m) in groups {
            entry.insert(g, Value::Map(m));
        }
        list.push(Value::Map(entry));
    }
    vec![Target { file: "Config.json".into(), format: "json".into(), path: path(&["input_config"]), value: Value::List(list) }]
}

/// Names the keys that aren't letters, digits or function keys, by X keysym, as Ryujinx's Key enum
/// does (the US key each Avalonia key in AvaloniaKeyboardMappingHelper.cs stands for: OemPlus is
/// Plus, OemTilde Grave, OemQuotes Quote).
const RYUJINX_SPECIAL: [(i32, &str); 32] = [
    (0xFF52, "Up"),
    (0xFF54, "Down"),
    (0xFF51, "Left"),
    (0xFF53, "Right"),
    (0xFF50, "Home"),
    (0xFF57, "End"),
    (0xFF55, "PageUp"),
    (0xFF56, "PageDown"),
    (0xFF63, "Insert"),
    (0xFFFF, "Delete"),
    (0xFF0D, "Enter"),
    (0xFF08, "BackSpace"),
    (0xFF09, "Tab"),
    (0xFF1B, "Escape"),
    (0x20, "Space"),
    (0x2D, "Minus"),
    (0x3D, "Plus"),
    (0x5B, "BracketLeft"),
    (0x5D, "BracketRight"),
    (0x5C, "BackSlash"),
    (0x3B, "Semicolon"),
    (0x27, "Quote"),
    (0x60, "Grave"),
    (0x2C, "Comma"),
    (0x2E, "Period"),
    (0x2F, "Slash"),
    (0xFFAB, "KeypadAdd"),
    (0xFFAD, "KeypadSubtract"),
    (0xFFAA, "KeypadMultiply"),
    (0xFFAF, "KeypadDivide"),
    (0xFFAE, "KeypadDecimal"),
    (0xFF8D, "KeypadEnter"),
];

fn ryujinx_key(k: &HostKey) -> String {
    let s = k.sym;
    if (i32::from(b'a')..=i32::from(b'z')).contains(&s) {
        return ((s as u8) as char).to_ascii_uppercase().to_string();
    }
    if (i32::from(b'0')..=i32::from(b'9')).contains(&s) {
        return format!("Number{}", (s as u8) as char);
    }
    if (0xFFB0..=0xFFB9).contains(&s) {
        return format!("Keypad{}", s - 0xFFB0);
    }
    if (0xFFBE..=0xFFC9).contains(&s) {
        return format!("F{}", s - 0xFFBE + 1);
    }
    RYUJINX_SPECIAL.iter().find(|(c, _)| *c == s).map_or(String::new(), |(_, n)| (*n).to_string())
}

// ---------------------------------------------------------------- Lichii

// Lichii (build-160, a yuzu and Eden fork) reads players from qt-config.ini's [Controls]
// (src/qt_common/config/qt_config.cpp ReadQtPlayerValues, src/frontend_common/config.cpp
// ReadPlayerValues), the players numbered from 0: player_0_connected, player_0_type (0 is
// ControllerType::ProController, src/common/settings_input.h), and player_0_<mapping> for each
// of Settings::NativeButton::mapping and NativeAnalog::mapping (src/common/settings_input.cpp).
// A button is the ParamPackage "engine:keyboard,code:<Qt::Key>,toggle:0"
// (src/input_common/main.cpp GenerateKeyboardParam); a stick is "engine:analog_from_button" with
// up, down, left, right and modifier each such a package, nested with ':' written $0, ',' $1 and
// '$' $2 (src/common/param_package.cpp), and modifier_scale; "[empty]" is nothing bound.
//
// Every value is read only when "<key>\default" beside it is false (Config::ReadStringSetting and
// the like): without it Lichii uses its own default. Its defaults bind the same keys for every
// player (QtConfig::default_buttons), so each player's buttons, sticks and motions are all
// written, those without a key as "[empty]".
//
// The game window passes on QKeyEvent::key() without the modifiers (src/yuzu/bootmanager.cpp
// GRenderWindow::keyPressEvent), so the keypad's keys are the same keys to it as the ones they
// share a Qt::Key with: KP_2 is 2. The default key map's third player uses the main row's digits
// and minus, which the second has on the keypad, so Lichii gets two players, as RPCS3 does.
const LICHII_NAMES: Names = &[
    ("a", "button_a"),
    ("b", "button_b"),
    ("x", "button_x"),
    ("y", "button_y"),
    ("l3", "button_lstick"),
    ("r3", "button_rstick"),
    ("l", "button_l"),
    ("r", "button_r"),
    ("l2", "button_zl"),
    ("r2", "button_zr"),
    ("start", "button_plus"),
    ("select", "button_minus"),
    ("left", "button_dleft"),
    ("up", "button_dup"),
    ("right", "button_dright"),
    ("down", "button_ddown"),
    ("lup", "lstick"),
    ("ldown", "lstick"),
    ("lleft", "lstick"),
    ("lright", "lstick"),
    ("rup", "rstick"),
    ("rdown", "rstick"),
    ("rleft", "rstick"),
    ("rright", "rstick"),
];

/// Every mapping of a player Lichii reads, in the order it reads them.
pub(super) const LICHII_MAPPINGS: [&str; 26] = [
    "button_a",
    "button_b",
    "button_x",
    "button_y",
    "button_lstick",
    "button_rstick",
    "button_l",
    "button_r",
    "button_zl",
    "button_zr",
    "button_plus",
    "button_minus",
    "button_dleft",
    "button_dup",
    "button_dright",
    "button_ddown",
    "button_slleft",
    "button_srleft",
    "button_home",
    "button_screenshot",
    "button_slright",
    "button_srright",
    "lstick",
    "rstick",
    "motionleft",
    "motionright",
];

fn lichii() -> Emulator {
    Emulator {
        players: 2,
        oses: &ALL_OS,
        buttons: keys_of(LICHII_NAMES),
        ident: |goos, k| num(k.qt_for(goos)),
        build: |goos, all| {
            const FILE: &str = "qt-config.ini";
            const SEC: &str = "Controls";
            let mut out = Vec::new();
            let mut set = |key: &str, value: String| {
                out.push(ini(FILE, SEC, key, value));
                out.push(ini(FILE, SEC, &format!("{key}\\default"), "false"));
            };
            for (p, bs) in all.iter().enumerate() {
                let prefix = format!("player_{p}_");
                set(&format!("{prefix}connected"), "true".into());
                set(&format!("{prefix}type"), "0".into());
                let codes: BTreeMap<&str, i32> = bs.iter().map(|b| (b.button, b.key.qt_for(goos))).collect();
                let code = |b: &str| codes.get(b).copied().unwrap_or(0);
                for m in LICHII_MAPPINGS {
                    let mut value = "[empty]".to_string();
                    match m {
                        "lstick" | "rstick" => {
                            let d = &m[..1];
                            let (up, down, left, right) =
                                (code(&format!("{d}up")), code(&format!("{d}down")), code(&format!("{d}left")), code(&format!("{d}right")));
                            if up | down | left | right != 0 {
                                value = lichii_stick(up, down, left, right);
                            }
                        }
                        _ => {
                            for (b, name) in LICHII_NAMES {
                                if *name == m && code(b) != 0 {
                                    value = lichii_button(code(b));
                                }
                            }
                        }
                    }
                    set(&format!("{prefix}{m}"), value);
                }
            }
            out
        },
    }
}

fn lichii_button(code: i32) -> String {
    format!("engine:keyboard,code:{code},toggle:0")
}

/// `GenerateAnalogParamFromKeys` with no modifier key and its default scale.
fn lichii_stick(up: i32, down: i32, left: i32, right: i32) -> String {
    let nested = |code: i32| lichii_button(code).replace('$', "$2").replace(',', "$1").replace(':', "$0");
    format!(
        "engine:analog_from_button,up:{},down:{},left:{},right:{},modifier:{},modifier_scale:0.500000",
        nested(up),
        nested(down),
        nested(left),
        nested(right),
        nested(0)
    )
}

/// Buttons each emulator names, for tests.
#[cfg(test)]
pub(super) fn ryujinx_names() -> Names {
    RYUJINX_NAMES
}
