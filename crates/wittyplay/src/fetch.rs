// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's files, brought to the module. The server names an item's files from the item's own folder, and the
//! module reads them only through the server, so everything that plays or opens a game asks here first.
//!
//! A fetched game is `fetched/<key>/files/…`, with the files' own names and folders, and a `manifest.json`
//! that says what belongs there. The key is the item, and each file's name, size and time of change, so a
//! changed file is fetched anew. A file is written under a temporary name beside its own and renamed when all
//! of it is there; what a failure leaves is carried on from. The room these take counts with the unpacked
//! games' (`gamingUnpackGB`), and the one played longest ago goes first, never one being played.
//!
//! Only the files are here. What the module keeps about a game is kept by the library's own path
//! ([`crate::beside::scan_path`]) or by the item, never by where the copy is.

use crate::gameitem::{Game, path_base};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use witty::host::{HostClient, Item, ReadItemFileParams};
use witty::web::{HeaderMap, StatusCode, header};
use wittyplay_archive::{
    ABANDON_AFTER, Cache, FAILURE_MEMORY, FREE_RESERVE, MAX_JOBS, Neighbour, STATE_FAILED, STATE_READING, STATE_READY, STATE_WAITING,
    Status,
};

const MANIFEST: &str = "manifest.json";
const FILES: &str = "files";
/// What a file being written is called, beside its own name. No file of a game may be called so.
const PART: &str = ".part-";
/// The most the server gives in one read.
const PIECE: i64 = 4 << 20;
/// How many reads in a row may fail before the fetch does.
const TRIES: u32 = 3;

/// The words for a file that isn't there.
pub const MISSING: &str = "the game file is missing";
const NO_SPACE: &str = "There isn't enough free disk space to get this game ready.";
const BAD_NAME: &str = "This game has a file with a name that can't be used here, so it can't be played.";
const CHANGED: &str = "The game's file changed while it was being copied. Try again.";
const STOPPED: &str = "getting this game ready was stopped";
const UNWRITTEN: &str = "WittyPlay couldn't write the game to its own folder.";

/// One file to fetch.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WantFile {
    name: String,
    size: i64,
    /// When the server says it was last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modified: Option<witty::Timestamp>,
}

/// What a game needs brought: its item, as the server has it now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Want {
    item: String,
    library: i64,
    files: Vec<WantFile>,
}

/// Files that say something about a game and are never part of it.
const ABOUT: &[&str] = &["wittyplay", "nfo", "rmp", "bak"];
/// Files that are about the game only when they are named after it.
const NAMED: &[&str] = &["cfg", "xml", "png", "jpg", "jpeg", "webp"];

/// Whether a file of a game's item is only beside the game. Those are read when wanted, and a change to one doesn't
/// make the game be fetched again.
fn beside(name: &str, game: &Game) -> bool {
    if game.files.iter().any(|f| f == name) {
        return false;
    }
    let base = path_base(name).to_lowercase();
    let Some((stem, ext)) = base.rsplit_once('.') else { return false };
    let named_after = || {
        game.files.iter().any(|f| {
            let of = path_base(f).to_lowercase();
            let of = of.rsplit_once('.').map_or(of.as_str(), |x| x.0);
            f[..f.len() - path_base(f).len()] == name[..name.len() - path_base(name).len()] && stem.starts_with(of)
        })
    };
    ABOUT.contains(&ext) || base == "gamelist.xml" || (NAMED.contains(&ext) && named_after())
}

/// Whether every name stays inside the game's folder, and none of them would land on another.
fn names_ok<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    let mut names = names;
    names.all(|n| {
        wittyplay_archive::inside_name(n) && !n.split('/').any(|p| p.starts_with(PART) || p.contains(':')) && seen.insert(n.to_lowercase())
    })
}

impl Want {
    /// What an item's game needs, or why it can't be fetched.
    pub fn of(it: &Item, game: &Game) -> Result<Want, String> {
        let files: Vec<WantFile> = it
            .files
            .iter()
            .filter(|f| !beside(&f.path, game))
            .map(|f| WantFile { name: f.path.clone(), size: f.size, modified: f.modified })
            .collect();
        if game.files.is_empty() || game.files.iter().any(|g| !files.iter().any(|f| &f.name == g)) {
            return Err(MISSING.into());
        }
        if !names_ok(files.iter().map(|f| f.name.as_str())) || files.iter().any(|f| f.size < 0) {
            return Err(BAD_NAME.into());
        }
        Ok(Want { item: it.id.clone(), library: game.library, files })
    }

