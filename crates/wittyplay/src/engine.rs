// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the cores and consoles routes keep between requests (Go's `engine`): the cores on this
//! machine, custom cores being added, the graphics card check, the BIOS finder and the standalone
//! emulators' offers. One for each [`App`].

use crate::app::App;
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
}

impl Engine {
    /// Builds the engine for a data folder.
    pub(crate) fn build(dir: &Path, db: Arc<wittyplay_store::Db>, o: &Options) -> Engine {
        let data = dir.join("cores");
        let system = dir.join("system");
        let native_dir = o.native.clone().or_else(|| std::env::var_os(witty::env::NATIVE).filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| data.clone());
        let extra = o.extra.clone().unwrap_or_else(default_extra);
        let native = Arc::new(HostNative { host: Mutex::new(None), data: dir.to_path_buf() });
        let mut cores = Manager::new(native_dir);
        cores.data = Some(data);
        cores.system = Some(system.clone());
        cores.extra = Some(extra);
        cores.fetch = o.fetch.clone();
        cores.native = Some(native.clone() as Arc<dyn NativeVerify>);
        let _ = db;
        Engine {
            dir: dir.to_path_buf(),
            system,
            cores,
            native,
            gpu: Mutex::new(GpuState::default()),
            offers: Offers::default(),
            host_os: o.host_os.clone().unwrap_or_else(|| crate::platforms::host_goos().to_string()),
            runner: o.runner.clone(),
            probe_gpu: o.probe_gpu.clone().unwrap_or_else(|| Arc::new(|runner: &str, dir: &Path| wittyplay_stream::gpu::probe_gpu(runner, dir))),
            dev_dri: o.dev_dri.clone().unwrap_or_else(|| PathBuf::from("/dev/dri")),
            container: o.container,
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
