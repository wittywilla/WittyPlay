// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person keeps about each game: a favourite mark, a note, how often and when they last
//! played it, and their cheats (the table `wittyplay_game_meta`). The cheat
//! routes and the home screen read it; the library's game routes write the rest of it.

use crate::app::App;
use crate::web::Fail;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use wittyplay_core::cheats::Cheat;
use wittyplay_core::folder::SafeDir;

/// What a person keeps about one game.
#[derive(Debug, Clone, Serialize)]
pub struct GamePersonal {
    /// Marked as a favourite.
    pub favourite: bool,
    /// Their note.
    pub note: String,
    /// How often they started it.
    pub plays: i64,
    /// Seconds since 1970; 0 for never.
    #[serde(rename = "lastPlayed")]
    pub last_played: i64,
    /// How long they have played it, in seconds.
    pub seconds: i64,
    /// Their cheats.
    pub cheats: Vec<Cheat>,
    /// It has a battery save to download.
    #[serde(rename = "hasBattery")]
    pub has_battery: bool,
}

/// One row of a person's recent or favourite games.
#[derive(Debug, Clone)]
pub struct GameListEntry {
    /// The game.
    pub item_id: i64,
    /// A favourite.
    pub favourite: bool,
    /// How often played.
    pub plays: i64,
    /// When last.
    pub last_played: i64,
}

fn fail(e: rusqlite::Error) -> Fail {
    Fail::new(500, "PLAY500", e.to_string())
}

/// What a person keeps about a game: nothing, when nothing was kept.
pub fn game_meta(app: &App, user: i64, item: i64) -> Result<GamePersonal, Fail> {
    let battery = app.save_dir(user, item).is_ok_and(|d| SafeDir::open(&d).is_ok_and(|d| d.has("save.srm")));
    let mut m =
        GamePersonal { favourite: false, note: String::new(), plays: 0, last_played: 0, seconds: 0, cheats: vec![], has_battery: battery };
    let row = app
        .db()?
        .lock()
        .query_row(
            "SELECT favourite, note, plays, last_played, cheats, seconds FROM wittyplay_game_meta WHERE user_id = ? AND item_id = ?",
            params![user, item],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()
        .map_err(fail)?;
    if let Some((fav, note, plays, last, cheats, seconds)) = row {
        m.seconds = seconds;
        m.favourite = fav != 0;
        m.note = note;
        m.plays = plays;
        m.last_played = last;
        if !cheats.is_empty() {
            m.cheats = serde_json::from_str(&cheats).unwrap_or_default();
        }
    }
    Ok(m)
}

/// Counts a play of a game by a person: its plays and when it was last played.
pub fn note_game_played(app: &App, user: i64, item: i64) -> Result<(), Fail> {
    app.db()?
        .lock()
        .execute(
            "INSERT INTO wittyplay_game_meta(user_id, item_id, plays, last_played) VALUES(?,?,1,strftime('%s','now'))
             ON CONFLICT(user_id, item_id) DO UPDATE SET plays = plays + 1, last_played = excluded.last_played",
            params![user, item],
        )
        .map(|_| ())
        .map_err(fail)
}

/// Adds the time a game was played for to what its person has played of it.
pub fn note_game_time(app: &App, user: i64, item: i64, seconds: i64) -> Result<(), Fail> {
    app.db()?
        .lock()
        .execute(
            "UPDATE wittyplay_game_meta SET seconds = seconds + ? WHERE user_id = ? AND item_id = ?",
            params![seconds.max(0), user, item],
        )
        .map(|_| ())
        .map_err(fail)
}

/// Keeps one column of a person's data about a game (`favourite`, `note` or `cheats`).
pub fn set_game_meta_column(app: &App, user: i64, item: i64, column: &str, v: &dyn rusqlite::ToSql) -> Result<(), Fail> {
    if !matches!(column, "favourite" | "note" | "cheats") {
        return Err(Fail::new(500, "PLAY500", "not a column of a game's own data"));
    }
    app.db()?
        .lock()
        .execute(
            &format!(
                "INSERT INTO wittyplay_game_meta(user_id, item_id, {column}) VALUES(?,?,?) ON CONFLICT(user_id, item_id) DO UPDATE SET {column} = excluded.{column}"
            ),
            params![user, item, v],
        )
        .map(|_| ())
        .map_err(fail)
}

/// A person's most recently played games, or their favourites, newest first (or those played most,
/// with `most_played`). Whether they can still see each one is the caller's to check.
pub fn game_list(app: &App, user: i64, favourites: bool, most_played: bool, limit: i64) -> Result<Vec<GameListEntry>, Fail> {
    let mut q = "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND last_played > 0 ORDER BY last_played DESC, item_id DESC LIMIT ?";
    if favourites {
        q = "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND favourite != 0 ORDER BY last_played DESC, item_id DESC LIMIT ?";
    } else if most_played {
        q = "SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ? AND plays > 0 ORDER BY plays DESC, last_played DESC LIMIT ?";
    }
    let db = app.db()?;
    let c = db.lock();
    let mut st = c.prepare(q).map_err(fail)?;
    st.query_map(params![user, limit], |r| {
        Ok(GameListEntry { item_id: r.get(0)?, favourite: r.get::<_, i64>(1)? != 0, plays: r.get(2)?, last_played: r.get(3)? })
    })
    .and_then(|r| r.collect())
    .map_err(fail)
}
