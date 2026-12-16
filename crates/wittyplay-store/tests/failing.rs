// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A failing migration. Its own test program: the migrations registered are shared by every test in one.
use wittyplay_store::{Db, Migration, register};

#[test]
fn a_failing_migration_names_its_version() {
    register([Migration { version: 9100, sql: "THIS IS NOT SQL" }]);
    let dir = tempfile::tempdir().unwrap();
    let err = Db::open(dir.path()).err().expect("must fail").to_string();
    assert!(err.contains("migration 9100"), "{err}");
}
