// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The cache: games unpacked to play, kept so the next start is immediate. The oldest played go
//! first when it's full. A game's folder holds nothing but the game, and appears under its final
//! name in one rename, after every file is on disk. Anything a crash leaves behind is under a
//! temporary name, and is never used.
//!
//! Needs a tokio runtime: each unpack is a task, and at most [`MAX_JOBS`] run at once.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use wittyplay_core::Console;

use crate::error::{ERR_DAMAGED, ERR_NO_SPACE, ERR_TOO_BIG, ERR_UNSAFE, Error, Result};
use crate::names::clean_name;
use crate::plan::{Plan, choose_entry};
use crate::refs::{check_references, write_playlist};
use crate::region::{in_library, region_order};
use crate::unpack::Written;
use crate::worker::{UnpackRequest, list, unpack_in};

/// Ready.
pub const STATE_READY: &str = "ready";
/// Waiting for a turn.
pub const STATE_WAITING: &str = "waiting";
/// Reading the archive's headers.
pub const STATE_READING: &str = "reading";
/// Unpacking.
pub const STATE_UNPACKING: &str = "unpacking";
/// It failed.
pub const STATE_FAILED: &str = "failed";

const MANIFEST_NAME: &str = "manifest.json";
const GAME_DIR_NAME: &str = "game";
const TMP_PREFIX: &str = ".tmp-";

/// Unpacking is the heaviest thing a low-end server does for a game, and any signed-in account can
/// ask for it. More wait their turn.
pub const MAX_JOBS: usize = 2;
/// Pollers need to be able to read an error, and pressing Play again shouldn't unpack a bad
/// archive again straight away.
pub const FAILURE_MEMORY: Duration = Duration::from_secs(30);
/// Left free on the disk, whatever the cache's limit.
pub const FREE_RESERVE: i64 = 512 << 20;
/// Nobody has asked about an unpack for this long, so stop it.
pub const ABANDON_AFTER: Duration = Duration::from_secs(120);

