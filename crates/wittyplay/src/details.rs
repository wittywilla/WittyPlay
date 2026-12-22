// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What WittyPlay finds out about games (Go's api/gamedetails_store.go and gamerefresh.go): one row
//! per game, by the server's item id, with what the file is, the queue's state and the merged
//! answer; and each source's own answer beside it. The server keeps the item; what's found is set
//! there through the host API. The tables are `wittyplay_game_details` and `wittyplay_game_answers`.

use crate::app::App;
use crate::web::Fail;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::collections::BTreeSet;
use wittyplay_meta::types::{AgeRating, ArtRef, Info, Score};

/// How many games one statement changes: SQLite's limit on parameters is far above.
pub const REFRESH_CHUNK: usize = 400;

/// The console WittyPlay's own tests use; its games are never asked about.
pub const TEST_CONSOLE: &str = wittyplay_core::consoles::TEST_CONSOLE;

/// A game's wait for sources is "pending", and its end "done".
pub const PENDING: &str = "pending";
/// Looked up.
pub const DONE: &str = "done";

/// What a game is waiting to be asked about: not the test console's.
pub fn pending_where() -> String {
    format!("status = 'pending' AND path <> '' AND console <> '{TEST_CONSOLE}'")
}

pub(crate) fn db_fail(e: rusqlite::Error) -> Fail {
    Fail::failed("WittyPlay can't read that", e)
}

/// One row of `wittyplay_game_details`, as far as the worker needs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameRow {
    /// The server's item id.
    pub item_id: i64,
    /// Its library.
    pub library_id: i64,
    /// Its console.
    pub console: String,
    /// The title the scan gave it.
    pub title: String,
    /// Where its file is, as the server says.
    pub path: String,
    /// Every file.
    pub files: Vec<String>,
    /// `pending` or `done`.
    pub status: String,
    /// How often asking failed.
    pub tries: i64,
    /// The match stays as it is.
    pub locked: bool,
    /// Fields a person (or the owner's own files) set, which sources leave alone.
    pub edited: BTreeSet<String>,
    /// Fields a source filled in.
    pub applied: BTreeSet<String>,
    /// The file's size when last read (-1: never).
    pub file_size: i64,
    /// Its modified time when last read.
    pub file_mtime: i64,
    /// Its checksums.
    pub crcs: Vec<u32>,
    /// Checksums of the other readings of the same file.
    pub alt_crcs: Vec<u32>,
    /// The size those checksums are of.
    pub crc_size: i64,
    /// Its serial.
    pub serial: String,
    /// What someone chose it is, to ask by.
    pub query_title: String,
    /// The title its header holds.
    pub header_title: String,
    /// The archive entry it's known by.
    pub entry_name: String,
    /// The archive entry someone chose to play.
    pub chosen_entry: String,
    /// What its file's name says beyond the title.
    pub tags: String,
    /// The pictures sources offer, best first.
    pub poster_refs: Vec<String>,
    /// And the backdrops.
    pub back_refs: Vec<String>,
    /// The poster in use.
    pub poster_ref: String,
    /// The backdrop in use.
    pub backdrop_ref: String,
    /// Where the server shows the poster.
    pub poster_url: String,
    /// And the backdrop.
    pub backdrop_url: String,
}

/// The columns `GameRow` reads.
pub const GAME_ROW_COLS: &str = "item_id, library_id, console, title, path, files, status, tries, locked, edited, applied, file_size, file_mtime, crcs, crc_size, alt_crcs, serial,
    query_title, header_title, entry_name, chosen_entry, tags, poster_refs, backdrop_refs, poster_ref, backdrop_ref, poster_url, backdrop_url";

/// A comma-separated set.
pub fn set_of(s: &str) -> BTreeSet<String> {
    s.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect()
}

/// A set as comma-separated, sorted.
pub fn list_of(m: &BTreeSet<String>) -> String {
    m.iter().cloned().collect::<Vec<_>>().join(",")
}

/// Checksums as kept: `%08x`, comma-separated.
pub fn parse_crcs(s: &str) -> Vec<u32> {
    s.split(',').filter(|x| !x.is_empty()).filter_map(|x| u32::from_str_radix(x, 16).ok()).collect()
}

/// Checksums as written.
pub fn format_crcs(v: &[u32]) -> String {
    v.iter().map(|c| format!("{c:08x}")).collect::<Vec<_>>().join(",")
}

