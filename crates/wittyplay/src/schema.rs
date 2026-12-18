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

/// Go's api/schema.go version 2 (the cores group): custom cores and their versions, custom consoles,
/// which core a game uses, and how each core has played each game.
const CORES: Migration = Migration {
    version: 2,
    sql: "CREATE TABLE IF NOT EXISTS custom_cores (\n  id TEXT PRIMARY KEY, name TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', sha256 TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,\n  license TEXT NOT NULL DEFAULT '', license_source TEXT NOT NULL DEFAULT '', non_commercial INTEGER NOT NULL DEFAULT 0,\n  consoles TEXT NOT NULL DEFAULT '[]', note TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', source_url TEXT NOT NULL DEFAULT '',\n  added_by TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, report TEXT NOT NULL DEFAULT '{}', system_files TEXT NOT NULL DEFAULT '[]');\nCREATE TABLE IF NOT EXISTS custom_core_versions (\n  core_id TEXT NOT NULL, sha256 TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL,\n  PRIMARY KEY(core_id, sha256));\nCREATE TABLE IF NOT EXISTS custom_consoles (\n  id TEXT PRIMARY KEY, data TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '[]', cores TEXT NOT NULL DEFAULT '[]',\n  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);\nCREATE TABLE IF NOT EXISTS game_core_choice (item_id INTEGER PRIMARY KEY, core_id TEXT NOT NULL);\nCREATE TABLE IF NOT EXISTS game_core_plays (\n  core_id TEXT NOT NULL, item_id INTEGER NOT NULL,\n  starts INTEGER NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, seconds REAL NOT NULL DEFAULT 0,\n  last_error TEXT NOT NULL DEFAULT '', last_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(core_id, item_id));",
};

/// Registers every migration, once, before the database is first opened.
pub fn register_all() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| register([CORES, CONFIG]));
}
