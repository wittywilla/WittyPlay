// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Controllers we know by vendor and product, so that common ones work with nothing to set up. A
//! browser that puts a pad in standard order needs no help: all this does then is name its button
//! style. The layouts below are for a browser that doesn't, as happens with cheap USB pads
//! everywhere and with many pads on Linux. They're written from what these devices report, grouped
//! by the order their firmware or driver lists buttons in.
//!
//! A client that isn't a browser reads its platform's own controller names and has no use for any
//! of this.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::controls::{Binding, axis, button};

/// Puts a pad in standard order. `buttons` is indexed by W3C standard number and says where each is
/// really found; `None` means the pad has none. `axes` are the left stick's X and Y and the right
/// stick's X and Y, -1 for none. With no D-pad buttons listed (12 to 15), the D-pad is found by
/// looking: a hat in the last axis, or else the last two axes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawLayout {
    /// Where each standard button is found.
    pub buttons: Vec<Option<Binding>>,
    /// The sticks' axes.
    pub axes: [i32; 4],
}

/// A model. `layout` applies to a browser that doesn't put it in standard order; `linux_layout`,
/// when set, replaces it on Linux, where the kernel's driver chooses the order. `style` says what
/// its face buttons are called: xbox, playstation, nintendo or generic. It only changes words on
/// the screen, as buttons are mapped by where they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownPad {
    /// `vendor:product`, four lowercase hexadecimal digits each.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its button style.
    pub style: String,
    /// The layout for a browser that doesn't order it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layout: String,
    /// The layout on Linux.
    #[serde(rename = "linuxLayout", default, skip_serializing_if = "String::is_empty")]
    pub linux_layout: String,
}

/// Everything a browser needs to read pads it can't assume anything about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControllerData {
    /// The layouts by name.
    pub layouts: BTreeMap<String, RawLayout>,
    /// The known models.
    pub pads: Vec<KnownPad>,
}

fn rb(n: i32) -> Option<Binding> {
    Some(button(n))
}

fn ra(n: i32, dir: i32) -> Option<Binding> {
    Some(axis(n, dir))
}

/// A trigger that rests at -1.
fn rt(n: i32) -> Option<Binding> {
    let mut b = axis(n, 1);
    b.rest = -1;
    Some(b)
}

/// Lists W3C buttons 0 to 3 by where each position is really found.
fn face_order(bottom: i32, right: i32, left: i32, top: i32) -> Vec<Option<Binding>> {
    vec![rb(bottom), rb(right), rb(left), rb(top)]
}

fn with(mut head: Vec<Option<Binding>>, rest: Vec<Option<Binding>>) -> Vec<Option<Binding>> {
    head.extend(rest);
    head
}

