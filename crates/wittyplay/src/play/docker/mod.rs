// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Standalone emulators: desktop programs run in a container, in the local sandbox, or on this machine's own
//! desktop, and shown to the person like any other game (Go's rpc/docker*.go).
//!
//! - [`Docker`] is the backend: its settings, the runtime it uses, the sessions running, the installs under way.
//! - [`host`] starts an emulator for one person (command line, firmware, controllers).
//! - [`schema`] is what an emulator's settings are.
//! - [`catalog`] is the list as it stands on this machine, and what can play a console's games.
//! - [`launch`] starts one and watches it until it ends.

pub mod catalog;
pub mod host;
pub mod launch;
pub mod schema;
pub mod status;

use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use wittyplay_docker::{KasmProxy, Lifecycle, RUNTIME_HOST, RUNTIME_LOCAL, Runtime, Settings, Status};
use wittyplay_emulators::{Cancel, Emulator, Fetcher, Installed, Installer, Progress, Store};
use wittyplay_stream::Manager;

/// A way to reach Docker, for the runtime that isn't this machine's own: [`engine`], or a test's own.
pub type Connect = Arc<dyn Fn() -> Result<Arc<dyn Runtime>, wittyplay_docker::Error> + Send + Sync>;

/// The daemon `DOCKER_HOST` names, or the system's default socket. Nothing is reached until an administrator has turned
/// the backend on. A test of the crate has none unless it gives one, so it never finds this machine's daemon.
fn engine() -> Option<Connect> {
    if cfg!(test) {
        return None;
    }
    Some(Arc::new(|| wittyplay_docker::engine::Engine::connect().map(|e| Arc::new(e) as Arc<dyn Runtime>)))
}

/// The downloader the installer uses, which can be replaced (for tests, and when the host's egress is known).
struct Swap(std::sync::RwLock<Arc<dyn Fetcher>>);

impl Fetcher for Swap {
    fn get(&self, req: &wittyplay_emulators::FetchRequest) -> wittyplay_emulators::Result<wittyplay_emulators::FetchResponse> {
        let f = self.0.read().unwrap_or_else(PoisonError::into_inner).clone();
        f.get(req)
    }
}

/// What the machine the runtime is on lacks, in words.
pub type Missing = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// The words for turning the backend on.
pub const OFF: &str = "standalone emulators are off; an administrator can turn them on in Settings, Standalone emulators";
/// There's no emulator of that name.
pub const NO_EMULATOR: &str = "there's no such emulator in the list";

/// A game nobody is connected to stops after this long.
pub const UNWATCHED_LIMIT: Duration = Duration::from_secs(120);

/// One install, as the page shows it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Job {
    /// The emulator's id.
    pub id: String,
    /// `running`, `done`, `failed` or `cancelled`.
    pub state: String,
    /// What it is doing.
    pub phase: String,
    /// Bytes so far.
    pub got: i64,
    /// Bytes in all; -1 when not known.
    pub total: i64,
    /// Bytes an earlier try had kept.
    #[serde(skip_serializing_if = "is_zero")]
    pub resumed: i64,
    /// Why it failed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// What it made, once done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<Installed>,
    /// When it began, RFC 3339.
    pub started: String,
    #[serde(skip)]
    pub(crate) cancel: Cancel,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// What the backend knows, shared with the installer's progress callback.
pub(crate) struct State {
    pub settings: Settings,
    pub rt: Option<(String, Arc<dyn Runtime>)>,
    pub lc: Option<Arc<Lifecycle>>,
    /// The last answer from a runtime that was there.
    pub machine: Status,
    /// The server's BIOS folder, once it has said.
    pub system_dir: String,
    pub jobs: HashMap<String, Job>,
    pub sessions: HashMap<String, Arc<launch::Session>>,
}

/// Standalone emulators on this server.
pub struct Docker {
    pub(crate) data_dir: Option<PathBuf>,
    pub(crate) connect: Mutex<Option<Connect>>,
    pub(crate) mgr: Manager,
    /// The KasmVNC proxy: a desktop's address and its way in.
    pub proxy: KasmProxy,
    /// Installs the emulators, when the module has a folder of its own.
    pub inst: Option<Arc<Installer>>,
    /// Each emulator's settings, by who set them.
    pub store: Store,
    /// This machine's own sandbox.
    local: Mutex<(Arc<dyn Runtime>, Missing)>,
    /// This machine's own desktop, where there is one.
    pub(crate) desktop: Option<launch::Desktop>,
    pub(crate) st: Arc<Mutex<State>>,
    pub(crate) run: CancellationToken,
    #[cfg(test)]
    fetch: Arc<Swap>,
}

