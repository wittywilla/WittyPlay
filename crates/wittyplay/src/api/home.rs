// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The games home screen in one answer, and a game's check.
//!
//! The games come from the module's index of them ([`crate::gameindex`]), cut to what the person may see
//! (the libraries the host lets them open and, for a profile with limits, the games it lets them see), and every game is
//! in the same shape `GET /games` answers, with the person's own favourite, plays and last played. What someone
//! played, loves and plays most is WittyPlay's own (`personal::game_list`). The shelves are cut from the
//! index here, with no call to the host for the games.

use super::AppState;
use crate::app::App;
use crate::gameindex::{self, Light, Mine, card, mine_of};
use crate::gameitem::visible_game;
use crate::personal::{GameListEntry, game_list};
use crate::web::{Done, Fail, Who, done, first, path_int};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path as FsPath;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, State, get, post};
use witty::{Cx, Problem};
use wittyplay_core::folder::SafeDir;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/home", get(games_home))
        .route("/games/{id}/check", get(game_check))
        .route("/games/setup", get(setup_who))
        .route("/games/setup/ask", post(setup_ask))
}

/// Games on a shelf.
pub const HOME_SHELF_GAMES: usize = 24;
/// Covers in the hero.
pub const HOME_HERO: usize = 15;
/// Genre shelves, and series shelves, at most.
pub const HOME_SHELVES: usize = 6;
/// The most games of one library the home reads.
const HOME_READ: usize = 5000;

#[derive(serde::Serialize)]
pub struct Save {
    slot: i32,
    #[serde(rename = "updatedAt")]
    updated_at: i64,
    #[serde(rename = "hasThumb")]
    has_thumb: bool,
}

