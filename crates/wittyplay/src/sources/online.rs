// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay Online's sources: its home row, classics by era, friends, rooms, save states,
//! memories, controllers, and the two pages of choices about friends.
//!
//! What a person may see comes from the host, asked as that person; what they played, their saves,
//! screenshots, friends and the games being played now are WittyPlay's own (`crate::play`, `crate::api::{online,saves,shots}`).

use super::Row;
use super::{Ctx, button, cmd, cmd_confirm, cmd_with, item, nav, nav_layer, plural, switch, thousands};
use crate::api::listing::{self, Sort};
use crate::api::online::{kids_friends, now_s, people, play_friends, play_presence, presence_of};
use crate::api::saves::{SaveSlot, list_saves_in};
use crate::api::shots::list_shots;
use crate::app::App;
use crate::gameitem::{is_game, item_console, item_number};
use crate::personal::game_list;
use crate::play::seats::{SeatView, TableView};
use crate::web::Fail;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use witty::host::{HostClient, Item, ListItemsParams};
use witty::module::SourceAnswer;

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
        "wittyplay.friends" => friends(c).await,
        "wittyplay.rooms" => rooms(c).await,
        "wittyplay.room" => Ok(room(c)),
        "wittyplay.invites" => invites(c).await,
        "wittyplay.saveStates" => save_states(c).await,
        "wittyplay.memories" => memories(c).await,
        "wittyplay.controllers" => Ok(controllers(c)),
        "wittyplay.privacy" => privacy(c),
        "wittyplay.kidsFriends" => kids_friend_rows(c).await,
        "wittyplay.background" => background(c),
        _ => Ok(vec![]),
    }
}

// ---------------------------------------------------------------- games as the host describes them

/// These games as far as the person may see them, by number.
pub async fn games_by_id(host: &HostClient, ids: &[i64]) -> Result<HashMap<i64, Item>, Fail> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(500) {
        let q = ListItemsParams {
            ids: Some(chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",")),
            limit: Some(chunk.len() as i64),
            detail: Some(true),
            ..crate::gameitem::games()
        };
        for it in host.list_items(&q).await?.items {
            if is_game(&it) {
                out.insert(item_number(&it), it);
            }
        }
    }
    Ok(out)
}

/// Says whether the person may open a game, from the host.
pub async fn may_open(host: &HostClient, id: i64) -> bool {
    id > 0 && host.get_item(&id.to_string(), &Default::default()).await.is_ok_and(|it| is_game(&it))
}

/// A console's short name (SNES, Mega Drive) for the home row's console bar; its id when it has none.
pub fn console_short(c: &Ctx<'_>, id: &str) -> String {
    match wittyplay_core::consoles::by_id(id).map(|k| crate::consoles::shown_console(c.app, k)) {
        Some(k) if !k.short.is_empty() => k.short,
        Some(k) => k.name,
        None => id.to_string(),
    }
}

/// One game as a page shows it, from the shape the games index keeps ([`crate::gameindex_shape::shape`]). Opening it
/// opens its page.
pub fn game_item(c: &Ctx<'_>, g: &Value) -> super::Item {
    let text = |k: &str| g[k].as_str().unwrap_or("").to_string();
    let id = g["id"].as_i64().unwrap_or(0);
    let mut it = item(id.to_string(), "game", text("title"))
        .route(format!("/item/{id}"))
        .text("overview", text("overview"))
        .text("tagline", text("tagline"))
        .text("contentRating", text("contentRating"))
        .text("studio", text("studio"));
    if g["genres"].as_array().is_some_and(|l| !l.is_empty()) {
        it = it.set("genres", g["genres"].clone());
    }
    if let Some(s) = g["rating"].as_f64().filter(|s| *s > 0.0) {
        it = it.set("rating", json!(s));
    }
    if let Some(y) = g["year"].as_i64().filter(|y| *y > 0) {
        it = it.set("year", json!(y)).sub(y.to_string());
    }
    if !text("poster").is_empty() {
        it = it.image("poster", text("poster"));
    }
    let console = text("console");
    if !console.is_empty() {
        it = it.set("console", json!(console_short(c, &console)));
    }
    if let Some(form) = super::shape::form(&console) {
        it = it.set("form", json!(form));
    }
    if let Some(colour) = super::shape::colour(&console) {
        it = it.set("formColour", json!(colour));
    }
    if g["titles"].as_object().is_some_and(|m| !m.is_empty()) {
        it = it.set("titles", g["titles"].clone());
    }
    it
}