fn ref_list(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn game_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GameRow> {
    Ok(GameRow {
        item_id: r.get(0)?,
        library_id: r.get(1)?,
        console: r.get(2)?,
        title: r.get(3)?,
        path: r.get(4)?,
        files: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
        status: r.get(6)?,
        tries: r.get(7)?,
        locked: r.get::<_, i64>(8)? != 0,
        edited: set_of(&r.get::<_, String>(9)?),
        applied: set_of(&r.get::<_, String>(10)?),
        file_size: r.get(11)?,
        file_mtime: r.get(12)?,
        crcs: parse_crcs(&r.get::<_, String>(13)?),
        crc_size: r.get(14)?,
        alt_crcs: parse_crcs(&r.get::<_, String>(15)?),
        serial: r.get(16)?,
        query_title: r.get(17)?,
        header_title: r.get(18)?,
        entry_name: r.get(19)?,
        chosen_entry: r.get(20)?,
        tags: r.get(21)?,
        poster_refs: ref_list(&r.get::<_, String>(22)?),
        back_refs: ref_list(&r.get::<_, String>(23)?),
        poster_ref: r.get(24)?,
        backdrop_ref: r.get(25)?,
        poster_url: r.get(26)?,
        backdrop_url: r.get(27)?,
    })
}

impl App {
    /// One game's row, or `None`.
    pub fn game_row(&self, id: i64) -> Result<Option<GameRow>, Fail> {
        let db = self.db()?;
        let c = db.lock();
        c.query_row(&format!("SELECT {GAME_ROW_COLS} FROM wittyplay_game_details WHERE item_id = ?"), [id], game_row)
            .optional()
            .map_err(db_fail)
    }

    /// The first column of a query, as item ids.
    pub fn game_ids(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<i64>, Fail> {
        let db = self.db()?;
        let c = db.lock();
        let mut st = c.prepare(sql).map_err(db_fail)?;
        let rows = st.query_map(args, |r| r.get::<_, i64>(0)).map_err(db_fail)?;
        rows.collect::<Result<_, _>>().map_err(db_fail)
    }

    /// Runs one statement.
    pub fn exec(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<usize, Fail> {
        let db = self.db()?;
        db.lock().execute(sql, args).map_err(db_fail)
    }

    /// Puts a game in the queue, because it's new or its files changed. A locked match stays as it
    /// is; what the file is may still need working out again. `edited` are the fields a person
    /// typed and `local` those the owner's own files gave: sources leave both alone.
    pub fn enqueue_game(&self, e: &Enqueued) -> Result<(), Fail> {
        let db = self.db()?;
        let c = db.lock();
        let (was_applied,): (String,) = c
            .query_row("SELECT applied FROM wittyplay_game_details WHERE item_id = ?", [e.item_id], |r| Ok((r.get(0)?,)))
            .optional()
            .map_err(db_fail)?
            .unwrap_or_default();
        let mut edited = BTreeSet::new();
        let mut done = set_of(&was_applied);
        // What the server says a person typed is the whole list now; the owner's files add to it.
        for f in e.edited.iter().chain(e.local.iter()) {
            edited.insert(f.clone());
            done.remove(f);
        }
        let path = e.files.first().cloned().unwrap_or_default();
        let files = serde_json::to_string(&e.files).unwrap_or_default();
        c.execute(
            "INSERT INTO wittyplay_game_details(item_id, library_id, console, title, path, files, edited, applied) VALUES(?,?,?,?,?,?,?,?)
             ON CONFLICT(item_id) DO UPDATE SET library_id = excluded.library_id, console = excluded.console, title = excluded.title, path = excluded.path, files = excluded.files,
               status = CASE WHEN locked = 1 THEN status ELSE 'pending' END, next_try = 0, tries = 0, edited = excluded.edited, applied = excluded.applied",
            params![e.item_id, e.library_id, e.console, e.title, path, files, list_of(&edited), list_of(&done)],
        )
        .map_err(db_fail)?;
        c.execute("DELETE FROM wittyplay_game_answers WHERE item_id = ? AND method <> 'manual'", [e.item_id]).map_err(db_fail)?;
        Ok(())
    }

    /// Keeps what a scan read in a game's file, which sources know games by: its checksums, serial and
    /// the title in its header.
    pub fn note_game_file(&self, id: i64, v: &wittyplay_scan::detect::GameVerdict) -> Result<(), Fail> {
        let size = if v.crc_size > 0 { v.crc_size } else { v.payload };
        let entry = crate::worker::game_base_name(crate::gameitem::path_base(&v.entry));
        self.exec(
            "UPDATE wittyplay_game_details SET crcs = ?, crc_size = ?, alt_crcs = ?, serial = ?, header_title = ?, entry_name = ? WHERE item_id = ?",
            &[&format_crcs(&v.crcs), &size, &format_crcs(&v.alt_crcs), &v.serial, &v.title, &entry, &id],
        )?;
        Ok(())
    }

    /// What sources have said about a game, and which have answered at all (including those that
    /// said they don't know it).
    pub fn game_answers(&self, id: i64) -> Result<(std::collections::BTreeMap<String, Info>, BTreeSet<String>), Fail> {
        let db = self.db()?;
        let c = db.lock();
        let mut st = c.prepare("SELECT source, method, data FROM wittyplay_game_answers WHERE item_id = ?").map_err(db_fail)?;
        let rows = st.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(db_fail)?;
        let (mut answers, mut done) = (std::collections::BTreeMap::new(), BTreeSet::new());
        for r in rows {
            let (source, method, data) = r.map_err(db_fail)?;
            done.insert(source.clone());
            if method == "none" || data.is_empty() {
                continue;
            }
            if let Ok(i) = serde_json::from_str::<Info>(&data) {
                answers.insert(source, i);
            }
        }
        Ok((answers, done))
    }

    /// Keeps a source's answer (or that it doesn't know the game).
    pub fn save_game_answer(&self, id: i64, source: &str, info: Option<&Info>) -> Result<(), Fail> {
        let (sid, method, conf, data) = match info {
            Some(i) => (i.id.clone(), i.method.clone(), i.confidence, serde_json::to_string(i).unwrap_or_default()),
            None => (String::new(), "none".to_string(), 0, String::new()),
        };
        self.exec(
            "INSERT INTO wittyplay_game_answers(item_id, source, source_id, method, confidence, data, fetched_at) VALUES(?,?,?,?,?,?,strftime('%s','now'))
             ON CONFLICT(item_id, source) DO UPDATE SET source_id = excluded.source_id, method = excluded.method, confidence = excluded.confidence, data = excluded.data, fetched_at = excluded.fetched_at",
            &[&id, &source, &sid, &method, &conf, &data],
        )?;
        Ok(())
    }

    /// Makes sure a game has a row, with what the server says of it now.
    pub fn ensure_row(&self, g: &crate::gameitem::Game) -> Result<(), Fail> {
        let path = g.files.first().cloned().unwrap_or_default();
        let files = serde_json::to_string(&g.files).unwrap_or_default();
        self.exec(
            "INSERT OR IGNORE INTO wittyplay_game_details(item_id, library_id, console, title, path, files) VALUES(?,?,?,?,?,?)",
            &[&g.id, &g.library, &g.console, &g.title, &path, &files],
        )?;
        if !path.is_empty() {
            self.exec(
                "UPDATE wittyplay_game_details SET library_id = ?, console = ?, path = ?, files = ? WHERE item_id = ?",
                &[&g.library, &g.console, &path, &files, &g.id],
            )?;
        }
        Ok(())
    }

    /// The games WittyPlay knows in a library.
    pub fn library_game_ids(&self, library: i64) -> Result<Vec<i64>, Fail> {
        self.game_ids("SELECT item_id FROM wittyplay_game_details WHERE library_id = ? AND path <> '' ORDER BY item_id", &[&library])
    }

    /// Sends games to be looked up again from the start: every source's answer but a person's own
    /// choice is forgotten, and their pictures are downloaded again. `reread` also reads each file
    /// again (its checksum and serial), as a Full rescan and the item editor's Refresh do.
    pub fn refresh_details(&self, ids: &[i64], reread: bool) -> Result<(), Fail> {
        for chunk in ids.chunks(REFRESH_CHUNK) {
            let marks = vec!["?"; chunk.len()].join(",");
            let args: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|i| i as &dyn rusqlite::ToSql).collect();
            // The pictures kept for them go, so they're downloaded again.
            let refs: Vec<String> = {
                let db = self.db()?;
                let c = db.lock();
                let mut st = c
                    .prepare(&format!("SELECT poster_ref, backdrop_ref FROM wittyplay_game_details WHERE item_id IN ({marks})"))
                    .map_err(db_fail)?;
                let rows = st.query_map(args.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db_fail)?;
                rows.filter_map(Result::ok).flat_map(|(p, b)| [p, b]).collect()
            };
            self.forget_pictures(&refs);
            self.exec(&format!("DELETE FROM wittyplay_game_answers WHERE method <> 'manual' AND item_id IN ({marks})"), args.as_slice())?;
            let mut set = "status = 'pending', next_try = 0, tries = 0, poster_ref = '', backdrop_ref = '', poster_url = '', backdrop_url = '', art_tries = 0, art_next = 0".to_string();
            if reread {
                set.push_str(", file_size = -1");
            }
            self.exec(&format!("UPDATE wittyplay_game_details SET {set} WHERE item_id IN ({marks})"), args.as_slice())?;
        }
        if let Some(w) = self.worker() {
            w.kick();
        }
        Ok(())
    }

    /// Where WittyPlay's picture cache is.
    pub fn game_images_dir(&self) -> std::path::PathBuf {
        self.dir.clone().unwrap_or_default().join("cache").join("game-pictures")
    }

    /// Removes pictures from WittyPlay's cache, by their references.
    pub fn forget_pictures(&self, refs: &[String]) {
        let dir = self.game_images_dir();
        for r in refs.iter().filter(|r| !r.is_empty()) {
            for ext in PICTURE_EXTS {
                let _ = std::fs::remove_file(dir.join(image_name(r, ext)));
            }
        }
    }

    /// Forgets games the server no longer has, with everything kept about them.
    pub fn forget_games(&self, ids: &[i64]) -> Result<(), Fail> {
        for chunk in ids.chunks(REFRESH_CHUNK) {
            let marks = vec!["?"; chunk.len()].join(",");
            let args: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|i| i as &dyn rusqlite::ToSql).collect();
            let refs: Vec<String> = {
                let db = self.db()?;
                let c = db.lock();
                let mut st = c
                    .prepare(&format!("SELECT poster_ref, backdrop_ref FROM wittyplay_game_details WHERE item_id IN ({marks})"))
                    .map_err(db_fail)?;
                let rows = st.query_map(args.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db_fail)?;
                rows.filter_map(Result::ok).flat_map(|(p, b)| [p, b]).collect()
            };
            self.forget_pictures(&refs);
            wittyplay_scan::store::forget_items(&*self.db()?, chunk).map_err(|e| Fail::failed("WittyPlay can't keep its games", e))?;
            for t in [
                "wittyplay_game_details",
                "wittyplay_game_answers",
                "wittyplay_game_pictures",
                "wittyplay_game_meta",
                "wittyplay_sidecars",
                "wittyplay_beside",
                "wittyplay_beside_has",
            ] {
                self.exec(&format!("DELETE FROM {t} WHERE item_id IN ({marks})"), args.as_slice())?;
            }
        }
        Ok(())
    }
}

/// Every extension a cached picture can have.
pub const PICTURE_EXTS: [&str; 4] = [".jpg", ".png", ".webp", ".gif"];

/// What a picture is called in WittyPlay's picture cache: `game-` and 12 bytes of its reference's
/// SHA-1, in hex.
pub fn image_name(r: &str, ext: &str) -> String {
    use sha1::{Digest, Sha1};
    let h = Sha1::digest(r.as_bytes());
    let hex: String = h[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("game-{hex}{ext}")
}

/// What describing a game knows about it.
#[derive(Debug, Clone, Default)]
pub struct Enqueued {
    /// The server's item id.
    pub item_id: i64,
    /// Its library.
    pub library_id: i64,
    /// Its console.
    pub console: String,
    /// Its title.
    pub title: String,
    /// Its files.
    pub files: Vec<String>,
    /// Fields the owner's own files gave.
    pub local: Vec<String>,
    /// Fields a person typed.
    pub edited: Vec<String>,
}

/// One of a game's pictures.
#[derive(Debug, Clone, Serialize)]
pub struct GameArt {
    /// `screenshot`, `title` or `artwork`.
    pub kind: String,
    /// On this server.
    pub url: String,
}

/// Everything known about a game beyond what the server's item holds (Go's gameDetails).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameDetails {
    /// The item.
    pub item_id: i64,
    /// `pending` (still being looked up) or `done`.
    pub status: String,
    /// The match stays as it is until someone changes it.
    pub locked: bool,
    /// The source most sure of this match.
    pub match_source: String,
    /// How it knows: checksum, serial, name or manual.
    pub match_method: String,
    /// How sure, out of 100.
    pub confidence: i64,
    /// What the file's name says beyond the title.
    pub tags: String,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub released: String,
    /// Who made it.
    pub developer: String,
    /// Who published it.
    pub publisher: String,
    /// The series.
    pub franchise: String,
    /// 0: unknown.
    pub players: i64,
    /// Its scores.
    pub scores: Vec<Score>,
    /// Its age ratings.
    pub ages: Vec<AgeRating>,
    /// Its extra pictures.
    pub art: Vec<GameArt>,
    /// Who to credit.
    pub credits: Vec<wittyplay_meta::merge::Credit>,
    /// Checksums, for administrators.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub crcs: String,
    /// Serial, for administrators.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub serial: String,
    /// How its console was worked out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detected_by: String,
    /// How sure, out of 100.
    #[serde(skip_serializing_if = "is_zero")]
    pub detect_sure: i64,
    /// Why, in words.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detect_why: String,
    /// Why it can't play as it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
    /// That in words.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem_text: String,
    /// Its discs, when it has more than one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discs: Option<serde_json::Value>,
    /// The file to play, when someone chose one from an archive.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entry: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl App {
    /// What's known about a game (Go's gameDetailsOf).
    pub fn game_details_of(&self, id: i64) -> Result<GameDetails, Fail> {
        let mut d = GameDetails {
            item_id: id,
            status: PENDING.into(),
            locked: false,
            match_source: String::new(),
            match_method: String::new(),
            confidence: 0,
            tags: String::new(),
            released: String::new(),
            developer: String::new(),
            publisher: String::new(),
            franchise: String::new(),
            players: 0,
            scores: vec![],
            ages: vec![],
            art: vec![],
            credits: vec![],
            crcs: String::new(),
            serial: String::new(),
            detected_by: String::new(),
            detect_sure: 0,
            detect_why: String::new(),
            problem: String::new(),
            problem_text: String::new(),
            discs: None,
            entry: String::new(),
        };
        let db = self.db()?;
        let row = {
            let c = db.lock();
            c.query_row(
                "SELECT status, locked, match_source, match_method, confidence, tags, released, developer, publisher, franchise, players, scores, ages, art, credits, crcs, serial, chosen_entry
                 FROM wittyplay_game_details WHERE item_id = ?",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        [r.get::<_, String>(2)?, r.get(3)?],
                        r.get::<_, i64>(4)?,
                        [r.get::<_, String>(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?],
                        r.get::<_, i64>(10)?,
                        [r.get::<_, String>(11)?, r.get(12)?, r.get(13)?, r.get(14)?],
                        [r.get::<_, String>(15)?, r.get(16)?, r.get(17)?],
                    ))
                },
            )
            .optional()
            .map_err(db_fail)?
        };
        if let Some((status, locked, ms, conf, texts, players, js, rest)) = row {
            d.status = status;
            d.locked = locked != 0;
            [d.match_source, d.match_method] = ms;
            d.confidence = conf;
            [d.tags, d.released, d.developer, d.publisher, d.franchise] = texts;
            d.players = players;
            d.scores = serde_json::from_str(&js[0]).unwrap_or_default();
            d.ages = serde_json::from_str(&js[1]).unwrap_or_default();
            d.credits = serde_json::from_str(&js[3]).unwrap_or_default();
            let refs: Vec<ArtRef> = serde_json::from_str(&js[2]).unwrap_or_default();
            d.art = refs
                .into_iter()
                .enumerate()
                .map(|(i, r)| GameArt { kind: r.kind, url: format!("{}/games/{id}/art/{i}", crate::play::game::ROUTE_BASE) })
                .collect();
            [d.crcs, d.serial, d.entry] = rest;
        }
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sets and checksums are kept the way Go kept them.
    #[test]
    fn formats() {
        assert_eq!(list_of(&set_of("b,a,,b")), "a,b");
        assert_eq!(format_crcs(&[0xdeadbeef, 1]), "deadbeef,00000001");
        assert_eq!(parse_crcs("deadbeef,00000001,zz"), vec![0xdeadbeef, 1]);
        assert_eq!(image_name("https://example.org/a.png", ".png").len(), "game-".len() + 24 + 4);
    }
}