/// The table. It's small, and only sent when a client asks.
pub fn known_controllers() -> ControllerData {
    let mut layouts = BTreeMap::new();
    let mut add = |name: &str, axes: [i32; 4], buttons: Vec<Option<Binding>>| {
        layouts.insert(name.to_string(), RawLayout { buttons, axes });
    };
    // The Linux driver for XInput pads: triggers are axes and the D-pad is the last two.
    add(
        "linux-x",
        [0, 1, 3, 4],
        with(
            face_order(0, 1, 2, 3),
            vec![rb(4), rb(5), rt(2), rt(5), rb(6), rb(7), rb(9), rb(10), ra(7, -1), ra(7, 1), ra(6, -1), ra(6, 1), rb(8)],
        ),
    );
    // The Linux drivers for two-stick console pads: the same shape, with Home and the stick clicks a
    // step along.
    add(
        "linux-sony",
        [0, 1, 3, 4],
        with(
            face_order(0, 1, 3, 2),
            vec![rb(4), rb(5), rt(2), rt(5), rb(8), rb(9), rb(11), rb(12), ra(7, -1), ra(7, 1), ra(6, -1), ra(6, 1), rb(10)],
        ),
    );
    add(
        "linux-switch",
        [0, 1, 3, 4],
        with(
            face_order(0, 1, 3, 2),
            vec![rb(4), rb(5), rb(6), rb(7), rb(8), rb(9), rb(11), rb(12), ra(7, -1), ra(7, 1), ra(6, -1), ra(6, 1), rb(10)],
        ),
    );
    // DirectInput's order on many pads: left, bottom, right, top, and the rest in the standard
    // order. The D-pad is usually a hat.
    add(
        "direct-lbrt",
        [0, 1, 2, 3],
        with(face_order(1, 2, 0, 3), vec![rb(4), rb(5), rb(6), rb(7), rb(8), rb(9), rb(10), rb(11), None, None, None, None, rb(12)]),
    );
    // The same, with the right stick's second axis where HID puts it.
    add(
        "direct-sony",
        [0, 1, 2, 5],
        with(face_order(1, 2, 0, 3), vec![rb(4), rb(5), rb(6), rb(7), rb(8), rb(9), rb(10), rb(11), None, None, None, None, rb(12)]),
    );
    // Cheap USB pads: top, right, bottom, left, counting clockwise.
    add("usb-trbl", [0, 1, 2, 3], with(face_order(2, 1, 3, 0), vec![rb(4), rb(5), rb(6), rb(7), rb(8), rb(9), rb(10), rb(11)]));
    // Four-button pads with no triggers or sticks.
    add("usb-snes-trbl", [-1, -1, -1, -1], with(face_order(2, 1, 3, 0), vec![rb(4), rb(5), None, None, rb(8), rb(9)]));
    add("usb-snes-order", [-1, -1, -1, -1], with(face_order(1, 0, 3, 2), vec![rb(4), rb(5), None, None, rb(6), rb(7)]));
    // USB pads with two face buttons and a D-pad on the first axes.
    add("usb-nes", [-1, -1, -1, -1], vec![rb(1), rb(0), None, None, None, None, None, None, rb(2), rb(3)]);

    let pad = |id: &str, name: &str, style: &str, layout: &str, linux: &str| KnownPad {
        id: id.into(),
        name: name.into(),
        style: style.into(),
        layout: layout.into(),
        linux_layout: linux.into(),
    };
    let pads = vec![
        pad("045e:028e", "Xbox 360 pad", "xbox", "", "linux-x"),
        pad("045e:028f", "Xbox 360 pad", "xbox", "", "linux-x"),
        pad("045e:0291", "Xbox 360 wireless receiver", "xbox", "", "linux-x"),
        pad("045e:0719", "Xbox 360 wireless receiver", "xbox", "", "linux-x"),
        pad("045e:02d1", "Xbox One pad", "xbox", "", "linux-x"),
        pad("045e:02dd", "Xbox One pad", "xbox", "", "linux-x"),
        pad("045e:02e3", "Xbox Elite pad", "xbox", "", "linux-x"),
        pad("045e:02ea", "Xbox One S pad", "xbox", "", "linux-x"),
        pad("045e:02fd", "Xbox One S pad", "xbox", "", "linux-x"),
        pad("045e:0b12", "Xbox Series pad", "xbox", "", "linux-x"),
        pad("045e:0b13", "Xbox Series pad", "xbox", "", "linux-x"),
        pad("28de:11ff", "Steam virtual pad", "xbox", "", "linux-x"),
        pad("046d:c21d", "Logitech F310", "xbox", "", "linux-x"),
        pad("046d:c21e", "Logitech F510", "xbox", "", "linux-x"),
        pad("046d:c21f", "Logitech F710", "xbox", "", "linux-x"),
        pad("046d:c216", "Logitech pad in D mode", "generic", "direct-lbrt", ""),
        pad("046d:c218", "Logitech pad in D mode", "generic", "direct-lbrt", ""),
        pad("046d:c219", "Logitech pad in D mode", "generic", "direct-lbrt", ""),
        pad("054c:05c4", "DualShock 4", "playstation", "direct-sony", "linux-sony"),
        pad("054c:09cc", "DualShock 4", "playstation", "direct-sony", "linux-sony"),
        pad("054c:0ba0", "DualShock 4 wireless adapter", "playstation", "direct-sony", "linux-sony"),
        pad("054c:0ce6", "DualSense", "playstation", "direct-sony", "linux-sony"),
        pad("054c:0df2", "DualSense Edge", "playstation", "direct-sony", "linux-sony"),
        pad("054c:0268", "DualShock 3", "playstation", "", "linux-sony"),
        pad("057e:2009", "Switch Pro pad", "nintendo", "", "linux-switch"),
        pad("057e:2006", "Left Joy-Con", "nintendo", "", ""),
        pad("057e:2007", "Right Joy-Con", "nintendo", "", ""),
        pad("057e:200e", "Joy-Con grip", "nintendo", "", "linux-switch"),
        pad("18d1:9400", "Stadia pad", "generic", "", ""),
        pad("0079:0006", "USB pad", "generic", "usb-trbl", ""),
        pad("0079:0011", "USB pad, four buttons", "generic", "usb-snes-trbl", ""),
        pad("081f:e401", "USB pad, four buttons", "nintendo", "usb-snes-trbl", ""),
        pad("0810:e501", "USB pad, four buttons", "nintendo", "usb-snes-trbl", ""),
        pad("12bd:d015", "USB pad, four buttons", "nintendo", "usb-snes-trbl", ""),
        pad("0583:2060", "USB pad, four buttons", "nintendo", "usb-snes-order", ""),
        pad("0e8f:3013", "USB adapter", "generic", "usb-trbl", ""),
        pad("0810:0001", "USB adapter", "generic", "usb-trbl", ""),
        pad("0810:0003", "USB adapter", "generic", "usb-trbl", ""),
        pad("1781:0a9d", "USB pad, two buttons", "nintendo", "usb-nes", ""),
        pad("0e6f:0241", "USB pad", "xbox", "", "linux-x"),
        pad("0f0d:00c1", "USB pad", "nintendo", "direct-lbrt", ""),
        pad("2dc8:6101", "USB pad", "nintendo", "direct-lbrt", ""),
        pad("2dc8:9001", "USB pad", "nintendo", "direct-lbrt", ""),
        pad("1209:2882", "USB pad", "generic", "direct-lbrt", ""),
        pad("0955:7214", "USB pad", "generic", "direct-lbrt", ""),
    ];
    ControllerData { layouts, pads }
}
