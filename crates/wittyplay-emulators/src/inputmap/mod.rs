// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes the keyboard bindings each standalone emulator needs so that the keys WittyPlay injects
//! for a player's pad (see [`wittyplay_inputagent::KeyMap`]) press that player's buttons. Nothing
//! else would: out of the box an emulator binds only its own default keys, or none at all.
//!
//! Every emulator names keys its own way, and often differently on each host OS because it reads
//! the OS's own keyboard backend, so each notation here was taken from the emulator's source at the
//! version WittyPlay pins (cited at each emulator below). Where a notation couldn't be verified for
//! an OS, [`targets`] refuses that OS rather than guess.
//!
//! Two assumptions every notation shares: the keyboard layout is US, and on X11 the keypad's keys
//! arrive as `KP_0`..`KP_9` (NumLock on), the way xdotool's keysyms name them.

mod hostkeys;
mod table;

use std::collections::BTreeMap;

use crate::configfile::Value;
pub use hostkeys::{HostKeyInfo, host_key, qt_key, sdl_scancode};
use hostkeys::{HostKeyInfo as HostKey, lookup};
use table::{EMULATORS, Emulator};

/// Gives each of four players' RetroPad buttons an X keysym name, as
/// [`wittyplay_inputagent::KeyMap`].
pub type KeyMap = wittyplay_inputagent::KeyMap;

/// One value to set in an emulator's settings. `file` is relative to the emulator's settings
/// folder, with forward slashes. `format` is `ini`, `toml`, `yaml`, `xml` or `json`, and `path`
/// names the value as [`crate::configfile`] does: ini `[section, key]`; toml `[table..., key]`; yaml
/// `[key, ...]`; xml `[element, ...]`; json `[key, ...]`. In JSON the value may also be a whole list
/// or object, which replaces what the file had there.
///
/// A target with no `path` is a whole file: `value` is its complete text, to be written as it is.
/// That is for a file that holds nothing but these bindings in a shape the config editor can't
/// edit (a list of repeated elements).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// The file, relative to the emulator's settings folder.
    pub file: String,
    /// The file's format.
    pub format: String,
    /// Where in the file; empty for a whole file.
    pub path: Vec<String>,
    /// What it becomes.
    pub value: Value,
}

/// The supported host OSes, as Go's `GOOS` names them.
pub const ALL_OS: [&str; 3] = ["linux", "darwin", "windows"];

/// Why [`targets`] refused.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InputMapError(pub String);

fn err<T>(s: String) -> Result<T, InputMapError> {
    Err(InputMapError(s))
}

/// One button bound to one key.
pub(crate) struct Bound {
    pub button: &'static str,
    pub key: &'static HostKey,
}

fn emulator(name: &str) -> Option<&'static Emulator> {
    EMULATORS.get(name)
}

/// Says whether this package maps keys for an emulator on at least one host OS.
pub fn supported(emulator_id: &str) -> bool {
    emulator(emulator_id).is_some()
}

/// Says whether the emulator's key notation on `goos` was verified, so [`targets`] can produce
/// bindings for it there.
pub fn supported_on(emulator_id: &str, goos: &str) -> bool {
    emulator(emulator_id).is_some_and(|e| e.oses.contains(&goos))
}

/// How many players the emulator's keyboard bindings can give keys of their own; 0 for an emulator
/// this package doesn't know.
pub fn players(emulator_id: &str) -> usize {
    emulator(emulator_id).map_or(0, |e| e.players)
}

/// Every binding for players 1 to [`players`] on host `goos`. A button a player has no key for is
/// left out. It's an error for a key to be one this package can't name, or for two buttons to come
/// out as the same key in the emulator's notation, since one would shadow the other.
pub fn targets(emulator_id: &str, goos: &str, keys: &KeyMap) -> Result<Vec<Target>, InputMapError> {
    let Some(e) = emulator(emulator_id) else {
        return err(format!("inputmap: no key mapping for the emulator {emulator_id:?}"));
    };
    if !e.oses.contains(&goos) {
        return err(format!("inputmap: {emulator_id}'s key names on {goos} weren't verified, so they aren't written"));
    }
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut all: Vec<Vec<Bound>> = Vec::new();
    for (p, player_keys) in keys.iter().enumerate().take(e.players) {
        let mut bound = Vec::new();
        for b in &e.buttons {
            let Some(sym) = player_keys.get(*b).filter(|s| !s.is_empty()) else { continue };
            let Some(k) = lookup(sym) else {
                return err(format!("inputmap: player {}'s {b} key {sym:?} isn't one that can be mapped", p + 1));
            };
            let id = (e.ident)(goos, k);
            let who = format!("player {}'s {b}", p + 1);
            if let Some(other) = seen.get(&id) {
                return err(format!("inputmap: {other} and {who} are the same key to {emulator_id}"));
            }
            seen.insert(id, who);
            bound.push(Bound { button: b, key: k });
        }
        all.push(bound);
    }
    Ok((e.build)(goos, &all))
}

/// Lists the keys in `keys`, for the players [`targets`] maps, that the emulator takes for itself
/// on `goos` before a game sees them, so binding them does nothing, or that it acts on as well as
/// passing them on, so binding them does something else too.
pub fn reserved(emulator_id: &str, _goos: &str, keys: &KeyMap) -> Vec<String> {
    let taken: &[&str] = match emulator_id {
        // core/sdl/sdl.cpp (v2.7): F11 with no modifier toggles full screen and isn't passed on.
        "flycast" => &["F11"],
        // ConfigurationState.LoadDefault (1.3.3): the hotkeys toggle VSync (F1), mute (F2), show
        // the UI (F4), pause (F5) and take a screenshot (F8), read from the same keyboard as the
        // players' keys.
        "ryujinx" => &["F1", "F2", "F4", "F5", "F8"],
        // src/qt_common/config/uisettings.cpp default_hotkeys (build-160): Qt shortcuts with no
        // modifier, which Qt takes before the game window sees the key.
        "lichii" => &["minus", "equal", "F4", "F5", "F6", "F8", "F9", "F10", "F11", "Escape"],
        _ => &[],
    };
    let mut out = Vec::new();
    let Some(e) = emulator(emulator_id) else { return out };
    for (p, player_keys) in keys.iter().enumerate().take(e.players) {
        for b in &e.buttons {
            if let Some(k) = player_keys.get(*b)
                && taken.contains(&k.as_str())
            {
                out.push(format!("player {}'s {b} ({k})", p + 1));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
