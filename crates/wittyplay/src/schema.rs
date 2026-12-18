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

/// Go's api/schema.go version 3: each person's game settings and what they keep about each game,
/// the cores' options, their bezels and patches, and what they show friends.
const PERSON: Migration = Migration {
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

/// Go's api/schema.go version 9: gamepad buttons saved by model name, which nothing reads any more.
const DROP_PAD_NAMES: Migration = Migration { version: 9, sql: "DELETE FROM wittyplay_controls WHERE kind = 'gamepad';" };

/// Registers every migration, once, before the database is first opened.
pub fn register_all() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| register([CONFIG, CONTROLS, PERSON, DROP_PAD_NAMES]));
}
