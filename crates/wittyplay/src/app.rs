// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What every route shares: the data folder and the database, opened the first time a route needs
//! it. Each part of the module that keeps state of its own adds a field here.

use crate::web::Fail;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use wittyplay_store::Db;

/// What the routes share.
pub struct App {
    /// The module's data folder (`WITTY_DATA`), when the host gave one.
    pub dir: Option<PathBuf>,
    /// The administrator's settings, as last read from the server.
    pub settings: crate::settings::Settings,
    /// Options a test (or a host that knows better) sets before the first route runs.
    pub options: crate::engine::Options,
    pub(crate) engine: Mutex<Option<Arc<crate::engine::Engine>>>,
    /// Games being played, who joined them and what limits their connections.
    pub play: crate::play::Play,
    /// The conversion of a library to and from `.wittyplay` files that is running or ran last.
    pub convert: crate::api::convert::Converter,
    /// The scans of games libraries going on now.
    pub scans: crate::scans::Scans,
    /// What the scans going on have found so far.
    pub hooks: crate::scan_hooks::ScanHooks,
    /// The rows of long work in the server's Tasks.
    pub tasks: Arc<crate::tasks::Tasks>,
    /// What is known of the games in each games library, for listings (see `gameindex`).
    pub index: crate::gameindex::GameIndex,
    db: Mutex<Option<Arc<Db>>>,
    logos: std::sync::OnceLock<Arc<wittyplay_meta::logos::Logos>>,
    photos: Mutex<Option<Arc<dyn crate::api::library::photos::PhotoSource>>>,
    worker: std::sync::OnceLock<Arc<crate::worker::Worker>>,
    /// The server's rooms, once the module has a host.
    pub(crate) host_rooms: crate::custom::HostRoomsCell,
}

fn person_number(c: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<i64>> {
    use rusqlite::OptionalExtension as _;
    c.prepare_cached("SELECT id FROM wittyplay_people WHERE person = ?")?.query_row([id], |r| r.get(0)).optional()
}

impl App {
    /// An app over the data folder the host gave.
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            settings: Default::default(),
            options: Default::default(),
            engine: Mutex::new(None),
            play: Default::default(),
            convert: Default::default(),
            scans: Default::default(),
            hooks: Default::default(),
            tasks: Default::default(),
            index: Default::default(),
            db: Mutex::new(None),
            logos: Default::default(),
            photos: Mutex::new(None),
            worker: Default::default(),
            host_rooms: Default::default(),
        }
    }

    /// Where game runners start: the server's closed rooms. There is no other way to start one.
    pub fn rooms(&self) -> Option<Arc<dyn wittyplay_stream::room::Rooms>> {
        if let Some(r) = &self.options.rooms {
            return Some(r.clone());
        }
        self.host_rooms.get().map(|r| r.clone() as Arc<dyn wittyplay_stream::room::Rooms>)
    }

    /// The data folder, or 503 when the host gave none.
    pub fn data_dir(&self) -> Result<&std::path::Path, Fail> {
        self.dir.as_deref().ok_or_else(Fail::unavailable)
    }

    /// One account's folder for one game in the module's own folder: built only from numbers, as the server's
    /// `<data>/gaming/saves/u<user>/i<item>` was. Saves, the battery save, screenshots and the person's patches
    /// live in it.
    pub fn save_dir(&self, user: i64, item: i64) -> Result<PathBuf, Fail> {
        Ok(self.data_dir()?.join("saves").join(format!("u{user}")).join(format!("i{item}")))
    }

    /// The database, opened the first time something needs it. A route that can't reach
    /// it answers 503.
    pub fn db(&self) -> Result<Arc<Db>, Fail> {
        let mut slot = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(db) = &*slot {
            return Ok(db.clone());
        }
        let Some(dir) = &self.dir else { return Err(Fail::unavailable()) };
        match Db::open(dir, crate::schema::STEPS) {
            Ok(db) => {
                let db = Arc::new(db);
                #[cfg(test)]
                crate::testhost::seed_people(&db);
                *slot = Some(db.clone());
                Ok(db)
            }
            Err(e) => {
                tracing::error!(cat = "games", err = %e, "its database can't be reached");
                Err(Fail::unavailable())
            }
        }
    }

    /// This module's number for a person, by the server's id: made the first time they are met.
    pub fn person(&self, id: &str) -> Result<i64, Fail> {
        let failed = |e| Fail::failed("WittyPlay can't keep who that is", e);
        if id.is_empty() {
            return Err(Fail::new(401, "PLAY401", "sign in first"));
        }
        let db = self.db()?;
        let c = db.lock();
        if let Some(n) = person_number(&c, id).map_err(failed)? {
            return Ok(n);
        }
        c.query_row("INSERT INTO wittyplay_people(person) VALUES(?) RETURNING id", [id], |r| r.get(0)).map_err(failed)
    }

    /// The number of a person this module has met.
    pub fn known_person(&self, id: &str) -> Option<i64> {
        person_number(&self.db().ok()?.lock(), id).ok().flatten()
    }

    /// The server's id for a person, by this module's number; empty for one who has gone.
    pub fn person_id(&self, number: i64) -> String {
        let Ok(db) = self.db() else { return String::new() };
        let c = db.lock();
        c.query_row("SELECT person FROM wittyplay_people WHERE id = ?", [number], |r| r.get(0)).unwrap_or_default()
    }

    /// The logo service (brand logos and game studios), made the first time something needs it. It
    /// looks nothing up until an administrator has agreed (`brandLogos`).
    pub fn logos(&self) -> Result<Arc<wittyplay_meta::logos::Logos>, Fail> {
        if let Some(l) = self.logos.get() {
            return Ok(l.clone());
        }
        let db = self.db()?;
        let dir = self.dir.clone().unwrap_or_default().join("logos");
        let agreed = db.clone();
        let l = wittyplay_meta::logos::Logos::new(db, dir).with_allowed(move || crate::brand::logos_agreed(&agreed));
        // Tests never reach the network: without a source the service looks for nothing.
        #[cfg(not(test))]
        let l = {
            let http = crate::online::asking(self.db()?, crate::net::shared());
            l.with_source(Arc::new(wittyplay_meta::logos::wikimedia::WikimediaLogos::new(http)))
        };
        Ok(self.logos.get_or_init(|| Arc::new(l)).clone())
    }

    /// The slot the background worker is kept in.
    pub fn worker_slot(&self) -> &std::sync::OnceLock<Arc<crate::worker::Worker>> {
        &self.worker
    }

    /// Where console photos come from: Wikimedia Commons, or what a test gave.
    pub fn photo_source(&self) -> Arc<dyn crate::api::library::photos::PhotoSource> {
        let mut slot = self.photos.lock().unwrap_or_else(PoisonError::into_inner);
        slot.get_or_insert_with(|| {
            let http = match self.db() {
                Ok(db) => crate::online::asking(db, crate::net::shared()),
                Err(_) => crate::online::nobody(),
            };
            Arc::new(wittyplay_meta::logos::wikimedia::WikimediaLogos::new(http))
        })
        .clone()
    }

    /// Gives console photos another source (for tests).
    #[cfg(test)]
    pub fn set_photo_source(&self, s: Arc<dyn crate::api::library::photos::PhotoSource>) {
        *self.photos.lock().unwrap_or_else(PoisonError::into_inner) = Some(s);
    }

    /// A value the module keeps for itself: `None` when it was never set.
    pub fn config<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, Fail> {
        let db = self.db()?;
        let raw: Option<String> = db
            .lock()
            .query_row("SELECT value FROM wittyplay_config WHERE key = ?", [key], |r| r.get(0))
            .optional()
            .map_err(|e| Fail::failed("WittyPlay can't read its settings", e))?;
        raw.map(|r| serde_json::from_str(&r).map_err(|e| Fail::failed("WittyPlay can't read its settings", e))).transpose()
    }

    /// Keeps a value; `None` forgets it.
    pub fn set_config<T: Serialize>(&self, key: &str, v: Option<&T>) -> Result<(), Fail> {
        let db = self.db()?;
        let c = db.lock();
        let r = match v {
            None => c.execute("DELETE FROM wittyplay_config WHERE key = ?", [key]),
            Some(v) => {
                let b = serde_json::to_string(v).map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
                c.execute(
                    "INSERT INTO wittyplay_config(key, value, updated_at) VALUES(?,?,strftime('%s','now'))
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![key, b],
                )
            }
        };
        r.map(|_| ()).map_err(|e| Fail::failed("WittyPlay can't keep that", e))
    }
}

