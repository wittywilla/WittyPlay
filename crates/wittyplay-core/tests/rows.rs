// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Tests for the parity rows that are about behaviour rather than a table row each: default
//! controller, keyboard and remote layouts (PLAY-504 to PLAY-508), the defaults a console's pad
//! starts with (PLAY-507), BIOS help (PLAY-544, PLAY-548, PLAY-550) and the profile limits
//! (PLAY-510, PLAY-511).

use wittyplay_core::bios::{bios_help, missing_bios};
use wittyplay_core::consoles::*;
use wittyplay_core::controls::*;
use wittyplay_core::layouts::known_controllers;
use wittyplay_core::profiles::*;
use wittyplay_core::satellaview::{SATELLAVIEW_CORE, is_satellaview};
use wittyplay_core::traits::PS2_BIOS;

#[test]
fn play_504_default_gamepad_layout() {
    let g = default_gamepad();
    let want = [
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
    ];
    assert_eq!(g.len(), want.len());
    for (id, b) in want {
        assert_eq!(g[&id], button(b), "target {id}");
    }
    // Left stick axes 0 and 1, right stick axes 2 and 3, each direction, where a console has sticks.
    let s = default_gamepad_for("ps1");
    for (id, a, d) in [
        (STICK_LEFT_L, 0, -1),
        (STICK_RIGHT_L, 0, 1),
        (STICK_UP_L, 1, -1),
        (STICK_DOWN_L, 1, 1),
        (STICK_LEFT_R, 2, -1),
        (STICK_RIGHT_R, 2, 1),
        (STICK_UP_R, 3, -1),
        (STICK_DOWN_R, 3, 1),
    ] {
        assert_eq!(s[&id], axis(a, d), "stick target {id}");
    }
    assert!(!default_gamepad_for("snes").contains_key(&STICK_UP_L), "no stick where a console has none");
    // The stick steers the D-pad where a console has no stick.
    assert_eq!(default_options("snes").stick_dpad, Some(true));
    assert_eq!(default_options("ps1").stick_dpad, Some(false));
}

#[test]
fn play_505_default_keyboard_layout() {
    let k = default_keyboard();
    for (id, key) in [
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
        (RETRO_L3, "KeyD"),
        (RETRO_R3, "KeyF"),
    ] {
        assert_eq!(k[&id], key, "target {id}");
    }
    let ps = default_keyboard_for("ps1");
    for (id, key) in [(STICK_UP_L, "KeyI"), (STICK_DOWN_L, "KeyK"), (STICK_LEFT_L, "KeyJ"), (STICK_RIGHT_L, "KeyL")] {
        assert_eq!(ps[&id], key, "left stick key {id}");
    }
    // The Nintendo 64's arrows steer its stick, and its D-pad moves to T, G, F and H.
    let n64 = default_keyboard_for("n64");
    for (id, key) in [(RETRO_UP, "KeyT"), (RETRO_DOWN, "KeyG"), (RETRO_LEFT, "KeyF"), (RETRO_RIGHT, "KeyH"), (STICK_UP_L, "ArrowUp")] {
        assert_eq!(n64[&id], key, "N64 target {id}");
    }
    // The GameCube keeps the arrows for its D-pad (the row's mention of it is looser than the code).
    assert_eq!(default_keyboard_for("gc")[&RETRO_UP], "ArrowUp");
}

#[test]
fn play_506_default_remote_layout() {
    let r = default_remote();
    for (id, key) in [
        (RETRO_UP, "ArrowUp"),
        (RETRO_DOWN, "ArrowDown"),
        (RETRO_LEFT, "ArrowLeft"),
        (RETRO_RIGHT, "ArrowRight"),
        (RETRO_A, "Enter"),
        (RETRO_B, "MediaPlayPause"),
        (RETRO_SELECT, "MediaRewind"),
        (RETRO_START, "MediaFastForward"),
    ] {
        assert_eq!(r[&id], key, "target {id}");
    }
    assert_eq!(r.len(), 8, "a remote has few buttons");
}

#[test]
fn play_507_default_controller_behaviour() {
    for c in CONSOLES.iter() {
        let o = default_options(&c.id);
        assert!((o.deadzone - 0.15).abs() < 1e-12 && (o.threshold - 0.5).abs() < 1e-12 && o.turbo_hz == 12, "{}: {o:?}", c.id);
        assert_eq!(o.stick_dpad, Some(!pad_for(&c.id).sticks), "{}: the stick steers the D-pad where there are no sticks", c.id);
        if pad_for(&c.id).aim {
            assert!(o.pointer_stick == "right" && (o.pointer_speed - 1.0).abs() < 1e-12, "{}: aimed consoles use the right stick", c.id);
        } else {
            assert!(o.pointer_stick.is_empty() && o.pointer_speed == 0.0, "{}", c.id);
        }
    }
    assert!(pad_for("wii").aim && !pad_for("ps1").aim);
}

#[test]
fn play_508_touch_layouts() {
    for c in CONSOLES.iter() {
        let (l, p) = (default_touch(&c.id, LANDSCAPE), default_touch(&c.id, PORTRAIT));
        assert_eq!(l.len(), controls(&c.id).len(), "{}", c.id);
        assert_eq!(p.len(), l.len(), "{}", c.id);
        assert_ne!(l, p, "{}: landscape and portrait differ", c.id);
    }
    assert!(controls("ps1").iter().any(|c| c.key == STICK_KEY), "touch sticks");
}

#[test]
fn play_510_profile_limits() {
    assert_eq!(MAX_PROFILES, 200, "up to 200 profiles per person");
    assert_eq!([PROFILE_GAMEPAD, PROFILE_KEYBOARD], ["gamepad", "keyboard"]);
    assert_eq!(PROFILE_FORMAT, "wittyplay-controller-profiles");
    assert_eq!(MAX_IMPORT_ENTRIES, 100);
}

#[test]
fn play_511_known_controllers() {
    let d = known_controllers();
    assert_eq!(d.layouts.len(), 9);
    assert_eq!(d.pads.len(), 45);
    assert!(d.pads.iter().any(|p| p.id == "054c:0ce6" && p.style == "playstation"));
}

#[test]
fn play_544_ps2_bios() {
    // LRPS2 needs one BIOS from a console of the person's; Play! runs without one.
    assert_eq!(PS2_BIOS.example, "scph39001.bin");
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(missing_bios("pcsx2", dir.path()), "scph39001.bin");
    assert_eq!(missing_bios("play", dir.path()), "");
    assert!(bios_help("pcsx2", "PlayStation 2").contains("scph39001.bin"));
    assert_eq!(bios_help("play", "PlayStation 2"), "");
}

#[test]
fn play_548_satellaview() {
    assert_eq!(SATELLAVIEW_BIOS, "BS-X.bin");
    assert_eq!(SATELLAVIEW_CORE, "mesen-s");
    assert!(is_satellaview("SNES/game.bs") && is_satellaview("game.BS") && !is_satellaview("game.sfc"));
    let snes = by_id("snes").unwrap();
    assert!(snes.bios.iter().any(|b| b.file == SATELLAVIEW_BIOS && !b.required), "optional on SNES");
    for c in CONSOLES.iter().filter(|c| c.id != "snes") {
        assert!(c.bios.iter().all(|b| b.file != SATELLAVIEW_BIOS), "{}: nothing else needs it", c.id);
    }
}

#[test]
fn play_550_every_bios_file_says_what_it_is_for() {
    for c in CONSOLES.iter() {
        for b in &c.bios {
            assert!(!b.file.is_empty() && !b.for_.trim().is_empty(), "{}: {b:?}", c.id);
        }
    }
}
