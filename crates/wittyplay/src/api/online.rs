// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay Online's people (Go's api/online.go; docs/GAMING-API.md, Playing together): friends, what each
//! lets the others know, and the friends an administrator lets a Kids profile have. The choices are in
//! `wittyplay_presence` and `wittyplay_kids_friends`; the accounts come from the server (`listUsers`).
//!
//! Friends are the other profiles of this server. A profile chooses whether they see what it plays, and whether
//! it appears online at all. A Kids profile sees, and is seen by, only the profiles an administrator chose for
//! it. A guest has no friends. What kind each other profile is, and when it was last here, is what
//! [`crate::play::profiles`] knows.

use super::AppState;
use crate::app::App;
use crate::gameitem::visible_game;
use crate::play::game::caller;
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use witty::Cx;
use witty::host::{AuditEntry, HostClient};
use witty::web::{IntoResponse, Path, Response, Router, get};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/online/me", get(get_me).put(put_me))
        .route("/games/online/friends", get(list_friends))
        .route("/games/online/kids/{user}", get(get_kids).put(put_kids))
}

/// How recently a profile was seen counts as online, in seconds.
pub const PRESENCE_ONLINE_S: i64 = 5 * 60;
/// How recently a profile was seen counts as away, in seconds.
pub const PRESENCE_AWAY_S: i64 = 60 * 60;

/// What a profile lets its friends know: what it plays (`playing`), and whether it's here at all (`online`).
/// Someone who isn't online is offline to everyone, playing or not; someone who doesn't share what they play is
/// shown online, with no game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Presence {
    /// Shares what it plays.
    #[serde(rename = "sharePlaying")]
    pub playing: bool,
    /// Appears online.
    #[serde(rename = "appearOnline")]
    pub online: bool,
}

/// A profile's choices. With none of its own the answer is yes to both, except for a guest.
pub fn presence_of(app: &App, user: i64, kind: &str) -> Result<Presence, Fail> {
    let db = app.db()?;
    let got: Option<(i64, i64)> = db
        .lock()
        .query_row("SELECT share, online FROM wittyplay_presence WHERE user_id = ?", [user], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    Ok(match got {
        Some((share, online)) => Presence { playing: share != 0, online: online != 0 },
        None => {
            let yes = kind != "guest";
            Presence { playing: yes, online: yes }
        }
    })
}

/// Keeps a profile's choices.
pub fn set_presence(app: &App, user: i64, p: Presence) -> Result<(), Fail> {
    let db = app.db()?;
    db.lock()
        .execute(
            "INSERT INTO wittyplay_presence(user_id, share, online) VALUES(?, ?, ?)
             ON CONFLICT(user_id) DO UPDATE SET share = excluded.share, online = excluded.online",
            params![user, i64::from(p.playing), i64::from(p.online)],
        )
        .map(|_| ())
        .map_err(|e| Fail::failed("WittyPlay can't keep that", e))
}

/// The profiles an administrator lets a Kids profile see and be seen by.
pub fn kids_friends(app: &App, kid: i64) -> Result<Vec<i64>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st = c
        .prepare("SELECT friend_id FROM wittyplay_kids_friends WHERE kid_id = ? ORDER BY friend_id")
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    st.query_map([kid], |r| r.get::<_, i64>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| Fail::failed("WittyPlay can't read that", e))
}

/// Replaces a Kids profile's friends. A profile is never its own friend.
pub fn set_kids_friends(app: &App, kid: i64, friends: &[i64]) -> Result<(), Fail> {
    let db = app.db()?;
    let mut c = db.lock();
    let fail = |e| Fail::failed("WittyPlay can't keep that", e);
    let tx = c.transaction().map_err(fail)?;
    tx.execute("DELETE FROM wittyplay_kids_friends WHERE kid_id = ?", [kid]).map_err(fail)?;
    let mut seen: Vec<i64> = Vec::new();
    for &f in friends {
        if f == kid || seen.contains(&f) {
            continue;
        }
        seen.push(f);
        tx.execute("INSERT INTO wittyplay_kids_friends(kid_id, friend_id) VALUES(?, ?)", params![kid, f]).map_err(fail)?;
    }
    tx.commit().map_err(fail)
}

