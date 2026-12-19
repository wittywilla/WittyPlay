// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games the pages list and open: `GET /games` (a page of games, filtered and sorted),
//! `GET /games/{id}` (one game) and `GET /libraries` (the games libraries). Before module API 7
//! the server's own `/items` and `/libraries` routes answered these; now the module reads the
//! games from the host as the person asking (`cx.host()`, so what the person's profile may not
//! see, and the libraries it may not open, are never here) and answers in the shape the pages
//! draw: the numbers are numbers, and what the person keeps (favourite, plays) is on each game.
//!
//! The host's `listItems` has no sort, console or search, so a call reads the libraries a page at
//! a time (at most [`READ_MOST`] games) and cuts the answer here.

use super::AppState;
use crate::app::App;
use crate::gameitem::{GAME_KIND, item_console, item_number};
use crate::web::{Done, Fail, Who, done, first, path_int};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use witty::host::{GetItemParams, HostClient, Item, Library, ListItemsParams};
use witty::web::{Path, Query, Response, Router, State, get};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games", get(list_games)).route("/games/{id}", get(get_game)).route("/libraries", get(list_libraries))
}

/// The most games one call reads, in all the libraries it reads.
const READ_MOST: usize = 20_000;
/// A page of games when the call doesn't say, and the most it may ask for.
const PAGE: usize = 50;
const PAGE_MOST: usize = 500;

/// How a page of games is ordered. Each sort has one direction, the one people mean by its name; a game with nothing to
/// order by (no year, no rating) comes last, and equal games are in the order of their titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A to Z by sort title, whatever the case.
    Title,
    /// Newest release first.
    Newest,
    /// Oldest release first.
    Oldest,
    /// Highest rated first.
    Rating,
    /// Recently added to the library first.
    Added,
    /// Played most (by this person) first.
    Played,
    /// This person's favourites first, the one played last first among them.
    Favourites,
}

impl Sort {
    fn of(s: &str) -> Result<Sort, Fail> {
        Ok(match s {
            "" | "title" => Sort::Title,
            "newest" => Sort::Newest,
            "oldest" => Sort::Oldest,
            "rating" => Sort::Rating,
            "added" => Sort::Added,
            "played" => Sort::Played,
            "favourites" => Sort::Favourites,
            _ => return Err(Fail::bad("sort is title, newest, oldest, rating, added, played or favourites")),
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
    /// Only this person's favourites.
    pub favourite: bool,
    /// Only games a lookup finished for without finding a match.
    pub unmatched: bool,
    /// The order.
    pub sort: Sort,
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
        Ok(Ask {
            library: first(q, "library").filter(|l| !l.is_empty()).map(str::to_string),
            console: text("console"),
            words: text("q").to_lowercase().split_whitespace().map(str::to_string).collect(),
            genre: text("genre").to_lowercase(),
            series: text("series").to_lowercase(),
            decade: number(q, "decade")?,
            players: number(q, "players")?,
            min_rating,
            favourite: flag(q, "favourite"),
            unmatched: flag(q, "unmatched"),
            sort: Sort::of(first(q, "sort").unwrap_or(""))?,
            limit: if limit == 0 { PAGE } else { (limit as usize).min(PAGE_MOST) },
            offset: offset as usize,
        })
    }
}

/// What a person keeps about a game, as far as listing reads it.
#[derive(Debug, Clone, Copy, Default)]
struct Mine {
    favourite: bool,
    plays: i64,
    last_played: i64,
}

/// What a lookup found, as far as listing reads it.
#[derive(Debug, Clone, Default)]
struct Found {
    players: i64,
    franchise: String,
    unmatched: bool,
}

/// This person's favourites and plays, by game.
fn mine_of(app: &App, user: i64) -> Result<HashMap<i64, Mine>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read that", e);
    let mut st = c.prepare("SELECT item_id, favourite, plays, last_played FROM wittyplay_game_meta WHERE user_id = ?").map_err(fail)?;
    let rows = st
        .query_map([user], |r| {
            Ok((r.get::<_, i64>(0)?, Mine { favourite: r.get::<_, i64>(1)? != 0, plays: r.get(2)?, last_played: r.get(3)? }))
        })
        .map_err(fail)?;
    Ok(rows.flatten().collect())
}

/// What lookups found, by game.
fn found_of(app: &App) -> Result<HashMap<i64, Found>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read that", e);
    let mut st = c.prepare("SELECT item_id, players, franchise, status, match_source FROM wittyplay_game_details").map_err(fail)?;
    let rows = st
        .query_map([], |r| {
            let done = r.get::<_, String>(3)? == crate::details::DONE;
            Ok((
                r.get::<_, i64>(0)?,
                Found { players: r.get(1)?, franchise: r.get(2)?, unmatched: done && r.get::<_, String>(4)?.is_empty() },
            ))
        })
        .map_err(fail)?;
    Ok(rows.flatten().collect())
}

