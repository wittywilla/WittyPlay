//! Per-game input files in the key = "value" form libretro front ends write:
//!
//!   - Game.rmp, a remap: input_playerN_btn_<button> = "<RetroPad id>" says what the game sees when
//!     the button is pressed, and input_libretro_device_pN which device is plugged in;
//!   - Game.cfg, an override: input_playerN_<button> (a key), _btn and _axis (a gamepad), hotkeys,
//!     the analog dead zone and sensitivity, and the turbo period.
//!
//! Only input lines are read or written. Writing keeps every other line of a file that is there.

use crate::{MAX_CONFIG, is_digits, read_small, write_atomic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;
use wittyplay_file::{Analog, ControlSet, Hotkey, Hotkeys, MAX_PLAYERS, PlayerControls, TARGETS, Turbo, parse_gamepad, target_id};

/// The button names these files use, in RetroPad order (`TARGETS`).
const CFG_BUTTONS: &[&str] = &[
    "b",
    "y",
    "select",
    "start",
    "up",
    "down",
    "left",
    "right",
    "a",
    "x",
    "l",
    "r",
    "l2",
    "r2",
    "l3",
    "r3",
    "l_x_minus",
    "l_x_plus",
    "l_y_minus",
    "l_y_plus",
    "r_x_minus",
    "r_x_plus",
    "r_y_minus",
    "r_y_plus",
];

fn cfg_button(name: &str) -> &'static str {
    CFG_BUTTONS.iter().position(|b| *b == name).map_or("", |i| TARGETS[i])
}

fn cfg_name(target: &str) -> &'static str {
    let i = target_id(target);
    if i >= 0 { CFG_BUTTONS[i as usize] } else { "" }
}

/// The files' hotkey names and the .wittyplay action each is.
const CFG_HOTKEYS: &[(&str, &str)] = &[
    ("input_menu_toggle", "menu"),
    ("input_pause_toggle", "pause"),
    ("input_reset", "reset"),
    ("input_exit_emulator", "exit"),
    ("input_save_state", "saveState"),
    ("input_load_state", "loadState"),
    ("input_state_slot_increase", "nextSlot"),
    ("input_state_slot_decrease", "previousSlot"),
    ("input_toggle_fast_forward", "fastForward"),
    ("input_hold_fast_forward", "fastForwardHold"),
    ("input_hold_slowmotion", "slowMotion"),
    ("input_rewind", "rewind"),
    ("input_frame_advance", "frameAdvance"),
    ("input_screenshot", "screenshot"),
    ("input_recording_toggle", "recordVideo"),
    ("input_toggle_fullscreen", "fullscreen"),
    ("input_audio_mute", "mute"),
    ("input_volume_up", "volumeUp"),
    ("input_volume_down", "volumeDown"),
    ("input_disk_next", "nextDisc"),
    ("input_disk_eject_toggle", "ejectDisc"),
    ("input_shader_next", "nextShader"),
    ("input_cheat_toggle", "cheats"),
    ("input_netplay_game_watch", "netplayChat"),
];

fn cfg_keys() -> &'static BTreeMap<String, String> {
    static M: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m: BTreeMap<String, String> = [
            ("up", "ArrowUp"),
            ("down", "ArrowDown"),
            ("left", "ArrowLeft"),
            ("right", "ArrowRight"),
            ("enter", "Enter"),
            ("kp_enter", "NumpadEnter"),
            ("space", "Space"),
            ("escape", "Escape"),
            ("tab", "Tab"),
            ("backspace", "Backspace"),
            ("shift", "ShiftLeft"),
            ("rshift", "ShiftRight"),
            ("ctrl", "ControlLeft"),
            ("rctrl", "ControlRight"),
            ("alt", "AltLeft"),
            ("ralt", "AltRight"),
            ("insert", "Insert"),
            ("del", "Delete"),
            ("home", "Home"),
            ("end", "End"),
            ("pageup", "PageUp"),
            ("pagedown", "PageDown"),
            ("comma", "Comma"),
            ("period", "Period"),
            ("slash", "Slash"),
            ("backslash", "Backslash"),
            ("semicolon", "Semicolon"),
            ("quote", "Quote"),
            ("leftbracket", "BracketLeft"),
            ("rightbracket", "BracketRight"),
            ("minus", "Minus"),
            ("equals", "Equal"),
            ("tilde", "Backquote"),
            ("backquote", "Backquote"),
            ("capslock", "CapsLock"),
            ("pause", "Pause"),
            ("print", "PrintScreen"),
            ("scroll_lock", "ScrollLock"),
            ("add", "NumpadAdd"),
            ("subtract", "NumpadSubtract"),
            ("multiply", "NumpadMultiply"),
            ("divide", "NumpadDivide"),
            ("kp_period", "NumpadDecimal"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        for c in 'a'..='z' {
            m.insert(c.to_string(), format!("Key{}", c.to_ascii_uppercase()));
        }
        for i in 0..=9 {
            m.insert(format!("num{i}"), format!("Digit{i}"));
            m.insert(format!("keypad{i}"), format!("Numpad{i}"));
        }
        for i in 1..=15 {
            m.insert(format!("f{i}"), format!("F{i}"));
        }
        m
    })
}

