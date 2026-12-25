// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games the pages list and open: `GET /games` (a page of games, filtered and sorted),
//! `GET /games/{id}` (one game) and `GET /libraries` (the games libraries). Before module API 7
//! the server's own `/items` and `/libraries` routes answered these; now the module answers in the
//! shape the pages draw: the numbers are numbers, and what the person keeps (favourite, plays) is on each game.
//!
//! The host's `listItems` has no sort, console or search, so the module keeps an index of its own
//! ([`crate::gameindex`]) and a listing is one SQL query over it: sorted, filtered, searched and paged there. What
//! a person may see is still the host's to say: the libraries come from the host as the person, and for a
//! profile with limits the host says which of the games found it may see (a call of at most 500 ids each), so
//! no game is ever shown that the host would not show.

use super::AppState;
use crate::app::App;
use crate::gameindex::{self, Mine, READ_MOST, card, mine_of};
use crate::gameitem::is_game;
use crate::web::{Done, Fail, Who, done, first, path_int};
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};
use std::sync::Arc;
use witty::host::{GetItemParams, HostClient, Library};
use witty::web::{Path, Query, Response, Router, State, get};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games", get(list_games)).route("/games/{id}", get(get_game)).route("/libraries", get(list_libraries))
}

/// A page of games when the call doesn't say, and the most it may ask for.
const PAGE: usize = 50;
const PAGE_MOST: usize = 500;

/// How a page of games is ordered. Each sort has one direction, the one people mean by its name; a game with nothing to
/// order by (no year, no rating) comes last, and equal games are in the order of their titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A to Z by sort title, whatever the case.
    Title,
    /// Latest release first; `desc=0` turns it round, earliest first.
    Released,
    /// Highest rated first.
    Rating,
    /// Recently added to the library first.
    Added,
    /// Played most (by this person) first.
    Played,
    /// This person's favourites first, the one played last first among them.
    Favourites,
    /// The one this person played last first (what a source asks for; the route has no name for it).
    LastPlayed,
    /// The oldest era of consoles first (what a source asks for).
    Era,
}

impl Sort {
    fn of(s: &str) -> Result<Sort, Fail> {
        Ok(match s {
            "" | "title" => Sort::Title,
            "released" => Sort::Released,
            "rating" => Sort::Rating,
            "added" => Sort::Added,
            "played" => Sort::Played,
            "favourites" => Sort::Favourites,
            _ => return Err(Fail::bad("sort is title, released, rating, added, played or favorites")),
        })
    }
}

/// What a call of `GET /games` asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// One library, or every games library the person may open.
    pub library: Option<String>,
    /// One console's games.
    pub console: String,
    /// The games of any of these consoles (none: of every console).
    pub consoles: Vec<String>,
    /// Words that all have to be in a game's names.
    pub words: Vec<String>,
    /// A genre, whatever the case.
    pub genre: String,
    /// A series (the franchise a lookup found).
    pub series: String,
    /// A decade's first year, such as 1990.
    pub decade: Option<i64>,
    /// At least this many players.
    pub players: Option<i64>,
    /// A rating of at least this, out of 10.
    pub min_rating: f64,
    /// Released this year.
    pub year: Option<i64>,
    /// Only this person's favourites.
    pub favourite: bool,
    /// Only games this person has played.
    pub played: bool,
    /// Every game but this one.
    pub but: Option<i64>,
    /// Only games a lookup finished for without finding a match.
    pub unmatched: bool,
    /// The order.
    pub sort: Sort,
    /// Turned round. The route turns only `released` (`desc=0`, earliest first); a page's sort bar turns any of the
    /// orders it offers.
    pub turned: bool,
    /// How many.
    pub limit: usize,
    /// How many to skip.
    pub offset: usize,
}

fn number<T: std::str::FromStr>(q: &[(String, String)], name: &str) -> Result<Option<T>, Fail> {
    match first(q, name).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => v.parse().map(Some).map_err(|_| Fail::bad(format!("{name} is a number"))),
    }
}

fn flag(q: &[(String, String)], name: &str) -> bool {
    matches!(first(q, name), Some("1" | "true"))
}

impl Ask {
    /// Reads a call's query: 400 for a sort that is none of ours or a number that isn't one.
    pub fn of(q: &[(String, String)]) -> Result<Ask, Fail> {
        let text = |n: &str| first(q, n).unwrap_or("").trim().to_string();
        let min_rating = number::<f64>(q, "minRating")?.unwrap_or(0.0);
        let limit = number::<i64>(q, "limit")?.unwrap_or(PAGE as i64);
        let offset = number::<i64>(q, "offset")?.unwrap_or(0);
        if limit < 0 || offset < 0 {
            return Err(Fail::bad("limit and offset are not negative"));
        }
        let sort = Sort::of(first(q, "sort").unwrap_or(""))?;
        Ok(Ask {
            library: first(q, "library").filter(|l| !l.is_empty()).map(str::to_string),
            console: text("console"),
            consoles: vec![],
            words: text("q").to_lowercase().split_whitespace().map(str::to_string).collect(),
            genre: text("genre").to_lowercase(),
            series: text("series").to_lowercase(),
            decade: number(q, "decade")?,
            players: number(q, "players")?,
            min_rating,
            year: None,
            favourite: flag(q, "favourite"),
            played: false,
            but: None,
            unmatched: flag(q, "unmatched"),
            turned: sort == Sort::Released && first(q, "desc") == Some("0"),
            sort,
            limit: if limit == 0 { PAGE } else { (limit as usize).min(PAGE_MOST) },
            offset: offset as usize,
        })
    }
}

/// The games libraries this person may open.
pub async fn games_libraries(host: &HostClient) -> Result<Vec<Library>, Fail> {
    Ok(host.list_libraries().await?.libraries.into_iter().filter(|l| l.kind == "games").collect())
}

