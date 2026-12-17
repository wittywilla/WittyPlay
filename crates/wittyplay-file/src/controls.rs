//! Controls (version 2): how a game is played with the controllers in people's hands. Per-player
//! button maps for gamepads, keyboards and mice, hotkeys, turbo, dead zones and sensitivity. They
//! are given, like looks, for every game the file covers, per console, and (in a game's own file,
//! as its "default") for one game.
//!
//! Every map is keyed by what the game's console controller has (`TARGETS`): the one controller
//! libretro speaks, whose names a console's own buttons map to. On the pad, "b" is the bottom face
//! button, "a" the right one, "y" the left and "x" the top.

use crate::check::Checker;
use crate::model::Unknown;
use crate::util::{is_console_id, is_default, is_key, is_simple_name, nn, one_of};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// A file's "controls".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Controls {
    /// The default controls.
    #[serde(default, skip_serializing_if = "is_default")]
    pub default: Option<ControlSet>,
    /// The controls per console id.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub consoles: BTreeMap<String, ControlSet>,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// The controls at one level. Every part is optional: an empty one is decided by the level above,
/// and then by WittyPlay's own defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlSet {
    /// Per-player controls.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub players: Vec<PlayerControls>,
    /// Shortcuts to the emulator itself.
    #[serde(default, skip_serializing_if = "is_default")]
    pub hotkeys: Option<Hotkeys>,
    /// How fast turbo presses.
    #[serde(default, skip_serializing_if = "is_default")]
    pub turbo: Option<Turbo>,
    /// Sticks, triggers and the mouse.
    #[serde(default, skip_serializing_if = "is_default")]
    pub analog: Option<Analog>,
    /// Whether rumble is on.
    #[serde(default, skip_serializing_if = "is_default")]
    pub rumble: Option<bool>,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// One player's controls.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerControls {
    /// 1 to `MAX_PLAYERS`.
    #[serde(default, deserialize_with = "nn")]
    pub player: i64,
    /// What is plugged into the player's port (`DEVICES`).
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub device: String,
    /// A target's binding on a gamepad, numbered as the W3C standard gamepad numbers its buttons
    /// and axes: "button:0", "axis:1-", "axis:5+", "hat:0:up". A trigger read as an axis that
    /// rests at one end: "axis:2+@-1".
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub gamepad: BTreeMap<String, String>,
    /// A target's key, by its KeyboardEvent.code name: "KeyZ", "ArrowUp", "Enter".
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub keyboard: BTreeMap<String, String>,
    /// A target's mouse button, and under "aim" what moving the mouse does.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub mouse: BTreeMap<String, String>,
    /// What the game sees when a target is pressed, by target. Applied after the maps above.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub remap: BTreeMap<String, String>,
    /// Targets that repeat while held (or, in "toggle" mode, until pressed again).
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub turbo: Vec<String>,
    /// Analog tuning for this player.
    #[serde(default, skip_serializing_if = "is_default")]
    pub analog: Option<Analog>,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// The player's shortcuts to the emulator itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hotkeys {
    /// When set, has to be held for any hotkey on a gamepad.
    #[serde(default, skip_serializing_if = "is_default")]
    pub enable: Option<Hotkey>,
    /// A hotkey per action (`HOTKEY_ACTIONS`).
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub actions: BTreeMap<String, Hotkey>,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// One hotkey: a key (with modifiers, "Control+KeyS"), and gamepad buttons pressed together
/// ("button:8+button:5").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hotkey {
    /// The key chord.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub keyboard: String,
    /// The gamepad chord.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub gamepad: String,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// How fast turbo presses.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Turbo {
    /// Presses a second, 1 to 30.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub rate: f64,
    /// "hold" (while held) or "toggle".
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub mode: String,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// Tunes sticks, triggers and the mouse. Each is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analog {
    /// 0 to 0.9 of the stick's travel.
    #[serde(default, skip_serializing_if = "is_default")]
    pub deadzone: Option<f64>,
    /// 0.1 to 5.
    #[serde(default, skip_serializing_if = "is_default")]
    pub sensitivity: Option<f64>,
    /// 0.1 to 5.
    #[serde(default, skip_serializing_if = "is_default")]
    pub mouse_sensitivity: Option<f64>,
    /// 0.05 to 1: when an analog trigger counts as pressed.
    #[serde(default, skip_serializing_if = "is_default")]
    pub trigger_threshold: Option<f64>,
    /// The left stick presses the D-pad too, for a game that has no analog control.
    #[serde(default, rename = "stickAsDPad", skip_serializing_if = "is_default")]
    pub stick_as_dpad: Option<bool>,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// The most players.
