// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Controllers as data. Every client reads these through the server's API and draws its own
//! controls from them, so a console's layout is written once, here, and works the same in a
//! browser and in a TV app.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::consoles::{TEST_CONSOLE, by_id};
use crate::customconsoles::is_custom_console;

/// RetroPad B. libretro speaks one controller, so a console only needs its own names for these,
/// and which of them it has. On the pad itself, bottom is B, right is A, left is Y and top is X.
pub const RETRO_B: i32 = 0;
/// RetroPad Y.
pub const RETRO_Y: i32 = 1;
/// RetroPad Select.
pub const RETRO_SELECT: i32 = 2;
/// RetroPad Start.
pub const RETRO_START: i32 = 3;
/// RetroPad D-pad up.
pub const RETRO_UP: i32 = 4;
/// RetroPad D-pad down.
pub const RETRO_DOWN: i32 = 5;
/// RetroPad D-pad left.
pub const RETRO_LEFT: i32 = 6;
/// RetroPad D-pad right.
pub const RETRO_RIGHT: i32 = 7;
/// RetroPad A.
pub const RETRO_A: i32 = 8;
/// RetroPad X.
pub const RETRO_X: i32 = 9;
/// RetroPad L.
pub const RETRO_L: i32 = 10;
/// RetroPad R.
pub const RETRO_R: i32 = 11;
/// RetroPad L2.
pub const RETRO_L2: i32 = 12;
/// RetroPad R2.
pub const RETRO_R2: i32 = 13;
/// RetroPad L3.
pub const RETRO_L3: i32 = 14;
/// RetroPad R3.
pub const RETRO_R3: i32 = 15;
/// How many RetroPad buttons there are.
pub const RETRO_BUTTONS: i32 = 16;

// Analog directions, numbered after the buttons so that a mapping can treat them alike: a stick
// can press a button, and a button can push a stick. Each is one half of one axis; up is negative,
// as libretro has it.

/// Left stick, left.
pub const STICK_LEFT_L: i32 = RETRO_BUTTONS;
/// Left stick, right.
pub const STICK_RIGHT_L: i32 = RETRO_BUTTONS + 1;
/// Left stick, up.
pub const STICK_UP_L: i32 = RETRO_BUTTONS + 2;
/// Left stick, down.
pub const STICK_DOWN_L: i32 = RETRO_BUTTONS + 3;
/// Right stick, left.
pub const STICK_LEFT_R: i32 = RETRO_BUTTONS + 4;
/// Right stick, right.
pub const STICK_RIGHT_R: i32 = RETRO_BUTTONS + 5;
/// Right stick, up.
pub const STICK_UP_R: i32 = RETRO_BUTTONS + 6;
/// Right stick, down.
pub const STICK_DOWN_R: i32 = RETRO_BUTTONS + 7;
/// How many things a controller can press: buttons and stick directions.
pub const TARGET_COUNT: i32 = RETRO_BUTTONS + 8;

/// One button of a console's controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadButton {
    /// The RetroPad button or stick direction.
    pub id: i32,
    /// What it's called on this console.
    pub label: String,
}

fn pb(id: i32, label: &str) -> PadButton {
    PadButton { id, label: label.into() }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Says what a console's controller has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadLayout {
    /// Main buttons, left to right.
    pub face: Vec<PadButton>,
    /// Shoulder buttons.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shoulder: Vec<PadButton>,
    /// Select, Start and their relatives.
    pub meta: Vec<PadButton>,
    /// Has analog sticks.
    #[serde(default, skip_serializing_if = "is_default")]
    pub sticks: bool,
    /// Has a touch screen: clients send pointer states.
    #[serde(default, skip_serializing_if = "is_default")]
    pub pointer: bool,
    /// The pointer is aimed, as a Wii Remote is, not a stylus: clients send where it points as it
    /// moves, not only while pressed, and a press is also `aim_press`, a button (a Wii Remote's
    /// A), so pointing and clicking chooses as it does with the remote.
    #[serde(default, skip_serializing_if = "is_default")]
    pub aim: bool,
    /// The button a press of an aimed pointer also presses.
    #[serde(rename = "aimPress", default, skip_serializing_if = "Option::is_none")]
    pub aim_press: Option<i32>,
    /// Extra buttons a gamepad can reach but an on-screen controller leaves out, such as stick
    /// clicks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<PadButton>,
    /// What the right stick's four directions mean, when it has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub right: Vec<PadButton>,
    /// The shape of picture to draw: one, two, four, six, handle or dual.
    pub art: String,
    /// The stick, not the D-pad, is how this console's games steer, so an on-screen D-pad and the
    /// arrow keys drive the stick.
    #[serde(rename = "stickFirst", default, skip_serializing_if = "is_default")]
    pub stick_first: bool,
    /// Names the libretro device type to plug in, by words in its name, best first. A core that
    /// offers none of them gets its plain pad. Not part of its JSON.
    #[serde(skip)]
    pub prefer_devices: Vec<String>,
}