/// Makes the backend.
pub struct Make {
    /// The module's folder, if it has one.
    pub data_dir: Option<PathBuf>,
    /// The stream manager games' relays are made by.
    pub mgr: Manager,
    /// How downloads are fetched (through the server's egress).
    pub fetcher: Arc<dyn Fetcher>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Docker {
    /// The backend, with what was saved: the settings, the emulators the administrator added, the manual file.
    pub fn new(m: Make) -> Arc<Docker> {
        let data_dir = m.data_dir;
        let st = Arc::new(Mutex::new(State {
            settings: Settings::default(),
            rt: None,
            lc: None,
            machine: Status::default(),
            system_dir: String::new(),
            jobs: HashMap::new(),
            sessions: HashMap::new(),
        }));
        let store = Store::new(data_dir.as_ref().map(|d| d.join("docker").join("emulator-settings.json")));
        let fetch = Arc::new(Swap(std::sync::RwLock::new(m.fetcher.clone())));
        let inst = data_dir.as_ref().map(|d| {
            let mut i = Installer::with_fetcher(d, fetch.clone());
            let jobs = st.clone();
            i.on_progress = Some(Box::new(move |id: &str, p: &Progress| {
                if let Some(j) = lock(&jobs).jobs.get_mut(id).filter(|j| j.state == "running") {
                    j.phase = p.phase.to_string();
                    (j.got, j.total, j.resumed) = (p.got, p.total, p.resumed);
                }
            }));
            let platform = st.clone();
            i.platform = Some(Box::new(move || platform_of(&lock(&platform))));
            Arc::new(i)
        });
        let local_dir = data_dir.as_ref().map_or_else(|| std::env::temp_dir().join("wittyplay-local"), |d| d.join("docker").join("local"));
        let local = Arc::new(wittyplay_local::Local::new(local_dir));
        let local_missing: Missing = {
            let l = local.clone();
            Arc::new(move || l.missing())
        };
        let desktop = launch::Desktop::new(data_dir.as_deref(), &m.mgr);
        let me = Docker {
            data_dir: data_dir.clone(),
            connect: Mutex::new(engine()),
            mgr: m.mgr,
            proxy: KasmProxy::default(),
            inst,
            store,
            local: Mutex::new((local, local_missing)),
            desktop,
            st,
            run: CancellationToken::new(),
            #[cfg(test)]
            fetch,
        };
        if let Some(d) = &data_dir {
            match Settings::load(&d.join("docker").join("settings.json")) {
                Ok(s) => lock(&me.st).settings = s,
                Err(e) => {
                    tracing::warn!(cat = "emulators", err = %e, "docker: the saved settings are unreadable; standalone emulators stay off")
                }
            }
            if let Some(inst) = &me.inst {
                let goos = platform_of(&lock(&me.st)).0;
                for e in inst.load_manual_file(&goos) {
                    tracing::warn!(cat = "emulators", file = %inst.manual_file().display(), err = %e, "docker: an emulator named in manual.json wasn't added");
                }
            }
            // The list of own programs is the process's, not this backend's (`find` and `for_system` are free
            // functions): a file with none in it, or no file, says nothing, and must not wipe what another
            // backend in this process, or the administrator's last save, has already put there.
            match wittyplay_emulators::load_own(&d.join("docker").join("own.json")) {
                Ok(own) if !own.is_empty() => wittyplay_emulators::set_own(&own),
                Ok(_) => {}
                Err(e) => tracing::warn!(cat = "emulators", err = %e, "docker: your own emulator programs couldn't be read"),
            }
        }
        Arc::new(me)
    }

    /// This machine's own sandbox, and what it lacks.
    pub fn local(&self) -> (Arc<dyn Runtime>, Missing) {
        lock(&self.local).clone()
    }

    /// Replaces this machine's own sandbox (for tests, which only exercise it on Unix).
    #[cfg(all(test, unix))]
    pub fn set_local(&self, rt: Arc<dyn Runtime>, missing: Missing) {
        *lock(&self.local) = (rt, missing);
    }

    /// Replaces how downloads are fetched.
    #[cfg(test)]
    pub fn set_fetcher(&self, f: Arc<dyn Fetcher>) {
        *self.fetch.0.write().unwrap_or_else(PoisonError::into_inner) = f;
    }

    /// Says how to reach Docker.
    #[cfg(test)]
    pub fn set_connect(&self, c: Connect) {
        *lock(&self.connect) = Some(c);
    }

    /// Where the module keeps what it saves for the backend.
    pub fn data_dir(&self) -> Option<&std::path::Path> {
        self.data_dir.as_deref()
    }

    pub(crate) fn settings_path(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("docker").join("settings.json"))
    }

