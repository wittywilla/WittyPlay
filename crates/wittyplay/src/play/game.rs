// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game as the server describes it, and the one place a route turns an item of the server into what playing
//! needs (Go's `personalGame`, `visibleGame`, `itemConsole`, `gamePath`).
//!
//! The server's item ids are text; this module keeps its own tables and the stream by number, as the Go module
//! did, so an id is read as a positive whole number and anything else isn't a game.

use crate::web::{Fail, Who};

/// The console a game of someone's own PC is for (the server's `library.RigConsole`); it plays on that PC.
pub const RIG_CONSOLE: &str = "rig";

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
