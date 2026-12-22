//! What a scan of a games library keeps in WittyPlay's own database, each keyed by the library's id
//! and the file's path (the server's ids, as they are; nothing refers to the server's tables):
//!
//! - `game_files`: what the last scan decided about each file (the verdict cache), so an unchanged
//!   file is never read again
//! - `game_decisions`: what a person said a file is: add (a game for a console), ignore (not a
//!   game), own (never a version of another)
//! - `game_review`: the files a scan left out or wants looked at, and why
//! - `game_entries`: which file in a game's archive a person chose to play
//! - `game_serials`: the product code a scan read in a game's file
//! - `game_items`: what the last scan answered: each game, which game it's another version of, its
//!   discs, and the server's id for it once known

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use wittyplay_store::Db;

use crate::ScanError;
use crate::detect::{GameVerdict, HOW_FOLDER, REVIEW_BLOCKED, REVIEW_NEEDS, consoles};
use wittyplay_core::paths;

/// This crate's tables: a step of the database's schema.
pub const SCHEMA: &str = "
CREATE TABLE game_files (
	library INTEGER NOT NULL,
	path    TEXT NOT NULL,
	console TEXT NOT NULL,
	size    INTEGER NOT NULL,
	mtime   INTEGER NOT NULL,
	version INTEGER NOT NULL,
	verdict TEXT NOT NULL,
	PRIMARY KEY (library, path)
);
CREATE TABLE game_decisions (
	library INTEGER NOT NULL,
	path    TEXT NOT NULL,
	action  TEXT NOT NULL,
	console TEXT NOT NULL DEFAULT '',
	at      INTEGER NOT NULL,
	PRIMARY KEY (library, path)
);
CREATE TABLE game_review (
	id      INTEGER PRIMARY KEY AUTOINCREMENT,
	library INTEGER NOT NULL,
	path    TEXT NOT NULL,
	size    INTEGER NOT NULL DEFAULT 0,
	kind    TEXT NOT NULL,
	reason  TEXT NOT NULL DEFAULT '',
	suggest TEXT NOT NULL DEFAULT '[]',
	console TEXT NOT NULL DEFAULT '',
	UNIQUE (library, path)
);
CREATE TABLE game_entries (
	library INTEGER NOT NULL,
	path    TEXT NOT NULL,
	entry   TEXT NOT NULL,
	PRIMARY KEY (library, path)
);
CREATE TABLE game_serials (
	library INTEGER NOT NULL,
	path    TEXT NOT NULL,
	serial  TEXT NOT NULL,
	PRIMARY KEY (library, path)
);
CREATE TABLE game_items (
	library    INTEGER NOT NULL,
	path       TEXT NOT NULL,
	console    TEXT NOT NULL DEFAULT '',
	version_of TEXT NOT NULL DEFAULT '',
	label      TEXT NOT NULL DEFAULT '',
	tagline    TEXT NOT NULL DEFAULT '',
	discs      TEXT NOT NULL DEFAULT '',
	item       INTEGER NOT NULL DEFAULT 0,
	PRIMARY KEY (library, path)
);
CREATE INDEX game_items_item ON game_items(item);
CREATE INDEX game_items_version ON game_items(library, version_of);
";

/// Records what a person said about a file, and the next scan goes by it. `action` is `add` (with
/// a console), `ignore`, `own` (never put it under another version), or `forget`, which takes back
/// whatever was said.
pub fn decide(db: &Db, library: i64, p: &str, action: &str, console: &str) -> Result<(), ScanError> {
    let p = &paths::inner(p);
    let c = db.lock();
    if action == "forget" {
        c.execute("DELETE FROM game_decisions WHERE library = ? AND path = ?", params![library, p])?;
        return Ok(());
    }
    c.execute(
        "INSERT INTO game_decisions(library, path, action, console, at) VALUES(?,?,?,?,strftime('%s','now'))
         ON CONFLICT(library, path) DO UPDATE SET action = excluded.action, console = excluded.console, at = excluded.at",
        params![library, p, action, console],
    )?;
    Ok(())
}

