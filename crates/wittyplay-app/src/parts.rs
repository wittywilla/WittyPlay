// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The parts of the screens the app draws itself: the start page, a game's menu and what is said. Every colour is the
//! theme's, and everything that can be pressed has a name, a role and a place in the order of focus.

use witty_scene::{
    Access, Action, Axis, EVERYTHING, Fill, Focus, NodeId, Paint, Rect, Rgba, Role, Scene, Scroller, TextMeasure, TextStyle, Theme, When,
};
use witty_shell::Viewport;

/// The node the app's own parts are of.
pub const OWN: &str = "wittyplay";

/// The arrow at the end of a row that leads on.
const CHEVRON: &str = "outline:M9 5L7.6 6.4L13.200 12L7.6 17.600L9 19l7-7z";

/// The ID of a part.
pub fn id(part: &str) -> NodeId {
    NodeId::of(&key(part))
}

fn key(part: &str) -> String {
    format!("{OWN}/{part}")
}

/// How large words are: larger across a room, and with a screen that is taller than most.
pub fn letters(v: &Viewport) -> f32 {
    let (base, tall) = if v.tv { (26.0, 1080.0) } else { (16.0, 1350.0) };
    base * v.comfort.text_scale * (v.size.1 / tall).max(1.0)
}

/// The accent as words: some of the way to the text's colour, so it reads on a dark ground and on a light one.
pub fn accent_words(t: &Theme) -> Rgba {
    Rgba(std::array::from_fn(|i| ((u16::from(t.accent.0[i]) * 2 + u16::from(t.text.0[i])) / 3) as u8))
}

/// How strongly a button is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The one to press.
    Main,
    #[default]
    Plain,
    /// It does away with something.
    Danger,
    /// Words alone.
    Quiet,
}

/// A button.
#[derive(Clone, Debug, Default)]
pub struct Press {
    /// Which part it is: what [`Action::Control`] says when it is pressed.
    pub part: String,
    /// Its words.
    pub title: String,
    /// A line under them.
    pub note: String,
    pub kind: Kind,
    /// It is a switch, and on or off.
    pub on: Option<bool>,
}

impl Press {
    /// A plain button.
    pub fn new(part: impl Into<String>, title: impl Into<String>) -> Self {
        Self { part: part.into(), title: title.into(), ..Self::default() }
    }

    /// With a line under its words.
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    /// Drawn as this kind.
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// A switch.
    pub fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }
}

/// Something in a list: a picture or a mark, a name and a line.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub part: String,
    pub title: String,
    pub under: String,
    /// The address of its picture.
    pub picture: String,
    /// An icon of the catalogue, where there is no picture.
    pub icon: &'static str,
}

/// Draws into a scene, in reading order.
pub struct Draw<'a> {
    pub scene: &'a mut Scene,
    pub text: &'a mut dyn TextMeasure,
    pub theme: &'a Theme,
    /// How large words are.
    pub size: f32,
    /// It is looked at from across a room.
    pub far: bool,
    scroller: Option<usize>,
    order: u32,
}

impl<'a> Draw<'a> {
    pub fn new(scene: &'a mut Scene, text: &'a mut dyn TextMeasure, theme: &'a Theme, size: f32, far: bool) -> Self {
        Self { scene, text, theme, size, far, scroller: None, order: 0 }
    }

    pub fn push(&mut self, part: &str, rect: Rect, paint: Paint) -> &mut witty_scene::Node {
        self.scene.push(&key(part), rect, self.scroller, paint)
    }

    fn tall(&mut self, words: &str, style: &TextStyle, width: f32) -> f32 {
        if words.is_empty() { 0.0 } else { self.text.measure(words, style, width).height }
    }

    /// A surface that takes presses, so that nothing under it gets them.
    pub fn surface(&mut self, part: &str, rect: Rect, corner: f32) {
        let paint = Paint::Box { fill: Fill::Solid(self.theme.card), radius: corner, border: Some((1.0, self.theme.border)) };
        self.push(part, rect, paint).action = Some(Action::Control { node: OWN.into(), part: "nothing".into() });
    }

    /// Words. Gives where they end.
    pub fn words(&mut self, part: &str, words: &str, style: TextStyle, role: Role, (x, y, w): (f32, f32, f32)) -> f32 {
        let h = self.tall(words, &style, w);
        self.push(part, Rect::new(x, y, w, h), Paint::Text { text: words.into(), style }).access = Some(Access::new(role, words));
        y + h
    }

