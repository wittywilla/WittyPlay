// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A drawing of each console, made here: a plain shape (a home console, a handheld, a disc machine and so on) on the
//! console's own colour. No logos, lettering or anyone else's artwork. A console's photo, where an administrator
//! turned photos on and one is kept, is shown instead.

use crate::api::AppState;
use crate::app::App;
use crate::web::Who;
use crate::play::game::ROUTE_BASE;
use std::sync::Arc;
use witty::Cx;
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get};
use wittyplay_core::consoles::by_id;

/// Raised when a drawing changes, so an app asks for it again.
const VERSION: &str = "1";

/// The shapes there are; the number varies the details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A flat home console that takes a cartridge from above.
    Flat(u8),
    /// A flat console with a stick on it.
    Stick(u8),
    /// A disc machine with a round lid.
    Disc(u8),
    /// A box standing upright.
    Tower(u8),
    /// A handheld held upright.
    Upright(u8),
    /// A handheld held sideways.
    Wide(u8),
    /// A wide handheld in its dock.
    Docked(u8),
    /// A handheld that folds, with two screens.
    Folding(u8),
    /// A viewer on a stand.
    Visor,
    /// A small console and its flat card.
    Card,
    /// A cartridge.
    Cartridge,
    /// A home computer.
    Computer,
    /// An arcade cabinet.
    Cabinet,
}

/// Each console's shape and colour. White stands out at 4.5 to 1 or better on every one.
const LOOKS: &[(&str, Shape, &str)] = &[
    ("nes", Shape::Flat(0), "#8C2F39"),
    ("snes", Shape::Flat(1), "#4B3F8F"),
    ("md", Shape::Flat(2), "#1F4E79"),
    ("sms", Shape::Flat(3), "#7A3E12"),
    ("n64", Shape::Flat(4), "#1F6650"),
    ("a2600", Shape::Stick(0), "#6B4A10"),
    ("a7800", Shape::Stick(1), "#5C3317"),
    ("pce", Shape::Card, "#9A3412"),
    ("gb", Shape::Upright(0), "#4A5A16"),
    ("ngp", Shape::Upright(1), "#6A2C70"),
    ("ws", Shape::Upright(2), "#155E75"),
    ("gba", Shape::Wide(0), "#5B2A86"),
    ("lynx", Shape::Wide(1), "#713F12"),
    ("gg", Shape::Wide(2), "#0F5C5C"),
    ("psp", Shape::Wide(3), "#334155"),
    ("nds", Shape::Folding(0), "#31539A"),
    ("3ds", Shape::Folding(1), "#8B1E5A"),
    ("vb", Shape::Visor, "#991B1B"),
    ("ps1", Shape::Disc(0), "#475569"),
    ("dc", Shape::Disc(1), "#9C4A1A"),
    ("gc", Shape::Disc(2), "#46348A"),
    ("ps2", Shape::Tower(0), "#1E3A8A"),
    ("wii", Shape::Tower(1), "#0E6E8C"),
    ("ps3", Shape::Tower(2), "#374151"),
    ("xbox", Shape::Tower(3), "#14532D"),
    ("wiiu", Shape::Docked(2), "#0B6478"),
    ("switch", Shape::Docked(0), "#A11D33"),
    ("switch2", Shape::Docked(1), "#7C2D5E"),
];

/// The colours of consoles someone added.
const ADDED: &[&str] = &["#3F4C6B", "#5D4037", "#2E5E4E", "#6D2E46", "#4A3C7A", "#245670"];

/// A console's shape and colour: its own, or for one someone added, one that stays the same for its id.
fn look(id: &str) -> (Shape, &'static str) {
    if let Some(&(_, shape, colour)) = LOOKS.iter().find(|l| l.0 == id) {
        return (shape, colour);
    }
    let n = id.bytes().fold(0usize, |n, b| n.wrapping_mul(31).wrapping_add(usize::from(b)));
    let shape = [Shape::Cartridge, Shape::Computer, Shape::Cabinet][n % 3];
    (shape, ADDED[(n / 3) % ADDED.len()])
}

