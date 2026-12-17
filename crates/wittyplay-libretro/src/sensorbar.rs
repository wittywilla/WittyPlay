// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A motion controller with a camera finds where it points from what the camera sees: the two
//! glowing ends of a sensor bar. One console core can take those dots from the frontend ("IR
//! passthrough", the option below) instead of working them out from an angle it is told to turn the remote by, which leans
//! on three settings (yaw, pitch and the bar's height) that are wrong in a different way for
//! every window and game. Here the dots are placed so that the pointer lands on the screen where
//! the player's mouse or finger is.
//!
//! The core reads pointer indices 0 to 3 as the camera's dots: X and Y from 0 to 0x7fff across
//! its field, and "pressed" for a dot it can see.

use wittyplay_engine::PointerState;

/// The core option that turns the passthrough on.
pub(crate) const SENSOR_BAR_OPTION: &str = "dolphin_ir_passthrough";

// Where the dots go, measured against the console's own pointer: the hand's fingertip in a
// game's menus, which read it the way every game built on the console's pointer library does. The camera sees the
// bar move the other way to the pointer across, and the same way up and down in the core's terms.
// The screen spans SPAN of the camera's field, with the bar at REST when the pointer is in the
// middle; the bar sits above the middle, as a bar on top of a television does. Both dots stay in
// view at every edge. The bar is GAP of the field wide, as it looks from a couple of metres away.
const SPAN_X: f64 = 0.443;
const SPAN_Y: f64 = 0.608;
const REST_X: f64 = 0.5;
const REST_Y: f64 = 0.36;
const GAP: f64 = 0.2;

/// The camera's view of the sensor bar for a pointer: dot 0 and dot 1, the bar's two ends;
/// nothing else in view.
pub(crate) fn sensor_dot(p: PointerState, index: u32, id: u32) -> i16 {
    if index > 1 {
        return 0;
    }
    // The pointer, 0 to 1 across the picture.
    let px = (f64::from(p.x) + 32767.0) / (2.0 * 32767.0);
    let py = (f64::from(p.y) + 32767.0) / (2.0 * 32767.0);
    let mut x = REST_X - (px - 0.5) * SPAN_X;
    let y = REST_Y + (py - 0.5) * SPAN_Y;
    if index == 0 {
        x -= GAP / 2.0;
    } else {
        x += GAP / 2.0;
    }
    match id {
        0 => to_field(x),
        1 => to_field(y),
        2 => 1, // in view
        _ => 0,
    }
}

fn to_field(f: f64) -> i16 {
    (f.clamp(0.0, 1.0) * 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_dots() {
        let mid = |p: PointerState| -> (i32, i32) {
            let x = (i32::from(sensor_dot(p, 0, 0)) + i32::from(sensor_dot(p, 1, 0))) / 2;
            (x, i32::from(sensor_dot(p, 0, 1)))
        };
        let (cx, cy) = mid(PointerState::default());
        assert!((cx - 0x7fff / 2).abs() <= 2, "pointer in the middle: bar at x {cx}, want the middle");
        let (rx, _) = mid(PointerState { x: 0x7fff, ..Default::default() });
        let (_, dy) = mid(PointerState { y: 0x7fff, ..Default::default() });
        assert!(
            rx < cx && dy > cy,
            "the camera should see the bar move left as the pointer goes right, and down with it: right {rx}, down {dy}, middle {cx},{cy}"
        );
        // Both dots stay in the camera's view at every corner, and nothing else is seen.
        for p in [PointerState { x: -0x7fff, y: -0x7fff, pressed: false }, PointerState { x: 0x7fff, y: 0x7fff, pressed: false }] {
            for i in 0..2 {
                let (x, y) = (sensor_dot(p, i, 0), sensor_dot(p, i, 1));
                assert!(x > 0 && x < 0x7fff && y > 0 && y < 0x7fff, "dot {i} out of view at {p:?}: {x},{y}");
                assert_eq!(sensor_dot(p, i, 2), 1, "dot {i} not seen");
            }
        }
        assert_eq!(sensor_dot(PointerState::default(), 2, 2), 0, "a third dot is seen");
    }
}
