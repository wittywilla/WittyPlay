// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game as the server describes it, and the one place a route turns an item of the server into what playing
//! needs (Go's `personalGame`, `visibleGame`, `itemConsole`, `gamePath`).
//!
//! The server's item ids are text; this module keeps its own tables and the stream by number, as the Go module
//! did, so an id is read as a positive whole number and anything else isn't a game.

use crate::web::{Fail, Who};
use witty::host::{GetItemParams, HostClient, Item, ItemFile};

/// The console a game of someone's own PC is for (the server's `library.RigConsole`); it plays on that PC.
pub const RIG_CONSOLE: &str = "rig";

/// A game item.
#[derive(Debug, Clone, Default)]
pub struct GameItem {
    /// The server's id, as text.
    pub raw_id: String,
    /// The id as this module keeps it.
    pub id: i64,
    /// The library it is in.
    pub library: String,
    /// Its title.
    pub title: String,
    /// Its console, from the item's `console` field.
    pub console: String,
    /// Its files, one per disc of a game on several.
    pub files: Vec<ItemFile>,
}

impl GameItem {
    /// The item's file, as the server describes it (Go's `gamePath`): the first, or empty.
    pub fn path(&self) -> &str {
        self.files.first().map_or("", |f| f.path.as_str())
    }

    /// A game from an item of the server: `None` for anything that isn't a game, or whose id isn't a number.
    pub fn of(it: &Item) -> Option<GameItem> {
        if it.kind != "game" {
            return None;
        }
        let id = item_number(&it.id)?;
        let console = match it.fields.get("wittyplay.console").or_else(|| it.fields.get("console")) {
            Some(serde_json::Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        Some(GameItem { raw_id: it.id.clone(), id, library: it.library.clone(), title: it.title.clone(), console, files: it.files.clone() })
    }
}

/// A server item id as this module's number: a positive whole number, or `None`.
pub fn item_number(id: &str) -> Option<i64> {
    id.parse::<i64>().ok().filter(|n| *n > 0)
}

/// A game the person asking may see, from the server (Go's `visibleGame`): 404 "not found" when they may not, or
/// it isn't a game.
pub async fn visible_game(host: &HostClient, id: &str) -> Result<GameItem, Fail> {
    if item_number(id).is_none() {
        return Err(Fail::not_found("not found"));
    }
    match host.get_item(id, &GetItemParams::default()).await {
        Ok(it) => GameItem::of(&it).ok_or_else(|| Fail::not_found("not found")),
        Err(e) if e.status == 404 || e.status == 403 => Err(Fail::not_found("not found")),
        Err(e) => Err(Fail::failed("the server couldn't say what this game is just now", e)),
    }
}

/// The game a `/games/{id}/...` route names, if the person may see it (Go's `personalGame`).
pub async fn personal_game(host: &HostClient, id: &str) -> Result<GameItem, Fail> {
    visible_game(host, id).await.map_err(|_| Fail::not_found("not found"))
}

/// A guest can look, and bring nothing (the server's `canReact`). A Kids profile may bring its own saves.
pub fn only_looks(who: &Who) -> bool {
    !who.admin && who.profile == "guest"
}

/// Who is asking, noting what kind of profile they are for the friends lists (see [`super::profiles`]).
pub fn caller(app: &crate::app::App, cx: &witty::Cx) -> Result<Who, Fail> {
    let who = Who::of(cx)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    app.play.profiles.note(&who, now);
    Ok(who)
}

/// Where a client reaches this module's routes under the server (module API 7).
pub const ROUTE_BASE: &str = "/api/modules/wittyplay";

/// Counts a play of a game by a person: its plays and when it was last played (Go's `noteGamePlayed`).
pub fn note_game_played(app: &crate::app::App, user: i64, item: i64) -> Result<(), Fail> {
    let db = app.db()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    db.lock()
        .execute(
            "INSERT INTO wittyplay_game_meta(user_id, item_id, plays, last_played) VALUES(?,?,1,?)
             ON CONFLICT(user_id, item_id) DO UPDATE SET plays = plays + 1, last_played = excluded.last_played",
            rusqlite::params![user, item, now],
        )
        .map(|_| ())
        .map_err(|e| Fail::failed("WittyPlay can't keep that", e))
}