/// The games libraries this person may open.
async fn games_libraries(host: &HostClient) -> Result<Vec<Library>, Fail> {
    Ok(host.list_libraries().await?.libraries.into_iter().filter(|l| l.kind == "games").collect())
}

/// Every game of a library, a page at a time (with the detail the sorts need).
async fn read_games(host: &HostClient, library: &str, most: usize) -> Result<Vec<Item>, Problem> {
    let mut out = vec![];
    let mut cursor = None;
    loop {
        let q = ListItemsParams {
            library: Some(library.into()),
            kind: Some(GAME_KIND.into()),
            limit: Some(500),
            cursor: cursor.clone(),
            detail: Some(true),
            ..Default::default()
        };
        let p = host.list_items(&q).await?;
        out.extend(p.items.into_iter().filter(|i| i.kind == GAME_KIND && i.id.parse::<i64>().is_ok()));
        match p.next {
            Some(n) if !n.is_empty() && out.len() < most => cursor = Some(n),
            _ => break,
        }
    }
    Ok(out)
}

fn year(it: &Item) -> Option<i64> {
    it.year.or(it.detail.as_ref().and_then(|d| d.year)).filter(|y| *y > 0)
}

fn score(it: &Item) -> Option<f64> {
    it.detail.as_ref().and_then(|d| d.score).or_else(|| it.fields.get("wittyplay.rating").and_then(Value::as_f64)).filter(|s| *s > 0.0)
}

fn genres(it: &Item) -> Vec<String> {
    let mut out: Vec<String> = it.detail.as_ref().map(|d| d.genres.clone()).unwrap_or_default();
    if let Some(gs) = it.fields.get("wittyplay.genres").and_then(Value::as_array) {
        for g in gs.iter().filter_map(Value::as_str).filter(|g| !g.is_empty()) {
            if !out.iter().any(|x| x == g) {
                out.push(g.to_string());
            }
        }
    }
    out
}

fn field<'a>(it: &'a Item, name: &str) -> &'a str {
    it.fields.get(name).and_then(Value::as_str).unwrap_or("")
}

fn sort_title(it: &Item) -> String {
    it.detail.as_ref().and_then(|d| d.sort_title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| it.title.clone())
}

fn added(it: &Item) -> Option<i64> {
    it.added.map(|t| t.as_second())
}

/// Whether a game is one the call asks for.
fn wanted(a: &Ask, it: &Item, mine: &Mine, found: Option<&Found>) -> bool {
    if !a.console.is_empty() && item_console(it) != a.console {
        return false;
    }
    if !a.words.is_empty() {
        let names = [
            it.title.as_str(),
            &sort_title(it),
            field(it, "wittyplay.titleNative"),
            field(it, "wittyplay.titleEnglish"),
            field(it, "wittyplay.titleRomanized"),
        ]
        .join("\n")
        .to_lowercase();
        if !a.words.iter().all(|w| names.contains(w.as_str())) {
            return false;
        }
    }
    if !a.genre.is_empty() && !genres(it).iter().any(|g| g.to_lowercase() == a.genre) {
        return false;
    }
    if let Some(d) = a.decade
        && year(it).is_none_or(|y| y / 10 * 10 != d)
    {
        return false;
    }
    if a.min_rating > 0.0 && score(it).is_none_or(|s| s < a.min_rating) {
        return false;
    }
    if a.favourite && !mine.favourite {
        return false;
    }
    if !a.series.is_empty() && found.is_none_or(|f| f.franchise.to_lowercase() != a.series) {
        return false;
    }
    if let Some(p) = a.players
        && found.is_none_or(|f| f.players < p)
    {
        return false;
    }
    !(a.unmatched && !found.is_some_and(|f| f.unmatched))
}

