// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The database is made once, keeps its rows, takes later steps, and says plainly why it can't open.

use wittyplay_store::{Db, Error};

const FIRST: &str = "CREATE TABLE notes (id INTEGER PRIMARY KEY, words TEXT NOT NULL)";
const SECOND: &str = "ALTER TABLE notes ADD COLUMN stars INTEGER NOT NULL DEFAULT 3";

#[test]
fn rows_stay_and_a_later_step_runs_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path(), &[FIRST]).unwrap();
    db.lock().execute("INSERT INTO notes(words) VALUES ('kept')", []).unwrap();
    drop(db);
    // Neither step could run twice: the table and the column would already be there.
    for _ in 0..2 {
        let db = Db::open(dir.path(), &[FIRST, SECOND]).unwrap();
        let row: (String, i64) = db.lock().query_row("SELECT words, stars FROM notes", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(row, ("kept".to_string(), 3));
    }
}

#[test]
fn a_step_that_fails_is_named_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let half = "CREATE TABLE half (x INTEGER); THIS IS NOT SQL";
    let err = Db::open(dir.path(), &[FIRST, half]).err().expect("must fail");
    assert!(matches!(err, Error::Schema { step: 2, .. }), "{err}");
    // The first step is kept, the failed one left nothing behind.
    let db = Db::open(dir.path(), &[FIRST, "CREATE TABLE half (y INTEGER)"]).unwrap();
    db.lock().execute("INSERT INTO half(y) VALUES (1)", []).unwrap();
}

#[test]
fn a_newer_database_and_no_folder_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    drop(Db::open(dir.path(), &[FIRST, SECOND]).unwrap());
    let err = Db::open(dir.path(), &[FIRST]).err().expect("must fail");
    assert!(matches!(err, Error::Newer { have: 2, known: 1 }), "{err}");
    assert!(matches!(Db::open(std::path::Path::new(""), &[FIRST]), Err(Error::NoFolder)));
}
