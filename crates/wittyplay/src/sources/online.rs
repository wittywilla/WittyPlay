// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay Online's sources: its home row, classics by era, friends, rooms, save states,
//! memories, controllers, and the two pages of choices about friends (Go's sdui_sources.go).
//!
//! What a person may see comes from the host, asked as that person; what they played, their saves,
//! screenshots, friends and the games being played now are WittyPlay's own (`crate::play`, `crate::api::{online,saves,shots}`).

use super::{Ctx, button, cmd, cmd_with, item, nav, nav_layer, plural, switch};
use crate::api::online::{kids_friends, now_s, people, play_friends, play_presence, presence_of};
use crate::api::saves::{SaveSlot, list_saves_in};
use crate::api::shots::list_shots;
use crate::gameitem::{item_console, item_number};
use crate::hooks::Row;
use crate::personal::game_list;
use crate::play::seats::{SeatView, TableView};
use crate::web::Fail;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use witty::host::{HostClient, Item, ListItemsParams};

/// As many games as the classics are made from.
const MAX_VISIBLE_GAMES: usize = 20000;

/// Eras as WittyPlay Online shows them, in the order its Classics tab lists them.
pub const ERA_ORDER: &[&str] = &["first", "8-bit", "16-bit", "early-3d", "disc", "pocket"];

/// An era's badge and title.
pub fn era_label(era: &str) -> Option<(&'static str, &'static str)> {
    Some(match era {
        "first" => ("First era", "First-era classics"),
        "8-bit" => ("8-bit", "8-bit classics"),
        "16-bit" => ("16-bit", "16-bit classics"),
        "early-3d" => ("3D era", "3D-era classics"),
        "disc" => ("Disc era", "Disc-era classics"),
        "pocket" => ("Handheld", "Handheld classics"),
        _ => return None,
    })
}

fn presence_words(state: &str) -> &'static str {
    match state {
        "playing" => "Playing",
        "online" => "Online",
        "away" => "Away",
        _ => "Offline",
    }
}

/// Answers one of these sources, as every row of it.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    match name {
        "wittyplay.recent" => recent(c).await,
        "wittyplay.collections" => or_finding(c, collections(c).await?).await,
        "wittyplay.friends" => friends(c).await,
        "wittyplay.rooms" => rooms(c).await,
        "wittyplay.room" => Ok(room(c)),
        "wittyplay.invites" => invites(c).await,
        "wittyplay.saveStates" => save_states(c).await,
        "wittyplay.memories" => memories(c).await,
        "wittyplay.controllers" => Ok(controllers(c)),
        "wittyplay.privacy" => privacy(c),
        "wittyplay.kidsFriends" => kids_friend_rows(c).await,
        _ => Ok(vec![]),
    }
}

// ---------------------------------------------------------------- games as the host describes them

/// Every game the person may see in the games libraries, with what they watched.
pub async fn visible_games(host: &HostClient, user: i64) -> Result<Vec<Item>, Fail> {
    let mut out = vec![];
    for lib in host.list_libraries().await?.libraries.into_iter().filter(|l| l.kind == "games") {
        let mut cursor = None;
        while out.len() < MAX_VISIBLE_GAMES {
            let q = ListItemsParams {
                library: Some(lib.id.clone()),
                kind: Some("game".into()),
                limit: Some(500),
                cursor: cursor.clone(),
                detail: Some(true),
                watched_by: Some(user.to_string()),
                ..Default::default()
            };
            // a library this person can't open is left out
            let Ok(p) = host.list_items(&q).await else { break };
            out.extend(p.items);
            cursor = p.next;
            if cursor.is_none() {
                break;
            }
        }
    }
    Ok(out)
}

/// These games as far as the person may see them, by number.
pub async fn games_by_id(host: &HostClient, user: i64, ids: &[i64]) -> Result<HashMap<i64, Item>, Fail> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(500) {
        let q = ListItemsParams {
            kind: Some("game".into()),
            ids: Some(chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",")),
            limit: Some(chunk.len() as i64),
            detail: Some(true),
            watched_by: Some(user.to_string()),
            ..Default::default()
        };
        for it in host.list_items(&q).await?.items {
            if it.kind == "game" {
                out.insert(item_number(&it), it);
            }
        }
    }
    Ok(out)
}

