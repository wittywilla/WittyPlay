// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay Online's invites (Go's api/invites.go): someone playing a game asks one friend by name to join it.
//! The friend accepts, which seats them as a code would, or declines; the one who sent it may take it back. An
//! invite lasts ten minutes, or until the game ends, and is kept in memory only, as the seats are.
//!
//! Who may invite whom is the friends list's rule (`api::online`): only a profile this one may see as a friend,
//! so a Kids profile invites and is invited by its approved friends alone, and a guest by nobody. The friend must
//! also be able to open the game themselves, which is checked again when they accept.

use super::clock::Clock;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// How long an invite lasts, in milliseconds.
pub const INVITE_LIFE_MS: i64 = 10 * 60_000;
/// Invites one profile may have out at once; the oldest goes first.
pub const INVITES_PER_ONE: usize = 16;

/// One invite to a game being played.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameInvite {
    /// The invite's id.
    pub id: String,
    /// Who sent it.
    pub from: i64,
    /// Their name.
    pub from_name: String,
    /// Who it is for.
    pub to: i64,
    /// The game's session.
    pub session: String,
    /// The game's item.
    pub item: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// When it was sent, in milliseconds.
    pub sent: i64,
    /// When it runs out, in milliseconds.
    pub expires: i64,
}

/// An invite as the API answers it.
#[derive(Debug, Clone, Serialize)]
pub struct InviteView {
    /// The invite's id.
    pub id: String,
    /// Who sent it.
    pub from: i64,
    /// Their name.
    #[serde(rename = "fromName")]
    pub from_name: String,
    /// Who it is for.
    pub to: i64,
    /// The game's session.
    #[serde(rename = "sid")]
    pub session: String,
    /// The game's item.
    #[serde(rename = "itemId")]
    pub item: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub console: String,
    /// When it was sent, in seconds.
    #[serde(rename = "sentAt")]
    pub sent_at: i64,
    /// When it runs out, in seconds.
    #[serde(rename = "expiresAt")]
    pub expires_at: i64,
}

impl From<&GameInvite> for InviteView {
    fn from(in_: &GameInvite) -> Self {
        InviteView {
            id: in_.id.clone(),
            from: in_.from,
            from_name: in_.from_name.clone(),
            to: in_.to,
            session: in_.session.clone(),
            item: in_.item,
            title: in_.title.clone(),
            console: in_.console.clone(),
            sent_at: in_.sent / 1000,
            expires_at: in_.expires / 1000,
        }
    }
}

/// The invites out now.
#[derive(Default)]
pub struct InviteBook {
    by_id: Mutex<HashMap<String, GameInvite>>,
    clock: Clock,
}

