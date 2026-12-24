// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The pad drawn on the screen for fingers: where its controls are, and what the fingers on them press.

use super::{
    hands::{State, centred},
    wire::{Control, Controls, Spot, Spots, Touch},
};
use witty_scene::Rect;

/// How far from a control's middle a finger still counts, in halves of its size.
const REACH_DPAD: f32 = 1.35;
const REACH_BUTTON: f32 = 1.18;
const REACH_STICK: f32 = 1.1;
/// The least between a control and the edge of the window.
const EDGE: f32 = 8.0;

/// Where the controls are: the console's own places, with the person's over them. `shape` is the shape of the
/// screen, as the module names it.
pub fn spots(c: &Controls, portrait: bool, shape: &str) -> Spots {
    let of = |t: &Touch| if portrait { t.portrait.clone() } else { t.landscape.clone() }.unwrap_or_default();
    let mut all = of(&c.defaults.touch);
    all.extend(of(&c.saved.touch));
    let own = c.saved.layouts.get(shape).and_then(|l| l.get("controls").or_else(|| l.pointer("/data/controls")));
    all.extend(own.and_then(|o| serde_json::from_value::<Spots>(o.clone()).ok()).unwrap_or_default());
    all
}

/// The middle of a control, which is never closer to an edge than a finger needs, whatever the shape of the window.
fn middle(at: &Spot, area: Rect) -> (f32, f32) {
    let room = at.size * area.w.min(area.h) / 2.0 + EDGE;
    let within = |at: f32, long: f32| (at * long).min(long - room).max(room.min(long / 2.0));
    (area.x + within(at.x, area.w), area.y + within(at.y, area.h))
}

/// A control's place on the screen.
pub fn place(c: &Control, at: &Spot, area: Rect) -> Rect {
    let w = at.size * area.w.min(area.h);
    let h = w * match c.kind.as_str() {
        "meta" => 0.55,
        "shoulder" => 0.62,
        _ => 1.0,
    };
    let (x, y) = middle(at, area);
    Rect::new(x - w / 2.0, y - h / 2.0, w, h)
}

/// The controls that are shown, and where.
pub fn shown<'a>(c: &'a Controls, spots: &'a Spots) -> impl Iterator<Item = (&'a Control, &'a Spot)> {
    c.controls.iter().filter_map(|c| Some((c, spots.get(&c.key).filter(|s| !s.hidden && s.size > 0.0)?)))
}

/// What a finger took hold of as it came down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The stick, wherever it goes now.
    Stick,
    /// The buttons, whichever it is on.
    Buttons,
    /// The console's own screen.
    Screen,
}

fn from_middle(at: &Spot, area: Rect, (x, y): (f32, f32)) -> (f32, f32) {
    let half = (at.size * area.w.min(area.h) / 2.0).max(1.0);
    let (mx, my) = middle(at, area);
    ((x - mx) / half, (y - my) / half)
}

/// What a finger that comes down here takes hold of, if anything of the game's.
pub fn hold(c: &Controls, spots: &Spots, area: Rect, picture: Rect, at: (f32, f32)) -> Option<Hold> {
    for (control, spot) in shown(c, spots) {
        let (x, y) = from_middle(spot, area, at);
        let reach = match control.kind.as_str() {
            _ if control.steers() => REACH_STICK,
            "dpad" => REACH_DPAD,
            _ => REACH_BUTTON,
        };
        if x.hypot(y) <= reach {
            return Some(if control.steers() { Hold::Stick } else { Hold::Buttons });
        }
    }
    ((c.pad.pointer || c.pad.aim) && picture.contains(at.0, at.1)).then_some(Hold::Screen)
}

/// The D-pad's ways, where between two of them is both.
fn ways(x: f32, y: f32) -> u16 {
    const UP: u16 = 1 << 4;
    const DOWN: u16 = 1 << 5;
    const LEFT: u16 = 1 << 6;
    const RIGHT: u16 = 1 << 7;
    if x.hypot(y) < 0.18 {
        return 0;
    }
    let part = (y.atan2(x) / std::f32::consts::FRAC_PI_4).round() as i32;
    [RIGHT, RIGHT | DOWN, DOWN, DOWN | LEFT, LEFT, LEFT | UP, UP, UP | RIGHT][part.rem_euclid(8) as usize]
}

/// What the fingers press. One between two buttons that are close presses both.
pub fn state(c: &Controls, spots: &Spots, area: Rect, fingers: impl Iterator<Item = (Hold, (f32, f32))>) -> State {
    let mut out = State::default();
    for (hold, at) in fingers {
        for (control, spot) in shown(c, spots) {
            let (x, y) = from_middle(spot, area, at);
            let far = x.hypot(y);
            match hold {
                Hold::Stick if control.steers() => {
                    let (x, y) = centred(x, y, 0.12);
                    out.sticks[0] = (x.clamp(-1.0, 1.0) * 32767.0) as i16;
                    out.sticks[1] = (y.clamp(-1.0, 1.0) * 32767.0) as i16;
                }
                Hold::Buttons if control.steers() => {}
                Hold::Buttons if control.kind == "dpad" && far <= REACH_DPAD => out.buttons |= ways(x, y),
                Hold::Buttons if control.kind != "dpad" && far <= REACH_BUTTON && (0..16).contains(&control.id) => {
                    out.buttons |= 1 << control.id
                }
                _ => {}
            }
        }
    }
    out.triggers = [12, 13].map(|t| if out.buttons >> t & 1 == 1 { 255 } else { 0 });
    out
}

/// Where on the console's own picture a point of the window is, from -1 to 1. `turns` are quarters with the clock from
/// how the console made it to how it is seen.
pub fn on_picture(picture: Rect, (x, y): (f32, f32), turns: i32) -> (f32, f32) {
    let part = |at: f32, from: f32, long: f32| if long > 0.0 { ((at - from) / long).clamp(0.0, 1.0) * 2.0 - 1.0 } else { 0.0 };
    let (x, y) = (part(x, picture.x, picture.w), part(y, picture.y, picture.h));
    match turns.rem_euclid(4) {
        1 => (y, -x),
        2 => (-x, -y),
        3 => (-y, x),
        _ => (x, y),
    }
}
