// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games world inside the app's window: the module's `world` view in the system's web view, which the module's
//! door serves on this computer. It is the same page a server shows, so consoles, cartridges and the dock are the same.
//! The web view lies over the window; the app's own screens are drawn when it is away.

use serde_json::Value;
use std::time::{Duration, Instant};
use witty_app::{App, Door};
use witty_scene::{Rgba, Theme};
use witty_shell::{RawWindowHandle, Waker};
use witty_webview::{Bounds, Host};

/// The world's place in the app's own trail.
pub const ROUTE: &str = "/world";
/// The name the view is open under.
const KEY: &str = "world";
/// How long after opening a view it is placed once more.
const AGAIN: Duration = Duration::from_millis(400);

/// The themes, one list with the web view's own.
const THEMES: &str = include_str!("../../../web/app/world/themes.json");

/// The colours the app's own screens wear, so that they belong to the world.
#[derive(Clone, Debug)]
pub struct Look {
    pub colours: Theme,
    /// The three lights behind everything.
    pub glows: [Rgba; 3],
}

fn colour(words: &str) -> Option<Rgba> {
    let hex = words.strip_prefix('#')?;
    let byte = |at: usize| hex.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok());
    Some(Rgba([byte(0)?, byte(2)?, byte(4)?, byte(6).unwrap_or(255)]))
}

/// The look of this theme, with the person's own accent when they chose one. A theme that isn't known is the first.
pub fn look(theme: &str, accent: &str) -> Look {
    let all: Value = serde_json::from_str(THEMES).expect("the app comes with its themes");
    let list = all["themes"].as_array().expect("themes are a list");
    let id = if theme.is_empty() { all["start"]["theme"].as_str().unwrap_or_default() } else { theme };
    let t = list.iter().find(|t| t["id"] == id).unwrap_or(&list[0]);
    let of = |key: &str| t[key].as_str().and_then(colour).unwrap_or_default();
    let glow = |at: usize| t["glows"][at].as_str().and_then(colour).unwrap_or_default();
    let mut colours = Theme {
        background: of("surface"),
        card: of("surfaceRaised"),
        border: of("border"),
        text: of("text"),
        text_secondary: of("textMuted"),
        accent: of("accent"),
        on_accent: of("onAccent"),
        danger: of("danger"),
        focus: of("focus"),
        button: t["radius"].as_f64().unwrap_or(12.0) as f32,
    };
    if let Some(chosen) = colour(accent) {
        colours.accent = chosen;
    }
    Look { colours, glows: [glow(0), glow(1), glow(2)] }
}

/// The look the person chose in the world.
pub fn chosen(app: &App) -> Look {
    let settings = app.host().person_settings(&app.person().id);
    let word = |key: &str| settings.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    look(&word("world.theme"), &word("world.accent"))
}

fn host(waker: &Waker) -> Box<dyn Host> {
    let waker = waker.clone();
    let wake: witty_webview::Waker = std::sync::Arc::new(move || waker.wake());
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let host = witty_webview::Library::new(crate::NAME, wake);
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    let host = witty_webview_system::WebHost::new(crate::NAME, wake);
    Box::new(host)
}

/// The web view with the world in it.
pub struct World {
    host: Box<dyn Host>,
    door: Option<Door>,
    /// The window it goes in is there.
    attached: bool,
    open: bool,
    shown: bool,
    /// What the app keeps changed while it was away: it is opened again.
    stale: bool,
    /// The game whose page it opens on next.
    at: Option<String>,
    area: Option<Bounds>,
    /// When a view just opened is placed once more.
    again: Option<Instant>,
}

impl World {
    pub fn new(waker: &Waker) -> Self {
        let host = host(waker);
        Self { host, door: None, attached: false, open: false, shown: false, stale: false, at: None, area: None, again: None }
    }

    pub fn attach(&mut self, window: RawWindowHandle) {
        self.host.attach(window);
        self.attached = true;
    }

    pub fn serve(&mut self, door: Door) {
        self.door = Some(door);
    }

    /// Something in the app changed: a world that is away is read again when it comes back.
    pub fn renew(&mut self) {
        if !self.shown {
            self.stale = true;
        }
    }

    /// A game is played: the view goes, and the next one opens on the game's page.
    pub fn leave_for(&mut self, item: &str) {
        self.at = Some(item.to_owned()).filter(|i| i.chars().all(|c| c.is_ascii_digit()));
        self.close();
    }

    /// Puts the world over the window, opening it first. `Err`: it can't be shown, in words.
    pub fn show(&mut self, area: Bounds, background: Rgba) -> Result<(), String> {
        let Some(door) = self.door.clone() else { return Ok(()) };
        if !self.attached {
            return Ok(());
        }
        if !self.host.available() {
            return Err("This window can't hold a web view.".into());
        }
        if self.stale && !self.shown {
            self.close();
        }
        if !self.open {
            let route = self.at.take().map_or_else(|| "/view/world".to_owned(), |item| format!("/view/world?item={item}"));
            let address = door.view(&route);
            let at = address.find("/?").ok_or("The world's address is wrong.")?;
            let (server, path) = address.split_at(at);
            let [r, g, b, a] = background.0;
            let saved = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|home| std::path::PathBuf::from(home).join("Downloads"));
            // The door knows a web view by its one-time address: the sign-in is not used.
            self.host.open_page(KEY, server, path, "wittyplay", (r, g, b, a), saved)?;
            (self.open, self.stale) = (true, false);
            // A view opened after the first may keep the size it was made with until it is placed again.
            self.again = Some(Instant::now() + AGAIN);
        }
        self.area = Some(area);
        self.host.place(KEY, Some(area));
        if !std::mem::replace(&mut self.shown, true) {
            self.host.focus(KEY, true);
            self.again = Some(Instant::now() + AGAIN);
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            self.host.focus(KEY, false);
            self.host.place(KEY, None);
        }
    }

    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.host.close(KEY);
        }
        self.shown = false;
    }

    /// Lets the web view do its work. The world's own keys are its own, so what it says needs nothing done.
    pub fn pump(&mut self, now: Instant) {
        drop(self.host.pump(now));
        if self.shown
            && self.again.is_some_and(|at| at <= now)
            && let Some(area) = self.area
        {
            // Another size and back: the same one over again would be passed by.
            self.host.place(KEY, Some(Bounds { height: area.height - 1.0, ..area }));
            self.host.place(KEY, Some(area));
            // Keys asked for before the page was there went nowhere.
            self.host.focus(KEY, true);
            self.again = None;
        }
    }

    pub fn due(&self, now: Instant) -> Option<Instant> {
        self.host.due(now).into_iter().chain(self.again.filter(|_| self.shown)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_every_colour_and_an_unknown_one_is_the_first() {
        let all: Value = serde_json::from_str(THEMES).unwrap();
        for t in all["themes"].as_array().unwrap() {
            let got = look(t["id"].as_str().unwrap(), "");
            let c = &got.colours;
            for part in [c.background, c.card, c.border, c.text, c.text_secondary, c.accent, c.on_accent, c.danger, c.focus] {
                assert_ne!(part, Rgba::default(), "{}", t["id"]);
            }
        }
        assert_eq!(look("nothing", "").colours, look("glow", "").colours);
        assert_eq!(look("", "#ff8fc7").colours.accent, Rgba([255, 0x8f, 0xc7, 255]));
    }
}
