// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The app without a window or a page: WittyHost with WittyPlay inside it, the person's games
//! folders, and what a page keeps on this computer.

use crate::{config, library, paths};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use witty_api::{Problem, module::Person};
use witty_host::{Options, WittyHost};
use witty_manifest::Manifest;

/// What the app is started with.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The app's own folder: `config.json`, the host's data, and what pages keep.
    pub data: PathBuf,
    /// The module's folder, with `witty.json`, `api.json`, `settings.json`, `native.json` and `web/dist`.
    pub module_dir: PathBuf,
    /// The module's program.
    pub module_program: PathBuf,
    /// Where a page's saved files go.
    pub downloads: PathBuf,
}

/// Why the app couldn't start or change.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file or folder can't be used.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The module's manifest is wrong or missing.
    #[error("the module's folder isn't usable: {0}")]
    Module(String),
    /// WittyHost couldn't start.
    #[error("{0}")]
    Host(String),
    /// What the person chose can't be used.
    #[error("{0}")]
    Chosen(String),
}

impl From<Problem> for Error {
    fn from(p: Problem) -> Self {
        Self::Host(p.to_string())
    }
}

/// The app's core. It is shared: clones of the `Arc` are the same one.
pub struct Core {
    settings: Settings,
    manifest: Manifest,
    raw: Value,
    base: Options,
    extensions: BTreeSet<String>,
    host: Mutex<Option<WittyHost>>,
    config: Mutex<config::Config>,
    skipped: Mutex<Vec<library::Skipped>>,
    /// Held while the host starts or stops, as only one of those can go on.
    busy: tokio::sync::Mutex<()>,
    storage: Mutex<BTreeMap<String, BTreeMap<String, Value>>>,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core").field("data", &self.settings.data).finish_non_exhaustive()
    }
}

/// The one person: whoever uses this computer. There is no sign-in, and this profile is its owner.
pub fn owner() -> Person {
    Person { id: 1, name: "Owner".into(), admin: true, ..Default::default() }
}