    pub(crate) fn own_path(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("docker").join("own.json"))
    }

    /// The settings now.
    pub fn settings(&self) -> Settings {
        lock(&self.st).settings.clone()
    }

    /// The system and processor emulators are downloaded for: this machine's own where they run on its desktop,
    /// else what the runtime said it is, else Linux.
    pub fn platform(&self) -> (String, String) {
        platform_of(&lock(&self.st))
    }

    /// Notes the server's BIOS folder, when it says (an absolute path).
    pub fn note_system_dir(&self, dir: &str) {
        if dir.is_empty() || !std::path::Path::new(dir).is_absolute() {
            return;
        }
        lock(&self.st).system_dir = wittyplay_docker::clean_path(dir);
    }

    pub(crate) fn system_dir(&self) -> String {
        lock(&self.st).system_dir.clone()
    }

    /// The runtime for the saved settings, and what it says it is. The error says why it isn't there.
    pub async fn runtime(&self) -> Result<(Arc<dyn Runtime>, Status), Box<(Status, wittyplay_docker::Error)>> {
        let (enabled, kind, held) = {
            let g = lock(&self.st);
            let held = g.rt.as_ref().filter(|(k, _)| *k == g.settings.runtime).map(|(_, r)| r.clone());
            (g.settings.enabled, g.settings.runtime.clone(), held)
        };
        if !enabled {
            return Err(Box::new((
                Status { error: "standalone emulators are off".into(), ..Default::default() },
                wittyplay_docker::Error::msg(OFF),
            )));
        }
        let rt = match held {
            Some(r) => r,
            None => {
                let r: Arc<dyn Runtime> = match kind.as_str() {
                    RUNTIME_LOCAL => self.local().0,
                    RUNTIME_HOST => match &self.desktop {
                        Some(d) => d.rt.clone(),
                        None => {
                            let st = Status { error: wittyplay_docker::Error::Unavailable.to_string(), ..Default::default() };
                            return Err(Box::new((st, wittyplay_docker::Error::Unavailable)));
                        }
                    },
                    _ => {
                        let connect = lock(&self.connect).clone();
                        match connect.map(|c| c()) {
                            Some(Ok(r)) => r,
                            other => {
                                let msg = match other {
                                    Some(Err(e)) => e.to_string(),
                                    _ => wittyplay_docker::Error::Unavailable.to_string(),
                                };
                                return Err(Box::new((Status { error: msg, ..Default::default() }, wittyplay_docker::Error::Unavailable)));
                            }
                        }
                    }
                };
                let mut g = lock(&self.st);
                if g.rt.as_ref().is_none_or(|(k, _)| *k != kind) {
                    g.rt = Some((kind.clone(), r));
                }
                g.rt.as_ref().map(|(_, r)| r.clone()).unwrap_or_else(|| self.local().0)
            }
        };
        let st = tokio::time::timeout(Duration::from_secs(5), rt.available())
            .await
            .unwrap_or_else(|_| Status { error: "it didn't answer in time".into(), ..Default::default() });
        if !st.available {
            return Err(Box::new((st, wittyplay_docker::Error::Unavailable)));
        }
        lock(&self.st).machine = st.clone();
        Ok((rt, st))
    }

    /// The lifecycle that runs the containers on `rt`, made with the settings' limits when there isn't one yet.
    pub(crate) fn lifecycle(&self, rt: &Arc<dyn Runtime>) -> Arc<Lifecycle> {
        let mut g = lock(&self.st);
        if let Some(lc) = &g.lc
            && Arc::ptr_eq(&lc.rt, rt)
        {
            return lc.clone();
        }
        let lc = Arc::new(g.settings.lifecycle(rt.clone()));
        lc.run(self.run.clone());
        g.lc = Some(lc.clone());
        lc
    }

    /// Removes the containers an earlier run left behind. Called once, when the module starts.
    pub async fn startup(&self) {
        match self.runtime().await {
            Err(b) => {
                let (st, e) = *b;
                if !is_off(&e) {
                    tracing::info!(cat = "emulators", err = %st.error, "docker: not reachable at startup; standalone emulators stay off");
                }
            }
            Ok((rt, _)) => {
                let (n, err) = self.lifecycle(&rt).sweep_orphans().await;
                match err {
                    Some(e) => tracing::warn!(cat = "emulators", removed = n, err = %e, "docker: removing containers left from before"),
                    None if n > 0 => tracing::info!(cat = "emulators", removed = n, "docker: removed containers left from before"),
                    None => {}
                }
            }
        }
    }

    /// How many standalone emulators are being played.
    pub fn count(&self) -> usize {
        lock(&self.st).sessions.len()
    }

    /// Stops every emulator, at the module's end.
    pub async fn stop_all(&self) {
        let lc = lock(&self.st).lc.clone();
        if let Some(lc) = lc {
            let _ = tokio::time::timeout(Duration::from_secs(60), lc.stop_all()).await;
        }
        self.run.cancel();
    }

    /// A session by its id.
    pub fn session(&self, id: &str) -> Option<Arc<launch::Session>> {
        lock(&self.st).sessions.get(id).cloned()
    }

    /// Looks now whether a game's emulator has closed by itself.
    pub async fn check(&self, id: &str) {
        let lc = lock(&self.st).lc.clone();
        if let Some(lc) = lc {
            lc.check(id).await;
        }
    }

    /// Notes someone playing, which holds off the idle limit.
    pub fn touch(&self, id: &str) {
        let lc = lock(&self.st).lc.clone();
        if let Some(lc) = lc {
            lc.touch(id);
        }
    }

    /// Stops one session.
    pub async fn stop(&self, id: &str) -> Result<(), wittyplay_docker::Error> {
        let lc = lock(&self.st).lc.clone();
        let (Some(lc), Some(_)) = (lc, self.session(id)) else { return Err(wittyplay_docker::Error::NoContainer) };
        lc.stop(id).await
    }

    /// The emulator's installed record, from the module's installs or, for an administrator's own program, from it.
    pub fn installed(&self, e: &Emulator) -> Option<Installed> {
        if e.own {
            return wittyplay_emulators::own_list().into_iter().find(|o| o.id == e.id).map(|o| o.installed());
        }
        self.inst.as_ref()?.get(&e.id)
    }

    /// Whether this machine has the emulator's own build for one person's settings folder.
    pub(crate) fn artifact_of(&self, e: &Emulator) -> Option<wittyplay_emulators::Artifact> {
        let inst = self.inst.as_ref()?;
        if e.own {
            return e.here().cloned();
        }
        if e.manual.is_some() {
            return e.manual_artifact(&self.platform().0);
        }
        inst.artifact(e).cloned()
    }

    /// The settings of an emulator, for one person: the common ones, the emulator's own, and what their files hold.
    pub fn person_schema(&self, e: &Emulator, user: i64) -> Vec<wittyplay_emulators::Setting> {
        let dir = self.artifact_of(e).map(|a| a.settings_dir().to_string()).unwrap_or_else(|| "config".into());
        schema::person_schema(e, user, self.data_dir.as_deref(), &dir)
    }
}

fn platform_of(g: &State) -> (String, String) {
    let s = &g.settings;
    if s.runtime == RUNTIME_HOST || (s.runtime == RUNTIME_LOCAL && std::env::consts::OS == "freebsd") {
        return (wittyplay_emulators::go_os().to_string(), wittyplay_emulators::go_arch().to_string());
    }
    if !g.machine.arch.is_empty() {
        return ("linux".into(), g.machine.arch.clone());
    }
    ("linux".into(), wittyplay_emulators::go_arch().to_string())
}

/// Says the error is the backend being off.
pub fn is_off(e: &wittyplay_docker::Error) -> bool {
    e.to_string() == OFF
}

pub use schema::keys_json;

#[cfg(test)]
mod tests;
