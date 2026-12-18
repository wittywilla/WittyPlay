// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game as the routes know it: the server's item with its files, and the small helpers every
//! group of routes about games shares. The server's ids are text; WittyPlay's tables hold them as
//! numbers, so an item whose id isn't a whole number isn't one of the module's games.

use crate::web::Fail;
use witty::host::{HostClient, Item};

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

/// A game the person asking may see, from the server: 404 when it isn't one, or isn't theirs.
/// `host` acts as the person.
pub async fn visible_game(host: &HostClient, id: i64) -> Result<Game, Fail> {
    let it = host.get_item(&id.to_string(), &Default::default()).await.map_err(|p| Fail::from_host(&p))?;
    Game::of(&it).ok_or_else(|| Fail::not_found("not found"))
}

/// A game a `/games/{id}/...` route names, if the person may see it (Go's gameOf and personalGame).
pub async fn game_of(host: &HostClient, id: i64, message: &str) -> Result<Game, Fail> {
    visible_game(host, id).await.map_err(|_| Fail::not_found(message))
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

/// A person's own folder for one game in the module's data folder: built only from numbers (Go's
/// personGameDir). Saves, the battery save and the person's patches live in it.
pub fn person_game_dir(data: &std::path::Path, user: i64, item: i64) -> std::path::PathBuf {
    data.join("saves").join(format!("u{user}")).join(format!("i{item}"))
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
