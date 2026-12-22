// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Putting a games library right, for administrators alone: `wittyplay.review` (the files a scan wasn't sure about, and
//! the games whose details came from their names alone), `wittyplay.reviewFile` (which console one file is for) and
//! `wittyplay.matches` (matching one game with its details by hand).

use super::{Ctx, Row, button, cmd, cmd_with, item, nav, nav_layer, switch};
use crate::api::library::details::do_search;
use crate::api::library::edit::address;
use crate::api::library::pictures::visible_ids;
use crate::api::library::review::games_library;
use crate::api::listing::games_libraries;
use crate::gameitem::{Game, visible_game};
use crate::play::game::ROUTE_BASE;
use crate::web::Fail;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;
use witty::module::SourceAnswer;
use wittyplay_meta::merge::ACCEPT_CONFIDENCE;
use wittyplay_meta::types::METHOD_NAME;
use wittyplay_scan::store::{self as scan, GameReviewItem};

/// A name's match this sure or surer isn't asked about.
const SURE: i64 = 90;
/// How many lines of a list one page has when the app doesn't say.
const LINES: usize = 100;
/// How long the page waits for the sources to answer a search.
const SEARCH_WAIT: Duration = Duration::from_secs(20);

/// Every games library, to choose whose list to look at.
async fn libraries(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let db = c.app.db()?;
    let mut out = vec![];
    for l in games_libraries(c.host).await? {
        let counts = scan::review_counts(&db, l.id.parse().unwrap_or(0)).unwrap_or_default();
        let waiting: usize = counts.get("needs").copied().unwrap_or(0) + counts.get("blocked").copied().unwrap_or(0);
        out.push(
            item(format!("library-{}", l.id), "view", &l.name)
                .icon("game")
                .sub("The files its scan wasn’t sure about.")
                .trailing(if waiting == 0 { String::new() } else { format!("{waiting} to look at") })
                .route(format!("/page/wittyplay-review?item={}", l.id))
                .done(),
        );
    }
    Ok(out)
}

/// One tab of the review list. With no library, the libraries.
pub async fn review(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let library = c.ask.int("library");
    if library <= 0 {
        return Ok(super::page(libraries(c).await?, c.ask.offset, c.ask.limit));
    }
    let lib = games_library(c.host, library).await?;
    let limit = if c.ask.limit == 0 { LINES } else { c.ask.limit.min(LINES) };
    let show = c.ask.str("show");
    let (rows, total) = if show == "names" { names(c, lib, limit).await? } else { lines(c, lib, &show, limit)? };
    let more = c.ask.offset + limit < total;
    Ok(SourceAnswer {
        items: rows,
        next: more.then(|| (c.ask.offset + limit).to_string()),
        total: Some(total as i64),
        ..Default::default()
    })
}

/// The lines of one kind.
fn lines(c: &Ctx<'_>, lib: i64, show: &str, limit: usize) -> Result<(Vec<Row>, usize), Fail> {
    let kind = match show {
        "blocked" => "blocked",
        "left" => "left",
        _ => "needs",
    };
    let db = c.app.db()?;
    let list = scan::review_list(&db, lib, kind, limit, c.ask.offset).map_err(|e| Fail::failed("WittyPlay can't read that list", e))?;
    Ok((list.items.iter().map(|l| line_row(lib, l)).collect(), list.total))
}

/// One file of the list, with what to do about it.
fn line_row(lib: i64, l: &GameReviewItem) -> Row {
    let which = json!({"id": l.id.to_string()});
    let change = nav_layer(format!("/page/wittyplay-review-file?item={lib}&name={}", l.id));
    let skip = button("skip", "Not a game", "x", cmd_with("wittyplay:review.ignore", lib.to_string(), which.clone()));
    let words: Vec<&str> = [l.reason.as_str(), l.path.as_str()].into_iter().filter(|w| !w.is_empty()).collect();
    let mut it = item(format!("line-{}", l.id), "view", &l.name).icon("warning").sub(words.join(" · ")).action(change.clone());
    let mut buttons = vec![];
    match l.kind.as_str() {
        "blocked" => {
            if l.item_id > 0 {
                it = it.action(nav(format!("/item/{}", l.item_id)));
            }
            buttons.push(skip);
        }
        "ignored" => {
            buttons.push(button("again", "Look at it again", "a", cmd_with("wittyplay:review.forget", lib.to_string(), which)));
        }
        kind => {
            if let Some(s) = l.suggest.first() {
                it = it.badge(&s.short);
                let accept = json!({"id": l.id.to_string(), "console": s.console});
                buttons.push(button(
                    "accept",
                    format!("Add as {}", s.name),
                    "a",
                    cmd_with("wittyplay:review.add", lib.to_string(), accept),
                ));
            }
            buttons.push(button("change", "Choose the console", "y", change));
            if kind == "needs" {
                buttons.push(skip);
            }
        }
    }
    it.actions(buttons).done()
}

