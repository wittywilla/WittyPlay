// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a game's card is drawn as: the shape it came on and a colour of our own for each console, so every app draws
//! the same shelf as the website (`web/app/world/art.tsx`). No maker's logo, and no product drawn after.

/// The form of a console's games, or none for a plain picture.
pub fn form(console: &str) -> Option<&'static str> {
    Some(match console {
        "nes" | "snes" | "n64" | "md" | "32x" | "sms" | "sg1000" | "a2600" | "a5200" | "a7800" | "jaguar" | "neogeo" => "cartridge",
        "gb" | "gbc" | "gg" | "ngp" | "ngpc" | "ws" | "wsc" | "vb" | "pokemini" => "cartridge-notched",
        "gba" => "cartridge-wide",
        "nds" | "3ds" | "switch" | "switch2" | "pce" | "lynx" => "card",
        "ps1" | "ps2" | "ps3" | "psp" | "saturn" | "segacd" | "dc" | "gc" | "wii" | "wiiu" | "xbox" | "3do" => "disc",
        "arcade" | "mame" | "fbneo" => "marquee",
        "c64" | "zx" | "cpc" => "tape",
        "amiga" | "atarist" | "pc98" | "x68000" | "apple2" | "bbc" => "floppy",
        "msx" | "dos" | "pc" => "box",
        _ => return None,
    })
}

/// A console's colour, or none for the theme's own surface.
pub fn colour(console: &str) -> Option<&'static str> {
    Some(match console {
        "nes" => "#e8584f",
        "snes" => "#8f7cf2",
        "gb" | "gbc" => "#8fbd4a",
        "gba" => "#6f6cec",
        "md" => "#3591e6",
        "sms" => "#ee6a3e",
        "gg" => "#25aebd",
        "ps1" => "#8b98b4",
        "pce" => "#ee8f33",
        "a2600" => "#bd7e42",
        "a7800" => "#c65f43",
        "lynx" => "#dda32c",
        "ws" | "wsc" => "#38b69d",
        "ngp" | "ngpc" => "#4f8ce9",
        "vb" => "#d6456a",
        "n64" => "#41ae61",
        "nds" => "#5fb4e4",
        "3ds" => "#e4648f",
        "ps2" => "#5069d9",
        "psp" => "#64829a",
        "dc" => "#ef8146",
        "gc" => "#7b5ecc",
        "wii" => "#4ab7d9",
        "wiiu" => "#36a1c5",
        "ps3" => "#747d90",
        "xbox" => "#5cb444",
        "switch" => "#ef5f5a",
        "switch2" => "#e2694f",
        _ => return None,
    })
}
