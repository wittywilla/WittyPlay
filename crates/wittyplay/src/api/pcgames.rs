// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games of a person's gaming PCs, for the Games world to show beside its own. WittyRigs (PCs an
//! administrator shares) and WittyCouch (a person's own) each offer theirs as a shared feature; this asks
//! whichever is installed, as the person looking, so each holds to its own limits. A module that isn't
//! there, or can't answer, adds nothing: the world says nothing about it.

use super::AppState;
use crate::app::App;
use crate::web::{Fail, Who, reply};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::Arc;
use witty::web::{IntoResponse, Path, Response, Router, State, get, header};
use witty::{Cx, Problem};

/// The features asked, and what the world calls where each game is from.
const SOURCES: [(&str, &str); 2] = [("games.sharedpcs", "shared"), ("games.ownpcs", "own")];
/// The largest picture passed on.
const MOST_ART: usize = 3 << 20;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/pc", get(pc_games)).route("/games/pc/art/{id}", get(pc_art))
}

/// What one feature answered, as the world's cards: an entry without a name or a page is left out.
fn take(source: &str, answer: &Value) -> (Vec<Value>, u64) {
    let games = answer["games"].as_array().map(Vec::as_slice).unwrap_or_default();
    let games = games
        .iter()
        .filter(|g| ["id", "title", "page"].iter().all(|k| g[*k].as_str().is_some_and(|s| !s.is_empty())))
        .map(|g| {
            let mut g = g.clone();
            g["source"] = json!(source);
            g
        })
        .collect();
    (games, answer["pcs"].as_u64().unwrap_or(0))
}

async fn pc_games(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    if let Err(f) = Who::of(&app, &cx) {
        return Ok(f.into_response());
    }
    let none = json!({});
    let ask = |i: usize| cx.host().call_feature(SOURCES[i].0, "list", &none);
    let (shared, own) = tokio::join!(ask(0), ask(1));
    let (mut games, mut pcs, mut have) = (Vec::new(), 0, Vec::new());
    for ((_, source), answer) in SOURCES.iter().zip([shared, own]) {
        if let Ok(answer) = answer {
            let (mut g, n) = take(source, &answer);
            have.push(*source);
            games.append(&mut g);
            pcs += n;
        }
    }
    Ok(reply(200, &json!({ "games": games, "pcs": pcs, "have": have })))
}

/// The picture of a game on a person's own PC (a shared PC's game has a library picture instead).
async fn pc_art(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    if let Err(f) = Who::of(&app, &cx) {
        return Ok(f.into_response());
    }
    let answer = cx.host().call_feature(SOURCES[1].0, "art", &json!({ "id": id })).await;
    let art = answer.ok().and_then(|a| {
        let kind = match a["type"].as_str() {
            Some("image/png") => "image/png",
            Some("image/jpeg") => "image/jpeg",
            _ => return None,
        };
        let data = STANDARD.decode(a["data"].as_str()?).ok().filter(|d| !d.is_empty() && d.len() <= MOST_ART)?;
        Some((kind, data))
    });
    let Some((kind, data)) = art else {
        return Ok(Fail::not_found("no picture").into_response());
    };
    Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=3600")], data).into_response())
}

#[cfg(test)]
mod tests {
    use super::take;
    use serde_json::json;

    #[test]
    fn only_whole_entries_are_taken_and_each_says_where_it_is_from() {
        let (games, pcs) = take("own", &json!({ "pcs": 2, "games": [{ "id": "1-2", "title": "A", "page": "p" }, { "id": "3", "page": "p" }] }));
        assert_eq!(pcs, 2);
        assert_eq!(games, [json!({ "id": "1-2", "title": "A", "page": "p", "source": "own" })]);
        assert_eq!(take("own", &json!(null)), (Vec::new(), 0));
    }
}
