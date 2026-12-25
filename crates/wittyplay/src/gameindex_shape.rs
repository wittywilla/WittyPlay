// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the games index keeps of a game ([`crate::gameindex`]): the columns a listing sorts, filters and searches
//! by, and the game as the pages draw it: the server's item as it once answered, with the numbers as numbers.
//! What a person keeps about a game (favourite, plays, last played) is added to it when it is answered.

use crate::gameitem::{is_game, item_console, item_number};
use serde_json::{Value, json};
use witty::host::Item;

/// A game's row of the index.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: i64,
    pub library: i64,
    pub console: String,
    /// The sort title, in lower case.
    pub title_key: String,
    /// Every name of the game, in lower case, a line each.
    pub names: String,
    /// The genres in lower case, a line each.
    pub genre_key: String,
    /// The genres as they are written, a line each.
    pub genres: String,
    /// The collections' names, a line each.
    pub collections: String,
    pub year: Option<i64>,
    pub score: Option<f64>,
    pub added: Option<i64>,
    pub poster: i64,
    /// The game as the pages draw it, as JSON.
    pub shape: String,
}

pub fn year(it: &Item) -> Option<i64> {
    it.year.or(it.detail.as_ref().and_then(|d| d.year)).filter(|y| *y > 0)
}

pub fn score(it: &Item) -> Option<f64> {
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

/// The row of a game, or `None` for what is not a game of this module.
pub fn row_of(it: &Item) -> Option<Row> {
    let id = item_number(it);
    if !is_game(it) || id <= 0 {
        return None;
    }
    let names = [
        it.title.as_str(),
        &sort_title(it),
        field(it, "wittyplay.titleNative"),
        field(it, "wittyplay.titleEnglish"),
        field(it, "wittyplay.titleRomanized"),
    ]
    .join("\n")
    .to_lowercase();
    let genres = genres(it);
    let collections: Vec<&str> = it.detail.iter().flat_map(|d| d.collections.iter().map(|c| c.name.as_str())).collect();
    Some(Row {
        id,
        library: it.library.parse().unwrap_or(0),
        console: item_console(it),
        title_key: sort_title(it).to_lowercase(),
        names,
        genre_key: genres.join("\n").to_lowercase(),
        genres: genres.join("\n"),
        collections: collections.join("\n"),
        year: year(it),
        score: score(it),
        added: added(it),
        poster: i64::from(poster(it).is_some_and(|p| !p.is_empty())),
        shape: shape(it).to_string(),
    })
}

/// A game's poster picture, if the server has one.
fn poster(it: &Item) -> Option<&str> {
    it.pictures.as_ref().and_then(|p| p.poster.as_deref())
}

/// A game as the pages draw it (without what a person keeps).
pub fn shape(it: &Item) -> Value {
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
        "poster": poster(it).filter(|p| !p.is_empty()).map(|p| format!("/api/v2/pictures/{p}")).unwrap_or_default(),
        "backdrop": it.pictures.as_ref().and_then(|p| p.backdrop.as_deref()).filter(|p| !p.is_empty()).map_or_else(|| text("wittyplay.backdrop"), |p| format!("/api/v2/pictures/{p}")),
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
        "form": crate::sources::shape::form(&item_console(it)).unwrap_or("disc"),
        "titles": titles,
    })
}