/// The light parts.
const LIGHT: &str = "#F4F6FB";

/// The shapes being put together.
struct Pen {
    out: String,
    ground: &'static str,
}

impl Pen {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, fill: &str) {
        self.out += &format!("<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{r}\" fill=\"{fill}\"/>");
    }
    /// A part of the body.
    fn body(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        self.rect(x, y, w, h, r, LIGHT);
    }
    /// A part cut into the body, in the ground's colour.
    fn cut(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        self.rect(x, y, w, h, r, self.ground);
    }
    fn dot(&mut self, x: i32, y: i32, r: i32, fill: &str) {
        self.out += &format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"{r}\" fill=\"{fill}\"/>");
    }
    fn hole(&mut self, x: i32, y: i32, r: i32) {
        self.dot(x, y, r, self.ground);
    }
    /// A direction pad centred on a point.
    fn pad(&mut self, x: i32, y: i32) {
        self.cut(x - 4, y - 11, 8, 22, 2);
        self.cut(x - 11, y - 4, 22, 8, 2);
    }
    /// Two round buttons, one a little higher than the other.
    fn buttons(&mut self, x: i32, y: i32) {
        self.hole(x - 8, y + 5, 6);
        self.hole(x + 8, y - 5, 6);
    }
    /// A screen: a dark frame with a lighter pane.
    fn screen(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.cut(x, y, w, h, 6);
        self.out += &format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"3\" fill=\"{LIGHT}\" fill-opacity=\"0.28\"/>",
            x + 5,
            y + 5,
            w - 10,
            h - 10
        );
    }
}

