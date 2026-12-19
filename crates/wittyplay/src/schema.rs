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

/// Go's api/schema.go, version 1: controls, controller profiles and the controller screen's background.
const CONTROLS: Migration = Migration {
    version: 1,
    sql: r#"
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
  version INTEGER NOT NULL, fit TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, dim INTEGER NOT NULL);"#,
};

/// Go's api/schema.go, version 2: custom cores and consoles, which core a game uses, and how each core played.
const CORES: Migration = Migration {
    version: 2,
    sql: r#"
CREATE TABLE IF NOT EXISTS custom_cores (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', sha256 TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,
  license TEXT NOT NULL DEFAULT '', license_source TEXT NOT NULL DEFAULT '', non_commercial INTEGER NOT NULL DEFAULT 0,
  consoles TEXT NOT NULL DEFAULT '[]', note TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', source_url TEXT NOT NULL DEFAULT '',
  added_by TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, report TEXT NOT NULL DEFAULT '{}', system_files TEXT NOT NULL DEFAULT '[]');
CREATE TABLE IF NOT EXISTS custom_core_versions (
  core_id TEXT NOT NULL, sha256 TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL,
  PRIMARY KEY(core_id, sha256));
CREATE TABLE IF NOT EXISTS custom_consoles (
  id TEXT PRIMARY KEY, data TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '[]', cores TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS game_core_choice (item_id INTEGER PRIMARY KEY, core_id TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS game_core_plays (
  core_id TEXT NOT NULL, item_id INTEGER NOT NULL,
  starts INTEGER NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, seconds REAL NOT NULL DEFAULT 0,
  last_error TEXT NOT NULL DEFAULT '', last_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(core_id, item_id));"#,
};

/// Go's api/schema.go, version 3: each person's game settings, what they keep about each game, bezels, patches and what they show friends.
const PERSONAL: Migration = Migration {
    version: 3,
    sql: r#"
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
  PRIMARY KEY(kid_id, friend_id)) WITHOUT ROWID;"#,
};

/// Go's api/gamedetails_store.go, version 6: what is found out about games, the logos and the console photos.
const GAME_DETAILS: Migration = Migration {
    version: 6,
    sql: r#"
CREATE TABLE IF NOT EXISTS wittyplay_game_details (
  item_id INTEGER PRIMARY KEY, library_id INTEGER NOT NULL DEFAULT 0, console TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '', files TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'pending', next_try INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0,
  locked INTEGER NOT NULL DEFAULT 0, edited TEXT NOT NULL DEFAULT '', applied TEXT NOT NULL DEFAULT '',
  file_size INTEGER NOT NULL DEFAULT -1, file_mtime INTEGER NOT NULL DEFAULT -1, crcs TEXT NOT NULL DEFAULT '', crc_size INTEGER NOT NULL DEFAULT 0,
  alt_crcs TEXT NOT NULL DEFAULT '', serial TEXT NOT NULL DEFAULT '', header_title TEXT NOT NULL DEFAULT '', entry_name TEXT NOT NULL DEFAULT '',
  chosen_entry TEXT NOT NULL DEFAULT '', query_title TEXT NOT NULL DEFAULT '', tags TEXT NOT NULL DEFAULT '',
  match_source TEXT NOT NULL DEFAULT '', match_id TEXT NOT NULL DEFAULT '', match_method TEXT NOT NULL DEFAULT '', confidence INTEGER NOT NULL DEFAULT 0,
  released TEXT NOT NULL DEFAULT '', developer TEXT NOT NULL DEFAULT '', publisher TEXT NOT NULL DEFAULT '', franchise TEXT NOT NULL DEFAULT '',
  players INTEGER NOT NULL DEFAULT 0, scores TEXT NOT NULL DEFAULT '', ages TEXT NOT NULL DEFAULT '', art TEXT NOT NULL DEFAULT '', credits TEXT NOT NULL DEFAULT '',
  poster_refs TEXT NOT NULL DEFAULT '', backdrop_refs TEXT NOT NULL DEFAULT '', poster_ref TEXT NOT NULL DEFAULT '', backdrop_ref TEXT NOT NULL DEFAULT '',
  poster_url TEXT NOT NULL DEFAULT '', backdrop_url TEXT NOT NULL DEFAULT '', has_overview INTEGER NOT NULL DEFAULT 0,
  art_wanted INTEGER NOT NULL DEFAULT 0, art_tries INTEGER NOT NULL DEFAULT 0, art_next INTEGER NOT NULL DEFAULT 0,
  fetched_at INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS wittyplay_game_details_queue ON wittyplay_game_details(status, next_try);
CREATE INDEX IF NOT EXISTS wittyplay_game_details_art ON wittyplay_game_details(art_wanted, art_next);
CREATE TABLE IF NOT EXISTS wittyplay_game_answers (
  item_id INTEGER NOT NULL, source TEXT NOT NULL, source_id TEXT NOT NULL DEFAULT '', method TEXT NOT NULL DEFAULT '',
  confidence INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL DEFAULT '', fetched_at INTEGER NOT NULL,
  PRIMARY KEY(item_id, source));
CREATE TABLE IF NOT EXISTS wittyplay_game_pictures (
  item_id INTEGER NOT NULL, source TEXT NOT NULL, look TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(item_id, source)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS wittyplay_logos (
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, key TEXT NOT NULL, name TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending', source TEXT NOT NULL DEFAULT '', source_id TEXT NOT NULL DEFAULT '',
  source_url TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', file TEXT NOT NULL DEFAULT '', opaque INTEGER NOT NULL DEFAULT 0,
  version INTEGER NOT NULL DEFAULT 0, tried_at INTEGER NOT NULL DEFAULT 0,
  UNIQUE(kind, key));
CREATE TABLE IF NOT EXISTS wittyplay_console_photos (
  console TEXT PRIMARY KEY, none INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL DEFAULT 0, file TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '', page_url TEXT NOT NULL DEFAULT '');"#,
};

/// Go's api/wittyplay_sidecar.go, version 7: what each scan found of a game's own `.wittyplay`.
const SIDECARS: Migration = Migration {
    version: 7,
    sql: "
CREATE TABLE IF NOT EXISTS wittyplay_sidecars (
  item_id INTEGER PRIMARY KEY, path TEXT NOT NULL DEFAULT '', verdict TEXT NOT NULL DEFAULT '',
  problem TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL DEFAULT 0);",
};

/// Go's api/schema.go, version 8: the old names of GameCube games become `gc`, once.
const GAMECUBE: Migration = Migration {
    version: 8,
    sql: r#"UPDATE OR IGNORE game_files SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM game_files WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE game_decisions SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM game_decisions WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE game_review SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM game_review WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE wittyplay_game_details SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM wittyplay_game_details WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE wittyplay_console_photos SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM wittyplay_console_photos WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE wittyplay_controls SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM wittyplay_controls WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE wittyplay_profiles SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM wittyplay_profiles WHERE console IN ('custom-gamecube', 'custom-ngc');
UPDATE OR IGNORE wittyplay_settings SET console = 'gc' WHERE console IN ('custom-gamecube', 'custom-ngc');
DELETE FROM wittyplay_settings WHERE console IN ('custom-gamecube', 'custom-ngc');
"#,
};

/// Go's api/schema.go, version 9: a gamepad's buttons saved by its model's name, which nothing reads.
const GAMEPADS: Migration = Migration { version: 9, sql: "DELETE FROM wittyplay_controls WHERE kind = 'gamepad';" };

/// Version 10: the games index, what a listing sorts, filters and searches by (see `gameindex`). It is rebuilt from the
/// host, so a table from before is no loss.
const GAME_INDEX: Migration = Migration {
    version: 10,
    sql: r#"
CREATE TABLE IF NOT EXISTS wittyplay_game_index (
  item_id INTEGER PRIMARY KEY, library_id INTEGER NOT NULL, console TEXT NOT NULL DEFAULT '',
  title_key TEXT NOT NULL DEFAULT '', names TEXT NOT NULL DEFAULT '', genre_key TEXT NOT NULL DEFAULT '',
  genres TEXT NOT NULL DEFAULT '', collections TEXT NOT NULL DEFAULT '',
  year INTEGER, score REAL, added INTEGER, poster INTEGER NOT NULL DEFAULT 0, shape TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS wittyplay_game_index_title ON wittyplay_game_index(library_id, title_key, item_id);"#,
};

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

/// Registers every migration, once, before the database is first opened. Version 5 is the scan's
/// (`wittyplay-scan`).
pub fn register_all() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        wittyplay_scan::store::register();
        register([CONTROLS, CORES, PERSONAL, CONFIG, GAME_DETAILS, SIDECARS, GAMECUBE, GAMEPADS, GAME_INDEX]);
    });
}
