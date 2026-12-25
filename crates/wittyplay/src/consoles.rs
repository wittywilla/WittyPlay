// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The consoles this server plays, as every client lists them: what a client needs to lay out a console's
//! games (era, years, media, capabilities, shelf), the core each console has, and how each core is
//! described. `GET /games/consoles`' answer is read by the apps, so its shape stays exactly the
//! server's.

use crate::app::App;
use crate::decide::{Pick, cpu_options, draws_wrong_here, pick_core, preferred_cores, right_on_the_card};
use crate::platforms::{
    CoreSupport, SOFTWARE_NOTICE, card_fault_notice, core_support_for, cpu_drawing_on, gpu_message, host_goos, keeps_on_cpu, no_core_words,
    only_cores_for,
};
use crate::standalone::{Offer, ready_emulator, standalone_words};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use witty::host::HostClient;
use wittyplay_core::bios::missing_bios;
use wittyplay_core::consoles::{Console, TEST_CONSOLE, all, by_id};
use wittyplay_core::controls::{PadLayout, pad_for};
use wittyplay_core::customconsoles::is_custom_console;
use wittyplay_core::traits::traits;
use wittyplay_cores::{Core, SOURCE_CUSTOM};
use wittyplay_meta::logos::console_photos::console_photo_variants;

// Eras, oldest first. Clients name them.
const ERA_FIRST: &str = "first";
const ERA_8BIT: &str = "8-bit";
const ERA_16BIT: &str = "16-bit";
const ERA_EARLY_3D: &str = "early-3d";
const ERA_DISC: &str = "disc";
const ERA_POCKET: &str = "pocket";

/// A console's games come on cartridges. What they come on sets the shape of their spines on a shelf.
pub const MEDIA_CART: &str = "cart";
/// They come on a handheld's small cartridges.
pub const MEDIA_POCKET: &str = "pocket";
/// They come on discs.
pub const MEDIA_DISC: &str = "disc";

const LOOK_CLEAN: &str = "Clean";
const LOOK_SCANLINES: &str = "Scanlines";
const LOOK_LCD: &str = "Handheld LCD";

/// Everything a game menu, a player and a controller screen build from.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ConsoleCapabilities {
    pub screens: ScreenCaps,
    pub input: InputCaps,
    pub media: MediaCaps,
    pub play: PlayCaps,
    pub picture: PictureCaps,
}

/// One screen, or two (DS, 3DS), and how two can be arranged.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScreenCaps {
    pub count: i64,
    /// The screen that takes touch, counted from 1, or 0 for none.
    #[serde(skip_serializing_if = "is_zero")]
    pub touch: i64,
    /// Layouts a client can offer, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<&'static str>,
    /// How each core sets those layouts, by core id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<&'static str, ScreenOptions>,
    /// Where each screen is in a frame of the stacked layout, as fractions of the frame.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frame: Vec<ScreenRect>,
}

/// One screen's part of a frame.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The core option that picks a layout, and the value for each of ours, as it is and with the two
/// screens swapped.
#[derive(Debug, Clone, Serialize)]
pub struct ScreenOptions {
    pub layout: &'static str,
    pub values: BTreeMap<&'static str, [&'static str; 2]>,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub swap: &'static str,
    #[serde(rename = "swapValues", skip_serializing_if = "Option::is_none")]
    pub swap_values: Option<[&'static str; 2]>,
}

/// How a console with two screens shows them in a game being played.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreensNow {
    /// The layouts there are, in order.
    pub layouts: Vec<&'static str>,
    /// The one shown.
    pub layout: &'static str,
    /// The two screens have changed places.
    pub swapped: bool,
}

impl ScreenOptions {
    /// The layout a core's options say now, and whether the screens have changed places: `None` when the core is
    /// set to something that isn't one of ours.
    pub fn now(&self, value: impl Fn(&str) -> Option<String>) -> Option<(&'static str, bool)> {
        let v = value(self.layout)?;
        let (layout, pair) = self.values.iter().find(|(_, pair)| pair.contains(&v.as_str()))?;
        let swapped = match self.swap_values {
            Some(two) => value(self.swap).is_some_and(|s| s == two[1]),
            None => v == pair[1],
        };
        Some((layout, swapped))
    }

    /// The options that show a layout this way round.
    pub fn set(&self, layout: &str, swapped: bool) -> Option<Vec<(&'static str, &'static str)>> {
        let mut out = vec![(self.layout, self.values.get(layout)?[usize::from(swapped)])];
        if let Some(two) = self.swap_values {
            out.push((self.swap, two[usize::from(swapped)]));
        }
        Some(out)
    }
}

/// What a console can do, built in or added.
pub fn capabilities(console: &str) -> Option<ConsoleCapabilities> {
    console_traits_table(console).or_else(|| by_id(console).and_then(|c| traits_for(&c))).map(|t| t.caps)
}

/// What a player can hold.
#[derive(Debug, Clone, Default, Serialize)]
pub struct InputCaps {
    pub ports: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub multitap: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub sticks: i64,
    #[serde(rename = "analogTriggers", skip_serializing_if = "is_false")]
    pub analog_triggers: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub touch: bool,
    #[serde(rename = "lightGun", skip_serializing_if = "is_false")]
    pub light_gun: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub mouse: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub motion: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub keyboard: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub mic: bool,
}

/// Discs, memory cards, BIOS and region.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaCaps {
    #[serde(skip_serializing_if = "is_false")]
    pub discs: bool,
    #[serde(rename = "memoryCards", skip_serializing_if = "is_zero")]
    pub memory_cards: i64,
    /// none, optional or required, from the console's list of BIOS files.
    pub bios: String,
    /// The core option that picks the console's region, by core id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub region: BTreeMap<&'static str, &'static str>,
}

/// What a game menu can offer while playing.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PlayCaps {
    #[serde(skip_serializing_if = "is_false")]
    pub rumble: bool,
    /// Rewind is on for these games unless someone turns it off.
    #[serde(rename = "rewindByDefault", skip_serializing_if = "is_false")]
    pub rewind_by_default: bool,
}

/// The picture's shape and the Look it starts with.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PictureCaps {
    pub aspect: &'static str,
    #[serde(skip_serializing_if = "is_false")]
    pub integer: bool,
    pub look: &'static str,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}

