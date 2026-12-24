// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's tables. A change to a table that has been released is a new step at the end of [`STEPS`];
//! a step that has been released is never edited.

/// The steps that make the database, in order: the scan's tables, then the module's own.
pub const STEPS: &[&str] = &[wittyplay_scan::store::SCHEMA, TABLES, PLAY_TIME];

/// How long a person has played each game, in seconds.
const PLAY_TIME: &str = "ALTER TABLE wittyplay_game_meta ADD COLUMN seconds INTEGER NOT NULL DEFAULT 0;";

const TABLES: &str = "
-- What the module keeps for itself.
CREATE TABLE wittyplay_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);

-- The people of the server this module has met. The server's id is any text of up to 128 characters; `id` is this
-- module's own number for it, which the other tables and the folders of saves go by. A number is never used again.
CREATE TABLE wittyplay_people (id INTEGER PRIMARY KEY AUTOINCREMENT, person TEXT NOT NULL UNIQUE);

-- Controls, controller profiles and the controller screen's background.
CREATE TABLE wittyplay_controls (
  user_id INTEGER NOT NULL, console TEXT NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(user_id, console, kind, key));
CREATE TABLE wittyplay_profiles (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, controller TEXT NOT NULL, console TEXT NOT NULL,
  game_id INTEGER NOT NULL, raw INTEGER NOT NULL, active INTEGER NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE INDEX idx_wittyplay_profiles_user ON wittyplay_profiles(user_id);
CREATE TABLE wittyplay_backgrounds (
  user_id INTEGER PRIMARY KEY,
  version INTEGER NOT NULL, fit TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, dim INTEGER NOT NULL);

-- Custom cores and consoles, which core a game uses, and how each core played.
CREATE TABLE custom_cores (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', sha256 TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,
  license TEXT NOT NULL DEFAULT '', license_source TEXT NOT NULL DEFAULT '', non_commercial INTEGER NOT NULL DEFAULT 0,
  consoles TEXT NOT NULL DEFAULT '[]', note TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', source_url TEXT NOT NULL DEFAULT '',
  added_by TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, report TEXT NOT NULL DEFAULT '{}', system_files TEXT NOT NULL DEFAULT '[]');
CREATE TABLE custom_core_versions (
  core_id TEXT NOT NULL, sha256 TEXT NOT NULL, version TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL,
  PRIMARY KEY(core_id, sha256));
CREATE TABLE custom_consoles (
  id TEXT PRIMARY KEY, data TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '[]', cores TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE game_core_choice (item_id INTEGER PRIMARY KEY, core_id TEXT NOT NULL);
CREATE TABLE game_core_plays (
  core_id TEXT NOT NULL, item_id INTEGER NOT NULL,
  starts INTEGER NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, seconds REAL NOT NULL DEFAULT 0,
  last_error TEXT NOT NULL DEFAULT '', last_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(core_id, item_id));

-- Each person's game settings, what they keep about each game, bezels, patches and what they show friends.
CREATE TABLE wittyplay_settings (
  user_id INTEGER NOT NULL, console TEXT NOT NULL, item_id INTEGER NOT NULL,
  data TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(user_id, console, item_id));
CREATE TABLE wittyplay_game_meta (
  user_id INTEGER NOT NULL, item_id INTEGER NOT NULL,
  favourite INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '',
  plays INTEGER NOT NULL DEFAULT 0, last_played INTEGER NOT NULL DEFAULT 0,
  cheats TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(user_id, item_id));
CREATE INDEX idx_wittyplay_meta_recent ON wittyplay_game_meta(user_id, last_played);
CREATE TABLE wittyplay_core_options (
  core TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE wittyplay_bezels (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL,
  name TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, size INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX idx_wittyplay_bezels_user ON wittyplay_bezels(user_id);
CREATE TABLE wittyplay_patches (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, item_id INTEGER NOT NULL,
  name TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL, enabled INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX idx_wittyplay_patches_game ON wittyplay_patches(user_id, item_id);
CREATE TABLE wittyplay_presence (
  user_id INTEGER PRIMARY KEY, share INTEGER NOT NULL, online INTEGER NOT NULL DEFAULT 1);
CREATE TABLE wittyplay_kids_friends (
  kid_id INTEGER NOT NULL, friend_id INTEGER NOT NULL,
  PRIMARY KEY(kid_id, friend_id)) WITHOUT ROWID;

-- What is found out about games, the logos and the console photos.
CREATE TABLE wittyplay_game_details (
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
CREATE INDEX wittyplay_game_details_queue ON wittyplay_game_details(status, next_try);
CREATE INDEX wittyplay_game_details_art ON wittyplay_game_details(art_wanted, art_next);
CREATE TABLE wittyplay_game_answers (
  item_id INTEGER NOT NULL, source TEXT NOT NULL, source_id TEXT NOT NULL DEFAULT '', method TEXT NOT NULL DEFAULT '',
  confidence INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL DEFAULT '', fetched_at INTEGER NOT NULL,
  PRIMARY KEY(item_id, source));
CREATE TABLE wittyplay_game_pictures (
  item_id INTEGER NOT NULL, source TEXT NOT NULL, look TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY(item_id, source)) WITHOUT ROWID;
CREATE TABLE wittyplay_logos (
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, key TEXT NOT NULL, name TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending', source TEXT NOT NULL DEFAULT '', source_id TEXT NOT NULL DEFAULT '',
  source_url TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', file TEXT NOT NULL DEFAULT '', opaque INTEGER NOT NULL DEFAULT 0,
  version INTEGER NOT NULL DEFAULT 0, tried_at INTEGER NOT NULL DEFAULT 0,
  UNIQUE(kind, key));
CREATE TABLE wittyplay_console_photos (
  console TEXT PRIMARY KEY, none INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL DEFAULT 0, file TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '', page_url TEXT NOT NULL DEFAULT '');

-- What each scan found of a game's own .wittyplay file, with its controls, so a game starts without reading it again.
CREATE TABLE wittyplay_sidecars (
  item_id INTEGER PRIMARY KEY, path TEXT NOT NULL DEFAULT '', verdict TEXT NOT NULL DEFAULT '',
  problem TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL DEFAULT 0, controls TEXT NOT NULL DEFAULT '');

-- The files WittyPlay wrote beside games, which are the only ones it may replace.
CREATE TABLE wittyplay_beside (
  item_id INTEGER NOT NULL, name TEXT NOT NULL, library_id INTEGER NOT NULL, folder TEXT NOT NULL,
  PRIMARY KEY(item_id, name)) WITHOUT ROWID;
CREATE INDEX wittyplay_beside_folder ON wittyplay_beside(library_id, folder, name);
CREATE TABLE wittyplay_beside_has (
  item_id INTEGER PRIMARY KEY, wittyplay INTEGER NOT NULL DEFAULT 0, standard INTEGER NOT NULL DEFAULT 0);

-- What each folder's shared gamelist.xml says, an entry for each game.
CREATE TABLE wittyplay_gamelists (
  library_id INTEGER NOT NULL, folder TEXT NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(library_id, folder)) WITHOUT ROWID;
CREATE TABLE wittyplay_gamelist_games (
  library_id INTEGER NOT NULL, path TEXT NOT NULL COLLATE NOCASE, folder TEXT NOT NULL, entry TEXT NOT NULL,
  PRIMARY KEY(library_id, path)) WITHOUT ROWID;
CREATE INDEX wittyplay_gamelist_folder ON wittyplay_gamelist_games(library_id, folder);

-- The games index: what a listing sorts, filters and searches by. It is made again from the host.
CREATE TABLE wittyplay_game_index (
  item_id INTEGER PRIMARY KEY, library_id INTEGER NOT NULL, console TEXT NOT NULL DEFAULT '',
  title_key TEXT NOT NULL DEFAULT '', names TEXT NOT NULL DEFAULT '', genre_key TEXT NOT NULL DEFAULT '',
  genres TEXT NOT NULL DEFAULT '', collections TEXT NOT NULL DEFAULT '',
  year INTEGER, score REAL, added INTEGER, poster INTEGER NOT NULL DEFAULT 0, shape TEXT NOT NULL);
CREATE INDEX wittyplay_game_index_title ON wittyplay_game_index(library_id, title_key, item_id);
CREATE INDEX wittyplay_game_index_console ON wittyplay_game_index(library_id, console, title_key, item_id);
";

/// The tables with a person's own rows (`user_id`), which go when the account goes.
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

#[cfg(test)]
mod tests {
    use super::{PER_USER, STEPS};
    use std::collections::BTreeSet;
    use wittyplay_store::Db;

    /// Every table with a person's rows is one that is emptied when the person goes: a new table can't be
    /// left out of the list.
    #[test]
    fn every_table_with_a_person_is_emptied_when_they_go() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path(), STEPS).unwrap();
        let c = db.lock();
        let tables: BTreeSet<String> = c
            .prepare(
                "SELECT m.name FROM sqlite_master m JOIN pragma_table_info(m.name) p
                 WHERE m.type = 'table' AND p.name = 'user_id'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(tables, PER_USER.iter().map(ToString::to_string).collect());
    }
}
