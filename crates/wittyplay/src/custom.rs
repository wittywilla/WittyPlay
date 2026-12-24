// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores: cores an administrator adds, staged, test-loaded and approved.

use crate::app::App;
use crate::engine::Options;
use crate::web::Fail;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use witty::host::HostClient;
use wittyplay_cores::{Binary, Core, CoreFileState, CustomStore, Fetch, Firmware, Info, Limits, SOURCE_CUSTOM, Staged};

/// The setting that says custom cores are on.
pub const SETTING_CUSTOM_CORES: &str = "gamingCustomCores";
/// Keeps custom cores off whatever the settings say, for whoever runs the machine when that isn't
/// the same person as this server's administrator.
pub const LOCK_CUSTOM_CORES: &str = "WMS_GAMING_NO_CUSTOM_CORES";
/// The capability the host grants a module it lets run native code.
pub const NATIVE_RUN: &str = "native.run";

/// How long a stage waits to be approved.
pub const STAGE_LIFE: Duration = Duration::from_secs(3600);
/// How many cores may be tested at once.
pub const STAGES_AT_ONCE: usize = 2;
/// Older versions of a core that are kept, besides the current one.
pub const MAX_KEPT_VERSION: usize = 3;

/// Where the server's closed rooms are kept once the module has a host.
pub type HostRoomsCell = Arc<OnceLock<Arc<crate::rooms::HostRooms>>>;

/// The machine's answer about native code, and when it came in.
pub type Machine = Arc<Mutex<Option<(Instant, bool)>>>;

/// What whoever runs the server does to lift the lock.
pub const HOW_TO_ALLOW: &str =
    "Custom cores are off on this server. To allow them, start the server with --gaming-custom-cores, or put gaming-custom-cores = true in its config file.";

/// The machine's owner has locked custom cores off.
pub fn custom_locked(app: &App) -> bool {
    app.engine().ok().and_then(|e| e.opts.custom_locked).unwrap_or_else(env_locked)
}

fn env_locked() -> bool {
    std::env::var(LOCK_CUSTOM_CORES).as_deref() == Ok("1")
}

/// The machine's owner has said custom cores may be used here, and nothing on the machine locks
/// them off. The host says so in its hello; its answer is kept for a minute.
pub async fn custom_allowed(app: &App, host: &HostClient) -> bool {
    let Ok(e) = app.engine() else { return false };
    if let Some(v) = e.opts.native_allowed {
        return v;
    }
    let last = *e.machine.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, v)) = last
        && at.elapsed() < Duration::from_secs(60)
    {
        return v;
    }
    match host.hello().await {
        Ok(h) => {
            let v = h.capabilities.iter().any(|c| c == NATIVE_RUN);
            *e.machine.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), v));
            v
        }
        // No answer is a no, and what it said before is forgotten.
        Err(_) => {
            *e.machine.lock().unwrap_or_else(PoisonError::into_inner) = None;
            false
        }
    }
}

/// Whether cores are boxed in on this system, and why not if they aren't.
pub fn sandbox_state(app: &App) -> (String, bool) {
    walled(&app.options, &app.host_rooms)
}

/// The one answer to whether a core somebody added can be walled in: the server has said it makes
/// closed rooms, and they are what games start in here.
fn walled(opts: &Options, host: &HostRoomsCell) -> (String, bool) {
    if test_wall(opts) {
        return ("a test sandbox".into(), true);
    }
    if opts.rooms.is_none() {
        match host.get().and_then(|r| r.known_support()) {
            Some(Ok(())) => return ("a closed room the server makes for each game".into(), true),
            Some(Err(why)) => return (why, false),
            None => {}
        }
    }
    ("the server hasn't said it can make a closed room, which a core somebody added needs".into(), false)
}

/// Where a core somebody added may be loaded: the server's closed rooms, or nowhere.
fn custom_rooms(app: &App) -> Option<Arc<dyn wittyplay_stream::room::Rooms>> {
    sandbox_state(app).1.then(|| app.rooms()).flatten()
}

/// Only a test says custom cores are walled off; no build a server runs does.
fn test_wall(opts: &Options) -> bool {
    cfg!(test) && opts.sandboxed == Some(true)
}