/// The consoles one file can be said to be for, the likely ones first; and leaving it out.
pub async fn review_file(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let lib = games_library(c.host, c.ask.int("library")).await?;
    let db = c.app.db()?;
    let line = scan::review_line(&db, lib, c.ask.int("line")).map_err(|e| Fail::failed("WittyPlay can't read that list", e))?;
    let Some(l) = line else { return Ok(vec![]) };
    let id = l.id.to_string();
    let mut out = vec![item("file", "view", &l.name).icon("game").sub(&l.path).done()];
    let pick = |console: &str| cmd_with("wittyplay:review.add", lib.to_string(), json!({"id": id, "console": console, "close": true}));
    let likely: BTreeSet<&str> = l.suggest.iter().map(|s| s.console.as_str()).collect();
    for s in &l.suggest {
        out.push(item(format!("to-{}", s.console), "view", &s.name).icon("check").badge("Likely").action(pick(&s.console)).done());
    }
    for k in wittyplay_core::consoles::all().iter().filter(|k| !k.hidden && !likely.contains(k.id.as_str())) {
        out.push(item(format!("to-{}", k.id), "view", &k.name).icon("game").action(pick(&k.id)).done());
    }
    out.push(
        item("skip", "view", "It isn’t a game")
            .icon("close")
            .sub("Its file stays where it is.")
            .action(cmd_with("wittyplay:review.ignore", lib.to_string(), json!({"id": id, "close": true})))
            .done(),
    );
    Ok(out)
}