    /// A screen's heading and the line under it, in the middle. Gives where they end.
    pub fn heading(&mut self, title: &str, lead: &str, (x, y, w): (f32, f32, f32)) -> f32 {
        let s = self.size;
        let y = self.words("title", title, TextStyle::new(s * 1.6, self.theme.text).bold().centered().lines(3), Role::Heading, (x, y, w));
        if lead.is_empty() {
            return y + s;
        }
        let style = TextStyle::new(s, self.theme.text_secondary).centered().lines(5);
        self.words("lead", lead, style, Role::Text, (x, y + s * 0.25, w)) + s
    }

    /// The heading of a column. Gives where it ends.
    pub fn section(&mut self, words: &str, at: (f32, f32, f32)) -> f32 {
        let style = TextStyle::new(self.size, self.theme.text).bold().centered().lines(2);
        self.words(&format!("section/{words}"), words, style, Role::Heading, at) + self.size * 0.5
    }

    /// A line of help. Gives where it ends.
    pub fn help(&mut self, part: &str, words: &str, at: (f32, f32, f32)) -> f32 {
        let style = TextStyle::new(self.size * 0.85, self.theme.text_secondary).centered().lines(8);
        self.words(part, words, style, Role::Text, at) + self.size * 0.5
    }

    fn pressable(&mut self, part: &str, rect: Rect, paint: Paint, access: Access, corner: f32) {
        self.order += 1;
        let focus = Focus { order: self.order, group: None };
        let node = self.push(part, rect, paint);
        (node.focus, node.action, node.access) = (Some(focus), Some(Action::Control { node: OWN.into(), part: part.into() }), Some(access));
        // A little of the text's own colour over it, under the pointer and while it is pressed.
        let Rgba([r, g, b, _]) = self.theme.text;
        for (name, strength, when) in [("over", 18, When::Hovered(id(part))), ("down", 36, When::Pressed(id(part)))] {
            let paint = Paint::Box { fill: Fill::Solid(Rgba([r, g, b, strength])), radius: corner, border: None };
            self.push(&format!("{part}/{name}"), rect, paint).when = when;
        }
    }

    fn styles(&self, press: &Press) -> (TextStyle, TextStyle) {
        let t = self.theme;
        let (ink, under) = match press.kind {
            Kind::Main => (t.on_accent, t.on_accent),
            Kind::Danger => (t.danger, t.text_secondary),
            Kind::Quiet => (accent_words(t), t.text_secondary),
            Kind::Plain => (t.text, t.text_secondary),
        };
        (TextStyle::new(self.size * 0.95, ink).bold().centered().lines(2), TextStyle::new(self.size * 0.8, under).centered().lines(3))
    }

    /// How high a button has to be at this width.
    pub fn button_height(&mut self, press: &Press, w: f32) -> f32 {
        let (one, two) = self.styles(press);
        let room = w - self.size * 1.2 - self.switch_room(press);
        (self.tall(&press.title, &one, room) + self.tall(&press.note, &two, room) + self.size * 0.9).max(self.size * 2.75)
    }

    /// What a switch's knob takes of the button's width.
    fn switch_room(&self, press: &Press) -> f32 {
        if press.on.is_some() { self.size * 2.6 } else { 0.0 }
    }

    /// The knob at the end of a switch, so on and off are seen and not only read.
    fn knob(&mut self, part: &str, on: bool, rect: Rect) {
        let t = self.theme;
        let (w, h) = (self.size * 2.0, self.size * 1.1);
        let track = Rect::new(rect.right() - self.size * 0.6 - w, rect.y + (rect.h - h) / 2.0, w, h);
        let fill = if on { t.accent } else { t.border };
        self.push(&format!("{part}/track"), track, Paint::Box { fill: Fill::Solid(fill), radius: h / 2.0, border: None });
        let d = h - self.size * 0.3;
        let x = if on { track.right() - d - self.size * 0.15 } else { track.x + self.size * 0.15 };
        let ink = if on { t.on_accent } else { t.text };
        let paint = Paint::Box { fill: Fill::Solid(ink), radius: d / 2.0, border: None };
        self.push(&format!("{part}/thumb"), Rect::new(x, track.y + self.size * 0.15, d, d), paint);
    }