/// Custom cores are on: boxed in on this system, not locked off, allowed here, and an
/// administrator turned them on.
pub async fn custom_cores_on(app: &App, host: &HostClient) -> bool {
    if !sandbox_state(app).1 || custom_locked(app) || !custom_allowed(app, host).await {
        return false;
    }
    app.config::<bool>(SETTING_CUSTOM_CORES).ok().flatten().unwrap_or(false)
}

/// [`custom_cores_on`] without asking the host: what it said last (it is asked whenever Settings
/// or a custom route runs, and when the module starts). What lists the approved cores and what
/// decides a console's "not playable yet" use this, because neither can wait on a call.
pub fn custom_cores_on_cached(app: &App) -> bool {
    let Ok(e) = app.engine() else { return false };
    let Ok(db) = app.db() else { return false };
    cores_on_cached(&db, &e.opts, &e.machine, sandbox_state(app).1)
}

fn cores_on_cached(db: &wittyplay_store::Db, opts: &Options, machine: &Machine, walled: bool) -> bool {
    if !walled || opts.custom_locked.unwrap_or_else(env_locked) {
        return false;
    }
    let allowed = opts.native_allowed.unwrap_or_else(|| machine.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|(_, v)| v));
    if !allowed {
        return false;
    }
    config_on(db)
}

fn config_on(db: &wittyplay_store::Db) -> bool {
    db.lock()
        .query_row("SELECT value FROM wittyplay_config WHERE key = ?", [SETTING_CUSTOM_CORES], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|v| serde_json::from_str::<bool>(&v).ok())
        .unwrap_or(false)
}

// ---- what is stored about a core ----

/// What a test-load and the file's own headers said. Everything in it came from the file, so it's
/// shown as what the core says, never as fact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreReport {
    /// The name this server would use.
    pub id: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub binary: Binary,
    pub arch: String,
    pub name: String,
    pub version: String,
    pub extensions: Vec<String>,
    #[serde(rename = "needFullPath", skip_serializing_if = "std::ops::Not::not")]
    pub need_full_path: bool,
    #[serde(rename = "blockExtract", skip_serializing_if = "std::ops::Not::not")]
    pub block_extract: bool,
    #[serde(rename = "noGame", skip_serializing_if = "std::ops::Not::not")]
    pub no_game: bool,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub options: i32,
    /// `yes`, `maybe` or `no`.
    #[serde(rename = "needsGpu")]
    pub needs_gpu: String,
    #[serde(rename = "gpuWhy", skip_serializing_if = "String::is_empty")]
    pub gpu_why: String,
    pub bios: Vec<Firmware>,
    /// An info file said which, so its absence means something.
    #[serde(rename = "biosKnown")]
    pub bios_known: bool,
    pub license: String,
    /// `info` or `table`.
    #[serde(rename = "licenseSource", skip_serializing_if = "String::is_empty")]
    pub license_source: String,
    #[serde(rename = "nonCommercial", skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    #[serde(rename = "hasInfo", skip_serializing_if = "std::ops::Not::not")]
    pub has_info: bool,
    /// The system its info file names.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub assets: usize,
    #[serde(rename = "systemFiles", skip_serializing_if = "is_zero_usize")]
    pub system_files: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
    #[serde(rename = "sandboxNote", skip_serializing_if = "String::is_empty")]
    pub sandbox_note: String,
    pub warnings: Vec<String>,
    /// Consoles its extensions say it may be for.
    pub consoles: Vec<String>,
    pub source: String,
    #[serde(rename = "sourceUrl", skip_serializing_if = "String::is_empty")]
    pub source_url: String,
}

fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

/// A core somebody approved, as the settings page sees it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CustomCore {
    pub id: String,
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub size: i64,
    pub license: String,
    /// `info`, `table` or `admin`.
    #[serde(rename = "licenseSource", skip_serializing_if = "String::is_empty")]
    pub license_source: String,
    #[serde(rename = "nonCommercial", skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    pub consoles: Vec<String>,
    #[serde(rename = "defaultFor")]
    pub default_for: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub source: String,
    #[serde(rename = "sourceUrl", skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(rename = "addedBy")]
    pub added_by: String,
    #[serde(rename = "addedAt")]
    pub added_at: i64,
    #[serde(rename = "updatedAt")]
    pub updated_at: i64,
    pub report: CoreReport,
    pub state: CoreFileState,
    pub versions: Vec<CoreVersion>,
    pub plays: CorePlays,
    pub running: usize,
    #[serde(skip)]
    pub system_files: Vec<String>,
}

