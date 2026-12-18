// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the settings and page routes ask of the other route groups. In Go these were package
//! variables the other groups filled in (`gameCore`, `rewindByDefault`) or functions of the same
//! package; here each is a small trait the group that owns the thing implements, and the app holds
//! one of each. The defaults know nothing: no console has a core. (The play group's friends, rooms,
//! invites, saves and running games are not here: the pages call `crate::play` and `crate::api` directly.)

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use wittyplay_core::settings::OptionInfo;

/// A boxed future, so a trait of async calls can be held as `dyn`.
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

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
    fn check_game<'a>(&'a self, _game: &'a crate::gameitem::Game) -> BoxFut<'a, serde_json::Value> {
        Box::pin(async { serde_json::json!({"ready": false, "reason": "unknown"}) })
    }
    /// A console's era (`first`, `8-bit`, `16-bit`, `early-3d`, `disc`, `pocket`; "" for none) and
    /// how many players its games take.
    fn console_traits(&self, _console: &str) -> ConsoleTraits {
        ConsoleTraits::default()
    }
    /// The names a console is shown by (name, short), when an administrator renamed it.
    fn console_names(&self, _console: &str) -> Option<(String, String)> {
        None
    }
    /// Whether a console plays here and how, in a few words for a card (`ConsoleStanding`).
    fn console_standing<'a>(&'a self, console: &'a str) -> BoxFut<'a, (bool, String)> {
        Box::pin(async move {
            let c = wittyplay_core::consoles::by_id(console);
            match c {
                Some(c) if c.cores.is_empty() && c.emulators.is_empty() => (false, "Needs an emulator of your own".into()),
                Some(c) if c.cores.is_empty() => (false, "Needs a standalone emulator".into()),
                _ => (false, "Needs a core".into()),
            }
        })
    }
    /// Every console as the Cores and emulators page sees it, for this person.
    fn console_views(&self, _user: i64) -> BoxFut<'_, Vec<ConsoleView>> {
        Box::pin(async { vec![] })
    }
    /// A console's cores, and which its games use.
    fn core_choices<'a>(&'a self, _console: &'a str) -> BoxFut<'a, CoreChoices> {
        Box::pin(async { CoreChoices::default() })
    }
    /// How far a core's download has got (bytes got, bytes in all; 0 for not known), when one is under way.
    fn install_progress(&self, _core: &str) -> Option<(i64, i64)> {
        None
    }
    /// The standalone emulators the server can install, and what each is doing.
    fn emulator_catalog(&self) -> BoxFut<'_, Result<Vec<EmulatorEntry>, String>> {
        Box::pin(async { Ok(vec![]) })
    }
    /// The performance profile rows (`wittyplay.performance`).
    fn performance_rows(&self) -> BoxFut<'_, Vec<Row>> {
        Box::pin(async { vec![] })
    }
    /// The resolution setting for a console's games ("" for the default).
    fn resolution_for<'a>(&'a self, _console: &'a str) -> BoxFut<'a, String> {
        Box::pin(async { String::new() })
    }
}

/// What the library group answers.
pub trait LibraryHooks: Send + Sync {
    /// The scans going on now, that this person may open, as far as each has got.
    fn finding_games(&self, _user: i64) -> BoxFut<'_, Vec<GamesFinding>> {
        Box::pin(async { vec![] })
    }
    /// How far refreshing a library's game details has got; `None` when it holds no games.
    fn refresh_state<'a>(&'a self, _library: &'a str) -> BoxFut<'a, Option<RefreshState>> {
        Box::pin(async { None })
    }
    /// What one game's details refresh is doing, in words, when WittyPlay knows the game.
    fn game_refresh_words(&self, _item: i64) -> BoxFut<'_, Option<String>> {
        Box::pin(async { None })
    }
    /// An administrator opted in to console photos.
    fn console_photos_on(&self) -> BoxFut<'_, bool> {
        Box::pin(async { false })
    }
    /// The Wikidata source is switched on.
    fn wikidata_on(&self) -> BoxFut<'_, bool> {
        Box::pin(async { true })
    }
    /// A game's achievements (the library's worker holds the key and takes the checksum).
    fn achievements<'a>(&'a self, _game: &'a crate::gameitem::Game) -> BoxFut<'a, AchievementsAnswer> {
        Box::pin(async {
            AchievementsAnswer::without_game(
                "nokey",
                "To see this game's achievements, an administrator can add a RetroAchievements Web API key in WittyPlay's settings, Game details.",
            )
        })
    }
    /// One of the game's own achievement pictures (a valid name, asked of that game only).
    fn achievement_badge<'a>(&'a self, _game: &'a crate::gameitem::Game, _badge: &'a str) -> BoxFut<'a, Option<Vec<u8>>> {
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

/// A row of a source: the one shape every card reads (`id`, `kind`, `title`, ...).
pub type Row = BTreeMap<String, serde_json::Value>;

/// A console's era and how many players its games take.
#[derive(Debug, Clone, Default)]
pub struct ConsoleTraits {
    /// `first`, `8-bit`, `16-bit`, `early-3d`, `disc` or `pocket`; "" for none.
    pub era: String,
    /// Players at once; 0 when not known.
    pub ports: i64,
}

