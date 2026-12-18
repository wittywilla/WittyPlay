// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the cores and consoles routes keep between requests (Go's `engine`): the cores on this
//! machine, custom cores being added, the graphics card check, the BIOS finder and the standalone
//! emulators' offers. One for each [`App`].

use crate::app::App;
use crate::bios::BiosFinder;
use crate::platforms::{GPU_PLATFORM_REASON, explain_missing_in, gpu_missing_from, in_container, plain_gpu_reason};
use crate::standalone::Offers;
use crate::web::Fail;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use witty::host::HostClient;
use wittyplay_cores::{Fetch, Manager, NativeVerify, default_extra};
use wittyplay_stream::gpu::GpuProbe;

/// How long a graphics card check that got no answer is left before something about to start a
/// game asks again. Settings asks whenever it's opened.
pub const GPU_ASK_AGAIN: Duration = Duration::from_secs(300);

/// Asks the runner about the card (`wittyplay_stream::gpu::probe_gpu`); tests stand in for it.
pub type ProbeFn = Arc<dyn Fn(&str, &Path) -> GpuProbe + Send + Sync>;

/// What a test (or a host that knows better) may set before the first route runs.
#[derive(Default, Clone)]
pub struct Options {
    /// The folder cores the host verified are in (`WITTY_NATIVE`); `<data>/cores` when unset.
    pub native: Option<PathBuf>,
    /// Folders where RetroArch and system packages keep cores; the usual ones when unset.
    pub extra: Option<Vec<PathBuf>>,
    /// Fetches addresses (cores to install, custom cores from an address). None: nothing is fetched.
    pub fetch: Option<Arc<dyn Fetch>>,
    /// The game runner's path, in place of looking for it.
    pub runner: Option<String>,
    /// The system the server runs on, by Go's name (`darwin`, `linux`, `windows`).
    pub host_os: Option<String>,
    /// The graphics card check.
    pub probe_gpu: Option<ProbeFn>,
    /// Where Linux keeps render nodes.
    pub dev_dri: Option<PathBuf>,
    /// Whether this runs in a container, when the files can't say.
    pub container: Option<bool>,
    /// Whether the machine's owner locks custom cores off (`WMS_GAMING_NO_CUSTOM_CORES=1`), when
    /// the environment isn't to say.
    pub custom_locked: Option<bool>,
    /// Whether cores are boxed in on this system, when the system isn't to say.
    pub sandboxed: Option<bool>,
    /// Whether the host lets this module run native code (capability `native.run`), when the host
    /// isn't to say.
    pub native_allowed: Option<bool>,
}

/// What is known about the graphics card.
#[derive(Default)]
pub struct GpuState {
    /// The last answer.
    pub gpu: GpuProbe,
    /// When it came in.
    pub at: Option<Instant>,
    /// A check is running now.
    pub checking: bool,
    /// A check found no card, which counts once a second check agrees.
    pub none_once: bool,
}

/// Hands a downloaded core to the host (`POST /v1/native/verify`) as the person who asked.
#[derive(Default)]
pub struct HostNative {
    host: Mutex<Option<HostClient>>,
    data: PathBuf,
}

impl HostNative {
    /// Says who the next install is for.
    pub fn set(&self, host: &HostClient) {
        *self.host.lock().unwrap_or_else(PoisonError::into_inner) = Some(host.clone());
    }
}

impl NativeVerify for HostNative {
    fn verify(&self, file: &Path) -> Result<PathBuf, String> {
        let host = self.host.lock().unwrap_or_else(PoisonError::into_inner).clone().ok_or("the host can't be asked right now")?;
        let rel = file.strip_prefix(&self.data).map_err(|_| "that file isn't in this module's data folder".to_string())?;
        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        let handle = tokio::runtime::Handle::try_current().map_err(|e| e.to_string())?;
        handle
            .block_on(host.verify_native(&witty::host::NativeFile { file: rel }))
            .map(|p| PathBuf::from(p.path))
            .map_err(|p| if p.detail.is_empty() { p.title } else { p.detail })
    }
}