/// How preparing a game is going.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// `ready`, `waiting`, `reading`, `unpacking` or `failed`.
    pub state: String,
    /// Bytes written so far.
    pub done: i64,
    /// Bytes to write, as far as the archive says.
    pub total: i64,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ManifestFile {
    name: String,
    size: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    source: String,
    entry: String,
    size: i64,
    files: Vec<ManifestFile>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct JobState {
    state: &'static str,
    written: i64,
    total: i64,
    waiters: i64,
    last_seen: Instant,
}

struct Job {
    key: String,
    path: PathBuf,
    entry: String,
    library: i64,
    console: Console,
    done: watch::Sender<Option<Result<()>>>,
    m: Mutex<JobState>,
}

impl Job {
    fn status(&self) -> Status {
        let s = lock(&self.m);
        Status { state: s.state.to_string(), done: s.written, total: s.total, error: String::new() }
    }
}

struct Failure {
    err: Error,
    at: Instant,
}

#[derive(Default)]
struct State {
    jobs: HashMap<String, Arc<Job>>,
    failed: HashMap<String, Failure>,
    leases: HashMap<String, i64>,
    closed: bool,
}

type FreeFn = Arc<dyn Fn(&Path) -> i64 + Send + Sync>;

/// Something else kept within the same limit (the games a module has brought to itself). The limit is for both, and
/// whichever was played longest ago goes first.
pub trait Neighbour: Send + Sync {
    /// The bytes it holds.
    fn used(&self) -> i64;
    /// When the longest-unplayed of what may go now was last played; `None` when nothing may.
    fn oldest(&self) -> Option<SystemTime>;
    /// Removes that one. False when nothing went.
    fn drop_oldest(&self) -> bool;
    /// Removes everything that isn't in use.
    fn clear(&self);
}

struct Inner {
    dir: PathBuf,
    limit: Box<dyn Fn() -> i64 + Send + Sync>,
    st: Mutex<State>,
    slots: Arc<Semaphore>,
    cancel: CancellationToken,
    builds: AtomicI64,
    abandon_in: Mutex<Duration>,
    failure_memory: Mutex<Duration>,
    before_build: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    disk_free: Mutex<FreeFn>,
    neighbour: OnceLock<Weak<dyn Neighbour>>,
}

/// Unpacks games on demand. The limit is its size in bytes, asked for each time so that a setting
/// takes effect at once. Clones share one cache.
#[derive(Clone)]
pub struct Cache {
    inner: Arc<Inner>,
}

/// A game that can't be evicted while this is held. Dropping it lets go.
pub struct Lease {
    inner: Arc<Inner>,
    key: Option<String>,
}

impl Lease {
    /// Lets go of the game now.
    pub fn release(mut self) {
        self.let_go();
    }

    fn let_go(&mut self) {
        if let Some(key) = self.key.take() {
            self.inner.release(&key);
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// How much room there is, or -1 if it can't be told. Tests have less than they really do.
pub fn free_bytes(p: &Path) -> i64 {
    fs4::available_space(p).map_or(-1, |n| n as i64)
}

/// What an unpacked game is kept under. With no file chosen, which one was unpacked went by the library's order of
/// regions, so a new order unpacks the one it puts first.
fn key_of(p: &Path, console: &Console, entry: &str, library: i64) -> std::io::Result<String> {
    let st = std::fs::metadata(p)?;
    let nanos: i128 = match st.modified()?.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    let mut key = format!("{}\0{}\0{}\0{}", p.to_string_lossy(), st.len(), nanos, console.id);
    if !entry.is_empty() {
        key.push('\0');
        key.push_str(entry);
    } else {
        key.push_str("\0\0");
        key.push_str(&in_library(library, region_order).join(","));
    }
    let h = Sha256::digest(key.as_bytes());
    Ok(h[..16].iter().map(|b| format!("{b:02x}")).collect())
}

impl Cache {
    /// A cache in `dir`, holding at most `limit()` bytes. What a crash left behind is cleared now:
    /// no job of this process can be running yet.
    pub fn new(dir: impl Into<PathBuf>, limit: impl Fn() -> i64 + Send + Sync + 'static) -> Cache {
        let dir = dir.into();
        let _ = std::fs::DirBuilder::new().recursive(true).create(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with(TMP_PREFIX) || !e.path().join(MANIFEST_NAME).exists() {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        Cache {
            inner: Arc::new(Inner {
                dir,
                limit: Box::new(limit),
                st: Mutex::new(State::default()),
                slots: Arc::new(Semaphore::new(MAX_JOBS)),
                cancel: CancellationToken::new(),
                builds: AtomicI64::new(0),
                abandon_in: Mutex::new(ABANDON_AFTER),
                failure_memory: Mutex::new(FAILURE_MEMORY),
                before_build: Mutex::new(None),
                disk_free: Mutex::new(Arc::new(free_bytes)),
                neighbour: OnceLock::new(),
            }),
        }
    }

    /// Puts something else under the same limit. Only the first one given counts.
    pub fn share_with(&self, other: Weak<dyn Neighbour>) {
        let _ = self.inner.neighbour.set(other);
    }

    /// What both may hold, in bytes.
    pub fn limit(&self) -> i64 {
        (self.inner.limit)()
    }

    /// The free room on the disk, or -1 if it can't be told.
    pub fn disk_free(&self) -> i64 {
        (lock(&self.inner.disk_free).clone())(&self.inner.dir)
    }

    /// Evicts the longest-unplayed, of the unpacked games and the neighbour's, until `need` more bytes fit.
    pub fn make_room(&self, need: i64) {
        self.inner.make_room(need, "");
    }

    /// Whether an unpack going on reads a file under `dir`.
    pub fn working_on(&self, dir: &Path) -> bool {
        lock(&self.inner.st).jobs.values().any(|j| j.path.starts_with(dir))
    }

    /// The folder the cache keeps its games in.
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// Stops what's unpacking. What's finished stays for next time.
    pub fn close(&self) {
        lock(&self.inner.st).closed = true;
        self.inner.cancel.cancel();
    }

    /// Starts unpacking if it isn't running and isn't done, and says how it's going. It never
    /// waits, so it's what a client polls.
    pub fn prepare(&self, p: &Path, console: &Console) -> Status {
        self.prepare_entry(p, console, "", 0)
    }

    /// [`Cache::prepare`] for one chosen file of the archive ("" for none), which is in this library.
    pub fn prepare_entry(&self, p: &Path, console: &Console, entry: &str, library: i64) -> Status {
        let failed = |e: &str| Status { state: STATE_FAILED.into(), error: e.into(), ..Status::default() };
        let Ok(key) = key_of(p, console, entry, library) else { return failed("the game file is missing") };
        let mut st = lock(&self.inner.st);
        if let Some(j) = st.jobs.get(&key) {
            lock(&j.m).last_seen = Instant::now();
            return j.status();
        }
        if let Some(f) = st.failed.get(&key)
            && f.at.elapsed() < *lock(&self.inner.failure_memory)
        {
            return failed(&f.err.to_string());
        }
        if let Some(m) = self.inner.ready(&st, &key) {
            return Status { state: STATE_READY.into(), done: m.size, total: m.size, error: String::new() };
        }
        if st.closed {
            return failed("the server is stopping");
        }
        self.inner.start(&mut st, key, p, console, entry, library).status()
    }

    /// How getting a game ready is going, without starting it: `None` when nothing has been asked of it (or it was
    /// evicted), so there is nothing to say.
    pub fn status_entry(&self, p: &Path, console: &Console, entry: &str, library: i64) -> Option<Status> {
        let key = key_of(p, console, entry, library).ok()?;
        let st = lock(&self.inner.st);
        if let Some(j) = st.jobs.get(&key) {
            // someone is looking at it, so it isn't abandoned
            lock(&j.m).last_seen = Instant::now();
            return Some(j.status());
        }
        if let Some(f) = st.failed.get(&key)
            && f.at.elapsed() < *lock(&self.inner.failure_memory)
        {
            return Some(Status { state: STATE_FAILED.into(), error: f.err.to_string(), ..Status::default() });
        }
        let m = self.inner.ready(&st, &key)?;
        Some(Status { state: STATE_READY.into(), done: m.size, total: m.size, error: String::new() })
    }

    /// [`Cache::prepare_entry`], then waits up to `most` for it to be over, woken by the unpack itself.
    pub async fn wait_entry(&self, p: &Path, console: &Console, entry: &str, library: i64, most: Duration) -> Status {
        let st = self.prepare_entry(p, console, entry, library);
        if most.is_zero() || matches!(st.state.as_str(), STATE_READY | STATE_FAILED) {
            return st;
        }
        let Ok(key) = key_of(p, console, entry, library) else { return st };
        let job = lock(&self.inner.st).jobs.get(&key).cloned();
        if let Some(j) = job {
            lock(&j.m).waiters += 1;
            let mut rx = j.done.subscribe();
            let _ = tokio::time::timeout(most, rx.wait_for(|v| v.is_some())).await;
            let mut s = lock(&j.m);
            s.waiters -= 1;
            s.last_seen = Instant::now();
        }
        self.prepare_entry(p, console, entry, library)
    }

    /// Waits until the game is unpacked and gives the file a core should open. Until the lease is
    /// let go, the game can't be evicted. Giving up on `cancel` doesn't stop the unpack, since
    /// someone else may be waiting for it, or may come back.
    pub async fn acquire(&self, cancel: &CancellationToken, p: &Path, console: &Console) -> Result<(PathBuf, Lease)> {
        self.acquire_entry(cancel, p, console, "", 0).await
    }

    /// [`Cache::acquire`] for one chosen file of the archive ("" for none), which is in this library.
    pub async fn acquire_entry(
        &self,
        cancel: &CancellationToken,
        p: &Path,
        console: &Console,
        entry: &str,
        library: i64,
    ) -> Result<(PathBuf, Lease)> {
        let inner = &self.inner;
        let key = key_of(p, console, entry, library).map_err(|_| Error::msg("the game file is missing"))?;
        // A game can be evicted just after it finishes, if the cache is that busy.
        for _ in 0..3 {
            let job = {
                let mut st = lock(&inner.st);
                if let Some(m) = inner.ready(&st, &key) {
                    *st.leases.entry(key.clone()).or_default() += 1;
                    drop(st);
                    let now = filetime_now();
                    let _ = std::fs::File::options()
                        .write(true)
                        .open(inner.dir.join(&key).join(MANIFEST_NAME))
                        .and_then(|f| f.set_modified(now));
                    let rom = inner.dir.join(&key).join(GAME_DIR_NAME).join(m.entry.replace('/', std::path::MAIN_SEPARATOR_STR));
                    return Ok((rom, Lease { inner: inner.clone(), key: Some(key) }));
                }
                let j = match st.jobs.get(&key) {
                    Some(j) => j.clone(),
                    None => {
                        if let Some(f) = st.failed.get(&key)
                            && f.at.elapsed() < *lock(&inner.failure_memory)
                        {
                            return Err(f.err.clone());
                        }
                        if st.closed {
                            return Err(Error::msg("the server is stopping"));
                        }
                        inner.start(&mut st, key.clone(), p, console, entry, library)
                    }
                };
                lock(&j.m).waiters += 1;
                j
            };
            let mut rx = job.done.subscribe();
            tokio::select! {
                biased;
                r = rx.wait_for(|v| v.is_some()) => {
                    lock(&job.m).waiters -= 1;
                    let outcome = r.ok().and_then(|v| v.clone());
                    if let Some(Err(e)) = outcome {
                        return Err(e);
                    }
                }
                () = cancel.cancelled() => {
                    let mut s = lock(&job.m);
                    s.waiters -= 1;
                    s.last_seen = Instant::now();
                    return Err(Error::Cancelled);
                }
            }
        }
        Err(Error::msg("the unpacked games folder is too busy; try again"))
    }

    /// Removes every unpacked game that isn't being played, to give the disk space back. It's only a
    /// cache: they unpack again when next played.
    pub fn clear(&self) {
        if let Some(n) = self.inner.neighbour() {
            n.clear();
        }
        let Ok(rd) = std::fs::read_dir(&self.inner.dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(TMP_PREFIX) {
                continue; // being unpacked now
            }
            let busy = {
                let st = lock(&self.inner.st);
                let busy = st.leases.get(&name).copied().unwrap_or(0) > 0 || st.jobs.contains_key(&name);
                if !busy {
                    let _ = std::fs::remove_file(e.path().join(MANIFEST_NAME));
                }
                busy
            };
            if !busy {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    /// How much the unpacked games and the neighbour's hold, for the settings page.
    pub fn used(&self) -> i64 {
        fn walk(p: &Path) -> i64 {
            let mut total = 0;
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    match e.file_type() {
                        Ok(t) if t.is_dir() => total += walk(&e.path()),
                        Ok(_) => total += e.metadata().map_or(0, |m| m.len() as i64),
                        Err(_) => {}
                    }
                }
            }
            total
        }
        walk(&self.inner.dir) + self.inner.neighbour().map_or(0, |n| n.used())
    }

    /// How many unpacks have really run. For tests.
    #[doc(hidden)]
    pub fn builds(&self) -> i64 {
        self.inner.builds.load(Ordering::Relaxed)
    }

    /// Replaces how long an unpack nobody asks about goes on. For tests.
    #[doc(hidden)]
    pub fn set_abandon_in(&self, d: Duration) {
        *lock(&self.inner.abandon_in) = d;
    }

    /// Replaces how long a failure is remembered. For tests: on a busy machine, the real wait can
    /// pass between one call and the next.
    #[doc(hidden)]
    pub fn set_failure_memory(&self, d: Duration) {
        *lock(&self.inner.failure_memory) = d;
    }

    /// Runs this as each job starts. For tests.
    #[doc(hidden)]
    pub fn set_before_build(&self, f: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.before_build) = Some(Arc::new(f));
    }

    /// Takes the hook set by [`Cache::set_before_build`] away. For tests.
    #[doc(hidden)]
    pub fn clear_before_build(&self) {
        *lock(&self.inner.before_build) = None;
    }

    /// Replaces how much room the disk has. For tests.
    #[doc(hidden)]
    pub fn set_disk_free(&self, f: impl Fn(&Path) -> i64 + Send + Sync + 'static) {
        *lock(&self.inner.disk_free) = Arc::new(f);
    }

    /// Takes every unpacking turn, so jobs wait in their queue. For tests.
    #[doc(hidden)]
    pub async fn hold_slots(&self) -> Vec<tokio::sync::OwnedSemaphorePermit> {
        let mut v = Vec::new();
        for _ in 0..MAX_JOBS {
            v.push(self.inner.slots.clone().acquire_owned().await.expect("the semaphore is never closed"));
        }
        v
    }

    /// How many jobs are running or waiting. For tests.
    #[doc(hidden)]
    pub fn jobs(&self) -> usize {
        lock(&self.inner.st).jobs.len()
    }

    /// Forgets the failures. For tests.
    #[doc(hidden)]
    pub fn clear_failed(&self) {
        lock(&self.inner.st).failed.clear();
    }

    /// The key a game is kept under. For tests.
    #[doc(hidden)]
    pub fn key_for(&self, p: &Path, console: &Console, entry: &str) -> std::io::Result<String> {
        key_of(p, console, entry, 0)
    }
}

fn filetime_now() -> SystemTime {
    SystemTime::now()
}

impl Inner {
    fn neighbour(&self) -> Option<Arc<dyn Neighbour>> {
        self.neighbour.get().and_then(Weak::upgrade)
    }

    fn release(self: &Arc<Self>, key: &str) {
        {
            let mut st = lock(&self.st);
            let n = st.leases.entry(key.to_string()).or_default();
            *n -= 1;
            if *n <= 0 {
                st.leases.remove(key);
            }
        }
        self.make_room(0, "");
    }

    /// Reads a finished game's manifest and checks every file is still there, with the lock held. A
    /// folder that fails is removed, and unpacked again.
    fn ready(&self, st: &State, key: &str) -> Option<Manifest> {
        let dir = self.dir.join(key);
        let leased = st.leases.get(key).copied().unwrap_or(0) != 0;
        let Ok(b) = std::fs::read(dir.join(MANIFEST_NAME)) else {
            if !leased {
                let _ = std::fs::remove_dir_all(&dir); // an eviction a crash cut short
            }
            return None;
        };
        let m: Option<Manifest> = serde_json::from_slice(&b).ok().filter(|m: &Manifest| !m.entry.is_empty());
        let ok = m.as_ref().is_some_and(|m| {
            m.files.iter().all(|f| {
                std::fs::symlink_metadata(dir.join(GAME_DIR_NAME).join(f.name.replace('/', std::path::MAIN_SEPARATOR_STR)))
                    .is_ok_and(|s| s.is_file() && s.len() as i64 == f.size)
            })
        });
        if !ok {
            if !leased {
                let _ = std::fs::remove_dir_all(&dir);
            }
            return None;
        }
        m
    }

    /// Begins a job, with the lock held.
    fn start(self: &Arc<Self>, st: &mut State, key: String, p: &Path, console: &Console, entry: &str, library: i64) -> Arc<Job> {
        st.failed.remove(&key);
        let (tx, _rx) = watch::channel(None);
        let j = Arc::new(Job {
            key: key.clone(),
            path: p.to_path_buf(),
            entry: entry.to_string(),
            library,
            console: console.clone(),
            done: tx,
            m: Mutex::new(JobState { state: STATE_WAITING, written: 0, total: 0, waiters: 0, last_seen: Instant::now() }),
        });
        st.jobs.insert(key, j.clone());
        let inner = self.clone();
        let job = j.clone();
        tokio::spawn(async move { inner.run(job).await });
        j
    }

    async fn run(self: Arc<Self>, j: Arc<Job>) {
        let cancel = self.cancel.child_token();
        let watch_done = CancellationToken::new();
        let abandon = {
            let a = *lock(&self.abandon_in);
            if a.is_zero() { ABANDON_AFTER } else { a }
        };
        {
            let (j, cancel, watch_done) = (j.clone(), cancel.clone(), watch_done.clone());
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        () = watch_done.cancelled() => return,
                        () = tokio::time::sleep(abandon / 8) => {}
                    }
                    let gone = {
                        let s = lock(&j.m);
                        s.waiters == 0 && s.last_seen.elapsed() > abandon
                    };
                    if gone {
                        cancel.cancel();
                        return;
                    }
                }
            });
        }
        // This reads a stranger's archive, and whoever waits has to hear how it ended. A panic in
        // the task is caught by its handle.
        let me = self.clone();
        let (job, c2) = (j.clone(), cancel.clone());
        let res = tokio::spawn(async move {
            let _slot = tokio::select! {
                p = me.slots.clone().acquire_owned() => p.map_err(|_| Error::Cancelled)?,
                () = c2.cancelled() => return Err(Error::Cancelled),
            };
            let hook = lock(&me.before_build).clone();
            if let Some(h) = hook {
                h();
            }
            me.build(&c2, &job).await
        })
        .await;
        let err = match res {
            Ok(r) => r.err(),
            Err(_) => Some(Error::msg("this archive could not be unpacked")),
        };
        watch_done.cancel();
        {
            let mut st = lock(&self.st);
            st.jobs.remove(&j.key);
            if let Some(e) = &err
                && *e != Error::Cancelled
            {
                st.failed.insert(j.key.clone(), Failure { err: e.clone(), at: Instant::now() });
            }
            let memory = *lock(&self.failure_memory);
            st.failed.retain(|_, f| f.at.elapsed() <= memory);
        }
        let outcome = match err {
            None => Ok(()),
            Some(Error::Cancelled) => Err(Error::msg("unpacking this game was stopped")),
            Some(e) => Err(e),
        };
        j.done.send_replace(Some(outcome));
    }

    async fn build(self: &Arc<Self>, cancel: &CancellationToken, j: &Arc<Job>) -> Result<()> {
        self.builds.fetch_add(1, Ordering::Relaxed);
        lock(&j.m).state = STATE_READING;
        let path = j.path.clone();
        let l = tokio::task::spawn_blocking(move || list(&path)).await.map_err(|_| Error::msg("this archive could not be unpacked"))??;
        let archive_name = j.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let plan = match in_library(j.library, || choose_entry(&l, &j.console, &archive_name, &j.entry)) {
            Err(Error::NoGame) => return Err(Error::msg(format!("this archive holds no game for {}", j.console.name))),
            r => r?,
        };
        let mut limit = (self.limit)();
        if plan.size > limit {
            return Err(Error::msg(format!(
                "this game needs {:.1} GB unpacked, and the space for unpacked games is {:.1} GB. An admin can raise that in Settings, Consoles & cores",
                gib(plan.size),
                gib(limit)
            )));
        }
        self.make_room(plan.size, &j.key);
        let free = (lock(&self.disk_free).clone())(&self.dir);
        if free >= 0 && free - FREE_RESERVE < plan.size {
            return Err(Error::Archive(ERR_NO_SPACE));
        }
        // An archive may not say how large a file is, or may not tell the truth, so the reserve
        // holds while unpacking too.
        let space_limited = free >= 0 && free - FREE_RESERVE < limit;
        if space_limited {
            limit = free - FREE_RESERVE;
        }
        let tmp = TempFolder::new(&self.dir, &j.key)?;
        let game = tmp.path.join(GAME_DIR_NAME);
        make_dir_private(&game)?;
        {
            let mut s = lock(&j.m);
            s.state = STATE_UNPACKING;
            s.total = plan.size;
        }
        let jp = j.clone();
        let progress = move |n: i64| lock(&jp.m).written = n;
        let req = UnpackRequest {
            path: j.path.to_string_lossy().into_owned(),
            dst: game.to_string_lossy().into_owned(),
            want: plan.want.clone(),
            limit,
        };
        let written = match unpack_in(cancel, req, Some(&progress)).await {
            Ok(w) => w,
            Err(e) if space_limited && e.is(&ERR_TOO_BIG) => return Err(Error::Archive(ERR_NO_SPACE)),
            Err(e) => return Err(e),
        };
        self.finish(j, &plan, &tmp.path, &game, &written).await
    }

    /// Checks what arrived, makes the game ready to open and puts it in place.
    async fn finish(&self, j: &Arc<Job>, plan: &Plan, tmp: &Path, game: &Path, written: &[Written]) -> Result<()> {
        if written.len() != plan.want.len() {
            return Err(Error::Archive(ERR_DAMAGED));
        }
        let native = |s: &str| s.replace('/', std::path::MAIN_SEPARATOR_STR);
        let mut names: Vec<String> = Vec::new();
        let mut size = 0i64;
        for w in written {
            match clean_name(&w.out) {
                Ok(n) if n == w.out => {}
                _ => return Err(Error::Archive(ERR_UNSAFE)),
            }
            let st = std::fs::symlink_metadata(game.join(native(&w.out))).map_err(|_| Error::Archive(ERR_DAMAGED))?;
            if !st.is_file() {
                return Err(Error::Archive(ERR_DAMAGED));
            }
            names.push(w.out.clone());
            size += st.len() as i64;
        }
        if !plan.discs.is_empty() {
            write_playlist(game, &plan.entry, &plan.discs)?;
            names.push(plan.entry.clone());
        }
        check_references(game, &plan.entry, &names)?;
        let mut m = Manifest { source: j.path.to_string_lossy().into_owned(), entry: plan.entry.clone(), size: 0, files: Vec::new() };
        for n in &names {
            let st = std::fs::symlink_metadata(game.join(native(n)))?;
            m.files.push(ManifestFile { name: n.clone(), size: st.len() as i64 });
        }
        m.size = size;
        let b = serde_json::to_vec(&m).map_err(|e| Error::msg(e.to_string()))?;
        write_synced(&tmp.join(MANIFEST_NAME), &b)?;
        rename_retry(tmp, &self.dir.join(&j.key)).await?;
        let mut s = lock(&j.m);
        s.state = STATE_READY;
        s.written = size;
        Ok(())
    }

    /// Evicts the longest-unplayed games until `need` more bytes fit under the limit. A game being
    /// played stays, even if that leaves the cache over for a while.
    fn make_room(&self, need: i64, keep: &str) {
        let limit = (self.limit)();
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        struct Folder {
            key: String,
            size: i64,
            used: SystemTime,
        }
        let mut all: Vec<Folder> = Vec::new();
        let mut total = 0i64;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !e.path().is_dir() || name.starts_with(TMP_PREFIX) {
                continue;
            }
            let p = e.path().join(MANIFEST_NAME);
            let Ok(meta) = std::fs::metadata(&p) else { continue };
            let Some(m) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Manifest>(&b).ok()) else { continue };
            all.push(Folder { key: name, size: m.size, used: meta.modified().unwrap_or(UNIX_EPOCH) });
            total += m.size;
        }
        all.sort_by_key(|f| f.used);
        let mut mine = all.into_iter().peekable();
        let other = self.neighbour();
        loop {
            let theirs = other.as_ref().map_or(0, |n| n.used());
            if total + theirs + need <= limit {
                return;
            }
            let their_oldest = other.as_ref().and_then(|n| n.oldest());
            let ours_first = match (mine.peek(), their_oldest) {
                (Some(f), Some(t)) => f.used <= t,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => return,
            };
            if !ours_first && other.as_ref().is_some_and(|n| n.drop_oldest()) {
                continue;
            }
            let Some(f) = mine.next() else { return };
            let busy = {
                let st = lock(&self.st);
                // Taken out of use under the lock, so ready can't hand it to anyone from here.
                let busy = f.key == keep || st.leases.get(&f.key).copied().unwrap_or(0) > 0 || st.jobs.contains_key(&f.key);
                if !busy {
                    let _ = std::fs::remove_file(self.dir.join(&f.key).join(MANIFEST_NAME));
                }
                busy
            };
            if !busy {
                let _ = std::fs::remove_dir_all(self.dir.join(&f.key));
                total -= f.size;
            }
        }
    }
}

/// A temporary folder that goes unless it was renamed away.
struct TempFolder {
    path: PathBuf,
}

impl TempFolder {
    fn new(dir: &Path, key: &str) -> Result<Self> {
        let mut n = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        loop {
            let path = dir.join(format!("{TMP_PREFIX}{key}-{n}"));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(TempFolder { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path); // nothing to remove once it's been renamed
    }
}

fn make_dir_private(p: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(p)?;
    }
    #[cfg(not(unix))]
    std::fs::DirBuilder::new().create(p)?;
    Ok(())
}

fn write_synced(p: &Path, b: &[u8]) -> Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(p)?;
    f.write_all(b)?;
    f.sync_all()?;
    Ok(())
}

/// On Windows a virus scanner often has a new file open for a moment.
async fn rename_retry(from: &Path, to: &Path) -> Result<()> {
    let mut last = None;
    for i in 0..20u64 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(Duration::from_millis((i + 1) * 50)).await;
    }
    Err(last.map_or_else(|| Error::Archive(ERR_DAMAGED), Error::from))
}

fn gib(n: i64) -> f64 {
    n as f64 / (1u64 << 30) as f64
}