/// The part of a query that says which games: what it reads and its conditions, with their values.
fn which(a: &Ask, user: i64, libs: &[i64]) -> (String, Vec<Sql>) {
    let marks = libs.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let mut sql = format!(
        "FROM wittyplay_game_index i
         LEFT JOIN wittyplay_game_meta m ON m.item_id = i.item_id AND m.user_id = ?
         LEFT JOIN wittyplay_game_details d ON d.item_id = i.item_id
         WHERE i.library_id IN ({marks})"
    );
    let mut args = vec![Sql::Integer(user)];
    let mut and = |cond: &str, v: Option<Sql>| {
        sql.push_str(" AND ");
        sql.push_str(cond);
        args.extend(v);
    };
    if !a.console.is_empty() {
        and("i.console = ?", Some(Sql::Text(a.console.clone())));
    }
    if !a.consoles.is_empty() {
        // the ids are the console table's own words, never what someone typed
        let marks = a.consoles.iter().map(|k| format!("'{}'", k.replace('\'', "''"))).collect::<Vec<_>>().join(",");
        and(&format!("i.console IN ({marks})"), None);
    }
    for w in &a.words {
        and("instr(i.names, ?) > 0", Some(Sql::Text(w.clone())));
    }
    if !a.genre.is_empty() {
        and("instr(char(10) || i.genre_key || char(10), char(10) || ? || char(10)) > 0", Some(Sql::Text(a.genre.clone())));
    }
    if let Some(d) = a.decade {
        and("i.year IS NOT NULL AND i.year / 10 * 10 = ?", Some(Sql::Integer(d)));
    }
    if a.min_rating > 0.0 {
        and("i.score IS NOT NULL AND i.score >= ?", Some(Sql::Real(a.min_rating)));
    }
    if let Some(y) = a.year {
        and("i.year = ?", Some(Sql::Integer(y)));
    }
    if a.played {
        and("COALESCE(m.last_played, 0) > 0", None);
    }
    if let Some(id) = a.but {
        and("i.item_id != ?", Some(Sql::Integer(id)));
    }
    if a.favourite {
        and("COALESCE(m.favourite, 0) != 0", None);
    }
    // what a lookup found: SQLite folds the case of ASCII letters only
    if !a.series.is_empty() {
        and("lower(d.franchise) = ?", Some(Sql::Text(a.series.clone())));
    }
    if let Some(p) = a.players {
        and("d.players >= ?", Some(Sql::Integer(p)));
    }
    if a.unmatched {
        and("d.status = ? AND d.match_source = ''", Some(Sql::Text(crate::details::DONE.into())));
    }
    (sql, args)
}

/// How a sort orders the games: a game with nothing to order by comes last whichever way round, and equal games are by
/// title.
fn order_by(sort: Sort, turned: bool) -> String {
    let way = |first: &str, usual: &str, other: &str| {
        format!("{first} IS NULL, {first} {}, i.title_key, i.item_id", if turned { other } else { usual })
    };
    match sort {
        Sort::Title if turned => "i.title_key DESC, i.item_id DESC".into(),
        Sort::Title => "i.title_key, i.item_id".into(),
        Sort::Released => way("i.year", "DESC", "ASC"),
        Sort::Rating => way("i.score", "DESC", "ASC"),
        Sort::Added => way("i.added", "DESC", "ASC"),
        Sort::Played => "COALESCE(m.plays, 0) DESC, COALESCE(m.last_played, 0) DESC, i.title_key, i.item_id".into(),
        Sort::Favourites => {
            "COALESCE(m.favourite, 0) != 0 DESC, CASE WHEN COALESCE(m.favourite, 0) != 0 THEN m.last_played ELSE 0 END DESC, i.title_key, i.item_id".into()
        }
        Sort::LastPlayed => "COALESCE(m.last_played, 0) DESC, i.item_id DESC".into(),
        Sort::Era => format!("{}, i.title_key, i.item_id", era_rank()),
    }
}

/// A console's place among the eras, oldest first, as SQL; a console with no era comes last.
fn era_rank() -> String {
    use crate::sources::online::ERA_ORDER;
    let mut out = "CASE i.console".to_string();
    for k in wittyplay_core::consoles::all().iter() {
        if let Some(n) = ERA_ORDER.iter().position(|e| *e == crate::consoles::era_and_ports(&k.id).0) {
            out += &format!(" WHEN '{}' THEN {n}", k.id.replace('\'', "''"));
        }
    }
    out + &format!(" ELSE {} END", ERA_ORDER.len())
}

/// The games a call asks for, in order: all of them, or only a page.
fn find(app: &App, a: &Ask, user: i64, libs: &[i64], page: Option<(usize, usize)>) -> Result<Vec<i64>, Fail> {
    let (from, mut args) = which(a, user, libs);
    let mut sql = format!("SELECT i.item_id {from} ORDER BY {}", order_by(a.sort, a.turned));
    if let Some((limit, offset)) = page {
        sql.push_str(" LIMIT ? OFFSET ?");
        args.extend([Sql::Integer(limit as i64), Sql::Integer(offset as i64)]);
    }
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read that", e);
    let db = app.db()?;
    let c = db.lock();
    let mut st = c.prepare_cached(&sql).map_err(fail)?;
    let rows = st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, i64>(0)).map_err(fail)?;
    Ok(rows.flatten().collect())
}

/// How many games a call asks for.
fn count(app: &App, a: &Ask, user: i64, libs: &[i64]) -> Result<usize, Fail> {
    let (from, args) = which(a, user, libs);
    let n = app
        .db()?
        .lock()
        .query_row(&format!("SELECT COUNT(*) {from}"), rusqlite::params_from_iter(args), |r| r.get::<_, i64>(0))
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    Ok(n as usize)
}