/// Records what a person said about a file on the review list, by its line. It returns the file's
/// path.
pub fn decide_reviewed(db: &Db, library: i64, review_id: i64, action: &str, console: &str) -> Result<String, ScanError> {
    let p: Option<String> = db
        .lock()
        .query_row("SELECT path FROM game_review WHERE id = ? AND library = ?", params![review_id, library], |r| r.get(0))
        .optional()?;
    let p = p.ok_or(ScanError::NotFound)?;
    decide(db, library, &p, action, console)?;
    Ok(p)
}

/// Says which file in a game's archive someone chose, or "".
pub fn entry(db: Option<&Db>, library: i64, p: &str) -> String {
    let p = &paths::inner(p);
    let Some(db) = db else { return String::new() };
    db.lock()
        .query_row("SELECT entry FROM game_entries WHERE library = ? AND path = ?", params![library, p], |r| r.get(0))
        .unwrap_or_default()
}

/// Says which file in a game's archive to play, or "" to choose by the rules.
pub fn pin_entry(db: &Db, library: i64, p: &str, entry: &str) -> Result<(), ScanError> {
    let p = &paths::inner(p);
    let c = db.lock();
    if entry.is_empty() {
        c.execute("DELETE FROM game_entries WHERE library = ? AND path = ?", params![library, p])?;
        return Ok(());
    }
    c.execute(
        "INSERT INTO game_entries(library, path, entry) VALUES(?,?,?) ON CONFLICT(library, path) DO UPDATE SET entry = excluded.entry",
        params![library, p, entry],
    )?;
    Ok(())
}

/// The product code a scan read in a game's file (or what else set it), or "".
pub fn serial(db: Option<&Db>, library: i64, p: &str) -> String {
    let p = &paths::inner(p);
    let Some(db) = db else { return String::new() };
    db.lock()
        .query_row("SELECT serial FROM game_serials WHERE library = ? AND path = ?", params![library, p], |r| r.get(0))
        .unwrap_or_default()
}

/// Keeps a game's product code. An empty one changes nothing.
pub fn set_serial(db: &Db, library: i64, p: &str, serial: &str) -> Result<(), ScanError> {
    let p = &paths::inner(p);
    if serial.is_empty() {
        return Ok(());
    }
    db.lock().execute(
        "INSERT INTO game_serials(library, path, serial) VALUES(?,?,?) ON CONFLICT(library, path) DO UPDATE SET serial = excluded.serial",
        params![library, p, serial],
    )?;
    Ok(())
}

/// One disc of a game, as far as anyone asking needs to know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDisc {
    /// Which disc.
    pub disc: i32,
    /// Where it is.
    #[serde(skip_serializing, default)]
    pub path: String,
    /// Its file's name.
    #[serde(default)]
    pub name: String,
}

/// A game as the last scan answered it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    /// The library.
    pub library: i64,
    /// The game's path.
    pub path: String,
    /// The path of the game it's another version of, or "".
    pub version_of: String,
    /// Which version it is, when it's under another.
    pub label: String,
    /// What the scan made of its name: region, revision.
    pub tagline: String,
    /// Only for a game on several discs.
    pub discs: Vec<GameDisc>,
    /// The server's id for it, once known.
    pub item: i64,
}

/// A disc as `game_items` keeps it.
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedDisc {
    pub disc: i32,
    pub path: String,
}

const LISTED_COLS: &str = "library, path, version_of, label, tagline, discs, item";

fn read_listed(r: &rusqlite::Row<'_>) -> rusqlite::Result<Listed> {
    let discs: String = r.get(5)?;
    let mut l = Listed {
        library: r.get(0)?,
        path: r.get::<_, String>(1)?,
        version_of: r.get::<_, String>(2)?,
        label: r.get(3)?,
        tagline: r.get(4)?,
        discs: Vec::new(),
        item: r.get(6)?,
    };
    if !discs.is_empty()
        && let Ok(list) = serde_json::from_str::<Vec<SavedDisc>>(&discs)
    {
        l.discs = list.into_iter().map(|d| GameDisc { disc: d.disc, name: paths::file_base(&d.path), path: d.path }).collect();
    }
    Ok(l)
}