fn draw(pen: &mut Pen, shape: Shape) {
    match shape {
        Shape::Flat(v) => {
            let v = i32::from(v);
            // the cartridge standing in it, then the box
            pen.body(122 + v * 2, 36 + v * 3, 76 - v * 4, 50, 8);
            pen.cut(132 + v * 2, 46 + v * 3, 56 - v * 4, 22, 4);
            pen.body(58, 82, 204, 62, 8 + v * 4);
            pen.cut(108, 82, 104, 9, 2);
            let ports = if v == 4 { 4 } else { 2 };
            for n in 0..ports {
                pen.cut(132 - ports * 14 + 28 + n * 30, 122, 18, 9, 4);
            }
            match v {
                0 => {
                    pen.cut(74, 102, 30, 8, 2);
                    pen.cut(74, 116, 30, 8, 2);
                }
                1 => {
                    pen.hole(84, 112, 10);
                    pen.hole(236, 112, 10);
                }
                2 => {
                    for n in 0..4 {
                        pen.cut(216 + n * 9, 96, 4, 30, 2);
                    }
                }
                3 => pen.cut(72, 106, 36, 12, 6),
                _ => pen.hole(160, 104, 6),
            }
        }
        Shape::Stick(v) => {
            pen.body(58, 96, 204, 48, 6);
            for n in 0..(4 + i32::from(v) * 2) {
                pen.cut(72 + n * 14, 108, 6, 24, 3);
            }
            pen.body(216, 46, 10, 52, 5);
            pen.dot(221, 46, if v == 0 { 14 } else { 10 }, LIGHT);
            pen.cut(184, 108, 62, 24, 4);
            pen.dot(199, 120, 6, LIGHT);
            if v == 1 {
                pen.dot(229, 120, 6, LIGHT);
            }
        }
        Shape::Disc(v) => {
            if v == 2 {
                pen.body(122, 26, 76, 30, 14);
                pen.cut(134, 36, 52, 20, 8);
            }
            pen.body(82, 42, 156, 106, if v == 0 { 10 } else { 24 });
            pen.hole(160, 90, 42);
            pen.dot(160, 90, 36, LIGHT);
            pen.hole(160, 90, 9);
            match v {
                0 => {
                    pen.hole(100, 132, 8);
                    pen.hole(220, 132, 8);
                }
                1 => {
                    pen.cut(94, 134, 24, 6, 3);
                    pen.cut(202, 134, 24, 6, 3);
                }
                _ => {
                    pen.hole(100, 62, 5);
                    pen.hole(220, 62, 5);
                }
            }
        }
        Shape::Tower(v) => {
            let (x, w) = match v {
                0 => (126, 68),
                1 => (138, 44),
                2 => (122, 76),
                _ => (130, 60),
            };
            pen.body(x, 26, w, 122, if v == 2 { 26 } else { 8 });
            pen.body(x - 16, 146, w + 32, 10, 5);
            pen.cut(x + w / 2 - 3, 44, 6, 48, 3);
            match v {
                0 => {
                    for n in 0..4 {
                        pen.cut(x + 10, 108 + n * 8, w - 20, 3, 1);
                    }
                }
                1 => pen.hole(x + w / 2, 122, 8),
                2 => pen.cut(x + 14, 122, w - 28, 6, 3),
                _ => {
                    pen.hole(x + w / 2, 122, 14);
                    pen.dot(x + w / 2, 122, 7, LIGHT);
                }
            }
        }
        Shape::Upright(v) => {
            pen.body(116, 20, 88, 140, if v == 1 { 26 } else { 10 });
            pen.screen(126, 32, 68, if v == 2 { 66 } else { 56 });
            if v == 1 {
                pen.hole(138, 122, 12);
                pen.dot(138, 122, 5, LIGHT);
            } else {
                pen.pad(138, 122);
            }
            pen.buttons(180, 120);
            pen.cut(146, 146, 12, 5, 2);
            pen.cut(162, 146, 12, 5, 2);
        }
        Shape::Wide(v) => {
            let r = match v {
                0 => 36,
                1 => 12,
                2 => 22,
                _ => 30,
            };
            if v == 0 {
                pen.body(66, 44, 46, 20, 8);
                pen.body(208, 44, 46, 20, 8);
            }
            pen.body(50, 50, 220, 86, r);
            pen.screen(112, 58, 96, 70);
            pen.pad(82, 90);
            pen.buttons(238, 90);
            if v == 1 {
                pen.hole(238, 116, 5);
                pen.hole(82, 116, 5);
            }
            if v == 3 {
                pen.cut(76, 112, 12, 12, 6);
                pen.cut(228, 118, 20, 5, 2);
            }
        }
        Shape::Docked(v) => {
            let v = i32::from(v);
            pen.body(62 - v * 4, 34 - v * 2, 196 + v * 8, 104 + v * 2, 10 + v * 3);
            pen.screen(96 - v * 4, 44 - v * 2, 128 + v * 8, 80 + v * 2);
            if v == 2 {
                pen.pad(79 - v * 4, 76);
                pen.buttons(241 + v * 4, 80);
            } else {
                pen.hole(79 - v * 4, 64, 8);
                pen.buttons(79 - v * 4, 104);
                pen.buttons(241 + v * 4, 64);
                pen.hole(241 + v * 4, 104, 8);
                pen.body(108, 144, 104, 16, 6);
            }
        }
        Shape::Folding(v) => {
            let wide = i32::from(v) * 10;
            pen.body(106 - wide / 2, 18, 108 + wide, 66, 10);
            pen.screen(128 - wide / 2, 26, 64 + wide, 50);
            pen.body(98 - wide / 2, 88, 124 + wide, 76, 10);
            pen.screen(136, 98, 48, 40);
            pen.pad(118 - wide / 2, 118);
            pen.buttons(202 + wide / 2, 118);
            if v == 1 {
                pen.hole(118 - wide / 2, 148, 7);
            }
        }
        Shape::Visor => {
            pen.body(84, 40, 152, 66, 26);
            pen.cut(102, 56, 50, 34, 14);
            pen.cut(168, 56, 50, 34, 14);
            pen.body(154, 104, 12, 40, 3);
            pen.body(116, 142, 88, 12, 6);
        }
        Shape::Card => {
            pen.body(62, 70, 128, 72, 12);
            pen.cut(78, 82, 72, 8, 3);
            pen.hole(88, 120, 8);
            pen.cut(108, 116, 56, 8, 4);
            pen.body(202, 52, 56, 84, 8);
            pen.cut(212, 62, 36, 48, 4);
            for n in 0..5 {
                pen.cut(210 + n * 9, 120, 4, 16, 1);
            }
        }
        Shape::Cartridge => {
            pen.body(102, 30, 116, 112, 10);
            pen.body(116, 140, 88, 18, 3);
            pen.cut(118, 48, 84, 58, 6);
            for n in 0..7 {
                pen.cut(122 + n * 11, 146, 5, 12, 1);
            }
        }
        Shape::Computer => {
            pen.body(96, 24, 128, 80, 8);
            pen.screen(106, 34, 108, 60);
            pen.body(146, 104, 28, 14, 2);
            pen.body(72, 120, 176, 40, 8);
            for row in 0..2 {
                for n in 0..12 {
                    pen.cut(82 + n * 13, 128 + row * 11, 9, 7, 2);
                }
            }
        }
        Shape::Cabinet => {
            pen.body(112, 20, 96, 140, 8);
            pen.cut(122, 30, 76, 14, 3);
            pen.screen(122, 50, 76, 52);
            pen.body(102, 108, 116, 22, 5);
            pen.hole(130, 119, 6);
            pen.buttons(186, 119);
            pen.cut(148, 138, 24, 14, 3);
        }
    }
}