    fn key(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.item.as_bytes());
        for f in &self.files {
            let when = f.modified.map(|t| t.to_string()).unwrap_or_default();
            h.update(format!("\0{}\0{}\0{when}", f.name, f.size).as_bytes());
        }
        h.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The bytes of all its files.
    pub fn total(&self) -> i64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

fn system_time(t: witty::Timestamp) -> SystemTime {
    let n = t.as_nanosecond();
    let d = Duration::from_nanos(u64::try_from(n.unsigned_abs()).unwrap_or(u64::MAX));
    if n < 0 { SystemTime::UNIX_EPOCH - d } else { SystemTime::UNIX_EPOCH + d }
}

fn text_of(h: &HeaderMap, name: header::HeaderName) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
}

struct JobState {
    state: &'static str,
    done: i64,
    waiters: i64,
    last_seen: Instant,
}

struct Job {
    want: Want,
    key: String,
    done: watch::Sender<Option<Result<(), String>>>,
    stop: CancellationToken,
    m: Mutex<JobState>,
}

impl Job {
    fn status(&self) -> Status {
        let s = lock(&self.m);
        Status { state: s.state.into(), done: s.done, total: self.want.total(), error: String::new() }
    }

    fn seen(&self) {
        lock(&self.m).last_seen = Instant::now();
    }
}

/// Someone waiting for a fetch: while there is one, it isn't abandoned.
struct Waiting(Arc<Job>);

impl Waiting {
    fn on(j: Arc<Job>) -> Waiting {
        lock(&j.m).waiters += 1;
        Waiting(j)
    }

    async fn over(&self) -> Result<(), String> {
        let mut rx = self.0.done.subscribe();
        match rx.wait_for(Option::is_some).await {
            Ok(v) => v.clone().unwrap_or(Ok(())),
            Err(_) => Err(STOPPED.into()),
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut s = lock(&self.0.m);
        s.waiters -= 1;
        s.last_seen = Instant::now();
    }
}

#[derive(Default)]
struct State {
    jobs: HashMap<String, Arc<Job>>,
    failed: HashMap<String, (String, Instant)>,
    leases: HashMap<String, i64>,
    /// Removed while being played: they go when the game ends.
    gone: HashSet<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The games brought to the module.
pub struct Fetched {
    dir: PathBuf,
    /// The unpacked games, whose limit these share.
    unpacked: Cache,
    st: Mutex<State>,
    slots: Semaphore,
}

/// Where a fetched game's files are. While this is held, they stay.
pub struct Local {
    root: PathBuf,
    of: Option<(Arc<Fetched>, String)>,
}

impl Local {
    /// The copy of one of the game's files, named as the server names it.
    pub fn path(&self, name: &str) -> PathBuf {
        name.split('/').fold(self.root.clone(), |p, part| p.join(part))
    }

    /// Files a test put there itself.
    #[cfg(test)]
    pub fn at(root: &Path) -> Local {
        Local { root: root.to_path_buf(), of: None }
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        if let Some((all, key)) = self.of.take() {
            all.release(&key);
        }
    }
}

fn manifest(dir: &Path) -> Option<Want> {
    serde_json::from_slice(&std::fs::read(dir.join(MANIFEST)).ok()?).ok()
}

/// The files and temporary files in a fetched game's folder.
fn size_of(dir: &Path) -> i64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size_of(&e.path()),
            Ok(_) => e.metadata().map_or(0, |m| m.len() as i64),
            Err(_) => 0,
        })
        .sum()
}

fn has(p: &Path, size: i64) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() as i64 == size)
}