/// One console's row.
#[derive(Debug, Clone)]
pub struct ConsoleTraits {
    pub era: &'static str,
    pub launched: i64,
    pub ended: i64,
    pub media: &'static str,
    pub caps: ConsoleCapabilities,
}

fn caps(ports: i64, look: &'static str, aspect: &'static str, integer: bool) -> ConsoleCapabilities {
    ConsoleCapabilities {
        screens: ScreenCaps { count: 1, ..Default::default() },
        input: InputCaps { ports, ..Default::default() },
        picture: PictureCaps { aspect, integer, look },
        ..Default::default()
    }
}

fn row(era: &'static str, launched: i64, ended: i64, media: &'static str, caps: ConsoleCapabilities) -> ConsoleTraits {
    ConsoleTraits { era, launched, ended, media, caps }
}

fn rewind_on(mut c: ConsoleCapabilities) -> ConsoleCapabilities {
    c.play.rewind_by_default = true;
    c
}

fn rumble(mut c: ConsoleCapabilities) -> ConsoleCapabilities {
    c.play.rumble = true;
    c
}

const TWO_SCREEN_LAYOUTS: [&str; 4] = ["stacked", "side", "big", "single"];

fn melonds_screens() -> ScreenOptions {
    ScreenOptions {
        layout: "melonds_screen_layout",
        values: BTreeMap::from([
            ("stacked", ["Top/Bottom", "Bottom/Top"]),
            ("side", ["Left/Right", "Right/Left"]),
            ("big", ["Hybrid Top", "Hybrid Bottom"]),
            ("single", ["Top Only", "Bottom Only"]),
        ]),
        swap: "",
        swap_values: None,
    }
}

fn azahar_screens() -> ScreenOptions {
    ScreenOptions {
        layout: "citra_layout_option",
        values: BTreeMap::from([
            ("stacked", ["default", "default"]),
            ("side", ["side_by_side", "side_by_side"]),
            ("big", ["large_screen", "large_screen"]),
            ("single", ["single_screen", "single_screen"]),
        ]),
        swap: "citra_swap_screen",
        swap_values: Some(["Top", "Bottom"]),
    }
}

