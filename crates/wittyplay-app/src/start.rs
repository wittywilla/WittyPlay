// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The start page: the app's mark and name in the middle, and under it two groups. The games someone played last, and
//! where games come from: a file, or folders. Side by side where the window is wide enough, and else one under the other.

use crate::{
    parts::{Draw, Kind, Press, Row, accent_words, letters, lower},
    starter::Starter,
    world::Look,
};
use serde_json::Value;
use witty_scene::{Access, Fill, Paint, Rect, Rgba, Role, Scene, TextStyle, Theme};
use witty_shell::Viewport;

/// Its place in the app.
pub const ROUTE: &str = "/start";
/// The most games shown.
const RECENT: usize = 6;

/// The widest a column gets, and the narrowest for two to stand side by side, in sizes of text.
const WIDEST: f32 = 28.0;
const NARROWEST: f32 = 22.0;

/// The triangle that says play, on the icons' grid of 24.
const PLAY: &str = "outline:M10.125 8.625L15.375 12L10.125 15.375z";

/// A game someone played.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: String,
    pub title: String,
    pub console: String,
    pub picture: String,
}

/// A folder of games.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub path: String,
    /// Its library's place in the app.
    pub route: String,
}

/// What the page shows.
#[derive(Clone, Debug, Default)]
pub struct Home {
    /// Played last, newest first.
    pub recent: Vec<Game>,
    /// The folders of games.
    pub folders: Vec<Folder>,
    /// A folder is being looked through: how many games so far.
    pub scanning: Option<i64>,
    /// Games are looked up online.
    pub lookups: bool,
    /// Why no game can start on this computer, when none can.
    pub closed: String,
    /// The games that come with the app.
    pub starter: Starter,
}

/// The games of an answer of the module's.
pub fn games(answer: &Value) -> Vec<Game> {
    let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let of = |row: &Value| {
        let item = &row["item"];
        let id = item["id"].as_str().map(str::to_owned).or_else(|| item["id"].as_i64().map(|n| n.to_string()))?;
        let console = item["fields"].as_object().and_then(|f| f.iter().find(|(k, _)| k.ends_with(".consoleName")).map(|(_, v)| words(v)));
        let picture = if item["pictures"]["poster"].is_string() { format!("/api/app/picture/{id}/poster") } else { String::new() };
        Some(Game { title: words(&item["title"]), console: console.unwrap_or_default(), picture, id })
    };
    answer.as_array().into_iter().flatten().filter_map(of).take(RECENT).collect()
}

/// The mark and the name, in the middle. Gives where they end.
fn lockup(d: &mut Draw<'_>, (x, y, w): (f32, f32, f32)) -> f32 {
    let (s, t) = (d.size, d.theme);
    let side = s * 2.0;
    let words = [("Witty", t.text), ("Play", accent_words(t))];
    let style = |ink| TextStyle::new(s * 1.3, ink).bold();
    let wide = words.map(|(word, ink)| d.text.measure(word, &style(ink), 10_000.0).width);
    let gap = s * 0.6;
    let left = x + (w - side - gap - wide[0] - wide[1]) / 2.0;
    let unit = side / 64.0;
    let tile = Paint::Box { fill: Fill::Solid(t.card), radius: unit * 14.0, border: Some((1.0, t.border)) };
    let whole = Rect::new(left, y, side + gap + wide[0] + wide[1], side);
    d.push("mark/tile", Rect::new(left, y, side, side), tile);
    let ring = Rect::new(left + unit * 9.5, y + unit * 9.5, unit * 45.0, unit * 45.0);
    let paint = Paint::Box { fill: Fill::Solid(Rgba([0; 4])), radius: ring.w / 2.0, border: Some((unit * 5.0, t.accent)) };
    d.push("mark/ring", ring, paint);
    d.push("mark/play", Rect::new(left, y, side, side), Paint::Icon { name: PLAY.into(), color: t.accent });
    let mut at = left + side + gap;
    for ((word, ink), wide) in words.into_iter().zip(wide) {
        let rect = Rect::new(at, y + (side - s * 1.65) / 2.0, wide + 2.0, s * 1.65);
        d.push(&format!("mark/{word}"), rect, Paint::Text { text: word.into(), style: style(ink) });
        at += wide;
    }
    d.push("mark", whole, Paint::None).access = Some(Access::new(Role::Text, "WittyPlay"));
    y + side + s * 0.75
}

fn played(d: &mut Draw<'_>, home: &Home, (x, y, w): (f32, f32, f32)) -> f32 {
    let mut y = d.section("Played last", (x, y, w));
    if home.recent.is_empty() {
        let words = if home.folders.is_empty() {
            "Games you play show up here, ready to go on."
        } else {
            "Nothing played yet. Pick a game from your library, and it shows up here."
        };
        y = d.help("recent/none", words, (x, y, w));
    }
    for g in &home.recent {
        let row = Row {
            part: format!("game/{}", g.id),
            title: g.title.clone(),
            under: g.console.clone(),
            picture: g.picture.clone(),
            icon: "game",
        };
        y = d.row(&row, (x, y, w));
    }
    y
}

