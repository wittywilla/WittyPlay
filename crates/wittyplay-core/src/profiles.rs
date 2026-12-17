// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A profile is one person's named mapping for a controller: what each of a console's buttons is
//! pressed by, and how sticks and triggers behave. Profiles are written by clients and by hand in
//! files people swap, so nothing here trusts them. Which one applies is decided in
//! [`resolve_profile`].

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};

use crate::controls::{
    Binding, MAX_PAD_AXIS, RETRO_BUTTONS, TARGET_COUNT, check_key_name, default_gamepad_for, default_keyboard_for, go_f64, pad_for, targets,
};
use crate::util::is_control_or_format;

/// A profile for a gamepad.
pub const PROFILE_GAMEPAD: &str = "gamepad";
/// A profile for a keyboard.
pub const PROFILE_KEYBOARD: &str = "keyboard";
/// The controller of every keyboard profile.
pub const CONTROLLER_KEYBOARD: &str = "keyboard";

/// Most profiles a person can store.
pub const MAX_PROFILES: usize = 200;
/// Largest one profile can be as JSON.
pub const MAX_PROFILE_SIZE: usize = 16 << 10;
/// Largest file of profiles to import.
pub const MAX_IMPORT_SIZE: usize = 256 << 10;
/// Most profiles in one import.
pub const MAX_IMPORT_ENTRIES: usize = 100;
const MAX_PROFILE_NAME: usize = 60;
const MAX_MODEL_NAME: usize = 120;

/// Names the files profiles are exported to.
pub const PROFILE_FORMAT: &str = "wittyplay-controller-profiles";

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Writes an integer-keyed map with its keys in text order, as Go's encoder did.
fn ser_int_map<K: ToString, V: Serialize, S: Serializer>(m: &BTreeMap<K, V>, s: S) -> Result<S::Ok, S::Error> {
    let sorted: BTreeMap<String, &V> = m.iter().map(|(k, v)| (k.to_string(), v)).collect();
    sorted.serialize(s)
}

fn ser_calibration<S: Serializer>(m: &BTreeMap<i32, [f64; 3]>, s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct W<'a>(#[serde(serialize_with = "ser_triple")] &'a [f64; 3]);
    fn ser_triple<S: Serializer>(t: &&[f64; 3], s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = s.serialize_seq(Some(3))?;
        for v in t.iter() {
            struct F(f64);
            impl Serialize for F {
                fn serialize<S2: Serializer>(&self, s: S2) -> Result<S2::Ok, S2::Error> {
                    go_f64(&self.0, s)
                }
            }
            seq.serialize_element(&F(*v))?;
        }
        seq.end()
    }
    let sorted: BTreeMap<String, W> = m.iter().map(|(k, v)| (k.to_string(), W(v))).collect();
    sorted.serialize(s)
}

/// How a controller behaves, apart from which button is which. Zero values mean the console's
/// default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileOptions {
    /// Up to 0.6: how far a stick moves before it counts.
    #[serde(skip_serializing_if = "is_default", serialize_with = "go_f64")]
    pub deadzone: f64,
    /// 0.1 to 0.9: how far an axis moves to press a button.
    #[serde(skip_serializing_if = "is_default", serialize_with = "go_f64")]
    pub threshold: f64,
    /// The left stick also steers the D-pad.
    #[serde(rename = "stickDpad", skip_serializing_if = "Option::is_none")]
    pub stick_dpad: Option<bool>,
    /// Buttons that repeat while held.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub turbo: Vec<i32>,
    /// 2 to 30 presses a second.
    #[serde(rename = "turboHz", skip_serializing_if = "is_default")]
    pub turbo_hz: i32,
    /// Rumble is off.
    #[serde(rename = "noRumble", skip_serializing_if = "is_default")]
    pub no_rumble: bool,
    /// The stick that moves an aimed pointer (a Wii Remote's) instead of reaching the game: "left",
    /// "right" or "off"; empty is the console's default.
    #[serde(rename = "pointerStick", skip_serializing_if = "is_default")]
    pub pointer_stick: String,
    /// How fast the pointer moves, 0.25 to 4 times the usual.
    #[serde(rename = "pointerSpeed", skip_serializing_if = "is_default", serialize_with = "go_f64")]
    pub pointer_speed: f64,
    /// Per axis, where it reads at its lowest, at rest and at its highest.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", serialize_with = "ser_calibration")]
    pub calibration: BTreeMap<i32, [f64; 3]>,
}