/// Says whether the person may open a game, from the host.
pub async fn may_open(host: &HostClient, id: i64) -> bool {
    id > 0 && host.get_item(&id.to_string(), &Default::default()).await.is_ok_and(|it| it.kind == "game")
}

fn field_text(it: &Item, keys: &[&str]) -> String {
    keys.iter().find_map(|k| it.fields.get(*k).and_then(Value::as_str)).unwrap_or_default().to_string()
}

/// A console's short name (SNES, Mega Drive) for the home row's console bar; its id when it has none.
pub fn console_short(c: &Ctx<'_>, id: &str) -> String {
    if let Some((name, short)) = c.app.hooks.cores.console_names(id) {
        return if short.is_empty() { name } else { short };
    }
    match wittyplay_core::consoles::by_id(id) {
        Some(k) if !k.short.is_empty() => k.short,
        Some(k) => k.name,
        None => id.to_string(),
    }
}

/// One game as a page shows it.
pub fn game_item(c: &Ctx<'_>, g: &Item) -> super::Item {
    let id = item_number(g).to_string();
    let d = g.detail.as_ref();
    let mut it = item(&id, "game", &g.title)
        .route(format!("/game/{id}"))
        .text_field("overview", field_text(g, &["wittyplay.overview", "overview"]))
        .text_field("tagline", field_text(g, &["wittyplay.tagline", "tagline"]))
        .text_field("contentRating", d.and_then(|d| d.certificate.clone()).unwrap_or_default())
        .text_field("studio", d.and_then(|d| d.studio.clone()).unwrap_or_default());
    if let Some(d) = d {
        if d.runtime.unwrap_or(0.0) > 0.0 {
            it = it.set("runtimeSec", json!(d.runtime));
        }
        if !d.genres.is_empty() {
            it = it.set("genres", json!(d.genres));
        }
        if let Some(s) = d.score.filter(|s| *s > 0.0) {
            it = it.set("rating", json!(s));
        }
    }
    if let Some(y) = g.year.or(d.and_then(|d| d.year)).filter(|y| *y > 0) {
        it = it.set("year", json!(y)).sub(y.to_string());
    }
    if g.poster.as_deref().is_some_and(|p| !p.is_empty()) {
        it = it.image("poster", format!("/api/items/{id}/poster"));
    }
    if let Some(b) = g.fields.get("wittyplay.backdrop").and_then(Value::as_str).filter(|b| !b.is_empty()) {
        let _ = b;
        it = it.image("backdrop", format!("/api/items/{id}/backdrop"));
    }
    let console = item_console(g);
    if !console.is_empty() {
        it = it.set("console", json!(console_short(c, &console)));
    }
    let titles = json!({
        "native": field_text(g, &["wittyplay.titleNative"]),
        "english": field_text(g, &["wittyplay.titleEnglish"]),
        "romanized": field_text(g, &["wittyplay.titleRomanized"]),
    });
    if titles.as_object().is_some_and(|m| m.values().any(|v| v.as_str() != Some(""))) {
        it = it.set("titles", titles);
    }
    it
}

impl super::Item {
    fn text_field(self, k: &str, v: String) -> Self {
        if v.is_empty() { self } else { self.set(k, Value::String(v)) }
    }
}

/// How many may play a console's games at once.
pub fn players_words(ports: i64) -> String {
    if ports <= 1 { "1 player".into() } else { format!("1 to {ports} players") }
}

/// Time played as a person says it: "Played 3 hr 12 min".
pub fn played_words(sec: f64) -> String {
    if sec < 60.0 {
        return String::new();
    }
    let (h, m) = ((sec / 3600.0) as i64, ((sec / 60.0) as i64) % 60);
    match (h, m) {
        (0, m) => format!("Played {m} min"),
        (h, 0) => format!("Played {h} hr"),
        (h, m) => format!("Played {h} hr {m} min"),
    }
}

