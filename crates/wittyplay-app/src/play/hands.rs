// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! From a controller or keys to the console's own pad, by the console's ways and the person's profiles, and the
//! shortcuts among them. A controller does the same here as in every Witty app.

use super::wire::{Bound, Controls, Options, Profile, Values};
use std::collections::{BTreeMap, BTreeSet};
use witty_shell::Held;

pub const SELECT: u8 = 2;
pub const START: u8 = 3;
const LEFT_TRIGGER: u8 = 12;
const RIGHT_TRIGGER: u8 = 13;
/// From here on a target is one way of a stick: left X less and more, left Y, right X, right Y.
const WAYS: u8 = 16;
const TARGETS: u8 = 24;

/// The console's pad, as it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub buttons: u16,
    pub sticks: [i16; 4],
    pub triggers: [u8; 2],
}

impl State {
    /// As the stream takes it, for a player.
    pub fn bytes(&self, port: u8) -> Vec<u8> {
        let mut out = vec![port];
        out.extend(self.buttons.to_le_bytes());
        out.extend(self.sticks.iter().flat_map(|s| s.to_le_bytes()));
        out.extend(self.triggers);
        out
    }

    /// Two hands on one pad.
    pub fn and(self, other: Self) -> Self {
        let far = |a: i16, b: i16| if b.unsigned_abs() > a.unsigned_abs() { b } else { a };
        Self {
            buttons: self.buttons | other.buttons,
            sticks: std::array::from_fn(|i| far(self.sticks[i], other.sticks[i])),
            triggers: std::array::from_fn(|i| self.triggers[i].max(other.triggers[i])),
        }
    }
}

/// A finger or the mouse on the console's own screen, as the stream takes it.
pub fn pointer(pressed: bool, (x, y): (f32, f32)) -> Vec<u8> {
    let part = |v: f32| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes();
    let mut out = vec![0xff, u8::from(pressed)];
    out.extend(part(x));
    out.extend(part(y));
    out
}

/// Nothing in the middle of a stick, and all of its range from there to its edge.
pub fn centred(x: f32, y: f32, dead: f32) -> (f32, f32) {
    let far = x.hypot(y);
    if far <= dead || far == 0.0 {
        return (0.0, 0.0);
    }
    let by = (far.min(1.0) - dead) / (1.0 - dead) / far;
    (x * by, y * by)
}

/// How one controller, or the keyboard, reaches the console's pad.
#[derive(Clone, Debug, Default)]
pub struct Way {
    bound: Vec<(u8, Bound)>,
    keys: BTreeMap<String, u8>,
    dead: f32,
    point: f32,
    stick_dpad: bool,
    turbo: u16,
    turbo_hz: f32,
    pub still: bool,
    /// What was down: a button that is held is let go a little later than it was pressed.
    held: u16,
}

fn controller_name(h: &Held) -> String {
    h.model.map_or_else(
        || format!("id:{}", h.name.chars().take(116).collect::<String>()),
        |(vendor, product)| format!("{vendor:04x}:{product:04x}"),
    )
}

/// The profile that counts: this game's before the console's before one for all, and among those one for this very
/// controller first. The newest of equals.
fn profile<'a>(c: &'a Controls, kind: &str, controller: &str) -> Option<&'a Profile> {
    let fits = |own: &str, now: &str| own.is_empty() || own == now;
    c.profiles
        .iter()
        .filter(|p| p.active && !p.raw && p.kind == kind && fits(&p.controller, controller))
        .filter(|p| fits(&p.console, &c.console) && (p.game == 0 || p.game == c.game))
        .max_by_key(|p| (p.game != 0, !p.console.is_empty(), !p.controller.is_empty(), p.updated_at))
}

fn targets(c: &Controls) -> BTreeSet<u8> {
    let bound = c.defaults.gamepad.keys().filter_map(|k| k.parse().ok());
    c.targets.iter().map(|t| t.id).chain(bound).filter(|t| *t < TARGETS).collect()
}