/// The game the last scan of a library answered at this path.
pub fn listed_game(db: &Db, library: i64, p: &str) -> Result<Listed, ScanError> {
    let p = &paths::inner(p);
    db.lock()
        .query_row(&format!("SELECT {LISTED_COLS} FROM game_items WHERE library = ? AND path = ?"), params![library, p], read_listed)
        .optional()?
        .ok_or(ScanError::NotFound)
}

/// The games the last scan put under `head`, by path.
pub fn versions_of(db: &Db, library: i64, head: &str) -> Result<Vec<Listed>, ScanError> {
    let head = &paths::inner(head);
    let c = db.lock();
    let mut st = c.prepare(&format!("SELECT {LISTED_COLS} FROM game_items WHERE library = ? AND version_of = ? ORDER BY path"))?;
    let rows = st.query_map(params![library, head], read_listed)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Remembers the server's id for a game's path, as the server says it (an item it sent).
pub fn note_item(db: &Db, library: i64, p: &str, item: i64) -> Result<(), ScanError> {
    let p = &paths::inner(p);
    if item <= 0 || p.is_empty() {
        return Ok(());
    }
    db.lock().execute("UPDATE game_items SET item = ? WHERE library = ? AND path = ? AND item <> ?", params![item, library, p, item])?;
    Ok(())
}

/// Finds which of a library's games an item of the server's is, by its files' names and sizes, and
/// remembers it. The server says a file's name in its item's folder, and not where that folder is,
/// so of games whose files are named alike the one whose sizes agree is it, one with no item yet
/// before one that has.
pub fn match_item(db: &Db, library: i64, item: i64, files: &[(String, i64)]) -> Result<Option<String>, ScanError> {
    if let Ok(l) = listed_item(db, item) {
        return Ok(Some(l.path));
    }
    let Some((first, size)) = files.first() else { return Ok(None) };
    let name = paths::base(&paths::inner(first));
    let sizes: std::collections::HashSet<i64> = files.iter().map(|f| f.1).collect();
    let mut best: Option<((bool, bool, bool), String)> = None;
    {
        let c = db.lock();
        // A name's own characters may be wildcards to LIKE, so what comes back is looked at again.
        let mut st = c.prepare(
            "SELECT i.path, i.item, f.size, f.verdict FROM game_items i LEFT JOIN game_files f ON f.library = i.library AND f.path = i.path
             WHERE i.library = ? AND i.path LIKE '%' || ? ORDER BY i.path",
        )?;
        let rows = st.query_map(params![library, name], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<String>>(3)?))
        })?;
        for row in rows {
            let (path, had, was, raw) = row?;
            if paths::base(&path) != name {
                continue;
            }
            let payload = raw
                .and_then(|r| serde_json::from_str::<GameVerdict>(&r).ok())
                .map_or(0, |v| if v.entry.is_empty() { v.payload } else { 0 });
            let fits = (was == Some(*size), payload == 0 || sizes.contains(&payload), had == 0);
            if best.as_ref().is_none_or(|(b, _)| fits > *b) {
                best = Some((fits, path));
            }
        }
    }
    let Some((_, path)) = best else { return Ok(None) };
    note_item(db, library, &path, item)?;
    Ok(Some(path))
}

/// Which console the last scan took the game at a path to be for, or "".
pub fn console_at(db: &Db, library: i64, p: &str) -> String {
    let p = &paths::inner(p);
    db.lock()
        .query_row("SELECT console FROM game_items WHERE library = ? AND path = ?", params![library, p], |r| r.get(0))
        .unwrap_or_default()
}

/// Lets go of items the server no longer has.
pub fn forget_items(db: &Db, items: &[i64]) -> Result<(), ScanError> {
    let c = db.lock();
    let mut st = c.prepare("UPDATE game_items SET item = 0 WHERE item = ?")?;
    for i in items {
        st.execute([i])?;
    }
    Ok(())
}

/// The server's id for the game at a path, or 0 when it isn't known.
pub fn item_at(db: &Db, library: i64, p: &str) -> i64 {
    let p = &paths::inner(p);
    db.lock().query_row("SELECT item FROM game_items WHERE library = ? AND path = ?", params![library, p], |r| r.get(0)).unwrap_or(0)
}