impl Fetched {
    /// The games kept in `dir`, within the limit of the unpacked games. What can't be told apart is removed; a fetch
    /// an earlier run didn't finish is carried on from when it is next asked for.
    pub fn new(dir: PathBuf, unpacked: Cache) -> Arc<Fetched> {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if manifest(&e.path()).is_none() {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        let all = Arc::new(Fetched { dir, unpacked, st: Mutex::default(), slots: Semaphore::new(MAX_JOBS) });
        let other: Arc<dyn Neighbour> = all.clone();
        all.unpacked.share_with(Arc::downgrade(&other));
        all
    }

    /// Whether anything is being fetched.
    pub fn busy(&self) -> bool {
        !lock(&self.st).jobs.is_empty()
    }

    fn local(&self, key: &str, of: Option<Arc<Fetched>>) -> Local {
        Local { root: self.dir.join(key).join(FILES), of: of.map(|a| (a, key.to_string())) }
    }

    fn complete(&self, key: &str, want: &Want) -> bool {
        let root = self.local(key, None);
        self.dir.join(key).join(MANIFEST).is_file() && want.files.iter().all(|f| has(&root.path(&f.name), f.size))
    }

    /// Takes hold of a fetched game, with the lock held, and notes that it was used.
    fn take(self: &Arc<Self>, st: &mut State, key: &str) -> Local {
        *st.leases.entry(key.to_string()).or_default() += 1;
        let _ =
            std::fs::File::options().write(true).open(self.dir.join(key).join(MANIFEST)).and_then(|f| f.set_modified(SystemTime::now()));
        self.local(key, Some(self.clone()))
    }

    fn release(&self, key: &str) {
        {
            let mut st = lock(&self.st);
            let n = st.leases.entry(key.to_string()).or_default();
            *n -= 1;
            if *n <= 0 {
                st.leases.remove(key);
                if st.gone.remove(key) {
                    let _ = std::fs::remove_dir_all(self.dir.join(key));
                }
            }
        }
        self.unpacked.make_room(0);
    }

    /// The game, held, if it is here.
    pub fn here(self: &Arc<Self>, want: &Want) -> Option<Local> {
        let key = want.key();
        let mut st = lock(&self.st);
        (!st.jobs.contains_key(&key) && self.complete(&key, want)).then(|| self.take(&mut st, &key))
    }

    /// How getting the game here is going: `None` when nothing has been asked of it. It starts nothing.
    pub fn status(&self, want: &Want) -> Option<Status> {
        let key = want.key();
        let st = lock(&self.st);
        if let Some(j) = st.jobs.get(&key) {
            j.seen();
            return Some(j.status());
        }
        if let Some((why, at)) = st.failed.get(&key)
            && at.elapsed() < FAILURE_MEMORY
        {
            return Some(Status { state: STATE_FAILED.into(), error: why.clone(), ..Status::default() });
        }
        let n = want.total();
        self.complete(&key, want).then(|| Status { state: STATE_READY.into(), done: n, total: n, error: String::new() })
    }

    /// Starts fetching, if it isn't going on and isn't done, waits up to `most` for it, and says how it is going.
    pub async fn wait(self: &Arc<Self>, host: &HostClient, want: &Want, most: Duration) -> Status {
        if let Some(s) = self.status(want)
            && s.state != STATE_READY
            && most.is_zero()
        {
            return s;
        }
        let job = {
            let mut st = lock(&self.st);
            let key = want.key();
            match st.jobs.get(&key) {
                Some(j) => Some(j.clone()),
                None if self.complete(&key, want) => None,
                None => Some(self.start(&mut st, host, want)),
            }
        };
        if let Some(j) = job
            && !most.is_zero()
        {
            let waiting = Waiting::on(j);
            let _ = tokio::time::timeout(most, waiting.over()).await;
        }
        self.status(want).unwrap_or_default()
    }

    /// Waits until the game is here and gives it, held. Whoever gives up leaves the fetch going for the others.
    pub async fn bring(self: &Arc<Self>, host: &HostClient, want: &Want) -> Result<Local, String> {
        let key = want.key();
        // A game can be evicted just after it arrives, if the folder is that busy.
        for _ in 0..3 {
            let job = {
                let mut st = lock(&self.st);
                match st.jobs.get(&key) {
                    Some(j) => j.clone(),
                    None if self.complete(&key, want) => return Ok(self.take(&mut st, &key)),
                    None => self.start(&mut st, host, want),
                }
            };
            Waiting::on(job).over().await?;
        }
        Err("the folder for games is too busy; try again".into())
    }

    /// Begins a fetch, with the lock held.
    fn start(self: &Arc<Self>, st: &mut State, host: &HostClient, want: &Want) -> Arc<Job> {
        let key = want.key();
        st.failed.remove(&key);
        st.failed.retain(|_, f| f.1.elapsed() < FAILURE_MEMORY);
        st.gone.remove(&key);
        let job = Arc::new(Job {
            want: want.clone(),
            key: key.clone(),
            done: watch::channel(None).0,
            stop: CancellationToken::new(),
            m: Mutex::new(JobState { state: STATE_WAITING, done: 0, waiters: 0, last_seen: Instant::now() }),
        });
        st.jobs.insert(key, job.clone());
        let (all, host, j) = (self.clone(), host.clone(), job.clone());
        tokio::spawn(async move {
            let abandoned = async {
                loop {
                    tokio::time::sleep(ABANDON_AFTER / 8).await;
                    let s = lock(&j.m);
                    if s.waiters == 0 && s.last_seen.elapsed() > ABANDON_AFTER {
                        return;
                    }
                }
            };
            let got = tokio::select! {
                r = all.fetch(&host, &j) => r,
                () = abandoned => Err(STOPPED.to_string()),
                () = j.stop.cancelled() => Err(STOPPED.to_string()),
            };
            {
                let mut st = lock(&all.st);
                st.jobs.remove(&j.key);
                if j.stop.is_cancelled() {
                    let _ = std::fs::remove_dir_all(all.dir.join(&j.key));
                } else if let Err(e) = &got
                    && e != STOPPED
                {
                    tracing::warn!(cat = "games", item = %j.want.item, err = %e, "a game couldn't be fetched");
                    st.failed.insert(j.key.clone(), (e.clone(), Instant::now()));
                }
            }
            j.done.send_replace(Some(got));
        });
        job
    }

    async fn fetch(&self, host: &HostClient, j: &Job) -> Result<(), String> {
        let _slot = self.slots.acquire().await.map_err(|_| STOPPED.to_string())?;
        lock(&j.m).state = STATE_READING;
        let unwritten = |e: std::io::Error| {
            if e.kind() == std::io::ErrorKind::StorageFull {
                return NO_SPACE.to_string();
            }
            tracing::warn!(cat = "games", item = %j.want.item, err = %e, "a game couldn't be written");
            UNWRITTEN.to_string()
        };
        // An earlier version of this game goes first: it is of no more use.
        self.drop_where(|key, had| key != j.key && had.item == j.want.item);
        let total = j.want.total();
        let limit = self.unpacked.limit();
        if total > limit {
            let gb = |n: i64| n as f64 / (1u64 << 30) as f64;
            return Err(format!(
                "This game needs {:.1} GB, and the room for games is {:.1} GB. An admin can raise that in Settings, Consoles & cores",
                gb(total),
                gb(limit)
            ));
        }
        let dir = self.dir.join(&j.key);
        std::fs::create_dir_all(dir.join(FILES)).map_err(unwritten)?;
        std::fs::write(dir.join(MANIFEST), serde_json::to_vec(&j.want).map_err(|e| e.to_string())?).map_err(unwritten)?;
        let missing = total - size_of(&dir.join(FILES));
        self.unpacked.make_room(missing);
        let free = self.unpacked.disk_free();
        if free >= 0 && free - FREE_RESERVE < missing {
            return Err(NO_SPACE.into());
        }
        let root = self.local(&j.key, None);
        let mut before = 0;
        for (n, f) in j.want.files.iter().enumerate() {
            let to = root.path(&f.name);
            if !has(&to, f.size) {
                let folder = to.parent().ok_or_else(|| BAD_NAME.to_string())?;
                std::fs::create_dir_all(folder).map_err(unwritten)?;
                let part = folder.join(format!("{PART}{n}"));
                self.fetch_file(host, j, f, &part, before).await?;
                if !has(&part, f.size) {
                    let _ = std::fs::remove_file(&part);
                    return Err(CHANGED.into());
                }
                std::fs::rename(&part, &to).map_err(unwritten)?;
                // The same file fetched again is the same file to whatever goes by its time, such as the unpacked games.
                if let Some(t) = f.modified {
                    let _ = std::fs::File::options().write(true).open(&to).and_then(|x| x.set_modified(system_time(t)));
                }
            }
            before += f.size;
            lock(&j.m).done = before;
        }
        Ok(())
    }

    /// Reads one file into `part`, going on from what is there.
    async fn fetch_file(&self, host: &HostClient, j: &Job, f: &WantFile, part: &Path, before: i64) -> Result<(), String> {
        let unwritten = |e: std::io::Error| if e.kind() == std::io::ErrorKind::StorageFull { NO_SPACE } else { UNWRITTEN }.to_string();
        let mut out = std::fs::File::options().create(true).append(true).open(part).map_err(unwritten)?;
        let mut have = out.metadata().map_err(unwritten)?.len() as i64;
        if have > f.size {
            out.set_len(0).map_err(unwritten)?;
            have = 0;
        }
        let (mut failed, mut etag) = (0, None);
        while have < f.size {
            lock(&j.m).done = before + have;
            let range = format!("bytes={have}-{}", f.size.min(have + PIECE) - 1);
            let q = ReadItemFileParams { path: Some(f.name.clone()), range: Some(range) };
            let why = match host.read_item_file(&j.want.item, 0, &q, HeaderMap::new()).await {
                Ok(r) => {
                    let tag = text_of(r.headers(), header::ETAG);
                    let from = text_of(r.headers(), header::CONTENT_RANGE);
                    let whole = r.status() == StatusCode::OK;
                    // Another file than the one begun: start it again.
                    let changed = etag.is_some() && tag != etag
                        || !whole
                            && !from.is_some_and(|c| c.starts_with(&format!("bytes {have}-")) && c.ends_with(&format!("/{}", f.size)));
                    if changed {
                        out.set_len(0).map_err(unwritten)?;
                        return Err(CHANGED.into());
                    }
                    etag = tag;
                    if whole {
                        out.set_len(0).map_err(unwritten)?;
                        have = 0;
                    }
                    let at = have;
                    let mut body = r.into_body().into_data_stream();
                    let mut broke = None;
                    while let Some(piece) = body.next().await {
                        match piece {
                            Ok(b) if have + b.len() as i64 <= f.size => {
                                out.write_all(&b).map_err(unwritten)?;
                                have += b.len() as i64;
                                lock(&j.m).done = before + have;
                            }
                            Ok(_) => {
                                out.set_len(0).map_err(unwritten)?;
                                return Err(CHANGED.into());
                            }
                            Err(e) => {
                                broke = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    if have > at {
                        failed = 0;
                    }
                    match broke {
                        Some(e) => e,
                        None if have > at => continue,
                        None => "the server sent nothing".into(),
                    }
                }
                Err(p) if p.status == 404 || p.status == 403 => return Err(MISSING.into()),
                Err(p) => p.to_string(),
            };
            failed += 1;
            if failed >= TRIES {
                tracing::warn!(cat = "games", item = %j.want.item, err = %why, "a game's file couldn't be read");
                return Err("The server couldn't send this game's file. Try again.".into());
            }
            tokio::time::sleep(Duration::from_millis(200 * u64::from(failed))).await;
        }
        out.sync_all().map_err(unwritten)
    }

    fn folders(&self) -> Vec<(String, Want)> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        rd.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, manifest(&e.path())?))).collect()
    }