    /// A button.
    pub fn button(&mut self, press: &Press, rect: Rect) {
        let t = self.theme;
        let (fill, line) = match press.kind {
            Kind::Main => (t.accent, None),
            Kind::Quiet => (Rgba([0; 4]), None),
            _ => (t.card, Some((1.0, t.border))),
        };
        let corner = t.button_radius(rect.h.min(self.size * 2.75), self.far);
        let mut access = Access::new(if press.on.is_some() { Role::Switch } else { Role::Button }, &*press.title);
        if !press.note.is_empty() {
            access = access.value(&*press.note);
        }
        if let Some(on) = press.on {
            access = access.checked(on);
        }
        self.pressable(&press.part, rect, Paint::Box { fill: Fill::Solid(fill), radius: corner, border: line }, access, corner);
        let (one, two) = self.styles(press);
        let (x, w) = (rect.x + self.size * 0.6, rect.w - self.size * 1.2 - self.switch_room(press));
        if let Some(on) = press.on {
            self.knob(&press.part, on, rect);
        }
        let (a, b) = (self.tall(&press.title, &one, w), self.tall(&press.note, &two, w));
        let y = rect.y + (rect.h - a - b) / 2.0;
        self.push(&format!("{}/title", press.part), Rect::new(x, y, w, a), Paint::Text { text: press.title.clone(), style: one });
        if !press.note.is_empty() {
            self.push(&format!("{}/note", press.part), Rect::new(x, y + a, w, b), Paint::Text { text: press.note.clone(), style: two });
        }
    }

    /// Buttons one under another, or two to a row where both have few enough words. Gives where they end.
    pub fn buttons(&mut self, all: &[Press], pairs: bool, (x, mut y, w): (f32, f32, f32)) -> f32 {
        let gap = self.size * 0.5;
        let half = (w - gap) / 2.0;
        let mut rest = all;
        while let Some(first) = rest.first() {
            let short = |d: &mut Self, p: &Press| {
                let style = d.styles(p).0;
                d.text.measure(&p.title, &style, 10_000.0).width <= half - d.size * 1.2 - d.switch_room(p)
            };
            let two = pairs && rest.len() > 1 && short(self, first) && short(self, &rest[1]);
            let (row, after) = rest.split_at(if two { 2 } else { 1 });
            let wide = if two { half } else { w };
            let high = row.iter().map(|p| self.button_height(p, wide)).fold(0.0, f32::max);
            for (i, press) in row.iter().enumerate() {
                self.button(press, Rect::new(x + i as f32 * (half + gap), y, wide, high));
            }
            y += high + gap;
            rest = after;
        }
        y
    }

    /// Something in a list, on a card of its own. Gives where it ends.
    pub fn row(&mut self, row: &Row, (x, y, w): (f32, f32, f32)) -> f32 {
        let (t, s) = (self.theme, self.size);
        let side = s * 2.6;
        let from = x + s * 0.6 + side + s * 0.7;
        let arrow = s * 0.95;
        let room = x + w - s * 0.6 - arrow - s * 0.4 - from;
        let (one, two) = (TextStyle::new(s, t.text).bold().lines(2), TextStyle::new(s * 0.8, t.text_secondary).lines(2));
        let (a, b) = (self.tall(&row.title, &one, room), self.tall(&row.under, &two, room));
        let h = (a + b + s).max(side + s * 0.9);
        let rect = Rect::new(x, y, w, h);
        let said = if row.under.is_empty() { row.title.clone() } else { format!("{}, {}", row.title, row.under) };
        let paint = Paint::Box { fill: Fill::Solid(t.card), radius: s * 0.6, border: Some((1.0, t.border)) };
        self.pressable(&row.part, rect, paint, Access::new(Role::Button, said), s * 0.6);
        let mark = Rect::new(x + s * 0.6, y + (h - side) / 2.0, side, side);
        if row.picture.is_empty() {
            let inner = Rect::new(mark.x + side * 0.2, mark.y + side * 0.2, side * 0.6, side * 0.6);
            self.push(&format!("{}/mark", row.part), inner, Paint::Icon { name: row.icon.into(), color: accent_words(t) });
        } else {
            let paint = Paint::Image { url: row.picture.clone(), fill: true, radius: s * 0.3, placeholder: t.border };
            self.push(&format!("{}/mark", row.part), mark, paint);
        }
        let top = y + (h - a - b) / 2.0;
        self.push(&format!("{}/title", row.part), Rect::new(from, top, room, a), Paint::Text { text: row.title.clone(), style: one });
        if !row.under.is_empty() {
            let place = Rect::new(from, top + a, room, b);
            self.push(&format!("{}/under", row.part), place, Paint::Text { text: row.under.clone(), style: two });
        }
        let place = Rect::new(x + w - s * 0.6 - arrow, y + (h - arrow) / 2.0, arrow, arrow);
        self.push(&format!("{}/on", row.part), place, Paint::Icon { name: CHEVRON.into(), color: t.text_secondary });
        y + h + s * 0.5
    }

