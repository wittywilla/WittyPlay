// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Seats: playing one game together from several devices.
//!
//! The account that starts a game is its host. The host's own devices watch and play it as they always could.
//! Anyone else signed in to this server needs a code from the host: four letters, good for ten minutes. Adults,
//! Kids and Guest profiles all join the same way, and only with a code. A profile that couldn't open the game
//! itself, because of its parental limits, can't join it either. Saves, moments and play time stay the host's:
//! only the host saves, loads, changes settings or stops the game. Someone who joins may watch it and send their
//! own seat's controls.

use super::clock::Clock;
use super::players::console_players;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// The TV codes' letters: no vowels, so no words.
pub const SEAT_CODE_LETTERS: &str = "BCDFGHJKLMNPQRSTVWXZ";
/// How long a code is.
pub const SEAT_CODE_LEN: usize = 4;
/// How long a code lasts, in milliseconds.
pub const SEAT_CODE_LIFE_MS: i64 = 10 * 60_000;
/// Wrong codes one account may try in a window, so codes can't be guessed.
pub const SEAT_JOIN_TRIES: usize = 10;
/// The window wrong codes are counted in, in milliseconds.
pub const SEAT_JOIN_WINDOW_MS: i64 = 10 * 60_000;
/// Wrong codes from every account together in a window. The server limited guessing by account and by address;
/// a module isn't told addresses, so beside each account's limit there's one for everyone, which many accounts
/// guessing at once run into.
pub const SEAT_JOIN_TRIES_ALL: usize = 100;
/// Players a game can have; seat 0 is the host's.
pub const SEATS_MAX: i64 = 8;

/// Why a seat wasn't given or moved: the words the person sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatErr {
    /// The code is wrong or has run out.
    Code,
    /// Too many wrong codes.
    Tries,
    /// A room that isn't open (any more).
    RoomClosed,
    /// Only the host moves players.
    NotHost,
    /// A seat number outside 1 to 7 and -1.
    Number,
    /// Nobody of that account is in the game.
    Nobody,
}

impl SeatErr {
    /// The words for the person.
    pub fn text(self) -> &'static str {
        match self {
            SeatErr::Code => "That code isn’t right, or it has run out. Ask for a new one.",
            SeatErr::Tries => "Too many wrong codes. Wait a few minutes, then ask for a new one.",
            SeatErr::RoomClosed => "That game isn’t open to join any more.",
            SeatErr::NotHost => "Only the person who started the game can move players.",
            SeatErr::Number => "Players are 1 to 7, or -1 to watch.",
            SeatErr::Nobody => "That person isn’t in this game.",
        }
    }
}

/// Someone who joined a game with a code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SeatHolder {
    /// The account.
    #[serde(rename = "userId")]
    pub user_id: i64,
    /// Its name.
    pub name: String,
    /// The player this person is, from 1, or -1 when every seat is taken and they can only watch.
    pub seat: i64,
    /// When they joined, in seconds since 1970.
    pub since: i64,
}

/// The game a table plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeatGame {
    /// The item's id.
    pub item: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// How many players the console takes; 0 is looked up.
    pub players: i64,
}

#[derive(Debug, Clone)]
struct Table {
    host: i64,
    host_name: String,
    device: String,
    started: i64,
    code: String,
    code_expires: i64,
    holders: Vec<SeatHolder>,
    /// The starter's player, or -1 when they only watch.
    host_seat: i64,
    game: SeatGame,
    open: bool,
}

/// What joining answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SeatJoin {
    /// The session.
    pub sid: String,
    /// The seat.
    pub seat: i64,
    /// The code was for one of this account's own games.
    pub host: bool,
}

/// One game as presence and the rooms list see it.
#[derive(Debug, Clone)]
pub struct TableView {
    /// The session.
    pub session: String,
    /// The host's account.
    pub host: i64,
    /// Its name.
    pub host_name: String,
    /// The game.
    pub game: SeatGame,
    /// Open to friends with no code.
    pub open: bool,
    /// Who joined.
    pub holders: Vec<SeatHolder>,
    /// When it started, in milliseconds.
    pub started: i64,
}