/// A console's row of the table, for a console id this table knows. Years are when each first went
/// on sale and when it stopped being made, roughly: they place a console on the Eras page.
pub fn console_traits_table(id: &str) -> Option<ConsoleTraits> {
    let c = |ports, look, aspect, integer| caps(ports, look, aspect, integer);
    Some(match id {
        "a2600" => row(ERA_FIRST, 1977, 1992, MEDIA_CART, rewind_on(c(2, LOOK_SCANLINES, "4:3", true))),
        "a7800" => row(ERA_8BIT, 1986, 1992, MEDIA_CART, rewind_on(c(2, LOOK_SCANLINES, "4:3", true))),
        "nes" => {
            let mut k = rewind_on(c(2, LOOK_SCANLINES, "4:3", true));
            (k.input.multitap, k.input.light_gun) = (4, true);
            row(ERA_8BIT, 1983, 1995, MEDIA_CART, k)
        }
        "sms" => {
            let mut k = rewind_on(c(2, LOOK_SCANLINES, "4:3", true));
            k.input.light_gun = true;
            row(ERA_8BIT, 1985, 1992, MEDIA_CART, k)
        }
        "snes" => {
            let mut k = rewind_on(c(2, LOOK_SCANLINES, "4:3", true));
            (k.input.multitap, k.input.light_gun, k.input.mouse) = (5, true, true);
            row(ERA_16BIT, 1990, 2003, MEDIA_CART, k)
        }
        "md" => {
            let mut k = rewind_on(c(2, LOOK_SCANLINES, "4:3", true));
            (k.input.multitap, k.input.light_gun, k.input.mouse) = (4, true, true);
            row(ERA_16BIT, 1988, 1997, MEDIA_CART, k)
        }
        "pce" => {
            let mut k = rewind_on(c(2, LOOK_SCANLINES, "4:3", true));
            (k.input.multitap, k.media.discs) = (5, true);
            row(ERA_16BIT, 1987, 1994, MEDIA_CART, k)
        }
        "gb" => row(ERA_POCKET, 1989, 2003, MEDIA_POCKET, rewind_on(c(1, LOOK_LCD, "10:9", true))),
        "gba" => row(ERA_POCKET, 2001, 2010, MEDIA_POCKET, rumble(rewind_on(c(1, LOOK_LCD, "3:2", true)))),
        "gg" => row(ERA_POCKET, 1990, 1997, MEDIA_POCKET, rewind_on(c(1, LOOK_LCD, "10:9", true))),
        "lynx" => row(ERA_POCKET, 1989, 1995, MEDIA_POCKET, rewind_on(c(1, LOOK_LCD, "160:102", true))),
        "ws" => row(ERA_POCKET, 1999, 2003, MEDIA_POCKET, rewind_on(c(1, LOOK_LCD, "14:9", true))),
        "ngp" => row(ERA_POCKET, 1998, 2001, MEDIA_POCKET, rewind_on(c(1, LOOK_LCD, "20:19", true))),
        "vb" => row(ERA_POCKET, 1995, 1996, MEDIA_POCKET, rewind_on(c(1, LOOK_CLEAN, "384:224", true))),
        "n64" => {
            let mut k = rumble(c(4, LOOK_CLEAN, "4:3", false));
            k.input.sticks = 1;
            row(ERA_EARLY_3D, 1996, 2002, MEDIA_CART, k)
        }
        "ps1" => {
            let mut k = rumble(c(2, LOOK_CLEAN, "4:3", false));
            (k.input.multitap, k.input.sticks, k.input.light_gun, k.input.mouse) = (8, 2, true, true);
            (k.media.discs, k.media.memory_cards) = (true, 2);
            k.media.region = BTreeMap::from([("pcsx_rearmed", "pcsx_rearmed_region")]);
            row(ERA_EARLY_3D, 1994, 2006, MEDIA_DISC, k)
        }
        "dc" => {
            let mut k = rumble(c(4, LOOK_CLEAN, "4:3", false));
            (k.input.sticks, k.input.analog_triggers, k.input.light_gun, k.input.mouse, k.input.keyboard) = (1, true, true, true, true);
            k.media.discs = true;
            row(ERA_DISC, 1998, 2001, MEDIA_DISC, k)
        }
        "ps2" => {
            let mut k = rumble(c(2, LOOK_CLEAN, "4:3", false));
            (k.input.multitap, k.input.sticks) = (8, 2);
            (k.media.discs, k.media.memory_cards) = (true, 2);
            row(ERA_DISC, 2000, 2013, MEDIA_DISC, k)
        }
        "psp" => {
            let mut k = c(1, LOOK_CLEAN, "16:9", false);
            k.input.sticks = 1;
            row(ERA_POCKET, 2004, 2014, MEDIA_POCKET, k)
        }
        "nds" => {
            let mut k = c(1, LOOK_CLEAN, "4:3", true);
            k.screens = ScreenCaps {
                count: 2,
                touch: 2,
                layouts: TWO_SCREEN_LAYOUTS.to_vec(),
                options: BTreeMap::from([("melonds", melonds_screens())]),
                frame: vec![ScreenRect { x: 0.0, y: 0.0, w: 1.0, h: 0.5 }, ScreenRect { x: 0.0, y: 0.5, w: 1.0, h: 0.5 }],
            };
            (k.input.touch, k.input.mic) = (true, true);
            row(ERA_POCKET, 2004, 2014, MEDIA_POCKET, k)
        }
        "3ds" => {
            let mut k = c(1, LOOK_CLEAN, "5:3", false);
            k.screens = ScreenCaps {
                count: 2,
                touch: 2,
                layouts: TWO_SCREEN_LAYOUTS.to_vec(),
                options: BTreeMap::from([("azahar", azahar_screens())]),
                // The default layout: the bottom screen (320) centred under the top (400).
                frame: vec![ScreenRect { x: 0.0, y: 0.0, w: 1.0, h: 0.5 }, ScreenRect { x: 0.1, y: 0.5, w: 0.8, h: 0.5 }],
            };
            (k.input.touch, k.input.sticks, k.input.motion, k.input.mic) = (true, 1, true, true);
            k.media.region = BTreeMap::from([("azahar", "citra_region_value")]);
            row(ERA_POCKET, 2011, 2020, MEDIA_POCKET, k)
        }
        "gc" => {
            let mut k = rumble(c(4, LOOK_CLEAN, "4:3", false));
            (k.input.sticks, k.input.analog_triggers) = (2, true);
            (k.media.discs, k.media.memory_cards) = (true, 2);
            row(ERA_DISC, 2001, 2007, MEDIA_DISC, k)
        }
        "wii" => {
            let mut k = rumble(c(4, LOOK_CLEAN, "16:9", false));
            (k.input.sticks, k.input.motion, k.input.light_gun) = (1, true, true);
            k.media.discs = true;
            row(ERA_DISC, 2006, 2013, MEDIA_DISC, k)
        }
        "wiiu" => {
            let mut k = rumble(c(1, LOOK_CLEAN, "16:9", false));
            (k.input.sticks, k.input.touch, k.input.motion, k.input.mic) = (2, true, true, true);
            k.media.discs = true;
            row(ERA_DISC, 2012, 2017, MEDIA_DISC, k)
        }
        "ps3" => {
            let mut k = rumble(c(2, LOOK_CLEAN, "16:9", false));
            (k.input.sticks, k.input.motion) = (2, true);
            k.media.discs = true;
            row(ERA_DISC, 2006, 2017, MEDIA_DISC, k)
        }
        "xbox" => {
            let mut k = rumble(c(4, LOOK_CLEAN, "4:3", false));
            (k.input.sticks, k.input.analog_triggers) = (2, true);
            k.media.discs = true;
            row(ERA_DISC, 2001, 2006, MEDIA_DISC, k)
        }
        "switch" | "switch2" => {
            let mut k = rumble(c(1, LOOK_CLEAN, "16:9", false));
            (k.input.sticks, k.input.touch, k.input.motion) = (2, true, true);
            if id == "switch" { row(ERA_DISC, 2017, 0, MEDIA_CART, k) } else { row(ERA_DISC, 2025, 0, MEDIA_CART, k) }
        }
        _ => return None,
    })
}

/// A console's row, or none for one the table doesn't know (a custom console takes the row of the
/// console whose pad it copies, if any).
pub fn traits_for(c: &Console) -> Option<ConsoleTraits> {
    console_traits_table(&c.id).or_else(|| if c.pad_like.is_empty() { None } else { console_traits_table(&c.pad_like) })
}

/// A console's era (`first`, `8-bit`, `16-bit`, `early-3d`, `disc`, `pocket`; "" for none) and how many players
/// its games take (0 when not known).
pub fn era_and_ports(console: &str) -> (&'static str, i64) {
    console_traits_table(console).or_else(|| by_id(console).and_then(|c| traits_for(&c))).map_or(("", 0), |t| (t.era, t.caps.input.ports))
}

/// Says whether a console plays here and how, in a few words for a card.
pub fn console_standing(app: &App, c: &Console, offers: &[Offer]) -> (bool, String) {
    if let Ok(e) = app.engine()
        && let Some(got) = e.cores.for_console(c, "")
    {
        return (true, format!("On {}", got.name));
    }
    if let Some(o) = offers.iter().find(|o| o.ready) {
        return (true, format!("In {}", o.name));
    }
    let os = app.engine().map(|e| e.host_os.clone()).unwrap_or_else(|_| host_goos().into());
    let how = if only_cores_for(&mut c.clone(), &os, |_| false) && c.emulators.is_empty() {
        "No core for this system"
    } else if c.cores.is_empty() && c.emulators.is_empty() {
        "Needs an emulator of your own"
    } else if c.cores.is_empty() {
        "Needs a standalone emulator"
    } else {
        "Needs a download"
    };
    (false, how.into())
}

/// Sums up a console's BIOS list as none, optional or required.
pub fn bios_need(c: &Console) -> &'static str {
    let mut need = "none";
    for b in &c.bios {
        if b.required {
            return "required";
        }
        need = "optional";
    }
    need
}