/// Reads the libraries into the index (the module reads every game of them; what a person sees is cut later). One
/// library asked for by name that can't be read is an answer; among all of them it is left out.
async fn ready(app: &App, module: &HostClient, libs: &[String], single: bool) -> Result<Vec<i64>, Fail> {
    let mut out = vec![];
    for l in libs {
        match gameindex::ensure(app, module, l).await {
            Ok(()) => out.extend(l.parse::<i64>()),
            Err(p) if single => {
                return Err(match p.status {
                    403 | 404 => Fail::not_found("library not found"),
                    _ => Fail::failed("the server couldn't list the games", p),
                });
            }
            Err(e) => tracing::warn!(cat = "games", library = %l, err = %e, "a games library couldn't be read"),
        }
    }
    Ok(out)
}

/// One page of the games someone may see.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// The games, in order.
    pub ids: Vec<i64>,
    /// There are more after them.
    pub more: bool,
    /// How many there are in all; `None` when counting them would mean asking the host about every one.
    pub total: Option<usize>,
}

/// The libraries a call is about, read into the index: the one it names, if the person may open it, or all of theirs.
pub async fn libraries_of(app: &App, host: &HostClient, module: &HostClient, library: Option<&str>) -> Result<Vec<i64>, Fail> {
    let all = games_libraries(host).await?;
    let names: Vec<String> = all.into_iter().map(|l| l.id).filter(|l| library.is_none_or(|x| x == l)).collect();
    ready(app, module, &names, library.is_some()).await
}

/// One page of games for a page's source. It reads that page and no more: a profile with limits has its games asked
/// of the host in lots, only until the page is full.
pub async fn page_of(app: &App, host: &HostClient, (user, limited): (i64, bool), libs: &[i64], a: &Ask) -> Result<Found, Fail> {
    if libs.is_empty() {
        return Ok(Found::default());
    }
    if !limited {
        let mut ids = find(app, a, user, libs, Some((a.limit + 1, a.offset)))?;
        let more = ids.len() > a.limit;
        ids.truncate(a.limit);
        // a first page that holds everything needs no count
        let total = if !more && (a.offset == 0 || !ids.is_empty()) { a.offset + ids.len() } else { count(app, a, user, libs)? };
        return Ok(Found { ids, more, total: Some(total) });
    }
    let found = find(app, a, user, libs, None)?;
    let (mut ids, mut seen, mut whole) = (vec![], 0, true);
    for lot in found.chunks(LOT) {
        if ids.len() > a.limit {
            whole = false;
            break;
        }
        let ok = gameindex::visible(host, lot).await?;
        for id in lot.iter().filter(|i| ok.contains(i)) {
            seen += 1;
            if seen > a.offset && ids.len() <= a.limit {
                ids.push(*id);
            }
        }
    }
    let more = ids.len() > a.limit;
    ids.truncate(a.limit);
    Ok(Found { ids, more, total: whole.then_some(seen) })
}

/// How many games the host is asked about at a time.
const LOT: usize = 500;
/// The most games of a profile with limits that are counted one console at a time.
const COUNT_MOST: usize = 2000;

/// How many games of each console the libraries hold, as far as the person may see. For a profile with limits and many
/// games, a console is only known to have some (0): the host isn't asked about every game.
pub async fn console_counts(
    app: &App,
    host: &HostClient,
    limited: bool,
    libs: &[i64],
) -> Result<std::collections::BTreeMap<String, i64>, Fail> {
    let mut out = std::collections::BTreeMap::new();
    if libs.is_empty() {
        return Ok(out);
    }
    let marks = libs.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read that", e);
    let db = app.db()?;
    if !limited {
        let c = db.lock();
        let sql =
            format!("SELECT console, COUNT(*) FROM wittyplay_game_index WHERE library_id IN ({marks}) AND console != '' GROUP BY console");
        let mut st = c.prepare(&sql).map_err(fail)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(fail)?;
        out.extend(rows.flatten());
        return Ok(out);
    }
    let all: Vec<(String, i64)> = {
        let c = db.lock();
        let sql =
            format!("SELECT console, item_id FROM wittyplay_game_index WHERE library_id IN ({marks}) AND console != '' ORDER BY console");
        let mut st = c.prepare(&sql).map_err(fail)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(fail)?;
        rows.flatten().collect()
    };
    if all.len() <= COUNT_MOST {
        let ids: Vec<i64> = all.iter().map(|(_, id)| *id).collect();
        let ok = gameindex::visible(host, &ids).await?;
        for (k, _) in all.into_iter().filter(|(_, id)| ok.contains(id)) {
            *out.entry(k).or_default() += 1;
        }
        return Ok(out);
    }
    for of in all.chunk_by(|a, b| a.0 == b.0) {
        for lot in of.chunks(LOT) {
            let ids: Vec<i64> = lot.iter().map(|(_, id)| *id).collect();
            if !gameindex::visible(host, &ids).await?.is_empty() {
                out.insert(of[0].0.clone(), 0);
                break;
            }
        }
    }
    Ok(out)
}