fn code_to_cfg() -> &'static BTreeMap<String, String> {
    static M: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        let mut out: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in cfg_keys() {
            match out.get(v) {
                Some(old) if k.len() >= old.len() => {}
                _ => {
                    out.insert(v.clone(), k.clone());
                }
            }
        }
        out
    })
}

/// Go's `strconv.Unquote` for the quoted forms a .cfg holds.
fn unquote(v: &str) -> Option<String> {
    let b = v.as_bytes();
    if b.len() < 2 || b[0] != b[b.len() - 1] {
        return None;
    }
    let inner = &v[1..v.len() - 1];
    match b[0] {
        b'`' => (!inner.contains('`')).then(|| inner.replace('\r', "")),
        b'"' | b'\'' => {
            let q = b[0] as char;
            let mut out = String::new();
            let mut it = inner.chars();
            while let Some(c) = it.next() {
                if c == q || c == '\n' {
                    return None;
                }
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match it.next()? {
                    'a' => out.push('\u{7}'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'v' => out.push('\u{b}'),
                    '\\' => out.push('\\'),
                    '"' if q == '"' => out.push('"'),
                    '\'' if q == '\'' => out.push('\''),
                    'x' => {
                        let h: String = (0..2).filter_map(|_| it.next()).collect();
                        out.push(char::from_u32(u32::from_str_radix(&h, 16).ok()?)?);
                    }
                    'u' => {
                        let h: String = (0..4).filter_map(|_| it.next()).collect();
                        out.push(char::from_u32(u32::from_str_radix(&h, 16).ok()?)?);
                    }
                    _ => return None,
                }
            }
            if q == '\'' && out.chars().count() != 1 {
                return None;
            }
            Some(out)
        }
        _ => None,
    }
}

/// Reads key = "value" lines.
pub(crate) fn cfg_lines(b: &[u8]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw in String::from_utf8_lossy(b).lines() {
        if raw.len() > 64 << 10 {
            break; // a line the scanner can't hold ends the read
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        if out.len() >= 5000 {
            continue;
        }
        let v = v.trim();
        let v = unquote(v).unwrap_or_else(|| v.trim_matches('"').to_string());
        out.insert(k.trim().to_string(), v);
    }
    out
}

/// libretro device numbers.
fn device_name(n: i64) -> Option<&'static str> {
    Some(match n {
        0 => "none",
        1 => "gamepad",
        2 => "mouse",
        3 => "keyboard",
        4 => "lightgun",
        5 => "analog",
        _ => return None,
    })
}

fn device_number(name: &str) -> Option<i64> {
    (0..=5).find(|n| device_name(*n) == Some(name))
}

/// A leading integer as `fmt.Sscanf("%d")` reads one.
fn scan_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    let n = digits.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let end = s.len() - digits.len() + n;
    s[..end].parse().ok()
}

pub(crate) type Remap = (Vec<PlayerControls>, BTreeMap<i64, String>);

pub(crate) fn read_remap(p: &Path) -> Option<Remap> {
    let b = read_small(p, MAX_CONFIG)?;
    let lines = cfg_lines(&b);
    let mut by_player: BTreeMap<i64, PlayerControls> = BTreeMap::new();
    let mut dev = BTreeMap::new();
    for (k, v) in &lines {
        if let Some(rest) = k.strip_prefix("input_libretro_device_p")
            && let Some(n) = scan_int(rest)
            && (1..=MAX_PLAYERS).contains(&n)
        {
            if let Ok(id) = v.parse::<i64>()
                && let Some(d) = device_name(id & 0xff)
            {
                dev.insert(n, d.to_string());
            }
            continue;
        }
        let Some(rest) = k.strip_prefix("input_player") else { continue };
        let Some((num, after)) = rest.split_once("_btn_") else { continue };
        let (n, btn, id) = (num.parse::<i64>(), cfg_button(after), v.parse::<i64>());
        let (Ok(n), Ok(id)) = (n, id) else { continue };
        if !(1..=MAX_PLAYERS).contains(&n) || btn.is_empty() || !(0..16).contains(&id) {
            continue;
        }
        let to = TARGETS[id as usize];
        if to == btn {
            continue;
        }
        by_player
            .entry(n)
            .or_insert_with(|| PlayerControls { player: n, ..PlayerControls::default() })
            .remap
            .insert(btn.to_string(), to.to_string());
    }
    let out: Vec<PlayerControls> = by_player.into_values().collect();
    if out.is_empty() && dev.is_empty() {
        return None;
    }
    Some((out, dev))
}