/// The consoles whose games rewind unless someone says otherwise.
pub fn console_rewinds(console: &str) -> bool {
    if let Some(t) = console_traits_table(console) {
        return t.caps.play.rewind_by_default;
    }
    // Only a custom console (its id starts custom-) can borrow another's row.
    if !console.starts_with("custom-") {
        return false;
    }
    by_id(console).and_then(|c| traits_for(&c)).is_some_and(|t| t.caps.play.rewind_by_default)
}

/// How a console's games stand on a shelf: its case, and its cartridge or disc, as shapes a client
/// draws itself around the game's own cover.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ShelfLook {
    pub case: ShelfShape,
    pub cart: ShelfShape,
}

/// What it is, its front's width over height, and how tall it stands beside the others of its kind.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ShelfShape {
    pub kind: &'static str,
    pub aspect: f64,
    pub height: f64,
}

const fn shape(kind: &'static str, aspect: f64, height: f64) -> ShelfShape {
    ShelfShape { kind, aspect, height }
}

fn shelf_look(id: &str) -> Option<ShelfLook> {
    let (case, cart) = match id {
        "a2600" | "a7800" => (shape("box", 0.72, 1.0), shape("cart", 0.85, 0.75)),
        "nes" => (shape("box", 0.71, 1.0), shape("cart", 0.89, 1.0)),
        "sms" => (shape("clamshell", 0.71, 1.0), shape("cart", 0.8, 0.85)),
        "snes" => (shape("box", 1.39, 0.68), shape("cart", 1.18, 0.82)),
        "md" => (shape("clamshell", 0.71, 1.0), shape("cart", 0.83, 0.88)),
        "pce" => (shape("jewel", 1.0, 0.66), shape("card", 1.58, 0.45)),
        "gb" => (shape("box", 0.96, 0.6), shape("cart", 0.88, 0.5)),
        "gba" => (shape("box", 0.96, 0.6), shape("cart", 1.6, 0.45)),
        "gg" => (shape("clamshell", 0.75, 0.75), shape("cart", 1.28, 0.5)),
        "lynx" => (shape("box", 0.96, 0.6), shape("card", 1.4, 0.45)),
        "ws" => (shape("box", 0.96, 0.6), shape("cart", 1.4, 0.45)),
        "ngp" => (shape("box", 0.96, 0.6), shape("cart", 1.3, 0.45)),
        "vb" => (shape("box", 1.39, 0.68), shape("cart", 0.9, 0.7)),
        "n64" => (shape("box", 1.39, 0.68), shape("cart", 1.12, 0.78)),
        "ps1" | "dc" => (shape("jewel", 1.0, 0.66), shape("disc", 1.0, 0.66)),
        "ps2" | "wii" | "wiiu" | "xbox" => (shape("keep", 0.71, 1.0), shape("disc", 1.0, 0.66)),
        "psp" => (shape("keep", 0.58, 0.95), shape("disc", 1.0, 0.45)),
        "nds" | "3ds" => (shape("keep", 0.91, 0.72), shape("card", 0.94, 0.45)),
        "gc" => (shape("keep", 0.72, 0.95), shape("disc", 1.0, 0.45)),
        "ps3" => (shape("keep", 0.87, 0.9), shape("disc", 1.0, 0.66)),
        "switch" | "switch2" => (shape("keep", 0.62, 0.9), shape("card", 0.72, 0.4)),
        _ => return None,
    };
    Some(ShelfLook { case, cart })
}

/// A console's shelf look, or the look of the console whose pad it copies.
pub fn shelf_look_for(c: &Console) -> Option<ShelfLook> {
    shelf_look(&c.id).or_else(|| if c.pad_like.is_empty() { None } else { shelf_look(&c.pad_like) })
}

/// The name to ask the logo service for, kind "console": what the server's metadata calls it, or
/// its name.
pub fn console_logo_name(c: &Console) -> String {
    let n = match c.id.as_str() {
        "nes" => "Nintendo Entertainment System",
        "snes" => "Super Nintendo Entertainment System",
        "gb" => "Game Boy",
        "gba" => "Game Boy Advance",
        "md" => "Sega Genesis",
        "sms" => "Master System",
        "gg" => "Game Gear",
        "ps1" => "PlayStation",
        "ps2" => "PlayStation 2",
        "psp" => "PlayStation Portable",
        "pce" => "TurboGrafx-16",
        "a2600" => "Atari 2600",
        "a7800" => "Atari 7800",
        "lynx" => "Atari Lynx",
        "ws" => "WonderSwan",
        "ngp" => "Neo Geo Pocket",
        "vb" => "Virtual Boy",
        "n64" => "Nintendo 64",
        "nds" => "Nintendo DS",
        "3ds" => "Nintendo 3DS",
        "dc" => "Dreamcast",
        _ => return c.name.clone(),
    };
    n.to_string()
}

// ---- how each core is described ----

/// One core's line, for choosing between a console's cores: in the core picker and in
/// `GET /games/consoles` (coreAbout).
#[derive(Debug, Clone, Serialize)]
pub struct CoreNote {
    /// accuracy, speed or balanced, beside its console's other cores; "" for a console's only core.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub strength: &'static str,
    pub about: &'static str,
    /// What a person reads before it is downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms: Option<wittyplay_core::terms::Terms>,
    /// When the core won't start without one of these files of the owner's own and its traits don't
    /// already say so. Any one of them will do.
    #[serde(skip)]
    pub bios: &'static [&'static str],
}

const PSX_BIOS: &[&str] = &["scph5501.bin", "scph5500.bin", "scph5502.bin"];

