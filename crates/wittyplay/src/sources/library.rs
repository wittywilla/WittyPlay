// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay.library`: the games libraries as every app's pages show them: the consoles with games, one console's
//! games, every game, and the rows of a library's front page (Continue playing, Recently added, Favourites, Most
//! played, Made for two), with the page's filters, orders and search.
//!
//! Every answer is one page read from the module's own index ([`crate::gameindex`]), so a library of 20,000 games
//! costs what one of twenty does. What a person may see is the host's to say (`crate::api::listing::page_of`).

use super::online::{
    auto_save, card_route, era_label, era_line, game_actions, game_item, opening_of, query_escape, save_thumb, saved_words, saves_of,
};
use super::{Ctx, Row, item, plural, thousands};
use crate::api::listing::{self, Ask, Sort};
use crate::gameindex::shapes;
use crate::web::Fail;
use serde_json::Value;
use std::collections::BTreeSet;
use witty::module::SourceAnswer;

/// The most games one answer holds.
const MOST: usize = 500;

/// The page of one console's games.
pub const CONSOLE_PAGE: &str = "/page/wittyplay-console";

/// Answers the source.
pub async fn library(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let library = c.ask.str("library");
    let console = c.ask.str("console");
    let show = c.ask.str("show");
    if show.is_empty() && console.is_empty() {
        return Ok(super::page(consoles(c, &library).await?, c.ask.offset, c.ask.limit));
    }
    if show == "unsorted" {
        let rows = if consoles(c, &library).await?.is_empty() { unsorted(c, &library).await? } else { vec![] };
        return Ok(super::page(rows, c.ask.offset, c.ask.limit));
    }
    if show == "seriesList" {
        return Ok(super::page(series_list(c, &library).await?, c.ask.offset, c.ask.limit));
    }
    if !console.is_empty() && wittyplay_core::consoles::by_id(&console).is_none() {
        return Ok(SourceAnswer::default());
    }
    let mut ask = Ask { console, ..page_ask(c)? };
    match show.as_str() {
        "" | "all" => {}
        "continue" => (ask.played, ask.sort) = (true, Sort::LastPlayed),
        "added" => ask.sort = Sort::Added,
        "favourites" => (ask.favourite, ask.sort) = (true, Sort::Favourites),
        "played" => (ask.played, ask.sort) = (true, Sort::Played),
        "two" => (ask.players, ask.sort) = (Some(2), Sort::Rating),
        "ofSeries" => {
            let series = c.ask.str("series");
            if series.is_empty() {
                return Ok(SourceAnswer::default());
            }
            (ask.series, ask.sort, ask.turned) = (series.to_lowercase(), Sort::Released, true);
        }
        "series" => {
            // the other games of the series of the game a page is about, in the order they came out
            let id = c.ask.int("item");
            let series = if id > 0 { c.app.game_details_of(id)?.franchise } else { String::new() };
            if series.is_empty() || !super::online::may_open(c.host, id).await {
                return Ok(SourceAnswer::default());
            }
            (ask.series, ask.but, ask.sort, ask.turned) = (series.to_lowercase(), Some(id), Sort::Released, true);
        }
        "alike" => {
            // games of the same first kind, best rated first
            let id = c.ask.int("item");
            let first = if super::online::may_open(c.host, id).await { shapes(c.app, &[id])?.remove(&id) } else { None };
            let Some(genre) = first.as_ref().and_then(|g| g["genres"][0].as_str()) else { return Ok(SourceAnswer::default()) };
            (ask.genre, ask.but, ask.sort) = (genre.to_lowercase(), Some(id), Sort::Rating);
        }
        _ => return Ok(SourceAnswer::default()),
    }
    // With games of several consoles together, each says which it is for.
    let mixed = ask.console.is_empty();
    let named = |row: Row, g: &Value| if mixed { with_console(c, row, g["console"].as_str().unwrap_or("")) } else { row };
    if show == "continue" {
        return answer(c, &library, &ask, |g| named(going_on(c, g), g)).await;
    }
    answer(c, &library, &ask, |g| named(in_library(c, g), g)).await
}