pub const MAX_PLAYERS: i64 = 8;
const MAX_BINDINGS: usize = 64;

/// What a player's maps are keyed by, numbered as libretro numbers them (and as WittyPlay's own
/// layouts do): the numbers are what `target_id` gives.
pub const TARGETS: &[&str] = &[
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
    "lstick-left",
    "lstick-right",
    "lstick-up",
    "lstick-down",
    "rstick-left",
    "rstick-right",
    "rstick-up",
    "rstick-down",
];

/// A target's number, -1 for none.
pub fn target_id(name: &str) -> i32 {
    TARGETS.iter().position(|t| *t == name).map_or(-1, |i| i as i32)
}

/// What may be plugged into a port.
pub const DEVICES: &[&str] = &["gamepad", "analog", "mouse", "lightgun", "keyboard", "multitap", "none"];

/// The actions a hotkey can do.
pub const HOTKEY_ACTIONS: &[&str] = &[
    "menu",
    "pause",
    "reset",
    "exit",
    "saveState",
    "loadState",
    "nextSlot",
    "previousSlot",
    "fastForward",
    "fastForwardHold",
    "slowMotion",
    "rewind",
    "frameAdvance",
    "screenshot",
    "recordVideo",
    "fullscreen",
    "mute",
    "volumeUp",
    "volumeDown",
    "nextDisc",
    "ejectDisc",
    "nextShader",
    "cheats",
    "netplayChat",
];

const MOUSE_BUTTONS: &[&str] = &["left", "right", "middle", "back", "forward", "wheelup", "wheeldown"];
const AIMS: &[&str] = &["pointer", "lstick", "rstick"];
const MODIFIERS: &[&str] = &["Control", "Shift", "Alt", "Meta"];

/// A gamepad binding read from its text form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PadBinding {
    /// A button's number.
    pub button: Option<u32>,
    /// An axis's number.
    pub axis: Option<u32>,
    /// A hat's number.
    pub hat: Option<u32>,
    /// For an axis 1 or -1; for a hat 1 up, 2 right, 3 down, 4 left.
    pub dir: i32,
    /// Where a trigger read as an axis rests, -1 or 1; 0 for the middle.
    pub rest: i32,
}

/// `\d{1,2}` at the start of `s`: the number and what is left.
fn digits12(s: &str) -> Option<(u32, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count().min(2);
    if n == 0 {
        return None;
    }
    Some((s[..n].parse().ok()?, &s[n..]))
}

/// Reads "button:0", "axis:1-", "axis:2+@-1" or "hat:0:up".
pub fn parse_gamepad(s: &str) -> Option<PadBinding> {
    let mut b = PadBinding::default();
    if let Some(r) = s.strip_prefix("button:") {
        let (n, rest) = digits12(r)?;
        if !rest.is_empty() || n >= 64 {
            return None;
        }
        b.button = Some(n);
    } else if let Some(r) = s.strip_prefix("axis:") {
        let (n, rest) = digits12(r)?;
        let mut chars = rest.chars();
        b.dir = match chars.next()? {
            '+' => 1,
            '-' => -1,
            _ => return None,
        };
        match chars.as_str() {
            "" => {}
            "@-1" => b.rest = -1,
            "@1" => b.rest = 1,
            _ => return None,
        }
        if n >= 32 {
            return None;
        }
        b.axis = Some(n);
    } else if let Some(r) = s.strip_prefix("hat:") {
        let (n, rest) = digits12(r)?;
        let dir = rest.strip_prefix(':')?;
        b.dir = match dir {
            "up" => 1,
            "right" => 2,
            "down" => 3,
            "left" => 4,
            _ => return None,
        };
        if n >= 32 {
            return None;
        }
        b.hat = Some(n);
    } else {
        return None;
    }
    Some(b)
}

impl fmt::Display for PadBinding {
    /// Writes a binding in its text form.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(n) = self.button {
            write!(f, "button:{n}")
        } else if let Some(n) = self.axis {
            write!(f, "axis:{n}{}", if self.dir < 0 { '-' } else { '+' })?;
            if self.rest != 0 {
                write!(f, "@{}", self.rest)?;
            }
            Ok(())
        } else if let Some(n) = self.hat {
            let d = match self.dir {
                1 => "up",
                2 => "right",
                3 => "down",
                4 => "left",
                _ => "",
            };
            write!(f, "hat:{n}:{d}")
        } else {
            Ok(())
        }
    }
}

