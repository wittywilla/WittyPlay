// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How the server runs games: [`Config`], and what one game starts with: [`Options`].

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use wittyplay_ipc as ipc;

/// Config is how the server runs games.
#[derive(Clone)]
pub struct Config {
    /// Who starts the game runner, each time in a closed room of its own; `None` when nobody can.
    pub rooms: Option<Arc<dyn crate::room::Rooms>>,
    /// Extra arguments, before the ones added here.
    pub runner_args: Vec<String>,
    /// The FFmpeg program (a path the module host's tools list gave).
    pub ffmpeg: String,
    /// Hardware encoders known to work here and switched on, best first.
    pub hw_encoders: Vec<String>,
    /// Hardware encoders known to work here at all, best first.
    pub gpu_encoders: Vec<String>,
    /// FFmpeg was built with this encoder.
    pub have_encoder: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    /// How many games run at once; 0 means 2.
    pub max_sessions: usize,
    /// Games drawn on the graphics card at once; 0 means 2.
    pub max_gpu: usize,
    /// A game's memory in megabytes; 0 means 2048.
    pub memory_mb: i64,
    /// The same for a game with a graphics driver loaded; 0 means 8192.
    pub gpu_memory_mb: i64,
    /// Frames from a graphics card converted for the encoder there (the runner's `-nv12`): a third
    /// of the bytes come back, and the processor converts nothing.
    pub frames_on_card: bool,
    /// The UDP ports WebRTC may use, first and last: what the host granted (`grants.ports`). `None`
    /// lets the system choose. A fixed port is what a firewall or a container needs.
    pub udp_ports: Option<(u16, u16)>,
    /// The public addresses WebRTC is offered at; what NAT needs.
    pub public_ips: Vec<String>,
    /// STUN servers (`stun:host:port`) used to find the public address.
    pub stun: Vec<String>,
    /// Keeps WebRTC to this machine's loopback address, for testing where a wider address would
    /// stop to ask a firewall.
    pub loopback_only: bool,
    /// Says whether this runs in a container on its own network; `None` finds out.
    pub behind_bridge: Option<bool>,
    /// How often a watched game's frame rate and encoding time are logged.
    pub stats_every: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            rooms: None,
            runner_args: Vec::new(),
            ffmpeg: String::new(),
            hw_encoders: Vec::new(),
            gpu_encoders: Vec::new(),
            have_encoder: Arc::new(|_| true),
            max_sessions: 0,
            max_gpu: 0,
            memory_mb: 0,
            gpu_memory_mb: 0,
            frames_on_card: false,
            udp_ports: None,
            public_ips: Vec::new(),
            stun: Vec::new(),
            loopback_only: false,
            behind_bridge: None,
            stats_every: Duration::from_secs(30),
        }
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("rooms", &self.rooms.is_some()).field("ffmpeg", &self.ffmpeg).finish_non_exhaustive()
    }
}

/// CoreChoice is a core and the settings it starts with.
#[derive(Debug, Clone, Default)]
pub struct CoreChoice {
    /// A shared library path.
    pub core: String,
    /// The core draws with a graphics card.
    pub gpu: bool,
    /// What it starts with.
    pub options: BTreeMap<String, String>,
    /// What this core asks of its runner.
    pub runner_args: Vec<String>,
    /// The core's name.
    pub core_id: String,
}

/// The file of a library item a game is played from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFile {
    /// The item's id.
    pub item: String,
    /// The index of the file in the item.
    pub file: i64,
    /// The file itself: the grant is only for this one.
    pub path: String,
}

/// A running game's things to tell the module.
pub type CoreOptionsFn = Arc<dyn Fn(&str, &[ipc::CoreOption]) + Send + Sync>;

/// Options start one game.
#[derive(Clone, Default)]
pub struct Options {
    /// The account that plays.
    pub user_id: i64,
    /// The game's id in the library.
    pub item_id: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// A shared library path, or `ipc::TEST_CORE`.
    pub core: String,
    /// The game file: in the module's data folder, or the library file [`Options::source`] names.
    pub rom: String,
    /// Which file of the library `rom` is, when it is one.
    pub source: Option<ItemFile>,
    /// The other files of that item the room is given: what a sheet names, lying beside it.
    pub source_beside: Vec<ItemFile>,
    /// For a core an administrator added, the SHA-256 it was approved with; empty for a core of
    /// `native.json`.
    pub core_sha256: String,
    /// The shared system folder.
    pub system_dir: String,
    /// This account's folder for this game.
    pub save_dir: String,
    /// Continue from `auto.state`.
    pub resume: bool,
    /// `""` (auto), `low` or `high`.
    pub quality: String,
    /// The core draws with a graphics card.
    pub gpu: bool,
    /// Extra arguments for this game's runner.
    pub runner_args: Vec<String>,
    /// The core's name, for working out its starting options again.
    pub core_id: String,
    /// The core's options.
    pub core_options: BTreeMap<String, String>,
    /// The kind of controller to plug in, by words in its name.
    pub prefer_devices: Vec<String>,
    /// Support files of its own, if it has any.
    pub core_assets: String,
    /// How long it may take to load, when it's more than a game usually gets.
    pub load_limit: Option<Duration>,
    /// Runs when the session has ended.
    pub cleanup: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Cores to try, in order, if this game won't load on `core`. Dumps that one core refuses often
    /// play on another, and nobody should have to know.
    pub fallbacks: Vec<CoreChoice>,
    /// How the game runs from the first frame.
    pub control: Option<ipc::Control>,
    /// Given to the core before the first frame.
    pub cheats: Vec<ipc::Cheat>,
    /// The fastest it may be made to run; 0 means normal speed only.
    pub max_speed: f64,
    /// Leaving doesn't write the resume state.
    pub no_auto_save: bool,
    /// Started with defaults; settings aren't applied while it runs.
    pub safe_mode: bool,
    /// Things to tell whoever started it.
    pub notices: Vec<String>,
    /// A core has said what it offers.
    pub on_core_options: Option<CoreOptionsFn>,
    /// Draw numbers into each picture, for measuring.
    pub stamp: bool,
    pub(crate) fixed_options: BTreeMap<String, String>,
    /// Nothing here can draw this game, and this says why. It isn't started.
    pub(crate) no_picture: String,
    pub(crate) keep: Option<Arc<crate::session::KeptCleanup>>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options").field("title", &self.title).field("core", &self.core).finish_non_exhaustive()
    }
}