type NoteRow = (&'static str, &'static str, &'static str, &'static [&'static str]);

const CORE_NOTES: &[NoteRow] = &[
    ("fceumm", "balanced", "Fast and compatible, with the widest support for unusual cartridges and the Famicom Disk System.", &[]),
    ("nestopia", "accuracy", "Accurate, and plays nearly every game, the Famicom Disk System too.", &[]),
    ("mesen", "accuracy", "The most accurate, and plays every game. Uses more of the processor.", &[]),
    ("quicknes", "speed", "The lightest, for slow servers. Plays the well-known games, not unusual cartridges.", &[]),
    ("mednafen_supafaust", "speed", "Fast and accurate for nearly every game, spread over several processor cores.", &[]),
    ("bsnes2014_performance", "balanced", "bsnes's lighter profile from 2014: accurate, and easy on most servers.", &[]),
    ("mesen-s", "accuracy", "Very accurate, and the one that plays Satellaview games (with BS-X.bin).", &[]),
    ("bsnes", "accuracy", "Today's bsnes, the reference for accuracy, and the heaviest on the processor.", &[]),
    ("gambatte", "accuracy", "Very accurate, and light.", &[]),
    ("sameboy", "accuracy", "The most accurate, with Super Game Boy borders and colors.", &[]),
    ("mgba", "balanced", "Accurate and fast, with the most features.", &[]),
    ("gearboy", "speed", "Light and fast, with good compatibility.", &[]),
    ("vba_next", "speed", "Fast, for slower servers, and less accurate.", &[]),
    ("vbam", "balanced", "VisualBoyAdvance-M: long-tested, with good compatibility.", &[]),
    ("gpsp", "speed", "The lightest, for low-power servers, and the least accurate. Has a BIOS of its own built in.", &[]),
    ("blastem", "accuracy", "Very accurate.", &[]),
    ("clownmdemu", "balanced", "A newer, accurate core.", &[]),
    ("gearsystem", "accuracy", "Accurate, for Master System, Game Gear and SG-1000.", &[]),
    ("smsplus", "speed", "Light and fast.", &[]),
    ("pcsx_rearmed", "speed", "Fast and light, and plays most games without a BIOS file.", &[]),
    ("mednafen_psx", "accuracy", "The most accurate, drawn by the processor at the console's own size.", PSX_BIOS),
    ("swanstation", "balanced", "Fast, and sharper: drawn on a graphics card at higher resolutions.", PSX_BIOS),
    ("mednafen_psx_hw", "accuracy", "Beetle PSX's accuracy, drawn on a graphics card at higher resolutions.", PSX_BIOS),
    ("mednafen_pce_fast", "speed", "Fast, and plays CD games with your System Card file.", &[]),
    ("mednafen_pce", "accuracy", "The full Beetle PCE: more accurate, and plays SuperGrafx games too.", &[]),
    ("mednafen_supergrafx", "balanced", "Made for the SuperGrafx, and plays PC Engine games as well.", &[]),
    ("stella2014", "speed", "Stella from 2014: light, and plays nearly every game.", &[]),
    ("stella", "accuracy", "Today's Stella: the most accurate, with the newest fixes.", &[]),
    ("prosystem", "", "Plays Atari 7800 games, with the start-up screen when you add its BIOS.", &[]),
    ("handy", "speed", "Light, and plays most games; better with the Lynx's boot ROM.", &[]),
    ("mednafen_lynx", "accuracy", "Mednafen's version of Handy: more accurate.", &["lynxboot.img"]),
    ("mednafen_wswan", "", "Accurate WonderSwan and WonderSwan Color.", &[]),
    ("mednafen_ngp", "accuracy", "Accurate Neo Geo Pocket and Color.", &[]),
    ("race", "speed", "Light and fast, with good compatibility.", &[]),
    ("mednafen_vb", "", "Accurate Virtual Boy.", &[]),
    ("mupen64plus_next", "balanced", "Plays most games, and sharper at higher resolutions on a graphics card.", &[]),
    ("parallel_n64", "accuracy", "Its own graphics plugins, for games Mupen64Plus-Next draws wrongly. Plays libdragon homebrew too.", &[]),
    ("melonds", "accuracy", "Accurate, with the DS's own start-up menu when you add its firmware.", &[]),
    ("desmume", "balanced", "Long-tested, and plays most games.", &[]),
    ("azahar", "accuracy", "Carries on from Citra, and plays the most games.", &[]),
    ("panda3ds", "", "A newer core, which plays fewer games.", &[]),
    ("dolphin", "accuracy", "Dolphin, as a core: plays GameCube and Wii games on the server's graphics card.", &[]),
    ("pcsx2", "accuracy", "LRPS2, made from PCSX2: plays the most games. Needs a BIOS from your console.", &[]),
    ("play", "balanced", "Play!: needs no BIOS, and plays fewer games.", &[]),
    ("ppsspp", "", "Plays nearly every PSP game, sharper at higher resolutions on a graphics card.", &[]),
    ("flycast", "", "Plays Dreamcast games, sharper at higher resolutions on a graphics card.", &[]),
];

/// A core's line, or none for a core the table doesn't know, such as a custom one.
pub fn core_note_for(id: &str) -> Option<CoreNote> {
    CORE_NOTES.iter().find(|r| r.0 == id).map(|r| CoreNote {
        strength: r.1,
        about: r.2,
        terms: wittyplay_core::terms::core_terms(id),
        bios: r.3,
    })
}

/// Every core that has a note.
#[cfg(test)]
pub fn core_note_ids() -> impl Iterator<Item = &'static str> {
    CORE_NOTES.iter().map(|r| r.0)
}

// ---- the names a console is shown by ----

/// The consoles whose usual names stay whichever photo version is chosen, by id.
pub const CFG_CONSOLE_NAMES_KEPT: &str = "consoleNamesKept";
/// The photo version an administrator chose for each console, by id (the logos group keeps it).
pub const CFG_CONSOLE_PHOTO_VARIANTS: &str = "consolePhotoVariants";

/// Reads both choices again: a console's names follow the version an administrator chose for its
/// photo, unless they keep its usual names for it.
pub fn refresh_console_names(app: &App) {
    let Ok(e) = app.engine() else { return };
    let chosen = app.config::<BTreeMap<String, String>>(CFG_CONSOLE_PHOTO_VARIANTS).ok().flatten().unwrap_or_default();
    let kept = app.config::<BTreeMap<String, bool>>(CFG_CONSOLE_NAMES_KEPT).ok().flatten().unwrap_or_default();
    let mut m = HashMap::new();
    for (id, vid) in chosen {
        if kept.get(&id).copied().unwrap_or(false) {
            continue;
        }
        if let Some(v) = wittyplay_meta::logos::console_photos::photo_variant_of(&id, &vid)
            && !v.name.is_empty()
        {
            m.insert(id, (v.name.to_string(), v.short.to_string()));
        }
    }
    *e.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = m;
}

/// A console with the names it's shown by.
pub fn shown_console(app: &App, mut c: Console) -> Console {
    if let Ok(e) = app.engine()
        && let Some((name, short)) = e.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&c.id)
    {
        c.name = name.clone();
        c.short = short.clone();
    }
    c
}

