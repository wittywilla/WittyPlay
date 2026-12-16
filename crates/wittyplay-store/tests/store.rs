// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The store opens, migrates, and reads what the Go version wrote.

use wittyplay_store::{Db, FILE, Migration, register};

const CONTROLS: &str = "CREATE TABLE IF NOT EXISTS wittyplay_controls (user_id INTEGER NOT NULL, console TEXT NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL, data TEXT NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY(user_id, console, kind, key))";

#[test]
fn migrate_and_import() {
    register([Migration { version: 9001, sql: CONTROLS }]);
    let dir = tempfile::tempdir().unwrap();
    let d = Db::open(dir.path()).unwrap();
    assert!(d.version() >= 9001, "version {}", d.version());
    drop(d);
    // Reopened: the schema isn't run again.
    let d2 = Db::open(dir.path()).unwrap();
    assert!(d2.version() >= 9001);
    drop(d2);
    assert!(Db::open(std::path::Path::new("")).is_err(), "no folder was taken");
}

/// A database made by the Go version (modernc's SQLite, with the same migration) opens, keeps its rows and
/// meta, and takes a later migration.
#[test]
fn a_database_made_by_the_go_version_opens() {
    register([
        Migration { version: 9001, sql: CONTROLS },
        Migration { version: 9002, sql: "CREATE TABLE IF NOT EXISTS later (x INTEGER)" },
    ]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/go-made.db"), dir.path().join(FILE)).unwrap();
    let d = Db::open(dir.path()).unwrap();
    assert!(d.version() >= 9002);
    assert_eq!(d.meta("hello"), "from go");
    assert_eq!(d.meta("absent"), "");
    let (user, data): (i64, String) = d
        .lock()
        .query_row("SELECT user_id, data FROM wittyplay_controls WHERE console = 'nes'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((user, data.as_str()), (7, r#"{"a":1}"#));
    d.set_meta("hello", "from rust").unwrap();
    assert_eq!(d.meta("hello"), "from rust");
}