/// A version kept for going back to.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoreVersion {
    pub sha256: String,
    pub version: String,
    #[serde(rename = "addedAt")]
    pub added_at: i64,
    pub current: bool,
}

/// How a core has really gone, across every game played with it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CorePlays {
    pub starts: i64,
    pub failures: i64,
    pub seconds: f64,
    #[serde(rename = "lastError", skip_serializing_if = "String::is_empty")]
    pub last_error: String,
    #[serde(rename = "lastAt", skip_serializing_if = "is_zero_i64")]
    pub last_at: i64,
}

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}

const CORE_COLS: &str = "id, name, version, sha256, size, license, license_source, non_commercial, consoles, note, source, source_url, added_by, added_at, updated_at, report, system_files";

fn scan_core(r: &rusqlite::Row<'_>) -> rusqlite::Result<CustomCore> {
    let consoles: String = r.get(8)?;
    let report: String = r.get(15)?;
    let system: String = r.get(16)?;
    Ok(CustomCore {
        id: r.get(0)?,
        name: r.get(1)?,
        version: r.get(2)?,
        sha256: r.get(3)?,
        size: r.get(4)?,
        license: r.get(5)?,
        license_source: r.get(6)?,
        non_commercial: r.get::<_, i64>(7)? != 0,
        consoles: serde_json::from_str(&consoles).unwrap_or_default(),
        note: r.get(9)?,
        source: r.get(10)?,
        source_url: r.get(11)?,
        added_by: r.get(12)?,
        added_at: r.get(13)?,
        updated_at: r.get(14)?,
        report: serde_json::from_str(&report).unwrap_or_default(),
        system_files: serde_json::from_str(&system).unwrap_or_default(),
        ..CustomCore::default()
    })
}

fn rows_of(db: &wittyplay_store::Db) -> Vec<CustomCore> {
    let c = db.lock();
    let Ok(mut st) = c.prepare(&format!("SELECT {CORE_COLS} FROM custom_cores ORDER BY name COLLATE NOCASE")) else { return Vec::new() };
    st.query_map([], scan_core).map(|it| it.flatten().collect()).unwrap_or_default()
}

fn not_a_list(e: rusqlite::Error) -> Fail {
    Fail::new(500, "PLAY500", e.to_string())
}

/// Every approved core, by name.
pub fn custom_core_rows(app: &App) -> Vec<CustomCore> {
    app.db().map(|db| rows_of(&db)).unwrap_or_default()
}

/// One approved core, or `None`.
pub fn custom_core_row(app: &App, id: &str) -> Option<CustomCore> {
    let db = app.db().ok()?;
    let c = db.lock();
    c.query_row(&format!("SELECT {CORE_COLS} FROM custom_cores WHERE id = ?"), [id], scan_core).ok()
}

fn json_of<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// Keeps a core, stamping its change time.
pub fn save_custom_core(app: &App, c: &mut CustomCore) -> Result<(), Fail> {
    c.updated_at = now();
    let db = app.db()?;
    db.lock()
        .execute(
            &format!(
                "INSERT INTO custom_cores({CORE_COLS}) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name, version=excluded.version, sha256=excluded.sha256, size=excluded.size, license=excluded.license,
                 license_source=excluded.license_source, non_commercial=excluded.non_commercial, consoles=excluded.consoles, note=excluded.note, source=excluded.source,
                 source_url=excluded.source_url, added_by=excluded.added_by, updated_at=excluded.updated_at, report=excluded.report, system_files=excluded.system_files"
            ),
            rusqlite::params![
                c.id,
                c.name,
                c.version,
                c.sha256,
                c.size,
                c.license,
                c.license_source,
                i64::from(c.non_commercial),
                json_of(&c.consoles),
                c.note,
                c.source,
                c.source_url,
                c.added_by,
                c.added_at,
                c.updated_at,
                json_of(&c.report),
                json_of(&c.system_files)
            ],
        )
        .map(|_| ())
        .map_err(not_a_list)
}

/// Seconds since 1970.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

// ---- what the routes keep between requests ----