/// `GET /games`: a page of games, `{items, total, offset, limit}`, in the libraries this person may open.
pub async fn do_list(app: &App, host: &HostClient, module: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let a = Ask::of(q)?;
    let all = games_libraries(host).await?;
    let names: Vec<String> = match &a.library {
        Some(l) => {
            if !all.iter().any(|x| &x.id == l) {
                return Err(Fail::not_found("library not found"));
            }
            vec![l.clone()]
        }
        None => all.into_iter().map(|l| l.id).collect(),
    };
    let libs = ready(app, module, &names, a.library.is_some()).await?;
    let (ids, total) = if libs.is_empty() {
        (vec![], 0)
    } else if who.limited {
        // the host says which of them this profile may see
        let found = find(app, &a, who.id, &libs, None)?;
        let ok = gameindex::visible(host, &found).await?;
        let seen: Vec<i64> = found.into_iter().filter(|i| ok.contains(i)).collect();
        let total = seen.len();
        (seen.into_iter().skip(a.offset).take(a.limit).collect(), total)
    } else {
        (find(app, &a, who.id, &libs, Some((a.limit, a.offset)))?, count(app, &a, who.id, &libs)?)
    };
    let (mut shapes, mine) = (gameindex::shapes(app, &ids)?, mine_of(app, who.id)?);
    let items: Vec<Value> =
        ids.iter().filter_map(|id| shapes.remove(id).map(|s| card(s, &mine.get(id).copied().unwrap_or_default()))).collect();
    Ok((200, json!({"items": items, "total": total, "offset": a.offset, "limit": a.limit})))
}

/// `GET /games/{id}`: one game, if this person may see it.
pub async fn do_get(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let n = path_int(id, "id").map_err(|_| Fail::not_found("not found"))?;
    let it = match host.get_item(&n.to_string(), &GetItemParams { detail: Some(true), ..Default::default() }).await {
        Ok(it) => it,
        Err(e) if e.status == 404 || e.status == 403 => return Err(Fail::not_found("not found")),
        Err(e) => return Err(Fail::failed("the server couldn't say what this game is just now", e)),
    };
    if !is_game(&it) {
        return Err(Fail::not_found("not found"));
    }
    let m: Mine = mine_of(app, who.id)?.get(&n).copied().unwrap_or_default();
    Ok((200, card(crate::gameindex_shape::shape(&it), &m)))
}

/// `GET /libraries`: the games libraries this person may open, with how many games each holds. Where its files are
/// is the server's to say, so `paths` is empty.
pub async fn do_libraries(app: &App, host: &HostClient, module: &HostClient, who: &Who) -> Done {
    let mut out = vec![];
    for l in games_libraries(host).await? {
        let mut count = 0usize;
        if let Ok(ids) = ready(app, module, std::slice::from_ref(&l.id), false).await
            && let Some(lib) = ids.first()
        {
            let a = Ask::of(&[]).map_err(|_| Fail::bad("?"))?;
            if who.limited {
                let found = find(app, &a, who.id, &[*lib], None)?;
                count = gameindex::visible(host, &found).await?.len();
            } else {
                count = self::count(app, &a, who.id, &[*lib])?.min(READ_MOST);
            }
        }
        out.push(json!({
            "id": l.id.parse::<i64>().unwrap_or(0),
            "name": l.name,
            "type": "games",
            "paths": [],
            "createdAt": l.created_at.as_second(),
            "lastScanAt": l.last_scan_at.map(|t| t.as_second()),
            "scanning": l.scanning || app.scans.of(&l.id).is_some(),
            "itemCount": count,
        }));
    }
    Ok((200, Value::Array(out)))
}

