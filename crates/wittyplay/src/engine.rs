// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the cores and consoles routes keep between requests: the cores on this
//! machine, custom cores being added, the graphics card check, the BIOS finder and the standalone
//! emulators' offers. One for each [`App`].

use crate::app::App;
use crate::bios::BiosFinder;
use crate::platforms::{explain_missing_in, gpu_missing_from, in_container};
use crate::standalone::Offers;
use crate::web::Fail;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use witty::host::HostClient;
use wittyplay_cores::{Fetch, Manager, NativeVerify};
use wittyplay_stream::gpu::GpuProbe;
use wittyplay_stream::room::Rooms;

/// How long a graphics card check that got no answer is left before something about to start a
/// game asks again. Settings asks whenever it's opened.
pub const GPU_ASK_AGAIN: Duration = Duration::from_secs(300);

/// Asks a runner about the card (`wittyplay_stream::gpu::probe_gpu`); tests stand in for it.
pub type ProbeFn = Arc<dyn Fn(&dyn Rooms, &Path) -> GpuProbe + Send + Sync>;

/// What a test (or a host that knows better) may set before the first route runs.
#[derive(Default, Clone)]
pub struct Options {
    /// The folder cores the host verified are in (`WITTY_NATIVE`); with none, there are no cores.
    pub native: Option<PathBuf>,
    /// Fetches addresses (cores to install, custom cores from an address). None: nothing is fetched.
    pub fetch: Option<Arc<dyn Fetch>>,
    /// Where game runners start, in place of the server's rooms.
    pub rooms: Option<Arc<dyn Rooms>>,
    /// The system the server runs on, as the build list names it (`darwin`, `linux`, `windows`).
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
    /// The pinned builds, in place of the list this crate was built with.
    pub builds: Option<wittyplay_cores::Builds>,
    /// The cores that may run, in place of `native.json`. Only a test can say it.
    #[cfg(test)]
    pub pins: Option<wittyplay_core::pins::Pins>,
    /// How long an install may take, in place of five minutes.
    pub install_limit: Option<Duration>,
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
    /// Asks the runner about the card.
    pub probe_gpu: ProbeFn,
    /// Where render nodes are.
    pub dev_dri: PathBuf,
    /// Whether this runs in a container, when given.
    pub container: Option<bool>,
    /// The names consoles are shown by (an administrator's chosen photo version), by id.
    pub names: Mutex<std::collections::HashMap<String, (String, String)>>,
    /// What the host said about native code, and when.
    pub machine: crate::custom::Machine,
    /// What the custom cores routes keep.
    pub custom: crate::custom::CustomService,
    /// What the options said.
    pub opts: Options,
}

/// The folder of a package's copies of the cores' support files for this system, where witty.json's
/// `bundled` lists them: `bundled/<os>-<arch>/support`, the names a package gives its systems.
fn packaged_support(package: &Path) -> PathBuf {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "arm" => "armv7",
        _ => "x64",
    };
    package.join("bundled").join(format!("{}-{arch}", std::env::consts::OS)).join("support")
}