    fn held(&self, st: &State, key: &str) -> bool {
        st.leases.get(key).copied().unwrap_or(0) > 0
    }

    /// Removes the fetched games that `what` picks. One being played goes when it ends.
    fn drop_where(&self, what: impl Fn(&str, &Want) -> bool) {
        for (key, had) in self.folders() {
            if !what(&key, &had) {
                continue;
            }
            let mut st = lock(&self.st);
            if self.held(&st, &key) {
                st.gone.insert(key);
            } else if !st.jobs.contains_key(&key) {
                let _ = std::fs::remove_dir_all(self.dir.join(&key));
            }
        }
    }

    fn forget(&self, what: impl Fn(&Want) -> bool) {
        for j in lock(&self.st).jobs.values().filter(|j| what(&j.want)) {
            j.stop.cancel();
        }
        self.drop_where(|_, had| what(had));
    }

    /// An item the server removed: its copy goes.
    pub fn forget_item(&self, item: &str) {
        self.forget(|w| w.item == item);
    }

    /// A library the server removed: its games' copies go.
    pub fn forget_library(&self, library: i64) {
        self.forget(|w| w.library == library);
    }

    /// The longest-unplayed that may go, with the lock held.
    fn oldest_free(&self, st: &State) -> Option<(SystemTime, String)> {
        self.folders()
            .into_iter()
            .map(|(key, _)| key)
            .filter(|k| !self.held(st, k) && !st.jobs.contains_key(k) && !self.unpacked.working_on(&self.dir.join(k)))
            .filter_map(|k| Some((std::fs::metadata(self.dir.join(&k).join(MANIFEST)).ok()?.modified().ok()?, k)))
            .min()
    }
}

impl Neighbour for Fetched {
    fn used(&self) -> i64 {
        self.folders().iter().map(|(k, _)| size_of(&self.dir.join(k).join(FILES))).sum()
    }

    fn oldest(&self) -> Option<SystemTime> {
        self.oldest_free(&lock(&self.st)).map(|x| x.0)
    }

    fn drop_oldest(&self) -> bool {
        // Picked and removed under one lock, so nobody is handed it meanwhile.
        let st = lock(&self.st);
        self.oldest_free(&st).is_some_and(|(_, key)| std::fs::remove_dir_all(self.dir.join(key)).is_ok())
    }

    fn clear(&self) {
        while self.drop_oldest() {}
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