/// A game's host as the seats answer shows it.
#[derive(Debug, Clone, Serialize)]
pub struct SeatHost {
    /// Its name.
    pub name: String,
    /// The device that started the game.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// The starter's player, or -1 when they only watch.
    pub seat: i64,
    /// When it started, in seconds.
    #[serde(rename = "startedAt")]
    pub started_at: i64,
}

/// A game's seats as its host and holders see them.
#[derive(Debug, Clone, Serialize)]
pub struct SeatView {
    /// The host.
    pub host: SeatHost,
    /// Who joined.
    pub seats: Vec<SeatHolder>,
    /// How many players the console takes; left out when that isn't known.
    #[serde(skip_serializing_if = "is_zero")]
    pub players: i64,
    /// For the host, while it lasts.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// When the code runs out, in seconds.
    #[serde(rename = "expiresAt", skip_serializing_if = "is_zero")]
    pub expires_at: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Default)]
struct Inner {
    tables: HashMap<String, Table>,
    codes: HashMap<String, String>,
    tries: HashMap<i64, Vec<i64>>,
    all: Vec<i64>,
}

/// The hosts, codes and holders of the games running now. A game is forgotten when it ends.
#[derive(Default)]
pub struct SeatBook {
    inner: Mutex<Inner>,
    clock: Clock,
}

