// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games home screen in one answer, and a game's check (Go's api/home.go).
//!
//! The games come from the host (`listItems` with detail, which answers for the games the person
//! may see). What someone played, loves and plays most is WittyPlay's own (`personal::game_list`).
//! The host API has no sort or facet calls, so the library is read once, a page at a time, and the
//! shelves are cut from it here.

use super::AppState;
use crate::app::App;
use crate::gameitem::{item_number, visible_game};
use crate::personal::{GameListEntry, game_list};
use crate::web::{Done, Fail, Who, done, first, path_int};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path as FsPath;
use std::sync::Arc;
use witty::host::{HostClient, Item, ListItemsParams};
use witty::web::{Path, Query, Response, Router, State, get};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/home", get(games_home)).route("/games/{id}/check", get(game_check))
}

/// Games on a shelf.
pub const HOME_SHELF_GAMES: usize = 24;
/// Covers in the hero.
pub const HOME_HERO: usize = 15;
/// Genre shelves, and series shelves, at most.
pub const HOME_SHELVES: usize = 6;
/// The most games of one library the home reads.
const HOME_READ: usize = 5000;

#[derive(Serialize)]
pub struct Save {
    slot: i32,
    #[serde(rename = "updatedAt")]
    updated_at: i64,
    #[serde(rename = "hasThumb")]
    has_thumb: bool,
}

#[derive(Serialize)]
struct Continue<'a> {
    item: &'a Item,
    plays: i64,
    #[serde(rename = "lastPlayed")]
    last_played: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    save: Option<Save>,
}

#[derive(Serialize)]
struct Shelf<'a> {
    kind: &'static str,
    name: String,
    count: usize,
    items: Vec<&'a Item>,
}

/// Every game in a library the person may see, a page at a time.
pub async fn library_games(host: &HostClient, library: &str) -> Vec<Item> {
    let mut out = vec![];
    let mut cursor = None;
    while out.len() < HOME_READ {
        let q = ListItemsParams {
            library: Some(library.into()),
            kind: Some("game".into()),
            limit: Some(500),
            cursor: cursor.clone(),
            detail: Some(true),
            ..Default::default()
        };
        match host.list_items(&q).await {
            Ok(p) => {
                out.extend(p.items);
                cursor = p.next;
                if cursor.is_none() {
                    break;
                }
            }
            Err(e) => {
                tracing::warn!(cat = "games", err = %e, "games home: a list failed");
                break;
            }
        }
    }
    out
}

fn score(it: &Item) -> f64 {
    it.detail.as_ref().and_then(|d| d.score).unwrap_or(0.0)
}

/// Looks for the automatic save among a game's files.
pub fn resume_save(dir: &FsPath) -> Option<Save> {
    let name = "auto"; // wittyplay_stream::slot_name(0)
    let st = std::fs::metadata(dir.join(format!("{name}.state"))).ok()?;
    let at = st.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(Save { slot: 0, updated_at: at, has_thumb: dir.join(format!("{name}.png")).exists() })
}

/// A small, fixed-seed shuffle (the covers turn over each day, from the same seed all day).
fn shuffle<T>(v: &mut [T], seed: u64) {
    let mut s = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for i in (1..v.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        v.swap(i, j);
    }
}

