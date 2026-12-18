// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What playing a game keeps in memory while the module runs: who started each game and who joined it
//! ([`seats`]), the invites out ([`invites`]), the limits on connections ([`peers`]), the games under a server
//! session ([`live`]), and what is known of the other profiles ([`profiles`]). The routes are in `api/`.

pub mod clock;
pub mod docker;
pub mod game;
pub mod invites;
pub mod live;
pub mod peers;
pub mod plan;
pub mod players;
pub mod prepare;
pub mod profiles;
pub mod reach;
pub mod seats;
#[cfg(test)]
pub mod testkit;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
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
    /// Decides what a game starts with (see [`plan`]).
    pub planner: RwLock<Arc<dyn plan::Planner>>,
    /// Unpacked archives, made when first asked for.
    archives: OnceLock<wittyplay_archive::Cache>,
    /// How much the unpacked games may take, in bytes: read from the settings before each use.
    pub unpack_limit: Arc<AtomicI64>,
    /// The standalone emulators, made when first asked for.
    docker: OnceLock<Arc<docker::Docker>>,
}

/// What unpacked games may take when the administrator hasn't said, in GB (Go's `defaultUnpackGB`).
pub const DEFAULT_UNPACK_GB: i64 = 16;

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
            planner: RwLock::new(Arc::new(plan::BuiltIn)),
            archives: OnceLock::new(),
            unpack_limit: Arc::new(AtomicI64::new(DEFAULT_UNPACK_GB << 30)),
            docker: OnceLock::new(),
        }
    }
}

impl Play {
    /// Now, in milliseconds since 1970.
    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    /// Who decides what a game starts with.
    pub fn planner(&self) -> Arc<dyn plan::Planner> {
        self.planner.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Puts in the part that knows consoles and cores.
    pub fn set_planner(&self, p: Arc<dyn plan::Planner>) {
        *self.planner.write().unwrap_or_else(std::sync::PoisonError::into_inner) = p;
    }

    /// The standalone emulators: their settings and installs are in the module's own folder, so it is 503 without
    /// one. Made the first time it's asked for.
    pub fn docker(&self, app: &crate::app::App) -> Result<Arc<docker::Docker>, crate::web::Fail> {
        if let Some(d) = self.docker.get() {
            return Ok(d.clone());
        }
        let dir = app.data_dir()?.to_path_buf();
        let made = docker::Docker::new(docker::Make {
            data_dir: Some(dir),
            mgr: self.manager.clone(),
            fetcher: Arc::new(wittyplay_emulators::install::NoFetch),
        });
        Ok(self.docker.get_or_init(|| made).clone())
    }

    /// The standalone emulators if they were ever asked for (for stopping them at the end).
    pub fn docker_if_made(&self) -> Option<Arc<docker::Docker>> {
        self.docker.get().cloned()
    }

    /// The cache of unpacked games, in the module's data folder. Made the first time it's asked for, which clears
    /// what a crash left in `tmp`.
    pub fn archives(&self, app: &crate::app::App) -> Result<wittyplay_archive::Cache, String> {
        if let Some(c) = self.archives.get() {
            return Ok(c.clone());
        }
        let dir = app.data_dir().map_err(|f| f.message)?;
        let _ = std::fs::remove_dir_all(dir.join("tmp"));
        let limit = self.unpack_limit.clone();
        let made = wittyplay_archive::Cache::new(dir.join("unpacked"), move || limit.load(Ordering::Relaxed));
        Ok(self.archives.get_or_init(|| made).clone())
    }
}
