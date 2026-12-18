// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game as the routes know it: the server's item with its files, and the small helpers every
//! group of routes about games shares. The server's ids are text; WittyPlay's tables hold them as
//! numbers, so an item whose id isn't a whole number isn't one of the module's games.

use crate::web::Fail;
use witty::host::{GetItemParams, HostClient, Item};

/// The kind of item a game is.
pub const GAME_KIND: &str = "game";

/// The field of an item that says which console a game is for (Go's `Facets["console"]`).
pub const FIELD_CONSOLE: &str = "wittyplay.console";

/// A game: the server's item, with what the routes need of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Game {
    /// The item's id.
    pub id: i64,
    /// The library it's in.
    pub library: i64,
    /// The console it's for, when known.
    pub console: String,
    /// Its title.
    pub title: String,
    /// Its files, as the server names them (the first is the game's).
    pub files: Vec<String>,
}

impl Game {
    /// The game an item is, or `None` for one that isn't a game or has an id that isn't a number.
    pub fn of(it: &Item) -> Option<Game> {
        if it.kind != GAME_KIND {
            return None;
        }
        Some(Game {
            id: it.id.parse().ok()?,
            library: it.library.parse().unwrap_or(0),
            console: item_console(it),
            title: it.title.clone(),
            files: it.files.iter().map(|f| f.path.clone()).collect(),
        })
    }

    /// The first file: where the game is, as the server says.
    pub fn path(&self) -> &str {
        self.files.first().map_or("", String::as_str)
    }
}

/// The console a game item is for, or "" (Go's itemConsole).
pub fn item_console(it: &Item) -> String {
    it.fields.get(FIELD_CONSOLE).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}

/// A server item id as this module's number: a positive whole number, or `None`.
pub fn game_number(id: &str) -> Option<i64> {
    id.parse::<i64>().ok().filter(|n| *n > 0)
}

/// An item's number, or 0 when the server's id isn't a whole number.
pub fn item_number(it: &Item) -> i64 {
    it.id.parse().unwrap_or(0)
}

/// A game the person asking may see, from the server (Go's `visibleGame`): 404 "not found" when they may not, or
/// it isn't a game. `host` acts as the person.
pub async fn visible_game(host: &HostClient, id: i64) -> Result<Game, Fail> {
    Game::of(&visible_item(host, id).await?).ok_or_else(|| Fail::not_found("not found"))
}

/// The server's item for a game number the person asking may see (what [`visible_game`] makes a game of): 404
/// "not found" when they may not.
pub async fn visible_item(host: &HostClient, id: i64) -> Result<Item, Fail> {
    if id <= 0 {
        return Err(Fail::not_found("not found"));
    }
    match host.get_item(&id.to_string(), &GetItemParams::default()).await {
        Ok(it) => Ok(it),
        Err(e) if e.status == 404 || e.status == 403 => Err(Fail::not_found("not found")),
        Err(e) => Err(Fail::failed("the server couldn't say what this game is just now", e)),
    }
}

/// A game a `/games/{id}/...` route names, if the person may see it (Go's gameOf): `message` is what a refusal says.
pub async fn game_of(host: &HostClient, id: i64, message: &str) -> Result<Game, Fail> {
    visible_game(host, id).await.map_err(|_| Fail::not_found(message))
}

/// The game a `/games/{id}/...` route names, if the person may see it (Go's `personalGame`).
pub async fn personal_game(host: &HostClient, id: i64) -> Result<Game, Fail> {
    game_of(host, id, "not found").await
}

/// The game number a route's `{id}` gives: 404 "not found" when it isn't a positive whole number.
pub fn route_game(id: &str) -> Result<i64, Fail> {
    game_number(id).ok_or_else(|| Fail::not_found("not found"))
}

/// A path's last part, whichever separator it was written with (Go's pathBase).
pub fn path_base(p: &str) -> &str {
    match p.rfind(['/', '\\']) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// Cuts `s` to at most `n` bytes, at a character's edge (Go's clipText).
pub fn clip_text(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut n = n;
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    s[..n].to_string()
}

/// A number written with commas: 2,293.
pub fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty::host::{Item, ItemFile};

    /// A game item becomes a game; another kind or an odd id is not one.
    #[test]
    fn game_of_an_item() {
        let mut it = Item { id: "7".into(), library: "2".into(), kind: "game".into(), title: "T".into(), ..Default::default() };
        it.fields.insert(FIELD_CONSOLE.into(), "snes".into());
        it.files.push(ItemFile { path: "a/b.sfc".into(), ..Default::default() });
        let g = Game::of(&it).unwrap();
        assert_eq!((g.id, g.library, g.console.as_str(), g.path()), (7, 2, "snes", "a/b.sfc"));
        it.kind = "movie".into();
        assert!(Game::of(&it).is_none());
        it.kind = "game".into();
        it.id = "x1".into();
        assert!(Game::of(&it).is_none());
    }

    /// Text is cut at a character's edge, and counts get commas.
    #[test]
    fn small_helpers() {
        assert_eq!(clip_text("aé", 2), "a");
        assert_eq!(clip_text("abc", 5), "abc");
        assert_eq!(thousands(1204), "1,204");
        assert_eq!(thousands(12), "12");
        assert_eq!(path_base(r"a\b/c.sfc"), "c.sfc");
    }
}