/// A profile of the server, as the friends lists know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// This module's number for them ([`App::person`]).
    pub id: i64,
    /// The name it goes by.
    pub name: String,
    /// `adult`, `kids` or `guest`; `None` when this module hasn't seen it yet.
    pub kind: Option<String>,
    /// When it was last seen here, in seconds; 0 for never.
    pub last_seen: i64,
}

impl Person {
    /// The kind a rule goes by: one not seen yet is treated as a Kids profile, which only ever narrows what it
    /// may see and be seen by.
    fn rule_kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("kids")
    }
}

/// Every profile of the server, with what is known of each.
pub async fn people(app: &App, host: &HostClient) -> Result<Vec<Person>, Fail> {
    let users = host
        .list_users()
        .await
        .map_err(|e| Fail::host(&e, 502, "PLAY502", format!("the server's profiles can't be read right now ({})", e.status)))?;
    users
        .users
        .into_iter()
        .map(|u| {
            let id = app.person(&u.id)?;
            let seen = app.play.profiles.get(id);
            Ok(Person { id, name: u.name, kind: seen.as_ref().map(|s| s.kind.clone()), last_seen: seen.map_or(0, |s| s.at) })
        })
        .collect()
}

/// The profiles this one may see as friends, by name. A guest has none; a Kids profile has the ones an
/// administrator chose; anyone else every profile but guests and the Kids profiles that weren't given them
/// (Go's `playFriends`).
pub fn friends_of(app: &App, viewer: i64, profile: &str, all: &[Person]) -> Result<Vec<Person>, Fail> {
    if viewer <= 0 || profile == "guest" {
        return Ok(Vec::new());
    }
    let mine = if profile == "kids" { kids_friends(app, viewer)? } else { Vec::new() };
    let mut out = Vec::new();
    for u in all {
        if u.id == viewer || u.rule_kind() == "guest" {
            continue;
        }
        if profile == "kids" && !mine.contains(&u.id) {
            continue;
        }
        if u.rule_kind() == "kids" {
            match kids_friends(app, u.id) {
                Ok(theirs) if theirs.contains(&viewer) => {}
                _ => continue,
            }
        }
        out.push(u.clone());
    }
    out.sort_by_key(|u| u.name.to_lowercase());
    Ok(out)
}

/// The profiles this one (an account and its kind of profile) may see as friends, asked of the server now.
pub async fn play_friends(app: &App, host: &HostClient, viewer: i64, profile: &str) -> Result<Vec<Person>, Fail> {
    if viewer <= 0 || profile == "guest" {
        return Ok(Vec::new());
    }
    let all = people(app, host).await?;
    friends_of(app, viewer, profile, &all)
}

/// Says whether a profile may join an open room: not a Kids profile or a guest, and only one whose host it may
/// see as a friend.
pub async fn may_join_room(app: &App, host: &HostClient, viewer: &Who, host_user: i64) -> bool {
    if viewer.profile == "kids" || viewer.profile == "guest" {
        return false;
    }
    play_friends(app, host, viewer.id, &viewer.profile).await.is_ok_and(|f| f.iter().any(|u| u.id == host_user))
}

/// What a friend is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PresenceState {
    /// `playing`, `online`, `away` or `offline`.
    pub state: String,
    /// With `playing`: the game's title.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub game: String,
    /// The game's item.
    #[serde(skip_serializing_if = "is_zero")]
    pub item: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn state(s: &str) -> PresenceState {
    PresenceState { state: s.to_string(), game: String::new(), item: 0 }
}

/// What a profile is playing on this server right now, as the game's item and title: the host of every game
/// being played, and everyone who joined one.
pub fn playing_now(app: &App, user: i64) -> Option<(i64, String)> {
    app.play
        .seats
        .tables_now()
        .into_iter()
        .find(|t| t.host == user || t.holders.iter().any(|h| h.user_id == user))
        .map(|t| (t.game.item, t.game.title))
}