/// Starts a game's line with its era and how many may play, and gives it its era's badge.
pub fn era_line(c: &Ctx<'_>, it: super::Item, console: &str) -> (super::Item, Vec<String>) {
    let t = c.app.hooks.cores.console_traits(console);
    let mut line = vec![];
    let mut it = it;
    if let Some((badge, title)) = era_label(&t.era) {
        it = it.badges([badge]);
        line.push(title.to_string());
    }
    if t.ports > 0 {
        line.push(players_words(t.ports));
    }
    (it, line)
}

/// A game's buttons in the home row's detail panel: A plays it (Resume when it has a save state), Y
/// opens its page.
pub fn game_actions(id: i64, saved: bool) -> Vec<Value> {
    vec![
        button("play", if saved { "Resume" } else { "Play" }, "a", nav(format!("/game/{id}"))),
        button("details", "Details", "y", nav(format!("/item/{id}"))),
    ]
}

// ---------------------------------------------------------------- saves

/// The slot of a person's own save made last (1 to the most), or 0 for none.
pub fn latest_own_save(saves: &[SaveSlot]) -> i32 {
    let (mut best, mut at) = (0, 0);
    for s in saves {
        if (1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&s.slot) && s.updated_at > at {
            (best, at) = (s.slot, s.updated_at);
        }
    }
    best
}

/// What a slot is called when its person named it nothing.
pub fn slot_title(slot: i32) -> String {
    match slot {
        0 => "Automatic save".into(),
        wittyplay_ipc::SLOT_UNDO => "Before the last load".into(),
        wittyplay_ipc::SLOT_PREV_AUTO => "Automatic save before starting over".into(),
        n => format!("Save state {n}"),
    }
}

fn save_title(s: &SaveSlot) -> String {
    if s.name.is_empty() { slot_title(s.slot) } else { s.name.clone() }
}

/// When something was saved: "Today 19:42", "Yesterday 08:10", "3 November".
pub fn saved_words(unix: i64) -> String {
    saved_words_at(unix, jiff::Timestamp::now().as_second())
}

/// [`saved_words`], with the time now given.
pub fn saved_words_at(unix: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let at = jiff::Timestamp::from_second(unix).unwrap_or_default().to_zoned(zone.clone());
    let nowz = jiff::Timestamp::from_second(now).unwrap_or_default().to_zoned(zone);
    let (d1, d2) = (nowz.date(), at.date());
    if d1 == d2 {
        return format!("Today {}", at.strftime("%H:%M"));
    }
    if d1.yesterday().ok() == Some(d2) {
        return format!("Yesterday {}", at.strftime("%H:%M"));
    }
    if d1.year() == d2.year() { at.strftime("%-d %B").to_string() } else { at.strftime("%-d %B %Y").to_string() }
}

/// Where a save's picture is served: the module's own routes.
pub fn save_thumb(item: i64, slot: i32) -> String {
    format!("/api/modules/wittyplay/games/{item}/saves/{slot}/thumb")
}

/// Where a kept screenshot is served.
pub fn shot_picture(item: i64, name: &str) -> String {
    format!("/api/modules/wittyplay/games/{item}/shots/{name}")
}

// ---------------------------------------------------------------- the sources

