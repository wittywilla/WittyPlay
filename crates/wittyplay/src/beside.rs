// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What is beside a game: its `.wittyplay`, its NFO, its pictures, its remap and input files, and its
//! entry in the folder's gamelist.xml.
//!
//! The scan names those files as the item's own (see `scan_hooks`), so they can be read at any time
//! through the server, and nothing here opens a path. Files are written through the server too, which
//! keeps to the names witty.json declares and lets WittyPlay replace and delete only what WittyPlay
//! wrote: a person's own file stays as it is. What was written is kept in `wittyplay_beside`, so a file
//! can be read back before the next scan has named it.

use crate::app::App;
use crate::gameitem::{Game, path_base};
use crate::web::Fail;
use crate::worker::game_base_name;
use futures_util::StreamExt;
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeMap;
use witty::Problem;
use witty::host::{HostClient, Item, ReadItemFileParams};
use witty::web::{HeaderMap, Response};
use wittyplay_file::{Doc, EXT, Error, Facts, MAX_FILE, MAX_IMAGE, Sums};
use wittyplay_gamefiles::{Beside, GAMELIST, MAX_CONFIG, MAX_GAMELIST, MAX_NFO, Names};
use wittyplay_scan::store as scan;

/// The most the server takes in one file.
const MOST_WRITTEN: usize = 8 << 20;

fn say(p: &Problem) -> String {
    if p.detail.is_empty() { p.title.clone() } else { p.detail.clone() }
}

/// Reads an answer's body, of at most `max` bytes: `None` when there's more.
pub async fn body_of(r: Response, max: usize) -> Result<Option<Vec<u8>>, String> {
    let mut body = r.into_body().into_data_stream();
    let mut out = Vec::new();
    while let Some(b) = body.next().await {
        let b = b.map_err(|e| e.to_string())?;
        if out.len() + b.len() > max {
            return Ok(None);
        }
        out.extend_from_slice(&b);
    }
    Ok(Some(out))
}

/// The folder a path is in, with no slash at its end: "" for the library's own.
fn folder_of(path: &str) -> String {
    let p = path.replace('\\', "/");
    p.rfind('/').map_or(String::new(), |i| p[..i].to_string())
}

/// The files beside one game.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    /// The game's item.
    pub item: i64,
    /// Its library.
    pub library: i64,
    /// The game's file, by its name.
    pub file: String,
    /// Its size.
    pub size: i64,
    /// What the files beside it are named after.
    pub base: String,
    /// The game's own element of its folder's gamelist.xml.
    pub entry: Option<String>,
    /// The folder it's in, from the library's.
    folder: String,
    names: Names,
    /// Where the server has each file, by name, and its size.
    files: BTreeMap<String, (String, i64)>,
}

/// Where a scan found a game: the path its tables know it by. A game no scan listed goes by the name
/// the server gives.
pub fn scan_path(app: &App, game: &Game) -> String {
    app.db().ok().and_then(|db| scan::listed_item(&db, game.id).ok()).map_or_else(|| game.path().to_string(), |l| l.path)
}

impl Shelf {
    /// What is beside a game.
    pub fn of(app: &App, it: &Item) -> Option<Shelf> {
        let game = Game::of(it)?;
        let first = it.files.iter().find(|f| f.path == game.path())?;
        let dir = folder_of(&first.path);
        let file = path_base(&first.path).to_string();
        let files: BTreeMap<String, (String, i64)> = it
            .files
            .iter()
            .filter(|f| folder_of(&f.path) == dir)
            .map(|f| (path_base(&f.path).to_string(), (f.path.clone(), f.size)))
            .collect();
        let path = scan_path(app, &game);
        let mut s = Shelf {
            item: game.id,
            library: game.library,
            base: game_base_name(&file),
            size: first.size,
            entry: entry_at(app, game.library, &path),
            folder: folder_of(&path),
            names: Names::default(),
            file,
            files,
        };
        s.look(app);
        Some(s)
    }

    /// The shelf of a game by its number.
    pub async fn get(app: &App, host: &HostClient, item: i64) -> Result<Shelf, String> {
        let it = host.get_item(&item.to_string(), &Default::default()).await.map_err(|p| say(&p))?;
        Shelf::of(app, &it).ok_or_else(|| "the game's file can't be found".into())
    }

