// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server tells the module while it runs: an
//! account that goes takes its game data with it (`user.deleted`), and a game the server ended is stopped
//! (`session.stopped`).

use crate::app::App;
use crate::play::live::Stopped;
use serde_json::Value;

/// Removes what the module keeps of an account that has gone: its rows, its picture, bezels and patches, and
/// what it was to its friends.
pub fn forget(app: &App, user: i64) {
    if let Ok(db) = app.db() {
        let c = db.lock();
        for t in crate::schema::PER_USER {
            // A table another part hasn't made yet has nothing to forget.
            let _ = c.execute(&format!("DELETE FROM \"{t}\" WHERE user_id = ?"), [user]);
        }
        let _ = c.execute("DELETE FROM wittyplay_people WHERE id = ?", [user]);
    }
    crate::api::online::forget(app, user);
    // What the person set for each standalone emulator, and the folders they kept for them.
    if let Ok(d) = app.play.docker(app) {
        if let Err(e) = d.store.forget_user(user) {
            tracing::warn!(cat = "games", user, err = %e, "an account's emulator settings couldn't be removed");
        }
        if let Some(dir) = d.data_dir() {
            let _ = std::fs::remove_dir_all(dir.join("docker").join("saves").join(user.to_string()));
        }
    }
    crate::api::background::forget_user(app, user);
    crate::api::bezels::forget_user(app, user);
    crate::api::patches::forget_user(app, user);
    tracing::info!(cat = "games", user, "an account's game data went with it");
}

/// An account that goes: `user.deleted`.
pub fn user_deleted(app: &App, data: &Value) {
    if let Some(user) = data.get("user").and_then(Value::as_str).and_then(|id| app.known_person(id)) {
        forget(app, user);
    }
}

/// An item that goes: `library.item.removed`. The copy of its game goes with it.
pub fn item_removed(app: &App, data: &Value) {
    if let Some(item) = data.get("item").and_then(Value::as_str)
        && let Ok(f) = app.play.fetched(app)
    {
        f.forget_item(item);
    }
}

/// A library that goes: `library.removed`. The copies of its games go with it.
pub fn library_removed(app: &App, data: &Value) {
    if let Some(library) = data.get("library").and_then(Value::as_str).and_then(|l| l.parse().ok())
        && let Ok(f) = app.play.fetched(app)
    {
        f.forget_library(library);
    }
}

/// The server ended a game's session: its person signed out or went, their time ran out, or games were turned
/// off for them (`session.stopped`, reason `screen-time`, `kind-off`, `signed-out` or `server`). The server has
/// already let the session go: the game is stopped here, and the reason said in words.
pub fn session_stopped(app: &App, data: &Value) -> Option<Stopped> {
    let id = data.get("session").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let reason = data.get("reason").and_then(Value::as_str).unwrap_or("");
    app.play.live.server_stopped(id, reason)
}
