// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which X key each button presses.

use std::collections::BTreeMap;

use crate::agent::Error;

/// How many pads the agent gives keys to.
pub const MAX_PLAYERS: usize = 4;

/// Names a pad's buttons by their bit in a pad message (libretro's joypad order), and then the two
/// sticks' directions, which become keys past a threshold. These names are the keys of a
/// [`KeyMap`].
pub const BUTTONS: [&str; 24] = [
    "b", "y", "select", "start", "up", "down", "left", "right", "a", "x", "l", "r", "l2", "r2", "l3", "r3", "lup", "ldown", "lleft",
    "lright", "rup", "rdown", "rleft", "rright",
];

/// Says which X key each button of each player presses. An administrator can change it (the
/// `keys.p1` to `keys.p4` settings) to match the keys an emulator already knows.
pub type KeyMap = [BTreeMap<String, String>; MAX_PLAYERS];

/// The Go `DefaultKeys` is a function; this alias keeps its name findable.
pub type DefaultKeys = KeyMap;

/// The map used when nothing else is set. An emulator's own settings have to map these keys to its
/// pads; an image ships settings that do. Player 4's use the function keys, which some emulators
/// keep for themselves, so those are the first to change.
pub fn default_keys() -> KeyMap {
    fn row(keys: &[&str]) -> BTreeMap<String, String> {
        keys.iter().enumerate().filter(|(_, k)| !k.is_empty()).map(|(i, k)| (BUTTONS[i].to_string(), (*k).to_string())).collect()
    }
    [
        row(&[
            "z",
            "a",
            "BackSpace",
            "Return",
            "Up",
            "Down",
            "Left",
            "Right",
            "x",
            "s",
            "q",
            "w",
            "e",
            "r",
            "d",
            "f",
            "i",
            "k",
            "j",
            "l",
            "t",
            "g",
            "v",
            "b",
        ]),
        row(&[
            "KP_2",
            "KP_1",
            "KP_Subtract",
            "KP_Add",
            "Home",
            "End",
            "Delete",
            "Next",
            "KP_3",
            "KP_5",
            "KP_4",
            "KP_6",
            "KP_7",
            "KP_9",
            "KP_0",
            "KP_Decimal",
            "KP_8",
            "KP_Divide",
            "KP_Multiply",
            "Prior",
            "c",
            "h",
            "Insert",
            "space",
        ]),
        row(&[
            "1",
            "2",
            "3",
            "4",
            "5",
            "6",
            "7",
            "8",
            "9",
            "0",
            "m",
            "n",
            "o",
            "p",
            "u",
            "y",
            "minus",
            "equal",
            "bracketleft",
            "bracketright",
        ]),
        row(&[
            "F1",
            "F2",
            "F3",
            "F4",
            "F5",
            "F6",
            "F7",
            "F8",
            "F9",
            "F10",
            "F11",
            "F12",
            "semicolon",
            "apostrophe",
            "comma",
            "period",
            "slash",
            "backslash",
            "grave",
            "Tab",
        ]),
    ]
}

/// Whether this could be an X key's name: 1 to 32 of letters, digits and underscores. A key reaches
/// `xdotool`'s command line, so nothing else gets through.
pub fn key_name_ok(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Reads a [`KeyMap`] from JSON (a list of up to four objects, button name to X key name) laid over
/// the defaults. A name that isn't a button, or a key that couldn't be an X key name, is refused.
/// An empty key takes that button's key away.
pub fn parse_keys(js: &str) -> Result<KeyMap, Error> {
    let mut km = default_keys();
    if js.is_empty() {
        return Ok(km);
    }
    let input: Vec<Option<BTreeMap<String, String>>> = match serde_json::from_str(js) {
        Ok(v) if Vec::len(&v) <= MAX_PLAYERS => v,
        _ => return Err(Error::Message("the key map is unreadable".into())),
    };
    for (p, m) in input.into_iter().enumerate() {
        for (button, key) in m.unwrap_or_default() {
            if !BUTTONS.contains(&button.as_str()) {
                return Err(Error::Message(format!("there's no button named {button:?}")));
            }
            if key.is_empty() {
                km[p].remove(&button);
                continue;
            }
            if !key_name_ok(&key) {
                return Err(Error::Message(format!("{key:?} can't be a key's name")));
            }
            km[p].insert(button, key);
        }
    }
    Ok(km)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four players' pads can't press each other's buttons, whatever the default map becomes.
    #[test]
    fn players_never_share_a_key() {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (p, m) in default_keys().iter().enumerate() {
            assert!(m.len() >= 16, "player {} has keys for only {} buttons", p + 1, m.len());
            for (button, key) in m {
                assert!(BUTTONS.contains(&button.as_str()) && key_name_ok(key), "player {}: {button} -> {key:?}", p + 1);
                if let Some(other) = seen.insert(key.clone(), p) {
                    panic!("{key:?} is both player {}'s and player {}'s", other + 1, p + 1);
                }
            }
        }
    }

    #[test]
    fn parse_keys_lays_over_the_defaults() {
        let km = parse_keys(r#"[{"a":"c","b":""},{},{"start":"F13"}]"#).unwrap();
        assert!(km[0]["a"] == "c" && km[0]["y"] == "a" && km[2]["start"] == "F13" && km[1]["a"] == "KP_3", "{km:?}");
        assert!(!km[0].contains_key("b"), "an emptied key is still pressed");
        assert_eq!(parse_keys("").unwrap(), default_keys());
        for bad in [
            r#"[{"a":"x y"}]"#,
            r#"[{"a":"--window"}]"#,
            r#"[{"a":"$(reboot)"}]"#,
            r#"[{"fire":"z"}]"#,
            "[{},{},{},{},{}]",
            r#"{"a":"z"}"#,
            "nope",
        ] {
            assert!(parse_keys(bad).is_err(), "{bad} was accepted");
        }
    }
}