    /// How far something is: a bar, and what is said of it.
    pub fn progress(&mut self, share: f32, rect: Rect) {
        let t = self.theme;
        let (round, share) = (rect.h / 2.0, share.clamp(0.0, 1.0));
        self.push("bar", rect, Paint::Box { fill: Fill::Solid(t.border), radius: round, border: None });
        let done = Rect::new(rect.x, rect.y, (rect.w * share).max(rect.h), rect.h);
        self.push("bar/done", done, Paint::Box { fill: Fill::Solid(t.accent), radius: round, border: None });
    }

    /// What comes now scrolls inside this place, until [`Self::ends`].
    pub fn scrolls(&mut self, part: &str, rect: Rect, before: Option<&Scene>) {
        let this = id(part);
        let offset = before.and_then(|b| b.scrollers.iter().find(|s| s.id == this)).map_or(0.0, |s| s.offset);
        self.scene.scrollers.push(Scroller {
            id: this,
            parent: None,
            viewport: rect,
            axis: Axis::Vertical,
            content: rect.h,
            offset,
            margin: self.size * 2.0,
            reversed: false,
            covers: EVERYTHING,
        });
        self.scroller = Some(self.scene.scrollers.len() - 1);
    }

    /// The scrolling part ends, and is this high.
    pub fn ends(&mut self, high: f32) {
        if let Some(s) = self.scroller.take().and_then(|i| self.scene.scrollers.get_mut(i)) {
            s.content = high.max(s.viewport.h);
            s.offset = s.offset.clamp(0.0, s.content - s.viewport.h);
        }
    }
}

/// Brings everything drawn since `from` down by this much: for what is put in the middle once its height is known.
pub fn lower(scene: &mut Scene, from: usize, by: f32) {
    for node in &mut scene.nodes[from..] {
        node.rect.y += by;
    }
}

/// Something said for a moment, at the foot of the window.
pub fn toast(scene: &mut Scene, text: &mut dyn TextMeasure, t: &Theme, size: f32, words: &str, bad: bool) {
    let style = TextStyle::new(size, t.text).lines(6).centered();
    let room = (scene.size.0 - size * 3.0).clamp(80.0, size * 40.0);
    let took = text.measure(words, &style, room);
    let (w, h) = (took.width.min(room) + size * 2.4, took.height + size * 1.4);
    let rect = Rect::new((scene.size.0 - w) / 2.0, scene.size.1 - h - size * 4.5, w, h);
    let line = if bad { (2.0, t.danger) } else { (1.0, t.border) };
    let paint = Paint::Box { fill: Fill::Solid(t.card), radius: size * 0.8, border: Some(line) };
    scene.push("said", rect, None, paint).access = Some(Access::new(if bad { Role::Alert } else { Role::Status }, words));
    let inner = Rect::new(rect.x + size * 1.2, rect.y + size * 0.7, w - size * 2.4, took.height);
    scene.push("said/words", inner, None, Paint::Text { text: words.into(), style });
}

/// Files are held over the window.
pub fn drop_here(scene: &mut Scene, text: &mut dyn TextMeasure, t: &Theme, size: f32, veil: Rgba) {
    let (w, h) = scene.size;
    scene.push("drop", Rect::new(0.0, 0.0, w, h), None, Paint::Box { fill: Fill::Solid(veil), radius: 0.0, border: None });
    let ring = Paint::Box { fill: Fill::Solid(t.card), radius: size, border: Some((2.0, t.accent)) };
    scene.push("drop/ring", Rect::new(size, size, w - size * 2.0, h - size * 2.0), None, ring);
    let words = "Let go to play a game file, or to add a folder of games";
    let style = TextStyle::new(size * 1.5, t.text).bold().lines(4).centered();
    let high = text.measure(words, &style, w - size * 5.0).height;
    let place = Rect::new(size * 2.5, (h - high) / 2.0, w - size * 5.0, high);
    scene.push("drop/words", place, None, Paint::Text { text: words.into(), style }).access = Some(Access::new(Role::Status, words));
}

/// A screen of nothing but words: the app starts, or can't.
pub fn message(v: &Viewport, text: &mut dyn TextMeasure, t: &Theme, title: &str, words: &str) -> Scene {
    let size = letters(v);
    let mut scene = Scene::new(title, v.size, t);
    let w = (v.size.0 - size * 3.0).clamp(80.0, size * 38.0);
    let mut d = Draw::new(&mut scene, text, t, size, v.tv);
    let end = d.heading(title, words, ((v.size.0 - w) / 2.0, 0.0, w));
    lower(&mut scene, 0, ((v.size.1 - end) / 2.0).max(size));
    scene
}