/// How many may play a console's games at once.
pub fn players_words(ports: i64) -> String {
    if ports <= 1 { "1 player".into() } else { format!("1 to {ports} players") }
}

/// How often a game was played, and when last: "Played 3 times, last today 19:42".
pub fn played_words(plays: i64, last: i64) -> String {
    let times = match plays {
        ..=0 => return String::new(),
        1 => "Played once".to_string(),
        n => format!("Played {n} times"),
    };
    if last <= 0 {
        return times;
    }
    format!("{times}, {}{}", if plays == 1 { "" } else { "last " }, super::library::at_the_end(&saved_words(last)))
}

/// Starts a game's line with its era and how many may play, and gives it its era's badge.
pub fn era_line(it: super::Item, console: &str) -> (super::Item, Vec<String>) {
    let (era, ports) = crate::consoles::era_and_ports(console);
    let mut line = vec![];
    let mut it = it;
    if let Some((badge, title)) = era_label(era) {
        it = it.badges([badge]);
        line.push(title.to_string());
    }
    if ports > 0 {
        line.push(players_words(ports));
    }
    (it, line)
}

/// Where playing a game starts: from where the person left off, or from the beginning.
pub fn play_route(id: i64, resume: bool) -> String {
    if resume { format!("/game/{id}?resume=1") } else { format!("/game/{id}") }
}

/// Where a save is played from: the automatic one is where the person left off.
pub fn slot_route(id: i64, slot: i32) -> String {
    if slot == 0 { play_route(id, true) } else { format!("/game/{id}?slot={slot}") }
}

/// What the setting "When a game is opened" asks for, where there is an automatic save.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// Both are offered.
    Ask,
    Resume,
    /// From the beginning.
    Fresh,
}

/// The setting as it is for this person, console and game.
pub fn opening(app: &App, user: i64, console: &str, id: i64) -> Opening {
    let layers = crate::api::options::game_layers(app, user, console, id);
    let set = wittyplay_core::settings::resolve(&crate::api::options::named(&layers));
    match set.values.get("states.resume").and_then(Value::as_str) {
        Some("always") => Opening::Resume,
        Some("never") => Opening::Fresh,
        _ => Opening::Ask,
    }
}

/// [`opening`] for a game in a list: it only matters where there is something to resume.
pub fn opening_of(c: &Ctx<'_>, console: &str, id: i64, saved: bool) -> Option<Opening> {
    saved.then(|| opening(c.app, c.who.id, console, id))
}

/// Where opening a game's card goes: into the game, or to its page where both are offered. `saved` is `None` for a game
/// with no automatic save.
pub fn card_route(id: i64, saved: Option<Opening>) -> String {
    match saved {
        Some(Opening::Ask) => format!("/item/{id}"),
        other => play_route(id, other == Some(Opening::Resume)),
    }
}

/// A game's buttons in a row's detail panel: A plays it (Resume from where the person left off, when there is such a
/// save and the setting has it), X starts it over where both are offered, Y opens its page.
pub fn game_actions(id: i64, saved: Option<Opening>) -> Vec<Value> {
    let resume = matches!(saved, Some(Opening::Ask | Opening::Resume));
    let mut play = button("play", if resume { "Resume" } else { "Play" }, "a", nav(play_route(id, resume)));
    play["icon"] = json!("play");
    let mut out = vec![play];
    if saved == Some(Opening::Ask) {
        out.push(button("restart", "Start over", "x", nav(play_route(id, false))));
    }
    out.push(button("details", "Details", "y", nav(format!("/item/{id}"))));
    out
}