/// Where a page's storage is kept.
const STORAGE_FILE: &str = "view-storage.json";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    /// Reads the module's manifest and the app's settings, and starts the host with the games of the
    /// person's folders. Call it inside the tokio runtime.
    pub async fn start(settings: Settings) -> Result<Arc<Self>, Error> {
        std::fs::create_dir_all(&settings.data)?;
        let checked = witty_manifest::check(&settings.module_dir, None);
        let (Some(manifest), routes) = (checked.manifest, checked.routes) else {
            let why = checked.found.iter().map(|d| d.message.clone()).collect::<Vec<_>>().join("; ");
            return Err(Error::Module(why));
        };
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(settings.module_dir.join(witty_manifest::FILE))?)
            .map_err(|e| Error::Module(e.to_string()))?;
        let extensions = raw["extends"]["scan"]["extensions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_lowercase)
            .collect();
        let commands =
            manifest.processes.keys().map(|n| (n.clone(), vec![settings.module_program.to_string_lossy().into_owned()])).collect();
        let base = Options::new(&settings.module_dir, manifest.clone(), routes, commands);
        let storage =
            std::fs::read_to_string(settings.data.join(STORAGE_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let core = Arc::new(Self {
            config: Mutex::new(config::Config::load(&settings.data)),
            settings,
            manifest,
            raw,
            base,
            extensions,
            host: Mutex::new(None),
            skipped: Mutex::new(Vec::new()),
            busy: tokio::sync::Mutex::new(()),
            storage: Mutex::new(storage),
        });
        core.launch().await?;
        Ok(core)
    }

    /// (Re)starts the host with the games of the chosen folders. The one that runs is stopped first.
    async fn launch(&self) -> Result<(), Error> {
        let _one = self.busy.lock().await;
        self.stop_host().await;
        let folders = lock(&self.config).paths();
        let extensions = self.extensions.clone();
        let mut scan =
            tokio::task::spawn_blocking(move || library::scan(&folders, &extensions)).await.map_err(|e| Error::Host(e.to_string()))?;
        *lock(&self.skipped) = std::mem::take(&mut scan.skipped);
        let mut o = library::apply(self.base.clone(), &mut scan);
        o.keep = Some(self.settings.data.join("host"));
        let host = WittyHost::start(o)?;
        *lock(&self.host) = Some(host);
        Ok(())
    }

    async fn stop_host(&self) {
        let old = lock(&self.host).take();
        if let Some(h) = old {
            h.stop().await;
        }
    }

    /// Stops the games, the module and the host, and waits until they have.
    pub async fn stop(&self) {
        let _one = self.busy.lock().await;
        self.stop_host().await;
    }

    /// The host that runs, when one does (not while it starts again).
    pub fn host(&self) -> Option<WittyHost> {
        lock(&self.host).clone()
    }

    /// The host, or a problem that says it is starting.
    pub fn running(&self) -> Result<WittyHost, Problem> {
        self.host().ok_or_else(|| Problem::new(503, "WM5004", "WittyPlay is starting", "the host starts again, so try in a moment"))
    }

    /// The module's manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The module's `witty.json` as it is written.
    pub fn raw(&self) -> &Value {
        &self.raw
    }

    /// The module's folder.
    pub fn module_dir(&self) -> &std::path::Path {
        &self.settings.module_dir
    }

    /// The app's settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The folders the person chose.
    pub fn folders(&self) -> Vec<String> {
        lock(&self.config).folders.clone()
    }

    /// Whether the person hasn't chosen a games folder yet.
    pub fn first_run(&self) -> bool {
        lock(&self.config).first_run()
    }

    /// Chooses the games folders: checks them, keeps them, and starts the host again with their games.
    pub async fn set_folders(&self, chosen: &[String]) -> Result<(), Error> {
        let folders = config::clean(chosen).map_err(Error::Chosen)?;
        let c = config::Config { folders };
        c.save(&self.settings.data)?;
        *lock(&self.config) = c;
        self.launch().await
    }

    /// What the page needs to begin.
    pub fn state(&self) -> Value {
        let players = self.raw["extends"]["players"].as_array().cloned().unwrap_or_default();
        let player = players
            .iter()
            .find(|p| p["mediaKinds"].as_array().is_some_and(|k| k.iter().any(|k| k == "game")))
            .and_then(|p| p["view"].as_str())
            .unwrap_or("player");
        json!({
            "module": self.manifest.id,
            "version": self.raw["version"],
            "folders": self.folders(),
            "firstRun": self.first_run(),
            "skipped": *lock(&self.skipped),
            "owner": { "id": owner().id, "name": owner().name, "admin": true },
            "platform": platform(),
            "startView": "world",
            "playerView": player,
            "views": self.manifest.views.keys().collect::<Vec<_>>(),
            "features": self.raw["views"].as_object().map(|v| v.iter().map(|(k, v)| (k.clone(), v["features"].clone())).collect::<BTreeMap<_, _>>()),
        })
    }

    /// What a view keeps on this computer, by key.
    pub fn storage(&self, view: &str) -> BTreeMap<String, Value> {
        lock(&self.storage).get(view).cloned().unwrap_or_default()
    }

    /// Changes what a view keeps, and writes it down. `change` gets the view's values and says what
    /// is wrong when it refuses.
    pub fn keep<T>(&self, view: &str, change: impl FnOnce(&mut BTreeMap<String, Value>) -> Result<T, Problem>) -> Result<T, Problem> {
        let mut all = lock(&self.storage);
        let mine = all.entry(view.to_owned()).or_default();
        let out = change(mine)?;
        let text = serde_json::to_vec(&*all).map_err(|e| Problem::unreachable(e.to_string()))?;
        let tmp = self.settings.data.join(format!("{STORAGE_FILE}.tmp"));
        std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, self.settings.data.join(STORAGE_FILE)))
            .map_err(|e| Problem::unreachable(e.to_string()))?;
        Ok(out)
    }

    /// Whether the host and the module answer: the host says hello, and the module answers a route.
    /// Starts the module's program if it isn't running, as a person's first page would.
    pub async fn health(&self) -> Result<Value, Problem> {
        let host = self.running()?;
        let who = owner();
        let hello = host.client(Some(&who)).hello().await?;
        let route = axum::http::Request::builder()
            .method("GET")
            .uri("/games/consoles")
            .body(axum::body::Body::empty())
            .map_err(|e| Problem::mismatch(e.to_string()))?;
        let answer = host.request(Some(&who), route).await?;
        let status = answer.status().as_u16();
        let pid = host.processes().values().find_map(witty_hostkit::process::Process::pid);
        Ok(json!({ "host": serde_json::to_value(&hello).unwrap_or(Value::Null), "route": status, "module": pid }))
    }
}

/// The system, as a view names it.
pub fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// What the app is started with, from the arguments and the environment.
pub fn settings_from(
    data: Option<&str>,
    module_dir: Option<&str>,
    module_program: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
    exe: &std::path::Path,
    cwd: &std::path::Path,
) -> Result<Settings, Error> {
    let data = match data.filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            paths::data_dir(env).ok_or_else(|| Error::Chosen("there is no home folder to keep the app's data in; give --data".into()))?
        }
    };
    let module_dir = paths::module_dir(module_dir, exe, cwd)
        .ok_or_else(|| Error::Module("WittyPlay's folder (with witty.json) wasn't found; give --module-dir".into()))?;
    let module_program = paths::module_program(module_program, exe)
        .ok_or_else(|| Error::Module(format!("the program {} wasn't found beside the app; give --module", paths::MODULE_PROGRAM)))?;
    Ok(Settings { data, module_dir, module_program, downloads: paths::downloads_dir(env) })
}