/// One mapping. Its scope is `controller`, `console` and `game`: each may be left empty to mean
/// any.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Its id.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// `gamepad` or `keyboard`.
    pub kind: String,
    /// `054c:0ce6`, `id:<model name>`, `keyboard`, or "" for any.
    pub controller: String,
    /// For showing, as the browser described the model.
    #[serde(rename = "controllerName", skip_serializing_if = "is_default")]
    pub controller_name: String,
    /// The console it is for, or "" for any.
    #[serde(skip_serializing_if = "is_default")]
    pub console: String,
    /// The game it is for, or 0 for any.
    #[serde(skip_serializing_if = "is_default")]
    pub game: i64,
    /// Filled in by the server.
    #[serde(rename = "gameTitle", skip_serializing_if = "is_default")]
    pub game_title: String,
    /// The numbers in `map` are what this model reports in this browser, because it isn't a pad
    /// whose buttons we can put in standard order. Such a profile applies only to a pad in the same
    /// state. Everything else uses W3C standard numbers.
    #[serde(skip_serializing_if = "is_default")]
    pub raw: bool,
    /// Of the profiles with the same scope, the one in use.
    pub active: bool,
    /// What it changes; `None` means nothing presses it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", serialize_with = "ser_int_map")]
    pub map: BTreeMap<i32, Option<Binding>>,
    /// Keyboard: `KeyboardEvent.code` names.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", serialize_with = "ser_int_map")]
    pub keys: BTreeMap<i32, String>,
    /// How it behaves.
    pub options: ProfileOptions,
    /// When it last changed.
    #[serde(rename = "updatedAt")]
    pub updated_at: i64,
}

static MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{4}:[0-9a-f]{4}$").expect("pattern"));

/// Whether this is a `vendor:product` controller model.
pub fn is_model(s: &str) -> bool {
    MODEL_RE.is_match(s)
}

/// Takes out what shouldn't be in a name: control characters, and the invisible format characters
/// that can make text read differently from what it says.
fn tidy_text(s: &str) -> String {
    s.chars().filter(|c| !is_control_or_format(*c)).collect::<String>().trim().to_string()
}