/// Chooses the covers at the top of the page: what someone's playing, what they love, then the best
/// rated (turning over each day so they don't go stale), then the newest.
pub fn pick_hero<'a>(cont: &[&'a Item], favs: &[&'a Item], rated: &[&'a Item], recent: &[&'a Item], day: u64) -> Vec<&'a Item> {
    let mut out: Vec<&Item> = vec![];
    let mut seen = HashSet::new();
    let mut add = |it: &'a Item, limit: usize, out: &mut Vec<&'a Item>| {
        if it.pictures.as_ref().and_then(|p| p.poster.as_deref()).is_some_and(|p| !p.is_empty())
            && !seen.contains(&it.id)
            && out.len() < limit
        {
            seen.insert(it.id.clone());
            out.push(it);
        }
    };
    for it in cont {
        add(it, 3, &mut out);
    }
    for it in favs {
        add(it, 6, &mut out);
    }
    let mut shuffled = rated.to_vec();
    shuffle(&mut shuffled, day);
    for it in shuffled {
        add(it, HOME_HERO - 2, &mut out);
    }
    for it in recent {
        add(it, HOME_HERO, &mut out);
    }
    out
}

/// GET /games/home?library=
pub async fn do_home(app: &App, host: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let lib = first(q, "library").unwrap_or("").to_string();
    if lib.is_empty() {
        return Err(Fail::bad("which library?"));
    }
    let all = library_games(host, &lib).await;
    let by_id: HashMap<i64, &Item> = all.iter().map(|i| (item_number(i), i)).collect();
    // Someone's own lists, in their own order, with what they can no longer see (or what isn't in
    // this library) left out.
    let mine = |entries: &[GameListEntry]| -> Vec<&Item> { entries.iter().filter_map(|e| by_id.get(&e.item_id).copied()).collect() };
    let played = game_list(app, who.id, false, false, 60)?;
    let favs = game_list(app, who.id, true, false, 60)?;
    let most = game_list(app, who.id, false, true, 60)?;
    let entry_of: HashMap<i64, &GameListEntry> = played.iter().map(|e| (e.item_id, e)).collect();
    let (min_played, all_favs, all_most) = (mine(&played), mine(&favs), mine(&most));

    let mut recent: Vec<&Item> = all.iter().collect();
    recent.sort_by_key(|i| std::cmp::Reverse(i.added.map_or(0, |t| t.as_second())));
    recent.truncate(HOME_SHELF_GAMES);
    let mut rated: Vec<&Item> = all.iter().filter(|i| score(i) >= 0.1).collect();
    rated.sort_by(|a, b| score(b).total_cmp(&score(a)));
    rated.truncate(60);

    let mut cont: Vec<Continue> = vec![];
    for it in &min_played {
        if cont.len() >= 12 {
            break;
        }
        let n = item_number(it);
        let e = entry_of.get(&n);
        cont.push(Continue {
            item: it,
            plays: e.map_or(0, |e| e.plays),
            last_played: e.map_or(0, |e| e.last_played),
            save: resume_save(&app.save_dir(who.id, n)?),
        });
    }
    let fav_items: Vec<&Item> = all_favs.iter().copied().take(HOME_SHELF_GAMES).collect();
    let most_items: Vec<&Item> = all_most.iter().copied().take(HOME_SHELF_GAMES).collect();

    // Shelves: a genre of at least four games, a series (collection) of at least two; the biggest first.
    let mut genres: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
    let mut series: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
    for it in &all {
        if let Some(d) = &it.detail {
            for g in &d.genres {
                genres.entry(g).or_default().push(it);
            }
            for c in &d.collections {
                series.entry(&c.name).or_default().push(it);
            }
        }
    }
    fn biggest<'a>(m: BTreeMap<&str, Vec<&'a Item>>, least: usize) -> Vec<(String, Vec<&'a Item>)> {
        let mut v: Vec<_> = m.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        v.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take_while(|(_, v)| v.len() >= least).take(HOME_SHELVES).collect()
    }
    let mut shelves: Vec<Shelf> = vec![];
    for (name, mut items) in biggest(genres, 4) {
        // best rated first
        items.sort_by(|a, b| score(b).total_cmp(&score(a)));
        let count = items.len();
        items.truncate(HOME_SHELF_GAMES);
        shelves.push(Shelf { kind: "genre", name, count, items });
    }
    for (name, mut items) in biggest(series, 2) {
        // oldest first
        items.sort_by_key(|i| i.year.or(i.detail.as_ref().and_then(|d| d.year)).unwrap_or(i64::MAX));
        let count = items.len();
        items.truncate(HOME_SHELF_GAMES);
        shelves.push(Shelf { kind: "series", name, count, items });
    }
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
    let cont_items: Vec<&Item> = cont.iter().map(|c| c.item).collect();
    Ok((
        200,
        json!({
            "hero": pick_hero(&cont_items, &fav_items, &rated, &recent, day),
            "continue": cont,
            "recent": recent,
            "favourites": fav_items,
            "favouriteIds": all_favs.iter().map(|i| item_number(i)).collect::<Vec<_>>(),
            "mostPlayed": most_items,
            "shelves": shelves,
        }),
    ))
}

/// GET /games/{id}/check says what a game needs and whether this server has it, in time for the page
/// to say so rather than the Play button finding out.
pub async fn do_check(app: &App, host: &HostClient, id: &str) -> Done {
    let n = path_int(id, "id").map_err(|_| Fail::not_found("not found"))?;
    let it = visible_game(host, n).await?;
    Ok((200, crate::check::check_game(app, host, &it).await))
}

async fn games_home(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_home(&app, cx.host(), &Who::of(&cx)?, &q).await))
}
async fn game_check(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(do_check(&app, cx.host(), &id).await))
}