/// The series with at least two games this person may see, the biggest first: what the series shelves are
/// repeated over. Each row's ID is the series' name.
async fn series_list(c: &Ctx<'_>, library: &str) -> Result<Vec<Row>, Fail> {
    let one = Some(library).filter(|l| !l.is_empty());
    let mut all = vec![];
    for lib in listing::libraries_of(c.app, c.host, c.module, one).await? {
        all.extend(crate::gameindex::lights(c.app, lib, SERIES_READ)?);
    }
    if c.who.limited {
        let ids: Vec<i64> = all.iter().map(|l| l.id).collect();
        let ok = crate::gameindex::visible(c.host, &ids).await?;
        all.retain(|l| ok.contains(&l.id));
    }
    let mut found: std::collections::BTreeMap<&str, usize> = Default::default();
    for name in all.iter().flat_map(|l| &l.collections) {
        *found.entry(name).or_default() += 1;
    }
    let mut most: Vec<(&str, usize)> = found.into_iter().filter(|(_, n)| *n > 1).collect();
    most.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    Ok(most.into_iter().take(4).map(|(name, n)| super::item(name, "collection", name).count(n as i64).done()).collect())
}

/// The most games of one library looked through for series.
const SERIES_READ: usize = 5000;

/// A game's row with its console's name under its title, before whatever it already says there.
pub fn with_console(c: &Ctx<'_>, mut row: Row, console: &str) -> Row {
    if console.is_empty() {
        return row;
    }
    let name = super::online::console_short(c, console);
    let said = match row.get("subtitle").and_then(Value::as_str) {
        Some(rest) if !rest.is_empty() => format!("{name} · {rest}"),
        _ => name,
    };
    row.insert("subtitle".into(), Value::String(said));
    row
}

/// A game in a library: opening it opens its page, and its buttons play it or open it.
fn in_library(c: &Ctx<'_>, g: &Value) -> Row {
    let (mut it, line) = era_line(game_item(c, g), g["console"].as_str().unwrap_or(""));
    if !line.is_empty() && !it.0.contains_key("subtitle") {
        it = it.sub(line.join(" · "));
    }
    let id = g["id"].as_i64().unwrap_or(0);
    let saved = opening_of(c, g["console"].as_str().unwrap_or(""), id, auto_save(&saves_of(c, id)).is_some());
    // what this person keeps, on the cover: a star for a favorite, a ribbon for a game they started
    let kept: Vec<&str> = [(g["favourite"] == true, "★"), (g["plays"].as_i64().unwrap_or(0) > 0, "In progress")].into_iter().filter_map(|(on, word)| on.then_some(word)).collect();
    if !kept.is_empty() {
        it = it.badges(kept);
    }
    it.actions(game_actions(id, saved)).done()
}

/// A game someone was playing: opening it goes on where they left off, and it says when that was.
fn going_on(c: &Ctx<'_>, g: &Value) -> Row {
    let id = g["id"].as_i64().unwrap_or(0);
    let saves = saves_of(c, id);
    let left = auto_save(&saves);
    let saved = opening_of(c, g["console"].as_str().unwrap_or(""), id, left.is_some());
    let mut it = game_item(c, g).route(card_route(id, saved)).actions(game_actions(id, saved));
    if let Some(s) = left {
        it = it.sub(format!("Left off {}", at_the_end(&saved_words(s.updated_at))));
        // The picture of where they stopped, for the card to go on from.
        if s.has_thumb {
            it = it.image("screen", save_thumb(id, s.slot));
        }
    }
    it.done()
}

/// "Today 19:42" as the end of a sentence: "today 19:42".
pub fn at_the_end(words: &str) -> String {
    match words.split_once(' ') {
        Some((day @ ("Today" | "Yesterday"), rest)) => format!("{} {rest}", day.to_lowercase()),
        _ => words.to_string(),
    }
}

/// What the page asks of a list of games: how many from where, and, when the section follows them, its filters, its
/// order and its search. A value that isn't one is left out, so an old link still opens.
pub fn page_ask(c: &Ctx<'_>) -> Result<Ask, Fail> {
    let limit = if c.ask.limit == 0 { MOST } else { c.ask.limit.min(MOST) };
    let mut ask = Ask { limit, offset: c.ask.offset, ..Ask::of(&[])? };
    let Some(Value::Object(filter)) = c.ask.params.get("filter") else { return Ok(ask) };
    let get = |k: &str| match filter.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => v.to_string(),
        _ => String::new(),
    };
    let short = |s: String| s.chars().take(100).collect::<String>().to_lowercase();
    ask.words = short(get("search")).split_whitespace().map(str::to_string).collect();
    ask.genre = short(get("genre"));
    ask.series = short(get("series"));
    ask.decade = get("decade").trim_end_matches('s').parse().ok();
    ask.year = get("year").parse().ok();
    ask.min_rating = get("minRating").parse::<f64>().ok().filter(|v| *v > 0.0 && *v <= 10.0).unwrap_or(0.0);
    let desc = get("desc");
    // each order the way it usually goes, unless the page turned it round
    (ask.sort, ask.turned) = match get("sort").as_str() {
        "added" => (Sort::Added, desc == "0"),
        "rating" => (Sort::Rating, desc == "0"),
        "newest" | "released" => (Sort::Released, desc == "0"),
        "oldest" => (Sort::Released, desc != "1"),
        _ => (Sort::Title, desc == "1"),
    };
    Ok(ask)
}

