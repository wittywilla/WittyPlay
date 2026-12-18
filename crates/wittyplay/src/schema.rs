// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's tables. The versions are the Go module's, so a database it left behind opens as it
//! is: a game's saves, profiles and settings are kept. Each route group that keeps data adds its
//! migration here, with the Go version number and SQL.

use std::sync::Once;
use wittyplay_store::{Migration, register};

/// Go's api/config.go: values the module keeps for itself.
const CONFIG: Migration = Migration {
    version: 4,
    sql: "CREATE TABLE IF NOT EXISTS wittyplay_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);",
};

/// Registers every migration, once, before the database is first opened.
pub fn register_all() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| register([CONFIG]));
}
