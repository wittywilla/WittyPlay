// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game as the routes know it: the server's item with its files, and the small helpers every
//! group of routes about games shares. The server's ids are text; WittyPlay's tables hold them as
//! numbers, so an item whose id isn't a whole number isn't one of the module's games.

use crate::web::Fail;
use witty::host::{GetItemParams, HostClient, Item, ListItemsParams};

/// The module's id, as witty.json gives it: what an item of this module's says in `module`.
pub const MODULE_ID: &str = "wittyplay";
/// The media kind a scan gives the items it makes of games, and the module's own word for them (`moduleKind`).
pub const GAME_KIND: &str = "game";

/// Whether an item is a game of this module's. This, with [`games`], is the only place that decides it. The item's
/// own `kind` says how apps show it; whose it is, and as what, only `module` and `moduleKind` say.
pub fn is_game(it: &Item) -> bool {
    it.module.as_deref() == Some(MODULE_ID) && it.module_kind.as_deref() == Some(GAME_KIND)
}

/// What asks the server for games alone.
pub fn games() -> ListItemsParams {
    ListItemsParams { module: Some(MODULE_ID.into()), module_kind: Some(GAME_KIND.into()), ..Default::default() }
}

/// The field of an item that says which console a game is for.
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
    /// The files that are the game, as the server names them: one, or one for each of its discs. A
    /// disc's tracks and what is beside the game aren't among them.
    pub files: Vec<String>,
}

impl Game {
    /// The game an item is, or `None` for one that isn't a game or has an id that isn't a number.
    pub fn of(it: &Item) -> Option<Game> {
        if !is_game(it) {
            return None;
        }
        Some(Game {
            id: it.id.parse().ok()?,
            library: it.library.parse().unwrap_or(0),
            console: item_console(it),
            title: it.title.clone(),
            files: play_files(it.files.iter().map(|f| f.path.as_str())),
        })
    }

    /// The first file: where the game is, as the server says.
    pub fn path(&self) -> &str {
        self.files.first().map_or("", String::as_str)
    }
}

/// Files that belong to a game and aren't it.
const BESIDE: &[&str] = &["wittyplay", "nfo", "rmp", "cfg", "bak", "xml", "png", "jpg", "jpeg", "webp"];
/// What a sheet in the same folder makes a track of.
const TRACKS: &[&str] = &["bin", "img", "iso", "raw", "sub", "sbi", "wav", "mp3", "ogg", "flac", "ape"];

/// Which of an item's files are played: a playlist alone, sheets without their tracks, and never
/// what is only beside the game.
fn play_files<'a>(all: impl Iterator<Item = &'a str>) -> Vec<String> {
    let ext = |p: &str| path_base(p).rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
    let dir = |p: &'a str| &p[..p.len() - path_base(p).len()];
    let mut files: Vec<&str> = all.filter(|p| !BESIDE.contains(&ext(p).as_str())).collect();
    if let Some(list) = files.iter().find(|p| ext(p) == "m3u") {
        return vec![list.to_string()];
    }
    let sheets: Vec<&str> = files.iter().filter(|p| matches!(ext(p).as_str(), "cue" | "gdi" | "ccd" | "toc")).map(|p| dir(p)).collect();
    files.retain(|p| !(sheets.contains(&dir(p)) && TRACKS.contains(&ext(p).as_str())));
    // A split archive is opened by its first part.
    let all = files.clone();
    files.retain(|p| !all.iter().any(|f| dir(f) == dir(p) && wittyplay_archive::is_volume_of(path_base(p), path_base(f))));
    files.into_iter().map(str::to_string).collect()
}

/// The console a game item is for, or "".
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

/// A game the person asking may see, from the server: 404 "not found" when they may not, or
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

/// A game a `/games/{id}/...` route names, if the person may see it: `message` is what a refusal says.
pub async fn game_of(host: &HostClient, id: i64, message: &str) -> Result<Game, Fail> {
    visible_game(host, id).await.map_err(|_| Fail::not_found(message))
}

/// The game a `/games/{id}/...` route names, if the person may see it.
pub async fn personal_game(host: &HostClient, id: i64) -> Result<Game, Fail> {
    game_of(host, id, "not found").await
}

/// The game number a route's `{id}` gives: 404 "not found" when it isn't a positive whole number.
pub fn route_game(id: &str) -> Result<i64, Fail> {
    game_number(id).ok_or_else(|| Fail::not_found("not found"))
}

/// A path's last part, whichever separator it was written with.
pub fn path_base(p: &str) -> &str {
    match p.rfind(['/', '\\']) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// Cuts `s` to at most `n` bytes, at a character's edge.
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
        (it.module, it.module_kind) = (Some(MODULE_ID.into()), Some(GAME_KIND.into()));
        it.fields.insert(FIELD_CONSOLE.into(), "snes".into());
        it.files.push(ItemFile { path: "a/b.sfc".into(), ..Default::default() });
        let g = Game::of(&it).unwrap();
        assert_eq!((g.id, g.library, g.console.as_str(), g.path()), (7, 2, "snes", "a/b.sfc"));
        // Another module's item of the same word isn't ours, nor is one of no module, whatever its kind.
        it.module = Some("another".into());
        assert!(Game::of(&it).is_none());
        it.module = None;
        it.module_kind = None;
        assert!(Game::of(&it).is_none());
        it.module = Some(MODULE_ID.into());
        assert!(Game::of(&it).is_none());
        it.module_kind = Some(GAME_KIND.into());
        it.id = "x1".into();
        assert!(Game::of(&it).is_none());
    }

    /// A game's files are its discs, not their tracks or what is beside it.
    #[test]
    fn only_what_is_played_is_a_games_file() {
        let of = |l: &[&str]| play_files(l.iter().copied());
        assert_eq!(of(&["Game (USA).sfc", "Game (USA).nfo", "Game (USA)-boxart.png", "Game (USA).wittyplay"]), ["Game (USA).sfc"]);
        assert_eq!(of(&["Game.cue", "Game (Track 1).bin", "Game (Track 2).bin", "Game.sbi"]), ["Game.cue"]);
        assert_eq!(of(&["Disc 1/a.cue", "Disc 1/a.bin", "Disc 2/a.bin", "Disc 3/a.chd"]), ["Disc 1/a.cue", "Disc 2/a.bin", "Disc 3/a.chd"]);
        assert_eq!(of(&["Game.m3u", "a.chd", "b.chd"]), ["Game.m3u"]);
        assert_eq!(of(&["Game.bin"]), ["Game.bin"]);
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