/// A name and its id.
#[derive(Debug, Clone, Default)]
pub struct Named {
    /// Its id.
    pub id: String,
    /// What it's called.
    pub name: String,
}

/// One file a console may want.
#[derive(Debug, Clone, Default)]
pub struct BiosFile {
    /// Its name.
    pub file: String,
    /// What it is for.
    pub for_: String,
    /// The console can't play without it.
    pub required: bool,
}

/// A console as the Cores and emulators page sees it.
#[derive(Debug, Clone, Default)]
pub struct ConsoleView {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its short name.
    pub short: String,
    /// Its games play here.
    pub ready: bool,
    /// Drawn by the processor.
    pub software: bool,
    /// Why not: `gpu`, `unavailable`, `emulator` or "".
    pub reason: String,
    /// Words to go with it.
    pub message: String,
    /// Why its games can't play yet.
    pub unavailable: String,
    /// A BIOS file that blocks it.
    pub blocked: String,
    /// A BIOS file it lacks.
    pub bios_missing: String,
    /// Cores installed for it.
    pub installed: Vec<Named>,
    /// The core it plays on by default.
    pub default_core: String,
    /// Standalone emulators for it.
    pub emulators: Vec<Named>,
    /// The standalone emulator it plays on.
    pub standalone: String,
    /// How many games it has.
    pub total_games: i64,
    /// Ids of every core listed for it.
    pub cores: Vec<String>,
    /// Its BIOS files.
    pub bios: Vec<BiosFile>,
    /// Those found.
    pub bios_found: Vec<String>,
    /// Ids of the cores it lists itself.
    pub listed_cores: Vec<String>,
}

/// One core of a console's.
#[derive(Debug, Clone, Default)]
pub struct CoreChoice {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// It's here.
    pub installed: bool,
    /// Where it came from: `installed`, `retroarch`, `custom` or "".
    pub source: String,
    /// What it is.
    pub about: String,
    /// Its licence.
    pub license: String,
    /// The one to pick.
    pub recommended: bool,
    /// A BIOS file it needs and doesn't have, by name.
    pub bios_missing: Option<String>,
    /// The server can't run it (no build for this machine).
    pub not_for_here: bool,
    /// It needs a graphics card this server lacks.
    pub needs_gpu: bool,
    /// An administrator may install it now (its licence is accepted in the row).
    pub can_install: bool,
}

/// A console's cores.
#[derive(Debug, Clone, Default)]
pub struct CoreChoices {
    /// Each core.
    pub choices: Vec<CoreChoice>,
    /// The core its games use now.
    pub effective: String,
    /// The core an administrator chose; "" for automatic.
    pub choice: String,
    /// There are prebuilt cores for this platform.
    pub can_download: bool,
}

/// A download or install of a standalone emulator.
#[derive(Debug, Clone, Default)]
pub struct EmulatorJob {
    /// `running`, `failed` or another.
    pub state: String,
    /// Bytes got.
    pub got: i64,
    /// Bytes in all.
    pub total: i64,
    /// `downloading`, or later work.
    pub phase: String,
    /// What went wrong.
    pub error: String,
}

/// A standalone emulator the server can install.
#[derive(Debug, Clone, Default)]
pub struct EmulatorEntry {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The consoles it plays, by id.
    pub systems: Vec<String>,
    /// Its licence.
    pub license: String,
    /// Firmware files it lists.
    pub bios_total: i64,
    /// Those found.
    pub bios_present: i64,
    /// Not finished.
    pub experimental: bool,
    /// What its install is doing.
    pub job: Option<EmulatorJob>,
    /// The version installed.
    pub installed: Option<String>,
    /// A newer version exists.
    pub update_available: bool,
    /// The newest version.
    pub version: String,
    /// The server may download it.
    pub installable: bool,
    /// Never downloaded: where to get it.
    pub manual: Option<String>,
    /// Why it can't be installed here.
    pub why: String,
    /// Why an installed one can't be used.
    pub why_not: String,
    /// Size of the download.
    pub download_bytes: i64,
}

/// A games library being scanned now, as far as it has got.
#[derive(Debug, Clone, Default)]
pub struct GamesFinding {
    /// The library.
    pub library: String,
    /// Its name.
    pub name: String,
    /// Games found so far.
    pub found: i64,
    /// Of each console.
    pub consoles: BTreeMap<String, i64>,
}

/// How far refreshing a library's game details has got.
#[derive(Debug, Clone, Default)]
pub struct RefreshState {
    /// How many games it holds.
    pub games: i64,
    /// What it's doing, in a few words.
    pub words: String,
}

struct Nothing;
impl CoreHooks for Nothing {}
impl LibraryHooks for Nothing {}

/// The hooks the app holds. Each group puts its own in when it starts.
pub struct Hooks {
    /// Cores and consoles.
    pub cores: Arc<dyn CoreHooks>,
    /// Library and metadata.
    pub library: Arc<dyn LibraryHooks>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self { cores: Arc::new(Nothing), library: Arc::new(Nothing) }
    }
}