// ---------------------------------------------------------------- saves

/// The automatic save a game goes on from, if it has one.
pub fn auto_save(saves: &[SaveSlot]) -> Option<&SaveSlot> {
    saves.iter().find(|s| s.slot == 0)
}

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

pub fn save_title(s: &SaveSlot) -> String {
    if s.name.is_empty() { slot_title(s.slot) } else { s.name.clone() }
}

/// When something was saved: "Today 19:42", "Yesterday 08:10", "3 November".
pub fn saved_words(unix: i64) -> String {
    saved_words_at(unix, jiff::Timestamp::now().as_second())
}

/// [`saved_words`], with the time now given.
pub fn saved_words_at(unix: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let at = jiff::Timestamp::from_second(unix).unwrap_or_default().to_zoned_datetime(zone.clone());
    let nowz = jiff::Timestamp::from_second(now).unwrap_or_default().to_zoned_datetime(zone);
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
    format!("{}/games/{item}/saves/{slot}/thumb", crate::play::game::ROUTE_BASE)
}

/// Where a kept screenshot is served.
pub fn shot_picture(item: i64, name: &str) -> String {
    format!("{}/games/{item}/shots/{name}", crate::play::game::ROUTE_BASE)
}

// ---------------------------------------------------------------- the sources

/// recent: the games this profile played, newest first, with their era, how many may play, how often
/// and when it played them, and its latest save.
async fn recent(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let limit = if c.ask.limit == 0 { 200 } else { c.ask.limit };
    // Each part kept under the cap before adding, so a caller's huge offset or limit can't wrap.
    let want = 2 * (c.ask.offset.min(400) + limit.min(400));
    let entries = game_list(c.app, c.who.id, false, false, want.min(400) as i64)?;
    let ids: Vec<i64> = entries.iter().map(|e| e.item_id).collect();
    let seen = games_by_id(c.host, &ids).await?;
    let mut out = vec![];
    for e in &entries {
        let Some(g) = seen.get(&e.item_id) else { continue };
        let saves = saves_of(c, e.item_id);
        let saved = opening_of(c, &item_console(g), e.item_id, auto_save(&saves).is_some());
        let (it, mut line) = era_line(game_item(c, &crate::gameindex_shape::shape(g)), &item_console(g));
        // One press goes straight into the game, unless the person is to choose first.
        let it = it.route(card_route(e.item_id, saved));
        line.insert(0, console_short(c, &item_console(g)));
        let words = played_words(e.plays, e.last_played);
        if !words.is_empty() {
            line.push(words);
        }
        let slot = latest_own_save(&saves);
        if slot > 0 {
            line.push(format!("Save state {slot} ready"));
        }
        out.push(it.sub(line.join(" · ")).actions(game_actions(e.item_id, saved)).done());
    }
    // Nothing played yet: the home row is never empty while there are games. It shows the classics,
    // by title, in the same large tiles, so the first game is one press away.
    if out.is_empty() && c.ask.offset == 0 {
        return classics_row(c).await;
    }
    Ok(out)
}

/// The first games this profile may see, by era then title, each with its era's badge, who may play and its buttons:
/// what the home row shows before anything was played.
async fn classics_row(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let limit = if c.ask.limit == 0 { 60 } else { c.ask.limit.min(60) };
    let ask = listing::Ask { sort: Sort::Era, limit, ..listing::Ask::of(&[])? };
    let (games, _) = super::library::games(c, "", &ask).await?;
    Ok(games
        .iter()
        .map(|g| {
            let id = g["id"].as_i64().unwrap_or(0);
            let (it, line) = era_line(game_item(c, g).route(play_route(id, false)), g["console"].as_str().unwrap_or(""));
            let row = it.sub(line.join(" · ")).actions(game_actions(id, None)).done();
            super::library::with_console(c, row, g["console"].as_str().unwrap_or(""))
        })
        .collect())
}

