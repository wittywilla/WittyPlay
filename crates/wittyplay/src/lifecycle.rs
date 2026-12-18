// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server tells the module while it runs (Go's api/lifecycle.go and api/sessions.go's event handler): an
//! account that goes takes its game data with it (`user.deleted`), and a game the server ended is stopped
//! (`session.stopped`).

use crate::app::App;
use crate::play::live::Stopped;
use serde_json::Value;

/// The tables with a person's own rows, which go when the account goes (Go's `perUser`).
pub const PER_USER: &[&str] = &[
    "wittyplay_controls",
    "wittyplay_profiles",
    "wittyplay_backgrounds",
    "wittyplay_settings",
    "wittyplay_game_meta",
    "wittyplay_bezels",
    "wittyplay_patches",
    "wittyplay_presence",
];

/// Removes what the module keeps of an account that has gone: its rows, its picture, bezels and patches, and
/// what it was to its friends (Go's `forget`).
pub fn forget(app: &App, user: i64) {
    if let Ok(db) = app.db() {
        let c = db.lock();
        for t in PER_USER {
            // A table another part hasn't made yet has nothing to forget.
            let _ = c.execute(&format!("DELETE FROM \"{t}\" WHERE user_id = ?"), [user]);
        }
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
    if let Some(dir) = &app.dir {
        let _ = std::fs::remove_file(dir.join("backgrounds").join(format!("u{user}.jpg")));
        let _ = std::fs::remove_dir_all(dir.join("bezels").join(format!("u{user}")));
        // The patch rows went with the person's rows; the files go too.
        if let Ok(rd) = std::fs::read_dir(dir.join("saves").join(format!("u{user}"))) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with('i') {
                    let _ = std::fs::remove_dir_all(e.path().join("patches"));
                }
            }
        }
    }
    tracing::info!(cat = "games", user, "an account's game data went with it");
}

/// An account that goes: `user.deleted`.
pub fn user_deleted(app: &App, data: &Value) {
    if let Some(user) = data.get("user").and_then(Value::as_i64).filter(|u| *u > 0) {
        forget(app, user);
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