fn list(items: &[(i32, &str)]) -> Vec<PadButton> {
    items.iter().map(|&(id, l)| pb(id, l)).collect()
}

fn pad(art: &str, face: &[(i32, &str)], shoulder: &[(i32, &str)], meta: &[(i32, &str)]) -> PadLayout {
    PadLayout { art: art.into(), face: list(face), shoulder: list(shoulder), meta: list(meta), ..PadLayout::default() }
}

impl PadLayout {
    fn sticks(mut self) -> Self {
        self.sticks = true;
        self
    }
    fn pointer(mut self) -> Self {
        self.pointer = true;
        self
    }
    fn extra(mut self, e: &[(i32, &str)]) -> Self {
        self.extra = list(e);
        self
    }
    fn right(mut self, r: &[(i32, &str)]) -> Self {
        self.right = list(r);
        self
    }
    fn stick_first(mut self) -> Self {
        self.stick_first = true;
        self
    }
    fn prefer(mut self, p: &[&str]) -> Self {
        self.prefer_devices = p.iter().map(|s| s.to_string()).collect();
        self
    }
}

const SELECT_START: &[(i32, &str)] = &[(RETRO_SELECT, "Select"), (RETRO_START, "Start")];
const START_ONLY: &[(i32, &str)] = &[(RETRO_START, "Start")];
const DIAMOND: &[(i32, &str)] = &[(RETRO_Y, "Y"), (RETRO_X, "X"), (RETRO_B, "B"), (RETRO_A, "A")];
const STICK_CLICKS: &[(i32, &str)] = &[(RETRO_L3, "L3"), (RETRO_R3, "R3")];
const RIGHT_STICK: &[(i32, &str)] = &[
    (STICK_LEFT_R, "Right stick left"),
    (STICK_RIGHT_R, "Right stick right"),
    (STICK_UP_R, "Right stick up"),
    (STICK_DOWN_R, "Right stick down"),
];
const C_BUTTONS: &[(i32, &str)] = &[(STICK_LEFT_R, "C left"), (STICK_RIGHT_R, "C right"), (STICK_UP_R, "C up"), (STICK_DOWN_R, "C down")];
const LR: &[(i32, &str)] = &[(RETRO_L, "L"), (RETRO_R, "R")];
const SHAPES: &[(i32, &str)] = &[(RETRO_Y, "□"), (RETRO_X, "△"), (RETRO_B, "✕"), (RETRO_A, "○")];
const L1R1L2R2: &[(i32, &str)] = &[(RETRO_L, "L1"), (RETRO_R, "R1"), (RETRO_L2, "L2"), (RETRO_R2, "R2")];
const LRZLZR: &[(i32, &str)] = &[(RETRO_L, "L"), (RETRO_R, "R"), (RETRO_L2, "ZL"), (RETRO_R2, "ZR")];
const MINUS_PLUS: &[(i32, &str)] = &[(RETRO_SELECT, "−"), (RETRO_START, "+")];
const BA: &[(i32, &str)] = &[(RETRO_B, "B"), (RETRO_A, "A")];