/// recent: the games this profile played, newest first, with their era, how many may play, how long
/// it has played and its latest save.
async fn recent(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let limit = if c.ask.limit == 0 { 200 } else { c.ask.limit };
    // Each part kept under the cap before adding, so a caller's huge offset or limit can't wrap.
    let want = 2 * (c.ask.offset.min(400) + limit.min(400));
    let entries = game_list(c.app, c.who.id, false, false, want.min(400) as i64)?;
    let ids: Vec<i64> = entries.iter().map(|e| e.item_id).collect();
    let seen = games_by_id(c.host, c.who.id, &ids).await?;
    let mut out = vec![];
    for e in &entries {
        let Some(g) = seen.get(&e.item_id) else { continue };
        let console = item_console(g);
        let (mut it, mut line) = era_line(c, game_item(c, g), &console);
        let pos = g.watched.iter().find(|w| w.person == c.who.id).and_then(|w| w.position).unwrap_or(0.0);
        let words = played_words(pos);
        if !words.is_empty() {
            line.push(words);
            it = it.set("runtimeSec", json!(pos));
        }
        let slot = latest_own_save(&saves_of(c, e.item_id));
        if slot > 0 {
            line.push(format!("Save state {slot} ready"));
        }
        out.push(it.sub(line.join(" · ")).actions(game_actions(e.item_id, slot > 0)).done());
    }
    // Nothing played yet: the home row is never empty while there are games. It shows the classics,
    // by title, in the same large tiles, so the first game is one press away.
    if out.is_empty() && c.ask.offset == 0 {
        let classics = classics_row(c).await?;
        return or_finding(c, classics).await;
    }
    Ok(out)
}

/// A shelf's games or, when it has none while a games library is being scanned, a card saying how
/// far that has got: the shelf says games are on their way, not that there's no library.
async fn or_finding(c: &Ctx<'_>, out: Vec<Row>) -> Result<Vec<Row>, Fail> {
    if !out.is_empty() || c.ask.offset > 0 {
        return Ok(out);
    }
    Ok(finding_items(&c.app.hooks.library.finding_games(c.who.id).await))
}

/// Cards for the libraries being scanned: "Finding your games", "1,204 found so far in Games", each
/// opening its library.
pub fn finding_items(found: &[crate::hooks::GamesFinding]) -> Vec<Row> {
    found
        .iter()
        .map(|f| {
            let sub = if f.found > 0 {
                format!("{} found so far in {}", super::thousands(f.found), f.name)
            } else {
                format!("Looking through {}…", f.name)
            };
            item(format!("finding-{}", f.library), "view", "Finding your games")
                .sub(sub)
                .icon("game")
                .route(format!("/library/{}", f.library))
                .done()
        })
        .collect()
}

/// Every game this profile may see, by era then title, each with its era's badge, who may play and
/// its buttons: what the home row shows before anything was played.
async fn classics_row(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let mut games = visible_games(c.host, c.who.id).await?;
    let rank = |g: &Item| ERA_ORDER.iter().position(|e| *e == c.app.hooks.cores.console_traits(&item_console(g)).era).map_or(0, |i| i + 1);
    games.sort_by(|a, b| {
        let (x, y) = (rank(a), rank(b));
        if x != y {
            // a console with an era first, then none
            return match (x, y) {
                (0, _) => std::cmp::Ordering::Greater,
                (_, 0) => std::cmp::Ordering::Less,
                _ => x.cmp(&y),
            };
        }
        a.title.to_lowercase().cmp(&b.title.to_lowercase())
    });
    Ok(games
        .iter()
        .map(|g| {
            let (it, line) = era_line(c, game_item(c, g), &item_console(g));
            it.sub(line.join(" · ")).actions(game_actions(item_number(g), false)).done()
        })
        .collect())
}

