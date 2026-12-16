// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's own database (module API 5 and on): a SQLite file in the module's own folder, with migrations
//! WittyPlay owns. It refers to the server's item and user ids as they are.
//!
//! The file name, the tables and the columns are the ones the Go version made, so a database it made opens
//! as it is.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};

/// The database's name in the module's folder.
pub const FILE: &str = "wittyplay.db";

/// One step of the schema, applied once, in order of version.
#[derive(Debug, Clone)]
pub struct Migration {
    /// The step's number. A database that's at this version or later skips it.
    pub version: i64,
    /// The SQL to run; it may hold several statements.
    pub sql: &'static str,
}

/// Why the store couldn't be opened or changed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No folder was given.
    #[error("store: no folder of its own (the data permission)")]
    NoFolder,
    /// A migration failed.
    #[error("store: migration {version}: {source}")]
    Migration {
        /// Which one.
        version: i64,
        /// What went wrong.
        source: rusqlite::Error,
    },
    /// The folder couldn't be made.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The database said no.
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}

static MIGRATIONS: Mutex<Vec<Migration>> = Mutex::new(Vec::new());

/// Adds migrations; each part of WittyPlay that keeps data registers its own, before the store is opened.
pub fn register(ms: impl IntoIterator<Item = Migration>) {
    MIGRATIONS.lock().unwrap_or_else(PoisonError::into_inner).extend(ms);
}

/// WittyPlay's database. It has one connection, as the Go one had, kept behind a lock.
pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Db {
    /// Opens (or makes) the database in `dir` and brings its schema up to date.
    pub fn open(dir: &Path) -> Result<Db, Error> {
        if dir.as_os_str().is_empty() {
            return Err(Error::NoFolder);
        }
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Only a folder this call just made is tightened; one that was already there is left as it was.
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).ok();
        }
        let path = dir.join(FILE);
        let conn = Connection::open(&path)?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Db { conn: Mutex::new(conn), path };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), Error> {
        let mut conn = self.lock();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
        let mut ms = MIGRATIONS.lock().unwrap_or_else(PoisonError::into_inner).clone();
        ms.sort_by_key(|m| m.version);
        let mut have = version_of(&conn);
        for m in ms {
            if m.version <= have {
                continue;
            }
            let tx = conn.transaction()?;
            tx.execute_batch(m.sql).map_err(|source| Error::Migration { version: m.version, source })?;
            tx.execute(
                "INSERT INTO store_meta (key, value) VALUES ('version', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![m.version.to_string()],
            )?;
            tx.commit()?;
            have = m.version;
        }
        Ok(())
    }

    /// The connection, for queries. Hold it only as long as one query needs.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the database file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The schema's version now.
    pub fn version(&self) -> i64 {
        version_of(&self.lock())
    }

    /// Reads a little of the store's own bookkeeping: `""` if the key isn't there.
    pub fn meta(&self, key: &str) -> String {
        self.lock()
            .query_row("SELECT value FROM store_meta WHERE key = ?", params![key], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Writes a little of the store's own bookkeeping.
    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), Error> {
        self.lock().execute(
            "INSERT INTO store_meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

fn version_of(conn: &Connection) -> i64 {
    conn.query_row("SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'version'", [], |r| r.get(0)).unwrap_or(0)
}