static PADS: LazyLock<BTreeMap<&'static str, PadLayout>> = LazyLock::new(|| {
    let mut m = BTreeMap::new();
    m.insert("nes", pad("two", BA, &[], SELECT_START));
    m.insert("snes", pad("four", DIAMOND, LR, SELECT_START));
    m.insert("gb", pad("two", BA, &[], SELECT_START));
    m.insert("gba", pad("two", BA, LR, SELECT_START));
    m.insert(
        "md",
        pad(
            "six",
            &[(RETRO_Y, "A"), (RETRO_B, "B"), (RETRO_A, "C")],
            &[(RETRO_L, "X"), (RETRO_X, "Y"), (RETRO_R, "Z")],
            &[(RETRO_SELECT, "Mode"), (RETRO_START, "Start")],
        ),
    );
    m.insert("sms", pad("two", &[(RETRO_B, "1"), (RETRO_A, "2")], &[], &[(RETRO_START, "Pause")]));
    m.insert("gg", pad("two", &[(RETRO_B, "1"), (RETRO_A, "2")], &[], START_ONLY));
    // DualShock when the core offers one: sticks, and rumble with it.
    m.insert(
        "ps1",
        pad("dual", SHAPES, L1R1L2R2, SELECT_START).sticks().extra(STICK_CLICKS).right(RIGHT_STICK).prefer(&["dualshock", "analog"]),
    );
    m.insert("pce", pad("two", &[(RETRO_B, "II"), (RETRO_A, "I")], &[], &[(RETRO_SELECT, "Select"), (RETRO_START, "Run")]));
    m.insert("a2600", pad("one", &[(RETRO_B, "Fire")], &[], &[(RETRO_SELECT, "Select"), (RETRO_START, "Reset")]));
    m.insert("a7800", pad("two", &[(RETRO_B, "A"), (RETRO_A, "B")], &[], &[(RETRO_SELECT, "Select"), (RETRO_START, "Pause")]));
    m.insert("lynx", pad("two", BA, &[(RETRO_L, "Opt 1"), (RETRO_R, "Opt 2")], &[(RETRO_START, "Pause")]));
    m.insert("ws", pad("two", BA, &[], START_ONLY));
    m.insert("ngp", pad("two", &[(RETRO_B, "A"), (RETRO_A, "B")], &[], &[(RETRO_START, "Option")]));
    m.insert("vb", pad("two", BA, LR, SELECT_START));
    // Numbered as the cores number them: RetroPad B is the console's A, Y its B, L2 its Z, and the
    // right stick its C buttons.
    m.insert(
        "n64",
        pad("handle", &[(RETRO_Y, "B"), (RETRO_B, "A")], &[(RETRO_L, "L"), (RETRO_R, "R"), (RETRO_L2, "Z")], START_ONLY)
            .sticks()
            .stick_first()
            .right(C_BUTTONS),
    );
    m.insert("nds", pad("four", DIAMOND, LR, SELECT_START).pointer());
    m.insert("3ds", pad("dual", DIAMOND, LRZLZR, SELECT_START).sticks().pointer());
    m.insert("ps2", pad("dual", SHAPES, L1R1L2R2, SELECT_START).sticks().extra(STICK_CLICKS).right(RIGHT_STICK));
    m.insert("psp", pad("dual", SHAPES, LR, SELECT_START).sticks());
    // A is RetroPad B and X is Y, by position, and the triggers are analog on L2 and R2.
    m.insert(
        "dc",
        pad("dual", &[(RETRO_Y, "X"), (RETRO_X, "Y"), (RETRO_B, "A"), (RETRO_A, "B")], &[(RETRO_L2, "L"), (RETRO_R2, "R")], START_ONLY)
            .sticks(),
    );
    // By position, as Dolphin's libretro core numbers them: A is the big button (RetroPad B).
    m.insert(
        "gc",
        pad(
            "dual",
            &[(RETRO_Y, "B"), (RETRO_X, "Y"), (RETRO_B, "A"), (RETRO_A, "X")],
            &[(RETRO_L2, "L"), (RETRO_R2, "R"), (RETRO_R, "Z")],
            START_ONLY,
        )
        .sticks()
        .right(C_BUTTONS),
    );
    // A Wii Remote with the Nunchuk's stick: the way most Wii games play from a pad. The buttons are
    // where Dolphin's core reads them for that pair: the Wii Remote's A and B from the RetroPad's, C
    // and Z from X and Y, 1 and 2 from Start and Select, − and + from L and R, Home from R3, and a
    // shake of the Wii Remote or the Nunchuk from R2 or L2.
    let mut wii = pad(
        "dual",
        &[(RETRO_Y, "Z"), (RETRO_X, "C"), (RETRO_B, "B"), (RETRO_A, "A")],
        &[(RETRO_L, "−"), (RETRO_R, "+"), (RETRO_L2, "Shake Nunchuk"), (RETRO_R2, "Shake")],
        &[(RETRO_SELECT, "2"), (RETRO_START, "1")],
    )
    .extra(&[(RETRO_R3, "Home")])
    .sticks()
    .pointer()
    // Dolphin's core plugs in an upright Wii Remote alone unless told otherwise, and then none of
    // this layout's buttons are where it says.
    .prefer(&["wiimote + nunchuk"]);
    wii.aim = true;
    wii.aim_press = Some(RETRO_A);
    m.insert("wii", wii);
    m.insert("wiiu", pad("dual", DIAMOND, LRZLZR, MINUS_PLUS).sticks().extra(STICK_CLICKS).right(RIGHT_STICK).pointer());
    m.insert("ps3", pad("dual", SHAPES, L1R1L2R2, SELECT_START).sticks().extra(STICK_CLICKS).right(RIGHT_STICK));
    m.insert(
        "xbox",
        pad(
            "dual",
            &[(RETRO_Y, "X"), (RETRO_X, "Y"), (RETRO_B, "A"), (RETRO_A, "B")],
            &[(RETRO_L, "White"), (RETRO_R, "Black"), (RETRO_L2, "LT"), (RETRO_R2, "RT")],
            &[(RETRO_SELECT, "Back"), (RETRO_START, "Start")],
        )
        .sticks()
        .extra(STICK_CLICKS)
        .right(RIGHT_STICK),
    );
    m.insert("switch", pad("dual", DIAMOND, LRZLZR, MINUS_PLUS).sticks().extra(STICK_CLICKS).right(RIGHT_STICK).pointer());
    m.insert("switch2", pad("dual", DIAMOND, LRZLZR, MINUS_PLUS).sticks().extra(STICK_CLICKS).right(RIGHT_STICK).pointer());
    m.insert(TEST_CONSOLE, pad("four", DIAMOND, LR, SELECT_START).pointer());
    m
});

