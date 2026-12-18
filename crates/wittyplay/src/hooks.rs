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

/// A friend.
#[derive(Debug, Clone, Default)]
pub struct Friend {
    /// The profile's number.
    pub id: i64,
    /// The name it goes by.
    pub name: String,
}

/// What a friend is doing.
#[derive(Debug, Clone, Default)]
pub struct Presence {
    /// `playing`, `online`, `away` or `offline`.
    pub state: String,
    /// With `playing`: the game's number.
    pub item: i64,
    /// Its title.
    pub game: String,
}

/// Someone in a seat of a game being played.
#[derive(Debug, Clone, Default)]
pub struct Holder {
    /// The profile.
    pub user: i64,
    /// Its name.
    pub name: String,
    /// The seat (the host is 0).
    pub seat: i64,
}

/// A game being played, as the rooms list sees it.
#[derive(Debug, Clone, Default)]
pub struct Table {
    /// The session.
    pub session: String,
    /// Its host.
    pub host: i64,
    /// The host's name.
    pub host_name: String,
    /// The game's number.
    pub game_item: i64,
    /// Its title.
    pub game_title: String,
    /// How many may play.
    pub game_players: i64,
    /// Open to friends.
    pub open: bool,
    /// Those in a seat.
    pub holders: Vec<Holder>,
    /// The code that lets anyone join (only the host is shown it).
    pub code: String,
    /// The device the host plays on.
    pub device: String,
}

/// An invite to a game being played.
#[derive(Debug, Clone, Default)]
pub struct Invite {
    /// Its id.
    pub id: String,
    /// Who sent it.
    pub from: i64,
    /// Their name.
    pub from_name: String,
    /// Who it is for.
    pub to: i64,
    /// The session.
    pub session: String,
    /// The game.
    pub item: i64,
    /// Its title.
    pub title: String,
}

/// One of a game's save slots.
#[derive(Debug, Clone, Default)]
pub struct SaveSlot {
    /// Its number.
    pub slot: i32,
    /// When it was saved.
    pub updated_at: i64,
    /// It has a picture.
    pub has_thumb: bool,
    /// The name the person gave it.
    pub name: String,
}

/// A kept screenshot.
#[derive(Debug, Clone, Default)]
pub struct Shot {
    /// Its file name.
    pub name: String,
    /// When it was taken (seconds).
    pub taken: i64,
}

/// What the play group answers: friends, rooms, invites and saves.
pub trait PlayHooks: Send + Sync {
    /// The profiles this one may see as friends, by name (empty for a guest).
    fn friends(&self, _user: i64, _profile: &str) -> BoxFut<'_, Vec<Friend>> {
        Box::pin(async { vec![] })
    }
    /// What each is doing, as far as each lets others know.
    fn presence<'a>(&'a self, _friends: &'a [i64]) -> BoxFut<'a, BTreeMap<i64, Presence>> {
        Box::pin(async { BTreeMap::new() })
    }
    /// What a profile lets its friends know: (shows what it plays, appears online). With no choice
    /// of its own both are yes, except for a guest.
    fn own_presence<'a>(&'a self, _user: i64, profile: &'a str) -> BoxFut<'a, (bool, bool)> {
        let yes = profile != "guest";
        Box::pin(async move { (yes, yes) })
    }
    /// The profiles an administrator let a Kids profile see and be seen by.
    fn kids_friends(&self, _kid: i64) -> BoxFut<'_, Vec<i64>> {
        Box::pin(async { vec![] })
    }
    /// The kind of each profile (`adult`, `kids`, `guest`), by number: the host's user list says
    /// none.
    fn profile_kinds(&self) -> BoxFut<'_, BTreeMap<i64, String>> {
        Box::pin(async { BTreeMap::new() })
    }
    /// Every game being played now, oldest first.
    fn tables(&self) -> Vec<Table> {
        vec![]
    }
    /// The invites this profile sent, still out.
    fn invites_from(&self, _user: i64) -> Vec<Invite> {
        vec![]
    }
    /// The invites this profile was sent, newest first.
    fn invites_to(&self, _user: i64) -> Vec<Invite> {
        vec![]
    }
    /// A game's saves in a profile's folder.
    fn saves(&self, _user: i64, _item: i64) -> Vec<SaveSlot> {
        vec![]
    }
    /// A game's kept screenshots, newest first.
    fn shots(&self, _user: i64, _item: i64) -> Vec<Shot> {
        vec![]
    }
}

struct Nothing;
impl PlayHooks for Nothing {}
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
    /// Play: friends, rooms, invites and saves.
    pub play: Arc<dyn PlayHooks>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self { running: Arc::new(Nothing), cores: Arc::new(Nothing), library: Arc::new(Nothing), play: Arc::new(Nothing) }
    }
}
