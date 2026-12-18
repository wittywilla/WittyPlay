// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the settings and page routes ask of the other route groups. In Go these were package
//! variables the other groups filled in (`gameCore`, `rewindByDefault`) or functions of the same
//! package; here each is a small trait the group that owns the thing implements, and the app holds
//! one of each. The defaults know nothing: no game is running, no console has a core.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use wittyplay_core::settings::OptionInfo;

/// A boxed future, so a trait of async calls can be held as `dyn`.
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The game a person is playing now, as far as the settings routes need it.
pub trait RunningGame: Send + Sync {
    /// The game's number.
    fn item_id(&self) -> i64;
    /// Started in safe mode: nothing of the person's applies.
    fn safe(&self) -> bool;
    /// The console it plays.
    fn console(&self) -> String;
    /// The core it runs on.
    fn core_id(&self) -> String;
    /// Turns saving on exit on or off.
    fn set_auto_save(&self, on: bool);
    /// Gives it new controls and core options.
    fn apply(&self, control: wittyplay_ipc::Control, options: &BTreeMap<String, String>) -> Result<(), String>;
    /// Gives it its cheats.
    fn set_cheats(&self, list: &[wittyplay_ipc::Cheat]) -> Result<(), String>;
    /// What its core offers now, with each option's current value.
    fn core_options(&self) -> Vec<(OptionInfo, String)>;
    /// Waits until the core has said what it offers.
    fn wait_options(&self) -> BoxFut<'_, ()>;
}

/// The running games (the play group's manager).
pub trait RunningGames: Send + Sync {
    /// This person's running game, when it is that game (`item` 0: any).
    fn for_user(&self, user: i64, item: i64) -> Option<Arc<dyn RunningGame>>;
}

/// What the consoles and cores group answers.
pub trait CoreHooks: Send + Sync {
    /// The core a console's games, or this game, use here: its id and path; `None` when there is
    /// none, or it may not be loaded (an unapproved or changed custom core).
    fn game_core<'a>(&'a self, _console: &'a str, _item: i64) -> BoxFut<'a, Option<(String, String)>> {
        Box::pin(async { None })
    }
    /// Which consoles' games rewind unless someone says otherwise.
    fn rewind_by_default(&self, _console: &str) -> bool {
        false
    }
    /// Loads a core to ask what it offers, one at a time.
    fn probe_options<'a>(&'a self, _core_path: &'a str) -> BoxFut<'a, Result<Vec<OptionInfo>, String>> {
        Box::pin(async { Ok(vec![]) })
    }
    /// The settings of the performance profile in use (`gamingMaxSpeed`, `gamingRewindMB`,
    /// `gamingRunAhead`, as text).
    fn profile_settings(&self) -> BoxFut<'_, BTreeMap<String, String>> {
        Box::pin(async { BTreeMap::new() })
    }
    /// What a game needs and whether this server has it (the answer of `GET /games/{id}/check`).
    /// Unknown by default.
    fn check_game<'a>(&'a self, _game: &'a witty::host::Item) -> BoxFut<'a, serde_json::Value> {
        Box::pin(async { serde_json::json!({"ready": false, "reason": "unknown"}) })
    }
    /// The resolution setting for a console's games ("" for the default).
    fn resolution_for<'a>(&'a self, _console: &'a str) -> BoxFut<'a, String> {
        Box::pin(async { String::new() })
    }
}

/// What the library group answers.
pub trait LibraryHooks: Send + Sync {
    /// A game's achievements (the library's worker holds the key and takes the checksum).
    fn achievements<'a>(&'a self, _game: &'a witty::host::Item) -> BoxFut<'a, AchievementsAnswer> {
        Box::pin(async {
            AchievementsAnswer::without_game(
                "nokey",
                "To see this game's achievements, an administrator can add a RetroAchievements Web API key in WittyPlay's settings, Game details.",
            )
        })
    }
    /// One of the game's own achievement pictures (a valid name, asked of that game only).
    fn achievement_badge<'a>(&'a self, _game: &'a witty::host::Item, _badge: &'a str) -> BoxFut<'a, Option<Vec<u8>>> {
        Box::pin(async { None })
    }
    /// The controls a game's `.wittyplay` file gives (`None` for no game, or none given).
    fn sidecar_controls<'a>(&'a self, _game: i64, _console: &'a str) -> BoxFut<'a, Option<wittyplay_file::ControlSet>> {
        Box::pin(async { None })
    }
}

/// A game's achievements at the retro achievements service, as `GET /items/{id}/achievements` says.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementsAnswer {
    /// `ok`, `nokey`, `unsupported`, `notfound` or `error`.
    pub state: String,
    /// The game there.
    pub game: Option<AchievementsGame>,
    /// Its achievements.
    pub achievements: Vec<AchievementView>,
    /// Words for a person.
    pub message: String,
}

/// The game as the service knows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementsGame {
    /// Its number there.
    pub id: i64,
    /// Its title there.
    pub title: String,
    /// Its page there.
    pub url: String,
    /// All its points.
    pub points: i64,
}

/// One achievement. `badge` is this module's address for its greyed-out picture, or "".
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementView {
    /// Its number.
    pub id: i64,
    /// Its title.
    pub title: String,
    /// What it asks.
    pub description: String,
    /// What it is worth.
    pub points: i64,
    /// Where its picture is.
    pub badge: String,
}

impl AchievementsAnswer {
    /// An answer that has no game: a state and its words.
    pub fn without_game(state: &str, message: &str) -> Self {
        Self { state: state.into(), game: None, achievements: vec![], message: message.into() }
    }
}

struct Nothing;
impl RunningGames for Nothing {
    fn for_user(&self, _: i64, _: i64) -> Option<Arc<dyn RunningGame>> {
        None
    }
}
impl CoreHooks for Nothing {}
impl LibraryHooks for Nothing {}

/// The hooks the app holds. Each group puts its own in when it starts.
pub struct Hooks {
    /// Running games.
    pub running: Arc<dyn RunningGames>,
    /// Cores and consoles.
    pub cores: Arc<dyn CoreHooks>,
    /// Library and metadata.
    pub library: Arc<dyn LibraryHooks>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self { running: Arc::new(Nothing), cores: Arc::new(Nothing), library: Arc::new(Nothing) }
    }
}