/// Puts the games in the order of a sort.
fn order(rows: &mut [(Item, Mine)], sort: Sort) {
    use std::cmp::Ordering;
    // a value that is there comes before one that isn't; greatest first
    fn greatest<T: PartialOrd>(a: Option<T>, b: Option<T>) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) => b.partial_cmp(&a).unwrap_or(Ordering::Equal),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
    let by_title = |a: &(Item, Mine), b: &(Item, Mine)| {
        sort_title(&a.0).to_lowercase().cmp(&sort_title(&b.0).to_lowercase()).then_with(|| item_number(&a.0).cmp(&item_number(&b.0)))
    };
    rows.sort_by(|a, b| {
        let first = match sort {
            Sort::Title => Ordering::Equal,
            Sort::Newest => greatest(year(&a.0), year(&b.0)),
            Sort::Oldest => match (year(&a.0), year(&b.0)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
            Sort::Rating => greatest(score(&a.0), score(&b.0)),
            Sort::Added => greatest(added(&a.0), added(&b.0)),
            Sort::Played => b.1.plays.cmp(&a.1.plays).then(b.1.last_played.cmp(&a.1.last_played)),
            Sort::Favourites => {
                b.1.favourite
                    .cmp(&a.1.favourite)
                    .then_with(|| if a.1.favourite { b.1.last_played.cmp(&a.1.last_played) } else { Ordering::Equal })
            }
        };
        first.then_with(|| by_title(a, b))
    });
}

/// A game as the pages draw it: the server's item as it once answered, with this person's own marks.
fn web_item(it: &Item, mine: &Mine) -> Value {
    let d = it.detail.as_ref();
    let text = |name: &str| field(it, name).to_string();
    let names = |k: &str, name: &str| (!field(it, name).is_empty()).then(|| (k.to_string(), json!(field(it, name))));
    let titles: serde_json::Map<String, Value> = [
        names("native", "wittyplay.titleNative"),
        names("english", "wittyplay.titleEnglish"),
        names("romanized", "wittyplay.titleRomanized"),
    ]
    .into_iter()
    .flatten()
    .collect();
    json!({
        "id": item_number(it),
        "libraryId": it.library.parse::<i64>().unwrap_or(0),
        "kind": it.kind,
        "path": it.files.first().map_or("", |f| f.path.as_str()),
        "title": it.title,
        "sortTitle": sort_title(it),
        "year": year(it),
        "overview": text("wittyplay.overview"),
        "tagline": text("wittyplay.tagline"),
        "genres": genres(it),
        "rating": score(it),
        "contentRating": d.and_then(|d| d.certificate.clone()).unwrap_or_default(),
        "studio": d.and_then(|d| d.studio.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| text("wittyplay.studio")),
        "runtimeSec": 0,
        "poster": it.poster.clone().unwrap_or_default(),
        "backdrop": text("wittyplay.backdrop"),
        "container": "",
        "videoCodec": "",
        "width": 0,
        "height": 0,
        "audioLangs": [],
        "subLangs": [],
        "provider": text("wittyplay.provider"),
        "providerId": "",
        "sizeBytes": it.files.iter().map(|f| f.size).sum::<i64>(),
        "addedAt": added(it).unwrap_or(0),
        "updatedAt": it.updated_at.map_or(0, |t| t.as_second()),
        "playMode": "",
        "insertFx": "",
        "console": item_console(it),
        "titles": titles,
        "favourite": mine.favourite,
        "plays": mine.plays,
        "lastPlayed": mine.last_played,
    })
}

