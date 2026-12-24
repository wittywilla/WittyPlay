// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Games being played, as the server sees them.
//!
//! Each game a person starts here, by a core or in a standalone emulator, is a host play session
//! (`startSession`, kind `game`): the server counts it for screen time, play time and "playing now", ends it when
//! its sign-in ends, the profile's time runs out or games are turned off for it, and says so with the event
//! `session.stopped`, on which the game is stopped here.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use witty::host::{HostClient, PlayStart, PlayStartKind};

/// A game this module started, under the server's session.
#[derive(Clone)]
pub struct LiveGame {
    /// The server's id for it.
    pub host: String,
    /// Ours: the stream session's, or the emulator session's.
    pub sid: String,
    /// Who started it.
    pub user: i64,
    /// What they play.
    pub item: i64,
    /// Ends the game, without waiting for it.
    pub stop: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Inner {
    by_host: HashMap<String, LiveGame>,
    by_sid: HashMap<String, LiveGame>,
}

/// Every game being played here now. The games themselves are the stream manager's (cores) and the Docker
/// backend's (standalone emulators): one process, one of each.
#[derive(Default)]
pub struct LiveGames(Mutex<Inner>);

impl LiveGames {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a game started.
    pub fn add(&self, g: LiveGame) {
        let mut i = self.lock();
        i.by_host.insert(g.host.clone(), g.clone());
        i.by_sid.insert(g.sid.clone(), g);
    }

    /// Forgets a game that ended, if it is still the one noted.
    pub fn remove(&self, host: &str, sid: &str) {
        let mut i = self.lock();
        i.by_host.remove(host);
        i.by_sid.remove(sid);
    }

    /// The game under a server session.
    pub fn by_host_id(&self, id: &str) -> Option<LiveGame> {
        self.lock().by_host.get(id).cloned()
    }

    /// The game under our id for it.
    #[cfg(test)]
    pub fn by_sid(&self, sid: &str) -> Option<LiveGame> {
        self.lock().by_sid.get(sid).cloned()
    }

    /// Says whether a game of ours (by our id) is under a host session still.
    pub fn has(&self, sid: &str) -> bool {
        self.lock().by_sid.contains_key(sid)
    }
}

/// Why a game couldn't be put under a server session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeginError {
    /// The server said no: the person may not play now.
    Refused,
    /// The server didn't answer, or gave no session.
    Failed(String),
}

/// The words when the server refuses a game.
pub const SESSION_REFUSED: &str = "This profile can’t play games right now.";

/// Tells the server a game is about to start for a person, before anything runs: if it refuses (screen time used
/// up, games off, the sign-in gone), nothing starts. The answer is the server's id for it.
pub async fn begin_session(host: &HostClient, person: String, item: &str, title: &str) -> Result<String, BeginError> {
    let body = PlayStart { kind: PlayStartKind::Game, item: Some(item.to_string()), title: title.to_string(), person };
    match tokio::time::timeout(Duration::from_secs(20), host.start_session(&body)).await {
        Err(_) => Err(BeginError::Failed("the server didn't answer".into())),
        Ok(Err(e)) if (400..500).contains(&e.status) => Err(BeginError::Refused),
        Ok(Err(e)) => Err(BeginError::Failed(e.to_string())),
        Ok(Ok(s)) if s.session.is_empty() => Err(BeginError::Failed("the server gave the game no session".into())),
        Ok(Ok(s)) => Ok(s.session),
    }
}

/// Lets the server's session go when the game it was for never started, or has ended.
pub async fn abandon_session(host: &HostClient, id: &str) {
    if id.is_empty() {
        return;
    }
    match tokio::time::timeout(Duration::from_secs(20), host.end_session(id)).await {
        Ok(Err(e)) if e.status != 404 => {
            tracing::warn!(cat = "games", err = %e, "could not tell the server a game didn't start");
        }
        Err(_) => tracing::warn!(cat = "games", "could not tell the server a game didn't start: it didn't answer"),
        _ => {}
    }
}

/// What a person is told, in words, when the server ends their game (the event `session.stopped`).
pub fn stopped_words(reason: &str) -> &'static str {
    match reason {
        "screen-time" => "Your screen time is used up, so the game was ended.",
        "kind-off" => "Games were turned off for this profile, so the game was ended.",
        "signed-out" => "You signed out, so the game was ended.",
        "server" => "The server ended the game.",
        _ => "The server ended the game.",
    }
}

/// A stopped game, as the module's log and a test see it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Stopped {
    /// Our id for the game.
    pub sid: String,
    /// Why, in words.
    pub why: String,
}

impl LiveGames {
    /// The server ended a game's session: its person signed out or went, their time ran out, or games were
    /// turned off for them. The server has already let the session go. Stops the game, if it is one of ours.
    pub fn server_stopped(&self, host_id: &str, reason: &str) -> Option<Stopped> {
        let g = self.by_host_id(host_id)?;
        let why = stopped_words(reason).to_string();
        tracing::info!(cat = "games", session = %g.sid, why = %reason, "the server stopped a game");
        (g.stop)();
        Some(Stopped { sid: g.sid, why })
    }
}

/// Ties a started game to the server's session: when the game ends the session does, and when the server ends
/// the session (`session.stopped`) `stop` ends the game. `module` is the host as the module itself, which outlives
/// the request that started the game.
pub fn follow_session(
    app: &Arc<crate::app::App>,
    module: HostClient,
    g: LiveGame,
    ended: impl std::future::Future<Output = ()> + Send + 'static,
) {
    app.play.live.add(g.clone());
    let app = app.clone();
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        ended.await;
        app.play.live.remove(&g.host, &g.sid);
        abandon_session(&module, &g.host).await;
        let seconds = i64::try_from(started.elapsed().as_secs()).unwrap_or(0);
        if let Err(e) = crate::personal::note_game_time(&app, g.user, g.item, seconds) {
            tracing::warn!(cat = "games", item = g.item, error = %e.message, "the time played was not kept");
        }
        tracing::info!(cat = "games", session = %g.sid, item = g.item, played = ?started.elapsed(), "a game ended");
    });
}