/// The consoles of an era.
fn era_consoles(era: &str) -> Vec<String> {
    let all = wittyplay_core::consoles::all();
    all.iter().filter(|k| crate::consoles::era_and_ports(&k.id).0 == era).map(|k| k.id.clone()).collect()
}

/// collections: the games this profile may see, by era, with how many each has. With an era, a page of that era's
/// games, by title.
pub async fn collections(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let era = c.ask.str("era");
    if !era.is_empty() {
        let (consoles, Some((badge, _))) = (era_consoles(&era), era_label(&era)) else { return Ok(SourceAnswer::default()) };
        let ask = listing::Ask { consoles, ..super::library::page_ask(c)? };
        let tile = |g: &Value| super::library::with_console(c, game_item(c, g).badges([badge]).done(), g["console"].as_str().unwrap_or(""));
        return super::library::answer(c, "", &ask, tile).await;
    }
    let libs = listing::libraries_of(c.app, c.host, c.module, None).await?;
    let counts = listing::console_counts(c.app, c.host, c.who.limited, &libs).await?;
    let mut out = vec![];
    for era in ERA_ORDER {
        let of: Vec<i64> = counts.iter().filter(|(k, _)| crate::consoles::era_and_ports(k).0 == *era).map(|(_, n)| *n).collect();
        if of.is_empty() {
            continue;
        }
        // a console that has some games, the number not known, leaves the era's number unsaid
        let n = if of.contains(&0) { 0 } else { of.iter().sum() };
        let (badge, title) = era_label(era).unwrap_or(("", ""));
        let mut it =
            item(format!("era-{era}"), "collection", title).count(n).badges([badge]).icon("game").route(format!("/games?era={era}"));
        if n > 0 {
            it = it.sub(format!("{} {}", thousands(n), plural(n, "game", "games")));
        }
        out.push(it.done());
    }
    Ok(super::page(out, c.ask.offset, c.ask.limit))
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
            actions.push(button("join", "Join", "a", cmd("wittyplay:room.join", &t.session)));
        }
        if let Some(m) = mine
            && f.id != m.host
            && !m.holders.iter().any(|h| h.user_id == f.id)
        {
            if let Some(inv) = sent.get(&f.id) {
                it = it.badge("Invited");
                actions.push(button("uninvite", "Cancel the invite", "y", cmd("wittyplay:invite.cancel", &inv.id)));
            } else {
                actions.push(button(
                    "invite",
                    format!("Invite to {}", m.game.title),
                    "x",
                    cmd("wittyplay:friend.invite", f.id.to_string()),
                ));
            }
        }
        out.push(it.actions(actions).done());
    }
    Ok(out)
}

/// invites: the invites this profile was sent and may still answer, newest first, each with Accept
/// (a seat in the game, then its page to play it on) and Decline. With a game, those to it.
async fn invites(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let live: Vec<String> = c.app.play.seats.tables_now().into_iter().map(|t| t.session).collect();
    let mut out = vec![];
    let only = c.ask.int("item");
    for inv in c.app.play.invites.to(c.who.id) {
        if only > 0 && inv.item != only {
            continue;
        }
        if !live.contains(&inv.session) || !may_open(c.host, inv.item).await {
            continue;
        }
        let accept = cmd("wittyplay:invite.accept", &inv.id);
        out.push(
            item(format!("invite-{}", inv.id), "view", format!("{} invites you to play", inv.from_name))
                .sub(&inv.title)
                .icon("users")
                .badges(["Invite"])
                .action(accept.clone())
                .actions(vec![
                    button("accept", "Accept", "a", accept),
                    button("decline", "Decline", "b", cmd("wittyplay:invite.decline", &inv.id)),
                ])
                .done(),
        );
    }
    Ok(out)
}