/// collections: the games this profile may see, by era, with how many each has. With an era, the
/// games of that era, by title.
async fn collections(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let games = visible_games(c.host, c.who.id).await?;
    let era = c.ask.str("era");
    if !era.is_empty() {
        let badge = era_label(&era).map(|l| l.0);
        let mut out: Vec<(String, Row)> = games
            .iter()
            .filter(|g| c.app.hooks.cores.console_traits(&item_console(g)).era == era)
            .map(|g| {
                let mut it = game_item(c, g);
                if let Some(b) = badge {
                    it = it.badges([b]);
                }
                (g.title.to_lowercase(), it.done())
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        return Ok(out.into_iter().map(|(_, r)| r).collect());
    }
    let mut count: BTreeMap<String, i64> = BTreeMap::new();
    for g in &games {
        *count.entry(c.app.hooks.cores.console_traits(&item_console(g)).era).or_default() += 1;
    }
    let mut out = vec![];
    for era in ERA_ORDER {
        let n = count.get(*era).copied().unwrap_or(0);
        if n == 0 {
            continue;
        }
        let (badge, title) = era_label(era).unwrap_or(("", ""));
        out.push(
            item(format!("era-{era}"), "collection", title)
                .count(n)
                .badges([badge])
                .icon("game")
                .sub(format!("{n} {}", plural(n, "game", "games")))
                .route(format!("/games?era={era}"))
                .done(),
        );
    }
    Ok(out)
}

/// The room of a friend that this profile may join now, oldest first: what the rooms source lists.
async fn joinable_rooms(c: &Ctx<'_>, friends: &[i64]) -> Vec<TableView> {
    if c.who.kind == "kids" || c.who.kind == "guest" {
        return vec![];
    }
    let mut out = vec![];
    for t in c.app.play.seats.tables_now() {
        if !t.open || t.host == c.who.id || !friends.contains(&t.host) || t.holders.iter().any(|h| h.user_id == c.who.id) {
            continue; // in it already: it's this profile's room
        }
        if seats_taken(&t) >= t.game.players.max(1) || !may_open(c.host, t.game.item).await {
            continue;
        }
        out.push(t);
    }
    out
}

/// How many players a room has: its host and everyone in a seat.
pub fn seats_taken(t: &TableView) -> i64 {
    1 + t.holders.iter().filter(|h| h.seat > 0).count() as i64
}

fn room_words(host_name: &str) -> String {
    format!("Shared · {host_name}")
}

/// friends: the profiles this one may see, each with what it's doing, playing first. Each has the
/// buttons that fit: Join, when the friend's room is open to this profile; Invite, when this profile
/// is playing a game as its host and the friend isn't in it, or Cancel the invite once it's sent.
async fn friends(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let mut friends = play_friends(c.app, c.host, c.who.id, &c.who.kind).await?;
    let ids: Vec<i64> = friends.iter().map(|f| f.id).collect();
    let pres = play_presence(c.app, &friends, now_s())?;
    let rank = |id: i64| match pres.get(&id).map(|p| p.state.as_str()) {
        Some("playing") => 0,
        Some("online") => 1,
        Some("away") => 2,
        _ => 3,
    };
    friends.sort_by_key(|f| rank(f.id));
    let tables = c.app.play.seats.tables_now();
    let mine = tables.iter().find(|t| t.host == c.who.id);
    let mut sent = BTreeMap::new();
    if let Some(m) = mine {
        for inv in c.app.play.invites.from(c.who.id) {
            if inv.session == m.session {
                sent.entry(inv.to).or_insert(inv);
            }
        }
    }
    let mut rooms = BTreeMap::new();
    for t in joinable_rooms(c, &ids).await {
        rooms.entry(t.host).or_insert(t);
    }
    let mut out = vec![];
    for f in &friends {
        let p = pres.get(&f.id);
        let state = p.map_or("offline", |p| p.state.as_str());
        let mut sub = presence_words(state).to_string();
        // A game this profile couldn't open itself is "Playing", with no title.
        if let Some(p) = p
            && state == "playing"
            && may_open(c.host, p.item).await
        {
            sub = format!("Playing {}", p.game);
        }
        // A person card that opens nothing: there's no profile page to open. Its buttons are beside it.
        let mut it = item(format!("profile-{}", f.id), "person", &f.name).sub(sub).badges([presence_words(state)]).icon("user");
        let mut actions = vec![];
        if let Some(t) = rooms.get(&f.id) {
            actions.push(button("join", "Join", "a", cmd("wittyplay.room.join", &t.session)));
        }
        if let Some(m) = mine
            && f.id != m.host
            && !m.holders.iter().any(|h| h.user_id == f.id)
        {
            if let Some(inv) = sent.get(&f.id) {
                it = it.badge("Invited");
                actions.push(button("uninvite", "Cancel the invite", "y", cmd("wittyplay.invite.cancel", &inv.id)));
            } else {
                actions.push(button(
                    "invite",
                    format!("Invite to {}", m.game.title),
                    "x",
                    cmd("wittyplay.friend.invite", f.id.to_string()),
                ));
            }
        }
        out.push(it.actions(actions).done());
    }
    Ok(out)
}

/// invites: the invites this profile was sent and may still answer, newest first, each with Accept
/// (into the game: its page with the invite, which the app's player accepts) and Decline.
async fn invites(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let live: Vec<String> = c.app.play.seats.tables_now().into_iter().map(|t| t.session).collect();
    let mut out = vec![];
    for inv in c.app.play.invites.to(c.who.id) {
        if !live.contains(&inv.session) || !may_open(c.host, inv.item).await {
            continue;
        }
        let accept = nav(format!("/game/{}?invite={}", inv.item, inv.id));
        out.push(
            item(format!("invite-{}", inv.id), "view", format!("{} invites you to play", inv.from_name))
                .sub(&inv.title)
                .icon("users")
                .badges(["Invite"])
                .action(accept.clone())
                .actions(vec![
                    button("accept", "Accept", "a", accept),
                    button("decline", "Decline", "b", cmd("wittyplay.invite.decline", &inv.id)),
                ])
                .done(),
        );
    }
    Ok(out)
}

/// rooms: the open rooms this profile may join: friends' games with a seat free, of games it may
/// play. None for a Kids profile or a guest.
async fn rooms(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    if c.who.kind == "kids" || c.who.kind == "guest" || c.app.play.seats.tables_now().is_empty() {
        return Ok(vec![]);
    }
    let friends: Vec<i64> = play_friends(c.app, c.host, c.who.id, &c.who.kind).await?.iter().map(|f| f.id).collect();
    let mut out = vec![];
    for t in joinable_rooms(c, &friends).await {
        let (taken, total) = (seats_taken(&t), t.game.players.max(1));
        let join = cmd("wittyplay.room.join", &t.session);
        out.push(
            item(&t.session, "view", format!("{} · {taken} of {total}", t.game.title))
                .sub(room_words(&t.host_name))
                .count(taken)
                .icon("users")
                .badges(["Shared"])
                .action(join.clone())
                .actions(vec![button("join", "Join", "a", join)])
                .done(),
        );
    }
    Ok(out)
}

/// The game this profile is playing now, as its host or in a seat.
fn own_table(c: &Ctx<'_>) -> Option<TableView> {
    c.app.play.seats.tables_now().into_iter().find(|t| t.host == c.who.id || t.holders.iter().any(|h| h.user_id == c.who.id))
}

/// A game's seats as this profile sees them: the host's own view carries the code, which lets anyone join.
fn seats_of(c: &Ctx<'_>, t: &TableView) -> Option<SeatView> {
    c.app.play.seats.view(&t.session, t.host == c.who.id)
}

/// A game's saves in this profile's folder.
fn saves_of(c: &Ctx<'_>, item: i64) -> Vec<SaveSlot> {
    c.app.save_dir(c.who.id, item).map(|d| list_saves_in(&d)).unwrap_or_default()
}

/// room: this profile's room (a view), then each player as a person: the host, "Player n", or
/// "Waiting…" for a free seat. The room's code, which lets anyone join, is the host's alone to see.
fn room(c: &Ctx<'_>) -> Vec<Row> {
    let Some(t) = own_table(c) else { return vec![] };
    let mut room =
        item(&t.session, "view", &t.game.title).sub(room_words(&t.host_name)).icon("users").badges(["Shared"]).count(seats_taken(&t));
    if t.host == c.who.id {
        if let Some(code) = seats_of(c, &t).map(|v| v.code).filter(|code| !code.is_empty()) {
            let join = format!("/games?join={code}");
            room = room.tagline(&code).route(&join).link(join);
        }
        if t.open {
            room = room.badge("Open");
        }
        room = room.actions(room_actions(c, &t));
    } else {
        // Someone who joined plays it on the game's page as a seat in this game, or leaves.
        room = room.actions(vec![
            button("play", "Play", "a", nav(format!("/game/{}?join={}", t.game.item, t.session))),
            button(
                "leave",
                "Leave",
                "b",
                json!({"type": "command", "op": "wittyplay.room.leave", "item": t.session, "params": {"user": c.who.id.to_string()}, "confirm": "Leave this game?"}),
            ),
        ]);
    }
    let mut out = vec![room.done()];
    for n in 0..t.game.players.max(1) {
        let mut it = item(format!("{}-p{}", t.session, n + 1), "person", "")
            .sub(format!("Player {}", n + 1))
            .badges([format!("P{}", n + 1)])
            .icon("user");
        if n == 0 {
            it = it.set("title", json!(t.host_name)).sub("Host");
        } else if let Some(h) = t.holders.iter().find(|h| h.seat == n) {
            it = it.set("title", json!(h.name));
        } else {
            it = it.set("title", json!("Waiting…")).sub("Free").set("badges", json!(["Free"]));
        }
        out.push(it.done());
    }
    out
}

/// The host's buttons on its room: back into the game, a code to invite someone with, and opening
/// the room to friends or closing it. A Kids or guest profile's room can't be opened.
fn room_actions(c: &Ctx<'_>, t: &TableView) -> Vec<Value> {
    let mut out = vec![
        button("play", "Play", "a", json!({"type": "play", "item": t.game.item.to_string()})),
        button("invite", "Invite", "x", cmd("wittyplay.room.invite", &t.session)),
    ];
    if c.who.kind == "kids" || c.who.kind == "guest" {
    } else if t.open {
        out.push(button("close", "Close the room", "y", cmd("wittyplay.room.close", &t.session)));
    } else {
        out.push(button("open", "Open to friends", "y", cmd("wittyplay.room.create", &t.session)));
    }
    out
}

/// saveStates: one game's saves, a person's own first, newest first.
async fn save_states(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let id = c.ask.int("item");
    if id <= 0 || !may_open(c.host, id).await {
        return Ok(vec![]);
    }
    let mut saves = saves_of(c, id);
    let own = |s: &SaveSlot| (1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&s.slot);
    saves.sort_by(|a, b| own(b).cmp(&own(a)).then(b.updated_at.cmp(&a.updated_at)));
    Ok(saves
        .iter()
        .map(|sv| {
            let mut it = item(format!("slot-{}", sv.slot), "view", save_title(sv))
                .sub(saved_words(sv.updated_at))
                .icon("history")
                .route(format!("/game/{id}"))
                .badges(["Save"]);
            if sv.has_thumb {
                it = it.image("backdrop", save_thumb(id, sv.slot));
            }
            it.done()
        })
        .collect())
}

/// memories: this profile's own saves and kept screenshots, in every game it may still see, newest
/// first.
async fn memories(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let Ok(base) = c.app.data_dir().map(|d| d.join("saves").join(format!("u{}", c.who.id))) else { return Ok(vec![]) };
    let Ok(entries) = std::fs::read_dir(base) else { return Ok(vec![]) };
    let mut ids: Vec<i64> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_string_lossy().strip_prefix('i').and_then(|n| n.parse::<i64>().ok()))
        .filter(|n| *n > 0)
        .collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let seen = games_by_id(c.host, c.who.id, &ids).await?;
    let mut all: Vec<(i64, Row)> = vec![];
    for id in &ids {
        let Some(g) = seen.get(id) else { continue };
        for sv in saves_of(c, *id) {
            if !(1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&sv.slot) {
                continue;
            }
            let mut it = item(format!("save-{id}-{}", sv.slot), "view", &g.title)
                .sub(format!("{} · {}", save_title(&sv), saved_words(sv.updated_at)))
                .badges(["Save"])
                .icon("history")
                .route(format!("/game/{id}"));
            if sv.has_thumb {
                it = it.image("backdrop", save_thumb(*id, sv.slot));
            }
            all.push((sv.updated_at, it.done()));
        }
        let shots = c.app.save_dir(c.who.id, *id).map(|d| list_shots(&d)).unwrap_or_default();
        for sh in shots {
            let stem = sh.name.strip_suffix(".png").unwrap_or(&sh.name);
            let it = item(format!("shot-{id}-{stem}"), "photo", &g.title)
                .sub(format!("Screenshot · {}", saved_words(sh.taken)))
                .badges(["Shot"])
                .action(nav_layer(format!("/page/wittyplay-memory?item={id}&name={}", query_escape(&sh.name))))
                .image("backdrop", shot_picture(*id, &sh.name));
            all.push((sh.taken, it.done()));
        }
    }
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Ok(all.into_iter().map(|(_, r)| r).collect())
}

/// Writes text for a query: spaces are pluses, and anything but letters, digits and `-_.~` is a
/// percent and its two digits.
pub fn query_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// controllers: each player of the game this profile is in, and who or what is playing it. A
/// controller's battery and kind are the device's to say: the module doesn't see them.
fn controllers(c: &Ctx<'_>) -> Vec<Row> {
    let Some(t) = own_table(c) else { return vec![] };
    let device = seats_of(c, &t).map(|v| v.host.device).unwrap_or_default();
    (0..t.game.players.max(1))
        .map(|n| {
            let mut it =
                item(format!("player-{}", n + 1), "view", format!("Player {}", n + 1)).icon("devices").badges([format!("P{}", n + 1)]);
            let holder = t.holders.iter().find(|h| h.seat == n);
            if n == 0 {
                let mut sub = t.host_name.clone();
                if !device.is_empty() {
                    sub += &format!(" · {device}");
                }
                it = it.sub(sub);
            } else if let Some(h) = holder {
                it = it.sub(&h.name);
            } else {
                it = it.sub("No controller").badge("Free");
            }
            it.done()
        })
        .collect()
}

/// privacy: the two choices a profile makes about what its friends know, as switches in a Form
/// (wittyplay.online.set saves both). A guest has no friends, so both are off and say why.
fn privacy(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let choice = presence_of(c.app, c.who.id, &c.who.kind)?;
    let (playing, online) = (choice.playing, choice.online);
    let guest = c.who.kind == "guest";
    let sw = |name: &str, on: bool| {
        let mut s = switch(name, on && !guest);
        if guest {
            s["disabled"] = json!(true);
            s["why"] = json!("A guest has no friends to share with.");
        }
        s
    };
    Ok(vec![
        item("sharePlaying", "view", "Show friends what I’m playing")
            .sub("Friends see “Playing Star Tide”. Off shows you as Online only.")
            .icon("game")
            .control(sw("sharePlaying", playing))
            .done(),
        item("appearOnline", "view", "Appear online")
            .sub("Off shows you as offline to everyone, playing or not.")
            .icon("users")
            .control(sw("appearOnline", online))
            .done(),
    ])
}

/// kidsFriends: for an administrator, every profile that could be a Kids profile's friend, each a
/// switch whose action saves the whole list with that one changed (wittyplay.kids.friends). Nothing
/// for anyone else, or when the profile isn't a Kids profile.
async fn kids_friend_rows(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    if !c.who.admin {
        return Ok(vec![]);
    }
    let kid = c.ask.int("user");
    if kid <= 0 {
        return Ok(vec![]);
    }
    let all = people(c.app, c.host).await?;
    if !all.iter().any(|u| u.id == kid && u.kind.as_deref() == Some("kids")) {
        return Ok(vec![]);
    }
    let approved = kids_friends(c.app, kid)?;
    let mut out = vec![];
    for o in &all {
        if o.id == kid || o.kind.as_deref() == Some("guest") {
            continue;
        }
        let on = approved.contains(&o.id);
        let mut next: Vec<i64> = approved.iter().copied().filter(|a| *a != o.id).collect();
        if !on {
            next.push(o.id);
        }
        out.push(
            item(format!("profile-{}", o.id), "view", &o.name)
                .icon("user")
                .trailing(if on { "Approved" } else { "Not approved" })
                .action(cmd_with("wittyplay.kids.friends", kid.to_string(), json!({"friends": next})))
                .control(switch("", on))
                .done(),
        );
    }
    Ok(out)
}