fn sources(d: &mut Draw<'_>, home: &Home, (x, y, w): (f32, f32, f32)) -> f32 {
    let mut y = d.section("Your games", (x, y, w));
    let first = home.folders.is_empty();
    for (i, f) in home.folders.iter().enumerate() {
        let row = Row { part: format!("folder/{i}"), title: f.name.clone(), under: f.path.clone(), icon: "game", ..Row::default() };
        y = d.row(&row, (x, y, w));
    }
    if let Some(found) = home.scanning {
        let words = match found {
            0 => "Looking through your folders…".to_owned(),
            1 => "Looking through your folders… 1 game so far".to_owned(),
            n => format!("Looking through your folders… {n} games so far"),
        };
        y = d.help("scanning", &words, (x, y, w));
    }
    let offered = home.starter == Starter::Offered;
    let add = Press::new("add", if first { "Add a games folder" } else { "Add another folder" });
    // The system's own folder window doesn't listen to a controller.
    let found = "The games in it are found, and the files stay as they are. Choosing it takes a mouse or keyboard.";
    let add = if first { add.note(found).kind(if offered { Kind::Plain } else { Kind::Main }) } else { add };
    let open = Press::new("open", "Open a game file");
    let open = if first { open.note("Play one file from anywhere, without adding it") } else { open };
    let y = d.buttons(&[add, open], !first, (x, y, w));
    let note = if home.lookups {
        "On: the services that know games are asked by name"
    } else {
        "Off: the names of your games stay on this computer"
    };
    let y = if home.starter == Starter::Added {
        d.buttons(&[Press::new("starter-remove", "Remove the starter games").kind(Kind::Quiet)], false, (x, y, w))
    } else {
        y
    };
    d.buttons(&[Press::new("lookups", "Look up pictures and details online").note(note).on(home.lookups)], false, (x, y, w))
}

/// The lights of the world's ground, where the world has them.
pub(crate) fn lights(scene: &mut Scene, (w, h): (f32, f32), glows: [Rgba; 3]) {
    let size = w.max(h) * 0.9;
    for (i, ((x, y), color)) in [(0.1, 0.05), (0.95, 0.35), (0.4, 1.05)].into_iter().zip(glows).enumerate() {
        let rect = Rect::new(w * x - size / 2.0, h * y - size / 2.0, size, size);
        let paint = Paint::Box { fill: Fill::Glow(color), radius: 0.0, border: None };
        scene.push(&format!("start/light/{i}"), rect, None, paint);
    }
}

/// Three cartridges on a shelf, drawn: the world's own things, before there are games to put on them.
fn cartridges(d: &mut Draw<'_>, glows: [Rgba; 3], (x, y, w): (f32, f32, f32)) -> f32 {
    let (s, t) = (d.size, d.theme);
    let (wide, high, gap) = (s * 3.4, s * 4.0, s * 0.9);
    let mut left = x + (w - wide * 3.0 - gap * 2.0) / 2.0;
    for (i, body) in [glows[0], t.accent, glows[1]].into_iter().enumerate() {
        let top = if i == 1 { y } else { y + s * 0.5 };
        let part = |d: &mut Draw<'_>, name: &str, rect: Rect, fill: Rgba, radius: f32| {
            d.push(&format!("cartridge/{i}/{name}"), rect, Paint::Box { fill: Fill::Solid(fill), radius, border: None });
        };
        part(d, "body", Rect::new(left, top, wide, high), body, s * 0.4);
        for line in 0..3 {
            let at = top + s * 0.3 + line as f32 * s * 0.28;
            part(d, &format!("grip/{line}"), Rect::new(left + s * 0.5, at, wide - s, s * 0.12), t.background, s * 0.06);
        }
        part(d, "label", Rect::new(left + s * 0.35, top + s * 1.3, wide - s * 0.7, high - s * 1.7), t.card, s * 0.25);
        part(d, "title", Rect::new(left + s * 0.7, top + s * 2.9, wide - s * 1.4, s * 0.22), t.text, s * 0.11);
        left += wide + gap;
    }
    y + high + s * 1.25
}