// ---- the view ----

/// A console with what this server has for it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ConsoleView {
    #[serde(flatten)]
    pub console: Console,
    /// The console's other short names, so a page that has a game's console by any of them finds it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    pub installed: Vec<Core>,
    /// Every core on offer draws with a graphics card.
    #[serde(rename = "needsGpu", skip_serializing_if = "is_false")]
    pub needs_gpu: bool,
    #[serde(rename = "gpuCores", skip_serializing_if = "Vec::is_empty")]
    pub gpu_cores: Vec<String>,
    /// For an administrator: approved custom cores assigned to it.
    #[serde(rename = "customCores", skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<Core>,
    /// For an administrator: which core it uses unless a game says otherwise.
    #[serde(rename = "defaultCore", skip_serializing_if = "String::is_empty")]
    pub default_core: String,
    pub ready: bool,
    /// When it isn't ready: why, as a word (unavailable, core, gpu or emulator) and in words for people.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// With reason gpu: why this server can't draw it.
    #[serde(rename = "gpuMissing", skip_serializing_if = "String::is_empty")]
    pub gpu_missing: String,
    /// The processor draws its games, and `notice` says what that means for how they run.
    #[serde(skip_serializing_if = "is_false")]
    pub software: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notice: String,
    /// With `software`: `no-card` or `card-fault`.
    #[serde(rename = "softwareWhy", skip_serializing_if = "String::is_empty")]
    pub software_why: String,
    /// The core Play starts its games on, unless a game has its own.
    #[serde(rename = "playsOn", skip_serializing_if = "String::is_empty")]
    pub plays_on: String,
    /// With no core: the BIOS file the core it wants is missing.
    #[serde(rename = "biosMissing", skip_serializing_if = "String::is_empty")]
    pub bios_missing: String,
    /// For each core on offer, the server platforms it runs on and how it draws on each, and here.
    #[serde(rename = "coreSupport", skip_serializing_if = "BTreeMap::is_empty")]
    pub core_support: BTreeMap<String, CoreSupport>,
    /// What each is good at beside the console's others.
    #[serde(rename = "coreAbout", skip_serializing_if = "BTreeMap::is_empty")]
    pub core_about: BTreeMap<String, CoreNote>,
    pub pad: PadLayout,
    /// With `?library=<id>`: how many games that library holds for this console.
    #[serde(skip_serializing_if = "is_zero")]
    pub count: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub era: &'static str,
    #[serde(skip_serializing_if = "is_zero")]
    pub launched: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub ended: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub media: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ConsoleCapabilities>,
    /// Its case and cartridge, for the games home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shelf: Option<ShelfLook>,
    /// BIOS files in place (Settings, Consoles & cores).
    #[serde(rename = "biosFound", skip_serializing_if = "Vec::is_empty")]
    pub bios_found: Vec<String>,
    /// In the system folder, and where each came from.
    #[serde(rename = "biosFiles", skip_serializing_if = "Vec::is_empty")]
    pub bios_files: Vec<serde_json::Value>,
    /// What's stopping it from starting, if that's a missing BIOS.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub blocked: String,
    /// How many games every library holds for it.
    #[serde(rename = "totalGames", skip_serializing_if = "is_zero")]
    pub total_games: i64,
    /// The games library its games open in: the one with the most of its games. Without `?library` only.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub library: String,
    /// The name to ask the logo service for, kind "console".
    #[serde(rename = "logoName")]
    pub logo_name: String,
    /// The standalone emulators set up to play it here.
    #[serde(rename = "standaloneEmulators", skip_serializing_if = "Vec::is_empty")]
    pub emulators: Vec<Offer>,
    /// The one Play starts when no core plays it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub standalone: String,
    /// How fast its games can be expected to run here, when a core plays them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<crate::weak::Speed>,
}

impl ConsoleView {
    /// Fills in a console view's era, years, media and capabilities.
    fn add_traits(&mut self) {
        let Some(t) = traits_for(&self.console) else { return };
        (self.era, self.launched, self.ended, self.media) = (t.era, t.launched, t.ended, t.media);
        let mut c = t.caps;
        c.media.bios = bios_need(&self.console).to_string();
        if self.pad.pointer {
            c.input.touch = true;
        }
        self.capabilities = Some(c);
        self.shelf = shelf_look_for(&self.console);
    }

    /// Every core a console could play on here draws on a graphics card: those installed for it,
    /// or with none installed, those on offer.
    fn draws_only_on_gpu(&self) -> bool {
        if self.installed.is_empty() {
            return self.needs_gpu;
        }
        self.installed.iter().all(crate::decide::core_draws_on_gpu)
    }

    /// One of the cores a console could play on here can have the processor draw: those installed
    /// for it, or with none installed, those on offer.
    fn can_draw_on_cpu(&self, os: &str) -> bool {
        if self.installed.is_empty() {
            return self.console.cores.iter().any(|c| cpu_drawing_on(&c.id, os).is_some());
        }
        self.installed.iter().any(|c| cpu_options(c, os).is_some())
    }

    /// Marks the view ready when an emulator plays it here and no core does.
    fn apply_standalone(&mut self, offers: &[Offer]) {
        self.emulators = offers.to_vec();
        if self.ready {
            return;
        }
        if let Some(e) = ready_emulator(offers) {
            (self.ready, self.reason, self.message, self.standalone) = (true, String::new(), String::new(), e.id.clone());
            return;
        }
        if self.console.cores.is_empty() {
            self.reason = "emulator".into();
            self.message = standalone_words(&self.console, offers);
        }
    }
}