/// A core being held for approval.
pub struct StagedCore {
    pub s: Staged,
    pub report: CoreReport,
    /// The person who added it.
    pub owner: i64,
    /// The core it replaces, or "".
    pub replaces: String,
    /// When it was staged.
    pub created: Instant,
}

struct VerifyMemo {
    size: u64,
    mod_time: Option<std::time::SystemTime>,
    sum: String,
    state: CoreFileState,
}

/// Holds one of the places for testing a core; giving it back is dropping it.
pub struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the custom routes keep between requests.
pub struct CustomService {
    pub store: Arc<CustomStore>,
    pub staged: Mutex<HashMap<String, StagedCore>>,
    slots: Arc<AtomicUsize>,
    verified: Mutex<HashMap<String, VerifyMemo>>,
    noticed: Mutex<HashMap<String, String>>,
    /// How long a test-load may take; zero for the usual. Tests shorten it.
    pub probe_time: Mutex<Duration>,
}

impl CustomService {
    /// A service over the folder custom cores live in. Whatever was staged before is cleared.
    pub fn new(dir: PathBuf, system: PathBuf, placed: Vec<PathBuf>, client: Option<Arc<dyn Fetch>>) -> CustomService {
        let store = CustomStore { dir, system, placed, limits: Limits { library: 0, package: 0, unpack: 0, entries: 0 }, client };
        store.clear_staging();
        CustomService {
            store: Arc::new(store),
            staged: Mutex::default(),
            slots: Arc::default(),
            verified: Mutex::default(),
            noticed: Mutex::default(),
            probe_time: Mutex::new(Duration::ZERO),
        }
    }

    /// A place for testing a core, or `None` while two are being tested.
    pub fn take_slot(&self) -> Option<Slot> {
        let mut n = self.slots.load(Ordering::SeqCst);
        loop {
            if n >= STAGES_AT_ONCE {
                return None;
            }
            match self.slots.compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Some(Slot(self.slots.clone())),
                Err(now) => n = now,
            }
        }
    }

    /// The limits that hold here.
    pub fn limits(&self) -> Limits {
        if self.store.limits.package > 0 { self.store.limits } else { wittyplay_cores::DEFAULT_LIMITS }
    }
}

/// Builds the list the core manager adds to its own: approved cores, when they're on. A core file
/// that has changed stays listed, so the refusal can say why.
pub fn list_for_manager(
    db: Arc<wittyplay_store::Db>,
    store: Arc<CustomStore>,
    opts: Options,
    machine: Machine,
    rooms: HostRoomsCell,
) -> wittyplay_cores::CustomList {
    Box::new(move || {
        if !cores_on_cached(&db, &opts, &machine, walled(&opts, &rooms).1) {
            return Vec::new();
        }
        rows_of(&db)
            .into_iter()
            .map(|c| Core {
                path: store.core_path(&c.id, &c.sha256),
                assets: store.assets_path(&c.id, &c.sha256).unwrap_or_default(),
                wants_gpu: c.report.needs_gpu == "yes",
                id: c.id,
                name: c.name,
                license: c.license,
                license_source: c.license_source,
                source: SOURCE_CUSTOM.into(),
                sha256: c.sha256,
                non_commercial: c.non_commercial,
                version: c.version,
                consoles: c.consoles,
                installed: c.added_at,
                unapproved: false,
            })
            .collect()
    })
}

/// A core's file against what was approved. The settings page asks often, so it only reads the
/// whole file when the file's size or time has moved. Play always reads it all
/// ([`check_custom_core`]).
pub async fn custom_state(app: &App, host: &HostClient, c: &CustomCore) -> CoreFileState {
    let Ok(e) = app.engine() else { return CoreFileState { state: "missing".into(), found: String::new() } };
    let cs = &e.custom;
    let p = cs.store.core_path(&c.id, &c.sha256);
    let Ok(st) = std::fs::symlink_metadata(&p) else { return CoreFileState { state: "missing".into(), found: String::new() } };
    let (size, mod_time) = (st.len(), st.modified().ok());
    if let Some(m) = cs.verified.lock().unwrap_or_else(PoisonError::into_inner).get(&c.id)
        && m.sum == c.sha256
        && m.size == size
        && m.mod_time == mod_time
    {
        return m.state.clone();
    }
    let store = cs.store.clone();
    let (id, sum) = (c.id.clone(), c.sha256.clone());
    let state = tokio::task::spawn_blocking(move || store.verify(&id, &sum)).await.unwrap_or_default();
    cs.verified
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(c.id.clone(), VerifyMemo { size, mod_time, sum: c.sha256.clone(), state: state.clone() });
    notice_change(app, host, c, &state).await;
    state
}