/// What each of these profiles is doing, as far as each lets others know (Go's `playPresence`). `now_s` is now,
/// in seconds.
pub fn play_presence(app: &App, users: &[Person], now_s: i64) -> Result<HashMap<i64, PresenceState>, Fail> {
    let mut out = HashMap::new();
    for u in users {
        let choice = presence_of(app, u.id, u.kind.as_deref().unwrap_or(""))?;
        if !choice.online {
            out.insert(u.id, state("offline"));
            continue;
        }
        if let Some((item, title)) = playing_now(app, u.id)
            && !title.is_empty()
        {
            if choice.playing {
                out.insert(u.id, PresenceState { state: "playing".into(), game: title, item });
            } else {
                out.insert(u.id, state("online")); // here, and not saying what it plays
            }
            continue;
        }
        let ago = now_s - u.last_seen;
        out.insert(
            u.id,
            if u.last_seen > 0 && ago <= PRESENCE_ONLINE_S {
                state("online")
            } else if u.last_seen > 0 && ago <= PRESENCE_AWAY_S {
                state("away")
            } else {
                state("offline")
            },
        );
    }
    Ok(out)
}

/// Now, in seconds since 1970.
pub fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// GET /games/online/me: what this profile lets its friends know: what it plays (`sharePlaying`; off, it's shown
/// online with no game) and whether it appears online at all (`appearOnline`; off, it's offline to everyone).
pub fn do_online_me(app: &App, who: &Who) -> Done {
    let p = presence_of(app, who.id, &who.profile)?;
    Ok((200, json!({"sharePlaying": p.playing, "appearOnline": p.online, "canShare": who.profile != "guest"})))
}

#[derive(Debug, Deserialize)]
struct MeChange {
    #[serde(rename = "sharePlaying")]
    share_playing: Option<bool>,
    #[serde(rename = "appearOnline")]
    appear_online: Option<bool>,
}

/// PUT /games/online/me: either choice, or both.
pub fn do_online_me_put(app: &App, who: &Who, raw: &[u8]) -> Done {
    let b: MeChange = match body(raw, 4 << 10) {
        Ok(b) => b,
        Err(_) => return Err(Fail::bad("Say sharePlaying or appearOnline: true or false.")),
    };
    if b.share_playing.is_none() && b.appear_online.is_none() {
        return Err(Fail::bad("Say sharePlaying or appearOnline: true or false."));
    }
    if who.profile == "guest" {
        return Err(Fail::new(403, "PLAY403", "A guest has no friends to share with."));
    }
    let mut p = presence_of(app, who.id, &who.profile)?;
    if let Some(v) = b.share_playing {
        p.playing = v;
    }
    if let Some(v) = b.appear_online {
        p.online = v;
    }
    set_presence(app, who.id, p)?;
    do_online_me(app, who)
}

/// A friend as the friends list shows it.
#[derive(Debug, Serialize)]
pub struct FriendView {
    /// The account.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// `playing`, `online`, `away` or `offline`.
    pub state: String,
    /// Only a game the asking profile may see itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub game: String,
    /// The game's item.
    #[serde(skip_serializing_if = "is_zero")]
    pub item: i64,
}

/// The friends with what each is doing, playing first (Go's `handlePlayFriends`).
pub async fn friend_views(app: &App, host: &HostClient, who: &Who) -> Result<Vec<FriendView>, Fail> {
    let mut friends = play_friends(app, host, who.id, &who.profile).await?;
    let pres = play_presence(app, &friends, now_s())?;
    let rank = |id: i64| match pres.get(&id).map_or("", |p| p.state.as_str()) {
        "playing" => 0,
        "online" => 1,
        "away" => 2,
        _ => 3,
    };
    friends.sort_by_key(|f| rank(f.id));
    let mut out = Vec::with_capacity(friends.len());
    for f in friends {
        let p = pres.get(&f.id).cloned().unwrap_or_else(|| state("offline"));
        let mut v = FriendView {
            id: f.id,
            name: f.name.clone(),
            kind: f.kind.clone().unwrap_or_default(),
            state: p.state.clone(),
            game: String::new(),
            item: 0,
        };
        // A game this profile couldn't open itself is "playing", with no title.
        if p.state == "playing" && visible_game(host, p.item).await.is_ok() {
            v.game = p.game;
            v.item = p.item;
        }
        out.push(v);
    }
    Ok(out)
}

