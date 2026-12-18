// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What playing a game keeps in memory while the module runs: who started each game and who joined it
//! ([`seats`]), the invites out ([`invites`]), the limits on connections ([`peers`]), the games under a server
//! session ([`live`]), and what is known of the other profiles ([`profiles`]). The routes are in `api/`.

pub mod clock;
pub mod game;
pub mod invites;
pub mod live;
pub mod peers;
pub mod players;
pub mod profiles;
pub mod reach;
pub mod seats;
#[cfg(test)]
pub mod testkit;

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::Semaphore;
use wittyplay_stream::{Config, Manager};

/// The places for a file being read in: two at once, shared by every route that takes an upload (Go's
/// `importSlots`).
pub const IMPORT_SLOTS: usize = 2;

/// Everything about games being played, as fields of [`crate::app::App`].
pub struct Play {
    /// Who started each game, who joined it, and the codes.
    pub seats: seats::SeatBook,
    /// The invites out.
    pub invites: invites::InviteBook,
    /// The limits on connections to each game.
    pub peers: Arc<peers::PeerLimits>,
    /// The games under a server session.
    pub live: live::LiveGames,
    /// What is known of the other profiles.
    pub profiles: profiles::Profiles,
    /// The games run by cores.
    pub manager: Manager,
    /// Where "now" comes from.
    pub clock: clock::Clock,
    /// Files being read in now: [`IMPORT_SLOTS`] at most.
    pub imports: Arc<Semaphore>,
    /// What one account may keep for its games across all of them, in bytes (a test lowers it).
    pub account_limit: AtomicU64,
}

impl Default for Play {
    fn default() -> Self {
        Self {
            seats: seats::SeatBook::default(),
            invites: invites::InviteBook::default(),
            peers: Arc::default(),
            live: live::LiveGames::default(),
            profiles: profiles::Profiles::default(),
            manager: Manager::new(Config::default()),
            clock: clock::Clock::default(),
            imports: Arc::new(Semaphore::new(IMPORT_SLOTS)),
            account_limit: AtomicU64::new(crate::files::MAX_ACCOUNT_GAME_BYTES),
        }
    }
}

impl Play {
    /// Now, in milliseconds since 1970.
    pub fn now(&self) -> i64 {
        self.clock.now()
    }
}