impl Way {
    fn behaving(usual: &Options, own: Option<&Options>) -> Self {
        let own = own.cloned().unwrap_or_default();
        let part = |own: Option<f32>, usual: Option<f32>, or: f32| own.or(usual).filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(or);
        let turbo = own.turbo.or_else(|| usual.turbo.clone()).unwrap_or_default();
        Self {
            dead: part(own.deadzone, usual.deadzone, 0.15),
            point: part(own.threshold, usual.threshold, 0.5),
            stick_dpad: own.stick_dpad.or(usual.stick_dpad).unwrap_or_default(),
            turbo: turbo.into_iter().filter(|t| *t < 16).fold(0, |all, t| all | 1 << t),
            turbo_hz: own.turbo_hz.or(usual.turbo_hz).filter(|hz| (1.0..=30.0).contains(hz)).unwrap_or(12.0),
            still: own.no_rumble.or(usual.no_rumble).unwrap_or_default(),
            ..Self::default()
        }
    }

    /// A controller's.
    pub fn controller(c: &Controls, held: &Held) -> Self {
        let own = profile(c, "gamepad", &controller_name(held));
        let mut map = c.defaults.gamepad.clone();
        map.extend(own.into_iter().flat_map(|p| p.map.clone()));
        let known = targets(c);
        let bound = map.into_iter().filter_map(|(t, b)| Some((t.parse().ok().filter(|t| known.contains(t))?, b?))).collect();
        Self { bound, ..Self::behaving(&c.defaults.options, own.map(|p| &p.options)) }
    }

    /// The keyboard's.
    pub fn keyboard(c: &Controls) -> Self {
        let own = profile(c, "keyboard", "");
        let known = targets(c);
        let mut keys = BTreeMap::new();
        for map in [Some(&c.defaults.keyboard), c.saved.keyboard.as_ref(), own.map(|p| &p.keys)].into_iter().flatten() {
            for (target, code) in map {
                let Some(t) = target.parse::<u8>().ok().filter(|t| known.contains(t)) else { continue };
                // What was changed has one key: the one it had does nothing any more.
                keys.retain(|_, of| *of != t);
                keys.insert(code.clone(), t);
            }
        }
        Self { keys, ..Self::behaving(&c.defaults.options, own.map(|p| &p.options)) }
    }

    /// Whether a key plays.
    pub fn has(&self, code: &str) -> bool {
        self.keys.contains_key(code)
    }

    /// Whether a held button goes on and off by itself.
    pub fn repeats(&self) -> bool {
        self.held & self.turbo != 0
    }

    fn pressed(&self, target: u8, by: f32) -> bool {
        by > if self.held >> target & 1 == 1 { self.point * 0.8 } else { self.point }
    }

    /// What a controller holds. `ms` is any clock.
    pub fn read(&mut self, h: &Held, ms: u64) -> State {
        let mut by = [0.0f32; TARGETS as usize];
        for (target, bound) in &self.bound {
            let value = match (bound.b, bound.a) {
                (Some(b), _) => h.buttons.get(usize::from(b)).copied().unwrap_or_default(),
                (None, Some(a)) => {
                    let v = h.axes.get(usize::from(a)).copied().unwrap_or_default();
                    if bound.d < 0 { -v } else { v }
                }
                _ => 0.0,
            };
            let most = &mut by[usize::from(*target)];
            *most = most.max(value);
        }
        if self.stick_dpad {
            let (x, y) = centred(h.axes[0], h.axes[1], self.dead);
            for (i, v) in [-y, y, -x, x].into_iter().enumerate() {
                by[4 + i] = by[4 + i].max(v);
            }
        }
        self.state(&by, self.dead, ms)
    }

    /// What the keys hold.
    pub fn read_keys<'k>(&mut self, down: impl Iterator<Item = &'k str>, ms: u64) -> State {
        let mut by = [0.0f32; TARGETS as usize];
        for target in down.filter_map(|code| self.keys.get(code)) {
            by[usize::from(*target)] = 1.0;
        }
        self.state(&by, 0.0, ms)
    }

    fn state(&mut self, by: &[f32; TARGETS as usize], dead: f32, ms: u64) -> State {
        let buttons = (0..WAYS).filter(|t| self.pressed(*t, by[usize::from(*t)])).fold(0u16, |all, t| all | 1 << t);
        self.held = buttons;
        let way = |i: usize| by[usize::from(WAYS) + i * 2 + 1] - by[usize::from(WAYS) + i * 2];
        let ((lx, ly), (rx, ry)) = (centred(way(0), way(1), dead), centred(way(2), way(3), dead));
        let off = (ms as f32 * self.turbo_hz * 2.0 / 1000.0) as u64 % 2 == 1;
        State {
            buttons: if off { buttons & !self.turbo } else { buttons },
            sticks: [lx, ly, rx, ry].map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
            triggers: [LEFT_TRIGGER, RIGHT_TRIGGER].map(|t| (by[usize::from(t)].clamp(0.0, 1.0) * 255.0) as u8),
        }
    }
}