/// `GET /games`: a page of games, `{items, total, offset, limit}`, in the libraries this person may open.
pub async fn do_list(app: &App, host: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let a = Ask::of(q)?;
    let libs = games_libraries(host).await?;
    let mut games: Vec<Item> = vec![];
    match &a.library {
        Some(l) => {
            if !libs.iter().any(|x| &x.id == l) {
                return Err(Fail::not_found("library not found"));
            }
            games = read_games(host, l, READ_MOST).await.map_err(|p| match p.status {
                403 | 404 => Fail::not_found("library not found"),
                _ => Fail::failed("the server couldn't list the games", p),
            })?;
        }
        None => {
            for l in &libs {
                // a library that can't be read just now is left out of the whole
                match read_games(host, &l.id, READ_MOST - games.len().min(READ_MOST)).await {
                    Ok(v) => games.extend(v),
                    Err(e) => tracing::warn!(cat = "games", library = %l.id, err = %e, "a games library couldn't be read"),
                }
                if games.len() >= READ_MOST {
                    break;
                }
            }
        }
    }
    let mine = mine_of(app, who.id)?;
    let needs_found = !a.series.is_empty() || a.players.is_some() || a.unmatched;
    let found = if needs_found { found_of(app)? } else { HashMap::new() };
    let mut rows: Vec<(Item, Mine)> = games
        .into_iter()
        .filter_map(|it| {
            let id = item_number(&it);
            let m = mine.get(&id).copied().unwrap_or_default();
            wanted(&a, &it, &m, found.get(&id)).then_some((it, m))
        })
        .collect();
    order(&mut rows, a.sort);
    let total = rows.len();
    let items: Vec<Value> = rows.iter().skip(a.offset).take(a.limit).map(|(it, m)| web_item(it, m)).collect();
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
    if it.kind != GAME_KIND {
        return Err(Fail::not_found("not found"));
    }
    let m = mine_of(app, who.id)?.get(&n).copied().unwrap_or_default();
    Ok((200, web_item(&it, &m)))
}

/// `GET /libraries`: the games libraries this person may open, with how many games each holds. The module can't see where a
/// library's files are or when it was made, so those are empty, and it isn't scanning as far as this route says.
pub async fn do_libraries(host: &HostClient) -> Done {
    let mut out = vec![];
    for l in games_libraries(host).await? {
        let mut count = 0usize;
        let mut cursor = None;
        loop {
            let q = ListItemsParams {
                library: Some(l.id.clone()),
                kind: Some(GAME_KIND.into()),
                limit: Some(500),
                cursor: cursor.clone(),
                ..Default::default()
            };
            let Ok(p) = host.list_items(&q).await else { break };
            count += p.items.len();
            match p.next {
                Some(n) if !n.is_empty() && count < READ_MOST => cursor = Some(n),
                _ => break,
            }
        }
        out.push(json!({
            "id": l.id.parse::<i64>().unwrap_or(0),
            "name": l.name,
            "type": "games",
            "paths": [],
            "createdAt": 0,
            "lastScanAt": null,
            "scanning": false,
            "itemCount": count,
        }));
    }
    Ok((200, Value::Array(out)))
}