/// A Kids profile an administrator names, with everyone (for the checks that need them).
async fn kids_profile(app: &App, host: &HostClient, who: &Who, user: &str) -> Result<(Person, Vec<Person>), Fail> {
    if !who.admin {
        return Err(Fail::new(403, "PLAY403", "only an administrator can do that"));
    }
    let id = path_int(user, "user").map_err(|_| Fail::not_found("not found"))?;
    let all = people(app, host).await?;
    let Some(u) = all.iter().find(|u| u.id == id).cloned() else { return Err(Fail::not_found("not found")) };
    if matches!(u.kind.as_deref(), Some(k) if k != "kids") {
        return Err(Fail::bad("Only a Kids profile has friends chosen for it."));
    }
    Ok((u, all))
}

/// A profile that could be a Kids profile's friend, and whether it is.
#[derive(Debug, Serialize)]
pub struct KidsCandidate {
    /// The account.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// It is one of the friends.
    pub approved: bool,
}

fn kids_view(app: &App, u: &Person, all: &[Person]) -> Done {
    let ids = kids_friends(app, u.id)?;
    let candidates: Vec<KidsCandidate> = all
        .iter()
        .filter(|o| o.id != u.id && o.kind.as_deref() != Some("guest"))
        .map(|o| KidsCandidate { id: o.id, name: o.name.clone(), kind: o.kind.clone().unwrap_or_default(), approved: ids.contains(&o.id) })
        .collect();
    Ok((200, json!({"user": u.id, "name": u.name, "friends": ids, "candidates": candidates})))
}

/// GET /games/online/kids/{user}: the friends a Kids profile may see and be seen by, and every profile that
/// could be one (any but itself and guests), for the page that chooses them.
pub async fn do_kids_friends(app: &App, host: &HostClient, who: &Who, user: &str) -> Done {
    let (u, all) = kids_profile(app, host, who, user).await?;
    kids_view(app, &u, &all)
}

/// PUT /games/online/kids/{user}: replaces them. Administrators only.
pub async fn do_kids_friends_put(app: &App, host: &HostClient, who: &Who, user: &str, raw: &[u8]) -> Done {
    let (u, all) = kids_profile(app, host, who, user).await?;
    #[derive(Deserialize)]
    struct B {
        #[serde(default)]
        friends: Vec<i64>,
    }
    let b: B = body(raw, 64 << 10).map_err(|e| if e.status == 413 { e } else { Fail::bad("this can't be read") })?;
    if b.friends.len() > 200 {
        return Err(Fail::bad("That’s more friends than this server has profiles."));
    }
    for id in &b.friends {
        if !all.iter().any(|x| x.id == *id && x.kind.as_deref() != Some("guest")) {
            return Err(Fail::bad(format!("Profile {id} isn’t one that can be a friend.")));
        }
    }
    set_kids_friends(app, u.id, &b.friends)?;
    // The server keeps the audit log.
    let entry = AuditEntry {
        action: "games.kids_friends.set".into(),
        target: Some(u.name.clone()),
        detail: Some(format!("{} friends", b.friends.len())),
        person: Some(app.person_id(who.id)),
    };
    if let Err(e) = host.add_audit(&entry).await {
        tracing::warn!(cat = "profiles", err = %e, "the audit log couldn't be written");
    }
    kids_view(app, &u, &all)
}

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn get_me(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    done(do_online_me(&app, &who))
}

async fn put_me(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_online_me_put(&app, &who, &raw))
}

async fn list_friends(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    match friend_views(&app, cx.host_as_module(), &who).await {
        Ok(v) => crate::web::reply(200, &v),
        Err(f) => f.into_response(),
    }
}

async fn get_kids(witty::web::State(app): AppState, cx: Cx, Path(user): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_kids_friends(&app, cx.host(), &who, &user).await)
}