/// Whether a controller asks for the menu: Select with Start, or Home.
pub fn menu(h: &Held) -> bool {
    let down = |i: usize| h.buttons[i] > 0.5;
    down(16) || down(8) && down(9)
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    FastForward,
    Rewind,
    Slow,
    QuickSave,
    QuickLoad,
    Pause,
    Advance,
    Screenshot,
    Menu,
    Mute,
}

const HOT: [(&str, Hot); 10] = [
    ("fastForward", Hot::FastForward),
    ("rewind", Hot::Rewind),
    ("slow", Hot::Slow),
    ("quickSave", Hot::QuickSave),
    ("quickLoad", Hot::QuickLoad),
    ("pause", Hot::Pause),
    ("advance", Hot::Advance),
    ("screenshot", Hot::Screenshot),
    ("menu", Hot::Menu),
    ("mute", Hot::Mute),
];

/// The console's buttons as settings name them, in the order of their bits.
const BUTTONS: [&str; 16] = ["b", "y", "select", "start", "up", "down", "left", "right", "a", "x", "l", "r", "l2", "r2", "l3", "r3"];

impl Hot {
    /// It goes on for as long as it is held.
    pub fn lasts(self) -> bool {
        matches!(self, Self::FastForward | Self::Rewind | Self::Slow)
    }
}

/// The person's shortcuts. Those of a controller are the console's buttons with the shortcut button held; the game
/// doesn't see them until they are let go.
#[derive(Clone, Debug, Default)]
pub struct Shortcuts {
    keys: BTreeMap<String, Hot>,
    pad: Vec<(Hot, u16)>,
    with: u16,
    /// For each player: what was down, and what is kept from the game.
    was: [(u16, u16); 8],
}

impl Shortcuts {
    /// From the settings.
    pub fn of(v: &Values) -> Self {
        let bit = |name: &str| BUTTONS.iter().position(|b| *b == name).map(|i| 1u16 << i);
        let named = |of: &str| HOT.iter().map(move |(name, hot)| (format!("hotkeys.{of}.{name}"), *hot)).collect::<Vec<_>>();
        let pad = if v.on("hotkeys.padCombos", true) { named("pad") } else { vec![] };
        Self {
            keys: named("key").into_iter().map(|(k, hot)| (v.words(&k).to_owned(), hot)).filter(|(code, _)| !code.is_empty()).collect(),
            pad: pad.into_iter().filter_map(|(k, hot)| Some((hot, bit(v.words(&k))?))).collect(),
            with: bit(v.words("hotkeys.padModifier")).unwrap_or(1 << SELECT),
            was: Default::default(),
        }
    }

    /// What a key does.
    pub fn key(&self, code: &str) -> Option<Hot> {
        self.keys.get(code).copied()
    }

    /// Takes the shortcuts out of a player's buttons, and says which were pressed (`true`) or let go.
    pub fn take(&mut self, port: u8, buttons: u16, did: &mut Vec<(Hot, bool)>) -> u16 {
        let Some((was, kept)) = self.was.get_mut(usize::from(port)) else { return buttons };
        for (hot, bit) in self.pad.iter().filter(|(_, bit)| *bit != self.with) {
            let down = buttons & bit != 0;
            if down && *was & bit == 0 && buttons & self.with != 0 {
                *kept |= bit;
                did.push((*hot, true));
            } else if !down && *kept & bit != 0 {
                *kept &= !bit;
                if hot.lasts() {
                    did.push((*hot, false));
                }
            }
        }
        *was = buttons;
        buttons & !*kept
    }
}