fn merge_hotkey(have: Option<Hotkey>, add: Hotkey) -> Hotkey {
    let Some(mut out) = have else { return add };
    if !add.keyboard.is_empty() {
        out.keyboard = add.keyboard;
    }
    if !add.gamepad.is_empty() {
        out.gamepad = add.gamepad;
    }
    out
}

pub(crate) fn read_config(p: &Path) -> Option<ControlSet> {
    let mut s = ControlSet::default();
    let b = read_small(p, MAX_CONFIG)?;
    let lines = cfg_lines(&b);
    let mut players: BTreeMap<i64, PlayerControls> = BTreeMap::new();
    let mut any = false;
    for (k, v) in &lines {
        if v.is_empty() || v == "nul" {
            continue;
        }
        if let Some(rest) = k.strip_prefix("input_player") {
            let Some((num, name)) = rest.split_once('_') else { continue };
            let Ok(n) = num.parse::<i64>() else { continue };
            if !(1..=MAX_PLAYERS).contains(&n) {
                continue;
            }
            let (mut kind, mut name) = ("key", name);
            for sfx in ["_btn", "_axis"] {
                if let Some(stripped) = name.strip_suffix(sfx) {
                    kind = &sfx[1..];
                    name = stripped;
                }
            }
            let t = cfg_button(name);
            if t.is_empty() {
                continue;
            }
            if kind == "key" {
                if let Some(code) = cfg_keys().get(v) {
                    players
                        .entry(n)
                        .or_insert_with(|| PlayerControls { player: n, ..PlayerControls::default() })
                        .keyboard
                        .insert(t.to_string(), code.clone());
                    any = true;
                }
            } else if let Some(g) = pad_from_cfg(kind, v) {
                players
                    .entry(n)
                    .or_insert_with(|| PlayerControls { player: n, ..PlayerControls::default() })
                    .gamepad
                    .insert(t.to_string(), g);
                any = true;
            }
            continue;
        }
        let (base, kind) = match k.strip_suffix("_btn") {
            Some(b) => (b, "btn"),
            None => (k.as_str(), "key"),
        };
        let action = CFG_HOTKEYS.iter().find(|(n, _)| *n == base).map(|(_, a)| *a);
        if action.is_some() || base == "input_enable_hotkey" {
            let mut hk = Hotkey::default();
            if kind == "key" {
                let Some(code) = cfg_keys().get(v) else { continue };
                hk.keyboard = code.clone();
            } else if let Some(g) = pad_from_cfg("btn", v) {
                hk.gamepad = g;
            } else {
                continue;
            }
            let h = s.hotkeys.get_or_insert_with(Hotkeys::default);
            match action {
                None => h.enable = Some(merge_hotkey(h.enable.take(), hk)),
                Some(a) => {
                    let have = h.actions.remove(a);
                    h.actions.insert(a.to_string(), merge_hotkey(have, hk));
                }
            }
            any = true;
            continue;
        }
        let Ok(f) = v.parse::<f64>() else { continue };
        if f.is_nan() {
            continue;
        }
        match k.as_str() {
            "input_analog_deadzone" if (0.0..=0.9).contains(&f) => {
                s.analog.get_or_insert_with(Analog::default).deadzone = Some(f);
                any = true;
            }
            "input_analog_sensitivity" if (0.1..=5.0).contains(&f) => {
                s.analog.get_or_insert_with(Analog::default).sensitivity = Some(f);
                any = true;
            }
            "input_turbo_period" if (2.0..=60.0).contains(&f) => {
                let rate = (60.0 / f * 10.0).round() / 10.0;
                s.turbo = Some(Turbo { rate: rate.clamp(1.0, 30.0), ..Turbo::default() });
                any = true;
            }
            _ => {}
        }
    }
    s.players = players.into_values().collect();
    any.then_some(s)
}

/// Reads "3", "h0up" (a _btn value) or "+1", "-2" (an _axis value).
fn pad_from_cfg(kind: &str, v: &str) -> Option<String> {
    let out = if kind == "axis" && v.len() >= 2 && (v.starts_with('+') || v.starts_with('-')) && is_digits(&v[1..]) {
        format!("axis:{}{}", &v[1..], &v[..1])
    } else if kind == "btn" && is_digits(v) {
        format!("button:{v}")
    } else if kind == "btn" && v.starts_with('h') {
        let n = v[1..].bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        format!("hat:{}:{}", &v[1..=n], &v[n + 1..])
    } else {
        return None;
    };
    parse_gamepad(&out).map(|_| out)
}