static FULL_PAD: LazyLock<PadLayout> = LazyLock::new(|| {
    pad("dual", DIAMOND, &[(RETRO_L, "L"), (RETRO_R, "R"), (RETRO_L2, "L2"), (RETRO_R2, "R2")], SELECT_START)
        .sticks()
        .extra(STICK_CLICKS)
        .right(RIGHT_STICK)
});

/// Whether a console has its own controller layout (a custom console's `pad_like` must name one).
pub fn has_own_pad(console_id: &str) -> bool {
    PADS.contains_key(console_id)
}

/// A console's controller; anything not listed gets a whole RetroPad.
pub fn pad_for(console_id: &str) -> PadLayout {
    if let Some(p) = PADS.get(console_id) {
        return p.clone();
    }
    if is_custom_console(console_id)
        && let Some(c) = by_id(console_id)
        && let Some(p) = PADS.get(c.pad_like.as_str())
    {
        return p.clone();
    }
    FULL_PAD.clone()
}

/// Something on a controller. `key` is what layouts are stored under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Control {
    /// What layouts are stored under.
    pub key: String,
    /// The RetroPad button; -1 for the D-pad as a whole, -2 for the stick.
    pub id: i32,
    /// What it's called.
    pub label: String,
    /// `dpad`, `stick`, `face`, `shoulder` or `meta`.
    pub kind: String,
    /// On screen, this D-pad is an analog stick, and drives the left stick.
    #[serde(default, skip_serializing_if = "is_default")]
    pub stick: bool,
}

/// The key of the D-pad in a touch layout.
pub const DPAD_KEY: &str = "dpad";
/// The key of an analog stick of its own in a touch layout.
pub const STICK_KEY: &str = "lstick";

/// Lists a console's on-screen controls.
pub fn controls(console_id: &str) -> Vec<Control> {
    let p = pad_for(console_id);
    let mut out = vec![Control { key: DPAD_KEY.into(), id: -1, label: "D-pad".into(), kind: "dpad".into(), stick: p.stick_first }];
    if p.sticks && !p.stick_first {
        out.push(Control { key: STICK_KEY.into(), id: -2, label: "Stick".into(), kind: "stick".into(), stick: false });
    }
    let mut add = |list: &[PadButton], kind: &str| {
        for b in list {
            out.push(Control { key: format!("b{}", b.id), id: b.id, label: b.label.clone(), kind: kind.into(), stick: false });
        }
    };
    add(&p.face, "face");
    add(&p.shoulder, "shoulder");
    add(&p.meta, "meta");
    if p.stick_first {
        // C buttons: without them a phone can't play these games
        add(&p.right, "face");
    }
    out
}