impl InviteBook {
    /// A book that reads the time from `clock`.
    #[cfg(test)]
    pub fn with_clock(clock: Clock) -> Self {
        Self { by_id: Mutex::default(), clock }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, GameInvite>> {
        self.by_id.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets invites that ran out.
    fn drop_old(&self, m: &mut HashMap<String, GameInvite>) {
        let now = self.clock.now();
        m.retain(|_, i| now < i.expires);
    }

    /// Keeps an invite, in place of one the same person already had out to the same friend for the same game, and
    /// answers it as kept. Someone with too many out loses their oldest.
    pub fn send(&self, mut invite: GameInvite) -> GameInvite {
        let mut m = self.lock();
        self.drop_old(&mut m);
        let mut mine: Vec<GameInvite> = Vec::new();
        let mut replaced = Vec::new();
        for (id, old) in m.iter() {
            if old.from != invite.from {
                continue;
            }
            if old.to == invite.to && old.session == invite.session {
                replaced.push(id.clone());
                continue;
            }
            mine.push(old.clone());
        }
        for id in replaced {
            m.remove(&id);
        }
        mine.sort_by_key(|i| i.sent);
        while mine.len() >= INVITES_PER_ONE {
            let oldest = mine.remove(0);
            m.remove(&oldest.id);
        }
        invite.id = new_invite_id();
        invite.sent = self.clock.now();
        invite.expires = invite.sent + INVITE_LIFE_MS;
        m.insert(invite.id.clone(), invite.clone());
        invite
    }

    /// The invites a profile has been sent and may still answer, newest first.
    pub fn to(&self, user: i64) -> Vec<GameInvite> {
        self.list(|i| i.to == user)
    }

    /// The invites a profile has out, newest first.
    pub fn from(&self, user: i64) -> Vec<GameInvite> {
        self.list(|i| i.from == user)
    }

    fn list(&self, keep: impl Fn(&GameInvite) -> bool) -> Vec<GameInvite> {
        let mut m = self.lock();
        self.drop_old(&mut m);
        let mut out: Vec<GameInvite> = m.values().filter(|i| keep(i)).cloned().collect();
        out.sort_by(|x, y| y.sent.cmp(&x.sent).then_with(|| x.id.cmp(&y.id)));
        out
    }

    /// Hands an invite to the friend it was sent to, and forgets it: accepting uses it up.
    pub fn take(&self, id: &str, user: i64) -> Option<GameInvite> {
        let mut m = self.lock();
        self.drop_old(&mut m);
        if m.get(id)?.to != user {
            return None;
        }
        m.remove(id)
    }

    /// Forgets an invite: declined by the friend, or taken back by the one who sent it.
    pub fn drop(&self, id: &str, user: i64) -> bool {
        let mut m = self.lock();
        match m.get(id) {
            Some(i) if i.to == user || i.from == user => {
                m.remove(id);
                true
            }
            _ => false,
        }
    }

    /// Forgets every invite to a game that ended.
    pub fn ended(&self, sid: &str) {
        self.lock().retain(|_, i| i.session != sid);
    }
}

fn new_invite_id() -> String {
    let mut b = [0u8; 9];
    // The system's randomness is gone: no id can be made safely.
    getrandom::fill(&mut b).expect("system randomness");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// An invite is kept, replaced by the same one sent again, only the friend takes it, only the two drop it, a
    /// profile has so many out, a game ending takes its invites, and ten minutes end the rest.
    #[test]
    fn invite_book() {
        let (clock, now) = Clock::manual(1_800_000_000_000);
        let b = InviteBook::with_clock(clock);
        let one = |from, to, session: &str| GameInvite {
            from,
            to,
            session: session.into(),
            item: 7,
            title: "Star Tide".into(),
            ..Default::default()
        };
        let first = b.send(one(3, 2, "s1"));
        assert!(!first.id.is_empty() && first.expires == 1_800_000_000_000 + INVITE_LIFE_MS, "sent: {first:?}");
        now.fetch_add(1000, Ordering::SeqCst);
        let again = b.send(one(3, 2, "s1"));
        let got = b.to(2);
        assert!(got.len() == 1 && got[0].id == again.id && again.id != first.id, "sent again, in place: {got:?}");
        assert!(b.take(&again.id, 4).is_none(), "someone else took the invite");
        assert!(!b.drop(&again.id, 4), "someone else dropped the invite");
        // Too many out: the oldest goes.
        for i in 0..INVITES_PER_ONE + 2 {
            now.fetch_add(1000, Ordering::SeqCst);
            b.send(one(5, 100 + i as i64, "s2"));
        }
        let out = b.from(5);
        assert!(
            out.len() == INVITES_PER_ONE
                && out[0].to == 100 + INVITES_PER_ONE as i64 + 1
                && !out.iter().any(|i| i.to == 100 || i.to == 101),
            "a profile's invites out: {}, newest to {}",
            out.len(),
            out[0].to
        );
        // The game ends: its invites go. Ten minutes pass: the rest go.
        b.ended("s2");
        assert!(b.from(5).is_empty(), "invites to a game that ended");
        let taken = b.take(&again.id, 2).expect("the friend took it");
        assert_eq!(taken.title, "Star Tide");
        assert!(b.take(&again.id, 2).is_none(), "an invite was taken twice");
        let left = b.send(one(3, 2, "s1"));
        assert!(b.drop(&left.id, 3), "the one who sent it couldn't take it back");
        b.send(one(3, 2, "s1"));
        now.fetch_add(INVITE_LIFE_MS, Ordering::SeqCst);
        assert!(b.to(2).is_empty(), "an invite outlived its ten minutes");
    }
}