/// rooms: the open rooms this profile may join: friends' games with a seat free, of games it may
/// play. None for a Kids profile or a guest. With a game, the rooms of that game.
async fn rooms(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    if c.who.kind == "kids" || c.who.kind == "guest" || c.app.play.seats.tables_now().is_empty() {
        return Ok(vec![]);
    }
    let friends: Vec<i64> = play_friends(c.app, c.host, c.who.id, &c.who.kind).await?.iter().map(|f| f.id).collect();
    let only = c.ask.int("item");
    let mut out = vec![];
    for t in joinable_rooms(c, &friends).await {
        if only > 0 && t.game.item != only {
            continue;
        }
        let (taken, total) = (seats_taken(&t), t.game.players.max(1));
        let join = cmd("wittyplay:room.join", &t.session);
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
pub fn saves_of(c: &Ctx<'_>, item: i64) -> Vec<SaveSlot> {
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
                json!({"type": "command", "op": "wittyplay:room.leave", "item": t.session, "params": {"user": c.who.id.to_string()}, "confirm": "Leave this game?"}),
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
            it = it.set("title", json!(h.name)).actions(holder_actions(c, &t, h));
        } else {
            it = it.set("title", json!("Waiting…")).sub("Free").set("badges", json!(["Free"]));
        }
        out.push(it.done());
    }
    for h in t.holders.iter().filter(|h| h.seat < 0) {
        out.push(
            item(format!("{}-w{}", t.session, h.user_id), "person", &h.name)
                .sub("Watching")
                .icon("user")
                .actions(holder_actions(c, &t, h))
                .done(),
        );
    }
    out
}

/// What the host can do with someone who joined: move them to the next player, or the first when they only watch
/// (someone already there changes places with them), let them only watch, or take them out. Nobody else has these.
fn holder_actions(c: &Ctx<'_>, t: &TableView, h: &crate::play::seats::SeatHolder) -> Vec<Value> {
    if t.host != c.who.id {
        return vec![];
    }
    let user = h.user_id.to_string();
    let seat = |n: i64| cmd_with("wittyplay:controller.assign", t.session.clone(), json!({"user": user, "seat": n}));
    let last = t.game.players.min(crate::play::seats::SEATS_MAX) - 1;
    let mut out = vec![];
    let next = if h.seat < 1 || h.seat >= last { 1 } else { h.seat + 1 };
    if last >= 1 && next != h.seat {
        out.push(button("move", format!("Make Player {}", next + 1), "a", seat(next)));
    }
    if h.seat > 0 {
        out.push(button("watch", "Only watch", "x", seat(-1)));
    }
    out.push(button(
        "remove",
        "Take out",
        "b",
        json!({"type": "command", "op": "wittyplay:room.leave", "item": t.session, "params": {"user": user}, "confirm": format!("Take {} out of this game?", h.name)}),
    ));
    out
}

/// The host's buttons on its room: back into the game, a code to invite someone with, and opening
/// the room to friends or closing it. A Kids or guest profile's room can't be opened.
fn room_actions(c: &Ctx<'_>, t: &TableView) -> Vec<Value> {
    let mut out = vec![
        button("play", "Play", "a", json!({"type": "play", "item": t.game.item.to_string()})),
        button("invite", "Invite", "x", cmd("wittyplay:room.invite", &t.session)),
    ];
    if c.who.kind == "kids" || c.who.kind == "guest" {
    } else if t.open {
        out.push(button("close", "Close the room", "y", cmd("wittyplay:room.close", &t.session)));
    } else {
        out.push(button("open", "Open to friends", "y", cmd("wittyplay:room.create", &t.session)));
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
                .route(slot_route(id, sv.slot))
                .badges(["Save"]);
            if sv.has_thumb {
                it = it.image("backdrop", save_thumb(id, sv.slot));
            }
            it.done()
        })
        .collect())
}