/// One thing a controller can be mapped to on a console: a button, or one direction of a stick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// The button or stick direction.
    pub id: i32,
    /// What it's called.
    pub label: String,
    /// `dpad`, `face`, `shoulder`, `meta` or `stick`.
    pub group: String,
}

/// Lists all that a console's controller can do, in the order a mapping screen should show them.
pub fn targets(console_id: &str) -> Vec<Target> {
    let p = pad_for(console_id);
    let t = |id: i32, l: &str, g: &str| Target { id, label: l.into(), group: g.into() };
    let mut out = vec![
        t(RETRO_UP, "D-pad up", "dpad"),
        t(RETRO_DOWN, "D-pad down", "dpad"),
        t(RETRO_LEFT, "D-pad left", "dpad"),
        t(RETRO_RIGHT, "D-pad right", "dpad"),
    ];
    fn add(out: &mut Vec<Target>, list: &[PadButton], group: &str) {
        for b in list {
            out.push(Target { id: b.id, label: b.label.clone(), group: group.into() });
        }
    }
    add(&mut out, &p.face, "face");
    add(&mut out, &p.shoulder, "shoulder");
    add(&mut out, &p.meta, "meta");
    add(&mut out, &p.extra, "meta");
    if p.sticks {
        out.push(t(STICK_UP_L, "Stick up", "stick"));
        out.push(t(STICK_DOWN_L, "Stick down", "stick"));
        out.push(t(STICK_LEFT_L, "Stick left", "stick"));
        out.push(t(STICK_RIGHT_L, "Stick right", "stick"));
    }
    add(&mut out, &p.right, "stick");
    out
}

/// What presses a RetroPad button on a gamepad: a button, one direction of an axis, or one
/// direction of a hat (a D-pad reported as a single axis). Numbers are those of the W3C standard
/// gamepad, which native clients translate to and from their platform's names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// A button.
    #[serde(rename = "b", default, skip_serializing_if = "Option::is_none")]
    pub button: Option<i32>,
    /// An axis.
    #[serde(rename = "a", default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<i32>,
    /// A hat.
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub hat: Option<i32>,
    /// For an axis, 1 or -1. For a hat, 1 up, 2 right, 3 down, 4 left.
    #[serde(rename = "d", default, skip_serializing_if = "is_default")]
    pub dir: i32,
    /// Where a trigger reported as an axis sits when let go, -1 or 1. Its travel then counts from
    /// there rather than from the middle.
    #[serde(rename = "r", default, skip_serializing_if = "is_default")]
    pub rest: i32,
}

/// Limit on a button number a browser reports, well above any real controller.
pub const MAX_PAD_BUTTON: i32 = 64;
/// Limit on an axis number a browser reports.
pub const MAX_PAD_AXIS: i32 = 32;

impl Binding {
    /// Checks that this is one button, or one axis or hat and its direction.
    pub fn check(&self) -> Result<(), String> {
        let ok = match (self.button, self.axis, self.hat) {
            (Some(b), None, None) => (0..MAX_PAD_BUTTON).contains(&b) && self.dir == 0 && self.rest == 0,
            (None, Some(a), None) => (0..MAX_PAD_AXIS).contains(&a) && (self.dir == 1 || self.dir == -1) && (-1..=1).contains(&self.rest),
            (None, None, Some(h)) => (0..MAX_PAD_AXIS).contains(&h) && (1..=4).contains(&self.dir) && self.rest == 0,
            _ => false,
        };
        if ok { Ok(()) } else { Err("a gamepad binding must be one button, or one axis or hat and its direction".into()) }
    }
}

/// A binding of one button.
pub fn button(n: i32) -> Binding {
    Binding { button: Some(n), ..Binding::default() }
}

/// A binding of one direction of an axis.
pub fn axis(n: i32, dir: i32) -> Binding {
    Binding { axis: Some(n), dir, ..Binding::default() }
}

/// Maps by position, which is how libretro expects pads to be laid out.
pub fn default_gamepad() -> BTreeMap<i32, Binding> {
    [
        (RETRO_B, 0),
        (RETRO_A, 1),
        (RETRO_Y, 2),
        (RETRO_X, 3),
        (RETRO_L, 4),
        (RETRO_R, 5),
        (RETRO_L2, 6),
        (RETRO_R2, 7),
        (RETRO_SELECT, 8),
        (RETRO_START, 9),
        (RETRO_L3, 10),
        (RETRO_R3, 11),
        (RETRO_UP, 12),
        (RETRO_DOWN, 13),
        (RETRO_LEFT, 14),
        (RETRO_RIGHT, 15),
    ]
    .into_iter()
    .map(|(id, n)| (id, button(n)))
    .collect()
}