/// Looks for the automatic save among a game's files.
pub fn resume_save(dir: &FsPath) -> Option<Save> {
    let name = "auto"; // wittyplay_stream::slot_name(0)
    let dir = SafeDir::open(dir).ok()?;
    let st = dir.metadata(&format!("{name}.state")).ok()?;
    let at = st.modified().ok()?.into_std().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(Save { slot: 0, updated_at: at, has_thumb: dir.has(&format!("{name}.png")) })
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
pub fn pick_hero<'a>(cont: &[&'a Light], favs: &[&'a Light], rated: &[&'a Light], recent: &[&'a Light], day: u64) -> Vec<&'a Light> {
    let mut out: Vec<&Light> = vec![];
    let mut seen = HashSet::new();
    let mut add = |it: &'a Light, limit: usize, out: &mut Vec<&'a Light>| {
        if it.has_poster && !seen.contains(&it.id) && out.len() < limit {
            seen.insert(it.id);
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

/// GET /games/home[?library=]: one games library's home, or, with none named, every games library this
/// person has, together. With no games library the home is empty (no hero, no shelves).
pub async fn do_home(app: &App, host: &HostClient, module: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let lib = first(q, "library").unwrap_or("").to_string();
    let games: Vec<String> = host.list_libraries().await?.libraries.into_iter().filter(|l| l.kind == "games").map(|l| l.id).collect();
    let chosen: Vec<String> = if lib.is_empty() {
        games
    } else {
        let lib_id: i64 = lib.parse().unwrap_or(0);
        if lib_id <= 0 || !games.contains(&lib) {
            return Err(Fail::not_found("library not found"));
        }
        vec![lib]
    };
    let mut all = vec![];
    for lib in &chosen {
        gameindex::ensure(app, module, lib).await?;
        all.extend(gameindex::lights(app, lib.parse().unwrap_or(0), HOME_READ)?);
    }
    if who.limited {
        let ids: Vec<i64> = all.iter().map(|l| l.id).collect();
        let ok = gameindex::visible(host, &ids).await?;
        all.retain(|l| ok.contains(&l.id));
    }
    let by_id: HashMap<i64, &Light> = all.iter().map(|i| (i.id, i)).collect();
    // Someone's own lists, in their own order, with what they can no longer see (or what isn't in
    // this library) left out.
    let mine = |entries: &[GameListEntry]| -> Vec<&Light> { entries.iter().filter_map(|e| by_id.get(&e.item_id).copied()).collect() };
    let played = game_list(app, who.id, false, false, 60)?;
    let favs = game_list(app, who.id, true, false, 60)?;
    let most = game_list(app, who.id, false, true, 60)?;
    let entry_of: HashMap<i64, &GameListEntry> = played.iter().map(|e| (e.item_id, e)).collect();
    let (min_played, all_favs, all_most) = (mine(&played), mine(&favs), mine(&most));

    // newest additions first, as they come
    let recent: Vec<&Light> = all.iter().take(HOME_SHELF_GAMES).collect();
    let mut rated: Vec<&Light> = all.iter().filter(|i| i.score >= 0.1).collect();
    rated.sort_by(|a, b| b.score.total_cmp(&a.score));
    rated.truncate(60);

    struct Continue<'a> {
        item: &'a Light,
        plays: i64,
        last_played: i64,
        save: Option<Save>,
    }
    let mut cont: Vec<Continue> = vec![];
    for it in &min_played {
        if cont.len() >= 12 {
            break;
        }
        let e = entry_of.get(&it.id);
        cont.push(Continue {
            item: it,
            plays: e.map_or(0, |e| e.plays),
            last_played: e.map_or(0, |e| e.last_played),
            save: resume_save(&app.save_dir(who.id, it.id)?),
        });
    }
    let fav_items: Vec<&Light> = all_favs.iter().copied().take(HOME_SHELF_GAMES).collect();
    let most_items: Vec<&Light> = all_most.iter().copied().take(HOME_SHELF_GAMES).collect();

    // Shelves: a genre of at least four games, a series (collection) of at least two; the biggest first.
    let mut genres: BTreeMap<&str, Vec<&Light>> = BTreeMap::new();
    let mut series: BTreeMap<&str, Vec<&Light>> = BTreeMap::new();
    for it in &all {
        for g in &it.genres {
            genres.entry(g).or_default().push(it);
        }
        for c in &it.collections {
            series.entry(c).or_default().push(it);
        }
    }
    fn biggest<'a>(m: BTreeMap<&str, Vec<&'a Light>>, least: usize) -> Vec<(String, Vec<&'a Light>)> {
        let mut v: Vec<_> = m.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        v.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take_while(|(_, v)| v.len() >= least).take(HOME_SHELVES).collect()
    }
    let mut shelves: Vec<(&'static str, String, usize, Vec<&Light>)> = vec![];
    for (name, mut items) in biggest(genres, 4) {
        // best rated first
        items.sort_by(|a, b| b.score.total_cmp(&a.score));
        let count = items.len();
        items.truncate(HOME_SHELF_GAMES);
        shelves.push(("genre", name, count, items));
    }
    for (name, mut items) in biggest(series, 2) {
        // oldest first
        items.sort_by_key(|i| i.year.unwrap_or(i64::MAX));
        let count = items.len();
        items.truncate(HOME_SHELF_GAMES);
        shelves.push(("series", name, count, items));
    }
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
    let cont_items: Vec<&Light> = cont.iter().map(|c| c.item).collect();
    let hero = pick_hero(&cont_items, &fav_items, &rated, &recent, day);

    // every game shown, as the pages draw it, with this person's own marks
    let mut want: Vec<i64> = vec![];
    for list in [&hero, &recent, &fav_items, &most_items, &cont_items] {
        want.extend(list.iter().map(|l| l.id));
    }
    for s in &shelves {
        want.extend(s.3.iter().map(|l| l.id));
    }
    want.sort_unstable();
    want.dedup();
    let (shapes, kept) = (gameindex::shapes(app, &want)?, mine_of(app, who.id)?);
    let cards = |list: &[&Light]| -> Vec<Value> {
        list.iter()
            .filter_map(|l| shapes.get(&l.id).map(|s| card(s.clone(), &kept.get(&l.id).copied().unwrap_or_else(Mine::default))))
            .collect()
    };
    let continuing: Vec<Value> = cont
        .iter()
        .filter_map(|c| {
            let item = cards(&[c.item]).pop()?;
            let mut v = json!({"item": item, "plays": c.plays, "lastPlayed": c.last_played});
            if let Some(s) = &c.save {
                v["save"] = json!(s);
            }
            Some(v)
        })
        .collect();
    let shelf_json: Vec<Value> = shelves
        .iter()
        .map(|(kind, name, count, items)| json!({"kind": kind, "name": name, "count": count, "items": cards(items)}))
        .collect();
    Ok((
        200,
        json!({
            "hero": cards(&hero),
            "continue": continuing,
            "recent": cards(&recent),
            "favourites": cards(&fav_items),
            "favouriteIds": all_favs.iter().map(|i| i.id).collect::<Vec<_>>(),
            "mostPlayed": cards(&most_items),
            "shelves": shelf_json,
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
    Ok(done(do_home(&app, cx.host(), cx.host_as_module(), &Who::of(&app, &cx)?, &q).await))
}
async fn game_check(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    Ok(done(do_check(&app, cx.host(), &id).await))
}

/// How long before the same person's ask reaches the administrators again.
const ASK_AGAIN_SECS: i64 = 3600;

/// `GET /games/setup`: who sets games up here, so a page can say whom to ask.
async fn setup_who(State(_): AppState, cx: Cx) -> Result<Response, Problem> {
    let users = cx.host_as_module().list_users().await?;
    let admin = users.users.into_iter().find(|u| u.admin).map(|u| u.name).unwrap_or_default();
    Ok(done(Ok((200, serde_json::json!({ "admin": admin, "sizes": player_sizes() })))))
}

/// The bytes each player takes on this server's system, by its id.
fn player_sizes() -> std::collections::HashMap<String, u64> {
    #[derive(serde::Deserialize)]
    struct Build {
        name: String,
        os: String,
        arch: String,
        size: u64,
    }
    let builds: Vec<Build> = serde_json::from_str(include_str!("../../../../native.json")).unwrap_or_default();
    builds
        .into_iter()
        .filter(|b| b.os == std::env::consts::OS && b.arch == std::env::consts::ARCH)
        .filter_map(|b| Some((b.name.split_once("_libretro.")?.0.to_string(), b.size)))
        .collect()
}

/// `POST /games/setup/ask`: tells the administrators that someone is waiting to play, once an hour at most.
async fn setup_ask(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    static ASKED: std::sync::Mutex<Vec<(i64, i64)>> = std::sync::Mutex::new(Vec::new());
    let who = Who::of(&app, &cx)?;
    let now = crate::api::online::now_s();
    let due = {
        let mut asked = ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        asked.retain(|(_, at)| now - at < ASK_AGAIN_SECS);
        let due = !asked.iter().any(|(id, _)| *id == who.id);
        if due {
            asked.push((who.id, now));
        }
        due
    };
    if due {
        let module = cx.host_as_module();
        let name = module.list_users().await?.users.into_iter().find(|u| app.person(&u.id).ok() == Some(who.id)).map(|u| u.name);
        let note = witty::host::Notification {
            kind: "setup".into(),
            title: format!("{} would like to play games", name.as_deref().unwrap_or("Someone")),
            body: Some("No game can be played yet. Open Games to set up the consoles.".into()),
            to: vec![],
            link: Some("/page/wittyplay-store".into()),
        };
        if let Err(e) = module.notify(&note).await {
            ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(id, _)| *id != who.id);
            return Err(e);
        }
    }
    Ok(done(Ok((200, serde_json::json!({ "sent": true })))))
}
