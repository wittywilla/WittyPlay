// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module says about a game, as far as the player goes by it. `docs/CLIENTS.md` has all of it.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// A game that runs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub console: String,
    pub aspect: f32,
    pub turns: i32,
    pub disc: i32,
    pub discs: i32,
    pub max_speed: f64,
    pub resumed: bool,
    pub notices: Vec<String>,
    pub screens: Option<Value>,
}

/// A save state.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Save {
    pub slot: i64,
    pub updated_at: i64,
    pub has_thumb: bool,
    pub name: String,
}

/// The slots someone can save in. Others are the module's own.
pub const SLOTS: std::ops::RangeInclusive<i64> = 1..=99;

impl Save {
    /// What it is called.
    pub fn title(&self) -> String {
        match self.slot {
            _ if !self.name.is_empty() => self.name.clone(),
            0 => "Where you left off".into(),
            100 => "Before the last load".into(),
            101 => "Before starting over".into(),
            n => format!("Slot {n}"),
        }
    }
}

/// One control of a console's pad, as it is drawn.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Control {
    pub key: String,
    /// The core's button, or below 0 for one that is a stick or a pad of four ways.
    pub id: i16,
    pub label: String,
    /// dpad, stick, face, shoulder or meta.
    pub kind: String,
    pub stick: bool,
}

impl Control {
    /// It steers, rather than being pressed.
    pub fn steers(&self) -> bool {
        self.stick || self.kind == "stick"
    }
}

/// Where a control is: its middle in parts of the window, and its size in parts of the shorter side.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub opacity: Option<f32>,
    pub hidden: bool,
}

pub type Spots = BTreeMap<String, Spot>;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Touch {
    pub landscape: Option<Spots>,
    pub portrait: Option<Spots>,
}

/// What presses something on a controller: a button, or one way of an axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Bound {
    pub b: Option<u8>,
    pub a: Option<u8>,
    pub d: i8,
}

/// How a controller or the keyboard behaves.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub deadzone: Option<f32>,
    pub threshold: Option<f32>,
    pub stick_dpad: Option<bool>,
    pub turbo: Option<Vec<u8>>,
    pub turbo_hz: Option<f32>,
    pub no_rumble: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Usual {
    pub gamepad: BTreeMap<String, Option<Bound>>,
    pub keyboard: BTreeMap<String, String>,
    pub touch: Touch,
    pub options: Options,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Own {
    pub keyboard: Option<BTreeMap<String, String>>,
    pub touch: Touch,
    pub layouts: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pad {
    /// It has a touch screen.
    pub pointer: bool,
    /// It is aimed at the screen.
    pub aim: bool,
}

/// How someone holds a controller or a keyboard.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub kind: String,
    pub controller: String,
    pub console: String,
    pub game: i64,
    pub raw: bool,
    pub active: bool,
    pub map: BTreeMap<String, Option<Bound>>,
    pub keys: BTreeMap<String, String>,
    pub options: Options,
    pub updated_at: i64,
}

/// How a console is played.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub console: String,
    pub game: i64,
    pub pad: Pad,
    pub controls: Vec<Control>,
    pub targets: Vec<Target>,
    pub defaults: Usual,
    pub saved: Own,
    pub profiles: Vec<Profile>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Target {
    pub id: u8,
}

/// The person's settings as they come out for this game.
#[derive(Clone, Debug, Default)]
pub struct Values(pub Map<String, Value>);

impl Values {
    /// From the module's answer.
    pub fn of(answer: &Value) -> Self {
        Self(answer.pointer("/resolved/values").and_then(Value::as_object).cloned().unwrap_or_default())
    }

    pub fn words(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn number(&self, key: &str, usual: f64) -> f64 {
        self.0.get(key).and_then(Value::as_f64).filter(|n| n.is_finite()).unwrap_or(usual)
    }

    pub fn on(&self, key: &str, usual: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(usual)
    }
}