/// [`default_gamepad`] for one console: only what its controller has, and its sticks where it has
/// them.
pub fn default_gamepad_for(console_id: &str) -> BTreeMap<i32, Binding> {
    let mut all = default_gamepad();
    for (id, b) in [
        (STICK_LEFT_L, axis(0, -1)),
        (STICK_RIGHT_L, axis(0, 1)),
        (STICK_UP_L, axis(1, -1)),
        (STICK_DOWN_L, axis(1, 1)),
        (STICK_LEFT_R, axis(2, -1)),
        (STICK_RIGHT_R, axis(2, 1)),
        (STICK_UP_R, axis(3, -1)),
        (STICK_DOWN_R, axis(3, 1)),
    ] {
        all.insert(id, b);
    }
    targets(console_id).iter().filter_map(|t| all.get(&t.id).map(|b| (t.id, *b))).collect()
}

/// [`default_keyboard`] for one console. A stick gets I, J, K and L, and where the stick is how
/// games steer it gets the arrows instead.
pub fn default_keyboard_for(console_id: &str) -> BTreeMap<i32, String> {
    let p = pad_for(console_id);
    let mut all = default_keyboard();
    let mut set = |ids: [i32; 4], keys: [&str; 4]| {
        for (id, k) in ids.into_iter().zip(keys) {
            all.insert(id, k.into());
        }
    };
    if p.sticks {
        set([STICK_UP_L, STICK_DOWN_L, STICK_LEFT_L, STICK_RIGHT_L], ["KeyI", "KeyK", "KeyJ", "KeyL"]);
    }
    if p.stick_first {
        set([STICK_UP_L, STICK_DOWN_L, STICK_LEFT_L, STICK_RIGHT_L], ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);
        set([STICK_UP_R, STICK_DOWN_R, STICK_LEFT_R, STICK_RIGHT_R], ["KeyI", "KeyK", "KeyJ", "KeyL"]);
        set([RETRO_UP, RETRO_DOWN, RETRO_LEFT, RETRO_RIGHT], ["KeyT", "KeyG", "KeyF", "KeyH"]);
    }
    targets(console_id).iter().filter_map(|t| all.get(&t.id).map(|k| (t.id, k.clone()))).collect()
}

fn names(list: &[(i32, &str)]) -> BTreeMap<i32, String> {
    list.iter().map(|&(id, k)| (id, k.to_string())).collect()
}

/// Uses `KeyboardEvent.code` names.
pub fn default_keyboard() -> BTreeMap<i32, String> {
    names(&[
        (RETRO_UP, "ArrowUp"),
        (RETRO_DOWN, "ArrowDown"),
        (RETRO_LEFT, "ArrowLeft"),
        (RETRO_RIGHT, "ArrowRight"),
        (RETRO_B, "KeyZ"),
        (RETRO_A, "KeyX"),
        (RETRO_Y, "KeyA"),
        (RETRO_X, "KeyS"),
        (RETRO_L, "KeyQ"),
        (RETRO_R, "KeyW"),
        (RETRO_L2, "KeyE"),
        (RETRO_R2, "KeyR"),
        (RETRO_START, "Enter"),
        (RETRO_SELECT, "ShiftRight"),
        // The stick clicks, which some consoles use for a button of their own: the Wii Remote's Home.
        (RETRO_L3, "KeyD"),
        (RETRO_R3, "KeyF"),
    ])
}

/// For a TV remote playing a game, using `KeyboardEvent.key` names. A remote has few buttons, so
/// Back opens the game's menu, which can also press Start and Select, and a game needing more wants
/// a gamepad.
pub fn default_remote() -> BTreeMap<i32, String> {
    names(&[
        (RETRO_UP, "ArrowUp"),
        (RETRO_DOWN, "ArrowDown"),
        (RETRO_LEFT, "ArrowLeft"),
        (RETRO_RIGHT, "ArrowRight"),
        (RETRO_A, "Enter"),
        (RETRO_B, "MediaPlayPause"),
        (RETRO_SELECT, "MediaRewind"),
        (RETRO_START, "MediaFastForward"),
    ])
}