/// Checks "KeyS" or "Control+Shift+KeyS".
pub(crate) fn valid_key_chord(s: &str) -> bool {
    let parts: Vec<&str> = s.split('+').collect();
    if parts.len() > 4 {
        return false;
    }
    let last = parts.len() - 1;
    parts.iter().enumerate().all(|(i, p)| if i < last { MODIFIERS.contains(p) } else { is_key(p) })
}

pub(crate) fn valid_pad_chord(s: &str) -> bool {
    let parts: Vec<&str> = s.split("+button:").collect();
    if parts.len() > 3 {
        return false;
    }
    parts.iter().enumerate().all(|(i, p)| if i > 0 { parse_gamepad(&format!("button:{p}")).is_some() } else { parse_gamepad(p).is_some() })
}

impl Checker {
    fn target_ok(&self, k: &str) -> bool {
        target_id(k) >= 0 || self.newer && is_simple_name(k)
    }

    fn bindings(&mut self, pw: &str, name: &str, m: &BTreeMap<String, String>, what: &str, valid: &dyn Fn(&str, &str) -> bool) {
        if m.len() > MAX_BINDINGS {
            self.bad(&format!("{pw}.{name}"), format!("more than {MAX_BINDINGS} bindings"));
        }
        for (k, v) in m {
            if !valid(k, v) {
                self.bad(&format!("{pw}.{name}.{k}"), what);
            }
        }
    }

    pub(crate) fn control_set(&mut self, w: &str, s: Option<&ControlSet>) {
        let Some(s) = s else { return };
        if s.players.len() > MAX_PLAYERS as usize {
            self.bad(&format!("{w}.players"), format!("at most {MAX_PLAYERS} players"));
        }
        let mut seen = std::collections::HashSet::new();
        for (i, p) in s.players.iter().enumerate() {
            let pw = format!("{w}.players[{i}]");
            if p.player < 1 || p.player > MAX_PLAYERS {
                self.bad(&format!("{pw}.player"), format!("a player is numbered 1 to {MAX_PLAYERS}"));
            } else if seen.contains(&p.player) {
                self.bad(&format!("{pw}.player"), format!("player {} is given twice", p.player));
            }
            seen.insert(p.player);
            if !p.device.is_empty() && !one_of(&p.device, DEVICES) && !self.newer {
                self.bad(&format!("{pw}.device"), format!("{:?} is not one of {}", p.device, DEVICES.join(", ")));
            }
            let newer = self.newer;
            let target = move |k: &str| target_id(k) >= 0 || newer && is_simple_name(k);
            self.bindings(
                &pw,
                "gamepad",
                &p.gamepad,
                r#"maps a button name (b, a, up, l2, lstick-left...) to "button:0", "axis:1-" or "hat:0:up""#,
                &|k, v| parse_gamepad(v).is_some() && target(k),
            );
            self.bindings(&pw, "keyboard", &p.keyboard, "maps a button name to a key's code name, such as KeyZ or ArrowUp", &|k, v| {
                target(k) && is_key(v)
            });
            self.bindings(
                &pw,
                "mouse",
                &p.mouse,
                r#"maps a button name to left, right, middle, back, forward, wheelup or wheeldown; "aim" is pointer, lstick or rstick"#,
                &|k, v| if k == "aim" { one_of(v, AIMS) } else { target(k) && one_of(v, MOUSE_BUTTONS) },
            );
            self.bindings(&pw, "remap", &p.remap, "maps a button name to another", &|k, v| target(k) && target(v));
            if p.turbo.len() > TARGETS.len() {
                self.bad(&format!("{pw}.turbo"), "too many buttons");
            }
            for (j, t) in p.turbo.iter().enumerate() {
                if !self.target_ok(t) {
                    self.bad(&format!("{pw}.turbo[{j}]"), format!("{t:?} is not a button name"));
                }
            }
            self.analog(&format!("{pw}.analog"), p.analog.as_ref());
        }
        if let Some(h) = &s.hotkeys {
            if let Some(e) = &h.enable {
                self.hotkey(&format!("{w}.hotkeys.enable"), e);
            }
            for (k, v) in &h.actions {
                if !one_of(k, HOTKEY_ACTIONS) && !self.newer {
                    self.bad(&format!("{w}.hotkeys.actions.{k}"), format!("{k:?} is not a hotkey action"));
                }
                self.hotkey(&format!("{w}.hotkeys.actions.{k}"), v);
            }
        }
        if let Some(t) = &s.turbo {
            if t.rate != 0.0 && (t.rate.is_nan() || t.rate < 1.0 || t.rate > 30.0) {
                self.bad(&format!("{w}.turbo.rate"), "between 1 and 30 presses a second");
            }
            if !t.mode.is_empty() && t.mode != "hold" && t.mode != "toggle" {
                self.bad(&format!("{w}.turbo.mode"), "hold or toggle");
            }
        }
        self.analog(&format!("{w}.analog"), s.analog.as_ref());
    }

