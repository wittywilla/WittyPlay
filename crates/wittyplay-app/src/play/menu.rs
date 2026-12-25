// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The menu over a game: what is done with this game, how it looks and sounds, and the ways out.

use super::{After, Play, Stage, Wish, wire::SLOTS, wire::Save};
use crate::{
    parts::{self, Draw, Kind, Press, Row},
    work::Work,
};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use witty_scene::{Fill, Paint, Rect, Rgba, Scene};
use witty_shell::Viewport;

/// The page of the menu that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Menu {
    Main,
    Save,
    Load,
    Discs,
    Sure(Sure),
}

/// What is asked about before it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    Restart,
    Quit,
    Replace(i64),
}

/// The shapes a picture can have, and what they are called.
const SHAPES: [(&str, &str); 5] =
    [("original", "as the game says"), ("4:3", "4:3"), ("16:9", "16:9"), ("square", "square pixels"), ("stretch", "fills the screen")];

/// How long ago something was, in words.
fn ago(at: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (n, one) = match (now - at).max(0) {
        0..60 => return "Just now".into(),
        s @ 60..3600 => (s / 60, "minute"),
        s @ 3600..86400 => (s / 3600, "hour"),
        s => (s / 86400, "day"),
    };
    format!("{n} {one}{} ago", if n == 1 { "" } else { "s" })
}

impl Play {
    pub(super) fn turn_to(&mut self, page: Menu) {
        (self.menu, self.claims) = (Some(page), true);
    }

    pub(super) fn open_menu(&mut self, work: &Work) {
        if self.stage != Stage::Playing || self.menu.is_some() {
            return;
        }
        self.let_go();
        self.turn_to(Menu::Main);
        if !self.paused {
            self.act(json!({"type": "pause", "on": true}), After::Nothing, work);
        }
        self.sound.clear();
        self.look_for_saves(work);
        self.waker.wake();
    }

    pub(super) fn close_menu(&mut self, work: &Work) {
        (self.menu, self.settling, self.pointed) = (None, true, None);
        if !self.paused {
            self.act(json!({"type": "pause", "on": false}), After::Nothing, work);
        }
    }

    fn free_slot(&self) -> Option<i64> {
        SLOTS.into_iter().find(|slot| self.saves.iter().all(|s| s.slot != *slot))
    }

    fn row(&self, part: String, s: &Save) -> Row {
        let picture = if s.has_thumb {
            format!("/api/v2/modules/wittyplay/games/{}/saves/{}/thumb?at={}", self.want.item, s.slot, s.updated_at)
        } else {
            String::new()
        };
        Row { part, title: s.title(), under: ago(s.updated_at), picture, icon: "game" }
    }