/// memories: this profile's own saves and kept screenshots, in every game it may still see, newest
/// first; with `item`, those of one game. With `for` as `background`, the screenshots alone, each making itself the picture behind the controller screen.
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
    // One game's alone, on the way from its page.
    let of = c.ask.str("item");
    if !of.is_empty() {
        ids.retain(|id| id.to_string() == of);
    }
    let behind = c.ask.str("for") == "background";
    if behind && c.who.kind == "guest" {
        return Ok(vec![]); // a guest only looks
    }
    let seen = games_by_id(c.host, &ids).await?;
    let mut all: Vec<(i64, Row)> = vec![];
    for id in &ids {
        let Some(g) = seen.get(id) else { continue };
        for sv in saves_of(c, *id) {
            if behind || !(1..=wittyplay_ipc::MAX_STATE_SLOT).contains(&sv.slot) {
                continue;
            }
            let mut it = item(format!("save-{id}-{}", sv.slot), "view", &g.title)
                .sub(format!("{} · {}", save_title(&sv), saved_words(sv.updated_at)))
                .badges(["Save"])
                .icon("history")
                .route(slot_route(*id, sv.slot));
            if sv.has_thumb {
                it = it.image("backdrop", save_thumb(*id, sv.slot));
            }
            all.push((sv.updated_at, it.done()));
        }
        let shots = c.app.save_dir(c.who.id, *id).map(|d| list_shots(&d.join("shots"))).unwrap_or_default();
        for sh in shots {
            let stem = sh.name.strip_suffix(".png").unwrap_or(&sh.name);
            let action = if behind {
                cmd_with("wittyplay:background.use", id.to_string(), json!({"name": sh.name}))
            } else {
                nav_layer(format!("/page/wittyplay-memory?item={id}&name={}", query_escape(&sh.name)))
            };
            let it = item(format!("shot-{id}-{stem}"), "photo", &g.title)
                .sub(format!("Screenshot · {}", saved_words(sh.taken)))
                .badges(["Shot"])
                .action(action)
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
/// (wittyplay:online.set saves both). A guest has no friends, so both are off and say why.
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

/// background: the picture behind this profile's controller screen now, and how it sits; a guest only looks.
fn background(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let b = crate::api::background::get_background(c.app, c.who.id)?;
    if b.version == 0 {
        return Ok(vec![
            item("now", "view", "The usual look")
                .icon("photo")
                .sub("Nothing of yours is behind the controller screen. Choose a picture below.")
                .badges(["In use"])
                .done(),
        ]);
    }
    let mut fit = switch("", false);
    fit["type"] = json!("select");
    fit["value"] = json!(b.fit);
    fit["options"] = json!([{"value": "cover", "label": "Fill the screen"}, {"value": "contain", "label": "Show the whole picture"}]);
    let dim = json!({"type": "slider", "value": b.dim, "min": 0, "max": 90, "step": 10, "unit": "%"});
    Ok(vec![
        item("now", "photo", "Your picture")
            .sub("Behind the controller screen on every device you play on.")
            .image("square", format!("/api/v2/modules/wittyplay/game-background/image?v={}", b.version))
            .badges(["In use"])
            .done(),
        item("fit", "view", "How it fits").icon("expand").control(fit).action(cmd("wittyplay:background.fit", "background")).done(),
        item("dim", "view", "How dark it is")
            .icon("photo")
            .sub("Darker makes the buttons easier to see.")
            .control(dim)
            .action(cmd("wittyplay:background.dim", "background"))
            .done(),
        item("remove", "view", "Go back to the usual look")
            .icon("close")
            .sub("Removes your picture from this server.")
            .action(cmd_confirm("wittyplay:background.remove", "background", "Remove your picture?"))
            .done(),
    ])
}

/// kidsFriends: for an administrator, every profile that could be a Kids profile's friend, each a
/// switch whose action saves the whole list with that one changed (wittyplay:kids.friends). Nothing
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
                .action(cmd_with("wittyplay:kids.friends", kid.to_string(), json!({"friends": next})))
                .control(switch("", on))
                .done(),
        );
    }
    Ok(out)
}