#[cfg(test)]
mod tests {
    use super::App;

    /// A value comes back as it was kept, a missing one is None, and forgetting it works.
    #[test]
    fn config_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Some(dir.path().to_path_buf()));
        assert_eq!(app.config::<Vec<String>>("k").unwrap(), None);
        app.set_config("k", Some(&vec!["a".to_string()])).unwrap();
        assert_eq!(app.config::<Vec<String>>("k").unwrap(), Some(vec!["a".to_string()]));
        app.set_config("k", Some(&vec!["b".to_string()])).unwrap();
        assert_eq!(app.config::<Vec<String>>("k").unwrap(), Some(vec!["b".to_string()]));
        app.set_config::<()>("k", None).unwrap();
        assert_eq!(app.config::<Vec<String>>("k").unwrap(), None);
    }

    /// With no data folder, a route answers 503.
    #[test]
    fn no_folder_is_unavailable() {
        assert_eq!(App::new(None).db().err().map(|f| f.status), Some(503));
    }

    /// A person keeps one number for as long as they are here, whatever their id looks like, and nobody gets it after.
    #[test]
    fn a_person_has_one_number_and_nobody_gets_it_after_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Some(dir.path().to_path_buf()));
        let long = "../ä b/".repeat(18);
        let n = app.person(&long).unwrap();
        assert_eq!((app.person(&long).unwrap(), app.known_person(&long), app.person_id(n)), (n, Some(n), long.clone()));
        assert!(app.person("other").unwrap() != n && app.known_person("nobody").is_none());
        assert_eq!(app.person("").unwrap_err().status, 401);
        let last = app.person("last").unwrap();
        crate::lifecycle::user_deleted(&app, &serde_json::json!({"user": "last"}));
        assert_eq!((app.known_person("last"), app.person_id(last)), (None, String::new()));
        assert!(app.person("last").unwrap() > last);
    }
}