fn truncate_runes(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Checks a profile from outside and returns the one form the server keeps: fields nobody knows
/// are gone. `console_ok` says which consoles exist for this account.
pub fn clean_profile(p: &Profile, console_ok: impl Fn(&str) -> bool) -> Result<Profile, String> {
    let name = tidy_text(&p.name);
    if name.is_empty() {
        return Err("a profile needs a name".into());
    }
    if name.chars().count() > MAX_PROFILE_NAME {
        return Err(format!("a profile's name can be up to {MAX_PROFILE_NAME} characters"));
    }
    let mut out = Profile {
        id: p.id,
        name,
        kind: p.kind.clone(),
        controller: p.controller.clone(),
        console: p.console.clone(),
        game: p.game,
        raw: p.raw,
        active: p.active,
        ..Profile::default()
    };
    let too_many = || "this profile has too many mappings".to_string();
    let not_pressable = |id: i32| format!("{id} is not something a controller can press");
    match p.kind.as_str() {
        PROFILE_GAMEPAD => {
            if !p.keys.is_empty() {
                return Err("a gamepad profile can't have keys".into());
            }
            if p.controller.is_empty() {
                if p.raw {
                    return Err("a profile of a pad's own numbers needs that pad's model".into());
                }
            } else if is_model(&p.controller) {
            } else if let Some(m) = p.controller.strip_prefix("id:") {
                check_model_name(m)?;
            } else {
                return Err("this controller model can't be read".into());
            }
            if p.map.len() > TARGET_COUNT as usize {
                return Err(too_many());
            }
            for (&id, b) in &p.map {
                if !(0..TARGET_COUNT).contains(&id) {
                    return Err(not_pressable(id));
                }
                match b {
                    None => {
                        out.map.insert(id, None);
                    }
                    Some(b) => {
                        b.check()?;
                        out.map.insert(id, Some(*b));
                    }
                }
            }
        }
        PROFILE_KEYBOARD => {
            if !p.map.is_empty() {
                return Err("a keyboard profile can't have gamepad buttons".into());
            }
            if p.raw || (!p.controller.is_empty() && p.controller != CONTROLLER_KEYBOARD) {
                return Err("a keyboard profile is for keyboards".into());
            }
            out.controller = CONTROLLER_KEYBOARD.into();
            if p.keys.len() > TARGET_COUNT as usize {
                return Err(too_many());
            }
            for (&id, k) in &p.keys {
                if !(0..TARGET_COUNT).contains(&id) {
                    return Err(not_pressable(id));
                }
                check_key_name(k)?;
                out.keys.insert(id, k.clone());
            }
        }
        _ => return Err("a profile is for a gamepad or a keyboard".into()),
    }
    if !p.controller_name.is_empty() {
        out.controller_name = truncate_runes(&tidy_text(&p.controller_name), MAX_MODEL_NAME);
    }
    if !p.console.is_empty() && !console_ok(&p.console) {
        return Err(format!("there is no console called {}", crate::settings::quote(&truncate_runes(&p.console, 20))));
    }
    if p.game < 0 {
        return Err("this game can't be read".into());
    }
    if p.game != 0 && p.console.is_empty() {
        return Err("a profile for one game has to name its console".into());
    }
    out.options = clean_options(&p.options)?;
    if serde_json::to_vec(&out).map_or(true, |b| b.len() > MAX_PROFILE_SIZE) {
        return Err("this profile is too large".into());
    }
    Ok(out)
}

fn check_model_name(s: &str) -> Result<(), String> {
    if s.is_empty() || s.chars().count() > MAX_MODEL_NAME || s.chars().any(is_control_or_format) {
        return Err("this controller model can't be read".into());
    }
    Ok(())
}

fn clean_options(o: &ProfileOptions) -> Result<ProfileOptions, String> {
    let bad = |v: f64| !v.is_finite();
    if bad(o.deadzone) || !(0.0..=0.6).contains(&o.deadzone) {
        return Err("a stick's dead zone must be between 0 and 0.6".into());
    }
    if bad(o.threshold) || (o.threshold != 0.0 && !(0.1..=0.9).contains(&o.threshold)) {
        return Err("a press point must be between 0.1 and 0.9".into());
    }
    if o.turbo_hz != 0 && !(2..=30).contains(&o.turbo_hz) {
        return Err("turbo must be between 2 and 30 presses a second".into());
    }
    match o.pointer_stick.as_str() {
        "" | "off" | "left" | "right" => {}
        _ => return Err("the pointer moves with the left stick, the right stick or neither".into()),
    }
    if bad(o.pointer_speed) || (o.pointer_speed != 0.0 && !(0.25..=4.0).contains(&o.pointer_speed)) {
        return Err("the pointer's speed must be between 0.25 and 4".into());
    }
    let mut out = ProfileOptions {
        deadzone: o.deadzone,
        threshold: o.threshold,
        stick_dpad: o.stick_dpad,
        turbo_hz: o.turbo_hz,
        no_rumble: o.no_rumble,
        pointer_stick: o.pointer_stick.clone(),
        pointer_speed: o.pointer_speed,
        ..ProfileOptions::default()
    };
    for &id in &o.turbo {
        if !(0..RETRO_BUTTONS).contains(&id) {
            return Err("turbo works on buttons".into());
        }
        if !out.turbo.contains(&id) {
            out.turbo.push(id);
        }
    }
    if o.calibration.len() > MAX_PAD_AXIS as usize {
        return Err("this profile calibrates too many axes".into());
    }
    for (&axis, c) in &o.calibration {
        if !(0..MAX_PAD_AXIS).contains(&axis) {
            return Err("this profile calibrates an axis that can't exist".into());
        }
        for &v in c {
            if bad(v) || !(-4.0..=4.0).contains(&v) {
                // a hat at rest reads a little above 3
                return Err("this profile's calibration is out of range".into());
            }
        }
        if !(c[0] < c[1] && c[1] < c[2]) {
            return Err("this profile's calibration is out of order".into());
        }
        out.calibration.insert(axis, *c);
    }
    Ok(out)
}

/// Picks the profile for a controller on a console and game. The most specific wins, and a game
/// outranks a console, which outranks a controller:
///
/// 1. this game and this controller
/// 2. this game, any controller
/// 3. this console and this controller
/// 4. this console, any controller
/// 5. this controller, on anything
/// 6. any controller, on anything
///
/// With none of these the console's defaults apply. `raw` says the pad is one whose numbers can't
/// be put in standard order: only a profile of its own numbers can apply.
pub fn resolve_profile<'a>(list: &'a [Profile], kind: &str, controller: &str, console: &str, game: i64, raw: bool) -> Option<&'a Profile> {
    let mut best: Option<&Profile> = None;
    let mut best_rank = 0;
    for p in list {
        if !p.active || p.kind != kind {
            continue;
        }
        if kind == PROFILE_GAMEPAD && p.raw != raw {
            continue;
        }
        if !p.controller.is_empty() && p.controller != controller {
            continue;
        }
        if !p.console.is_empty() && p.console != console {
            continue;
        }
        if p.game != 0 && p.game != game {
            continue;
        }
        let named = !p.controller.is_empty();
        let rank = match (p.game != 0, !p.console.is_empty(), named) {
            (true, _, true) => 6,
            (true, _, false) => 5,
            (false, true, true) => 4,
            (false, true, false) => 3,
            (false, false, true) => 2,
            (false, false, false) => 1,
        };
        if rank > best_rank || (rank == best_rank && best.is_some_and(|b| p.updated_at > b.updated_at)) {
            best = Some(p);
            best_rank = rank;
        }
    }
    best
}