    /// Works out the names there are: the item's files, and what WittyPlay wrote since the scan.
    fn look(&mut self, app: &App) {
        let ours = self.ours(app);
        self.names = Names::new(self.files.keys().map(String::as_str).chain(ours.iter().map(String::as_str)));
    }

    fn ours(&self, app: &App) -> Vec<String> {
        let Ok(db) = app.db() else { return Vec::new() };
        let c = db.lock();
        let Ok(mut st) = c.prepare("SELECT name FROM wittyplay_beside WHERE item_id = ?") else { return Vec::new() };
        st.query_map([self.item], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Which of the files are about the game.
    pub fn beside(&self) -> Beside {
        Beside::of(&self.names, &self.file, &self.base, self.entry.as_deref())
    }

    /// Whether there is a file by this name, as far as WittyPlay can see.
    pub fn has(&self, name: &str) -> bool {
        self.names.get(name).is_some()
    }

    /// The name of the game's `.wittyplay`: the one it has, or the one it would get.
    pub fn sidecar_name(&self) -> String {
        self.beside().wittyplay.unwrap_or_else(|| format!("{}{EXT}", self.base))
    }

    /// Reads a file beside the game, of at most `max` bytes: `None` when it's gone or bigger.
    pub async fn read(&self, host: &HostClient, name: &str, max: usize) -> Result<Option<Vec<u8>>, String> {
        let id = self.item.to_string();
        if let Some((path, _)) = self.files.get(name) {
            match host
                .read_item_file(&id, 0, &ReadItemFileParams { path: Some(path.clone()), ..Default::default() }, HeaderMap::new())
                .await
            {
                Ok(r) => return body_of(r, max).await,
                Err(p) if p.status == 404 => {}
                Err(p) => return Err(say(&p)),
            }
        }
        match host.read_beside(&id, name, HeaderMap::new()).await {
            Ok(r) => body_of(r, max).await,
            Err(p) if p.status == 404 => Ok(None),
            Err(p) => Err(say(&p)),
        }
    }

    /// The game's own `.wittyplay`, if it has one.
    pub async fn sidecar(&self, host: &HostClient) -> Option<Result<Doc, Error>> {
        let name = self.beside().wittyplay?;
        if self.files.get(&name).is_some_and(|f| f.1 > MAX_FILE as i64) {
            return Some(Err(Error::TooBig));
        }
        match self.read(host, &name, MAX_FILE).await {
            Ok(b) => b.map(|b| Doc::parse(&b)),
            Err(e) => Some(Err(Error::Io(e))),
        }
    }

    /// What the standard files beside the game hold, by name.
    pub async fn standard(&self, host: &HostClient, pictures: bool) -> BTreeMap<String, Vec<u8>> {
        let b = self.beside();
        let mut want: Vec<(&String, usize)> = b.nfo.iter().map(|n| (n, MAX_NFO)).collect();
        want.extend(b.remap.iter().chain(&b.config).map(|n| (n, MAX_CONFIG)));
        if pictures {
            want.extend(b.pictures.iter().map(|(_, n)| (n, MAX_IMAGE)));
        }
        let mut out = BTreeMap::new();
        for (name, max) in want {
            match self.read(host, name, max).await {
                Ok(Some(b)) => {
                    out.insert(name.clone(), b);
                }
                Ok(None) => {}
                Err(e) => tracing::info!(cat = "games", item = self.item, err = %e, "a file beside a game can't be read"),
            }
        }
        out
    }

    /// Works out checksums of the game's own file.
    pub async fn sums(&self, host: &HostClient, want: &[&str]) -> Option<Facts> {
        let (path, _) = self.files.get(&self.file)?;
        let q = ReadItemFileParams { path: Some(path.clone()), ..Default::default() };
        let r = host.read_item_file(&self.item.to_string(), 0, &q, HeaderMap::new()).await.ok()?;
        let mut body = r.into_body().into_data_stream();
        let mut sums = Sums::new(want);
        while let Some(b) = body.next().await {
            sums.update(&b.ok()?);
        }
        Some(sums.finish(&self.file)).filter(|f| f.size == self.size)
    }

    async fn put(app: &App, host: &HostClient, at: (i64, i64, &str), name: &str, b: Vec<u8>) -> Result<(), String> {
        if b.len() > MOST_WRITTEN {
            return Err(format!("{name} is {} MB, and the server writes at most {} MB beside a game", b.len() >> 20, MOST_WRITTEN >> 20));
        }
        let kind = crate::api::library::image_type(&b).unwrap_or("application/octet-stream");
        let (item, library, folder) = at;
        match host.write_beside(&item.to_string(), name, kind, b).await {
            Ok(()) => {}
            Err(p) if p.code == "WM4035" => return Err(format!("{name} is there already and isn't WittyPlay's, so it stays as it is")),
            Err(p) => return Err(format!("{name} couldn't be written: {}", say(&p))),
        }
        let db = app.db().map_err(|e| e.message)?;
        db.lock()
            .execute(
                "INSERT INTO wittyplay_beside(item_id, name, library_id, folder) VALUES(?,?,?,?)
                 ON CONFLICT(item_id, name) DO UPDATE SET library_id = excluded.library_id, folder = excluded.folder",
                params![item, name, library, folder],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Writes a file beside the game. A file there that WittyPlay didn't write stays, and that's an
    /// error in words for a person.
    pub async fn write(&mut self, app: &App, host: &HostClient, name: &str, b: Vec<u8>) -> Result<(), String> {
        Shelf::put(app, host, (self.item, self.library, &self.folder), name, b).await?;
        self.look(app);
        self.note(app);
        Ok(())
    }

    /// Takes away a file that is no longer needed, keeping what was in it as `<name>.bak`. Only
    /// WittyPlay's own files can go: `false` says it's someone else's, and stays.
    pub async fn retire(&mut self, app: &App, host: &HostClient, name: &str) -> Result<bool, String> {
        if !self.ours(app).iter().any(|n| n == name) {
            return Ok(false);
        }
        let Some(b) = self.read(host, name, MOST_WRITTEN).await? else { return Ok(false) };
        self.write(app, host, &format!("{name}.bak"), b).await?;
        host.delete_beside(&self.item.to_string(), name).await.map_err(|p| say(&p))?;
        let _ = app.exec("DELETE FROM wittyplay_beside WHERE item_id = ? AND name = ?", &[&self.item, &name]);
        self.files.remove(name);
        self.look(app);
        self.note(app);
        Ok(true)
    }

    /// Reads the folder's shared gamelist.xml when WittyPlay wrote it, and updates the game's entry
    /// in it (`change` is given what's there). One of the folder's games holds the file, as the
    /// server keeps who wrote what by item.
    pub async fn update_gamelist(
        &mut self,
        app: &App,
        host: &HostClient,
        change: impl FnOnce(Option<&[u8]>) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let holder: Option<i64> = app
            .db()
            .map_err(|e| e.message)?
            .lock()
            .query_row(
                "SELECT item_id FROM wittyplay_beside WHERE library_id = ? AND folder = ? AND name = ?",
                params![self.library, self.folder, GAMELIST],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let holder = holder.unwrap_or(self.item);
        let old = match host.read_beside(&holder.to_string(), GAMELIST, HeaderMap::new()).await {
            Ok(r) => Some(body_of(r, MAX_GAMELIST).await?.ok_or("gamelist.xml is too big to add to: left alone")?),
            Err(p) if p.status == 404 => None,
            Err(p) => return Err(say(&p)),
        };
        let new = change(old.as_deref())?;
        Shelf::put(app, host, (holder, self.library, &self.folder), GAMELIST, new.clone()).await?;
        let _ = keep_gamelist(app, self.library, &self.folder, "", &new);
        self.entry = entry_at(app, self.library, &format!("{}/{}", self.folder, self.file));
        self.note(app);
        Ok(())
    }

    /// Keeps whether the game has a `.wittyplay` and standard files, which the conversion counts by.
    pub fn note(&self, app: &App) {
        let b = self.beside();
        let standard = b.standard() || self.entry.is_some();
        let _ = app.exec(
            "INSERT INTO wittyplay_beside_has(item_id, wittyplay, standard) VALUES(?,?,?)
             ON CONFLICT(item_id) DO UPDATE SET wittyplay = excluded.wittyplay, standard = excluded.standard",
            &[&self.item, &b.wittyplay.is_some(), &standard],
        );
    }
}

/// A game's own element of its folder's gamelist.xml, as last read.
pub fn entry_at(app: &App, library: i64, path: &str) -> Option<String> {
    let p = path.replace('\\', "/");
    let p = p.trim_start_matches('/');
    app.db()
        .ok()?
        .lock()
        .query_row("SELECT entry FROM wittyplay_gamelist_games WHERE library_id = ? AND path = ?", params![library, p], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

/// Whether the gamelist.xml kept of a folder is the one with this stamp.
pub fn gamelist_kept(app: &App, library: i64, folder: &str, stamp: &str) -> bool {
    let Ok(db) = app.db() else { return false };
    db.lock()
        .query_row("SELECT stamp FROM wittyplay_gamelists WHERE library_id = ? AND folder = ?", params![library, folder], |r| {
            r.get::<_, String>(0)
        })
        .is_ok_and(|s| s == stamp)
}

/// Keeps a folder's gamelist.xml, an entry for each game. One that can't be read has none.
pub fn keep_gamelist(app: &App, library: i64, folder: &str, stamp: &str, b: &[u8]) -> Result<(), Fail> {
    let entries = wittyplay_gamefiles::split_gamelist(b).unwrap_or_default();
    drop_gamelist(app, library, folder)?;
    let db = app.db()?;
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't keep a gamelist.xml", e);
    let mut c = db.lock();
    let tx = c.transaction().map_err(fail)?;
    tx.execute("INSERT INTO wittyplay_gamelists(library_id, folder, stamp) VALUES(?,?,?)", params![library, folder, stamp])
        .map_err(fail)?;
    {
        let mut st =
            tx.prepare("INSERT OR REPLACE INTO wittyplay_gamelist_games(library_id, path, folder, entry) VALUES(?,?,?,?)").map_err(fail)?;
        for (name, entry) in entries {
            let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            st.execute(params![library, path, folder, entry]).map_err(fail)?;
        }
    }
    tx.commit().map_err(fail)
}

/// Forgets a folder's gamelist.xml.
pub fn drop_gamelist(app: &App, library: i64, folder: &str) -> Result<(), Fail> {
    for t in ["wittyplay_gamelists", "wittyplay_gamelist_games"] {
        app.exec(&format!("DELETE FROM {t} WHERE library_id = ? AND folder = ?"), &[&library, &folder])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::sidecar::kit::Fixture;

    /// One gamelist.xml is a folder's, whichever of its games are written out, and stays one file with an entry each.
    #[tokio::test]
    async fn a_folders_games_share_one_gamelist() {
        let f = Fixture::new().await;
        f.game(7, "One (USA).sfc");
        f.game(8, "Two (USA).sfc");
        for id in [7, 8] {
            let mut s = f.shelf(id);
            let file = s.file.clone();
            let add = |old: Option<&[u8]>| {
                let old = old.map_or_else(|| "<gameList></gameList>".to_string(), |b| String::from_utf8_lossy(b).into_owned());
                let one = format!("<game><path>./{file}</path><name>{file}</name></game></gameList>");
                Ok(old.replace("</gameList>", &one).into_bytes())
            };
            s.update_gamelist(&f.app, &f.host, add).await.unwrap();
        }
        let xml = std::fs::read_to_string(f.games.path().join("gamelist.xml")).unwrap();
        assert!(xml.contains("One (USA).sfc") && xml.contains("Two (USA).sfc"), "{xml}");
        assert!(f.shelf(7).entry.is_some_and(|e| e.contains("One")) && f.shelf(8).entry.is_some_and(|e| e.contains("Two")));
    }

    /// Only what WittyPlay wrote is put away or written over.
    #[tokio::test]
    async fn a_persons_own_files_stay() {
        let f = Fixture::new().await;
        let p = f.game(7, "One (USA).sfc");
        std::fs::write(p.with_extension("nfo"), "mine").unwrap();
        let mut s = f.shelf(7);
        assert_eq!(s.retire(&f.app, &f.host, "One (USA).nfo").await, Ok(false));
        let e = s.write(&f.app, &f.host, "One (USA).nfo", b"new".to_vec()).await.unwrap_err();
        assert!(e.contains("isn't WittyPlay's"), "{e}");
        assert_eq!(std::fs::read(p.with_extension("nfo")).unwrap(), b"mine");
        s.write(&f.app, &f.host, "One (USA).cfg", b"ours".to_vec()).await.unwrap();
        assert_eq!(f.shelf(7).retire(&f.app, &f.host, "One (USA).cfg").await, Ok(true));
        assert!(!p.with_extension("cfg").exists());
        assert_eq!(std::fs::read(f.games.path().join("One (USA).cfg.bak")).unwrap(), b"ours");
    }
}