/// The consoles this server plays, with what it has for each: everything about them an
/// administrator may see ([`hide_custom`] takes out what nobody else may).
pub async fn console_views(app: &App, host: &HostClient) -> Vec<ConsoleView> {
    let Ok(e) = app.engine() else { return Vec::new() };
    let all_cores = e.cores.list();
    let by_id_core: HashMap<&str, &Core> = all_cores.iter().map(|c| (c.id.as_str(), c)).collect();
    let testing = testing_games();
    let prefs = preferred_cores(app);
    let custom_on = crate::custom::custom_cores_on(app, host).await;
    let os = e.host_os.clone();
    let mut gpu_why: Option<String> = None; // asked once, and only if a console needs to know
    let offers = e.offers.console_offers(&e.system).await;
    let mut out = Vec::new();
    for listed in all().iter() {
        if listed.hidden && !testing {
            continue;
        }
        let mut c = listed.clone();
        let none_made = only_cores_for(&mut c, &os, |id| by_id_core.contains_key(id));
        let c = &c;
        let mut v = ConsoleView {
            console: shown_console(app, c.clone()),
            installed: Vec::new(),
            pad: pad_for(&c.id),
            logo_name: console_logo_name(c),
            ..Default::default()
        };
        let vs = console_photo_variants(&c.id);
        if vs.len() > 1 {
            for n in std::iter::once(c.short.as_str()).chain(vs.iter().map(|x| x.short)) {
                if !n.is_empty() && !v.also.iter().any(|a| a == n) {
                    v.also.push(n.to_string());
                }
            }
        }
        v.add_traits();
        for want in &c.cores {
            if let Some(got) = by_id_core.get(want.id.as_str()) {
                v.installed.push((*got).clone());
            }
            let gpu_core = traits(&want.id).gpu;
            let mut no_gpu = String::new();
            if gpu_core {
                v.gpu_cores.push(want.id.clone());
                if gpu_why.is_none() {
                    gpu_why = Some(app.gpu_missing(host).await);
                }
                no_gpu = gpu_why.clone().unwrap_or_default();
            } else if let Some(w) = &gpu_why {
                no_gpu = w.clone();
            }
            v.core_support.insert(want.id.clone(), core_support_for(&want.id, gpu_core, &no_gpu, &os));
            if let Some(n) = core_note_for(&want.id) {
                v.core_about.insert(want.id.clone(), n);
            }
        }
        v.needs_gpu = !c.cores.is_empty() && v.gpu_cores.len() == c.cores.len();
        for got in &all_cores {
            if got.source == SOURCE_CUSTOM && got.consoles.contains(&c.id) {
                v.custom.push(got.clone());
                if !v.installed.iter().any(|x| x.id == got.id) {
                    v.installed.push(got.clone());
                }
            }
        }
        v.default_core = prefs.get(&c.id).cloned().unwrap_or_default();
        // An administrator assigning a core has answered "not playable yet" for themselves.
        if !v.custom.is_empty() {
            v.console.unavailable.clear();
        }
        if is_custom_console(&c.id) && !custom_on && v.installed.is_empty() {
            v.console.unavailable = "Custom cores are turned off on this server.".into();
        }
        v.ready = v.console.unavailable.is_empty() && (!v.installed.is_empty() || c.id == TEST_CONSOLE);
        // Every core it could play on draws on a graphics card, and this server has none it can
        // use: the processor draws, where a core can have it, and otherwise its games can't play here.
        if c.id != TEST_CONSOLE && v.console.unavailable.is_empty() && v.draws_only_on_gpu() {
            if gpu_why.is_none() {
                gpu_why = Some(app.gpu_missing(host).await);
            }
            let why = gpu_why.clone().unwrap_or_default();
            if why.is_empty() {
                // A card, but the core it would start on draws wrongly on it on this system, and no
                // other installed core draws right on it (see pick_core).
                if v.ready
                    && let Some(first) = v.installed.first()
                    && !draws_wrong_here(first, &os).is_empty()
                    && cpu_options(first, &os).is_some()
                    && (!v.default_core.is_empty()
                        || keeps_on_cpu(&first.id)
                        || right_on_the_card(&v.installed, first, &os, crate::decide::core_draws_on_gpu).is_none())
                {
                    v.software = true;
                    v.notice = card_fault_notice(&os);
                }
            } else if v.can_draw_on_cpu(&os) {
                if v.ready {
                    // with nothing installed, a core it could be is still needed first
                    v.software = true;
                    v.notice = SOFTWARE_NOTICE.to_string();
                }
            } else {
                v.ready = false;
                v.reason = "gpu".into();
                v.message = gpu_message(&v.console.name, &why);
                v.gpu_missing = why;
            }
        }
        if v.notice == card_fault_notice(&os) {
            v.software_why = "card-fault".into();
        } else if v.notice == SOFTWARE_NOTICE {
            v.software_why = "no-card".into();
        }
        // The core Play starts a game on, where the game has no core of its own, and the BIOS file
        // that core is missing, if any: what "What this server plays" says.
        if v.ready && !v.installed.is_empty() && c.id != TEST_CONSOLE {
            let pick: Pick = pick_core(app, host, c, 0).await;
            if let Some(core) = &pick.core {
                v.plays_on = core.id.clone();
            } else if let Some(b) = &pick.blocked {
                v.bios_missing = missing_bios(&b.id, &e.system);
            }
        }
        let own = offers.get(&c.id).map(Vec::as_slice).unwrap_or(&[]);
        if v.ready || (c.cores.is_empty() && !none_made) || !own.is_empty() {
            v.apply_standalone(own);
        }
        if v.ready && v.standalone.is_empty() && c.id != TEST_CONSOLE {
            v.speed = Some(crate::weak::speed(app, c, &v.plays_on, v.software));
        }
        if !v.ready && v.reason.is_empty() {
            if !v.console.unavailable.is_empty() {
                v.reason = "unavailable".into();
                v.message = v.console.unavailable.clone();
            } else if none_made {
                v.reason = "unavailable".into();
                v.message = no_core_words(&c.name, &os);
            } else {
                v.reason = "core".into();
                v.message = format!("No core is installed for {}.", c.name);
            }
        }
        out.push(v);
    }
    out
}

/// The consoles this server plays: a hidden one (the test core's) only when testing.
pub fn console_known(id: &str) -> bool {
    match wittyplay_core::consoles::by_id(id) {
        Some(c) => !c.hidden || testing_games(),
        None => false,
    }
}