/// How many files of each kind a library's review list has.
pub fn review_counts(db: &Db, library: i64) -> Result<HashMap<String, usize>, ScanError> {
    let c = db.lock();
    let mut st = c.prepare("SELECT kind, COUNT(*) FROM game_review WHERE library = ? GROUP BY 1")?;
    let rows = st.query_map(params![library], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)))?;
    Ok(rows.flatten().collect())
}

/// A console a file might be for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSuggestion {
    /// Its id.
    pub console: String,
    /// Its name.
    pub name: String,
    /// Its short name.
    pub short: String,
}

/// One line of the review list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameReviewItem {
    /// The line's id.
    pub id: i64,
    /// Relative to the library's folder.
    pub path: String,
    /// The file's own name.
    pub name: String,
    /// Its size.
    pub size: i64,
    /// `needs` (a person should look), `blocked` (it's listed, and can't play as it is), or what
    /// it was left out as: bios, update, dlc, utility, audio, data, other, duplicate, or ignored.
    pub kind: String,
    /// Why.
    pub reason: String,
    /// Consoles it might be, best first, each with a name to show.
    pub suggest: Vec<GameSuggestion>,
    /// The game this file is listed as, when it is.
    #[serde(rename = "itemId", skip_serializing_if = "is_zero")]
    pub item_id: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// The review list, with how many of each kind there are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameReview {
    /// The lines asked for.
    pub items: Vec<GameReviewItem>,
    /// How many of each kind the library has.
    pub counts: HashMap<String, usize>,
    /// How many lines match, before the limit.
    pub total: usize,
}