/// Writes a changed file in the audit log, once for each change.
pub async fn notice_change(app: &App, host: &HostClient, c: &CustomCore, state: &CoreFileState) {
    if state.state == "ok" {
        return;
    }
    let Ok(e) = app.engine() else { return };
    let key = format!("{}:{}", state.state, state.found);
    let seen = {
        let mut n = e.custom.noticed.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = n.get(&c.id).is_some_and(|k| *k == key);
        n.insert(c.id.clone(), key);
        seen
    };
    if !seen {
        audit_core(
            host,
            &crate::web::Who::default(),
            &format!("file-{}", state.state),
            &c.id,
            &format!("approved {}, found {}", c.sha256, state.found),
        )
        .await;
    }
}

/// The last thing between an approved file and a game starting. It reads the whole file, every
/// time: on a low-end machine that's a moment against a game's load, and it's the promise this
/// feature makes. It is called before every start of a custom core.
pub async fn check_custom_core(app: &App, host: &HostClient, core: &Core) -> Result<(), String> {
    // Asked again here, whatever listed the core: it starts in a closed room or not at all.
    if !custom_cores_on(app, host).await {
        return Err("Custom cores are off, so this core won't start.".into());
    }
    let Some(c) = custom_core_row(app, &core.id) else { return Err("this core isn't approved".into()) };
    let e = app.engine().map_err(|f| f.message)?;
    let store = e.custom.store.clone();
    let (id, sum) = (c.id.clone(), c.sha256.clone());
    let state = tokio::task::spawn_blocking(move || store.verify(&id, &sum)).await.map_err(|e| e.to_string())?;
    if state.state == "ok" {
        return Ok(());
    }
    notice_change(app, host, &c, &state).await;
    Err(format!(
        "The core {} has changed since it was approved, so it won't start. An administrator can look at it in Settings, Consoles & cores.",
        c.name
    ))
}

/// Says whether an approved custom core has been assigned to a console. That is an administrator's
/// choice to try it, which is what lifts a console's "not playable yet": they know more about their
/// core than our table does.
pub fn custom_for(app: &App, console: &str) -> bool {
    custom_cores_on_cached(app) && custom_core_rows(app).iter().any(|c| c.consoles.iter().any(|x| x == console))
}

/// How play has gone with each core, across every game.
pub fn core_play_totals(app: &App) -> HashMap<String, CorePlays> {
    let mut out = HashMap::new();
    let Ok(db) = app.db() else { return out };
    let c = db.lock();
    let Ok(mut st) =
        c.prepare("SELECT core_id, SUM(starts), SUM(failures), SUM(seconds), MAX(last_at) FROM game_core_plays GROUP BY core_id")
    else {
        return out;
    };
    let Ok(rows) = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            CorePlays { starts: r.get(1)?, failures: r.get(2)?, seconds: r.get(3)?, last_at: r.get(4)?, last_error: String::new() },
        ))
    }) else {
        return out;
    };
    for (id, p) in rows.flatten() {
        out.insert(id, p);
    }
    out
}

