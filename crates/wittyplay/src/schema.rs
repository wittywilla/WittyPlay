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

/// Go's api/schema.go version 1: a person's layouts, controller profiles and controller screen picture.
const CONTROLS: Migration = Migration {
    version: 1,
    sql: "
CREATE TABLE IF NOT EXISTS wittyplay_controls (
  user_id INTEGER NOT NULL, console TEXT NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(user_id, console, kind, key));
CREATE TABLE IF NOT EXISTS wittyplay_profiles (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, controller TEXT NOT NULL, console TEXT NOT NULL,
  game_id INTEGER NOT NULL, raw INTEGER NOT NULL, active INTEGER NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS idx_wittyplay_profiles_user ON wittyplay_profiles(user_id);
CREATE TABLE IF NOT EXISTS wittyplay_backgrounds (
  user_id INTEGER PRIMARY KEY,
  version INTEGER NOT NULL, fit TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, dim INTEGER NOT NULL);",
};

/// Go's api/schema.go version 2 (the cores group): custom cores and their versions, custom consoles,
/// which core a game uses, and how each core has played each game.
const CORES: Migration = Migration {
    version: 2,
    sql: "CREATE TABLE IF NOT EXISTS custom_cores (\n  id TEXT PRIMARY KEY, name TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', sha256 TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,\n  license TEXT NOT NULL DEFAULT '', license_source TEXT NOT NULL DEFAULT '', non_commercial INTEGER NOT NULL DEFAULT 0,\n  consoles TEXT NOT NULL DEFAULT '[]', note TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', source_url TEXT NOT NULL DEFAULT '',\n  added_by TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, report TEXT NOT NULL DEFAULT '{}', system_files TEXT NOT NULL DEFAULT '[]');\nCREATE TABLE IF NOT EXISTS custom_core_versions (\n  core_id TEXT NOT NULL, sha256 TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL,\n  PRIMARY KEY(core_id, sha256));\nCREATE TABLE IF NOT EXISTS custom_consoles (\n  id TEXT PRIMARY KEY, data TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '[]', cores TEXT NOT NULL DEFAULT '[]',\n  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);\nCREATE TABLE IF NOT EXISTS game_core_choice (item_id INTEGER PRIMARY KEY, core_id TEXT NOT NULL);\nCREATE TABLE IF NOT EXISTS game_core_plays (\n  core_id TEXT NOT NULL, item_id INTEGER NOT NULL,\n  starts INTEGER NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, seconds REAL NOT NULL DEFAULT 0,\n  last_error TEXT NOT NULL DEFAULT '', last_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(core_id, item_id));",
};

/// Go's api/schema.go, version 3: each person's game settings and what they keep about each game, the cores'
/// options, their own bezels and patches, and what they show friends. The play routes read
/// `wittyplay_game_meta` (a play is counted when a game starts), `wittyplay_presence` and
/// `wittyplay_kids_friends`. The whole version is kept as it was, so the same version registered by another
/// route group is the same SQL.
const PEOPLE: Migration = Migration {
    version: 3,
    sql: "
CREATE TABLE IF NOT EXISTS wittyplay_settings (
  user_id INTEGER NOT NULL, console TEXT NOT NULL, item_id INTEGER NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(user_id, console, item_id));
CREATE TABLE IF NOT EXISTS wittyplay_game_meta (
  user_id INTEGER NOT NULL, item_id INTEGER NOT NULL,
  favourite INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '',
  plays INTEGER NOT NULL DEFAULT 0, last_played INTEGER NOT NULL DEFAULT 0,
  cheats TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(user_id, item_id));
CREATE INDEX IF NOT EXISTS idx_wittyplay_meta_recent ON wittyplay_game_meta(user_id, last_played);
CREATE TABLE IF NOT EXISTS wittyplay_core_options (
  core TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS wittyplay_bezels (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL,
  name TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, size INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS idx_wittyplay_bezels_user ON wittyplay_bezels(user_id);
CREATE TABLE IF NOT EXISTS wittyplay_patches (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, item_id INTEGER NOT NULL,
  name TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL, enabled INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS idx_wittyplay_patches_game ON wittyplay_patches(user_id, item_id);
CREATE TABLE IF NOT EXISTS wittyplay_presence (
  user_id INTEGER PRIMARY KEY, share INTEGER NOT NULL, online INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS wittyplay_kids_friends (
  kid_id INTEGER NOT NULL, friend_id INTEGER NOT NULL,
  PRIMARY KEY(kid_id, friend_id)) WITHOUT ROWID;",
};

/// Go's api/wittyplay_sidecar.go, version 7: what each scan found of a game's own `.wittyplay`.
const SIDECARS: Migration = Migration {
    version: 7,
    sql: "
CREATE TABLE IF NOT EXISTS wittyplay_sidecars (
  item_id INTEGER PRIMARY KEY, path TEXT NOT NULL DEFAULT '', verdict TEXT NOT NULL DEFAULT '',
  problem TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL DEFAULT 0);",
};

/// Go's api/schema.go version 9: gamepad buttons saved by model name, which nothing reads any more.
const DROP_PAD_NAMES: Migration = Migration { version: 9, sql: "DELETE FROM wittyplay_controls WHERE kind = 'gamepad';" };

/// Registers every migration, once, before the database is first opened.
pub fn register_all() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| register([CONTROLS, CORES, PEOPLE, CONFIG, SIDECARS, DROP_PAD_NAMES]));
}
