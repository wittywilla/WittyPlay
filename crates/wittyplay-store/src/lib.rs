// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's own database: one SQLite file in the module's own folder. It refers to the server's item and
//! person ids as they are, and to none of the server's tables.
//!
//! The schema is a list of steps, given when the database is opened. SQLite's own `user_version` counts the
//! steps a file has had, so a later step runs once on every database made before it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;

/// The database's name in the module's folder.
pub const FILE: &str = "play.db";

/// Why the database couldn't be opened.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No folder was given.
    #[error("the database has no folder (the data permission)")]
    NoFolder,
    /// A step of the schema failed.
    #[error("the database's schema, step {step}: {source}")]
    Schema {
        /// Which one, counted from 1.
        step: usize,
        /// What went wrong.
        source: rusqlite::Error,
    },
    /// The file was made by a newer WittyPlay, whose tables this one doesn't know.
    #[error("the database is from a newer WittyPlay (step {have}; this one knows {known})")]
    Newer {
        /// The steps the file has had.
        have: usize,
        /// The steps this WittyPlay knows.
        known: usize,
    },
    /// The folder couldn't be made.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The database said no.
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}

/// The open database: one connection behind a lock.
pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Db {
    /// Opens (or makes) the database in `dir`, and runs the `steps` of the schema it hasn't had. Each step is
    /// one transaction, so a step that fails leaves the file as it was.
    pub fn open(dir: &Path, steps: &[&str]) -> Result<Db, Error> {
        if dir.as_os_str().is_empty() {
            return Err(Error::NoFolder);
        }
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The folder holds what people play and keep, so only the server's own account reads it. A folder
            // this account doesn't own (a mounted one) can't be tightened, and still works.
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let path = dir.join(FILE);
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let have = conn.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? as usize;
        if have > steps.len() {
            return Err(Error::Newer { have, known: steps.len() });
        }
        for (i, sql) in steps.iter().enumerate().skip(have) {
            let step = i + 1;
            let tx = conn.transaction()?;
            tx.execute_batch(sql).map_err(|source| Error::Schema { step, source })?;
            tx.pragma_update(None, "user_version", step as u32)?;
            tx.commit()?;
        }
        Ok(Db { conn: Mutex::new(conn), path })
    }

    /// The connection, for queries. Hold it only as long as one query needs.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the database file is.
    pub fn path(&self) -> &Path {
        &self.path
    }
}