async fn put_kids(witty::web::State(app): AppState, cx: Cx, Path(user): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_kids_friends_put(&app, cx.host(), &who, &user, &raw).await)
}

/// What an account that goes takes with it of this group: its choices and its place in Kids profiles' friends.
pub fn forget(app: &App, user: i64) {
    app.play.profiles.forget(user);
    if let Ok(db) = app.db() {
        let c = db.lock();
        let _ = c.execute("DELETE FROM wittyplay_presence WHERE user_id = ?", [user]);
        let _ = c.execute("DELETE FROM wittyplay_kids_friends WHERE kid_id = ? OR friend_id = ?", params![user, user]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::seats::SeatGame;
    use crate::play::testkit::crowd;

    const NOW: i64 = 1_800_000_000;

    async fn names(app: &App, host: &HostClient, who: &Who) -> Vec<String> {
        play_friends(app, host, who.id, &who.profile).await.unwrap().into_iter().map(|p| p.name).collect()
    }

    /// Friends are the server's other profiles: a Kids profile sees, and is seen by, only those an administrator
    /// chose; a guest has none and is nobody's (Go's TestPlayFriendsFollowTheRules).
    #[tokio::test]
    async fn friends_follow_the_rules() {
        let (_d, _s, app, host, _l, [owner, alex, sam, kit, kira, gus]) = crowd().await;
        set_kids_friends(&app, kit.id, &[alex.id, kit.id]).unwrap();
        for (name, who, want) in [
            ("owner", &owner, vec!["alex", "sam"]),
            ("alex", &alex, vec!["kit", "owner", "sam"]),
            ("kit", &kit, vec!["alex"]), // never itself, though it was listed
            ("kira", &kira, vec![]),
            ("gus", &gus, vec![]),
        ] {
            assert_eq!(names(&app, &host, who).await, want, "{name} sees");
        }
        assert!(
            may_join_room(&app, &host, &alex, sam.id).await
                && !may_join_room(&app, &host, &kit, alex.id).await
                && !may_join_room(&app, &host, &gus, alex.id).await,
            "who may join a room"
        );
    }

    fn person(id: i64, name: &str, last_seen: i64) -> Person {
        Person { id, name: name.into(), kind: Some("adult".into()), last_seen }
    }

    /// What a friend is doing shows only as far as it shares: someone who doesn't appear online is offline to everyone
    /// (Go's TestPresenceSharesOnlyWhatAProfileAllows).
    #[tokio::test]
    async fn presence_shares_only_what_a_profile_allows() {
        let (_d, _s, app, host, live, [_owner, alex, sam, kit, _kira, gus]) = crowd().await;
        let users = [person(2, "alex", 1), person(3, "sam", 0)];
        let p = play_presence(&app, &users, NOW).unwrap();
        assert!(p[&2].state == "offline" && p[&3].state == "offline", "not seen for ages: {p:?}");
        let table = |sid: &str, user: &Who, item: i64, title: &str| {
            app.play.seats.started(
                sid,
                user.id,
                &user.name,
                "Living room",
                SeatGame { item, title: title.into(), console: "snes".into(), players: 2 },
            );
        };
        table("s1", &alex, 7, "Star Tide");
        table("s2", &sam, 12, "Moth Racer");
        set_presence(&app, sam.id, Presence { playing: false, online: false }).unwrap();
        let p = play_presence(&app, &users, NOW).unwrap();
        assert!(p[&2].state == "playing" && p[&2].game == "Star Tide", "alex: {:?}", p[&2]);
        assert!(p[&3].state == "offline" && p[&3].game.is_empty(), "sam doesn't appear online, and showed {:?}", p[&3]);
        set_presence(&app, sam.id, Presence { playing: false, online: true }).unwrap();
        let p = play_presence(&app, &users, NOW).unwrap();
        assert!(p[&3].state == "online" && p[&3].game.is_empty(), "sam appears online without its game, and showed {:?}", p[&3]);

        // The friends list: playing first, and a game the asking profile may not see has no title.
        set_presence(&app, sam.id, Presence { playing: true, online: true }).unwrap();
        set_kids_friends(&app, kit.id, &[alex.id, sam.id]).unwrap();
        live.0.hidden.lock().unwrap().push("12".into());
        let list = friend_views(&app, &host, &kit).await.unwrap();
        assert!(list.len() == 2 && list.iter().all(|f| f.state == "playing"), "{list:?}");
        for f in &list {
            if f.name == "sam" {
                assert!(f.game.is_empty() && f.item == 0, "a game kit may not see was named: {f:?}");
            }
            if f.name == "alex" {
                assert_eq!(f.game, "Star Tide", "alex: {f:?}");
            }
        }
        assert!(friend_views(&app, &host, &gus).await.unwrap().is_empty(), "a guest's friends");
    }

    fn fail(r: Done) -> u16 {
        r.unwrap_err().status
    }

    /// The choices, the Kids profiles' friends an administrator sets, and what an account that goes takes with it
    /// (Go's TestPlayOnlineRoutes).
    #[tokio::test]
    async fn online_routes() {
        let (_d, _s, app, host, live, [owner, alex, sam, kit, kira, gus]) = crowd().await;
        let put = |who: &Who, body: serde_json::Value| do_online_me_put(&app, who, body.to_string().as_bytes());
        let me = do_online_me(&app, &alex).unwrap().1;
        assert!(me["sharePlaying"] == true && me["appearOnline"] == true && me["canShare"] == true, "{me}");
        let me = put(&alex, json!({"sharePlaying": false})).unwrap().1;
        assert!(me["sharePlaying"] == false && me["appearOnline"] == true, "one choice changes only that one: {me}");
        let me = put(&alex, json!({"appearOnline": false})).unwrap().1;
        assert!(me["sharePlaying"] == false && me["appearOnline"] == false, "{me}");
        assert_eq!(fail(put(&gus, json!({"sharePlaying": true}))), 403, "a guest shared");
        let me = do_online_me(&app, &gus).unwrap().1;
        assert!(me["sharePlaying"] == false && me["appearOnline"] == false && me["canShare"] == false, "a guest: {me}");
        assert_eq!(fail(put(&alex, json!({}))), 400, "no choice");

        let kid = kit.id.to_string();
        assert_eq!(fail(do_kids_friends(&app, &host, &alex, &kid).await), 403, "not an administrator");
        assert_eq!(fail(do_kids_friends_put(&app, &host, &alex, &kid, br#"{"friends":[2]}"#).await), 403, "not an administrator, changing");
        let (s, v) = do_kids_friends_put(&app, &host, &owner, &kid, br#"{"friends":[3,2]}"#).await.unwrap();
        assert!(s == 200 && v["friends"] == json!([2, 3]) && live.0.audits.lock().unwrap().len() == 1, "{s} {v}");
        assert_eq!(fail(do_kids_friends_put(&app, &host, &owner, &kid, br#"{"friends":[6]}"#).await), 400, "a guest as a friend");
        assert_eq!(fail(do_kids_friends(&app, &host, &owner, "2").await), 400, "an adult's chosen friends");
        assert_eq!(fail(do_kids_friends(&app, &host, &owner, "99").await), 404, "nobody");
        let (_, page) = do_kids_friends(&app, &host, &owner, &kid).await.unwrap();
        let approved: HashMap<String, bool> = page["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["name"].as_str().unwrap().to_string(), c["approved"].as_bool().unwrap()))
            .collect();
        // Every profile but kit itself and the guest, approved or not.
        assert!(
            approved.len() == 4 && approved["alex"] && approved["sam"] && !approved["owner"] && !approved["kira"],
            "candidates: {approved:?}"
        );
        // Kira kept no friends, so kit sees alex and sam only if they may see it back (adults always may).
        assert_eq!(names(&app, &host, &kit).await, ["alex", "sam"], "kit's friends now");
        let _ = (&sam, &kira);
        // An account that goes takes its choices and its place in Kids profiles' friends.
        forget(&app, alex.id);
        assert!(!kids_friends(&app, kit.id).unwrap().contains(&alex.id), "a gone account is still a friend");
        assert!(presence_of(&app, alex.id, "adult").unwrap().online, "a gone account's choices stayed");
    }
}