/// Writes a binding as a _btn or _axis value.
fn pad_to_cfg(s: &str) -> Option<(&'static str, String)> {
    let b = parse_gamepad(s)?;
    if let Some(n) = b.button {
        return Some(("btn", n.to_string()));
    }
    if let Some(n) = b.hat {
        let d = ["", "up", "right", "down", "left"].get(b.dir as usize).copied().unwrap_or("");
        return Some(("btn", format!("h{n}{d}")));
    }
    let n = b.axis?;
    Some(("axis", format!("{}{n}", if b.dir < 0 { '-' } else { '+' })))
}

/// The lines a control set gives the .rmp file.
pub(crate) fn remap_lines(s: &ControlSet) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in &s.players {
        for (from, to) in &p.remap {
            let id = target_id(to);
            if (0..16).contains(&id) && target_id(from) < 16 {
                out.insert(format!("input_player{}_btn_{}", p.player, cfg_name(from)), id.to_string());
            }
        }
        if !p.device.is_empty()
            && let Some(n) = device_number(&p.device)
        {
            out.insert(format!("input_libretro_device_p{}", p.player), n.to_string());
        }
    }
    out
}

/// The lines a control set gives the .cfg file.
pub(crate) fn config_lines(s: &ControlSet) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in &s.players {
        for (t, code) in &p.keyboard {
            if let Some(k) = code_to_cfg().get(code) {
                out.insert(format!("input_player{}_{}", p.player, cfg_name(t)), k.clone());
            }
        }
        for (t, g) in &p.gamepad {
            if let Some((kind, v)) = pad_to_cfg(g) {
                out.insert(format!("input_player{}_{}_{}", p.player, cfg_name(t), kind), v);
            }
        }
    }
    if let Some(h) = &s.hotkeys {
        let put = |out: &mut BTreeMap<String, String>, base: &str, k: &Hotkey| {
            if let Some(c) = code_to_cfg().get(&k.keyboard)
                && !k.keyboard.contains('+')
            {
                out.insert(base.to_string(), c.clone());
            }
            if let Some(("btn", v)) = pad_to_cfg(&k.gamepad) {
                out.insert(format!("{base}_btn"), v);
            }
        };
        if let Some(e) = &h.enable {
            put(&mut out, "input_enable_hotkey", e);
        }
        for (base, action) in CFG_HOTKEYS {
            if let Some(k) = h.actions.get(*action) {
                put(&mut out, base, k);
            }
        }
    }
    if let Some(a) = &s.analog {
        if let Some(d) = a.deadzone {
            out.insert("input_analog_deadzone".into(), format!("{d:.6}"));
        }
        if let Some(d) = a.sensitivity {
            out.insert("input_analog_sensitivity".into(), format!("{d:.6}"));
        }
    }
    if let Some(t) = &s.turbo
        && t.rate > 0.0
    {
        out.insert("input_turbo_period".into(), format!("{}", (60.0 / t.rate).round() as i64));
    }
    out
}

fn go_quote(v: &str) -> String {
    let mut o = String::from("\"");
    for c in v.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Sets lines in a key = "value" file, keeping every other line, and writes it when anything
/// changed. A file that can't be read whole is left alone.
pub(crate) fn merge_config_file(p: &Path, set: &BTreeMap<String, String>) -> Result<bool, String> {
    if set.is_empty() {
        return Ok(false);
    }
    let mut old = Vec::new();
    if std::fs::symlink_metadata(p).is_ok() {
        old = read_small(p, MAX_CONFIG).ok_or_else(|| format!("{} can't be read: left alone", p.display()))?;
    }
    let mut done = BTreeSet::new();
    let mut out = String::new();
    let mut changed = false;
    for line in String::from_utf8_lossy(&old).lines() {
        if let Some((k, _)) = line.split_once('=') {
            let k = k.trim();
            if let Some(v) = set.get(k)
                && !line.trim().starts_with('#')
            {
                let nl = format!("{k} = {}", go_quote(v));
                changed = changed || nl != line.trim();
                out.push_str(&nl);
                out.push('\n');
                done.insert(k.to_string());
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    for (k, v) in set {
        if !done.contains(k) {
            out.push_str(&format!("{k} = {}\n", go_quote(v)));
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    write_atomic(p, out.as_bytes()).map_err(|e| e.to_string())?;
    Ok(true)
}