/// Reads the list for a library. `kind` narrows it: `needs`, `blocked`
/// or `left` for everything left out.
pub fn review_list(db: &Db, library: i64, kind: &str, limit: usize, offset: usize) -> Result<GameReview, ScanError> {
    let mut out = GameReview { items: Vec::new(), counts: review_counts(db, library)?, total: 0 };
    let mut wh = "r.library = ?".to_string();
    let mut args: Vec<rusqlite::types::Value> = vec![library.into()];
    match kind {
        "" => {}
        "left" => {
            wh.push_str(" AND r.kind NOT IN (?, ?)");
            args.push(REVIEW_NEEDS.to_string().into());
            args.push(REVIEW_BLOCKED.to_string().into());
        }
        k => {
            wh.push_str(" AND r.kind = ?");
            args.push(k.to_string().into());
        }
    }
    let c = db.lock();
    out.total = c
        .query_row(&format!("SELECT COUNT(*) FROM game_review r WHERE {wh}"), rusqlite::params_from_iter(args.iter()), |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;
    let limit = if limit == 0 || limit > 500 { 200 } else { limit };
    args.push((limit as i64).into());
    args.push((offset as i64).into());
    let mut st = c.prepare(&format!(
        "SELECT r.id, r.path, r.size, r.kind, r.reason, r.suggest, IFNULL(i.item, 0) FROM game_review r
         LEFT JOIN game_items i ON i.library = r.library AND i.path = r.path WHERE {wh} ORDER BY r.kind, r.path LIMIT ? OFFSET ?"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    for row in rows {
        let (id, p, size, kind, reason, sug, item_id) = row?;
        let ids: Vec<String> = serde_json::from_str(&sug).unwrap_or_default();
        out.items.push(GameReviewItem {
            id,
            name: paths::file_base(&p),
            path: p,
            size,
            kind,
            reason,
            suggest: suggestions_for(&ids),
            item_id,
        });
    }
    Ok(out)
}

/// One line of a library's review list, by its id, if it is still on it.
pub fn review_line(db: &Db, library: i64, id: i64) -> Result<Option<GameReviewItem>, ScanError> {
    let row = db
        .lock()
        .query_row(
            "SELECT r.path, r.size, r.kind, r.reason, r.suggest, IFNULL(i.item, 0) FROM game_review r
             LEFT JOIN game_items i ON i.library = r.library AND i.path = r.path WHERE r.id = ? AND r.library = ?",
            params![id, library],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    Ok(row.map(|(p, size, kind, reason, sug, item_id)| {
        let ids: Vec<String> = serde_json::from_str(&sug).unwrap_or_default();
        GameReviewItem { id, name: paths::file_base(&p), path: p, size, kind, reason, suggest: suggestions_for(&ids), item_id }
    }))
}

/// Names consoles, and adds the others people can pick from after them.
fn suggestions_for(ids: &[String]) -> Vec<GameSuggestion> {
    let t = consoles();
    ids.iter()
        .filter_map(|id| {
            t.by_id(id).filter(|c| !c.hidden).map(|c| GameSuggestion { console: id.clone(), name: c.name.clone(), short: c.short.clone() })
        })
        .collect()
}

/// Drops everything kept about a library's files, once it's gone.
pub fn forget_library(db: &Db, library: i64) -> Result<(), ScanError> {
    let c = db.lock();
    for t in ["game_files", "game_decisions", "game_review", "game_entries", "game_serials", "game_items"] {
        c.execute(&format!("DELETE FROM {t} WHERE library = ?"), params![library])?;
    }
    Ok(())
}

/// Makes the owner's new order of regions count at a library's next scan: an archive's file is
/// worked out again, unless someone chose it, and so is which version leads a game.
pub fn regions_changed(db: &Db, library: i64) -> Result<(), ScanError> {
    let c = db.lock();
    c.execute("UPDATE game_files SET version = 0 WHERE library = ? AND json_extract(verdict, '$.entry') IS NOT NULL", params![library])?;
    c.execute("UPDATE game_items SET version_of = '' WHERE library = ?", params![library])?;
    Ok(())
}

/// Makes a library's next scan work out every file again from the start, as a full rescan asks:
/// what's kept about each file is set aside (as an older version's would be) and replaced as each
/// is judged again, so a full rescan that's stopped carries on from where it got to. What people
/// said about files stays.
pub fn reread_all(db: &Db, library: i64) -> Result<(), ScanError> {
    db.lock().execute("UPDATE game_files SET version = 0 WHERE library = ?", params![library])?;
    Ok(())
}

/// The game the last scan answered that the server knows by this id.
pub fn listed_item(db: &Db, item: i64) -> Result<Listed, ScanError> {
    db.lock()
        .query_row(&format!("SELECT {LISTED_COLS} FROM game_items WHERE item = ? LIMIT 1"), params![item], read_listed)
        .optional()?
        .ok_or(ScanError::NotFound)
}

/// How a game's file was identified, as its metadata pages show it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detected {
    /// `bytes`, `extension`, `folder` or `chosen`.
    pub how: String,
    /// Why, in words for a person.
    pub proof: String,
    /// What's wrong with it, if anything (`encrypted`).
    pub problem: String,
    /// The problem in words.
    pub problem_text: String,
    /// How sure, out of 100.
    pub sure: i64,
    /// What the file calls itself.
    pub title: String,
    /// Its product code.
    pub serial: String,
    /// What to call the game, when the file's own name won't do.
    pub name: String,
    /// The archive entry played.
    pub entry: String,
}

/// What the last scan decided about a file.
pub fn verdict(db: &Db, library: i64, p: &str) -> Option<GameVerdict> {
    let p = &paths::inner(p);
    let raw: String =
        db.lock().query_row("SELECT verdict FROM game_files WHERE library = ? AND path = ?", params![library, p], |r| r.get(0)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// How the file at a path was identified, from the verdict the scan kept.
pub fn detection(db: &Db, library: i64, p: &str) -> Option<Detected> {
    let v = verdict(db, library, p)?;
    let how = if v.how.is_empty() { HOW_FOLDER.to_string() } else { v.how.clone() };
    let mut d = Detected {
        how,
        sure: v.sure,
        proof: v.proof.clone(),
        problem: v.problem.clone(),
        title: v.title.clone(),
        serial: v.serial.clone(),
        name: v.name.clone(),
        entry: v.entry.clone(),
        ..Default::default()
    };
    if !v.problem.is_empty() {
        d.problem_text = crate::folder::problem_text(&v.problem, &v.proof);
    }
    Some(d)
}