    fn hotkey(&mut self, hw: &str, k: &Hotkey) {
        if !k.keyboard.is_empty() && !valid_key_chord(&k.keyboard) {
            self.bad(&format!("{hw}.keyboard"), r#"a key's code name, with modifiers if wanted: "F2", "Control+KeyS""#);
        }
        if !k.gamepad.is_empty() && !valid_pad_chord(&k.gamepad) {
            self.bad(&format!("{hw}.gamepad"), r#"up to three gamepad bindings joined by +: "button:8+button:5""#);
        }
    }

    fn analog(&mut self, w: &str, a: Option<&Analog>) {
        let Some(a) = a else { return };
        let mut rng = |name: &str, v: Option<f64>, lo: f64, hi: f64| {
            if let Some(v) = v
                && (v.is_nan() || v < lo || v > hi)
            {
                self.bad(&format!("{w}.{name}"), format!("between {lo} and {hi}"));
            }
        };
        rng("deadzone", a.deadzone, 0.0, 0.9);
        rng("sensitivity", a.sensitivity, 0.1, 5.0);
        rng("mouseSensitivity", a.mouse_sensitivity, 0.1, 5.0);
        rng("triggerThreshold", a.trigger_threshold, 0.05, 1.0);
    }

    /// Checks the whole `controls` part.
    pub(crate) fn controls(&mut self, c: &Controls) {
        self.control_set("controls.default", c.default.as_ref());
        if c.consoles.len() > crate::MAX_CONSOLES {
            self.bad("controls.consoles", format!("at most {} consoles", crate::MAX_CONSOLES));
        }
        for (id, s) in &c.consoles {
            if !is_console_id(id) {
                self.bad(&format!("controls.consoles.{id}"), format!("{id:?} is not a console id"));
            }
            self.control_set(&format!("controls.consoles.{id}"), Some(s));
        }
    }
}

impl Controls {
    /// The controls for one game on one console: the console's over the file's default, part by
    /// part. A player given at both levels takes the console's maps over the default's, binding by
    /// binding.
    pub fn for_console(&self, console: &str) -> ControlSet {
        let mut out = self.default.clone().unwrap_or_default();
        if !console.is_empty()
            && let Some(s) = self.consoles.get(console)
        {
            out = s.clone().over(&out);
        }
        out
    }
}

fn merge_map<V: Clone>(under: &BTreeMap<String, V>, over: BTreeMap<String, V>) -> BTreeMap<String, V> {
    if under.is_empty() {
        return over;
    }
    let mut out = under.clone();
    out.extend(over);
    out
}

impl ControlSet {
    /// `self` with what it leaves out taken from `under`.
    pub fn over(mut self, under: &ControlSet) -> ControlSet {
        match (&mut self.hotkeys, &under.hotkeys) {
            (None, u) => self.hotkeys = u.clone(),
            (Some(h), Some(u)) => {
                if h.enable.is_none() {
                    h.enable = u.enable.clone();
                }
                h.actions = merge_map(&u.actions, std::mem::take(&mut h.actions));
            }
            (Some(_), None) => {}
        }
        if self.turbo.is_none() {
            self.turbo = under.turbo.clone();
        }
        if self.analog.is_none() {
            self.analog = under.analog.clone();
        }
        if self.rumble.is_none() {
            self.rumble = under.rumble;
        }
        let mut by_player: BTreeMap<i64, PlayerControls> = under.players.iter().map(|p| (p.player, p.clone())).collect();
        for mut p in std::mem::take(&mut self.players) {
            if let Some(u) = by_player.get(&p.player) {
                if p.device.is_empty() {
                    p.device = u.device.clone();
                }
                p.gamepad = merge_map(&u.gamepad, p.gamepad);
                p.keyboard = merge_map(&u.keyboard, p.keyboard);
                p.mouse = merge_map(&u.mouse, p.mouse);
                p.remap = merge_map(&u.remap, p.remap);
                if p.turbo.is_empty() {
                    p.turbo = u.turbo.clone();
                }
                if p.analog.is_none() {
                    p.analog = u.analog.clone();
                }
            }
            by_player.insert(p.player, p);
        }
        self.players = by_player.into_values().collect();
        self
    }

    /// One player's controls in the set, or none.
    pub fn player(&self, n: i64) -> Option<&PlayerControls> {
        self.players.iter().find(|p| p.player == n)
    }
}
