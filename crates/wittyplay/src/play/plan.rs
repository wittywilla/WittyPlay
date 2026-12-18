// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a game starts with here, and who decides it. Which core plays a console, whether this server can draw it,
//! which BIOS it needs and what a person's settings say are decided by the consoles and cores part of the module
//! (Go's api/decide.go `PlanGame`, `PlanOnly`, `CoreStartFailed`, `StartRefusal` and api/options.go
//! `applyGameSettings`). The routes that start a game ask a [`Planner`] for it, so that part can be put in without
//! the routes changing; until then the planner built in plays the test console only and answers every other
//! console with the words for "no core installed".

use super::game::GameItem;
use crate::app::App;
use crate::web::Who;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;
use witty::host::HostClient;
use wittyplay_core::consoles::{Console, TEST_CONSOLE, by_id};
use wittyplay_stream::{CoreChoice, Options};

/// Why a game can't start or be got ready here: the status and the JSON answer
/// (`{"error": "...", and needBios, needCore, reason gpu and the like}`).
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// The HTTP status.
    pub status: u16,
    /// The JSON answer.
    pub body: Value,
}

impl Refusal {
    /// A refusal with words only.
    pub fn say(status: u16, words: impl Into<String>) -> Self {
        Self { status, body: json!({"error": words.into()}) }
    }

    /// The route's answer.
    pub fn answer(self) -> (u16, Value) {
        (self.status, self.body)
    }
}

/// What a game starts with here (Go's `Plan`). Put into [`Options`] by [`Plan::fill`].
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The console.
    pub console: Console,
    /// The core's library, or the test core.
    pub core_path: String,
    /// The core's name; `test` for the test console.
    pub core_id: String,
    /// It draws on the graphics card.
    pub gpu: bool,
    /// It draws on a graphics card this server hasn't got or draws wrongly on, so the processor draws it:
    /// `cpu_options` go over every other option, whoever chose them.
    pub software: bool,
    /// What the processor needs to draw it.
    pub cpu_options: BTreeMap<String, String>,
    /// Things to tell whoever started it.
    pub notices: Vec<String>,
    /// What the core asks of its runner.
    pub runner_args: Vec<String>,
    /// The core's options.
    pub core_options: BTreeMap<String, String>,
    /// The console's other cores, tried in turn if the game won't load on this one.
    pub fallbacks: Vec<CoreChoice>,
    /// The shared system folder.
    pub system_dir: std::path::PathBuf,
    /// A custom core's assets.
    pub core_assets: String,
    /// Longer to load: a virus scanner may look again at a file that has only just moved here.
    pub load_limit: Option<Duration>,
    /// The core is one an administrator put there.
    pub custom_core: bool,
}

impl Plan {
    /// Puts the plan into the options a game starts with (all that [`Options`] takes of it).
    pub fn fill(&self, o: &mut Options) {
        o.console = self.console.id.clone();
        o.core = self.core_path.clone();
        o.core_id = self.core_id.clone();
        o.gpu = self.gpu;
        o.runner_args = self.runner_args.clone();
        o.core_options = self.core_options.clone();
        o.fallbacks = self.fallbacks.clone();
        o.system_dir = self.system_dir.to_string_lossy().into_owned();
        o.core_assets = self.core_assets.clone();
        o.load_limit = self.load_limit;
        o.notices.extend(self.notices.iter().cloned());
    }
}

/// A boxed future, so that a planner can be held as an object.
pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Decides what a game starts with. See the module's words.
pub trait Planner: Send + Sync {
    /// Decides for a game, or says why it can't play (Go's `PlanGame`).
    fn plan<'a>(&'a self, app: &'a App, host: &'a HostClient, who: &'a Who, game: &'a GameItem) -> Boxed<'a, Result<Plan, Refusal>>;

    /// Sets the manager up from the settings, before a game starts (Go's `Configure`).
    fn configure<'a>(&'a self, _app: &'a App, _host: &'a HostClient) -> Boxed<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    /// Changes the plan for what the game's file turns out to be (Go's Satellaview and libdragon cases, which
    /// only play on a core of their own): `Err` says why not.
    fn adjust<'a>(&'a self, _app: &'a App, _plan: &'a mut Plan, _rom: &'a Path) -> Boxed<'a, Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }

    /// Lays a person's settings, cheats and patches over the options (Go's `applyGameSettings`).
    fn settings<'a>(
        &'a self,
        _app: &'a App,
        _host: &'a HostClient,
        _who: &'a Who,
        _game: &'a GameItem,
        _opts: &'a mut Options,
        _safe_mode: bool,
    ) -> Boxed<'a, ()> {
        Box::pin(async {})
    }

    /// A game failed to start: recorded against the core, so that one console that can't run here never takes
    /// every other game off the server with it. The answer, when the failure is one a person is told of in
    /// words of its own (Go's `CoreStartFailed` and `StartRefusal`).
    fn start_failed<'a>(&'a self, _app: &'a App, _plan: &'a Plan, _game: &'a GameItem, _err: &'a str) -> Boxed<'a, Option<Refusal>> {
        Box::pin(async { None })
    }
}

/// The planner built in: the test console, and the words for "no core" for every other.
pub struct BuiltIn;

impl Planner for BuiltIn {
    fn plan<'a>(&'a self, app: &'a App, _host: &'a HostClient, _who: &'a Who, game: &'a GameItem) -> Boxed<'a, Result<Plan, Refusal>> {
        Box::pin(async move {
            let Some(console) = by_id(&game.console) else { return Err(Refusal::say(404, "not found")) };
            if console.id != TEST_CONSOLE {
                return Err(Refusal { status: 409, body: no_core_body(&console) });
            }
            let system_dir =
                app.data_dir().map(|d| d.join("system")).map_err(|_| Refusal::say(503, "WittyPlay's data folder isn't available"))?;
            Ok(Plan { console, core_path: wittyplay_ipc::TEST_CORE.into(), core_id: "test".into(), system_dir, ..Plan::default() })
        })
    }
}

/// The answer when nothing installed plays a console's game: a console that cores play needs one installed
/// (`needCore`); one that only a standalone emulator plays has no core to install and says what it does need
/// (`needEmulator`).
pub fn no_core_body(c: &Console) -> Value {
    if c.cores.is_empty() {
        return json!({"error": format!("{} games play on a standalone emulator. Install one in Settings, Consoles & cores.", c.name), "needEmulator": true, "console": c.id});
    }
    json!({"error": format!("No core is installed for {}.", c.name), "needCore": true, "console": c.id})
}