impl Engine {
    /// Builds the engine for a data folder.
    pub(crate) fn build(dir: &Path, db: Arc<wittyplay_store::Db>, o: &Options, rooms: crate::custom::HostRoomsCell) -> Engine {
        let data = dir.join("cores");
        let system = dir.join("system");
        let native_dir = o
            .native
            .clone()
            .or_else(|| std::env::var_os(witty::env::NATIVE).filter(|v| !v.is_empty()).map(PathBuf::from))
            .unwrap_or_default();
        let native = Arc::new(HostNative { host: Mutex::new(None), data: dir.to_path_buf() });
        let mut cores = Manager::new(native_dir);
        cores.data = Some(data);
        cores.system = Some(system.clone());
        cores.fetch = o.fetch.clone();
        // The host starts the module in its package's folder.
        cores.packaged = std::env::current_dir().ok().map(|d| packaged_support(&d));
        if let Some(b) = &o.builds {
            cores.builds = b.clone();
        }
        #[cfg(test)]
        if let Some(p) = &o.pins {
            cores.pins = p.clone();
        }
        cores.native = Some(native.clone() as Arc<dyn NativeVerify>);
        let machine: crate::custom::Machine = Arc::default();
        let placed = if cores.dir.as_os_str().is_empty() { Vec::new() } else { vec![cores.dir.clone()] };
        let custom = crate::custom::CustomService::new(dir.join("custom-cores"), system.clone(), placed, o.fetch.clone());
        cores.custom = Some(crate::custom::list_for_manager(db, custom.store.clone(), o.clone(), machine.clone(), rooms));
        Engine {
            dir: dir.to_path_buf(),
            system,
            cores,
            native,
            gpu: Mutex::new(GpuState::default()),
            bios: BiosFinder::default(),
            offers: Offers::default(),
            host_os: o.host_os.clone().unwrap_or_else(|| crate::platforms::host_goos().to_string()),
            probe_gpu: o
                .probe_gpu
                .clone()
                .unwrap_or_else(|| Arc::new(|rooms: &dyn Rooms, dir: &Path| wittyplay_stream::gpu::probe_gpu(rooms, dir))),
            dev_dri: o.dev_dri.clone().unwrap_or_else(|| PathBuf::from("/dev/dri")),
            container: o.container,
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
    #[cfg(test)]
    pub fn set_card_answer(&self, p: GpuProbe) {
        let mut g = self.gpu.lock().unwrap_or_else(PoisonError::into_inner);
        g.gpu = p;
        g.at = Some(Instant::now());
        g.checking = false;
    }

    /// Whether this runs in a container.
    pub fn in_container(&self) -> bool {
        self.container.unwrap_or_else(in_container)
    }
}

impl App {
    /// The engine, built the first time anything asks. Custom consoles are made known then.
    pub fn engine(&self) -> Result<Arc<Engine>, Fail> {
        let mut slot = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(e) = &*slot {
            return Ok(e.clone());
        }
        let db = self.db()?;
        let Some(dir) = &self.dir else { return Err(Fail::unavailable()) };
        let e = Arc::new(Engine::build(dir, db.clone(), &self.options, self.host_rooms.clone()));
        // The standalone emulators set up to play a console are `play`'s to know.
        if let Ok(d) = self.play.docker(self) {
            e.offers.set_source(d);
        }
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
    pub async fn gpu_status(&self, _: &HostClient) -> GpuProbe {
        let Ok(e) = self.engine() else { return GpuProbe::default() };
        {
            let g = e.gpu.lock().unwrap_or_else(PoisonError::into_inner);
            if g.checking || !g.gpu.name.is_empty() || (!g.gpu.error.is_empty() && !g.gpu.again) {
                let mut out = g.gpu.clone();
                out.checking = g.checking;
                return out;
            }
        }
        let Some(rooms) = self.rooms() else {
            return e.gpu.lock().unwrap_or_else(PoisonError::into_inner).gpu.clone();
        };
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
        let runtime = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let _in_runtime = runtime.enter();
            // What a fault leaves: nothing learnt about the card, so it's asked again next time.
            let fault = GpuProbe { error: "the check stopped on a fault".into(), again: true, ..GpuProbe::default() };
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (eng.probe_gpu)(rooms.as_ref(), &dir)));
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
            rooms: Some(wittyplay_stream::direct::DirectRooms::new(dir.join("no-such-runner").to_string_lossy().into_owned())),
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
            module: Some("wittyplay".into()),
            module_kind: Some("game".into()),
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
                libraries: ids
                    .into_iter()
                    .map(|id| Library { name: format!("Library {id}"), id, kind: "games".into(), ..Library::default() })
                    .collect(),
            })
        }
        async fn list_items(&self, (): (), q: witty::host::ListItemsParams) -> Result<ItemPage, witty::Problem> {
            let items = self.0.iter().filter(|i| q.library.as_ref().is_none_or(|l| *l == i.library)).cloned().collect();
            Ok(ItemPage { items, next: None })
        }
        async fn get_encoders(&self, (): ()) -> Result<witty::host::EncoderList, witty::Problem> {
            Ok(witty::host::EncoderList { encoders: crate::encoders::tests::list() })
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