/// A console's drawing, 16 to 9, which only decorates: the console's name is always written beside it.
pub fn svg(id: &str) -> String {
    let (shape, ground) = look(id);
    let mut pen = Pen { out: String::new(), ground };
    draw(&mut pen, shape);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 320 180\" width=\"640\" height=\"360\" aria-hidden=\"true\">\
         <rect width=\"320\" height=\"180\" fill=\"{ground}\"/><ellipse cx=\"160\" cy=\"162\" rx=\"96\" ry=\"6\" fill=\"#000\" fill-opacity=\"0.25\"/>{}</svg>",
        pen.out
    )
}

/// The address of a console's picture: the photo kept of it, else its drawing.
pub fn picture(app: &App, id: &str) -> String {
    crate::api::library::photos::kept_photo(app, id).unwrap_or_else(|| format!("{ROUTE_BASE}/console-art/{id}?v={VERSION}"))
}

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/console-art/{id}", get(art))
}

/// GET /console-art/{id}
async fn art(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    // Drawn for those who may see games, like every other route of a player.
    if let Err(e) = Who::of(&app, &cx) {
        return e.into_response();
    }
    if by_id(&id).is_none() {
        return (StatusCode::NOT_FOUND, "no such console").into_response();
    }
    let headers = [
        ("content-type", "image/svg+xml"),
        ("cache-control", "private, max-age=86400"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("x-content-type-options", "nosniff"),
    ];
    (headers, svg(&id)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How bright a `#RRGGBB` colour is, as contrast is worked out from.
    fn luminance(colour: &str) -> f64 {
        let part = |at: usize| {
            let v = f64::from(u8::from_str_radix(&colour[at..at + 2], 16).unwrap()) / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    /// Every console shown has a drawing of its own, on a colour white can be read on.
    #[test]
    fn every_console_has_its_own_drawing() {
        let mut seen = std::collections::BTreeSet::new();
        for k in wittyplay_core::consoles::CONSOLES.iter().filter(|k| !k.hidden) {
            assert!(LOOKS.iter().any(|l| l.0 == k.id), "{} has no look", k.id);
            assert!(seen.insert(svg(&k.id)), "{} looks like another", k.id);
        }
        for colour in LOOKS.iter().map(|l| l.2).chain(ADDED.iter().copied()) {
            let ratio = 1.05 / (luminance(colour) + 0.05);
            assert!(ratio >= 4.5, "{colour}: {ratio}");
        }
        assert_eq!(svg("custom-made-up"), svg("custom-made-up"));
    }
}