    /// The main page: what to do with the game, and how it is seen and heard.
    fn groups(&self) -> [(&'static str, Vec<Press>); 2] {
        let mut game = vec![Press::new("go", "Go on").kind(Kind::Main), Press::new("save", "Save"), Press::new("load", "Load")];
        if self.fastest() > 1.0 {
            game.push(Press::new("fast", "Fast-forward").on(self.speed > 1.0));
        }
        if self.session.discs > 1 {
            game.push(Press::new("discs", "Change disc"));
        }
        if self.session.screens.is_some() {
            game.push(Press::new("swap", "Swap screens"));
        }
        game.push(Press::new("picture", "Keep a picture"));
        game.push(Press::new("restart", "Start over"));
        let shape = self.values.words("display.aspect");
        let named = SHAPES.iter().find(|(id, _)| *id == shape).map_or(if shape == "custom" { "your own" } else { SHAPES[0].1 }, |(_, n)| n);
        let loud = (self.values.number("audio.volume", 1.0) * 100.0).round();
        let look = vec![
            Press::new("full", "Full screen"),
            Press::new("touch", "On-screen buttons").on(self.touch_shown()),
            Press::new("shape", "Shape of the picture").note(named),
            Press::new("whole", "Whole-number scale").on(self.values.on("display.integer", false)),
            Press::new("quieter", "Quieter"),
            Press::new("louder", "Louder"),
            Press::new("sound", format!("Sound, at {loud}%")).on(!self.values.on("audio.mute", false)),
        ];
        [("This game", game), ("Picture and sound", look)]
    }

    /// Draws the menu that is open.
    pub(super) fn menu_scene(&self, d: &mut Draw<'_>, v: &Viewport, before: Option<&Scene>) {
        let (s, area) = (d.size, self.area);
        // The world's ground over the game, which still shows through.
        let Rgba([r, g, b, _]) = d.theme.background;
        let veil = Paint::Box { fill: Fill::Solid(Rgba([r, g, b, 205])), radius: 0.0, border: None };
        d.push("veil", Rect::new(0.0, 0.0, v.size.0, v.size.1), veil);
        crate::start::lights(d.scene, v.size, self.lights);
        let page = self.menu.clone().unwrap_or(Menu::Main);
        let edge = s * 1.25;
        let most = if page == Menu::Main { 48.0 } else { 34.0 };
        let w = (area.w - s * 1.5).min(s * most);
        let two = page == Menu::Main && (w - edge * 2.0 - s * 1.5) / 2.0 >= s * 17.0;
        let panel = d.scene.nodes.len();
        d.surface("panel", Rect::new(0.0, 0.0, w, 0.0), s);
        let x = area.x + (area.w - w) / 2.0;
        let inner = w - edge * 2.0;
        d.scrolls("panel/list", Rect::new(x, 0.0, w, 0.0), before);
        // What scrolls is placed from the corner of the panel.
        let at = (edge, edge, inner);
        let mut first = "go".to_owned();
        let end = match &page {
            Menu::Main => {
                let y = d.heading(&self.session.title, "", at);
                let [(left, one), (right, other)] = self.groups();
                let gutter = s * 1.5;
                let column = if two { (inner - gutter) / 2.0 } else { inner };
                let y1 = d.section(left, (at.0, y, column));
                let y1 = d.buttons(&one, true, (at.0, y1, column));
                let (x2, y2) = if two { (at.0 + column + gutter, y) } else { (at.0, y1 + s * 0.5) };
                let y2 = d.section(right, (x2, y2, column));
                let y2 = d.buttons(&other, true, (x2, y2, column));
                let out = [Press::new("quit", "Save and quit"), Press::new("throw", "Quit without saving").kind(Kind::Danger)];
                d.buttons(&out, true, (at.0, y1.max(y2) + s * 0.5, inner))
            }
            Menu::Save => {
                let lead = if self.saves.iter().any(|s| SLOTS.contains(&s.slot)) {
                    "Make a new one, or pick a save to put a new one in its place."
                } else {
                    "A save keeps this very moment, so you can come back to it."
                };
                let mut y = d.heading("Save", lead, at);
                if let Some(slot) = self.free_slot() {
                    first = format!("into/{slot}");
                    y = d.buttons(&[Press::new(&*first, "New save").kind(Kind::Main)], false, (at.0, y, inner));
                }
                for save in self.saves.iter().filter(|s| SLOTS.contains(&s.slot)) {
                    y = d.row(&self.row(format!("into/{}", save.slot), save), (at.0, y, inner));
                }
                d.buttons(&[Press::new("menu/main", "Back").kind(Kind::Quiet)], false, (at.0, y, inner))
            }
            Menu::Load => {
                let lead =
                    if self.saves.is_empty() { "There is no save of this game yet." } else { "The game goes on from the save you pick." };
                let mut y = d.heading("Load", lead, at);
                first = self.saves.first().map_or("menu/main".into(), |s| format!("from/{}", s.slot));
                for save in &self.saves {
                    y = d.row(&self.row(format!("from/{}", save.slot), save), (at.0, y, inner));
                }
                let mut foot = vec![Press::new("menu/main", "Back").kind(Kind::Quiet)];
                if self.saves.iter().any(|s| s.slot == 100) {
                    foot.insert(0, Press::new("undo", "Take the last load back").kind(Kind::Quiet));
                }
                d.buttons(&foot, true, (at.0, y, inner))
            }
            Menu::Discs => {
                let y = d.heading("Change disc", "The game may ask for one of these.", at);
                let discs =
                    (0..self.session.discs.min(32)).map(|n| Press::new(format!("disc/{n}"), format!("Disc {}", n + 1)).on(n == self.disc));
                let mut all: Vec<Press> = discs.collect();
                first = format!("disc/{}", self.disc);
                all.push(Press::new("menu/main", "Back").kind(Kind::Quiet));
                d.buttons(&all, true, (at.0, y, inner))
            }
            Menu::Sure(what) => {
                let (title, words, does) = match what {
                    Sure::Restart => (
                        "Start over?",
                        "The game begins again. Where you are now is kept as a save, in case you want it back.",
                        "Start over",
                    ),
                    Sure::Quit => (
                        "Quit without saving?",
                        "What you did since the last save is lost. What the game itself saved stays.",
                        "Quit without saving",
                    ),
                    Sure::Replace(_) => ("Put a new save here?", "The save that is there now goes away.", "Replace it"),
                };
                let y = d.heading(title, words, at);
                first = "menu/main".into();
                let all = [Press::new("menu/main", "Keep things as they are"), Press::new("sure", does).kind(Kind::Danger)];
                d.buttons(&all, false, (at.0, y, inner))
            }
        } + edge
            - s * 0.5;
        // As high as what is in it, and no higher than the window.
        let h = end.min(area.h - s * 1.5);
        let y = area.y + (area.h - h) / 2.0;
        d.scene.nodes[panel].rect = Rect::new(x, y, w, h);
        if let Some(list) = d.scene.scrollers.last_mut() {
            list.viewport = Rect::new(x, y, w, h);
        }
        d.ends(end);
        d.scene.default_focus = Some(parts::id(&first));
    }

    /// One of the player's own parts was pressed.
    pub fn press(&mut self, part: &str, work: &Work) -> Wish {
        let number = |s: &str| s.rsplit('/').next().and_then(|n| n.parse::<i64>().ok()).unwrap_or_default();
        match part {
            "leave" => return self.leave(true, work),
            "helps" => {
                let go = if let Stage::Stopped { to, .. } = &self.stage { to.clone() } else { String::new() };
                return Wish { close: true, go, ..Wish::default() };
            }
            "again" | "safe" => {
                self.want.safe |= part == "safe";
                (self.want.slot, self.want.resume, self.tries) = (None, true, 0);
                (self.frame, self.line, self.menu, self.speed, self.paused) = (None, None, None, 1.0, false);
                self.session = Default::default();
                self.stage = Stage::Coming("Getting the game ready…", None);
                self.claims = true;
                self.begin(work);
            }
            "go" => self.close_menu(work),
            "save" => self.turn_to(Menu::Save),
            "load" => self.turn_to(Menu::Load),
            "discs" => self.turn_to(Menu::Discs),
            "restart" => self.turn_to(Menu::Sure(Sure::Restart)),
            "throw" => self.turn_to(Menu::Sure(Sure::Quit)),
            "quit" => return self.leave(true, work),
            "menu/main" => self.turn_to(Menu::Main),
            "sure" => match self.menu {
                Some(Menu::Sure(Sure::Restart)) => {
                    self.act(json!({"type": "reset"}), After::Nothing, work);
                    self.close_menu(work);
                }
                Some(Menu::Sure(Sure::Quit)) => return self.leave(false, work),
                Some(Menu::Sure(Sure::Replace(slot))) => self.save_in(slot, work),
                _ => {}
            },
            "undo" => {
                self.act(json!({"type": "undo"}), After::Say("The load is taken back."), work);
                self.close_menu(work);
            }
            "fast" => {
                let to = if self.speed > 1.0 { 1.0 } else { self.fastest() };
                self.run_at(to, work);
                self.close_menu(work);
            }
            "swap" => {
                self.act(json!({"type": "swap"}), After::Screens, work);
                self.close_menu(work);
            }
            "picture" => {
                self.keep_picture(work);
                self.close_menu(work);
            }
            "full" => return Wish { fullscreen: true, ..Wish::default() },
            "touch" => self.touch = Some(!self.touch_shown()),
            "shape" => {
                let now = SHAPES.iter().position(|(id, _)| *id == self.values.words("display.aspect")).unwrap_or(0);
                self.set("display.aspect", SHAPES[(now + 1) % SHAPES.len()].0.into(), work);
            }
            "whole" => {
                let on = !self.values.on("display.integer", false);
                self.set("display.integer", on.into(), work);
            }
            "quieter" | "louder" => {
                let by = if part == "louder" { 0.1 } else { -0.1 };
                let to = ((self.values.number("audio.volume", 1.0) + by) * 20.0).round().clamp(0.0, 20.0) / 20.0;
                self.set("audio.volume", Value::from(to), work);
                self.loudness();
            }
            "sound" => return self.mute(work),
            _ if part.starts_with("into/") => {
                let slot = number(part);
                let there = self.saves.iter().any(|s| s.slot == slot);
                if there && self.values.on("states.confirm", true) {
                    self.turn_to(Menu::Sure(Sure::Replace(slot)));
                } else {
                    self.save_in(slot, work);
                }
            }
            _ if part.starts_with("from/") => {
                self.act(json!({"type": "load", "slot": number(part)}), After::Say("Loaded."), work);
                self.close_menu(work);
            }
            _ if part.starts_with("disc/") => {
                self.disc = number(part) as i32;
                self.act(json!({"type": "disc", "slot": self.disc}), After::Say("The disc is changed."), work);
                self.close_menu(work);
            }
            _ => {}
        }
        Wish::default()
    }

    fn save_in(&mut self, slot: i64, work: &Work) {
        self.act(json!({"type": "save", "slot": slot}), After::Saved, work);
        self.close_menu(work);
    }
}