async fn list_games(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_list(&app, cx.host(), &Who::of(&cx)?, &q).await))
}
async fn get_game(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&cx)?, &id).await))
}
async fn list_libraries(cx: Cx) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(do_libraries(cx.host()).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::{note_game_played, set_game_meta_column};
    use crate::testhost::serve;
    use std::sync::atomic::{AtomicI64, Ordering};
    use witty::host::{HostApi, ItemDetail, ItemFile, ItemPage, Libraries};

    fn person(id: i64, kind: &str) -> Who {
        Who { id, name: format!("p{id}"), admin: false, profile: kind.into(), limits: vec![], limited: false }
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
            title: title.into(),
            year,
            added: jiff::Timestamp::from_second(added).ok(),
            poster: Some(format!("/img/{id}")),
            files: vec![ItemFile { index: 0, name: "g.rom".into(), path: format!("/g/{id}.rom"), size: 10, mime: None }],
            fields: [("wittyplay.console".to_string(), json!(console))].into(),
            detail: Some(ItemDetail { score, genres: genres.iter().map(|g| g.to_string()).collect(), ..Default::default() }),
            ..Default::default()
        }
    }

    /// Library 1 (games), 2 (games, not for Kids profiles) and 3 (films). Game 12 is not for Kids profiles either.
    /// Pages of two, so that paging through the host is exercised.
    struct Fake {
        who: Arc<AtomicI64>,
    }

    impl Fake {
        fn items(&self) -> Vec<Item> {
            let kid = self.who.load(Ordering::SeqCst) == 4;
            let mut moth = game(13, "Moth Racer", ("nes", "1"), Some(1987), 100, Some(6.5), &["Racing", "Arcade"]);
            moth.fields.insert("wittyplay.titleEnglish".into(), json!("Night Flyer"));
            let all = vec![
                game(7, "Star Tide", ("snes", "1"), Some(1993), 300, Some(8.0), &["racing"]),
                game(12, "Grown-up game", ("snes", "1"), Some(1994), 200, Some(9.0), &[]),
                moth,
                game(14, "apple quest", ("nes", "1"), None, 400, None, &[]),
                game(20, "Zed", ("gb", "2"), Some(2001), 50, Some(7.0), &[]),
                Item { id: "9".into(), library: "1".into(), kind: "movie".into(), title: "A film".into(), ..Default::default() },
            ];
            all.into_iter().filter(|i| !(kid && (i.id == "12" || i.library == "2"))).collect()
        }
    }

    impl HostApi for Fake {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
            self.items().into_iter().find(|i| i.id == id).ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
        }
        async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
            let all: Vec<Item> = self
                .items()
                .into_iter()
                .filter(|i| q.library.as_ref().is_none_or(|l| &i.library == l) && q.kind.as_ref().is_none_or(|k| &i.kind == k))
                .collect();
            if q.library.as_deref() == Some("2") && all.is_empty() && self.who.load(Ordering::SeqCst) == 4 {
                return Err(Problem::new(403, "WM403", "not for you", ""));
            }
            let from: usize = q.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0);
            let items: Vec<Item> = all.iter().skip(from).take(2).cloned().collect();
            let next = (from + 2 < all.len()).then(|| (from + 2).to_string());
            Ok(ItemPage { items, next })
        }
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            let kid = self.who.load(Ordering::SeqCst) == 4;
            let l = |id: &str, name: &str, kind: &str| Library { id: id.into(), name: name.into(), kind: kind.into() };
            let mut libraries = vec![l("1", "Games", "games")];
            if !kid {
                libraries.push(l("2", "More games", "games"));
            }
            libraries.push(l("3", "Films", "movies"));
            Ok(Libraries { libraries })
        }
    }

    struct World {
        app: App,
        host: HostClient,
        who: Arc<AtomicI64>,
        _dir: tempfile::TempDir,
        _sock: tempfile::TempDir,
    }

    /// Person 2 plays Moth Racer three times and Star Tide once, and keeps Star Tide and Zed as favourites; lookups found Star
    /// Tide (two players, series "Tide") and Moth Racer (one player, same series, no match), and haven't been to apple quest.
    async fn world() -> World {
        let who = Arc::new(AtomicI64::new(2));
        let (sock, host) = serve(Fake { who: who.clone() }).await;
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
        World { app, host, who, _dir: dir, _sock: sock }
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
            do_list(&self.app, &self.host, who, &qs(query)).await.unwrap_or_else(|e| panic!("{query}: {e:?}")).1
        }
        async fn ids(&self, who: &Who, query: &str) -> Vec<i64> {
            self.page(who, query).await["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect()
        }
        async fn refused(&self, who: &Who, query: &str) -> Fail {
            self.who.store(who.id, Ordering::SeqCst);
            do_list(&self.app, &self.host, who, &qs(query)).await.unwrap_err()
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

    /// Newest and oldest by release year; a game with no year is last in both.
    #[tokio::test]
    async fn sort_newest_and_oldest() {
        let w = world().await;
        assert_eq!(w.ids(&alex(), "sort=newest").await, [20, 12, 7, 13, 14]);
        assert_eq!(w.ids(&alex(), "sort=oldest").await, [13, 7, 12, 20, 14]);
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
        assert_eq!(w.refused(&alex(), "library=3").await.status, 404, "films are not a games library");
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
        assert_eq!(g["poster"], "/img/13");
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
        let (_, v) = do_libraries(&w.host).await.unwrap();
        let v = v.as_array().unwrap();
        assert_eq!(
            v.iter()
                .map(|l| (l["id"].as_i64().unwrap(), l["itemCount"].as_i64().unwrap(), l["type"].as_str().unwrap()))
                .collect::<Vec<_>>(),
            [(1, 4, "games"), (2, 1, "games")]
        );
        assert_eq!(v[0]["name"], "Games");
        w.who.store(4, Ordering::SeqCst);
        let (_, v) = do_libraries(&w.host).await.unwrap();
        assert_eq!(
            v.as_array().unwrap().iter().map(|l| (l["id"].clone(), l["itemCount"].clone())).collect::<Vec<_>>(),
            [(json!(1), json!(3))]
        );
    }
}