/// The page. `over_games`: it was opened from the world, and leads back to it.
pub fn scene(
    v: &Viewport,
    home: &Home,
    look: &Look,
    over_games: bool,
    before: Option<&Scene>,
    text: &mut dyn witty_scene::TextMeasure,
) -> Scene {
    let theme: &Theme = &look.colours;
    let s = letters(v);
    let mut scene = Scene::new("WittyPlay", v.size, theme);
    let (free_w, free_h) = (v.size.0 - v.insets.left - v.insets.right, v.size.1 - v.insets.top - v.insets.bottom);
    let margin = if v.tv { s * 3.0 } else { s * 1.25 };
    let (room, gutter) = (free_w - margin * 2.0, s * 2.0);
    // Someone with no games yet has one thing to do: one column, and no empty one beside it.
    let first_start = home.recent.is_empty() && home.folders.is_empty();
    let two = !first_start && (room - gutter) / 2.0 >= s * NARROWEST;
    let column = (s * WIDEST).min(if two { (room - gutter) / 2.0 } else { room });
    let w = if two { column * 2.0 + gutter } else { column };
    let x = v.insets.left + (free_w - w) / 2.0;

    lights(&mut scene, v.size, look.glows);
    let mut d = Draw::new(&mut scene, text, theme, s, v.tv);
    d.scrolls("page", Rect::new(0.0, v.insets.top, v.size.0, free_h), before);
    let from = d.scene.nodes.len();
    let mut y = v.insets.top + margin;
    if first_start && free_h >= s * 40.0 {
        y = cartridges(&mut d, look.glows, (x, y, w));
    }
    let y = lockup(&mut d, (x, y, w));
    let lead = "Play the games you have, on this computer. No account and no server.";
    let title = match (over_games, first_start) {
        (true, _) => "Games folders",
        (false, true) => "Welcome",
        (false, false) => "Ready to play",
    };
    let mut y = d.heading(title, lead, (x, y, w));
    if over_games {
        let narrow = w.min(s * 20.0);
        let back = [Press::new("back", "Back to your games").kind(Kind::Main)];
        y = d.buttons(&back, false, (x + (w - narrow) / 2.0, y, narrow)) + s * 0.5;
    }
    let y = if home.closed.is_empty() { y } else { closed(&mut d, &home.closed, (x, y, w)) };
    // With no games of their own yet, the ones that come with the app are the first thing to press.
    let offered = home.starter == Starter::Offered;
    let y = if offered {
        let narrow = w.min(s * 22.0);
        let note = "Free games that come with the app, no folder needed";
        let play = [Press::new("starter", "Play something now").note(note).kind(Kind::Main)];
        d.buttons(&play, false, (x + (w - narrow) / 2.0, y, narrow)) + s * 0.5
    } else {
        y
    };
    // The first start: what to do, in three short lines. Gone as soon as there is a folder or a game played.
    let y = if first_start { welcome(&mut d, offered, (x, y, w)) } else { y };
    // Someone new has no games to go on with: where games come from is first then.
    let new = home.recent.is_empty();
    let left = if new { sources(&mut d, home, (x, y, column)) } else { played(&mut d, home, (x, y, column)) };
    let (x2, y2) = if two { (x + column + gutter, y) } else { (x, left + s) };
    let right = match (first_start, new) {
        (true, _) => left,
        (false, true) => played(&mut d, home, (x2, y2, column)),
        (false, false) => sources(&mut d, home, (x2, y2, column)),
    };
    let foot = [Press::new("settings", "Settings").kind(Kind::Quiet), Press::new("credits", "Open-source credits").kind(Kind::Quiet)];
    let narrow = w.min(s * 32.0);
    let end = d.buttons(&foot, true, (x + (w - narrow) / 2.0, left.max(right) + s * 0.5, narrow)) + margin - v.insets.top;
    let down = ((free_h - end) / 2.0).max(0.0);
    lower(d.scene, from, down);
    d.ends(end + down);
    let first = if over_games {
        "back".into()
    } else if offered {
        "starter".into()
    } else if let Some(g) = home.recent.first() {
        format!("game/{}", g.id)
    } else if home.folders.is_empty() {
        "add".into()
    } else {
        "folder/0".into()
    };
    scene.default_focus = Some(crate::parts::id(&first));
    scene
}

/// Three steps for someone who has never used it.
fn welcome(d: &mut Draw<'_>, offered: bool, (x, mut y, w): (f32, f32, f32)) -> f32 {
    let steps = [
        if offered {
            "1. Have your own games? Add the folder where you keep them."
        } else {
            "1. Add the folder where you keep your games."
        },
        "2. Choose a game and press Play.",
        "3. With a controller: stick to move, bottom button to choose, right button to go back. Keys: arrows, Enter, Esc.",
    ];
    for (i, words) in steps.into_iter().enumerate() {
        y = d.help(&format!("welcome/{i}"), words, (x, y, w));
    }
    y + d.size
}

/// Why no game can start here, said before someone tries.
fn closed(d: &mut Draw<'_>, why: &str, (x, y, w): (f32, f32, f32)) -> f32 {
    let (s, t) = (d.size, d.theme);
    let style = TextStyle::new(s * 0.9, t.text).centered().lines(8);
    let room = w - s * 2.0;
    let high = d.text.measure(why, &style, room).height;
    let rect = Rect::new(x, y, w, high + s * 1.4);
    let paint = Paint::Box { fill: Fill::Solid(t.card), radius: s * 0.6, border: Some((2.0, t.danger)) };
    d.push("closed", rect, paint);
    d.words("closed/why", why, style, Role::Alert, (x + s, y + s * 0.7, room));
    rect.bottom() + s
}