/// What the routes keep, one for each [`App`].
pub struct Engine {
    /// The module's data folder.
    pub dir: PathBuf,
    /// The folder cores read BIOS files and their support files from.
    pub system: PathBuf,
    /// The cores on this machine.
    pub cores: Manager,
    /// The way into the host for a core download.
    pub native: Arc<HostNative>,
    /// The graphics card check.
    pub gpu: Mutex<GpuState>,
    /// The BIOS finder.
    pub bios: BiosFinder,
    /// The standalone emulators' offers.
    pub offers: Offers,
    /// The system the server runs on (`hostOS`); tests change it.
    pub host_os: String,
    /// A runner's path that was given.
    pub runner: Option<String>,
    /// Asks the runner about the card.
    pub probe_gpu: ProbeFn,
    /// Where render nodes are.
    pub dev_dri: PathBuf,
    /// Whether this runs in a container, when given.
    pub container: Option<bool>,
    /// The streams' manager, which says how a client can connect. The play group configures it.
    pub mgr: wittyplay_stream::Manager,
    /// The unpacked games cache, which the play group sets.
    pub unpacked_cache: Mutex<Option<Arc<dyn crate::api::UnpackedCache>>>,
    /// The names consoles are shown by (an administrator's chosen photo version), by id.
    pub names: Mutex<std::collections::HashMap<String, (String, String)>>,
    /// What the host said about native code, and when.
    pub machine: crate::custom::Machine,
    /// What the custom cores routes keep.
    pub custom: crate::custom::CustomService,
    /// What the options said.
    pub opts: Options,
}

impl Engine {
    /// Builds the engine for a data folder.
    pub(crate) fn build(dir: &Path, db: Arc<wittyplay_store::Db>, o: &Options) -> Engine {
        let data = dir.join("cores");
        let system = dir.join("system");
        let native_dir = o
            .native
            .clone()
            .or_else(|| std::env::var_os(witty::env::NATIVE).filter(|v| !v.is_empty()).map(PathBuf::from))
            .unwrap_or_else(|| data.clone());
        let extra = o.extra.clone().unwrap_or_else(default_extra);
        let native = Arc::new(HostNative { host: Mutex::new(None), data: dir.to_path_buf() });
        let mut cores = Manager::new(native_dir);
        cores.data = Some(data);
        cores.system = Some(system.clone());
        cores.extra = Some(extra);
        cores.fetch = o.fetch.clone();
        cores.native = Some(native.clone() as Arc<dyn NativeVerify>);
        let machine: crate::custom::Machine = Arc::default();
        let mut placed = vec![cores.dir.clone()];
        placed.extend(cores.extra.clone().unwrap_or_default());
        let custom = crate::custom::CustomService::new(dir.join("custom-cores"), system.clone(), placed, o.fetch.clone());
        cores.custom = Some(crate::custom::list_for_manager(db, custom.store.clone(), o.clone(), machine.clone()));
        Engine {
            dir: dir.to_path_buf(),
            system,
            cores,
            native,
            gpu: Mutex::new(GpuState::default()),
            bios: BiosFinder::default(),
            offers: Offers::default(),
            host_os: o.host_os.clone().unwrap_or_else(|| crate::platforms::host_goos().to_string()),
            runner: o.runner.clone(),
            probe_gpu: o
                .probe_gpu
                .clone()
                .unwrap_or_else(|| Arc::new(|runner: &str, dir: &Path| wittyplay_stream::gpu::probe_gpu(runner, dir))),
            dev_dri: o.dev_dri.clone().unwrap_or_else(|| PathBuf::from("/dev/dri")),
            container: o.container,
            mgr: wittyplay_stream::Manager::new(wittyplay_stream::Config::default()),
            unpacked_cache: Mutex::new(None),
            names: Mutex::default(),
            machine,
            custom,
            opts: o.clone(),
        }
    }

    /// The graphics card check as it stands: its answer, whether that is final, when the last
    /// answer came in, and whether a check is running now.
    pub fn gpu_answer(&self) -> (GpuProbe, bool, Option<Instant>, bool) {
        let g = self.gpu.lock().unwrap_or_else(PoisonError::into_inner);
        let fin = !g.gpu.name.is_empty() || (!g.gpu.error.is_empty() && !g.gpu.again);
        (g.gpu.clone(), fin, g.at, g.checking)
    }

    /// Gives the card check its answer.
    pub fn set_card_answer(&self, p: GpuProbe) {
        let mut g = self.gpu.lock().unwrap_or_else(PoisonError::into_inner);
        g.gpu = p;
        g.at = Some(Instant::now());
        g.checking = false;
    }

    /// The unpacked games cache, once the play group has set one.
    pub fn unpacked(&self) -> Option<Arc<dyn crate::api::UnpackedCache>> {
        self.unpacked_cache.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Plugs in the unpacked games cache.
    pub fn set_unpacked(&self, c: Arc<dyn crate::api::UnpackedCache>) {
        *self.unpacked_cache.lock().unwrap_or_else(PoisonError::into_inner) = Some(c);
    }

    /// Whether this runs in a container.
    pub fn in_container(&self) -> bool {
        self.container.unwrap_or_else(in_container)
    }
}

impl App {
    /// The engine, built the first time anything asks. As in Go, custom consoles are made known
    /// then.
    pub fn engine(&self) -> Result<Arc<Engine>, Fail> {
        let mut slot = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(e) = &*slot {
            return Ok(e.clone());
        }
        let db = self.db()?;
        let Some(dir) = &self.dir else { return Err(Fail::unavailable()) };
        let e = Arc::new(Engine::build(dir, db.clone(), &self.options));
        *slot = Some(e.clone());
        Ok(e)
    }