/// A page of games of one games library (or of every one the person may open), as the index keeps them.
pub async fn games(c: &Ctx<'_>, library: &str, ask: &Ask) -> Result<(Vec<Value>, listing::Found), Fail> {
    let one = Some(library).filter(|l| !l.is_empty());
    let libs = listing::libraries_of(c.app, c.host, c.module, one).await?;
    let found = listing::page_of(c.app, c.host, (c.who.id, c.who.limited), &libs, ask).await?;
    let mut drawn = shapes(c.app, &found.ids)?;
    Ok((found.ids.iter().filter_map(|id| drawn.remove(id)).collect(), found))
}

/// The answer that page is, each game drawn by `draw`.
pub async fn answer(c: &Ctx<'_>, library: &str, ask: &Ask, draw: impl Fn(&Value) -> Row) -> Result<SourceAnswer, Fail> {
    let (games, found) = games(c, library, ask).await?;
    Ok(SourceAnswer {
        items: games.iter().map(draw).collect(),
        next: found.more.then(|| (ask.offset + ask.limit).to_string()),
        total: found.total.map(|n| n as i64),
        ..Default::default()
    })
}

/// The consoles a library (every games library, with none) has games for, in the order of the console list, each with
/// how many, its era, its years and what its games came on, opening the page of its games.
async fn consoles(c: &Ctx<'_>, library: &str) -> Result<Vec<Row>, Fail> {
    let one = Some(library).filter(|l| !l.is_empty());
    let libs = listing::libraries_of(c.app, c.host, c.module, one).await?;
    let mut total = listing::console_counts(c.app, c.host, c.who.limited, &libs).await?;
    // A console a scan has sorted games into shows before they are listed.
    let mut early = BTreeSet::new();
    for (_, scan) in super::scans_seen(c, library).await? {
        for (k, n) in scan.consoles {
            if early.contains(&k) || !total.contains_key(&k) {
                *total.entry(k.clone()).or_default() += n as i64;
                early.insert(k);
            }
        }
    }
    let mut out = vec![];
    for k in wittyplay_core::consoles::all().iter().filter(|k| !k.hidden) {
        let Some(&n) = total.get(&k.id) else { continue };
        let shown = crate::consoles::shown_console(c.app, k.clone());
        let name = if shown.short.is_empty() { &shown.name } else { &shown.short };
        let mut line = vec![];
        if n > 0 {
            line.push(format!("{} {}{}", thousands(n), plural(n, "game", "games"), if early.contains(&k.id) { " so far" } else { "" }));
        }
        let mut to = format!("{CONSOLE_PAGE}?item={}&name={}", query_escape(&k.id), query_escape(&shown.name));
        if !library.is_empty() {
            to += &format!("&of={}", query_escape(library));
        }
        let it =
            item(&k.id, "view", name).count(n).icon("game").route(to).image("backdrop", crate::api::console_art::picture(c.app, &k.id));
        out.push(super::consoles::about(it, k, line).done());
    }
    Ok(out)
}

/// One line for a library whose games are all of no known console: that it is so, and how to say which they are for.
async fn unsorted(c: &Ctx<'_>, library: &str) -> Result<Vec<Row>, Fail> {
    if games(c, library, &Ask { limit: 1, ..Ask::of(&[])? }).await?.0.is_empty() {
        return Ok(vec![]);
    }
    let it = item("unsorted", "view", "It isn't known which console these games are for").icon("game");
    Ok(vec![if c.who.admin {
        it.sub("Choose this library's console in WittyPlay's Settings, under Games libraries.").route("/page/wittyplay-settings").done()
    } else {
        it.sub("They are all under All games.").done()
    }])
}

/// An era's short label, for a badge.
pub fn era_badge(era: &str) -> Option<&'static str> {
    era_label(era).map(|l| l.0)
}