/// Where a touch control sits. Positions are fractions of the play area; size is a fraction of its
/// shorter side, so a button stays thumb-sized on any screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// Horizontal position, 0 to 1.
    pub x: f64,
    /// Vertical position, 0 to 1.
    pub y: f64,
    /// Size, 0.05 to 0.6.
    pub size: f64,
    /// Opacity, 0.1 to 1.
    pub opacity: f64,
    /// Not shown.
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,
}

/// A whole on-screen controller, by [`Control::key`].
pub type TouchLayout = BTreeMap<String, Placement>;

/// A touch layout for a phone held wide.
pub const LANDSCAPE: &str = "landscape";
/// A touch layout for a phone held tall.
pub const PORTRAIT: &str = "portrait";

const DEFAULT_OPACITY: f64 = 0.7;

/// A console's on-screen controller as it starts out.
pub fn default_touch(console_id: &str, orientation: &str) -> TouchLayout {
    let pad = pad_for(console_id);
    let land = orientation != PORTRAIT;
    let pick = |l: f64, p: f64| if land { l } else { p };
    let mut out = TouchLayout::new();
    let fy = pick(0.62, 0.72); // the height of the D-pad and main buttons
    out.insert(DPAD_KEY.into(), Placement { x: pick(0.13, 0.24), y: fy, size: pick(0.36, 0.3), opacity: DEFAULT_OPACITY, hidden: false });
    if pad.sticks && !pad.stick_first {
        // Between the D-pad and the buttons. PlayStation games nearly all steer with the D-pad, so
        // it starts hidden there, and the editor can show it.
        out.insert(
            STICK_KEY.into(),
            Placement {
                x: pick(0.3, 0.5),
                y: pick(0.84, 0.585),
                size: pick(0.28, 0.2),
                opacity: DEFAULT_OPACITY,
                hidden: console_id == "ps1",
            },
        );
    }
    let cx = pick(0.87, 0.76);
    let s = pick(0.15, 0.125);
    let (dx, dy) = (pick(0.085, 0.15), pick(0.17, 0.085));
    let key = |b: &PadButton| format!("b{}", b.id);
    for (i, b) in pad.face.iter().enumerate() {
        let (mut x, mut y) = (cx, fy);
        match pad.face.len() {
            2 => {
                let side = if i == 1 { 1.0 } else { -1.0 };
                (x, y) = (cx + side * dx * 0.75, fy - side * dy * 0.4);
            }
            3 => {
                x = cx + (i as f64 - 1.0) * dx;
                y = fy + [dy * 0.5, dy * 0.2, -dy * 0.1][i];
            }
            n if n >= 4 && i < 4 => {
                // a diamond, listed as left, top, bottom, right
                let off = [[-dx, 0.0], [0.0, -dy], [0.0, dy], [dx, 0.0]][i];
                (x, y) = (cx + off[0], fy + off[1]);
            }
            _ => {}
        }
        out.insert(key(b), Placement { x, y, size: s, opacity: DEFAULT_OPACITY, hidden: false });
    }
    // Held wide, below the menu button at the top.
    let top = pick(0.2, 0.53);
    for (i, b) in pad.shoulder.iter().enumerate() {
        let (x, y);
        if pad.shoulder.len() == 3 && pad.shoulder.iter().any(|b| b.label == "L") {
            // L and R at the two sides with Z between them: across the screen held tall
            let of = match b.label.as_str() { "L" => 0, "R" => 2, _ => 1 };
            // Z sits a little higher held tall, clear of the stick under it
            (x, y) = (pick([0.1, 0.26, 0.9][of], [0.2, 0.5, 0.8][of]), if of == 1 { pick(top, 0.5) } else { top });
        } else if pad.shoulder.len() == 3 {
            // three in a row above the right-hand buttons
            (x, y) = (cx + (i as f64 - 1.0) * dx * 0.95, pick(0.24, top));
        } else {
            // bars at the two sides; held tall a second pair goes under the first
            let row = (i / 2) as f64;
            let side = pick(0.1 + row * 0.15, 0.18);
            x = if i % 2 == 0 { side } else { 1.0 - side };
            // held tall with two pairs, they sit a little higher so the second clears the buttons below
            y = if pad.shoulder.len() > 3 { pick(top, 0.48 + row * 0.078) } else { top };
        }
        out.insert(key(b), Placement { x, y, size: s * 0.8, opacity: DEFAULT_OPACITY, hidden: false });
    }
    if pad.stick_first {
        // the right stick's directions as a small diamond of their own
        let (rx, ry) = (pick(0.72, 0.5), pick(0.32, 0.62));
        for (i, b) in pad.right.iter().enumerate() {
            let off = [[-dx * 0.6, 0.0], [dx * 0.6, 0.0], [0.0, -dy * 0.6], [0.0, dy * 0.6]][i % 4];
            out.insert(key(b), Placement { x: rx + off[0], y: ry + off[1], size: s * 0.7, opacity: DEFAULT_OPACITY, hidden: false });
        }
    }
    for (i, b) in pad.meta.iter().enumerate() {
        let mut offset = 0.0;
        if pad.meta.len() > 1 {
            offset = if i > 0 { 1.0 } else { -1.0 };
        }
        out.insert(
            key(b),
            // Held wide, they go to the bottom corners, off the picture and its own writing.
            Placement { x: 0.5 + offset * pick(0.4, 0.14), y: 0.93, size: s * 0.72, opacity: DEFAULT_OPACITY, hidden: false },
        );
    }
    out
}