    /// The folder cores read BIOS files and their support files from (the server's
    /// `<data>/gaming/system`).
    pub fn system_dir(&self) -> Result<PathBuf, Fail> {
        let e = self.engine()?;
        let _ = std::fs::create_dir_all(&e.system);
        Ok(e.system.clone())
    }

    /// Says why games drawn on a graphics card can't run on this server, or "" when they can, or
    /// may. The first time anything asks, the check starts in the background, and the answer counts
    /// from when it comes in, a second or two later.
    pub async fn gpu_missing(&self, host: &HostClient) -> String {
        let Ok(e) = self.engine() else { return String::new() };
        let (mut p, fin, at, checking) = e.gpu_answer();
        if !fin && !checking && at.is_none_or(|t| t.elapsed() > GPU_ASK_AGAIN) {
            // Finding the runner is only done when the check runs.
            p = self.gpu_status(host).await;
        }
        explain_missing_in(&gpu_missing_from(&p, crate::platforms::host_goos()), &e.dev_dri, e.in_container())
    }

    /// What's known about the graphics card. Finding out takes a second or two, or half a minute
    /// if a security scanner holds the runner's first start, so it happens in the background and
    /// nothing waits for it. An answer about the card is final; a failure to ask gets asked again
    /// next time.
    pub async fn gpu_status(&self, host: &HostClient) -> GpuProbe {
        let Ok(e) = self.engine() else { return GpuProbe::default() };
        {
            let g = e.gpu.lock().unwrap_or_else(PoisonError::into_inner);
            if g.checking || !g.gpu.name.is_empty() || (!g.gpu.error.is_empty() && !g.gpu.again) {
                let mut out = g.gpu.clone();
                out.checking = g.checking;
                return out;
            }
        }
        let runner = self.runner(host).await.0;
        if runner.is_empty() {
            return e.gpu.lock().unwrap_or_else(PoisonError::into_inner).gpu.clone();
        }
        {
            let mut g = e.gpu.lock().unwrap_or_else(PoisonError::into_inner);
            if g.checking {
                let mut out = g.gpu.clone();
                out.checking = true;
                return out;
            }
            g.checking = true;
        }
        let eng = e.clone();
        let dir = e.dir.join("probe");
        std::thread::spawn(move || {
            // What a fault leaves: nothing learnt about the card, so it's asked again next time.
            let fault = GpuProbe { error: "the check stopped on a fault".into(), again: true, ..GpuProbe::default() };
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (eng.probe_gpu)(&runner, &dir)));
            let mut got = match ran {
                Ok(p) => {
                    tracing::info!(
                        cat = "games", gpu = %p.name, vendor = %p.vendor, version = %p.version, vram_mb = p.vram_mb, vulkan = %p.vulkan, none = %p.error,
                        "wittyplay: graphics card"
                    );
                    p
                }
                Err(_) => {
                    tracing::error!(cat = "games", "wittyplay: the graphics card check stopped on a fault");
                    fault
                }
            };
            let mut g = eng.gpu.lock().unwrap_or_else(PoisonError::into_inner);
            // No card is only believed when two checks in a row say so. One check can land on
            // Windows' own basic OpenGL, without the card's driver, at a moment the card isn't to
            // be had, and it would turn every game drawn on a card away until the module restarted.
            if !got.name.is_empty() {
                g.none_once = false;
            } else if !got.error.is_empty() && !got.again && !g.none_once {
                g.none_once = true;
                got.again = true;
                tracing::warn!(cat = "games", err = %got.error, "wittyplay: the graphics card check found none; asking again before believing it");
            }
            g.gpu = got;
            g.at = Some(Instant::now());
            g.checking = false;
        });
        GpuProbe { checking: true, ..GpuProbe::default() }
    }

    /// The game runner's path and arguments, or an empty path when there is none: the program
    /// beside this one, or the one an environment variable names. WittyRetroArch plays when
    /// it is installed and the `gamingRunner` setting is `auto` or `retroarch`.
    pub async fn runner(&self, host: &HostClient) -> (String, Vec<String>) {
        if let Ok(e) = self.engine()
            && let Some(p) = &e.runner
        {
            return (p.clone(), Vec::new());
        }
        if let Some(p) = std::env::var_os("WMS_WITTYPLAY_RUNNER").filter(|v| !v.is_empty()) {
            return (p.to_string_lossy().into_owned(), Vec::new());
        }
        let choice = self.settings.text(host, "gamingRunner", "auto").await;
        if (choice == "auto" || choice == "retroarch")
            && let Some(p) = program_beside("wittyretroarch", true)
        {
            return (p, vec!["--wittyplay".into()]);
        }
        (self.own_runner(), Vec::new())
    }

    /// WittyPlay's own game runner, whichever one plays games: a core's test-load is a question
    /// only it knows how to answer, and it needs no graphics card.
    pub fn own_runner(&self) -> String {
        if let Ok(e) = self.engine()
            && let Some(p) = &e.runner
        {
            return p.clone();
        }
        if let Some(p) = std::env::var_os("WMS_WITTYPLAY_RUNNER").filter(|v| !v.is_empty()) {
            return p.to_string_lossy().into_owned();
        }
        program_beside("wittyplay-game-runner", false).unwrap_or_default()
    }
}