/// What each of a console's targets is pressed by under a profile: the console's default, changed
/// by what the profile says. A profile of a pad's own numbers starts from nothing, as the defaults
/// use standard numbers.
pub fn effective_map(console_id: &str, p: Option<&Profile>) -> BTreeMap<i32, Binding> {
    let mut out = match p {
        Some(p) if p.raw => BTreeMap::new(),
        _ => default_gamepad_for(console_id),
    };
    let Some(p) = p else { return out };
    let known: Vec<i32> = targets(console_id).iter().map(|t| t.id).collect();
    for (&id, b) in &p.map {
        match b {
            None => {
                out.remove(&id);
            }
            Some(b) if known.contains(&id) => {
                out.insert(id, *b);
            }
            Some(_) => {}
        }
    }
    out
}

/// [`effective_map`] for a keyboard. A key does one thing, so a key the profile uses leaves the
/// default it would otherwise also press.
pub fn effective_keys(console_id: &str, p: Option<&Profile>) -> BTreeMap<i32, String> {
    let mut out = default_keyboard_for(console_id);
    let Some(p) = p else { return out };
    let known: Vec<i32> = targets(console_id).iter().map(|t| t.id).collect();
    for (&id, k) in &p.keys {
        if !known.contains(&id) {
            continue;
        }
        out.retain(|_, v| v != k);
        out.insert(id, k.clone());
    }
    out
}

/// How a controller behaves under a profile.
pub fn effective_options(console_id: &str, p: Option<&Profile>) -> ProfileOptions {
    let mut out = default_options(console_id);
    let Some(p) = p else { return out };
    let o = &p.options;
    if o.deadzone != 0.0 {
        out.deadzone = o.deadzone;
    }
    if o.threshold != 0.0 {
        out.threshold = o.threshold;
    }
    if o.stick_dpad.is_some() {
        out.stick_dpad = o.stick_dpad;
    }
    if o.turbo_hz != 0 {
        out.turbo_hz = o.turbo_hz;
    }
    if !o.pointer_stick.is_empty() {
        out.pointer_stick = o.pointer_stick.clone();
    }
    if o.pointer_speed != 0.0 {
        out.pointer_speed = o.pointer_speed;
    }
    out.turbo = o.turbo.clone();
    out.no_rumble = o.no_rumble;
    out.calibration = o.calibration.clone();
    out
}

/// A piece of an untrusted name, safe to say back in a message.
pub fn short_text(s: &str) -> String {
    truncate_runes(&tidy_text(s), MAX_PROFILE_NAME)
}

/// How a console's controller behaves until someone changes it. A console with no stick lets the
/// left stick steer its D-pad, and one aimed with a pointer (the Wii) lets the right stick move it,
/// as a pad's right stick aims in the console's own emulator.
pub fn default_options(console_id: &str) -> ProfileOptions {
    let pad = pad_for(console_id);
    let mut o = ProfileOptions { deadzone: 0.15, threshold: 0.5, stick_dpad: Some(!pad.sticks), turbo_hz: 12, ..ProfileOptions::default() };
    if pad.aim {
        o.pointer_stick = "right".into();
        o.pointer_speed = 1.0;
    }
    o
}

/// An exported file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileFile {
    /// Always [`PROFILE_FORMAT`].
    pub format: String,
    /// The version of the format.
    pub version: i32,
    /// The profiles.
    pub profiles: Vec<Profile>,
}

/// Reads a file someone wants to import, entirely untrusted: limited in size and count, and with
/// every profile still to go through [`clean_profile`].
pub fn parse_profile_file(b: &[u8]) -> Result<Vec<Profile>, String> {
    if b.len() > MAX_IMPORT_SIZE {
        return Err("this file is too large".into());
    }
    let f = serde_json::Deserializer::from_slice(b).into_iter::<ProfileFile>().next();
    let f = match f {
        Some(Ok(f)) if f.format == PROFILE_FORMAT => f,
        _ => return Err("this isn't a controller profile file".into()),
    };
    if f.version != 1 {
        return Err("this file was made by a newer version; update this server first".into());
    }
    if f.profiles.is_empty() {
        return Err("this file has no profiles in it".into());
    }
    if f.profiles.len() > MAX_IMPORT_ENTRIES {
        return Err(format!("this file has more than {MAX_IMPORT_ENTRIES} profiles"));
    }
    Ok(f.profiles)
}