/// The test console is listed only when testing.
pub fn testing_games() -> bool {
    std::env::var("WMS_GAMING_TESTCORE").as_deref() == Ok("1")
}

/// Takes out what an administrator chose to add, for everyone else: which custom cores there are,
/// their versions and hashes. Whether a console is ready stays.
pub fn hide_custom(views: &mut [ConsoleView]) {
    for v in views {
        v.custom.clear();
        v.default_core.clear();
        v.installed.retain(|c| c.source != SOURCE_CUSTOM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platforms::CORE_BUILDS;

    /// Every row says enough for a client to lay out its games and build its game menu.
    /// Each core's screens read back as they were set, in every layout and both ways round.
    #[test]
    fn screens_change_places_and_back() {
        for o in [melonds_screens(), azahar_screens()] {
            for layout in TWO_SCREEN_LAYOUTS {
                for swapped in [false, true] {
                    let set: BTreeMap<_, _> = o.set(layout, swapped).unwrap().into_iter().collect();
                    assert_eq!(o.now(|k| set.get(k).map(|v| v.to_string())), Some((layout, swapped)), "{}", o.layout);
                }
            }
            assert!(o.set("nonsense", false).is_none());
            assert_eq!(o.now(|_| None), None);
        }
    }

    #[test]
    fn every_console_row_is_complete() {
        let eras = [ERA_FIRST, ERA_8BIT, ERA_16BIT, ERA_EARLY_3D, ERA_DISC, ERA_POCKET];
        let looks = [LOOK_CLEAN, LOOK_SCANLINES, LOOK_LCD];
        for id in ids_with_rows() {
            let row = console_traits_table(id).unwrap();
            assert!(eras.contains(&row.era), "{id}: era {:?}", row.era);
            assert!([MEDIA_CART, MEDIA_POCKET, MEDIA_DISC].contains(&row.media), "{id}: media {:?}", row.media);
            // No end year is a console still made: the Switch.
            assert!(
                row.launched >= 1970
                    && (row.ended == 0 || row.ended >= row.launched)
                    && (row.ended != 0 || id == "switch" || id == "switch2"),
                "{id}: years {} to {}",
                row.launched,
                row.ended
            );
            let c = &row.caps;
            assert!(
                c.input.ports >= 1 && c.screens.count >= 1 && !c.picture.aspect.is_empty() && looks.contains(&c.picture.look),
                "{id}: {c:?}"
            );
            assert!(c.input.multitap == 0 || c.input.multitap > c.input.ports, "{id}: a multitap with no more players than ports");
            if c.screens.count == 2 {
                assert!(
                    c.screens.touch != 0 && !c.screens.options.is_empty(),
                    "{id}: two screens with no touch screen or no way to lay them out"
                );
                for (core, o) in &c.screens.options {
                    for l in &c.screens.layouts {
                        assert!(o.values.contains_key(l) && !o.layout.is_empty(), "{id}/{core}: no value for layout {l}");
                    }
                }
            }
        }
    }

    fn ids_with_rows() -> Vec<&'static str> {
        const IDS: [&str; 28] = [
            "a2600", "a7800", "nes", "sms", "snes", "md", "pce", "gb", "gba", "gg", "lynx", "ws", "ngp", "vb", "n64", "ps1", "dc", "ps2",
            "psp", "nds", "3ds", "gc", "wii", "wiiu", "ps3", "xbox", "switch", "switch2",
        ];
        IDS.iter().copied().filter(|i| console_traits_table(i).is_some()).collect()
    }

    /// The consoles the owner chose: 8-bit, 16-bit and the handhelds whose states are small enough
    /// to keep 20 seconds of in the memory a server allows by default. Not the 3D and disc consoles.
    #[test]
    fn rewind_is_on_by_default_for_the_older_consoles() {
        for id in ["nes", "sms", "snes", "md", "pce", "gb", "gba", "gg", "a2600", "a7800"] {
            assert!(console_rewinds(id), "{id} should rewind by default");
        }
        for id in ["n64", "ps1", "ps2", "dc", "nds", "3ds", "psp", "made-up"] {
            assert!(!console_rewinds(id), "{id} shouldn't rewind by default");
        }
    }

    /// With the module here, every console it knows has a row.
    #[test]
    fn every_console_the_module_knows_has_a_row() {
        for c in all().iter() {
            if c.hidden || c.id == TEST_CONSOLE || traits_for(c).is_some() {
                continue;
            }
            panic!("no row for {} ({})", c.id, c.name);
        }
    }

    /// Every console with a row has a case and a cartridge (or disc) to draw, of a known kind and shape.
    #[test]
    fn every_console_has_a_case_and_a_cartridge() {
        for id in ids_with_rows() {
            let row = console_traits_table(id).unwrap();
            let l = shelf_look(id).unwrap_or_else(|| panic!("{id} has no case or cartridge"));
            assert!(
                ["box", "clamshell", "jewel", "keep"].contains(&l.case.kind) && ["cart", "card", "disc"].contains(&l.cart.kind),
                "{id}: {l:?}"
            );
            for sh in [l.case, l.cart] {
                assert!(sh.aspect >= 0.4 && sh.aspect <= 2.0 && sh.height > 0.0 && sh.height <= 1.0, "{id}: shape {sh:?}");
            }
            assert!(
                (row.media == MEDIA_DISC) == (l.cart.kind == "disc") || id == "psp",
                "{id}: a disc console's games are discs, and only theirs"
            );
        }
    }

    /// Every core the server knows where to download has a line saying what it's good at, and no
    /// line is for a core it doesn't know.
    #[test]
    fn every_core_has_a_note() {
        for id in CORE_BUILDS.keys() {
            let n = core_note_for(id).unwrap_or_else(|| panic!("{id} has no note"));
            assert!(!n.about.is_empty() && n.about.ends_with('.'), "{id}: {:?} should be a sentence", n.about);
            assert!(["", "accuracy", "speed", "balanced"].contains(&n.strength), "{id}: strength {:?}", n.strength);
        }
        for id in core_note_ids() {
            assert!(CORE_BUILDS.contains_key(id), "{id} has a note, and no line in corebuilds.txt");
        }
    }
}