/// Finds one of WittyPlay's programs beside this one, or on the PATH when `on_path`.
pub fn program_beside(name: &str, on_path: bool) -> Option<String> {
    let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let p = dir.join(&name);
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    if on_path && let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            let p = d.join(&name);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Reasons shared with the consoles list.
pub fn platform_reason() -> &'static str {
    GPU_PLATFORM_REASON
}

/// The runner's own reason, plainly.
pub fn plain(s: &str) -> String {
    plain_gpu_reason(s)
}

/// Helpers for the tests of the cores and consoles routes: an app whose cores are only those a
/// test places, with no runner, on a server whose graphics card is whatever the test says, and a
/// host that holds a few libraries and games.
#[cfg(test)]
pub mod coretest {
    use super::*;
    use std::collections::BTreeMap;
    use witty::host::{Item, ItemPage, Libraries, Library};

    /// An app over `dir` with nothing but what a test places.
    pub fn test_app(dir: &Path) -> App {
        let mut app = App::new(Some(dir.to_path_buf()));
        app.options = Options {
            native: Some(dir.join("cores")),
            extra: Some(Vec::new()),
            runner: Some(dir.join("no-such-runner").to_string_lossy().into_owned()),
            host_os: Some("linux".into()),
            probe_gpu: Some(Arc::new(|_, _| GpuProbe { name: "A test card".into(), ..GpuProbe::default() })),
            dev_dri: Some(dir.join("dri")),
            container: Some(false),
            custom_locked: Some(false),
            sandboxed: Some(true),
            native_allowed: Some(false),
            ..Options::default()
        };
        app
    }

    /// Gives the graphics card check its answer.
    pub fn set_card(app: &App, p: GpuProbe) {
        app.engine().unwrap().set_card_answer(p);
    }

    /// Puts core files where an administrator would: never loaded.
    pub fn put_cores(app: &App, ids: &[&str]) {
        let e = app.engine().unwrap();
        std::fs::create_dir_all(&e.cores.dir).unwrap();
        for id in ids {
            std::fs::write(e.cores.dir.join(format!("{id}_libretro{}", wittyplay_cores::library_ext())), b"x").unwrap();
        }
    }

    /// A game, with its console in its fields.
    pub fn game(id: i64, library: i64, console: &str) -> Item {
        Item {
            id: id.to_string(),
            library: library.to_string(),
            kind: "game".into(),
            fields: BTreeMap::from([("wittyplay.console".to_string(), console.into())]),
            ..Item::default()
        }
    }

    /// A server with a few libraries and games.
    #[derive(Default, Clone)]
    pub struct Games(pub Vec<Item>, pub Arc<Mutex<Vec<String>>>);

    impl Games {
        /// A server with these games.
        pub fn of(items: Vec<Item>) -> Self {
            Games(items, Arc::default())
        }

        /// Whether an audit row with this action was written.
        pub fn audited(&self, action: &str) -> bool {
            self.1.lock().unwrap().iter().any(|a| a == action)
        }
    }

    impl witty::host::HostApi for Games {
        type Ctx = ();
        async fn list_libraries(&self, (): ()) -> Result<Libraries, witty::Problem> {
            let mut ids: Vec<String> = self.0.iter().map(|i| i.library.clone()).collect();
            ids.sort();
            ids.dedup();
            Ok(Libraries {
                libraries: ids.into_iter().map(|id| Library { name: format!("Library {id}"), id, kind: "games".into() }).collect(),
            })
        }
        async fn list_items(&self, (): (), q: witty::host::ListItemsParams) -> Result<ItemPage, witty::Problem> {
            let items = self.0.iter().filter(|i| q.library.as_ref().is_none_or(|l| *l == i.library)).cloned().collect();
            Ok(ItemPage { items, next: None })
        }
        async fn add_audit(&self, (): (), body: witty::host::AuditEntry) -> Result<(), witty::Problem> {
            self.1.lock().unwrap().push(body.action);
            Ok(())
        }
        async fn get_item(&self, (): (), id: String, _q: witty::host::GetItemParams) -> Result<Item, witty::Problem> {
            self.0.iter().find(|i| i.id == id).cloned().ok_or_else(|| witty::Problem::new(404, "WM2001", "not found", ""))
        }
    }
}