async fn list_games(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_list(&app, cx.host(), cx.host_as_module(), &Who::of(&app, &cx)?, &q).await))
}
async fn get_game(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&app, &cx)?, &id).await))
}
async fn list_libraries(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_libraries(&app, cx.host(), cx.host_as_module(), &who).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::{note_game_played, set_game_meta_column};
    use crate::testhost::serve;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
    use witty::host::{HostApi, Item, ItemDetail, ItemFile, ItemPage, Libraries, ListItemsParams};

    fn person(id: i64, kind: &str) -> Who {
        Who { id, name: format!("p{id}"), admin: false, profile: kind.into(), limits: vec![], limited: kind == "kids" }
    }

    /// A game of a library; its detail has the score and genres.
    fn game(
        id: i64,
        title: &str,
        (console, library): (&str, &str),
        year: Option<i64>,
        added: i64,
        score: Option<f64>,
        genres: &[&str],
    ) -> Item {
        Item {
            id: id.to_string(),
            library: library.into(),
            kind: "game".into(),
            module: Some("wittyplay".into()),
            module_kind: Some("game".into()),
            title: title.into(),
            year,
            added: witty::Timestamp::from_second(added).ok(),
            pictures: Some(witty::host::ItemPictures { poster: Some(id.to_string()), ..Default::default() }),
            files: vec![ItemFile {
                index: 0,
                name: "g.rom".into(),
                path: format!("/g/{id}.rom"),
                size: 10,
                mime: None,
                ..Default::default()
            }],
            fields: [("wittyplay.console".to_string(), json!(console))].into(),
            detail: Some(ItemDetail { score, genres: genres.iter().map(|g| g.to_string()).collect(), ..Default::default() }),
            ..Default::default()
        }
    }

    /// Library 1 (games), 2 (games, not for Kids profiles) and 3 (films). Game 12 is not for Kids profiles either.
    /// Pages of two, so that paging through the host is exercised.
    #[derive(Clone)]
    struct Fake {
        who: Arc<AtomicI64>,
        /// Answers as the module itself, which sees every game.
        module: bool,
        /// How many times the games were listed (a call with `ids` is a check of access, not a listing).
        lists: Arc<AtomicUsize>,
        /// The host's items, which a test changes as a scan would.
        store: Arc<Mutex<Vec<Item>>>,
    }

    impl Fake {
        fn new(who: Arc<AtomicI64>) -> Self {
            let mut moth = game(13, "Moth Racer", ("nes", "1"), Some(1987), 100, Some(6.5), &["Racing", "Arcade"]);
            moth.fields.insert("wittyplay.titleEnglish".into(), json!("Night Flyer"));
            let store = vec![
                game(7, "Star Tide", ("snes", "1"), Some(1993), 300, Some(8.0), &["racing"]),
                game(12, "Grown-up game", ("snes", "1"), Some(1994), 200, Some(9.0), &[]),
                moth,
                game(14, "apple quest", ("nes", "1"), None, 400, None, &[]),
                game(20, "Zed", ("gb", "2"), Some(2001), 50, Some(7.0), &[]),
                Item { id: "9".into(), library: "1".into(), kind: "movie".into(), title: "A movie".into(), ..Default::default() },
            ];
            Fake { who, module: false, lists: Default::default(), store: Arc::new(Mutex::new(store)) }
        }
        fn items(&self) -> Vec<Item> {
            let kid = !self.module && self.who.load(Ordering::SeqCst) == 4;
            let all = self.store.lock().unwrap().clone();
            all.into_iter().filter(|i| !(kid && (i.id == "12" || i.library == "2"))).collect()
        }
    }

    impl HostApi for Fake {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
            self.items().into_iter().find(|i| i.id == id).ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
        }
        async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
            let ids: Option<Vec<String>> = q.ids.as_ref().map(|s| s.split(',').map(str::to_string).collect());
            if ids.is_none() {
                self.lists.fetch_add(1, Ordering::SeqCst);
            }
            let all: Vec<Item> = self
                .items()
                .into_iter()
                .filter(|i| {
                    q.library.as_ref().is_none_or(|l| &i.library == l)
                        && q.module.as_ref().is_none_or(|m| i.module.as_ref() == Some(m))
                        && q.module_kind.as_ref().is_none_or(|k| i.module_kind.as_ref() == Some(k))
                })
                .filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id)))
                .collect();
            let from: usize = q.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0);
            let size = if ids.is_some() { 500 } else { 2 };
            let items: Vec<Item> = all.iter().skip(from).take(size).cloned().collect();
            let next = (from + size < all.len()).then(|| (from + size).to_string());
            Ok(ItemPage { items, next })
        }
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            let kid = !self.module && self.who.load(Ordering::SeqCst) == 4;
            let l =
                |id: &str, name: &str, kind: &str| Library { id: id.into(), name: name.into(), kind: kind.into(), ..Default::default() };
            let mut libraries = vec![l("1", "Games", "games")];
            if !kid {
                libraries.push(l("2", "More games", "games"));
            }
            libraries.push(l("3", "Movies", "movies"));
            Ok(Libraries { libraries })
        }
    }

    struct World {
        app: App,
        host: HostClient,
        module: HostClient,
        fake: Fake,
        who: Arc<AtomicI64>,
        _dir: tempfile::TempDir,
        _sock: tempfile::TempDir,
        _sock2: tempfile::TempDir,
    }

    /// Person 2 plays Moth Racer three times and Star Tide once, and keeps Star Tide and Zed as favourites; lookups found Star
    /// Tide (two players, series "Tide") and Moth Racer (one player, same series, no match), and haven't been to apple quest.
    async fn world() -> World {
        let who = Arc::new(AtomicI64::new(2));
        let fake = Fake::new(who.clone());
        let (sock, host) = serve(fake.clone()).await;
        let (sock2, module) = serve(Fake { module: true, ..fake.clone() }).await;
        let dir = tempfile::tempdir().unwrap();
        let app = crate::engine::coretest::test_app(dir.path());
        for _ in 0..3 {
            note_game_played(&app, 2, 13).unwrap();
        }
        note_game_played(&app, 2, 7).unwrap();
        set_game_meta_column(&app, 2, 7, "favourite", &1i64).unwrap();
        set_game_meta_column(&app, 2, 20, "favourite", &1i64).unwrap();
        {
            let db = app.db().unwrap();
            let c = db.lock();
            for (id, players, franchise, status, source) in
                [(7, 2, "Tide", "done", "a-source"), (13, 1, "Tide", "done", ""), (14, 0, "", "pending", "")]
            {
                c.execute(
                    "INSERT INTO wittyplay_game_details(item_id, library_id, players, franchise, status, match_source) VALUES(?,?,?,?,?,?)",
                    rusqlite::params![id, 1, players, franchise, status, source],
                )
                .unwrap();
            }
        }
        World { app, host, module, fake, who, _dir: dir, _sock: sock, _sock2: sock2 }
    }

    fn qs(s: &str) -> Vec<(String, String)> {
        s.split('&')
            .filter(|p| !p.is_empty())
            .map(|p| p.split_once('=').map_or((p.into(), String::new()), |(k, v)| (k.into(), v.replace('+', " "))))
            .collect()
    }

    impl World {
        async fn page(&self, who: &Who, query: &str) -> Value {
            self.who.store(who.id, Ordering::SeqCst);
            do_list(&self.app, &self.host, &self.module, who, &qs(query)).await.unwrap_or_else(|e| panic!("{query}: {e:?}")).1
        }
        async fn ids(&self, who: &Who, query: &str) -> Vec<i64> {
            self.page(who, query).await["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect()
        }
        async fn refused(&self, who: &Who, query: &str) -> Fail {
            self.who.store(who.id, Ordering::SeqCst);
            do_list(&self.app, &self.host, &self.module, who, &qs(query)).await.unwrap_err()
        }
    }

    fn alex() -> Who {
        person(2, "adult")
    }

    /// A to Z, whatever the case, and it is the order when none is asked for. Films are not games.
    #[tokio::test]
    async fn sort_title_is_a_to_z() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=title").await, [14, 12, 13, 7, 20]);
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 13, 7, 20]);
    }

    /// Released, latest first and (desc=0) earliest first, by release year; a game with no year is last in both.
    #[tokio::test]
    async fn sort_released_either_way_round() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=released").await, [20, 12, 7, 13, 14]);
        assert_eq!(w.ids(&alex(), "sort=released&desc=0").await, [13, 7, 12, 20, 14]);
    }

    /// Highest rated first; an unrated game is last.
    #[tokio::test]
    async fn sort_rating_is_highest_first() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=rating").await, [12, 7, 20, 13, 14]);
    }

    /// Recently added first.
    #[tokio::test]
    async fn sort_added_is_newest_addition_first() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=added").await, [14, 7, 12, 13, 20]);
    }

    /// Most played by this person first; what they never played follows by title.
    #[tokio::test]
    async fn sort_played_is_this_persons_plays() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=played").await, [13, 7, 14, 12, 20]);
        // someone else's plays are their own
        assert_eq!(w.ids(&person(3, "adult"), "sort=played").await, [14, 12, 13, 7, 20]);
    }

    /// This person's favourites first (the one played last first), then the rest by title.
    #[tokio::test]
    async fn sort_favourites_puts_favourites_first() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=favourites").await, [7, 20, 14, 12, 13]);
        assert_eq!(w.ids(&alex(), "favourite=1").await, [7, 20]);
        assert!(w.ids(&person(3, "adult"), "favourite=1").await.is_empty());
    }

    /// One library, one console, or both.
    #[tokio::test]
    async fn filter_by_library_and_console() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "library=2").await, [20]);
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 12, 13, 7]);
        assert_eq!(w.ids(&alex(), "console=nes").await, [14, 13]);
        assert_eq!(w.ids(&alex(), "library=1&console=gb").await, Vec::<i64>::new());
        assert_eq!(w.page(&alex(), "console=nope").await["total"], 0);
    }

    /// Every word has to be in a game's title or another name of it, whatever the case.
    #[tokio::test]
    async fn search_finds_words_in_names() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "q=moth").await, [13]);
        assert_eq!(w.ids(&alex(), "q=STAR+tide").await, [7]);
        assert_eq!(w.ids(&alex(), "q=star+moth").await, Vec::<i64>::new());
        assert_eq!(w.ids(&alex(), "q=night").await, [13], "its English name");
        assert_eq!(w.ids(&alex(), "q=+").await.len(), 5, "nothing to look for narrows nothing");
    }

    /// Genre, decade, rating at least, series, players and unmatched.
    #[tokio::test]
    async fn filter_by_genre_decade_rating_series_players_and_unmatched() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "genre=RACING").await, [13, 7]);
        assert_eq!(w.ids(&alex(), "genre=arcade").await, [13]);
        assert_eq!(w.ids(&alex(), "decade=1990").await, [12, 7]);
        assert_eq!(w.ids(&alex(), "decade=1980").await, [13]);
        assert_eq!(w.ids(&alex(), "minRating=7&sort=rating").await, [12, 7, 20]);
        assert_eq!(w.ids(&alex(), "series=tide").await, [13, 7]);
        assert_eq!(w.ids(&alex(), "players=2").await, [7]);
        assert_eq!(w.ids(&alex(), "players=1").await, [13, 7]);
        assert_eq!(w.ids(&alex(), "unmatched=1").await, [13], "looked up, and nothing found");
        assert_eq!(w.ids(&alex(), "console=nes&genre=racing&minRating=6").await, [13]);
    }

    /// A page of the order, with how many there are in all; past the end is empty; the most is 500.
    #[tokio::test]
    async fn paging() {
        let w = world().await;
        let p = w.page(&alex(), "limit=2&offset=1").await;
        assert_eq!((p["total"].clone(), p["offset"].clone(), p["limit"].clone()), (json!(5), json!(1), json!(2)));
        let ids: Vec<i64> = p["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, [12, 13]);
        let end = w.page(&alex(), "limit=2&offset=9").await;
        assert_eq!((end["items"].clone(), end["total"].clone()), (json!([]), json!(5)));
        assert_eq!(w.page(&alex(), "limit=9999").await["limit"], 500);
        assert_eq!(w.page(&alex(), "").await["limit"], 50);
    }

    /// A sort or number that isn't one is refused; so is a library that isn't there.
    #[tokio::test]
    async fn refuses_what_it_cannot_do() {
        let w = world().await;
        assert_eq!(w.refused(&alex(), "sort=sideways").await.status, 400);
        assert_eq!(w.refused(&alex(), "limit=many").await.status, 400);
        assert_eq!(w.refused(&alex(), "offset=-1").await.status, 400);
        assert_eq!(w.refused(&alex(), "decade=old").await.status, 400);
        assert_eq!(w.refused(&alex(), "library=99").await.status, 404);
        assert_eq!(w.refused(&alex(), "library=3").await.status, 404, "movies are not a games library");
    }

    /// A Kids profile sees what the host shows it: not game 12, not library 2, and asking for that library is 404.
    #[tokio::test]
    async fn a_kids_profile_sees_only_what_the_host_shows() {
        let w = world().await;
        let kit = person(4, "kids");
        assert_eq!(w.ids(&kit, "").await, [14, 13, 7]);
        assert_eq!(w.page(&kit, "").await["total"], 3);
        assert_eq!(w.refused(&kit, "library=2").await.status, 404);
        assert_eq!(w.ids(&kit, "sort=rating").await, [7, 13, 14]);
    }

    /// A game as the pages draw it, with this person's marks and not anyone else's.
    #[tokio::test]
    async fn a_game_is_drawn_as_the_pages_expect() {
        let w = world().await;
        let page = w.page(&alex(), "q=moth").await;
        let g = &page["items"][0];
        assert_eq!(g["id"], 13);
        assert_eq!(g["libraryId"], 1);
        assert_eq!(g["kind"], "game");
        assert_eq!(g["console"], "nes");
        assert_eq!(g["title"], "Moth Racer");
        assert_eq!(g["sortTitle"], "Moth Racer");
        assert_eq!(g["year"], 1987);
        assert_eq!(g["rating"], 6.5);
        assert_eq!(g["genres"], json!(["Racing", "Arcade"]));
        assert_eq!(g["poster"], "/api/v2/pictures/13");
        assert_eq!(g["path"], "/g/13.rom");
        assert_eq!(g["sizeBytes"], 10);
        assert_eq!(g["addedAt"], 100);
        assert_eq!(g["titles"], json!({"english": "Night Flyer"}));
        assert_eq!((g["favourite"].clone(), g["plays"].clone()), (json!(false), json!(3)));
        let other = w.page(&person(3, "adult"), "q=moth").await;
        assert_eq!(other["items"][0]["plays"], 0);
        // a game with no rating or year says so
        let bare = &w.page(&alex(), "q=apple").await["items"][0];
        assert_eq!((bare["rating"].clone(), bare["year"].clone()), (Value::Null, Value::Null));
    }

    /// One game by its number, only if the person may see it and it is a game.
    #[tokio::test]
    async fn get_one_game() {
        let w = world().await;
        let (code, g) = do_get(&w.app, &w.host, &alex(), "7").await.unwrap();
        assert_eq!((code, g["title"].clone(), g["favourite"].clone()), (200, json!("Star Tide"), json!(true)));
        for (who, id) in [(alex(), "9"), (alex(), "99"), (alex(), "abc"), (alex(), "0"), (person(4, "kids"), "12")] {
            w.who.store(who.id, Ordering::SeqCst);
            assert_eq!(do_get(&w.app, &w.host, &who, id).await.unwrap_err().status, 404, "{id}");
        }
    }

    /// The games libraries the person may open, with how many games each holds; films are not listed.
    #[tokio::test]
    async fn libraries_are_the_games_ones_the_person_may_open() {
        let w = world().await;
        w.who.store(2, Ordering::SeqCst);
        let (_, v) = do_libraries(&w.app, &w.host, &w.module, &person(2, "adult")).await.unwrap();
        let v = v.as_array().unwrap();
        assert_eq!(
            v.iter()
                .map(|l| (l["id"].as_i64().unwrap(), l["itemCount"].as_i64().unwrap(), l["type"].as_str().unwrap()))
                .collect::<Vec<_>>(),
            [(1, 4, "games"), (2, 1, "games")]
        );
        assert_eq!((&v[0]["name"], &v[0]["scanning"]), (&json!("Games"), &json!(false)));
        w.app.scans.on_progress(&json!({"library": "1", "scan": "s"}));
        w.who.store(4, Ordering::SeqCst);
        let (_, v) = do_libraries(&w.app, &w.host, &w.module, &person(4, "kids")).await.unwrap();
        assert_eq!(
            v.as_array().unwrap().iter().map(|l| (l["id"].clone(), l["itemCount"].clone())).collect::<Vec<_>>(),
            [(json!(1), json!(3))]
        );
        assert_eq!(v[0]["scanning"], true);
    }

    fn lists(w: &World) -> usize {
        w.fake.lists.load(Ordering::SeqCst)
    }

    fn rows(w: &World, library: i64) -> i64 {
        w.app
            .db()
            .unwrap()
            .lock()
            .query_row("SELECT COUNT(*) FROM wittyplay_game_index WHERE library_id = ?", [library], |r| r.get(0))
            .unwrap()
    }

    fn change(data: &str) -> Value {
        serde_json::from_str(data).unwrap()
    }

    /// The first listing of a library reads it from the host; once it is warm, no listing, filter, search or sort of it
    /// (and not the libraries' counts) asks the host to list games again.
    #[tokio::test]
    async fn a_warm_index_never_asks_the_host_to_list_again() {
        let w = world().await;
        assert_eq!(lists(&w), 0, "nothing is read until a listing needs it");
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 12, 13, 7]);
        assert_eq!(rows(&w, 1), 4, "the library was read into the index (3 pages of the fake's two)");
        assert_eq!(rows(&w, 2), 0, "and only that one");
        let first = lists(&w);
        assert!(first > 0);
        for q in ["", "sort=rating", "q=moth", "genre=racing", "console=nes&sort=released", "limit=1&offset=2", "favourite=1", "library=1"]
        {
            w.ids(&alex(), q).await;
        }
        assert_eq!(rows(&w, 2), 1, "the other library was read when a listing of all needed it");
        let all = lists(&w);
        w.ids(&alex(), "sort=played").await;
        w.ids(&person(3, "adult"), "sort=added").await;
        do_libraries(&w.app, &w.host, &w.module, &alex()).await.unwrap();
        assert_eq!(lists(&w), all, "a warm index is not read again");
    }

    /// A game added or changed is read again and its row replaced, without reading the library again; one that is
    /// no longer a game is dropped.
    #[tokio::test]
    async fn item_added_and_changed_events_update_the_index() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 13, 7, 20]);
        let warm = lists(&w);
        // added
        w.fake.store.lock().unwrap().push(game(15, "Brand New", ("nes", "1"), Some(2000), 500, Some(5.0), &[]));
        gameindex::on_item_changed(&w.app, &w.module, &change(r#"{"item":"15","library":"1"}"#)).await;
        assert_eq!(w.ids(&alex(), "sort=added").await, [15, 14, 7, 12, 13, 20]);
        // changed: a new title, and a year
        w.fake.store.lock().unwrap().iter_mut().find(|i| i.id == "15").unwrap().title = "Newer Still".into();
        gameindex::on_item_changed(&w.app, &w.module, &change(r#"{"item":"15","library":"1"}"#)).await;
        assert_eq!(w.ids(&alex(), "q=newer").await, [15]);
        assert!(w.ids(&alex(), "q=brand").await.is_empty());
        // changed into something that is not a game
        w.fake.store.lock().unwrap().iter_mut().find(|i| i.id == "15").unwrap().module_kind = None;
        gameindex::on_item_changed(&w.app, &w.module, &change(r#"{"item":"15","library":"1"}"#)).await;
        assert!(!w.ids(&alex(), "").await.contains(&15));
        // an item of a library that was never read is left for when it is
        w.fake.store.lock().unwrap().push(game(30, "Elsewhere", ("gb", "9"), None, 1, None, &[]));
        gameindex::on_item_changed(&w.app, &w.module, &change(r#"{"item":"30","library":"9"}"#)).await;
        assert_eq!(rows(&w, 9), 0);
        assert_eq!(lists(&w), warm, "none of it read a library");
    }

    /// A removed game is gone from every listing, and a removed library with it.
    #[tokio::test]
    async fn removed_items_and_libraries_disappear() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 13, 7, 20]);
        w.fake.store.lock().unwrap().retain(|i| i.id != "13");
        gameindex::on_item_removed(&w.app, &change(r#"{"item":"13","library":"1"}"#));
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 7, 20]);
        assert!(w.ids(&alex(), "q=moth").await.is_empty());
        assert_eq!(w.page(&alex(), "").await["total"], 4);
        w.fake.store.lock().unwrap().retain(|i| i.library != "2");
        gameindex::on_library_removed(&w.app, &change(r#"{"library":"2","kind":"games"}"#));
        assert_eq!(rows(&w, 2), 0);
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 7]);
    }

    /// A scan's end makes the library be read whole again (events can be missed while the module is not running),
    /// and only when the next listing needs it.
    #[tokio::test]
    async fn a_finished_scan_reads_the_library_again_when_next_needed() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 12, 13, 7]);
        w.fake.store.lock().unwrap().push(game(16, "Missed", ("nes", "1"), None, 1, None, &[]));
        w.fake.store.lock().unwrap().retain(|i| i.id != "12");
        let before = lists(&w);
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 12, 13, 7], "no event said so yet");
        gameindex::on_scan_finished(&w.app, &change(r#"{"library":"1","added":1,"removed":1}"#));
        assert_eq!(lists(&w), before, "nothing is read until it is needed");
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 16, 13, 7]);
        assert!(lists(&w) > before);
    }

    /// What the module describes goes into the index as it is described.
    #[tokio::test]
    async fn a_described_game_is_in_the_index() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "library=1").await, [14, 12, 13, 7]);
        let mut it = game(7, "Star Tide", ("snes", "1"), Some(1993), 300, Some(8.0), &["racing"]);
        it.title = "Star Tide Deluxe".into();
        it.fields.insert("wittyplay.console".into(), json!("gba"));
        gameindex::note_item(&w.app, &it);
        assert_eq!(w.ids(&alex(), "console=gba").await, [7]);
        assert_eq!(w.ids(&alex(), "q=deluxe").await, [7]);
    }

    /// The index holds every game, and a profile with limits is still shown only what the host shows it, counted and paged
    /// the same; and a library it can't open is not there, however warm.
    #[tokio::test]
    async fn access_is_the_hosts_even_when_the_index_is_warm() {
        let w = world().await;
        // warm for everyone first, as an administrator's listing would
        assert_eq!(w.ids(&alex(), "").await, [14, 12, 13, 7, 20]);
        assert_eq!(rows(&w, 1) + rows(&w, 2), 5, "the index holds the game the profile may not see");
        let kit = person(4, "kids");
        let p = w.page(&kit, "limit=2&offset=1").await;
        assert_eq!(p["total"], 3);
        assert_eq!(p["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect::<Vec<_>>(), [13, 7]);
        assert_eq!(w.refused(&kit, "library=2").await.status, 404);
        assert_eq!(w.ids(&kit, "q=grown").await, Vec::<i64>::new());
        assert_eq!(w.ids(&kit, "sort=rating&minRating=7").await, [7]);
        // what the host stops showing a profile is gone from its listing at once, with nothing changed in the index
        w.fake.store.lock().unwrap().iter_mut().find(|i| i.id == "13").unwrap().library = "2".into();
        assert_eq!(w.ids(&kit, "").await, [14, 7], "13 is in a library the host hides now");
    }

    /// A source's page: one page and whether there is more, the same for a profile with limits, whose games are asked of
    /// the host; and how many games each console has, as far as each may see.
    #[tokio::test]
    async fn a_page_for_a_source_holds_what_the_person_may_see() {
        let w = world().await;
        let ask = |limit, offset| Ask { limit, offset, ..Ask::of(&[]).unwrap() };
        let libs = libraries_of(&w.app, &w.host, &w.module, None).await.unwrap();
        assert_eq!(libs, [1, 2]);
        let page = page_of(&w.app, &w.host, (2, false), &libs, &ask(2, 0)).await.unwrap();
        assert_eq!((page.ids, page.more, page.total), (vec![14, 12], true, Some(5)));
        let page = page_of(&w.app, &w.host, (2, false), &libs, &ask(2, 4)).await.unwrap();
        assert_eq!((page.ids, page.more, page.total), (vec![20], false, Some(5)));
        let counts = console_counts(&w.app, &w.host, false, &libs).await.unwrap();
        assert_eq!(counts.into_iter().collect::<Vec<_>>(), [("gb".into(), 1), ("nes".into(), 2), ("snes".into(), 2)]);

        w.who.store(4, Ordering::SeqCst);
        let page = page_of(&w.app, &w.host, (4, true), &[1], &ask(2, 0)).await.unwrap();
        assert_eq!((page.ids, page.more), (vec![14, 13], true));
        let page = page_of(&w.app, &w.host, (4, true), &[1], &ask(2, 2)).await.unwrap();
        assert_eq!((page.ids, page.more, page.total), (vec![7], false, Some(3)));
        let counts = console_counts(&w.app, &w.host, true, &[1]).await.unwrap();
        assert_eq!(counts.into_iter().collect::<Vec<_>>(), [("nes".into(), 2), ("snes".into(), 1)]);
    }
}