/// The games of a library whose details came from a name alone and that nobody has said are right.
async fn names(c: &Ctx<'_>, lib: i64, limit: usize) -> Result<(Vec<Row>, usize), Fail> {
    let read = |e: rusqlite::Error| Fail::failed("WittyPlay can't read its games", e);
    let unsure = "library_id = ?1 AND match_method = ?2 AND locked = 0 AND confidence >= ?3 AND confidence < ?4";
    let (total, found): (usize, Vec<(i64, String, i64, String)>) = {
        let args = rusqlite::params![lib, METHOD_NAME, ACCEPT_CONFIDENCE, SURE];
        let db = c.app.db()?;
        let con = db.lock();
        let total: i64 =
            con.query_row(&format!("SELECT COUNT(*) FROM wittyplay_game_details WHERE {unsure}"), args, |r| r.get(0)).map_err(read)?;
        let mut st = con
            .prepare(&format!(
                "SELECT item_id, title, confidence, match_source FROM wittyplay_game_details WHERE {unsure}
                 ORDER BY confidence, title LIMIT {limit} OFFSET {}",
                c.ask.offset
            ))
            .map_err(read)?;
        let rows = st.query_map(args, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(read)?;
        (total as usize, rows.collect::<Result<_, _>>().map_err(read)?)
    };
    let ids: Vec<i64> = found.iter().map(|f| f.0).collect();
    let seen = if ids.is_empty() { BTreeSet::new() } else { visible_ids(c.host, &ids).await? };
    let rows = found
        .into_iter()
        .filter(|f| seen.contains(&f.0))
        .map(|(id, title, sure, source)| {
            let other = nav(format!("/page/wittyplay-match?item={id}"));
            item(format!("name-{id}"), "view", title)
                .icon("search")
                .sub(format!("Matched by its name in {source}, {sure}% sure."))
                .action(nav(format!("/item/{id}")))
                .actions(vec![
                    button("accept", "That’s right", "a", cmd("wittyplay:match.accept", id.to_string())),
                    button("change", "Match it by hand", "y", other),
                    button("skip", "Not this game", "x", cmd("wittyplay:match.wrong", id.to_string())),
                ])
                .done()
        })
        .collect();
    Ok((rows, total))
}

/// One game matched by hand: what it is matched with now, the ways back, and what a search finds.
pub async fn matches(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let game: Game = match visible_game(c.host, c.ask.int("item")).await {
        Ok(g) => g,
        Err(f) if f.status == 404 => return Ok(vec![]),
        Err(f) => return Err(f),
    };
    let id = game.id.to_string();
    let words = match c.ask.params.get("filter") {
        Some(Value::Object(m)) => m.get("search").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        _ => String::new(),
    };
    // While a search is typed, only what it finds.
    let mut out = if words.is_empty() { matched_now(c, &game)? } else { vec![] };
    let note = |title: &str, sub: &str| item("search", "view", title).icon("search").sub(sub).done();
    let who = c.asker();
    let found = tokio::time::timeout(SEARCH_WAIT, do_search(c.app, c.host, &who, game.id, Some(&words))).await;
    let Ok(found) = found else {
        out.push(note("Still searching", "A source is slow to answer. Search again in a moment."));
        return Ok(out);
    };
    let (_, v) = found?;
    let failed: Vec<&str> = v["failed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !failed.is_empty() {
        out.push(note("Not every source answered", &failed.join(", ")));
    }
    let results = v["results"].as_array().cloned().unwrap_or_default();
    if results.is_empty() {
        out.push(note("Nothing found", "Try fewer words, or the name as it was first released."));
    }
    for (n, r) in results.iter().enumerate() {
        let text = |k: &str| r[k].as_str().unwrap_or("");
        let year = r["year"].as_i64().filter(|y| *y > 0).map(|y| y.to_string()).unwrap_or_default();
        let sub: Vec<&str> = [text("source"), year.as_str(), text("console")].into_iter().filter(|w| !w.is_empty()).collect();
        let pick = cmd_with("wittyplay:match.pick", &id, json!({"source": text("source"), "match": text("id")}));
        let mut it = item(format!("found-{n}"), "view", text("title"))
            .icon("game")
            .sub(sub.join(" · "))
            .trailing(format!("{}%", r["score"].as_i64().unwrap_or(0)))
            .action(pick);
        if !text("poster").is_empty() {
            it = it.image("poster", format!("{ROUTE_BASE}{}", address(game.id, text("poster"))));
        }
        out.push(it.done());
    }
    Ok(out)
}

/// What the game is matched with, and how to undo that.
fn matched_now(c: &Ctx<'_>, game: &Game) -> Result<Vec<Row>, Fail> {
    let d = c.app.game_details_of(game.id)?;
    let id = game.id.to_string();
    let mut out = vec![];
    let now = if d.match_source.is_empty() {
        "Not matched with anything.".to_string()
    } else if d.match_method == "manual" {
        format!("Chosen by hand from {}.", d.match_source)
    } else {
        format!("Found in {} by its {}, {}% sure.", d.match_source, d.match_method, d.confidence)
    };
    out.push(item("now", "view", &game.title).icon("info").sub(now).action(nav(format!("/item/{id}"))).done());
    out.push(
        item("lock", "view", "Keep this match")
            .icon("check")
            .sub("Looking details up again leaves the match as it is.")
            .control(switch("", d.locked))
            .action(cmd_with("wittyplay:match.lock", &id, json!({"on": !d.locked})))
            .done(),
    );
    if !d.match_source.is_empty() {
        out.push(
            item("wrong", "view", "This match is wrong")
                .icon("close")
                .sub("Takes away what the sources filled in. What you typed stays.")
                .action(cmd("wittyplay:match.wrong", &id))
                .done(),
        );
    }
    out.push(
        item("auto", "view", "Find it automatically again")
            .icon("history")
            .sub("Forgets a choice made by hand and looks the game up from its file.")
            .action(cmd("wittyplay:match.auto", &id))
            .done(),
    );
    Ok(out)
}