/// A saved gamepad layout.
pub const KIND_GAMEPAD: &str = "gamepad";
/// A saved keyboard layout.
pub const KIND_KEYBOARD: &str = "keyboard";
/// A saved touch layout.
pub const KIND_TOUCH: &str = "touch";

/// Bounds one saved layout; the largest real one is under 2 KB.
pub const MAX_CONTROL_SIZE: usize = 16 << 10;

/// Checks a key name: plain printable text of 1 to 32 characters.
pub fn check_key_name(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 32 {
        return Err("a key name must be between 1 and 32 characters".into());
    }
    if key.chars().any(|r| (r as u32) < 0x20 || r as u32 > 0x7e) {
        return Err("a key name must be plain text".into());
    }
    Ok(())
}

/// Parses the integer keys of a JSON object.
fn int_keys<T>(m: BTreeMap<String, T>) -> Option<BTreeMap<i64, T>> {
    m.into_iter().map(|(k, v)| k.parse::<i64>().ok().map(|k| (k, v))).collect()
}

/// Checks a layout someone wants to save, and returns it in the one form the server stores. It
/// comes from a client, so nothing about it is taken on trust. Map keys come out in text order.
pub fn clean_control(console_id: &str, kind: &str, data: &[u8]) -> Result<String, String> {
    if data.len() > MAX_CONTROL_SIZE {
        return Err("this layout is too large".into());
    }
    fn marshal<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).unwrap_or_default()
    }
    match kind {
        KIND_GAMEPAD => {
            let m: BTreeMap<String, Binding> = serde_json::from_slice(data).map_err(|_| "this gamepad layout can't be read".to_string())?;
            let m = int_keys(m).ok_or_else(|| "this gamepad layout can't be read".to_string())?;
            for (id, b) in &m {
                if *id < 0 || *id >= TARGET_COUNT as i64 {
                    return Err(format!("{id} is not a RetroPad button"));
                }
                b.check()?;
            }
            Ok(marshal(&m.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<String, Binding>>()))
        }
        KIND_KEYBOARD => {
            let m: BTreeMap<String, String> = serde_json::from_slice(data).map_err(|_| "this keyboard layout can't be read".to_string())?;
            let m = int_keys(m).ok_or_else(|| "this keyboard layout can't be read".to_string())?;
            for (id, key) in &m {
                if *id < 0 || *id >= TARGET_COUNT as i64 {
                    return Err(format!("{id} is not a RetroPad button"));
                }
                check_key_name(key)?;
            }
            Ok(marshal(&m.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<String, String>>()))
        }
        KIND_TOUCH => {
            let l: TouchLayout = serde_json::from_slice(data).map_err(|_| "this touch layout can't be read".to_string())?;
            let known: Vec<String> = controls(console_id).into_iter().map(|c| c.key).collect();
            for (k, p) in &l {
                if !known.contains(k) {
                    return Err(format!("this console has no control {}", crate::settings::quote(k)));
                }
                if p.x < 0.0 || p.x > 1.0 || p.y < 0.0 || p.y > 1.0 || p.size < 0.05 || p.size > 0.6 || p.opacity < 0.1 || p.opacity > 1.0 {
                    return Err(format!("{k} is out of range"));
                }
            }
            Ok(marshal(&l))
        }
        _ => Err("unknown kind of layout".into()),
    }
}