impl SeatBook {
    /// A book that reads the time from `clock`.
    #[cfg(test)]
    pub fn with_clock(clock: Clock) -> Self {
        Self { inner: Mutex::default(), clock }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a new game, its host and the device that started it.
    pub fn started(&self, sid: &str, host: i64, host_name: &str, device: &str, mut game: SeatGame) {
        if game.players == 0 {
            game.players = console_players(&game.console);
        }
        let t = Table {
            host,
            host_name: host_name.to_string(),
            device: device.to_string(),
            started: self.clock.now(),
            code: String::new(),
            code_expires: 0,
            holders: Vec::new(),
            host_seat: 0,
            game,
            open: false,
        };
        self.lock().tables.insert(sid.to_string(), t);
    }

    /// Opens a host's game to its friends, or closes it. Only its host may.
    pub fn set_open(&self, sid: &str, host: i64, open: bool) -> bool {
        let mut g = self.lock();
        match g.tables.get_mut(sid) {
            Some(t) if t.host == host => {
                t.open = open;
                true
            }
            _ => false,
        }
    }

    /// Every game being played now, oldest first.
    pub fn tables_now(&self) -> Vec<TableView> {
        let g = self.lock();
        let mut out: Vec<TableView> = g
            .tables
            .iter()
            .map(|(sid, t)| TableView {
                session: sid.clone(),
                host: t.host,
                host_name: t.host_name.clone(),
                game: t.game.clone(),
                open: t.open,
                holders: t.holders.clone(),
                started: t.started,
            })
            .collect();
        out.sort_by(|a, b| a.started.cmp(&b.started).then_with(|| a.session.cmp(&b.session)));
        out
    }

    /// Forgets a game and its code.
    pub fn ended(&self, sid: &str) {
        let mut g = self.lock();
        if let Some(t) = g.tables.get(sid)
            && !t.code.is_empty()
        {
            let c = t.code.clone();
            g.codes.remove(&c);
        }
        g.tables.remove(sid);
    }

    /// Makes a new code for a game, in place of any it had: the code and when it runs out (milliseconds). Only
    /// its host may.
    pub fn invite(&self, sid: &str, host: i64) -> Option<(String, i64)> {
        let mut g = self.lock();
        let now = self.clock.now();
        let old = match g.tables.get(sid) {
            Some(t) if t.host == host => t.code.clone(),
            _ => return None,
        };
        if !old.is_empty() {
            g.codes.remove(&old);
        }
        let mut code = new_seat_code();
        while g.codes.contains_key(&code) {
            code = new_seat_code();
        }
        let expires = now + SEAT_CODE_LIFE_MS;
        let t = g.tables.get_mut(sid)?;
        t.code = code.clone();
        t.code_expires = expires;
        g.codes.insert(code.clone(), sid.to_string());
        Some((code, expires))
    }

    /// Takes a code from someone signed in and gives them a seat in its game: the lowest one free, or watching
    /// only when every seat is taken.
    pub fn join(&self, code: &str, user: i64, name: &str) -> Result<SeatJoin, SeatErr> {
        let mut g = self.lock();
        let now = self.clock.now();
        let old = |t: &i64| now - *t > SEAT_JOIN_WINDOW_MS;
        let mut recent = g.tries.remove(&user).unwrap_or_default();
        recent.retain(|t| !old(t));
        g.all.retain(|t| !old(t));
        if recent.len() >= SEAT_JOIN_TRIES || g.all.len() >= SEAT_JOIN_TRIES_ALL {
            g.tries.insert(user, recent);
            return Err(SeatErr::Tries);
        }
        let sid = g.codes.get(&normalise_seat_code(code)).cloned().unwrap_or_default();
        let live = g.tables.get(&sid).is_some_and(|t| now <= t.code_expires);
        if !live {
            recent.push(now);
            g.tries.insert(user, recent);
            g.all.push(now);
            return Err(SeatErr::Code);
        }
        g.tries.insert(user, recent);
        Ok(seat_locked(&mut g, &sid, user, name, now))
    }

    /// Gives someone a seat in an open room, with no code. Whether they may (friends, Kids, the game's rating) is
    /// the caller's to say.
    pub fn join_open(&self, sid: &str, user: i64, name: &str) -> Result<SeatJoin, SeatErr> {
        let mut g = self.lock();
        let now = self.clock.now();
        if !g.tables.get(sid).is_some_and(|t| t.open) {
            return Err(SeatErr::RoomClosed);
        }
        Ok(seat_locked(&mut g, sid, user, name, now))
    }

    /// Gives someone a seat in a game a friend invited them to, open or not. Whether they may (the invite, the
    /// game's rating) is the caller's to say.
    pub fn join_invited(&self, sid: &str, user: i64, name: &str) -> Result<SeatJoin, SeatErr> {
        let mut g = self.lock();
        let now = self.clock.now();
        if !g.tables.contains_key(sid) {
            return Err(SeatErr::RoomClosed);
        }
        Ok(seat_locked(&mut g, sid, user, name, now))
    }

    /// The starter gives anyone, themselves included, any player or a place to watch (-1). Whoever
    /// had that player gets the one given up. The starter keeps the right to end the game wherever
    /// they sit.
    pub fn assign(&self, sid: &str, host: i64, user: i64, seat: i64) -> Result<(), SeatErr> {
        let mut g = self.lock();
        let Some(t) = g.tables.get_mut(sid).filter(|t| t.host == host) else { return Err(SeatErr::NotHost) };
        if !(-1..SEATS_MAX).contains(&seat) {
            return Err(SeatErr::Number);
        }
        let at = t.holders.iter().position(|h| h.user_id == user);
        let old = match at {
            Some(i) => t.holders[i].seat,
            None if user == t.host => t.host_seat,
            None => return Err(SeatErr::Nobody),
        };
        if seat >= 0 {
            if t.host_seat == seat && user != t.host {
                t.host_seat = old;
            }
            if let Some(other) = t.holders.iter().position(|h| h.seat == seat && h.user_id != user) {
                t.holders[other].seat = old;
            }
        }
        match at {
            Some(i) => t.holders[i].seat = seat,
            None => t.host_seat = seat,
        }
        Ok(())
    }

    /// The starter's player, or -1 when they only watch.
    pub fn host_seat(&self, sid: &str) -> i64 {
        self.lock().tables.get(sid).map_or(0, |t| t.host_seat)
    }

    /// Everybody in a game with the player each has; `None` for the starter at
    /// player 1, whose devices choose.
    pub fn seating(&self, sid: &str) -> Vec<(i64, Option<i64>)> {
        let g = self.lock();
        let Some(t) = g.tables.get(sid) else { return Vec::new() };
        // The starter last, so that player 1 is free by then when it goes back to them.
        let mut out: Vec<_> = t.holders.iter().map(|h| (h.user_id, Some(h.seat))).collect();
        out.push((t.host, (t.host_seat != 0).then_some(t.host_seat)));
        out
    }

    /// Says whether someone joined a game with its code.
    pub fn holds(&self, sid: &str, user: i64) -> bool {
        self.lock().tables.get(sid).is_some_and(|t| t.holders.iter().any(|h| h.user_id == user))
    }

    /// The seat someone joined a game in, as stream version 2 numbers players: 1 to 7, the host being 0, or -1
    /// for watching only. `None` when they didn't join it with a code.
    pub fn seat_of(&self, sid: &str, user: i64) -> Option<i64> {
        self.lock().tables.get(sid)?.holders.iter().find(|h| h.user_id == user).map(|h| h.seat)
    }

    /// Frees someone's seat. The host may free anyone's, and anyone may leave.
    pub fn leave(&self, sid: &str, by: i64, user: i64) -> bool {
        let mut g = self.lock();
        let Some(t) = g.tables.get_mut(sid) else { return false };
        if by != t.host && by != user {
            return false;
        }
        let before = t.holders.len();
        t.holders.retain(|h| h.user_id != user);
        t.holders.len() < before
    }

    /// A game's seats as its host (with `for_host`) or a holder sees them.
    pub fn view(&self, sid: &str, for_host: bool) -> Option<SeatView> {
        let g = self.lock();
        let t = g.tables.get(sid)?;
        let mut v = SeatView {
            host: SeatHost { name: t.host_name.clone(), device: t.device.clone(), seat: t.host_seat, started_at: t.started / 1000 },
            seats: t.holders.clone(),
            players: t.game.players,
            code: String::new(),
            expires_at: 0,
        };
        if for_host && !t.code.is_empty() && self.clock.now() < t.code_expires {
            v.code = t.code.clone();
            v.expires_at = t.code_expires / 1000;
        }
        Some(v)
    }
}

/// Seats someone at a table: the host as itself, someone already there where they are, anyone else in the lowest
/// seat free, or watching when every seat is taken.
fn seat_locked(g: &mut Inner, sid: &str, user: i64, name: &str, now: i64) -> SeatJoin {
    let Some(t) = g.tables.get_mut(sid) else { return SeatJoin { sid: sid.to_string(), seat: -1, host: false } };
    if t.host == user {
        return SeatJoin { sid: sid.to_string(), seat: 0, host: true };
    }
    if let Some(h) = t.holders.iter().find(|h| h.user_id == user) {
        return SeatJoin { sid: sid.to_string(), seat: h.seat, host: false };
    }
    let seat = (0..SEATS_MAX).find(|n| *n != t.host_seat && !t.holders.iter().any(|h| h.seat == *n)).unwrap_or(-1);
    t.holders.push(SeatHolder { user_id: user, name: name.to_string(), seat, since: now / 1000 });
    SeatJoin { sid: sid.to_string(), seat, host: false }
}

/// Accepts a code typed any way: any case, with spaces or a dash.
pub fn normalise_seat_code(s: &str) -> String {
    s.trim().to_uppercase().chars().filter(|c| *c != ' ' && *c != '-').collect()
}

/// What a joined device's version 2 hello asks for: the seat its code gave it, or none when it can only watch.
/// Its own choice would be any player nobody holds.
pub fn joined_seats(seat: i64) -> Vec<i64> {
    if seat < 0 { Vec::new() } else { vec![seat] }
}

fn new_seat_code() -> String {
    let letters = SEAT_CODE_LETTERS.as_bytes();
    let mut out = String::with_capacity(SEAT_CODE_LEN);
    while out.len() < SEAT_CODE_LEN {
        let mut b = [0u8; 1];
        // The system's randomness is gone: no code can be made safely.
        getrandom::fill(&mut b).expect("system randomness");
        // 240 is a whole number of times 20: no letter is likelier than another.
        if b[0] < 240 {
            out.push(letters[b[0] as usize % letters.len()] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    fn book(start_s: i64) -> (SeatBook, Arc<AtomicI64>) {
        let (c, t) = Clock::manual(start_s * 1000);
        (SeatBook::with_clock(c), t)
    }

    fn game() -> SeatGame {
        SeatGame::default()
    }

    /// Codes are the host's to make, are four letters without vowels, work typed any way, give the lowest seat
    /// free, run out, are replaced by a new one, and go when the game ends.
    #[test]
    fn seat_codes() {
        let (b, now) = book(1_800_000_000);
        b.started("s1", 1, "Willow", "Living room TV", game());
        assert!(b.invite("s1", 2).is_none(), "someone other than the host made a code");
        let (code, expires) = b.invite("s1", 1).expect("the host's code");
        assert!(code.len() == SEAT_CODE_LEN && code.chars().all(|c| SEAT_CODE_LETTERS.contains(c)), "code {code:?}");
        assert_eq!(expires, 1_800_000_000_000 + SEAT_CODE_LIFE_MS);
        // Any case, with a dash or spaces, gives the lowest free seat; joining again keeps it.
        let typed = format!("{}- {}", code[..2].to_lowercase(), &code[2..]);
        let j = b.join(&typed, 2, "Ann").unwrap();
        assert_eq!((j.sid.as_str(), j.seat, j.host), ("s1", 1, false));
        assert_eq!(b.join(&code, 3, "Sam").unwrap().seat, 2, "second seat");
        assert_eq!(b.join(&code, 2, "Ann").unwrap().seat, 1, "joining again moved seats");
        let h = b.join(&code, 1, "Willow").unwrap();
        assert!(h.host && h.seat == 0, "the host's own code: {h:?}");
        assert!(b.holds("s1", 2) && !b.holds("s1", 1) && !b.holds("s2", 2));
        // Only the host frees someone else's seat; anyone can leave their own.
        assert!(!b.leave("s1", 3, 2), "one guest freed another's seat");
        assert!(b.leave("s1", 1, 2) && !b.holds("s1", 2), "the host couldn't free a seat");
        assert!(b.leave("s1", 3, 3), "someone couldn't leave");
        // A seat freed is taken again from the lowest.
        assert_eq!(b.join(&code, 4, "Kid").unwrap().seat, 1);
        // The host sees the code; others don't.
        let v = b.view("s1", true).unwrap();
        assert!(v.code == code && v.host.device == "Living room TV", "host's view {v:?}");
        assert!(b.view("s1", false).unwrap().code.is_empty(), "a guest saw the code");
        // A new code replaces the old one.
        let (code2, _) = b.invite("s1", 1).unwrap();
        if code2 != code {
            assert_eq!(b.join(&code, 5, "Late").unwrap_err(), SeatErr::Code, "the old code still works");
        }
        // It runs out after ten minutes.
        now.fetch_add(SEAT_CODE_LIFE_MS + 1000, Ordering::SeqCst);
        assert_eq!(b.join(&code2, 6, "Later").unwrap_err(), SeatErr::Code, "an old code worked");
        // The game ending forgets everything.
        b.ended("s1");
        assert!(!b.holds("s1", 4), "a seat outlived its game");
        assert!(b.view("s1", true).is_none(), "a game outlived itself");
    }

    /// Ten wrong codes lock one account out, not others, until the window passes.
    #[test]
    fn seat_codes_cant_be_guessed() {
        let (b, now) = book(1_800_000_000);
        b.started("s1", 1, "Willow", "", game());
        let (code, _) = b.invite("s1", 1).unwrap();
        let wrong = if code == "BBBB" { "CCCC" } else { "BBBB" };
        for _ in 0..SEAT_JOIN_TRIES {
            assert_eq!(b.join(wrong, 9, "Guesser").unwrap_err(), SeatErr::Code);
        }
        assert_eq!(b.join(&code, 9, "Guesser").unwrap_err(), SeatErr::Tries, "the right code still went through");
        assert!(b.join(&code, 8, "Ann").is_ok(), "another person was locked out");
        now.fetch_add(SEAT_JOIN_WINDOW_MS + 1000, Ordering::SeqCst);
        let (code, _) = b.invite("s1", 1).unwrap(); // the old one has run out by now too
        assert!(b.join(&code, 9, "Guesser").is_ok(), "still locked out after the window");
    }

    /// With every seat taken, someone can still watch.
    #[test]
    fn a_full_game_can_still_be_watched() {
        let b = SeatBook::default();
        b.started("s1", 1, "Willow", "", game());
        let (code, _) = b.invite("s1", 1).unwrap();
        for u in 2..2 + SEATS_MAX - 1 {
            assert!(b.join(&code, u, "P").unwrap().seat >= 1, "player {u} got no seat");
        }
        assert_eq!(b.join(&code, 99, "Watcher").unwrap().seat, -1);
    }

    /// A joined device's hello names the seat its code gave; a watcher names none, which is not the same as leaving
    /// them out.
    #[test]
    fn joined_seats_over_stream_version_2() {
        let b = SeatBook::default();
        b.started("s1", 1, "Willow", "", game());
        let (code, _) = b.invite("s1", 1).unwrap();
        let j = b.join(&code, 2, "Pat").unwrap();
        assert_eq!(b.seat_of("s1", 2), Some(j.seat));
        assert_eq!(j.seat, 1);
        assert_eq!(b.seat_of("s1", 3), None, "someone who didn't join has a seat");
        assert_eq!(b.seat_of("s1", 1), None, "the host is found as a joiner");
        assert_eq!(joined_seats(1), vec![1]);
        assert!(joined_seats(-1).is_empty());
    }

    /// A hundred wrong codes from anyone lock everyone out until the window passes.
    #[test]
    fn seat_codes_cant_be_guessed_by_many_accounts() {
        let (b, now) = book(1_800_000_000);
        b.started("s1", 1, "Willow", "", game());
        let (code, _) = b.invite("s1", 1).unwrap();
        let wrong = if code == "BBBB" { "CCCC" } else { "BBBB" };
        for i in 0..SEAT_JOIN_TRIES_ALL {
            assert_eq!(b.join(wrong, 100 + i as i64, "Guesser").unwrap_err(), SeatErr::Code, "guess {i}");
        }
        assert_eq!(b.join(&code, 9999, "Another").unwrap_err(), SeatErr::Tries);
        now.fetch_add(SEAT_JOIN_WINDOW_MS + 1000, Ordering::SeqCst);
        let (code, _) = b.invite("s1", 1).unwrap();
        assert!(b.join(&code, 9999, "Another").is_ok(), "still locked after the window");
    }

    /// Only the host moves players; a seat someone holds is swapped; the numbers are checked.
    #[test]
    fn the_host_moves_players() {
        let b = SeatBook::default();
        b.started("s1", 1, "Willow", "", game());
        let (code, _) = b.invite("s1", 1).unwrap();
        b.join(&code, 2, "Ann").unwrap();
        b.join(&code, 3, "Sam").unwrap();
        assert_eq!(b.assign("s1", 2, 3, 1).unwrap_err(), SeatErr::NotHost);
        assert_eq!(b.assign("s1", 1, 3, 8).unwrap_err(), SeatErr::Number);
        assert_eq!(b.assign("s1", 1, 9, 3).unwrap_err(), SeatErr::Nobody);
        b.assign("s1", 1, 3, 1).unwrap();
        assert_eq!((b.seat_of("s1", 3), b.seat_of("s1", 2)), (Some(1), Some(2)), "swapped");
        b.assign("s1", 1, 2, -1).unwrap();
        assert_eq!(b.seat_of("s1", 2), Some(-1));
        // The first player too: the starter gets the one given up, and takes it back the same way.
        b.assign("s1", 1, 3, 0).unwrap();
        assert_eq!((b.seat_of("s1", 3), b.host_seat("s1")), (Some(0), 1));
        b.assign("s1", 1, 1, -1).unwrap();
        assert_eq!(b.host_seat("s1"), -1, "the starter may watch");
    }

    /// Open rooms and invites seat people with no code; a room not open refuses.
    #[test]
    fn rooms_and_invites_seat_without_a_code() {
        let b = SeatBook::default();
        b.started("s1", 1, "Willow", "", SeatGame { console: "snes".into(), ..game() });
        assert_eq!(b.join_open("s1", 2, "Ann").unwrap_err(), SeatErr::RoomClosed);
        assert!(!b.set_open("s1", 2, true), "someone else opened it");
        assert!(b.set_open("s1", 1, true));
        assert_eq!(b.join_open("s1", 2, "Ann").unwrap().seat, 1);
        assert_eq!(b.join_invited("s1", 3, "Sam").unwrap().seat, 2);
        assert_eq!(b.join_invited("nosuch", 3, "Sam").unwrap_err(), SeatErr::RoomClosed);
        assert_eq!(b.tables_now()[0].game.players, 2, "players come from the console");
    }
}