/// The versions kept of a core, newest first.
pub fn core_versions(app: &App, c: &CustomCore) -> Vec<CoreVersion> {
    let Ok(db) = app.db() else { return Vec::new() };
    let c0 = db.lock();
    let Ok(mut st) =
        c0.prepare("SELECT sha256, version, added_at FROM custom_core_versions WHERE core_id = ? ORDER BY added_at DESC, rowid DESC")
    else {
        return Vec::new();
    };
    st.query_map([&c.id], |r| {
        let sha: String = r.get(0)?;
        Ok(CoreVersion { current: sha == c.sha256, sha256: sha, version: r.get(1)?, added_at: r.get(2)? })
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

/// Keeps the newest few versions, so going back is possible and disks don't fill.
pub fn prune_versions(app: &App, c: &CustomCore) {
    let Ok(e) = app.engine() else { return };
    let Ok(db) = app.db() else { return };
    let mut kept = 0;
    for v in core_versions(app, c) {
        if v.current {
            continue;
        }
        kept += 1;
        if kept >= MAX_KEPT_VERSION {
            e.custom.store.remove_version(&c.id, &v.sha256);
            if let Err(err) =
                db.lock().execute("DELETE FROM custom_core_versions WHERE core_id = ? AND sha256 = ?", rusqlite::params![c.id, v.sha256])
            {
                tracing::warn!(cat = "games", err = %err, "pruning core versions");
            }
        }
    }
}

// ---- reports ----

/// Says what to expect of a core that asks for a graphics card.
pub const GPU_NOTE: &str = "It asked for a graphics card. It draws on the server's graphics card if the server has one; on a server without one, it may fall back to software or may not start.";

/// What to say about a core's licence: what the administrator typed, else what its info file says,
/// else what our table says about the name. It's never more than a claim, so the page says where it
/// came from. Non-commercial is said if anything at all points that way, because that one matters
/// most when it's wrong. Returns the licence, where it came from, and whether it is non-commercial.
pub fn core_license(id: &str, file: &str, reported: &str, info: Option<&Info>, typed: &str) -> (String, String, bool) {
    use wittyplay_core::consoles as t;
    let base = id.strip_suffix("-custom").unwrap_or(id);
    let stem = Path::new(file).file_stem().map_or_else(|| file.to_string(), |s| s.to_string_lossy().into_owned());
    let stem = stem.strip_suffix("_libretro").unwrap_or(&stem).to_string();
    let (mut license, mut source) = (String::new(), String::new());
    if !typed.is_empty() {
        (license, source) = (typed.to_string(), "admin".into());
    } else if let Some(i) = info.filter(|i| !i.license.is_empty()) {
        (license, source) = (i.license.clone(), "info".into());
    } else if let Some(known) = t::core_license(base) {
        (license, source) = (known.license, "table".into());
    }
    let non_commercial = t::is_non_commercial(base)
        || t::is_non_commercial(&stem)
        || t::non_commercial_name(reported)
        || t::non_commercial_name(&stem)
        || t::non_commercial_license(&license);
    if non_commercial && license.is_empty() {
        (license, source) = ("Non-commercial".into(), "table".into());
    }
    (license, source, non_commercial)
}

/// The consoles only this core's file types point to.
pub fn suggest_consoles(exts: &[String], testing: bool) -> Vec<String> {
    let mut out = Vec::new();
    for c in wittyplay_core::consoles::all().iter() {
        if c.hidden && !testing {
            continue;
        }
        if exts.iter().any(|e| c.extensions.iter().any(|x| *x == format!(".{e}"))) {
            out.push(c.id.clone());
        }
    }
    out
}

fn alnum(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn loosely_same(a: &str, b: &str) -> bool {
    let (x, y) = (alnum(a), alnum(b));
    x.contains(&y) || y.contains(&x)
}

/// Marks the BIOS files an info file names that are already in the BIOS folder.
pub fn firmware_with_presence(system: &Path, list: &[Firmware]) -> Vec<Firmware> {
    list.iter()
        .map(|f| {
            let mut f = f.clone();
            let rel = Path::new(&f.file);
            let local = !f.file.is_empty() && !rel.is_absolute() && rel.components().all(|c| matches!(c, std::path::Component::Normal(_)));
            if local && std::fs::symlink_metadata(system.join(rel)).is_ok() {
                f.present = true;
            }
            f
        })
        .collect()
}

/// Brings together what the file, its info file and its test-load say.
pub fn build_report(system: &Path, st: &Staged, res: &wittyplay_stream::probe::ProbeResult, replaces: &str) -> CoreReport {
    let p = &res.probe;
    let mut r = CoreReport {
        file: wittyplay_cores::clean_text(&st.orig_name, 200),
        size: st.size,
        sha256: st.sha256.clone(),
        binary: st.binary.clone(),
        arch: st.binary.describe(),
        name: p.name.clone(),
        version: p.version.clone(),
        extensions: p.extensions.clone(),
        need_full_path: p.need_full_path,
        block_extract: p.block_extract,
        no_game: p.no_game,
        options: p.options,
        has_info: st.has_info,
        assets: st.assets,
        system_files: st.system,
        ignored: st.ignored.clone(),
        sandbox_note: res.sandbox_note.clone(),
        source: st.source.clone(),
        source_url: st.source_url.clone(),
        ..CoreReport::default()
    };
    if r.name.is_empty() {
        r.warnings.push("It loaded, but doesn't give a name for itself.".into());
        r.name = Path::new(&r.file).file_stem().map_or_else(|| r.file.clone(), |s| s.to_string_lossy().into_owned());
    }
    r.id = if replaces.is_empty() { wittyplay_cores::suggest_id(&st.orig_name, &p.name) } else { replaces.to_string() };
    r.needs_gpu = "no".into();
    if p.hw_render {
        (r.needs_gpu, r.gpu_why) = ("yes".into(), "It asked for a graphics card while loading.".into());
    } else if st.info.as_ref().is_some_and(|i| i.hw_render) {
        (r.needs_gpu, r.gpu_why) = ("yes".into(), "Its info file says it wants a graphics card.".into());
    } else if st.gpu_hint {
        (r.needs_gpu, r.gpu_why) = (
            "maybe".into(),
            "It has graphics card code, though it may only use it when one is there. This can only be known once a game is running.".into(),
        );
    }
    if r.needs_gpu == "yes" {
        r.warnings.push(GPU_NOTE.into());
    }
    if let Some(i) = &st.info {
        (r.bios_known, r.system, r.notes) = (true, i.system.clone(), i.notes.clone());
        r.bios = firmware_with_presence(system, &i.firmware);
        if !i.extensions.is_empty() && !p.extensions.is_empty() && !i.extensions.iter().any(|x| p.extensions.contains(x)) {
            r.warnings.push("Its info file doesn't seem to belong to it: the file types it lists aren't the ones the core reports.".into());
        }
        if !i.core_name.is_empty()
            && !p.name.is_empty()
            && !i.core_name.eq_ignore_ascii_case(&p.name)
            && !loosely_same(&i.core_name, &p.name)
        {
            r.warnings.push(format!("Its info file says it's for {:?}, and the core says it's {:?}.", i.core_name, p.name));
        }
    }
    if p.extensions.is_empty() {
        r.warnings.push("It doesn't say which files it opens, so it can't be matched to a console for you.".into());
    }
    if !st.ignored.is_empty() {
        r.warnings.push(
            "Some files in the package aren't used: only the core, its .info file, and assets/ and system/ folders are unpacked.".into(),
        );
    }
    (r.license, r.license_source, r.non_commercial) = core_license(&r.id, &st.orig_name, &p.name, st.info.as_ref(), "");
    r.consoles = suggest_consoles(&p.extensions, crate::consoles::testing_games());
    r
}

/// Puts what an info file says on a core's report.
pub fn apply_info_to_report(system: &Path, c: &mut CustomCore, info: &Info) {
    let r = &mut c.report;
    (r.has_info, r.bios_known, r.system, r.notes) = (true, true, info.system.clone(), info.notes.clone());
    r.bios = firmware_with_presence(system, &info.firmware);
    if info.hw_render && r.needs_gpu != "yes" {
        (r.needs_gpu, r.gpu_why) = ("yes".into(), "Its info file says it wants a graphics card.".into());
    }
}

fn sha256_of(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf).ok()? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Test-loads a core file in the sandbox. `work` is a folder for it to write in, and the only one it
/// can.
pub async fn test_load(
    app: &App,
    core: &Path,
    work: &Path,
) -> Result<wittyplay_stream::probe::ProbeResult, wittyplay_stream::probe::ProbeError> {
    let e =
        app.engine().map_err(|f| wittyplay_stream::probe::ProbeError { kind: wittyplay_stream::probe::PROBE_RUNNER, reason: f.message })?;
    let Some(rooms) = custom_rooms(app) else {
        return Err(wittyplay_stream::probe::ProbeError {
            kind: wittyplay_stream::probe::PROBE_RUNNER,
            reason: "This server hasn't said it can make a closed room, so the core can't be tested.".into(),
        });
    };
    let _ = std::fs::create_dir_all(work);
    // A core somebody added is loaded only as the very file it is now.
    let file = core.to_path_buf();
    let sha256 = tokio::task::spawn_blocking(move || sha256_of(&file)).await.ok().flatten().unwrap_or_default();
    let timeout = *e.custom.probe_time.lock().unwrap_or_else(PoisonError::into_inner);
    let mut res = wittyplay_stream::probe::probe(wittyplay_stream::probe::ProbeOptions {
        rooms: Some(rooms),
        core_sha256: sha256,
        core: core.to_string_lossy().into_owned(),
        system_dir: e.system.to_string_lossy().into_owned(),
        work_dir: work.to_path_buf(),
        timeout,
        memory_mb: 0,
    })
    .await?;
    res.probe = wittyplay_cores::clean_probe(res.probe);
    Ok(res)
}

// ---- custom consoles ----

use wittyplay_core::consoles::{Console, Core as ConsoleCore};
use wittyplay_core::customconsoles::is_custom_console;

/// A stored custom console: what describes it, its aliases, and the cores it lists.
pub struct StoredConsole {
    pub console: Console,
    pub listed: Vec<String>,
}

fn scan_console(id: &str, data: &str, aliases: &str, listed: &str) -> Result<StoredConsole, String> {
    let mut c: Console = serde_json::from_str(data).map_err(|e| e.to_string())?;
    // Whatever the database holds, a stored console can't become one from the table.
    if !is_custom_console(id) {
        return Err(format!("{id:?} isn't a custom console's name"));
    }
    c.id = id.to_string();
    c.aliases = serde_json::from_str(aliases).unwrap_or_default();
    c.cores.clear();
    Ok(StoredConsole { console: c, listed: serde_json::from_str(listed).unwrap_or_default() })
}

/// Every stored custom console, oldest first.
pub fn stored_consoles(app: &App) -> Vec<StoredConsole> {
    let Ok(db) = app.db() else { return Vec::new() };
    let c = db.lock();
    let Ok(mut st) = c.prepare("SELECT id, data, aliases, cores FROM custom_consoles ORDER BY created_at, id") else { return Vec::new() };
    let rows: Vec<(String, String, String, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|it| it.flatten().collect()).unwrap_or_default();
    let mut out = Vec::new();
    for (id, data, aliases, listed) in rows {
        match scan_console(&id, &data, &aliases, &listed) {
            Ok(s) => out.push(s),
            Err(e) => tracing::warn!(cat = "games", err = %e, "a custom console couldn't be read"),
        }
    }
    out
}

/// The published consoles are one list for the whole process (one module to a process), so tests that
/// publish it, or that compare the whole list of consoles, take turns: `cargo test` runs them as threads
/// of one process.
#[cfg(test)]
pub(crate) static CONSOLES_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Makes the stored consoles the ones the scanner and every list see. They are data, not code, so
/// they stay even with custom cores turned off.
pub fn publish_custom_consoles(app: &App) {
    let customs = custom_core_rows(app);
    let mut list = Vec::new();
    for mut s in stored_consoles(app) {
        for id in &s.listed {
            if let Some(known) = wittyplay_core::consoles::core_license(id)
                && wittyplay_cores::offered(id)
            {
                s.console.cores.push(known);
            }
        }
        for core in &customs {
            if core.consoles.contains(&s.console.id) || s.listed.contains(&core.id) {
                s.console.cores.push(ConsoleCore { id: core.id.clone(), name: core.name.clone(), license: core.license.clone() });
            }
        }
        list.push(s.console);
    }
    wittyplay_core::consoles::set_custom_consoles(&list);
}

/// Writes an audit row about a core, and the log. A row that can't be written is
/// only logged.
pub async fn audit_core(host: &HostClient, who: &crate::web::Who, action: &str, core: &str, detail: &str) {
    let detail: String =
        if detail.len() > 800 { detail.char_indices().take_while(|(i, _)| *i < 800).map(|(_, c)| c).collect() } else { detail.to_string() };
    let entry = witty::host::AuditEntry { action: action.into(), target: Some(core.into()), detail: Some(detail.clone()), person: None };
    if let Err(e) = host.add_audit(&entry).await {
        tracing::warn!(cat = "games", err = %e.detail, "could not write an audit row");
    }
    tracing::info!(cat = "games", kind = "custom core", action, by = who.id, core, detail = %detail, "audit record");
}
